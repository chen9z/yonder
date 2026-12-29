//! yonderd's rounds: fire what is due, and send what waits for each bot
//! to its own terminal, in one message of at most `BATCH_BYTES` a bot a
//! round. What waits for a bot not running waits on (no bot is started
//! for it); what waits for one no longer defined is lost. Once `stop` is set nothing new
//! starts, and no step waits long, so yonderd ends within two seconds.
//! A command from a bot's owner (`/new`, `firing::COMMAND`) is done in
//! its place in the queue, alone (`commands`), and answered on WeChat:
//! at once when its bot is not running, while its messages wait.
//! The owner's message to a bot in pi, codex or agy is answered on WeChat with
//! what the bot last said in the turn it started (`replies`), looked for
//! each round and every second while one waits (`answer_turns`).
//! Also the lock that keeps yonderd to one instance.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use herdc_transcript::Harness;

use crate::check_exec;
use crate::commands::{self, Command, Plan};
use crate::firing::{Await, BATCH_BYTES, COMMAND, Delivery, Fired, Outcome, SEPARATOR};
use crate::flight::{ANSWER, Edge, Kind};
use crate::hc::{Deliver, NotGiven, Running, SendError, terminal_of};
use crate::jobs::Stands;
use crate::shifts::{Broke, last_lines};
use crate::replies::{self, ANSWER_LIMIT, Said, Sessions, Tails, Waiting};
use crate::store::{Store, StoreError};
use crate::when::format_utc;

/// The longest yonderd waits for another writer of the ledger.
pub const LEDGER_WAIT: Duration = Duration::from_secs(1);
/// How often a wait looks at `stop`.
const STOP_POLL: Duration = Duration::from_millis(50);
/// Commands done for a bot in a round, at most.
const COMMANDS_A_ROUND: usize = 10;
/// After typing a command: how often its screen is read, how long what it
/// shows must stay the same (or nothing show) to be its answer, and the
/// longest it is waited for (one still going is told so).
const LOOK_EVERY: Duration = Duration::from_millis(300);
const SETTLED: Duration = Duration::from_millis(1200);
const NOTHING_SAID: Duration = Duration::from_millis(2500);
const ANSWER_WAIT: Duration = Duration::from_secs(8);
/// Once the turn of an owner's message is over (hc says): how long its
/// end is looked for in the session file (the harness may write it
/// late; none, and it ended without a word), and how long the message
/// itself (a codex takes one sent while it worked in a turn after).
const NO_END_YET: Duration = Duration::from_secs(3);
const NOT_IN_A_FILE: Duration = Duration::from_secs(60);
/// The files looked through were written since a little before the
/// message went in.
const FILE_SLACK: u64 = 120;

const EXPIRED: Edge = ANSWER.edge("waiting", "expired", Kind::Timeout);
const TERMINAL_GONE: Edge = ANSWER.edge("waiting", "lost", Kind::Gone);
const NOT_FOUND: Edge = ANSWER.edge("waiting", "failed", Kind::Gone);
const STOPPED: Edge = ANSWER.edge("waiting", "stopped", Kind::Nothing);
const ANSWERING: Edge = ANSWER.edge("waiting", "answering", Kind::Take);
const ANSWERED: Edge = ANSWER.edge("answering", "answered", Kind::Went);
const NOT_ANSWERED: Edge = ANSWER.edge("answering", "failed", Kind::Unsure);

/// How the daemon says something to a bot's owner (`listen::answer`): bot,
/// the owner's message it is about (`<platform>/<its id>`: there), text.
pub type Answer = fn(&mut Store, &str, &str, &str) -> Result<(), String>;

/// Somewhere to tell the owner on this computer.
pub trait Notifier {
    fn notify(&mut self, title: &str, text: &str);
}

/// macOS notifications through osascript; nothing elsewhere or when off.
pub struct LocalNotifier {
    pub enabled: bool,
    pub stop: &'static AtomicBool,
}

impl Notifier for LocalNotifier {
    fn notify(&mut self, title: &str, text: &str) {
        if !self.enabled || !cfg!(target_os = "macos") {
            return;
        }
        // Text as arguments, never inside the script.
        let mut command = std::process::Command::new("/usr/bin/osascript");
        command
            .args(["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"])
            .args([title, text])
            .stderr(std::process::Stdio::null());
        let _ = check_exec::capture(command, std::time::Duration::from_secs(5), 4096, self.stop, false);
    }
}

pub struct Daemon<D: Deliver, N: Notifier> {
    pub store: Store,
    to: D,
    notifier: N,
    log: Box<dyn FnMut(&str)>,
    stop: &'static AtomicBool,
    /// Why the last delivery to each bot could not go, logged once until
    /// it changes.
    trouble: HashMap<String, String>,
    /// The most bytes in one message.
    batch_bytes: usize,
    answer: Answer,
    /// Where the harnesses write their sessions.
    sessions: Sessions,
    /// The owner's messages whose turn is over and whose answer is not
    /// found yet: since when.
    unanswered: HashMap<i64, Instant>,
    /// Each bot's session files as read for its messages waited on.
    tails: HashMap<String, Tails>,
    /// Whether an owner's message waits for its answer.
    awaiting: bool,
    /// The bots with `keep = true`, as of the last round.
    kept: Vec<String>,
    /// Each of them with no live terminal: what yonderd did about it.
    keeping: HashMap<String, Keeping>,
    /// The bots with `keep = true` not kept up, and why, as logged once.
    held: HashMap<String, String>,
    /// Each bot's terminal as hc listed it this round (or this look for
    /// answers), until something is typed there or it is started.
    looked: HashMap<String, Result<Option<Running>, String>>,
}

/// A bot with `keep = true` and no live terminal. Yonderd starts it
/// from its template; while that terminal is live it starts no other
/// (the bot labels it on starting, and is then found and forgotten
/// here; live and not up after `SLOW_START`, it is logged). A terminal
/// gone without the bot coming up, or a start that
/// failed, is tried again after a wait doubling from a minute to half an
/// hour. Kept only in memory: a yonderd started anew starts from no tries.
struct Keeping {
    /// The terminal yonderd started, while it may still come up.
    started: Option<String>,
    /// When it was started.
    at: i64,
    /// Whether the owner was told it is live and not up after `SLOW_START`.
    told: bool,
    tries: u32,
    /// Not to start another before.
    next: i64,
}

/// How long a started terminal may be live without the bot up before it
/// is logged, once: yonderd starts no other while it is live.
const SLOW_START: i64 = 300;

/// The wait after the `tries`th start: 1 minute, doubling, at most 30.
fn keep_wait(tries: u32) -> i64 {
    (60i64 << tries.saturating_sub(1).min(5)).min(1800)
}

impl<D: Deliver, N: Notifier> Daemon<D, N> {
    pub fn new(mut store: Store, to: D, notifier: N, stop: &'static AtomicBool, mut log: Box<dyn FnMut(&str)>) -> Result<Self, StoreError> {
        store.set_busy_timeout(LEDGER_WAIT)?;
        let lost = store.lose_sending()?;
        if lost > 0 {
            log(&format!("{lost} deliveries were being sent when yonderd stopped; not sending them again"));
        }
        let failed = store.fail_answering()?;
        if failed > 0 {
            log(&format!("{failed} answers were being sent to their owners when yonderd stopped; not sending them again"));
        }
        let batch_bytes = BATCH_BYTES;
        let answer = crate::listen::answer;
        let sessions = Sessions::under(Path::new(&std::env::var_os("HOME").unwrap_or_default()));
        let (unanswered, awaiting) = (HashMap::new(), true);
        Ok(Daemon { store, to, notifier, log, stop, trouble: HashMap::new(), batch_bytes, answer, sessions, unanswered, tails: HashMap::new(), awaiting, kept: Vec::new(), keeping: HashMap::new(), held: HashMap::new(), looked: HashMap::new() })
    }

