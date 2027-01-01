//! The Tasks page (`docs/adr/0060`, `0063`), in two parts. Jobs: what
//! waits for the person (what bots ask of them, bots stopped at a choice
//! in their terminals, jobs nobody else sees to), and what they handed
//! over ([`crate::jobs`]). Scheduled: what came of each reminder, and what
//! bots wait for (`docs/adr/0062`). Yonder on the computer tells it as it
//! changes ([`crate::follow`]), the app looked at or not; it is kept on the
//! phone, and what is new in it told ([`crate::away`]). An answer goes
//! back with `yonder ask answer`: Yonder keeps the first, so one sent
//! twice is one.

use crate::bots::Row;
use crate::chat::time_of;
use crate::i18n::t;
use crate::jobs::{self, Job, Part};
use crate::live::{off, Live};
use crate::nav::{self, Route};
use crate::reminders::{due_said, in_said, ms_of, often, yonder_any, Reminder};
use crate::ui::{self, Prompt};
use crate::theme;
use herdc_engine::tools::Place;
use herdc_engine::Note;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// Where the last answer of each computer is kept, as it came.
const KEPT: &str = "matters";
/// What came of what was done is told within this, or nothing did.
const TELLS: Duration = Duration::from_secs(3);
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Ask {
    id: String,
    bot: String,
    question: String,
    why: Option<String>,
    #[serde(default)]
    options: Vec<String>,
    file: Option<String>,
    state: String,
    answer: Option<String>,
    #[serde(default)]
    told: bool,
    came: Option<String>,
    asked_at: String,
    closed_at: Option<String>,
    sent: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Run {
    id: i64,
    reminder: String,
    bot: String,
    content: String,
    due_at: String,
    state: String,
    said: Option<String>,
    file: Option<String>,
}

/// What a bot waits for, still. When it was last looked for isn't read:
/// it changes each time, with nothing new in it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Wait {
    id: String,
    bot: String,
    what: String,
    then: String,
    /// Seconds between looks.
    every: u64,
    until: String,
    unclear_since: Option<String>,
}

/// A worker or a bot, as `yonder` lists it; `wrong`, what keeps it from
/// being one.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Defined {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    harness: String,
    model: Option<String>,
    wrong: Option<String>,
    /// A bot that goes on with its conversation once started again.
    #[serde(default)]
    goes_on: bool,
}

/// A bot that has taken nothing of what came for it, since.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Stuck {
    bot: String,
    since: String,
}

