//! `yonder bot exec` and `yonder worker exec`: what a bot's or worker's
//! terminal runs (its hc template's command), becoming its harness.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use yonder_core::agy;
use yonder_core::bot::{self, Bot, Kind};
use yonder_core::exec;
use yonder_core::hc::HcBots;
use yonder_core::keychain::{self, Keychain};
use yonder_core::replies;
use yonder_core::seat::{Seat, SeatError, Start};
use yonder_core::{Store, when};
use yonder_model::BotDef;

use super::defs_cmd::valid;
use super::{Fail, MANUAL, MANUAL_WORKER, chat_manual, hc_for};

/// How long a bot's start waits for another start of it to be done (each
/// of its hc calls is bounded well within it).
const START_PATIENCE: Duration = Duration::from_secs(60);

/// How long a start waits for another writing a folder's agy file.
const FOLDER_PATIENCE: Duration = Duration::from_secs(10);

/// How long a start asks hc, all told, whether starts of agy in its folder
/// still run; those not asked by then are not known.
const ASK_PATIENCE: Duration = Duration::from_secs(20);

/// Becomes the harness of bot (or worker, `kind`) `name`: refuses if a
/// worker started it (its terminal's parent is labelled `yonder.worker`,
/// or `$YONDER_WORKER` is set), or for a bot if it runs in another
/// terminal already, and whenever hc cannot say; labels its terminal
/// (taking the other kind's label away); writes its context
/// (`exec::context`, for a bot the manual's part on WeChat
/// only if it is linked there, for a worker its own manual) to `run/` in
/// Yonder's home (`exec::write_context`) and adds it (and for pi and agy
/// its SOUL.md, USER.md and memory/MEMORY.md) to the harness's system
/// prompt, with its vars, its env from the keychain, `YONDER_BOT` (`YONDER_WORKER`;
/// never both) and `YONDER_HOME`, in its cwd as it resolves (its `PWD`
/// that too). A bot's missing files are made; a worker's are not.
///
/// It goes through its login shell first, holding nothing (yonder runs
/// itself again there, `in_shell`, with its home): a shell slow to start
/// holds no lock, label, start or folder. There it takes its seat, labels
/// its terminal, and becomes its harness at once; failing after, what it
/// took is given back ([`Taken`]). Returns only on failure.
pub(super) fn start(home: &Path, kind: Kind, name: &str, in_shell: bool) -> Result<(), Fail> {
    let b = bot::find_in(home, kind, name)?;
    let def = valid(&b)?;
    if let Some(worker) = std::env::var("YONDER_WORKER").ok().filter(|w| !w.is_empty()) {
        return Err(recursion(name, &worker));
    }
    let terminal = std::env::var("HC_TERMINAL_ID").ok().filter(|t| !t.is_empty()).ok_or_else(|| Fail {
        code: "no_terminal",
        msg: format!("{name} is not in an hc terminal: who started it, and where else it runs, are not known"),
        hint: "start it with hc run <name>, from Herdr or the app",
    })?;
    if !in_shell {
        return Err(again_in_login_shell(home, kind, name));
    }
    let linked = linked(home, kind, name);
    let values = env_values(def, name)?;
    let hc = hc_for(home)?;
    match hc.started_by_worker(&terminal) {
        Ok(Some((_, worker))) => return Err(recursion(name, &worker)),
        Ok(None) => {}
        Err(e) => return Err(Fail { code: "recursion_unknown", msg: format!("whether a worker started {name} is not known ({e})"), hint: "it starts once hc says who started it; try again" }),
    }
    let run = home.join("run");
    let mut taken = Taken { name, kind, hc: &hc, terminal: &terminal, seat: take_seat(&run, kind, name, &hc, &terminal)?, labelled: false, folder: None };
    // A bot's files made under its lock, once nothing refuses it.
    let files = files(home, &b)?;
    let [(soul_path, soul), (user_path, user), (memory_path, memory)] = &files;
    let text = exec::context(kind, def, (soul_path, soul), (user_path, user), (memory_path, memory), &manual(kind, def, &linked));
    taken.label(&b.labels)?;
    let own = [soul_path.as_path(), user_path, memory_path];
    let file = exec::write_context(&run, name, &def.harness, &text, own).map_err(|e| home_fail(&run, e))?;
    let cwd = exec::cwd(def, std::env::var_os("HOME").as_ref()).map_err(|e| Fail { code: "bad_input", msg: e, hint: "fix cwd in its definition" })?;
    let here = match &cwd {
        Some(cwd) => cwd.clone(),
        None => std::env::current_dir().map_err(|e| Fail { code: "home", msg: format!("the current directory: {e}"), hint: "start it from a directory that exists" })?,
    };
    let real = here.canonicalize().map_err(|e| Fail { code: "bad_input", msg: format!("its cwd {}: {e}", here.display()), hint: "fix cwd in its definition, or make that folder" })?;
    let trusted: Vec<PathBuf> = std::iter::once(here.clone()).chain((real != here).then(|| real.clone())).collect();
    let (mut argv, warnings) = exec::harness_argv(def, &file, &text, own, &trusted);
    for w in warnings {
        eprintln!("warning: {name}: {w}");
    }
    if exec::program(&def.harness) == "agy"
        && let Some(id) = taken.agy(home, cwd.as_deref(), &real, agy::goes_on(def, !linked.is_empty()))?
    {
        eprintln!("{name}: going on with conversation {id}");
        argv.extend(["--conversation".to_owned(), id]);
    }
    // In its login shell already: it becomes its harness, in its folder as
    // it resolved (where agy's history and the folder's file say it runs),
    // its PWD that, as a shell starting there has it.
    let mut command = std::process::Command::new(&argv[0]);
    command.args(&argv[1..]).envs(&def.vars).envs(values).env(kind.env(), name).env_remove(kind.other().env()).env("YONDER_HOME", home);
    let e = command.current_dir(&real).env("PWD", &real).exec();
    Err(Fail { code: "exec_failed", msg: format!("{}: {e}", def.harness), hint: "check the harness with yonder bot check --live" })
}

