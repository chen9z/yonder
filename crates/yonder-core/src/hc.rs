//! hc, as Yonder calls it. The daemon delivers a reminder to the first
//! live terminal of the bot it belongs to, found by its label
//! (`hc ls --json --label yonder.bot=<name>`, `exec::label`), with
//! `hc send`. Every call is bounded in time and ends when the daemon
//! stops. A send that never started, or that hc refused before typing
//! anything (`REFUSED_BEFORE_TYPING`), surely did not arrive; any other
//! failure may have.
//!
//! `HcBots` is what `yonder bot` needs: `hc label <t> k=v...` (a bot's
//! terminal labels itself as it starts, `yonder bot exec`), `hc exec`
//! for `bot check --live`, `hc --version`. `hc exec` without `--json`
//! exits with the program's code and prints what it wrote; hc's own
//! failures are its error line (`--json` would exit 0 with the code
//! inside).

use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::check_exec::{CheckError, capture, capture_input};
use crate::config::expand_home;

const LS_TIMEOUT: Duration = Duration::from_secs(15);
/// `hc send` waits while someone has a draft typed in the terminal.
const SEND_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_REPLY: usize = 1 << 20;
/// `hc label`, `hc --version`.
const LOOK_TIMEOUT: Duration = Duration::from_secs(15);
/// `hc exec` of a bot's startup check (a login shell can be slow).
const EXEC_TIMEOUT: Duration = Duration::from_secs(60);

/// Error kinds of `terminal.send` (`hc schema`) raised before anything is
/// typed: no such terminal or machine (checked on an isolated core),
/// bad parameters, and `--if` not matching (its hint says "nothing was
/// typed"). Others, `finished` and `blocked` among them, are not known to
/// come before typing, so they count as maybe arrived.
pub const REFUSED_BEFORE_TYPING: &[&str] = &["not_found", "machine_unknown", "invalid_params", "status_mismatch"];

/// Where yonderd sends envelopes to: each bot's own terminal.
pub trait Deliver {
    /// Whether `bot` is defined (has a `bot.toml`): what is waiting for
    /// one that is not is never delivered.
    fn known(&self, bot: &str) -> bool;
    /// The address of `bot`'s live terminal, if it has one.
    fn find(&mut self, bot: &str) -> Result<Option<String>, String>;
    /// Pastes `text` into terminal `to` and submits it.
    fn send(&mut self, to: &str, text: &str) -> Result<(), SendError>;
}

/// Why a send did not surely go through.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// It did not arrive: try again.
    #[error("{0}")]
    NotSent(String),
    /// It may have arrived: never again.
    #[error("{0}")]
    Unknown(String),
}

pub struct Hc {
    pub bin: PathBuf,
    /// Yonder's `bots/`, looked at each time a bot is.
    pub bots: PathBuf,
    pub stop: &'static AtomicBool,
}

impl Hc {
    /// `$YONDER_HC`, else the config's `hc.bin`, else `hc` from PATH.
    pub fn bin(configured: &str, home: &Path) -> PathBuf {
        match std::env::var_os("YONDER_HC").filter(|b| !b.is_empty()) {
            Some(bin) => bin.into(),
            None if !configured.is_empty() => expand_home(configured, home),
            None => "hc".into(),
        }
    }

    /// What hc printed on stdout and stderr, if it succeeded.
    fn call(&self, args: &[&str], timeout: Duration) -> Result<Vec<u8>, SendError> {
        let mut command = Command::new(&self.bin);
        command.args(args);
        let run = capture(command, timeout, MAX_REPLY, self.stop, true);
        outcome(args[0], &self.bin, run)
    }
}

/// How a run of hc went: never started, or refused with an error kind of
/// `REFUSED_BEFORE_TYPING` (on stderr), is `NotSent`; cut short, killed,
/// any other kind, or failing without a kind is `Unknown`.
fn outcome(verb: &str, bin: &Path, run: Result<(ExitStatus, Vec<u8>), CheckError>) -> Result<Vec<u8>, SendError> {
    let (status, out) = match run {
        Ok(done) => done,
        Err(CheckError::Spawn(e)) => return Err(SendError::NotSent(format!("hc {verb}: cannot run {}: {e}", bin.display()))),
        // Timeout, stopped, lost track of.
        Err(e) => return Err(SendError::Unknown(format!("hc {verb}: {e}"))),
    };
    if status.success() {
        return Ok(out);
    }
    let Some(code) = status.code() else {
        return Err(SendError::Unknown(format!("hc {verb}: killed by signal {}", status.signal().unwrap_or(0))));
    };
    match hc_error(&out) {
        Some(HcError { kind: Some(kind), message }) if REFUSED_BEFORE_TYPING.contains(&kind.as_str()) => {
            Err(SendError::NotSent(format!("hc {verb}: exit:{code}: {kind}: {message}")))
        }
        Some(HcError { kind, message }) => {
            let kind = kind.as_deref().unwrap_or("no kind");
            Err(SendError::Unknown(format!("hc {verb}: exit:{code}: {kind}: {message}")))
        }
        None => Err(SendError::Unknown(format!("hc {verb}: exit:{code}, not saying why: {}", first_line(&out)))),
    }
}