    /// Whether an owner's message waits for its answer (as of the last
    /// look): if so, `answer_turns` is worth running every second.
    pub fn awaiting(&self) -> bool {
        self.awaiting
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// `bot`'s live terminal: hc asked once a round, and again after
    /// `forget`.
    fn find(&mut self, bot: &str) -> Result<Option<Running>, String> {
        self.looked.entry(bot.to_owned()).or_insert_with(|| self.to.find(bot)).clone()
    }

    /// What hc said of `bot`'s terminal is old: something was typed there,
    /// or it was started.
    fn forget(&mut self, bot: &str) {
        self.looked.remove(bot);
    }

    /// One round at `now`.
    pub fn tick(&mut self, now: i64) -> Result<(), StoreError> {
        self.looked.clear();
        self.fire_due(now)?;
        if self.stopping() {
            return Ok(());
        }
        self.keep_up(now);
        self.watch_shifts(now)?;
        self.deliver(now)?;
        self.answer_waiting(now)?;
        for bot in self.store.expire_held(now)? {
            (self.log)(&format!("a message held for {bot}'s owner on WeChat expired: they did not write in a day"));
        }
        let (runs, asks) = (self.store.expire_runs(now)?, self.store.expire_asks(now)?);
        if runs + asks > 0 {
            (self.log)(&format!("{runs} reminders whose bot never said what came of them, and {asks} asks nobody answered, are over"));
        }
        self.watch_jobs(now)?;
        self.start_shifts(now)?;
        self.store.set_meta("last_tick_at", &format_utc(now))
    }

    /// Starts the workers whose reminder went off (`shifts`): last in a
    /// round, since a start takes seconds.
    fn start_shifts(&mut self, now: i64) -> Result<(), StoreError> {
        for (id, shift) in self.store.due_shifts()? {
            if self.stopping() {
                return Ok(());
            }
            let started = match self.to.give(&shift) {
                Err(not) => Err(not),
                Ok(doer) => match terminal_of(&doer.target).filter(|_| doer.ours) {
                    Some(at) if doer.told => Ok(at.to_owned()),
                    Some(at) => {
                        let screen = self.to.screen(at).unwrap_or_default();
                        let _ = self.to.end(at);
                        Err(NotGiven { why: format!("{} was never ready for its task{}", shift.who, last_lines(&screen)), for_good: true })
                    }
                    // Its definition is gone: whoever has its name now is
                    // somebody else.
                    None => Err(NotGiven { why: format!("there is no worker {}", shift.who), for_good: true }),
                },
            };
            match started {
                Ok(at) => {
                    (self.log)(&format!("started {} at {at} for {}", shift.who, shift.id));
                    self.store.shift_started(id, &at, now)?;
                }
                Err(not) => {
                    let over = self.store.shift_not_started(id, &not, now)?;
                    let e = not.why.lines().next().unwrap_or_default();
                    (self.log)(&format!("{} was not started for {}: {e}{}", shift.who, shift.id, if over { "; not tried again" } else { "" }));
                }
            }
        }
        Ok(())
    }

    /// How the workers at reminders stand (`shifts`); the terminals of those
    /// over are ended.
    fn watch_shifts(&mut self, now: i64) -> Result<(), StoreError> {
        for (id, at) in self.store.open_shifts()? {
            if self.stopping() {
                return Ok(());
            }
            let target = format!("@{at}");
            // hc not answering: looked at again next round.
            let Ok(on) = self.find(&target) else { continue };
            let waits = self.store.awaits(&target)?;
            let Some(broke) = self.store.watch_shift(id, stands(on.as_ref(), waits), now)? else { continue };
            let screen = on.and_then(|on| self.to.screen(&on.address).ok()).unwrap_or_default();
            self.store.break_off_shift(id, &broke, &screen, now)?;
            (self.log)(&format!("the worker at {at} broke off its reminder: {broke:?}"));
            if broke == Broke::OutOfTime {
                self.end_spent(Some(id), now)?;
            }
        }
        self.end_spent(None, now)
    }

    fn end_spent(&mut self, id: Option<i64>, now: i64) -> Result<(), StoreError> {
        for at in self.store.spent_shifts(id, now)? {
            // Gone already, most often.
            if let Err(e) = self.to.end(&at) {
                (self.log)(&format!("{at}, a worker's, was not ended: {e}"));
            }
        }
        Ok(())
    }

    /// How those at the owner's jobs stand (`jobs`), and what goes on by
    /// itself; the terminals started for jobs long over are ended.
    fn watch_jobs(&mut self, now: i64) -> Result<(), StoreError> {
        self.store.move_parts(now)?;
        for part in self.store.ready_parts(now)? {
            if self.stopping() {
                return Ok(());
            }
            match self.to.give(&part) {
                Ok(doer) => {
                    (self.log)(&format!("gave {} to {} ({}): what it comes after is done", part.id, doer.name, doer.target));
                    self.store.give_job(&part.id, &doer, now)?;
                }
                Err(e) => {
                    (self.log)(&format!("{} was not given to {}: {}", part.id, part.who, e.why));
                    self.store.not_given(&part.id, &e.why, now)?;
                }
            }
        }
        for (id, target) in self.store.open_jobs()? {
            if self.stopping() {
                return Ok(());
            }
            let stands = match target.as_deref().map(|t| self.find(t)) {
                None => None,
                // hc not answering: looked at again next round.
                Some(Err(_)) => continue,
                Some(Ok(on)) => {
                    let waits = self.store.awaits(target.as_deref().unwrap_or_default())? || self.store.parts_going(&id)?;
                    Some(stands(on.as_ref(), waits))
                }
            };
            self.store.watch_job(&id, stands, now)?;
        }
        self.store.move_jobs(now)?;
        for at in self.store.spent_terminals(now)? {
            match self.to.end(&at) {
                Ok(()) => (self.log)(&format!("ended {at}: the job it was started for is over")),
                Err(e) => (self.log)(&format!("the job {at} was started for is over, but it was not ended: {e}")),
            }
        }
        Ok(())
    }

    /// Starts each bot with `keep = true` that has no live terminal (see
    /// `Keeping`).
    fn keep_up(&mut self, now: i64) {
        let kept = self.to.kept();
        self.kept = kept.up;
        self.keeping.retain(|b, _| self.kept.contains(b));
        // Not started while held (nor taken for gone: what waits for it
        // stays), and said once each time why changes.
        let held: HashMap<String, String> = kept.held.into_iter().collect();
        for (bot, why) in &held {
            if self.held.get(bot) != Some(why) {
                (self.log)(&format!("{bot} has keep = true but is not kept up: {why}"));
            }
        }
        self.held = held;
        for bot in self.kept.clone() {
            if self.stopping() {
                return;
            }
            match self.find(&bot) {
                Ok(Some(on)) => {
                    if self.keeping.remove(&bot).is_some() {
                        (self.log)(&format!("{bot} is up at {}", on.address));
                    }
                    continue;
                }
                // Delivery says why.
                Err(_) => continue,
                Ok(None) => {}
            }
            let k = self.keeping.entry(bot.clone()).or_insert(Keeping { started: None, at: now, told: false, tries: 0, next: now });
            if let Some(at) = k.started.clone() {
                match self.to.alive(&at) {
                    Ok(false) => k.started = None,
                    Ok(true) if now - k.at >= SLOW_START && !k.told => {
                        k.told = true;
                        (self.log)(&format!("{bot} started at {at} is not up after {SLOW_START}s, and no other is started while that terminal is live; see what it shows"));
                        continue;
                    }
                    // Still coming up, or not known now.
                    _ => continue,
                }
            }
            if now < k.next {
                continue;
            }
            k.tries += 1;
            let wait = keep_wait(k.tries);
            k.next = now + wait;
            let started = self.to.start(&bot);
            self.looked.remove(&bot);
            match started {
                Ok(at) => {
                    (self.log)(&format!("started {bot} at {at}: keep = true, and it had no live terminal"));
                    (k.started, k.at, k.told) = (Some(at), now, false);
                }
                Err(e) => (self.log)(&format!("starting {bot} failed: {e}; trying again in {wait}s")),
            }
        }
    }

    /// Fires what is due.
    fn fire_due(&mut self, now: i64) -> Result<(), StoreError> {
        for r in self.store.due(now)? {
            if self.stopping() {
                break;
            }
            if let Some(fired) = self.store.fire(&r.id, now)? {
                self.tell_locally(&fired);
            }
        }
        Ok(())
    }

    fn tell_locally(&mut self, f: &Fired) {
        (self.log)(&format!("{} fired", f.reminder_id));
        if f.worker.is_some() {
            return;
        }
        self.notifier.notify(&format!("Yonder {}", f.reminder_id), &f.content);
    }

    /// What is pending, each bot's in one `hc send` of at most
    /// `batch_bytes`, the bot waited for longest first; the rest goes in
    /// later rounds.
    fn deliver(&mut self, now: i64) -> Result<(), StoreError> {
        for what in self.store.take_back()? {
            (self.log)(&format!("not sending {what}: its job was handed in or is over"));
        }
        for (bot, waiting) in self.store.pending_bots()? {
            if self.stopping() {
                break;
            }
            self.deliver_to(&bot, waiting, now)?;
        }
        Ok(())
    }

    fn deliver_to(&mut self, bot: &str, waiting: usize, now: i64) -> Result<(), StoreError> {
        if !self.to.known(bot) {
            let lost = self.store.lose_pending(bot, &format!("no bot {bot}: it is not defined in bots/"))?;
            (self.log)(&format!("lost {lost} for {bot}: no such bot in bots/, so nothing would ever take them"));
            self.trouble.remove(bot);
            return Ok(());
        }
        // It may have started working since `keep_up` looked: a /stop
        // would not stop it, a reminder would go into its turn.
        self.forget(bot);
        let mut on = match self.find(bot) {
            Ok(Some(on)) => on,
            // A terminal gone is never back: whoever sees to its job is told.
            Ok(None) if terminal_of(bot).is_some() => {
                let lost = self.store.lose_pending(bot, crate::firing::GONE)?;
                (self.log)(&format!("lost {lost} for {bot}: its terminal is gone"));
                self.trouble.remove(bot);
                return Ok(());
            }
            Ok(None) => {
                // One kept up is being started, or held till its name is
                // its own: its commands wait for it too.
                let waits = self.kept.iter().any(|b| b == bot) || self.held.contains_key(bot);
                let answered = if waits { 0 } else { self.answer_not_running(bot, now)? };
                let waiting = waiting - answered;
                if waiting > 0 {
                    self.trouble(bot, format!("{bot} has no live terminal ({}); {waiting} waiting", crate::bot::Kind::Bot.label(bot)));
                }
                return Ok(());
            }
            Err(e) => {
                self.trouble(bot, format!("{e}; {waiting} waiting"));
                return Ok(());
            }
        };
        for _ in 0..COMMANDS_A_ROUND {
            if self.stopping() {
                return Ok(());
            }
            let (claimed, too_big) = self.store.claim_pending(bot, self.batch_bytes, !on.busy())?;
            for d in &too_big {
                (self.log)(&format!("lost {}: {} bytes, more than a message holds; not sending it", d.what, d.body.len()));
            }
            let Some(first) = claimed.first() else { return Ok(()) };
            if !first.body.starts_with(COMMAND) {
                return self.send_to(bot, &on, &claimed, now);
            }
            let first = first.clone();
            self.command(bot, &on, &first, now)?;
            // As it is after the command.
            self.forget(bot);
            on = match self.find(bot) {
                Ok(Some(on)) => on,
                _ => return Ok(()),
            };
        }
        Ok(())
    }

    /// Sends `claimed`, envelopes, to `on` in one message. The owner's
    /// messages among them, to a pi, codex or agy, wait for their answer.
    fn send_to(&mut self, bot: &str, on: &Running, claimed: &[Delivery], now: i64) -> Result<(), StoreError> {
        let to = on.address.clone();
        let text = claimed.iter().map(|d| d.body.as_str()).collect::<Vec<_>>().join(SEPARATOR);
        let ids = claimed.iter().map(|d| d.what.as_str()).collect::<Vec<_>>().join(", ");
        let sent = self.to.send(&to, &text);
        self.forget(bot);
        match sent {
            Ok(turn) => {
                let answer = if replies::answers_of(on.agent.as_deref()).is_none() { Await::No } else { Await::Yes(turn) };
                self.store.settle(claimed, Outcome::Sent(&to, answer), now)?;
                self.awaiting |= answer != Await::No;
                self.trouble.remove(bot);
                (self.log)(&format!("sent {ids} to {bot} at {to}"));
            }
            Err(SendError::NotSent(e)) => {
                self.store.settle(claimed, Outcome::Retry(&e), now)?;
                self.trouble(bot, format!("{e}; {} waiting", claimed.len()));
            }
            Err(SendError::Unknown(e)) => {
                self.store.settle(claimed, Outcome::Lost(&e), now)?;
                (self.log)(&format!("lost {ids}: {e}; they may have arrived, so they are not sent again"));
            }
        }
        Ok(())
    }

    /// Answers the commands waiting for `bot`, which is not running: its
    /// messages wait on. How many were answered.
    fn answer_not_running(&mut self, bot: &str, now: i64) -> Result<usize, StoreError> {
        let claimed = self.store.claim_commands(bot)?;
        for d in &claimed {
            let reply = match d.command() {
                Some(c) if commands::plan(&c, None) == Plan::Help => format!("{}\n({bot} is not running)", commands::help(bot, None)),
                Some(c) => format!("{c}: {bot} is not running; start it from Herdr or the app (messages to it wait for it)"),
                None => String::new(),
            };
            self.done(bot, d, &reply, Outcome::Sent("owner", Await::No), now)?;
        }
        Ok(claimed.len())
    }

    /// Does the owner's command `d` for `bot`, running at `on`, and answers.
    /// A command typed is `sent` to `on`; one only answered, to the owner;
    /// one that may have been typed when hc failed, `lost`.
    fn command(&mut self, bot: &str, on: &Running, d: &Delivery, now: i64) -> Result<(), StoreError> {
        let Some(c) = d.command() else {
            return self.done(bot, d, "", Outcome::Lost("not a command (any longer)"), now);
        };
        let (h, at) = (on.agent.as_deref().and_then(Harness::of), on.address.as_str());
        let mut typed = Outcome::Sent("owner", Await::No);
        let lost;
        let reply = match commands::plan(&c, h) {
            Plan::Help => commands::help(bot, h),
            Plan::Refuse(why) => why,
            Plan::Status => {
                let screen = self.to.screen(at).unwrap_or_default();
                let waiting = self.store.pending_bots()?.into_iter().find(|(b, _)| b == bot).map_or(0, |(_, n)| n);
                commands::status(bot, at, on.agent.as_deref(), on.status.as_deref(), &screen, waiting)
            }
            Plan::Stop if on.busy() => match self.to.interrupt(at) {
                Ok(outcome) => format!("{c}: {outcome}"),
                Err(e) => format!("{c}: not stopped: {e}"),
            },
            Plan::Stop => format!("{c}: {bot} is not working"),
            Plan::Type { .. } if on.busy() => format!("{c}: {bot} is working; /stop it first, or wait until it is done"),
            Plan::Type { text, done } => {
                let before = self.to.screen(at).unwrap_or_default();
                match self.to.send(at, &text) {
                    Ok(_) => {
                        typed = Outcome::Sent(at, Await::No);
                        self.watch(at, &before, &text, &c, done)
                    }
                    Err(SendError::NotSent(e)) => format!("{c}: not typed: {e}"),
                    Err(SendError::Unknown(e)) => {
                        lost = e;
                        typed = Outcome::Lost(&lost);
                        format!("{c}: it may or may not have been typed; /status says how {bot} is")
                    }
                }
            }
        };
        self.done(bot, d, &reply, typed, now)
    }

    /// Settles command `d` as `outcome`, then says `reply` to its owner.
    fn done(&mut self, bot: &str, d: &Delivery, reply: &str, outcome: Outcome, now: i64) -> Result<(), StoreError> {
        self.store.settle(std::slice::from_ref(d), outcome, now)?;
        let name = d.command().map_or_else(|| d.what.clone(), |c| format!("/{}", c.name));
        if let Outcome::Lost(why) = outcome {
            (self.log)(&format!("lost {name} for {bot}: {why}"));
        }
        if reply.is_empty() {
            return Ok(());
        }
        match (self.answer)(&mut self.store, bot, &d.what, reply) {
            Ok(()) => (self.log)(&format!("did {name} for {bot}'s owner, and answered")),
            Err(e) => (self.log)(&format!("did {name} for {bot}'s owner; the answer did not go: {e}")),
        }
        Ok(())
    }

    /// What typing `typed` (command `c`) at `at` showed, as its answer:
    /// once it stays the same a while, or at `ANSWER_WAIT`. A menu it opened
    /// is closed again.
    fn watch(&mut self, at: &str, before: &str, typed: &str, c: &Command, done: Option<&str>) -> String {
        let (start, mut since, mut said) = (Instant::now(), Instant::now(), Vec::new());
        loop {
            let next = Instant::now() + LOOK_EVERY;
            while !self.stopping() && Instant::now() < next {
                std::thread::sleep(STOP_POLL);
            }
            if self.stopping() {
                return commands::answer(c, &said, done, true);
            }
            let screen = self.to.screen(at).unwrap_or_default();
            if commands::menu(&screen) {
                let _ = self.to.escape(at);
                return format!("{c}: it wants a choice from a menu, which a chat app cannot use, so it was closed; is the name right?");
            }
            let now = commands::said(before, &screen, typed);
            if now != said {
                (said, since) = (now, Instant::now());
            } else if since.elapsed() >= if said.is_empty() { NOTHING_SAID } else { SETTLED } {
                return commands::answer(c, &said, done, false);
            }
            if start.elapsed() >= ANSWER_WAIT {
                return commands::answer(c, &said, done, true);
            }
        }
    }

    /// Answers the owner's messages whose turn is over: with what their
    /// bot last said in it (`replies`), once and in order. One whose bot's
    /// terminal went is `lost`, and the owner told; one waiting over
    /// `ANSWER_LIMIT`, `expired`.
    pub fn answer_turns(&mut self, now: i64) -> Result<(), StoreError> {
        self.looked.clear();
        self.answer_waiting(now)
    }

    /// [`Self::answer_turns`], with what hc said this round.
    fn answer_waiting(&mut self, now: i64) -> Result<(), StoreError> {
        let waiting = self.store.waiting_answers()?;
        let live: HashSet<i64> = waiting.iter().map(|w| w.id).collect();
        self.unanswered.retain(|id, _| live.contains(id));
        let mut by_bot: BTreeMap<String, Vec<Waiting>> = BTreeMap::new();
        for w in waiting {
            by_bot.entry(w.bot.clone()).or_default().push(w);
        }
        self.tails.retain(|bot, _| by_bot.contains_key(bot));
        for (bot, waiting) in by_bot {
            if self.stopping() {
                break;
            }
            self.answer_turns_of(&bot, waiting, now)?;
        }
        self.awaiting = !self.store.waiting_answers()?.is_empty();
        Ok(())
    }

    fn answer_turns_of(&mut self, bot: &str, waiting: Vec<Waiting>, now: i64) -> Result<(), StoreError> {
        let rows = |ws: &[Waiting]| ws.iter().map(|w| w.id).collect::<Vec<_>>();
        let (old, waiting): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|w| now - w.sent_at > ANSWER_LIMIT.as_secs() as i64);
        if !old.is_empty() {
            let n = self.store.move_answers(&rows(&old), EXPIRED, Some("no answer in 12 hours"), now)?;
            (self.log)(&format!("{n} of {bot}'s owner's messages got no answer in 12 hours; not waiting for it any longer"));
        }
        if waiting.is_empty() {
            return Ok(());
        }
        // hc not answering: looked at again in a second.
        let Ok(on) = self.find(bot) else { return Ok(()) };
        let (gone, waiting): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|w| on.as_ref().is_none_or(|o| o.address != w.to));
        if !gone.is_empty() {
            let n = self.store.move_answers(&rows(&gone), TERMINAL_GONE, Some("its terminal went before it answered"), now)?;
            if n > 0 {
                for (about, n) in by_app(gone.iter()) {
                    let what = if n == 1 { "your last message".to_string() } else { format!("your last {n} messages") };
                    self.tell(bot, &about, &format!("{bot} stopped before it answered {what}"), &format!("{n} lost: {bot}'s terminal went before it answered"));
                }
            }
        }
        let Some(on) = on else { return Ok(()) };
        let h = replies::answers_of(on.agent.as_deref());
        // hc says a turn is over; while it says agy works, agy may say so:
        // it went on to what came in next, or is done with its conversation.
        let hc_over = !on.busy();
        if !hc_over && h != Some(Harness::Agy) {
            return Ok(());
        }
        let ended: Vec<Waiting> = waiting.into_iter().filter(|w| !hc_over || !matches!((w.turn, on.turn), (Some(t), Some(n)) if n <= t)).collect();
        let Some(first) = ended.iter().map(|w| w.sent_at).min() else { return Ok(()) };
        let since = UNIX_EPOCH + Duration::from_secs((first.max(0) as u64).saturating_sub(FILE_SLACK));
        let ids: Vec<&str> = ended.iter().map(|w| w.message.as_str()).collect();
        let files = h.map(|h| self.sessions.files(h, since.min(SystemTime::now()))).unwrap_or_default();
        let found = h.map(|h| self.tails.entry(bot.to_owned()).or_default().look(h, &files, &ids)).unwrap_or_default();
        let of = |id: &String| ended.iter().find(|w| &w.message == id);
        let mut idle: HashMap<&Path, bool> = HashMap::new();
        for a in &found.answered {
            if !hc_over && !a.closed && !a.file.as_deref().is_some_and(|f| *idle.entry(f).or_insert_with(|| self.sessions.agy_idle(f))) {
                continue;
            }
            self.give(bot, &a.ids.iter().filter_map(of).collect::<Vec<_>>(), &a.said, now)?;
        }
        if !hc_over {
            return Ok(());
        }
        // Its end not written yet, or the message not taken in yet: looked
        // for again; after a while, it ended without a word, or not found.
        let open: HashSet<&String> = found.open.iter().collect();
        for w in ended.iter().filter(|w| !found.answered.iter().any(|a| a.ids.contains(&w.message))) {
            let since = *self.unanswered.entry(w.id).or_insert_with(Instant::now);
            if open.contains(&w.message) && since.elapsed() >= NO_END_YET {
                self.give(bot, &[w], &Said::Answer(String::new()), now)?;
            } else if !open.contains(&w.message) && since.elapsed() >= NOT_IN_A_FILE {
                let why = format!("not found in {}'s session files", h.map_or("its harness", Harness::name));
                if self.store.move_answers(&[w.id], NOT_FOUND, Some(&why), now)? > 0 {
                    let about = format!("{}/{}", w.via, w.message);
                    self.tell(bot, &about, &format!("({bot}'s answer to your message was not found; it is in its terminal)"), &format!("{about} not answered: {why}"));
                }
            }
        }
        Ok(())
    }

    /// Sends the owner what `bot` said (`said`) for their messages `ws`,
    /// once, where they came (in reply to the last by each app):
    /// `answering` while it goes, then `answered` or `failed`.
    fn give(&mut self, bot: &str, ws: &[&Waiting], said: &Said, now: i64) -> Result<(), StoreError> {
        let rows: Vec<i64> = ws.iter().map(|w| w.id).collect();
        let Some(text) = replies::text_of(bot, said) else {
            let n = self.store.move_answers(&rows, STOPPED, None, now)?;
            (self.log)(&format!("{bot} was stopped before it answered {n} of its owner's messages; nothing sent"));
            return Ok(());
        };
        for (about, _) in by_app(ws.iter().copied()) {
            let via = about.split('/').next().unwrap_or_default().to_owned();
            let rows: Vec<i64> = ws.iter().filter(|w| w.via == via).map(|w| w.id).collect();
            if self.store.move_answers(&rows, ANSWERING, None, now)? == 0 {
                continue;
            }
            let name = if via == "wechat" { "WeChat" } else { &via };
            match (self.answer)(&mut self.store, bot, &about, &text) {
                Ok(()) => {
                    let n = self.store.move_answers(&rows, ANSWERED, None, now)?;
                    (self.log)(&format!("answered {n} of {bot}'s owner's messages on {name}"));
                }
                Err(e) => {
                    let n = self.store.move_answers(&rows, NOT_ANSWERED, Some(&e), now)?;
                    (self.log)(&format!("{bot}'s answer to {n} of its owner's messages on {name} did not go: {e}; not sent again"));
                }
            }
        }
        Ok(())
    }

    /// Says `text` to `bot`'s owner where their message `about` came, and
    /// logs `what`.
    fn tell(&mut self, bot: &str, about: &str, text: &str, what: &str) {
        match (self.answer)(&mut self.store, bot, about, text) {
            Ok(()) => (self.log)(&format!("{what}; the owner was told")),
            Err(e) => (self.log)(&format!("{what}; the owner could not be told: {e}")),
        }
    }

    fn trouble(&mut self, bot: &str, why: String) {
        if self.trouble.get(bot) != Some(&why) {
            (self.log)(&format!("not delivered to {bot}: {why}"));
            self.trouble.insert(bot.to_string(), why);
        }
    }
}

