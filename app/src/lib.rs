//! herdc: Herdr on the phone. It reaches the computer running Herdr over
//! SSH (the LAN, or Tailscale from anywhere), talks to its herdr-core as
//! the desktop app does, and shows the same spaces, tabs, panes and agents
//! in a phone's own way.

mod i18n;
mod keybar;
mod agents;
mod asked;
mod away;
mod bots;
mod change;
mod changes;
mod chat;
mod compose;
mod connect;
mod desk;
mod face;
mod edited;
mod files;
mod follow;
mod home;
mod jobs;
mod lasts;
mod later;
mod link;
mod live;
mod machines;
mod matters;
mod menu;
mod models;
mod nav;
mod new_menu;
mod note;
mod notes;
mod phrases;
mod pick;
mod palette;
mod panel;
mod pieces;
mod posts;
mod question;
mod prefs;
mod quiet;
mod redraw;
mod reminders;
mod search;
mod settings;
mod spot;
mod steps;
mod suggest;
mod talks;
mod terminal;
mod theme;
mod ui;
mod vault;

/// What the headless tests' build kept, opened (`vault::open`): the tests
/// check that it is sealed, and sealed what was given.
#[cfg(feature = "test-vault")]
#[doc(hidden)]
pub fn opened_for_tests(kept: &str) -> Option<String> {
    vault::open(kept)
}
mod workspace;
mod worktrees;
mod zoom;

/// Where the headless tests' app keeps conversations (on a phone, its
/// cache): from now on, for every app in the test process.
#[cfg(all(feature = "test-vault", not(target_os = "android")))]
#[doc(hidden)]
pub fn keep_conversations_for_tests(dir: std::path::PathBuf) {
    if let Ok(mut kept) = chat::on_phone::FOR_TESTS.lock() {
        *kept = Some(dir);
    }
}

use live::Live;
use nav::Route;
use nsh_base::{nav_page, nav_stack};
use nsh_core::element::NavPage;
use nsh_core::prelude::*;

/// A folder of the app's own on the phone, `under` its data folder:
/// `/data/user/<user>/<package>/<under>` (`files/views`, `no_backup`).
#[cfg(target_os = "android")]
pub(crate) fn app_folder(under: &str) -> Option<std::path::PathBuf> {
    let line = std::fs::read("/proc/self/cmdline").ok()?;
    let package = String::from_utf8(line.split(|b| *b == 0).next()?.to_vec()).ok()?;
    let package = package.split(':').next()?;
    let user = unsafe { libc::getuid() } / 100_000;
    Some(std::path::PathBuf::from(format!("/data/user/{user}/{package}/{under}")))
}

/// On a Mac, under its Application Support (`cache/…` under Caches).
#[cfg(all(target_os = "macos", not(any(test, feature = "test-vault"))))]
pub(crate) fn app_folder(under: &str) -> Option<std::path::PathBuf> {
    let library = std::path::PathBuf::from(std::env::var_os("HOME")?).join("Library");
    Some(match under.strip_prefix("cache/") {
        Some(under) => library.join("Caches/dev.yonder.mac").join(under),
        None => library.join("Application Support/dev.yonder.mac").join(under),
    })
}

/// Elsewhere (the tests), none.
#[cfg(not(any(target_os = "android", all(target_os = "macos", not(any(test, feature = "test-vault"))))))]
pub(crate) fn app_folder(_under: &str) -> Option<std::path::PathBuf> {
    None
}

/// The app's UI set (`nsh.json` `"rust"`).
#[native_module("app/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
    // The programs' icons (herdr-app's) and the lists' glyphs.
    registry.assets(assets!());
}

/// The app: the computers until one is open, then its workspace with the
/// pages pushed over it. It opens again on the computer it was on.
#[component]
pub fn App() -> impl IntoElement {
    if desk::begin() { desk::framed(contents).into_element() } else { contents().into_element() }
}