/// What a start has taken: its seat, its terminal's label, the folder it
/// starts agy in. Given back when dropped, which is only when it fails:
/// started, it is its harness (`exec` does not return). Its lock is let
/// go last, after its label.
struct Taken<'a> {
    name: &'a str,
    kind: Kind,
    hc: &'a HcBots,
    terminal: &'a str,
    seat: Seat,
    labelled: bool,
    folder: Option<agy::Change>,
}

impl Taken<'_> {
    /// Its terminal labelled as it, the other kind's label taken away,
    /// with its own `more`.
    fn label(&mut self, more: &[String]) -> Result<(), Fail> {
        let mut labels = vec![self.kind.label(self.name), format!("{}=", self.kind.other().label_key())];
        labels.extend(more.iter().cloned());
        self.hc.label(self.terminal, &labels).map_err(|e| Fail {
            code: "label_failed",
            msg: format!("{}: its terminal is not labelled ({e})", self.name),
            hint: "it starts only labelled, for reminders, the app and its next start to find it; try again",
        })?;
        self.labelled = true;
        Ok(())
    }

    /// The conversation agy goes on with in `folder` (its cwd, `cwd`, as
    /// it resolves), if any; this start written there. What is so is
    /// gathered here, what to do is `agy::decide`'s. A bot goes on
    /// (`goes_on`) if the owner talks to it (kept, or linked).
    fn agy(&mut self, home: &Path, cwd: Option<&Path>, folder: &Path, goes_on: bool) -> Result<Option<String>, Fail> {
        let path = agy::state_path(&home.join("run"), folder);
        let me = agy::Agent { kind: self.kind, name: self.name.to_owned() };
        // hc is asked before the folder's lock is taken, once a label: what
        // it says holds for the starts there were then, as of when it said.
        let seen = agy::read_state(&path).map(|s| s.runs).unwrap_or_default();
        let asked = holders_of(self.hc, seen.iter().filter(|r| r.start.terminal != self.terminal).map(|r| r.agent.label()));
        let held = || home_fail(&path, std::io::Error::other(format!("held by another start for over {} s", FOLDER_PATIENCE.as_secs())));
        let locked = agy::Folder::take(&path, FOLDER_PATIENCE).map_err(|e| home_fail(&path, e))?.ok_or_else(held)?;
        let (running, unsure) = agy::still_running(&locked.state().runs, &seen, &asked, self.terminal);
        let starter = match self.kind {
            Kind::Worker => agy::Starter::Worker(me.name.clone()),
            Kind::Bot => agy::Starter::Bot {
                name: me.name.clone(),
                goes_on: goes_on.then(|| {
                    let user_home = std::env::var_os("HOME").filter(|h| !h.is_empty());
                    agy::GoingOn {
                        alone: agy::alone(home, user_home.as_ref(), &me, cwd, &running, unsure.as_deref()),
                        history: user_home.map_or(Err(agy::Unread::Missing), |h| agy::History::read(Path::new(&h))),
                    }
                }),
            },
        };
        let now = when::now();
        let decision = agy::decide(&locked.state().owner, &starter, folder, now);
        if let Some(why) = &decision.afresh {
            eprintln!("{}: {why}; it starts afresh", self.name);
        }
        let run = agy::Run { start: Start { terminal: self.terminal.to_owned(), at: now }, agent: me, id: agy::Run::new_id() };
        self.folder = Some(locked.write(decision.owner, running, run).map_err(|e| home_fail(&path, e))?);
        Ok(decision.resume)
    }
}

