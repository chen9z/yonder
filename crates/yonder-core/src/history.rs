//! The bots' and workers' owner files, memory and scripts, and `USER.md`, committed
//! once a day in Yonder's home when the home is a git repository of its own:
//! the history of what the bots changed, as they never commit. What a
//! bot makes for a job in its folder (reports, drafts, downloads) is not
//! added, nor anything else in the home, and a home without git is left
//! without it.

use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crate::check_exec::{self, CheckError};
use crate::when::Rule;

/// When the day's commit is made: each day at 23:50, local time.
pub const AT: Rule = Rule::Daily { hour: 23, min: 50 };

/// What is committed, as git pathspecs from the home: `USER.md`, how each
/// project stands (ADR 0078), the files saying how to do reminders, and in each bot's folder `bot.toml`,
/// `SOUL.md` and everything in `memory/` and `scripts/`; in each
/// worker's, the same with `worker.toml`.
const KEPT: [&str; 11] = [
    "USER.md",
    ":(glob)projects/*.md",
    ":(glob)reminders/*.md",
    ":(glob)bots/*/bot.toml",
    ":(glob)bots/*/SOUL.md",
    ":(glob)bots/*/memory/**",
    ":(glob)bots/*/scripts/**",
    ":(glob)workers/*/worker.toml",
    ":(glob)workers/*/SOUL.md",
    ":(glob)workers/*/memory/**",
    ":(glob)workers/*/scripts/**",
];

/// Where a file git knows that is gone is committed as removed.
const WATCHED: [&str; 2] = ["bots", "workers"];

/// How long a push may take: then it, and all it started, is killed.
pub const PUSH_LIMIT: Duration = Duration::from_secs(60);

/// A file bigger than this is left out: once in git's history it would
/// stay there.
pub const FILE_LIMIT: u64 = 1024 * 1024;

/// What a day's commit came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Done {
    /// The home is not a git repository of its own.
    NoRepo,
    /// Nothing to commit; the files left out for their size.
    Nothing(Vec<String>),
    /// How many files were committed; the files left out for their size.
    Committed(usize, Vec<String>),
}

fn git(home: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(home).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The paths in git's `-z` output.
fn listed(out: &str) -> impl Iterator<Item = &str> {
    out.split('\0').filter(|p| !p.is_empty())
}

/// Commits what changed among `KEPT` (a file not ignored, at most
/// `FILE_LIMIT`), and any file under `bots/` or `workers/` git knows that is gone
/// (moved or removed); nothing staged elsewhere.
pub fn commit(home: &Path) -> Result<Done, String> {
    let own = git(home, &["rev-parse", "--show-toplevel"]).ok().map(|t| Path::new(t.trim()).to_path_buf());
    if own.is_none() || own.and_then(|t| t.canonicalize().ok()) != home.canonicalize().ok() {
        return Ok(Done::NoRepo);
    }
    let kept = git(home, &[&["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--"][..], &KEPT[..]].concat())?;
    let gone = git(home, &[&["ls-files", "-z", "--deleted", "--"][..], &WATCHED[..]].concat())?;
    let mut paths: Vec<&str> = Vec::new();
    let mut too_big = Vec::new();
    for p in listed(&kept).chain(listed(&gone)) {
        match std::fs::symlink_metadata(home.join(p)) {
            Ok(m) if m.is_file() && m.len() > FILE_LIMIT => too_big.push(p.to_string()),
            _ if paths.contains(&p) => {}
            _ => paths.push(p),
        }
    }
    if paths.is_empty() {
        return Ok(Done::Nothing(too_big));
    }
    git(home, &on(&["add", "-A"], &paths))?;
    let files = listed(&git(home, &on(&["diff", "--cached", "--name-only", "-z"], &paths))?).count();
    if files == 0 {
        return Ok(Done::Nothing(too_big));
    }
    let message = format!("bots: daily commit ({files} files)");
    git(home, &on(&["commit", "-q", "-m", &message], &paths))?;
    Ok(Done::Committed(files, too_big))
}

/// Pushes the home's branch to its upstream, when it has one: the copy
/// on another machine, as a disk can die. How many commits went; none
/// without an upstream or with nothing to push. Over ssh, never waiting
/// on a question or a stalled connection (`BatchMode`, timeouts); all of
/// it given up at `PUSH_LIMIT`, or at once when `stop` is set.
pub fn push(home: &Path, stop: &AtomicBool) -> Result<Option<usize>, String> {
    let deadline = Instant::now() + PUSH_LIMIT;
    let upstream = match git_until(home, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"], deadline, stop, false) {
        Ok((status, out)) if status.success() => String::from_utf8_lossy(&out).trim().to_string(),
        Ok(_) | Err(CheckError::Spawn(_)) => return Ok(None),
        Err(e) => return Err(format!("git rev-parse: {e}")),
    };
    let ahead: usize = match git_until(home, &["rev-list", "--count", "@{u}..HEAD"], deadline, stop, false) {
        Ok((status, out)) if status.success() => String::from_utf8_lossy(&out).trim().parse().map_err(|e| format!("git rev-list: {e}"))?,
        Ok((status, _)) => return Err(format!("git rev-list: {status}")),
        Err(e) => return Err(format!("git rev-list: {e}")),
    };
    if ahead == 0 {
        return Ok(None);
    }
    let failed = |why: &str| Err(format!("git push to {upstream}: {}", why.trim()));
    match git_until(home, &["push", "--quiet"], deadline, stop, true) {
        Ok((status, _)) if status.success() => Ok(Some(ahead)),
        Ok((_, out)) => failed(&String::from_utf8_lossy(&out)),
        Err(e) => failed(&e.to_string()),
    }
}

/// Git `args` in the home under `check_exec`, with all it starts killed
/// at `deadline` or as soon as `stop` is set: its status and stdout, and
/// its stderr there too with `stderr_too` (else it goes nowhere).
fn git_until(home: &Path, args: &[&str], deadline: Instant, stop: &AtomicBool, stderr_too: bool) -> Result<(ExitStatus, Vec<u8>), CheckError> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(home)
        .args(args)
        .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=2")
        .env("GIT_TERMINAL_PROMPT", "0");
    if !stderr_too {
        command.stderr(Stdio::null());
    }
    check_exec::capture(command, deadline.saturating_duration_since(Instant::now()), 64 << 10, stop, stderr_too)
}