impl Deliver for Hc {
    fn known(&self, bot: &str) -> bool {
        crate::bot::valid_name(bot) && self.bots.join(bot).join("bot.toml").is_file()
    }

    fn find(&mut self, bot: &str) -> Result<Option<String>, String> {
        let label = crate::exec::label(bot);
        let out = self.call(&["ls", "--json", "--label", &label], LS_TIMEOUT).map_err(|e| e.to_string())?;
        first_running(&out).map_err(|e| format!("hc ls: {e}"))
    }

    fn send(&mut self, to: &str, text: &str) -> Result<(), SendError> {
        self.call(&["send", to, text], SEND_TIMEOUT).map(drop)
    }
}

/// What went wrong with an hc call: hc's own error, or anything else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HcFail {
    Said { verb: String, code: i32, kind: String, message: String },
    Other(String),
}

impl HcFail {
    pub fn kind(&self) -> Option<&str> {
        match self {
            HcFail::Said { kind, .. } => Some(kind),
            HcFail::Other(_) => None,
        }
    }
}

impl std::fmt::Display for HcFail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HcFail::Said { verb, code, kind, message } => write!(f, "hc {verb}: exit:{code}: {kind}: {message}"),
            HcFail::Other(e) => f.write_str(e),
        }
    }
}

/// How a run of hc went: its output if it succeeded, else what it said
/// (only its error's `kind` and `message`: its `hint` may list machines).
fn said(verb: &str, bin: &Path, run: Result<(ExitStatus, Vec<u8>), CheckError>, max: usize) -> Result<Vec<u8>, HcFail> {
    let other = |e: String| Err(HcFail::Other(format!("hc {verb}: {e}")));
    let (status, out) = match run {
        Ok(done) => done,
        Err(CheckError::Spawn(e)) => return other(format!("cannot run {}: {e}", bin.display())),
        Err(e) => return other(e.to_string()),
    };
    if out.len() > max {
        return other(format!("its reply is over {max} bytes"));
    }
    if status.success() {
        return Ok(out);
    }
    let Some(code) = status.code() else {
        return other(format!("killed by signal {}", status.signal().unwrap_or(0)));
    };
    match hc_error(&out) {
        Some(HcError { kind, message }) => {
            Err(HcFail::Said { verb: verb.into(), code, kind: kind.unwrap_or_else(|| "no kind".into()), message })
        }
        None => other(format!("exit:{code}, not saying why: {}", first_line(&out))),
    }
}

/// Bots' terminals, through hc.
pub struct HcBots {
    pub bin: PathBuf,
    pub stop: &'static AtomicBool,
}

/// What a bot's startup check found wrong on another machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThereFail {
    /// Not reached: hc's word for why.
    Machine(String),
    Cwd,
    Harness,
    Other(String),
}

impl HcBots {
    fn call(&self, args: &[&str], input: Option<Vec<u8>>, timeout: Duration) -> Result<Vec<u8>, HcFail> {
        let mut command = Command::new(&self.bin);
        command.args(args);
        let run = capture_input(command, input, timeout, MAX_REPLY, self.stop, true);
        said(args[0], &self.bin, run, MAX_REPLY)
    }

    /// Sets `labels` (`key=value` each) on terminal `address`.
    pub fn label(&self, address: &str, labels: &[String]) -> Result<(), HcFail> {
        let mut args = vec!["label", address];
        args.extend(labels.iter().map(String::as_str));
        self.call(&args, None, LOOK_TIMEOUT).map(drop)
    }

    /// `hc --version`'s first line.
    pub fn version(&self) -> Result<String, HcFail> {
        let out = self.call(&["--version"], None, LOOK_TIMEOUT)?;
        Ok(first_line(&out))
    }

