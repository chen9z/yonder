//! Another model for an agent, chosen by its name and how hard it is to
//! think (`docs/adr/0082`): those its harness lists on its computer (`yonder
//! models`), said to it as its own command, and seen on its screen to have
//! been taken.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::{theme, ui};
use herdc_engine::tools::transcript::{self, Harness};
use herdc_engine::tools::{panel, There};
use herdc_engine::Note;
use nsh_base::input;
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use nsh_core::Measurement;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Pi and agy take seconds to say theirs.
const LISTS: Duration = Duration::from_secs(40);
/// A command shows what it did within this.
const TAKES: Duration = Duration::from_secs(6);
/// Those chosen last, over a list longer than [`LONG`].
const RECENT: usize = 3;
const LONG: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub group: String,
    pub about: String,
    pub levels: Vec<String>,
}

/// What a computer's harness listed last, and those chosen last: kept, so
/// that they are there at once.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    models: Vec<Model>,
    recent: Vec<String>,
}

/// Whose model is being chosen, and who is told once it is another.
struct Ask {
    live: Live,
    address: String,
    harness: Harness,
    /// On the desktop, what was pressed: it opens over that.
    over: Option<Measurement>,
    chosen: Rc<dyn Fn(String)>,
}

/// What each agent is being switched to, by its address, until its
/// terminal says so.
#[derive(Clone, Default, PartialEq)]
struct Switching(HashMap<String, String>);

pub fn switching(address: &str) -> Option<String> {
    global::<Switching>().with(|s| s.0.get(address).cloned())
}

#[derive(Clone, Default)]
struct Shown(Option<Rc<Ask>>);

impl PartialEq for Shown {
    fn eq(&self, other: &Shown) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

pub fn word(h: Harness) -> Option<&'static str> {
    match h {
        Harness::Pi => Some("pi"),
        Harness::Codex => Some("codex"),
        Harness::Agy => Some("agy"),
        Harness::Claude => None,
    }
}

/// Opens it for the agent at `address`, over the press `from`; `chosen` is
/// told what it is once it is another (`model · level`).
pub fn choose(live: Live, address: String, harness: Harness, from: ElementRef, chosen: Rc<dyn Fn(String)>) {
    dismiss_keyboard();
    spawn(async move {
        let over = if crate::desk::on() { from.measure().await } else { None };
        global::<Shown>().set(Shown(Some(Rc::new(Ask { live, address, harness, over, chosen }))));
    });
}

