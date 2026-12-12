//! How a bot starts: hc starts it from the template `yonder bot templates`
//! writes for it (`~/.config/herdr-core/templates/<name>.md`, whose
//! `command` is `yonder bot exec <name>`, a worker's `yonder worker exec
//! <name>`), from Herdr, `hc run <name>` or
//! the app. `yonder bot exec`, inside its terminal, labels the terminal
//! `yonder.bot=<name>` (what reminders are delivered by; a worker's
//! `yonder.worker=<name>`, never both), writes its
//! context (who it is, the manual, and its `SOUL.md`, the owner's
//! `USER.md` and its `memory/MEMORY.md` as they are now, unless its
//! harness reads them itself) and becomes its
//! harness with that context added to its system prompt, its env values
//! from the keychain, `YONDER_BOT=<name>` (a worker's `YONDER_WORKER`),
//! in its cwd. Bots on this
//! computer only: one elsewhere is worked through hc
//! (`hc exec --on`, `hc file`) by a bot here.
//!
//! How each harness takes the context, as tried (pi, Claude Code 2.1.323,
//! codex-cli 0.172.0): `pi --append-system-prompt <file>`, once for the
//! context and once for each of the three files, which pi reads again at
//! every new session; `claude --append-system-prompt-file <file>`, `codex
//! -c developer_instructions="..."` (added to its own instructions, not
//! instead of them). codex also needs `--no-daemon` under hc. agy 1.5.22
//! has no such flag: it reads the `AGENTS.md` of each folder it is given
//! with `--add-dir` (a link too), by their paths' order, again at every
//! turn; so its context and links to the three files are four folders of
//! rules (`write_context`). Its cwd is trusted for the session
//! (`--settings`, which saves nothing), as given and as resolved: agy
//! names it by where its links lead (`/tmp` is `/private/tmp` on macOS).
//!
//! Each harness starts with every permission given, unless the bot's args
//! say otherwise (`PERMISSIONS`): a bot works on its own, with nobody at its
//! terminal to approve. codex also starts without asking anything else
//! first (`CODEX_FLAGS`, `CODEX_CONFIG`), with its own memories off: a
//! bot's memory is its `memory/`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use yonder_model::BotDef;

use crate::bot::Kind;
use crate::hc::{CheckFail, HcBots};

/// The label on every bot's terminal: `yonder.bot=<name>`.
pub fn label(bot: &str) -> String {
    label_of(Kind::Bot, bot)
}

/// The label on a bot's or a worker's terminal: `yonder.bot=<name>`,
/// `yonder.worker=<name>`.
pub fn label_of(kind: Kind, name: &str) -> String {
    format!("{}={name}", kind.label_key())
}

/// A lock on a file (`flock`), across processes: a bot's start holds
/// `run/<name>.lock` (`start_lock`) from looking for another terminal of
/// it until it becomes its harness, so of two starting at once the second
/// finds the first; making a bot or a worker holds `run/.new.lock`. Let go
/// when dropped, at `exec` (the file is closed there) and when its process
/// ends.
pub struct Lock(#[allow(dead_code)] std::fs::File);

impl Lock {
    /// The lock of `path` (made `0600`, its folder `0700`); None if another
    /// held it all of `patience`.
    pub fn take(path: &Path, patience: std::time::Duration) -> std::io::Result<Option<Lock>> {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        if let Some(folder) = path.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
        }
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o600).open(path)?;
        let until = std::time::Instant::now() + patience;
        while !crate::daemon::flock(&file, libc::LOCK_EX)? {
            if std::time::Instant::now() >= until {
                return Ok(None);
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Ok(Some(Lock(file)))
    }
}

/// Where bot `name`'s start lock is, in `run`.
pub fn start_lock(run: &Path, name: &str) -> PathBuf {
    run.join(format!("{name}.lock"))
}

/// Where bot `name`'s last start is written down, in `run`: `<terminal>
/// <secs>`, written under its lock before it labels its terminal.
pub fn starting_path(run: &Path, name: &str) -> PathBuf {
    run.join(format!("{name}.starting"))
}

/// A terminal labelled as a bot and at a shell counts as it this long
/// after that bot's start there: its harness is not up yet. After, it is
/// one the harness left (as the daemon waits, `daemon::SLOW_START`).
pub const START_GRACE: i64 = 300;

/// The terminals among `holders` where a bot runs, or is starting: any
/// whose harness says what it is; one at a shell only if `starting`
/// (`starting_path`'s text) says the bot started there under
/// `START_GRACE` ago.
pub fn occupied(holders: &[crate::hc::Holder], starting: Option<&str>, now: i64) -> Vec<String> {
    let fresh = starting.and_then(|s| s.trim().split_once(' ')).filter(|(_, at)| at.parse::<i64>().is_ok_and(|at| now - at < START_GRACE)).map(|(t, _)| t);
    holders.iter().filter(|h| !h.shell || fresh == Some(h.address.as_str())).map(|h| h.address.clone()).collect()
}

/// Whether `cwd` is no other's among `others` (the cwds of the other bots
/// and workers), as given or as resolved.
pub fn alone_in(cwd: &Path, others: &[PathBuf]) -> bool {
    let real = cwd.canonicalize().ok();
    !others.iter().any(|o| o == cwd || (real.is_some() && o.canonicalize().ok() == real))
}

/// The owner's file in a bot's directory in `bots/`.
pub const SOUL: &str = "SOUL.md";
/// The bot's memory, all of it its own: a folder in its directory, whose
/// entry point is `MEMORY.md`.
pub const MEMORY_DIR: &str = "memory";
pub const MEMORY: &str = "MEMORY.md";
/// The owner, as all the bots know them: in Yonder's home, any bot's to change.
pub const USER: &str = "USER.md";

/// Where a bot's memory starts, in its directory `dir`.
pub fn memory_path(dir: &Path) -> PathBuf {
    dir.join(MEMORY_DIR).join(MEMORY)
}

/// The sizes `MEMORY.md` and `USER.md` should stay under (K1): they go
/// into the system prompt at every start. Over one, the bot is asked at
/// its start to trim it itself (`over`); nothing is trimmed for it.
pub const MEMORY_LIMIT: usize = 8 * 1024;
pub const USER_LIMIT: usize = 8 * 1024;

/// For a `file` whose `text` is over `limit`, what the bot is told first:
/// what is too much moves to its topic files, or for `USER.md`, which has
/// none, to its own memory.
pub fn over(file: &str, text: &str, limit: usize) -> Option<String> {
    let moved = if file == USER { "move what is not for every bot into your own memory" } else { "move details into topic files" };
    (text.len() > limit).then(|| {
        format!(
            "Your {file} is {} KiB, over the {} KiB it should stay under. Before anything else this session, trim it yourself: drop what is stale, merge what repeats, {moved}.\n\n",
            text.len().div_ceil(1024),
            limit / 1024
        )
    })
}

/// The marker in the frontmatter of a template Yonder wrote.
pub const MARK: &str = "generated-by: yonder";

/// Where hc reads templates from: `~/.config/herdr-core/templates`
/// (hc 0.1.22 does not look at `XDG_CONFIG_HOME`, as tried).
pub fn templates_dir(user_home: &Path) -> PathBuf {
    user_home.join(".config/herdr-core/templates")
}

/// `s` quoted for sh: whole, whatever it holds.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The shell line a bot's template runs: `exec <yonder> bot exec <name>`
/// (a worker's, `worker exec`), with Yonder's home and keychain service
/// if they are not the defaults (a terminal has hc's environment, not
/// this shell's).
pub fn template_command(yonder: &Path, kind: Kind, name: &str, home: Option<&Path>, service: Option<&str>) -> String {
    let mut line = String::from("exec ");
    if home.is_some() || service.is_some() {
        line.push_str("env ");
        if let Some(home) = home {
            line += &format!("YONDER_HOME={} ", sh_quote(&home.display().to_string()));
        }
        if let Some(service) = service {
            line += &format!("YONDER_KEYCHAIN_SERVICE={} ", sh_quote(service));
        }
    }
    line += &format!("{} {} exec {name}", sh_quote(&yonder.display().to_string()), kind.word());
    line
}

/// A bot's template: frontmatter only (its context comes from
/// `bot exec`, so a run without a task sends nothing, one with a task
/// sends the task alone).
pub fn template(name: &str, description: &str, command: &str) -> String {
    let description = description.replace(['\n', '\r'], " ");
    format!("---\nname: {name}\ndescription: {description}\n{MARK}\ncommand: {command}\n---\n")
}

/// Whether a template's text is one Yonder wrote: its frontmatter has
/// `MARK`. Anything else there is the owner's, never written over.
pub fn ours(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("---\n") else {
        return false;
    };
    rest.lines().take_while(|l| l.trim_end() != "---").any(|l| l.trim_end() == MARK)
}

/// Whether `harness` reads `SOUL.md`, `USER.md` and `MEMORY.md` from the files
/// themselves, again at every new session (`/new`, `/reload`): pi, whose
/// `--append-system-prompt` takes a file, can be given more than once,
/// and is read again when a session is made (pi 1.7.0's source:
/// `cli/args.js`, `core/resource-loader.js`); agy, from the links to them
/// (`AGY_RULES`). The others get them copied into the context as they are
/// at the start.
pub fn reads_files(harness: &str) -> bool {
    matches!(program(harness), "pi" | "agy")
}

/// agy's folders of rules, in a bot's own folder in `run/`, in the order
/// agy reads them: the context, and links to `SOUL.md`, `USER.md` and
/// `MEMORY.md`, each as the folder's `AGENTS.md`.
pub const AGY_RULES: [&str; 4] = ["1-yonder", "2-soul", "3-user", "4-memory"];
const AGY_FILE: &str = "AGENTS.md";

/// Writes `text`, the context of bot `name` running `harness`, to `run`
/// (made `0700`, the file `0600`, anything there before replaced): for
/// agy as its rules in `run/<name>/` (`AGY_RULES`), the three files of
/// `own` linked, and the folder returned; for another harness, to
/// `run/<name>.md`, returned.
pub fn write_context(run: &Path, name: &str, harness: &str, text: &str, own: [&Path; 3]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let folder = |dir: &Path| std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir);
    // Made aside and moved in: two of a bot starting at once (workers)
    // each leave it whole, and neither fails on the other's.
    let aside = |file: &Path| {
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = file.with_file_name(format!(".{name}.{}.{n}", std::process::id()));
        match std::fs::remove_file(&tmp) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(tmp),
        }
    };
    folder(run)?;
    let agy = program(harness) == "agy";
    let (out, file) = if agy {
        let dir = run.join(name);
        for (rules, target) in AGY_RULES[1..].iter().zip(own) {
            let link = dir.join(rules).join(AGY_FILE);
            folder(&dir.join(rules))?;
            let tmp = aside(&link)?;
            std::os::unix::fs::symlink(target, &tmp)?;
            std::fs::rename(&tmp, &link)?;
        }
        folder(&dir.join(AGY_RULES[0]))?;
        (dir.clone(), dir.join(AGY_RULES[0]).join(AGY_FILE))
    } else {
        let file = run.join(format!("{name}.md"));
        (file.clone(), file)
    };
    let tmp = aside(&file)?;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, &file)?;
    Ok(out)
}

