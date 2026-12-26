//! `yonder daemon` (once a binary of its own, yonderd): fires reminders
//! when they are due. Every `daemon.tick_secs` it sends what is due to
//! each bot's own terminal (`hc send`; the terminal labelled
//! `yonder.bot=<name>`) and shows a notification here. It listens to
//! the bots linked to WeChat (`yonder wechat link`), a thread each
//! (`listen`), and delivers what their owners say there as soon as it
//! is heard; once the bot's turn is over, what it said goes back to them
//! (`replies`), looked for every second while one waits. What bots wait
//! for (`waits`) is looked for from a thread of its own, and so are the
//! jobs handed in checked (`jobs`).
//! One per Yonder home; SIGTERM or SIGINT stop it within two seconds.
//! Logs to `logs/yonderd.log` in Yonder's home (the names of its files
//! are yonderd's still, so a home it ran in keeps working).

use std::cell::RefCell;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use yonder_core::config::Config;
use yonder_core::daemon::{Daemon, InstanceLock, LocalNotifier, running_pid};
use yonder_core::hc::Hc;
use yonder_core::history;
use yonder_core::keychain::{Keychain, wechat_account};
use yonder_core::listen::{self, Listeners, News, Polled};
use yonder_core::wechat::Ilink;
use yonder_core::when::{self, format_utc};
use yonder_core::{Store, StoreError, jobs, store, waits};

/// The log is started afresh (the old one kept as `.1`) past this.
const MAX_LOG: u64 = 10 << 20;

static STOP: AtomicBool = AtomicBool::new(false);

/// `yonder daemon [--once [--now <UTC>]]`.
pub fn run(once: bool, now: Option<String>) -> Result<(), super::Fail> {
    rounds(Cli { once, now }).map_err(|(code, msg, hint)| super::Fail { code, msg, hint })
}

struct Cli {
    once: bool,
    now: Option<String>,
}

type Fail = (&'static str, String, &'static str);

/// How many days' copies of the ledger stay in `backups/`.
const BACKUPS_KEPT: usize = 14;

