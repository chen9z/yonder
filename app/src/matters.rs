//! What bots have for the person, over the field of every conversation
//! ([`inbox`], `docs/adr/0085`): first what waits for their word (what
//! bots ask, bots stopped at a choice or an error, or taking nothing),
//! then what is new, each till it was seen, here or on another device. And
//! what goes off by itself, with what came of it each time, in Settings
//! ([`scheduled`]). Yonder on the computer tells it as it changes
//! ([`crate::follow`]), the app looked at or not; it is kept on the phone,
//! and what is new in it told ([`crate::away`]). An answer goes back with
//! `yonder ask answer`: Yonder keeps the first, so one sent twice is one.

use crate::bots::Row;
use crate::chat::time_of;
use crate::i18n::t;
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
use std::rc::Rc;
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

/// What the person has not seen yet: what a bot said last in a turn of
/// theirs, or what came of a reminder or a wait.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct News {
    id: i64,
    bot: String,
    said: String,
    #[serde(default)]
    failed: bool,
    /// Its row in the bot's conversation.
    line: Option<String>,
    /// The reminder or the wait it came of, and what that is.
    of: Option<String>,
    title: Option<String>,
    file: Option<String>,
    at: String,
}

impl News {
    /// Not something said: its bot is stopped at an error.
    fn at_an_error(&self) -> bool {
        self.failed && self.of.is_none()
    }

    /// Whose, and what it came of.
    fn from(&self) -> String {
        self.title.as_ref().map_or_else(|| self.bot.clone(), |t| format!("{} · {}", self.bot, named(t)))
    }

    /// What it says; not known, that it is done.
    fn words(&self) -> String {
        if self.said.is_empty() && !self.failed { t!("Finished; what it said can't be read").to_owned() } else { self.said.clone() }
    }

    /// What it says, on one line.
    fn line(&self) -> String {
        let said = crate::lasts::plain(&self.words());
        if self.failed { t!("Failed: {}", said) } else { said }
    }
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
    /// Newest first; None from a Yonder before it.
    #[serde(default)]
    news: Option<Vec<News>>,
    /// What bots say last is told as news now: Yonder's daemon runs.
    #[serde(default)]
    hears: bool,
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

/// The asks and reminders something is being done about now.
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

/// What is new the person saw here, by computer: gone here at once, and
/// once it is told there, there.
#[derive(Clone, Default, PartialEq)]
struct Seen(BTreeSet<(String, i64)>);

/// The person saw `ids` of what is new.
pub fn saw(live: &Live, ids: Vec<i64>) {
    let (seen, computer) = (global::<Seen>(), live.computer.id());
    let new: Vec<_> = ids.into_iter().map(|id| (computer.clone(), id)).filter(|k| seen.with_untracked(|s| !s.0.contains(k))).collect();
    if new.is_empty() {
        return;
    }
    seen.update(|s| s.0.extend(new));
    tell_seen(live);
}

/// Tells the computer what was seen of what it still has as new: told
/// again with its next word, if this is lost.
fn tell_seen(live: &Live) {
    let (seen, computer) = (global::<Seen>(), live.computer.id());
    let has: BTreeSet<i64> = all().with_untracked(|a| a.read.get(&computer).and_then(|m| m.news.as_ref()).into_iter().flatten().map(|n| n.id).collect());
    let old = |(whose, id): &(String, i64)| *whose == computer && !has.contains(id);
    if seen.with_untracked(|s| s.0.iter().any(old)) {
        seen.update(|s| s.0.retain(|k| !old(k)));
    }
    let ids: Vec<String> = seen.with_untracked(|s| s.0.iter().filter(|k| k.0 == computer).map(|k| k.1.to_string()).collect());
    if !ids.is_empty() {
        let l = live.clone();
        live.outlive(async move {
            if let Err(why) | Ok(Err(why)) = yonder(&l, &format!("seen {}", ids.join(" "))).await {
                log::info!("not told as seen yet: {why}");
            }
        });
    }
}

/// Whether the computer's Yonder tells what its bots say last as news: it
/// isn't told from their terminals then.
pub fn tells_news(live: &Live) -> bool {
    all().with_untracked(|a| a.read.get(&live.computer.id()).is_some_and(|m| m.hears))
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
    let news = was.as_ref().map(|was| told(was, &now)).unwrap_or_default();
    // Seen, here or elsewhere: nothing to tell any more.
    for gone in was.iter().flat_map(|w| w.news.iter().flatten()).filter(|w| !now.news.iter().flatten().any(|n| n.id == w.id)) {
        crate::away::no_matter(live, &which(gone));
    }
    all.update(|a| {
        a.raw.insert(computer.clone(), text);
        a.read.insert(computer, now);
    });
    if let Err(full) = Storage::set_item(KEPT, all.with_untracked(|a| serde_json::to_string(&a.raw).unwrap_or_default())) {
        log::warn!("{KEPT} not kept: {full:?}");
    }
    let alone = news.len() == 1;
    for (which, title, body) in news {
        // In front, what is new shows over the field.
        let over = alone && !which.starts_with(NEWS);
        crate::away::matter(live, &which, title, body, over);
    }
    tell_seen(live);
    true
}

/// What `now` has that `was` had not: asks, and what is new.
fn fresh<'a>(was: &Matters, now: &'a Matters) -> (Vec<&'a Ask>, Vec<&'a News>) {
    let asks = now.asks.iter().filter(|a| a.state == "open" && !was.asks.iter().any(|w| w.id == a.id)).collect();
    let news = now.news.iter().flatten().filter(|n| !was.news.iter().flatten().any(|w| w.id == n.id)).collect();
    (asks, news)
}