/// What comes before `USER.md` and before `MEMORY.md` when the harness
/// reads them itself (`reads_files`): pi takes a text that is not a file
/// as it is, and puts what it is given one after another with a blank line.
pub const USER_HEADING: &str = "## USER.md";
pub const MEMORY_HEADING: &str = "## MEMORY.md";

/// What a bot is told at its start, added to its system prompt: who it
/// is, where its files are, the manual (how to keep them is in it), and what
/// `SOUL.md`, `USER.md` and `MEMORY.md` hold now; for a harness that
/// reads them itself, the manual, then the heading its `SOUL.md`
/// follows (agy, the manual alone). Either way it is told that what it changes is read at its
/// next start (the owner's wording, 2026-11-30), though pi reads them
/// again at a new session too. A worker (`kind`) is told the three are
/// only to read: what it learns goes in its report.
pub fn context(kind: Kind, def: &BotDef, soul: (&Path, &str), user: (&Path, &str), memory: (&Path, &str), manual: &str) -> String {
    let name = &def.name;
    let shown = |text: &str| if text.trim().is_empty() { "(empty)".to_string() } else { text.trim_end().to_string() };
    let folder = memory.0.parent().unwrap_or(memory.0);
    let head = if kind == Kind::Worker {
        format!(
            "# You are {name}\n\n{description}\n\n\
             You are {name}, a worker: one of the owner's agents starts you for one job, and Yonder runs you in an hc terminal. Three files are in your system prompt, all of them only to read:\n\n\
             - SOUL.md ({soul_path}): who you are: your role, how you work, what you will not do. It is the owner's word.\n\
             - USER.md ({user_path}): who the owner is and how they want things done, shared by all the owner's agents.\n\
             - MEMORY.md ({memory_path}): the entry point of what workers like you learned before, the folder {folder}.\n\n\
             Change none of them, nor anything in {folder}: other workers like you may be reading them as you work. What you learn that is worth keeping goes at the end of your report, under \"Worth keeping\", for whoever started you to keep. What follows is what they held when you started.",
            description = def.description,
            soul_path = soul.0.display(),
            user_path = user.0.display(),
            memory_path = memory.0.display(),
            folder = folder.display(),
        )
    } else {
        format!(
        "# You are {name}\n\n{description}\n\n\
         You are {name}, one of the owner's agents, run by Yonder in an hc terminal. Three files are in your system prompt:\n\n\
         - SOUL.md ({soul_path}): who you are: your role, your character, how you work, what you will not do. It is the owner's word: change it only when the owner tells you to; if you think it should change, ask them.\n\
         - USER.md ({user_path}): who the owner is and how they want things done, shared by all the owner's bots. Any of you may change it.\n\
         - MEMORY.md ({memory_path}): the entry point of your memory, the folder {folder}: what you have learned and want to keep. It is yours: change it whenever you see fit.\n\n\
         {user_over}{memory_over}Edit them directly with your own tools. What follows is what they held when you started; what you change is read at your next start at the latest.",
        description = def.description,
        user_over = over(USER, user.1, USER_LIMIT).unwrap_or_default(),
        memory_over = over(MEMORY, memory.1, MEMORY_LIMIT).unwrap_or_default(),
        soul_path = soul.0.display(),
        user_path = user.0.display(),
        memory_path = memory.0.display(),
        folder = folder.display(),
        )
    };
    let text = format!("{head}\n\n---\n\n{}", manual.trim_end());
    match program(&def.harness) {
        "agy" => text,
        "pi" => format!("{text}\n\n---\n\n## SOUL.md"),
        _ => format!("{text}\n\n---\n\n## SOUL.md\n\n{}\n\n{USER_HEADING}\n\n{}\n\n{MEMORY_HEADING}\n\n{}", shown(soul.1), shown(user.1), shown(memory.1)),
    }
}

/// agy's record of what was said, a JSON line each with its `workspace`
/// and `conversationId`, under the home: where the conversation a bot
/// last talked in is found (agy 1.5.22, its interactive mode only).
pub const AGY_HISTORY: &str = ".gemini/antigravity-cli/history.jsonl";

/// A bot started again in the conversation it was started in less than
/// this ago starts afresh: that conversation fails at once.
pub const RESUME_PATIENCE: i64 = 300;

/// The conversation agy last talked in, in one of `cwds` (a bot's own
/// folder: only it works there).
pub fn agy_conversation(history: &str, cwds: &[PathBuf]) -> Option<String> {
    history
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["workspace"].as_str().is_some_and(|w| cwds.iter().any(|c| c.as_os_str() == w)))
        .filter_map(|v| v["conversationId"].as_str().map(str::to_owned))
        .find(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// The conversation a bot that runs alone starts in, `last` again, but
/// not when `marker` (`<secs> <id>`, written at its last start) says it
/// was started in that one under [`RESUME_PATIENCE`] ago; and the marker
/// to write now. One it never goes on with (`skips`) is taken out of
/// `last` before.
pub fn resume(last: Option<String>, marker: Option<&str>, now: i64) -> (Option<String>, String) {
    let failing = |id: &str| {
        marker.and_then(|m| m.trim().split_once(' ')).is_some_and(|(at, was)| was == id && at.parse::<i64>().is_ok_and(|at| now - at < RESUME_PATIENCE))
    };
    match last.filter(|id| !failing(id)) {
        Some(id) => (Some(id.clone()), format!("{now} {id}\n")),
        None => (None, format!("{now} -\n")),
    }
}

/// Where the conversations bot `name` never goes on with are, in `run`
/// (`<name>.skip`, an id a line): those agy had in its folder when whose
/// they were was not known. Apart from `<name>.resume`, which each start
/// writes again.
pub fn skip_path(run: &Path, name: &str) -> PathBuf {
    run.join(format!("{name}.skip"))
}

/// The ids in the skip list at `path` (`skip_path`); none if it is not
/// there. One that cannot be read is an error: never taken for empty.
pub fn skips(path: &Path) -> std::io::Result<Vec<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// `id` added to the skip list at `path`, once; the list written whole.
pub fn skip(path: &Path, id: &str) -> std::io::Result<()> {
    let mut all = skips(path)?;
    if all.iter().any(|s| s == id) {
        return Ok(());
    }
    all.push(id.to_owned());
    write_whole(path, &all.iter().map(|s| format!("{s}\n")).collect::<String>())
}

/// Where who last ran agy through Yonder in folder `here` is written
/// (`bot:<name>` or `worker:<name>`), in `run`: one file a folder, by the
/// hash of its resolved path. agy's history says only the folder of a
/// conversation, not whose it is.
pub fn agy_owner_path(run: &Path, here: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    use std::os::unix::ffi::OsStrExt;
    let real = here.canonicalize().unwrap_or_else(|_| here.to_owned());
    let hash = Sha256::digest(real.as_os_str().as_bytes());
    let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    run.join(format!("agy-{hex}.owner"))
}

/// A folder's agy owner (`agy_owner_path`) being read and written: its
/// lock (`<file>.owner.lock`) held till `set`. The file's first line says
/// `<who> <gen>`: `bot:<name>`, `worker:<name>` or `unknown` (whose the
/// last conversation there is is not known), and how many times it was
/// written, each one more; then a line `skip <id>` for each conversation
/// any bot taking the folder skips first (one a skip list did not take:
/// kept, as each bot's list is its own), and a line `path <path>` for each
/// path the last start knew the folder by (as given, and resolved): agy's
/// history knows a folder by any of them. Beside it, `<hash>.live`: a
/// [`Run`] a line for each start of agy there that may still run.
pub struct Owning {
    path: PathBuf,
    lock: PathBuf,
    live: PathBuf,
    before: Option<String>,
    live_before: Option<String>,
    _held: Lock,
}

/// A folder's agy owner as one start wrote it: what was there before (as
/// it was, or none), what it wrote, and its line in `.live`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerChange {
    pub path: PathBuf,
    pub lock: PathBuf,
    pub live: PathBuf,
    pub before: Option<String>,
    pub wrote: String,
    pub running: String,
}

