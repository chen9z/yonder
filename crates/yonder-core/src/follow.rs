//! `yonder follow` (ADR 0075): what a screen looks at (`herdc_transcript::
//! follow`), told to it as it changes, for as long as its line stands. All
//! the looking is done here, on the computer: the agents come from `hc
//! events`, a session is read once its file changed, the ledger once
//! somebody wrote to it. The screen asks nothing again.
//!
//! It ends when the screen does (its line closed, or a word no longer goes
//! out), and keeps nothing: started again, it goes on from what the screen
//! says it has.

use std::cell::Cell;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use herdc_model::events::Terminals;
use herdc_transcript::Harness;
use herdc_transcript::feed::{Asked, Cursor, Out};
use herdc_transcript::follow::{Looks, PROTOCOL, Talk, Told, changed};
use serde_json::{Value, json};

use crate::feed::{Files, answer_from};
use crate::hc::HcBots;
use crate::store::Store;
use crate::when;

/// What is over is told for so many days.
pub const DAYS: i64 = 14;

/// How often the files are looked at (not read) while something is read
/// from them, and with only the ledger to follow.
const TICK: Duration = Duration::from_millis(250);
const SLOW_TICK: Duration = Duration::from_secs(1);
/// A word at least this often to a screen that wants one ([`Looks::beat`]).
const BEAT: Duration = Duration::from_secs(4);
/// Reading takes this part of the time at most: a long session changes
/// many times a second while its agent works.
const AT_MOST: u32 = 10;
/// What an agent said last, at most this often.
const LASTS: Duration = Duration::from_secs(1);
/// A session not found yet, or not read, is looked for again after.
const AGAIN: Duration = Duration::from_secs(3);
/// On another machine a file can't be looked at from here: read again this
/// often while its agent works, else.
const FAR: (Duration, Duration) = (Duration::from_secs(2), Duration::from_secs(10));
/// What a terminal shows, while its agent works, else.
const SCREEN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(2));
/// Some of what the owner follows changes by time alone.
const BY_TIME: Duration = Duration::from_secs(30);
/// hc's events ended (its core started again): asked for again after.
const HC_AGAIN: Duration = Duration::from_secs(1);

pub enum Word {
    /// All the screen looks at from now on.
    Looks(Looks),
    /// A line of hc's events; none: they ended.
    Events(Option<Vec<u8>>),
    /// The screen is gone.
    Gone,
}

pub struct Follow<'a> {
    pub hc: &'a HcBots,
    /// Yonder's home.
    pub home: &'a Path,
}

impl Follow<'_> {
    /// Tells what `words` say is looked at, till the screen is gone or
    /// Yonder stops (`to`: where `words` come from, for hc's events too).
    pub fn run(&self, to: Sender<Word>, words: Receiver<Word>, tell: &mut dyn FnMut(&Told) -> io::Result<()>) -> io::Result<()> {
        let events = Events::follow(HcBots { bin: self.hc.bin.clone(), stop: self.hc.stop }, to);
        let told = Cell::new(Instant::now());
        let mut tell = |t: &Told| {
            told.set(Instant::now());
            tell(t)
        };
        tell(&Told::Header { protocol: PROTOCOL })?;
        let mut s = State { hc: self.hc, home: self.home, looks: Looks::default(), terminals: None, over: false, agents: Vec::new(), listed: None, files: Files::default(), talk: None, lasts: HashMap::new(), matters: None };
        let mut wait = Duration::ZERO;
        loop {
            let mut next = match words.recv_timeout(wait) {
                Ok(word) => Some(word),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            // All that came together, then one look at what is so.
            let mut moved = false;
            while let Some(word) = next {
                match word {
                    Word::Gone => return Ok(()),
                    Word::Looks(looks) => s.looks(looks),
                    Word::Events(line) => moved |= s.moved(line),
                }
                next = words.try_recv().ok();
            }
            if self.hc.stop.load(Ordering::Relaxed) {
                break;
            }
            if moved {
                s.agents = s.terminals.as_ref().map(agents).unwrap_or_default();
            }
            let more = s.look(&mut tell)?;
            wait = match (&s.looks, more) {
                (_, true) => Duration::ZERO,
                (l, _) if l.talk.is_some() || l.lasts => TICK,
                _ => SLOW_TICK,
            };
            if s.looks.beat && told.get().elapsed() >= BEAT {
                tell(&Told::Beat)?;
            }
        }
        drop(events);
        Ok(())
    }
}