impl Stuck {
    fn says(&self) -> String {
        t!("What came for it has waited since {}", at(&self.since))
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Matters {
    asks: Vec<Ask>,
    /// Last first.
    runs: Vec<Run>,
    #[serde(default)]
    reminders: Vec<Reminder>,
    /// The first set first; none from a Yonder before them.
    #[serde(default)]
    waits: Vec<Wait>,
    /// Last moved first.
    #[serde(default)]
    jobs: Vec<Job>,
    #[serde(default)]
    stuck: Vec<Stuck>,
    /// None from a Yonder that can't have them (or a reminder) changed.
    #[serde(default)]
    workers: Option<Vec<Defined>>,
    /// None from a Yonder that can't have them changed.
    #[serde(default)]
    bots: Vec<Defined>,
    /// The bot talked to first, on every device; empty: none; None: never
    /// chosen there, or a Yonder that doesn't keep it.
    #[serde(default)]
    lead: Option<String>,
    /// What this is known by there, to be told only what changed since.
    #[serde(default)]
    mark: Option<String>,
}

/// By computer.
#[derive(Clone, Default, PartialEq)]
struct All {
    loaded: bool,
    raw: BTreeMap<String, String>,
    read: BTreeMap<String, Matters>,
}

/// The asks and jobs something is being done about now.
#[derive(Clone, Default, PartialEq)]
pub struct Going(BTreeSet<String>);

impl Going {
    pub fn contains(&self, id: &str) -> bool {
        self.0.contains(id)
    }
}

pub fn going() -> Signal<Going> {
    global::<Going>()
}

fn all() -> Signal<All> {
    let all = global::<All>();
    if !all.with_untracked(|a| a.loaded) {
        let raw: BTreeMap<String, String> = Storage::get_item(KEPT).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let read = raw.iter().filter_map(|(k, t)| Some((k.clone(), serde_json::from_str(t).ok()?))).collect();
        all.set(All { loaded: true, raw, read });
    }
    all
}

/// Runs `yonder <words>` (shell words) on the computer: what it printed.
pub async fn yonder(live: &Live, words: &str) -> Result<Result<String, String>, String> {
    yonder_within(live, words, TIMEOUT).await
}

/// [`yonder`], given `limit`.
pub async fn yonder_within(live: &Live, words: &str, limit: Duration) -> Result<Result<String, String>, String> {
    yonder_on(live, None, words, limit).await
}

/// [`yonder_within`], on another `machine` of the computer's.
pub async fn yonder_on(live: &Live, machine: Option<String>, words: &str, limit: Duration) -> Result<Result<String, String>, String> {
    let there = live.there(machine)?;
    let Some(yonder) = live.view.with_untracked(|v| yonder_any(&v.templates)) else { return Ok(Err(String::new())) };
    let line = format!("{yonder} {words}");
    match off(async move { there.run(&["sh", "-c", &line], None, limit).await }).await {
        Some(Ok(ran)) if ran.ok() => Ok(Ok(ran.out())),
        Some(Ok(ran)) => Ok(Err(String::from_utf8_lossy(&ran.stderr).lines().next().unwrap_or_default().to_owned())),
        Some(Err(e)) => Err(e),
        None => Err(String::new()),
    }
}

/// What is so now is shown, once this is awaited after a change (`before`:
/// [`crate::follow::Following::matters`], from before it).
pub async fn shown(mut before: tokio::sync::watch::Receiver<u64>) {
    off(async move { tokio::time::timeout(TELLS, before.changed()).await.is_ok() }).await;
}

/// What this is known by on the computer; None: nothing of it is here.
pub fn known_by(live: &Live) -> Option<String> {
    all().with_untracked(|a| a.read.get(&live.computer.id()).and_then(|m| m.mark.clone()))
}

/// Takes in what changed; false: it doesn't fit what is here.
pub fn changed(live: &Live, set: &serde_json::Value) -> bool {
    let raw = all().with_untracked(|a| a.raw.get(&live.computer.id()).cloned());
    let was = raw.and_then(|t| serde_json::from_str(&t).ok());
    was.and_then(|was| herdc_engine::tools::transcript::follow::apply(&was, set)).is_some_and(|now| took(live, now))
}

/// Takes in all of it as it is now, and tells what is new; false: this
/// can't read it.
pub fn took(live: &Live, now: serde_json::Value) -> bool {
    let text = now.to_string();
    let now: Matters = match serde_json::from_value(now) {
        Ok(now) => now,
        Err(e) => {
            log::warn!("yonder's matters: {e}");
            // Asked again, it would be the same.
            return true;
        }
    };
    let (all, computer) = (all(), live.computer.id());
    let was = all.with_untracked(|a| a.read.get(&computer).cloned());
    // The first ever read has nothing new in it: all of it is.
    let news = was.map(|was| told(&was, &now)).unwrap_or_default();
    all.update(|a| {
        a.raw.insert(computer.clone(), text);
        a.read.insert(computer, now);
    });
    if let Err(full) = Storage::set_item(KEPT, all.with_untracked(|a| serde_json::to_string(&a.raw).unwrap_or_default())) {
        log::warn!("{KEPT} not kept: {full:?}");
    }
    let alone = news.len() == 1;
    for (which, title, body) in news {
        crate::away::matter(live, &which, title, body, alone);
    }
    true
}

/// What `now` has to tell that `was` had not: asks, and what came of
/// reminders. What had nothing new isn't told.
fn news<'a>(was: &Matters, now: &'a Matters) -> (Vec<&'a Ask>, Vec<&'a Run>) {
    let asks = now.asks.iter().filter(|a| a.state == "open" && !was.asks.iter().any(|w| w.id == a.id)).collect();
    let runs = now.runs.iter().filter(|r| matches!(r.state.as_str(), "done" | "failed") && !was.runs.iter().any(|w| w.id == r.id && w.state == r.state)).collect();
    (asks, runs)
}

fn newly_stuck<'a>(was: &'a Matters, now: &'a Matters) -> impl Iterator<Item = &'a Stuck> {
    now.stuck.iter().filter(|s| !was.stuck.contains(s))
}

/// All `now` has to tell that `was` had not: its id, a title, what it says.
fn told(was: &Matters, now: &Matters) -> Vec<(String, String, String)> {
    let (asks, runs) = news(was, now);
    let asks = asks.into_iter().map(|a| (a.id.clone(), t!("{} needs you", a.bot), a.question.clone()));
    let runs = runs.into_iter().map(|r| {
        let first: String = named(&r.content).chars().take(30).collect();
        (format!("run-{}", r.id), format!("{} · {first}", r.bot), said(r))
    });
    let jobs = now.jobs.iter().filter_map(|j| {
        let (title, said) = j.news(was.jobs.iter().find(|w| w.id == j.id))?;
        Some((format!("{JOB}{}", j.id), title, said))
    });
    let stuck = newly_stuck(was, now).map(|s| (format!("stuck-{}", s.bot), t!("Messages for {} are held up", s.bot), s.says()));
    stuck.chain(asks).chain(runs).chain(jobs).collect()
}

/// Whether the computer's Yonder keeps any of this (followed).
pub fn any(live: &Live) -> Memo<bool> {
    let (all, computer) = (all(), live.computer.id());
    computed(move || all.with(|a| a.read.contains_key(&computer)))
}

/// Keeps the bot talked to first as the computer's Yonder has it, chosen
/// here or on another device (not one its templates say is a worker).
pub fn follow_lead(live: &Live, prefs: crate::prefs::Prefs) {
    let (all, computer, view) = (all(), live.computer.id(), live.view);
    let lead = computed(move || {
        let said = all.with(|a| a.read.get(&computer).and_then(|m| m.lead.clone()))?;
        Some(view.with(|v| crate::bots::lead(v, Some(said).filter(|l| !l.is_empty()))))
    });
    let computer = live.computer.id();
    effect(move || if let Some(lead) = lead.get() {
        untracked(|| prefs.choose_lead(&computer, lead));
    });
}

/// `bot` is talked to first from now on (empty: none), on every device.
pub async fn choose_lead(live: &Live, bot: &str) -> Result<(), String> {
    let before = live.follow.matters();
    match yonder(live, &format!("lead -- {}", quoted(bot))).await {
        Ok(Ok(_)) => {
            shown(before).await;
            Ok(())
        }
        Ok(Err(e)) | Err(e) => Err(if e.is_empty() { t!("Not connected").into() } else { e }),
    }
}

/// The jobs handed over (followed), last moved first.
pub fn jobs(live: &Live) -> Memo<Vec<Job>> {
    let (all, computer) = (all(), live.computer.id());
    computed(move || all.with(|a| a.read.get(&computer).map(|m| m.jobs.clone()).unwrap_or_default()))
}

/// Something that waits for the person's word.
#[derive(Clone, Debug, PartialEq)]
enum Waits {
    Ask(Ask),
    Job(Job),
    /// A bot stopped at a choice in its terminal.
    Choice(String),
    Stuck(Stuck),
}

fn waits(live: &Live) -> Memo<Vec<Waits>> {
    let (all, computer) = (all(), live.computer.id());
    let rows = crate::bots::rows(live);
    computed(move || {
        let known = all.with(|a| a.read.get(&computer).map(|m| (m.asks.clone(), m.jobs.clone(), m.stuck.clone())).unwrap_or_default());
        let blocked = blocked(&rows.get());
        // One at a choice says so itself.
        let stuck: Vec<Waits> = known.2.into_iter().filter(|s| !blocked.contains(&s.bot)).map(Waits::Stuck).collect();
        let choices = blocked.into_iter().map(Waits::Choice).chain(stuck);
        let asks = known.0.into_iter().filter(|a| a.state == "open").map(Waits::Ask);
        choices.chain(asks).chain(known.1.into_iter().filter(|j| j.part(0) == Part::Stuck).map(Waits::Job)).collect()
    })
}

/// How much waits for the person's word.
pub fn waiting(live: &Live) -> Memo<usize> {
    let waits = waits(live);
    computed(move || waits.with(Vec::len))
}

/// What the person may change by hand: its id, its title, what it is.
pub fn changeable(live: &Live) -> Memo<Vec<(String, String, Kind)>> {
    let (all, computer) = (all(), live.computer.id());
    computed(move || {
        let of = |m: &Matters| {
            let tasks = tasks(m).into_iter().filter(|k| k.next.is_some()).map(|k| (k.id, k.name, Kind::Scheduled));
            let workers = m.workers.iter().flatten().map(|w| (w.name.clone(), w.name.clone(), Kind::Workers));
            tasks.chain(workers).chain(m.bots.iter().map(|b| (b.name.clone(), b.name.clone(), Kind::Bots))).collect::<Vec<_>>()
        };
        all.with(|a| a.read.get(&computer).map(of).unwrap_or_default())
    })
}

/// The bots with an ask that waits for the person.
pub fn asking(live: &Live) -> Memo<BTreeSet<String>> {
    let (all, computer) = (all(), live.computer.id());
    computed(move || all.with(|a| a.read.get(&computer).map(|m| m.asks.iter().filter(|a| a.state == "open").map(|a| a.bot.clone()).collect()).unwrap_or_default()))
}

/// Whether an ask is all there in a few lines: decided over the field of a
/// conversation, not opened first. With a file to look at, it isn't.
fn quick(a: &Ask) -> bool {
    // As wide as so many letters; a Chinese character is two.
    let fits = |s: &str, most: usize| !s.contains('\n') && s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<usize>() <= most;
    (1..=2).contains(&a.options.len()) && a.file.is_none() && fits(&a.question, 60) && a.options.iter().all(|o| fits(o, 12)) && a.why.as_deref().is_none_or(|w| fits(w, 80))
}

/// The bots stopped at a choice.
fn blocked(rows: &[Row]) -> Vec<String> {
    rows.iter().filter(|r| r.found.as_ref().is_some_and(|f| f.status == "blocked")).map(|r| r.name.clone()).collect()
}

pub fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Whom an answer being written to ask or job `id` is kept for, among
/// the drafts.
pub fn draft_key(live: &Live, id: &str) -> String {
    format!("{}\0ask:{id}", live.computer.id())
}

/// Has Yonder do `words` (`ask answer …`, `job ok …`) about ask or job `id`.
pub fn act(live: &Live, id: &str, words: String) {
    let going = going();
    if going.with_untracked(|g| g.contains(id)) {
        return;
    }
    ui::felt(ui::Felt::Sent);
    going.update(|g| {
        g.0.insert(id.to_owned());
    });
    let (l, id) = (live.clone(), id.to_owned());
    live.outlive(async move {
        let before = l.follow.matters();
        let did = yonder(&l, &words).await;
        // What is so now, whether or not it was heard to be done.
        if !matches!(did, Ok(Err(_))) {
            shown(before).await;
        }
        going.update(|g| {
            g.0.remove(&id);
        });
        match did {
            Err(why) | Ok(Err(why)) => {
                ui::felt(ui::Felt::Failed);
                let why = still_at_it(&why).unwrap_or(why);
                l.say(Note::error(if words.starts_with("ask") { t!("Not answered") } else { t!("Not done") }, why));
            }
            Ok(Ok(_)) if words.starts_with("remind now") => l.say(Note::info(t!("Begun"), t!("What comes of it shows here once it is done"))),
            Ok(Ok(_)) => crate::terminal::keep_draft(&draft_key(&l, &id), ""),
        }
    });
}

/// A reminder not gone off anew, its worker being at it from before.
fn still_at_it(why: &str) -> Option<String> {
    let (_, rest) = why.split_once(" is being done by ")?;
    Some(t!("{} is still at it", rest.split_once(',')?.0))
}

fn answer(live: &Live, id: &str, text: &str) {
    act(live, id, format!("ask answer {} -- {}", quoted(id), quoted(text)));
}

/// What came of a run, in words.
fn said(r: &Run) -> String {
    let told = r.said.clone().unwrap_or_default();
    match r.state.as_str() {
        "failed" => t!("Failed: {}", told),
        "done" => told,
        state if told.is_empty() => how(state).into(),
        state => format!("{} · {told}", how(state)),
    }
}

/// How a run is, in a word or two.
fn how(state: &str) -> &'static str {
    match state {
        "waiting" => t!("Waits for its bot"),
        "lost" => t!("May not have arrived"),
        "open" => t!("Given to its bot"),
        "quiet" => t!("No result told yet"),
        "silent" => t!("Never said what came of it"),
        "failed" => t!("Didn't work"),
        "nothing" => t!("Nothing new"),
        "done" => t!("Has a result"),
        _ => t!("No result yet"),
    }
}

/// The glyph and color a run's state goes by ("": never went off).
fn look(state: &str) -> (&'static str, AdaptiveColor) {
    match state {
        "done" | "answered" => ("check", theme::ADDED),
        "failed" => ("x", theme::BLOCKED),
        "quiet" | "silent" | "lost" => ("info", theme::WORKING),
        "open" | "waiting" => ("clock", theme::ACCENT),
        "nothing" | "dismissed" | "withdrawn" | "expired" => ("minus", theme::IDLE),
        _ => ("clock", theme::IDLE),
    }
}

