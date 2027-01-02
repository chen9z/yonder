//! An agent as a conversation, drawn rather than shown as its
//! terminal: Pi's session read as it grows ([`transcript`]), the
//! person's words on the right, the agent's as they read, what it did
//! between them a quiet line ([`crate::steps`]), a turn's presses once,
//! under its last words, the time where much of it passed. What is
//! written goes in as `hc send` puts it (no terminal held for it), with
//! pictures put beside the agent; working, it can be stopped; what it
//! asks in its terminal shows in the conversation, answered from there.
//! Pi's own commands are offered as `/` is written; a message of yours
//! is edited by going back to before it ([`transcript::rewind`]).

use crate::files::Press;
use crate::i18n::t;
use crate::later::{Later, State, Why};
use crate::live::{off, Live};
use crate::panel::Panel;
use crate::prefs::Prefs;
use crate::spot::{self, Go, Newest, Spot};
use crate::{edited as changed, reminders, steps, theme, ui};
use herdc_engine::tools::{panel, There};
use herdc_engine::tools::transcript::did::{did, Did};
use herdc_engine::tools::transcript::edits;
use herdc_engine::tools::transcript::feed::Shown;
use herdc_engine::tools::transcript::post;
use herdc_engine::tools::transcript::{self, Call, Change, Harness, Line, NotSent, Question, Said};
use herdc_engine::tools::writing::{writing, Writing};
use herdc_engine::{Note, Viewer};
use herdc_term::Snapshot;
use crate::follow::Heard;
use nsh_base::{input, text_view, TextViewCodeAction, TextViewLinkPressEvent, TextViewRange};
use nsh_core::element::TextSelectionEvent;
use nsh_core::prelude::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A computer just reached says how Yonder runs there within this, or
/// Yonder isn't there.
const TELLS: Duration = Duration::from_secs(10);

/// Lines further apart than this (ms) have the time said between them.
const APART: u64 = 30 * 60 * 1000;

/// A message the core took and the session never showed (Pi changed its
/// words) stops waiting after this.
const SENT_KEPT: Duration = Duration::from_secs(120);

/// `yonder feed` on the computer, at most (an agy session's tail is
/// read and told there).
const FEED_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether an agent shows as a conversation (else its terminal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Talking(pub bool);

impl Default for Talking {
    fn default() -> Self {
        Talking(true)
    }
}

pub fn talking() -> Signal<Talking> {
    global::<Talking>()
}

/// The press, over a conversation, that turns it to its terminal and back.
pub fn turn_button() -> impl IntoElement {
    let talking = computed(|| talking().get().0);
    view()
        .px(px(12.0))
        .h(px(40.0))
        .justify_center()
        .role(AccessibilityRole::Button)
        .label(move || if talking.get() { t!("Show the terminal") } else { t!("Show the conversation") })
        .test_id("turn")
        .on_press(move || crate::chat::talking().update(|t| t.0 = !t.0))
        .child(text(move || if talking.get() { t!("Terminal") } else { t!("Conversation") }).text_size(theme::BODY).text_color(theme::ACCENT))
}

/// The agent at `address` as a conversation (`talks`), else its terminal.
/// The conversation, once made, stays under its terminal, laid out and not
/// shown: turned back to, it is there at once, where it was read. The field
/// is its own whenever its page is `on_top`: another's was, over it.
pub fn talk_or_terminal(live: Live, address: String, name: String, talks: Memo<bool>, on_top: Memo<bool>) -> impl IntoElement {
    {
        let address = address.clone();
        effect(move || {
            if on_top.get() && untracked(|| crate::terminal::draft_for(&address)) {
                // What was gone back to goes with what was written.
                global::<Option<Editing>>().set(None);
            }
        });
    }
    let was = stored(false);
    let made = computed(move || {
        if talks.get() {
            was.replace(true);
        }
        was.get()
    });
    let terminal = {
        let (engine, address, name) = (live.engine.clone(), address.clone(), name.clone());
        move || crate::terminal::talk(engine.clone(), address.clone(), name.clone())
    };
    view()
        .flex_1()
        .child(when(move || made.get(), move || {
            view()
                .flex_1()
                .style_when(move || !talks.get(), |s| s.absolute().top(px(0.0)).bottom(px(0.0)).left(px(0.0)).right(px(0.0)).invisible())
                .child(chat(live.clone(), address.clone(), name.clone(), talks, on_top))
        }))
        .child(when(move || !talks.get() && (!crate::desk::on() || on_top.get()), terminal))
}

/// Whether a terminal's agent can be shown as a conversation, from the
/// core's record of it: Pi, Claude Code, codex or agy, whose sessions are
/// files (a bot runs in none of the spaces' panes: no agent of the view's).
pub fn readable_record(t: &serde_json::Value) -> bool {
    harness_of(t).is_some()
}

/// Whose session a terminal's agent writes, from the core's record: its
/// report's app, else its program.
pub fn harness_of(t: &serde_json::Value) -> Option<Harness> {
    let named = |p: &str| t.pointer(p).and_then(serde_json::Value::as_str).and_then(Harness::of);
    named("/report/app").or_else(|| named("/program/key"))
}

/// Where the session stands.
#[derive(Clone, Debug, PartialEq)]
enum Found {
    Looking,
    Read,
    /// No session file to read (another program, an old core): why.
    Not(String),
    /// None found yet: most harnesses write theirs once sent a message
    /// (codex, agy), and it's looked for again as it works.
    Unwritten,
}

/// A message sent and not yet in the session: going, until the core
/// took it (`went`); first going `back` to before the one it replaces.
/// A `command` of Pi's shows apart, and not for long.
#[derive(Clone, Debug, PartialEq)]
struct Sent {
    n: u64,
    text: String,
    went: bool,
    at: Instant,
    back: bool,
    command: bool,
    /// Your messages shown when it went: the same words among them are
    /// older ones ("go on"), not this.
    known: Rc<HashSet<String>>,
}

/// Why it wasn't sent.
enum Failed {
    /// It didn't go back; nothing changed.
    Unchanged(String),
    /// It went back, then the words didn't go.
    Moved,
    /// Surely not in: the line was down, or it asks something.
    NoLine,
    Blocked,
    Refused(String),
    /// It may be in.
    Unsure,
}

/// A command sent shows this long after it went.
const COMMAND_SHOWN: Duration = Duration::from_secs(3);

/// A message of yours being edited: its line, its words, and what was
/// written before (back in the field if let go).
#[derive(Clone, Debug, PartialEq)]
struct Editing {
    id: String,
    text: String,
    before: String,
}

/// Pi's own commands (1.5), as written after `/`.
const PI: &[&str] = &[
    "settings", "model", "tree", "thinking", "scoped-models", "export", "import", "share", "bug", "copy", "name", "session", "changelog", "hotkeys", "fork", "clone", "trust", "login", "logout", "new", "compact", "resume", "reload", "quit",
];

/// Those offered as `/` is written: what is of use from a phone.
const OFFERED: &[&str] = &["compact", "new", "name", "model", "thinking", "tree", "fork", "clone", "resume", "session", "export", "settings", "reload"];

/// What a command offered does, in a few words.
fn about(name: &str) -> &'static str {
    match name {
        "compact" => t!("Sum up the context so far"),
        "new" => t!("Start a new session"),
        "name" => t!("Name this session"),
        "model" => t!("Change the model"),
        "thinking" => t!("How hard it thinks"),
        "tree" => t!("Go back to an earlier point"),
        "fork" => t!("A new session from an earlier message"),
        "clone" => t!("Copy this session"),
        "resume" => t!("Open another session"),
        "session" => t!("This session's details"),
        "export" => t!("Save the session as a file"),
        "settings" => t!("Pi's settings"),
        "clear" => t!("Start a new session"),
        "status" => t!("This session, and what is left of its limits"),
        "usage" => t!("What is left of its limits"),
        "context" => t!("What fills its context"),
        "tasks" => t!("What runs beside it"),
        "review" => t!("Have the changes looked over"),
        "skills" => t!("Its skills"),
        _ => t!("Load extensions and skills again"),
    }
}

/// codex's and agy's own commands (0.177, 1.6) that show on their screens
/// only: their sessions have nothing of them. Those the model is given
/// (`/goal`, `/plan`), or that end the session, are none of these.
const CODEX: &[&str] = &[
    "model", "status", "usage", "resume", "review", "diff", "permissions", "skills", "mcp", "ps", "fast", "hooks", "plugins", "config", "memories", "approve", "agents", "theme", "fork", "rename", "pwd", "cd", "warnings", "export",
];
const AGY: &[&str] = &[
    "model", "effort", "usage", "context", "tasks", "resume", "rewind", "diff", "permissions", "skills", "mcp", "credits", "help", "config", "agents", "artifact", "changelog", "rename", "fork", "open", "theme", "hooks",
];

/// Commands of theirs seen in the conversation, or as it begins anew.
const TOLD: &[&str] = &["compact", "new", "clear"];

fn offered_by(harness: Harness) -> &'static [&'static str] {
    match harness {
        Harness::Pi => OFFERED,
        Harness::Codex => &["compact", "new", "model", "status", "usage", "review", "resume", "skills"],
        Harness::Agy => &["compact", "clear", "model", "usage", "context", "tasks", "resume", "skills"],
        _ => &[],
    }
}

/// A command of the harness's own, written: its name and what follows it.
fn command(harness: Harness, text: &str) -> Option<(&str, &str)> {
    let said = text.trim().strip_prefix('/')?;
    if said.contains('\n') {
        return None;
    }
    let (name, rest) = said.split_once(' ').unwrap_or((said, ""));
    let own = match harness {
        Harness::Pi => PI.contains(&name),
        Harness::Codex => (CODEX.contains(&name) && (name != "review" || rest.trim().is_empty())) || TOLD.contains(&name),
        Harness::Agy => AGY.contains(&name) || TOLD.contains(&name),
        _ => false,
    };
    own.then_some((name, rest.trim()))
}

/// Whether what a command does shows only on its screen: a list to
/// choose from, what it says back.
fn shown_there(harness: Harness, name: &str, rest: &str) -> bool {
    match name {
        _ if harness != Harness::Pi => !TOLD.contains(&name),
        "compact" | "new" | "name" | "clone" | "reload" => false,
        "model" | "thinking" => rest.is_empty(),
        _ => true,
    }
}

/// A row of the conversation: the time, or a thing said.
#[derive(Clone, Debug, PartialEq)]
enum Item {
    Time(String, u64),
    Said(Line),
    /// A run of tools, how long it took (ms, 0: not known), and whether it
    /// is the one going on.
    Steps { line: Line, ms: u64, live: bool },
    /// A step or words on the way, in a turn's opened fold; whether it is
    /// the only step of it.
    Way(Line, bool),
    /// A turn's work before its last words, folded: what was done, how
    /// many words on the way, how long (ms, 0: not known), and whether
    /// it is open.
    Worked { key: String, did: Vec<(Did, usize)>, words: usize, ms: u64, open: bool },
    /// Under a turn done: the files it changed, by which calls, and its
    /// last words (when, what); the rows of all it said.
    Foot { key: String, files: Vec<edits::Edit>, calls: Vec<String>, said: Option<(u64, String)>, replies: Vec<String> },
}

impl Item {
    fn key(&self) -> String {
        match self {
            Item::Time(id, _) => id.clone(),
            Item::Said(l) | Item::Way(l, _) | Item::Steps { line: l, .. } => l.id.clone(),
            Item::Worked { key, .. } | Item::Foot { key, .. } => key.clone(),
        }
    }
}

/// What starts a turn: the person's words, or what hc brought.
fn starts_turn(s: &Said) -> bool {
    matches!(s, Said::You { .. } | Said::Told { .. })
}

/// Steps folded: the row they are one of, what they did, the words among
/// them, how long they took.
type Fold = (String, Vec<(Did, usize)>, usize, u64);

/// What was asked and answered: not a step on the way, it stays in sight.
fn answered(said: &Said) -> Option<&Call> {
    match said {
        Said::Tools(calls) => calls.first().filter(|c| !c.asks.is_empty() && c.result.is_some()),
        _ => None,
    }
}

/// Each line's fold, if it is in one, and each fold by its first line
/// ([`items`]).
fn folds(lines: &[Line], going: bool) -> (Vec<Option<String>>, std::collections::HashMap<usize, Fold>) {
    let mut folded = vec![None::<String>; lines.len()];
    let mut folds = std::collections::HashMap::new();
    let mut b = 0;
    while b < lines.len() {
        let begin = if starts_turn(&lines[b].said) { b + 1 } else { b };
        let end = lines[begin..].iter().position(|l| starts_turn(&l.said)).map_or(lines.len(), |p| begin + p);
        if !(going && end == lines.len()) {
            let words = (begin..end).rev().find(|&i| matches!(lines[i].said, Said::Reply(_))).unwrap_or(end);
            let on_the_way: Vec<usize> = (begin..words).filter(|&i| matches!(lines[i].said, Said::Reply(_) | Said::Tools(_)) && answered(&lines[i].said).is_none()).collect();
            if let Some(&first) = on_the_way.first() {
                let did = did(on_the_way.iter().filter_map(|&i| match &lines[i].said { Said::Tools(calls) => Some(calls), _ => None }).flatten());
                let words = on_the_way.len() - on_the_way.iter().filter(|&&i| matches!(lines[i].said, Said::Tools(_))).count();
                let from = if begin > b { lines[b].at } else { lines[first].at };
                let to = lines[begin..end].iter().map(|l| l.at).max().unwrap_or(0);
                let ms = if from > 0 && to > from { to - from } else { 0 };
                let key = format!("worked:{}", lines[first].id);
                for &i in &on_the_way {
                    folded[i] = Some(key.clone());
                }
                folds.insert(first, (key, did, words, ms));
            }
        }
        b = end.max(b + 1);
    }
    (folded, folds)
}

/// The line row `row` was made of: its own, or the first of its steps.
fn line_of(lines: &[Line], row: &str) -> Option<usize> {
    let id = row.strip_prefix("time:").unwrap_or(row);
    let id = id.strip_prefix("worked:").or_else(|| id.strip_prefix("foot:")).unwrap_or(id);
    lines.iter().position(|l| l.id == id || matches!(&l.said, Said::Tools(calls) if calls.iter().any(|c| c.id == id)))
}

/// The lines as rows: the time before the first, and before any said
/// long after the one before it.
///
/// A turn done shows its last words; what it said and did on the way
/// there is one row (`Item::Worked`), opened by a tap (`open`, by its
/// key). The turn going on (`going`: working, or asking) shows whole.
fn items(lines: &[Line], open: &HashSet<String>, going: bool) -> Vec<Item> {
    let (folded, mut folds) = folds(lines, going);
    // How many steps each opened fold has.
    let mut steps = std::collections::HashMap::<&String, usize>::new();
    for (l, fold) in lines.iter().zip(&folded) {
        if let (Said::Tools(calls), Some(fold)) = (&l.said, fold) {
            *steps.entry(fold).or_default() += calls.len();
        }
    }
    let mut out = Vec::with_capacity(lines.len() + 4);
    let mut last = 0;
    let mut time = |out: &mut Vec<Item>, id: &str, at: u64| {
        if at > 0 && (last == 0 || at.saturating_sub(last) > APART) {
            out.push(Item::Time(format!("time:{id}"), at));
        }
        if at > 0 {
            last = at;
        }
    };
    // The calls of the turn that edited files, the rows of its words, and
    // the last of them.
    let mut edited: Vec<&Call> = Vec::new();
    let mut replies: Vec<String> = Vec::new();
    let mut said = None::<&Line>;
    for (i, l) in lines.iter().enumerate() {
        match &l.said {
            s if starts_turn(s) => {
                edited.clear();
                replies.clear();
                said = None;
            }
            Said::Reply(_) => {
                replies.push(l.id.clone());
                said = Some(l);
            }
            Said::Tools(calls) => edited.extend(calls.iter().filter(|c| !c.edits.is_empty())),
            _ => {}
        }
        let ends = lines.get(i + 1).map_or(!going, |n| starts_turn(&n.said));
        let files = if ends && !edited.is_empty() { edits::totals(edited.iter().copied()) } else { Vec::new() };
        let last_words = said.filter(|_| ends).and_then(|l| if let Said::Reply(words) = &l.said { Some((l.at, words.clone())) } else { None });
        let under = (!files.is_empty() || last_words.is_some()).then(|| Item::Foot { key: format!("foot:{}", l.id), files, calls: edited.iter().map(|c| c.id.clone()).collect(), said: last_words, replies: replies.clone() });
        if let Some((key, did, words, ms)) = folds.remove(&i) {
            time(&mut out, &key, l.at);
            let open = open.contains(&key);
            out.push(Item::Worked { key, did, words, ms, open });
        }
        if folded[i].as_ref().is_none_or(|k| open.contains(k)) {
            time(&mut out, &l.id, l.at);
            out.push(match &l.said {
                _ if folded[i].is_some() => Item::Way(l.clone(), folded[i].as_ref().and_then(|f| steps.get(f)) == Some(&1)),
                Said::Tools(_) => {
                    // (Not till the person wrote again.)
                    let next = lines.get(i + 1).filter(|n| !starts_turn(&n.said)).map_or(0, |n| n.at);
                    Item::Steps { line: l.clone(), ms: if l.at > 0 { next.saturating_sub(l.at) } else { 0 }, live: going && i + 1 == lines.len() }
                }
                _ => Item::Said(l.clone()),
            });
        }
        out.extend(under);
    }
    out
}

/// How long a turn worked: seconds, minutes, or hours and minutes.
pub(crate) fn worked_for(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => t!("{} s", s.max(1)),
        60..3600 => t!("{} min", s / 60),
        _ => t!("{} h {} min", s / 3600, s / 60 % 60),
    }
}

/// How long it has worked this turn, as a clock: `1:05`, `1:02:05`.
pub(crate) fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s < 3600 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }
}

