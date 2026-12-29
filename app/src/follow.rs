//! What the app looks at, told by Yonder on the computer as it changes
//! (`yonder follow`, `docs/adr/0075`): the conversation on the screen,
//! what each agent said last, what the person follows. It runs beside the
//! core's own line, over the same SSH connection, for as long as that
//! stands; nothing is asked again and again.
//!
//! The line gone, or silent though a word comes now and then
//! ([`SILENT`]), it is started again once the computer is reached, and
//! goes on from what is here ([`Has`]).

use crate::link::Runs;
use crate::live::Live;
use herdc_engine::tools::transcript::feed::Out;
use herdc_engine::tools::transcript::follow::{Looks, Talk, Told, PROTOCOL};
use herdc_engine::Engine;
use nsh_core::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, watch, Notify};
use tokio::time::{sleep, timeout, Instant};

/// Nothing heard for this long though looked at (a word comes every 4 s):
/// the line is checked, and dialed again if it is gone.
const SILENT: Duration = Duration::from_secs(9);
/// How long starting it may take.
const START: Duration = Duration::from_secs(20);

/// Of a conversation looked at.
pub enum Heard {
    /// An answer; `earlier`, how often earlier lines were asked for by it.
    Talk { earlier: u32, outs: Vec<Out> },
    /// What its terminal shows, and its agent's status then.
    Screen(String, String),
    /// Nothing is told for now; started again, an answer comes again.
    Lost,
    /// Why Yonder there tells nothing.
    Wrong(String),
}

enum Word {
    Told(Told),
    Lost,
    Wrong(String),
}

/// What is here already, for one started again to go on from.
#[derive(Default)]
struct Has {
    mark: String,
    /// Which look, and its cursor.
    talk: Option<(u64, Option<String>)>,
}

/// Which look is on, and who hears of it.
type Hearing = Option<(u64, mpsc::UnboundedSender<Heard>)>;

#[derive(Clone)]
pub struct Following {
    looks: Arc<watch::Sender<Looks>>,
    has: Arc<Mutex<Has>>,
    again: Arc<Notify>,
    /// Goes up as what the person follows is told.
    matters: Arc<watch::Sender<u64>>,
    talk: Rc<RefCell<Hearing>>,
    nth: Rc<Cell<u64>>,
}

impl Default for Following {
    fn default() -> Self {
        Following { looks: Arc::new(watch::Sender::new(Looks::default())), has: Default::default(), again: Default::default(), matters: Arc::new(watch::Sender::new(0)), talk: Default::default(), nth: Default::default() }
    }
}

impl Following {
    /// Changes what is looked at.
    pub fn look(&self, to: impl FnOnce(&mut Looks)) {
        self.looks.send_if_modified(|l| {
            let was = l.clone();
            to(l);
            *l != was
        });
    }

    /// The conversation in terminal `t` is on the screen, all up to
    /// `cursor` here: which look this is, and what comes of it.
    pub fn talk(&self, t: String, cursor: Option<String>) -> (u64, mpsc::UnboundedReceiver<Heard>) {
        let n = self.nth.get() + 1;
        self.nth.set(n);
        let (to, heard) = mpsc::unbounded_channel();
        *self.talk.borrow_mut() = Some((n, to));
        self.has.lock().unwrap().talk = Some((n, cursor.clone()));
        self.look(|l| l.talk = Some(Talk { t, n, cursor, earlier: 0, screen: true }));
        (n, heard)
    }

    /// Look `n` is over (another may have begun since).
    pub fn leave(&self, n: u64) {
        if self.talk.borrow().as_ref().is_some_and(|(now, _)| *now == n) {
            *self.talk.borrow_mut() = None;
            self.has.lock().unwrap().talk = None;
            self.look(|l| l.talk = None);
        }
    }

    /// What look `n` has now.
    pub fn had(&self, n: u64, cursor: Option<String>) {
        if let Some((now, had)) = &mut self.has.lock().unwrap().talk
            && *now == n
        {
            *had = cursor;
        }
    }

    /// Earlier lines, once more.
    pub fn earlier(&self, n: u64) {
        self.look(|l| {
            if let Some(t) = l.talk.as_mut().filter(|t| t.n == n) {
                t.earlier += 1;
            }
        });
    }

    pub fn matters(&self) -> watch::Receiver<u64> {
        self.matters.subscribe()
    }

    fn hear(&self, n: Option<u64>, heard: Heard) {
        if let Some((now, to)) = &*self.talk.borrow()
            && n.is_none_or(|n| n == *now)
        {
            let _ = to.send(heard);
        }
    }
}

