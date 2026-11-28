//! The desktop app's window (macOS, [`crate::desktop`]): the roster on
//! the left (the main agent, the persistent bots, the one-off bots at
//! work), what is picked in the middle, and the pages pushed over it
//! there. Narrower than [`NARROW`], the roster is a drawer. The right
//! column ([`crate::panel`]) is beside the middle from 1100 pt, opened
//! over it by the header's button when narrower.

use crate::avatar::avatar;
use crate::lead::Lead;
use crate::live::Live;
use crate::nav::{self, Route};
use crate::prefs::Prefs;
use crate::theme::{self, desk};
use crate::bot_view::{self, Main, Shown};
use crate::{bots, home, lead, panel, ui, workspace};
use herdc_engine::AgentView;
use nsh_core::color::rgba;
use nsh_core::desktop::TitleBarStyle;
use nsh_core::element::desktop::{set_title_bar, title_bar};
use nsh_core::prelude::*;
use yonder_model::bots::BotRow;

/// Narrower than this (points), the roster is a drawer.
pub const NARROW: f32 = 760.0;

/// Whether a window `width` wide keeps the roster on its left.
pub fn docked(width: f32) -> bool {
    width >= NARROW
}

/// What the middle shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Pick {
    #[default]
    Lead,
    Bot(String),
    /// The spaces and their terminals, as the phone's Spaces tab.
    Terminals,
}

pub fn picked() -> Signal<Pick> {
    global::<Pick>()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Drawer(bool);

fn drawer() -> Signal<Drawer> {
    global::<Drawer>()
}

/// Picks `to`: the pages over the middle go, the drawer closes.
pub fn go(to: Pick) {
    nav::truncate(0);
    drawer().set(Drawer(false));
    panel::open().set(panel::Open(false));
    if picked().with_untracked(|p| *p != to) {
        bot_view::level().set(bot_view::Level::Off);
        bot_view::tab().set(bot_view::Tab::Talk);
        picked().set(to);
    }
}

/// The persistent bots in the roster's order (for ⌘2..⌘9).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Members(pub Vec<String>);

pub fn members() -> Signal<Members> {
    global::<Members>()
}

/// Where a ⌘ key goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shortcut {
    Pick(Pick),
    Settings,
}

/// What ⌘`key` goes to: 1 the main agent, 2 to 9 the persistent bots in
/// the roster's order, `,` Settings.
pub fn shortcut(key: char, members: &[String]) -> Option<Shortcut> {
    match key {
        '1' => Some(Shortcut::Pick(Pick::Lead)),
        '2'..='9' => members.get(key as usize - '2' as usize).map(|m| Shortcut::Pick(Pick::Bot(m.clone()))),
        ',' => Some(Shortcut::Settings),
        _ => None,
    }
}

/// The digits that go somewhere now, and where (the menu's items).
pub fn shortcuts(members: &[String]) -> Vec<(char, Pick)> {
    ('1'..='9')
        .filter_map(|k| match shortcut(k, members)? {
            Shortcut::Pick(p) => Some((k, p)),
            Shortcut::Settings => None,
        })
        .collect()
}

/// One row of the roster.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Member {
    pub name: String,
    /// What its face shows ([`crate::avatar::face`]).
    pub look: &'static str,
    /// Its state and machine; or what it needs of the owner (`alert`).
    pub sub: String,
    pub alert: bool,
    pub pick: Pick,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Roster {
    pub lead: Member,
    pub members: Vec<Member>,
    pub active: Vec<Member>,
    /// Why the bots may be wrong or old, in gray.
    pub note: Option<String>,
}

/// The persistent bots (not the one named as the main agent is) and the
/// one-off bots starting or running, in `rows`' order.
fn groups<'r>(rows: &'r [BotRow], lead: Option<&str>) -> (Vec<&'r BotRow>, Vec<&'r BotRow>) {
    let persistent = rows.iter().filter(|r| r.valid && r.kind == "persistent" && Some(r.name.as_str()) != lead).collect();
    let active = rows.iter().filter(|r| r.valid && r.kind == "oneoff" && matches!(r.state.as_str(), "starting" | "ready")).collect();
    (persistent, active)
}