/// Whether what came of it is something to read, or to look into.
fn tells(state: &str) -> bool {
    matches!(state, "done" | "failed" | "quiet" | "silent" | "lost")
}

/// How an ask ended, in words.
fn ended(a: &Ask) -> String {
    let words = a.answer.clone().unwrap_or_default();
    match a.state.as_str() {
        "answered" => t!("You: {}", words),
        "dismissed" => t!("You put it away").into(),
        "withdrawn" => t!("Taken back: {}", words),
        _ => t!("Nobody answered in 30 days").into(),
    }
}

pub fn at(utc: &str) -> String {
    ms_of(utc).map(time_of).unwrap_or_default()
}

/// A reminder's name: the first words of what it says, up to where it
/// goes into how (`Daily news: pick three …`, `整理记忆（每周一次）：…`).
fn named(content: &str) -> String {
    /// Shorter says too little.
    const LEAST: usize = 4;
    let first = content.lines().next().unwrap_or_default().trim();
    let end = first.char_indices().enumerate().find(|(n, (at, c))| {
        let ends = matches!(c, '：' | '（' | '，' | '。' | '；') || matches!(c, ':' | ',' | ';') && first[at + 1..].starts_with(' ') || *c == ' ' && first[at + 1..].starts_with('(');
        ends && *n >= LEAST
    });
    end.map_or(first, |(_, (at, _))| &first[..at]).to_owned()
}

/// A reminder, with each time it went off, last first.
#[derive(Clone, Debug, PartialEq)]
struct Task {
    id: String,
    bot: String,
    /// [`named`]; its whole first line if another has the same name.
    name: String,
    content: String,
    /// As it is set now, while it is.
    next: Option<Reminder>,
    runs: Vec<Run>,
}

impl Task {
    fn state(&self) -> &str {
        self.runs.first().map_or("", |r| &r.state)
    }

    /// The time it went off that its card is of: the last, if it
    /// [`tells`]; else the last result still, for a day, when all that
    /// went off since came to nothing or isn't done.
    fn telling(&self, now: u64) -> Option<&Run> {
        const STAYS: u64 = 24 * 3600 * 1000;
        let (n, run) = self.runs.iter().enumerate().find(|(_, r)| tells(&r.state))?;
        (n == 0 || run.state == "done" && ms_of(&run.due_at).is_some_and(|at| now < at + STAYS)).then_some(run)
    }

    fn due(&self) -> Option<String> {
        self.next.as_ref().and_then(due_said)
    }
}

/// The reminders that went off, last first, then those that never have.
fn tasks(m: &Matters) -> Vec<Task> {
    let mut all: Vec<Task> = Vec::new();
    for r in &m.runs {
        match all.iter_mut().find(|t| t.id == r.reminder) {
            Some(t) => t.runs.push(r.clone()),
            None => all.push(Task { id: r.reminder.clone(), bot: r.bot.clone(), name: named(&r.content), content: r.content.clone(), next: None, runs: vec![r.clone()] }),
        }
    }
    for r in &m.reminders {
        let next = Some(r.clone());
        match all.iter_mut().find(|t| t.id == r.id) {
            Some(t) => t.next = next,
            None => all.push(Task { id: r.id.clone(), bot: r.bot.clone().unwrap_or_default(), name: named(&r.content), content: r.content.clone(), next, runs: Vec::new() }),
        }
    }
    let names: Vec<String> = all.iter().map(|t| t.name.clone()).collect();
    for t in &mut all {
        if names.iter().filter(|n| **n == t.name).count() > 1 {
            t.name = t.content.lines().next().unwrap_or_default().trim().to_owned();
        }
    }
    all
}

/// What a tap on a row shows the whole of, by its id.
#[derive(Clone, PartialEq)]
enum Open {
    Ask(String),
    Task(String),
    Wait(String),
}

/// The action of a note of what is new here; its argument, which.
pub const SHOW: &str = "matters.show";
/// What starts a job's id there.
const JOB: &str = "job-";

/// The part of the page shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Shown {
    #[default]
    Jobs,
    Scheduled,
}

/// Shows `which` of what was told, over the page shown.
pub fn show(which: &str) {
    if let Some(id) = which.strip_prefix(JOB) {
        return nav::to(Route::Job(id.to_owned()));
    }
    global::<Shown>().set(if which.starts_with("run-") { Shown::Scheduled } else { Shown::Jobs });
    nav::to(Route::Matters);
}

/// Shows what Yonder keeps by number `id`, named in a conversation: a job's
/// page, else its sheet, over the conversation.
pub fn look_at(live: &Live, id: &str) {
    let computer = live.computer.id();
    let kept = all().with_untracked(|a| {
        a.read.get(&computer).is_some_and(|m| match id.as_bytes()[0] {
            b'J' => m.jobs.iter().any(|j| j.id == id),
            b'Q' => m.asks.iter().any(|a| a.id == id),
            b'W' => m.waits.iter().any(|w| w.id == id),
            _ => m.reminders.iter().any(|r| r.id == id) || m.runs.iter().any(|r| r.reminder == id),
        })
    });
    let id = id.to_owned();
    if !kept {
        return live.say(Note::info(t!("No longer among the tasks"), id));
    }
    dismiss_keyboard();
    let open = match id.as_bytes()[0] {
        b'J' => return nav::to(Route::Job(id)),
        b'Q' => Open::Ask(id),
        b'W' => Open::Wait(id),
        _ => Open::Task(id),
    };
    global::<Option<Open>>().set(Some(open));
}

/// The page, over the one it is looked at from, which is under it as it was.
pub fn over_page(live: Live) -> nsh_core::element::NavPage {
    ui::page(t!("Tasks")).child(scroll().flex_1().child(view().pb(ui::bottom_inset).child(page(live))))
}

/// The press, on the top right, that opens it, with how much waits there
/// for the person's word; nothing where this computer's Yonder keeps none.
pub fn over_button(live: &Live) -> impl IntoElement {
    let (any, waits) = (any(live), waits(live));
    let count = move || waits.with(Vec::len);
    when(move || any.get(), move || {
        view()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .h(px(34.0))
            .hit_slop(ui::reach(34.0))
            .mx(px(4.0))
            .px(px(12.0))
            .rounded(px(17.0))
            .bg(theme::RAISED)
            .active(|s| s.bg(theme::HOVER))
            .role(AccessibilityRole::Button)
            .label(move || if count() == 0 { t!("Tasks").to_owned() } else { format!("{} · {}", t!("Tasks"), count()) })
            .test_id("matters-over")
            .on_press(|| show(""))
            .child(text(t!("Tasks")).text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
            .child(when(move || count() > 0, move || text(move || count().to_string()).text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(theme::BLOCKED)))
    })
}

/// Over the field of the conversation with the agent at `address`: what
/// waits for the person's word, whoever's, decided there. Nothing while
/// typing: the room above the keyboard is small.
pub fn strip(live: Live, address: String) -> impl IntoElement {
    let (all, world) = (waits(&live), live.view);
    let whose = address.clone();
    let here = computed(move || world.with(|v| v.terminal(&whose).and_then(|t| crate::bots::bot_of(t)).map(str::to_owned)));
    // It asks something itself: that is large, this a line.
    let asked = computed(move || world.with(|v| v.terminal(&address).and_then(crate::agents::status_of) == Some("blocked")));
    // Its own choice is under its conversation already.
    // Nor what the page beside it shows.
    let beside = computed(|| crate::desk::on().then(|| nav::routes().with(|r| r.0.last().cloned())).flatten());
    let first = computed(move || {
        let (here, beside) = (here.get(), beside.get());
        let elsewhere = |w: &&Waits| match (w, &beside) {
            (_, Some(Route::Matters)) => true,
            (Waits::Job(j), Some(Route::Job(id))) => j.id == *id,
            (Waits::Choice(b), _) => Some(b) == here.as_ref(),
            (Waits::Stuck(s), _) => Some(&s.bot) == here.as_ref(),
            _ => false,
        };
        all.with(|w| w.iter().filter(|w| !elsewhere(w)).cloned().collect::<Vec<_>>())
    });
    let asks = computed(move || first.with(|w| w.iter().filter_map(|w| if let Waits::Ask(a) = w { Some(a.clone()) } else { None }).collect::<Vec<_>>()));
    let (top, typing) = (computed(move || first.with(|w| w.first().cloned())), computed(|| keyboard_height().0 > 0.0));
    let (answers, to) = (live.clone(), live.clone());
    let open = signal(false);
    effect(move || if open.get() && asks.with(Vec::is_empty) { open.set(false) });
    let said = move || first.with(|w| match w.first() {
        Some(Waits::Ask(a)) => a.question.lines().next().unwrap_or_default().to_owned(),
        Some(Waits::Job(j)) => format!("{}: {}", j.title, j.how()),
        Some(Waits::Choice(b)) => t!("{} waits for you to choose", b),
        Some(Waits::Stuck(s)) => t!("Messages for {} are held up", s.bot),
        None => String::new(),
    });
    let close = move || open.set(false);
    view()
        .child(dynamic(move || {
            let Some(top) = top.get().filter(|_| !typing.get()) else { return view().into_element() };
            if let Waits::Ask(a) = &top
                && quick(a)
                && !asked.get()
            {
                return quick_card(answers.clone(), a.clone(), move || first.with(Vec::len), move || open.set(true)).into_element();
            }
            let to = to.clone();
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .mx(px(if crate::desk::on() { 24.0 } else { 12.0 }))
                .mb(px(6.0))
                .px(px(14.0))
                .h(px(44.0))
                .rounded(px(14.0))
                .bg(theme::POPOVER)
                .border_1()
                .border_color(theme::BORDER)
                .active(|s| s.bg(theme::HOVER))
                .role(AccessibilityRole::Button)
                .label(move || format!("{}: {}", t!("Needs your word"), said()))
                .test_id("waits-strip")
                .on_press(move || match first.with_untracked(|w| w.first().cloned()) {
                    Some(Waits::Ask(_)) => open.set(true),
                    Some(Waits::Job(j)) => nav::push(Route::Job(j.id)),
                    Some(Waits::Choice(b)) => nav::to(Route::Bot(b)),
                    Some(Waits::Stuck(s)) => see(&to, &s.bot, true),
                    None => {}
                })
                .child(view().w(px(8.0)).h(px(8.0)).rounded(px(4.0)).bg(theme::WORKING))
                .child(text(said).flex_1().text_size(theme::CALLOUT).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).number_of_lines(1))
                .child(text(move || match first.with(Vec::len) { 0 | 1 => t!("Needs your word").to_owned(), n => format!("{} {n}", t!("Needs your word")) }).text_size(theme::CAPTION).text_color(theme::DIM))
                .into_element()
        }))
        .child(ui::bottom_sheet().open(move || Some(open.get())).on_close(close).on_cancel(close).child(view().w_full().child(
            ui::sheet_panel().pb(move || px(safe_area().bottom.0 + 16.0)).child(ui::grabber().mb(px(12.0))).child(
                scroll().max_h(move || px(window().height.0 * 0.7)).child(view().gap(px(10.0)).test_id("waits-sheet").child(each(move || asks.get(), |a| a.id.clone(), {
                    let live = live.clone();
                    move |a, _| ask_card(live.clone(), a.get_untracked(), close)
                }))),
            ),
        )))
}