/// hc's events, asked for again whenever they end; dropped, they stop.
struct Events(Arc<Mutex<(bool, Option<Child>)>>);

impl Events {
    fn follow(hc: HcBots, to: Sender<Word>) -> Events {
        let running = Arc::new(Mutex::new((false, None::<Child>)));
        let kept = running.clone();
        std::thread::spawn(move || {
            loop {
                let out = {
                    let mut kept = kept.lock().unwrap();
                    if kept.0 {
                        return;
                    }
                    let mut child = hc.events().ok();
                    let out = child.as_mut().and_then(|c| c.stdout.take());
                    kept.1 = child;
                    out
                };
                if let Some(out) = out {
                    let mut lines = BufReader::new(out);
                    let mut line = Vec::new();
                    while lines.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                        if to.send(Word::Events(Some(std::mem::take(&mut line)))).is_err() {
                            break;
                        }
                    }
                }
                end(&mut kept.lock().unwrap().1);
                if to.send(Word::Events(None)).is_err() {
                    return;
                }
                std::thread::sleep(HC_AGAIN);
            }
        });
        Events(running)
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        let mut running = self.0.lock().unwrap();
        running.0 = true;
        end(&mut running.1);
    }
}

fn end(child: &mut Option<Child>) {
    if let Some(mut child) = child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// An agent running in a terminal.
#[derive(Clone, Debug, PartialEq)]
struct Agent {
    address: String,
    harness: Harness,
    pid: Option<u32>,
    turn: u64,
    status: String,
    bot: Option<String>,
    /// What else a list of them shows: changed, it is told again.
    shown: Value,
}

impl Agent {
    /// Its record, as hc has it; None: no agent's terminal.
    fn of(r: &Value) -> Option<Agent> {
        let of = |p: &str| r.pointer(p).and_then(Value::as_str).filter(|s| !s.is_empty());
        let harness = of("/status/app").and_then(Harness::of).or_else(|| of("/foreground/name").and_then(Harness::of))?;
        Some(Agent {
            address: of("/address")?.to_owned(),
            harness,
            pid: r["pid"].as_u64().and_then(|p| u32::try_from(p).ok()),
            turn: r["turn"].as_u64().unwrap_or(0),
            status: of("/status/state").unwrap_or_default().to_owned(),
            bot: of("/labels/yonder.bot").map(str::to_owned),
            shown: json!([r["name"], r["parent"], r["template"], of("/foreground/cwd").or_else(|| of("/cwd")), r["labels"]["herdr.space"], r["labels"]["herdr.tab"]]),
        })
    }

    fn far(&self) -> bool {
        self.address.contains('/')
    }

    fn works(&self) -> bool {
        self.status == "working"
    }

    /// How often `each` is, as it is now.
    fn every(&self, each: (Duration, Duration)) -> Duration {
        if self.works() { each.0 } else { each.1 }
    }
}

fn agents(terminals: &Terminals) -> Vec<Agent> {
    terminals.all().iter().filter(|t| t["state"] == "live").filter_map(Agent::of).collect()
}

/// A session as read last: when it is to be read again.
#[derive(Default)]
struct Reading {
    /// Whose it was then.
    whose: Option<(Harness, Option<u32>, u64)>,
    path: Option<String>,
    stamp: Option<(u64, i64, i64, u64)>,
    cursor: Option<Cursor>,
    at: Option<Instant>,
    took: Duration,
    /// Why it couldn't be read.
    wrong: Option<String>,
}

impl Reading {
    /// Whether it may have changed, read at most each `least`.
    fn due(&self, agent: &Agent, least: Duration) -> bool {
        let Some(since) = self.at.map(|at| at.elapsed()) else { return true };
        if self.whose != Some((agent.harness, agent.pid, agent.turn)) {
            return true;
        }
        if since < least.max(self.took * AT_MOST) {
            return false;
        }
        match &self.path {
            Some(_) if self.wrong.is_some() => since >= AGAIN,
            Some(_) if agent.far() => since >= agent.every(FAR),
            Some(path) => stamp(path) != self.stamp,
            None => since >= AGAIN,
        }
    }

    /// Reads it: the answer.
    fn read(&mut self, s: &mut Reads, agent: &Agent, earlier: bool, last: bool) -> Vec<Out> {
        let asked = Asked { harness: agent.harness, terminal: agent.address.clone(), pid: agent.pid, turn: agent.turn, cursor: self.cursor.clone(), earlier, calls: Vec::new(), last };
        let begun = Instant::now();
        // As it was before: written to meanwhile, it is read again.
        let before = self.path.as_deref().and_then(stamp);
        let outs = answer_from(s.hc, s.hc.stop, s.files, &asked);
        (self.whose, self.at, self.took, self.wrong) = (Some((agent.harness, agent.pid, agent.turn)), Some(Instant::now()), begun.elapsed(), None);
        for o in &outs {
            match o {
                Out::Log { path, cursor, .. } => {
                    self.stamp = if *path == self.path { before } else { None };
                    (self.path, self.cursor) = (path.clone(), Cursor::decode(cursor));
                }
                Out::Error { message, .. } => self.wrong = Some(message.clone()),
                _ => {}
            }
        }
        outs
    }
}

/// What a session is read with.
struct Reads<'a> {
    hc: &'a HcBots,
    files: &'a mut Files,
}

