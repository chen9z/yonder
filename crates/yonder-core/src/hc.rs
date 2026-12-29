//! hc, as Yonder calls it. The daemon delivers a reminder to the first
//! live terminal of the bot it belongs to, found by its label
//! (`hc ls --json --label yonder.bot=<name>`, `Kind::label`), with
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
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use crate::jobs::{Doer, Ready};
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
/// `hc file read` of a session on another machine.
const FILE_TIMEOUT: Duration = Duration::from_secs(30);
/// Its 8 MB of text, as JSON (escaped, it may grow).
const MAX_FILE: usize = 32 << 20;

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
    /// Whether `bot` is defined (has a `bot.toml`), or is a terminal
    /// (`@t5`, `terminal_of`): what is waiting for one that is not is
    /// never delivered.
    fn known(&self, bot: &str) -> bool;
    /// `bot`'s live terminal, if it has one; `@t5`: that one, if live.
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
    /// The bots with `keep = true` (`bot::kept`).
    fn kept(&self) -> crate::bot::Kept;
    /// Starts `bot` from its hc template, in a terminal of its own; the
    /// terminal's address.
    fn start(&mut self, bot: &str) -> Result<String, String>;
    /// Whether terminal `at` is live.
    fn alive(&mut self, at: &str) -> Result<bool, String>;
    /// Ends terminal `at`.
    fn end(&mut self, at: &str) -> Result<(), String>;
    /// Has `part`'s doer do it: a worker is started for it.
    fn give(&mut self, part: &Ready) -> Result<Doer, NotGiven>;
}

/// Why something was given to nobody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotGiven {
    pub why: String,
    /// It would be so again: what is to do it can't be started, or isn't
    /// there. Else hc did not answer.
    pub for_good: bool,
}

impl From<String> for NotGiven {
    fn from(why: String) -> NotGiven {
        NotGiven { why, for_good: false }
    }
}

impl From<HcFail> for NotGiven {
    fn from(e: HcFail) -> NotGiven {
        NotGiven { for_good: matches!(e.kind(), Some("spawn_failed" | "not_found")), why: e.to_string() }
    }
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
    /// Yonder's home, its `bots/` looked at each time a bot is.
    pub home: PathBuf,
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
        command.args(args);
        as_yonder(&mut command);
        let run = capture(command, timeout, MAX_REPLY, self.stop, true);
        outcome(args[0], &self.bin, run)
    }
}

/// hc run with `command` doesn't know the terminal it is run in.
fn as_yonder(command: &mut Command) {
    command.env_remove("HC_TERMINAL_ID").env_remove("HC_TERMINAL_SOCKET").env_remove("HC_SCOPE");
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
        let kind = crate::bot::Kind::Bot;
        terminal_of(bot).is_some() || crate::bot::valid_name(bot) && kind.root(&self.home).join(bot).join(kind.file()).is_file()
    }

    fn find(&mut self, bot: &str) -> Result<Option<Running>, String> {
        if let Some(at) = terminal_of(bot) {
            // `hc get` doesn't say what runs there (hc 0.1.23): a shell, maybe.
            let out = self.call(&["ls", "--json"], LS_TIMEOUT).map_err(|e| e.to_string())?;
            return Ok(all_running(&out).map_err(|e| format!("hc ls: {e}"))?.into_iter().find(|t| t.address == at));
        }
        let label = crate::bot::Kind::Bot.label(bot);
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

    fn kept(&self) -> crate::bot::Kept {
        crate::bot::kept(&self.home)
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

    fn end(&mut self, at: &str) -> Result<(), String> {
        self.call(&["kill", "--json", at], LOOK_TIMEOUT).map(drop).map_err(|e| e.to_string())
    }

    fn give(&mut self, part: &Ready) -> Result<Doer, NotGiven> {
        use crate::bot::{Kind, find_in};
        let (hc, Ready { id, who, cwd, task }) = (HcBots { bin: self.bin.clone(), stop: self.stop }, part);
        if find_in(&self.home, Kind::Bot, who).is_ok() {
            return Ok(Doer { name: who.clone(), target: who.clone(), ours: false, told: false });
        }
        if find_in(&self.home, Kind::Worker, who).is_err() {
            return Ok(hc.doer_at(who)?);
        }
        // Started, and yonderd ended before it was written down: that one.
        let there = hc.holders(&format!("yonder.job={id}"), None)?.into_iter().find(|h| !h.shell).map(|h| (h.address, true));
        let (at, told) = there.map_or_else(|| hc.start_worker(who, id, cwd, task), Ok)?;
        Ok(Doer { name: who.clone(), target: format!("@{at}"), ours: true, told })
    }
}

/// The terminal a delivery is for, when it is for one and not a bot: `@t5`.
pub fn terminal_of(target: &str) -> Option<&str> {
    target.strip_prefix('@')
}

/// How long a bot's old terminal has to end, and its new one to be up.
const END_LIMIT: Duration = Duration::from_secs(10);
const UP_LIMIT: Duration = Duration::from_secs(20);
const LOOK_AGAIN: Duration = Duration::from_millis(200);

/// Why a bot was not started again.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotRestarted {
    /// The bot, and the terminal at work: its own, or an agent's it started.
    #[error("{0} is at work, in {1}")]
    Busy(String, String),
    #[error("{0}")]
    Hc(String),
    /// Its terminal is ended, and no new one is up.
    #[error("{0} is ended, and did not start again: {1}")]
    Ended(String, String),
}