/// How whoever is to be at `on` stands, `waits` for something or not.
fn stands(on: Option<&Running>, waits: bool) -> Stands {
    match on.map(|on| on.status.as_deref()) {
        None => Stands::Gone,
        Some(Some("working")) => Stands::Working,
        Some(Some("blocked")) => Stands::Blocked,
        Some(Some("error")) => Stands::Error,
        Some(_) if waits => Stands::Waiting,
        Some(_) => Stands::Stopped,
    }
}

/// The owner's messages `ws` by the app they came by: the last one's
/// `<platform>/<its id>`, and how many.
fn by_app<'a>(ws: impl Iterator<Item = &'a Waiting>) -> Vec<(String, usize)> {
    let mut apps: Vec<(&str, &str, usize)> = Vec::new();
    for w in ws {
        match apps.iter_mut().find(|(via, ..)| *via == w.via) {
            Some((_, last, n)) => (*last, *n) = (&w.message, *n + 1),
            None => apps.push((&w.via, &w.message, 1)),
        }
    }
    apps.into_iter().map(|(via, last, n)| (format!("{via}/{last}"), n)).collect()
}

/// The lock file that makes yonderd one of a kind; it holds its pid.
pub fn lock_path(home: &Path) -> PathBuf {
    home.join("yonderd.lock")
}

/// How long a taken instance lock is tried again: far longer than a
/// look by `running_pid`, far shorter than any yonderd runs.
const LOCK_PATIENCE: Duration = Duration::from_millis(250);