/// Other bytes in `path` now, and this is another.
fn stamp(path: impl AsRef<Path>) -> Option<(u64, i64, i64, u64)> {
    std::fs::metadata(path).ok().map(|m| (m.len(), m.mtime(), m.mtime_nsec(), m.ino()))
}

/// The conversation on the screen.
struct Talking {
    look: Talk,
    reading: Reading,
    /// Whether anything of this look was told, and what couldn't be read.
    told: bool,
    wrong: Option<String>,
    earlier: u32,
    /// What its terminal showed, and its agent's status then.
    shows: Option<(String, String)>,
    looked: Option<Instant>,
}

/// What the owner follows, as told.
struct Followed {
    store: Option<Store>,
    /// What the screen has: its mark, and all of it once told.
    mark: String,
    all: Option<Value>,
    said: bool,
    /// As it was read: the ledger, the definitions, when.
    written: Option<i64>,
    defined: Vec<Option<(u64, i64, i64, u64)>>,
    at: Instant,
}

struct State<'a> {
    hc: &'a HcBots,
    home: &'a Path,
    looks: Looks,
    /// None: hc hasn't said yet, or (`over`) no longer does.
    terminals: Option<Terminals>,
    over: bool,
    agents: Vec<Agent>,
    /// The agents last told ([`Looks::agents`]); None: hc doesn't say.
    listed: Option<(Option<Vec<Agent>>, Value)>,
    files: Files,
    talk: Option<Talking>,
    /// By terminal, what it said last as told.
    lasts: HashMap<String, (Reading, Option<String>)>,
    matters: Option<Followed>,
}