/// A bot's face: its state; ready, at work or waiting as its terminal is.
fn look(state: &str, terminal: Option<&str>) -> &'static str {
    match (state, terminal) {
        ("ready", Some("working")) => "working",
        ("ready", Some("blocked")) => "blocked",
        ("ready", _) => "ready",
        ("starting", _) => "starting",
        ("failed", _) => "failed",
        ("paused", _) => "paused",
        ("stopped", _) => "stopped",
        ("gone", _) => "gone",
        _ => "unknown",
    }
}

/// A face's state in words.
fn word(look: &str) -> &'static str {
    match look {
        "working" => t!("Working"),
        "ready" | "idle" | "done" => t!("Idle"),
        "blocked" => t!("Needs you"),
        other => bots::state_word(other),
    }
}

fn member(name: String, look: &'static str, machine: &str, reason: Option<&str>, pick: Pick) -> Member {
    let alert = crate::avatar::face(look).alert;
    let said = match (alert, reason) {
        (true, Some(why)) if !why.is_empty() => why.to_owned(),
        _ => word(look).to_owned(),
    };
    let sub = if machine.is_empty() { said } else { format!("{said} · {machine}") };
    Member { name, look, sub, alert, pick }
}

/// The main agent's row: as its terminal is, else not running; none
/// chosen, the way to choose.
fn lead_member(kept: Option<&Lead>, found: Option<&AgentView>, here: &str) -> Member {
    match (kept, found) {
        (kept, Some(a)) => {
            let name = kept.map(Lead::name).filter(|n| !n.is_empty()).unwrap_or_else(|| a.space_name.clone());
            let look = match a.status {
                "working" => "working",
                "blocked" => "blocked",
                _ => "idle",
            };
            member(name, look, a.machine.as_deref().unwrap_or(here), None, Pick::Lead)
        }
        (Some(kept), None) => member(kept.name(), "stopped", "", None, Pick::Lead),
        (None, None) => Member { name: t!("Main agent").into(), look: "stopped", sub: t!("Choose an agent").into(), alert: false, pick: Pick::Lead },
    }
}

fn roster(live: &Live) -> Memo<Roster> {
    let prefs = use_context::<Prefs>().expect("prefs");
    let computer = live.computer.id();
    let here = live.computer.place();
    let (found, listed, world) = (lead::found(live), bots::listed(live), live.view);
    computed(move || {
        let kept = prefs.lead(&computer);
        let lead = found.with(|f| lead_member(kept.as_ref(), f.as_ref(), &here));
        let (rows, note) = listed.get();
        let lead_name = kept.as_ref().map(Lead::name);
        let (persistent, active) = groups(&rows, lead_name.as_deref());
        let terminal = |address: &Option<String>| -> Option<&'static str> {
            let address = address.as_deref()?;
            world.with(|v| v.agents.iter().find(|a| a.address == address).map(|a| a.status).or_else(|| {
                v.terminals.iter().find(|t| t["address"] == address).and_then(|t| match t["status"].as_str() {
                    Some("working") => Some("working"),
                    Some("blocked") => Some("blocked"),
                    _ => None,
                })
            }))
        };
        let row = |r: &&BotRow| {
            let machine = if r.machine == "local" || r.machine.is_empty() { here.clone() } else { r.machine.clone() };
            let reason = (r.state == "failed").then(|| r.reason.clone().unwrap_or_else(|| t!("Failed").into()));
            member(r.name.clone(), look(&r.state, terminal(&r.address)), &machine, reason.as_deref(), Pick::Bot(r.name.clone()))
        };
        Roster { lead, members: persistent.iter().map(row).collect(), active: active.iter().map(row).collect(), note }
    })
}

