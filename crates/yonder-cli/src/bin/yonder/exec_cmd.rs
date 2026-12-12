//! `yonder bot exec` and `yonder worker exec`: what a bot's or worker's
//! terminal runs (its hc template's command), becoming its harness.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use yonder_core::agy;
use yonder_core::bot::{self, Bot, Kind};
use yonder_core::commands::Harness;
use yonder_core::exec;
use yonder_core::hc::HcBots;
use yonder_core::keychain::{self, Keychain};
use yonder_core::{Store, when};

use super::{Fail, MANUAL, MANUAL_WORKER, chat_manual, hc_for, valid};

/// How long a bot's start waits for another start of it to be done (each
/// of its hc calls is bounded well within it).
const START_PATIENCE: Duration = Duration::from_secs(60);

/// How long a start waits for another writing a folder's agy file.
const FOLDER_PATIENCE: Duration = Duration::from_secs(10);

/// How long a start asks hc, all told, whether starts of agy in its folder
/// still run; those not asked by then are not known.
const ASK_PATIENCE: Duration = Duration::from_secs(20);

fn home_fail(path: &Path, e: std::io::Error) -> Fail {
    Fail { code: "home", msg: format!("{}: {e}", path.display()), hint: "check the permissions of Yonder's home" }
}

/// Becomes the harness of bot (or worker, `kind`) `name`: refuses if a
/// worker started it (its terminal's parent is labelled `yonder.worker`,
/// or `$YONDER_WORKER` is set), or for a bot if it runs in another
/// terminal already, and whenever hc cannot say; labels its terminal
/// (taking the other kind's label away); writes its context
/// (`exec::context`, for a bot the manual's parts on WeChat and Feishu
/// only if it is linked there, for a worker its own manual) to `run/` in
/// Yonder's home (`exec::write_context`) and adds it (and for pi and agy
/// its SOUL.md, USER.md and memory/MEMORY.md) to the harness's system
/// prompt, with its env from the keychain, `YONDER_BOT` (`YONDER_WORKER`;
/// never both) and `YONDER_HOME`, in its cwd. A bot's missing files are
/// made; a worker's are not.
///
/// It goes through its login shell first, holding nothing (yonder runs
/// itself again there, `in_shell`, with its home): a shell slow to start
/// holds no lock, label, start or folder. There it takes its seat
/// ([`Seat`]), labels its terminal, and becomes its harness at once.
/// Failing after, what it took is given back. Returns only on failure.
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
        let me = std::env::current_exe().map_err(|e| Fail { code: "exec_failed", msg: format!("where yonder is: {e}"), hint: "run yonder bot templates again" })?;
        let again: Vec<std::ffi::OsString> = vec![me.into(), kind.word().into(), "exec".into(), "--in-shell".into(), "--home".into(), home.into(), "--".into(), name.into()];
        let argv = exec::login_exec(again);
        let e = std::process::Command::new(&argv[0]).args(&argv[1..]).exec();
        return Err(Fail { code: "exec_failed", msg: format!("its login shell: {e}"), hint: "check SHELL" });
    }
    let linked: Vec<String> = match kind {
        Kind::Worker => Vec::new(),
        Kind::Bot => match Store::open(home).and_then(|s| s.links()) {
            Ok(links) => links.into_iter().filter(|l| l.bot == name && l.state == "linked").map(|l| l.platform).collect(),
            Err(e) => {
                eprintln!("warning: {name}: whether it is linked to WeChat or Feishu is not known ({e}); it starts without the manual's parts on them");
                vec![]
            }
        },
    };
    let keychain = Keychain::from_env();
    let mut values = Vec::new();
    for var in &def.env {
        match keychain.get(&keychain::account(name, var))? {
            Some(value) => values.push((var.as_str(), value)),
            None => {
                return Err(Fail { code: "env_missing", msg: var.clone(), hint: "keep it first: yonder bot env set <bot> <variable> < value-file" });
            }
        }
    }
    let (soul_path, user_path, memory_path) = (b.dir.join(exec::SOUL), home.join(exec::USER), exec::memory_path(&b.dir));
    let read = match kind {
        Kind::Worker => Some((read_only(&soul_path)?, read_only(&user_path)?, read_only(&memory_path)?)),
        Kind::Bot => None,
    };
    let hc = hc_for(home)?;
    match hc.started_by_worker(&terminal) {
        Ok(Some((_, worker))) => return Err(recursion(name, &worker)),
        Ok(None) => {}
        Err(e) => return Err(Fail { code: "recursion_unknown", msg: format!("whether a worker started {name} is not known ({e})"), hint: "it starts once hc says who started it; try again" }),
    }
    let run = home.join("run");
    let seat = Seat::take(kind, name, &run, &hc, &terminal)?;
    let mut labels = vec![exec::label_of(kind, name), format!("{}=", kind.other().label_key())];
    labels.extend(b.labels.iter().cloned());
    if let Err(e) = hc.label(&terminal, &labels) {
        seat.leave(name);
        return Err(Fail {
            code: "label_failed",
            msg: format!("{name}: its terminal is not labelled ({e})"),
            hint: "it starts only labelled, for reminders, the app and its next start to find it; try again",
        });
    }
    let mut folder = None;
    let failed = (|| -> Result<std::io::Error, Fail> {
        let (soul, user, memory) = match read {
            Some(read) => read,
            None => (own_file(&soul_path, "")?, own_file(&user_path, "")?, own_file(&memory_path, &bot::new_memory(name))?),
        };
        let manual = match kind {
            Kind::Worker => MANUAL_WORKER.to_owned(),
            Kind::Bot if linked.is_empty() => MANUAL.to_owned(),
            Kind::Bot => {
                let platforms: Vec<&str> = linked.iter().map(String::as_str).collect();
                let answers = !matches!(Harness::of(Some(exec::program(&def.harness))), Harness::Other);
                format!("{MANUAL}\n{}", chat_manual(&platforms, answers))
            }
        };
        let text = exec::context(kind, def, (&soul_path, &soul), (&user_path, &user), (&memory_path, &memory), &manual);
        let own = [soul_path.as_path(), &user_path, &memory_path];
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
        if exec::program(&def.harness) == "agy" {
            let goes_on = kind == Kind::Bot && (def.keep || !linked.is_empty());
            let (resume, change) = agy_start(home, &b, goes_on, cwd.as_deref(), &real, &hc, &terminal)?;
            folder = Some(change);
            if let Some(id) = resume {
                eprintln!("{name}: going on with conversation {id}");
                argv.extend(["--conversation".to_owned(), id]);
            }
        }
        // In its login shell already: it becomes its harness, in its
        // folder as it resolved (where agy's history and the folder's file
        // say it runs), its PWD that, as a shell starting there has it.
        let mut command = std::process::Command::new(&argv[0]);
        command.args(&argv[1..]).envs(values).env(kind.env(), name).env_remove(kind.other().env()).env("YONDER_HOME", home);
        Ok(command.current_dir(&real).env("PWD", &real).exec())
    })();
    let fail = match failed {
        Ok(e) => Fail { code: "exec_failed", msg: format!("{}: {e}", def.harness), hint: "check the harness with yonder bot check --live" },
        Err(fail) => fail,
    };
    // Not started: nothing says it runs here, nor that it ran agy there.
    if let Some(change) = folder {
        match agy::undo(&change, FOLDER_PATIENCE) {
            Ok(true) => {}
            Ok(false) => eprintln!("warning: {}: written since by another start; only this one's run taken out", change.path.display()),
            Err(e) => eprintln!("warning: {}: not given back ({e})", change.path.display()),
        }
    }
    seat.leave(name);
    if let Err(e) = hc.label(&terminal, &[format!("{}=", kind.label_key())]) {
        eprintln!("warning: {name}: its terminal's {} label is not taken away ({e})", kind.label_key());
    }
    Err(fail)
}

