//! The bots' files and `USER.md`, committed once a day in Yonder's home
//! when the home is a git repository of its own: the history of what
//! the bots changed, as they never commit. Nothing else in the home is
//! added, and a home without git is left without it.

use std::path::Path;
use std::process::Command;

use crate::when::Rule;

/// When the day's commit is made: each day at 23:50, local time.
pub const AT: Rule = Rule::Daily { hour: 23, min: 50 };

/// What a day's commit came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Done {
    /// The home is not a git repository of its own.
    NoRepo,
    Nothing,
    Committed(usize),
}

fn git(home: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(home).args(args).output().map_err(|e| format!("git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Commits what changed in `bots/` and `USER.md`, and nothing staged
/// elsewhere.
pub fn commit(home: &Path) -> Result<Done, String> {
    let own = git(home, &["rev-parse", "--show-toplevel"]).ok().map(|t| Path::new(t.trim()).to_path_buf());
    if own.is_none() || own.and_then(|t| t.canonicalize().ok()) != home.canonicalize().ok() {
        return Ok(Done::NoRepo);
    }
    // Those there, or gone and known to git (to commit them as removed).
    let mut paths = Vec::new();
    for p in ["bots", crate::exec::USER] {
        if home.join(p).exists() || !git(home, &["ls-files", "--", p])?.trim().is_empty() {
            paths.push(p);
        }
    }
    if paths.is_empty() {
        return Ok(Done::Nothing);
    }
    let with = |args: &[&'static str]| [args, &["--"][..], &paths[..]].concat();
    git(home, &with(&["add", "-A"]))?;
    let files = git(home, &with(&["diff", "--cached", "--name-only"]))?.lines().count();
    if files == 0 {
        return Ok(Done::Nothing);
    }
    let message = format!("bots: daily commit ({files} files)");
    git(home, &[&["commit", "-q", "-m", &message, "--"][..], &paths[..]].concat())?;
    Ok(Done::Committed(files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        assert!(Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success(), "{args:?}");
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
        run(&home, &["add", "other.md"]);
        assert_eq!(commit(&home), Ok(Done::Committed(2)));
        let shown = String::from_utf8(Command::new("git").arg("-C").arg(&home).args(["show", "--name-only", "--format=%s"]).output().unwrap().stdout).unwrap();
        assert_eq!(shown.trim(), "bots: daily commit (2 files)\n\nUSER.md\nbots/ops/memory/MEMORY.md");
        assert_eq!(commit(&home), Ok(Done::Nothing));
        // A removed file is committed as removed; what was staged elsewhere stays staged.
        std::fs::remove_file(home.join("USER.md")).unwrap();
        assert_eq!(commit(&home), Ok(Done::Committed(1)));
        let staged = String::from_utf8(Command::new("git").arg("-C").arg(&home).args(["diff", "--cached", "--name-only"]).output().unwrap().stdout).unwrap();
        assert_eq!(staged.trim(), "other.md");
        // A home inside another repository is not one of its own.
        let inner = home.join("inner");
        std::fs::create_dir_all(inner.join("bots")).unwrap();
        assert_eq!(commit(&inner), Ok(Done::NoRepo));
        std::fs::remove_dir_all(home).unwrap();
    }
}