/// An ask that is [`quick`], over the field: its answers to press, and the
/// way to its whole card (`more`).
fn quick_card(live: Live, a: Ask, count: impl Fn() -> usize + 'static, more: impl Fn() + 'static) -> impl IntoElement {
    /// Just come, it may be under a finger meant for what was there.
    const SETTLED: Duration = Duration::from_millis(600);
    let came = Instant::now();
    let (all, id, world) = (going(), a.id.clone(), live.view);
    let going = computed(move || all.with(|g| g.contains(&id)));
    let off = move || going.get() || !world.with(|v| v.connected());
    let several = a.options.len() > 1;
    let answers = a.options.iter().enumerate().map(|(n, o)| {
        let (live, id, said) = (live.clone(), a.id.clone(), o.clone());
        choice(o.clone(), n == 0 && several, false).flex_1().justify_center().test_id(&format!("quick:{}:{}", a.id, n + 1)).disabled(off).on_press(move || if came.elapsed() >= SETTLED { answer(&live, &id, &said) })
    });
    view()
        .mx(px(if crate::desk::on() { 24.0 } else { 12.0 }))
        .mb(px(6.0))
        .p(px(14.0))
        .gap(px(6.0))
        .rounded(px(14.0))
        .bg(theme::POPOVER)
        .border_1()
        .border_color(ui::faint(theme::WORKING))
        .test_id("waits-strip")
        .child(calls(t!("Needs your word"), {
            let bot = a.bot.clone();
            move || if count() > 1 { format!("{bot} · {}", t!("{} in all", count())) } else { bot.clone() }
        }))
        .child(text(a.question.clone()).text_size(theme::BODY).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
        .children(a.why.clone().map(|w| text(w).text_size(theme::FOOTNOTE).text_color(theme::MUTED)))
        .child(
            view()
                .flex_row()
                .gap(px(8.0))
                .pt(px(4.0))
                .opacity(move || if off() { 0.5_f32 } else { 1.0 })
                .children(answers)
                .child(choice("…".into(), false, false).w(px(48.0)).justify_center().label(t!("In your own words…")).test_id(&format!("quick-more:{}", a.id)).on_press(more)),
        )
}

/// An answer to press; the one its bot would pick stands out, and (with
/// room) says so.
fn choice(said: String, picked: bool, room: bool) -> View {
    let (ink, under) = match (picked, room) {
        (true, false) => (theme::ACCENT_FOREGROUND, theme::ACCENT),
        // As wide as the card, all of it in that color is too much.
        (true, true) => (theme::ACCENT, theme::POPOVER),
        _ => (theme::FOREGROUND, theme::RAISED),
    };
    view()
        .flex_row()
        .items_center()
        .min_h(px(44.0))
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(10.0))
        .bg(under)
        .map(|v| if picked && room { v.bg(ui::faint(theme::ACCENT)) } else { v })
        .hover(|s| s.opacity(0.85))
        .active(|s| s.opacity(0.7))
        .role(AccessibilityRole::Button)
        .label(said.clone())
        .child(text(said).flex_shrink(1.0).map(|t| if room { t.flex_1() } else { t }).text_size(theme::ROW).font_weight(FontWeight::MEDIUM).text_color(ink))
        .children((picked && room).then(|| text(t!("Suggested")).text_size(theme::CAPTION).text_color(ink)))
}

/// What the person has to do with it, over a card: that, then `more`,
/// quieter.
pub fn calls(what: &'static str, more: impl Fn() -> String + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(text(what).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::WORKING))
        .child(text(move || Some(more()).filter(|m| !m.is_empty()).map(|m| format!("· {m}")).unwrap_or_default()).flex_1().text_size(theme::CAPTION).text_color(theme::DIM).number_of_lines(1))
}

fn page(live: Live) -> impl IntoElement {
    let (all, computer) = (all(), live.computer.id());
    let known = computed(move || all.with(|a| a.read.get(&computer).cloned().unwrap_or_default()));
    let shown = global::<Shown>();
    let waits = waits(&live);
    let open = global::<Option<Open>>();
    // Whose it is, said where there is more than one.
    let several = computed(move || known.with(|m| m.asks.iter().map(|a| &a.bot).chain(m.waits.iter().map(|w| &w.bot)).chain(m.runs.iter().map(|r| &r.bot)).collect::<BTreeSet<_>>().len() > 1));
    let scheduled = move || shown.get() == Shown::Scheduled;
    view()
        .pb(px(16.0))
        .test_id("matters")
        .child(
            view()
                .flex_row()
                .mx(theme::INSET)
                .mt(px(8.0))
                .p(px(3.0))
                .rounded(px(12.0))
                .bg(theme::RAISED)
                .child(part(t!("Jobs"), Shown::Jobs, "part:jobs", move || waits.with(Vec::len)))
                .child(part(t!("Scheduled"), Shown::Scheduled, "part:scheduled", || 0)),
        )
        .child(when(scheduled, move || scheduled_part(known, several, open)).otherwise(move || jobs_part(live.clone(), known, waits, several, open)))
}

/// One of the two parts, to turn to.
fn part(name: &'static str, mine: Shown, id: &'static str, count: impl Fn() -> usize + Copy + 'static) -> impl IntoElement {
    let shown = global::<Shown>();
    let on = move || shown.get() == mine;
    view()
        .flex_1()
        .flex_row()
        .h(px(38.0))
        .gap(px(5.0))
        .items_center()
        .justify_center()
        .rounded(px(10.0))
        // Raised off the track, in the light as in the dark.
        .bg(move || if !on() { Hsla::transparent_black() } else if dark() { theme::now(theme::SELECTED) } else { theme::now(theme::BACKGROUND) })
        .border_1()
        .border_color(move || if on() { theme::now(theme::BORDER) } else { Hsla::transparent_black() })
        .role(AccessibilityRole::Tab)
        .label(name)
        .accessibility_state(move || AccessibilityState { selected: on(), ..Default::default() })
        .test_id(id)
        .on_press(move || shown.set(mine))
        .child(text(name).text_size(theme::ROW).font_weight(FontWeight::SEMIBOLD).text_color(move || theme::now(if on() { theme::FOREGROUND } else { theme::MUTED })))
        .child(when(move || count() > 0, move || text(move || count().to_string()).text_size(theme::ROW).font_weight(FontWeight::SEMIBOLD).text_color(theme::BLOCKED)))
}