/// A model and its level as one line, without its provider's path.
fn called(m: &Model, level: &str) -> String {
    [m.name.rsplit('/').next().unwrap_or(&m.name), level].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// `model · level` as said to a person.
pub fn said(both: &str) -> String {
    both.rsplit_once(" · ").map_or_else(|| both.to_owned(), |(model, level)| format!("{model} · {}", level_said(level)))
}

/// How hard it thinks, as said to a person.
fn level_said(level: &str) -> String {
    match level {
        "off" => t!("No thinking").into(),
        "minimal" => t!("Minimal").into(),
        "low" => t!("Low").into(),
        "medium" => t!("Medium").into(),
        "high" => t!("High").into(),
        "xhigh" => t!("Very high").into(),
        "max" => t!("Most").into(),
        other => other.to_owned(),
    }
}

/// The model `screen`'s status line names, and how hard it thinks: the
/// lowest line with a name of theirs followed by one of its levels (Pi's
/// `(magpie) auto/gpt-6 • high`, codex's `GPT-6 high · ~`, agy's
/// `Gemini Neon · high`).
fn now(screen: &str, models: &[Model]) -> Option<(usize, String)> {
    screen.lines().rev().find_map(|l| {
        let fits = |(i, m): (usize, &Model)| {
            let at = l.rfind(&m.name)?;
            let whole = l[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || c == '/');
            let after = &l[at + m.name.len()..];
            let level = after.trim_start().trim_start_matches(['·', '•']).split_whitespace().next().unwrap_or_default().to_lowercase();
            let level = m.levels.contains(&level).then_some(level);
            (whole && after.chars().next().is_none_or(char::is_whitespace) && (level.is_some() || m.levels.is_empty())).then(|| {
                let from = !m.group.is_empty() && l.contains(&format!("({})", m.group));
                ((from, m.name.len()), i, level.unwrap_or_default())
            })
        };
        // The longest name, of the provider named.
        let mut best = None::<((bool, usize), usize, String)>;
        for f in models.iter().enumerate().filter_map(fits) {
            if best.as_ref().is_none_or(|b| f.0 > b.0) {
                best = Some(f);
            }
        }
        best.map(|(_, i, level)| (i, level))
    })
}

/// What is said to `h` for `m` thinking as hard as `level`, one after the
/// other; `was`, what it is now.
fn commands(h: Harness, m: &Model, level: &str, was: Option<(&str, &str)>) -> Vec<String> {
    let same = was.is_some_and(|w| w.0 == m.id);
    match h {
        Harness::Pi => {
            let model = (!same).then(|| format!("/model {}", m.id));
            model.into_iter().chain((!level.is_empty() && !(same && was.is_some_and(|w| w.1 == level))).then(|| format!("/thinking {level}"))).collect()
        }
        Harness::Codex if !level.is_empty() => vec![format!("/model {} --reasoning={level}", m.id)],
        Harness::Agy if !level.is_empty() => vec![format!("/model {}-{level}", m.id)],
        _ => vec![format!("/model {}", m.id)],
    }
}

/// What a command said that shows on `now` and not `before`: that it did
/// (Ok), or why not.
fn told(before: &str, now: &str) -> Option<Result<(), String>> {
    const DID: [&str; 4] = ["Model: ", "Thinking level: ", "Model changed to ", "Model set to "];
    const NOT: [&str; 4] = ["Error: ", "Unknown thinking level", "Invalid model", "is unavailable"];
    let had = |l: &str, s: &str| s.lines().filter(|o| o.trim() == l).count();
    now.lines().rev().map(str::trim).filter(|l| had(l, now) > had(l, before)).find_map(|l| {
        if NOT.iter().any(|n| l.contains(n)) {
            return Some(Err(l.trim_start_matches(['⎿', '■', ' ']).to_owned()));
        }
        DID.iter().any(|d| l.contains(d)).then_some(Ok(()))
    })
}

/// Why it wasn't changed; put into words on the page's thread, the only
/// one that knows the language.
#[derive(Debug, PartialEq)]
enum Not {
    Connected,
    /// It asks something.
    Asks,
    /// Something is open in its terminal, and stays.
    Open,
    /// Its terminal says nothing of it.
    Seen,
    Said(String),
}

impl Not {
    fn said(self) -> String {
        match self {
            Not::Connected => t!("Not connected").into(),
            Not::Asks => t!("It asks something: answer it first.").into(),
            Not::Open => t!("Something is open in its terminal, and Esc didn't close it.").into(),
            Not::Seen => t!("Its terminal doesn't say that it changed: look there.").into(),
            Not::Said(why) => why,
        }
    }
}

/// Says each of `commands` to the agent, the next once the one before
/// shows what it did.
async fn switch(there: There, address: String, harness: Harness, commands: Vec<String>) -> Result<(), Not> {
    for command in commands {
        // Something open there would take the command (codex asks about its
        // hooks as it starts): closed first, as before a message.
        if !panel::close(&there, &address, harness).await.map_err(Not::Said)? {
            return Err(Not::Open);
        }
        let before = transcript::screen(&there, &address).await.map_err(Not::Said)?;
        let (to, whom) = (there.clone(), address.clone());
        // (hc says that it went in only once a turn didn't begin.)
        let mut going = tokio::spawn(async move { transcript::send(&to, &whom, &command).await });
        let (put, mut went) = (Instant::now(), false);
        loop {
            tokio::select! {
                sent = &mut going, if !went => {
                    went = true;
                    match sent {
                        Ok(Err(transcript::NotSent::NoLine)) => return Err(Not::Connected),
                        Ok(Err(transcript::NotSent::Blocked)) => return Err(Not::Asks),
                        Ok(Err(transcript::NotSent::Refused(why))) => return Err(Not::Said(why)),
                        _ => {}
                    }
                }
                () = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
            match told(&before, &transcript::screen(&there, &address).await.map_err(Not::Said)?) {
                Some(Ok(())) => break,
                Some(Err(why)) => return Err(Not::Said(why)),
                None if put.elapsed() > TAKES => return Err(Not::Seen),
                None => {}
            }
        }
    }
    Ok(())
}

/// What a part of the list is.
#[derive(Clone, Debug, PartialEq)]
enum Over {
    Lately,
    All,
    Of(String),
}

impl Over {
    fn said(self) -> String {
        match self {
            Over::Lately => t!("Lately").into(),
            Over::All => t!("All").into(),
            Over::Of(whose) => whose,
        }
    }
}

/// A row of the list.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Heading(Over),
    Model(Model),
}

impl Row {
    fn key(&self) -> String {
        match self {
            Row::Heading(h) => format!("# {h:?}"),
            Row::Model(m) => m.id.clone(),
        }
    }
}

/// The rows `query` leaves, each model once: of a long list the one it is
/// on and those chosen last, then the others by whose they are.
fn rows(all: &Kept, on: Option<&str>, query: &str) -> Vec<Row> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let has = |m: &&Model| {
        let hay = format!("{} {} {}", m.id, m.name, m.group).to_lowercase();
        words.iter().all(|w| hay.contains(w))
    };
    let mut first = Vec::<Model>::new();
    if words.is_empty() && all.models.len() > LONG {
        let recent = all.recent.iter().map(String::as_str).filter(|r| Some(*r) != on).take(RECENT);
        first.extend(on.into_iter().chain(recent).filter_map(|id| all.models.iter().find(|m| m.id == id).cloned()));
    }
    let mut out = Vec::new();
    if !first.is_empty() {
        out.push(Row::Heading(Over::Lately));
        out.extend(first.iter().cloned().map(Row::Model));
    }
    let mut group = None;
    // One provider's, all of them: whose needs no saying.
    let several = all.models.iter().any(|m| m.group != all.models[0].group);
    for m in all.models.iter().filter(has).filter(|m| !first.contains(m)) {
        if group != Some(&m.group) {
            if several || !first.is_empty() {
                out.push(Row::Heading(if m.group.is_empty() { Over::All } else { Over::Of(m.group.clone()) }));
            }
            group = Some(&m.group);
        }
        out.push(Row::Model(m.clone()));
    }
    out
}