impl State<'_> {
    fn looks(&mut self, looks: Looks) {
        match (&looks.talk, &mut self.talk) {
            (Some(new), Some(now)) if (&new.t, new.n) == (&now.look.t, now.look.n) => now.look = new.clone(),
            (Some(new), _) => {
                let reading = Reading { cursor: new.cursor.as_deref().and_then(Cursor::decode), ..Reading::default() };
                // Those asked for before are in what the screen has.
                self.talk = Some(Talking { look: new.clone(), reading, told: false, wrong: None, earlier: new.earlier, shows: None, looked: None });
            }
            (None, _) => self.talk = None,
        }
        match &looks.matters {
            Some(mark) if self.matters.is_none() => self.matters = Some(Followed { store: None, mark: mark.clone(), all: None, said: false, written: None, defined: Vec::new(), at: Instant::now() }),
            Some(_) => {}
            None => self.matters = None,
        }
        if !looks.agents {
            self.listed = None;
        }
        self.looks = looks;
    }

    /// Takes in a line of hc's events; whether the terminals changed.
    fn moved(&mut self, line: Option<Vec<u8>>) -> bool {
        self.over = line.is_none();
        match (line, &mut self.terminals) {
            (Some(line), Some(t)) => t.push(&line).terminals,
            (Some(line), none) => {
                *none = serde_json::from_slice::<Value>(&line).ok().filter(|v| v["terminals"].is_array()).map(|v| Terminals::new(&v));
                true
            }
            (None, t) => {
                *t = None;
                true
            }
        }
    }

    /// Tells what changed of all that is looked at; whether more is due now.
    fn look(&mut self, tell: &mut dyn FnMut(&Told) -> io::Result<()>) -> io::Result<bool> {
        self.talk(tell)?;
        self.agents(tell)?;
        self.matters(tell)?;
        self.last(tell)
    }

    fn talk(&mut self, tell: &mut dyn FnMut(&Told) -> io::Result<()>) -> io::Result<()> {
        // What runs isn't known yet: nothing to say of it.
        let (Some(k), Some(_)) = (&mut self.talk, &self.terminals) else { return Ok(()) };
        let n = k.look.n;
        let Some(agent) = self.agents.iter().find(|a| a.address == k.look.t) else {
            let wrong = "no conversation: not an agent's terminal";
            if k.wrong.as_deref() != Some(wrong) {
                (k.told, k.wrong) = (true, Some(wrong.into()));
                let outs = vec![Out::Header { protocol: herdc_transcript::feed::PROTOCOL }, Out::Error { code: "terminal".into(), message: wrong.into() }, Out::End { ok: false }];
                tell(&Told::Talk { n, earlier: k.earlier, outs })?;
            }
            return Ok(());
        };
        let earlier = k.look.earlier > k.earlier && k.told;
        if earlier || !k.told || k.reading.due(agent, TICK) {
            let path = k.reading.path.clone();
            let outs = k.reading.read(&mut Reads { hc: self.hc, files: &mut self.files }, agent, earlier, false);
            if earlier {
                k.earlier = k.look.earlier;
            }
            let same = path == k.reading.path && match &k.reading.wrong {
                Some(wrong) => k.wrong.as_ref() == Some(wrong),
                None => k.wrong.is_none() && (path.is_none() || outs.iter().any(|o| matches!(o, Out::Unchanged))),
            };
            k.wrong = k.reading.wrong.clone();
            if earlier || !k.told || !same {
                k.told = true;
                tell(&Told::Talk { n, earlier: k.earlier, outs })?;
            }
        }
        let every = agent.every(SCREEN);
        // At once as its status changes: a turn over and the next begun
        // between two looks would leave the last one's screen there.
        let other = k.shows.as_ref().is_some_and(|(status, _)| *status != agent.status);
        if k.look.screen && matches!(agent.harness, Harness::Pi | Harness::Codex | Harness::Agy) && (other || k.looked.is_none_or(|at| at.elapsed() >= every)) {
            k.looked = Some(Instant::now());
            if let Ok(text) = self.hc.shows(&agent.address)
                && k.shows.as_ref().is_none_or(|(status, was)| (status, was) != (&agent.status, &text))
            {
                tell(&Told::Screen { n, status: agent.status.clone(), text: text.clone() })?;
                k.shows = Some((agent.status.clone(), text));
            }
        }
        Ok(())
    }

    /// What one agent said last, of those that may have said something;
    /// whether there are more. One at a time: finding a session takes a
    /// moment, and the conversation on the screen doesn't wait for all.
    fn last(&mut self, tell: &mut dyn FnMut(&Told) -> io::Result<()>) -> io::Result<bool> {
        if !self.looks.lasts {
            return Ok(false);
        }
        let agents = &self.agents;
        self.lasts.retain(|t, _| agents.iter().any(|a| a.address == *t));
        // On another machine only a bot's: each takes long to ask.
        let mut due = self.agents.iter().filter(|a| a.bot.is_some() || !a.far()).filter(|a| self.lasts.get(&a.address).is_none_or(|(r, _)| r.due(a, LASTS)));
        let Some(agent) = due.next() else { return Ok(false) };
        let more = due.next().is_some();
        let (reading, was) = self.lasts.entry(agent.address.clone()).or_default();
        let outs = reading.read(&mut Reads { hc: self.hc, files: &mut self.files }, agent, false, true);
        if let Some(line) = outs.into_iter().find_map(|o| if let Out::Row(line) = o { Some(line) } else { None }) {
            let now = serde_json::to_string(&line).unwrap_or_default();
            if was.as_ref() != Some(&now) {
                *was = Some(now);
                tell(&Told::Last { t: agent.address.clone(), bot: agent.bot.clone(), line })?;
            }
        }
        Ok(more)
    }

    fn agents(&mut self, tell: &mut dyn FnMut(&Told) -> io::Result<()>) -> io::Result<()> {
        if !self.looks.agents {
            return Ok(());
        }
        if self.terminals.is_none() && !self.over {
            return Ok(());
        }
        let now = self.terminals.as_ref().map(|_| self.agents.clone());
        if self.listed.as_ref().is_some_and(|(was, _)| *was == now) {
            return Ok(());
        }
        let (agents, wrong) = match list(self.hc, self.home, &self.agents) {
            Ok(agents) if now.is_some() => (agents, None),
            Ok(_) => (Value::Null, Some("hc events ended".to_owned())),
            Err(wrong) => (Value::Null, Some(wrong)),
        };
        let said = json!([agents, wrong]);
        if self.listed.as_ref().is_none_or(|(_, was)| *was != said) {
            tell(&Told::Agents { agents, wrong })?;
        }
        self.listed = Some((now, said));
        Ok(())
    }

    fn matters(&mut self, tell: &mut dyn FnMut(&Told) -> io::Result<()>) -> io::Result<()> {
        let Some(m) = &mut self.matters else { return Ok(()) };
        if m.store.is_none() {
            m.store = Store::open(self.home).ok();
        }
        let Some(store) = &m.store else { return Ok(()) };
        let (written, defined) = (store.written().ok(), definitions(self.home));
        if m.said && written == m.written && defined == m.defined && m.at.elapsed() < BY_TIME {
            return Ok(());
        }
        let now = when::now();
        let Ok(all) = store.followed(now - DAYS * 86_400, now) else { return Ok(()) };
        (m.written, m.defined, m.at) = (written, defined, Instant::now());
        let mark = all["mark"].as_str().unwrap_or_default().to_owned();
        if mark == m.mark {
            if !m.said {
                tell(&Told::Same)?;
            }
        } else {
            tell(&match &m.all {
                Some(was) => Told::Changed { set: changed(was, &all) },
                None => Told::Matters { all: all.clone() },
            })?;
        }
        (m.said, m.mark, m.all) = (true, mark, Some(all));
        Ok(())
    }
}