    /// Runs a startup check, `argv`, with `hc exec` (`--on` `machine`, or
    /// here): exit 10 means its cwd is not there, 11 its harness is not
    /// found; hc's own error, that it was not reached.
    pub fn check_there(&self, machine: Option<&str>, argv: &[String]) -> Result<(), ThereFail> {
        let mut command = Command::new(&self.bin);
        command.arg("exec");
        if let Some(machine) = machine {
            command.args(["--on", machine]);
        }
        command.arg("--").args(argv);
        let run = capture_input(command, None, EXEC_TIMEOUT, MAX_REPLY, self.stop, true);
        match run {
            Ok((status, _)) if status.success() => Ok(()),
            Ok((status, out)) => match (status.code(), hc_error(&out)) {
                (_, Some(HcError { kind, message })) => Err(ThereFail::Machine(format!("{}: {message}", kind.as_deref().unwrap_or("no kind")))),
                (Some(10), None) => Err(ThereFail::Cwd),
                (Some(11), None) => Err(ThereFail::Harness),
                (code, None) => Err(ThereFail::Other(format!("hc exec: exit:{}: {}", code.unwrap_or(-1), first_line(&out)))),
            },
            Err(e) => Err(ThereFail::Machine(format!("hc exec: {e}"))),
        }
    }
}

/// The address of the first terminal in `hc ls --json` output that is
/// live and not back at its shell: `{"terminals": [{"address": "t2",
/// "state": "live", "agent": "pi", ...}]}`, on a line of its own among
/// whatever went to stderr. Back at its shell (the harness exited in a
/// terminal it was typed into), an envelope would be typed as a command.
fn first_running(out: &[u8]) -> Result<Option<String>, String> {
    let text = String::from_utf8_lossy(out);
    let json = text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v.get("terminals").is_some());
    let list = json.ok_or_else(|| format!("no terminal list in {:?}", first_line(out)))?;
    let terminals = list["terminals"].as_array().ok_or("no terminals list")?;
    let running = terminals.iter().find(|t| t["state"].as_str().is_none_or(|s| s == "live") && !t["agent"].as_str().is_some_and(is_shell));
    Ok(running.and_then(|t| t["address"].as_str()).map(String::from))
}

/// Shells, as Herdr's `programs.json` lists them.
const SHELLS: &[&str] = &["zsh", "bash", "fish", "sh", "dash", "nu", "pwsh", "powershell", "cmd", "elvish", "xonsh", "tcsh", "csh", "ksh", "ion"];

/// Whether what `hc ls` says a terminal runs (its `agent`: the harness's
/// own name, else its program's) is a shell: `zsh`, `-zsh`, `/bin/zsh`.
fn is_shell(agent: &str) -> bool {
    let name = agent.rsplit(['/', '\\']).next().unwrap_or(agent).trim_start_matches('-');
    SHELLS.contains(&name.strip_suffix(".exe").unwrap_or(name))
}

/// What hc said went wrong, in a JSON line `{"error": {"kind": ..., "message": ...}}`.
#[derive(Debug, PartialEq)]
struct HcError {
    kind: Option<String>,
    message: String,
}

fn hc_error(out: &[u8]) -> Option<HcError> {
    let text = String::from_utf8_lossy(out);
    text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find_map(|v| {
        let e = v.get("error")?.as_object()?;
        let kind = e.get("kind").and_then(|k| k.as_str()).map(String::from);
        let message = e.get("message").and_then(|m| m.as_str()).unwrap_or("").to_string();
        Some(HcError { kind, message })
    })
}