/// A row's height, and a heading's.
fn tall(r: &Row) -> f32 {
    match (r, crate::desk::on()) {
        (Row::Heading(_), _) => 28.0,
        (_, true) => 30.0,
        _ => 46.0,
    }
}

/// How hard `m` is to think at first: as hard as now, else in the middle.
fn level_for(m: &Model, now: &str) -> String {
    let has = |l: &str| m.levels.iter().find(|k| *k == l).cloned();
    has(now).or_else(|| has("medium")).or_else(|| m.levels.get(m.levels.len() / 2).cloned()).unwrap_or_default()
}

/// How wide it is on the desktop.
const WIDE: f32 = 320.0;

/// Over every page, once asked for: on the desktop a menu over what was
/// pressed, else a sheet.
pub fn host() -> impl IntoElement {
    let shown = global::<Shown>();
    let close = move || shown.set(Shown(None));
    if crate::desk::on() {
        return dynamic(move || match shown.get().0 {
            None => view().into_element(),
            Some(ask) => {
                on_key_with("escape", KeyOptions { when: When::Always, ..Default::default() }, move |_| close());
                let at = ask.over.map(|m| m.page);
                view()
                    .absolute()
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .test_id("models-out")
                    .on_press(close)
                    .child(
                        view()
                            .absolute()
                            .left(move || px(at.map_or(0.0, |p| p.x.0 - 12.0).min(window().width.0 - WIDE - 12.0).max(12.0)))
                            .bottom(move || px(at.map_or(60.0, |p| window().height.0 - p.y.0 + 6.0).max(12.0)))
                            .w(px(WIDE))
                            .rounded(px(12.0))
                            .overflow_hidden()
                            .bg(theme::POPOVER)
                            .border_1()
                            .border_color(theme::BORDER)
                            .shadow_xl()
                            .on_press(|| {})
                            .child(picker(ask, close)),
                    )
                    .into_element()
            }
        })
        .into_element();
    }
    ui::bottom_sheet()
        .open(move || Some(shown.with(|s| s.0.is_some())))
        .on_close(close)
        .on_cancel(close)
        .child(dynamic(move || match shown.get().0 {
            None => view().into_element(),
            Some(ask) => view().w_full().child(ui::sheet_panel().pb(move || px(safe_area().bottom.0.max(keyboard_height().0) + 8.0)).child(ui::grabber().mb(px(4.0))).child(picker(ask, close))).into_element(),
        }))
        .into_element()
}

