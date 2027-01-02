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
use crate::talks::{self, fold_key, lines, projects, Line, Project};
use crate::{bots, chat, face, lasts, matters, palette, settings, theme, ui};
use herdc_engine::tools::Place;
use nsh_base::nav_stack;
use nsh_core::desktop::{TitleBarOptions, TitleBarStyle, WindowAttributes};
use nsh_core::element::desktop::{self, current_window, set_application_menu, MenuItem};
use nsh_core::keymap::When;
use nsh_core::platform::Lifecycle;
use nsh_core::prelude::*;
use serde_json::json;
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// The top bar, the window's buttons in it.
const BAR: f32 = 46.0;
pub const LEFT: f32 = 250.0;
/// As narrow, and as wide, as it is pulled.
const LEFT_ROOM: (f32, f32) = (180.0, 420.0);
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

/// How wide the left column is.
fn left_wide() -> f32 {
    use_context::<Prefs>().map_or(LEFT, |p| p.left.get()).clamp(LEFT_ROOM.0, LEFT_ROOM.1)
}

/// The left column isn't shown: put away, or no room for it while a page
/// is beside the conversation.
fn away() -> bool {
    global::<Folded>().get().0 || window().width.0 < left_wide() + TALK_LEAST + BESIDE_LEAST && nav::routes().with(|r| r.0.iter().any(|r| !r.talk()))
}

/// The left column is over the conversation: there is no room beside it.
#[derive(Clone, Copy, Default, PartialEq)]
struct Lifted(bool);

/// The left column, put away or back: with no room for both it and the page
/// beside, over the conversation until one is turned to.
fn turn_left() {
    let (folded, lifted) = (global::<Folded>(), global::<Lifted>());
    if lifted.get_untracked().0 {
        return lifted.set(Lifted(false));
    }
    let folds = !untracked(away);
    folded.set(Folded(folds));
    lifted.set(Lifted(!folds && untracked(away)));
}

/// Turned to in the left column: that, over the conversation, goes.
fn turn_to(route: Route) {
    global::<Lifted>().set(Lifted(false));
    nav::to(route);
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

/// The app's one window, once it is made.
#[derive(Clone, Default)]
struct Main(Option<desktop::WindowRef>);

impl PartialEq for Main {
    fn eq(&self, other: &Main) -> bool {
        self.0.is_some() == other.0.is_some()
    }
}

/// Brings the window back, before the others: the Dock pressed, or a
/// notification.
pub fn front() {
    if let Some(window) = global::<Main>().get_untracked().0 {
        window.show();
        window.focus();
    }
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
        let hides = this.clone();
        global::<Main>().set(Main(Some(this.clone())));
        this.on_close_press(move |_| hides.hide());
        desktop::on_reopen(front);
        contents()
    })
}

