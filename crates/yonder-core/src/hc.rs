//! hc, as Yonder calls it. The daemon delivers a reminder to the first
//! live terminal of the bot it belongs to, found by its label
//! (`hc ls --json --label yonder.bot=<name>`, `exec::label`), with
//! `hc send`; for the owner's commands (`commands`) it also reads the
//! terminal's screen (`hc read`), stops its turn (`hc interrupt`) and
//! closes a menu (`hc keys <t> esc`). Every call is bounded in time and
//! ends when the daemon stops, and is made as Yonder, never as a terminal. A send that never started, or that hc refused before typing
//! anything (`REFUSED_BEFORE_TYPING`), surely did not arrive; any other
//! failure may have.
//!
//! `HcBots` is what `yonder bot` needs: `hc label <t> k=v...` (a bot's
//! terminal labels itself as it starts, `yonder bot exec`; `k=` takes
//! one away), `hc ls --label` for another terminal of it, `hc get` for
//! who started it (`parent`, and that one's `labels`), `hc exec`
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
/// typed"), and the terminal `blocked` on a question (hc 0.1.22: exit 9,
/// nothing on its screen, as tried 2026-12-03). Others, `finished` among
/// them, are not known to come before typing, so they count as maybe
/// arrived.
pub const REFUSED_BEFORE_TYPING: &[&str] = &["not_found", "machine_unknown", "invalid_params", "status_mismatch", "blocked"];

/// A bot's terminal, running it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub address: String,
    /// What runs there, as the harness reports itself (`pi`, `codex`).
    pub agent: Option<String>,
    /// `idle`, `working`, `done`, `blocked` or `error`, if reported.
    pub status: Option<String>,
    /// hc's count of the turns it ended (it goes up each time the status
    /// leaves `working`), if hc says.
    pub turn: Option<u64>,
}

impl Running {
    /// Working on a turn, or stopped at a question: not to be typed into
    /// with a command.
    pub fn busy(&self) -> bool {
        matches!(self.status.as_deref(), Some("working" | "blocked"))
    }
}

/// Where yonderd sends envelopes to: each bot's own terminal.
pub trait Deliver {
    /// Whether `bot` is defined (has a `bot.toml`): what is waiting for
    /// one that is not is never delivered.
    fn known(&self, bot: &str) -> bool;
    /// `bot`'s live terminal, if it has one.
    fn find(&mut self, bot: &str) -> Result<Option<Running>, String>;
    /// Pastes `text` into terminal `to` and submits it; hc's turn of it
    /// when the text went in, if hc says.
    fn send(&mut self, to: &str, text: &str) -> Result<Option<u64>, SendError>;
    /// What terminal `to` shows.
    fn screen(&mut self, to: &str) -> Result<String, String>;
    /// Stops the turn in terminal `to`; what happened, in hc's word.
    fn interrupt(&mut self, to: &str) -> Result<String, String>;
    /// Presses Esc in terminal `to`.
    fn escape(&mut self, to: &str) -> Result<(), String>;
    /// The bots with `keep = true`.
    fn kept(&self) -> Vec<String>;
    /// Starts `bot` from its hc template, in a terminal of its own; the
    /// terminal's address.
    fn start(&mut self, bot: &str) -> Result<String, String>;
    /// Whether terminal `at` is live.
    fn alive(&mut self, at: &str) -> Result<bool, String>;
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

