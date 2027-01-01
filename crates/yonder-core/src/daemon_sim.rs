//! Short histories of yonderd and a WeChat listener, played on a clock of
//! their own against a made-up hc and WeChat and a ledger in a temporary
//! folder: every step is checked for what must hold whatever happens.
//! 1. At most once: no envelope reaches the terminal twice, no answer
//!    the owner twice, no held message WeChat twice.
//! 2. A way out: after a restart nothing is in flight; past its limit
//!    nothing waits; at the end, with its bot gone, everything has ended.
//! 3. No going back: each row moves only along its table (`flight`), so
//!    an end is never left.
//! 4. The owner first: no message to a bot has both the owner's and a
//!    reminder's envelopes.
//!
//! And the owner's message sent to a pi, codex or agy waits for its
//! answer, written with its sending; no other does.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use rusqlite::Connection;

use super::*;
use crate::NewReminder;
use crate::flight::{ANSWER, DELIVERY, HELD, Machine};
use crate::links::Link;
use crate::wechat::Inbound;

/// How sends to the terminal go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Send {
    Ok,
    NotSent,
    Unknown,
    /// It arrives, and yonderd stops before writing so down.
    Crash,
}

/// How what goes to the owner on WeChat goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wechat {
    Ok,
    /// Refused (-2): nothing went.
    Stale,
    Fail,
    /// It went, and what sent it stops before writing so down.
    Crash,
}

#[derive(Clone, Copy, Debug)]
enum Step {
    /// The owner writes; the listener sends what was held, so.
    Say(Wechat),
    /// The owner writes `/help`.
    Command,
    Remind,
    /// WeChat refused one for the owner: held.
    Hold,
    /// A round of yonderd, its sends to the terminal so.
    Round(Send),
    /// The bot ends its turn, its answer in its session file; its
    /// answers to go so.
    Turn(Wechat),
    /// yonderd and the listener stop and start again.
    Restart,
    /// The bot's terminal goes, or one comes (pi and another harness in
    /// turn).
    Terminal,
    /// What was sent, settled again.
    Late,
    /// Past every limit; a round.
    Later,
}

const STEPS: [Step; 18] = [
    Step::Say(Wechat::Ok),
    Step::Say(Wechat::Stale),
    Step::Say(Wechat::Fail),
    Step::Say(Wechat::Crash),
    Step::Command,
    Step::Remind,
    Step::Hold,
    Step::Round(Send::Ok),
    Step::Round(Send::NotSent),
    Step::Round(Send::Unknown),
    Step::Round(Send::Crash),
    Step::Turn(Wechat::Ok),
    Step::Turn(Wechat::Fail),
    Step::Turn(Wechat::Crash),
    Step::Restart,
    Step::Terminal,
    Step::Late,
    Step::Later,
];

/// The made-up world: hc's terminal, the owner's WeChat, the ledger's lock.
#[derive(Default)]
struct World {
    ledger: PathBuf,
    /// The bot's terminal and what runs in it.
    at: Option<(String, String)>,
    terminals: usize,
    status: String,
    turn: u64,
    gone: bool,
    send: Option<Send>,
    answer: Option<Wechat>,
    /// What may have reached each terminal, and what ran there.
    typed: Vec<(String, String)>,
    harness: HashMap<String, String>,
    /// What each owner's message was answered about, each held message
    /// that may have gone.
    told: Vec<String>,
    held_went: Vec<i64>,
    /// Holding the ledger's write lock: what wrote stopped.
    stopped: Option<Connection>,
}

thread_local! {
    static WORLD: RefCell<World> = RefCell::new(World::default());
}

fn world<T>(f: impl FnOnce(&mut World) -> T) -> T {
    WORLD.with(|w| f(&mut w.borrow_mut()))
}

/// What wrote is stopped: the ledger is locked for its next write.
fn stop(w: &mut World) {
    let lock = Connection::open(&w.ledger).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    w.stopped = Some(lock);
}