/// What a notification of it goes by: what it came of, else its bot, for
/// where a press leads once it isn't news any more.
fn which(n: &News) -> String {
    format!("{NEWS}{}:{}", n.id, n.of.as_ref().unwrap_or(&n.bot))
}

fn newly_stuck<'a>(was: &'a Matters, now: &'a Matters) -> impl Iterator<Item = &'a Stuck> {
    now.stuck.iter().filter(|s| !was.stuck.contains(s))
}

/// All `now` has to tell that `was` had not: its id, a title, what it says.
fn told(was: &Matters, now: &Matters) -> Vec<(String, String, String)> {
    let (asks, news) = fresh(was, now);
    let asks = asks.into_iter().map(|a| (a.id.clone(), t!("{} needs you", a.bot), a.question.clone()));
    let news = news.into_iter().map(|n| (which(n), if n.at_an_error() { t!("{} stopped at an error", n.bot) } else { n.from() }, n.line()));
    let stuck = newly_stuck(was, now).map(|s| (format!("{STUCK}{}", s.bot), t!("Messages for {} are held up", s.bot), s.says()));
    stuck.chain(asks).chain(news).collect()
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

/// Something that waits for the person's word.
#[derive(Clone, Debug, PartialEq)]
enum Waits {
    Ask(Ask),
    /// A bot stopped at a choice in its terminal.
    Choice(String),
    /// A bot stopped at an error.
    Error(News),
    Stuck(Stuck),
}

impl Waits {
    /// The bot whose conversation shows it.
    fn bot(&self) -> Option<&str> {
        match self {
            Waits::Ask(_) => None,
            Waits::Choice(bot) => Some(bot),
            Waits::Error(n) => Some(&n.bot),
            Waits::Stuck(s) => Some(&s.bot),
        }
    }

    fn says(&self) -> String {
        match self {
            Waits::Ask(a) => a.question.lines().next().unwrap_or_default().to_owned(),
            Waits::Choice(b) => t!("{} waits for you to choose", b),
            Waits::Error(n) => t!("{} stopped at an error", n.bot),
            Waits::Stuck(s) => t!("Messages for {} are held up", s.bot),
        }
    }
}

fn waits(live: &Live) -> Memo<Vec<Waits>> {
    let (all, computer) = (all(), live.computer.id());
    let rows = crate::bots::rows(live);
    computed(move || {
        let (asks, stuck, news) = all.with(|a| a.read.get(&computer).map(|m| (m.asks.clone(), m.stuck.clone(), m.news.clone().unwrap_or_default())).unwrap_or_default());
        let choices = blocked(&rows.get()).into_iter().map(Waits::Choice);
        let mut all: Vec<Waits> = choices.chain(news.into_iter().filter(News::at_an_error).map(Waits::Error)).collect();
        // One at a choice, or an error, says why itself.
        let stuck: Vec<Waits> = stuck.into_iter().filter(|s| !all.iter().any(|w| w.bot() == Some(&s.bot))).map(Waits::Stuck).collect();
        all.extend(stuck);
        all.extend(asks.into_iter().filter(|a| a.state == "open").map(Waits::Ask));
        all
    })
}

/// How much waits for the person's word.
pub fn waiting(live: &Live) -> Memo<usize> {
    let waits = waits(live);
    computed(move || waits.with(Vec::len))
}

/// What the person has not seen, newest first.
fn unseen(live: &Live) -> Memo<Vec<News>> {
    let (all, seen, computer) = (all(), global::<Seen>(), live.computer.id());
    computed(move || {
        let news = all.with(|a| a.read.get(&computer).and_then(|m| m.news.clone())).unwrap_or_default();
        seen.with(|s| news.into_iter().filter(|n| !n.at_an_error() && !s.0.contains(&(computer.clone(), n.id))).collect())
    })
}

/// What of it `bot`'s conversation shows: its id, its row there.
pub fn in_talk(live: &Live, bot: &str) -> Memo<Vec<(i64, String)>> {
    let (unseen, bot) = (unseen(live), bot.to_owned());
    computed(move || unseen.with(|n| n.iter().filter(|n| n.bot == bot).filter_map(|n| Some((n.id, n.line.clone()?))).collect()))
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

/// Whether computer `id`'s Yonder says it has no `bot` (followed): deleted
/// there. Not known, it may have.
pub fn deleted(id: &str, bot: &str) -> bool {
    all().with(|a| a.read.get(id).is_some_and(|m| !m.bots.is_empty() && !m.bots.iter().any(|b| b.name == bot)))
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

/// Whom an answer being written to ask `id` is kept for, among
/// the drafts.
fn draft_key(live: &Live, id: &str) -> String {
    format!("{}\0ask:{id}", live.computer.id())
}

/// Has Yonder do `words` (`ask answer …`, `remind now …`) about `id`.
fn act(live: &Live, id: &str, words: String) {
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
/// What starts [`which`] of what is new, and of a bot taking nothing.
const NEWS: &str = "news-";
const STUCK: &str = "stuck-";

/// Shows `which` of what was told, over the page shown.
pub fn show(live: &Live, which: &str) {
    if let Some(bot) = which.strip_prefix(STUCK) {
        return see(live, bot, true);
    }
    let Some((id, of)) = which.strip_prefix(NEWS).and_then(|n| n.split_once(':')) else {
        return global::<Option<Open>>().set(Some(Open::Ask(which.to_owned())));
    };
    let computer = live.computer.id();
    // What came of a reminder is in no conversation.
    if all().with_untracked(|a| a.read.get(&computer).is_some_and(|m| m.runs.iter().any(|r| r.reminder == of))) {
        global::<Option<Open>>().set(Some(Open::Task(of.to_owned())));
        return saw(live, id.parse().into_iter().collect());
    }
    see(live, of, true);
}

/// Shows what Yonder keeps by number `id`, named in a conversation: its
/// sheet, over the conversation.
pub fn look_at(live: &Live, id: &str) {
    let computer = live.computer.id();
    let kept = all().with_untracked(|a| {
        a.read.get(&computer).is_some_and(|m| match id.as_bytes()[0] {
            b'Q' => m.asks.iter().any(|a| a.id == id),
            b'W' => m.waits.iter().any(|w| w.id == id),
            _ => m.reminders.iter().any(|r| r.id == id) || m.runs.iter().any(|r| r.reminder == id),
        })
    });
    let id = id.to_owned();
    if !kept {
        return live.say(Note::info(t!("No longer kept"), id));
    }
    dismiss_keyboard();
    let open = match id.as_bytes()[0] {
        b'Q' => Open::Ask(id),
        b'W' => Open::Wait(id),
        _ => Open::Task(id),
    };
    global::<Option<Open>>().set(Some(open));
}

/// Over the field of the conversation with the agent at `address`, and over
/// the list of them (None): what waits for the person's word, decided
/// there, and what is new, whoever's. Nothing while typing: the room above
/// the keyboard is small.
pub fn inbox(live: Live, address: Option<String>) -> impl IntoElement {
    let (waits, unseen, world) = (waits(&live), unseen(&live), live.view);
    let (whose, at) = (address.clone(), address);
    let here = computed(move || world.with(|v| v.terminal(whose.as_deref()?).and_then(crate::bots::bot_of).map(str::to_owned)));
    // It asks something itself: that is large, this a line.
    let asked = computed(move || world.with(|v| v.terminal(at.as_deref()?).and_then(crate::agents::status_of)) == Some("blocked"));
    // What the conversation under it shows, it says itself.
    let waits = computed(move || here.with(|here| waits.with(|w| w.iter().filter(|w| here.is_none() || w.bot() != here.as_deref()).cloned().collect::<Vec<_>>())));
    let fresh = computed(move || here.with(|here| unseen.with(|n| n.iter().filter(|n| n.line.is_none() || Some(&n.bot) != here.as_ref()).cloned().collect::<Vec<_>>())));
    let typing = computed(|| keyboard_height().0 > 0.0);
    let open = signal(false);
    let quickly = computed(move || waits.with(|w| match w.first() {
        Some(Waits::Ask(a)) if quick(a) && !asked.get() => Some(a.clone()),
        _ => None,
    }));
    let any = computed(move || !waits.with(Vec::is_empty) || !fresh.with(Vec::is_empty));
    let (wait, new) = (move || waits.with(Vec::len), move || fresh.with(Vec::len));
    let said = move || waits.with(|w| w.first().map(Waits::says)).or_else(|| fresh.with(|n| n.first().map(|n| format!("{}: {}", n.from(), n.line())))).unwrap_or_default();
    let counted = move || {
        let of = |what: &str, n: usize| match n { 0 => None, 1 => Some(what.to_owned()), n => Some(format!("{what} {n}")) };
        [of(t!("Needs your word"), wait()), of(t!("News"), new())].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    };
    let to = live.clone();
    let line = move || {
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
            .map(ui::lit)
            .role(AccessibilityRole::Button)
            .label(move || format!("{}: {}", counted(), said()))
            .test_id("inbox")
            .on_press(move || {
                // One that is decided in its bot's conversation, alone: there.
                let there = waits.with_untracked(|w| if w.len() == 1 && untracked(new) == 0 { w[0].bot().map(str::to_owned) } else { None });
                match there {
                    Some(bot) => see(&to, &bot, true),
                    None => open.set(true),
                }
            })
            .child(view().w(px(8.0)).h(px(8.0)).rounded(px(4.0)).bg(move || theme::now(if wait() > 0 { theme::WORKING } else { theme::ACCENT })))
            .child(text(said).flex_1().text_size(theme::CALLOUT).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).number_of_lines(1))
            .child(text(counted).text_size(theme::CAPTION).text_color(theme::DIM))
    };
    let answers = live.clone();
    let desk = crate::desk::on();
    view()
        .child(dynamic(move || match quickly.get() {
            _ if typing.get() || !any.get() => view().into_element(),
            _ if desk && open.get() => view().into_element(),
            Some(a) => quick_card(answers.clone(), a, move || wait() + new(), move || open.set(true)).into_element(),
            None => line().into_element(),
        }))
        .child(whole(live, waits, fresh, open))
}

/// All of it, each new thing in full: seen once it is closed, as far down
/// as it was read. From the bottom; on the desktop, over the field.
fn whole(live: Live, waits: Memo<Vec<Waits>>, fresh: Memo<Vec<News>>, open: Signal<bool>) -> impl IntoElement {
    let close = move || open.set(false);
    // Each one's end in the sheet, and how far down it was read.
    let ends = stored(BTreeMap::<i64, f32>::new());
    let (read, room) = (stored(0.0f32), stored(0.0f32));
    let was = stored(false);
    let sees = live.clone();
    let closed = Rc::new(move || if was.replace(false) {
        let down = read.get().max(room.get());
        saw(&sees, ends.with(|e| e.iter().filter(|(_, end)| **end <= down + 1.0).map(|(id, _)| *id).collect()));
    });
    // Another conversation turned to closes it too.
    cleanup({
        let closed = closed.clone();
        move || closed()
    });
    effect(move || {
        let now = open.get();
        if !now {
            closed();
        }
        was.replace(now);
        if now {
            ends.replace(BTreeMap::new());
            read.replace(0.0);
        }
    });
    // Nothing left in it.
    effect(move || if open.get() && waits.with(Vec::is_empty) && fresh.with(Vec::is_empty) { open.set(false) });
    let heading = |title: &'static str| text(title).px(px(if crate::desk::on() { 16.0 } else { 20.0 })).text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(theme::MUTED);
    let inside = move || {
        let (live, others) = (live.clone(), live.clone());
        scroll()
            .max_h(move || px(window().height.0 * if crate::desk::on() { 0.55 } else { 0.7 }))
            .on_layout(move |b: &Bounds<Points>| {
                room.replace(b.size.height.0);
            })
            .on_scroll(move |e: &ScrollEvent| {
                let down = e.offset.y.0 + e.size.height.0;
                read.replace(read.get().max(down));
            })
            .child(
                view()
                    .gap(px(if crate::desk::on() { 0.0 } else { 10.0 }))
                    .test_id("inbox-sheet")
                    // (On the desktop each says so itself.)
                    .child(when(move || !crate::desk::on() && !waits.with(Vec::is_empty), move || heading(t!("Needs your word"))))
                    .child(each(
                        move || waits.get(),
                        |w| match w {
                            Waits::Ask(a) => a.id.clone(),
                            Waits::Choice(b) => format!("choice {b}"),
                            Waits::Error(n) => format!("error {}", n.id),
                            Waits::Stuck(s) => format!("stuck {}", s.bot),
                        },
                        move |w, _| listed(match w.get_untracked() {
                            Waits::Ask(a) => ask_card(live.clone(), a, close).into_element(),
                            Waits::Choice(b) => to_see(&live, &b, t!("Needs your word"), t!("It waits in its terminal for you to choose").into(), close).into_element(),
                            Waits::Error(n) => to_see(&live, &n.bot, t!("Stopped at an error"), if n.said.is_empty() { at(&n.at) } else { n.said.clone() }, close).into_element(),
                            Waits::Stuck(s) => to_see(&live, &s.bot, t!("Messages held up"), s.says(), close).into_element(),
                        }),
                    ))
                    .child(when(move || !fresh.with(Vec::is_empty), move || heading(t!("News")).map(|t| if crate::desk::on() { t.pt(px(12.0)) } else { t })))
                    .child(each(move || fresh.get(), |n| n.id, move |n, _| {
                        let n = n.get_untracked();
                        let id = n.id;
                        listed(news_card(&others, n, close)).on_layout(move |b: &Bounds<Points>| {
                            let mut all = ends.get();
                            all.insert(id, b.origin.y.0 + b.size.height.0);
                            ends.replace(all);
                        })
                    })),
            )
    };
    if crate::desk::on() {
        return when(move || open.get(), move || {
            on_key_with("escape", KeyOptions { when: nsh_core::keymap::When::Always, ..Default::default() }, move |_| close());
            view()
                .mx(px(24.0))
                .mb(px(6.0))
                // (The last one's line, under the edge.)
                .rounded(px(16.0))
                .bg(theme::POPOVER)
                .border_1()
                .border_color(theme::BORDER)
                .shadow_md()
                .overflow_hidden()
                .child(inside())
                // In the first one's line.
                .child(view().absolute().top(px(7.0)).right(px(8.0)).w(px(26.0)).h(px(26.0)).rounded(px(7.0)).items_center().justify_center().map(ui::lit).role(AccessibilityRole::Button).label(t!("Close")).tooltip(ui::tip(t!("Close"), "esc")).test_id("inbox-close").on_press(close).child(ui::glyph("x", 14.0, theme::MUTED)))
        })
        .into_element();
    }
    ui::bottom_sheet().open(move || Some(open.get())).on_close(close).on_cancel(close).child(
        view().w_full().child(ui::sheet_panel().pb(move || px(safe_area().bottom.0 + 16.0)).child(ui::grabber().mb(px(12.0))).child(when(move || open.get(), inside))),
    )
    .into_element()
}

/// The reminder `n` came of, if it failed and can go off again.
fn again(live: &Live, n: &News) -> Option<String> {
    let of = n.of.clone().filter(|_| n.failed)?;
    all().with_untracked(|a| a.read.get(&live.computer.id()).is_some_and(|m| m.reminders.iter().any(|r| r.id == of))).then_some(of)
}

/// Something new: whose, what it came of, when; all it says, its file, and
/// the way to its conversation, which a press anywhere on it is too.
fn news_card(live: &Live, n: News, first: impl Fn() + Copy + 'static) -> View {
    let doc = crate::pieces::parsed(&if n.failed { t!("Failed: {}", n.said) } else { n.words() }).0;
    let again = again(live, &n).map(|of| {
        let (live, id) = (live.clone(), n.id);
        let test = format!("again:{of}");
        quiet_button(t!("Run it again"), move || {
            act(&live, &of, format!("remind now {}", quoted(&of)));
            saw(&live, vec![id]);
        })
        .test_id(&test)
    });
    piece(
        to_talk(live, &n.bot, first)
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(8.0))
            .gap(px(6.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(text(n.from()).flex_1().text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(if n.failed { theme::BLOCKED } else { theme::FOREGROUND }).number_of_lines(1))
                    .child(text(at(&n.at)).text_size(theme::CAPTION).text_color(theme::DIM)),
            )
            .child(nsh_base::text_view().document(move || Some(doc.clone())).text_size(theme::CALLOUT).line_height(px(21.0)).text_color(theme::FOREGROUND))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .min_h(px(36.0))
                    .child(view().flex_shrink(1.0).children(n.file.clone().map(|f| file_button(f, None, first))))
                    .child(view().flex_row().items_center().gap(px(12.0)).children(again).child(see_button(live, &n.bot, true, first))),
            ),
    )
    .test_id(&format!("news:{}", n.id))
}

/// An ask that is [`quick`], over the field: its answers to press, and the
/// way to its whole card (`more`).
fn quick_card(live: Live, a: Ask, count: impl Fn() -> usize + 'static, more: impl Fn() + 'static) -> impl IntoElement {
    /// Just come, it may be under a finger meant for what was there.
    const SETTLED: Duration = Duration::from_millis(250);
    let came = Instant::now();
    let (all, id, world) = (going(), a.id.clone(), live.view);
    let going = computed(move || all.with(|g| g.contains(&id)));
    let off = move || going.get() || !world.with(|v| v.connected());
    let several = a.options.len() > 1;
    let answers = a.options.iter().enumerate().map(|(n, o)| {
        let (live, id, said) = (live.clone(), a.id.clone(), o.clone());
        choice(o.clone(), n == 0 && several, false).map(|v| if crate::desk::on() { v } else { v.flex_1() }).justify_center().test_id(&format!("quick:{}:{}", a.id, n + 1)).disabled(off).on_press(move || if came.elapsed() >= SETTLED { answer(&live, &id, &said) })
    });
    view()
        .mx(px(if crate::desk::on() { 24.0 } else { 12.0 }))
        .mb(px(6.0))
        .px(px(14.0))
        .py(px(if crate::desk::on() { 10.0 } else { 14.0 }))
        .gap(px(if crate::desk::on() { 3.0 } else { 6.0 }))
        .rounded(px(14.0))
        .bg(theme::POPOVER)
        .border_1()
        .border_color(theme::BORDER)
        .test_id("inbox")
        .child(calls(t!("Needs your word"), {
            let bot = a.bot.clone();
            move || if count() > 1 { format!("{bot} · {}", t!("{} in all", count())) } else { bot.clone() }
        }))
        .child({
            let desk = crate::desk::on();
            let words = view()
                .gap(px(3.0))
                .child(text(a.question.clone()).text_size(if desk { theme::CALLOUT } else { theme::BODY }).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
                .children(a.why.clone().map(|w| text(w).text_size(theme::FOOTNOTE).text_color(theme::MUTED)));
            let presses = view()
                .flex_row()
                .gap(px(8.0))
                .opacity(move || if off() { 0.5_f32 } else { 1.0 })
                .children(answers)
                .child(choice("…".into(), false, false).w(px(if desk { 36.0 } else { 48.0 })).justify_center().label(t!("In your own words…")).test_id(&format!("quick-more:{}", a.id)).on_press(more));
            // On the desktop beside the question, where there is room.
            if desk { view().flex_row().flex_wrap().items_center().gap(px(10.0)).child(words.flex_grow(1.0)).child(presses) } else { view().gap(px(10.0)).child(words).child(presses) }
        })
}

/// An answer to press; the one its bot would pick stands out, and (with
/// room) says so.
fn choice(said: String, picked: bool, room: bool) -> View {
    let desk = crate::desk::on();
    let (ink, under) = match (picked, room) {
        (true, false) => (theme::SOLID_FOREGROUND, theme::SOLID),
        _ => (theme::FOREGROUND, theme::RAISED),
    };
    view()
        .flex_row()
        .items_center()
        .min_h(px(if desk { 30.0 } else { 44.0 }))
        .px(px(12.0))
        .py(px(if desk { 4.0 } else { 9.0 }))
        .rounded(px(if desk { 8.0 } else { 10.0 }))
        .bg(under)
        .map(|v| if desk && room { v.self_start().gap(px(8.0)) } else { v })
        .map(ui::dims)
        .role(AccessibilityRole::Button)
        .label(said.clone())
        .child(text(said).flex_shrink(1.0).map(|t| if room && !desk { t.flex_1() } else { t }).text_size(if desk { theme::CALLOUT } else { theme::ROW }).font_weight(FontWeight::MEDIUM).text_color(ink))
        .children((picked && room).then(|| text(t!("Suggested")).text_size(theme::CAPTION).text_color(theme::DIM)))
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

/// What goes off by itself, each with what came of it last and when it does
/// next, and what bots wait for.
pub fn scheduled(live: &Live) -> View {
    let (all, computer) = (all(), live.computer.id());
    let known = computed(move || all.with(|a| a.read.get(&computer).cloned().unwrap_or_default()));
    let open = global::<Option<Open>>();
    let set = computed(move || known.with(tasks));
    let of = move |goes: bool| computed(move || set.with(|all| all.iter().filter(|t| t.next.is_some() == goes).cloned().collect::<Vec<_>>()));
    let (on, stopped) = (of(true), of(false));
    let awaited = computed(move || known.with(|m| m.waits.clone()));
    let unfolded = signal(false);
    // Whose it is, said where there is more than one.
    let several = computed(move || set.with(|t| t.iter().map(|t| &t.bot).collect::<BTreeSet<_>>().len() > 1));
    view()
        .child(when(move || set.with(Vec::is_empty) && awaited.with(Vec::is_empty), || ui::empty("clock", || t!("Nothing is scheduled").into(), t!("Tell a bot what to do and when, and it is listed here."))))
        .child(when(move || on.with(|t| !t.is_empty()), move || card(each(move || on.get(), |t| t.id.clone(), move |t, n| task_row(t, n, several, open)))))
        .child(when(move || stopped.with(|t| !t.is_empty()), move || {
            let shown = move || unfolded.get();
            let press = view()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .px(px(16.0))
                .h(px(52.0))
                .map(ui::lit)
                .role(AccessibilityRole::Button)
                .label(move || format!("{} · {}", t!("Not going off any more"), stopped.with(Vec::len)))
                .test_id("stopped")
                .on_press(move || {
                    ui::smoothly();
                    unfolded.update(|u| *u = !*u);
                })
                .child(text(t!("Not going off any more")).flex_1().text_size(theme::ROW).font_weight(FontWeight::MEDIUM).text_color(theme::MUTED))
                .child(text(move || stopped.with(Vec::len).to_string()).text_size(theme::FOOTNOTE).text_color(theme::DIM))
                .child(ui::chevron(shown, 14.0));
            view().pt(px(10.0)).child(card(view().child(press).child(when(shown, move || each(move || stopped.get(), |t| t.id.clone(), move |t, n| task_row(t, n, several, open))))))
        }))
        .child(when(move || awaited.with(|w| !w.is_empty()), move || {
            view().child(ui::card_heading(t!("Watched for"))).child(card(each(move || awaited.get(), |w| w.id.clone(), move |w, n| wait_row(w, n, several, open))))
        }))
}

/// Whether anything does, or is waited for.
pub fn any_scheduled(live: &Live) -> Memo<bool> {
    let (all, computer) = (all(), live.computer.id());
    computed(move || all.with(|a| a.read.get(&computer).is_some_and(|m| !m.reminders.is_empty() || !m.waits.is_empty() || !m.runs.is_empty())))
}

/// What Settings lists to be changed (docs/adr/0072).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Scheduled,
    Workers,
    Bots,
}

/// A worker or a bot: its name, what it is (or what is `wrong` with it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Set {
    name: String,
    about: String,
    wrong: bool,
}

/// The computer's workers, or its bots (followed).
pub fn set(live: &Live, kind: Kind) -> Memo<Vec<Set>> {
    let (all, computer) = (all(), live.computer.id());
    let about = |d: &Defined| [&d.description, &d.harness, d.model.as_deref().and_then(|m| m.rsplit('/').next()).unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    let defined = move |d: &Defined| Set { name: d.name.clone(), about: d.wrong.clone().unwrap_or_else(|| about(d)), wrong: d.wrong.is_some() };
    computed(move || {
        let of = |m: &Matters| if kind == Kind::Workers { m.workers.iter().flatten().map(defined).collect() } else { m.bots.iter().map(defined).collect::<Vec<_>>() };
        all.with(|a| a.read.get(&computer).map(of).unwrap_or_default())
    })
}

/// [`set`], a row each: pressed, to be changed.
pub fn set_card(those: Memo<Vec<Set>>) -> impl IntoElement {
    card(each(move || those.get(), |s| s.name.clone(), set_row))
}

/// Whether bot `name` goes on with its conversation once started again.
pub fn goes_on(live: &Live, name: &str) -> bool {
    all().with_untracked(|a| a.read.get(&live.computer.id()).is_some_and(|m| m.bots.iter().any(|b| b.name == name && b.goes_on)))
}

fn set_row(s: ReadSignal<Set>, n: ReadSignal<usize>) -> impl IntoElement {
    let id = s.with_untracked(|s| s.name.clone());
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(10.0))
        .min_h(px(60.0))
        .map(ui::lit)
        .role(AccessibilityRole::Button)
        .test_id(&format!("defined:{id}"))
        .on_press(move || nav::push(s.with_untracked(|s| Route::Change { id: s.name.clone(), title: s.name.clone() })))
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

/// One thing told: a card on the sheet; on the desktop what it is on is
/// one already.
fn piece(what: impl IntoElement) -> View {
    if crate::desk::on() { view().child(what) } else { card(what) }
}

/// One of a list of them: on the desktop a line parts it from the next.
fn listed(piece: impl IntoElement) -> View {
    let row = view().child(piece);
    if crate::desk::on() { row.border_b(px(1.0)).border_color(theme::BORDER) } else { row }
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
        .map(ui::dims)
        .on_press(move || {
            first();
            see(&live, &whose, newest);
        })
        .child(text(t!("Open chat")).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::MUTED))
        .child(ui::glyph("chevron-right", 12.0, theme::DIM))
}

/// A card's ground: pressed, `bot`'s conversation.
fn to_talk(live: &Live, bot: &str, first: impl Fn() + 'static) -> View {
    let (live, whose) = (live.clone(), bot.to_owned());
    view().map(ui::lit).on_press(move || {
        first();
        see(&live, &whose, true);
    })
}

/// Words alone to press, beside [`see_button`].
fn quiet_button(label: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .h(px(32.0))
        .justify_center()
        .hit_slop(ui::reach(32.0))
        .role(AccessibilityRole::Button)
        .label(label)
        .map(ui::dims)
        .on_press(press)
        .child(text(label).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::ACCENT))
}

/// What its conversation shows more of: a press on its card goes there.
fn to_see(live: &Live, bot: &str, what: &'static str, said: String, first: impl Fn() + Copy + 'static) -> View {
    let who = bot.to_owned();
    let words = to_talk(live, bot, first).px(px(16.0)).pt(px(12.0)).pb(px(4.0)).gap(px(4.0));
    piece(words.child(calls(what, move || who.clone())).child(text(said).text_size(theme::ROW).text_color(theme::FOREGROUND).number_of_lines(6)).child(view().flex_row().justify_end().child(see_button(live, bot, true, first)))).test_id(&format!("to-see:{bot}"))
}

/// An ask, open: what it is, its answers to press, the person's own
/// words, or none of it (`first`: what is done before it leads elsewhere).
fn ask_card(live: Live, a: Ask, first: impl Fn() + Copy + 'static) -> View {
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
    piece(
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
                    .child(view().gap(px(8.0)).map(|v| if crate::desk::on() { v.flex_row().flex_wrap() } else { v }).children(options))
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .map(|v| if crate::desk::on() { v.gap(px(18.0)) } else { v.justify_between() })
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
        .map(ui::dims)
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
        .map(ui::lit)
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

/// A reminder: what came of it last, when, and when it goes off next.
fn task_row(t: ReadSignal<Task>, n: ReadSignal<usize>, several: Memo<bool>, open: Signal<Option<Open>>) -> impl IntoElement {
    let id = t.with_untracked(|t| t.id.clone());
    row(
        format!("task:{id}"),
        move || t.with(|t| t.state().to_owned()),
        move || t.with(|t| t.name.clone()),
        move || t.with(|t| whose(several, &t.bot, t.runs.first().map_or_else(|| how("").to_owned(), |r| format!("{} · {}", at(&r.due_at), if tells(&r.state) { crate::lasts::plain(&said(r)) } else { how(&r.state).to_owned() })))),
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
        .bg(theme::RAISED)
        .hit_slop(ui::reach(32.0))
        .role(AccessibilityRole::Button)
        .label(format!("{}: {name}", t!("Open the file")))
        .map(ui::dims)
        .on_press(move || {
            first();
            nav::push(crate::files::route(Place { on: None, folder: "/".into() }, file.clone(), None));
        })
        .child(ui::glyph("file", 14.0, theme::MUTED))
        .child(text(shown).flex_shrink(1.0).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).number_of_lines(1))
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
    ui::over(move || open.with(Option::is_some), close, move || {
        let (own, of) = (own.clone(), of.clone());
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
                        // Half of a phone's sheet each; as wide as their words on the
                        // desktop.
                        let wide = |v: View| if crate::desk::on() { v.h(px(30.0)).px(px(12.0)).rounded(px(8.0)) } else { v.flex_1() };
                        let does = can.then(|| {
                            let (live, id, change, name) = (own.clone(), t.id.clone(), t.id.clone(), t.name.clone());
                            view()
                                .flex_row()
                                .gap(px(10.0))
                                .pt(px(4.0))
                                .child(ui::ghost_button(t!("Change it"), move || {
                                    close();
                                    nav::push(Route::Change { id: change.clone(), title: name.clone() });
                                }).map(wide).test_id("task-change"))
                                .child(ui::ghost_button(t!("Run it now"), move || {
                                    close();
                                    act(&live, &id, format!("remind now {}", quoted(&id)));
                                }).map(wide).test_id("task-now"))
                        });
                        all.child(view().gap(px(4.0)).child(title(t.name.clone())).child(of(&t.bot, about)))
                            .children(does)
                            .children((!runs.is_empty()).then(|| view().pt(px(8.0)).children(runs)))
                            // What came of it is why it is opened: what its
                            // bot is told to do, after that.
                            .children((t.content.trim() != t.name).then(|| view().gap(px(4.0)).pt(px(8.0)).child(text(t!("What it is told to do")).text_size(theme::CAPTION).font_weight(FontWeight::MEDIUM).text_color(theme::DIM)).child(small(t.content))))
                            .into_element()
                    }
                }
            }))
            .into_element()
    })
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

    fn new(id: i64, of: Option<&str>) -> News {
        News { id, bot: "nova".into(), said: "**up**\nsince noon".into(), of: of.map(Into::into), title: of.map(|_| "Daily news: pick three".into()), ..News::default() }
    }

    #[test]
    fn what_is_new_is_told_once() {
        let was = Matters { asks: vec![ask("Q-0001", "open")], news: Some(vec![new(1, None)]), ..Matters::default() };
        let now = Matters { asks: vec![ask("Q-0001", "open"), ask("Q-0002", "open"), ask("Q-0003", "answered")], news: Some(vec![new(3, Some("R-0001")), new(2, None), new(1, None)]), ..Matters::default() };
        let (asks, news) = fresh(&was, &now);
        assert_eq!((asks.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), news.iter().map(|n| n.id).collect::<Vec<_>>()), (vec!["Q-0002"], vec![3, 2]));
        assert_eq!(fresh(&now, &now), (vec![], vec![]));
        // Its notification says where it leads, gone or not.
        assert_eq!((which(news[0]), which(news[1])), ("news-3:R-0001".into(), "news-2:nova".into()));
        assert_eq!((news[0].from(), news[1].from(), news[1].said.as_str()), ("nova · Daily news".into(), "nova".into(), "**up**\nsince noon"));
        // A Yonder before it has none.
        assert_eq!(serde_json::from_str::<Matters>(r#"{"asks":[],"runs":[]}"#).unwrap().news, None);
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
    fn each_reminder_is_one_row_with_every_time_it_went_off() {
        let r = |id: &str| serde_json::from_value::<Reminder>(serde_json::json!({"id": id, "content": "c", "bot": "ops", "every": "1d"})).unwrap();
        let m = Matters { asks: vec![], runs: vec![run(3, "R-0002", "open"), run(2, "R-0001", "done"), run(1, "R-0002", "done")], reminders: vec![r("R-0009"), r("R-0002")], ..Matters::default() };
        let all = tasks(&m);
        assert_eq!(all.iter().map(|t| (t.id.as_str(), t.runs.len(), t.next.is_some())).collect::<Vec<_>>(), [("R-0002", 2, true), ("R-0001", 1, false), ("R-0009", 0, true)]);
    }
}
