//! The app on a Mac (docs/adr/0073): whom one talks to on the left, the
//! conversation in the middle, and beside it, when asked for, one thing to
//! look at. The pages are the phone's; what is where, and the keys, are
//! the desktop's own. What it shows is Herdr's and Yonder's: of its own it
//! keeps only how it looks.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::nav::{self, Route};
use crate::pick::{Icon, Item, Section};
use crate::prefs::Prefs;
use crate::{agents, bots, chat, face, jobs, lasts, matters, palette, theme, ui};
use herdc_engine::tools::Place;
use herdc_engine::View as World;
use nsh_base::nav_stack;
use nsh_core::desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes};
use nsh_core::element::desktop::{self, current_window, set_application_menu, MenuItem};
use nsh_core::keymap::When;
use nsh_core::platform::Lifecycle;
use nsh_core::prelude::*;
use serde_json::{json, Value};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The top bar, the window's buttons in it.
const BAR: f32 = 46.0;
const LEFT: f32 = 250.0;
/// The page beside the conversation: at first, at least; and what the
/// conversation keeps.
const BESIDE: f32 = 460.0;
const BESIDE_LEAST: f32 = 320.0;
const TALK_LEAST: f32 = 380.0;
/// A conversation's words are at most this wide.
const COLUMN: f32 = 760.0;

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
}

/// Whether the app is a desktop's window: known from its start.
pub fn on() -> bool {
    ON.with(Cell::get)
}

/// Asked once, as the app starts.
pub fn begin() -> bool {
    let desktop = try_os().is_some_and(|os| os.is_desktop());
    ON.with(|on| on.set(desktop));
    desktop
}

/// Whether the app shows: on a desktop, beside another app's window too.
/// What it shows goes on then; what the person saw is another matter
/// (only in front).
pub fn in_sight() -> bool {
    match lifecycle() {
        Lifecycle::Active => true,
        Lifecycle::Inactive => on(),
        Lifecycle::Background => false,
    }
}

/// The left column is put away.
#[derive(Clone, Copy, Default, PartialEq)]
struct Folded(bool);

/// The left column isn't shown: put away, or no room for it while a page
/// is beside the conversation.
fn away() -> bool {
    global::<Folded>().get().0 || window().width.0 < LEFT + TALK_LEAST + BESIDE_LEAST && nav::routes().with(|r| r.0.iter().any(|r| !r.talk()))
}

/// The left column, put away or back: with no room for both, instead of
/// the page beside.
fn turn_left() {
    let folds = !untracked(away);
    global::<Folded>().set(Folded(folds));
    if !folds && untracked(away) {
        nav::truncate(0);
    }
}

/// What ⌘K opens is open.
#[derive(Clone, Copy, Default, PartialEq)]
struct Finding(bool);

/// Asked to find words in the conversation, so many times.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Find(pub u32);

/// `inside`, no wider than words read well at, in the middle.
pub fn column(inside: View) -> View {
    if on() { inside.w_full().max_w(px(COLUMN + 48.0)).self_center() } else { inside }
}

/// The app's one window. Closed, it is only out of sight: the app goes on,
/// and tells what comes; the Dock brings it back.
pub fn framed<E: IntoElement + 'static>(contents: fn() -> E) -> impl IntoElement {
    let mut bar = TitleBarOptions::default();
    (bar.style, bar.height) = (TitleBarStyle::Hidden, Some(px(BAR)));
    let mut look = WindowAttributes::default();
    (look.title_bar, look.min_size, look.close_on_press) = (Some(bar), Some(Some(size(px(720.0), px(460.0)))), Some(false));
    desktop::window().id("main").title("Yonder").default_size(size(px(1240.0), px(820.0))).restore_bounds(true).attributes(look).content(move || {
        let this = current_window();
        let (hides, shows) = (this.clone(), this.clone());
        this.on_close_press(move |_| hides.hide());
        desktop::on_reopen(move || {
            shows.show();
            shows.focus();
        });
        contents()
    })
}

// ---- whom one talks to ------------------------------------------------------

/// One conversation in the left column.
#[derive(Clone, Debug, PartialEq)]
struct Talk {
    route: Route,
    name: String,
    status: &'static str,
    program: Value,
}

/// A project (Herdr's space, else the folder) and who works in it.
#[derive(Clone, Debug, PartialEq)]
struct Project {
    name: String,
    talks: Vec<Talk>,
}

fn labelled(t: &Value, label: &str) -> bool {
    t["labels"][label].as_str().is_some_and(|l| !l.is_empty())
}

/// What an agent is called: what its conversation is about, as it says
/// itself; else its terminal's title, its tab's name, what runs.
fn called(v: &World, t: &Value, project: &str) -> String {
    let program = t["program"]["name"].as_str().unwrap_or_default();
    let said = t["report"]["title"].as_str().map(str::trim).unwrap_or_default();
    if !said.is_empty() {
        return said.to_owned();
    }
    let title = ui::title(t["title"].as_str().unwrap_or_default());
    // Pi's own says where it is, a shell's who and where.
    if !title.starts_with("π - ") && !title.contains('@') && !title.starts_with(['~', '/']) {
        let title = ui::without(&title, &[project.to_owned()]);
        if title.chars().count() > 2 && !title.eq_ignore_ascii_case(program) {
            return title;
        }
    }
    let address = t["address"].as_str().unwrap_or_default();
    let tab = v.spaces.iter().flat_map(|s| &s.tabs).find(|tab| tab.named && tab.panes.iter().any(|p| p.terminal.as_deref() == Some(address)));
    let own = t["name"].as_str().filter(|n| !n.is_empty()).map(str::to_owned);
    tab.map(|t| t.name.clone()).or(own).unwrap_or_else(|| if program.is_empty() { address.to_owned() } else { program.to_owned() })
}