fn rounds(cli: Cli) -> Result<(), Fail> {
    let now = match &cli.now {
        None => None,
        Some(s) => Some(when::parse_utc(s).ok_or(("bad_time", format!("{s:?} is not a UTC time"), "use YYYY-MM-DDTHH:MM:SSZ"))?),
    };
    let config = Config::load_default().map_err(|e| ("config", e.to_string(), "fix the config file"))?;
    let state_err = |e: store::StoreError| {
        let hint = if e.code() == "bad_home" { yonder_core::home::ABSOLUTE } else { "set YONDER_HOME to a writable directory" };
        (e.code(), e.to_string(), hint)
    };
    let dir = store::home_dir().map_err(state_err)?;
    let store = Store::open(&dir).map_err(state_err)?;
    let io_err = |what: &str, e: std::io::Error| ("home", format!("{what}: {e}"), "check the permissions of Yonder's home");
    let Some(_lock) = InstanceLock::acquire(&dir).map_err(|e| io_err("the lock", e))? else {
        let pid = running_pid(&dir).ok().flatten().map_or("another".into(), |p| format!("pid {p}"));
        return Err(("already_running", format!("yonder daemon {pid} uses {}", dir.display()), "stop it first, or use another YONDER_HOME"));
    };
    let log = Rc::new(RefCell::new(Log::open(dir.join("logs"), cli.once).map_err(|e| io_err("the log", e))?));
    for sig in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: the handler only stores to an atomic.
        unsafe { libc::signal(sig, on_signal as *const () as libc::sighandler_t) };
    }

    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let hc = Hc { bin: Hc::bin(&config.hc.bin, &home), home: dir.clone(), stop: &STOP };
    let hc_bin = hc.bin.clone();
    let notifier = LocalNotifier { enabled: config.notify.local, stop: &STOP };
    let to_log = log.clone();
    let mut daemon = Daemon::new(store, hc, notifier, &STOP, Box::new(move |line| to_log.borrow_mut().line(line)))
        .map_err(|e| (e.code(), e.to_string(), "look at ledger.db in Yonder's home"))?;

    if cli.once {
        hear_once(&mut daemon.store, &dir, &mut |line| log.borrow_mut().line(line));
        let now = now.unwrap_or_else(when::now);
        if let Err(e) = waits::round(&mut daemon.store, || now, &STOP, &mut |line| log.borrow_mut().line(line)) {
            log.borrow_mut().line(&format!("looking for what bots wait for failed: {e}"));
        }
        if let Err(e) = jobs::check(&mut daemon.store, || now, &STOP, &mut |line| log.borrow_mut().line(line)) {
            log.borrow_mut().line(&format!("checking the jobs handed in failed: {e}"));
        }
        return daemon.tick(now).map_err(|e| (e.code(), e.to_string(), "try again; the log says more"));
    }
    let tick = Duration::from_secs(config.daemon.tick_secs);
    log.borrow_mut().line(&format!("started, pid {}, a round every {}s", std::process::id(), tick.as_secs()));
    // The web page, once its address can be listened on (the tailnet's
    // comes up after the daemon, at login): tried each round till then.
    let mut web_wait = (!config.web.listen.is_empty()).then(String::new);
    let (news_tx, news) = std::sync::mpsc::channel();
    let mut listeners = Listeners::new(dir.clone(), &STOP, news_tx.clone());
    // Threads of their own: a look may take a minute, a check half an hour.
    let mut looking = Vec::new();
    for (what, round) in [("looking for what bots wait for", (|s, log| waits::round(s, when::now, &STOP, log)) as Round), ("checking the jobs handed in", |s, log| jobs::check(s, when::now, &STOP, log))] {
        let (store, news) = (Store::open(&dir).map_err(state_err)?, news_tx.clone());
        looking.push(std::thread::spawn(move || look_out(store, news, tick, what, round)));
    }
    let mut last = when::now();
    // The ledger copied and the bots' files committed once a day; missed
    // while asleep, at the next round.
    let mut commit_at = history::AT.next_after(last);
    // Pushed from a thread of its own, the rounds going on meanwhile; one at a time.
    let mut pushing: Option<std::thread::JoinHandle<()>> = None;
    while !STOP.load(Ordering::Relaxed) {
        match daemon.store.links() {
            Ok(links) => listeners.keep(&mut daemon.store, &links),
            Err(e) => log.borrow_mut().line(&format!("reading the links to WeChat: {e}")),
        }
        if let Some(was) = &mut web_wait {
            match yonder_core::web::listen(&config.web.listen) {
                Ok(server) => {
                    log.borrow_mut().line(&format!("the web page is at http://{}", config.web.listen));
                    let web = yonder_core::web::Web { hc: hc_bin.clone(), home: dir.clone(), lead: config.web.lead.clone(), stop: &STOP };
                    std::thread::spawn(move || yonder_core::web::serve(server, web));
                    web_wait = None;
                }
                Err(e) if *was != e => {
                    log.borrow_mut().line(&format!("no web page yet: {e}"));
                    *was = e;
                }
                Err(_) => {}
            }
        }
        let started = Instant::now();
        let now = when::now();
        // Far longer than a round: the computer slept. Repeats missed meanwhile go off once.
        if now - last > 5 * tick.as_secs() as i64 {
            log.borrow_mut().line(&format!("woke after {}s", now - last));
        }
        last = now;
        if let Err(e) = daemon.tick(now) {
            log.borrow_mut().line(&format!("round failed: {e}"));
        }
        if commit_at.is_some_and(|at| now >= at) {
            commit_at = history::AT.next_after(now);
            let day = &format_utc(now)[..10];
            match daemon.store.back_up(&dir.join("backups"), day, BACKUPS_KEPT) {
                Ok(to) => log.borrow_mut().line(&format!("copied the ledger to {}", to.display())),
                Err(e) => log.borrow_mut().line(&format!("copying the ledger failed: {e}")),
            }
            let too_big = match history::commit(&dir) {
                Ok(history::Done::Committed(n, too_big)) => {
                    log.borrow_mut().line(&format!("committed {n} files of the bots' in Yonder's home"));
                    too_big
                }
                Ok(history::Done::NoRepo) => {
                    log.borrow_mut().line("Yonder's home is not a git repository of its own; the bots' files are not committed");
                    vec![]
                }
                Ok(history::Done::Nothing(too_big)) => too_big,
                Err(e) => {
                    log.borrow_mut().line(&format!("committing the bots' files failed: {e}"));
                    vec![]
                }
            };
            for f in too_big {
                log.borrow_mut().line(&format!("not committed: {f} is over {} KiB", history::FILE_LIMIT / 1024));
            }
            if pushing.as_ref().is_none_or(|p| p.is_finished()) {
                let (dir, news) = (dir.clone(), news_tx.clone());
                pushing = Some(std::thread::spawn(move || {
                    let line = match history::push(&dir, &STOP) {
                        Ok(Some(n)) => format!("pushed {n} commits of Yonder's home to its upstream"),
                        Ok(None) => return,
                        Err(e) => format!("pushing Yonder's home failed: {e}; tried again after the next day's commit"),
                    };
                    let _ = news.send(News::Log(line));
                }));
            } else {
                log.borrow_mut().line("still pushing Yonder's home from before; not pushed again now");
            }
        }
        // Until the next round, or messages are heard: delivered at once.
        // Meanwhile, while the owner waits for an answer, every second.
        let mut heard = false;
        let mut looked = Instant::now();
        while !STOP.load(Ordering::Relaxed) && started.elapsed() < tick && !heard {
            std::thread::sleep(Duration::from_millis(100));
            if daemon.awaiting() && looked.elapsed() >= Duration::from_secs(1) {
                looked = Instant::now();
                if let Err(e) = daemon.answer_turns(when::now()) {
                    log.borrow_mut().line(&format!("answering the owners failed: {e}"));
                }
            }
            for n in news.try_iter() {
                match n {
                    News::Log(line) => log.borrow_mut().line(&line),
                    News::Heard => heard = true,
                }
            }
        }
    }
    // A push or a look going on ends at STOP, all but at once.
    let stopping = Instant::now();
    while (pushing.as_ref().is_some_and(|p| !p.is_finished()) || looking.iter().any(|l| !l.is_finished())) && stopping.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(20));
    }
    for n in news.try_iter() {
        if let News::Log(line) = n {
            log.borrow_mut().line(&line);
        }
    }
    log.borrow_mut().line("stopped");
    Ok(())
}