/// The machine the agent at `address` runs on (None: the core's own).
pub(crate) fn machine_of(live: &Live, address: &str) -> Option<String> {
    live.view.with_untracked(|v| match v.agents.iter().find(|a| a.address == address) {
        Some(a) => a.machine.clone(),
        None => address.split_once('/').map(|(machine, _)| machine.to_owned()),
    })
}

/// The conversation with the agent at `address` (its session file found
/// by its terminal's label, else by asking what runs in it: `yonder
/// feed`); `name` says whose it is. Not `faced` (its terminal shows
/// instead) or not `on_top`, it isn't read on.
fn chat(live: Live, address: String, name: String, faced: Memo<bool>, on_top: Memo<bool>) -> impl IntoElement {
    let world = live.view;
    // On the desktop the page before stays made, under this one: what is
    // typed into, and its keys, are only the one's in front.
    let front = computed(move || !crate::desk::on() || on_top.get());
    let lines = signal(Vec::<Line>::new());
    // Pi's status line, as last read; the folded turns opened.
    let shows = signal(None::<transcript::Footer>);
    // What its context holds, as its session says.
    let context = signal(None::<transcript::Context>);
    let behind = signal(false);
    let opened = signal(HashSet::<String>::new());
    // Its last line when its turn was last seen done: at work again, that
    // turn is still done until more is read.
    let done = stored(None::<String>);
    let cut = signal(false);
    let found = signal(Found::Looking);
    let sent = signal(Vec::<Sent>::new());
    // When this turn began: the last thing said to it (0, not known while
    // what was sent isn't in its file yet).
    let began = computed(move || if sent.with(|s| s.iter().any(|m| m.went)) { 0 } else { lines.with(|l| l.iter().rev().find(|l| starts_turn(&l.said)).map_or(0, |l| l.at)) });
    // Earlier lines asked for, and being read.
    let earlier = signal(0u32);
    let loading = signal(false);
    let status = {
        let address = address.clone();
        computed(move || world.with(|v| crate::agents::status_at(v, &address)))
    };
    // Whose session it is: only Pi's goes back to before a message.
    let harness = {
        let address = address.clone();
        computed(move || world.with(|v| v.terminal(&address).and_then(harness_of)).unwrap_or(Harness::Pi))
    };
    let pi = computed(move || harness.get() == Harness::Pi);
    // What a command opened on its screen, or something open there.
    let panel = signal(None::<Panel>);
    let list = element_ref();
    let scale = use_context::<Prefs>().expect("prefs").text;
    provide_context(crate::zoom::parts(scale));
    let picked = signal(None::<Part>);
    provide_context(Picked(picked));
    provide_context(steps::Pressed::new());
    provide_context(Pointed {
        at: signal(None),
        last: computed(move || lines.with(|l| l.iter().rev().find(|l| matches!(l.said, Said::Reply(_))).map(|l| l.id.clone()))),
    });
    let quoting = computed(move || picked.with(Option::is_some));
    // Where it is read ([`crate::spot`]): not at the end (`away`), more
    // under it may be unseen. Kept as the page goes, or the app.
    let spot = {
        let who = crate::terminal::draft_key(&address);
        let spot = Rc::new(RefCell::new(spot::left(&who).as_ref().map(Spot::back_to).unwrap_or_default()));
        opened.set(spot.borrow().open.iter().cloned().collect());
        let keep = {
            let spot = spot.clone();
            move || spot::keep(&who, spot.borrow().left())
        };
        let kept = keep.clone();
        effect(move || if lifecycle() != nsh_core::platform::Lifecycle::Active { untracked(&kept) });
        cleanup(keep);
        spot
    };
    let away = signal(false);
    let unseen = signal(false);
    // The last line seen before what is unseen, to count what came after.
    let seen_to = signal(None::<String>);
    effect(move || if !unseen.get() { seen_to.set(None) });
    let fresh = computed(move || {
        let to = seen_to.get();
        lines.with(|l| to.and_then(|to| l.iter().position(|l| l.id == to)).map_or(0, |at| l[at + 1..].iter().filter(|l| matches!(l.said, Said::You { .. } | Said::Told { from: Some(_), .. } | Said::Reply(_) | Said::Failed(_))).count()))
    });
    // The last line at the last growth: grown with it the same (a turn or
    // a card opened, earlier lines), nothing new is unseen.
    let grown = stored(None::<Line>);
    let settle = {
        let spot = spot.clone();
        move || {
            let (go, more, since, left) = {
                let mut p = spot.borrow_mut();
                (p.settle(), p.away(), p.more_since(), p.left_at())
            };
            match go {
                Some(Go::End) => list.scroll_to_end(false),
                Some(Go::To(y)) => list.scroll_to(point(px(0.0), px(y)), false),
                None => {}
            }
            if away.get_untracked() != more {
                away.set(more);
            }
            if unseen.get_untracked() && !more {
                unseen.set(false);
            } else if since && !unseen.get_untracked() {
                seen_to.set(left);
                unseen.set(true);
            }
        }
    };
    provide_context(Stays({
        let spot = spot.clone();
        Rc::new(move || spot.borrow_mut().hold_pressed())
    }));
    provide_context(PieceLaid({
        let (spot, settle) = (spot.clone(), settle.clone());
        Rc::new(move |row: &str, n, b: &Bounds<Points>| {
            let goes = {
                let mut s = spot.borrow_mut();
                s.piece_at(row, n, b.origin.y.0, b.size.height.0);
                s.goes_by(row)
            };
            if goes {
                settle();
            }
        })
    }));
    // The message sent last, which its answer is read from: the row it
    // waits in, its words, and yours there before ([`Sent::known`]); in
    // the session, the row it is in there.
    let last_sent = stored(None::<(u64, String, Rc<HashSet<String>>)>);
    let find_sent = {
        let spot = spot.clone();
        move |lines: &[Line], waits: &[Sent]| {
            let Some((n, words, known)) = last_sent.get() else { return };
            let row = lines.iter().find(|l| matches!(&l.said, Said::You { text, .. } if *text == words) && !known.contains(&l.id)).map(|l| l.id.clone());
            if row.is_some() || !waits.iter().any(|m| m.n == n) {
                last_sent.replace(None);
                spot.borrow_mut().sent_is(&sent_row(n), row);
            }
        }
    };
    // Read before (the page made again, its tab come back to): shown by
    // `follow` at once, read on from there. Taken here, not in `follow`:
    // a task ended before it ran still gives it back.
    let who = (live.computer.id(), live.view, address.clone());
    let file = on_phone::file(&live.computer.id(), &address);
    let whole = Asked::default();
    provide_context(whole.clone());
    let held = match HELD.with(|h| { let mut h = h.borrow_mut(); h.iter().position(|k| k.who == who).map(|at| h.remove(at)) }) {
        Some(Kept { shown, harness, footer, on_disk, going, .. }) => Held { who, shown, harness, footer, ready: true, file, on_disk, going, whole },
        None => Held { who, shown: Shown::default(), harness: Harness::default(), footer: None, ready: false, file, on_disk: None, going: false, whole },
    };
    // A bot's: what shows is seen, for the home page ([`crate::lasts`]).
    let bot = world.with_untracked(|v| v.terminal(&address).and_then(|t| t["labels"][crate::bots::LABEL].as_str().filter(|b| !b.is_empty()).map(str::to_owned)));
    // And what is new of it, once on screen, on every device.
    let news = bot.as_deref().map(|b| crate::matters::in_talk(&live, b));
    let looks: Rc<dyn Fn()> = {
        let (live, spot) = (live.clone(), spot.clone());
        Rc::new(move || {
            let Some(news) = news.filter(|n| n.with_untracked(|n| !n.is_empty())) else { return };
            if !untracked(|| on_top.get() && faced.get() && lifecycle() == nsh_core::platform::Lifecycle::Active) {
                return;
            }
            let shows = spot.borrow().shows();
            crate::matters::saw(&live, news.with_untracked(|n| n.iter().filter(|(_, line)| shows.contains(line)).map(|(id, _)| *id).collect()));
        })
    };
    {
        let looks = looks.clone();
        effect(move || {
            let _ = (news.map(|n| n.get()), on_top.get(), faced.get(), lifecycle());
            looks();
        });
    }
    if let Some(bot) = bot {
        let computer = live.computer.id();
        effect(move || lines.with(|l| untracked(|| crate::lasts::seen(&computer, &bot, l))));
    }
    let wake = Rc::new(tokio::sync::Notify::new());
    {
        let wake = wake.clone();
        effect(move || {
            let _ = (on_top.get(), faced.get());
            wake.notify_one();
        });
    }
    spawn(follow(live.clone(), address.clone(), on_top, wake, Reading { lines, done, cut, found, sent, earlier, loading, shows, context, behind, faced, panel }, spot.clone(), held));

    // Asked something in its terminal: the question's viewer, while shown.
    let answering = stored(None::<Rc<Viewer>>);
    // Kept with what is written (the page is made again as tabs change),
    // and let go with it, for another agent ([`talk_or_terminal`]).
    let editing = global::<Option<Editing>>();
    // Going back to before a message: nothing else goes to it meanwhile
    // (Pi's keys are pressed for it, its screen read).
    // Written while the computer is away: it goes later ([`crate::later`]).
    let whom = crate::terminal::draft_key(&address);
    let waits = {
        let whom = whom.clone();
        computed(move || crate::later::to(&whom))
    };
    {
        let whom = whom.clone();
        effect(move || {
            if waits.with(|w| !w.is_empty()) {
                lines.with(|l| untracked(|| crate::later::shown(&whom, l)));
            }
        });
    }
    let going_back = move || sent.with_untracked(|s| s.iter().any(|m| m.back && !m.went));
    let wait = {
        let live = live.clone();
        move |text: &str| {
            crate::terminal::unsent(text);
            live.say(Note::info(t!("A moment"), t!("It is still going back to before your message.")));
        }
    };
    // The conversation's: what a button starts outlives the button (Send
    // becomes Stop as the field empties while it works).
    let owner = Owner::current();
    // A file it names: in its folder, or one it used.
    let link = crate::files::press_named(live.clone(), machine_of(&live, &address), {
        let whose = address.clone();
        move |path| {
            let folder = world.with_untracked(|v| v.terminal(&whose).and_then(|t| t["folder"].as_str().map(str::to_owned)));
            (folder.unwrap_or_else(|| "/".into()), lines.with_untracked(|l| transcript::named::used(l, path)))
        }
    });
    provide_context(Links(link.clone()));
    let row_sent = {
        let spot = spot.clone();
        move |text: &str, back: bool, command: bool, went: bool, read_from: bool| {
            let n = sent.with_untracked(|s| s.last().map_or(0, |m| m.n + 1));
            ui::smoothly();
            let known: Rc<HashSet<String>> = Rc::new(lines.with_untracked(|l| l.iter().filter(|l| matches!(l.said, Said::You { .. })).map(|l| l.id.clone()).collect()));
            if read_from {
                last_sent.replace(Some((n, text.trim().to_owned(), Rc::clone(&known))));
                spot.borrow_mut().sent(sent_row(n));
            }
            sent.update(|s| s.push(Sent { n, text: text.to_owned(), went, at: Instant::now(), back, command, known }));
            n
        }
    };
    // One that waited, taken by the core: as if sent now, though what is
    // being read stays.
    {
        let (whom, row_sent, spot, taken) = (whom.clone(), row_sent.clone(), spot.clone(), global::<crate::later::Taken>());
        effect(move || {
            if let Some(m) = taken.with(|t| t.0.clone()).filter(|m| m.who == whom) {
                untracked(|| {
                    taken.set(crate::later::Taken(None));
                    let reading = spot.borrow().away();
                    if !lines.with_untracked(|l| l.iter().any(|l| l.at >= m.went && matches!(&l.said, Said::You { text, .. } if text == m.text.trim()))) {
                        row_sent(&m.text, false, false, true, !reading);
                    }
                });
            }
        });
    }
    let send: Rc<dyn Fn(String)> = {
        let (live, address, spot, name) = (live.clone(), address.clone(), spot.clone(), name.clone());
        let wait = wait.clone();
        Rc::new(move |text: String| {
            spot.borrow_mut().follow_end();
            if going_back() {
                wait(&text);
                return;
            }
            // Edited while it asks something: an answer first, not this.
            if status.get_untracked() == "blocked" && editing.with_untracked(Option::is_some) {
                crate::terminal::unsent(&text);
                live.say(Note::info(t!("It is asking something"), t!("Answer it first, then edit.")));
                return;
            }
            let line = live.there(None).is_ok();
            // An answer isn't kept for later: it may ask something else then.
            if status.get_untracked() == "blocked" && !line {
                crate::terminal::unsent(&text);
                live.say(Note::info(t!("Not connected"), t!("It asks something: answer it once connected.")));
                return;
            }
            // Waiting for an answer: what is written answers it there.
            if status.get_untracked() == "blocked" && let Some(viewer) = answering.get() {
                let asks = lines.with_untracked(|l| crate::asked::asks(l));
                owner.run(|| crate::terminal::answer(viewer, address.clone(), asks, text));
                return;
            }
            let busy = status.get_untracked() == "working";
            // Edited: Pi goes back to before the message, with how many
            // of yours came after it, then takes the words instead.
            let back = match editing.get_untracked() {
                None => None,
                Some(e) => {
                    let later = lines.with_untracked(|l| {
                        let at = l.iter().position(|l| l.id == e.id)?;
                        Some(l[at + 1..].iter().filter(|l| starts_turn(&l.said)).count())
                    });
                    let Some(later) = later else {
                        editing.set(None);
                        crate::terminal::unsent(&text);
                        live.say(Note::error(t!("Not changed"), t!("That message isn't in the conversation any more.")));
                        return;
                    };
                    if busy {
                        crate::terminal::unsent(&text);
                        live.say(Note::info(t!("Still working"), t!("Edit it once it's done, or stop it first.")));
                        return;
                    }
                    editing.set(None);
                    Some((e, later))
                }
            };
            let whose = harness.get_untracked();
            let command = (back.is_none()).then(|| command(whose, &text).map(|(name, rest)| shown_there(whose, name, rest))).flatten();
            if command.is_some() && busy {
                crate::terminal::unsent(&text);
                live.say(Note::info(t!("Still working"), t!("Commands go in once it's done.")));
                return;
            }
            // The computer away, or others before it still waiting: later.
            let written = now_ms();
            let keep = {
                let (whom, name) = (whom.clone(), name.clone());
                move |text: &str, state| {
                    ui::smoothly();
                    crate::later::add(&whom, &name, text, written, state)
                }
            };
            if back.is_none() && command.is_none() && (!line || crate::later::before(&whom)) && keep(&text, State::Waiting) {
                ui::felt(ui::Felt::Sent);
                return;
            }
            // Room for what it opens.
            if command == Some(true) {
                dismiss_keyboard();
            }
            let n = row_sent(&text, back.is_some(), command.is_some(), false, command.is_none());
            let (live, address) = (live.clone(), address.clone());
            crate::away::wrote(&live, &address);
            ui::felt(ui::Felt::Sent);
            owner.run(|| spawn(async move {
                let (words, going) = (text.clone(), back.clone());
                // Something open there would take the words: closed first.
                let (open, stays) = (panel.get_untracked().is_some(), t!("Something is open in its terminal, and Esc didn't close it.").to_owned());
                let on = live.there(machine_of(&live, &address));
                let mut free = true;
                if (open || command == Some(true)) && let Ok(there) = on.clone() {
                    let address = address.clone();
                    let before = off(async move {
                        if open && !panel::close(&there, &address, whose).await.unwrap_or(false) {
                            return None;
                        }
                        Some(transcript::screen(&there, &address).await.map(|s| panel::rows(&s)).unwrap_or_default())
                    })
                    .await
                    .flatten();
                    free = before.is_some();
                    // Shown from here: hc says a command went in only some
                    // seconds later (it waits for a turn to begin).
                    if let Some(before) = before {
                        panel.set((command == Some(true)).then(|| Panel { command: text.trim().to_owned(), before: Rc::new(before) }));
                    }
                }
                let went = match on {
                    Ok(_) if !free => Err(Failed::Refused(stays)),
                    Ok(there) => off(async move {
                        if let Some((e, later)) = going {
                            transcript::rewind(&there, &address, &e.text, later).await.map_err(|why| match why {
                                transcript::Rewound::Unchanged(why) => Failed::Unchanged(why),
                                transcript::Rewound::Moved(_) => Failed::Moved,
                            })?;
                        }
                        transcript::send(&there, &address, &words).await.map_err(|why| match why {
                            NotSent::NoLine => Failed::NoLine,
                            NotSent::Blocked => Failed::Blocked,
                            NotSent::Refused(why) => Failed::Refused(why),
                            NotSent::Unsure(_) => Failed::Unsure,
                        })
                    })
                    .await
                    .unwrap_or(Err(Failed::Unsure)),
                    Err(e) if back.is_some() => Err(Failed::Unchanged(e)),
                    Err(_) => Err(Failed::NoLine),
                };
                match went {
                    Ok(()) => {
                        sent.update(|s| s.iter_mut().filter(|m| m.n == n).for_each(|m| {
                            m.went = true;
                            m.at = Instant::now();
                        }));
                        // A command: what it shows is under the conversation,
                        // or in it as it changes; the line goes.
                        if let Some(there) = command {
                            if there {
                                sent.update(|s| s.retain(|m| m.n != n));
                                return;
                            }
                            off(tokio::time::sleep(COMMAND_SHOWN)).await;
                            sent.update(|s| s.retain(|m| m.n != n));
                        }
                    }
                    // Not sent: later, or back in the field, and why.
                    Err(not) => {
                        // No word of it, but it shows: it got there.
                        if matches!(not, Failed::Unsure) && !sent.with_untracked(|s| s.iter().any(|m| m.n == n)) {
                            return;
                        }
                        sent.update(|s| s.retain(|m| m.n != n));
                        if free && command == Some(true) {
                            panel.set(None);
                        }
                        let kept = command.is_none() && match not {
                            Failed::NoLine => keep(&text, State::Waiting),
                            Failed::Unsure => keep(&text, State::Held(Why::Unsure)),
                            _ => false,
                        };
                        if kept {
                            return;
                        }
                        ui::felt(ui::Felt::Failed);
                        crate::terminal::unsent(&text);
                        match not {
                            // Still being edited, as it was.
                            Failed::Unchanged(why) => {
                                editing.set(back.map(|(e, _)| e));
                                live.say(Note::error(t!("Couldn't edit it"), why));
                            }
                            // Gone back: the words, sent now, go on from there.
                            Failed::Moved => live.say(Note::error(t!("Not sent"), t!("It went back to before that message, but your words didn't go: send them again."))),
                            Failed::Refused(why) => live.say(Note::error(t!("Not sent"), why)),
                            Failed::Blocked => live.say(Note::error(t!("Not sent"), t!("It is waiting for an answer in its terminal."))),
                            Failed::NoLine => live.say(Note::error(t!("Not sent"), t!("Not connected"))),
                            Failed::Unsure => live.say(Note::error(t!("It may have got there"), t!("No word of it came back: look before sending it again."))),
                        }
                    }
                }
            }));
        })
    };
    // It asks: that shows, not the message it is about. A note of it
    // pressed: its newest words, wherever this was left.
    {
        let (spot, settle, address, newest) = (spot.clone(), settle.clone(), address.clone(), global::<Newest>());
        effect(move || {
            let noted = newest.with(|n| n.0.as_ref() == Some(&address));
            let asks = status.get() == "blocked" && spot.borrow().stops_at_sent();
            if noted {
                newest.set(Newest(None));
            }
            if noted || asks {
                spot.borrow_mut().follow_end();
                untracked(&settle);
            }
        });
    }
    let working = computed(move || status.get() == "working");
    // At work or asking, what was open is answered: what comes of it shows
    // as any turn's.
    effect(move || {
        let status = status.get();
        if matches!(status, "working" | "blocked") {
            panel.set(None);
        }
    });
    let stop: crate::terminal::Act = {
        let (live, address) = (live.clone(), address.clone());
        Rc::new(move || {
            ui::felt(ui::Felt::Stopped);
            let (live, address) = (live.clone(), address.clone());
            owner.run(|| spawn(async move {
                let Ok(there) = live.there(machine_of(&live, &address)) else { return };
                match off(async move { transcript::interrupt(&there, &address).await }).await {
                    Some(Ok(outcome)) if outcome == "still_working" => live.say(Note::info(t!("Still working"), t!("It didn't stop yet; its terminal shows why."))),
                    Some(Err(e)) => {
                        ui::felt(ui::Felt::Failed);
                        live.say(Note::error(t!("Couldn't stop it"), e));
                    }
                    _ => {}
                }
            }));
        })
    };
    // A step of it goes on: its last line, which says so itself.
    let steps_on = computed(move || matches!(status.get(), "working" | "blocked") && lines.with(|l| l.last().is_some_and(|l| matches!(l.said, Said::Tools(_)) && done.get().as_ref() != Some(&l.id))));
    // What it writes, not in the session yet: off its screen, watched while
    // it works ([`state`]). What was written stays till the session has it,
    // its screen gone on to a step meanwhile.
    let seen = signal(None::<Arc<Snapshot>>);
    let writes = signal(Writing::default());
    {
        let read = stored(None::<Line>);
        effect(move || {
            let (last, mut said) = lines.with(|l| (l.last().cloned(), said_last(l)));
            sent.with(|s| said.extend(s.iter().map(|m| m.text.clone())));
            let now = seen.with(|s| s.as_ref().map(|s| writing(harness.get(), s, &said)).unwrap_or_default());
            let more = read.replace(last.clone()) != last;
            if (more || !now.is_empty()) && writes.with_untracked(|w| *w != now) {
                writes.set(now);
            }
        });
    }

    // From one of the person's messages to the next (on the desktop by the
    // keys), and to words looked for.
    let finds = signal(false);
    let (sought, seeking) = (signal(None::<String>), signal(String::new()));
    provide_context(Sought(seeking));
    let go_to = {
        let (spot, settle) = (spot.clone(), settle.clone());
        Rc::new(move |row: &str| {
            spot.borrow_mut().show(row);
            settle();
        })
    };
    let to_yours: Rc<dyn Fn(bool)> = {
        let (spot, settle, go_to) = (spot.clone(), settle.clone(), go_to.clone());
        Rc::new(move |up| {
            let own = |l: &Line| matches!(&l.said, Said::You { text, .. } if post::posts(text).iter().any(|p| p.what.own()));
            let yours: Vec<String> = lines.with_untracked(|l| l.iter().filter(|l| own(l)).map(|l| l.id.clone()).collect());
            let row = spot.borrow().beside(&yours, up);
            match row {
                Some(row) => go_to(&row),
                None if !up => {
                    spot.borrow_mut().follow_end();
                    settle();
                }
                None => {}
            }
        })
    };
    let find_bar = {
        let (to_yours, go_to) = (to_yours.clone(), go_to.clone());
        move || {
        for (key, up) in [("mod+alt+up", true), ("mod+alt+down", false)] {
            let to_yours = to_yours.clone();
            on_key_with(key, KeyOptions { when: nsh_core::keymap::When::Always, repeat: true, ..Default::default() }, move |_| to_yours(up));
        }
        let (asked, was) = (global::<crate::desk::Find>(), stored(global::<crate::desk::Find>().get_untracked()));
        effect(move || if was.replace(asked.get()) != asked.get() { finds.set(true) });
        let go_to = go_to.clone();
        when(move || finds.get(), move || {
            let go_to = go_to.clone();
            cleanup(move || sought.set(None));
            find_in(lines, seeking, finds, move |row| {
                // Folded away, its turn is opened first.
                let fold = lines.with_untracked(|l| folds(l, false).0[line_of(l, &row)?].clone());
                if let Some(fold) = fold {
                    opened.update(|o| { o.insert(fold); });
                }
                sought.set(Some(row.clone()));
                go_to(&row);
            })
        })
        }
    };

    let placeholder = {
        let name = name.clone();
        move || {
            if status.get() == "blocked" {
                t!("Type an answer").to_owned()
            } else if !offered_by(harness.get()).is_empty() {
                t!("Message {} · / commands", name.clone())
            } else {
                t!("Message {}", name.clone())
            }
        }
    };
    // Held, a message of yours offers to be edited: back in the field.
    let edit: Edit = {
        let live = live.clone();
        let act = Rc::new(move |id: String, text: String| {
            if going_back() {
                live.say(Note::info(t!("A moment"), t!("It is still going back to before your message.")));
                return;
            }
            if status.get_untracked() != "idle" && status.get_untracked() != "done" {
                live.say(Note::info(t!("Still working"), t!("Edit it once it's done, or stop it first.")));
                return;
            }
            let before = editing.get_untracked().map_or_else(crate::terminal::written, |e| e.before);
            ui::smoothly();
            editing.set(Some(Editing { id, text: text.clone(), before }));
            crate::terminal::rewrite(&text);
        });
        Edit { can: pi, act }
    };
    // Written `/` and some of a name: the commands it may be.
    let offered = computed(move || {
        let written = crate::terminal::words();
        let typed = written.strip_prefix('/').filter(|t| !t.contains(char::is_whitespace));
        match typed {
            Some(typed) if editing.with(Option::is_none) && status.get() != "blocked" => offered_by(harness.get()).iter().copied().filter(|c| c.starts_with(typed)).collect(),
            _ => Vec::new(),
        }
    });
    let desk = crate::desk::on();
    let attaches = attach(address.clone());
    // The model, a press from another: its own list, as `/model` opens it.
    // Another chosen here: its session says so only with its next answer.
    let switched = signal(None::<(String, Option<String>)>);
    let model = {
        let (live, send, whom) = (live.clone(), send.clone(), address.clone());
        Rc::new(move |from: ElementRef| {
            if !matches!(status.get_untracked(), "idle" | "done") {
                live.say(Note::info(t!("Still working"), t!("Commands go in once it's done.")));
            } else if going_back() {
                live.say(Note::info(t!("A moment"), t!("It is still going back to before your message.")));
            } else if live.there(None).is_err() {
                live.say(Note::error(t!("Not sent"), t!("Not connected")));
            } else if live.view.with_untracked(|v| reminders::yonder_any(&v.templates).is_some()) {
                crate::models::choose(live.clone(), whom.clone(), harness.get_untracked(), from, Rc::new(move |now| switched.set(Some((now, context.with_untracked(|c| c.as_ref().and_then(|c| c.model.clone())))))));
            } else {
                // Nothing there to list them: its own menu.
                send("/model".to_owned());
            }
        })
    };
    // (Not while a message is edited: what is sent then takes its place.)
    let changes = computed(move || editing.with(Option::is_none) && offered_by(harness.get()).contains(&"model") && !found.with(|f| matches!(f, Found::Not(_))));
    let to_newest = {
        let spot = spot.clone();
        move || {
            spot.borrow_mut().follow_end();
            away.set(false);
            unseen.set(false);
            list.scroll_to_end(true);
        }
    };
    // As tall as it was, while another is in front: the lines stay put.
    let tall = stored(0.0f32);
    let under = {
        let (live, address, to_newest) = (live.clone(), address.clone(), to_newest.clone());
        move || {
            let (meant, first) = meant(&live, &address, offered);
            let (model, to_newest, whom) = (model.clone(), to_newest.clone(), address.clone());
            let offers = crate::terminal::Offers {
                stop: Some((working, stop.clone())),
                files: desk.then(|| takes_files(address.clone(), attaches.0)),
                foot: Some(Rc::new(move || {
                    let line = status_line(whom.clone(), shows, context, switched, changes, model.clone());
                    if !desk {
                        return line.into_element();
                    }
                    let to_newest = to_newest.clone();
                    view().flex_row().items_center().gap(px(8.0)).child(view().flex_1().child(line)).child(when(move || away.get(), move || newest(unseen, fresh, to_newest.clone()))).into_element()
                })),
                attach: Some(attaches.clone()),
                on: machine_of(&live, &address),
                phrases: true,
                first: Some(first),
            };
            let send = send.clone();
            view()
                .child(when(move || editing.with(Option::is_some), move || edited(editing)))
                .child(when(move || !desk && quoting.get(), move || quote_part(picked)))
                .child(crate::desk::column(view().child(crate::matters::inbox(live.clone(), Some(address.clone())))))
                .child(crate::desk::column(view().px(px(if desk { 24.0 } else { 12.0 })).child(meant)))
                .child(crate::terminal::talk_bar(placeholder.clone(), move |words| send(words), offers))
        }
    };
    // Its tokens, for the page's title ([`tokens_held`]).
    {
        let address = address.clone();
        let held = global::<Holding>();
        effect(move || {
            let tokens = context.with(|c| c.as_ref().and_then(|c| c.tokens));
            held.update(|h| match tokens {
                Some(n) => drop(h.0.insert(address.clone(), n)),
                None => drop(h.0.remove(&address)),
            });
        });
    }
    let asked = (live.clone(), address.clone(), name.clone());
    // Nothing read of it, what it asks or has open shows, and what waits
    // to go to it.
    let page = computed(move || match found.get() {
        Found::Looking | Found::Unwritten if waits.with(|w| !w.is_empty()) => Found::Read,
        _ if status.get() == "blocked" || panel.with(Option::is_some) => Found::Read,
        found => found,
    });
    view()
        .flex_1()
        .child(when(move || desk && front.get(), find_bar))
        .child(dynamic(move || match page.get() {
            Found::Looking => view().flex_1().items_center().justify_center().child(ui::glyph("spinner", 18.0, theme::DIM).animate_spin()).into_element(),
            Found::Not(why) => missing(t!("Can't show it as a conversation").into(), why).into_element(),
            Found::Unwritten => missing(t!("Nothing said yet").into(), t!("Its conversation shows here once it's sent a message.").into()).into_element(),
            Found::Read => {
                let asked = asked.clone();
                // A row, its top told to `place`.
                let row = {
                    let (spot, settle) = (spot.clone(), settle.clone());
                    move |key: String| {
                        let (spot, settle, mine) = (spot.clone(), settle.clone(), key.clone());
                        let found = computed(move || sought.with(|s| s.as_ref() == Some(&mine)));
                        view().style_when(move || found.get(), |s| s.rounded(px(10.0)).outline(px(2.0)).outline_offset(px(4.0)).outline_color(ui::faint(theme::WORKING))).on_layout(move |b: &Bounds<Points>| {
                            let goes = {
                                let mut p = spot.borrow_mut();
                                p.row_at(&key, b.origin.y.0, b.size.height.0);
                                p.goes_by(&key)
                            };
                            if goes {
                                settle();
                            }
                        })
                    }
                };
                let (to_newest, to_yours) = (to_newest.clone(), to_yours.clone());
                view()
                    .flex_1()
                    .test_id("conversation")
                    .child(
                        scroll()
                            .flex_1()
                            .element_ref(&list)
                            .keyboard_dismiss_mode(KeyboardDismissMode::OnDrag)
                            .on_scroll({
                                let (spot, looks) = (spot.clone(), looks.clone());
                                move |e: &ScrollEvent| {
                                    let more = {
                                        let mut p = spot.borrow_mut();
                                        p.scrolled(e.offset.y.0, e.size.height.0, e.content_size.height.0);
                                        p.away()
                                    };
                                    if away.get_untracked() != more {
                                        away.set(more);
                                    }
                                    if !more && unseen.get_untracked() {
                                        unseen.set(false);
                                    }
                                    looks();
                                }
                            })
                            .on_scroll_drag_start({
                                let spot = spot.clone();
                                move |_: &Point<Points>| spot.borrow_mut().taken()
                            })
                            // The keyboard up, the list shorter: still at the end.
                            .on_layout({
                                let (spot, settle) = (spot.clone(), settle.clone());
                                move |b: &Bounds<Points>| {
                                    spot.borrow_mut().window(b.size.height.0);
                                    settle();
                                }
                            })
                            .child(crate::zoom::pinched(
                                scale,
                                spot.clone(),
                                view()
                                    .on_layout({
                                        let (spot, settle, looks) = (spot.clone(), settle.clone(), looks.clone());
                                        move |b: &Bounds<Points>| {
                                            let grew = spot.borrow_mut().grew(b.size.height.0);
                                            settle();
                                            looks();
                                            let last = lines.with_untracked(|l| l.last().cloned());
                                            let was = grown.replace(last.clone());
                                            if grew && was.is_some() && was != last && away.get_untracked() && !unseen.get_untracked() {
                                                seen_to.set(was.map(|w| w.id));
                                                unseen.set(true);
                                            }
                                        }
                                    })
                                    .px(px(if desk { 24.0 } else { 16.0 }))
                                    .pt(px(8.0))
                                    .pb(px(16.0))
                                    .gap(px(GAP))
                                    .style_when(move || desk, |s| s.w_full().max_w(px(808.0)).self_center())
                                    .child(when(move || cut.get(), move || before(loading, earlier)))
                                    .child({
                                        let (edit, whose) = (edit.clone(), address.clone());
                                        let link = link.clone();
                                        let going = computed(move || matches!(status.get(), "working" | "blocked"));
                                        let (spot, find_sent, row) = (spot.clone(), find_sent.clone(), row.clone());
                                        each(
                                            move || {
                                                // A turn done folds its steps, not those being read.
                                                let (reads, going) = (spot.borrow().on_screen(), going.get());
                                                let last = lines.with(|l| l.last().map(|l| l.id.clone()));
                                                if !going && world.with_untracked(|v| v.terminal(&whose).is_some()) {
                                                    done.replace(last.clone());
                                                }
                                                let going = going && (last.is_none() || done.get() != last);
                                                let (folded, _) = lines.with(|l| folds(l, going));
                                                let read: Vec<String> = lines.with(|l| reads.iter().filter_map(|r| folded[line_of(l, r).filter(|_| !r.contains("worked:"))?].clone()).collect());
                                                // (Opened or closed by a tap since: as tapped.)
                                                let tapped = opened.with_untracked(|o| *o != spot.borrow().open.iter().cloned().collect());
                                                if !tapped && opened.with_untracked(|o| read.iter().any(|f| !o.contains(f))) {
                                                    opened.update(|o| o.extend(read));
                                                }
                                                let rows = opened.with(|o| lines.with(|l| items(l, o, going)));
                                                {
                                                    let mut p = spot.borrow_mut();
                                                    p.open = opened.with(|o| o.iter().cloned().collect());
                                                    let keys: Vec<String> = rows.iter().map(Item::key).collect();
                                                    // A fold there is as its steps now, a step in the fold.
                                                    let find = |row: &str| {
                                                        let at = lines.with(|l| line_of(l, row).map(|i| (l[i].id.clone(), folded[i].clone())))?;
                                                        [Some(at.0), at.1].into_iter().flatten().find(|k| keys.contains(k))
                                                    };
                                                    p.rows(keys.clone(), find);
                                                }
                                                lines.with(|l| sent.with_untracked(|s| find_sent(l, s)));
                                                rows
                                            },
                                            Item::key,
                                            move |i, _| {
                                                let key = i.with_untracked(Item::key);
                                                row(key).child(item(i, edit.clone(), link.clone(), opened, Now { began, at_work: working }))
                                            },
                                        )
                                    })
                                    // Over what waits to be read by it.
                                    .child(when(move || writes.with(|w| !w.is_empty()), {
                                        let link = link.clone();
                                        move || written(writes, link.clone())
                                    }))
                                    .child({
                                        let (find_sent, row) = (find_sent.clone(), row.clone());
                                        each(
                                            move || {
                                                let waits = sent.get();
                                                lines.with_untracked(|l| find_sent(l, &waits));
                                                waits
                                            },
                                            |m| m.n,
                                            move |m, _| row(sent_row(m.with_untracked(|m| m.n))).child(waiting(m, working)),
                                        )
                                    })
                                    .child(each(move || waits.get(), |m| m.n, move |m, _| for_later(m, world, status)))
                                    .child(state(asked.0.clone(), asked.1.clone(), status, steps_on, began, (seen, writes), computed(move || lines.with(|l| crate::asked::asks(l))), asked.2.clone(), answering, computed(move || !faced.get() || !on_top.get())))
                                    .child({
                                        let (live, address) = (asked.0.clone(), asked.1.clone());
                                        dynamic(move || match panel.get().filter(|_| faced.get() && on_top.get()) {
                                            Some(p) => crate::panel::card(live.clone(), address.clone(), harness.get_untracked(), p, panel).into_element(),
                                            None => view().into_element(),
                                        })
                                    }),
                            )),
                    )
                    // (On the desktop it is in the field's card, over no words.)
                    .child(when(move || !desk && away.get(), move || jump(unseen, fresh, to_yours.clone(), to_newest.clone())))
                    .into_element()
            }
        }))
        .child(when(move || behind.get() && page.get() == Found::Read, move || crate::desk::column(behind_line())))
        .child(
            view()
                .min_h(move || px(if front.get() { 0.0 } else { tall.get() }))
                .on_layout(move |b: &Bounds<Points>| if front.get_untracked() { tall.replace(b.size.height.0); })
                .child(when(move || front.get(), under)),
        )
}

