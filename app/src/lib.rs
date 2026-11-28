//! herdc: Herdr on the phone. It reaches the computer running Herdr over
//! SSH (the LAN, or Tailscale from anywhere), talks to its herdr-core as
//! the desktop app does, and shows the same spaces, tabs, panes and agents
//! in a phone's own way.

#[macro_use]
mod i18n;
mod keybar;
mod agents;
mod avatar;
mod bot_view;
mod bots;
mod changes;
mod chat;
mod connect;
mod files;
mod home;
mod lead;
mod link;
mod live;
mod machines;
mod menu;
mod nav;
mod panel;
mod new_menu;
mod notes;
mod pick;
mod prefs;
mod search;
mod settings;
mod shell;
mod terminal;
mod theme;
mod timeline;
mod ui;
mod vault;

/// What the headless tests' build kept, opened (`vault::open`): the tests
/// check that it is sealed, and sealed what was given.
#[cfg(feature = "test-vault")]
#[doc(hidden)]
pub fn opened_for_tests(kept: &str) -> Option<String> {
    vault::open(kept)
}
/// Where the headless tests' "This Mac" looks for hc: `shell` asked
/// first, then `places` (a fake hc; never the person's own).
#[cfg(feature = "test-vault")]
#[doc(hidden)]
pub fn look_for_hc_in_tests(shell: std::path::PathBuf, places: Vec<std::path::PathBuf>) {
    *link::LOOK_FOR_HC.lock().unwrap() = Some((shell, places));
}
mod workspace;
mod worktrees;

use live::Live;
use nav::Route;
use nsh_base::{nav_page, nav_stack};
use nsh_core::element::Screen;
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

/// Whether the app is the Mac's own (the desktop app), not a phone's: it
/// then reaches this Mac's core without SSH ([`link::local_connector`]).
/// Decided by the platform the app runs on, so the headless tests (a
/// phone by default) keep the phone's way unless they say macOS.
pub(crate) fn desktop() -> bool {
    cfg!(not(target_os = "android")) && try_os() == Some(nsh_core::platform::Os::MacOs)
}

/// Off a phone (the tests), none.
#[cfg(not(target_os = "android"))]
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
/// pages pushed over it. It opens again on the computer it was on; on a
/// Mac with no computer kept yet, on this Mac.
#[component]
pub fn App() -> impl IntoElement {
    prefs::Prefs::provide();
    let current = live::current();
    if current.with_untracked(|c| c.0.is_none()) {
        if let Some(computer) = link::reopen() {
            live::open(computer, None);
        } else if desktop() && link::computers().is_empty() {
            live::open(link::Computer::this_mac(), None);
        }
    }
    // What's on screen counts as seen only while the app is in front, and
    // back in front, the line is checked. Out of sight, terminals stream
    // nothing.
    let was = stored(true);
    effect(move || {
        let now = lifecycle();
        let active = now == nsh_core::platform::Lifecycle::Active;
        let back = active && !was.replace(active);
        if let Some(live) = current.with(|c| c.0.clone()) {
            live.engine.set_active(active);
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
    effect(move || desktop_menu(current.with(|c| c.0.is_some()), &shell::members().get().0));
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
        .child(pick::host())
}

/// The menu bar on a desktop: the platform's usual one (Quit ⌘Q, Close
/// ⌘W, the text fields' Edit), with Settings ⌘, while a computer is open,
/// and the roster's ⌘1 (the main agent) to ⌘9 (its persistent bots).
fn desktop_menu(open: bool, members: &[String]) {
    use nsh_core::desktop::MenuRole;
    use nsh_core::element::desktop::{set_application_menu, MenuItem};
    let _ = i18n::chinese();
    let role = MenuItem::role;
    let settings = MenuItem::new(t!("Settings")).shortcut("mod+,").disabled(!open).on_select(|| {
        if nav::routes().with_untracked(|r| r.0.last().map(Route::key)) != Some(Route::Settings.key()) {
            nav::push(Route::Settings);
        }
    });
    let roster = shell::shortcuts(members).into_iter().map(|(key, pick)| {
        let label = match &pick {
            shell::Pick::Bot(name) => name.clone(),
            _ => t!("Lead").to_owned(),
        };
        MenuItem::new(label).shortcut(&format!("mod+{key}")).disabled(!open).on_select(move || shell::go(pick.clone()))
    });
    set_application_menu(vec![
        MenuItem::submenu("Yonder", [role(MenuRole::About), MenuItem::separator(), settings, MenuItem::separator(), role(MenuRole::Hide), role(MenuRole::HideOthers), role(MenuRole::ShowAll), MenuItem::separator(), role(MenuRole::Quit)]),
        MenuItem::submenu("Edit", [role(MenuRole::Undo), role(MenuRole::Redo), MenuItem::separator(), role(MenuRole::Cut), role(MenuRole::Copy), role(MenuRole::Paste), role(MenuRole::SelectAll)]),
        MenuItem::submenu(t!("Roster"), roster.collect::<Vec<_>>()),
        MenuItem::submenu("Window", [role(MenuRole::Minimize), role(MenuRole::Zoom), role(MenuRole::ToggleFullScreen), MenuItem::separator(), role(MenuRole::Close)]),
    ]);
}

/// A computer open: its home and the pages over it; on the desktop, the
/// window of [`shell`] with the picked one's page and those over it.
fn connected(live: Live) -> impl IntoElement {
    let routes = nav::routes();
    let pages = live.clone();
    let home = if desktop() { shell::stage(live.clone()).into_element() } else { home::home_page(live.clone()).into_element() };
    let stack = nav_stack()
        .flex_1()
        .child(nav_page().title(live.computer.name.clone()).header_visible(false).status_bar(theme::status_bar).child(home))
        .child(each(
            move || routes.with(|r| r.0.clone()),
            Route::key,
            move |route, depth| page(pages.clone(), route.get_untracked()).on_dismiss(move || nav::truncate(depth.get_untracked())),
        ));
    view()
        .flex_1()
        .child(if desktop() { shell::frame(live.clone(), stack).into_element() } else { stack.into_element() })
        // Over every page: toasts, and the words a command asks for.
        .child(notes::notes(live.clone()))
        .child(ui::prompt_dialog(live.asking, {
            let live = live.clone();
            move |words| live.answered(words)
        }))
}

fn page(live: Live, route: Route) -> Screen {
    match route {
        Route::Workspace => nav_page().title(live.computer.name.clone()).header_visible(false).status_bar(theme::status_bar).child(workspace::workspace_page(live)),
        Route::EditConnection => connect::edit_current_page(live),
        Route::Settings => settings::settings_page(live),
        Route::KeyBar => keybar::keybar_page(),
        Route::Files(place) => files::files_page(live, place),
        Route::File { place, path, line } => files::file_page(live, place, path, line),
        Route::Changes(place) => changes::changes_page(live, place),
        Route::Diff { place, changes, file } => changes::diff_page(live, place, changes, file),
        Route::Worktrees(place) => worktrees::worktrees_page(live, place),
        Route::Peek(address) => agents::peek_page(live, address),
        Route::Search => search::search_page(live),
        Route::AddMachine => machines::add_machine_page(live),
        Route::AddComputer => connect::add_computer_page(),
        Route::Text(text) => terminal::text_page(live, text),
        Route::Step(call) => chat::step_page(live, call),
        Route::Bots => bots::bots_page(live),
        Route::Bot(name) => bots::bot_page(live, name),
    }
}