/// Whether terminal `t` has a row among the projects: no bot (it has one of
/// its own), nor what Yonder or another agent started (it is seen from its
/// job, or its agent).
pub fn lists(t: &Value) -> bool {
    let started = t["parent"].as_str().is_some_and(|p| !p.is_empty()) || labelled(t, "yonder.job") || labelled(t, "yonder.worker");
    t["state"] != "finished" && bots::bot_of(t).is_none() && !started && chat::readable_record(t)
}

/// The agents to talk to ([`lists`]), by project, in Herdr's order.
fn projects(v: &World) -> Vec<Project> {
    let mut out: Vec<(usize, Project)> = Vec::new();
    for t in &v.terminals {
        let Some(address) = t["address"].as_str() else { continue };
        if !lists(t) {
            continue;
        }
        let space = crate::search::space_of(v, t, 0);
        let folder = t["folder"].as_str().unwrap_or_default().trim_end_matches('/');
        let name = space.map(|s| s.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| folder.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("~").to_owned());
        let at = space.and_then(|s| v.spaces.iter().position(|o| o.id == s.id)).unwrap_or(usize::MAX);
        let status = match agents::status_at(v, address) {
            "done" if bots::seen(t) => "idle",
            s => s,
        };
        let talk = Talk { route: Route::Talk(address.to_owned()), name: called(v, t, &name), status, program: t["program"].clone() };
        match out.iter_mut().find(|(_, p)| p.name == name) {
            Some((first, p)) => {
                *first = (*first).min(at);
                p.talks.push(talk);
            }
            None => out.push((at, Project { name, talks: vec![talk] })),
        }
    }
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, p)| p).collect()
}

/// A line of the left column under the bots: a project's name, or one of
/// its agents.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    Project(String, bool, Option<&'static str>),
    Talk(Talk),
}

impl Line {
    fn key(&self) -> String {
        match self {
            Line::Project(name, ..) => format!("p {name}"),
            Line::Talk(t) => t.route.key(),
        }
    }
}

/// The most pressing of `talks`, for a project folded.
fn pressing(talks: &[Talk]) -> Option<&'static str> {
    ["blocked", "done", "working"].into_iter().find(|s| talks.iter().any(|t| t.status == *s))
}

fn lines(all: &[Project], folded: impl Fn(&str) -> bool) -> Vec<Line> {
    all.iter()
        .flat_map(|p| {
            let shut = folded(&p.name);
            let talks = if shut { Vec::new() } else { p.talks.clone() };
            std::iter::once(Line::Project(p.name.clone(), !shut, shut.then(|| pressing(&p.talks)).flatten())).chain(talks.into_iter().map(Line::Talk))
        })
        .collect()
}

/// How a project's fold is kept among [`Prefs::folded`].
fn fold_key(project: &str) -> String {
    format!("project:{project}")
}

/// What the window goes by, made once.
#[derive(Clone)]
struct Desk {
    live: Live,
    bots: Memo<Vec<bots::Row>>,
    projects: Memo<Vec<Project>>,
    lines: Memo<Vec<Line>>,
    /// Whom one talks to now.
    now: Memo<Option<Route>>,
}

impl Desk {
    /// Every conversation as listed, for ⌘1 to ⌘9.
    fn listed(&self) -> Vec<(Route, &'static str)> {
        let bots = self.bots.with_untracked(|b| b.iter().map(|b| (Route::Bot(b.name.clone()), b.found.as_ref().map_or("idle", |f| f.status))).collect::<Vec<_>>());
        let shown = self.lines.with_untracked(|l| l.iter().filter_map(|l| if let Line::Talk(t) = l { Some((t.route.clone(), t.status)) } else { None }).collect::<Vec<_>>());
        bots.into_iter().chain(shown).collect()
    }

    /// The next one after this that waits for the person, else that has
    /// something new; folded away or not.
    fn next_waiting(&self) -> Option<Route> {
        let computer = self.live.computer.id();
        let news = |b: &bots::Row| b.found.as_ref().is_none_or(|f| !f.seen) && lasts::unread(&computer, &b.name);
        let bots = self.bots.with_untracked(|b| {
            b.iter()
                .map(|b| {
                    let status = b.found.as_ref().map_or("idle", |f| f.status);
                    (Route::Bot(b.name.clone()), if status == "blocked" { status } else if untracked(|| news(b)) { "done" } else { "idle" })
                })
                .collect::<Vec<_>>()
        });
        let all: Vec<_> = bots.into_iter().chain(self.projects.with_untracked(|p| p.iter().flat_map(|p| p.talks.iter().map(|t| (t.route.clone(), t.status))).collect::<Vec<_>>())).collect();
        after(&all, self.now.get_untracked().as_ref())
    }

    /// The terminal of whom one talks to.
    fn address(&self) -> Option<String> {
        match self.now.get_untracked()? {
            Route::Bot(bot) => self.live.view.with_untracked(|v| bots::find(v, &bot)).map(|f| f.address),
            Route::Talk(a) | Route::Peek(a) => Some(a),
            _ => None,
        }
    }

    /// The folder the one talked to works in.
    fn place(&self) -> Option<Place> {
        let address = self.address()?;
        let folder = self.live.view.with_untracked(|v| v.terminal(&address).and_then(|t| t["folder"].as_str().map(str::to_owned)))?;
        Some(Place { on: chat::machine_of(&self.live, &address), folder })
    }
}