/// The room between two rows.
const GAP: f32 = 14.0;

/// What a press on something named in the conversation does.
#[derive(Clone)]
struct Links(Press);

/// The turn going on: since when (0: not known), and whether it is at work
/// (else it asks something).
#[derive(Clone, Copy)]
struct Now {
    began: Memo<u64>,
    at_work: Memo<bool>,
}

/// The tokens each conversation's context holds, by its terminal.
#[derive(Clone, Default, PartialEq)]
struct Holding(std::collections::HashMap<String, u64>);

/// What `address`'s context holds, as its page's title says it.
pub fn tokens_held(address: &str) -> Option<String> {
    global::<Holding>().with(|h| h.0.get(address).copied()).map(|n| t!("{} tokens", grouped(n)))
}

/// The lines that say `words`, by their rows, the first first.
fn saying(lines: &[Line], words: &str) -> Vec<String> {
    let words = words.trim().to_lowercase();
    if words.is_empty() {
        return Vec::new();
    }
    let says = |s: &Said| match s {
        Said::You { text, .. } | Said::Told { text, .. } | Said::Reply(text) => text.to_lowercase().contains(&words),
        s => answered(s).is_some_and(|c| c.asks.iter().flat_map(|q| [&q.header, &q.question]).chain(&c.answers).any(|t| t.to_lowercase().contains(&words))),
    };
    lines.iter().filter(|l| says(&l.said)).map(|l| l.id.clone()).collect()
}