impl NotRestarted {
    /// A word that names the error for scripts; stays the same across versions.
    pub fn code(&self) -> &'static str {
        match self {
            NotRestarted::Busy(..) => "busy",
            NotRestarted::Hc(_) => "hc",
            NotRestarted::Ended(..) => "not_started",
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

/// What `hc get --json <address>` printed, read strictly.
fn terminal(address: &str, out: &[u8]) -> Result<Terminal, String> {
    let text = String::from_utf8_lossy(out);
    let t = text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v.get("address").is_some()).ok_or_else(|| format!("no terminal in {:?}", first_line(out)))?;
    if t["address"].as_str() != Some(address) {
        return Err(format!("it said terminal {}", t["address"]));
    }
    let parent = match t.get("parent") {
        Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(p)) if !p.is_empty() => Some(p.clone()),
        Some(p) => return Err(format!("its parent is {p}")),
        None => return Err("it says no parent, not even null".into()),
    };
    let labels = t.get("labels").and_then(|l| l.as_object()).ok_or_else(|| format!("its labels are {}", t.get("labels").map_or("missing".into(), |l| l.to_string())))?;
    let labels = labels.iter().map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())).ok_or_else(|| format!("its label {k} is {v}"))).collect::<Result<_, _>>()?;
    Ok(Terminal { parent, labels })
}