// ---- whom one talks to ------------------------------------------------------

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
        let (desk, first, read) = (desk.clone(), bots::chosen(&live), matters::any(&live));
        // Which that is, Yonder there says: given a moment to.
        let late = signal(false);
        set_timeout(Duration::from_secs(5), move || late.set(true));
        let told = computed(move || late.get() || read.get() || first.with(Option::is_some) || world.with(|v| v.templates_told && crate::reminders::yonder_any(&v.templates).is_none()));
        effect(move || {
            if told.get() && desk.now.get().is_none() {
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
    let lifted = computed(move || global::<Lifted>().get().0 && gone.get() && !routes.with(nav::setting));
    {
        // Room for it again: down.
        effect(move || {
            let _ = gone.get();
            untracked(|| global::<Lifted>().set(Lifted(false)));
        });
    }
    let finding = global::<Finding>();
    let wide = signal(BESIDE);
    let setting = computed(move || routes.with(nav::setting));
    let beside = computed(move || !setting.get() && routes.with(|r| r.0.iter().any(|r| !r.talk())));
    view()
        .flex_1()
        .flex_row()
        .bg(theme::BACKGROUND)
        .child(when(move || !gone.get() && !setting.get(), {
            let desk = desk.clone();
            move || view().flex_row().child(left(desk.clone())).child(edge(prefs))
        }))
        .child(middle(desk.clone(), setting))
        .child(when(move || beside.get(), {
            let live = live.clone();
            move || right(live.clone(), wide)
        }))
        .child(when(move || lifted.get(), {
            let desk = desk.clone();
            move || {
                let down = || global::<Lifted>().set(Lifted(false));
                on_key_with("escape", KeyOptions { when: When::Always, ..Default::default() }, move |_| down());
                view()
                    .absolute()
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex_row()
                    .child(left(desk.clone()).shadow_xl())
                    .child(view().flex_1().focusable(false).on_press(down))
            }
        }))
        // Over all of it: toasts, what a command asks for, and ⌘K's list.
        .child(view().absolute().top(px(BAR)).right(px(4.0)).w(px(380.0)).pointer_events(PointerEvents::BoxNone).child(crate::notes::notes(live.clone())))
        .child(matters::sheet(live.clone()))
        .child(ui::prompt_dialog(live.asking, {
            let live = live.clone();
            move |words| live.answered(words)
        }))
        .child(when(move || finding.get().0, move || find_all(desk.clone())))
}

/// Conversations stay made, this many: the one shown and the one before it.
/// Made again, a long one takes a fifth of a second.
const KEPT: usize = 2;
/// One more is let go of this long after another was turned to, not while
/// that one is made.
const LET_GO: Duration = Duration::from_millis(600);

/// Whom one talks to, or the settings over it.
fn middle(desk: Desk, setting: Memo<bool>) -> impl IntoElement {
    let now = desk.now;
    let talks = |r: &Route| matches!(r, Route::Bot(_) | Route::Talk(_));
    // In the order they were made; `recent`, the last turned to first.
    let (made, recent) = (signal(Vec::<Route>::new()), stored(Vec::<Route>::new()));
    effect(move || {
        let Some(route) = now.get().filter(talks) else { return };
        let mut last = recent.get();
        last.retain(|r| *r != route);
        last.insert(0, route.clone());
        last.truncate(KEPT);
        recent.replace(last);
        if made.with_untracked(|m| !m.contains(&route)) {
            made.update(|m| m.push(route));
        }
        set_timeout(LET_GO, move || {
            let last = recent.get();
            if made.with_untracked(|m| m.iter().any(|r| !last.contains(r))) {
                made.update(|m| m.retain(|r| last.contains(r)));
            }
        });
    });
    let (own, over) = (desk.clone(), desk.live.clone());
    view()
        .flex_1()
        .min_w(px(TALK_LEAST))
        .child(each(move || made.get(), Route::key, move |route, _| {
            let route = route.get_untracked();
            let mine = route.clone();
            let front = computed(move || !setting.get() && now.with(|n| n.as_ref() == Some(&mine)));
            let page = view().flex_1().style_when(move || !front.get(), |s| s.absolute().top(px(0.0)).bottom(px(0.0)).left(px(0.0)).right(px(0.0)).invisible());
            match route {
                Route::Bot(bot) => page.child(with_bot(own.clone(), bot, front)),
                Route::Talk(address) => page.child(with_agent(own.clone(), address, front)),
                _ => page,
            }
        }))
        // Over the one still shown, till the new one is there.
        .child(when(move || global::<Starting>().with(|s| s.0.is_some()), || view().absolute().top(px(BAR + 8.0)).left(px(0.0)).right(px(0.0)).items_center().pointer_events(PointerEvents::None).child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(34.0))
                .px(px(14.0))
                .rounded(px(17.0))
                .bg(theme::POPOVER)
                .border_1()
                .border_color(theme::BORDER)
                .shadow_md()
                .test_id("starting")
                .child(ui::glyph("spinner", 13.0, theme::MUTED).animate_spin())
                .child(text(|| global::<Starting>().with(|s| s.0.as_ref().map(|n| t!("Starting {}…", n)).unwrap_or_default())).text_size(theme::FOOTNOTE).text_color(theme::FOREGROUND)),
        )))
        .child(when(move || setting.get(), move || set_up(over.clone())))
        .child(dynamic(move || match now.get().filter(|n| !talks(n)) {
            _ if setting.get() => view().into_element(),
            Some(Route::Peek(address)) => view().flex_1().child(bar(&desk, {
                let (world, address) = (desk.live.view, address.clone());
                move || world.with(|v| v.terminal(&address).map(|t| talks::named(v, t)).unwrap_or_default())
            }, String::new, None, false)).child(crate::terminal::terminal(desk.live.engine.clone(), address, crate::terminal::Swipes::Nothing)).into_element(),
            _ if now.with(Option::is_some) => view().into_element(),
            _ => view().flex_1().child(bar(&desk, String::new, String::new, None, false)).into_element(),
        }))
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
        // Under the settings, nobody.
        let looking = if nav::routes().with(nav::setting) { Vec::new() } else { looking };
        if was.with(|w| w.as_ref() != Some(&looking)) {
            was.replace(Some(looking.clone()));
            engine.set_looking(Some(looking));
        }
    });
}