/// What waits for the person, and what they handed over: by what they
/// have to do with it.
fn jobs_part(live: Live, known: Memo<Matters>, waits: Memo<Vec<Waits>>, several: Memo<bool>, open: Signal<Option<Open>>) -> impl IntoElement {
    let of = move |part: Part| {
        computed(move || {
            let now = crate::chat::now_ms();
            known.with(|m| m.jobs.iter().filter(|j| j.part(now) == part && !j.told_with_whole()).cloned().collect::<Vec<_>>())
        })
    };
    let (look, fresh, going, over) = (of(Part::Look), of(Part::Fresh), of(Part::Going), of(Part::Over));
    let handled = computed(move || known.with(|m| m.asks.iter().filter(|a| a.state != "open").cloned().collect::<Vec<_>>()));
    let unfolded = signal(BTreeSet::<&'static str>::new());
    view()
        .pt(px(12.0))
        .gap(px(10.0))
        .child(when(move || waits.with(Vec::is_empty) && look.with(Vec::is_empty), || {
            card(view().flex_row().items_center().gap(px(12.0)).px(px(16.0)).py(px(12.0)).child(mark(|| "answered".into())).child(text(t!("Nothing needs your word")).flex_1().text_size(theme::ROW).text_color(theme::MUTED))).test_id("nothing-waits")
        }))
        .child(each(
            move || waits.get(),
            |w| match w {
                Waits::Ask(a) => a.id.clone(),
                Waits::Job(j) => j.id.clone(),
                Waits::Choice(b) => format!("choice {b}"),
                Waits::Stuck(s) => format!("stuck {}", s.bot),
            },
            move |w, _| match w.get_untracked() {
                Waits::Ask(a) => ask_card(live.clone(), a, || {}).into_element(),
                Waits::Job(j) => card(jobs::job_row(signal(j).read_only(), || false)).into_element(),
                Waits::Choice(b) => at_a_choice(b).into_element(),
                Waits::Stuck(s) => is_stuck(live.clone(), s).into_element(),
            },
        ))
        .child(each(move || look.get(), |j| j.id.clone(), |j, _| jobs::look_card(j)))
        .child(when(move || fresh.with(|j| !j.is_empty()), move || card(each(move || fresh.get(), |j| j.id.clone(), |j, n| jobs::job_row(j, move || n.get() > 0)))))
        .child(fold("going", "clock", t!("Under way"), move || going.with(Vec::len), unfolded, move || each(move || going.get(), |j| j.id.clone(), |j, _| jobs::job_row(j, || true)).into_element()))
        .child(fold("over", "check", t!("Over"), move || over.with(Vec::len) + handled.with(Vec::len), unfolded, move || {
            view()
                .child(each(move || over.get(), |j| j.id.clone(), |j, _| jobs::job_row(j, || true)))
                .child(each(move || handled.get(), |a| a.id.clone(), move |a, _| handled_row(a, || true, several, open)))
                .into_element()
        }))
}

/// What needs nothing of the person, in a line: how many; pressed, which.
/// None: not there.
fn fold(id: &'static str, icon: &'static str, title: &'static str, count: impl Fn() -> usize + Copy + 'static, unfolded: Signal<BTreeSet<&'static str>>, rows: impl Fn() -> AnyElement + Copy + 'static) -> impl IntoElement {
    let open = move || unfolded.with(|u| u.contains(id));
    when(move || count() > 0, move || {
        card(
            view()
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(12.0))
                        .px(px(16.0))
                        .h(px(52.0))
                        .active(|s| s.bg(theme::HOVER))
                        .role(AccessibilityRole::Button)
                        .label(move || format!("{title} · {}", count()))
                        .test_id(&format!("fold:{id}"))
                        .on_press(move || {
                            ui::smoothly();
                            unfolded.update(|u| if !u.remove(id) { u.insert(id); })
                        })
                        .child(view().w(px(28.0)).items_center().child(ui::glyph(icon, 16.0, theme::DIM)))
                        .child(text(title).flex_1().text_size(theme::ROW).font_weight(FontWeight::MEDIUM).text_color(theme::MUTED))
                        .child(text(move || count().to_string()).text_size(theme::FOOTNOTE).text_color(theme::DIM))
                        .child(ui::chevron(open, 14.0)),
                )
                .child(when(open, rows)),
        )
    })
}

/// What came of what goes off by itself, and when it does next.
fn scheduled_part(known: Memo<Matters>, several: Memo<bool>, open: Signal<Option<Open>>) -> impl IntoElement {
    let went = computed(move || {
        let now = crate::chat::now_ms();
        known.with(|m| tasks(m).into_iter().map(|t| (t.telling(now).cloned(), t)).collect::<Vec<_>>())
    });
    let results = computed(move || went.with(|all| all.iter().filter_map(|(run, t)| Some((t.clone(), run.clone()?))).collect::<Vec<_>>()));
    let quiet = move |goes: bool| computed(move || went.with(|all| all.iter().filter(|(run, t)| run.is_none() && t.next.is_some() == goes).map(|(_, t)| t.clone()).collect::<Vec<_>>()));
    let (others, stopped) = (quiet(true), quiet(false));
    let unfolded = signal(BTreeSet::<&'static str>::new());
    let awaited = computed(move || known.with(|m| m.waits.clone()));
    view()
        .child(when(move || went.with(Vec::is_empty) && awaited.with(Vec::is_empty), || ui::empty("clock", || t!("Nothing is scheduled").into(), t!("Tell a bot what to do and when, and it is listed here."))))
        .child(when(move || results.with(|w| !w.is_empty()), move || {
            view().child(ui::card_heading(t!("Latest results"))).child(view().gap(px(10.0)).child(each(move || results.get(), |(t, _)| t.id.clone(), move |t, _| result_card(t, several, open))))
        }))
        .child(when(move || others.with(|w| !w.is_empty()), move || {
            let heading = dynamic(move || ui::card_heading(if results.with(Vec::is_empty) { t!("All") } else { t!("The others") }));
            view().child(heading).child(card(each(move || others.get(), |t| t.id.clone(), move |t, n| task_row(t, n, several, open))))
        }))
        .child(view().pt(move || px(if stopped.with(Vec::is_empty) { 0.0 } else { 10.0 })).child(fold("stopped", "archive", t!("Not going off any more"), move || stopped.with(Vec::len), unfolded, move || each(move || stopped.get(), |t| t.id.clone(), move |t, n| task_row(t, n, several, open)).into_element())))
        .child(when(move || awaited.with(|w| !w.is_empty()), move || {
            view().child(ui::card_heading(t!("Watched for"))).child(card(each(move || awaited.get(), |w| w.id.clone(), move |w, n| wait_row(w, n, several, open))))
        }))
}

/// What Settings lists to be changed (docs/adr/0072).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Scheduled,
    Workers,
    Bots,
}

/// One of them: its id, its name, what it is (or what is `wrong` with it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Set {
    id: String,
    name: String,
    about: String,
    wrong: bool,
}

/// The computer's scheduled tasks, workers or bots (followed).
pub fn set(live: &Live, kind: Kind) -> Memo<Vec<Set>> {
    let (all, computer) = (all(), live.computer.id());
    let joined = |parts: Vec<&str>| parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    let defined = move |d: &Defined| Set {
        id: d.name.clone(),
        name: d.name.clone(),
        about: d.wrong.clone().unwrap_or_else(|| joined(vec![&d.description, &d.harness, d.model.as_deref().and_then(|m| m.rsplit('/').next()).unwrap_or_default()])),
        wrong: d.wrong.is_some(),
    };
    computed(move || {
        let of = |m: &Matters| match kind {
            Kind::Scheduled => tasks(m)
                .into_iter()
                .filter_map(|k| {
                    let every = k.next.as_ref()?.every.as_deref().map(often).unwrap_or_default();
                    let about = joined(vec![&k.bot, &every, &k.due().unwrap_or_default()]);
                    Some(Set { id: k.id, name: k.name, about, wrong: false })
                })
                .collect(),
            Kind::Workers => m.workers.iter().flatten().map(defined).collect::<Vec<_>>(),
            Kind::Bots => m.bots.iter().map(defined).collect(),
        };
        all.with(|a| a.read.get(&computer).map(of).unwrap_or_default())
    })
}

/// [`set`], a row each: pressed, to be changed.
pub fn set_card(those: Memo<Vec<Set>>) -> impl IntoElement {
    card(each(move || those.get(), |s| s.id.clone(), set_row))
}

