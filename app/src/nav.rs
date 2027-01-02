//! The pages pushed over the home page (the desktop's sidebar), kept as
//! routes: the workspace first, the others over it.

use herdc_engine::tools::changes::Changes;
use herdc_engine::tools::Place;
use nsh_core::prelude::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    /// The shown space's tabs and panes.
    Workspace,
    Settings,
    EditConnection,
    /// A folder's tree.
    Files(Place),
    /// A file of it, by its path under the folder; at a line (from 1), or
    /// a heading, when one was said with it.
    File { place: Place, path: String, line: Option<u32>, heading: Option<String> },
    /// The changes of the repo a folder is in.
    Changes(Place),
    /// One changed file's diff.
    Diff { place: Place, changes: Arc<Changes>, file: usize },
    /// The checkouts of the repo a folder is in.
    Worktrees(Place),
    /// A terminal without a pane (a sub-agent), looked at.
    Peek(String),
    /// An agent (Pi, Claude Code, codex) as a conversation, by its
    /// terminal's address; its terminal a tap away.
    Talk(String),
    /// A bot, by name: its conversation while it runs ([`crate::bots`]).
    Bot(String),
    /// A reminder (by its id) or a worker (by its name) to change
    /// ([`crate::change`]), and what it goes by.
    Change { id: String, title: String },
    /// A picture, as large as wanted: its data and its width over its
    /// height.
    Picture(Arc<(String, f32)>),
    /// A file's table by itself.
    Table(Arc<crate::note::Alone>),
    /// Another machine for the computer to reach.
    AddMachine,
    /// A terminal's text, to select from.
    Text(Arc<String>),
    /// What a turn changed in files: how to ask for its edits whole.
    Edited(Arc<Vec<String>>),
    /// The key bar's keys, to choose.
    KeyBar,
    /// Every terminal on every machine, found by typing.
    Search,
}