struct Hc;

impl Deliver for Hc {
    fn known(&self, _: &str) -> bool {
        !world(|w| w.gone)
    }
    fn find(&mut self, _: &str) -> Result<Option<Running>, String> {
        Ok(world(|w| w.at.clone().map(|(address, agent)| Running { address, agent: Some(agent), status: Some(w.status.clone()), turn: Some(w.turn) })))
    }
    fn send(&mut self, to: &str, text: &str) -> Result<Option<u64>, SendError> {
        world(|w| {
            if w.stopped.is_some() {
                return Err(SendError::NotSent("stopped".into()));
            }
            let how = w.send.unwrap_or(Send::Ok);
            if how == Send::NotSent {
                return Err(SendError::NotSent("busy".into()));
            }
            w.typed.push((to.into(), text.into()));
            w.status = "working".into();
            match how {
                Send::Unknown => Err(SendError::Unknown("timeout".into())),
                Send::Crash => {
                    stop(w);
                    Ok(Some(w.turn))
                }
                _ => Ok(Some(w.turn)),
            }
        })
    }
    fn screen(&mut self, _: &str) -> Result<String, String> {
        Ok(String::new())
    }
    fn interrupt(&mut self, _: &str) -> Result<String, String> {
        Ok("stopped".into())
    }
    fn escape(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn bots(&self) -> Vec<String> {
        Vec::new()
    }
    fn conversation(&mut self, _: &Running) -> Result<Vec<herdc_transcript::Line>, String> {
        Err("not here".into())
    }
    fn kept(&self) -> crate::bot::Kept {
        crate::bot::Kept { up: vec![], held: vec![] }
    }
    fn start(&mut self, _: &str) -> Result<String, String> {
        Err("not here".into())
    }
    fn end(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn give(&mut self, _: &crate::shifts::Ready) -> Result<(String, bool), NotGiven> {
        Err("not here".to_owned().into())
    }
    fn alive(&mut self, _: &str) -> Result<bool, String> {
        Ok(false)
    }
}

/// The daemon's way to the owner.
fn tell(_: &mut Store, _: &str, about: &str, _: &str) -> Result<(), String> {
    world(|w| {
        if w.stopped.is_some() {
            return Err("stopped".into());
        }
        let how = w.answer.unwrap_or(Wechat::Ok);
        if how == Wechat::Stale {
            return Err("stale".into());
        }
        w.told.push(about.into());
        match how {
            Wechat::Fail => Err("failed".into()),
            Wechat::Crash => {
                stop(w);
                Ok(())
            }
            _ => Ok(()),
        }
    })
}

struct Quiet;

impl Notifier for Quiet {
    fn notify(&mut self, _: &str, _: &str) {}
}

static RUNNING: AtomicBool = AtomicBool::new(false);

struct Sim {
    dir: PathBuf,
    d: Daemon<Hc, Quiet>,
    link: Link,
    now: i64,
    n: usize,
}

const T0: i64 = 1_795_668_322;

/// yonderd started (again) on the ledger in `dir`.
fn daemon(dir: &Path) -> Daemon<Hc, Quiet> {
    world(|w| w.stopped = None);
    let mut d = Daemon::new(Store::open(dir).unwrap(), Hc, Quiet, &RUNNING, Box::new(|_| {})).unwrap();
    d.store.set_busy_timeout(Duration::ZERO).unwrap();
    d.sessions = Sessions::under(dir);
    d.answer = tell;
    d
}

impl Sim {
    /// On the ledger in `dir`, emptied (made once: faster).
    fn new(dir: PathBuf) -> Sim {
        let _ = std::fs::remove_dir_all(dir.join(".pi"));
        world(|w| *w = World { ledger: dir.join("ledger.db"), status: "idle".into(), ..World::default() });
        let mut d = daemon(&dir);
        d.store.conn.execute_batch("DELETE FROM deliveries; DELETE FROM held; DELETE FROM reminders; DELETE FROM links;").unwrap();
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let mut sim = Sim { dir, d, link, now: T0, n: 0 };
        sim.terminal();
        sim
    }

    /// Nothing is in flight after.
    fn restart(&mut self) {
        self.d = daemon(&self.dir);
        self.d.store.held_cut_off("nova", self.now).unwrap();
        let flying = self.d.store.conn.query_row(
            "SELECT (SELECT count(*) FROM deliveries WHERE state = 'sending' OR reply = 'answering') + (SELECT count(*) FROM held WHERE state = 'sending')",
            [],
            |r| r.get::<_, i64>(0),
        );
        assert_eq!(flying.unwrap(), 0, "in flight after a restart");
    }

    /// A round; false if yonderd stopped in it.
    fn round(&mut self) -> bool {
        let Err(e) = self.d.tick(self.now) else { return true };
        assert!(world(|w| w.stopped.is_some()), "a round failed: {e}");
        self.restart();
        false
    }

    fn terminal(&mut self) {
        world(|w| {
            if w.at.take().is_none() {
                w.terminals += 1;
                let (at, agent) = (format!("t{}", w.terminals), if w.terminals % 2 == 1 { "pi" } else { "claude" });
                w.harness.insert(at.clone(), agent.into());
                w.at = Some((at, agent.into()));
                w.status = "idle".into();
            }
        });
    }

    fn say(&mut self, text: &str) {
        self.n += 1;
        let m = Inbound { id: self.n.to_string(), from: "o1".into(), text: text.into(), media: vec![], context: None, at_ms: None };
        self.d.store.heard(&self.link, "", &[m], self.now).unwrap();
    }

    /// The listener, the owner having written: each held in turn, as
    /// `listen::release` does.
    fn release(&mut self, how: Wechat) {
        let (last, mut after) = (self.d.store.held_last("nova", "wechat").unwrap(), 0);
        while let Some(h) = self.d.store.take_held(&self.link, after, last, self.now).unwrap() {
            after = h.id;
            if how != Wechat::Stale {
                world(|w| w.held_went.push(h.id));
            }
            let settled = match how {
                Wechat::Ok => self.d.store.settle_held(h.id, None, self.now),
                Wechat::Stale => self.d.store.held_again(h.id, &h.text, self.now),
                Wechat::Fail => self.d.store.settle_held(h.id, Some("failed"), self.now),
                Wechat::Crash => return self.restart(),
            };
            assert!(settled.unwrap());
        }
    }

    /// The bot's session file: each message that reached a terminal, and
    /// its answer.
    fn answer_all(&mut self) {
        let folder = self.dir.join(".pi/agent/sessions/--tmp-example--");
        std::fs::create_dir_all(&folder).unwrap();
        let mut lines = Vec::new();
        for (i, (_, text)) in world(|w| w.typed.clone()).iter().enumerate() {
            lines.push(serde_json::json!({"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string());
            let said = format!("answer {i}");
            lines.push(serde_json::json!({"type": "message", "message": {"role": "assistant", "stopReason": "stop", "content": [{"type": "text", "text": said}]}}).to_string());
        }
        std::fs::write(folder.join("s1.jsonl"), lines.join("\n") + "\n").unwrap();
    }

    /// What was sent, settled again: nothing changes.
    fn late(&mut self) {
        let before = snapshot(&self.d.store);
        let s = &mut self.d.store;
        let done: Vec<Delivery> = {
            let mut stmt = s.conn.prepare("SELECT id, coalesce(reminder_id, message_id), body FROM deliveries WHERE state IN ('sent', 'lost') ORDER BY id DESC LIMIT 2").unwrap();
            stmt.query_map([], |r| Ok(Delivery { id: r.get(0)?, what: r.get(1)?, body: r.get(2)? })).unwrap().map(|r| r.unwrap()).collect()
        };
        if !done.is_empty() {
            for outcome in [Outcome::Sent("t0", Await::Yes(Some(0))), Outcome::Retry("late"), Outcome::Lost("late")] {
                assert!(s.settle(&done, outcome, self.now).is_err());
            }
            let ids: Vec<i64> = done.iter().map(|d| d.id).collect();
            assert_eq!(s.move_answers(&ids, ANSWERED, None, self.now).unwrap(), 0);
            assert_eq!(s.move_answers(&ids, NOT_ANSWERED, None, self.now).unwrap(), 0);
        }
        let held: Option<i64> = s.conn.query_row("SELECT max(id) FROM held", [], |r| r.get(0)).unwrap();
        if let Some(id) = held {
            assert!(!s.settle_held(id, None, self.now).unwrap() && !s.held_again(id, "late", self.now).unwrap());
        }
        assert_eq!(before, snapshot(&self.d.store));
    }

    fn step(&mut self, step: Step) {
        self.now += 15;
        match step {
            Step::Say(how) => {
                let n = self.n + 1;
                self.say(&format!("m{n}"));
                self.release(how);
            }
            Step::Command => self.say("/help"),
            Step::Remind => {
                let new = NewReminder { content: format!("r{}", self.n), next_fire_at: self.now, every: None, bot: "nova".into(), ..NewReminder::default() };
                self.n += 1;
                self.d.store.add_reminder(&new, self.now).unwrap();
            }
            Step::Hold => {
                self.n += 1;
                self.d.store.hold("nova", "wechat", &format!("held {}", self.n), self.now).unwrap();
            }
            Step::Round(how) => {
                world(|w| w.send = Some(how));
                self.round();
                world(|w| w.send = None);
            }
            Step::Turn(how) => {
                world(|w| {
                    w.turn += 1;
                    w.status = "done".into();
                    w.answer = Some(how);
                });
                self.answer_all();
                self.round();
            }
            Step::Restart => self.restart(),
            Step::Terminal => self.terminal(),
            Step::Late => self.late(),
            Step::Later => {
                // A round to its end: the first of yonderd started again,
                // if it stopped in one.
                self.now += 25 * 3600;
                let _ = self.round() || self.round();
                let waiting = self.d.store.conn.query_row(
                    "SELECT (SELECT count(*) FROM deliveries WHERE reply = 'waiting' AND sent_at < ?1) + (SELECT count(*) FROM held WHERE state = 'held' AND held_at < ?2)",
                    [format_utc(self.now - ANSWER_LIMIT.as_secs() as i64), format_utc(self.now - crate::links::HELD_LIMIT.as_secs() as i64)],
                    |r| r.get::<_, i64>(0),
                );
                assert_eq!(waiting.unwrap(), 0, "waiting past its limit");
            }
        }
    }

    /// Its bot gone, after a restart and past every limit: everything has ended.
    fn end(&mut self) {
        self.restart();
        world(|w| w.gone = true);
        self.step(Step::Later);
        for (m, state) in snapshot(&self.d.store).into_values().flat_map(|row| [(&DELIVERY, row.0), (&ANSWER, row.1), (&HELD, row.2)]) {
            assert!(state.as_ref().is_none_or(|s| m.ends.contains(&s.as_str())), "{}.{} {state:?} at the end", m.table, m.column);
        }
    }
}

/// Each row's states: a delivery's and its answer's; a held message's.
type Row = (Option<String>, Option<String>, Option<String>);

fn snapshot(s: &Store) -> std::collections::BTreeMap<String, Row> {
    let mut rows = std::collections::BTreeMap::new();
    let mut stmt = s.conn.prepare("SELECT 'd' || id, state, reply, NULL FROM deliveries UNION ALL SELECT 'h' || id, NULL, NULL, state FROM held").unwrap();
    for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))).unwrap() {
        let (key, row) = row.unwrap();
        rows.insert(key, row);
    }
    rows
}

/// Whether `m` goes from `from` (none: a new row) to `to`.
fn moves(m: &Machine, from: &Option<String>, to: &Option<String>) -> bool {
    match (from, to) {
        (_, None) => from.is_none(),
        (None, Some(to)) => m.reaches(m.start, to),
        (Some(from), Some(to)) => m.reaches(from, to),
    }
}

/// What must hold after every step.
fn check(s: &Store, before: &std::collections::BTreeMap<String, Row>) -> std::collections::BTreeMap<String, Row> {
    let now = snapshot(s);
    for (key, row) in &now {
        let was = before.get(key).cloned().unwrap_or_default();
        for (m, from, to) in [(&DELIVERY, &was.0, &row.0), (&ANSWER, &was.1, &row.1), (&HELD, &was.2, &row.2)] {
            assert!(moves(m, from, to), "{key} {}.{}: {from:?} to {to:?}", m.table, m.column);
        }
    }
    world(|w| {
        let mut envelopes = Vec::new();
        for (_, text) in &w.typed {
            let heads: Vec<&str> = text.split(crate::firing::SEPARATOR).filter_map(|e| e.lines().next()).collect();
            let owner = heads.iter().any(|h| h.starts_with("[yonder kind=message") || h.starts_with("[yonder kind=command"));
            assert!(!(owner && heads.iter().any(|h| h.starts_with("[yonder kind=remind"))), "the owner's and a reminder in one: {text}");
            envelopes.extend(heads.iter().map(|h| h.split(" at=").next().unwrap().split(" trigger=").next().unwrap().to_owned()));
        }
        for list in [envelopes, w.told.clone(), w.held_went.iter().map(i64::to_string).collect()] {
            let mut seen = std::collections::HashSet::new();
            for x in &list {
                assert!(seen.insert(x), "{x} went twice: {list:?}");
            }
        }
        let mut stmt = s.conn.prepare("SELECT message_id IS NOT NULL AND body NOT LIKE '[yonder kind=command %', state, sent_to, reply FROM deliveries").unwrap();
        for row in stmt.query_map([], |r| Ok((r.get::<_, bool>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?))).unwrap() {
            let (message, state, to, reply) = row.unwrap();
            let answered = message && state == "sent" && to.and_then(|t| w.harness.get(&t).cloned()).is_some_and(|h| replies::answers_of(Some(&h)).is_some());
            assert_eq!(answered, reply.is_some(), "{state} {reply:?}");
        }
    });
    now
}

/// A random number generator of its own: the same histories every run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn play(dir: &Path, history: &[Step]) {
    let mut sim = Sim::new(dir.to_path_buf());
    let mut rows = snapshot(&sim.d.store);
    let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for &step in history {
            sim.step(step);
            rows = check(&sim.d.store, &rows);
        }
        sim.end();
        check(&sim.d.store, &rows);
    }));
    if let Err(e) = checked {
        let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        panic!("{why}\nin {history:?}");
    }
}

/// Every two steps after the owner's message, a reminder and a held
/// one; then a hundred histories of twelve, the same each run. In four
/// threads, each its own ledger.
#[test]
fn what_must_hold_holds_in_short_histories() {
    let mut histories = Vec::new();
    for a in STEPS {
        for b in STEPS {
            histories.push(vec![Step::Say(Wechat::Ok), Step::Remind, Step::Hold, a, b]);
        }
    }
    let mut dice = Dice(0x5eed_1234_abcd_0001);
    for _ in 0..100 {
        histories.push((0..12).map(|_| STEPS[dice.roll(STEPS.len())]).collect());
    }
    let dir = crate::test_dir("what_must_hold_holds_in_short_histories");
    std::thread::scope(|threads| {
        for (n, some) in histories.chunks(histories.len().div_ceil(4)).enumerate() {
            let dir = dir.join(n.to_string());
            threads.spawn(move || {
                // Open throughout: no history closes the ledger last,
                // which writes it to disk.
                let _open = Store::open(&dir).unwrap();
                some.iter().for_each(|history| play(&dir, history))
            });
        }
    });
    std::fs::remove_dir_all(dir).unwrap();
}