/// What is looked for in the conversation, lit in its replies.
#[derive(Clone, Copy)]
struct Sought(Signal<String>);

/// Where `text` says `words`, either case, in UTF-16 units.
fn places(text: &str, words: &str) -> Vec<(u32, u32)> {
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let words: Vec<char> = words.trim().chars().map(low).collect();
    let text: Vec<char> = text.chars().collect();
    let (mut out, mut i, mut at) = (Vec::new(), 0, 0u32);
    while !words.is_empty() && i + words.len() <= text.len() {
        let these = &text[i..i + words.len()];
        let found = these.iter().zip(&words).all(|(t, w)| low(*t) == *w);
        let step = if found { words.len() } else { 1 };
        let long: usize = text[i..i + step].iter().map(|c| c.len_utf16()).sum();
        if found {
            out.push((at, at + long as u32));
        }
        (i, at) = (i + step, at + long as u32);
    }
    out
}

/// Words to look for in what is read of the conversation: the last first,
/// Return the one before; `show` gets the row.
fn find_in(lines: Signal<Vec<Line>>, words: Signal<String>, open: Signal<bool>, show: impl Fn(String) + 'static) -> impl IntoElement {
    cleanup(move || words.set(String::new()));
    let rows = computed(move || words.with(|w| lines.with(|l| saying(l, w))));
    // Counted from the last.
    let at = signal(0usize);
    let show = Rc::new(show);
    let step = move |by: isize| {
        let n = rows.with_untracked(Vec::len) as isize;
        if n > 0 {
            at.set((at.get_untracked() as isize + by).rem_euclid(n) as usize);
            if let Some(row) = rows.with_untracked(|r| r.iter().rev().nth(at.get_untracked()).cloned()) {
                show(row);
            }
        }
    };
    let (first, enter, up, next, down) = (step.clone(), step.clone(), step.clone(), step.clone(), step);
    let arrow = |glyph: &'static str, label: &'static str, keys: &'static str| view().w(px(26.0)).h(px(26.0)).rounded(px(7.0)).items_center().justify_center().map(ui::lit).role(AccessibilityRole::Button).label(label).tooltip(ui::tip(label, keys)).child(ui::glyph(glyph, 14.0, theme::MUTED));
    let always = KeyOptions { when: nsh_core::keymap::When::Always, ..Default::default() };
    on_key_with("escape", always, move |_| open.set(false));
    on_key_with("shift+enter", always, move |_| down(-1));
    crate::desk::column(view().px(px(24.0)).pb(px(6.0)).child(
        view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(38.0))
            .px(px(12.0))
            .rounded(px(10.0))
            .bg(theme::RAISED)
            .child(ui::glyph("search", 14.0, theme::DIM))
            .child(
                input()
                    .test_id("find-field")
                    .flex_1()
                    .auto_focus(true)
                    .auto_correct(false)
                    .submit_behavior(SubmitBehavior::Submit)
                    .value(move || words.get())
                    .on_change(move |t: &str| {
                        words.set(t.to_owned());
                        at.set(0);
                        first(0);
                    })
                    .on_submit(move |_: &str| enter(1))
                    .placeholder(t!("Find in the conversation"))
                    .placeholder_color(move || theme::now(theme::DIM))
                    .text_size(theme::CALLOUT)
                    .text_color(theme::FOREGROUND),
            )
            .child(text(move || match rows.with(Vec::len) { 0 if words.with(String::is_empty) => String::new(), 0 => t!("None").into(), n => format!("{}/{n}", at.get().min(n - 1) + 1) }).test_id("find-count").text_size(theme::CAPTION).text_color(theme::DIM))
            .child(view().flex_row().child(arrow("arrow-up", t!("The one before"), "↩").on_press(move || up(1))).child(arrow("arrow-down", t!("The one after"), "⇧↩").test_id("find-next").on_press(move || next(-1))).child(arrow("x", t!("Close"), "esc").on_press(move || open.set(false)))),
    ))
}

/// Called as something opens or folds in the conversation: what is read
/// stays where it is.
#[derive(Clone)]
pub struct Stays(pub Rc<dyn Fn()>);

/// The next change opens or folds what was pressed: smoothly, in place.
pub fn in_place(stays: &Option<Stays>) {
    if let Some(stays) = stays {
        (stays.0)();
    }
    ui::smoothly();
}

/// Told where a piece of a reply is in its row.
#[derive(Clone)]
#[allow(clippy::type_complexity)]
struct PieceLaid(Rc<dyn Fn(&str, usize, &Bounds<Points>)>);

/// The row a message sent waits in.
fn sent_row(n: u64) -> String {
    format!("sent:{n}")
}

/// Edits a message of yours: its line, its words.
#[derive(Clone)]
struct Edit {
    /// Only Pi goes back to before a message.
    can: Memo<bool>,
    act: Rc<dyn Fn(String, String)>,
}

/// What reading an agent's conversation keeps up to date.
#[derive(Clone, Copy)]
struct Reading {
    lines: Signal<Vec<Line>>,
    /// The last line, if its turn was done.
    done: Stored<Option<String>>,
    cut: Signal<bool>,
    found: Signal<Found>,
    sent: Signal<Vec<Sent>>,
    earlier: Signal<u32>,
    loading: Signal<bool>,
    shows: Signal<Option<transcript::Footer>>,
    context: Signal<Option<transcript::Context>>,
    behind: Signal<bool>,
    faced: Memo<bool>,
    /// What is open on its screen, or was said back there.
    panel: Signal<Option<Panel>>,
}

/// The words of the last turn, as its terminal has them, and of the reply
/// before it.
fn said_last(lines: &[Line]) -> Vec<String> {
    let mut said = Vec::new();
    let mut asked = false;
    for line in lines.iter().rev() {
        match &line.said {
            Said::Reply(text) => {
                said.push(text.clone());
                if asked {
                    break;
                }
            }
            Said::You { text, .. } => {
                said.push(text.clone());
                asked = true;
            }
            Said::Told { from, text } => {
                said.push(format!("<hc from={}>{text}</hc>", from.as_deref().unwrap_or_default()));
                asked = true;
            }
            _ => {}
        }
    }
    said
}

/// Pi's status line, as `screen` shows it; a model not shown (its terminal
/// too narrow, fitted to a phone) as it was `before`.
fn foot_of(harness: Harness, screen: &str, before: Option<&transcript::Footer>) -> Option<transcript::Footer> {
    let mut now = transcript::footer(screen).filter(|_| harness == Harness::Pi)?;
    if let Some(was) = before.filter(|_| now.model.is_empty()) {
        (now.model, now.thinking) = (was.model.clone(), was.thinking.clone());
    }
    Some(now)
}

/// Whose conversation: the computer, its connection (another one, after
/// a reconnect or an edit, reads afresh), the agent's address.
type Who = (String, Signal<Arc<herdc_engine::View>>, String);

/// A conversation as read, kept when its page goes: the last on a phone,
/// the last few on the desktop, where one turns between them.
struct Kept {
    who: Who,
    shown: Shown,
    harness: Harness,
    footer: Option<transcript::Footer>,
    on_disk: Option<String>,
    going: bool,
}

thread_local! {
    static HELD: std::cell::RefCell<Vec<Kept>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// How this conversation was last asked for (`yonder feed` on the computer,
/// its cursor in it): a step's whole call is asked for the same way.
#[derive(Clone, Default)]
pub struct Asked(Rc<RefCell<Option<Vec<String>>>>);

/// What `follow` reads into; gone with its page, it is kept ([`HELD`]),
/// once something was read (`ready`): not while still looking, or
/// when there was nothing to read.
struct Held {
    who: Who,
    shown: Shown,
    harness: Harness,
    footer: Option<transcript::Footer>,
    ready: bool,
    /// Where it is kept on the phone ([`on_phone`]), and the cursor of
    /// what is there: another, and it is kept again.
    file: Option<std::path::PathBuf>,
    on_disk: Option<String>,
    /// Its last turn was going on as it was read.
    going: bool,
    whole: Asked,
}

impl Held {
    /// Kept on the phone, if what is read changed since.
    fn keep(&mut self) {
        if self.ready
            && self.shown.cursor.is_some()
            && self.shown.cursor != self.on_disk
            && let Some(file) = &self.file
        {
            self.on_disk = self.shown.cursor.clone();
            on_phone::save(file.clone(), self.harness, self.going, self.shown.clone());
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if !self.ready {
            return;
        }
        self.keep();
        let kept = Kept { who: self.who.clone(), shown: std::mem::take(&mut self.shown), harness: self.harness, footer: self.footer.take(), on_disk: self.on_disk.take(), going: self.going };
        let _ = HELD.try_with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                h.retain(|k| k.who != kept.who);
                h.push(kept);
                let most = if crate::desk::on() { on_phone::KEPT } else { 1 };
                let over = h.len().saturating_sub(most);
                h.drain(..over);
            }
        });
    }
}

/// Read back this many times at most, 800 lines of its file each, for the
/// words being read; further back, it goes to its end.
const REACHED_BACK: usize = 12;

/// While a conversation changes, it is kept on the phone at most this often.
const KEEP_EVERY: Duration = Duration::from_secs(20);

/// Conversations kept on the phone, a file each (by computer and
/// agent): shown at once when the app starts again, then read on from
/// their cursor. In the app's cache: never backed up, and Android may
/// take them back when it needs the room. The last [`on_phone::KEPT`] stay.
pub(crate) mod on_phone {
    use super::{Harness, Shown};
    use std::path::{Path, PathBuf};

    const GOES_ON: &str = " going";

    /// How many are kept: the newest.
    pub const KEPT: usize = 16;

    #[cfg(any(target_os = "android", all(target_os = "macos", not(any(test, feature = "test-vault")))))]
    fn folder() -> Option<PathBuf> {
        crate::app_folder("cache/conversations")
    }

    /// Off a phone, none; the headless tests name theirs.
    #[cfg(not(any(target_os = "android", all(target_os = "macos", not(any(test, feature = "test-vault"))))))]
    fn folder() -> Option<PathBuf> {
        FOR_TESTS.lock().ok()?.clone()
    }

    #[cfg(not(any(target_os = "android", all(target_os = "macos", not(any(test, feature = "test-vault"))))))]
    pub static FOR_TESTS: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

    /// Where the conversation with `address` on `computer` is kept,
    /// named by their bytes (an id has `@`, `:`, `/`).
    pub fn file(computer: &str, address: &str) -> Option<PathBuf> {
        Some(folder()?.join(name(computer, address)))
    }

    fn name(computer: &str, address: &str) -> String {
        let hex: String = computer.bytes().chain([0]).chain(address.bytes()).map(|b| format!("{b:02x}")).collect();
        format!("{hex}.jsonl")
    }

    /// Its harness on the first line (and whether its last turn was going
    /// on), then the answer it is told as.
    pub fn load(file: &Path) -> Option<(Harness, bool, Shown)> {
        let text = std::fs::read_to_string(file).ok()?;
        let (first, answer) = text.split_once('\n')?;
        let mut shown = Shown::default();
        shown.take(answer).ok()?;
        let (harness, going) = first.strip_suffix(GOES_ON).map_or((first, false), |h| (h, true));
        Some((Harness::of(harness)?, going, shown))
    }

    /// Written whole beside it, then put in its place, off the UI thread;
    /// the oldest past [`KEPT`] go.
    pub fn save(file: PathBuf, harness: Harness, going: bool, shown: Shown) {
        std::thread::spawn(move || {
            if let Err(e) = write(&file, harness, going, &shown) {
                log::warn!("a conversation not kept: {e}");
            }
        });
    }

    pub fn write(file: &Path, harness: Harness, going: bool, shown: &Shown) -> std::io::Result<()> {
        let Some(answer) = shown.told() else { return Ok(()) };
        let dir = file.parent().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(dir)?;
        let part = file.with_extension(format!("{}.part", std::process::id()));
        std::fs::write(&part, format!("{}{}\n{answer}", harness.name(), if going { GOES_ON } else { "" }))?;
        std::fs::rename(&part, file)?;
        prune(dir, KEPT);
        Ok(())
    }

    /// Its session is gone (a `/new`): what was kept of it goes too.
    pub fn forget(file: PathBuf) {
        std::thread::spawn(move || {
            let _ = std::fs::remove_file(file);
        });
    }