/// What a start holds of its name till it becomes its harness. A bot runs
/// in one terminal (its messages and answers go to that one): its lock is
/// held from looking for another terminal of it until exec (let go with
/// it), and its start is written down for the next start to see while hc
/// does not yet see its harness there (`exec::occupied`). A worker, as
/// many at once as asked, holds nothing.
enum Seat {
    Bot { starting: PathBuf, _lock: exec::Lock },
    Worker,
}

impl Seat {
    fn take(kind: Kind, name: &str, run: &Path, hc: &HcBots, terminal: &str) -> Result<Seat, Fail> {
        if kind == Kind::Worker {
            return Ok(Seat::Worker);
        }
        let path = exec::start_lock(run, name);
        let held = || Fail { code: "running_unknown", msg: format!("another start of {name} held its lock for {} s", START_PATIENCE.as_secs()), hint: "try again; whether it runs is not known" };
        let lock = exec::Lock::take(&path, START_PATIENCE).map_err(|e| home_fail(&path, e))?.ok_or_else(held)?;
        let now = when::now();
        let holders = hc.holders(&exec::label_of(kind, name), Some(terminal)).map_err(|e| Fail {
            code: "running_unknown",
            msg: format!("whether {name} already runs is not known ({e})"),
            hint: "it starts once hc says; try again",
        })?;
        let starting = exec::starting_path(run, name);
        let other = exec::occupied(&holders, std::fs::read_to_string(&starting).ok().as_deref(), now);
        if !other.is_empty() {
            return Err(Fail { code: "running", msg: format!("{name} already runs in {}", other.join(", ")), hint: "talk to it there (hc attach), or end it first (hc kill)" });
        }
        std::fs::write(&starting, format!("{terminal} {now}\n")).map_err(|e| home_fail(&starting, e))?;
        Ok(Seat::Bot { starting, _lock: lock })
    }

