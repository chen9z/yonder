//! Another model for an agent, chosen by its name and how hard it is to
//! think (`docs/adr/0082`): those its harness lists on its computer (`yonder
//! models`), said to it as its own command, and seen on its screen to have
//! been taken.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::{theme, ui};
use herdc_engine::tools::transcript::{self, Harness};
use herdc_engine::tools::{panel, There};
use nsh_base::input;
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use serde::{Deserialize, Serialize};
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
    chosen: Rc<dyn Fn(String)>,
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

/// Opens it for the agent at `address`; `chosen` is told what it is then
/// (`model · level`).
pub fn choose(live: Live, address: String, harness: Harness, chosen: Rc<dyn Fn(String)>) {
    dismiss_keyboard();
    global::<Shown>().set(Shown(Some(Rc::new(Ask { live, address, harness, chosen }))));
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
    Now,
    Lately,
    All,
    Of(String),
}

impl Over {
    fn said(self) -> String {
        match self {
            Over::Now => t!("Now").into(),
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
    /// A model, where in the list it is (one chosen lately is there twice).
    Model(&'static str, Model),
}

impl Row {
    fn key(&self) -> String {
        match self {
            Row::Heading(h) => format!("# {h:?}"),
            Row::Model(part, m) => format!("{part}:{}", m.id),
        }
    }
}

/// The rows `query` leaves: the one it is on, those chosen last, then all
/// by whose they are.
fn rows(all: &Kept, on: Option<&str>, query: &str) -> Vec<Row> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let has = |m: &&Model| {
        let hay = format!("{} {} {}", m.id, m.name, m.group).to_lowercase();
        words.iter().all(|w| hay.contains(w))
    };
    let mut out = Vec::new();
    if words.is_empty() {
        let find = |id: &str| all.models.iter().find(|m| m.id == id).cloned();
        if let Some(m) = on.and_then(find) {
            out.extend([Row::Heading(Over::Now), Row::Model("now", m)]);
        }
        let recent: Vec<Model> = all.recent.iter().filter(|r| Some(r.as_str()) != on).filter_map(|r| find(r)).take(RECENT).collect();
        if all.models.len() > LONG && !recent.is_empty() {
            out.push(Row::Heading(Over::Lately));
            out.extend(recent.into_iter().map(|m| Row::Model("lately", m)));
        }
    }
    let mut group = None;
    for m in all.models.iter().filter(has) {
        if group != Some(&m.group) {
            out.push(Row::Heading(if m.group.is_empty() { Over::All } else { Over::Of(m.group.clone()) }));
            group = Some(&m.group);
        }
        out.push(Row::Model("all", m.clone()));
    }
    out
}

/// How hard `m` is to think at first: as hard as now, else in the middle.
fn level_for(m: &Model, now: &str) -> String {
    let has = |l: &str| m.levels.iter().find(|k| *k == l).cloned();
    has(now).or_else(|| has("medium")).or_else(|| m.levels.get(m.levels.len() / 2).cloned()).unwrap_or_default()
}

/// Over every page, once asked for.
pub fn host() -> impl IntoElement {
    let shown = global::<Shown>();
    let close = move || shown.set(Shown(None));
    if crate::desk::on() {
        return dynamic(move || match shown.get().0 {
            None => view().into_element(),
            Some(ask) => {
                on_key_with("escape", KeyOptions { when: When::Always, ..Default::default() }, move |_| close());
                view()
                    .absolute()
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x00000026))
                    .on_press(close)
                    .child(
                        view()
                            .w(px(520.0))
                            .max_w(move || window().width - px(48.0))
                            .rounded(px(16.0))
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
    let harness = ask.harness;
    let word = word(harness).unwrap_or_default();
    let key = format!("models\0{}\0{}\0{word}", ask.live.computer.id(), crate::chat::machine_of(&ask.live, &ask.address).unwrap_or_default());
    let kept = signal(Storage::get_item(&key).and_then(|t| serde_json::from_str::<Kept>(&t).ok()).unwrap_or_default());
    let keep = {
        let key = key.clone();
        move |k: Kept| {
            if let Ok(t) = serde_json::to_string(&k) {
                let _ = Storage::set_item(&key, &t);
            }
            kept.set(k);
        }
    };
    let (query, why, switching, asked) = (signal(String::new()), signal(None::<String>), signal(false), signal(true));
    let (screen, failed) = (signal(String::new()), signal(None::<String>));
    // As its screen says it is now; as chosen here since.
    let is = computed(move || screen.with(|s| kept.with(|k| now(s, &k.models).map(|(i, l)| (k.models[i].id.clone(), l)))));
    let picked = signal(None::<(String, String)>);
    let at = computed(move || picked.get().or_else(|| is.get()));
    {
        let (ask, keep) = (ask.clone(), keep.clone());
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
                Ok(models) if !models.is_empty() => keep(Kept { models, recent: kept.with_untracked(|k| k.recent.clone()) }),
                Ok(_) => why.set(Some(String::new())),
                Err(e) => why.set(Some(e)),
            }
        });
    }
    let list = computed(move || kept.with(|k| is.with(|i| query.with(|q| rows(k, i.as_ref().map(|i| i.0.as_str()), q)))));
    let changes = move || picked.with(|p| p.is_some()) && picked.get() != is.get();
    let pick = move |m: &Model| {
        ui::felt(ui::Felt::Turned);
        ui::smoothly();
        let level = level_for(m, &at.with_untracked(|a| a.as_ref().map(|a| a.1.clone()).unwrap_or_default()));
        picked.set(Some((m.id.clone(), level)));
    };
    let model_of = move |id: &str| kept.with_untracked(|k| k.models.iter().find(|m| m.id == id).cloned());
    let use_it: Rc<dyn Fn()> = Rc::new(move || {
        let Some((id, level)) = picked.get_untracked().filter(|_| !switching.get_untracked() && untracked(changes)) else { return };
        let Some(m) = model_of(&id) else { return };
        let was = is.get_untracked();
        let commands = commands(harness, &m, &level, was.as_ref().map(|w| (w.0.as_str(), w.1.as_str())));
        switching.set(true);
        failed.set(None);
        ui::felt(ui::Felt::Sent);
        let (ask, keep) = (ask.clone(), keep.clone());
        spawn(async move {
            let took = match ask.live.there(crate::chat::machine_of(&ask.live, &ask.address)) {
                Ok(there) => off(switch(there, ask.address.clone(), harness, commands)).await.unwrap_or(Err(Not::Seen)),
                Err(e) => Err(Not::Said(crate::i18n::tr_string(&e))),
            };
            switching.set(false);
            match took {
                Ok(()) => {
                    let mut k = kept.get_untracked();
                    k.recent.retain(|r| *r != id);
                    k.recent.insert(0, id);
                    k.recent.truncate(RECENT + 1);
                    keep(k);
                    (ask.chosen)([m.name.rsplit('/').next().unwrap_or(&m.name), &level].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "));
                    close();
                }
                Err(e) => {
                    ui::felt(ui::Felt::Failed);
                    failed.set(Some(t!("Not changed: {}", e.said())));
                }
            }
        });
    });
    // Up and down go through the list, Return takes the one it is at.
    if crate::desk::on() {
        let every = KeyOptions { when: When::Always, repeat: true, ..Default::default() };
        for (key, by) in [("down", 1), ("up", -1)] {
            on_key_with(key, every, move |_| {
                let mut models = Vec::<Model>::new();
                list.with_untracked(|l| l.iter().for_each(|r| if let Row::Model(_, m) = r && !models.iter().any(|k| k.id == m.id) { models.push(m.clone()) }));
                let here = at.with_untracked(|a| models.iter().position(|m| a.as_ref().is_some_and(|a| a.0 == m.id)));
                let next = here.map_or(0, |h| (h as isize + by).rem_euclid(models.len().max(1) as isize) as usize);
                if let Some(m) = models.get(next) {
                    pick(m);
                }
            });
        }
        let go = use_it.clone();
        on_key_with("enter", KeyOptions { when: When::Always, ..Default::default() }, move |_| go());
    }
    let field = view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(42.0))
        .mx(px(14.0))
        .mt(px(12.0))
        .mb(px(6.0))
        .px(px(12.0))
        .rounded(px(12.0))
        .bg(theme::RAISED)
        .child(ui::glyph("search", 15.0, theme::DIM))
        .child(
            input()
                .test_id("model-field")
                .flex_1()
                .auto_focus(crate::desk::on())
                .auto_correct(false)
                .auto_capitalize(AutoCapitalize::None)
                .value(move || query.get())
                .on_change(move |t: &str| query.set(t.to_owned()))
                .placeholder(t!("Find a model"))
                .placeholder_color(move || theme::now(theme::DIM))
                .text_size(theme::ROW)
                .text_color(theme::FOREGROUND),
        )
        .child(when(move || asked.get(), || ui::glyph("spinner", 13.0, theme::DIM).animate_spin()));
    let none = move || match (asked.get(), why.get()) {
        (true, _) => t!("Asking for its models…").to_owned(),
        (_, Some(e)) if !e.is_empty() => t!("Its models can't be listed: {}", e),
        _ => t!("Nothing is called that").to_owned(),
    };
    view()
        .test_id("models")
        .child(text(t!("Model")).px(px(18.0)).pt(px(if crate::desk::on() { 14.0 } else { 6.0 })).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
        .child(field)
        .child(
            scroll().h(move || px((window().height.0 * 0.5 - keyboard_height().0 * 0.5).clamp(160.0, 440.0))).child(
                view()
                    .px(px(8.0))
                    .pb(px(8.0))
                    .child(when(move || list.with(Vec::is_empty), move || text(none).px(px(12.0)).py(px(20.0)).text_size(theme::CALLOUT).text_color(theme::DIM)))
                    .child(each(move || list.get(), Row::key, move |r, _| match r.get_untracked() {
                        Row::Heading(h) => text(h.said()).px(px(12.0)).pt(px(12.0)).pb(px(4.0)).text_size(theme::CAPTION).font_weight(FontWeight::MEDIUM).text_color(theme::DIM).number_of_lines(1).into_element(),
                        Row::Model(part, m) => {
                            // Of one there twice, only the first is it.
                            let first = { let id = m.id.clone(); move || list.with(|l| l.iter().find_map(|r| match r { Row::Model(p, k) if k.id == id => Some(*p == part), _ => None }) == Some(true)) };
                            let id = m.id.clone();
                            let on = computed(move || at.with(|a| a.as_ref().is_some_and(|a| a.0 == id)) && first());
                            let id = m.id.clone();
                            let uses = move || is.with(|i| i.as_ref().is_some_and(|i| i.0 == id));
                            model_row(part, m, on, uses, at, picked, pick).into_element()
                        }
                    })),
            ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .px(px(16.0))
                .py(px(10.0))
                .border_t(px(1.0))
                .border_color(theme::BORDER)
                .child(
                    text(move || failed.get().unwrap_or_else(|| if harness == Harness::Agy { t!("agy keeps it for new conversations too.") } else { t!("For this conversation only.") }.into()))
                        .flex_1()
                        .test_id("models-says")
                        .text_size(theme::CAPTION)
                        .text_color(move || theme::now(if failed.with(Option::is_some) { theme::BLOCKED } else { theme::DIM })),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(36.0))
                        .px(px(18.0))
                        .rounded(px(18.0))
                        .bg(move || theme::now(if changes() { theme::ACCENT } else { theme::RAISED }))
                        .active(|s| s.opacity(0.7))
                        .role(AccessibilityRole::Button)
                        .test_id("model-use")
                        .disabled(move || !changes() || switching.get())
                        .on_press(move || use_it())
                        .child(when(move || switching.get(), || ui::glyph("spinner", 13.0, theme::ACCENT_FOREGROUND).animate_spin()))
                        .child(text(t!("Switch")).text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(move || theme::now(if changes() { theme::ACCENT_FOREGROUND } else { theme::DIM }))),
                ),
        )
}

/// A model; the one chosen (`on`), how hard it is to think under it.
fn model_row(part: &'static str, m: Model, on: Memo<bool>, uses: impl Fn() -> bool + 'static, at: Memo<Option<(String, String)>>, picked: Signal<Option<(String, String)>>, pick: impl Fn(&Model) + Copy + 'static) -> View {
    // Under its provider's name, without its path.
    let (path, name) = m.name.rsplit_once('/').map_or((String::new(), m.name.clone()), |(p, n)| (p.to_owned(), n.to_owned()));
    let about = [path, m.about.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    let (id, levels, chosen) = (m.id.clone(), m.levels.clone(), m.clone());
    view()
        .rounded(px(12.0))
        .bg(move || if on.get() { ui::faint(theme::ACCENT)() } else { Hsla::transparent_black() })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_h(px(if crate::desk::on() { 38.0 } else { 46.0 }))
                .px(px(12.0))
                .rounded(px(12.0))
                .hover(|s| s.opacity(0.75))
                .active(|s| s.opacity(0.6))
                .role(AccessibilityRole::Radio)
                .accessibility_state(move || AccessibilityState { selected: on.get(), ..Default::default() })
                .label(m.name.clone())
                .test_id(&if part == "all" { format!("model:{}", m.id) } else { format!("model:{part}:{}", m.id) })
                .on_press(move || pick(&chosen))
                .child(text(name).flex_shrink(0.0).max_w(percentage(0.65)).text_size(theme::ROW).style_when(move || on.get(), |s| s.font_weight(FontWeight::SEMIBOLD)).text_color(theme::FOREGROUND).number_of_lines(1))
                .child(text(about).flex_1().text_size(theme::CAPTION).text_color(theme::DIM).number_of_lines(1))
                .child(when(uses, || ui::glyph("check", 14.0, theme::ACCENT))),
        )
        .child(when(move || on.get() && !levels.is_empty(), {
            let levels = m.levels.clone();
            move || {
                levels.iter().fold(view().flex_row().flex_wrap().gap(px(6.0)).px(px(12.0)).pb(px(10.0)).test_id("levels"), |all, l| {
                    let (id, level, this) = (id.clone(), l.clone(), l.clone());
                    let on = move || at.with(|a| a.as_ref().is_some_and(|a| a.1 == this));
                    let on = computed(on);
                    all.child(
                        view()
                            .h(px(30.0))
                            .px(px(12.0))
                            .rounded(px(15.0))
                            .justify_center()
                            .border_1()
                            .border_color(move || if on.get() { theme::now(theme::ACCENT) } else { theme::now(theme::BORDER) })
                            .bg(move || theme::now(if on.get() { theme::ACCENT } else { theme::POPOVER }))
                            .active(|s| s.opacity(0.7))
                            .role(AccessibilityRole::Radio)
                            .accessibility_state(move || AccessibilityState { selected: on.get(), ..Default::default() })
                            .test_id(&format!("level:{l}"))
                            .on_press(move || {
                                ui::felt(ui::Felt::Turned);
                                picked.set(Some((id.clone(), level.clone())));
                            })
                            .child(text(level_said(l)).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(move || theme::now(if on.get() { theme::ACCENT_FOREGROUND } else { theme::MUTED }))),
                    )
                })
            }
        }))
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
        assert_eq!(keys(Some("magpie/asr"), "")[..5], ["# Now", "now:magpie/asr", "# Lately", "lately:xai/m1", "# Of(\"local\")"]);
        assert_eq!(keys(Some("magpie/asr"), "MAGPIE luna"), ["# Of(\"magpie\")", "all:magpie/auto/gpt-6-luna"]);
        assert_eq!((level_for(&all.models[0], "high"), level_for(&all.models[0], "max"), level_for(&all.models[3], "max")), ("high".into(), "high".into(), String::new()));
    }
}