/// Follows for as long as `live` lasts.
pub fn start(live: &Live, runs: Runs) {
    let follow = live.follow.clone();
    follow.has.lock().unwrap().mark = crate::matters::known_by(live).unwrap_or_default();
    follow.look(|l| l.matters = Some(String::new()));
    {
        let follow = follow.clone();
        effect(move || {
            let beat = crate::desk::in_sight();
            follow.look(|l| l.beat = beat);
        });
    }
    let (told, yonder) = watch::channel(None::<String>);
    {
        let view = live.view;
        effect(move || {
            let now = view.with(|v| crate::reminders::yonder_any(&v.templates));
            told.send_if_modified(|was| std::mem::replace(was, now.clone()) != now);
        });
    }
    let (to, mut words) = mpsc::unbounded_channel();
    crate::link::runtime().spawn(run(live.engine.clone(), runs, yonder, follow.looks.subscribe(), follow.has.clone(), follow.again.clone(), to));
    let live = live.clone();
    spawn(async move {
        while let Some(word) = words.recv().await {
            let told = match word {
                Word::Told(told) => told,
                Word::Lost => {
                    follow.hear(None, Heard::Lost);
                    continue;
                }
                Word::Wrong(why) => {
                    log::warn!("yonder follow: {why}");
                    follow.hear(None, Heard::Wrong(why));
                    continue;
                }
            };
            let took = match told {
                Told::Talk { n, earlier, outs } => {
                    follow.hear(Some(n), Heard::Talk { earlier, outs });
                    continue;
                }
                Told::Screen { n, status, text } => {
                    follow.hear(Some(n), Heard::Screen(status, text));
                    continue;
                }
                Told::Last { t, bot, line } => {
                    crate::lasts::took(&live.computer.id(), &t, bot.as_deref(), line);
                    continue;
                }
                Told::Matters { all } => crate::matters::took(&live, all),
                Told::Changed { set } => crate::matters::changed(&live, &set),
                Told::Same => true,
                Told::Header { .. } | Told::Agents { .. } | Told::Beat => continue,
            };
            // It doesn't fit what is here: all of it.
            follow.has.lock().unwrap().mark = crate::matters::known_by(&live).filter(|_| took).unwrap_or_default();
            if !took {
                follow.again.notify_one();
            }
            follow.matters.send_modify(|n| *n += 1);
        }
    });
}

/// Keeps one going while the computer is reached.
async fn run(engine: Engine, runs: Runs, mut yonder: watch::Receiver<Option<String>>, mut looks: watch::Receiver<Looks>, has: Arc<Mutex<Has>>, again: Arc<Notify>, to: mpsc::UnboundedSender<Word>) {
    let mut clients = engine.clients();
    let mut pause = Duration::from_millis(500);
    loop {
        let (core, line) = (clients.borrow_and_update().clone(), yonder.borrow_and_update().clone());
        let (Some(core), Some(line)) = (core, line) else {
            tokio::select! {
                gone = clients.changed() => if gone.is_err() { return },
                gone = yonder.changed() => if gone.is_err() { return },
            }
            continue;
        };
        let since = Instant::now();
        let ended = tokio::select! {
            ended = told(&engine, &runs, &line, &mut looks, &has, &to) => ended,
            _ = core.closed() => Ok(()),
            _ = again.notified() => Ok(()),
        };
        let word = ended.map_or_else(Word::Wrong, |()| Word::Lost);
        if to.send(word).is_err() {
            return;
        }
        if core.is_closed() || since.elapsed() > Duration::from_secs(5) {
            pause = Duration::from_millis(500);
            if !core.is_closed() {
                continue;
            }
        }
        // Dialed anew, or not at once: it ended soon.
        tokio::select! {
            gone = clients.changed() => if gone.is_err() { return },
            gone = yonder.changed() => if gone.is_err() { return },
            _ = sleep(pause) => pause = (pause * 2).min(Duration::from_secs(10)),
        }
    }
}

/// Runs it once: tells it what is looked at, hears what it tells. An
/// error: it never began, and why.
async fn told(engine: &Engine, runs: &Runs, line: &str, looks: &mut watch::Receiver<Looks>, has: &Mutex<Has>, to: &mpsc::UnboundedSender<Word>) -> Result<(), String> {
    let herdc_ssh::Exec { stdout: mut out, stdin: mut into, stderr, .. } = timeout(START, runs(format!("{line} follow"))).await.unwrap_or_else(|_| Err("it didn't start in time".into()))?;
    let mut now = looks.borrow_and_update().clone();
    {
        let has = has.lock().unwrap();
        now.matters = now.matters.map(|_| has.mark.clone());
        if let (Some(talk), Some((n, cursor))) = (&mut now.talk, &has.talk)
            && talk.n == *n
        {
            talk.cursor.clone_from(cursor);
        }
    }
    let said = |l: &Looks| serde_json::to_string(l).unwrap_or_default() + "\n";
    if into.write_all(said(&now).as_bytes()).await.is_err() || into.flush().await.is_err() {
        return Ok(());
    }
    let (mut began, mut some, mut bytes) = (false, vec![0; 65536], Vec::new());
    let mut heard = Instant::now();
    loop {
        // Silent though a word was to come: the line is checked, which
        // ends this if it is gone.
        let silent = async {
            sleep(SILENT.saturating_sub(heard.elapsed())).await;
            engine.check().await;
        };
        tokio::select! {
            n = out.read(&mut some) => match n {
                Ok(n @ 1..) => {
                    heard = Instant::now();
                    bytes.extend_from_slice(&some[..n]);
                    // (A long line comes in many pieces: only the new one is searched.)
                    let mut from = bytes.len() - n;
                    while let Some(end) = bytes[from..].iter().position(|b| *b == b'\n').map(|at| from + at) {
                        match serde_json::from_slice(&bytes[..end]) {
                            Ok(Told::Header { protocol }) if protocol != PROTOCOL => return Err(format!("it speaks protocol {protocol}, this {PROTOCOL}")),
                            Ok(told) => {
                                began = true;
                                if to.send(Word::Told(told)).is_err() {
                                    return Ok(());
                                }
                            }
                            // Another version's word.
                            Err(e) => log::debug!("yonder follow: {e}"),
                        }
                        bytes.drain(..=end);
                        from = 0;
                    }
                }
                _ => break,
            },
            gone = looks.changed() => {
                if gone.is_err() {
                    return Ok(());
                }
                let l = looks.borrow_and_update().clone();
                heard = Instant::now();
                if into.write_all(said(&l).as_bytes()).await.is_err() || into.flush().await.is_err() {
                    break;
                }
            }
            _ = silent, if looks.borrow().beat => break,
        }
    }
    if began {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&stderr.lock().unwrap()).lines().next().unwrap_or_default().to_owned();
    if why.is_empty() { Ok(()) } else { Err(why) }
}