    /// Not started: its start no longer written down (its lock still held
    /// till it returns).
    fn leave(&self, name: &str) {
        if let Seat::Bot { starting, .. } = self
            && let Err(e) = std::fs::remove_file(starting)
        {
            eprintln!("warning: {name}: {}: {e}", starting.display());
        }
    }
}

/// The conversation agy goes on with for `b` in `folder` (its cwd as it
/// resolves), if any, and what its start wrote there (`agy::Folder`):
/// what is so is gathered here, what to do is `agy::decide`'s. A bot
/// `goes_on` if the owner talks to it (kept, or linked).
fn agy_start(home: &Path, b: &Bot, goes_on: bool, cwd: Option<&Path>, folder: &Path, hc: &HcBots, terminal: &str) -> Result<(Option<String>, agy::Change), Fail> {
    let path = agy::state_path(&home.join("run"), folder);
    let user_home = std::env::var_os("HOME");
    let me = agy::Agent { kind: b.kind, name: b.name.clone() };
    // hc is asked before the folder's lock is taken, once a label: what it
    // says holds for the starts there were then, as of when it said it.
    let seen = agy::read_state(&path).map(|s| s.runs).unwrap_or_default();
    let asked = holders_of(hc, seen.iter().filter(|r| r.terminal != terminal).map(|r| r.agent.label()));
    let held = || home_fail(&path, std::io::Error::other(format!("held by another start for over {} s", FOLDER_PATIENCE.as_secs())));
    let taken = agy::Folder::take(&path, FOLDER_PATIENCE).map_err(|e| home_fail(&path, e))?.ok_or_else(held)?;
    let (running, unsure) = agy::still_running(&taken.state().runs, &seen, &asked, terminal);
    let goes_on = goes_on.then(|| agy::GoingOn {
        alone: agy::alone(home, user_home.as_ref(), &me, cwd, &running, unsure.as_deref()),
        history: user_home.as_ref().and_then(|h| agy::History::read(Path::new(h))),
    });
    let now = when::now();
    let decision = agy::decide(&taken.state().owner, &agy::Facts { me: me.clone(), folder: folder.to_owned(), goes_on, now });
    if let Some(why) = &decision.afresh {
        eprintln!("{}: {why}; it starts afresh", b.name);
    }
    let me = agy::Run { terminal: terminal.to_owned(), agent: me, at: now, id: agy::Run::new_id() };
    let change = taken.write(decision.owner, running, me).map_err(|e| home_fail(&path, e))?;
    Ok((decision.resume, change))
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
        let said = match until.checked_duration_since(std::time::Instant::now()).filter(|left| !left.is_zero()) {
            Some(left) => hc.holders_within(&label, None, left),
            None => Err(format!("hc not asked about {label}: over {} s", ASK_PATIENCE.as_secs())),
        };
        asked.insert(label, (said, at));
    }
    asked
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