/// A start of agy in a folder, as its `.live` has it: `<terminal> <who>
/// <secs> <id>`, `who` being `bot:<name>` or `worker:<name>`, `id` this
/// start's own (`Run::new_id`): no other start is it, though in the same
/// terminal, as the same one, that second. An old or broken line: what is
/// there, time 0, id "".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub terminal: String,
    pub who: String,
    pub at: i64,
    pub id: String,
}

impl Run {
    fn line(&self) -> String {
        format!("{} {} {} {}", self.terminal, self.who, self.at, self.id)
    }

    /// An id for a start: its process and the clock, to the nanosecond.
    pub fn new_id() -> String {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        format!("{}-{nanos}", std::process::id())
    }

    /// Whether it may still run agy, as `holders` (the live terminals
    /// labelled as it was: `hc::HcBots::holders`) say at `now`: its
    /// terminal among them, its harness up there, or at a shell under
    /// [`START_GRACE`] after it started (not up yet).
    pub fn may_run(&self, holders: &[crate::hc::Holder], now: i64) -> bool {
        holders.iter().any(|h| h.address == self.terminal && (!h.shell || now - self.at < START_GRACE))
    }
}

/// Who and which time an owner file's first line says (an old one, who
/// alone: time 0).
pub fn parse_owner(text: &str) -> (&str, u64) {
    let text = text.lines().next().unwrap_or("").trim();
    match text.rsplit_once(' ').map(|(who, time)| (who, time.parse::<u64>())) {
        Some((who, Ok(time))) => (who, time),
        _ => (text, 0),
    }
}

/// The conversations an owner file says to skip before taking the folder.
pub fn owner_skips(text: &str) -> Vec<String> {
    text.lines().skip(1).filter_map(|l| l.trim().strip_prefix("skip ")).map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned).collect()
}

/// The paths an owner file says the folder was known by.
pub fn owner_paths(text: &str) -> Vec<String> {
    text.lines().skip(1).filter_map(|l| l.strip_prefix("path ")).filter(|p| !p.is_empty()).map(str::to_owned).collect()
}

/// An owner file's text: `who`, `time`, then the ids to skip and the
/// paths, once each (a path with a line break in it is not written: it is
/// never found again).
fn owner_text(who: &str, time: u64, skips: &[String], paths: &[String]) -> String {
    let mut text = format!("{who} {time}\n");
    let mut seen = std::collections::BTreeSet::new();
    for id in skips.iter().filter(|id| seen.insert(format!("skip {id}"))) {
        text.push_str(&format!("skip {id}\n"));
    }
    for p in paths.iter().filter(|p| !p.contains(['\n', '\r']) && seen.insert(format!("path {p}"))) {
        text.push_str(&format!("path {p}\n"));
    }
    text
}

/// `paths` as an owner file has them.
pub fn path_strings(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.to_string_lossy().into_owned()).collect()
}

/// The label of whoever ran agy (`bot:<name>`, `worker:<name>`), as its
/// terminal has it while it runs there.
pub fn runner_label(who: &str) -> Option<String> {
    Kind::ALL.into_iter().find_map(|k| who.strip_prefix(k.word()).and_then(|r| r.strip_prefix(':')).filter(|n| !n.is_empty()).map(|n| label_of(k, n)))
}

/// What hc said of each label: its live terminals (`hc::HcBots::holders`)
/// or why that is not known, and when (secs) it was asked.
pub type Asked = std::collections::BTreeMap<String, (Result<Vec<crate::hc::Holder>, String>, i64)>;

/// Of the starts of agy a folder's `.live` lists (`runs`, under its lock),
/// those that may still run, and why that is not known of some, if so.
/// None in `terminal` (what ran there is gone: a start runs in it now).
/// What hc said (`asked`, before the lock) holds only for the starts in
/// `seen` (`.live` then), as of when it said it; a start written since
/// runs. One whose who is not read: not known, and not kept.
pub fn still_running(runs: Vec<Run>, seen: &[Run], asked: &Asked, terminal: &str) -> (Vec<Run>, Option<String>) {
    let (mut running, mut unsure) = (Vec::new(), None);
    for r in runs.into_iter().filter(|r| r.terminal != terminal) {
        let Some(label) = runner_label(&r.who) else {
            unsure.get_or_insert(format!("{} ran agy as {:?}", r.terminal, r.who));
            continue;
        };
        match asked.get(&label).filter(|_| seen.contains(&r)) {
            Some((Ok(holders), at)) if !r.may_run(holders, *at) => {}
            Some((Ok(_), _)) | None => running.push(r),
            Some((Err(e), _)) => {
                unsure.get_or_insert(e.clone());
                running.push(r);
            }
        }
    }
    (running, unsure)
}

/// The starts of agy a `.live` file lists.
pub fn parse_live(text: &str) -> Vec<Run> {
    text.lines()
        .filter_map(|l| {
            let mut words = l.split_whitespace();
            let terminal = words.next()?.to_owned();
            let who = words.next().unwrap_or("").to_owned();
            let at = words.next().and_then(|a| a.parse().ok()).unwrap_or(0);
            Some(Run { terminal, who, at, id: words.next().unwrap_or("").to_owned() })
        })
        .collect()
}

fn read_or_none(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// `lines` written to `path` whole, or the file removed when none.
fn write_lines(path: &Path, lines: &[String]) -> std::io::Result<()> {
    if lines.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    write_whole(path, &lines.iter().map(|l| format!("{l}\n")).collect::<String>())
}

/// Where a folder's owner file's lock is.
fn owner_lock(path: &Path) -> PathBuf {
    path.with_extension("owner.lock")
}

impl Owning {
    /// Folder owner file `path`, locked; None if another held its lock
    /// all of `patience`. One that cannot be read is an error.
    pub fn take(path: &Path, patience: std::time::Duration) -> std::io::Result<Option<Owning>> {
        let lock = owner_lock(path);
        let live = path.with_extension("live");
        let Some(held) = Lock::take(&lock, patience)? else { return Ok(None) };
        let before = read_or_none(path)?;
        let live_before = read_or_none(&live)?;
        Ok(Some(Owning { path: path.to_owned(), lock, live, before, live_before, _held: held }))
    }

    /// Who it says now, if anyone.
    pub fn who(&self) -> Option<&str> {
        self.before.as_deref().map(|b| parse_owner(b).0).filter(|w| !w.is_empty())
    }

    /// The conversations it says to skip before taking the folder.
    pub fn skips(&self) -> Vec<String> {
        self.before.as_deref().map(owner_skips).unwrap_or_default()
    }

    /// The paths it says the folder was known by.
    pub fn paths(&self) -> Vec<String> {
        self.before.as_deref().map(owner_paths).unwrap_or_default()
    }

    /// The starts of agy in the folder that may still run: terminal, who.
    pub fn running(&self) -> Vec<Run> {
        self.live_before.as_deref().map(parse_live).unwrap_or_default()
    }

    /// `who` written, one time more than before, with `skips` and `paths`; `.live`
    /// written as `running` and this start, `me`. The lock let go. `.live`
    /// is as it was if the owner is not written; if it cannot be put back,
    /// the error says so too.
    pub fn set(self, who: &str, skips: &[String], paths: &[String], running: &[Run], me: &Run) -> std::io::Result<OwnerChange> {
        let time = self.before.as_deref().map_or(0, |b| parse_owner(b).1) + 1;
        let wrote = owner_text(who, time, skips, paths);
        let mut lines: Vec<String> = running.iter().filter(|r| r.terminal != me.terminal).map(Run::line).collect();
        lines.push(me.line());
        write_lines(&self.live, &lines)?;
        if let Err(e) = write_whole(&self.path, &wrote) {
            let back = match &self.live_before {
                Some(text) => write_whole(&self.live, text),
                None => std::fs::remove_file(&self.live),
            };
            return Err(match back {
                Ok(()) => e,
                Err(b) => std::io::Error::new(e.kind(), format!("{e}; and {} not put back: {b}", self.live.display())),
            });
        }
        Ok(OwnerChange { path: self.path.clone(), lock: self.lock.clone(), live: self.live.clone(), before: self.before.clone(), wrote, running: me.line() })
    }
}

/// `change` undone: its line in `.live` taken out; the folder's owner as
/// it was (none if none was) with the ids it said to skip kept, only if
/// the file still says what it wrote, that time too: whether it did. A
/// file not read is an error, not another's.
pub fn unown(change: &OwnerChange, patience: std::time::Duration) -> std::io::Result<bool> {
    let held = || std::io::Error::other(format!("{}: held by another start", change.lock.display()));
    let _held = Lock::take(&change.lock, patience)?.ok_or_else(held)?;
    if let Some(text) = read_or_none(&change.live)? {
        let lines: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty() && *l != change.running).map(str::to_owned).collect();
        write_lines(&change.live, &lines)?;
    }
    if read_or_none(&change.path)?.as_deref() != Some(change.wrote.as_str()) {
        return Ok(false);
    }
    let had = change.before.as_deref().map(owner_skips).unwrap_or_default();
    let more: Vec<String> = owner_skips(&change.wrote).into_iter().filter(|id| !had.contains(id)).collect();
    match (&change.before, more.is_empty()) {
        (Some(before), true) => write_whole(&change.path, before)?,
        (None, true) => std::fs::remove_file(&change.path)?,
        (before, false) => {
            let (who, time) = before.as_deref().map_or(("unknown", 0), parse_owner);
            let paths = before.as_deref().map(owner_paths).unwrap_or_default();
            write_whole(&change.path, &owner_text(who, time, &[had, more].concat(), &paths))?
        }
    }
    Ok(true)
}