    /// What hc printed on stdout and stderr, if it succeeded. As Yonder,
    /// never as the terminal yonderd may have been started from: hc
    /// would wrap what is sent from one in `<hc from=...>`, and a command
    /// would arrive as a message.
    fn call(&self, args: &[&str], timeout: Duration) -> Result<Vec<u8>, SendError> {
        let mut command = Command::new(&self.bin);
        command.args(args).env_remove("HC_TERMINAL_ID").env_remove("HC_TERMINAL_SOCKET").env_remove("HC_SCOPE");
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

    fn find(&mut self, bot: &str) -> Result<Option<Running>, String> {
        let label = crate::exec::label(bot);
        let out = self.call(&["ls", "--json", "--label", &label], LS_TIMEOUT).map_err(|e| e.to_string())?;
        first_running(&out).map_err(|e| format!("hc ls: {e}"))
    }

    fn send(&mut self, to: &str, text: &str) -> Result<Option<u64>, SendError> {
        let out = self.call(&["send", "--json", to, text], SEND_TIMEOUT)?;
        Ok(json_line(&out, "turn").and_then(|t| t.as_u64()))
    }

    fn screen(&mut self, to: &str) -> Result<String, String> {
        let out = self.call(&["read", to, "--json"], LOOK_TIMEOUT).map_err(|e| e.to_string())?;
        json_line(&out, "text").and_then(|v| v.as_str().map(String::from)).ok_or_else(|| format!("hc read: no text in {:?}", first_line(&out)))
    }

    fn interrupt(&mut self, to: &str) -> Result<String, String> {
        let out = self.call(&["interrupt", to, "--json"], LOOK_TIMEOUT).map_err(|e| e.to_string())?;
        Ok(json_line(&out, "outcome").and_then(|v| v.as_str().map(String::from)).unwrap_or_else(|| "interrupted".into()))
    }

    fn escape(&mut self, to: &str) -> Result<(), String> {
        self.call(&["keys", to, "esc"], LOOK_TIMEOUT).map(drop).map_err(|e| e.to_string())
    }

    fn kept(&self) -> Vec<String> {
        let bots = crate::bot::list(crate::bot::Kind::Bot, &self.bots).unwrap_or_default();
        bots.into_iter().filter(|b| b.def.as_ref().is_some_and(|d| d.keep)).map(|b| b.name).collect()
    }

    // Not `--keep`: a terminal hc brings back after a restart of its core
    // may come back as a shell, with the bot's label, to be typed into.
    fn start(&mut self, bot: &str) -> Result<String, String> {
        let out = self.call(&["run", "--json", "--bg", "--no-parent", bot], SEND_TIMEOUT).map_err(|e| e.to_string())?;
        json_line(&out, "address").and_then(|a| a.as_str().map(String::from)).ok_or_else(|| format!("hc run: no address in {:?}", first_line(&out)))
    }

    fn alive(&mut self, at: &str) -> Result<bool, String> {
        match self.call(&["get", "--json", at], LOOK_TIMEOUT) {
            Ok(out) => Ok(json_line(&out, "state").and_then(|s| s.as_str().map(|s| s == "live")).unwrap_or(false)),
            Err(SendError::NotSent(e)) if e.contains(": not_found:") => Ok(false),
            Err(e) => Err(e.to_string()),
        }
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

/// A terminal, as much of it as Yonder asks about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Terminal {
    /// The terminal it was started from, if any.
    pub parent: Option<String>,
    pub labels: std::collections::BTreeMap<String, String>,
}

/// What a bot's startup check found wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckFail {
    Cwd,
    Harness,
    /// It did not run: why.
    Failed(String),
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

    /// The live terminals other than `own` labelled `label` (`key=value`:
    /// `exec::label_of`) where its bot runs.
    pub fn running(&self, label: &str, own: Option<&str>) -> Result<Vec<String>, String> {
        let out = self.call(&["ls", "--json", "--label", label], None, LOOK_TIMEOUT).map_err(|e| e.to_string())?;
        Ok(all_running(&out)?.into_iter().map(|r| r.address).filter(|a| Some(a.as_str()) != own).collect())
    }

    /// Terminal `address` as `hc get --json` has it (hc 0.1.23, as tried
    /// on a core of its own: `"parent": "t1"` or null, `"labels": {...}`).
    pub fn get(&self, address: &str) -> Result<Terminal, HcFail> {
        let out = self.call(&["get", "--json", address], None, LOOK_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out);
        let found = text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v["address"].is_string());
        let Some(t) = found else {
            return Err(HcFail::Other(format!("hc get: no terminal in {:?}", first_line(&out))));
        };
        let labels = t["labels"].as_object().map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect()).unwrap_or_default();
        Ok(Terminal { parent: t["parent"].as_str().filter(|p| !p.is_empty()).map(String::from), labels })
    }

    /// The worker that started terminal `own`, if one did: its parent,
    /// when that is labelled `yonder.worker`. Its address and name.
    pub fn started_by_worker(&self, own: &str) -> Result<Option<(String, String)>, HcFail> {
        let Some(parent) = self.get(own)?.parent else { return Ok(None) };
        let worker = self.get(&parent)?.labels.remove(crate::bot::Kind::Worker.label_key());
        Ok(worker.map(|w| (parent, w)))
    }

    /// `hc --version`'s first line.
    pub fn version(&self) -> Result<String, HcFail> {
        let out = self.call(&["--version"], None, LOOK_TIMEOUT)?;
        Ok(first_line(&out))
    }

    /// Runs a startup check, `argv`, with `hc exec`, as the core runs a
    /// terminal: exit 10 means its cwd is not there, 11 its harness is not
    /// found.
    pub fn check(&self, argv: &[String]) -> Result<(), CheckFail> {
        let mut command = Command::new(&self.bin);
        command.args(["exec", "--"]).args(argv);
        match capture_input(command, None, EXEC_TIMEOUT, MAX_REPLY, self.stop, true) {
            Ok((status, _)) if status.success() => Ok(()),
            Ok((status, out)) => Err(match (status.code(), hc_error(&out)) {
                (_, Some(HcError { kind, message })) => CheckFail::Failed(format!("{}: {message}", kind.as_deref().unwrap_or("no kind"))),
                (Some(10), None) => CheckFail::Cwd,
                (Some(11), None) => CheckFail::Harness,
                (code, None) => CheckFail::Failed(format!("hc exec: exit:{}: {}", code.unwrap_or(-1), first_line(&out))),
            }),
            Err(e) => Err(CheckFail::Failed(format!("hc exec: {e}"))),
        }
    }
}