fn picker(ask: Rc<Ask>, close: impl Fn() + Copy + 'static) -> View {
    let (harness, desk) = (ask.harness, crate::desk::on());
    let word = word(harness).unwrap_or_default();
    let key = format!("models\0{}\0{}\0{word}", ask.live.computer.id(), crate::chat::machine_of(&ask.live, &ask.address).unwrap_or_default());
    let kept = signal(Storage::get_item(&key).and_then(|t| serde_json::from_str::<Kept>(&t).ok()).unwrap_or_default());
    let store = move |k: &Kept| {
        if let Ok(t) = serde_json::to_string(k) {
            let _ = Storage::set_item(&key, &t);
        }
    };
    let (query, why, asked, screen) = (signal(String::new()), signal(None::<String>), signal(true), signal(String::new()));
    // As its screen says it is now.
    let is = computed(move || screen.with(|s| kept.with(|k| now(s, &k.models).map(|(i, l)| (k.models[i].clone(), l)))));
    {
        let (ask, store) = (ask.clone(), store.clone());
        spawn(async move {
            if let Ok(there) = ask.live.there(crate::chat::machine_of(&ask.live, &ask.address)) {
                let to = ask.address.clone();
                if let Some(Ok(s)) = off(async move { transcript::screen(&there, &to).await }).await {
                    screen.set(s);
                }
            }
            let listed = crate::matters::yonder_on(&ask.live, crate::chat::machine_of(&ask.live, &ask.address), &format!("models {word}"), LISTS).await;
            asked.set(false);
            match listed.and_then(|r| r).and_then(|t| serde_json::from_str::<Vec<Model>>(&t).map_err(|e| e.to_string())) {
                Ok(models) if !models.is_empty() => {
                    let k = Kept { models, recent: kept.with_untracked(|k| k.recent.clone()) };
                    store(&k);
                    kept.set(k);
                }
                Ok(_) => why.set(Some(String::new())),
                Err(e) => why.set(Some(e)),
            }
        });
    }
    let list = computed(move || kept.with(|k| is.with(|i| query.with(|q| rows(k, i.as_ref().map(|i| i.0.id.as_str()), q)))));
    // Pressed, it is that: this goes, and the press it is over says when.
    let take: Rc<dyn Fn(Model, String)> = Rc::new(move |m, level| {
        let was = is.get_untracked();
        if was.as_ref().is_some_and(|w| w.0.id == m.id && w.1 == level) {
            return close();
        }
        ui::felt(ui::Felt::Turned);
        let commands = commands(harness, &m, &level, was.as_ref().map(|w| (w.0.id.as_str(), w.1.as_str())));
        let mut k = kept.get_untracked();
        k.recent.retain(|r| *r != m.id);
        k.recent.insert(0, m.id.clone());
        k.recent.truncate(RECENT + 1);
        let (ask, store, to) = (ask.clone(), store.clone(), called(&m, &level));
        let live = ask.live.clone();
        close();
        live.clone().outlive(async move {
            let doing = global::<Switching>();
            doing.update(|s| drop(s.0.insert(ask.address.clone(), to.clone())));
            let took = match ask.live.there(crate::chat::machine_of(&ask.live, &ask.address)) {
                Ok(there) => off(switch(there, ask.address.clone(), harness, commands)).await.unwrap_or(Err(Not::Seen)),
                Err(e) => Err(Not::Said(crate::i18n::tr_string(&e))),
            };
            doing.update(|s| drop(s.0.remove(&ask.address)));
            match took {
                Ok(()) => {
                    store(&k);
                    (ask.chosen)(to);
                }
                Err(e) => {
                    ui::felt(ui::Felt::Failed);
                    live.say(Note::error(t!("Not changed"), e.said()));
                }
            }
        });
    });
    let pick: Rc<dyn Fn(&Model)> = {
        let take = take.clone();
        Rc::new(move |m| take(m.clone(), level_for(m, &is.with_untracked(|i| i.as_ref().map(|i| i.1.clone()).unwrap_or_default()))))
    };
    // Up and down go through the list, Return takes the one it is at.
    let (at, rolls, seen) = (signal(None::<String>), element_ref(), stored(0.0f32));
    if desk {
        let every = KeyOptions { when: When::Always, repeat: true, ..Default::default() };
        for (key, by) in [("down", 1), ("up", -1)] {
            on_key_with(key, every, move |_| {
                list.with_untracked(|l| {
                    let models: Vec<(f32, &Model)> = l.iter().scan(0.0, |y, r| { let top = *y; *y += tall(r); Some((top, r)) }).filter_map(|(y, r)| if let Row::Model(m) = r { Some((y, m)) } else { None }).collect();
                    let here = at.with_untracked(|a| models.iter().position(|(_, m)| a.as_ref() == Some(&m.id)));
                    let next = here.map_or(if by > 0 { 0 } else { models.len().saturating_sub(1) }, |h| (h as isize + by).rem_euclid(models.len() as isize) as usize);
                    let Some((top, m)) = models.get(next) else { return };
                    at.set(Some(m.id.clone()));
                    if *top < seen.get() {
                        rolls.scroll_to(point(px(0.0), px((top - 28.0).max(0.0))), false);
                    } else if top + 42.0 > seen.get() + TALL {
                        rolls.scroll_to(point(px(0.0), px(top + 42.0 - TALL)), false);
                    }
                });
            });
        }
        let pick = pick.clone();
        on_key_with("enter", KeyOptions { when: When::Always, ..Default::default() }, move |_| {
            // Typed until only one is left, that one: the first of several
            // was not chosen, and a press here changes it at once.
            let one = list.with_untracked(|l| {
                let models: Vec<&Model> = l.iter().filter_map(|r| if let Row::Model(m) = r { Some(m) } else { None }).collect();
                at.with_untracked(|a| models.iter().find(|m| a.as_ref() == Some(&m.id)).or(models.first().filter(|_| models.len() == 1)).map(|m| (*m).clone()))
            });
            if let Some(m) = one {
                pick(&m);
            }
        });
    }
    let long = computed(move || kept.with(|k| k.models.len() > LONG));
    let field = move || {
        view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(if desk { 38.0 } else { 46.0 }))
            .px(px(if desk { 14.0 } else { 20.0 }))
            .border_b(px(1.0))
            .border_color(theme::BORDER)
            .child(ui::glyph("search", 13.0, theme::DIM))
            .child(
                input()
                    .test_id("model-field")
                    .flex_1()
                    .auto_focus(desk)
                    .auto_correct(false)
                    .auto_capitalize(AutoCapitalize::None)
                    .value(move || query.get())
                    .on_change(move |t: &str| {
                        at.set(None);
                        query.set(t.to_owned());
                    })
                    .placeholder(t!("Find a model"))
                    .placeholder_color(move || theme::now(theme::DIM))
                    .text_size(if desk { theme::FOOTNOTE } else { theme::ROW })
                    .text_color(theme::FOREGROUND),
            )
    };
    let none = move || match (asked.get(), why.get()) {
        (true, _) => t!("Asking for its models…").to_owned(),
        (_, Some(e)) if !e.is_empty() => t!("Its models can't be listed: {}", e),
        _ => t!("Nothing is called that").to_owned(),
    };
    view()
        .test_id("models")
        .child(when(move || long.get(), field))
        .child(
            scroll()
                .element_ref(&rolls)
                .on_scroll(move |e: &ScrollEvent| {
                    seen.replace(e.offset.y.0);
                })
                .map(|s| if desk { s.max_h(move || px(TALL.min(window().height.0 * 0.6))) } else { s.max_h(move || px((window().height.0 * 0.5 - keyboard_height().0 * 0.5).clamp(160.0, 440.0))) })
                .child(
                    view()
                        .p(px(if desk { 5.0 } else { 8.0 }))
                        .child(when(move || list.with(Vec::is_empty), move || text(none).px(px(9.0)).py(px(10.0)).text_size(theme::FOOTNOTE).text_color(theme::DIM)))
                        .child(each(move || list.get(), Row::key, move |r, _| match r.get_untracked() {
                            Row::Heading(h) => view().h(px(28.0)).justify_end().px(px(9.0)).pb(px(5.0)).child(text(h.said()).text_size(theme::SMALL).font_weight(FontWeight::MEDIUM).text_color(theme::DIM).number_of_lines(1)).into_element(),
                            Row::Model(m) => {
                                let (id, here, pick) = (m.id.clone(), m.id.clone(), pick.clone());
                                let on = computed(move || is.with(|i| i.as_ref().is_some_and(|i| i.0.id == id)));
                                let at = computed(move || at.with(|a| a.as_ref() == Some(&here)));
                                model_row(m, on, at, move |m| pick(m)).into_element()
                            }
                        })),
                ),
        )
        .child(when(move || is.with(|i| i.as_ref().is_some_and(|i| i.0.levels.len() > 1)), move || levels(is, take.clone())))
        .children((harness == Harness::Agy).then(|| text(t!("agy keeps it for new conversations too.")).px(px(14.0)).pb(px(10.0)).text_size(theme::SMALL).text_color(theme::DIM)))
}