/// The window: the roster beside `stack` (the picked page and the pages
/// over it), or a drawer over it when narrow.
pub fn frame(live: Live, stack: impl IntoElement) -> impl IntoElement {
    // The window's buttons sit in the roster's first line; the computers'
    // page (none open) has the system's bar again.
    set_title_bar(TitleBarStyle::Hidden, Some(px(desk::HEADER)));
    cleanup(|| set_title_bar(TitleBarStyle::Default, None));
    spawn(bots::keep_reading(live.clone()));
    spawn(panel::keep_reading(live.clone()));
    let roster = roster(&live);
    effect(move || {
        let names: Vec<String> = roster.with(|r| r.members.iter().map(|m| m.name.clone()).collect());
        if members().with_untracked(|m| m.0 != names) {
            members().set(Members(names));
        }
    });
    let wide = computed(|| docked(window().width.0));
    let covered = computed(|| nav::routes().with(|r| !r.0.is_empty()));
    let side = live.clone();
    view()
        .flex_1()
        .flex_row()
        .bg(desk::BG)
        .child(when(move || wide.get(), move || sidebar(side.clone(), roster, false)))
        // Narrow, a page over the middle starts under the window's buttons.
        .child(view().flex_1().pt(move || if !wide.get() && covered.get() { title_bar().top } else { px(0.0) }).child(stack))
        .child(when(move || !wide.get() && drawer().get().0, move || {
            view()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .flex_row()
                .test_id("roster-drawer")
                .child(sidebar(live.clone(), roster, true))
                .child(view().flex_1().bg(rgba(0x00000033)).role(AccessibilityRole::Button).label(t!("Close")).on_press(|| drawer().set(Drawer(false))))
        }))
}

/// The roster: the brand line (the window's buttons on its left), the
/// main agent, the persistent bots, the one-off bots at work; the
/// terminals and Settings at its foot.
fn sidebar(live: Live, roster: Memo<Roster>, drawn: bool) -> View {
    view()
        .w(px(desk::SIDEBAR))
        .h_full()
        .bg(desk::WING)
        .border_r_1()
        .border_color(desk::LINE)
        .test_id(if drawn { "roster-drawn" } else { "roster" })
        .child(
            view()
                .flex_row()
                .items_center()
                .h(px(desk::HEADER))
                .pl(move || px(title_bar().left.0 + 12.0))
                .window_drag(true)
                .child(text("Yonder").text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).number_of_lines(1)),
        )
        .child(scroll().flex_1().child(dynamic(move || {
            let r = roster.get();
            let mut list = view().px(desk::S8).pb(desk::S8).child(heading(t!("Lead").into())).child(row(r.lead));
            if !r.members.is_empty() {
                list = list.child(heading(format!("{} · {}", t!("Members"), r.members.len()))).children(r.members.into_iter().map(row));
            }
            if !r.active.is_empty() {
                list = list.child(heading(format!("{} · {}", t!("At work"), r.active.len()))).children(r.active.into_iter().map(row));
            }
            if let Some(note) = r.note {
                list = list.child(view().px(px(10.0)).pt(desk::S8).test_id("roster-note").child(text(note).text_size(desk::CAPTION).text_color(desk::INK3).number_of_lines(3)));
            }
            list.into_element()
        })))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(desk::S4)
                .px(desk::S8)
                .h(px(44.0))
                .border_t_1()
                .border_color(desk::LINE)
                .child(foot("terminal", t!("Terminals"), None, "roster-terminals", || go(Pick::Terminals)))
                .child(foot("settings", t!("Settings"), Some("⌘,"), "roster-settings", move || {
                    let _ = &live;
                    drawer().set(Drawer(false));
                    if nav::routes().with_untracked(|r| r.0.last() != Some(&Route::Settings)) {
                        nav::push(Route::Settings);
                    }
                })),
        )
}

fn heading(words: String) -> View {
    view().px(px(10.0)).pt(desk::S12).pb(px(5.0)).child(text(words).text_size(desk::SMALL).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK3).number_of_lines(1))
}