/// Whether bot `name` goes on with its conversation once started again.
pub fn goes_on(live: &Live, name: &str) -> bool {
    all().with_untracked(|a| a.read.get(&live.computer.id()).is_some_and(|m| m.bots.iter().any(|b| b.name == name && b.goes_on)))
}

fn set_row(s: ReadSignal<Set>, n: ReadSignal<usize>) -> impl IntoElement {
    let id = s.with_untracked(|s| s.id.clone());
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(10.0))
        .min_h(px(60.0))
        .hover(|s| s.bg(theme::HOVER))
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .test_id(&format!("defined:{id}"))
        .on_press(move || nav::push(s.with_untracked(|s| Route::Change { id: s.id.clone(), title: s.name.clone() })))
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(text(move || s.with(|s| s.name.clone())).text_size(theme::ROW).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).number_of_lines(1))
                .child(text(move || s.with(|s| s.about.clone())).text_size(theme::FOOTNOTE).text_color(move || theme::now(if s.with(|s| s.wrong) { theme::BLOCKED } else { theme::MUTED })).number_of_lines(1)),
        )
        .child(ui::glyph("chevron-right", 14.0, theme::DIM))
        .child(when(move || n.get() > 0, || view().absolute().top(px(0.0)).left(px(16.0)).right(px(0.0)).h(px(1.0)).bg(theme::BORDER)))
}

pub fn body(s: String, ink: AdaptiveColor) -> Text {
    text(s).text_size(theme::BODY).text_color(ink).selectable(true)
}

pub fn small(s: String) -> Text {
    text(s).text_size(theme::FOOTNOTE).text_color(theme::MUTED).selectable(true)
}

pub fn card(rows: impl IntoElement) -> View {
    ui::on_card().child(rows)
}

/// How it is, at a glance ([`look`]).
fn mark(state: impl Fn() -> String + 'static) -> impl IntoElement {
    let looks = computed(move || look(&state()));
    dynamic(move || {
        let (icon, ink) = looks.get();
        view().w(px(28.0)).h(px(28.0)).flex_shrink(0.0).rounded(px(14.0)).bg(ui::faint(ink)).items_center().justify_center().child(ui::glyph(icon, 15.0, ink))
    })
}

/// Opens `bot`'s conversation: at its `newest` words, else where it was left.
fn see(live: &Live, bot: &str, newest: bool) {
    if let Some(found) = live.view.with_untracked(|v| crate::bots::find(v, bot)).filter(|f| f.talks) {
        crate::chat::talking().set(crate::chat::Talking(true));
        if newest {
            global::<crate::spot::Newest>().set(crate::spot::Newest(Some(found.address)));
        }
    }
    nav::to(Route::Bot(bot.to_owned()));
}

/// The press that does ([`see`]), `first` run before it.
fn see_button(live: &Live, bot: &str, newest: bool, first: impl Fn() + 'static) -> View {
    let (live, whose) = (live.clone(), bot.to_owned());
    view()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .flex_shrink(0.0)
        .h(px(32.0))
        .pl(px(8.0))
        .hit_slop(ui::reach(32.0))
        .role(AccessibilityRole::Button)
        .label(format!("{}: {bot}", t!("Open chat")))
        .test_id(&format!("see:{bot}"))
        .active(|s| s.opacity(0.6))
        .on_press(move || {
            first();
            see(&live, &whose, newest);
        })
        .child(text(t!("Open chat")).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::ACCENT))
        .child(ui::glyph("chevron-right", 12.0, theme::ACCENT))
}

/// A bot stopped at a choice: its page has it.
fn at_a_choice(bot: String) -> impl IntoElement {
    let id = format!("at-a-choice:{bot}");
    card(view().px(px(16.0)).py(px(12.0)).gap(px(4.0)).child(calls(t!("Needs your word"), {
        let bot = bot.clone();
        move || bot.clone()
    })).child(text(t!("It waits in its terminal for you to choose")).text_size(theme::ROW).text_color(theme::FOREGROUND)))
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .test_id(&id)
        .on_press(move || nav::to(Route::Bot(bot.clone())))
}

/// One that has taken nothing of what came for it: its conversation shows why.
fn is_stuck(live: Live, s: Stuck) -> impl IntoElement {
    let who = s.bot.clone();
    card(
        view().px(px(16.0)).pt(px(12.0)).pb(px(4.0)).gap(px(4.0)).child(calls(t!("Messages held up"), move || who.clone())).child(text(s.says()).text_size(theme::ROW).text_color(theme::FOREGROUND)).child(view().flex_row().justify_end().child(see_button(&live, &s.bot, true, || {}))),
    )
    .test_id(&format!("stuck:{}", s.bot))
}

/// An ask, open: what it is, its answers to press, the person's own
/// words, or none of it (`first`: what is done before it leads elsewhere).
fn ask_card(live: Live, a: Ask, first: impl Fn() + Copy + 'static) -> impl IntoElement {
    let (all, id, world) = (going(), a.id.clone(), live.view);
    let going = computed(move || all.with(|g| g.contains(&id)));
    let off = move || going.get() || !world.with(|v| v.connected());
    let options = a.options.iter().enumerate().map(|(n, o)| {
        let (live, id, said) = (live.clone(), a.id.clone(), o.clone());
        choice(o.clone(), n == 0 && a.options.len() > 1, true).test_id(&format!("answer:{}:{}", a.id, n + 1)).disabled(off).on_press(move || answer(&live, &id, &said))
    });
    let (own, own_id, away, away_id) = (live.clone(), a.id.clone(), live.clone(), a.id.clone());
    let write = move || {
        first();
        let (live, id) = (own.clone(), own_id.clone());
        own.outlive(async move {
            let who = draft_key(&live, &id);
            let prompt = Prompt { title: t!("Your answer").into(), placeholder: t!("Your answer").into(), value: crate::terminal::draft_of(&who), done: t!("Send"), masked: false, kept: Some(who) };
            if let Some(words) = live.words(prompt).await.filter(|w| !w.trim().is_empty()) {
                answer(&live, &id, &words);
            }
        });
    };
    card(
        view()
            .p(px(16.0))
            .gap(px(10.0))
            .test_id(&format!("ask:{}", a.id))
            .child(calls(t!("Needs your word"), {
                let said = format!("{} · {}", a.bot, at(&a.asked_at));
                move || said.clone()
            }))
            .child(text(a.question.clone()).text_size(theme::BODY).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).selectable(true))
            .children(a.why.clone().map(|w| text(w).text_size(theme::FOOTNOTE).text_color(theme::MUTED).selectable(true)))
            .children(a.file.clone().map(|f| file_button(f, None, first)))
            .child(
                view()
                    .gap(px(8.0))
                    .opacity(move || if off() { 0.5_f32 } else { 1.0 })
                    .children(options)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(quiet(t!("In your own words…"), write).disabled(off).test_id(&format!("own-words:{}", a.id)))
                            .child(quiet(t!("Never mind"), move || act(&away, &away_id, format!("ask dismiss {}", quoted(&away_id)))).disabled(off).test_id(&format!("put-away:{}", a.id)))
                            .child(see_button(&live, &a.bot, true, first)),
                    ),
            )
            .child(when(move || going.get(), || text(t!("Sending…")).text_size(theme::CAPTION).text_color(theme::MUTED))),
    )
}

/// A press among others that does less than they do.
fn quiet(said: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .h(px(36.0))
        .hit_slop(ui::reach(36.0))
        .justify_center()
        .role(AccessibilityRole::Button)
        .label(said)
        .active(|s| s.opacity(0.6))
        .on_press(press)
        .child(text(said).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::MUTED))
}

/// A row of a card: how it is, `title`, `second` under it, `side` on its
/// right.
pub fn row(id: String, state: impl Fn() -> String + 'static, title: impl Fn() -> String + 'static, second: impl Fn() -> String + 'static, side: impl Fn() -> String + 'static, below: impl Fn() -> bool + 'static, press: impl Fn() + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(10.0))
        .min_h(px(60.0))
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .test_id(&id)
        .on_press(press)
        .child(mark(state))
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(text(title).text_size(theme::ROW).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).number_of_lines(1))
                .child(text(second).text_size(theme::FOOTNOTE).text_color(theme::MUTED).number_of_lines(1)),
        )
        .child(text(side).text_size(theme::CAPTION).text_color(theme::DIM))
        .child(when(below, || view().absolute().top(px(0.0)).left(px(56.0)).right(px(0.0)).h(px(1.0)).bg(theme::BORDER)))
}

/// `bot` before `said`, if `several` have any.
fn whose(several: Memo<bool>, bot: &str, said: String) -> String {
    if several.get() { format!("{bot} · {said}") } else { said }
}