/// `act`, of the conversation: nothing while the settings are over it.
fn talks_only(act: fn()) -> Rc<dyn Fn()> {
    Rc::new(move || if !nav::routes().with_untracked(nav::setting) { act() })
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
            item(t!("New conversation…"), "mod+n", act(|d| begin_talk(d, None))),
            item(t!("Next one waiting"), "mod+alt+a", act(|d| if let Some(r) = d.next_waiting() { nav::to(r) })),
            MenuItem::separator(),
            item(t!("Files"), "mod+shift+e", act(|d| if let Some(p) = d.place() { toggle(Route::Files(p)) })),
            item(t!("Changes"), "mod+shift+g", act(|d| if let Some(p) = d.place() { toggle(Route::Changes(p)) })),
            item(t!("Conversation or terminal"), "mod+j", talks_only(|| chat::talking().update(|t| t.0 = !t.0))),
            item(t!("Find in the conversation"), "mod+f", talks_only(|| global::<Find>().update(|f| f.0 += 1))),
            MenuItem::separator(),
            item(t!("Left column"), "mod+b", talks_only(turn_left)),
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
fn press(icon: &'static str, label: &'static str, keys: &'static str, on: impl Fn() -> bool + Copy + 'static, act: impl Fn() + 'static) -> View {
    view()
        .w(px(30.0))
        .h(px(28.0))
        .rounded(px(7.0))
        .items_center()
        .justify_center()
        .bg(move || if on() { theme::now(theme::SELECTED) } else { Hsla::transparent_black() })
        .map(ui::lit)
        .role(AccessibilityRole::Button)
        .label(label)
        // (Over a bar at the window's top there is no room.)
        .tooltip(nsh_base::tooltip().placement(Placement::Bottom).child(ui::tip(label, keys)))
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
        .child(when(move || gone.get(), || press("columns-2", t!("Left column"), "⌘B", || false, turn_left)))
        .children(before)
        .child(text(name).flex_shrink(1.0).text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(text(how).flex_1().pl(px(4.0)).text_size(theme::FOOTNOTE).text_color(theme::DIM).number_of_lines(1))
        .child(press("folder", t!("Files"), "⇧⌘E", move || has(|r| matches!(r, Route::Files(_))), move || if let Some(p) = files.place() { toggle(Route::Files(p)) }))
        .child(press("file-diff", t!("Changes"), "⇧⌘G", move || has(|r| matches!(r, Route::Changes(_))), move || if let Some(p) = changes.place() { toggle(Route::Changes(p)) }))
        .children(turns.then(|| press("terminal", t!("Terminal"), "⌘J", || !chat::talking().get().0, || chat::talking().update(|t| t.0 = !t.0)).test_id("turn")))
}

fn with_bot(desk: Desk, bot: String, front: Memo<bool>) -> impl IntoElement {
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
    let how = move || bots::word(found.with(|f| f.as_ref().map(|f| f.status))).to_owned();
    let mine = {
        let (id, whose, look, of) = (computer.clone(), bot.clone(), computer.clone(), bot.clone());
        view()
            .role(AccessibilityRole::Button)
            .label(t!("Change how it looks"))
            .on_press(move || face::choose(&look, &of))
            .child(face::face(move || prefs.face(&id, &whose), move || found.with(|f| f.as_ref().map(|f| f.status)), 22.0))
            .into_element()
    };
    let name = bot.clone();
    view()
        .flex_1()
        .child(bar(&desk, move || name.clone(), how, Some(mine), true))
        .child(dynamic(move || match page.get() {
            Some(address) => view().flex_1().child(bots::team(live.clone(), address.clone())).child(chat::talk_or_terminal(live.clone(), address, bot.clone(), talks, front)).into_element(),
            None => bots::asleep(live.clone(), bot.clone()).into_element(),
        }))
}

fn with_agent(desk: Desk, address: String, front: Memo<bool>) -> impl IntoElement {
    let world = desk.live.view;
    let named = {
        let address = address.clone();
        computed(move || world.with(|v| v.terminal(&address).map(|t| (talks::named(v, t), t["program"]["name"].as_str().unwrap_or_default().to_owned(), t["folder"].as_str().unwrap_or_default().to_owned())).unwrap_or_default()))
    };
    let how = move || named.with(|(name, program, folder)| [program.as_str(), folder.trim_end_matches('/').rsplit('/').next().unwrap_or_default()].into_iter().filter(|s| !s.is_empty() && s != name).collect::<Vec<_>>().join(" · "));
    let program = named.with_untracked(|n| n.1.clone());
    let talking = computed(|| chat::talking().get().0);
    view()
        .flex_1()
        .child(bar(&desk, move || named.with(|n| n.0.clone()), how, None, true))
        .child(bots::team(desk.live.clone(), address.clone()))
        .child(chat::talk_or_terminal(desk.live.clone(), address, program, talking, front))
}

/// Beside the conversation, the pages opened from it, the last on top.
fn right(live: Live, wide: Signal<f32>) -> impl IntoElement {
    let from = stored(BESIDE);
    let gone = computed(away);
    let most = move || (window().width.0 - TALK_LEAST - if gone.get() { 0.0 } else { left_wide() }).max(BESIDE_LEAST);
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
        .child(opened(live))
}

/// The pages opened, the last on top; Escape goes back one.
fn opened(live: Live) -> impl IntoElement {
    let routes = nav::routes();
    // Each with where it is among all.
    let pages = computed(move || routes.with(|r| r.0.iter().enumerate().filter(|(_, r)| !r.talk()).map(|(i, r)| (i, r.clone())).collect::<Vec<_>>()));
    on_key_with("escape", KeyOptions { when: When::Always, ..Default::default() }, |_| nav::back());
    nav_stack().flex_1().child(each(
        move || pages.get(),
        |(_, r)| r.key(),
        move |page, depth| {
            let route = page.with_untracked(|p| p.1.clone());
            let on_top = computed(move || pages.with(Vec::len) == depth.get() + 1);
            crate::page(live.clone(), route, on_top).on_dismiss(move || nav::truncate(page.with_untracked(|p| p.0)))
        },
    ))
}

/// The settings, the whole window: what there is to set on the left, one
/// of them in the middle. Escape, or the way back, is the conversation.
fn set_up(live: Live) -> impl IntoElement {
    use settings::Group;
    let at = settings::group();
    let any = matters::any(&live);
    let one = move |g: Group| {
        entry(g.icon(), g.name(), move || at.get() == g, String::new, move || {
            at.set(g);
            nav::to(Route::Settings);
        })
        .test_id(&format!("set:{g:?}"))
    };
    view()
        .flex_1()
        .flex_row()
        .test_id("set-up")
        .child(
            view()
                .w(px(LEFT))
                .bg(theme::CHROME)
                .border_r(px(1.0))
                .border_color(theme::BORDER)
                .child(view().h(px(BAR)).window_drag(true))
                .child(
                    view()
                        .px(px(8.0))
                        .child(entry("chevron-left", t!("Back"), || false, || "esc".into(), || nav::truncate(0)).test_id("set-back"))
                        .child(view().h(px(12.0)))
                        .child(one(Group::General))
                        .child(one(Group::Terminal))
                        .child(when(move || any.get(), move || view().child(one(Group::Scheduled)).child(one(Group::Workers)).child(one(Group::Bots))))
                        .child(one(Group::Computer)),
                ),
        )
        .child(opened(live))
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
        .child(when(under, || press("chevron-left", t!("Back"), "esc", || false, nav::back)))
        .child(text(title).flex_1().pl(px(8.0)).text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(corner)
        .child(when(|| !nav::routes().with(nav::setting), || press("x", t!("Close"), "", || false, || nav::truncate(0)).test_id("beside-close")))
}

// ---- the left column --------------------------------------------------------

fn left(desk: Desk) -> View {
    let prefs = use_context::<Prefs>().expect("prefs");
    let (live, now) = (desk.live.clone(), desk.now);
    let (bots, lines, computer, asking) = (desk.bots, desk.lines, live.computer.id(), matters::asking(&live));
    let starts = desk.clone();
    let setting = || nav::routes().with(|r| r.0.contains(&Route::Settings));
    view()
        .w(move || px(left_wide()))
        .bg(theme::CHROME)
        .border_r(px(1.0))
        .border_color(theme::BORDER)
        .test_id("home")
        .child(
            view().flex_row().items_center().justify_end().h(px(BAR)).pr(px(10.0)).window_drag(true).child(press("columns-2", t!("Left column"), "⌘B", || false, turn_left)),
        )
        // Started from its project's name; with none yet, here.
        .child(when(move || lines.with(Vec::is_empty), move || {
            let starts = starts.clone();
            view().px(px(8.0)).pb(px(8.0)).child(entry("plus", t!("New conversation"), || false, String::new, move || begin_talk(&starts, None)).test_id("new-talk"))
        }))
        .child(
            scroll().flex_1().child(
                view()
                    .px(px(8.0))
                    .pb(px(12.0))
                    .child(each(move || bots.get(), |b| b.name.clone(), move |b, _| bot_row(computer.clone(), b, now, asking)))
                    .child(each(move || lines.get(), Line::key, {
                        let (live, desk) = (live.clone(), desk.clone());
                        move |l, _| match l.get_untracked() {
                            Line::Project(name, ..) => project_row(desk.clone(), prefs, name, l).into_element(),
                            Line::Talk(_) => talk_row(live.clone(), l, now).into_element(),
                        }
                    })),
            ),
        )
        .child(crate::workspace::link_banner(live.clone()))
        .child(view().px(px(8.0)).py(px(8.0)).child(entry("settings", t!("Settings"), setting, String::new, || toggle(Route::Settings)).test_id("settings")))
}

/// The left column's edge: pulled, it is wider or narrower.
fn edge(prefs: Prefs) -> View {
    let from = stored(LEFT);
    view()
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .right(px(0.0))
        .w(px(7.0))
        .cursor(Cursor::ColResize)
        .test_id("left-edge")
        .claim_touches(TouchClaim::on_start())
        .on_responder_grant(move |_: &ResponderEvent| {
            from.replace(untracked(left_wide));
        })
        .on_responder_move(move |e: &ResponderEvent| prefs.left.set((from.get() + e.gesture.delta.x.0).clamp(LEFT_ROOM.0, LEFT_ROOM.1)))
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
        .map(ui::lit)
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
    let shown = computed(status);
    when(move || shown.get() == "blocked", needs_word).otherwise(move || ui::status_mark(move || Some(shown.get()).filter(|s| *s != "idle"), || true))
}

/// It waits for the person: whoever it is, in the same words.
fn needs_word() -> Text {
    text(t!("Needs your word")).text_size(theme::CAPTION).text_color(theme::WORKING)
}

fn bot_row(computer: String, b: ReadSignal<bots::Row>, now: Memo<Option<Route>>, asking: Memo<std::collections::BTreeSet<String>>) -> impl IntoElement {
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
    let (of, bot) = (computer.clone(), name.clone());
    row(move || on.get())
        .label(label)
        .test_id(&format!("bot:{name}"))
        .on_press(move || turn_to(Route::Bot(to.clone())))
        .map(|v| crate::pick::holds(v, move || {
            let (computer, bot) = (of.clone(), bot.clone());
            spawn(async move {
                use crate::pick::{self, Item};
                if pick::held(&bot, vec![Item::glyph("face", t!("Change its face"), "pencil")]).await.is_some() {
                    face::choose(&computer, &bot);
                }
            });
        }))
        .child(face::face(move || prefs.face(&id, &whose), status, 20.0))
        .child(text(name.clone()).flex_1().text_size(theme::CALLOUT).style_when(move || told.get() == "done", |s| s.font_weight(FontWeight::SEMIBOLD)).text_color(move || theme::now(if status().is_some() { theme::FOREGROUND } else { theme::DIM })).number_of_lines(1))
        .child(when({
            let name = name.clone();
            move || asking.with(|a| a.contains(&name))
        }, {
            let name = name.clone();
            move || needs_word().test_id(&format!("asks:{name}"))
        }).otherwise(move || mark(move || told.get())))
        .tooltip(hint(move || lasts::last(&computer, &name).map(|l| lasts::preview(&l)).unwrap_or_default()))
}

/// A project: its name, pressed to fold it, and the press that starts an
/// agent in it.
fn project_row(desk: Desk, prefs: Prefs, name: String, l: ReadSignal<Line>) -> impl IntoElement {
    let open = move || l.with(|l| matches!(l, Line::Project(_, true, _)));
    let (key, label) = (fold_key(&name), t!("Fold or unfold {}", name));
    let (project, starts) = (name.clone(), t!("New conversation in {}", name));
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(28.0))
        .mt(px(12.0))
        .pl(px(10.0))
        .pr(px(4.0))
        .rounded(px(8.0))
        .map(ui::lit)
        .role(AccessibilityRole::Button)
        .label(label)
        .accessibility_state(move || AccessibilityState { expanded: Some(open()), ..Default::default() })
        .on_press(move || prefs.folded.update(|f| if f.contains(&key) { f.retain(|k| *k != key) } else { f.push(key.clone()) }))
        .child(text(name).flex_shrink(1.0).text_size(theme::CAPTION).font_weight(FontWeight::MEDIUM).text_color(theme::DIM).number_of_lines(1))
        .child(when(move || !open(), move || ui::chevron(open, 11.0)))
        .child(view().flex_1())
        .child(mark(move || l.with(|l| if let Line::Project(_, _, Some(s)) = l { *s } else { "idle" })))
        .child(
            view()
                .w(px(24.0))
                .h(px(24.0))
                .rounded(px(6.0))
                .items_center()
                .justify_center()
                .map(ui::lit)
                .role(AccessibilityRole::Button)
                .label(starts.clone())
                .tooltip(hint(move || starts.clone()))
                .test_id(&format!("new-in:{project}"))
                .on_press(move || begin_talk(&desk, Some(project.clone())))
                .child(ui::glyph("plus", 13.0, theme::DIM)),
        )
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
    let held = address.clone();
    row(move || on.get())
        .label(name)
        .test_id(&format!("talk:{address}"))
        .on_press(move || turn_to(route.clone()))
        .map(|v| crate::pick::holds(v, move || {
            let (live, address, called) = (live.clone(), held.clone(), untracked(name));
            spawn(async move {
                use crate::pick::{self, Item};
                if pick::held(&called, vec![Item::glyph("kill", t!("Stop it"), "square").danger()]).await.is_some() {
                    crate::agents::stop(live, address).await;
                }
            });
        }))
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

/// Everything by its name: whom to talk to, what is set, what may
/// be done.
fn find_all(desk: Desk) -> impl IntoElement {
    let (live, computer) = (desk.live.clone(), desk.live.computer.id());
    let prefs = use_context::<Prefs>().expect("prefs");
    let changeable = matters::changeable(&live);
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
                    Some(Item { more: space.clone(), ..Item::new(format!("peek:{address}"), talks::named(v, t), Icon::Glyph("terminal")) })
                })
                .collect::<Vec<_>>()
        });
        let doing = [
            ("do:new", t!("New conversation"), "pencil", "⌘N"),
            ("do:next", t!("Next one waiting"), "bell", "⌥⌘A"),
            ("do:files", t!("Files"), "folder", "⇧⌘E"),
            ("do:changes", t!("Changes"), "file-diff", "⇧⌘G"),
            ("do:turn", t!("Conversation or terminal"), "terminal", "⌘J"),
            ("do:settings", t!("Settings"), "settings", "⌘,"),
        ];
        let doing = doing.into_iter().map(|(id, label, icon, keys)| Item { more: keys.into(), ..Item::glyph(id, label, icon) }).collect();
        let set = changeable.with(|c| c.iter().map(|(id, title, what)| Item { more: settings::Group::of(*what).name().into(), ..Item::glyph(format!("change:{id}"), title.clone(), "pencil") }).collect());
        [(t!("Conversations"), talks.into_iter().chain(agents).collect()), (t!("Do"), doing), (t!("Change"), set), (t!("Terminals"), others)]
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
            ("change", id) => {
                let Some((id, title, what)) = changeable.with_untracked(|c| c.iter().find(|c| c.0 == id).cloned()) else { return };
                settings::group().set(settings::Group::of(what));
                nav::beside(Route::Settings);
                nav::push(Route::Change { id, title });
            }
            ("do", "new") => owner.run(|| begin_talk(&desk, None)),
            ("do", "next") => if let Some(r) = desk.next_waiting() { nav::to(r) },
            ("do", "files") => if let Some(p) = desk.place() { nav::beside(Route::Files(p)) },
            ("do", "changes") => if let Some(p) = desk.place() { nav::beside(Route::Changes(p)) },
            ("do", "turn") => chat::talking().update(|t| t.0 = !t.0),
            ("do", "settings") => nav::beside(Route::Settings),
            _ => {}
        }
    }))
}