/// Held for as long as this yonderd runs.
pub struct InstanceLock(#[allow(dead_code)] File);

impl InstanceLock {
    /// The lock, or None if another yonderd holds it.
    ///
    /// `running_pid` (`yonder ctl status`) takes the lock shared for a
    /// moment to ask whether anyone holds it; a yonderd starting just then
    /// found it taken and gave up as `already_running`, never to run. A
    /// yonderd holds it for as long as it runs, a look for microseconds:
    /// so a taken lock is tried again for a while before it counts.
    pub fn acquire(home: &Path) -> std::io::Result<Option<InstanceLock>> {
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(lock_path(home))?;
        let until = std::time::Instant::now() + LOCK_PATIENCE;
        while !flock(&file, libc::LOCK_EX)? {
            if std::time::Instant::now() >= until {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        file.set_len(0)?;
        file.rewind()?;
        write!(file, "{}", std::process::id())?;
        Ok(Some(InstanceLock(file)))
    }
}

/// The pid of the running yonderd, if one runs.
pub fn running_pid(home: &Path) -> std::io::Result<Option<u32>> {
    let mut file = match File::open(lock_path(home)) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    // Free to share: nobody holds it.
    if flock(&file, libc::LOCK_SH)? {
        return Ok(None);
    }
    let mut pid = String::new();
    file.read_to_string(&mut pid)?;
    Ok(Some(pid.trim().parse().unwrap_or(0)))
}

/// Takes a lock without waiting; false if someone else has it.
pub(crate) fn flock(file: &File, how: libc::c_int) -> std::io::Result<bool> {
    // SAFETY: flock on a descriptor we own.
    if unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::WouldBlock { Ok(false) } else { Err(e) }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    static NEVER: AtomicBool = AtomicBool::new(false);
    use crate::NewReminder;
    use crate::when::Rule;

    const T0: i64 = 1_795_668_322;

    #[derive(Clone, Copy, Default, PartialEq)]
    enum Send {
        #[default]
        Works,
        /// hc refused: nothing pasted.
        Refused,
        /// Pasted, then cut short: hc timed out.
        PastedThenTimedOut,
    }

    #[derive(Clone, Default)]
    struct FakeHc {
        /// Each bot's live terminal.
        to: Rc<RefCell<HashMap<String, String>>>,
        /// Bots no longer defined.
        gone: Rc<RefCell<Vec<String>>>,
        /// What reached the terminal.
        sent: Rc<RefCell<Vec<(String, String)>>>,
        how: Rc<RefCell<Send>>,
        /// What runs in each bot's terminal (else pi) and its status.
        agent: Rc<RefCell<HashMap<String, (String, String)>>>,
        /// What the terminal shows, read after read; the last over again.
        screens: Rc<RefCell<std::collections::VecDeque<String>>>,
        /// Keys pressed and interrupts, in order.
        keys: Rc<RefCell<Vec<String>>>,
        /// hc's turn of every terminal.
        turn: Rc<RefCell<u64>>,
        /// Bots with keep = true.
        kept: Rc<RefCell<Vec<String>>>,
        /// Bots with keep = true not to be kept up, and why.
        held: Rc<RefCell<Vec<(String, String)>>>,
        /// Bots started, in order.
        started: Rc<RefCell<Vec<String>>>,
        /// Live terminals among those started.
        live: Rc<RefCell<Vec<String>>>,
        /// The bots looked for (`hc ls`), in order.
        finds: Rc<RefCell<Vec<String>>>,
        /// `hc ls` fails.
        ls_fails: Rc<RefCell<bool>>,
        /// A send says no turn, and its pi works on it at once.
        works_untold: Rc<RefCell<bool>>,
        /// The terminal a worker is started at, if it can be; whether it
        /// takes its task in; who was started, for what.
        starts: Rc<RefCell<Option<(String, bool)>>>,
        /// hc refuses to start one; it is somebody else's terminal.
        refuses: Rc<RefCell<bool>>,
        anothers: Rc<RefCell<bool>>,
        given: Rc<RefCell<Vec<crate::jobs::Ready>>>,
        /// Once the first is looked for, the second starts working.
        then_working: Rc<RefCell<Option<(String, String)>>>,
    }

    impl FakeHc {
        /// nova's terminal is `to`.
        fn at(&self, to: &str) {
            self.to.borrow_mut().insert("nova".into(), to.into());
        }
    }

    impl Deliver for FakeHc {
        fn known(&self, bot: &str) -> bool {
            !self.gone.borrow().iter().any(|b| b == bot)
        }
        fn find(&mut self, bot: &str) -> Result<Option<Running>, String> {
            self.finds.borrow_mut().push(bot.into());
            if self.then_working.borrow().as_ref().is_some_and(|(after, _)| after == bot) {
                let (_, works) = self.then_working.borrow_mut().take().unwrap();
                self.agent.borrow_mut().insert(works, ("pi".into(), "working".into()));
            }
            if *self.ls_fails.borrow() {
                return Err("hc ls: exit:1: no kind: the core is restarting".into());
            }
            let (agent, status) = self.agent.borrow().get(bot).cloned().unwrap_or(("pi".into(), "idle".into()));
            let turn = Some(*self.turn.borrow());
            Ok(self.to.borrow().get(bot).map(|a| Running { address: a.clone(), agent: Some(agent), status: Some(status), turn }))
        }
        fn screen(&mut self, _: &str) -> Result<String, String> {
            let mut screens = self.screens.borrow_mut();
            let screen = if screens.len() > 1 { screens.pop_front() } else { screens.front().cloned() };
            Ok(screen.unwrap_or_default())
        }
        fn interrupt(&mut self, to: &str) -> Result<String, String> {
            self.keys.borrow_mut().push(format!("interrupt {to}"));
            Ok("stopped".into())
        }
        fn escape(&mut self, to: &str) -> Result<(), String> {
            self.keys.borrow_mut().push(format!("esc {to}"));
            Ok(())
        }
        fn kept(&self) -> crate::bot::Kept {
            crate::bot::Kept { up: self.kept.borrow().clone(), held: self.held.borrow().clone() }
        }
        fn start(&mut self, bot: &str) -> Result<String, String> {
            self.started.borrow_mut().push(bot.into());
            let at = format!("t{}", self.started.borrow().len());
            self.live.borrow_mut().push(at.clone());
            Ok(at)
        }
        fn end(&mut self, at: &str) -> Result<(), String> {
            self.keys.borrow_mut().push(format!("end {at}"));
            Ok(())
        }
        fn give(&mut self, part: &crate::jobs::Ready) -> Result<crate::jobs::Doer, NotGiven> {
            self.given.borrow_mut().push(part.clone());
            let Some((at, told)) = self.starts.borrow().clone() else { return Err(NotGiven { why: format!("no {} here", part.who), for_good: *self.refuses.borrow() }) };
            Ok(crate::jobs::Doer { name: part.who.clone(), target: format!("@{at}"), ours: !*self.anothers.borrow(), told })
        }
        fn alive(&mut self, at: &str) -> Result<bool, String> {
            Ok(self.live.borrow().iter().any(|t| t == at))
        }
        fn send(&mut self, to: &str, text: &str) -> Result<Option<u64>, SendError> {
            let how = *self.how.borrow();
            if how == Send::Refused {
                return Err(SendError::NotSent("hc send: exit:3: busy".into()));
            }
            self.sent.borrow_mut().push((to.into(), text.into()));
            if *self.works_untold.borrow() {
                let bot = self.to.borrow().iter().find(|(_, a)| *a == to).map(|(b, _)| b.clone()).unwrap();
                self.agent.borrow_mut().insert(bot, ("pi".into(), "working".into()));
                return Ok(None);
            }
            match how {
                Send::PastedThenTimedOut => Err(SendError::Unknown("hc send: timeout".into())),
                _ => Ok(Some(*self.turn.borrow())),
            }
        }
    }

    #[derive(Clone, Default)]
    struct FakeNotifier(Rc<RefCell<Vec<String>>>);

    impl Notifier for FakeNotifier {
        fn notify(&mut self, title: &str, text: &str) {
            self.0.borrow_mut().push(format!("{title}: {text}"));
        }
    }

    fn daemon(name: &str) -> (Daemon<FakeHc, FakeNotifier>, FakeHc, FakeNotifier, PathBuf) {
        let dir = crate::test_dir(name);
        let (hc, notes) = (FakeHc::default(), FakeNotifier::default());
        let mut d = Daemon::new(Store::open(&dir).unwrap(), hc.clone(), notes.clone(), &NEVER, Box::new(|_| {})).unwrap();
        d.sessions = Sessions::under(&dir);
        (d, hc, notes, dir)
    }

    fn remind(d: &mut Daemon<FakeHc, FakeNotifier>, content: &str, every: Option<&str>) {
        let new = NewReminder { content: content.into(), next_fire_at: T0 + 60, every: every.and_then(Rule::parse), bot: "nova".into(), ..NewReminder::default() };
        d.store.add_reminder(&new, T0).unwrap();
    }

    #[test]
    fn sends_what_is_due_in_one_message() {
        let (mut d, hc, notes, dir) = daemon("sends_what_is_due_in_one_message");
        hc.at("t9");
        remind(&mut d, "drink water", None);
        remind(&mut d, "stand-up", Some("5m"));
        d.tick(T0).unwrap();
        assert!(hc.sent.borrow().is_empty());
        d.tick(T0 + 60).unwrap();
        let sent = hc.sent.borrow().clone();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, "t9");
        let segments: Vec<_> = sent[0].1.split("\n\n[yonder ").collect();
        assert_eq!(segments.len(), 2);
        assert!(segments[0].starts_with("[yonder kind=remind id=R-0001 trigger=time due=2026-11-26T04:46:22Z]\ndrink water"));
        assert!(segments[1].starts_with("kind=remind id=R-0002 trigger=time"));
        assert_eq!(*notes.0.borrow(), ["Yonder R-0001: drink water", "Yonder R-0002: stand-up"]);
        d.tick(T0 + 120).unwrap();
        assert_eq!(hc.sent.borrow().len(), 1);
        assert_eq!(d.store.meta("last_tick_at").unwrap().as_deref(), Some("2026-11-26T04:47:22Z"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A worker at its own terminal is told there, the owner's words while
    /// it works too; watched; its terminal ended a day after.
    #[test]
    fn a_job_s_worker_is_watched_and_told_at_its_terminal() {
        use crate::jobs::{By, Doer, Judge, NewJob};
        let (mut d, hc, _, dir) = daemon("a_job_s_worker_is_watched_and_told_at_its_terminal");
        hc.at("t9");
        let is = |status: &str| drop(hc.agent.borrow_mut().insert("@t5".into(), ("pi".into(), status.into())));
        let job = |d: &mut Daemon<FakeHc, FakeNotifier>| {
            let new = NewJob { title: "fix it".into(), said: "it breaks".into(), good: "it holds".into(), judge: Judge::Lead, lead: Some("nova".into()), ..Default::default() };
            let id = d.store.add_job(&new, T0).unwrap().id;
            d.store.give_job(&id, &Doer { name: "builder".into(), target: "@t5".into(), ours: true, told: true }, T0).unwrap();
            id
        };
        let id = job(&mut d);
        hc.to.borrow_mut().insert("@t5".into(), "t5".into());
        is("working");
        d.store.add_to_job(&id, "on the tablet too", T0).unwrap();
        d.tick(T0).unwrap();
        assert_eq!(hc.sent.borrow().iter().map(|(to, _)| to.as_str()).collect::<Vec<_>>(), ["t5"]);
        // Stopped, it is told once; what is not the owner's waits for a pause.
        is("idle");
        d.tick(T0 + 15).unwrap();
        d.tick(T0 + 615).unwrap();
        d.tick(T0 + 630).unwrap();
        d.tick(T0 + 645).unwrap();
        assert_eq!(hc.sent.borrow().len(), 2);
        assert!(hc.sent.borrow()[1].1.contains("end=stopped"));
        d.store.hand_in(&id, "it holds now", None, T0 + 700).unwrap();
        d.tick(T0 + 705).unwrap();
        assert_eq!(hc.sent.borrow()[2].0, "t9");
        d.store.ok_job(&id, By::Lead, None, T0 + 710).unwrap();
        d.tick(T0 + 720).unwrap();
        assert!(hc.keys.borrow().is_empty());
        d.tick(T0 + 710 + 86_400).unwrap();
        assert_eq!(*hc.keys.borrow(), ["end t5"]);

        // Gone: what waits for it is lost, and its lead told.
        let id = job(&mut d);
        hc.to.borrow_mut().remove("@t5");
        d.store.add_to_job(&id, "quick", T0).unwrap();
        d.tick(T0 + 15).unwrap();
        assert_eq!((d.store.pending().unwrap(), d.store.lost().unwrap()), (0, 1));
        d.tick(T0 + 135).unwrap();
        d.tick(T0 + 150).unwrap();
        let last = hc.sent.borrow().last().cloned().unwrap();
        assert!(last.0 == "t9" && last.1.contains("its session is gone"), "{last:?}");
        // hc not answering says nothing of it.
        *hc.ls_fails.borrow_mut() = true;
        d.tick(T0 + 700).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A conversation leads and asks at its own terminal, as a bot does: told
    /// there once it is free. Closed: an answer is known to have reached
    /// nobody, and what it was to look at is the owner's 12 hours on.
    #[test]
    fn a_conversation_leads_and_asks_at_its_terminal() {
        use crate::jobs::{Doer, Judge, NewJob};
        use crate::matters::{Close, NewAsk};
        let (mut d, hc, _, dir) = daemon("a_conversation_leads_and_asks_at_its_terminal");
        hc.to.borrow_mut().insert("@t16".into(), "t16".into());
        let ask = |d: &mut Daemon<FakeHc, FakeNotifier>| d.store.add_ask(&NewAsk { bot: "@t16".into(), question: "stop it?".into(), ..NewAsk::default() }, T0).unwrap().id;
        let handed_in = |d: &mut Daemon<FakeHc, FakeNotifier>, now| {
            let new = NewJob { title: "fix it".into(), said: "it breaks".into(), good: "it holds".into(), judge: Judge::Lead, lead: Some("@t16".into()), ..Default::default() };
            let id = d.store.add_job(&new, now).unwrap().id;
            d.store.give_job(&id, &Doer { name: "builder".into(), target: "@t5".into(), ours: true, told: true }, now).unwrap();
            d.store.hand_in(&id, "it holds now", None, now).unwrap();
            id
        };
        let sent = |d: &Daemon<FakeHc, FakeNotifier>, id: &str| d.store.asks(0).unwrap().into_iter().find(|a| a.id == id).unwrap().sent;

        let (first, second) = (ask(&mut d), ask(&mut d));
        handed_in(&mut d, T0);
        d.store.close_ask(&first, Close::Answer("yes"), T0).unwrap();
        d.tick(T0).unwrap();
        let (to, text) = hc.sent.borrow().last().cloned().unwrap();
        assert!(to == "t16" && text.contains("end=handed-in") && text.contains("]\nyes\n"), "{to}: {text}");
        assert_eq!(sent(&d, &first).as_deref(), Some("sent"));

        hc.to.borrow_mut().remove("@t16");
        d.store.close_ask(&second, Close::Answer("no"), T0 + 15).unwrap();
        let id = handed_in(&mut d, T0 + 15);
        d.tick(T0 + 15).unwrap();
        assert_eq!((hc.sent.borrow().len(), sent(&d, &second).as_deref()), (1, Some("undelivered")));
        d.tick(T0 + 15 + crate::jobs::WORD - 1).unwrap();
        assert_eq!(d.store.job(&id, T0).unwrap().state, "looking");
        d.tick(T0 + 15 + crate::jobs::WORD).unwrap();
        assert_eq!(d.store.job(&id, T0).unwrap().state, "showing");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A reminder a worker does: started by yonderd, its bot told only of
    /// what it found and of what could not be done, whatever the reason.
    #[test]
    fn a_reminder_s_worker_is_started_watched_and_ended() {
        use crate::matters::Came;
        let (mut d, hc, notes, dir) = daemon("a_reminder_s_worker_is_started_watched_and_ended");
        hc.at("t9");
        let new = NewReminder { content: "the releases".into(), next_fire_at: T0, every: Rule::parse("1h"), bot: "nova".into(), worker: Some("scout".into()), ..NewReminder::default() };
        d.store.add_reminder(&new, T0).unwrap();
        let at = |hc: &FakeHc, t: &str, status: &str| {
            *hc.starts.borrow_mut() = Some((t.into(), true));
            hc.to.borrow_mut().insert(format!("@{t}"), t.into());
            hc.agent.borrow_mut().insert(format!("@{t}"), ("pi".into(), status.into()));
        };
        let runs = |d: &Daemon<FakeHc, FakeNotifier>, now| d.store.runs(0, now).unwrap().into_iter().map(|r| r.state).collect::<Vec<_>>();

        // Nothing new: nobody is woken, and its terminal is ended soon.
        at(&hc, "t5", "working");
        d.tick(T0).unwrap();
        assert!(hc.given.borrow()[0].who == "scout" && hc.given.borrow()[0].task.contains("the releases"));
        assert!(d.store.end_shift("R-0001", "t5", Came::Nothing, Some("looked at 6"), None, T0 + 30).unwrap());
        d.tick(T0 + 45).unwrap();
        assert!(hc.keys.borrow().is_empty(), "it may still be ending its turn");
        d.tick(T0 + 150).unwrap();
        assert_eq!(*hc.keys.borrow(), ["end t5"]);
        assert_eq!((hc.sent.borrow().len(), notes.0.borrow().len(), runs(&d, T0 + 150)), (0, 0, vec!["nothing".to_owned()]));

        // Its terminal gone midway; hc not answering says nothing of it.
        let t = T0 + 3600;
        at(&hc, "t6", "working");
        d.tick(t).unwrap();
        *hc.ls_fails.borrow_mut() = true;
        d.tick(t + 200).unwrap();
        *hc.ls_fails.borrow_mut() = false;
        hc.to.borrow_mut().remove("@t6");
        for s in [215, 230, 335] {
            d.tick(t + s).unwrap();
        }
        assert_eq!(hc.sent.borrow().len(), 1);
        assert!(hc.sent.borrow()[0].1.contains("scout could not do it: its session is gone"), "{}", hc.sent.borrow()[0].1);
        d.store.end_run("R-0001", Came::Failed, Some("gone"), None, t + 400).unwrap();

        // Stopped without a word: told so, three times at most, and not
        // while it works; then what it shows is told.
        let t = T0 + 7200;
        at(&hc, "t7", "idle");
        for s in [0, 15, 600] {
            d.tick(t + s).unwrap();
        }
        assert_eq!(hc.sent.borrow().len(), 1, "not yet");
        d.tick(t + 615).unwrap();
        let last = hc.sent.borrow().last().cloned().unwrap();
        assert!(hc.sent.borrow().len() == 2 && last.0 == "t7" && last.1.contains("the releases: you stopped") && last.1.contains("yonder remind done R-0001 "), "{last:?}");
        at(&hc, "t7", "working");
        for s in [630, 2000] {
            d.tick(t + s).unwrap();
        }
        at(&hc, "t7", "idle");
        for s in [2015, 2615, 3200, 3215] {
            d.tick(t + s).unwrap();
        }
        assert_eq!((hc.sent.borrow().len(), runs(&d, t + 3215).len()), (4, 2), "told three times, and no result yet");
        hc.screens.borrow_mut().push_back("\nError: connection refused\n\n────\n".into());
        for s in [3800, 3815] {
            d.tick(t + s).unwrap();
        }
        let last = hc.sent.borrow().last().cloned().unwrap();
        assert!(hc.sent.borrow().len() == 5 && last.0 == "t9" && last.1.contains("stopped without saying what came of it") && last.1.contains("> Error: connection refused\n\nSee to it"), "{last:?}");
        // A word that comes too late changes nothing.
        assert!(d.store.end_shift("R-0001", "t7", Came::Done, Some("late"), None, t + 3830).is_err());

        // At it too long: ended at once, and the next waits for it.
        let t = T0 + 14_400;
        at(&hc, "t8", "working");
        d.tick(t).unwrap();
        d.tick(t + 3600).unwrap();
        assert_eq!(hc.given.borrow().len(), 4, "one at a time");
        d.tick(t + 7199).unwrap();
        assert!(!hc.keys.borrow().contains(&"end t8".to_owned()));
        at(&hc, "t10", "working");
        d.tick(t + 7200).unwrap();
        assert!(hc.keys.borrow().contains(&"end t8".to_owned()));
        d.tick(t + 7215).unwrap();
        assert!(hc.sent.borrow().last().unwrap().1.contains("not done in 2 hours") && hc.given.borrow().len() == 5);
        assert!(d.store.end_shift("R-0001", "t10", Came::Done, Some("1 of them"), None, t + 7230).unwrap());
        d.tick(t + 7245).unwrap();
        assert!(hc.sent.borrow().last().unwrap().1.contains("scout says: 1 of them"));

        // Started, and not up: that, with what it shows, at once.
        let t = t + 10_815;
        *hc.starts.borrow_mut() = Some(("t11".into(), false));
        *hc.screens.borrow_mut() = ["missing_file: MEMORY.md is not there".to_owned()].into();
        d.tick(t).unwrap();
        d.tick(t + 15).unwrap();
        assert!(hc.keys.borrow().contains(&"end t11".to_owned()));
        assert!(hc.sent.borrow().last().unwrap().1.contains("never ready for its task\nIts terminal showed last:\n> missing_file"));

        // hc says it can't be started, or its name is another's terminal
        // by now (left alone): that at once too.
        let t = t + 3615;
        *hc.starts.borrow_mut() = None;
        *hc.refuses.borrow_mut() = true;
        d.tick(t).unwrap();
        d.tick(t + 15).unwrap();
        assert!(hc.sent.borrow().last().unwrap().1.contains("it did not start: no scout here"));
        *hc.refuses.borrow_mut() = false;
        let t = t + 3615;
        *hc.starts.borrow_mut() = Some(("t12".into(), false));
        *hc.anothers.borrow_mut() = true;
        d.tick(t).unwrap();
        d.tick(t + 15).unwrap();
        assert!(hc.sent.borrow().last().unwrap().1.contains("there is no worker scout") && !hc.keys.borrow().contains(&"end t12".to_owned()));

        // hc not answering: tried again for a while.
        let t = t + 3615;
        *hc.starts.borrow_mut() = None;
        d.tick(t).unwrap();
        d.tick(t + 599).unwrap();
        let before = hc.sent.borrow().len();
        d.tick(t + 600).unwrap();
        d.tick(t + 615).unwrap();
        assert!(hc.sent.borrow().len() == before + 1 && hc.sent.borrow().last().unwrap().1.contains("it did not start: no scout here"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn waits_for_its_bot_and_sends_once() {
        let (mut d, hc, notes, dir) = daemon("waits_for_its_bot_and_sends_once");
        remind(&mut d, "drink water", None);
        d.tick(T0 + 60).unwrap();
        // Told here even with no terminal to deliver to.
        assert_eq!(notes.0.borrow().len(), 1);
        assert_eq!(d.store.pending().unwrap(), 1);
        hc.at("t9");
        *hc.how.borrow_mut() = Send::Refused;
        d.tick(T0 + 75).unwrap();
        assert_eq!(d.store.pending().unwrap(), 1);
        *hc.how.borrow_mut() = Send::Works;
        d.tick(T0 + 90).unwrap();
        d.tick(T0 + 105).unwrap();
        assert_eq!(hc.sent.borrow().len(), 1);
        assert_eq!(d.store.pending().unwrap(), 0);
        assert_eq!(notes.0.borrow().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_may_have_arrived_is_not_sent_again() {
        let (mut d, hc, _, dir) = daemon("what_may_have_arrived_is_not_sent_again");
        hc.at("t9");
        *hc.how.borrow_mut() = Send::PastedThenTimedOut;
        remind(&mut d, "drink water", None);
        d.tick(T0 + 60).unwrap();
        assert_eq!(hc.sent.borrow().len(), 1);
        assert_eq!((d.store.pending().unwrap(), d.store.lost().unwrap()), (0, 1));
        *hc.how.borrow_mut() = Send::Works;
        for t in [75, 90, 105] {
            d.tick(T0 + t).unwrap();
        }
        assert_eq!(hc.sent.borrow().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_backlog_goes_in_rounds_each_once() {
        let (mut d, hc, _, dir) = daemon("a_backlog_goes_in_rounds_each_once");
        d.batch_bytes = 900;
        for i in 1..=7 {
            // R-0003 is too big for any message.
            let content = if i == 3 { "y".repeat(1000) } else { format!("{i}{}", "x".repeat(150)) };
            remind(&mut d, &content, None);
        }
        d.tick(T0 + 60).unwrap();
        assert_eq!(d.store.pending().unwrap(), 7);
        let mut rounds = 1;
        while d.store.pending().unwrap() > 0 {
            let before = hc.sent.borrow().len();
            hc.at("t9");
            d.tick(T0 + 60 + 15 * rounds).unwrap();
            assert_eq!(hc.sent.borrow().len(), before + 1, "one send a round");
            rounds += 1;
            assert!(rounds < 10);
        }
        // Nobody was there the first round.
        let sent = hc.sent.borrow();
        assert_eq!(sent.len(), 3);
        assert!(sent.iter().all(|(_, t)| t.len() <= 900), "{sent:?}");
        let all: String = sent.iter().map(|(_, t)| t.as_str()).collect();
        for i in [1, 2, 4, 5, 6, 7] {
            assert_eq!(all.matches(&format!("id=R-000{i} ")).count(), 1, "R-000{i}");
        }
        assert_eq!(all.matches("id=R-0003 ").count(), 0);
        assert_eq!(d.store.lost().unwrap(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn each_bot_gets_its_own_and_none_waits_for_a_bot_gone() {
        let logged = Rc::new(RefCell::new(Vec::<String>::new()));
        let dir = crate::test_dir("each_bot_gets_its_own");
        let hc = FakeHc::default();
        let log = logged.clone();
        let mut d = Daemon::new(Store::open(&dir).unwrap(), hc.clone(), FakeNotifier::default(), &NEVER, Box::new(move |l| log.borrow_mut().push(l.into()))).unwrap();
        let add = |d: &mut Daemon<FakeHc, FakeNotifier>, content: &str, bot: &str| {
            let new = NewReminder { content: content.into(), next_fire_at: T0 + 60, every: None, bot: bot.into(), ..NewReminder::default() };
            d.store.add_reminder(&new, T0).unwrap();
        };
        add(&mut d, "water", "nova");
        add(&mut d, "disk", "ops");
        add(&mut d, "old", "trainer");
        hc.at("t9");
        hc.to.borrow_mut().insert("ops".into(), "homelab/t3".into());
        hc.gone.borrow_mut().push("trainer".into());
        d.tick(T0 + 60).unwrap();
        let sent = hc.sent.borrow().clone();
        assert_eq!(sent.len(), 2);
        assert!(sent[0].0 == "t9" && sent[0].1.contains("water") && !sent[0].1.contains("disk"));
        assert!(sent[1].0 == "homelab/t3" && sent[1].1.contains("disk"));
        assert_eq!((d.store.pending().unwrap(), d.store.lost().unwrap()), (0, 1));
        assert!(logged.borrow().iter().any(|l| l.starts_with("lost 1 for trainer: no such bot")), "{:?}", logged.borrow());
        // One not running: what is its waits, told once in the log.
        add(&mut d, "later", "ops");
        hc.to.borrow_mut().remove("ops");
        d.tick(T0 + 120).unwrap();
        d.tick(T0 + 135).unwrap();
        assert_eq!(d.store.pending().unwrap(), 1);
        let told: Vec<_> = logged.borrow().iter().filter(|l| l.starts_with("not delivered to ops")).cloned().collect();
        assert_eq!(told, ["not delivered to ops: ops has no live terminal (yonder.bot=ops); 1 waiting"]);
        hc.to.borrow_mut().insert("ops".into(), "homelab/t4".into());
        d.tick(T0 + 150).unwrap();
        assert_eq!(hc.sent.borrow().last().unwrap().0, "homelab/t4");
        std::fs::remove_dir_all(dir).unwrap();
    }

    thread_local! {
        static ANSWERS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static ABOUT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn answered(_: &mut Store, bot: &str, about: &str, text: &str) -> Result<(), String> {
        ANSWERS.with(|a| a.borrow_mut().push(format!("{bot}: {text}")));
        ABOUT.with(|a| a.borrow_mut().push(about.to_owned()));
        Ok(())
    }

    /// What the answers so far were about, where.
    fn about() -> Vec<String> {
        ABOUT.with(|a| std::mem::take(&mut *a.borrow_mut()))
    }

    fn answers() -> Vec<String> {
        ANSWERS.with(|a| std::mem::take(&mut *a.borrow_mut()))
    }

    /// A bot with keep = true and no live terminal is started; no other
    /// while that terminal is live; once it is gone, again only after the
    /// wait; once the bot is up, its tries start over. Meanwhile the
    /// owner's commands wait for it with its messages. One started and
    /// live, not up for long, is logged once.
    #[test]
    fn a_kept_bot_is_started_again() {
        use crate::wechat::Inbound;
        let dir = crate::test_dir("a_kept_bot_is_started_again");
        let (hc, logs) = (FakeHc::default(), Rc::new(RefCell::new(Vec::<String>::new())));
        let to_log = logs.clone();
        let mut d = Daemon::new(Store::open(&dir).unwrap(), hc.clone(), FakeNotifier::default(), &NEVER, Box::new(move |l| to_log.borrow_mut().push(l.into()))).unwrap();
        d.sessions = Sessions::under(&dir);
        d.answer = answered;
        hc.kept.borrow_mut().push("nova".into());
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let got: Vec<Inbound> = ["hi", "/new"].iter().enumerate().map(|(i, t)| Inbound { id: i.to_string(), from: "o1".into(), text: (*t).into(), media: vec![], context: None, at_ms: None }).collect();
        d.store.heard(&link, "", &got, T0).unwrap();
        d.tick(T0).unwrap();
        assert_eq!(*hc.started.borrow(), ["nova"]);
        assert!(answers().is_empty());
        assert_eq!(d.store.pending().unwrap(), 2);
        // Coming up: no other.
        d.tick(T0 + 30).unwrap();
        assert_eq!(hc.started.borrow().len(), 1);
        // Gone without coming up: again a minute after the start.
        hc.live.borrow_mut().clear();
        d.tick(T0 + 45).unwrap();
        assert_eq!(hc.started.borrow().len(), 1);
        d.tick(T0 + 60).unwrap();
        assert_eq!(hc.started.borrow().len(), 2);
        hc.live.borrow_mut().clear();
        d.tick(T0 + 150).unwrap();
        assert_eq!(hc.started.borrow().len(), 2, "the second wait is two minutes");
        d.tick(T0 + 180).unwrap();
        assert_eq!(hc.started.borrow().len(), 3);
        // Up: what waited goes; down again, started at once.
        hc.at("t3");
        d.tick(T0 + 190).unwrap();
        assert_eq!(hc.sent.borrow().len(), 1);
        hc.to.borrow_mut().clear();
        hc.live.borrow_mut().clear();
        d.tick(T0 + 200).unwrap();
        assert_eq!(hc.started.borrow().len(), 4);
        // No longer kept: left alone.
        hc.kept.borrow_mut().clear();
        hc.live.borrow_mut().clear();
        d.tick(T0 + 4000).unwrap();
        assert_eq!(hc.started.borrow().len(), 4);
        // Kept again, started; live and not up for long: logged once.
        hc.kept.borrow_mut().push("nova".into());
        d.tick(T0 + 5000).unwrap();
        assert_eq!(hc.started.borrow().len(), 5);
        let slow = || logs.borrow().iter().filter(|l| l.starts_with("nova started at t5 is not up after 300s")).count();
        d.tick(T0 + 5299).unwrap();
        assert_eq!(slow(), 0);
        d.tick(T0 + 5300).unwrap();
        d.tick(T0 + 5315).unwrap();
        assert_eq!((slow(), hc.started.borrow().len()), (1, 5));
        assert_eq!((keep_wait(1), keep_wait(2), keep_wait(6), keep_wait(40)), (60, 120, 1800, 1800));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A bot with keep = true whose name is a worker's too is not started,
    /// logged once; what waits for it stays, its commands too, for once
    /// the name is one's.
    #[test]
    fn a_kept_bot_named_as_a_worker_is_held() {
        use crate::wechat::Inbound;
        let dir = crate::test_dir("a_kept_bot_named_as_a_worker_is_held");
        let (hc, logs) = (FakeHc::default(), Rc::new(RefCell::new(Vec::<String>::new())));
        let to_log = logs.clone();
        let mut d = Daemon::new(Store::open(&dir).unwrap(), hc.clone(), FakeNotifier::default(), &NEVER, Box::new(move |l| to_log.borrow_mut().push(l.into()))).unwrap();
        d.sessions = Sessions::under(&dir);
        d.answer = answered;
        hc.held.borrow_mut().push(("nova".into(), "it is a worker too".into()));
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let got: Vec<Inbound> = ["hi", "/new"].iter().enumerate().map(|(i, t)| Inbound { id: i.to_string(), from: "o1".into(), text: (*t).into(), media: vec![], context: None, at_ms: None }).collect();
        d.store.heard(&link, "", &got, T0).unwrap();
        for at in [T0, T0 + 60, T0 + 4000] {
            d.tick(at).unwrap();
        }
        assert!(hc.started.borrow().is_empty());
        // The command waits with the message: not answered as for a bot
        // not running.
        assert_eq!(d.store.pending().unwrap(), 2);
        assert!(answers().is_empty());
        let said = || logs.borrow().iter().filter(|l| l.starts_with("nova has keep = true but is not kept up: it is a worker too")).count();
        assert_eq!(said(), 1);
        // Its name its own again: kept up.
        hc.held.borrow_mut().clear();
        hc.kept.borrow_mut().push("nova".into());
        d.tick(T0 + 5000).unwrap();
        assert_eq!(*hc.started.borrow(), ["nova"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The owner's commands go in their place among its messages, each
    /// alone, done rather than typed as they are, and answered: at once
    /// when the bot is not running (its messages wait), refused while it
    /// works; a menu one opens is closed.
    #[test]
    fn commands_are_done_in_their_place_and_answered() {
        use crate::wechat::Inbound;
        let (mut d, hc, _, dir) = daemon("commands_are_done_in_their_place_and_answered");
        d.answer = answered;
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let mut n = 0;
        let mut say = |d: &mut Daemon<FakeHc, FakeNotifier>, texts: &[&str]| {
            let got: Vec<Inbound> = texts.iter().map(|t| {
                n += 1;
                Inbound { id: n.to_string(), from: "o1".into(), text: (*t).into(), media: vec![], context: None, at_ms: None }
            }).collect();
            d.store.heard(&link, "", &got, T0).unwrap();
        };
        // Not running: commands answered, the message waits.
        say(&mut d, &["hi", "/new", "/help"]);
        d.tick(T0).unwrap();
        let got = answers();
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got[0].starts_with("nova: /new: nova is not running") && got[1].contains("/status") && got[1].ends_with("(nova is not running)"), "{got:?}");
        assert_eq!(d.store.pending().unwrap(), 1);
        // Running: the message first, alone; then the commands, in order.
        hc.at("t9");
        say(&mut d, &["/thinking low", "/model", "/stop", "/resume", "and this"]);
        *hc.screens.borrow_mut() = ["x\n────\n\n────\n", "x\n Thinking level: low\n────\n\n────\n"].map(String::from).into();
        d.tick(T0 + 15).unwrap();
        assert_eq!(hc.sent.borrow().len(), 1);
        assert!(hc.sent.borrow()[0].1.starts_with("[yonder kind=message id=1 "));
        assert!(answers().is_empty());
        d.tick(T0 + 30).unwrap();
        let sent: Vec<String> = hc.sent.borrow().iter().map(|(_, t)| t.clone()).collect();
        assert_eq!(sent[1], "/thinking low");
        assert!(sent[2].starts_with("[yonder kind=message") && sent[2].ends_with("\nand this"), "{sent:?}");
        let got = answers();
        assert_eq!(got[0], "nova: /thinking low:\nThinking level: low");
        assert!(got[1].starts_with("nova: /model opens a menu") && got[2] == "nova: /stop: nova is not working" && got[3].starts_with("nova: /resume is not a command here"), "{got:?}");
        // Working: only Yonder's own are done.
        hc.agent.borrow_mut().insert("nova".into(), ("pi".into(), "working".into()));
        say(&mut d, &["/new", "/stop"]);
        d.tick(T0 + 45).unwrap();
        let got = answers();
        assert_eq!(got, ["nova: /new: nova is working; /stop it first, or wait until it is done", "nova: /stop: stopped"]);
        assert_eq!(*hc.keys.borrow(), ["interrupt t9"]);
        // A name pi does not know: its menu, closed.
        hc.agent.borrow_mut().insert("nova".into(), ("pi".into(), "done".into()));
        *hc.screens.borrow_mut() = ["x\n────\n\n────\n", "> nope\n  No matching models\n  Enter to select · Escape/Ctrl+C to cancel\n────\n"].map(String::from).into();
        say(&mut d, &["/model nope"]);
        d.tick(T0 + 60).unwrap();
        assert!(answers()[0].starts_with("nova: /model nope: it wants a choice from a menu"));
        assert_eq!(hc.keys.borrow().last().map(String::as_str), Some("esc t9"));
        assert_eq!((d.store.pending().unwrap(), d.store.lost().unwrap()), (0, 0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The owner's messages to a pi are answered with what it last said
    /// in their turn, once that turn is over; once. One whose terminal
    /// went is lost and the owner told; a stopped turn says nothing; one
    /// waiting 12 hours expires; one to another harness is not waited on.
    #[test]
    fn the_owner_s_message_is_answered_when_its_turn_is_over() {
        use crate::wechat::Inbound;
        let (mut d, hc, _, dir) = daemon("the_owner_s_message_is_answered_when_its_turn_is_over");
        d.answer = answered;
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let say = |d: &mut Daemon<FakeHc, FakeNotifier>, id: &str, text: &str| {
            let got = [Inbound { id: id.into(), from: "o1".into(), text: text.into(), media: vec![], context: None, at_ms: None }];
            d.store.heard(&link, "", &got, T0).unwrap();
        };
        let reply = |d: &Daemon<FakeHc, FakeNotifier>, id: &str| -> Option<String> {
            d.store.conn.query_row("SELECT reply FROM deliveries WHERE message_id = ?1", [format!("wechat/{id}")], |r| r.get(0)).unwrap()
        };
        let folder = dir.join(".pi/agent/sessions/--tmp-example--");
        std::fs::create_dir_all(&folder).unwrap();
        let line = |role: &str, stop: &str, text: &str| {
            serde_json::json!({"type": "message", "message": {"role": role, "stopReason": stop, "content": [{"type": "text", "text": text}]}}).to_string()
        };
        let write = |lines: &[String]| std::fs::write(folder.join("s1.jsonl"), lines.join("\n") + "\n").unwrap();
        hc.at("t9");
        *hc.turn.borrow_mut() = 3;
        say(&mut d, "11", "who are you?");
        d.tick(T0).unwrap();
        let envelope = hc.sent.borrow()[0].1.clone();
        assert_eq!(reply(&d, "11").as_deref(), Some("waiting"));
        assert!(d.awaiting());
        // Its turn going on, though the file has words: nothing yet.
        write(&[line("user", "", &envelope), line("assistant", "toolUse", "let me see")]);
        hc.agent.borrow_mut().insert("nova".into(), ("pi".into(), "working".into()));
        d.answer_turns(T0 + 1).unwrap();
        // Over (hc's turn went up, done), the file has its end: answered, once.
        hc.agent.borrow_mut().insert("nova".into(), ("pi".into(), "done".into()));
        *hc.turn.borrow_mut() = 4;
        d.answer_turns(T0 + 2).unwrap();
        assert!(answers().is_empty(), "no end in the file yet");
        write(&[line("user", "", &envelope), line("assistant", "toolUse", "let me see"), line("assistant", "stop", "I am nova.")]);
        d.answer_turns(T0 + 3).unwrap();
        d.answer_turns(T0 + 4).unwrap();
        assert_eq!(answers(), ["nova: I am nova."]);
        assert_eq!(reply(&d, "11").as_deref(), Some("answered"));
        assert!(!d.awaiting());
        // Stopped: nothing said; the terminal gone: lost, and told.
        say(&mut d, "12", "long job");
        d.tick(T0 + 15).unwrap();
        let envelope = hc.sent.borrow()[1].1.clone();
        write(&[line("user", "", &envelope), line("assistant", "aborted", "")]);
        *hc.turn.borrow_mut() = 5;
        d.answer_turns(T0 + 16).unwrap();
        assert_eq!((reply(&d, "12").as_deref(), answers().len()), (Some("stopped"), 0));
        say(&mut d, "13", "and then?");
        d.tick(T0 + 30).unwrap();
        hc.at("t10");
        d.answer_turns(T0 + 31).unwrap();
        assert_eq!(reply(&d, "13").as_deref(), Some("lost"));
        assert_eq!(answers(), ["nova: nova stopped before it answered your last message"]);
        // Waited on for 12 hours: expired.
        say(&mut d, "14", "hello?");
        d.tick(T0 + 45).unwrap();
        d.answer_turns(T0 + 45 + 12 * 3600 + 1).unwrap();
        assert_eq!(reply(&d, "14").as_deref(), Some("expired"));
        // Another harness: not waited on.
        hc.agent.borrow_mut().insert("nova".into(), ("claude".into(), "done".into()));
        say(&mut d, "15", "hi");
        d.tick(T0 + 60).unwrap();
        assert_eq!(reply(&d, "15"), None);
        assert!(answers().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Messages answered in one turn are answered once, about the last
    /// that came; a command is answered where it came.
    #[test]
    fn an_answer_goes_where_its_messages_came() {
        use crate::wechat::Inbound;
        let (mut d, hc, _, dir) = daemon("an_answer_goes_where_its_messages_came");
        d.answer = answered;
        let wechat = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let said = |id: &str, text: &str| Inbound { id: id.into(), from: "o1".into(), text: text.into(), media: vec![], context: None, at_ms: None };
        d.store.heard(&wechat, "", &[said("21", "first"), said("22", "second")], T0).unwrap();
        hc.at("t9");
        *hc.turn.borrow_mut() = 3;
        d.tick(T0).unwrap();
        let typed = hc.sent.borrow()[0].1.clone();
        assert!(typed.contains("kind=message id=21 ") && typed.contains("kind=message id=22 "), "{typed}");
        let folder = dir.join(".pi/agent/sessions/--tmp-example--");
        std::fs::create_dir_all(&folder).unwrap();
        let user = serde_json::json!({"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": typed}]}});
        let end = serde_json::json!({"type": "message", "message": {"role": "assistant", "stopReason": "stop", "content": [{"type": "text", "text": "both"}]}});
        std::fs::write(folder.join("s1.jsonl"), format!("{user}\n{end}\n")).unwrap();
        *hc.turn.borrow_mut() = 4;
        d.answer_turns(T0 + 1).unwrap();
        assert_eq!(answers(), ["nova: both"]);
        assert_eq!(about(), ["wechat/22"]);
        let replies: Vec<String> = {
            let mut stmt = d.store.conn.prepare("SELECT message_id || ' ' || reply FROM deliveries ORDER BY id").unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        assert_eq!(replies, ["wechat/21 answered", "wechat/22 answered"]);
        d.store.heard(&wechat, "", &[said("23", "/stop")], T0 + 2).unwrap();
        d.tick(T0 + 15).unwrap();
        assert_eq!(answers(), ["nova: /stop: nova is not working"]);
        assert_eq!(about(), ["wechat/23"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// An agy that answered and left a command running in the background
    /// is working to hc: its answer goes once agy says it is done with its
    /// conversation, and only one it wrote.
    #[test]
    fn agy_s_answer_goes_when_agy_is_done() {
        use crate::wechat::Inbound;
        let (mut d, hc, _, dir) = daemon("agy_s_answer_goes_when_agy_is_done");
        d.answer = answered;
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let say = |d: &mut Daemon<FakeHc, FakeNotifier>, id: &str| {
            let got = [Inbound { id: id.into(), from: "o1".into(), text: "run it".into(), media: vec![], context: None, at_ms: None }];
            d.store.heard(&link, "", &got, T0).unwrap();
        };
        let reply = |d: &Daemon<FakeHc, FakeNotifier>, id: &str| -> Option<String> {
            d.store.conn.query_row("SELECT reply FROM deliveries WHERE message_id = ?1", [format!("wechat/{id}")], |r| r.get(0)).unwrap()
        };
        let home = dir.join(".gemini/antigravity-cli");
        let logs = home.join("brain/c1/.system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        let summaries = rusqlite::Connection::open(home.join("conversation_summaries.db")).unwrap();
        summaries.execute_batch("CREATE TABLE conversation_summaries (conversation_id text, status text, PRIMARY KEY (conversation_id))").unwrap();
        let agy_says = |status: &str| {
            summaries.execute("INSERT OR REPLACE INTO conversation_summaries VALUES ('c1', ?1)", [status]).unwrap();
        };
        let input = |text: &str| serde_json::json!({"type": "USER_INPUT", "status": "DONE", "content": text}).to_string();
        let response = |text: &str| serde_json::json!({"type": "PLANNER_RESPONSE", "status": "DONE", "content": text}).to_string();
        let write = |lines: &[String]| std::fs::write(logs.join("transcript_full.jsonl"), lines.join("\n") + "\n").unwrap();
        hc.at("t9");
        hc.agent.borrow_mut().insert("nova".into(), ("agy".into(), "working".into()));
        *hc.turn.borrow_mut() = 3;
        say(&mut d, "31");
        d.tick(T0).unwrap();
        let first = hc.sent.borrow()[0].1.clone();
        write(&[input(&first), response("started")]);
        agy_says("CASCADE_RUN_STATUS_RUNNING");
        d.answer_turns(T0 + 1).unwrap();
        assert_eq!(reply(&d, "31").as_deref(), Some("waiting"));
        agy_says("CASCADE_RUN_STATUS_IDLE");
        d.answer_turns(T0 + 2).unwrap();
        assert_eq!(answers(), ["nova: started"]);
        assert_eq!(reply(&d, "31").as_deref(), Some("answered"));
        // Taken in, nothing said yet: waited for, however long.
        say(&mut d, "32");
        d.tick(T0 + 15).unwrap();
        let second = hc.sent.borrow()[1].1.clone();
        write(&[input(&first), response("started"), input(&second)]);
        d.answer_turns(T0 + 16).unwrap();
        assert!(d.unanswered.is_empty());
        assert_eq!(reply(&d, "32").as_deref(), Some("waiting"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// agy's conversations under `dir` and what agy says of each
    /// (`conversation_summaries.db`; none: not readable).
    struct Agy {
        brain: PathBuf,
        summaries: Option<rusqlite::Connection>,
    }

    impl Agy {
        fn under(dir: &Path, readable: bool) -> Agy {
            let home = dir.join(".gemini/antigravity-cli");
            std::fs::create_dir_all(home.join("brain")).unwrap();
            let summaries = readable.then(|| {
                let c = rusqlite::Connection::open(home.join("conversation_summaries.db")).unwrap();
                c.execute_batch("CREATE TABLE conversation_summaries (conversation_id text, status text, PRIMARY KEY (conversation_id))").unwrap();
                c
            });
            Agy { brain: home.join("brain"), summaries }
        }

        fn says(&self, conversation: &str, status: &str) {
            let c = self.summaries.as_ref().unwrap();
            c.execute("INSERT OR REPLACE INTO conversation_summaries VALUES (?1, ?2)", [conversation, status]).unwrap();
        }

        fn write(&self, conversation: &str, lines: &[String]) {
            let logs = self.brain.join(conversation).join(".system_generated/logs");
            std::fs::create_dir_all(&logs).unwrap();
            std::fs::write(logs.join("transcript_full.jsonl"), lines.join("\n") + "\n").unwrap();
        }
    }

    /// A step of agy's at `at` (seconds into 2026-12-19T03:30).
    fn agy_step(kind: &str, at: u32, extra: serde_json::Value) -> String {
        let mut v = serde_json::json!({"type": kind, "status": "DONE", "created_at": format!("2026-12-19T03:{:02}:{:02}Z", 30 + at / 60, at % 60)});
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v.to_string()
    }

    fn agy_in(text: &str, at: u32) -> String {
        agy_step("USER_INPUT", at, serde_json::json!({"content": format!("<USER_REQUEST>\n{text}\n</USER_REQUEST>")}))
    }

    fn agy_said(text: &str, at: u32) -> String {
        agy_step("PLANNER_RESPONSE", at, serde_json::json!({"content": text}))
    }

    fn agy_working(at: u32) -> String {
        agy_step("PLANNER_RESPONSE", at, serde_json::json!({"content": "looking", "tool_calls": [{"name": "run_command"}]}))
    }

    /// An agy bot the owner said `ids` to, one after another, while hc
    /// says it works: what was typed for each.
    fn agy_asked(d: &mut Daemon<FakeHc, FakeNotifier>, hc: &FakeHc, ids: &[&str]) -> Vec<String> {
        use crate::wechat::Inbound;
        d.answer = answered;
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        hc.at("t9");
        hc.agent.borrow_mut().insert("nova".into(), ("agy".into(), "working".into()));
        *hc.turn.borrow_mut() = 3;
        for (i, id) in ids.iter().enumerate() {
            let got = [Inbound { id: (*id).into(), from: "o1".into(), text: "the report?".into(), media: vec![], context: None, at_ms: None }];
            d.store.heard(&link, "", &got, T0).unwrap();
            d.tick(T0 + 15 * i as i64).unwrap();
        }
        hc.sent.borrow().iter().map(|(_, typed)| typed.clone()).collect()
    }

    /// 2026-12-19: the owner asked again while agy worked on their first
    /// message; agy answered it and went on to the second, not idle in
    /// between. Its answer to the first goes when the second comes in after
    /// it (agy started another turn itself); the second's waits for agy to
    /// be done, or, agy not saying, for hc.
    #[test]
    fn an_agy_answer_goes_once_agy_goes_on_to_the_next_message() {
        for readable in [true, false] {
            let name = format!("an_agy_answer_goes_once_agy_goes_on_{readable}");
            let (mut d, hc, _, dir) = daemon(&name);
            let agy = Agy::under(&dir, readable);
            let typed = agy_asked(&mut d, &hc, &["112", "113"]);
            let mut lines = vec![agy_in(&typed[0], 1), agy_working(20), agy_said("the report", 116), agy_in(&typed[1], 141)];
            agy.write("c1", &lines);
            if readable {
                agy.says("c1", "CASCADE_RUN_STATUS_RUNNING");
            }
            d.answer_turns(T0 + 16).unwrap();
            assert_eq!(answers(), ["nova: the report"], "{name}");
            assert_eq!(replies(&d), ["answered", "waiting"], "{name}");
            lines.push(agy_said("and again", 346));
            agy.write("c1", &lines);
            d.answer_turns(T0 + 17).unwrap();
            assert_eq!(replies(&d), ["answered", "waiting"], "{name}");
            if readable {
                agy.says("c1", "CASCADE_RUN_STATUS_IDLE");
            } else {
                hc.agent.borrow_mut().insert("nova".into(), ("agy".into(), "done".into()));
                *hc.turn.borrow_mut() = 4;
            }
            d.answer_turns(T0 + 18).unwrap();
            d.answer_turns(T0 + 19).unwrap();
            assert_eq!((answers(), replies(&d)), (vec!["nova: and again".to_string()], vec!["answered".to_string(); 2]), "{name}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// Both in one look: agy answered the first message and went on to the
    /// second, and has said something to that one too, still working. The
    /// first's answer goes; the second's waits for agy to be idle, then
    /// goes once.
    #[test]
    fn an_agy_answer_closed_goes_and_the_one_at_the_end_waits_in_the_same_look() {
        let (mut d, hc, _, dir) = daemon("an_agy_answer_closed_goes_and_the_one_at_the_end_waits");
        let agy = Agy::under(&dir, true);
        let typed = agy_asked(&mut d, &hc, &["112", "113"]);
        agy.write("c1", &[agy_in(&typed[0], 1), agy_said("the report", 60), agy_in(&typed[1], 90), agy_said("and again", 120)]);
        agy.says("c1", "CASCADE_RUN_STATUS_RUNNING");
        d.answer_turns(T0 + 16).unwrap();
        assert_eq!((answers(), replies(&d)), (vec!["nova: the report".to_string()], vec!["answered".to_string(), "waiting".to_string()]));
        d.answer_turns(T0 + 17).unwrap();
        assert_eq!((answers(), replies(&d)), (vec![], vec!["answered".to_string(), "waiting".to_string()]));
        agy.says("c1", "CASCADE_RUN_STATUS_IDLE");
        d.answer_turns(T0 + 18).unwrap();
        d.answer_turns(T0 + 19).unwrap();
        assert_eq!((answers(), replies(&d)), (vec!["nova: and again".to_string()], vec!["answered".to_string(); 2]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The bot (c1) handed the owner's words on, unwrapped, to a worker of
    /// its harness (c2) that is done with them. hc says the bot works: the
    /// message is the bot's, where it came first, and waits for the bot's
    /// answer, whatever agy says of the worker's conversation. A bot done
    /// before the worker is answered for at once.
    #[test]
    fn an_agy_answer_is_the_bot_s_though_a_worker_is_done_first() {
        let (mut d, hc, _, dir) = daemon("an_agy_answer_is_the_bot_s_though_a_worker_is_done_first");
        let agy = Agy::under(&dir, true);
        let typed = agy_asked(&mut d, &hc, &["112"]);
        let mut bot = vec![agy_in(&typed[0], 1), agy_working(5)];
        agy.write("c1", &bot);
        agy.says("c1", "CASCADE_RUN_STATUS_RUNNING");
        agy.write("c2", &[agy_in(&typed[0], 9), agy_said("the worker's", 30)]);
        agy.says("c2", "CASCADE_RUN_STATUS_IDLE");
        d.answer_turns(T0 + 1).unwrap();
        assert_eq!((answers(), replies(&d)), (vec![], vec!["waiting".to_string()]));
        bot.push(agy_said("the bot's", 60));
        agy.write("c1", &bot);
        d.answer_turns(T0 + 2).unwrap();
        assert_eq!((answers(), replies(&d)), (vec![], vec!["waiting".to_string()]));
        agy.says("c1", "CASCADE_RUN_STATUS_IDLE");
        d.answer_turns(T0 + 3).unwrap();
        d.answer_turns(T0 + 4).unwrap();
        assert_eq!((answers(), replies(&d)), (vec!["nova: the bot's".to_string()], vec!["answered".to_string()]));
        std::fs::remove_dir_all(dir).unwrap();
        // The bot done, the worker not.
        let (mut d, hc, _, dir) = daemon("an_agy_answer_is_the_bot_s_the_worker_not_done");
        let agy = Agy::under(&dir, true);
        let typed = agy_asked(&mut d, &hc, &["112"]);
        agy.write("c1", &[agy_in(&typed[0], 1), agy_said("the bot's", 60)]);
        agy.says("c1", "CASCADE_RUN_STATUS_IDLE");
        agy.write("c2", &[agy_in(&typed[0], 9), agy_working(30)]);
        agy.says("c2", "CASCADE_RUN_STATUS_RUNNING");
        d.answer_turns(T0 + 1).unwrap();
        assert_eq!((answers(), replies(&d)), (vec!["nova: the bot's".to_string()], vec!["answered".to_string()]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn replies(d: &Daemon<FakeHc, FakeNotifier>) -> Vec<String> {
        let mut stmt = d.store.conn.prepare("SELECT reply FROM deliveries WHERE message_id IS NOT NULL ORDER BY id").unwrap();
        stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    }

    /// The bots looked for since the last call, in order of name.
    fn looked(hc: &FakeHc) -> Vec<String> {
        let mut bots = std::mem::take(&mut *hc.finds.borrow_mut());
        bots.sort();
        bots
    }

    /// Kept up, sent to and waited on, each bot's terminal is listed once a
    /// round, again before what waits for it goes (it may have started
    /// working since), and once more after something was typed there; once
    /// a look for answers.
    #[test]
    fn each_bot_is_looked_for_once_a_round_and_again_to_send() {
        use crate::wechat::Inbound;
        let (mut d, hc, _, dir) = daemon("each_bot_is_looked_for_once_a_round_and_again_to_send");
        d.answer = answered;
        *hc.turn.borrow_mut() = 3;
        let bots = ["nova", "ops", "trainer"];
        for (i, bot) in bots.iter().enumerate() {
            hc.to.borrow_mut().insert((*bot).into(), format!("t{}", i + 1));
            hc.kept.borrow_mut().push((*bot).into());
            let link = d.store.link(bot, "wechat", &format!("b{i}"), "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
            let got = [Inbound { id: i.to_string(), from: "o1".into(), text: "hi".into(), media: vec![], context: None, at_ms: None }];
            d.store.heard(&link, "", &got, T0).unwrap();
        }
        let thrice = bots.iter().flat_map(|b| [b.to_string(), b.to_string(), b.to_string()]).collect::<Vec<_>>();
        d.tick(T0).unwrap();
        assert_eq!((hc.sent.borrow().len(), looked(&hc)), (3, thrice.clone()));
        assert_eq!(replies(&d), ["waiting"; 3]);
        for bot in bots {
            let new = NewReminder { content: format!("for {bot}"), next_fire_at: T0 + 60, every: None, bot: bot.into(), ..NewReminder::default() };
            d.store.add_reminder(&new, T0).unwrap();
        }
        d.tick(T0 + 60).unwrap();
        assert_eq!((hc.sent.borrow().len(), looked(&hc)), (6, thrice));
        d.tick(T0 + 75).unwrap();
        assert_eq!(looked(&hc), bots);
        d.answer_turns(T0 + 76).unwrap();
        assert_eq!(looked(&hc), bots);
        assert_eq!((replies(&d), hc.started.borrow().len()), (vec!["waiting".to_string(); 3], 0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A bot that starts working after it was kept up, before what waits
    /// for it goes, is looked at again first: a /stop stops it, a reminder
    /// waits for its turn to end.
    #[test]
    fn a_bot_is_looked_at_again_before_what_waits_for_it_goes() {
        use crate::wechat::Inbound;
        let (mut d, hc, _, dir) = daemon("a_bot_is_looked_at_again_before_what_waits_for_it_goes");
        d.answer = answered;
        for (bot, at) in [("nova", "t1"), ("ops", "t2")] {
            hc.to.borrow_mut().insert(bot.into(), at.into());
            hc.kept.borrow_mut().push(bot.into());
        }
        // nova is idle when kept up, working by the time ops is.
        *hc.then_working.borrow_mut() = Some(("ops".into(), "nova".into()));
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let got = [Inbound { id: "1".into(), from: "o1".into(), text: "/stop".into(), media: vec![], context: None, at_ms: None }];
        d.store.heard(&link, "", &got, T0).unwrap();
        d.tick(T0).unwrap();
        assert_eq!((answers(), hc.keys.borrow().clone()), (vec!["nova: /stop: stopped".to_string()], vec!["interrupt t1".to_string()]));
        hc.agent.borrow_mut().insert("nova".into(), ("pi".into(), "idle".into()));
        *hc.then_working.borrow_mut() = Some(("ops".into(), "nova".into()));
        remind(&mut d, "drink water", None);
        d.tick(T0 + 60).unwrap();
        assert_eq!((hc.sent.borrow().len(), d.store.pending().unwrap()), (0, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A pi typed into is looked at again before its answer is: working on
    /// the message, it is not taken for done with it.
    #[test]
    fn a_bot_typed_into_is_looked_at_again() {
        use crate::wechat::Inbound;
        let (mut d, hc, _, dir) = daemon("a_bot_typed_into_is_looked_at_again");
        d.answer = answered;
        hc.at("t9");
        hc.agent.borrow_mut().insert("nova".into(), ("pi".into(), "done".into()));
        *hc.works_untold.borrow_mut() = true;
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let got = [Inbound { id: "1".into(), from: "o1".into(), text: "hi".into(), media: vec![], context: None, at_ms: None }];
        d.store.heard(&link, "", &got, T0).unwrap();
        d.tick(T0).unwrap();
        assert_eq!(replies(&d), ["waiting"]);
        assert!(d.unanswered.is_empty(), "its turn taken for over: {:?}", d.unanswered);
        assert_eq!(looked(&hc), ["nova", "nova"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// hc failing to list terminals: what waits for an answer is not taken
    /// for its terminal gone, nor anything sent; each bot asked for once,
    /// and again before what waits for it goes.
    #[test]
    fn hc_failing_to_list_loses_nothing() {
        use crate::wechat::Inbound;
        let (mut d, hc, _, dir) = daemon("hc_failing_to_list_loses_nothing");
        d.answer = answered;
        hc.at("t9");
        hc.kept.borrow_mut().push("nova".into());
        let link = d.store.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let got = [Inbound { id: "1".into(), from: "o1".into(), text: "hi".into(), media: vec![], context: None, at_ms: None }];
        d.store.heard(&link, "", &got, T0).unwrap();
        d.tick(T0).unwrap();
        assert_eq!(replies(&d), ["waiting"]);
        looked(&hc);
        *hc.ls_fails.borrow_mut() = true;
        remind(&mut d, "drink water", None);
        d.tick(T0 + 60).unwrap();
        d.answer_turns(T0 + 61).unwrap();
        assert_eq!(looked(&hc), ["nova", "nova", "nova"], "kept up, before delivering, in the look");
        assert_eq!((replies(&d), d.store.pending().unwrap(), hc.sent.borrow().len()), (vec!["waiting".to_string()], 1, 1));
        assert!(answers().is_empty() && hc.started.borrow().is_empty());
        *hc.ls_fails.borrow_mut() = false;
        d.tick(T0 + 75).unwrap();
        assert_eq!((d.store.pending().unwrap(), hc.sent.borrow().len()), (0, 2));
        assert_eq!(replies(&d), ["waiting"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_stopped_daemon_starts_nothing() {
        static STOPPED: AtomicBool = AtomicBool::new(true);
        let dir = crate::test_dir("a_stopped_daemon_starts_nothing");
        let hc = FakeHc::default();
        hc.at("t9");
        let mut d = Daemon::new(Store::open(&dir).unwrap(), hc.clone(), FakeNotifier::default(), &STOPPED, Box::new(|_| {})).unwrap();
        remind(&mut d, "drink water", None);
        remind(&mut d, "stand-up", Some("1m"));
        d.tick(T0 + 60).unwrap();
        assert!(hc.sent.borrow().is_empty());
        assert_eq!(d.store.due(T0 + 60).unwrap().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn waits_at_most_a_second_for_the_ledger() {
        let (mut d, _, _, dir) = daemon("waits_at_most_a_second_for_the_ledger");
        remind(&mut d, "drink water", None);
        let other = rusqlite::Connection::open(dir.join("ledger.db")).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        let start = std::time::Instant::now();
        assert!(matches!(d.tick(T0 + 60), Err(StoreError::Sql(_))));
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
        other.execute_batch("ROLLBACK").unwrap();
        d.tick(T0 + 60).unwrap();
        assert_eq!(d.store.pending().unwrap(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_instance_at_a_time() {
        let dir = crate::test_dir("one_instance_at_a_time");
        assert_eq!(running_pid(&dir).unwrap(), None);
        let lock = InstanceLock::acquire(&dir).unwrap().unwrap();
        assert!(InstanceLock::acquire(&dir).unwrap().is_none());
        assert_eq!(running_pid(&dir).unwrap(), Some(std::process::id()));
        drop(lock);
        // Free once let go: a child forked by another test just then holds
        // it until its exec closes it (flock is the open file's, shared).
        let until = std::time::Instant::now() + LOCK_PATIENCE;
        while running_pid(&dir).unwrap().is_some() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(running_pid(&dir).unwrap(), None);
        assert!(InstanceLock::acquire(&dir).unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A look at the lock while yonderd starts never keeps it from starting.
    #[test]
    fn a_look_at_the_lock_does_not_stop_a_start() {
        let dir = crate::test_dir("lock-look");
        let path = lock_path(&dir);
        std::fs::write(&path, "").unwrap();
        // Someone looking, holding it shared for 50 ms, as running_pid does
        // for a moment.
        let looking = File::open(&path).unwrap();
        assert!(flock(&looking, libc::LOCK_SH).unwrap());
        let let_go = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            drop(looking);
        });
        assert!(InstanceLock::acquire(&dir).unwrap().is_some(), "a start gave up on a look");
        let_go.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
#[path = "daemon_sim.rs"]
mod sim;