/// Writes `text` to `path` whole or not at all: to a file beside it, then
/// renamed over it.
pub fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let beside = path.with_extension(format!("new.{}", std::process::id()));
    std::fs::write(&beside, text)?;
    std::fs::rename(&beside, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&beside);
    })
}

/// The program name of `harness`: `pi` for `/opt/bin/pi`.
pub fn program(harness: &str) -> &str {
    Path::new(harness).file_name().and_then(|n| n.to_str()).unwrap_or(harness)
}

/// The arguments that give `harness` its `model`: `codex -m <model>`,
/// `pi --model <model>`, `claude --model <model>`. For another harness,
/// none and a warning to give.
pub fn model_args(harness: &str, model: Option<&str>) -> (Vec<String>, Option<String>) {
    let Some(model) = model.filter(|m| !m.is_empty()) else {
        return (Vec::new(), None);
    };
    let flag = match program(harness) {
        "codex" => "-m",
        "pi" | "claude" | "agy" => "--model",
        _ => return (Vec::new(), Some(format!("harness {harness} is not known to take a model; model {model} is not passed"))),
    };
    (vec![flag.into(), model.into()], None)
}

/// The arguments that add the context (written at `file`, holding `text`,
/// by `write_context`) to `harness`'s system prompt, and for pi the bot's
/// `SOUL.md`, `USER.md` and `MEMORY.md` (`own`) after it, the last two
/// each after its heading; for agy, its folders of rules, and its cwd
/// (`trusted`) trusted; for another harness, none and a warning.
pub fn context_args(harness: &str, file: &Path, text: &str, own: [&Path; 3], trusted: &[PathBuf]) -> (Vec<String>, Option<String>) {
    let file = file.display().to_string();
    match program(harness) {
        "pi" => {
            let [soul, user, memory] = own.map(|p| p.display().to_string());
            let parts = [file, soul, USER_HEADING.into(), user, MEMORY_HEADING.into(), memory];
            (parts.into_iter().flat_map(|p| ["--append-system-prompt".to_string(), p]).collect(), None)
        }
        "claude" => (vec!["--append-system-prompt-file".into(), file], None),
        "codex" => (vec!["-c".into(), format!("developer_instructions={}", crate::bot::toml_string(text))], None),
        "agy" => {
            let mut args: Vec<String> = AGY_RULES.iter().flat_map(|r| ["--add-dir".to_string(), Path::new(&file).join(r).display().to_string()]).collect();
            args.extend(["--settings".into(), serde_json::json!({ "trustedWorkspaces": trusted.iter().map(|p| p.display().to_string()).collect::<Vec<_>>() }).to_string()]);
            (args, None)
        }
        _ => (Vec::new(), Some(format!("harness {harness} is not known to take a system prompt; it starts without its SOUL.md, USER.md and MEMORY.md"))),
    }
}

/// For each harness, the flag that gives it every permission, and the
/// flags in a bot's args that say how it asks instead (codex-cli 0.172.0,
/// Claude Code 2.1.323, agy 1.5.22 `--help`).
pub const PERMISSIONS: [(&str, &str, &[&str]); 3] = [
    ("codex", "--dangerously-bypass-approvals-and-sandbox", &["-a", "--ask-for-approval", "-s", "--sandbox", "--approve-for-me"]),
    ("claude", "--dangerously-skip-permissions", &["--permission-mode"]),
    ("agy", "--dangerously-skip-permissions", &["--mode"]),
];

/// What codex starts with, each unless a bot's args have it: no daemon
/// under hc; its hooks run without the trust it asks for when they are
/// new or changed; its own memories off; no offer to update it at the
/// start (codex-cli 0.172.0, as tried: each of the two asks stops a
/// start with nobody at the terminal).
pub const CODEX_FLAGS: [&str; 2] = ["--no-daemon", "--dangerously-bypass-hook-trust"];
pub const CODEX_CONFIG: [&str; 2] = ["features.memories=false", "check_for_update_on_startup=false"];

/// The harness; for codex `CODEX_FLAGS`; every permission
/// (`PERMISSIONS`); for codex `CODEX_CONFIG`; its model's arguments,
/// its context's, then its own `args`; and warnings.
pub fn harness_argv(def: &BotDef, file: &Path, text: &str, own: [&Path; 3], trusted: &[PathBuf]) -> (Vec<String>, Vec<String>) {
    let (model, w1) = model_args(&def.harness, def.model.as_deref());
    let (context, w2) = context_args(&def.harness, file, text, own, trusted);
    let mut argv = vec![def.harness.clone()];
    let has = |flag: &str| def.args.iter().any(|a| a == flag || a.starts_with(&format!("{flag}=")));
    let program = program(&def.harness);
    if program == "codex" {
        argv.extend(CODEX_FLAGS.iter().filter(|f| !has(f)).map(|f| f.to_string()));
    }
    if let Some((_, all, instead)) = PERMISSIONS.iter().find(|(p, ..)| *p == program)
        && !has(all)
        && !instead.iter().any(|f| has(f))
    {
        argv.push(all.to_string());
    }
    if program == "codex" {
        for setting in CODEX_CONFIG {
            let key = setting.split_once('=').map_or(setting, |(k, _)| k);
            if !def.args.iter().any(|a| a.starts_with(&format!("{key}="))) {
                argv.extend(["-c".into(), setting.into()]);
            }
        }
    }
    argv.extend(model);
    argv.extend(context);
    argv.extend(def.args.iter().cloned());
    (argv, w1.into_iter().chain(w2).collect())
}

/// Runs its arguments as a program in the login shell (`$SHELL`, else
/// `/bin/sh`, with `-l -i`), so the harness is found where the user's
/// shell finds it: hc's terminals have the core's short PATH. The
/// program and each argument stay arguments of their own, never pasted
/// into the script. A shell that does not take `-c '...' name args`
/// like sh (fish) does not work.
pub const LOGIN_EXEC: &str = r#"exec "${SHELL:-/bin/sh}" -lic 'exec "$@"' yonder-bot "$@""#;

/// `argv`, run through `LOGIN_EXEC`.
pub fn login_exec<S: Into<OsString>>(argv: Vec<S>) -> Vec<OsString> {
    let mut wrapped: Vec<OsString> = ["/bin/sh", "-c", LOGIN_EXEC, "yonder-bot"].map(OsString::from).into();
    wrapped.extend(argv.into_iter().map(Into::into));
    wrapped
}

/// Whether `program` is an executable file in a folder of `path` (a
/// PATH's value).
pub fn on_path(program: &str, path: Option<&OsStr>) -> bool {
    path.is_some_and(|p| std::env::split_paths(p).any(|dir| executable(&dir.join(program))))
}