/// A live terminal labelled as a bot, other than the one starting it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    pub address: String,
    /// What runs there is a shell: its harness gone back to it, or not yet
    /// started from it.
    pub shell: bool,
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
        self.call_max(args, input, timeout, MAX_REPLY)
    }

    fn call_max(&self, args: &[&str], input: Option<Vec<u8>>, timeout: Duration, max: usize) -> Result<Vec<u8>, HcFail> {
        let mut command = Command::new(&self.bin);
        command.args(args);
        self.run(command, args[0], input, timeout, max)
    }

    fn run(&self, command: Command, verb: &str, input: Option<Vec<u8>>, timeout: Duration, max: usize) -> Result<Vec<u8>, HcFail> {
        said(verb, &self.bin, capture_input(command, input, timeout, max, self.stop, true), max)
    }

    /// `hc file read --json --on <on> <path> --offset <offset> [--limit
    /// <limit>]`: the text (at most hc's 8 MB) and how many lines the file
    /// has. hc refuses an offset past its last line (hc 0.1.23, tried
    /// 2026-12-15).
    pub fn file_read(&self, on: &str, path: &str, offset: usize, limit: Option<usize>) -> Result<(String, usize), HcFail> {
        let (offset, limit) = (offset.to_string(), limit.map(|l| l.to_string()));
        let mut args = vec!["file", "read", "--json", "--on", on, "--offset", &offset];
        if let Some(limit) = &limit {
            args.extend(["--limit", limit]);
        }
        args.extend(["--", path]);
        let out = self.call_max(&args, None, FILE_TIMEOUT, MAX_FILE)?;
        let text = String::from_utf8_lossy(&out);
        let v = text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v.get("lines").is_some());
        let v = v.ok_or_else(|| HcFail::Other(format!("hc file read: no lines in {:?}", first_line(&out))))?;
        Ok((v["text"].as_str().unwrap_or_default().to_owned(), v["lines"].as_u64().unwrap_or(0) as usize))
    }

    /// The terminals `hc ls --json` lists, as it has them.
    pub fn terminals(&self) -> Result<Vec<serde_json::Value>, HcFail> {
        let out = self.call(&["ls", "--json"], None, LS_TIMEOUT)?;
        let list = json_line(&out, "terminals").ok_or_else(|| HcFail::Other(format!("hc ls: no terminals in {:?}", first_line(&out))))?;
        Ok(list.as_array().cloned().unwrap_or_default())
    }

    /// `hc events --json`, running: all terminals on its first line, then
    /// what changes in them, a line each (hc 0.1.23, tried 2026-12-29), till
    /// it is killed or the core goes.
    pub fn events(&self) -> std::io::Result<Child> {
        let mut command = Command::new(&self.bin);
        as_yonder(&mut command);
        command.args(["events", "--json"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
    }

    /// What terminal `address` shows now.
    pub fn shows(&self, address: &str) -> Result<String, HcFail> {
        let out = self.call(&["read", address, "--json"], None, LOOK_TIMEOUT)?;
        json_line(&out, "text").and_then(|v| v.as_str().map(String::from)).ok_or_else(|| HcFail::Other(format!("hc read: no text in {:?}", first_line(&out))))
    }

    /// Terminal `address` as `hc get --json` has it, whole.
    pub fn record(&self, address: &str) -> Result<serde_json::Value, HcFail> {
        let out = self.call(&["get", "--json", address], None, LOOK_TIMEOUT)?;
        let text = String::from_utf8_lossy(&out);
        text.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).find(|v| v.get("address").is_some()).ok_or_else(|| HcFail::Other(format!("hc get {address}: no terminal in {:?}", first_line(&out))))
    }

    /// `hc exec [--on <on>] -- <argv>`: what it printed, when it exited 0.
    pub fn exec(&self, on: Option<&str>, argv: &[&str]) -> Result<String, HcFail> {
        let mut args = vec!["exec"];
        args.extend(on.map(|m| ["--on", m]).into_iter().flatten());
        args.push("--");
        args.extend(argv);
        self.call(&args, None, LOOK_TIMEOUT).map(|out| String::from_utf8_lossy(&out).into_owned())
    }

    /// The command lines the live programs in terminal `address`, its
    /// process `pid`, told hc to resume them with (OSC 7577); None: none
    /// kept for it. `hc get` doesn't say them (hc 0.1.23): they are read
    /// from the core's own file, in the core's environment (`hc exec`).
    pub fn reported(&self, address: &str, pid: u32) -> Result<Option<Vec<Vec<String>>>, HcFail> {
        let (on, local) = address.split_once('/').map_or((None, address), |(m, t)| (Some(m), t));
        let file = self.exec(on, &["sh", "-c", r#"cat "${XDG_STATE_HOME:-$HOME/.local/state}/herdr-core/${HC_SESSION:-default}/terminals.json""#])?;
        resume_words(&file, local, pid).map_err(HcFail::Other)
    }

    /// Starts `worker` in `cwd` with `task`, labelled as at job `job`, a
    /// terminal of its own that ends with nobody else's; its address, and
    /// whether the task went in (hc doesn't type one into a harness that
    /// never says it is ready). As Yonder, not as the terminal this is run
    /// in: hc would have it report there too (hc 0.1.23, 2026-12-26).
    pub fn start_worker(&self, worker: &str, job: &str, cwd: &str, task: &str) -> Result<(String, bool), HcFail> {
        let label = format!("yonder.job={job}");
        let mut command = Command::new(&self.bin);
        command.args(["run", "--json", "--bg", "--no-parent", "--cwd", cwd, "--label", &label, "--", worker, task]);
        as_yonder(&mut command);
        let out = self.run(command, "run", None, SEND_TIMEOUT, MAX_REPLY)?;
        let at = json_line(&out, "address").and_then(|a| a.as_str().map(String::from)).ok_or_else(|| HcFail::Other(format!("hc run: no address in {:?}", first_line(&out))))?;
        Ok((at, json_line(&out, "first_message").is_none_or(|m| m["sent"] != false)))
    }

    /// Whoever is at the live terminal `at`, to do a job: a bot at its own
    /// is that bot.
    pub fn doer_at(&self, at: &str) -> Result<Doer, String> {
        let t = self.record(at).map_err(|e| format!("{at}: {e}"))?;
        if t["state"].as_str().is_some_and(|s| s != "live") {
            return Err(format!("{at} is over"));
        }
        let text = |k: &str| t[k].as_str().filter(|s| !s.is_empty());
        let address = text("address").unwrap_or(at);
        if let Some(bot) = t["labels"][crate::bot::Kind::Bot.label_key()].as_str() {
            return Ok(Doer { name: bot.into(), target: bot.into(), ours: false, told: false });
        }
        let runs = self.terminals().unwrap_or_default().into_iter().find(|l| l["address"] == address).and_then(|l| l["agent"].as_str().map(String::from));
        Ok(Doer { name: text("name").map(String::from).or(runs).unwrap_or_else(|| address.into()), target: format!("@{address}"), ours: false, told: false })
    }

    /// The agent at the live terminal `at`, as Yonder finds it later: a bot
    /// at its own is that bot. None: a shell, to which nothing is said.
    pub fn agent_at(&self, at: &str) -> Result<Option<String>, String> {
        let target = self.doer_at(at)?.target;
        let Some(address) = terminal_of(&target) else { return Ok(Some(target)) };
        let out = self.call(&["ls", "--json"], None, LS_TIMEOUT).map_err(|e| e.to_string())?;
        let up = all_running(&out).map_err(|e| format!("hc ls: {e}"))?.iter().any(|r| r.address == address);
        Ok(up.then_some(target))
    }

    /// Starts `bot` again from its template, for what was changed of it:
    /// its terminal is ended first, if it has one, and the new one put in
    /// the space that one was in. Not while it or an agent it started is at
    /// work or stopped at a question. The new terminal's address, once it
    /// is up there ([`UP_LIMIT`]).
    pub fn restart(&self, bot: &str) -> Result<String, NotRestarted> {
        let label = crate::bot::Kind::Bot.label(bot);
        let holders = || self.holders(&label, None).map_err(NotRestarted::Hc);
        let mut args: Vec<String> = ["run", "--json", "--bg", "--no-parent"].map(String::from).into();
        let old = holders()?;
        if !old.is_empty() {
            for t in self.terminals().map_err(|e| NotRestarted::Hc(e.to_string()))? {
                let its = |k: &str| t[k].as_str().is_some_and(|a| old.iter().any(|h| h.address == a));
                if (its("address") || its("parent")) && matches!(t["status"].as_str(), Some("working" | "blocked")) {
                    return Err(NotRestarted::Busy(bot.into(), t["address"].as_str().unwrap_or_default().into()));
                }
            }
            let was = self.record(&old[0].address).map_err(|e| NotRestarted::Hc(e.to_string()))?;
            if let Some(cwd) = was["cwd"].as_str().filter(|c| !c.is_empty()) {
                args.extend(["--cwd".into(), cwd.into()]);
            }
            if let Some(space) = was["labels"]["herdr.space"].as_str().filter(|s| !s.is_empty()) {
                args.extend(["--label".into(), format!("herdr.space={space}")]);
            }
        }
        for h in &old {
            self.kill(&h.address).map_err(|e| NotRestarted::Hc(e.to_string()))?;
        }
        let until = Instant::now() + END_LIMIT;
        while !holders()?.is_empty() {
            if Instant::now() > until {
                return Err(NotRestarted::Hc(format!("{} did not end", old[0].address)));
            }
            std::thread::sleep(LOOK_AGAIN);
        }
        // From here on it is not running: said so if it doesn't start.
        args.extend(["--".into(), bot.into()]);
        let ended = |e: String| NotRestarted::Ended(bot.into(), e);
        let mut command = Command::new(&self.bin);
        command.args(&args);
        as_yonder(&mut command);
        let out = self.run(command, "run", None, UP_LIMIT, MAX_REPLY).map_err(|e| ended(e.to_string()))?;
        let at = json_line(&out, "address").and_then(|a| a.as_str().map(String::from)).ok_or_else(|| ended(format!("hc run: no address in {:?}", first_line(&out))))?;
        // yonderd may have started a kept one first: that one is it.
        let until = Instant::now() + UP_LIMIT;
        loop {
            match self.holders(&label, None) {
                Ok(up) => if let Some(h) = up.into_iter().find(|h| !h.shell) {
                    return Ok(h.address);
                },
                Err(e) if Instant::now() > until => return Err(ended(e)),
                Err(_) => {}
            }
            let over = self.record(&at).is_ok_and(|t| t["state"].as_str().is_some_and(|s| s != "live"));
            if over || Instant::now() > until {
                let shows = self.call(&["read", &at, "--json"], None, LOOK_TIMEOUT).ok().and_then(|out| json_line(&out, "text"));
                let last = shows.as_ref().and_then(|t| t.as_str()).and_then(|t| t.lines().rev().find(|l| !l.trim().is_empty())).unwrap_or_default();
                return Err(ended(format!("{at} says {:?}", last.trim())));
            }
            std::thread::sleep(LOOK_AGAIN);
        }
    }

    /// Ends terminal `address`.
    pub fn kill(&self, address: &str) -> Result<(), HcFail> {
        self.call(&["kill", "--json", address], None, LOOK_TIMEOUT).map(drop)
    }

    /// Sets `labels` (`key=value` each) on terminal `address`.
    pub fn label(&self, address: &str, labels: &[String]) -> Result<(), HcFail> {
        let mut args = vec!["label", address];
        args.extend(labels.iter().map(String::as_str));
        self.call(&args, None, LOOK_TIMEOUT).map(drop)
    }

    /// The live terminals other than `own` labelled `label` (`key=value`:
    /// `Kind::label`), those back at (or not yet past) a shell too: a
    /// bot's start is one until its harness says what it is.
    pub fn holders(&self, label: &str, own: Option<&str>) -> Result<Vec<Holder>, String> {
        self.holders_within(label, own, LOOK_TIMEOUT)
    }

    /// [`Self::holders`], hc given `timeout` at most (and never more than
    /// it is usually given).
    pub fn holders_within(&self, label: &str, own: Option<&str>, timeout: Duration) -> Result<Vec<Holder>, String> {
        let out = self.call(&["ls", "--json", "--label", label], None, timeout.min(LOOK_TIMEOUT)).map_err(|e| e.to_string())?;
        let live = listed(&out).map_err(|e| format!("hc ls: {e}"))?.into_iter().filter(|t| t.state.as_deref().is_none_or(|s| s == "live"));
        Ok(live.filter(|t| Some(t.address.as_str()) != own).map(|t| Holder { shell: t.agent.as_deref().is_some_and(is_shell), address: t.address }).collect())
    }

    /// Terminal `address` as `hc get --json` has it (hc 0.1.23, as tried
    /// on a core of its own: `"parent": "t1"` or null, `"labels": {...}`).
    /// Anything else (another address, no `parent`, `labels` not an object
    /// of strings) is an error: who started a terminal is never guessed.
    pub fn get(&self, address: &str) -> Result<Terminal, HcFail> {
        let out = self.call(&["get", "--json", address], None, LOOK_TIMEOUT)?;
        terminal(address, &out).map_err(|e| HcFail::Other(format!("hc get {address}: {e}")))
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
    Ok(listed(out)?.into_iter().filter_map(Listed::running).collect())
}


/// A terminal as `hc ls --json` lists it.
struct Listed {
    address: String,
    state: Option<String>,
    agent: Option<String>,
    status: Option<String>,
    turn: Option<u64>,
}

impl Listed {
    fn of(t: &serde_json::Value) -> Result<Listed, String> {
        let text = |k: &str| t[k].as_str().map(String::from);
        let address = text("address").filter(|a| !a.is_empty()).ok_or_else(|| format!("a terminal without an address: {t}"))?;
        Ok(Listed { address, state: text("state"), agent: text("agent"), status: text("status"), turn: t["turn"].as_u64() })
    }

    fn running(self) -> Option<Running> {
        let up = self.state.as_deref().is_none_or(|s| s == "live") && !self.agent.as_deref().is_some_and(is_shell);
        up.then_some(Running { address: self.address, agent: self.agent, status: self.status, turn: self.turn })
    }
}

/// Every terminal in `hc ls --json` output, read strictly: no list, or a
/// terminal in it without an address, is an error, never one dropped.
fn listed(out: &[u8]) -> Result<Vec<Listed>, String> {
    let list = json_line(out, "terminals").ok_or_else(|| format!("no terminal list in {:?}", first_line(out)))?;
    list.as_array().ok_or("no terminals list")?.iter().map(Listed::of).collect()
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

/// Only the terminal whose process is `pid`: another core's `t7` is not it.
fn resume_words(text: &str, address: &str, pid: u32) -> Result<Option<Vec<Vec<String>>>, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("hc's terminals: {e}"))?;
    let all = v["terminals"].as_object().ok_or("hc's terminals: none listed")?.values();
    let t = all.into_iter().find(|t| t["address"] == address && t["pid"].as_u64() == Some(u64::from(pid))).ok_or_else(|| format!("hc keeps no terminal {address} of process {pid}"))?;
    // None kept (an older hc), or none yet: never told. One told, then
    // past a `/new`, is kept with no record.
    let Some(words) = t["resume"]["words"].as_object().filter(|w| !w.is_empty()) else { return Ok(None) };
    let live = words.values().map(|w| &w["record"]).filter(|r| r.is_object() && r["gone_since"].is_null());
    Ok(Some(live.map(|r| r["argv"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_owned)).collect()).collect()))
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

    /// A kept bot whose name is a worker's too is held, not kept up, and
    /// still known (what waits for it stays).
    #[test]
    fn a_kept_bot_named_as_a_worker_is_held() {
        use crate::bot::{create, Kind};
        let home = crate::test_dir("hc-keep-held");
        for (kind, name) in [(Kind::Bot, "nova"), (Kind::Bot, "ops"), (Kind::Bot, "trainer"), (Kind::Worker, "ops")] {
            if kind == Kind::Worker {
                std::fs::create_dir_all(home.join("workers").join(name)).unwrap();
                continue;
            }
            create(&home, kind, name, Some("pi")).unwrap();
        }
        for name in ["nova", "ops"] {
            let toml = home.join("bots").join(name).join("bot.toml");
            std::fs::write(&toml, std::fs::read_to_string(&toml).unwrap() + "keep = true\n").unwrap();
        }
        let hc = Hc { bin: home.join("no-hc"), home: home.clone(), stop: &NEVER };
        let crate::bot::Kept { up, held } = hc.kept();
        assert_eq!(up, ["nova"]);
        assert_eq!(held.len(), 1);
        assert!(held[0].0 == "ops" && held[0].1.starts_with("it is a worker too, at "), "{held:?}");
        assert!(hc.known("ops"));
        std::fs::remove_dir_all(home).unwrap();
    }

    /// `hc ls`, read strictly: a terminal without an address, or no list,
    /// is an error. Those at a shell are kept as holders, not as running.
    #[test]
    fn a_list_not_as_hc_lists_is_an_error() {
        for bad in [&br#"{"terminals":[{"state":"live","agent":"pi"}]}"#[..], br#"{"terminals":[{"address":"","state":"live"}]}"#, br#"{"terminals":[{"address":7}]}"#, br#"{"terminals":{"address":"t1"}}"#, br#"{"terminals":null}"#] {
            assert!(all_running(bad).is_err(), "{}", String::from_utf8_lossy(bad));
            assert!(listed(bad).is_err());
        }
        let ls = br#"{"terminals":[{"address":"t1","state":"live","agent":"zsh"},{"address":"t2","state":"live","agent":"pi"},{"address":"t3","state":"finished","agent":"pi"}]}"#;
        assert_eq!(all_running(ls).unwrap().iter().map(|r| r.address.as_str()).collect::<Vec<_>>(), ["t2"]);
        assert_eq!(listed(ls).unwrap().iter().map(|t| (t.address.as_str(), t.agent.as_deref().is_some_and(is_shell))).collect::<Vec<_>>(), [("t1", true), ("t2", false), ("t3", false)]);
    }

    /// `hc get`, read strictly: its address, `parent` there (null or an
    /// address), `labels` an object of strings; anything else an error.
    #[test]
    fn a_terminal_is_read_strictly() {
        let t = terminal("t2", br#"{"address":"t2","parent":"t1","labels":{"yonder.worker":"ops","x":""},"state":"live"}"#).unwrap();
        assert_eq!((t.parent.as_deref(), t.labels.get("yonder.worker").map(String::as_str)), (Some("t1"), Some("ops")));
        let t = terminal("t2", b"warning: something\n{\"address\":\"t2\",\"parent\":null,\"labels\":{}}\n").unwrap();
        assert_eq!((t.parent, t.labels.len()), (None, 0));
        for bad in [
            &br#"{"address":"t9","parent":null,"labels":{}}"#[..],
            br#"{"address":"t2"}"#,
            br#"{"address":"t2","labels":{}}"#,
            br#"{"address":"t2","parent":null}"#,
            br#"{"address":"t2","parent":null,"labels":[]}"#,
            br#"{"address":"t2","parent":"","labels":{}}"#,
            br#"{"address":"t2","parent":1,"labels":{}}"#,
            br#"{"address":"t2","parent":null,"labels":{"yonder.worker":true}}"#,
            br#"{"address":null,"parent":null,"labels":{}}"#,
            b"nothing",
        ] {
            assert!(terminal("t2", bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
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
    /// A terminal by its address, from hc's list: gone, or back at its
    /// shell, nobody is there.
    #[test]
    fn a_terminal_is_found_by_its_address() {
        let dir = crate::test_dir("a_terminal_is_found_by_its_address");
        let bin = dir.join("hc");
        std::fs::write(&bin, "#!/bin/sh\n[ \"$*\" = 'ls --json' ] && echo '{\"terminals\":[{\"address\":\"t5\",\"agent\":\"pi\",\"status\":\"idle\",\"state\":\"live\"},{\"address\":\"t6\",\"agent\":\"-zsh\",\"state\":\"live\"}]}'\n").unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let mut hc = Hc { bin, home: dir.clone(), stop: &NEVER };
        assert_eq!(hc.find("@t5").unwrap().map(|r| (r.address, r.agent)), Some(("t5".into(), Some("pi".into()))));
        assert_eq!((hc.find("@t6").unwrap(), hc.find("@t7").unwrap()), (None, None));
        assert!(hc.known("@t5") && !hc.known("nova"));
        std::fs::remove_dir_all(dir).unwrap();
    }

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
        let mut hc = Hc { bin: bin.clone(), home: dir.clone(), stop: &NEVER };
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
        assert!(matches!(hc.started_by_worker("t6"), Err(HcFail::Other(e)) if e.starts_with("hc get t6: no terminal in")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_a_program_told_hc_of_its_session_is_read_from_hc_s_file() {
        let dir = crate::test_dir("hc-resume");
        let state = dir.join(".local/state/herdr-core/default");
        std::fs::create_dir_all(&state).unwrap();
        // As hc 0.1.23 keeps them (a live pi, one past a `/new`, one that
        // never told, a terminal of another core's process).
        let word = |argv: serde_json::Value| serde_json::json!({"time": 1, "offset": 2, "record": {"owner": {"pid": 11, "start": 3}, "argv": argv, "gone_since": null}});
        let terminals = serde_json::json!({"next_id": 9, "terminals": {
            "1": {"address": "t1", "pid": 11, "resume": {"token": "x", "words": {"11": word(serde_json::json!(["pi", "--session", "01a2-7a69"]))}}},
            "2": {"address": "t2", "pid": 12, "resume": {"token": "x", "words": {"12": {"time": 1, "offset": 2, "record": null}}}},
            "3": {"address": "t3", "pid": 13, "resume": null},
            "4": {"address": "t4", "pid": 14, "resume": {"words": {"14": {"record": {"argv": ["pi"], "gone_since": 5}}}}}
        }});
        std::fs::write(state.join("terminals.json"), terminals.to_string()).unwrap();
        let bin = dir.join("hc");
        let script = format!("#!/bin/sh\necho \"$@\" >> {}/asked\nwhile [ \"$1\" != -- ]; do shift; done; shift\nunset XDG_STATE_HOME HC_SESSION\nHOME={} exec \"$@\"\n", dir.display(), dir.display());
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let hc = HcBots { bin, stop: &NEVER };
        assert_eq!(hc.reported("t1", 11).unwrap(), Some(vec![vec!["pi".to_owned(), "--session".into(), "01a2-7a69".into()]]));
        assert_eq!(hc.reported("t2", 12).unwrap(), Some(vec![]));
        assert_eq!(hc.reported("t3", 13).unwrap(), None);
        assert_eq!(hc.reported("t4", 14).unwrap(), Some(vec![]));
        assert!(hc.reported("t1", 99).unwrap_err().to_string().contains("no terminal t1 of process 99"));
        hc.reported("gpu-box/t1", 11).unwrap();
        let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
        assert!(asked.starts_with("exec -- sh -c "), "{asked}");
        assert!(asked.lines().last().unwrap().starts_with("exec --on gpu-box -- sh -c "), "{asked}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