/// What is being started, until it is there.
#[derive(Clone, Default, PartialEq)]
struct Starting(Option<String>);

/// A new terminal is looked for this long after it was asked for.
const COMES: Duration = Duration::from_secs(20);

/// A new conversation: with what, then, not begun in a `project`, in which
/// space (the one of whom one talks to first); shown once it is there.
fn begin_talk(desk: &Desk, project: Option<String>) {
    let live = desk.live.clone();
    // Of the project, by one of its agents: its space, its folder, its
    // machine.
    let within = project.and_then(|p| desk.projects.with_untracked(|all| all.iter().find(|o| o.name == p).and_then(|o| o.talks.first()).and_then(|t| if let Route::Talk(a) = &t.route { Some(a.clone()) } else { None }))).and_then(|a| {
        live.view.with_untracked(|v| {
            let t = v.terminal(&a)?;
            let space = crate::search::space_of(v, t, 0);
            let folder = space.map(|s| s.folder.clone()).filter(|f| !f.is_empty()).or_else(|| t["folder"].as_str().map(str::to_owned));
            Some((space.map(|s| s.id.clone()), folder, chat::machine_of(&live, &a)))
        })
    });
    let here = desk.address().and_then(|a| live.view.with_untracked(|v| v.terminal(&a).and_then(|t| crate::search::space_of(v, t, 0)).map(|s| s.id.clone())));
    let prefs = use_context::<Prefs>().expect("prefs");
    live.clone().outlive(async move {
        let known = crate::new_menu::known_agents(&live, within.as_ref().and_then(|w| w.2.clone())).await;
        // Only those whose conversation can be shown: another would run
        // unseen.
        let items = known.iter().filter(|k| k.installed && herdc_engine::tools::transcript::Harness::of(k.key()).is_some()).map(|k| Item::new(k.key(), k.name(), Icon::Program(k.program.clone()))).collect();
        let chosen = match within {
            Some(_) => crate::pick::held(t!("New conversation with…"), items).await,
            None => crate::pick::one(t!("New conversation with…"), items).await,
        };
        let Some(key) = chosen else { return };
        let Some(with) = known.iter().find(|k| k.key() == key) else { return };
        let id = live.computer.id();
        let mut spaces: Vec<_> = live.view.with_untracked(|v| v.spaces.iter().map(|s| (s.id.clone(), s.name.clone(), s.folder.clone())).collect());
        spaces.sort_by_key(|s| Some(&s.0) != here.as_ref());
        let color = |s: &str| prefs.colors.with_untracked(|c| c.get(&format!("{id}\u{0}{s}")).copied()).unwrap_or(0);
        let items = spaces.iter().map(|(s, name, folder)| Item { more: folder.clone(), ..Item::new(s.clone(), name.clone(), Icon::Space(name.clone(), color(s))) }).collect();
        // Asked only where there is something to choose.
        let space = match &spaces[..] {
            _ if within.is_some() => within.as_ref().and_then(|w| w.0.clone()),
            [] => None,
            [one] => Some(one.0.clone()),
            _ => match crate::pick::one(t!("In which project?"), items).await {
                Some(space) => Some(space),
                None => return,
            },
        };
        let before = live.engine.started();
        let (_, folder, machine) = within.unwrap_or_default();
        match space {
            Some(space) => live.run("tab.new", json!({ "name": with.name(), "space": space, "folder": folder, "argv": with.run() })),
            None => live.run("space.new", json!({ "tab": with.name(), "folder": folder, "machine": machine, "argv": with.run() })),
        }
        let asked = Instant::now();
        let starting = global::<Starting>();
        starting.set(Starting(Some(with.name().to_string())));
        while asked.elapsed() < COMES {
            off(tokio::time::sleep(Duration::from_millis(150))).await;
            let new = live.engine.started().into_iter().find(|a| !before.contains(a) && live.view.with_untracked(|v| v.terminal(a).is_some_and(chat::readable_record)));
            if let Some(address) = new {
                starting.set(Starting(None));
                return nav::to(Route::Talk(address));
            }
        }
        starting.set(Starting(None));
        live.say(herdc_engine::Note::info(t!("{} hasn't come up", with.name()), t!("Its terminal may say why: look for it with ⌘K.")));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