fn contents() -> impl IntoElement {
    let prefs = prefs::Prefs::provide();
    terminal::keep_drafts();
    away::start(prefs);
    let current = live::current();
    if current.with_untracked(|c| c.0.is_none())
        && let Some(computer) = link::reopen()
    {
        live::open(computer, None);
    }
    // What's on screen counts as seen only while the app is in front, and
    // back in front, the line is checked. Out of sight, terminals stream
    // nothing.
    let was = stored(true);
    effect(move || {
        let now = lifecycle();
        let active = now == nsh_core::platform::Lifecycle::Active;
        let before = was.replace(active);
        let back = active && !before;
        if !active {
            untracked(terminal::keep_draft_now);
        }
        if let Some(live) = current.with(|c| c.0.clone()) {
            live.engine.set_active(active);
            // In front, the app says it itself.
            if active {
                close_all_notifications();
            }
            live.engine.set_shown(now != nsh_core::platform::Lifecycle::Background);
            if now == nsh_core::platform::Lifecycle::Background {
                live.keep();
            }
            if back {
                let engine = live.engine.clone();
                spawn(async move { live::off(async move { engine.check().await }).await; });
            }
        }
    });
    view()
        .flex_1()
        .bg(theme::BACKGROUND)
        // Made again in another language (most words are said once).
        .child(dynamic(move || {
            let _ = i18n::chinese();
            match current.get().0 {
                Some(live) => connected(live).into_element(),
                // A page of its own, for the status bar it asks for.
                None => nav_stack().flex_1().child(nav_page().header_visible(false).status_bar(theme::status_bar).child(connect::computers_page())).into_element(),
            }
        }))
        // The sheet of choices, over every page (the computers' too).
        .child(models::host())
        .child(pick::host())
        .child(face::host())
}

/// A computer open: its home and the pages over it.
fn connected(live: Live) -> impl IntoElement {
    if desk::on() {
        return desk::connected(live).into_element();
    }
    let routes = nav::routes();
    let pages = live.clone();
    let home = home::home_page(live.clone());
    let stack = nav_stack()
        .flex_1()
        .child(nav_page().title(live.computer.name.clone()).header_visible(false).status_bar(theme::status_bar).child(home))
        .child(each(
            move || routes.with(|r| r.0.clone()),
            Route::key,
            move |route, depth| {
                let on_top = computed(move || routes.with(|r| r.0.len()) == depth.get() + 1);
                page(pages.clone(), route.get_untracked(), on_top).on_dismiss(move || nav::truncate(depth.get_untracked()))
            },
        ));
    view()
        .flex_1()
        .child(stack)
        // Over every page: one of the tasks, toasts, and the words a command
        // asks for.
        .child(matters::sheet(live.clone()))
        .child(notes::notes(live.clone()))
        .child(ui::prompt_dialog(live.asking, {
            let live = live.clone();
            move |words| live.answered(words)
        }))
        .into_element()
}

/// `route`'s page; `on_top`, whether no other is over it.
pub(crate) fn page(live: Live, route: Route, on_top: Memo<bool>) -> NavPage {
    match route {
        Route::Workspace => nav_page().title(live.computer.name.clone()).header_visible(false).status_bar(theme::status_bar).child(workspace::workspace_page(live)),
        Route::EditConnection => connect::edit_current_page(live),
        Route::Settings => settings::settings_page(live),
        Route::KeyBar => keybar::keybar_page(),
        Route::Files(place) => files::files_page(live, place),
        Route::File { place, path, line, heading } => files::file_page(live, place, path, line, heading),
        Route::Changes(place) => changes::changes_page(live, place),
        Route::Diff { place, changes, file } => changes::diff_page(live, place, changes, file),
        Route::Worktrees(place) => worktrees::worktrees_page(live, place),
        Route::Peek(address) => agents::peek_page(live, address),
        Route::Talk(address) => agents::talk_page(live, address, on_top),
        Route::Bot(bot) => bots::bot_page(live, bot, on_top),
        Route::Matters => matters::over_page(live),
        Route::Job(id) => jobs::job_page(live, id),
        Route::Change { id, title } => change::page(live, id, title),
        Route::Picture(picture) => jobs::picture_page(&picture),
        Route::Table(table) => note::table_page(live, &table),
        Route::Search => search::search_page(live),
        Route::AddMachine => machines::add_machine_page(live),
        Route::Text(text) => terminal::text_page(live, text),
        Route::Edited(argv) => edited::page(live, argv),
    }
}