/// The files that say what bots and workers there are, as they are now.
fn definitions(home: &Path) -> Vec<Option<(u64, i64, i64, u64)>> {
    let each = |kind: &str, file: &'static str| {
        let mut all: Vec<PathBuf> = std::fs::read_dir(home.join(kind)).into_iter().flatten().flatten().map(|e| e.path().join(file)).collect();
        all.sort();
        all
    };
    [vec![crate::home::config_path(home)], each("bots", "bot.toml"), each("workers", "worker.toml")].concat().iter().map(stamp).collect()
}

/// The agents as a list shows them, bots first, the one talked to first
/// (`config::Web`) before them; where each is, `hc ls` says.
fn list(hc: &HcBots, home: &Path, agents: &[Agent]) -> Result<Value, String> {
    let lead = crate::edit::lead(home).unwrap_or_default();
    let mut all: Vec<Value> = hc
        .terminals()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|t| {
            let a = agents.iter().find(|a| t["address"] == a.address.as_str())?;
            Some(json!({"address": a.address, "harness": a.harness.name(), "status": t["status"], "where": t["where"], "turn": t["turn"], "bot": a.bot, "lead": a.bot.is_some() && a.bot == lead, "name": t["name"], "template": t["template"], "parent": t["parent"], "cwd": t["cwd"]}))
        })
        .collect();
    all.sort_by_key(|a| (a["lead"] != true, a["bot"].is_null(), a["bot"].as_str().unwrap_or_default().to_owned(), a["where"].as_str().unwrap_or_default().to_owned()));
    Ok(Value::from(all))
}