    /// The newest `kept` stay.
    fn prune(dir: &Path, kept: usize) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut all: Vec<(std::time::SystemTime, PathBuf)> = entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        all.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (_, old) in all.into_iter().skip(kept) {
            let _ = std::fs::remove_file(old);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use herdc_engine::tools::transcript::{Line, Said};

        #[test]
        fn a_conversation_kept_is_read_back_and_the_oldest_go() {
            let dir = std::env::temp_dir().join(format!("yonder-conversations-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let shown = Shown {
                rows: vec![Line { id: "1".into(), said: Said::You { text: "hi".into(), images: 0 }, at: 5 }, Line { id: "2".into(), said: Said::Reply("hello".into()), at: 6 }],
                cut: true,
                cursor: Some("2:k:0:1:2:2:1,2:/s/a.jsonl".into()),
                path: Some("/s/a.jsonl".into()),
                guessed: false,
                context: Some(herdc_engine::tools::transcript::Context { tokens: Some(131_419), model: Some("model-z".into()) }),
            };
            let file = dir.join(name("me@studio:22", "t7"));
            assert_ne!(name("a", "bc"), name("ab", "c"));
            // Nothing read yet: nothing kept.
            write(&file, Harness::Pi, false, &Shown::default()).unwrap();
            assert!(!file.exists());
            write(&file, Harness::Codex, false, &shown).unwrap();
            assert_eq!(load(&file), Some((Harness::Codex, false, shown.clone())));
            write(&file, Harness::Codex, true, &shown).unwrap();
            assert_eq!(load(&file), Some((Harness::Codex, true, shown.clone())));
            assert_eq!(load(&dir.join("none.jsonl")), None);
            std::fs::write(dir.join("broken.jsonl"), "pi\n{").unwrap();
            assert_eq!(load(&dir.join("broken.jsonl")), None);
            for n in 0..KEPT + 2 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                write(&dir.join(name("me", &format!("t{n}"))), Harness::Pi, false, &shown).unwrap();
            }
            let left = std::fs::read_dir(&dir).unwrap().count();
            assert_eq!(left, KEPT);
            assert!(dir.join(name("me", &format!("t{}", KEPT + 1))).exists());
            assert!(!file.exists());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// `yonder feed` as the computer runs it: Yonder as its templates run it
/// (`line`), then `args`.
fn feed_argv(line: &str, args: &[String]) -> Vec<String> {
    let mut argv = vec!["sh".to_owned(), "-c".to_owned(), format!("{line} feed \"$@\""), "sh".to_owned()];
    argv.extend(args.iter().cloned());
    argv
}

/// Runs `argv` on the computer: what it printed, if it exited 0.
pub async fn on_computer(there: There, argv: Vec<String>) -> Result<String, String> {
    let args: Vec<&str> = argv.iter().map(String::as_str).collect();
    let ran = there.run(&args, None, FEED_TIMEOUT).await?;
    if ran.ok() {
        Ok(ran.out())
    } else {
        let why = String::from_utf8_lossy(&ran.stderr).lines().next().unwrap_or_default().to_owned();
        Err(if why.is_empty() { format!("yonder feed: exit {:?}", ran.code) } else { why })
    }
}

/// Once an answer is this long on its way, it is said that what shows may
/// not be the newest.
const SLOW: Duration = Duration::from_secs(4);

fn behind_line() -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(16.0))
        .pt(px(6.0))
        .test_id("behind")
        .child(ui::glyph("spinner", 12.0, theme::DIM).animate_spin())
        .child(text(move || t!("Getting the newest…")).flex_1().text_size(theme::CAPTION).text_color(theme::MUTED).number_of_lines(1))
}

/// Keeps `address`'s conversation as it is on the computer while it is
/// looked at ([`crate::follow`]): what changed since, earlier lines when
/// asked, and the messages sent let go of once they show.
async fn follow(live: Live, address: String, on_top: Memo<bool>, wake: Rc<tokio::sync::Notify>, r: Reading, spot: Rc<RefCell<Spot>>, mut held: Held) {
    let Reading { lines, done, cut, found, sent, earlier, loading, shows, context, behind, faced, panel } = r;
    let world = live.view;
    // Read afresh (another file, or it was made again): shown whole, at once.
    let mut fresh = false;
    // Kept from before: shown, once the frame that made the page is done.
    // Not in it: a tab's change moves smoothly, and hundreds of rows made
    // inside that animation left the page blank, then crashed Android's
    // renderer (a Galaxy Note10). Not kept in the app: as the phone
    // kept it (the app started again), read off the UI thread.
    if !held.ready
        && let Some(file) = held.file.clone()
        && let Some(Some((harness, going, shown))) = off(async move { on_phone::load(&file) }).await
    {
        held.on_disk = shown.cursor.clone();
        (held.shown, held.harness, held.going, held.ready) = (shown, harness, going, true);
    }
    if held.ready {
        off(async {}).await;
        if let Some(path) = &held.shown.path {
            spot.borrow_mut().session(path);
        }
        if !held.going {
            done.replace(held.shown.rows.last().map(|l| l.id.clone()));
        }
        lines.set(held.shown.rows.clone());
        cut.set(held.shown.cut);
        context.set(held.shown.context.clone());
        shows.set(held.footer.clone());
        found.set(Found::Read);
    }
    // Reached, the computer not saying yet how Yonder runs there: since when.
    let mut untold = None::<Instant>;
    let mut earlier_seen = earlier.get_untracked();
    // Its look, while looked at; over with this.
    let mut look = None::<Look>;
    // An answer is on its way, since.
    let mut awaited = None::<Instant>;
    // Earlier lines answered so far; those the person asked for.
    let (mut went_back, mut asked_back) = (0, false);
    // Read back for the words being read, so many times more; `first`, as
    // it is to be shown then.
    let mut reaching = None::<(usize, bool)>;
    // What its terminal showed last, and as it was then.
    let (mut screen, mut screen_seen) = (None::<(String, String)>, None::<String>);
    // Whether something open there was shown; whether it was at work.
    let (mut opened, mut worked) = (false, false);
    // Why it isn't followed, logged as that changes ("": it is): a page
    // once stopped showing what came, and nothing told why.
    let mut not_reading = String::from("not yet");
    // Kept on the phone last: again while it changes, at most this often.
    let mut kept_at = Instant::now();
    loop {
        let (pid, turn, word, harness, yonder, all_told) = world.with_untracked(|v| {
            let (pid, turn, word, harness) = v
                .terminal(&address)
                .map(|t| (t["pid"].as_u64(), t["turn"].as_u64().unwrap_or(0), t["status"].as_str().unwrap_or_default().to_owned(), harness_of(t)))
                .unwrap_or_default();
            (pid, turn, word, harness, reminders::yonder_any(&v.templates), v.templates_told)
        });
        // Another harness in its terminal now: its session read afresh
        // (not known for a moment: as it was).
        if let Some(h) = harness
            && h != held.harness
        {
            (held.shown, held.harness, fresh) = (Shown::default(), h, true);
            look = None;
        }
        let harness = held.harness;
        let reached = live.there(None).is_ok();
        // Only while looked at: the app in front, nothing over it.
        let why = if !crate::desk::in_sight() {
            "in the background"
        } else if !on_top.get_untracked() {
            "covered"
        } else if !faced.get_untracked() {
            "its terminal shows"
        } else {
            ""
        };
        // Kept as it is when it goes out of sight (Android may stop the
        // app then), and now and then while it changes.
        if !why.is_empty() || kept_at.elapsed() >= KEEP_EVERY {
            kept_at = Instant::now();
            held.keep();
        }
        if why != not_reading {
            log::info!("conversation {address}: {}", if why.is_empty() { "reading" } else { why });
            not_reading = why.to_owned();
        }
        // How a step is asked for whole ([`whole`]), and an edit.
        let asked = |cursor: &Option<String>| {
            let mut args = vec!["--harness".to_owned(), harness.name().to_owned(), "--terminal".to_owned(), address.clone(), "--turn".to_owned(), turn.to_string()];
            args.extend(pid.iter().flat_map(|p| ["--pid".to_owned(), p.to_string()]));
            args.extend(cursor.iter().flat_map(|c| ["--cursor".to_owned(), c.clone()]));
            args
        };
        // Before it answers too: what was kept shows already.
        if let Some(yonder) = &yonder {
            *held.whole.0.borrow_mut() = Some(feed_argv(yonder, &asked(&held.shown.cursor)));
        }
        // Just reached, it has not said all: that Yonder isn't there is not
        // known yet, and what was kept stays shown.
        if !reached || yonder.is_some() {
            untold = None;
        } else if why.is_empty() && (all_told || untold.get_or_insert_with(Instant::now).elapsed() >= TELLS) {
            behind.set(false);
            found.set(Found::Not(t!("Yonder isn't on the computer: the conversation is read there.").into()));
            held.ready = false;
        }
        // What was open there is put away: what it shows now, though it
        // were the same open again.
        let open = panel.with_untracked(Option::is_some);
        if std::mem::replace(&mut opened, open) && !open {
            (look, screen) = (None, None);
        }
        if !why.is_empty() {
            look = None;
        } else if look.is_none() {
            // Not shown yet as it was read back to.
            fresh |= reaching.is_some();
            look = Some(Look::begin(&live, &address, held.shown.cursor.clone()));
            (awaited, went_back, reaching, asked_back) = (Some(Instant::now()), 0, None, false);
            loading.set(false);
        }
        let late = (yonder.is_some() || !reached) && look.is_some() && awaited.is_some_and(|at| at.elapsed() >= SLOW);
        if behind.get_untracked() != late {
            behind.set(late);
        }
        // Earlier lines, asked for: put in above, the place kept.
        let wanted = earlier.get_untracked();
        if wanted != earlier_seen {
            earlier_seen = wanted;
            match look.as_ref().filter(|_| reached && awaited.is_none() && reaching.is_none()) {
                Some(l) => {
                    asked_back = true;
                    live.follow.earlier(l.n);
                }
                None => loading.set(false),
            }
        }
        let heard = match &mut look {
            Some(l) => tokio::select! {
                heard = l.heard.recv() => heard,
                _ = off(tokio::time::sleep(TICK)) => None,
            },
            None => {
                tokio::select! {
                    _ = wake.notified() => {}
                    _ = off(tokio::time::sleep(TICK)) => {}
                }
                None
            }
        };
        match heard {
            Some(Heard::Screen(status, text)) => (screen, screen_seen) = (Some((status, text)), None),
            Some(Heard::Lost) => {
                (awaited, asked_back) = (Some(Instant::now()), false);
                loading.set(false);
            }
            Some(Heard::Wrong(why)) => {
                loading.set(false);
                if found.get_untracked() != Found::Read {
                    let old = why.contains("unrecognized subcommand");
                    found.set(Found::Not(if old { t!("Yonder on the computer is too old for this app: update it there.").into() } else { why }));
                    held.ready = false;
                }
            }
            Some(Heard::Talk { earlier: back, outs }) => {
                awaited = None;
                let back = back != std::mem::replace(&mut went_back, back);
                let before = held.shown.path.clone();
                let took = held.shown.take_outs(outs);
                if let Some(l) = &look {
                    if took.is_ok() && held.shown.cursor.is_none() {
                        // Out of step: all of it again.
                        look = None;
                        held.shown = Shown::default();
                        fresh = true;
                        continue;
                    }
                    live.follow.had(l.n, held.shown.cursor.clone());
                }
                match took {
                    Ok(changed) => {
                        if let Some(path) = &held.shown.path {
                            spot.borrow_mut().session(path);
                        }
                        if held.shown.path != before {
                            fresh = true;
                            // Another session chosen there: it shows itself.
                            if before.is_some() {
                                panel.set(None);
                            }
                        }
                        let reached_back = reaching.take();
                        let first = found.get_untracked() != Found::Read || std::mem::take(&mut fresh) || reached_back.is_some_and(|(_, first)| first);
                        if held.shown.path.is_none() {
                            // Not written yet (just started, a `/new`): the
                            // session before gone.
                            if lines.with_untracked(|l| !l.is_empty()) {
                                lines.set(Vec::new());
                                cut.set(false);
                            }
                            context.set(None);
                            found.set(Found::Unwritten);
                            held.ready = false;
                            if held.on_disk.take().is_some()
                                && let Some(file) = held.file.clone()
                            {
                                on_phone::forget(file);
                            }
                        } else if first || changed || reached_back.is_some() {
                            // A long session is told from near its end: what
                            // is being read may be before that.
                            let lost = spot.borrow().reading().is_some_and(|row| line_of(&held.shown.rows, &row).is_none());
                            let left = reached_back.map_or(REACHED_BACK, |(left, _)| left);
                            if let Some(l) = look.as_ref().filter(|_| lost && held.shown.cut && left > 0) {
                                live.follow.earlier(l.n);
                                reaching = Some((left - 1, first));
                                continue;
                            }
                            if back && asked_back {
                                spot.borrow_mut().hold();
                            } else if !first && on_top.get_untracked() && !crate::desk::on() {
                                // Not when a page came over it meanwhile: that
                                // page's changes would move smoothly too.
                                ui::smoothly();
                            }
                            lines.set(held.shown.rows.clone());
                            cut.set(held.shown.cut);
                            context.set(held.shown.context.clone());
                            found.set(Found::Read);
                            held.ready = true;
                        }
                        held.going = matches!(word.as_str(), "working" | "blocked") && done.get() != held.shown.rows.last().map(|l| l.id.clone());
                    }
                    Err(e) => {
                        log::info!("conversation {address}: {e}");
                        if found.get_untracked() != Found::Read {
                            found.set(Found::Not(e));
                            held.ready = false;
                        }
                    }
                }
                if back && asked_back {
                    asked_back = false;
                    loading.set(false);
                }
            }
            None => {}
        }
        // What its screen shows: Pi's status line; at rest, whether
        // something is open there.
        // What it showed in another status says nothing of this one, nor
        // what it showed in one turn of the next.
        if std::mem::replace(&mut worked, word == "working") && !worked && screen.as_ref().is_some_and(|(status, _)| status == "working") {
            screen = None;
        }
        if let Some((status, text)) = &screen
            && screen_seen.as_ref() != Some(&word)
        {
            // None said yet: codex asks about its hooks before it says any.
            let rests = |s: &str| matches!(s, "" | "idle" | "done");
            if rests(&word) && rests(status) && panel.with_untracked(Option::is_none) && panel::open(harness, text, &[]).is_some() {
                panel.set(Some(Panel { command: String::new(), before: Rc::default() }));
            }
            let now = shows.with_untracked(|before| foot_of(harness, text, before.as_ref()));
            if shows.with_untracked(|p| *p != now) {
                held.footer = now.clone();
                shows.set(now);
            }
            screen_seen = Some(word.clone());
        }
        // What was sent and shows now is no longer waiting: a message of
        // yours not there when it went (hc says that it did only later).
        let shows = |m: &Sent| lines.with_untracked(|l| l.iter().any(|l| matches!(&l.said, Said::You { text, .. } if text == m.text.trim()) && !m.known.contains(&l.id)));
        if sent.with_untracked(|s| s.iter().any(|m| !m.command && shows(m))) {
            sent.update(|s| s.retain(|m| m.command || !shows(m)));
        }
        // Taken by the core long ago and never shown: let go.
        if sent.with_untracked(|s| s.iter().any(|m| m.went && m.at.elapsed() > SENT_KEPT)) {
            sent.update(|s| s.retain(|m| !(m.went && m.at.elapsed() > SENT_KEPT)));
        }
    }
}

/// What is only seen here is looked at this often: whether the page shows,
/// what was sent shows. The computer isn't asked.
const TICK: Duration = Duration::from_millis(300);

/// A conversation looked at ([`crate::follow::Following::talk`]); dropped,
/// no more.
struct Look {
    follow: crate::follow::Following,
    n: u64,
    heard: tokio::sync::mpsc::UnboundedReceiver<Heard>,
}

impl Look {
    fn begin(live: &Live, address: &str, cursor: Option<String>) -> Look {
        let (n, heard) = live.follow.talk(address.to_owned(), cursor);
        Look { follow: live.follow.clone(), n, heard }
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        self.follow.leave(self.n);
    }
}

/// Above the field while a message of yours is edited: which, and the
/// way out of it (what was written before, back).
fn edited(editing: Signal<Option<Editing>>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .pl(px(16.0))
        .pr(px(6.0))
        .py(px(6.0))
        .border_t(px(1.0))
        .border_color(theme::BORDER)
        .bg(theme::CHROME)
        .test_id("editing")
        .child(ui::glyph("pencil", 15.0, theme::ACCENT))
        .child(
            view()
                .flex_1()
                .child(text(t!("Editing your message")).text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(theme::ACCENT))
                .child(text(move || editing.with(|e| e.as_ref().map(|e| e.text.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default())).text_size(theme::CAPTION).text_color(theme::DIM).number_of_lines(1)),
        )
        .child(
            view()
                .w(px(36.0))
                .h(px(36.0))
                .rounded(px(18.0))
                .items_center()
                .justify_center()
                .map(ui::lit)
                .role(AccessibilityRole::Button)
                .label(t!("Cancel editing"))
                .test_id("unedit")
                .on_press(move || {
                    if let Some(e) = editing.get_untracked() {
                        ui::smoothly();
                        editing.set(None);
                        crate::terminal::rewrite(&e.before);
                    }
                })
                .child(ui::glyph("x", 16.0, theme::MUTED)),
        )
}

/// Pictures from the phone, put beside the agent at `address` on its
/// machine, their paths added to what is written (the agent reads them
/// from there); whether they are going.
pub fn attach(address: String) -> (Signal<bool>, crate::terminal::Act) {
    let busy = signal(false);
    // Its caller's: the field may be drawn again while they go.
    let owner = Owner::current();
    let go = Rc::new(move || {
        let address = address.clone();
        owner.run(|| spawn(async move {
            let mut request = nsh_core::picker::PickRequest::new(true, 4);
            // Larger says no more to a model, and takes longer to go.
            request.max_dimension = Some(DevicePixels(2048));
            let picked = pick_images(request).await;
            let Some(live) = crate::live::live() else { return };
            if picked.is_empty() {
                return;
            }
            put(live, address, busy, picked.iter().map(|f| (f.name.clone(), f.data.bytes().to_vec())).collect()).await;
        }));
    });
    (busy, go)
}

/// Files put beside the agent at `address` on its machine, their paths
/// added to what is written; `busy` while they go.
async fn put(live: Live, address: String, busy: Signal<bool>, files: Vec<(String, Vec<u8>)>) {
    busy.set(true);
    for (name, bytes) in files {
        let there = match live.there(machine_of(&live, &address)) {
            Ok(there) => there,
            Err(e) => {
                live.say(Note::error(t!("Picture not sent"), e));
                break;
            }
        };
        let address = address.clone();
        let bytes = Arc::new(bytes);
        let (sends, called) = (bytes.clone(), name.clone());
        match off(async move { transcript::put(&there, &address, &called, &sends).await }).await {
            Some(Ok(path)) => {
                crate::compose::keep(&path, &name, &bytes);
                crate::terminal::add_to_draft(&path);
            }
            Some(Err(e)) => {
                live.say(Note::error(t!("Picture not sent"), e));
                break;
            }
            None => break,
        }
    }
    busy.set(false);
}

/// On the desktop, what takes the pictures pasted or dropped.
fn takes_files(address: String, busy: Signal<bool>) -> crate::terminal::TakesFiles {
    let owner = Owner::current();
    Rc::new(move |files| {
        let address = address.clone();
        if let Some(live) = crate::live::live().filter(|_| !files.is_empty()) {
            owner.run(|| spawn(put(live, address, busy, files)));
        }
    })
}

/// Over the field: the commands (`/`) or the files (`@`)
/// that what is being typed may mean.
fn meant(live: &Live, address: &str, offered: Memo<Vec<&'static str>>) -> (impl IntoElement + use<>, crate::suggest::First) {
    use crate::suggest::{self, Meant};
    let typed = computed(|| suggest::at_end(&crate::terminal::words()).map(str::to_owned));
    let (world, whose) = (live.view, address.to_owned());
    let folder = move || world.with(|v| v.terminal(&whose).and_then(|t| t["folder"].as_str().map(str::to_owned)));
    let (files, reading) = suggest::under(live, machine_of(live, address), folder, computed(move || typed.with(Option::is_some)));
    let those = computed(move || {
        let commands = offered.get();
        if !commands.is_empty() {
            return commands.into_iter().map(|c| Meant { id: format!("cmd:{c}"), label: format!("/{c}"), about: about(c).into() }).collect();
        }
        typed.get().map(|t| files.with(|f| suggest::files(f, &t))).unwrap_or_default().into_iter().map(|p| Meant { id: format!("file:{p}"), label: p, about: String::new() }).collect::<Vec<_>>()
    });
    suggest::list(those, reading, |m| {
        let written = crate::terminal::words();
        crate::terminal::rewrite_words(&if m.label.starts_with('/') && m.id.starts_with("cmd:") { format!("{} ", m.label) } else { suggest::with_path(&written, &m.label) });
    })
}

/// Above the lines read: the way to those before them.
fn before(loading: Signal<bool>, earlier: Signal<u32>) -> impl IntoElement {
    view()
        .self_center()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(14.0))
        .h(px(32.0))
        .hit_slop(ui::reach(32.0))
        .rounded(px(16.0))
        .map(ui::lit)
        .role(AccessibilityRole::Button)
        .label(t!("Show earlier messages"))
        .disabled(move || loading.get())
        .on_press(move || {
            loading.set(true);
            earlier.update(|e| *e += 1);
        })
        .child(when(move || loading.get(), || ui::glyph("spinner", 13.0, theme::DIM).animate_spin()))
        .child(text(t!("Show earlier messages")).text_size(theme::FOOTNOTE).text_color(theme::ACCENT))
}

/// On the desktop, among the field's presses: down to the newest, with how
/// many came since.
fn newest(unseen: Signal<bool>, fresh: Memo<usize>, press: impl Fn() + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .h(px(26.0))
        .px(px(7.0))
        .rounded(px(13.0))
        .bg(move || if unseen.get() { ui::faint(theme::ACCENT)() } else { theme::now(theme::RAISED) })
        .map(ui::dims)
        .role(AccessibilityRole::Button)
        .label(move || if unseen.get() { t!("New messages").to_owned() } else { t!("Go to the newest").to_owned() })
        .test_id("jump")
        .on_press(press)
        .tooltip(ui::tip(t!("Go to the newest"), ""))
        .child(when(move || unseen.get() && fresh.get() > 0, move || text(move || fresh.get().to_string()).test_id("fresh").text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::ACCENT)))
        .child(ui::glyph("arrow-down", 14.0, theme::MUTED))
}