impl Route {
    pub fn key(&self) -> String {
        match self {
            Route::Diff { changes, file, .. } => format!("Diff {} {file}", changes.root),
            Route::Text(text) => format!("Text {:p}", Arc::as_ptr(text)),
            Route::Picture(picture) => format!("Picture {:p}", Arc::as_ptr(picture)),
            Route::Table(table) => format!("Table {:p}", Arc::as_ptr(table)),
            Route::Edited(argv) => format!("Edited {:p}", Arc::as_ptr(argv)),
            other => format!("{other:?}"),
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub struct Routes(pub Vec<Route>);

/// A page kept for when the app opens again (`crate::prefs::Place`):
/// those that are where one is, not what one looked at on the way.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    Workspace,
    Bot(String),
    Talk(String),
}

impl Page {
    pub fn route(&self) -> Route {
        match self {
            Page::Workspace => Route::Workspace,
            Page::Bot(bot) => Route::Bot(bot.clone()),
            Page::Talk(address) => Route::Talk(address.clone()),
        }
    }
}

/// The pages of `routes` to open again: from the first, up to one that
/// isn't a [`Page`] (a file, a step, the settings).
pub fn pages(routes: &[Route]) -> Vec<Page> {
    routes
        .iter()
        .map_while(|r| match r {
            Route::Workspace => Some(Page::Workspace),
            Route::Bot(bot) => Some(Page::Bot(bot.clone())),
            Route::Talk(address) => Some(Page::Talk(address.clone())),
            _ => None,
        })
        .collect()
}

pub fn routes() -> Signal<Routes> {
    global::<Routes>()
}

impl Route {
    /// On the desktop, in the middle: whom one talks to, not something
    /// looked at beside it.
    pub fn talk(&self) -> bool {
        matches!(self, Route::Bot(_) | Route::Talk(_) | Route::Peek(_))
    }

    /// Of no one conversation: stays beside whichever is talked to.
    fn stays(&self) -> bool {
        matches!(self, Route::Change { .. })
    }
}

/// What was beside each conversation as another was turned to.
#[derive(Clone, Default, PartialEq)]
struct Left(Vec<(Route, Vec<Route>)>);

/// On the desktop, the first route is the conversation in the middle, and
/// the others the pages beside it ([`crate::desk`]): its own, there again
/// when it is turned back to.
fn talk_to(route: Route) {
    let left = global::<Left>();
    routes().update(|r| {
        if r.0.first() == Some(&route) {
            // Under the settings: away with them.
            return if setting(r) { r.0.truncate(1) };
        }
        let at = r.0.iter().position(|b| !b.talk()).unwrap_or(r.0.len());
        let beside = r.0.split_off(at);
        let stays = beside.first().is_some_and(Route::stays);
        let mut all = left.get_untracked().0;
        if let Some(from) = r.0.pop() {
            all.retain(|(of, _)| *of != from);
            if !stays && !beside.is_empty() && !beside.contains(&Route::Settings) {
                all.push((from, beside.clone()));
            }
        }
        let own = || all.iter().find(|(of, _)| *of == route).map(|(_, b)| b.clone()).unwrap_or_default();
        let beside = if stays { beside } else { own() };
        left.set(Left(all));
        r.0 = std::iter::once(route).chain(beside).collect();
    });
}

/// Whether the desktop's window is the settings', and the pages opened
/// from them, not the conversation ([`crate::desk`]).
pub fn setting(routes: &Routes) -> bool {
    crate::desk::on() && routes.0.contains(&Route::Settings)
}

/// On the desktop, `route` beside the conversation instead of what is.
pub fn beside(route: Route) {
    routes().update(|r| {
        r.0.retain(Route::talk);
        r.0.push(route);
    });
}

/// How many pages of `routes` are never gone back from: on the desktop,
/// the conversation in the middle.
fn kept(routes: &[Route]) -> usize {
    usize::from(crate::desk::on() && routes.first().is_some_and(Route::talk))
}

/// Shows a page over the ones shown (the terminal's keyboard goes).
pub fn push(route: Route) {
    if crate::desk::on() {
        if route.talk() {
            return talk_to(route);
        }
        return routes().update(|r| if r.0.last() != Some(&route) { r.0.push(route) });
    }
    dismiss_keyboard();
    routes().update(|r| r.0.push(route));
}

/// To `route`'s page: back to it, if it is under the ones shown.
pub fn to(route: Route) {
    if crate::desk::on() && route.talk() {
        return talk_to(route);
    }
    match routes().with_untracked(|r| r.0.iter().position(|at| *at == route)) {
        Some(at) => truncate(at + 1),
        None => push(route),
    }
}

/// Back to the first `depth` pages.
pub fn truncate(depth: usize) {
    routes().update(|r| r.0.truncate(depth.max(kept(&r.0))));
}

/// The page shown instead by another (the next file's diff): back to it, if
/// it is under the ones shown.
pub fn replace(route: Route) {
    if crate::desk::on() && route.talk() {
        return talk_to(route);
    }
    routes().update(|r| {
        r.0.pop();
        match r.0.iter().position(|at| *at == route) {
            Some(at) => r.0.truncate(at + 1),
            None => r.0.push(route),
        }
    });
}

/// Whether nothing but the home page is under the last page: its way
/// back is to the list of conversations.
pub fn first() -> bool {
    !crate::desk::on() && routes().with_untracked(|r| r.0.len() <= 1)
}

/// Back one page.
pub fn back() {
    routes().update(|r| if r.0.len() > kept(&r.0) { r.0.pop(); });
}

/// Whether `route`'s page is the one on top, with the app in front.
pub fn looked_at(route: &Route) -> bool {
    let shown = |r: &Routes| r.0.last() == Some(route) || crate::desk::on() && r.0.first() == Some(route) && !setting(r);
    crate::desk::in_sight() && routes().with_untracked(shown)
}

/// Runs `look` every `every` while `route`'s page is looked at, and at
/// once when it is again: covered, or the app away, it asks nothing.
pub async fn while_looked_at<F: std::future::Future<Output = ()>>(route: Route, every: Duration, look: impl Fn() -> F) {
    let mut last: Option<Instant> = None;
    loop {
        if !looked_at(&route) {
            last = None;
        } else if last.is_none_or(|at| at.elapsed() >= every) {
            look().await;
            last = Some(Instant::now());
        }
        crate::live::off(tokio::time::sleep(Duration::from_secs(1))).await;
    }
}

/// Back to the home page.
pub fn home() {
    truncate(0);
}

/// To the workspace, the pages over it gone.
pub fn workspace() {
    // The desktop has none: Herdr's own window does.
    if crate::desk::on() {
        return;
    }
    dismiss_keyboard();
    routes().set(Routes(vec![Route::Workspace]));
}