/// A round of looks, saying whether somebody is to be told of it.
type Round = fn(&mut Store, &mut dyn FnMut(&str)) -> Result<bool, StoreError>;

/// Makes `round` (`what` it does) every `tick` till `STOP`; whoever is to
/// be told of what it found is told at once.
fn look_out(mut store: Store, news: std::sync::mpsc::Sender<News>, tick: Duration, what: &str, round: Round) {
    let mut trouble = String::new();
    while !STOP.load(Ordering::Relaxed) {
        let started = Instant::now();
        let log = &mut |line: &str| drop(news.send(News::Log(line.into())));
        match round(&mut store, log) {
            Ok(wakes) => {
                trouble.clear();
                if wakes {
                    let _ = news.send(News::Heard);
                }
            }
            Err(e) if e.to_string() != trouble => {
                trouble = e.to_string();
                log(&format!("{what} failed: {e}"));
            }
            Err(_) => {}
        }
        while !STOP.load(Ordering::Relaxed) && started.elapsed() < tick {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// `--once`: one poll of each bot linked to WeChat, before its round.
fn hear_once(store: &mut Store, home: &std::path::Path, log: &mut dyn FnMut(&str)) {
    let links = match store.links() {
        Ok(links) => links,
        Err(e) => return log(&format!("reading the WeChat links: {e}")),
    };
    for mut link in links.into_iter().filter(|l| l.state == "linked" && l.platform == "wechat") {
        let bot = link.bot.clone();
        let token = match Keychain::from_env().get(&wechat_account(&bot)) {
            Ok(Some(token)) => token,
            Ok(None) => {
                log(&format!("{bot}'s WeChat token is not in the keychain; not listening"));
                continue;
            }
            Err(e) => {
                log(&format!("{bot}'s WeChat token: {e}"));
                continue;
            }
        };
        if let Ok(n @ 1..) = store.held_cut_off(&bot, yonder_core::when::now()) {
            log(&format!("{n} of {bot}'s held WeChat messages were being sent when it stopped; they may have arrived, and are not sent again"));
        }
        let ilink = match Ilink::from_env() {
            Ok(ilink) => ilink,
            Err(e) => {
                log(&format!("{bot}'s WeChat: {e}"));
                continue;
            }
        };
        match listen::poll(store, &ilink, &mut link, &token, home) {
            Ok(Polled::Heard(heard, went, typing)) => {
                // Once, nothing else to do meanwhile: shown before the round.
                if let Some(typing) = typing {
                    typing.show(&ilink, &link, &token);
                }
                went.iter().for_each(|l| log(l));
                if let Some(line) = listen::told(&bot, &heard) {
                    log(&line);
                }
            }
            Ok(Polled::Changed) => {}
            Ok(Polled::Revoked) => log(&format!("{bot}'s WeChat no longer takes its token; the link is revoked: yonder wechat link {bot}")),
            Err(e) => log(&format!("{bot}'s WeChat: {e}")),
        }
    }
}

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

/// `yonderd.log`, moved to `yonderd.log.1` when it grows past `MAX_LOG`.
struct Log {
    path: PathBuf,
    file: File,
    max: u64,
    /// Also on stderr (with --once).
    echo: bool,
}

impl Log {
    fn open(dir: PathBuf, echo: bool) -> std::io::Result<Log> {
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("yonderd.log");
        Ok(Log { file: append(&path)?, path, max: MAX_LOG, echo })
    }

    fn line(&mut self, msg: &str) {
        let line = format!("{} {msg}\n", format_utc(when::now()));
        if self.echo {
            eprint!("{line}");
        }
        if self.file.metadata().is_ok_and(|m| m.len() >= self.max) {
            let _ = std::fs::rename(&self.path, self.path.with_extension("log.1"));
            if let Ok(file) = append(&self.path) {
                self.file = file;
            }
        }
        let _ = self.file.write_all(line.as_bytes());
    }
}

fn append(path: &std::path::Path) -> std::io::Result<File> {
    std::fs::OpenOptions::new().create(true).append(true).open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_starts_afresh_when_full() {
        let dir = std::env::temp_dir().join(format!("yonderd-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut log = Log::open(dir.clone(), false).unwrap();
        log.max = 100;
        for i in 0..10 {
            log.line(&format!("line {i} of a log that fills up"));
        }
        let now = std::fs::read_to_string(dir.join("yonderd.log")).unwrap();
        let old = std::fs::read_to_string(dir.join("yonderd.log.1")).unwrap();
        assert!(now.len() < 200 && old.len() < 200, "{now:?} {old:?}");
        assert!(now.ends_with("line 9 of a log that fills up\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