/// The first of `all` after `now`, around, that is blocked, else done.
fn after(all: &[(Route, &'static str)], now: Option<&Route>) -> Option<Route> {
    let from = all.iter().position(|(r, _)| Some(r) == now).map_or(0, |i| i + 1);
    let around = || (0..all.len()).map(|i| &all[(from + i) % all.len()]).filter(|(r, _)| Some(r) != now);
    ["blocked", "done"].into_iter().find_map(|s| around().find(|(_, is)| *is == s)).map(|(r, _)| r.clone())
}

// ---- the window -------------------------------------------------------------

pub fn connected(live: Live) -> impl IntoElement {
    let prefs = use_context::<Prefs>().expect("prefs");
    let (world, routes) = (live.view, nav::routes());
    let projects = computed(move || world.with(|v| projects(v)));
    let desk = Desk {
        bots: bots::rows(&live),
        lines: computed(move || projects.with(|p| prefs.folded.with(|f| lines(p, |name| f.contains(&fold_key(name)))))),
        projects,
        now: computed(move || routes.with(|r| r.0.first().filter(|r| r.talk()).cloned())),
        live: live.clone(),
    };
    looking(&desk);
    lasts::follow(live.clone(), in_sight);
    // On the Dock, how much waits for the person.
    let waits = matters::waiting(&live);
    effect(move || set_badge(waits.get() as u32));
    // Nobody yet: the one talked to first, or the first there is.
    {
        let (desk, first) = (desk.clone(), bots::chosen(&live));
        effect(move || {
            if desk.now.get().is_none() {
                let found = first.get().or_else(|| desk.bots.with(|b| b.first().map(|b| b.name.clone()))).map(Route::Bot);
                let found = found.or_else(|| desk.projects.with(|p| p.first().and_then(|p| p.talks.first()).map(|t| t.route.clone())));
                if let Some(route) = found {
                    untracked(|| nav::to(route));
                }
            }
        });
    }
    menus(&desk);
    let gone = computed(away);
    let finding = global::<Finding>();
    let wide = signal(BESIDE);
    let beside = computed(move || routes.with(|r| r.0.iter().any(|r| !r.talk())));
    view()
        .flex_1()
        .flex_row()
        .bg(theme::BACKGROUND)
        .child(when(move || !gone.get(), {
            let desk = desk.clone();
            move || left(desk.clone())
        }))
        .child({
            let desk = desk.clone();
            view().flex_1().min_w(px(TALK_LEAST)).child(dynamic(move || match desk.now.get() {
                Some(Route::Bot(bot)) => with_bot(desk.clone(), bot).into_element(),
                Some(Route::Talk(address)) => with_agent(desk.clone(), address).into_element(),
                Some(Route::Peek(address)) => view().flex_1().child(bar(&desk, {
                    let (world, address) = (world, address.clone());
                    move || world.with(|v| v.terminal(&address).map(|t| called(v, t, "")).unwrap_or_default())
                }, String::new, None, false)).child(crate::terminal::terminal(desk.live.engine.clone(), address, crate::terminal::Swipes::Nothing)).into_element(),
                _ => view().flex_1().child(bar(&desk, String::new, String::new, None, false)).into_element(),
            }))
        })
        .child(when(move || beside.get(), {
            let live = live.clone();
            move || right(live.clone(), wide)
        }))
        // Over all of it: toasts, what a command asks for, and ⌘K's list.
        .child(view().absolute().top(px(BAR)).right(px(4.0)).w(px(380.0)).pointer_events(PointerEvents::BoxNone).child(crate::notes::notes(live.clone())))
        .child(ui::prompt_dialog(live.asking, {
            let live = live.clone();
            move |words| live.answered(words)
        }))
        .child(when(move || finding.get().0, move || find_all(desk.clone())))
}

/// What the person looks at, for Herdr's marks and the engine's alerts.
fn looking(desk: &Desk) {
    let (engine, world, now) = (desk.live.engine.clone(), desk.live.view, desk.now);
    let was = stored(None::<Vec<String>>);
    effect(move || {
        let looking: Vec<String> = match now.get() {
            Some(Route::Bot(bot)) => world.with(|v| bots::find(v, &bot)).map(|f| f.address).into_iter().collect(),
            Some(Route::Talk(address) | Route::Peek(address)) => vec![address],
            _ => Vec::new(),
        };
        if was.with(|w| w.as_ref() != Some(&looking)) {
            was.replace(Some(looking.clone()));
            engine.set_looking(Some(looking));
        }
    });
}

/// The menus, and the keys they show; ⌘1 to ⌘9 and Escape.
fn menus(desk: &Desk) {
    let item = |label: &str, keys: &str, act: Rc<dyn Fn()>| MenuItem::new(label).shortcut(keys).shortcut_when(When::Always).on_select(move || act());
    let act = |f: fn(&Desk)| -> Rc<dyn Fn()> {
        let desk = desk.clone();
        Rc::new(move || f(&desk))
    };
    set_application_menu(vec![MenuItem::submenu(
        t!("Go"),
        vec![
            item(t!("Find anything…"), "mod+k", Rc::new(|| global::<Finding>().update(|f| f.0 = !f.0))),
            item(t!("New conversation…"), "mod+n", act(begin_talk)),
            item(t!("Next one waiting"), "mod+alt+a", act(|d| if let Some(r) = d.next_waiting() { nav::to(r) })),
            MenuItem::separator(),
            item(t!("Tasks"), "mod+t", Rc::new(|| toggle(Route::Matters))),
            item(t!("Files"), "mod+shift+e", act(|d| if let Some(p) = d.place() { toggle(Route::Files(p)) })),
            item(t!("Changes"), "mod+shift+g", act(|d| if let Some(p) = d.place() { toggle(Route::Changes(p)) })),
            item(t!("Conversation or terminal"), "mod+j", Rc::new(|| chat::talking().update(|t| t.0 = !t.0))),
            item(t!("Find in the conversation"), "mod+f", Rc::new(|| global::<Find>().update(|f| f.0 += 1))),
            MenuItem::separator(),
            item(t!("Left column"), "mod+b", Rc::new(turn_left)),
            item(t!("Settings…"), "mod+,", Rc::new(|| toggle(Route::Settings))),
        ],
    )]);
    for n in 1..=9usize {
        let desk = desk.clone();
        on_key_with(&format!("mod+{n}"), KeyOptions { when: When::Always, ..Default::default() }, move |_| {
            if let Some((route, _)) = desk.listed().into_iter().nth(n - 1) {
                nav::to(route);
            }
        });
    }
}

/// `route` beside the conversation; there already, away with it.
fn toggle(route: Route) {
    if nav::routes().with_untracked(|r| r.0.contains(&route)) { nav::truncate(0) } else { nav::beside(route) }
}

/// A small button of a bar.
fn press(icon: &'static str, label: &'static str, on: impl Fn() -> bool + Copy + 'static, act: impl Fn() + 'static) -> View {
    view()
        .w(px(30.0))
        .h(px(28.0))
        .rounded(px(7.0))
        .items_center()
        .justify_center()
        .bg(move || if on() { theme::now(theme::SELECTED) } else { Hsla::transparent_black() })
        .hover(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .label(label)
        .accessibility_state(move || AccessibilityState { selected: on(), ..Default::default() })
        .on_press(act)
        .child(ui::glyph(icon, 16.0, theme::MUTED))
}

/// The bar over the middle: whom one talks to, how it is, and what may be
/// opened. The window is moved by it.
fn bar(desk: &Desk, name: impl Fn() -> String + 'static, how: impl Fn() -> String + 'static, before: Option<AnyElement>, turns: bool) -> View {
    let gone = computed(away);
    let this = current_window();
    let routes = nav::routes();
    let has = move |f: fn(&Route) -> bool| routes.with(|r| r.0.iter().any(f));
    let (files, changes) = (desk.clone(), desk.clone());
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(BAR))
        .pl(move || if gone.get() { this.title_bar().left.max(px(78.0)) + px(8.0) } else { px(20.0) })
        .pr(px(10.0))
        .window_drag(true)
        .test_id("bar")
        .child(when(move || gone.get(), || press("columns-2", t!("Left column"), || false, turn_left)))
        .children(before)
        .child(text(name).flex_shrink(1.0).text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(text(how).flex_1().pl(px(4.0)).text_size(theme::FOOTNOTE).text_color(theme::DIM).number_of_lines(1))
        .child(press("folder", t!("Files"), move || has(|r| matches!(r, Route::Files(_))), move || if let Some(p) = files.place() { toggle(Route::Files(p)) }))
        .child(press("file-diff", t!("Changes"), move || has(|r| matches!(r, Route::Changes(_))), move || if let Some(p) = changes.place() { toggle(Route::Changes(p)) }))
        .children(turns.then(|| press("terminal", t!("Terminal"), || !chat::talking().get().0, || chat::talking().update(|t| t.0 = !t.0)).test_id("turn")))
}

fn with_bot(desk: Desk, bot: String) -> impl IntoElement {
    let prefs = use_context::<Prefs>().expect("prefs");
    let (live, world, computer) = (desk.live.clone(), desk.live.view, desk.live.computer.id());
    let found = {
        let bot = bot.clone();
        computed(move || world.with(|v| bots::find(v, &bot)))
    };
    let talking = computed(|| chat::talking().get().0);
    let page = computed(move || found.with(|f| f.as_ref().map(|f| f.address.clone())));
    let turns = computed(move || found.with(|f| f.as_ref().is_some_and(|f| f.talks)));
    let talks = computed(move || turns.get() && talking.get());
    let jobs = jobs::of_bot(&live, &bot);
    let how = move || [Some(bots::word(found.with(|f| f.as_ref().map(|f| f.status))).to_owned()), jobs.get()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let mine = {
        let (id, whose, look, of) = (computer.clone(), bot.clone(), computer.clone(), bot.clone());
        view()
            .role(AccessibilityRole::Button)
            .label(t!("Change how it looks"))
            .on_press(move || face::choose(&look, &of))
            .child(face::face(move || prefs.face(&id, &whose), move || found.with(|f| f.as_ref().map(|f| f.status)), 22.0))
            .into_element()
    };
    let top = always();
    let name = bot.clone();
    view()
        .flex_1()
        .child(bar(&desk, move || name.clone(), how, Some(mine), true))
        .child(dynamic(move || match page.get() {
            Some(address) => view().flex_1().child(bots::team(live.clone(), address.clone())).child(chat::talk_or_terminal(live.clone(), address, bot.clone(), talks, top)).into_element(),
            None => bots::asleep(live.clone(), bot.clone()).into_element(),
        }))
}

fn with_agent(desk: Desk, address: String) -> impl IntoElement {
    let world = desk.live.view;
    let named = {
        let address = address.clone();
        computed(move || world.with(|v| v.terminal(&address).map(|t| (called(v, t, ""), t["program"]["name"].as_str().unwrap_or_default().to_owned(), t["folder"].as_str().unwrap_or_default().to_owned())).unwrap_or_default()))
    };
    let how = move || named.with(|(name, program, folder)| [program.as_str(), folder.trim_end_matches('/').rsplit('/').next().unwrap_or_default()].into_iter().filter(|s| !s.is_empty() && s != name).collect::<Vec<_>>().join(" · "));
    let program = named.with_untracked(|n| n.1.clone());
    let talking = computed(|| chat::talking().get().0);
    view()
        .flex_1()
        .child(bar(&desk, move || named.with(|n| n.0.clone()), how, None, true))
        .child(chat::talk_or_terminal(desk.live.clone(), address, program, talking, always()))
}

/// The middle is always in sight.
fn always() -> Memo<bool> {
    computed(|| true)
}

/// Beside the conversation, the pages opened from it, the last on top.
fn right(live: Live, wide: Signal<f32>) -> impl IntoElement {
    let routes = nav::routes();
    // Each with where it is among all.
    let pages = computed(move || routes.with(|r| r.0.iter().enumerate().filter(|(_, r)| !r.talk()).map(|(i, r)| (i, r.clone())).collect::<Vec<_>>()));
    on_key_with("escape", KeyOptions { when: When::Always, ..Default::default() }, |_| nav::back());
    let from = stored(BESIDE);
    let gone = computed(away);
    let most = move || (window().width.0 - TALK_LEAST - if gone.get() { 0.0 } else { LEFT }).max(BESIDE_LEAST);
    view()
        .flex_row()
        .w(move || px(wide.get().min(most())))
        .test_id("beside")
        .child(
            view()
                .w(px(7.0))
                .cursor(Cursor::ColResize)
                .border_l(px(1.0))
                .border_color(theme::BORDER)
                .bg(theme::CANVAS)
                .claim_touches(TouchClaim::on_start())
                .on_responder_grant(move |_: &ResponderEvent| {
                    from.replace(untracked(|| wide.get().min(most())));
                })
                .on_responder_move(move |e: &ResponderEvent| wide.set((from.get() - e.gesture.delta.x.0).clamp(BESIDE_LEAST, untracked(most)))),
        )
        .child(
            nav_stack().flex_1().child(each(
                move || pages.get(),
                |(_, r)| r.key(),
                move |page, depth| {
                    let route = page.with_untracked(|p| p.1.clone());
                    let on_top = computed(move || pages.with(Vec::len) == depth.get() + 1);
                    crate::page(live.clone(), route, on_top).on_dismiss(move || nav::truncate(page.with_untracked(|p| p.0)))
                },
            )),
        )
}

/// The header of a page beside: the way back if one is under it, what it
/// is, `corner`, and away with them all.
pub fn head(title: impl IntoReactive<SharedString>, corner: impl IntoElement) -> View {
    let under = || nav::routes().with(|r| r.0.iter().filter(|r| !r.talk()).count() > 1);
    view()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .h(px(BAR))
        .pl(px(8.0))
        .pr(px(10.0))
        .bg(theme::CANVAS)
        .window_drag(true)
        .child(when(under, || press("chevron-left", t!("Back"), || false, nav::back)))
        .child(text(title).flex_1().pl(px(8.0)).text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(corner)
        .child(press("x", t!("Close"), || false, || nav::truncate(0)).test_id("beside-close"))
}

// ---- the left column --------------------------------------------------------

fn left(desk: Desk) -> impl IntoElement {
    let prefs = use_context::<Prefs>().expect("prefs");
    let (live, now) = (desk.live.clone(), desk.now);
    let (any, waits) = (matters::any(&live), matters::waiting(&live));
    let (bots, lines, computer) = (desk.bots, desk.lines, live.computer.id());
    let starts = desk.clone();
    let on_page = |f: fn(&Route) -> bool| move || nav::routes().with(|r| r.0.iter().any(f));
    view()
        .w(px(LEFT))
        .bg(theme::CHROME)
        .border_r(px(1.0))
        .border_color(theme::BORDER)
        .test_id("home")
        .child(
            view().flex_row().items_center().justify_end().h(px(BAR)).pr(px(10.0)).window_drag(true).child(press("columns-2", t!("Left column"), || false, turn_left)),
        )
        .child(
            view()
                .px(px(8.0))
                .pb(px(8.0))
                .child(entry("pencil", t!("New conversation"), || false, String::new, move || begin_talk(&starts)).test_id("new-talk"))
                .child(entry("search", t!("Find"), || false, || "⌘K".into(), || global::<Finding>().set(Finding(true))).test_id("find"))
                .child(when(move || any.get(), move || {
                    entry("layers", t!("Tasks"), on_page(|r| matches!(r, Route::Matters | Route::Job(_))), move || Some(waits.get()).filter(|n| *n > 0).map(|n| n.to_string()).unwrap_or_default(), || toggle(Route::Matters)).test_id("matters-over")
                })),
        )
        .child(
            scroll().flex_1().child(
                view()
                    .px(px(8.0))
                    .pb(px(12.0))
                    .child(each(move || bots.get(), |b| b.name.clone(), move |b, _| bot_row(computer.clone(), b, now)))
                    .child(each(move || lines.get(), Line::key, {
                        let live = live.clone();
                        move |l, _| match l.get_untracked() {
                            Line::Project(name, ..) => project_row(prefs, name, l).into_element(),
                            Line::Talk(_) => talk_row(live.clone(), l, now).into_element(),
                        }
                    })),
            ),
        )
        .child(crate::workspace::link_banner(live.clone()))
        .child(view().px(px(8.0)).py(px(8.0)).child(entry("settings", t!("Settings"), on_page(|r| matches!(r, Route::Settings)), String::new, || toggle(Route::Settings)).test_id("settings")))
}

/// The ground every row of the column stands on.
fn row(on: impl Fn() -> bool + Copy + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .bg(move || if on() { theme::now(theme::SELECTED) } else { Hsla::transparent_black() })
        .hover(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .accessibility_state(move || AccessibilityState { selected: on(), ..Default::default() })
}

fn entry(icon: &'static str, label: &'static str, on: impl Fn() -> bool + Copy + 'static, aside: impl Fn() -> String + 'static, act: impl Fn() + 'static) -> View {
    row(on)
        .label(label)
        .on_press(act)
        .child(view().w(px(20.0)).items_center().child(ui::glyph(icon, 15.0, theme::MUTED)))
        .child(text(label).flex_1().text_size(theme::CALLOUT).text_color(theme::FOREGROUND))
        .child(text(aside).text_size(theme::CAPTION).text_color(theme::DIM))
}

/// What a row says at its end: at work, waiting for you, something new;
/// else nothing.
fn mark(status: impl Fn() -> &'static str + 'static) -> impl IntoElement {
    ui::status_mark(move || Some(status()).filter(|s| *s != "idle"), || true)
}

fn bot_row(computer: String, b: ReadSignal<bots::Row>, now: Memo<Option<Route>>) -> impl IntoElement {
    let prefs = use_context::<Prefs>().expect("prefs");
    let name = b.with_untracked(|b| b.name.clone());
    let route = Route::Bot(name.clone());
    let on = computed(move || now.with(|n| n.as_ref() == Some(&route)));
    let status = move || b.with(|b| b.found.as_ref().map(|f| f.status));
    let told = {
        let (computer, name) = (computer.clone(), name.clone());
        computed(move || match status() {
            Some(s @ ("working" | "blocked")) => s,
            Some(_) if !on.get() && !b.with(|b| b.found.as_ref().is_some_and(|f| f.seen)) && lasts::unread(&computer, &name) => "done",
            _ => "idle",
        })
    };
    let (id, whose, to, label) = (computer.clone(), name.clone(), name.clone(), name.clone());
    row(move || on.get())
        .label(label)
        .test_id(&format!("bot:{name}"))
        .on_press(move || nav::to(Route::Bot(to.clone())))
        .child(face::face(move || prefs.face(&id, &whose), status, 20.0))
        .child(text(name.clone()).flex_1().text_size(theme::CALLOUT).style_when(move || told.get() == "done", |s| s.font_weight(FontWeight::SEMIBOLD)).text_color(move || theme::now(if status().is_some() { theme::FOREGROUND } else { theme::DIM })).number_of_lines(1))
        .child(mark(move || told.get()))
        .tooltip(hint(move || lasts::last(&computer, &name).map(|l| lasts::preview(&l)).unwrap_or_default()))
}

fn project_row(prefs: Prefs, name: String, l: ReadSignal<Line>) -> impl IntoElement {
    let open = move || l.with(|l| matches!(l, Line::Project(_, true, _)));
    let (key, label) = (fold_key(&name), t!("Fold or unfold {}", name));
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(28.0))
        .mt(px(12.0))
        .px(px(10.0))
        .role(AccessibilityRole::Button)
        .label(label)
        .accessibility_state(move || AccessibilityState { expanded: Some(open()), ..Default::default() })
        .on_press(move || prefs.folded.update(|f| if f.contains(&key) { f.retain(|k| *k != key) } else { f.push(key.clone()) }))
        .child(text(name).flex_shrink(1.0).text_size(theme::CAPTION).font_weight(FontWeight::MEDIUM).text_color(theme::DIM).number_of_lines(1))
        .child(when(move || !open(), move || ui::chevron(open, 11.0)))
        .child(view().flex_1())
        .child(mark(move || l.with(|l| if let Line::Project(_, _, Some(s)) = l { *s } else { "idle" })))
}

fn talk_row(live: Live, l: ReadSignal<Line>, now: Memo<Option<Route>>) -> impl IntoElement {
    let talk = move || l.with(|l| if let Line::Talk(t) = l { Some(t.clone()) } else { None });
    let talk = computed(talk);
    let route = talk.with_untracked(|t| t.as_ref().map(|t| t.route.clone())).expect("an agent's line");
    let address = if let Route::Talk(a) = &route { a.clone() } else { String::new() };
    let on = {
        let route = route.clone();
        computed(move || now.with(|n| n.as_ref() == Some(&route)))
    };
    let status = move || match talk.with(|t| t.as_ref().map_or("idle", |t| t.status)) {
        "done" if on.get() => "idle",
        s => s,
    };
    let name = move || talk.with(|t| t.as_ref().map(|t| t.name.clone()).unwrap_or_default());
    let (computer, whose) = (live.computer.id(), address.clone());
    row(move || on.get())
        .label(name)
        .test_id(&format!("talk:{address}"))
        .on_press(move || nav::to(route.clone()))
        .child(view().w(px(20.0)).items_center().child(ui::program_icon(move || talk.with(|t| t.as_ref().map(|t| t.program.clone()).unwrap_or_default()), 14.0)))
        .child(text(name).flex_1().text_size(theme::CALLOUT).style_when(move || status() == "done", |s| s.font_weight(FontWeight::SEMIBOLD)).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(mark(status))
        .tooltip(hint(move || match lasts::line_of(&computer, &whose) {
            Some(line) => format!("{}\n{line}", name()),
            // One cut short, in full.
            None => Some(name()).filter(|n| n.chars().count() > 12).unwrap_or_default(),
        }))
}

/// What was said last, while the pointer rests on a row; nothing known,
/// nothing.
fn hint(said: impl Fn() -> String + 'static) -> View {
    let said = computed(said);
    view().child(when(move || said.with(|s| !s.is_empty()), move || view()
        .max_w(px(340.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(8.0))
        .bg(theme::POPOVER)
        .border_1()
        .border_color(theme::BORDER)
        .shadow_md()
        .child(text(move || said.get()).text_size(theme::FOOTNOTE).line_height(px(18.0)).text_color(theme::FOREGROUND).number_of_lines(6))))
}

// ---- ⌘K and ⌘N --------------------------------------------------------------

/// Everything by its name: whom to talk to, tasks, what is set, what may
/// be done.
fn find_all(desk: Desk) -> impl IntoElement {
    let (live, computer) = (desk.live.clone(), desk.live.computer.id());
    let prefs = use_context::<Prefs>().expect("prefs");
    let (jobs, changeable) = (matters::jobs(&live), matters::changeable(&live));
    let (bots, projects, world) = (desk.bots, desk.projects, live.view);
    let sections = move || {
        let talks = bots.with(|b| {
            b.iter()
                .map(|b| {
                    let status = b.found.as_ref().map(|f| f.status);
                    Item { status, ..Item::new(format!("bot:{}", b.name), b.name.clone(), Icon::Bot(prefs.face(&computer, &b.name), status)) }
                })
                .collect::<Vec<_>>()
        });
        let agents = projects.with(|p| p.iter().flat_map(|p| p.talks.iter().map(|t| {
            let address = if let Route::Talk(a) = &t.route { a.as_str() } else { "" };
            Item { status: Some(t.status), more: p.name.clone(), ..Item::new(format!("talk:{address}"), t.name.clone(), Icon::Program(t.program.clone())) }
        })).collect::<Vec<_>>());
        let others = world.with(|v| {
            v.terminals
                .iter()
                .filter(|t| t["state"] != "finished" && !chat::readable_record(t))
                .filter_map(|t| {
                    let address = t["address"].as_str()?;
                    let space = crate::search::space_of(v, t, 0).map(|s| s.name.clone()).unwrap_or_default();
                    Some(Item { more: space.clone(), ..Item::new(format!("peek:{address}"), called(v, t, &space), Icon::Glyph("terminal")) })
                })
                .collect::<Vec<_>>()
        });
        let doing = [
            ("do:new", t!("New conversation"), "pencil", "⌘N"),
            ("do:next", t!("Next one waiting"), "bell", "⌥⌘A"),
            ("do:tasks", t!("Tasks"), "layers", "⌘T"),
            ("do:files", t!("Files"), "folder", "⇧⌘E"),
            ("do:changes", t!("Changes"), "file-diff", "⇧⌘G"),
            ("do:turn", t!("Conversation or terminal"), "terminal", "⌘J"),
            ("do:settings", t!("Settings"), "settings", "⌘,"),
        ];
        let doing = doing.into_iter().map(|(id, label, icon, keys)| Item { more: keys.into(), ..Item::glyph(id, label, icon) }).collect();
        let tasks = jobs.with(|j| j.iter().map(|j| Item::glyph(format!("job:{}", j.id), j.title.clone(), "check")).collect());
        let set = changeable.with(|c| c.iter().map(|(id, title, what)| Item { more: (*what).into(), ..Item::glyph(format!("change:{id}"), title.clone(), "pencil") }).collect());
        [(t!("Conversations"), talks.into_iter().chain(agents).collect()), (t!("Do"), doing), (t!("Tasks"), tasks), (t!("Change"), set), (t!("Terminals"), others)]
            .into_iter()
            .map(|(title, items)| Section { title: Some(title.to_owned()), items })
            .collect()
    };
    let owner = Owner::current();
    palette::over(t!("Find a conversation, a task, anything…").into(), sections, Rc::new(move |picked| {
        global::<Finding>().set(Finding(false));
        let Some(picked) = picked else { return };
        let (what, which) = picked.split_once(':').unwrap_or((&picked, ""));
        match (what, which) {
            ("bot", bot) => nav::to(Route::Bot(bot.to_owned())),
            ("talk", at) => nav::to(Route::Talk(at.to_owned())),
            ("peek", at) => nav::to(Route::Peek(at.to_owned())),
            ("job", id) => nav::beside(Route::Job(id.to_owned())),
            ("change", id) => {
                let title = changeable.with_untracked(|c| c.iter().find(|c| c.0 == id).map(|c| c.1.clone())).unwrap_or_default();
                nav::beside(Route::Change { id: id.to_owned(), title });
            }
            ("do", "new") => owner.run(|| begin_talk(&desk)),
            ("do", "next") => if let Some(r) = desk.next_waiting() { nav::to(r) },
            ("do", "tasks") => nav::beside(Route::Matters),
            ("do", "files") => if let Some(p) = desk.place() { nav::beside(Route::Files(p)) },
            ("do", "changes") => if let Some(p) = desk.place() { nav::beside(Route::Changes(p)) },
            ("do", "turn") => chat::talking().update(|t| t.0 = !t.0),
            ("do", "settings") => nav::beside(Route::Settings),
            _ => {}
        }
    }))
}

/// A new terminal is looked for this long after it was asked for.
const COMES: Duration = Duration::from_secs(20);

/// A new conversation: with what, then in which space (the one of whom one
/// talks to first); shown once it is there.
fn begin_talk(desk: &Desk) {
    let live = desk.live.clone();
    let here = desk.address().and_then(|a| live.view.with_untracked(|v| v.terminal(&a).and_then(|t| crate::search::space_of(v, t, 0)).map(|s| s.id.clone())));
    let prefs = use_context::<Prefs>().expect("prefs");
    live.clone().outlive(async move {
        let known = crate::new_menu::known_agents(&live, None).await;
        let items = known.iter().filter(|k| k.installed).map(|k| Item::new(k.key(), k.name(), Icon::Program(k.program.clone()))).collect();
        let Some(key) = crate::pick::one(t!("New conversation with…"), items).await else { return };
        let Some(with) = known.iter().find(|k| k.key() == key) else { return };
        let id = live.computer.id();
        let mut spaces: Vec<_> = live.view.with_untracked(|v| v.spaces.iter().map(|s| (s.id.clone(), s.name.clone(), s.folder.clone())).collect());
        spaces.sort_by_key(|s| Some(&s.0) != here.as_ref());
        let color = |s: &str| prefs.colors.with_untracked(|c| c.get(&format!("{id}\u{0}{s}")).copied()).unwrap_or(0);
        let items = spaces.iter().map(|(s, name, folder)| Item { more: folder.clone(), ..Item::new(s.clone(), name.clone(), Icon::Space(name.clone(), color(s))) }).collect();
        let Some(space) = crate::pick::one(t!("In which project?"), items).await else { return };
        let before = live.engine.started();
        live.run("tab.new", json!({ "name": with.name(), "space": space, "argv": with.run() }));
        let asked = Instant::now();
        while asked.elapsed() < COMES {
            off(tokio::time::sleep(Duration::from_millis(150))).await;
            let new = live.engine.started().into_iter().find(|a| !before.contains(a) && live.view.with_untracked(|v| v.terminal(a).is_some_and(chat::readable_record)));
            if let Some(address) = new {
                return nav::to(Route::Talk(address));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        let space = |id: &str, name: &str| json!({"id": id, "index": 1, "name": name, "named": true, "folder": "", "machine": null, "branch": null, "active": false, "status": null, "tabs": []});
        let codex = json!({"key": "codex", "name": "Codex"});
        serde_json::from_value(json!({
            "link": {"state": "connecting"}, "home": "", "machines": [], "agents": [], "focused": null,
            "spaces": [space("s1", "nova"), space("s2", "ops")],
            "terminals": [
                {"address": "t1", "state": "live", "status": "done", "turn": 3, "program": codex, "labels": {"herdr.space": "s2", "herdr.seen": "3"}, "report": {"title": "Fix the build"}},
                {"address": "t2", "state": "live", "status": "done", "turn": 4, "program": codex, "labels": {"herdr.space": "s1", "herdr.seen": "3"}, "title": "Codex"},
                {"address": "t3", "state": "live", "status": "idle", "program": codex, "folder": "/tmp/example/ops", "title": "ops"},
                {"address": "t4", "state": "live", "status": "blocked", "program": codex, "folder": "/tmp/example/lab/", "title": "Tidy up | lab"},
                {"address": "t5", "state": "live", "program": codex, "labels": {"yonder.bot": "nova"}},
                {"address": "t6", "state": "live", "program": codex, "labels": {"yonder.job": "J-1"}},
                {"address": "t7", "state": "live", "program": codex, "parent": "t1"},
                {"address": "t8", "state": "finished", "program": codex},
                {"address": "t9", "state": "live", "program": {"key": "zsh", "name": "zsh"}},
            ]
        }))
        .unwrap()
    }

    #[test]
    fn agents_are_by_project_and_those_started_for_others_are_not_there() {
        let all = projects(&world());
        let said: Vec<_> = all.iter().map(|p| (p.name.as_str(), p.talks.iter().map(|t| (t.name.as_str(), t.status)).collect::<Vec<_>>())).collect();
        // One in no space is under its folder's name: with that space, if there is one.
        assert_eq!(said, [("nova", vec![("Codex", "done")]), ("ops", vec![("Fix the build", "idle"), ("Codex", "idle")]), ("lab", vec![("Tidy up", "blocked")])]);
    }

    #[test]
    fn a_project_folded_says_what_presses_most_in_it() {
        let all = projects(&world());
        let shown = lines(&all, |p| p == "lab");
        assert_eq!(shown.last(), Some(&Line::Project("lab".into(), false, Some("blocked"))));
        assert_eq!(shown[0], Line::Project("nova".into(), true, None));
    }

    #[test]
    fn the_next_one_waiting_is_the_next_blocked_then_the_next_with_news() {
        let r = |a: &str| Route::Talk(a.into());
        let all = [(r("a"), "blocked"), (r("b"), "idle"), (r("c"), "done"), (r("d"), "blocked")];
        assert_eq!(after(&all, Some(&r("b"))), Some(r("d")));
        assert_eq!(after(&all, Some(&r("d"))), Some(r("a")), "around");
        assert_eq!(after(&all[1..3], Some(&r("b"))), Some(r("c")));
        assert_eq!(after(&all[1..3], Some(&r("c"))), None, "not the one shown");
        assert_eq!(after(&[], None), None);
    }
}