/// The list is at most this tall on the desktop.
const TALL: f32 = 330.0;

/// How hard the one it is on is to think: one of a few, side by side.
fn levels(is: Memo<Option<(Model, String)>>, take: Rc<dyn Fn(Model, String)>) -> View {
    let desk = crate::desk::on();
    let all = is.with_untracked(|i| i.as_ref().map(|i| i.0.levels.clone()).unwrap_or_default());
    let track = all.into_iter().fold(view().flex_row().p(px(2.0)).rounded(px(8.0)).bg(theme::SELECTED).test_id("levels"), |track, l| {
        let (this, take, name) = (l.clone(), take.clone(), level_said(&l));
        let on = computed(move || is.with(|i| i.as_ref().is_some_and(|i| i.1 == this)));
        track.child(
            view()
                .flex_1()
                .h(px(if desk { 24.0 } else { 34.0 }))
                .rounded(px(6.0))
                .items_center()
                .justify_center()
                .bg(move || if on.get() { theme::now(theme::POPOVER) } else { Hsla::transparent_black() })
                .style_when(move || on.get(), |s| s.shadow_sm())
                .map(ui::dims)
                .role(AccessibilityRole::Radio)
                .accessibility_state(move || AccessibilityState { selected: on.get(), ..Default::default() })
                .label(name.clone())
                .test_id(&format!("level:{l}"))
                .on_press(move || if let Some((m, _)) = is.get_untracked() { take(m, l.clone()) })
                .child(text(name).text_size(theme::SMALL).font_weight(FontWeight::MEDIUM).text_color(move || theme::now(if on.get() { theme::FOREGROUND } else { theme::MUTED })).number_of_lines(1)),
        )
    });
    view()
        .gap(px(7.0))
        .px(px(if desk { 12.0 } else { 16.0 }))
        .pt(px(9.0))
        .pb(px(12.0))
        .border_t(px(1.0))
        .border_color(theme::BORDER)
        .child(text(t!("Thinking")).px(px(2.0)).text_size(theme::SMALL).font_weight(FontWeight::MEDIUM).text_color(theme::DIM))
        .child(track)
}