/// Over the list scrolled up: to the person's message before or after
/// (`yours`), and down to the newest, with how many came since.
fn jump(unseen: Signal<bool>, fresh: Memo<usize>, yours: Rc<dyn Fn(bool)>, press: impl Fn() + 'static) -> impl IntoElement {
    let ground = || view().bg(theme::POPOVER).border_1().border_color(theme::BORDER).rounded(px(20.0));
    let turn = |up: bool, label: &'static str, id: &str| {
        let yours = yours.clone();
        view()
            .w(px(38.0))
            .h(px(38.0))
            .items_center()
            .justify_center()
            .map(ui::dims)
            .role(AccessibilityRole::Button)
            .label(label)
            .test_id(id)
            .on_press(move || yours(up))
            .child(ui::glyph("chevron-down", 18.0, theme::MUTED).rotate(deg(if up { 180.0 } else { 0.0 })))
    };
    view()
        .absolute()
        .right(px(14.0))
        .bottom(px(12.0))
        .gap(px(8.0))
        .items_center()
        .pointer_events(PointerEvents::BoxNone)
        .child(ground().child(turn(true, t!("Your message before"), "yours-before")).child(turn(false, t!("Your message after"), "yours-after")))
        .child(
            ground()
                .w(px(40.0))
                .h(px(40.0))
                .items_center()
                .justify_center()
                .active(|s| s.scale(ui::PRESSED))
                .transition()
                .duration(ui::QUICK)
                .role(AccessibilityRole::Button)
                .label(move || if unseen.get() { t!("New messages").to_owned() } else { t!("Go to the newest").to_owned() })
                .test_id("jump")
                .on_press(press)
                .child(ui::glyph("arrow-down", 20.0, theme::FOREGROUND))
                .child(when(move || unseen.get(), move || {
                    view()
                        .absolute()
                        .top(px(-5.0))
                        .right(px(-5.0))
                        .min_w(px(if fresh.get_untracked() > 0 { 18.0 } else { 10.0 }))
                        .h(px(if fresh.get_untracked() > 0 { 18.0 } else { 10.0 }))
                        .px(px(if fresh.get_untracked() > 0 { 5.0 } else { 0.0 }))
                        .rounded(px(9.0))
                        .items_center()
                        .justify_center()
                        .bg(theme::ACCENT)
                        .pointer_events(PointerEvents::None)
                        .child(when(move || fresh.get() > 0, move || text(move || fresh.get().to_string()).test_id("fresh").text_size(theme::SMALL).font_weight(FontWeight::BOLD).text_color(theme::ACCENT_FOREGROUND)))
                })),
        )
}

/// No session to read: what of it, why, and the terminal instead.
fn missing(title: String, why: String) -> impl IntoElement {
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .px(px(32.0))
        .gap(px(12.0))
        .child(view().w(px(52.0)).h(px(52.0)).rounded(px(26.0)).bg(theme::RAISED).items_center().justify_center().child(ui::glyph("message-square-text", 22.0, theme::MUTED)))
        .child(text(title).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).text_center())
        .child(text(crate::i18n::tr_string(&why)).text_size(theme::CALLOUT).text_color(theme::MUTED).text_center().number_of_lines(4))
        .child(view().h(px(4.0)))
        .child(ui::ghost_button(t!("Show the terminal"), || talking().set(Talking(false))))
}

/// A row: the time, or what was said.
/// `link`: what a press on a link in it does.
fn item(i: ReadSignal<Item>, edit: Edit, link: Press, opened: Signal<HashSet<String>>, now: Now) -> impl IntoElement {
    match i.get_untracked() {
        Item::Time(_, at) => text(time_of(at)).self_center().pt(px(4.0)).text_size(theme::CAPTION).font_weight(FontWeight::MEDIUM).text_color(theme::DIM).into_element(),
        Item::Worked { key, .. } => worked(i, key, opened).into_element(),
        Item::Foot { .. } => dynamic(move || match i.get() {
            Item::Foot { files, calls, said, replies, .. } => foot(&files, calls, said, replies).into_element(),
            _ => view().into_element(),
        })
        .into_element(),
        Item::Said(_) | Item::Way(..) | Item::Steps { .. } => {
            let line = computed(move || match i.get() {
                Item::Said(l) | Item::Way(l, _) | Item::Steps { line: l, .. } => l,
                Item::Time(id, at) => Line { id, said: Said::Stopped, at },
                Item::Worked { key, .. } | Item::Foot { key, .. } => Line { id: key, said: Said::Stopped, at: 0 },
            });
            let way = computed(move || i.with(|i| matches!(i, Item::Way(..))));
            let sole = computed(move || i.with(|i| matches!(i, Item::Way(_, true))));
            let run = computed(move || i.with(|i| if let Item::Steps { ms, live, .. } = i { (*ms, *live) } else { (0, false) }));
            said(line, way, sole, run, edit, link, now).into_element()
        }
    }
}

/// A turn's way to its last words, folded: what was done, how long; a
/// tap opens it, or folds it again.
fn worked(i: ReadSignal<Item>, key: String, opened: Signal<HashSet<String>>) -> impl IntoElement {
    let said = move || match i.get() {
        // What it did; nothing, the words it said on the way.
        Item::Worked { did, words, .. } => match words {
            1 if did.is_empty() => t!("1 message").to_owned(),
            n if did.is_empty() && n > 0 => t!("{} messages", n),
            _ => steps::did_said(&did),
        },
        _ => String::new(),
    };
    let long = move || i.with(|i| if let Item::Worked { ms, .. } = i && *ms > 0 { worked_for(*ms) } else { String::new() });
    let stays = use_context::<Stays>();
    steps::heading(said, long, || false, || false, move || i.with(|i| matches!(i, Item::Worked { open: true, .. })), move || {
        in_place(&stays);
        let key = key.clone();
        opened.update(|o| {
            if !o.remove(&key) {
                o.insert(key);
            }
        });
    })
}

/// Under a turn done: what it changed in files, and once for all of it
/// the presses that copy its last words and quote them (what is selected
/// in one of its `replies`, instead), and when.
///
/// On the desktop its presses show by the pointer on the turn, as the
/// newest's do always: under each of many replies they are only noise.
fn foot(files: &[edits::Edit], calls: Vec<String>, said: Option<(u64, String)>, replies: Vec<String>) -> View {
    let pointed = use_context::<Pointed>().expect("a conversation");
    let whose = replies.clone();
    let shows = computed(move || !crate::desk::on() || [pointed.at.get(), pointed.last.get()].into_iter().flatten().any(|r| whose.contains(&r)));
    let mine = replies.last().cloned();
    let picked = use_context::<Picked>().expect("a conversation").0;
    let changed = (!files.is_empty()).then(|| changed::button(files, calls));
    let when = said.as_ref().map(|s| s.0).filter(|at| *at > 0).map(|at| text(time_of(at)).text_size(theme::CAPTION).text_color(theme::DIM));
    let presses = said.map(|(at, words)| {
        let (quoted_words, replies) = (words.clone(), replies.clone());
        view()
            .flex_row()
            .items_center()
            .gap(px(if crate::desk::on() { 4.0 } else { 12.0 }))
            .child(under_reply(t!("Copy the reply"), "copy-reply", "copy", move || {
                drop(set_clipboard_text(words.clone()));
                if let Some(live) = crate::live::live() {
                    live.say(Note::info(t!("Copied"), t!("The reply is on the clipboard.")));
                }
            }))
            .child(under_reply(t!("Quote the reply"), "quote-reply", "text-quote", move || {
                if picked.with_untracked(|p| p.as_ref().is_some_and(|p| replies.contains(&p.row))) {
                    quote_picked(picked);
                } else {
                    crate::terminal::quote(&quoted(&quoted_words, (at > 0).then(|| time_of(at))));
                }
            }))
    });
    view().flex_row().items_center().gap(px(12.0)).mt(px(-6.0)).child(view().flex_1().flex_row().children(changed))
        .children(presses.map(|p| p.opacity(move || if shows.get() { 1.0_f32 } else { 0.0 }).transition_opacity().duration(ui::QUICK)))
        .children(when)
        .map(|v| pointed.on(v, mine))
}

/// The reply the pointer is on, and the newest.
#[derive(Clone, Copy)]
struct Pointed {
    at: Signal<Option<String>>,
    last: Memo<Option<String>>,
}

impl Pointed {
    /// `v` is of reply `row`.
    fn on(self, v: View, row: Option<String>) -> View {
        let Some(row) = row.filter(|_| crate::desk::on()) else { return v };
        let left = row.clone();
        v.on_mouse_enter(move |_: &MouseEvent| self.at.set(Some(row.clone()))).on_mouse_leave(move |_: &MouseEvent| {
            if self.at.with_untracked(|a| a.as_ref() == Some(&left)) {
                self.at.set(None);
            }
        })
    }
}

/// Words another agent sent it through hc: a line, who from (its name and
/// program's icon, as the core lists it: by its address, or by its name
/// once that terminal is gone) and how they begin; pressed, all of them.
fn told(from: String, link: Press, words: impl Fn() -> String + Clone + 'static) -> View {
    let (address, named) = from.split_once(char::is_whitespace).map_or((from.clone(), String::new()), |(a, n)| (a.to_owned(), n.trim().to_owned()));
    let record = crate::live::live().and_then(|l| {
        l.view.with_untracked(|v| v.terminal(&address).or_else(|| v.terminals.iter().find(|t| !named.is_empty() && t["name"] == named.as_str())).cloned())
    });
    let name = Some(named)
        .filter(|n| !n.is_empty())
        .or_else(|| record.as_ref().and_then(|r| r["name"].as_str().filter(|n| !n.is_empty()).map(str::to_owned)))
        .or_else(|| record.as_ref().and_then(|r| r["program"]["name"].as_str().map(str::to_owned)))
        .unwrap_or(address);
    let program = record.map(|r| r["program"].clone()).filter(|p| p["icon"].is_string());
    let open = signal(false);
    let scale = use_context::<Prefs>().expect("prefs").text;
    let (held, begins, all) = (words.clone(), words.clone(), words.clone());
    let stays = use_context::<Stays>();
    view()
        .rounded(px(10.0))
        .bg(theme::RAISED)
        .overflow_hidden()
        .test_id("told")
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(12.0))
                .h(px(36.0))
                .map(ui::lit)
                .role(AccessibilityRole::Button)
                .label({
                    let name = name.clone();
                    move || format!("{}: {}", t!("From {}", name), words())
                })
                .accessibility_state(move || AccessibilityState { expanded: Some(open.get()), ..Default::default() })
                .on_press(move || {
                    in_place(&stays);
                    open.update(|o| *o = !*o);
                })
                .map(|v| crate::posts::copies(v, held))
                // Its icon when the core still knows its program.
                .child(match program {
                    Some(p) => ui::program_icon(move || p.clone(), 13.0).into_element(),
                    None => ui::glyph("message-square-text", 13.0, theme::DIM).into_element(),
                })
                .child(text(name).flex_shrink(0.0).max_w(percentage(0.5)).text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
                .child(text(move || if open.get() { String::new() } else { begins().lines().map(plain).find(|l| !l.is_empty()).unwrap_or_default() }).flex_1().text_size(theme::FOOTNOTE).text_color(theme::MUTED).number_of_lines(1))
                .child(ui::chevron(move || open.get(), 13.0)),
        )
        .child(when(move || open.get(), move || {
            let (link, all) = (link.clone(), all.clone());
            view().px(px(12.0)).pt(px(2.0)).pb(px(10.0)).test_id("told-all").selectable(true).child(
                text_view()
                    .document(move || Some(crate::pieces::parsed(&all()).0))
                    .on_link_press(move |e: &TextViewLinkPressEvent| link(e))
                    .text_size(crate::zoom::of(theme::CALLOUT, scale))
                    .line_height(crate::zoom::of(px(21.0), scale))
                    .text_color(theme::FOREGROUND),
            )
        }))
}