/// A reminder that came to something: what, and its file ([`Task::telling`]).
fn result_card(t: ReadSignal<(Task, Run)>, several: Memo<bool>, open: Signal<Option<Open>>) -> impl IntoElement {
    let id = t.with_untracked(|(t, _)| t.id.clone());
    let file = computed(move || t.with(|(_, r)| r.file.clone()));
    let when_ = move || t.with(|(t, r)| whose(several, &t.bot, if t.state() == "nothing" { format!("{} · {}", at(&r.due_at), t!("nothing new since")) } else { at(&r.due_at) }));
    let told = move || t.with(|(_, r)| if r.state == "failed" { r.said.clone().unwrap_or_default() } else { said(r) });
    card(
        view()
            .p(px(16.0))
            .gap(px(10.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .child(mark(move || t.with(|(_, r)| r.state.clone())))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(1.0))
                            .child(text(move || t.with(|(t, _)| t.name.clone())).text_size(theme::ROW).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
                            .child(text(when_).text_size(theme::CAPTION).text_color(theme::DIM).number_of_lines(1)),
                    ),
            )
            .child(text(told).text_size(theme::CALLOUT).line_height(px(21.0)).text_color(theme::FOREGROUND).number_of_lines(4))
            .child(when(move || file.with(Option::is_some), move || file.get().map(|f| file_button(f, Some(t!("Open the file")), || {})))),
    )
    .active(|s| s.bg(theme::HOVER))
    .role(AccessibilityRole::Button)
    .test_id(&format!("task:{id}"))
    .on_press(move || open.set(Some(Open::Task(id.clone()))))
}

/// A reminder with nothing to read: that, and when it goes off next.
fn task_row(t: ReadSignal<Task>, n: ReadSignal<usize>, several: Memo<bool>, open: Signal<Option<Open>>) -> impl IntoElement {
    let id = t.with_untracked(|t| t.id.clone());
    row(
        format!("task:{id}"),
        move || t.with(|t| t.state().to_owned()),
        move || t.with(|t| t.name.clone()),
        move || t.with(|t| whose(several, &t.bot, [Some(how(t.state()).to_owned()), t.runs.first().map(|r| at(&r.due_at))].into_iter().flatten().collect::<Vec<_>>().join(" · "))),
        move || t.with(|t| t.due().unwrap_or_default()),
        move || n.get() > 0,
        move || open.set(Some(Open::Task(id.clone()))),
    )
}

/// What a bot waits for: how often it is looked for, or since when it
/// can't be; and how long still.
fn wait_row(w: ReadSignal<Wait>, n: ReadSignal<usize>, several: Memo<bool>, open: Signal<Option<Open>>) -> impl IntoElement {
    let id = w.with_untracked(|w| w.id.clone());
    row(
        format!("wait:{id}"),
        move || w.with(|w| if w.unclear_since.is_some() { "quiet" } else { "open" }.to_owned()),
        move || w.with(|w| w.what.lines().next().unwrap_or_default().to_owned()),
        move || w.with(|w| whose(several, &w.bot, looks(w))),
        move || w.with(|w| ms_of(&w.until).and_then(in_said).map(|t| t!("Stops {}", t)).unwrap_or_default()),
        move || n.get() > 0,
        move || open.set(Some(Open::Wait(id.clone()))),
    )
}

/// How it is looked for, in words.
fn looks(w: &Wait) -> String {
    let (d, h, m) = (w.every / 86_400, w.every % 86_400 / 3600, w.every % 3600 / 60);
    let every: String = [(d, "d"), (h, "h"), (m, "m")].iter().filter(|(n, _)| *n > 0).map(|(n, unit)| format!("{n}{unit}")).collect();
    match &w.unclear_since {
        Some(since) => t!("Can't tell since {}", at(since)),
        None => often(&every),
    }
}

fn handled_row(a: ReadSignal<Ask>, below: impl Fn() -> bool + 'static, several: Memo<bool>, open: Signal<Option<Open>>) -> impl IntoElement {
    let id = a.with_untracked(|a| a.id.clone());
    row(
        format!("handled:{id}"),
        move || a.with(|a| a.state.clone()),
        move || a.with(|a| a.question.lines().next().unwrap_or_default().to_owned()),
        move || a.with(|a| whose(several, &a.bot, a.came.as_ref().map_or_else(|| ended(a), |c| t!("Then: {}", c)))),
        move || a.with(|a| a.closed_at.as_deref().map(at).unwrap_or_default()),
        below,
        move || open.set(Some(Open::Ask(id.clone()))),
    )
}

/// Opens `file` (whole path, on the computer itself), called `label`, else
/// by its name.
pub fn file_button(file: String, label: Option<&'static str>, first: impl Fn() + 'static) -> View {
    let name = file.rsplit('/').next().unwrap_or_default().to_owned();
    let shown = label.map_or_else(|| name.clone(), str::to_owned);
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .self_start()
        .h(px(32.0))
        .px(px(12.0))
        .rounded(px(16.0))
        .bg(ui::faint(theme::ACCENT))
        .hit_slop(ui::reach(32.0))
        .role(AccessibilityRole::Button)
        .label(format!("{}: {name}", t!("Open the file")))
        .active(|s| s.opacity(0.6))
        .on_press(move || {
            first();
            nav::push(crate::files::route(Place { on: None, folder: "/".into() }, file.clone(), None));
        })
        .child(ui::glyph("file", 14.0, theme::ACCENT))
        .child(text(shown).flex_shrink(1.0).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::ACCENT).number_of_lines(1))
}