/// A roster row: face, name, state and machine (amber, and `!` at its
/// end, when it needs the owner); the picked one on `sel`.
fn row(m: Member) -> View {
    let (pick, mine) = (m.pick.clone(), m.pick.clone());
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .py(px(7.0))
        .mb(px(2.0))
        .rounded(px(9.0))
        .bg(move || if picked().with(|p| *p == mine) { theme::now(desk::SEL) } else { Hsla::transparent_black() })
        .hover(|s| s.bg(desk::BG3))
        .cursor_pointer()
        .role(AccessibilityRole::Button)
        .label(format!("{}, {}", m.name, m.sub))
        .test_id(&format!("roster:{}", m.name))
        .on_press(move || go(pick.clone()))
        .child(avatar(&m.name, m.look, 34.0))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(1.0))
                .child(text(m.name).text_size(desk::ROW).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).number_of_lines(1))
                .child(text(m.sub).text_size(desk::CAPTION).font_weight(if m.alert { FontWeight::MEDIUM } else { FontWeight::NORMAL }).text_color(if m.alert { desk::AMBER } else { desk::INK2 }).number_of_lines(1)),
        )
        .children(m.alert.then(|| {
            view()
                .w(px(16.0))
                .h(px(16.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(desk::AMBER)
                .bg(desk::AMBER_TINT)
                .items_center()
                .justify_center()
                .child(text("!").text_size(px(10.0)).font_weight(FontWeight::BOLD).text_color(desk::AMBER))
        }))
}

/// The bot's tabs: its conversation, its settings (details and buttons).
fn tabs() -> View {
    let tab = |which: bot_view::Tab, words: &'static str, id: &'static str| {
        view()
            .px(desk::S12)
            .h(px(24.0))
            .rounded(px(6.0))
            .items_center()
            .justify_center()
            .bg(move || if bot_view::tab().get() == which { theme::now(desk::BG) } else { Hsla::transparent_black() })
            .cursor_pointer()
            .role(AccessibilityRole::Tab)
            .label(words)
            .accessibility_state(move || AccessibilityState { selected: bot_view::tab().get() == which, ..Default::default() })
            .test_id(id)
            .on_press(move || bot_view::tab().set(which))
            .child(text(words).text_size(desk::CALLOUT).text_color(desk::INK).number_of_lines(1))
    };
    view()
        .flex_row()
        .p(px(2.0))
        .rounded(desk::R_ROW)
        .bg(desk::BG3)
        .child(tab(bot_view::Tab::Talk, t!("Conversation"), "tab-talk"))
        .child(tab(bot_view::Tab::Settings, t!("Settings"), "tab-settings"))
}

/// The header's terminal button: the accent's while the terminal works
/// (status); pressed, the terminal beside (preview) or over (takeover).
fn terminal_button(working: bool, talks: bool) -> View {
    let open = computed(|| bot_view::level().get() != bot_view::Level::Off);
    view()
        .w(px(30.0))
        .h(px(30.0))
        .rounded(desk::R_ROW)
        .items_center()
        .justify_center()
        .bg(move || if open.get() { theme::now(desk::ACCENT_TINT) } else { Hsla::transparent_black() })
        .hover(|s| s.bg(desk::BG3))
        .cursor_pointer()
        .role(AccessibilityRole::Button)
        .label(t!("Terminal"))
        .test_id(if working { "header-terminal-working" } else { "header-terminal" })
        .on_press(move || bot_view::level().update(|l| *l = bot_view::toggled(*l, window().width.0, talks)))
        .child(dynamic(move || ui::glyph("terminal", 16.0, if working || open.get() { desk::ACCENT } else { desk::INK2 }).into_element()))
}

/// One of the roster's two ways out at its foot.
fn foot(icon: &'static str, words: &'static str, key: Option<&'static str>, id: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .flex_1()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(desk::S8)
        .h(px(30.0))
        .rounded(desk::R_ROW)
        .hover(|s| s.bg(desk::BG3))
        .cursor_pointer()
        .role(AccessibilityRole::Button)
        .label(words)
        .test_id(id)
        .on_press(press)
        .child(ui::glyph(icon, 14.0, desk::INK2))
        .child(text(words).flex_shrink(1.0).text_size(desk::CALLOUT).text_color(desk::INK2).number_of_lines(1))
        .children(key.map(|k| text(k).text_size(px(11.0)).text_color(desk::INK3).number_of_lines(1)))
}

/// The picked one's terminal while it runs.
#[derive(Clone, Debug, PartialEq)]
struct Computer {
    address: String,
    /// It works now (the header's button lit).
    working: bool,
    /// The middle shows a conversation, not this terminal.
    talks: bool,
}

fn computer(live: &Live) -> Memo<Option<Computer>> {
    let (found, listed, world) = (lead::found(live), bots::listed(live), live.view);
    let talking = computed(|| crate::chat::talking().get().0);
    computed(move || match picked().get() {
        Pick::Lead => found.with(|f| f.as_ref().map(|a| Computer { address: a.address.clone(), working: a.status == "working", talks: crate::chat::readable(a) && talking.get() })),
        Pick::Bot(name) => {
            let address = listed.with(|(rows, _)| rows.iter().find(|r| r.name == name && r.state == "ready").and_then(|r| r.address.clone()))?;
            world.with(|v| {
                let t = v.terminals.iter().find(|t| t["address"] == address.as_str() && t["state"].as_str() != Some("finished"))?;
                let talks = crate::chat::readable_record(t);
                Some(Computer { address: address.clone(), working: t["status"].as_str() == Some("working"), talks })
            })
        }
        Pick::Terminals => None,
    })
}

/// What bot `name`'s conversation tab shows (None: not listed yet), and
/// the action running on it.
type Acting = (Option<&'static str>, Option<String>);
fn bot_main(live: &Live, name: String) -> Memo<(Option<Main>, Acting)> {
    let (listed, world) = (bots::listed(live), live.view);
    computed(move || {
        let row = listed.with(|(rows, _)| rows.iter().find(|r| r.name == name).cloned());
        let main = row.map(|row| {
            world.with(|v| {
                let address = row.address.as_deref();
                let record = address.and_then(|a| v.terminals.iter().find(|t| t["address"] == a && t["state"].as_str() != Some("finished")));
                bot_view::main_of(&row, record.is_some(), record.is_some_and(crate::chat::readable_record))
            })
        });
        (main, bots::acting(&name))
    })
}

/// The middle's own page: its header (the picked one's face, name, state
/// and machine), then the main agent's conversation, a bot's (or its
/// settings), or the spaces; the picked one's terminal beside it or over
/// it, as the header's button says.
pub fn stage(live: Live) -> impl IntoElement {
    let computer = computer(&live);
    // What the person looks at, as the phone's home says it.
    {
        let (engine, routes) = (live.engine.clone(), nav::routes());
        let was = stored(None::<Vec<String>>);
        effect(move || {
            let looking = match routes.with(|r| r.0.last().cloned()) {
                None => Some(computer.with(|c| c.iter().map(|c| c.address.clone()).collect())),
                Some(Route::Workspace) => None,
                _ => Some(Vec::new()),
            };
            if was.replace(looking.clone()) != looking {
                engine.set_looking(looking);
            }
        });
    }
    let place = computed(move || {
        let (address, talks) = computer.with(|c| c.as_ref().map_or((None, false), |c| (Some(c.address.clone()), c.talks)));
        let at = if address.is_some() { bot_view::shown(bot_view::level().get(), window().width.0, talks) } else { Shown::Nowhere };
        (at, address)
    });
    let roster = roster(&live);
    let shown = live.clone();
    let aside = live.clone();
    let beside = computed(|| panel::beside(window().width.0));
    view()
        .flex_1()
        .bg(desk::BG)
        .child(header(live.clone(), computer))
        .child(workspace::link_banner(live.clone()))
        .child(dynamic(move || match place.get() {
            (Shown::Full, Some(address)) => {
                let name = match picked().get_untracked() {
                    Pick::Bot(name) => name,
                    _ => roster.with_untracked(|r| r.lead.name.clone()),
                };
                bot_view::takeover(shown.clone(), name, address).into_element()
            }
            // The terminal's preview in the right column's place; the
            // column narrower over the middle, by the header's button.
            (at, address) => {
                let side = address.filter(|_| at == Shown::Side).map(|a| bot_view::side(shown.clone(), a));
                let column = (side.is_none() && beside.get()).then(|| panel::panel(aside.clone(), roster, false));
                let over = (side.is_none() && !beside.get() && panel::open().get().0).then(|| panel::panel(aside.clone(), roster, true));
                view().flex_1().flex_row().child(middle(shown.clone())).children(side).children(column).children(over).into_element()
            }
        }))
}

/// The header's button for the right column, narrower than it needs: a
/// count of what needs the owner on it.
fn panel_button(needs: usize) -> View {
    let open = computed(|| panel::open().get().0);
    view()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .px(desk::S8)
        .h(px(30.0))
        .rounded(desk::R_ROW)
        .bg(move || if open.get() { theme::now(desk::ACCENT_TINT) } else { Hsla::transparent_black() })
        .hover(|s| s.bg(desk::BG3))
        .cursor_pointer()
        .role(AccessibilityRole::Button)
        .label(if needs > 0 { t!("{} need you", needs) } else { t!("Needs you and reminders").to_owned() })
        .test_id("panel-button")
        .on_press(|| panel::open().update(|o| o.0 = !o.0))
        .child(ui::glyph("bell", 15.0, if needs > 0 { desk::AMBER } else { desk::INK2 }))
        .children((needs > 0).then(|| text(needs.to_string()).text_size(desk::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(desk::AMBER)))
}

/// The picked one's own page in the middle.
fn middle(live: Live) -> View {
    view().flex_1().child(dynamic(move || match picked().get() {
        Pick::Lead => lead::lead_page(live.clone()).into_element(),
        Pick::Bot(name) => {
            let main = bot_main(&live, name.clone());
            let live = live.clone();
            dynamic(move || match bot_view::tab().get() {
                bot_view::Tab::Settings => scroll().flex_1().bg(theme::CANVAS).child(bots::bot_details(live.clone(), name.clone())).into_element(),
                bot_view::Tab::Talk => {
                    let (live, name) = (live.clone(), name.clone());
                    dynamic(move || match main.get().0 {
                        Some(m) => bot_view::talk(live.clone(), name.clone(), m).into_element(),
                        None => view().flex_1().into_element(),
                    })
                    .into_element()
                }
            })
            .into_element()
        }
        Pick::Terminals => scroll().flex_1().bg(theme::CHROME).child(view().pb(px(8.0)).child(home::spaces(live.clone(), signal(false)))).into_element(),
    }))
}

/// The middle's header, 52 pt, a handle for the window: narrow, the
/// roster's button first (after the window's buttons).
fn header(live: Live, computer: Memo<Option<Computer>>) -> View {
    let roster = roster(&live);
    let wide = computed(|| docked(window().width.0));
    let prefs = use_context::<Prefs>().expect("prefs");
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(desk::HEADER))
        .pl(move || px(if wide.get() { 16.0 } else { title_bar().left.0 + 8.0 }))
        .pr(desk::S8)
        .bg(desk::BG)
        .border_b_1()
        .border_color(desk::LINE)
        .window_drag(true)
        .child(when(move || !wide.get(), || {
            view()
                .flex_shrink(0.0)
                .px(px(10.0))
                .h(px(28.0))
                .rounded(desk::R_ROW)
                .border_1()
                .border_color(desk::LINE2)
                .items_center()
                .justify_center()
                .window_drag(false)
                .role(AccessibilityRole::Button)
                .label(t!("Roster"))
                .test_id("roster-button")
                .on_press(|| drawer().set(Drawer(true)))
                .child(text(t!("Roster")).text_size(desk::CALLOUT).text_color(desk::INK).number_of_lines(1))
        }))
        .child(dynamic(move || {
            let r = roster.get();
            let r_all = r.clone();
            let m = match picked().get() {
                Pick::Lead => Some(r.lead),
                Pick::Bot(name) => r.members.into_iter().chain(r.active).find(|m| m.name == name).or(Some(Member { name, look: "unknown", ..Member::default() })),
                Pick::Terminals => None,
            };
            let Some(m) = m else {
                return view()
                    .flex_1()
                    .flex_row()
                    .items_center()
                    .child(text(t!("Terminals")).flex_1().text_size(desk::TITLE).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).number_of_lines(1))
                    .child(view().window_drag(false).child(home::new_space_button(live.clone())))
                    .into_element();
            };
            let mut who = view()
                .flex_1()
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .test_id("stage-header")
                .child(avatar(&m.name, m.look, 28.0))
                .child(text(m.name.clone()).flex_shrink(0.0).max_w(percentage(0.5)).text_size(desk::TITLE).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).number_of_lines(1))
                .child(text(m.sub.clone()).flex_shrink(1.0).text_size(desk::CAPTION).text_color(if m.alert { desk::AMBER } else { desk::INK3 }).number_of_lines(1));
            if m.pick == Pick::Lead {
                let live = live.clone();
                who = who.window_drag(false).cursor_pointer().role(AccessibilityRole::Button).label(t!("Main agent: {}", m.name)).on_press(move || lead::choose(prefs, live.clone()));
            }
            let bot = match &m.pick {
                Pick::Bot(name) => Some(name.clone()),
                _ => None,
            };
            let mut right = view().flex_row().flex_shrink(0.0).items_center().gap(desk::S8).window_drag(false);
            if let Some(name) = &bot {
                right = right.child(tabs());
                if m.look == "working" {
                    let (live, name) = (live.clone(), name.clone());
                    let held = untracked(|| bots::acting(&name).0.is_some());
                    right = right.child(bot_view::button(t!("Interrupt").into(), false, "header-stop", held, move || bots::act(&live, "stop", &name)));
                }
            }
            let lit = computer.get().map(|c| terminal_button(c.working, c.talks));
            right = right.children(lit);
            if !panel::beside(window().width.0) {
                right = right.child(panel_button(panel::sorted(&r_all).0.len()));
            }
            view().flex_1().min_w(px(0.0)).flex_row().items_center().gap(desk::S8).child(who).child(right).into_element()
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(name: &str, kind: &str, state: &str) -> BotRow {
        BotRow { name: name.into(), valid: true, kind: kind.into(), state: state.into(), machine: "local".into(), ..BotRow::default() }
    }

    #[test]
    fn breakpoint_docks_the_roster_from_760pt() {
        assert!(docked(760.0));
        assert!(docked(1100.0));
        assert!(docked(1440.0));
        assert!(!docked(759.5));
    }

    #[test]
    fn narrow_window_turns_the_roster_into_a_drawer() {
        for width in [390.0, 600.0, 759.0] {
            assert!(!docked(width), "{width}");
        }
    }

    #[test]
    fn shortcut_keys_go_to_the_lead_the_members_and_settings() {
        let members: Vec<String> = ["ops", "trainer"].map(String::from).into();
        assert_eq!(shortcut('1', &members), Some(Shortcut::Pick(Pick::Lead)));
        assert_eq!(shortcut('2', &members), Some(Shortcut::Pick(Pick::Bot("ops".into()))));
        assert_eq!(shortcut('3', &members), Some(Shortcut::Pick(Pick::Bot("trainer".into()))));
        assert_eq!(shortcut('4', &members), None);
        assert_eq!(shortcut(',', &members), Some(Shortcut::Settings));
        assert_eq!(shortcut('0', &members), None);
        assert_eq!(shortcut('k', &members), None);
        // Nine at most: ⌘9 is the eighth member.
        let many: Vec<String> = (0..12).map(|n| format!("b{n}")).collect();
        assert_eq!(shortcut('9', &many), Some(Shortcut::Pick(Pick::Bot("b7".into()))));
        let keys: Vec<char> = shortcuts(&many).into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ['1', '2', '3', '4', '5', '6', '7', '8', '9']);
        assert_eq!(shortcuts(&[]), [('1', Pick::Lead)]);
    }

    #[test]
    fn roster_lists_persistent_bots_but_the_lead_and_one_off_bots_at_work() {
        let rows = [
            bot("builder", "oneoff", "ready"),
            bot("nova", "persistent", "ready"),
            bot("ops", "persistent", "paused"),
            bot("reviewer", "oneoff", "stopped"),
            bot("scout", "oneoff", "starting"),
            BotRow { valid: false, ..bot("broken", "persistent", "stopped") },
            bot("trainer", "persistent", "failed"),
        ];
        let names = |v: Vec<&BotRow>| v.into_iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        let (persistent, active) = groups(&rows, Some("nova"));
        assert_eq!(names(persistent), ["ops", "trainer"]);
        assert_eq!(names(active), ["builder", "scout"]);
        let (persistent, _) = groups(&rows, None);
        assert_eq!(names(persistent), ["nova", "ops", "trainer"]);
    }

    #[test]
    fn avatar_state_of_a_bot_follows_its_terminal_while_ready() {
        assert_eq!(look("ready", Some("working")), "working");
        assert_eq!(look("ready", Some("blocked")), "blocked");
        assert_eq!(look("ready", Some("idle")), "ready");
        assert_eq!(look("ready", None), "ready");
        assert_eq!(look("starting", None), "starting");
        assert_eq!(look("paused", Some("working")), "paused");
        assert_eq!(look("whatever", None), "unknown");
        // Failed says why, in amber, with its machine (the words of the
        // other states need the app's language: the headless test's).
        let m = member("trainer".into(), "failed", "gpu-box", Some("not ready in 90s"), Pick::Bot("trainer".into()));
        assert!(m.alert);
        assert_eq!(m.sub, "not ready in 90s · gpu-box");
        assert_eq!(member("ops".into(), "blocked", "", Some("Hooks need review"), Pick::Lead).sub, "Hooks need review");
    }
}