fn first_line(out: &[u8]) -> String {
    String::from_utf8_lossy(out).lines().next().unwrap_or("").chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    static NEVER: AtomicBool = AtomicBool::new(false);

    #[test]
    fn finds_the_first_live_terminal() {
        let ls = br#"{"hidden_finished":0,"terminals":[{"address":"t1","state":"finished"},{"address":"t2","state":"live"},{"address":"t3","state":"live"}]}"#;
        assert_eq!(first_running(ls), Ok(Some("t2".into())));
        assert_eq!(first_running(br#"{"terminals":[]}"#), Ok(None));
        assert!(first_running(b"[]").is_err());
        assert!(first_running(b"oops").is_err());
        let with_noise = b"warning: something\n{\"terminals\":[{\"address\":\"t4\",\"state\":\"live\"}]}\n";
        assert_eq!(first_running(with_noise), Ok(Some("t4".into())));
    }

    /// As the real hc lists them (2026-11-30): a bot's terminal whose pi
    /// exited says `"agent":"zsh"`; one running pi, `"pi"`; a script, its
    /// name.
    #[test]
    fn a_terminal_back_at_its_shell_is_not_its_bot_running() {
        let ls = br#"{"terminals":[{"address":"t6","agent":"zsh","state":"live"},{"address":"t7","agent":"-bash","state":"live"},{"address":"t8","agent":"pi","state":"live"}]}"#;
        assert_eq!(first_running(ls), Ok(Some("t8".into())));
        assert_eq!(first_running(br#"{"terminals":[{"address":"t6","agent":"/bin/zsh","state":"live"}]}"#), Ok(None));
        assert_eq!(first_running(br#"{"terminals":[{"address":"t9","agent":"run_round.sh","state":"live"}]}"#), Ok(Some("t9".into())));
    }

    #[test]
    fn tells_refused_from_unknown() {
        let bin = Path::new("/tmp/example/hc");
        let exit = |code: i32| ExitStatus::from_raw(code << 8);
        let refused = br#"{"error":{"hint":"see `hc ls --all`","kind":"not_found","message":"no terminal \"t99\""}}"#.to_vec();
        let o = |run| outcome("send", bin, run);
        assert_eq!(o(Ok((exit(0), b"{}".to_vec()))), Ok(b"{}".to_vec()));
        assert_eq!(o(Ok((exit(3), refused))), Err(SendError::NotSent("hc send: exit:3: not_found: no terminal \"t99\"".into())));
        let kind = |k: &str| format!(r#"{{"error":{{"kind":"{k}","message":"m"}}}}"#).into_bytes();
        for k in REFUSED_BEFORE_TYPING {
            assert!(matches!(o(Ok((exit(4), kind(k)))), Err(SendError::NotSent(_))), "{k}");
        }
        // Not known to come before typing, or no kind at all: maybe arrived.
        for k in ["timeout", "blocked", "finished", "cancelled", "unavailable", "config", "internal", "something_new"] {
            assert!(matches!(o(Ok((exit(11), kind(k)))), Err(SendError::Unknown(_))), "{k}");
        }
        let no_kind = br#"{"error":{"message":"no terminal"}}"#.to_vec();
        assert!(matches!(o(Ok((exit(3), no_kind))), Err(SendError::Unknown(_))));
        let spawn = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert!(matches!(o(Err(CheckError::Spawn(spawn))), Err(SendError::NotSent(_))));
        // Maybe pasted: never again.
        assert!(matches!(o(Ok((exit(1), b"panicked".to_vec()))), Err(SendError::Unknown(_))));
        assert!(matches!(o(Ok((ExitStatus::from_raw(9), vec![]))), Err(SendError::Unknown(_))));
        for e in [CheckError::Timeout, CheckError::Stopped, CheckError::Wait(std::io::Error::other("x"))] {
            assert!(matches!(o(Err(e)), Err(SendError::Unknown(_))));
        }
    }

    #[test]
    fn runs_the_program_it_is_given() {
        let dir = crate::test_dir("runs_the_program_it_is_given");
        let bin = dir.join("hc");
        // Errors on stderr, as hc prints them.
        let script = "#!/bin/sh\ncase $1 in\n ls) echo \"$@\" > \"$(dirname \"$0\")/args\"; echo '{\"terminals\":[{\"address\":\"t9\",\"state\":\"live\"}]}' ;;\n label) echo \"$@\" > \"$(dirname \"$0\")/labelled\" ;;\n send) printf '%s|%s' \"$2\" \"$3\" > \"$(dirname \"$0\")/sent\" ;;\n *) echo '{\"error\":{\"kind\":\"not_found\",\"message\":\"no\"}}' >&2; exit 3 ;;\nesac\n";
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let bots = dir.join("bots");
        let mut hc = Hc { bin: bin.clone(), bots: bots.clone(), stop: &NEVER };
        assert!(!hc.known("nova") && !hc.known("../nova"));
        std::fs::create_dir_all(bots.join("nova")).unwrap();
        std::fs::write(bots.join("nova/bot.toml"), "name = \"nova\"\n").unwrap();
        assert!(hc.known("nova"));
        assert_eq!(hc.find("nova"), Ok(Some("t9".into())));
        assert!(std::fs::read_to_string(dir.join("args")).unwrap().contains("--label yonder.bot=nova"));
        hc.send("t9", "[yonder kind=remind]\nwater").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("sent")).unwrap(), "t9|[yonder kind=remind]\nwater");
        assert_eq!(hc.call(&["rm"], LS_TIMEOUT), Err(SendError::NotSent("hc rm: exit:3: not_found: no".into())));
        HcBots { bin: bin.clone(), stop: &NEVER }.label("t9", &["yonder.bot=nova".into(), "where=homelab".into()]).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("labelled")).unwrap(), "label t9 yonder.bot=nova where=homelab\n");
        let missing = Hc { bin: dir.join("nope"), ..hc };
        assert!(matches!(missing.call(&["ls"], LS_TIMEOUT), Err(SendError::NotSent(e)) if e.contains("cannot run")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