/// A time a reminder went off, on the line of them all (down to the
/// `last`): when, how it is, what came of it.
fn went_off(r: Run, last: bool, close: impl Fn() + 'static) -> View {
    let state = r.state.clone();
    let (_, ink) = look(&r.state);
    let words = if tells(&r.state) { theme::FOREGROUND } else { theme::MUTED };
    view()
        .flex_row()
        .gap(px(12.0))
        .child(view().items_center().child(mark(move || state.clone())).children((!last).then(|| view().flex_1().w(px(1.0)).my(px(4.0)).bg(theme::BORDER))))
        .child(
            view()
                .flex_1()
                .pt(px(5.0))
                .pb(px(if last { 4.0 } else { 18.0 }))
                .gap(px(4.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .child(text(how(&r.state)).flex_1().text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(if tells(&r.state) { ink } else { theme::MUTED }))
                        .child(text(at(&r.due_at)).text_size(theme::CAPTION).text_color(theme::DIM)),
                )
                .children(r.said.filter(|s| !s.is_empty()).map(|s| text(s).text_size(theme::CALLOUT).line_height(px(21.0)).text_color(words).selectable(true)))
                .children(r.file.map(|f| file_button(f, None, close).mt(px(4.0)))),
        )
}

/// The whole of an ask, of what is waited for, or of a reminder: each
/// time it went off. Over whatever page it is asked for from.
pub fn sheet(live: Live) -> impl IntoElement {
    let (all, computer, open) = (all(), live.computer.id(), global::<Option<Open>>());
    let known = computed(move || all.with(|a| a.read.get(&computer).cloned().unwrap_or_default()));
    let close = move || open.set(None);
    let own = live.clone();
    // Whose, with the way to its conversation.
    let of = move |bot: &str, said: String| view().flex_row().items_center().child(small(said).flex_1()).children((!bot.is_empty()).then(|| see_button(&live, bot, false, close)));
    let title = move |s: String| text(s).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).selectable(true);
    ui::bottom_sheet().open(move || Some(open.with(Option::is_some))).on_close(close).on_cancel(close).child(view().w_full().child(
        ui::sheet_panel().pb(move || px(safe_area().bottom.0 + 16.0)).child(ui::grabber().mb(px(12.0))).child(
            scroll().max_h(move || px(window().height.0 * 0.7)).child(dynamic(move || {
                let all = view().px(px(20.0)).gap(px(10.0)).test_id("matter");
                match open.get() {
                    None => view().into_element(),
                    Some(Open::Ask(id)) => {
                        let Some(a) = known.with(|m| m.asks.iter().find(|a| a.id == id).cloned()) else { return view().into_element() };
                        if a.state == "open" {
                            return ask_card(own.clone(), a, close).into_element();
                        }
                        let reached = match (a.told, a.sent.as_deref()) {
                            (true, _) => Some(t!("You told it in the conversation")),
                            (_, Some("sent")) => Some(t!("Told to it")),
                            (_, Some("lost")) => Some(t!("May not have arrived")),
                            (_, Some(_)) => Some(t!("Waits till it is free")),
                            _ => None,
                        };
                        all.child(of(&a.bot, format!("{} · {}", a.bot, at(&a.asked_at))))
                            .child(title(a.question.clone()))
                            .children(a.why.clone().map(small))
                            .child(body(ended(&a), theme::FOREGROUND))
                            .child(small([a.closed_at.as_deref().map(at), reached.map(str::to_owned)].into_iter().flatten().collect::<Vec<_>>().join(" · ")))
                            .children(a.came.clone().map(|c| body(t!("Then: {}", c), theme::FOREGROUND)))
                            .children(a.file.clone().map(|f| file_button(f, None, close)))
                            .into_element()
                    }
                    Some(Open::Wait(id)) => {
                        let Some(w) = known.with(|m| m.waits.iter().find(|w| w.id == id).cloned()) else { return view().into_element() };
                        let stops = ms_of(&w.until).and_then(in_said).map(|t| t!("Stops {}", t));
                        let about = [Some(w.bot.clone()), Some(looks(&w)), stops].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                        all.child(view().gap(px(4.0)).child(title(w.what.clone())).child(of(&w.bot, about))).child(body(t!("Once it comes: {}", w.then), theme::FOREGROUND)).into_element()
                    }
                    Some(Open::Task(id)) => {
                        let Some(t) = known.with(|m| tasks(m).into_iter().find(|t| t.id == id)) else { return view().into_element() };
                        let last = t.runs.len().saturating_sub(1);
                        let often = t.next.as_ref().and_then(|r| r.every.as_deref()).map(often);
                        let about = [Some(t.bot.clone()).filter(|b| !b.is_empty()), often, t.due().map(|due| t!("Next {}", due))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
                        let runs: Vec<View> = t.runs.into_iter().enumerate().map(|(n, r)| went_off(r, n == last, close)).collect();
                        // Older Yonders have nothing changed, nor go off when told.
                        let can = t.next.is_some() && known.with(|m| m.workers.is_some());
                        let does = can.then(|| {
                            let (live, id, change, name) = (own.clone(), t.id.clone(), t.id.clone(), t.name.clone());
                            view()
                                .flex_row()
                                .gap(px(10.0))
                                .pt(px(4.0))
                                .child(ui::ghost_button(t!("Change it"), move || {
                                    close();
                                    nav::push(Route::Change { id: change.clone(), title: name.clone() });
                                }).flex_1().test_id("task-change"))
                                .child(ui::ghost_button(t!("Run it now"), move || {
                                    close();
                                    act(&live, &id, format!("remind now {}", quoted(&id)));
                                }).flex_1().test_id("task-now"))
                        });
                        all.child(view().gap(px(4.0)).child(title(t.name.clone())).child(of(&t.bot, about)))
                            .children((t.content.trim() != t.name).then(|| small(t.content)))
                            .children(does)
                            .child(view().pt(px(8.0)).children(runs))
                            .into_element()
                    }
                }
            })),
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: i64, reminder: &str, state: &str) -> Run {
        Run { id, reminder: reminder.into(), bot: "nova".into(), content: "news".into(), state: state.into(), said: Some("x".into()), ..Run::default() }
    }

    fn ask(id: &str, state: &str) -> Ask {
        Ask { id: id.into(), bot: "nova".into(), question: "go on?".into(), state: state.into(), ..Ask::default() }
    }

    #[test]
    fn what_is_new_is_told_once_and_nothing_new_is_not() {
        let was = Matters { asks: vec![ask("Q-0001", "open")], runs: vec![run(1, "R-0001", "open"), run(2, "R-0002", "open"), run(3, "R-0003", "done")], ..Matters::default() };
        let now = Matters {
            asks: vec![ask("Q-0001", "open"), ask("Q-0002", "open"), ask("Q-0003", "answered")],
            runs: vec![run(4, "R-0001", "open"), run(1, "R-0001", "done"), run(2, "R-0002", "nothing"), run(3, "R-0003", "done"), run(5, "R-0004", "failed")],
            ..Matters::default()
        };
        let (asks, runs) = news(&was, &now);
        assert_eq!((asks.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), runs.iter().map(|r| r.id).collect::<Vec<_>>()), (vec!["Q-0002"], vec![1, 5]));
        assert_eq!(news(&now, &now), (vec![], vec![]));
    }

    #[test]
    fn one_that_takes_nothing_is_told_of_once() {
        let of = |stuck: &[(&str, &str)]| Matters { stuck: stuck.iter().map(|(bot, since)| Stuck { bot: (*bot).into(), since: (*since).into() }).collect(), ..Matters::default() };
        let told = |was: &Matters, now: &Matters| newly_stuck(was, now).map(|s| s.bot.clone()).collect::<Vec<_>>();
        let (nova, both) = (of(&[("nova", "08:20")]), of(&[("nova", "08:20"), ("ops", "09:00")]));
        assert_eq!((told(&of(&[]), &nova), told(&nova, &nova), told(&nova, &both)), (vec!["nova".into()], vec![], vec!["ops".into()]));
        // Took it, and takes nothing once more.
        assert_eq!(told(&nova, &of(&[("nova", "11:00")])), ["nova"]);
    }

    #[test]
    fn only_what_is_all_there_is_decided_over_the_field() {
        let ask = |question: &str, options: &[&str]| Ask { question: question.into(), options: options.iter().map(|o| (*o).to_owned()).collect(), ..Ask::default() };
        assert!(quick(&ask("新版更好，要不要合并？", &["合并", "先不"])) && quick(&ask("Go on?", &["Yes"])));
        assert!(!quick(&ask("Go on?", &[])) && !quick(&ask("Which?", &["a", "b", "c"])));
        assert!(!quick(&ask("Go on?", &["Yes, but only the first half of it", "No"])) && !quick(&ask(&"长".repeat(31), &["好", "不"])) && !quick(&ask("One\ntwo", &["Yes"])));
        assert!(!quick(&Ask { file: Some("/tmp/a.md".into()), ..ask("Go on?", &["Yes"]) }));
        assert!(!quick(&Ask { why: Some("w".repeat(81)), ..ask("Go on?", &["Yes"]) }));
    }

    #[test]
    fn a_reminder_goes_by_its_first_words() {
        for (content, name) in [
            ("read the news", "read the news"),
            ("Daily news: pick three, tell me", "Daily news"),
            ("start at 22:45, and report", "start at 22:45"),
            ("check gpu-box (it was down)", "check gpu-box"),
            ("整理记忆（每周一次）：按手册", "整理记忆"),
            ("提醒我：给证书续期，月底前", "提醒我：给证书续期"),
        ] {
            assert_eq!(named(content), name);
        }
        // Two of the same name: each by its whole line.
        let of = |id: i64, content: &str| Run { reminder: format!("R-{id}"), content: content.into(), ..run(id, "", "done") };
        let m = Matters { runs: vec![of(1, "Every morning: water\nhow"), of(2, "Every morning: pills"), of(3, "Backups: check")], ..Matters::default() };
        assert_eq!(tasks(&m).into_iter().map(|t| t.name).collect::<Vec<_>>(), ["Every morning: water", "Every morning: pills", "Backups"]);
    }

    #[test]
    fn a_result_stays_a_day_though_nothing_is_new_since() {
        let of = |states: &[&str]| {
            let runs = states.iter().enumerate().map(|(n, s)| Run { due_at: format!("2026-01-05T{:02}:00:00Z", 18 - 6 * n), ..run(n as i64, "R-0001", s) }).collect();
            tasks(&Matters { runs, ..Matters::default() }).remove(0)
        };
        let now = ms_of("2026-01-05T18:10:00Z").unwrap();
        let shown = |states: &[&str], now: u64| of(states).telling(now).map(|r| r.id);
        assert_eq!(shown(&["nothing", "nothing", "done"], now), Some(2));
        assert_eq!(shown(&["open", "done", "done"], now), Some(1));
        assert_eq!(shown(&["nothing", "done"], ms_of("2026-01-06T12:00:00Z").unwrap()), None);
        // The last goes before it, however old; what failed and then didn't
        // is over.
        assert_eq!(shown(&["failed", "done"], now), Some(0));
        assert_eq!(shown(&["quiet", "done"], u64::MAX), Some(0));
        assert_eq!(shown(&["nothing", "failed", "done"], now), None);
        assert_eq!(shown(&["nothing", "nothing"], now), None);
    }

    #[test]
    fn each_reminder_is_one_row_with_every_time_it_went_off() {
        let r = |id: &str| serde_json::from_value::<Reminder>(serde_json::json!({"id": id, "content": "c", "bot": "ops", "every": "1d"})).unwrap();
        let m = Matters { asks: vec![], runs: vec![run(3, "R-0002", "open"), run(2, "R-0001", "done"), run(1, "R-0002", "done")], reminders: vec![r("R-0009"), r("R-0002")], ..Matters::default() };
        let all = tasks(&m);
        assert_eq!(all.iter().map(|t| (t.id.as_str(), t.runs.len(), t.next.is_some())).collect::<Vec<_>>(), [("R-0002", 2, true), ("R-0001", 1, false), ("R-0009", 0, true)]);
    }
}