/// Beside the field's buttons: the model (Pi's as its status line says,
/// with how hard it thinks; else as its session does), pressed to choose
/// another where it can be (`changes`), and the tokens its context holds,
/// as its last answer said.
fn status_line(address: String, pi: Signal<Option<transcript::Footer>>, context: Signal<Option<transcript::Context>>, switched: Signal<Option<(String, Option<String>)>>, changes: Memo<bool>, change: Rc<dyn Fn(ElementRef)>) -> impl IntoElement {
    let from = element_ref();
    let going = computed(move || crate::models::switching(&address));
    let model = move || {
        if let Some(to) = going.get() {
            return to;
        }
        let on_screen = pi.with(|p| p.as_ref().map(|f| [Some(f.model.clone()), f.thinking.clone()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")));
        let said = context.with(|c| c.as_ref().and_then(|c| c.model.clone()));
        let since = switched.get().filter(|(_, was)| *was == said).map(|s| s.0);
        on_screen.filter(|m| !m.is_empty()).or(since).or_else(|| context.with(|c| c.as_ref().and_then(|c| c.model.clone()))).map(|m| crate::models::said(&m)).unwrap_or_default()
    };
    let tokens = move || context.with(|c| c.as_ref().and_then(|c| c.tokens));
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .test_id("context")
        .child(
            view()
                .element_ref(&from)
                .flex_shrink(1.0)
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .h(px(if crate::desk::on() { 26.0 } else { 30.0 }))
                .px(px(if crate::desk::on() { 7.0 } else { 0.0 }))
                .rounded(px(7.0))
                .hit_slop(ui::reach(30.0))
                .map(|v| if crate::desk::on() { ui::lit(v) } else { ui::dims(v) })
                .role(AccessibilityRole::Button)
                .label(move || if model().is_empty() { t!("Choose a model").to_owned() } else { t!("Model {}, change it", model()) })
                .test_id("model")
                .disabled(move || !changes.get() || going.with(Option::is_some))
                .on_press(move || change(from))
                // Codex and agy say which only with their first answer.
                .child(text(move || Some(model()).filter(|m| !m.is_empty() || !changes.get()).unwrap_or_else(|| t!("Choose a model").into())).flex_shrink(1.0).text_size(theme::CAPTION).text_color(theme::MUTED).number_of_lines(1))
                .child(when(move || changes.get() && going.with(Option::is_none), || ui::glyph("chevron-down", 11.0, theme::DIM)))
                .child(when(move || going.with(Option::is_some), || ui::glyph("spinner", 11.0, theme::DIM).animate_spin())),
        )
        .child(view().flex_1())
        .child(when(move || tokens().is_some(), move || {
            text(move || in_short(tokens().unwrap_or(0)))
                .role(AccessibilityRole::Text)
                .tooltip(ui::tip(move || t!("{} tokens in its context", grouped(tokens().unwrap_or(0))), ""))
                .label(move || t!("{} tokens in its context", grouped(tokens().unwrap_or(0))))
                .test_id("tokens")
                .text_size(theme::CAPTION)
                .text_color(theme::DIM)
        }))
}

/// A count as read at a glance: `217K`, `1.2M`.
fn in_short(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{}K", n / 1000),
        _ => format!("{}.{}M", n / 1_000_000, n / 100_000 % 10),
    }
}

/// A count with its thousands apart: `131,419`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// One thing said.
#[allow(clippy::too_many_arguments)]
fn said(l: Memo<Line>, way: Memo<bool>, sole: Memo<bool>, run: Memo<(u64, bool)>, edit: Edit, link: Press, now: Now) -> impl IntoElement {
    let kind = computed(move || l.with(|l| std::mem::discriminant(&l.said)));
    dynamic(move || {
        let _ = kind.get();
        match l.with_untracked(|l| l.said.clone()) {
            Said::You { text, .. } => {
                if let Some(shown) = crate::posts::shown(&text, l.with_untracked(|l| l.at), &link) {
                    return shown.into_element();
                }
                let Edit { can, act } = edit.clone();
                let edit = move |text| act(l.with_untracked(|l| l.id.clone()), text);
                you(move || l.with(|l| match &l.said { Said::You { text, .. } => text.clone(), _ => String::new() }), move || l.with(|l| match &l.said { Said::You { images, .. } => *images, _ => 0 }), can, edit).into_element()
            }
            Said::Reply(_) => reply(l, way, link.clone()).into_element(),
            Said::Tools(_) => {
                let calls = computed(move || l.with(|l| match &l.said { Said::Tools(calls) => calls.clone(), _ => Vec::new() }));
                let live = computed(move || run.get().1);
                let asked = computed(move || l.with(|l| answered(&l.said).cloned()));
                dynamic(move || match way.get() {
                    // Asked now, it is on its card.
                    _ if live.get() && !now.at_work.get() && l.with(|l| matches!(&l.said, Said::Tools(c) if c.iter().all(|c| !c.asks.is_empty()))) && asked.with(Option::is_none) => view().into_element(),
                    _ if asked.with(Option::is_some) => view().children(asked.with(|c| c.as_ref().map(crate::question::answered))).into_element(),
                    true => view().pl(px(20.0)).child(steps::beside(GAP)).child(steps::list(calls, sole.get_untracked())).into_element(),
                    false => steps::run(calls, move || run.get().0, live, now.began, now.at_work).into_element(),
                })
                .into_element()
            }
            Said::Told { from: Some(from), .. } => told(from, link.clone(), move || l.with(|l| match &l.said { Said::Told { text, .. } => text.clone(), _ => String::new() })).into_element(),
            // hc's own news (one it started ended): a quiet line.
            Said::Told { from: None, text: news } => text(news)
                .self_center()
                .px(px(24.0))
                .text_size(theme::CAPTION)
                .font_family(theme::MONO)
                .text_color(theme::DIM)
                .text_center()
                .number_of_lines(2)
                .into_element(),
            Said::Compacted => view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(view().flex_1().h(px(1.0)).bg(theme::BORDER))
                .child(text(t!("Earlier context summed up")).text_size(theme::CAPTION).text_color(theme::DIM))
                .child(view().flex_1().h(px(1.0)).bg(theme::BORDER))
                .into_element(),
            Said::Failed(why) => view()
                .flex_row()
                .gap(px(8.0))
                .child(ui::glyph("x", 14.0, theme::BLOCKED).mt(px(2.0)))
                .child(text(t!("Failed: {}", why)).flex_1().text_size(theme::FOOTNOTE).text_color(theme::BLOCKED).number_of_lines(3))
                .into_element(),
            Said::Stopped => text(t!("Stopped")).text_size(theme::FOOTNOTE).text_color(theme::DIM).into_element(),
            Said::Changed(change) => text(match change {
                Change::Name(name) => t!("Named “{}”", name),
                Change::Model(model) => t!("Model: {}", model),
                Change::Thinking(level) => t!("Thinking: {}", level),
            })
            .self_center()
            .text_size(theme::CAPTION)
            .text_color(theme::DIM)
            .into_element(),
        }
    })
}

/// The agent's words, as they read (some selected by holding them);
/// quieter on the `way` to its last.
fn reply(l: Memo<Line>, way: Memo<bool>, link: Press) -> impl IntoElement {
    let scale = use_context::<Prefs>().expect("prefs").text;
    let picked = use_context::<Picked>().expect("a conversation").0;
    // Gone with its words selected, nothing says they no longer are.
    cleanup(move || {
        let row = l.with_untracked(|l| l.id.clone());
        if picked.with_untracked(|p| p.as_ref().is_some_and(|p| p.row == row)) {
            picked.set(None);
        }
    });
    let pieces = computed(move || l.with(|l| match &l.said { Said::Reply(words) => crate::pieces::of(words), _ => Vec::new() }));
    let laid = use_context::<PieceLaid>();
    let sought = use_context::<Sought>();
    let piece = move |i: usize| {
        let (link, laid) = (link.clone(), laid.clone());
        let this = computed(move || pieces.with(|p| p.get(i).cloned()));
        let lit = computed(move || {
            let words = sought.map(|s| s.0.get()).unwrap_or_default();
            if words.trim().is_empty() {
                return Vec::new();
            }
            let said = this.with(|p| p.as_ref().map(crate::pieces::Piece::says).unwrap_or_default());
            places(&said, &words).into_iter().map(|(from, to)| TextViewRange::new(from, to)).collect()
        });
        view()
            .mt(move || px(if i == 0 { 0.0 } else { this.with(|p| p.as_ref().map_or(0.0, crate::pieces::Piece::over)) * scale.get() }))
            .on_layout(move |b: &Bounds<Points>| if let Some(laid) = &laid {
                (laid.0)(&l.with_untracked(|l| l.id.clone()), i, b);
            })
            .child(
                text_view()
                    .markdown(move || this.with(|p| p.as_ref().and_then(crate::pieces::Piece::markdown)))
                    .document(move || this.with(|p| p.as_ref().and_then(crate::pieces::Piece::document)))
                    .search_matches(move || lit.get())
                    .on_link_press(move |e: &TextViewLinkPressEvent| link(e))
                    .code_block_actions(vec![TextViewCodeAction { id: "copy".into(), label: Some(t!("Copy").into()) }])
                    .text_size(crate::zoom::of(theme::ROW, scale))
                    .line_height(crate::zoom::of(px(23.0), scale))
                    .text_color(move || theme::now(if way.get() { theme::MUTED } else { theme::FOREGROUND })),
            )
    };
    // Where what is selected in it is, once it is: the press that quotes it
    // is over that, and goes with it as the page scrolls.
    let chosen = signal(None::<Bounds<Points>>);
    let ours = computed(move || picked.with(|p| p.as_ref().is_some_and(|p| !p.out && l.with(|l| l.id == p.row))));
    view()
        .style_when(move || way.get(), |s| s.pl(px(20.0)))
        .map(|v| use_context::<Pointed>().expect("a conversation").on(v, Some(l.with_untracked(|l| l.id.clone()))))
        .child(when(move || way.get(), || steps::beside(GAP)))
        .child(
            view()
                .gap(px(crate::pieces::GAP))
                .selectable(true)
                .on_text_selection_change(move |e: &TextSelectionEvent| {
                    let (row, at) = l.with_untracked(|l| (l.id.clone(), l.at));
                    pick(picked, row, at, &e.text);
                    chosen.set(e.bounds.filter(|_| !e.dragging && !e.text.trim().is_empty()));
                })
                .child(each(move || (0..pieces.with(Vec::len)).collect::<Vec<_>>(), |i| *i, move |i, _| piece(i.get_untracked())))
                .child(when(move || crate::desk::on() && ours.get() && chosen.with(Option::is_some), move || ui::by_words(chosen, "quote-part", move || quote_picked(picked)))),
        )
}

/// A small press under a reply.
fn under_reply(label: &str, id: &str, glyph: &str, act: impl Fn() + 'static) -> View {
    view()
        .w(px(28.0))
        .h(px(28.0))
        .hit_slop(ui::reach(28.0))
        .rounded(px(14.0))
        .items_center()
        .justify_center()
        .map(ui::lit)
        .role(AccessibilityRole::Button)
        .label(label.to_owned())
        .tooltip(ui::tip(label.to_owned(), ""))
        .test_id(id)
        .on_press(act)
        .child(ui::glyph(glyph, 14.0, if crate::desk::on() { theme::DIM } else { theme::MUTED }))
}

/// A reply's first sentence, as plain words, this long at most.
const QUOTED: usize = 40;

/// What was selected in it, chosen by hand: longer.
const PART: usize = 200;

/// A tap puts a selection out, the one that quotes it too, before it is
/// a press: it counts as selected this long after.
const PUT_OUT: Duration = Duration::from_millis(400);

/// The words selected in a reply: in which row, said when.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    row: String,
    at: u64,
    words: String,
    /// Put out: gone in a moment.
    out: bool,
}

/// What is selected in the conversation, one part at most.
#[derive(Clone, Copy)]
struct Picked(Signal<Option<Part>>);

/// `words` are selected in `row` now; none, no longer.
fn pick(picked: Signal<Option<Part>>, row: String, at: u64, words: &str) {
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if !words.is_empty() {
        picked.set(Some(Part { row, at, words, out: false }));
        return;
    }
    // Another reply's, selected since, stays.
    if !picked.with_untracked(|p| p.as_ref().is_some_and(|p| p.row == row)) {
        return;
    }
    picked.update(|p| if let Some(p) = p { p.out = true });
    set_timeout(PUT_OUT, move || {
        if picked.with_untracked(|p| p.as_ref().is_some_and(|p| p.out)) {
            picked.set(None);
        }
    });
}

/// Quotes what is selected in what is written.
fn quote_picked(picked: Signal<Option<Part>>) {
    if let Some(p) = picked.get_untracked() {
        crate::terminal::quote(&re(&cut(&p.words.replace('"', "'"), PART), (p.at > 0).then(|| time_of(p.at))));
        picked.set(None);
    }
}

/// On a phone, over the field while words are selected: which, and the
/// press that quotes them. Not by them, where the phone's handles take the
/// touch.
fn quote_part(picked: Signal<Option<Part>>) -> impl IntoElement {
    let words = stored(String::new());
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(36.0))
        .px(px(20.0))
        .hit_slop(ui::reach(36.0))
        .map(ui::dims)
        .role(AccessibilityRole::Button)
        .label(t!("Quote the selected words"))
        .test_id("quote-part")
        .on_press(move || quote_picked(picked))
        .child(ui::glyph("text-quote", 14.0, theme::MUTED))
        // (As it goes, what it said.)
        .child(
            text(move || {
                if let Some(w) = picked.with(|p| p.as_ref().map(|p| p.words.clone())) {
                    words.replace(w);
                }
                words.get()
            })
            .flex_1()
            .text_size(theme::FOOTNOTE)
            .text_color(theme::MUTED)
            .number_of_lines(1),
        )
        .child(text(t!("Quote")).text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
}

/// What says which reply the person's words are about: when it was said
/// and its first sentence (`Re [14:05] "…"`), as Loomr quotes.
fn quoted(words: &str, when: Option<String>) -> String {
    re(&first_sentence(words), when)
}

fn re(said: &str, when: Option<String>) -> String {
    match when {
        Some(when) => format!("Re [{when}] \"{said}\""),
        None => format!("Re \"{said}\""),
    }
}

/// `words`, at most `most` characters.
pub(crate) fn cut(words: &str, most: usize) -> String {
    match words.char_indices().nth(most - 1) {
        Some((at, _)) if words.chars().count() > most => format!("{}…", words[..at].trim_end_matches([' ', ',', '，', '、', ';', '；', ':', '：', '-'])),
        _ => words.to_owned(),
    }
}

/// The first sentence of Markdown `words` with words in it, as plain
/// text (no code, marks, links' addresses or tables' rules), cut short at
/// [`QUOTED`].
fn first_sentence(words: &str) -> String {
    let mut fenced = false;
    for line in words.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let plain = plain(t);
        if !plain.chars().any(char::is_alphanumeric) {
            continue;
        }
        let end = plain.char_indices().find(|&(i, c)| matches!(c, '。' | '！' | '？' | '!' | '?') || c == '.' && plain[i + 1..].chars().next().is_none_or(char::is_whitespace));
        let sentence = match end {
            Some((i, _)) if plain[..i].chars().any(char::is_alphanumeric) => &plain[..i],
            _ => plain.as_str(),
        };
        let sentence = sentence.replace('"', "'");
        return cut(&sentence, QUOTED);
    }
    String::new()
}