impl Drop for Taken<'_> {
    /// Not started: nothing says it runs here, nor that it ran agy there.
    fn drop(&mut self) {
        if let Some(change) = self.folder.take() {
            match agy::undo(&change, FOLDER_PATIENCE) {
                Ok(true) => {}
                Ok(false) => eprintln!("warning: {}: written since by another start; only this one's run taken out", change.path.display()),
                Err(e) => eprintln!("warning: {}: not given back ({e})", change.path.display()),
            }
        }
        if let Err(e) = self.seat.leave() {
            eprintln!("warning: {}: {e}", self.name);
        }
        let key = self.kind.label_key();
        if self.labelled
            && let Err(e) = self.hc.label(self.terminal, &[format!("{key}=")])
        {
            eprintln!("warning: {}: its terminal's {key} label is not taken away ({e})", self.name);
        }
    }
}

/// yonder run again in its login shell (`--in-shell`, with its home);
/// returns only failing.
fn again_in_login_shell(home: &Path, kind: Kind, name: &str) -> Fail {
    let me = match std::env::current_exe() {
        Ok(me) => me,
        Err(e) => return Fail { code: "exec_failed", msg: format!("where yonder is: {e}"), hint: "run yonder bot templates again" },
    };
    let again: Vec<std::ffi::OsString> = vec![me.into(), kind.word().into(), "exec".into(), "--in-shell".into(), "--home".into(), home.into(), "--".into(), name.into()];
    let argv = exec::login_exec(again);
    let e = std::process::Command::new(&argv[0]).args(&argv[1..]).exec();
    Fail { code: "exec_failed", msg: format!("its login shell: {e}"), hint: "check SHELL" }
}

/// Where a bot is linked to chat (none for a worker; for a bot, none if
/// that is not known, said so).
fn linked(home: &Path, kind: Kind, name: &str) -> Vec<String> {
    if kind == Kind::Worker {
        return Vec::new();
    }
    match Store::open(home).and_then(|s| s.links()) {
        Ok(links) => links.into_iter().filter(|l| l.bot == name && l.state == "linked").map(|l| l.platform).collect(),
        Err(e) => {
            eprintln!("warning: {name}: whether it is linked to WeChat is not known ({e}); it starts without the manual's part on it");
            Vec::new()
        }
    }
}

/// The manual it gets: a worker's own; a bot's, with the parts on where
/// it is `linked`.
fn manual(kind: Kind, def: &BotDef, linked: &[String]) -> String {
    match kind {
        Kind::Worker => MANUAL_WORKER.to_owned(),
        Kind::Bot if linked.is_empty() => MANUAL.to_owned(),
        Kind::Bot => {
            let platforms: Vec<&str> = linked.iter().map(String::as_str).collect();
            let answers = replies::answers_of(Some(exec::program(&def.harness))).is_some();
            format!("{MANUAL}\n{}", chat_manual(&platforms, answers))
        }
    }
}

/// Its env's values, from the keychain: each there, or it does not start.
fn env_values<'a>(def: &'a BotDef, name: &str) -> Result<Vec<(&'a str, String)>, Fail> {
    let keychain = Keychain::from_env();
    def.env
        .iter()
        .map(|var| match keychain.get(&keychain::account(name, var))? {
            Some(value) => Ok((var.as_str(), value)),
            None => Err(Fail { code: "env_missing", msg: var.clone(), hint: "keep it first: yonder bot env set <bot> <variable> < value-file" }),
        })
        .collect()
}