/// A model: what it is called, a word of it, and a tick if it is `on` it.
fn model_row(m: Model, on: Memo<bool>, at: Memo<bool>, pick: impl Fn(&Model) + 'static) -> View {
    let desk = crate::desk::on();
    // Under its provider's name, without its path.
    let (path, name) = m.name.rsplit_once('/').map_or((String::new(), m.name.clone()), |(p, n)| (p.to_owned(), n.to_owned()));
    let about = [path, m.about.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(if desk { 30.0 } else { 46.0 }))
        .px(px(if desk { 9.0 } else { 12.0 }))
        .rounded(px(7.0))
        .bg(move || if at.get() { theme::now(theme::SELECTED) } else { Hsla::transparent_black() })
        .map(ui::lit)
        .role(AccessibilityRole::Radio)
        .accessibility_state(move || AccessibilityState { selected: on.get(), ..Default::default() })
        .label(m.name.clone())
        .test_id(&format!("model:{}", m.id))
        .on_press(move || pick(&m))
        .child(text(name).flex_shrink(0.0).max_w(percentage(0.7)).text_size(if desk { theme::FOOTNOTE } else { theme::ROW }).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(text(about).flex_1().text_right().text_size(theme::SMALL).text_color(theme::DIM).number_of_lines(1))
        .child(view().w(px(14.0)).items_center().child(when(move || on.get(), || ui::glyph("check", 13.0, theme::FOREGROUND))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, name: &str, group: &str, levels: &str) -> Model {
        Model { id: id.into(), name: name.into(), group: group.into(), levels: levels.split_whitespace().map(str::to_owned).collect(), ..Model::default() }
    }

    fn pis() -> Vec<Model> {
        vec![model("local/auto/gpt-6", "auto/gpt-6", "local", "low high"), model("magpie/auto/gpt-6", "auto/gpt-6", "magpie", "low high"), model("magpie/auto/gpt-6-luna", "auto/gpt-6-luna", "magpie", "low high"), model("magpie/asr", "asr", "magpie", "")]
    }

    /// As on their screens, 2027-01-01.
    #[test]
    fn which_it_is_now_is_read_of_its_status_line() {
        let pi = pis();
        let at = |s: &str, m: &[Model]| now(s, m).map(|(i, l)| (m[i].id.clone(), l));
        assert_eq!(at("asr said\n~/x\n↑18k 6.5%/272k (auto)      (magpie) auto/gpt-6-luna • low\ncodex-cua: on\n", &pi), Some(("magpie/auto/gpt-6-luna".into(), "low".into())));
        assert_eq!(at("6.5%/272k (auto)      (magpie) auto/gpt-6 • high", &pi), Some(("magpie/auto/gpt-6".into(), "high".into())));
        let codex = [model("gpt-6-luna", "GPT-6-Luna", "", "low medium")];
        assert_eq!(at("› Ask Codex to do anything\n  GPT-6-Luna medium · /tmp/x · Switch\n  ? for shortcuts", &codex), Some(("gpt-6-luna".into(), "medium".into())));
        let agy = [model("gemini-helium", "Gemini Helium", "", "medium high")];
        assert_eq!(at("? for shortcuts          auto · Gemini Helium · medium", &agy), Some(("gemini-helium".into(), "medium".into())));
        assert_eq!(at("12.5%/400k (auto)   fake/asr", &pi), Some(("magpie/asr".into(), String::new())));
        assert_eq!(at("nothing of them", &pi), None);
    }

    #[test]
    fn each_is_told_in_its_own_words() {
        let m = &pis()[2];
        assert_eq!(commands(Harness::Pi, m, "low", Some(("magpie/asr", ""))), ["/model magpie/auto/gpt-6-luna", "/thinking low"]);
        assert_eq!(commands(Harness::Pi, m, "low", Some((&m.id, "high"))), ["/thinking low"]);
        assert_eq!(commands(Harness::Pi, &pis()[3], "", Some((&m.id, "high"))), ["/model magpie/asr"]);
        assert_eq!(commands(Harness::Codex, &model("gpt-6", "GPT-6", "", "low"), "low", None), ["/model gpt-6 --reasoning=low"]);
        assert_eq!(commands(Harness::Agy, &model("gemini-helium", "Gemini Helium", "", "low"), "low", None), ["/model gemini-helium-low"]);
        assert_eq!(commands(Harness::Agy, &model("gemini-orchestrator", "O", "", ""), "", None), ["/model gemini-orchestrator"]);
    }

    #[test]
    fn what_came_of_it_is_what_is_new_on_its_screen() {
        assert_eq!(told(" Model: a\n", " Model: a\n Model: b\n"), Some(Ok(())));
        assert_eq!(told(" Model: a\n", " Model: a\n more\n"), None);
        assert_eq!(told("", "• Model changed to gpt-6-luna medium for this session only\n"), Some(Ok(())));
        assert_eq!(told("", "■ Model 'x' is unavailable. Use /model to see available models.\n"), Some(Err("Model 'x' is unavailable. Use /model to see available models.".into())));
        assert!(matches!(told("", " Error: Unknown thinking level \"x\". Available levels: low.\n"), Some(Err(_))));
    }

    #[test]
    fn the_one_it_is_on_comes_first_then_those_chosen_last() {
        let mut models = pis();
        models.extend((0..6).map(|i| model(&format!("xai/m{i}"), &format!("m{i}"), "xai", "")));
        let all = Kept { models, recent: vec!["xai/m1".into(), "magpie/asr".into(), "gone".into()] };
        let keys = |on, q| rows(&all, on, q).iter().map(Row::key).collect::<Vec<_>>();
        let long = keys(Some("magpie/asr"), "");
        assert_eq!(long[..4], ["# Lately", "magpie/asr", "xai/m1", "# Of(\"local\")"]);
        assert_eq!(long.iter().filter(|k| !k.starts_with('#')).count(), all.models.len(), "each once");
        assert_eq!(keys(Some("magpie/asr"), "MAGPIE luna"), ["# Of(\"magpie\")", "magpie/auto/gpt-6-luna"]);
        // A short list of one provider's is only that.
        let few = Kept { models: all.models[1..3].to_vec(), recent: vec!["magpie/auto/gpt-6".into()] };
        assert_eq!(rows(&few, None, "").iter().map(Row::key).collect::<Vec<_>>(), ["magpie/auto/gpt-6", "magpie/auto/gpt-6-luna"]);
        assert_eq!((level_for(&all.models[0], "high"), level_for(&all.models[0], "max"), level_for(&all.models[3], "max")), ("high".into(), "high".into(), String::new()));
    }
}