/// A Markdown line as plain words: its quote, heading or list mark, the
/// addresses of its links and pictures, and its emphasis taken out.
fn plain(line: &str) -> String {
    let mut s = line.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
    s = s.trim_start_matches('#').trim_start();
    for mark in ["- [ ] ", "- [x] ", "- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(mark) {
            s = rest;
            break;
        }
    }
    if let Some((n, rest)) = s.split_once(['.', ')'])
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
        && rest.starts_with(' ')
    {
        s = rest;
    }
    // [text](address) and ![text](address): the text.
    let mut out = String::new();
    let mut rest = s.trim_matches('|');
    while let Some(open) = rest.find('[') {
        let (before, after) = rest.split_at(open);
        out.push_str(before.strip_suffix('!').unwrap_or(before));
        match after[1..].split_once("](").and_then(|(text, more)| Some((text, more.split_once(')')?.1))) {
            Some((text, more)) if !text.contains('[') => {
                out.push_str(text);
                rest = more;
            }
            _ => {
                out.push('[');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    let out = out.replace("**", "").replace("__", "").replace("~~", "").replace('`', "");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The person's words, on the right in a bubble; held, edited (Pi goes
/// back to before them), copied, or put in the field again.
fn you(words: impl Fn() -> String + Copy + 'static, images: impl Fn() -> usize + 'static, can: Memo<bool>, edit: impl Fn(String) + Clone + 'static) -> View {
    let held = words;
    view().flex_row().justify_end().pl(px(48.0)).child(
        bubble(words, images)
            .map(ui::dims)
            .role(AccessibilityRole::Button)
            .map(|v| crate::pick::holds(v, move || {
                let (words, edit) = (held(), edit.clone());
                spawn(async move {
                    use crate::pick::{self, Item};
                    let mut items = vec![Item::glyph("copy", t!("Copy"), "copy"), Item::glyph("again", t!("Write it again"), "corner-down-left")];
                    if !words.trim().is_empty() && !crate::phrases::all().iter().any(|p| p == words.trim()) {
                        items.push(Item::glyph("phrase", t!("Save as a phrase"), "message-square-text"));
                    }
                    if can.get_untracked() && !words.trim().is_empty() {
                        items.insert(0, Item::glyph("edit", t!("Edit"), "pencil"));
                    }
                    match pick::held(t!("Your message"), items).await.as_deref() {
                        Some("edit") => edit(words),
                        Some("copy") => {
                            drop(set_clipboard_text(words));
                            if let Some(live) = crate::live::live() {
                                live.say(Note::info(t!("Copied"), t!("The message is on the clipboard.")));
                            }
                        }
                        Some("again") => crate::terminal::add_to_draft(&words),
                        Some("phrase") => crate::phrases::save(&words),
                        _ => {}
                    }
                });
            })),
    )
}

/// The person's words: what they quote over them, pictures by name.
pub(crate) fn bubble(words: impl Fn() -> String + 'static, images: impl Fn() -> usize + 'static) -> View {
    use crate::compose::{quoted_words, Parts};
    let scale = use_context::<Prefs>().expect("prefs").text;
    let (parts, pictures) = (computed(move || Parts::of(&words())), computed(images));
    let link = use_context::<Links>();
    let chip = move |name: String, path: Option<String>| {
        let to = path.zip(link.clone());
        view()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .h(px(26.0))
            .px(px(9.0))
            .rounded(px(8.0))
            .bg(theme::HOVER)
            .map(ui::dims)
            .role(AccessibilityRole::Button)
            .label(name.clone())
            .disabled(to.is_none())
            .on_press(move || {
                if let Some((path, link)) = &to {
                    let mut e = TextViewLinkPressEvent::default();
                    e.url = path.clone().into();
                    (link.0)(&e);
                }
            })
            .child(ui::glyph("image", 13.0, theme::MUTED))
            .child(text(name).text_size(theme::CAPTION).text_color(theme::MUTED).number_of_lines(1))
    };
    view()
        .flex_shrink(1.0)
        .gap(px(6.0))
        .px(px(14.0))
        .py(px(9.0))
        .rounded(px(18.0))
        .bg(theme::RAISED)
        .child(when(move || parts.with(|p| !p.quotes.is_empty()), move || dynamic(move || parts.with(|p| {
            p.quotes.iter().fold(view().gap(px(4.0)), |v, q| {
                v.child(view().pl(px(9.0)).border_l(px(2.0)).border_color(theme::ACCENT).child(text(quoted_words(q)).text_size(theme::FOOTNOTE).text_color(theme::MUTED).number_of_lines(3)))
            })
        }))))
        .child(when(move || pictures.get() > 0 || parts.with(|p| !p.pictures.is_empty()), move || {
            let chip = chip.clone();
            dynamic(move || {
            let (n, chip) = (pictures.get(), chip.clone());
            let named = parts.with(|p| p.pictures.clone());
            let row = named.iter().fold(view().flex_row().flex_wrap().gap(px(6.0)), |v, p| v.child(chip(p.rsplit('/').next().unwrap_or(p).to_owned(), Some(p.clone()))));
            if n > named.len() { row.child(chip(t!("{} images", n - named.len()), None)) } else { row }
            })
        }))
        .child(when(move || parts.with(|p| !p.words.trim().is_empty()), move || {
            text(move || parts.with(|p| p.words.trim().to_owned())).text_size(crate::zoom::of(theme::ROW, scale)).line_height(crate::zoom::of(px(21.0), scale)).text_color(theme::FOREGROUND)
        }))
}

/// A message sent, not in the session yet: quieter, saying how it goes.
fn waiting(m: ReadSignal<Sent>, working: Memo<bool>) -> impl IntoElement {
    // A command: a line of its own, quiet.
    if m.with_untracked(|m| m.command) {
        return text(move || m.with(|m| format!("{} · {}", m.text.trim(), if m.went { t!("Sent") } else { t!("Sending…") })))
            .self_center()
            .text_size(theme::CAPTION)
            .font_family(theme::MONO)
            .text_color(theme::DIM)
            .into_element();
    }
    view()
        .items_end()
        .pl(px(48.0))
        .gap(px(4.0))
        .child(bubble(move || m.with(|m| m.text.clone()), || 0).opacity(0.6))
        .child(
            text(move || match (m.with(|m| m.went), working.get()) {
                (false, _) if m.with(|m| m.back) => t!("Going back to before it…").to_owned(),
                (false, _) => t!("Sending…").to_owned(),
                (true, true) => t!("Queued: it reads it once this step is done").to_owned(),
                (true, false) => t!("Sent").to_owned(),
            })
            .pr(px(6.0))
            .text_size(theme::CAPTION)
            .text_color(theme::DIM),
        )
        .into_element()
}

/// A message that goes later: why not yet, and a press to have its words
/// back in the field.
fn for_later(m: ReadSignal<Later>, world: Signal<Arc<herdc_engine::View>>, status: Memo<&'static str>) -> impl IntoElement {
    let n = m.with_untracked(|m| m.n);
    let held = move || m.with(|m| matches!(m.state, State::Held(_)));
    let how = move || match m.with(|m| m.state.clone()) {
        State::Going => t!("Sending…").to_owned(),
        State::Held(why) => crate::later::said(&why),
        State::Waiting if !world.with(|v| v.connected()) => t!("Goes once connected").to_owned(),
        State::Waiting if status.get() == "blocked" => t!("Goes once its question is answered").to_owned(),
        State::Waiting => t!("Waiting to go").to_owned(),
    };
    view()
        .items_end()
        .pl(px(48.0))
        .gap(px(4.0))
        .test_id("later")
        .child(bubble(move || m.with(|m| m.text.clone()), || 0).opacity(0.6))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .pr(px(6.0))
                .child(text(how).flex_shrink(1.0).text_size(theme::CAPTION).text_color(move || if held() { theme::now(theme::BLOCKED) } else { theme::now(theme::DIM) }))
                .child(when(move || m.with(|m| m.state != State::Going), move || {
                    text(t!("Take back"))
                        .text_size(theme::CAPTION)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::ACCENT)
                        .hit_slop(ui::reach(16.0))
                        .role(AccessibilityRole::Button)
                        .test_id("take-back")
                        .on_press(move || {
                            if let Some(words) = crate::later::take_back(n) {
                                ui::smoothly();
                                crate::terminal::unsent(&words);
                            }
                        })
                })),
        )
}

impl Asked {
    /// How `calls` are asked for whole, as the conversation was.
    pub fn whole(&self, calls: &[String]) -> Option<Vec<String>> {
        self.0.borrow().clone().map(|mut argv| {
            argv.extend(calls.iter().flat_map(|c| ["--call".to_owned(), c.clone()]));
            argv
        })
    }
}

/// Its screen is read for what it writes this often at most.
const WRITES: Duration = Duration::from_millis(100);

/// What it wrote last, its turn over and nothing of it come in its session,
/// goes after this.
const LEFT: Duration = Duration::from_secs(3);

/// What it is writing, as it will read once written; its thinking until
/// then, quietly.
fn written(writes: Signal<Writing>, link: Press) -> impl IntoElement {
    let l = computed(move || Line { id: "going".into(), said: Said::Reply(writes.with(|w| w.words.clone())), at: 0 });
    let thinks = move || text(move || writes.with(|w| w.thinks.clone())).text_size(theme::FOOTNOTE).line_height(px(20.0)).text_color(theme::MUTED);
    view()
        .test_id("going")
        .child(when(move || writes.with(|w| !w.words.is_empty()), move || reply(l, computed(|| false), link.clone())))
        .child(when(move || writes.with(|w| w.words.is_empty()), thinks))
}

/// How the agent is now, under what it said: working (on what), or
/// asking something in its terminal: the question, as it shows there,
/// with the keys to answer it.
///
/// A page over it (`covered`), nothing: no clock ticking, no terminal attached for
/// a question nobody sees.
#[allow(clippy::too_many_arguments)]
fn state(live: Live, address: String, status: Memo<&'static str>, steps_on: Memo<bool>, began: Memo<u64>, (seen, writes): (Signal<Option<Arc<Snapshot>>>, Signal<Writing>), asks: Memo<Vec<Question>>, name: String, answering: Stored<Option<Rc<Viewer>>>, covered: Memo<bool>) -> impl IntoElement {
    dynamic(move || {
        // A screen seen before says nothing of what it writes from now on.
        seen.set(None);
        match if covered.get() { "" } else { status.get() } {
            "working" => {
                answering.replace(None);
                // How long this turn has gone, by the second.
                let now = signal(now_ms());
                set_interval(Duration::from_secs(1), move || {
                    if crate::desk::in_sight() {
                        now.set(now_ms());
                    }
                });
                let working = move || match began.get() {
                    at if at > 0 && now.get() > at => t!("Working · {}", clock(now.get() - at)),
                    _ => t!("Working…").to_owned(),
                };
                // Its steps, going on, say so themselves.
                let row = move || {
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(ui::glyph("spinner", 13.0, theme::WORKING).animate_spin())
                        .child(text(working).text_size(theme::FOOTNOTE).text_color(theme::MUTED))
                };
                let viewer = crate::terminal::glance(&live.engine, &address);
                spawn(async move {
                    let mut changes = viewer.changes();
                    while changes.changed().await.is_ok() {
                        changes.borrow_and_update();
                        if viewer.info().attached {
                            seen.set(Some(Arc::new(viewer.last_lines())));
                        }
                        off(tokio::time::sleep(WRITES)).await;
                    }
                });
                when(move || !steps_on.get(), row).into_element()
            }
            "blocked" => {
                let (asked, viewer, screen) = crate::terminal::question(live.engine.clone(), &address);
                let shows = computed(move || asks.with(|a| screen.with(|s| crate::asked::now(s, a))).then(|| asks.get()));
                answering.replace(Some(viewer.clone()));
                let row = { let viewer = viewer.clone(); move || crate::terminal::key_row(viewer.clone()) };
                view()
                    .rounded(px(16.0))
                    .bg(theme::POPOVER)
                    .border_1()
                    .border_color(theme::INPUT)
                    .shadow_sm()
                    .overflow_hidden()
                    .test_id("asked")
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .h(px(40.0))
                            .pl(px(14.0))
                            .pr(px(6.0))
                            .border_b(px(1.0))
                            .border_color(theme::BORDER)
                            .child(view().w(px(8.0)).h(px(8.0)).rounded(px(4.0)).bg(theme::WORKING))
                            .child(text(t!("{} is asking", name.clone())).flex_1().text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
                            .child(
                                view()
                                    .px(px(8.0))
                                    .h(px(30.0))
                                    .hit_slop(ui::reach(30.0))
                                    .justify_center()
                                    .rounded(px(8.0))
                                    .map(ui::lit)
                                    .role(AccessibilityRole::Button)
                                    .on_press(|| {
                                        ui::smoothly();
                                        talking().set(Talking(false));
                                    })
                                    .child(text(t!("Open the terminal")).text_size(theme::FOOTNOTE).text_color(theme::MUTED)),
                            ),
                    )
                    .child({
                        let (live, address) = (live.clone(), address.clone());
                        let viewer = viewer.clone();
                        dynamic(move || match shows.get() {
                            Some(asks) => crate::question::card(live.clone(), address.clone(), viewer.clone(), asks).into_element(),
                            None => view()
                                .gap(px(10.0))
                                .p(px(12.0))
                                .child(asked())
                                .child(row())
                                .child(text(t!("The keys go to its terminal; what you write below answers there too.")).text_size(theme::CAPTION).text_color(theme::MUTED))
                                .into_element(),
                        })
                    })
                    .into_element()
            }
            _ => {
                answering.replace(None);
                set_timeout(LEFT, move || writes.set(Writing::default()));
                view().into_element()
            }
        }
    })
}

/// When something was said, in the phone's time: the time today,
/// yesterday's said so, the date before that.
pub(crate) fn time_of(at: u64) -> String {
    let local = |ms: u64| {
        let s = (ms / 1000) as i64;
        s + utc_offset(s)
    };
    let (then, now) = (local(at), local(now_ms()));
    let (day, today) = (then.div_euclid(86_400), now.div_euclid(86_400));
    let clock = format!("{:02}:{:02}", then.rem_euclid(86_400) / 3600, then.rem_euclid(3600) / 60);
    match today - day {
        0 => clock,
        1 => t!("Yesterday {}", clock),
        _ => {
            let (_, month, date) = civil(day);
            t!("{}/{} {}", month, date, clock)
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// The year, month and day of a day since 1970-01-01 (Howard Hinnant's).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let date = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, date)
}

/// The phone's (or the Mac's) offset from UTC at `secs`, in seconds (its
/// time zone, as the system keeps it).
#[cfg(unix)]
fn utc_offset(secs: i64) -> i64 {
    let at = secs as libc::time_t;
    // SAFETY: `localtime_r` writes only into `tm`, which outlives the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&at, &mut tm) }.is_null() { 0 } else { tm.tm_gmtoff as i64 }
}

#[cfg(not(unix))]
fn utc_offset(_: i64) -> i64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_looked_for_are_lit_where_they_are() {
        assert_eq!(super::places("Banana, 和 BANANA", "banana"), [(0, 6), (10, 16)]);
        assert_eq!(super::places("🍌 香蕉香蕉", " 香蕉 "), [(3, 5), (5, 7)], "in UTF-16 units");
        assert!(super::places("anything", "  ").is_empty());
    }

    #[test]
    fn a_reply_is_quoted_by_its_first_sentence_in_plain_words() {
        assert_eq!(quoted("改好了。测试都过了。", Some("14:05".into())), "Re [14:05] \"改好了\"");
        assert_eq!(quoted("Done. Tests pass.", None), "Re \"Done\"");
        assert_eq!(first_sentence("## **结论**：可以合并\n\n细节……"), "结论：可以合并");
        assert_eq!(first_sentence("```sh\nls -la\n```\n---\n- 看 [文档](https://example.com/a) 里的 `foo` 一节"), "看 文档 里的 foo 一节", "code, rules, list marks, addresses, backticks out");
        assert_eq!(first_sentence("| a | b |\n|---|---|"), "a | b");
        assert_eq!(first_sentence("1. 先跑 v0.4.1 的 check.sh"), "先跑 v0.4.1 的 check.sh", "a dot in a word ends nothing");
        assert_eq!(first_sentence("他说 \"好\""), "他说 '好'", "quotes inside don't close it");
        let long = "字".repeat(50);
        assert_eq!(first_sentence(&long), format!("{}…", "字".repeat(QUOTED - 1)));
        assert_eq!(first_sentence("  \n```\n\n```"), "");
    }

    #[test]
    fn a_count_has_its_thousands_apart() {
        assert_eq!([0, 999, 1000, 131_419, 1_048_576].map(grouped), ["0", "999", "1,000", "131,419", "1,048,576"]);
    }

    #[test]
    fn a_bot_s_terminal_is_read_as_a_conversation_when_it_runs_pi_claude_code_or_codex() {
        assert!(readable_record(&serde_json::json!({"report": {"app": "pi"}})));
        assert!(readable_record(&serde_json::json!({"program": {"key": "pi"}})));
        assert_eq!(harness_of(&serde_json::json!({"report": {"app": "claude-code"}, "program": {"key": "shell"}})), Some(Harness::Claude));
        assert_eq!(harness_of(&serde_json::json!({"program": {"key": "codex"}})), Some(Harness::Codex));
        // Whose session isn't read here: its terminal.
        assert!(!readable_record(&serde_json::json!({"report": {"app": "opencode"}, "program": {"key": "opencode"}})));
        assert!(!readable_record(&serde_json::json!({})));
    }

    /// Run again by itself in each zone (`TZ` is read once in a process).
    #[cfg(unix)]
    #[test]
    fn utc_offset_follows_local_zone() {
        // 2025-01-15 and 2025-07-15, noon UTC: New York keeps summer time.
        const WINTER: i64 = 1_736_942_400;
        const SUMMER: i64 = 1_752_580_800;
        const ZONES: [(&str, (i64, i64)); 3] = [("Asia/Shanghai", (28_800, 28_800)), ("America/New_York", (-18_000, -14_400)), ("UTC", (0, 0))];
        if let Ok(zone) = std::env::var("UTC_OFFSET_ZONE") {
            let want = ZONES.iter().find(|(z, _)| *z == zone).unwrap().1;
            assert_eq!((utc_offset(WINTER), utc_offset(SUMMER)), want, "{zone}");
            return;
        }
        for (zone, _) in ZONES {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "chat::tests::utc_offset_follows_local_zone", "--test-threads=1"])
                .env("TZ", zone)
                .env("UTC_OFFSET_ZONE", zone)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{zone}: {said}{}", String::from_utf8_lossy(&out.stderr));
        }
    }

    fn line(id: &str, at: u64) -> Line {
        Line { id: id.into(), said: Said::Stopped, at }
    }

    fn said(id: &str, at: u64, said: Said) -> Line {
        Line { id: id.into(), said, at }
    }

    fn step(id: &str) -> Said {
        Said::Tools(vec![Call { id: id.into(), name: "bash".into(), said: "ls".into(), result: Some(String::new()), ..Call::default() }])
    }

    #[test]
    fn a_model_cut_off_pi_s_narrow_screen_is_kept_as_it_was() {
        let wide = "~/x\n↑76 14.1%/400k (auto)       remote/claude-opus-5-5 • high\n";
        let narrow = "~/x\n↑76 15.0%/400k (auto)  remot\n";
        let before = foot_of(Harness::Pi, wide, None);
        let now = foot_of(Harness::Pi, narrow, before.as_ref()).unwrap();
        assert_eq!((now.used, now.model.as_str(), now.thinking.as_deref()), (Some(15.0), "claude-opus-5-5", Some("high")));
        // Never seen whole: not known.
        assert_eq!(foot_of(Harness::Pi, narrow, None).unwrap().model, "");
    }

    #[test]
    fn a_turn_done_shows_its_last_words_and_its_way_there_folded() {
        let s = 1000;
        let turn = [
            said("q", 10 * s, Said::You { text: "hi".into(), images: 0 }),
            said("r1", 11 * s, Said::Reply("looking".into())),
            said("t1", 12 * s, step("c1")),
            said("t2", 13 * s, step("c2")),
            said("r2", 130 * s, Said::Reply("done".into())),
            said("h", 140 * s, Said::Told { from: Some("t32 ivy".into()), text: "ok".into() }),
            said("r3", 150 * s, Said::Reply("thanks".into())),
        ];
        let keys = |open: &HashSet<String>, going| items(&turn, open, going).iter().map(Item::key).collect::<Vec<_>>();
        assert_eq!(keys(&HashSet::new(), false), ["time:q", "q", "worked:r1", "r2", "foot:r2", "h", "r3", "foot:r3"]);
        let replies: Vec<Vec<String>> = items(&turn, &HashSet::new(), false).into_iter().filter_map(|i| if let Item::Foot { replies, .. } = i { Some(replies) } else { None }).collect();
        assert_eq!(replies, [vec!["r1", "r2"], vec!["r3"]]);
        match &items(&turn, &HashSet::new(), false)[2] {
            Item::Worked { did, words, ms, open, .. } => assert_eq!((did.as_slice(), *words, *ms, *open), (&[(Did::Ran, 2)][..], 1, 120 * s, false)),
            _ => panic!("not folded"),
        }
        // Opened, all of it is there, under its row.
        let open = HashSet::from(["worked:r1".to_owned()]);
        assert_eq!(keys(&open, false), ["time:q", "q", "worked:r1", "r1", "t1", "t2", "r2", "foot:r2", "h", "r3", "foot:r3"]);
        let kinds: Vec<bool> = items(&turn, &open, false).iter().map(|i| matches!(i, Item::Way(..))).collect();
        assert_eq!(kinds, [false, false, false, true, true, true, false, false, false, false, false], "its way, not its last words");
        // The turn going on is whole; the one before stays folded.
        let going = [&turn[..], &[said("t3", 160 * s, step("c3"))]].concat();
        let rows: Vec<String> = items(&going, &HashSet::new(), true).iter().map(Item::key).collect();
        assert_eq!(rows, ["time:q", "q", "worked:r1", "r2", "foot:r2", "h", "r3", "t3"]);
        // A run of its steps says how long it took; the last goes on.
        let going = [&going[..], &[said("r4", 190 * s, Said::Reply("so".into())), said("t4", 200 * s, step("c4"))]].concat();
        let runs: Vec<(u64, bool)> = items(&going, &HashSet::new(), true).iter().filter_map(|i| if let Item::Steps { ms, live, .. } = i { Some((*ms, *live)) } else { None }).collect();
        assert_eq!(runs, [(30 * s, false), (0, true)]);
        // Its last run, with no words after: not till the person wrote again.
        let ended = [&turn[..1], &[said("r", 11 * s, Said::Reply("so".into())), said("t", 12 * s, step("c")), said("q2", 9000 * s, Said::You { text: "go on".into(), images: 0 })]].concat();
        let runs: Vec<u64> = items(&ended, &HashSet::new(), false).iter().filter_map(|i| if let Item::Steps { ms, .. } = i { Some(*ms) } else { None }).collect();
        assert_eq!(runs, [0]);
        assert_eq!(clock(65_000), "1:05");
        assert_eq!(clock(3_725_000), "1:02:05");
    }

    #[test]
    fn a_command_is_its_own_harness_s() {
        assert_eq!(command(Harness::Codex, "/model"), Some(("model", "")));
        assert_eq!(command(Harness::Agy, "/usage "), Some(("usage", "")));
        // Given to the model, or another's: a message.
        for (whose, text) in [(Harness::Codex, "/review the last commit"), (Harness::Codex, "/goal ship it"), (Harness::Agy, "/plan it"), (Harness::Codex, "/context"), (Harness::Codex, "/tmp/x"), (Harness::Claude, "/model")] {
            assert_eq!(command(whose, text), None, "{text}");
        }
        assert!(shown_there(Harness::Codex, "model", "") && !shown_there(Harness::Agy, "compact", ""));
        for whose in [Harness::Pi, Harness::Codex, Harness::Agy] {
            assert!(offered_by(whose).iter().all(|c| command(whose, &format!("/{c}")).is_some()));
        }
    }

    #[test]
    fn the_time_is_said_first_and_where_much_of_it_passed() {
        let hour = 3_600_000;
        let rows: Vec<String> = items(&[line("a", 10 * hour), line("b", 10 * hour + 60_000), line("c", 12 * hour), line("d", 0)], &HashSet::new(), false).iter().map(Item::key).collect();
        assert_eq!(rows, ["time:a", "a", "b", "time:c", "c", "d"]);
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_406), (2025, 11, 14));
        assert_eq!(civil(-1), (1969, 12, 31));
    }
}