/// The terminals in `hc ls --json` output that are live and not back at
/// their shell: `{"terminals": [{"address": "t2", "state": "live",
/// "agent": "pi", "status": "idle", ...}]}`, on a line of its own among
/// whatever went to stderr. Back at its shell (the harness exited in a
/// terminal it was typed into), an envelope would be typed as a command.
fn all_running(out: &[u8]) -> Result<Vec<Running>, String> {
    let list = json_line(out, "terminals").ok_or_else(|| format!("no terminal list in {:?}", first_line(out)))?;
    let terminals = list.as_array().ok_or("no terminals list")?;
    let text = |t: &serde_json::Value, k: &str| t[k].as_str().map(String::from);
    Ok(terminals
        .iter()
        .filter(|t| t["state"].as_str().is_none_or(|s| s == "live") && !t["agent"].as_str().is_some_and(is_shell))
        .filter_map(|t| Some(Running { address: text(t, "address")?, agent: text(t, "agent"), status: text(t, "status"), turn: t["turn"].as_u64() }))
        .collect())
}

/// The first of [`all_running`]: a bot runs in one terminal (`yonder bot
/// exec` starts no second); workers, labelled otherwise, get no reminders.
fn first_running(out: &[u8]) -> Result<Option<Running>, String> {
    all_running(out).map(|r| r.into_iter().next())
}