/// Git `args` on `paths`, taken as they are, not as patterns.
fn on<'a>(args: &[&'a str], paths: &[&'a str]) -> Vec<&'a str> {
    [&["--literal-pathspecs"][..], args, &["--"][..], paths].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success(), "{args:?}");
    }

    fn out(dir: &Path, args: &[&str]) -> String {
        String::from_utf8(Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().stdout).unwrap().trim().to_string()
    }

    #[test]
    fn commits_the_bots_and_user_md_only_in_a_repository_of_its_own() {
        let home = crate::test_dir("history");
        std::fs::create_dir_all(home.join("bots/ops/memory")).unwrap();
        std::fs::write(home.join("bots/ops/memory/MEMORY.md"), "# Memory: ops\n").unwrap();
        assert_eq!(commit(&home), Ok(Done::NoRepo));
        run(&home, &["init", "-q"]);
        run(&home, &["config", "user.name", "nova"]);
        run(&home, &["config", "user.email", "nova@example.com"]);
        std::fs::write(home.join("USER.md"), "- answers in short lines\n").unwrap();
        std::fs::write(home.join("ledger.db"), "data").unwrap();
        std::fs::write(home.join("other.md"), "staged").unwrap();
        std::fs::create_dir_all(home.join("reminders")).unwrap();
        std::fs::write(home.join("reminders/R-0001.md"), "1. look\n").unwrap();
        std::fs::write(home.join("reminders/.R-0001.md.77"), "half").unwrap();
        run(&home, &["add", "other.md"]);
        assert_eq!(commit(&home), Ok(Done::Committed(3, vec![])));
        assert_eq!(
            out(&home, &["show", "--name-only", "--format=%s"]),
            "bots: daily commit (3 files)\n\nUSER.md\nbots/ops/memory/MEMORY.md\nreminders/R-0001.md"
        );
        assert_eq!(commit(&home), Ok(Done::Nothing(vec![])));
        // A removed file is committed as removed; what was staged elsewhere stays staged.
        std::fs::remove_file(home.join("USER.md")).unwrap();
        assert_eq!(commit(&home), Ok(Done::Committed(1, vec![])));
        assert_eq!(out(&home, &["diff", "--cached", "--name-only"]), "other.md");
        // A home inside another repository is not one of its own.
        let inner = home.join("inner");
        std::fs::create_dir_all(inner.join("bots")).unwrap();
        assert_eq!(commit(&inner), Ok(Done::NoRepo));
        std::fs::remove_dir_all(home).unwrap();
    }

    /// A worker's folder is kept as a bot's is, with its worker.toml; a
    /// bot moved to workers/ is committed as moved.
    #[test]
    fn workers_are_kept_as_bots_are() {
        let home = crate::test_dir("history-workers");
        for d in ["projects", "bots/trainer/memory", "workers/ops/memory/procedures", "workers/ops/scripts", "workers/ops/runs"] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        run(&home, &["init", "-q"]);
        run(&home, &["config", "user.name", "nova"]);
        run(&home, &["config", "user.email", "nova@example.com"]);
        std::fs::write(home.join("bots/trainer/bot.toml"), "x\n").unwrap();
        std::fs::write(home.join("bots/trainer/memory/MEMORY.md"), "# Memory: trainer\n").unwrap();
        std::fs::write(home.join("projects/garden.md"), "# Garden\n").unwrap();
        assert_eq!(commit(&home), Ok(Done::Committed(3, vec![])));
        for f in ["worker.toml", "SOUL.md", "memory/MEMORY.md", "memory/procedures/run.md", "scripts/check.sh", "runs/r1.md", "notes.md"] {
            std::fs::write(home.join("workers/ops").join(f), "x\n").unwrap();
        }
        std::fs::create_dir_all(home.join("workers/trainer")).unwrap();
        std::fs::rename(home.join("bots/trainer/memory"), home.join("workers/trainer/memory")).unwrap();
        std::fs::rename(home.join("bots/trainer/bot.toml"), home.join("workers/trainer/worker.toml")).unwrap();
        // How many it says depends on git's finding renames; what it committed does not.
        assert!(matches!(commit(&home), Ok(Done::Committed(_, big)) if big.is_empty()));
        let shown = out(&home, &["show", "--name-status", "--no-renames", "--format="]);
        assert_eq!(
            shown,
            "D\tbots/trainer/bot.toml\nD\tbots/trainer/memory/MEMORY.md\nA\tworkers/ops/SOUL.md\nA\tworkers/ops/memory/MEMORY.md\nA\tworkers/ops/memory/procedures/run.md\nA\tworkers/ops/scripts/check.sh\nA\tworkers/ops/worker.toml\nA\tworkers/trainer/memory/MEMORY.md\nA\tworkers/trainer/worker.toml"
        );
        // A worker's file gone is committed as removed.
        std::fs::remove_file(home.join("workers/ops/scripts/check.sh")).unwrap();
        assert_eq!(commit(&home), Ok(Done::Committed(1, vec![])));
        std::fs::remove_dir_all(home).unwrap();
    }

    /// What is committed goes to the upstream, when there is one.
    #[test]
    fn pushes_to_its_upstream_if_it_has_one() {
        let dir = crate::test_dir("history-push");
        let (home, copy) = (dir.join("home"), dir.join("copy.git"));
        let go = AtomicBool::new(false);
        std::fs::create_dir_all(home.join("bots/ops/memory")).unwrap();
        run(&home, &["init", "-q", "-b", "main"]);
        run(&home, &["config", "user.name", "nova"]);
        run(&home, &["config", "user.email", "nova@example.com"]);
        std::fs::write(home.join("bots/ops/memory/MEMORY.md"), "# Memory: ops\n").unwrap();
        assert_eq!(commit(&home), Ok(Done::Committed(1, vec![])));
        assert_eq!(push(&home, &go), Ok(None));
        run(&dir, &["init", "-q", "--bare", "copy.git"]);
        run(&home, &["remote", "add", "backup", copy.to_str().unwrap()]);
        run(&home, &["push", "-q", "-u", "backup", "main"]);
        assert_eq!(push(&home, &go), Ok(None));
        // Stopped before it knows of an upstream is not having none.
        assert_eq!(push(&home, &AtomicBool::new(true)), Err("git rev-parse: stopped".into()));
        std::fs::write(home.join("USER.md"), "- short\n").unwrap();
        assert_eq!(commit(&home), Ok(Done::Committed(1, vec![])));
        assert_eq!(push(&home, &go), Ok(Some(1)));
        assert_eq!(out(&copy, &["log", "--format=%s", "-1"]), "bots: daily commit (1 files)");
        std::fs::remove_dir_all(&copy).unwrap();
        assert!(push(&home, &go).is_ok_and(|p| p.is_none()), "nothing new to push");
        std::fs::write(home.join("USER.md"), "- shorter\n").unwrap();
        commit(&home).unwrap();
        assert!(push(&home, &go).unwrap_err().starts_with("git push to backup/main: "));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A push that hangs (here, what takes it on the other side) is given
    /// up as soon as the daemon stops, with all it started.
    #[test]
    fn a_hanging_push_ends_when_stopped() {
        let dir = crate::test_dir("history-push-stop");
        let home = dir.join("home");
        std::fs::create_dir_all(home.join("bots/ops/memory")).unwrap();
        run(&home, &["init", "-q", "-b", "main"]);
        run(&home, &["config", "user.name", "nova"]);
        run(&home, &["config", "user.email", "nova@example.com"]);
        std::fs::write(home.join("bots/ops/memory/MEMORY.md"), "# Memory: ops\n").unwrap();
        commit(&home).unwrap();
        run(&dir, &["init", "-q", "--bare", "copy.git"]);
        run(&home, &["remote", "add", "backup", dir.join("copy.git").to_str().unwrap()]);
        run(&home, &["push", "-q", "-u", "backup", "main"]);
        std::fs::write(home.join("USER.md"), "- short\n").unwrap();
        commit(&home).unwrap();
        let pid = dir.join("hanging.pid");
        // Written whole, then moved into place: once there, it holds the pid.
        let receivepack = format!("echo $$ > '{0}.new'; mv '{0}.new' '{0}'; exec sleep 600; git-receive-pack", pid.display());
        run(&home, &["config", "remote.backup.receivepack", &receivepack]);
        let stop = AtomicBool::new(false);
        let began = Instant::now();
        let (pushed, hanging, stopped) = std::thread::scope(|s| {
            let pushing = s.spawn(|| push(&home, &stop));
            let hanging: i32 = loop {
                if let Some(p) = std::fs::read_to_string(&pid).ok().and_then(|p| p.trim().parse().ok()) {
                    break p;
                }
                assert!(began.elapsed() < Duration::from_secs(10), "the push never started");
                std::thread::sleep(Duration::from_millis(20));
            };
            let stopped = Instant::now();
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            (pushing.join().unwrap(), hanging, stopped)
        });
        assert_eq!(pushed, Err("git push to backup/main: stopped".into()));
        assert!(stopped.elapsed() < Duration::from_secs(5), "{:?}", stopped.elapsed());
        // SAFETY: only asks whether the process is there.
        while unsafe { libc::kill(hanging, 0) } == 0 {
            assert!(stopped.elapsed() < Duration::from_secs(5), "what the push started still runs");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// In a bot's folder only bot.toml, SOUL.md, memory/ and scripts/ are
    /// committed, no file over the limit and nothing ignored; a known file
    /// moved out of them is committed as removed.
    #[test]
    fn only_the_owner_files_and_memory_of_a_bot_are_committed() {
        let home = crate::test_dir("history-kept");
        let ops = home.join("bots/ops");
        std::fs::create_dir_all(ops.join("memory/procedures")).unwrap();
        std::fs::create_dir_all(ops.join("reports")).unwrap();
        std::fs::create_dir_all(ops.join("automation")).unwrap();
        std::fs::create_dir_all(ops.join("scripts")).unwrap();
        run(&home, &["init", "-q"]);
        run(&home, &["config", "user.name", "nova"]);
        run(&home, &["config", "user.email", "nova@example.com"]);
        std::fs::write(home.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(ops.join("automation/run.sh"), "echo\n").unwrap();
        run(&home, &["add", "bots/ops/automation/run.sh"]);
        run(&home, &["commit", "-qm", "before"]);
        for f in ["bot.toml", "SOUL.md", "memory/MEMORY.md", "memory/procedures/run.sh", "memory/trace.log", "scripts/check.py", "reports/r.md", "notes.md"] {
            std::fs::write(ops.join(f), "x\n").unwrap();
        }
        std::fs::write(ops.join("memory/dump.json"), vec![b'x'; FILE_LIMIT as usize + 1]).unwrap();
        std::fs::remove_file(ops.join("automation/run.sh")).unwrap();
        assert_eq!(commit(&home), Ok(Done::Committed(6, vec!["bots/ops/memory/dump.json".into()])));
        let shown = out(&home, &["show", "--name-status", "--format="]);
        assert_eq!(shown, "A\tbots/ops/SOUL.md\nD\tbots/ops/automation/run.sh\nA\tbots/ops/bot.toml\nA\tbots/ops/memory/MEMORY.md\nA\tbots/ops/memory/procedures/run.sh\nA\tbots/ops/scripts/check.py");
        assert_eq!(commit(&home), Ok(Done::Nothing(vec!["bots/ops/memory/dump.json".into()])));
        std::fs::remove_dir_all(home).unwrap();
    }
}