/// Its SOUL.md, USER.md and memory/MEMORY.md, where and what they hold:
/// a bot's made if they are not there (memory with its title), a worker's
/// only read.
fn files(home: &Path, b: &Bot) -> Result<[(PathBuf, String); 3], Fail> {
    let read = |path: PathBuf, first: &str| -> Result<(PathBuf, String), Fail> {
        let text = match b.kind {
            Kind::Bot => own_file(&path, first)?,
            Kind::Worker => read_only(&path)?,
        };
        Ok((path, text))
    };
    Ok([read(b.dir.join(exec::SOUL), "")?, read(home.join(exec::USER), "")?, read(exec::memory_path(&b.dir), &bot::new_memory(&b.name))?])
}

/// What keeps `b` from starting that its definition doesn't say, as its
/// start would: a worker's file not there, a value of its env not kept.
pub(super) fn lacking(home: &Path, b: &Bot, def: &BotDef) -> Vec<String> {
    let files = (b.kind == Kind::Worker).then(|| files(home, b).err()).flatten();
    files.into_iter().chain(env_values(def, &b.name).err()).map(|f| format!("{}: {} ({})", f.code, f.msg, f.hint)).collect()
}

/// Its seat (`Seat`), as hc says where it runs.
fn take_seat(run: &Path, kind: Kind, name: &str, hc: &HcBots, terminal: &str) -> Result<Seat, Fail> {
    let holders = || hc.holders(&kind.label(name), Some(terminal));
    Seat::take(run, kind, name, terminal, START_PATIENCE, holders).map_err(|e| match e {
        SeatError::Held => Fail { code: "running_unknown", msg: format!("another start of {name} held its lock for {} s", START_PATIENCE.as_secs()), hint: "try again; whether it runs is not known" },
        SeatError::Unknown(e) => Fail { code: "running_unknown", msg: format!("whether {name} already runs is not known ({e})"), hint: "it starts once hc says; try again" },
        SeatError::Running(at) => Fail { code: "running", msg: format!("{name} already runs in {}", at.join(", ")), hint: "talk to it there (hc attach), or end it first (hc kill)" },
        SeatError::Io(path, e) => home_fail(&path, e),
    })
}

/// [`agy::Asked`] for each of `labels`, each asked once, all within
/// [`ASK_PATIENCE`].
fn holders_of(hc: &HcBots, labels: impl Iterator<Item = String>) -> agy::Asked {
    let until = std::time::Instant::now() + ASK_PATIENCE;
    let mut asked = agy::Asked::new();
    for label in labels {
        if asked.contains_key(&label) {
            continue;
        }
        let at = when::now();
        let holders = match until.checked_duration_since(std::time::Instant::now()).filter(|left| !left.is_zero()) {
            Some(left) => hc.holders_within(&label, None, left),
            None => Err(format!("hc not asked about {label}: over {} s", ASK_PATIENCE.as_secs())),
        };
        asked.insert(label, agy::Said { at, holders });
    }
    asked
}

fn home_fail(path: &Path, e: std::io::Error) -> Fail {
    Fail { code: "home", msg: format!("{}: {e}", path.display()), hint: "check the permissions of Yonder's home" }
}

/// Why `name` does not start: the worker `worker` started it.
fn recursion(name: &str, worker: &str) -> Fail {
    Fail { code: "recursion", msg: format!("{name} would be started by the worker {worker}"), hint: "a worker starts no workers nor bots: it says in its report what should be started" }
}

/// A file the bot fills, made with `first` (and its folder) if it is not
/// there, and what it holds.
fn own_file(path: &Path, first: &str) -> Result<String, Fail> {
    use std::io::Write;
    let io = |e: std::io::Error| Fail { code: "home", msg: format!("{}: {e}", path.display()), hint: "check its permissions" };
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(io)?;
    }
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut f) => f.write_all(first.as_bytes()).map(|()| first.to_owned()).map_err(io),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::fs::read_to_string(path).map_err(io),
        Err(e) => Err(io(e)),
    }
}

/// A file a worker reads (made by nobody at its start), and what it holds.
fn read_only(path: &Path) -> Result<String, Fail> {
    std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Fail {
            code: "missing_file",
            msg: format!("{} is not there; a worker's start makes none of its files", path.display()),
            hint: "make it: yonder worker new makes SOUL.md and memory/MEMORY.md, a bot's start USER.md",
        },
        _ => Fail { code: "home", msg: format!("{}: {e}", path.display()), hint: "check its permissions" },
    })
}