/// Field `key` of the first JSON line of `out` that has it.
fn json_line(out: &[u8], key: &str) -> Option<serde_json::Value> {
    let text = String::from_utf8_lossy(out);
    text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find_map(|mut v| v.get_mut(key).map(serde_json::Value::take))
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

    fn address(out: &[u8]) -> Result<Option<String>, String> {
        first_running(out).map(|r| r.map(|r| r.address))
    }

    #[test]
    fn finds_the_first_live_terminal() {
        let ls = br#"{"hidden_finished":0,"terminals":[{"address":"t1","state":"finished"},{"address":"t2","state":"live"},{"address":"t3","state":"live"}]}"#;
        assert_eq!(address(ls), Ok(Some("t2".into())));
        assert_eq!(address(br#"{"terminals":[]}"#), Ok(None));
        assert!(first_running(b"[]").is_err());
        assert!(first_running(b"oops").is_err());
        let with_noise = b"warning: something\n{\"terminals\":[{\"address\":\"t4\",\"state\":\"live\"}]}\n";
        assert_eq!(address(with_noise), Ok(Some("t4".into())));
        // What runs there and how it is, as the real hc lists them.
        let pi = br#"{"terminals":[{"address":"t84","agent":"pi","state":"live","status":"done","turn":2}]}"#;
        let found = first_running(pi).unwrap().unwrap();
        assert_eq!(found, Running { address: "t84".into(), agent: Some("pi".into()), status: Some("done".into()), turn: Some(2) });
        assert!(!found.busy());
        assert!(Running { status: Some("working".into()), ..found.clone() }.busy() && Running { status: Some("blocked".into()), ..found }.busy());
    }

    /// As the real hc lists them (2026-11-30): a bot's terminal whose pi
    /// exited says `"agent":"zsh"`; one running pi, `"pi"`; a script, its
    /// name.
    #[test]
    fn a_terminal_back_at_its_shell_is_not_its_bot_running() {
        let ls = br#"{"terminals":[{"address":"t6","agent":"zsh","state":"live"},{"address":"t7","agent":"-bash","state":"live"},{"address":"t8","agent":"pi","state":"live"}]}"#;
        assert_eq!(address(ls), Ok(Some("t8".into())));
        assert_eq!(address(br#"{"terminals":[{"address":"t6","agent":"/bin/zsh","state":"live"}]}"#), Ok(None));
        assert_eq!(address(br#"{"terminals":[{"address":"t9","agent":"run_round.sh","state":"live"}]}"#), Ok(Some("t9".into())));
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
        for k in ["timeout", "finished", "cancelled", "unavailable", "config", "internal", "something_new"] {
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
        let script = "#!/bin/sh\ncase $1 in\n ls) echo \"$@\" > \"$(dirname \"$0\")/args\"; echo '{\"terminals\":[{\"address\":\"t9\",\"state\":\"live\"}]}' ;;\n label) echo \"$@\" > \"$(dirname \"$0\")/labelled\" ;;\n send) printf '%s|%s|%s' \"$2\" \"$3\" \"$4\" > \"$(dirname \"$0\")/sent\"; echo '{\"started\":true,\"turn\":4}' ;;\n *) echo '{\"error\":{\"kind\":\"not_found\",\"message\":\"no\"}}' >&2; exit 3 ;;\nesac\n";
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let bots = dir.join("bots");
        let mut hc = Hc { bin: bin.clone(), bots: bots.clone(), stop: &NEVER };
        assert!(!hc.known("nova") && !hc.known("../nova"));
        std::fs::create_dir_all(bots.join("nova")).unwrap();
        std::fs::write(bots.join("nova/bot.toml"), "name = \"nova\"\n").unwrap();
        assert!(hc.known("nova"));
        assert_eq!(hc.find("nova").map(|r| r.map(|r| r.address)), Ok(Some("t9".into())));
        assert!(std::fs::read_to_string(dir.join("args")).unwrap().contains("--label yonder.bot=nova"));
        assert_eq!(hc.send("t9", "[yonder kind=remind]\nwater"), Ok(Some(4)));
        assert_eq!(std::fs::read_to_string(dir.join("sent")).unwrap(), "--json|t9|[yonder kind=remind]\nwater");
        assert_eq!(hc.call(&["rm"], LS_TIMEOUT), Err(SendError::NotSent("hc rm: exit:3: not_found: no".into())));
        HcBots { bin: bin.clone(), stop: &NEVER }.label("t9", &["yonder.bot=nova".into(), "where=homelab".into()]).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("labelled")).unwrap(), "label t9 yonder.bot=nova where=homelab\n");
        let missing = Hc { bin: dir.join("nope"), ..hc };
        assert!(matches!(missing.call(&["ls"], LS_TIMEOUT), Err(SendError::NotSent(e)) if e.contains("cannot run")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Who started a terminal, as `hc get --json` says it (its lines as
    /// hc 0.1.23 printed them, cut down): a worker's terminal is known by
    /// its label; one hc cannot say is an error.
    #[test]
    fn the_worker_that_started_a_terminal_is_found() {
        let dir = crate::test_dir("hc-get");
        let bin = dir.join("hc");
        let script = r#"#!/bin/sh
case $3 in
 t1) echo '{"address":"t1","labels":{"yonder.worker":"trainer"},"parent":null,"state":"live"}' ;;
 t2) echo '{"address":"t2","labels":{},"parent":"t1","state":"live"}' ;;
 t3) echo '{"address":"t3","labels":{"yonder.bot":"nova"},"parent":null,"state":"live"}' ;;
 t4) echo '{"address":"t4","labels":{},"parent":"t3","state":"live"}' ;;
 t5) echo '{"address":"t5","labels":{},"parent":"t9","state":"live"}' ;;
 t6) echo 'garbled' ;;
 *) echo '{"error":{"hint":"see `hc ls --all`","kind":"not_found","message":"no terminal"}}' >&2; exit 3 ;;
esac
"#;
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let hc = HcBots { bin, stop: &NEVER };
        assert_eq!(hc.get("t2").unwrap(), Terminal { parent: Some("t1".into()), labels: Default::default() });
        assert_eq!(hc.get("t1").unwrap().labels.get("yonder.worker").map(String::as_str), Some("trainer"));
        assert_eq!(hc.started_by_worker("t2").unwrap(), Some(("t1".into(), "trainer".into())));
        assert_eq!(hc.started_by_worker("t4").unwrap(), None);
        assert_eq!(hc.started_by_worker("t1").unwrap(), None);
        assert_eq!(hc.started_by_worker("t5").unwrap_err().kind(), Some("not_found"));
        assert!(matches!(hc.started_by_worker("t6"), Err(HcFail::Other(e)) if e.starts_with("hc get: no terminal in")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