fn executable(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Where hc is installed when it is not on PATH (an hc terminal has the
/// core's short PATH): `~/.local/bin/hc` (`home`), as herdc-ssh looks for
/// herdr-core, else Homebrew's. Not the login shell's `command -v`: an
/// interactive shell started in a process group of its own in a terminal
/// stops there (seen in a real hc terminal: nothing within 10 s).
pub fn installed_hc(home: Option<&OsStr>) -> Option<PathBuf> {
    let home = home.filter(|h| !h.is_empty()).map(|h| Path::new(h).join(".local/bin/hc"));
    home.into_iter().chain([PathBuf::from("/opt/homebrew/bin/hc")]).find(|p| executable(p))
}

/// `hc exec`'s startup check, in the same login shell as `LOGIN_EXEC`:
/// exits 11 if its argument is not a program the login shell finds.
const LOGIN_CHECK: &str = r#""${SHELL:-/bin/sh}" -lic 'command -v "$1" > /dev/null 2>&1' yonder-bot "$1" || exit 11"#;

/// Where a bot works: its `cwd`, `~/` from `home`. None without one: it
/// works where its terminal starts.
pub fn cwd(def: &BotDef, home: Option<&OsString>) -> Result<Option<PathBuf>, String> {
    let Some(cwd) = def.cwd.as_deref() else {
        return Ok(None);
    };
    match cwd.strip_prefix("~/") {
        Some(rest) => {
            let home = home.filter(|h| !h.is_empty()).ok_or("cwd is under ~/, and HOME is not set")?;
            Ok(Some(Path::new(home).join(rest)))
        }
        None => Ok(Some(PathBuf::from(cwd))),
    }
}

/// What starting `def` needs beyond its definition: its cwd is a
/// directory, and its harness is one the login shell finds (as `LOGIN_EXEC` will run it, in one `hc exec`). What is
/// wrong, one a line.
pub fn check_live(def: &BotDef, home: Option<&OsString>, hc: &HcBots) -> Vec<String> {
    let mut wrong = Vec::new();
    if def.harness.starts_with('-') {
        return vec![format!("harness {:?} cannot start with -", def.harness)];
    }
    match cwd(def, home) {
        Ok(Some(cwd)) if !cwd.is_dir() => wrong.push(format!("cwd {} is not a directory here", cwd.display())),
        Ok(_) => {}
        Err(e) => wrong.push(e),
    }
    let argv: Vec<String> = ["/bin/sh", "-c", LOGIN_CHECK, "yonder-bot", &def.harness].map(String::from).into();
    match hc.check(&argv) {
        Ok(()) => {}
        Err(CheckFail::Harness) => wrong.push(format!("harness {} is not found here (in PATH, or an executable absolute path)", def.harness)),
        Err(CheckFail::Failed(why)) => wrong.push(format!("the check here failed: {why}")),
        Err(CheckFail::Cwd) => wrong.push("the check here failed: no directory to run in".into()),
    }
    wrong
}

/// What to do when codex, started in `def`'s cwd, would stop to ask
/// whether to trust the git repository the cwd is in: codex asks for the
/// repository's root and keeps the answer in its config.toml
/// (`[projects."<root>"] trust_level = "trusted"`); a trusted folder
/// above the root does not count, nor the same given with `-c` at the
/// start (codex 0.172.0, tried 2026-12-04). None for another harness, a
/// cwd in no repository, or a root trusted.
pub fn codex_asks_trust(def: &BotDef, home: Option<&OsString>, codex_home: Option<&OsString>) -> Option<String> {
    if program(&def.harness) != "codex" {
        return None;
    }
    let cwd = cwd(def, home).ok()??;
    let out = std::process::Command::new("git").arg("-C").arg(&cwd).args(["rev-parse", "--show-toplevel"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let root = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let config = match codex_home.filter(|h| !h.is_empty()) {
        Some(h) => PathBuf::from(h).join("config.toml"),
        None => Path::new(home.filter(|h| !h.is_empty())?).join(".codex/config.toml"),
    };
    let trusted = std::fs::read_to_string(&config)
        .ok()
        .and_then(|t| toml::from_str::<toml::Table>(&t).ok())
        .is_some_and(|t| t.get("projects").and_then(|p| p.get(&root)).and_then(|p| p.get("trust_level")).and_then(|l| l.as_str()) == Some("trusted"));
    (!trusted).then(|| {
        format!(
            "codex will stop to ask whether to trust {root}, the git repository its cwd is in; answer it once, or add [projects.\"{root}\"] trust_level = \"trusted\" to {}",
            config.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codex's question is foreseen only for a codex in a git repository
    /// whose root its config does not trust.
    #[test]
    fn codex_asking_to_trust_a_repository_is_foreseen() {
        let dir = crate::test_dir("codex-trust");
        let repo = dir.join("home");
        std::fs::create_dir_all(repo.join("bots/ops")).unwrap();
        assert!(std::process::Command::new("git").arg("-C").arg(&repo).args(["init", "-q"]).status().unwrap().success());
        let root = String::from_utf8(std::process::Command::new("git").arg("-C").arg(&repo).args(["rev-parse", "--show-toplevel"]).output().unwrap().stdout).unwrap().trim().to_string();
        let codex_home = OsString::from(dir.join("codex"));
        std::fs::create_dir_all(dir.join("codex")).unwrap();
        let at = |harness: &str, cwd: &Path| BotDef { cwd: Some(cwd.display().to_string()), ..def(harness) };
        let asks = |d: &BotDef| codex_asks_trust(d, None, Some(&codex_home));
        let said = asks(&at("codex", &repo.join("bots/ops"))).unwrap();
        assert!(said.starts_with(&format!("codex will stop to ask whether to trust {root},")), "{said}");
        assert_eq!(asks(&at("pi", &repo.join("bots/ops"))), None);
        std::fs::create_dir_all(dir.join("plain")).unwrap();
        assert_eq!(asks(&at("/opt/bin/codex", &dir.join("plain"))), None);
        std::fs::write(dir.join("codex/config.toml"), format!("[projects.\"{}\"]\ntrust_level = \"trusted\"\n", dir.display())).unwrap();
        assert!(asks(&at("codex", &repo.join("bots/ops"))).is_some(), "a folder above the root does not count");
        std::fs::write(dir.join("codex/config.toml"), format!("[projects.\"{root}\"]\ntrust_level = \"trusted\"\n")).unwrap();
        assert_eq!(asks(&at("codex", &repo.join("bots/ops"))), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn def(harness: &str) -> BotDef {
        BotDef {
            name: "ops".into(),
            description: "homelab ops".into(),
            cwd: Some("~/bots/ops".into()),
            harness: harness.into(),
            model: None,
            args: vec!["--x".into()],
            env: vec![],
            keep: false,
        }
    }

    #[test]
    fn each_harness_gets_its_context_its_own_way() {
        let file = Path::new("/tmp/example/run/ops.md");
        let own = [Path::new("/tmp/example/bots/ops/SOUL.md"), Path::new("/tmp/example/USER.md"), Path::new("/tmp/example/bots/ops/memory/MEMORY.md")];
        let text = "say \"hi\"\nthen \\ stop";
        let harness_argv = |def: &BotDef, file, text| harness_argv(def, file, text, own, &[PathBuf::from("/tmp/example/bots/ops")]);
        assert_eq!(
            harness_argv(&def("pi"), file, text).0,
            [
                "pi",
                "--append-system-prompt",
                "/tmp/example/run/ops.md",
                "--append-system-prompt",
                "/tmp/example/bots/ops/SOUL.md",
                "--append-system-prompt",
                "## USER.md",
                "--append-system-prompt",
                "/tmp/example/USER.md",
                "--append-system-prompt",
                "## MEMORY.md",
                "--append-system-prompt",
                "/tmp/example/bots/ops/memory/MEMORY.md",
                "--x"
            ]
        );
        assert_eq!(
            harness_argv(&def("/opt/bin/claude"), file, text).0,
            ["/opt/bin/claude", "--dangerously-skip-permissions", "--append-system-prompt-file", "/tmp/example/run/ops.md", "--x"]
        );
        let mut codex = def("codex");
        codex.model = Some("m-1".into());
        let (argv, warnings) = harness_argv(&codex, file, text);
        assert_eq!(
            argv,
            [
                "codex",
                "--no-daemon",
                "--dangerously-bypass-hook-trust",
                "--dangerously-bypass-approvals-and-sandbox",
                "-c",
                "features.memories=false",
                "-c",
                "check_for_update_on_startup=false",
                "-m",
                "m-1",
                "-c",
                "developer_instructions=\"say \\\"hi\\\"\\u000Athen \\\\ stop\"",
                "--x"
            ]
        );
        assert!(warnings.is_empty());
        // What its args say already, or say instead, is not added.
        codex.args = vec!["--no-daemon".into(), "-a".into(), "on-request".into(), "-c".into(), "features.memories=true".into()];
        let argv = harness_argv(&codex, file, text).0;
        assert_eq!(argv.iter().filter(|a| *a == "--no-daemon").count(), 1);
        assert!(!argv.iter().any(|a| a.starts_with("--dangerously-bypass-approvals") || a == "features.memories=false"), "{argv:?}");
        assert!(argv.iter().any(|a| a == "--dangerously-bypass-hook-trust") && argv.iter().any(|a| a == "check_for_update_on_startup=false"), "{argv:?}");
        let mut claude = def("claude");
        claude.args = vec!["--permission-mode=plan".into()];
        assert!(!harness_argv(&claude, file, text).0.iter().any(|a| a.starts_with("--dangerously")));
        let mut other = def("/bin/sh");
        other.model = Some("m-1".into());
        let (argv, warnings) = harness_argv(&other, file, text);
        assert_eq!(argv, ["/bin/sh", "--x"]);
        assert_eq!(warnings.len(), 2);
        let mut agy = def("agy");
        agy.model = Some("flash".into());
        let rules = Path::new("/tmp/example/run/ops");
        let (argv, warnings) = harness_argv(&agy, rules, text);
        let mut want: Vec<String> = ["agy", "--dangerously-skip-permissions", "--model", "flash"].map(String::from).into();
        for r in ["1-yonder", "2-soul", "3-user", "4-memory"] {
            want.extend(["--add-dir".into(), format!("/tmp/example/run/ops/{r}")]);
        }
        want.extend([r#"--settings"#, r#"{"trustedWorkspaces":["/tmp/example/bots/ops"]}"#, "--x"].map(String::from));
        assert_eq!(argv, want);
        assert!(warnings.is_empty());
        agy.args = vec!["--mode=plan".into()];
        assert!(!harness_argv(&agy, rules, text).0.iter().any(|a| a == "--dangerously-skip-permissions"));
    }

    /// agy's rules: the context, and links to the three files, each a
    /// folder's AGENTS.md; written again over what was there.
    #[test]
    fn agy_gets_its_context_and_links_to_its_files() {
        let dir = crate::test_dir("exec-agy-rules");
        let (soul, user, memory) = (dir.join("SOUL.md"), dir.join("USER.md"), dir.join("MEMORY.md"));
        let run = dir.join("run");
        for _ in 0..2 {
            assert_eq!(write_context(&run, "ops", "agy", "who", [&soul, &user, &memory]).unwrap(), run.join("ops"));
        }
        assert_eq!(std::fs::read_to_string(run.join("ops/1-yonder/AGENTS.md")).unwrap(), "who");
        for (r, f) in [("2-soul", &soul), ("3-user", &user), ("4-memory", &memory)] {
            assert_eq!(&std::fs::read_link(run.join("ops").join(r).join("AGENTS.md")).unwrap(), f);
        }
        assert_eq!(write_context(&run, "ops", "pi", "who", [&soul, &user, &memory]).unwrap(), run.join("ops.md"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn agy_s_last_conversation_in_the_bot_s_folder_is_found() {
        let history = [
            r#"{"display":"a","workspace":"/tmp/example/bots/nova","conversationId":"c-1"}"#,
            r#"{"display":"b","workspace":"/tmp/example/other","conversationId":"c-2"}"#,
            r#"{"display":"c","workspace":"/tmp/example/real/nova","conversationId":"c-3"}"#,
            "not json",
            r#"{"display":"d","workspace":"/tmp/example/other","conversationId":"c-4"}"#,
        ]
        .join("\n");
        let nova = |cwds: &[&str]| agy_conversation(&history, &cwds.iter().map(PathBuf::from).collect::<Vec<_>>());
        assert_eq!(nova(&["/tmp/example/bots/nova"]).as_deref(), Some("c-1"));
        assert_eq!(nova(&["/tmp/example/bots/nova", "/tmp/example/real/nova"]).as_deref(), Some("c-3"));
        assert_eq!(nova(&["/tmp/example/ops"]), None);
        assert_eq!(agy_conversation(r#"{"workspace":"/w","conversationId":"x; rm -rf"}"#, &[PathBuf::from("/w")]), None);
    }

    #[test]
    fn a_conversation_that_fails_at_once_is_left() {
        let last = || Some("c-1".to_string());
        assert_eq!(resume(last(), None, 1000), (Some("c-1".into()), "1000 c-1\n".into()));
        // Started in it a minute ago and here again: it failed.
        assert_eq!(resume(last(), Some("940 c-1\n"), 1000), (None, "1000 -\n".into()));
        // Long ago, or another one: again.
        assert_eq!(resume(last(), Some("100 c-1"), 1000).0.as_deref(), Some("c-1"));
        assert_eq!(resume(last(), Some("990 c-0"), 1000).0.as_deref(), Some("c-1"));
        assert_eq!(resume(None, Some("990 c-0"), 1000), (None, "1000 -\n".into()));
    }

    /// The skip list is its own file: kept whatever a start writes to
    /// `.resume`, each id once; one not read is an error, not empty.
    #[test]
    fn a_skipped_conversation_stays_skipped() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir("exec-skips");
        let path = skip_path(&dir, "trainer");
        assert_eq!(path, dir.join("trainer.skip"));
        assert!(skips(&path).unwrap().is_empty());
        skip(&path, "c-10").unwrap();
        skip(&path, "c-12").unwrap();
        skip(&path, "c-10").unwrap();
        assert_eq!(skips(&path).unwrap(), ["c-10", "c-12"]);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read_to_string(&path).is_err() {
            assert!(skips(&path).is_err());
            assert!(skip(&path, "c-13").is_err());
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(skips(&path).unwrap(), ["c-10", "c-12"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Workers of one bot starting at once each write it whole, and none
    /// fails on another's.
    #[test]
    fn two_of_a_bot_starting_at_once_both_start() {
        let dir = crate::test_dir("exec-at-once");
        let (soul, user, memory) = (dir.join("SOUL.md"), dir.join("USER.md"), dir.join("MEMORY.md"));
        let run = dir.join("run");
        let text = "who\n".repeat(20_000);
        std::thread::scope(|s| {
            let started: Vec<_> = (0..8).map(|_| s.spawn(|| write_context(&run, "ops", "pi", &text, [&soul, &user, &memory]))).collect();
            for one in started {
                assert_eq!(one.join().unwrap().unwrap(), run.join("ops.md"));
            }
        });
        assert_eq!(std::fs::read_to_string(run.join("ops.md")).unwrap(), text);
        assert_eq!(std::fs::read_dir(&run).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    const SOUL_AT: &str = "/tmp/example/bots/ops/SOUL.md";
    const USER_AT: &str = "/tmp/example/USER.md";
    const MEMORY_AT: &str = "/tmp/example/bots/ops/memory/MEMORY.md";

    fn of<'a>(d: &BotDef, soul: &'a str, user: &'a str, memory: &'a str, manual: &str) -> String {
        context(Kind::Bot, d, (Path::new(SOUL_AT), soul), (Path::new(USER_AT), user), (Path::new(MEMORY_AT), memory), manual)
    }

    #[test]
    fn the_context_says_who_it_is_and_where_its_files_are() {
        let text = of(&def("codex"), "I keep the homelab up.\n", "Answers in short lines.\n", "", "# Manual\n");
        assert!(text.starts_with("# You are ops\n\nhomelab ops\n\n"));
        assert!(text.contains(&format!("SOUL.md ({SOUL_AT})")) && text.contains(&format!("USER.md ({USER_AT})")), "{text}");
        assert!(text.contains(&format!("MEMORY.md ({MEMORY_AT}): the entry point of your memory, the folder /tmp/example/bots/ops/memory")), "{text}");
        assert!(text.contains("read at your next start at the latest"));
        assert!(
            text.ends_with("\n\n---\n\n# Manual\n\n---\n\n## SOUL.md\n\nI keep the homelab up.\n\n## USER.md\n\nAnswers in short lines.\n\n## MEMORY.md\n\n(empty)"),
            "{text}"
        );
        // pi reads the three files itself: they are not copied, and SOUL.md
        // follows the heading the context ends with.
        let text = of(&def("pi"), "I keep the homelab up.\n", "Answers in short lines.\n", "", "# Manual\n");
        assert!(text.contains(&format!("SOUL.md ({SOUL_AT})")) && text.contains("read at your next start at the latest"), "{text}");
        assert!(!text.contains("I keep the homelab up") && !text.contains("Answers in short") && !text.contains("## MEMORY.md"), "{text}");
        assert!(text.ends_with("\n\n---\n\n# Manual\n\n---\n\n## SOUL.md"), "{text}");
        assert!(!text.contains("trim it yourself"));
        // agy reads them from links of their own: the manual ends it.
        let text = of(&def("agy"), "I keep the homelab up.\n", "", "", "# Manual\n");
        assert!(text.ends_with("\n\n---\n\n# Manual") && !text.contains("I keep the homelab up"), "{text}");
    }

    /// A worker is told its three files are only to read, and that what it
    /// learns goes in its report; it is never asked to trim them.
    #[test]
    fn a_worker_reads_its_files_and_reports_what_it_learned() {
        let big = "x".repeat(MEMORY_LIMIT + 1);
        for harness in ["codex", "pi", "agy"] {
            let text = context(Kind::Worker, &def(harness), (Path::new(SOUL_AT), "I look.\n"), (Path::new(USER_AT), &big), (Path::new(MEMORY_AT), &big), "# Manual\n");
            assert!(text.starts_with("# You are ops\n\nhomelab ops\n\nYou are ops, a worker: "), "{text}");
            assert!(text.contains("all of them only to read") && text.contains("Change none of them, nor anything in /tmp/example/bots/ops/memory"), "{text}");
            assert!(text.contains("under \"Worth keeping\""), "{text}");
            assert!(!text.contains("It is yours") && !text.contains("Any of you may change it") && !text.contains("trim it yourself"), "{text}");
            assert!(text.contains("\n\n---\n\n# Manual"), "{text}");
        }
        let codex = context(Kind::Worker, &def("codex"), (Path::new(SOUL_AT), "I look.\n"), (Path::new(USER_AT), ""), (Path::new(MEMORY_AT), ""), "# Manual\n");
        assert!(codex.ends_with("## SOUL.md\n\nI look.\n\n## USER.md\n\n(empty)\n\n## MEMORY.md\n\n(empty)"), "{codex}");
    }

    /// Of two starts of a bot at once, the second waits for the first.
    #[test]
    fn a_bot_s_start_lock_is_one_at_a_time() {
        let dir = crate::test_dir("exec-start-lock");
        let run = dir.join("run");
        let wait = std::time::Duration::from_millis(100);
        let first = Lock::take(&start_lock(&run, "ops"), wait).unwrap().unwrap();
        assert!(Lock::take(&start_lock(&run, "ops"), wait).unwrap().is_none());
        assert!(Lock::take(&start_lock(&run, "nova"), wait).unwrap().is_some());
        drop(first);
        assert!(Lock::take(&start_lock(&run, "ops"), wait).unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A terminal of the bot at a shell is it while it starts there, and
    /// not long after; one whose harness says what it is always is.
    #[test]
    fn a_bot_starting_at_a_shell_holds_its_name() {
        use crate::hc::Holder;
        let holders = [Holder { address: "t1".into(), shell: true }, Holder { address: "t2".into(), shell: false }, Holder { address: "t3".into(), shell: true }];
        assert_eq!(occupied(&holders, None, 1000), ["t2"]);
        assert_eq!(occupied(&holders, Some("t1 900\n"), 1000), ["t1", "t2"]);
        assert_eq!(occupied(&holders, Some("t1 600\n"), 1000), ["t2"]);
        assert_eq!(occupied(&holders, Some("t9 990"), 1000), ["t2"]);
        assert_eq!(occupied(&holders, Some("garbled"), 1000), ["t2"]);
        assert!(occupied(&[], Some("t1 999"), 1000).is_empty());
    }

    /// A folder's agy owner is one file, through a link too; another
    /// folder's another. Written whole.
    #[test]
    fn a_folder_s_agy_owner_is_one_file() {
        let dir = crate::test_dir("exec-agy-owner");
        let (a, b, run) = (dir.join("a"), dir.join("b"), dir.join("run"));
        for d in [&a, &b, &run] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::os::unix::fs::symlink(&a, dir.join("link")).unwrap();
        let path = agy_owner_path(&run, &a);
        assert_eq!(path, agy_owner_path(&run, &dir.join("link")));
        assert_ne!(path, agy_owner_path(&run, &b));
        assert!(path.file_name().unwrap().to_str().unwrap().len() == "agy-.owner".len() + 16);
        write_whole(&path, "bot:nova\n").unwrap();
        write_whole(&path, "worker:ops\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "worker:ops\n");
        assert_eq!(std::fs::read_dir(&run).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A folder's owner is written one time more each time; undone only
    /// while it says what that start wrote, its time too: not over a later
    /// one, though by the same one.
    #[test]
    fn a_folder_s_owner_is_undone_only_as_it_was_written() {
        let dir = crate::test_dir("exec-owner-gen");
        let path = dir.join("agy-0.owner");
        let wait = std::time::Duration::from_secs(1);
        assert_eq!((parse_owner("bot:trainer 7\n"), parse_owner("bot:trainer"), parse_owner("unknown 2")), (("bot:trainer", 7), ("bot:trainer", 0), ("unknown", 2)));
        // None before: its first time; undone, none again.
        let first = Owning::take(&path, wait).unwrap().unwrap();
        assert_eq!(first.who(), None);
        let made = first.set("bot:trainer", &[], &[], &[], &run("t1", "bot:trainer", 1000)).unwrap();
        assert_eq!(made.wrote, "bot:trainer 1\n");
        assert!(unown(&made, wait).unwrap());
        assert!(!path.exists());
        let made = Owning::take(&path, wait).unwrap().unwrap().set("bot:trainer", &[], &[], &[], &run("t1", "bot:trainer", 1000)).unwrap();
        // Two starts of ops, one after the other: the first failing late
        // leaves the second's alone.
        let a = Owning::take(&path, wait).unwrap().unwrap();
        assert_eq!(a.who(), Some("bot:trainer"));
        let a = a.set("worker:ops", &[], &[], &[], &run("t2", "worker:ops", 1000)).unwrap();
        let b = Owning::take(&path, wait).unwrap().unwrap().set("worker:ops", &[], &[], &[], &run("t3", "worker:ops", 1000)).unwrap();
        assert_eq!((a.wrote.as_str(), b.wrote.as_str()), ("worker:ops 2\n", "worker:ops 3\n"));
        assert!(!unown(&a, wait).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "worker:ops 3\n");
        // One alone: as it was.
        assert!(unown(&b, wait).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "worker:ops 2\n");
        assert_eq!(made.wrote, "bot:trainer 1\n");
        // Its lock held: it waits, then says so.
        let held = Owning::take(&path, wait).unwrap().unwrap();
        assert!(Owning::take(&path, std::time::Duration::from_millis(50)).unwrap().is_none());
        assert!(unown(&b, std::time::Duration::from_millis(50)).is_err());
        drop(held);
        // Not read (here: not text): an error, never taken for another's.
        let c = Owning::take(&path, wait).unwrap().unwrap().set("worker:ops", &[], &[], &[], &run("t4", "worker:ops", 1000)).unwrap();
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(unown(&c, wait).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The ids a folder says to skip stay through every start's write, and
    /// through one undone; what may still run there is in `.live`, a line
    /// a start, taken out when it is undone.
    #[test]
    fn a_folder_keeps_what_is_to_be_skipped_and_what_runs_there() {
        let dir = crate::test_dir("exec-owner-skips");
        let path = dir.join("agy-0.owner");
        let live = dir.join("agy-0.live");
        let wait = std::time::Duration::from_secs(1);
        let skip = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let ops = Owning::take(&path, wait).unwrap().unwrap().set("worker:ops", &[], &[], &[], &run("t6", "worker:ops", 1000)).unwrap();
        assert_eq!(std::fs::read_to_string(&live).unwrap(), "t6 worker:ops 1000 t6-1000\n");
        let owning = Owning::take(&path, wait).unwrap().unwrap();
        assert_eq!(owning.running(), [run("t6", "worker:ops", 1000)]);
        let running = owning.running();
        let trainer = owning.set("unknown", &skip(&["c-10", "c-10"]), &[], &running, &run("t5", "bot:trainer", 1100)).unwrap();
        assert_eq!(trainer.wrote, "unknown 2\nskip c-10\n");
        assert_eq!(std::fs::read_to_string(&live).unwrap(), "t6 worker:ops 1000 t6-1000\nt5 bot:trainer 1100 t5-1100\n");
        let owning = Owning::take(&path, wait).unwrap().unwrap();
        assert_eq!((owning.who(), owning.skips()), (Some("unknown"), skip(&["c-10"])));
        assert_eq!((parse_owner(&trainer.wrote), owner_skips("worker:ops 3")), (("unknown", 2), vec![]));
        drop(owning);
        // Undone: back to ops, c-10 still to be skipped; its line gone.
        assert!(unown(&trainer, wait).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "worker:ops 1\nskip c-10\n");
        assert_eq!(std::fs::read_to_string(&live).unwrap(), "t6 worker:ops 1000 t6-1000\n");
        assert!(!unown(&ops, wait).unwrap());
        assert!(!live.exists());
        // Nobody's before, an id added: unknown, the id kept.
        std::fs::remove_file(&path).unwrap();
        let one = Owning::take(&path, wait).unwrap().unwrap().set("unknown", &skip(&["c-11"]), &[], &[], &run("t5", "bot:trainer", 1100)).unwrap();
        assert!(unown(&one, wait).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "unknown 0\nskip c-11\n");
        // A line without a time (or a who) is read as far as it goes.
        let old = |t: &str, w: &str, at: i64| Run { id: String::new(), ..run(t, w, at) };
        assert_eq!(parse_live("t6 worker:ops\n\nbad\nt5 bot:trainer 7\nt5 bot:trainer 7 x-1\n"), [old("t6", "worker:ops", 0), old("bad", "", 0), old("t5", "bot:trainer", 7), Run { id: "x-1".into(), ..run("t5", "bot:trainer", 7) }]);
        // The paths it was known by, kept as it is given back.
        let paths = skip(&["/tmp/example/a", "/tmp/example/b"]);
        let both = Owning::take(&path, wait).unwrap().unwrap().set("bot:trainer", &[], &paths, &[], &run("t5", "bot:trainer", 1200)).unwrap();
        assert_eq!(owner_paths(&both.wrote), paths);
        let owning = Owning::take(&path, wait).unwrap().unwrap();
        assert_eq!(owning.paths(), paths);
        let undone = owning.set("unknown", &skip(&["c-12"]), &[], &[], &run("t6", "worker:ops", 1300)).unwrap();
        assert!(unown(&undone, wait).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!((owner_paths(&text), owner_skips(&text)), (paths, skip(&["c-12"])));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn run(terminal: &str, who: &str, at: i64) -> Run {
        Run { terminal: terminal.into(), who: who.into(), at, id: format!("{terminal}-{at}") }
    }

    /// What hc said before the lock holds for the starts it was asked
    /// about, as of then: one of the same who written since runs; one at a
    /// shell when asked, inside its grace then, runs though it is later.
    #[test]
    fn what_hc_said_holds_for_what_it_was_asked() {
        use crate::hc::Holder;
        let ops = "yonder.worker=ops".to_owned();
        let (gone, late, slow) = (run("t6", "worker:ops", 1000), run("t8", "worker:ops", 2000), run("t9", "worker:ops", 1000));
        let mut asked = Asked::new();
        asked.insert(ops.clone(), (Ok(vec![Holder { address: "t9".into(), shell: true }]), 1295));
        let (running, unsure) = still_running(vec![gone.clone(), late.clone(), slow.clone(), run("t5", "bot:trainer", 1)], &[gone.clone(), slow.clone()], &asked, "t5");
        assert_eq!((running, unsure), (vec![late.clone(), slow.clone()], None));
        // In the same terminal, as the same one, that same second, but
        // another start: not the one hc was asked about.
        let again = Run { id: "again".into(), ..gone.clone() };
        let (running, _) = still_running(vec![again.clone()], std::slice::from_ref(&gone), &asked, "t5");
        assert_eq!(running, [again]);
        // hc not saying: kept, not known; a who not read: not known, gone.
        asked.insert(ops, (Err("hc ls: no".into()), 1295));
        let (running, unsure) = still_running(vec![gone.clone(), run("t7", "nobody", 1)], std::slice::from_ref(&gone), &asked, "t5");
        assert_eq!((running, unsure.as_deref()), (vec![gone], Some("hc ls: no")));
        let (running, unsure) = still_running(vec![run("t7", "nobody", 1)], &[], &Asked::new(), "t5");
        assert!(running.is_empty() && unsure.is_some_and(|u| u.contains("t7")));
        assert_eq!((runner_label("worker:ops").as_deref(), runner_label("bot:nova").as_deref(), runner_label("bot:"), runner_label("x")), (Some("yonder.worker=ops"), Some("yonder.bot=nova"), None, None));
    }

    /// A start may still run agy where its terminal is live and labelled
    /// as it was: its harness up, or at a shell only while it starts.
    #[test]
    fn a_start_may_run_while_its_terminal_is_live() {
        use crate::hc::Holder;
        let up = [Holder { address: "t6".into(), shell: false }];
        let shell = [Holder { address: "t6".into(), shell: true }];
        let ops = run("t6", "worker:ops", 1000);
        assert!(ops.may_run(&up, 99_999));
        assert!(ops.may_run(&shell, 1000 + START_GRACE - 1));
        assert!(!ops.may_run(&shell, 1000 + START_GRACE));
        assert!(!ops.may_run(&[Holder { address: "t7".into(), shell: false }], 1000));
        assert!(!ops.may_run(&[], 1000));
    }

    /// A cwd another bot or worker has too, as given or through a link, is
    /// not alone.
    #[test]
    fn a_cwd_shared_is_not_alone() {
        let dir = crate::test_dir("exec-alone-in");
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::os::unix::fs::symlink(&a, dir.join("link")).unwrap();
        assert!(alone_in(&a, std::slice::from_ref(&b)));
        assert!(!alone_in(&a, &[b.clone(), a.clone()]));
        assert!(!alone_in(&a, &[dir.join("link")]));
        assert!(alone_in(&dir.join("gone"), &[b]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Every bot, with a cwd or not, gets the manual, which tells it how
    /// to keep its memory, after where its files are and before what they hold.
    #[test]
    fn every_bot_gets_the_manual() {
        let mut once = def("codex");
        once.cwd = None;
        for d in [def("pi"), def("codex"), def("agy"), once] {
            let text = of(&d, "who\n", "", "", "# Manual\n");
            let at = text.find("# Manual").unwrap();
            assert!(text.find("read at your next start").unwrap() < at && at <= text.find("## SOUL.md").unwrap_or(at), "{text}");
        }
    }

    /// K1: a MEMORY.md or a USER.md over 8 KiB, the bot
    /// with a cwd or not, is to be trimmed first; at the limit it is not.
    #[test]
    fn a_memory_over_the_limit_is_to_be_trimmed() {
        let d = def("pi");
        let (big, at) = ("x".repeat(MEMORY_LIMIT + 1), "x".repeat(MEMORY_LIMIT));
        let text = of(&d, "", "", &big, "");
        let ask = text.find("Your MEMORY.md is 9 KiB, over the 8 KiB it should stay under. Before anything else this session, trim it yourself").unwrap();
        assert!(ask < text.find("## SOUL.md").unwrap());
        assert!(!of(&d, "", "", &at, "").contains("trim it yourself"));
        let mut once = d.clone();
        once.cwd = None;
        assert!(of(&once, "", "", &big, "").contains("trim it yourself"));
        let user = "x".repeat(USER_LIMIT + 1);
        assert!(of(&d, "", &user, "", "").contains("Your USER.md is 9 KiB, over the 8 KiB it should stay under."));
        assert!(of(&d, "", &user, "", "").contains("move what is not for every bot into your own memory"));
        assert!(of(&d, "", "", &big, "").contains("move details into topic files"));
        assert!(!of(&d, "", &user[1..], "", "").contains("trim it yourself"));
    }

    #[test]
    fn templates_run_bot_exec_and_are_known_by_their_mark() {
        let yonder = Path::new("/tmp/example/bin/yonder");
        assert_eq!(template_command(yonder, Kind::Bot, "ops", None, None), "exec '/tmp/example/bin/yonder' bot exec ops");
        assert_eq!(template_command(yonder, Kind::Worker, "trainer", None, None), "exec '/tmp/example/bin/yonder' worker exec trainer");
        assert_eq!(
            template_command(yonder, Kind::Bot, "ops", Some(Path::new("/tmp/it's")), Some("dev.yonder.test")),
            "exec env YONDER_HOME='/tmp/it'\\''s' YONDER_KEYCHAIN_SERVICE='dev.yonder.test' '/tmp/example/bin/yonder' bot exec ops"
        );
        let t = template("ops", "homelab\nops", "exec x");
        assert_eq!(t, "---\nname: ops\ndescription: homelab ops\ngenerated-by: yonder\ncommand: exec x\n---\n");
        assert!(ours(&t));
        assert!(!ours("---\nname: scout\ncommand: x\n---\ngenerated-by: yonder\n"));
        assert!(!ours("generated-by: yonder\n"));
    }

    #[test]
    fn a_bot_works_in_its_cwd() {
        let home = OsString::from("/tmp/example");
        assert_eq!(cwd(&def("pi"), Some(&home)).unwrap(), Some(PathBuf::from("/tmp/example/bots/ops")));
        assert!(cwd(&def("pi"), None).is_err());
        let mut abs = def("pi");
        abs.cwd = Some("/srv/ops".into());
        assert_eq!(cwd(&abs, None).unwrap(), Some(PathBuf::from("/srv/ops")));
        abs.cwd = None;
        assert_eq!(cwd(&abs, None).unwrap(), None);
    }

    /// The wrapper, run for real with sh as the login shell: each argument
    /// arrives as it was, none is read as shell.
    #[test]
    fn the_login_shell_gets_each_argument_whole() {
        let dir = crate::test_dir("exec-login");
        let out = dir.join("out");
        let tricky = ["a b", "$HOME", "'q'", "\"d\"", "`x`; echo no", "*"];
        let mut argv = vec!["/bin/sh".to_string(), "-c".into(), r#"for a in "$@"; do printf '[%s]' "$a"; done > "$0""#.into(), out.display().to_string()];
        argv.extend(tricky.map(String::from));
        let wrapped = login_exec(argv);
        let status = std::process::Command::new(&wrapped[0]).args(&wrapped[1..]).env("SHELL", "/bin/sh").stdin(std::process::Stdio::null()).status().unwrap();
        assert!(status.success());
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "[a b][$HOME]['q'][\"d\"][`x`; echo no][*]");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
