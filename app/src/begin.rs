//! On the desktop, a new conversation: with what, where; shown once it is
//! there.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::nav::{self, Route};
use crate::pick::{self, Icon, Item};
use crate::prefs::Prefs;
use crate::{chat, theme, ui};
use herdc_engine::tools::agents::Known;
use herdc_engine::tools::transcript::Harness;
use nsh_core::prelude::*;
use serde_json::json;
use std::time::{Duration, Instant};

/// What is being started, until it is there.
#[derive(Clone, Default, PartialEq)]
struct Starting(Option<String>);

/// A new terminal is looked for this long after it was asked for.
const COMES: Duration = Duration::from_secs(20);

/// Where it is begun; in no space, in one of its own.
#[derive(Default)]
struct Place {
    space: Option<String>,
    folder: Option<String>,
    machine: Option<String>,
}

/// Begins one where the agent at `beside` works; None: the person says in
/// which space, that of the one at `now` first.
pub fn talk(live: &Live, beside: Option<String>, now: Option<String>) {
    let place = beside.and_then(|a| place_of(live, &a));
    let first = now.and_then(|a| live.view.with_untracked(|v| v.terminal(&a).and_then(|t| crate::search::space_of(v, t, 0)).map(|s| s.id.clone())));
    let prefs = use_context::<Prefs>().expect("prefs");
    let live = live.clone();
    live.clone().outlive(async move {
        let Some(with) = whom(&live, place.as_ref()).await else { return };
        let place = match place {
            Some(place) => place,
            None => match asked(&live, &prefs, first).await {
                Some(place) => place,
                None => return,
            },
        };
        start(&live, &with, place).await;
    });
}

/// Where the agent at `address` works: its space, its folder, its machine.
fn place_of(live: &Live, address: &str) -> Option<Place> {
    live.view.with_untracked(|v| {
        let t = v.terminal(address)?;
        let space = crate::search::space_of(v, t, 0);
        let folder = space.map(|s| s.folder.clone()).filter(|f| !f.is_empty()).or_else(|| t["folder"].as_str().map(str::to_owned));
        Some(Place { space: space.map(|s| s.id.clone()), folder, machine: chat::machine_of(live, address) })
    })
}

/// With which agent: only those whose conversation can be shown, as another
/// would run unseen. From a project's name, in a menu by that.
async fn whom(live: &Live, place: Option<&Place>) -> Option<Known> {
    let mut known = crate::new_menu::known_agents(live, place.and_then(|p| p.machine.clone())).await;
    known.retain(|k| k.installed && Harness::of(k.key()).is_some());
    let items = known.iter().map(|k| Item::new(k.key(), k.name(), Icon::Program(k.program.clone()))).collect();
    let key = match place {
        Some(_) => pick::held(t!("New conversation with…"), items).await,
        None => pick::one(t!("New conversation with…"), items).await,
    }?;
    known.into_iter().find(|k| k.key() == key)
}

/// In which space, asked only where there is something to choose.
async fn asked(live: &Live, prefs: &Prefs, first: Option<String>) -> Option<Place> {
    let id = live.computer.id();
    let mut spaces: Vec<_> = live.view.with_untracked(|v| v.spaces.iter().map(|s| (s.id.clone(), s.name.clone(), s.folder.clone())).collect());
    spaces.sort_by_key(|s| Some(&s.0) != first.as_ref());
    let space = match &spaces[..] {
        [] => None,
        [one] => Some(one.0.clone()),
        _ => {
            let color = |s: &str| prefs.colors.with_untracked(|c| c.get(&format!("{id}\u{0}{s}")).copied()).unwrap_or(0);
            let items = spaces.iter().map(|(s, name, folder)| Item { more: folder.clone(), ..Item::new(s.clone(), name.clone(), Icon::Space(name.clone(), color(s))) }).collect();
            Some(pick::one(t!("In which project?"), items).await?)
        }
    };
    Some(Place { space, ..Place::default() })
}

async fn start(live: &Live, with: &Known, place: Place) {
    let before = live.engine.started();
    let Place { space, folder, machine } = place;
    match space {
        Some(space) => live.run("tab.new", json!({ "name": with.name(), "space": space, "folder": folder, "argv": with.run() })),
        None => live.run("space.new", json!({ "tab": with.name(), "folder": folder, "machine": machine, "argv": with.run() })),
    }
    let (asked, starting) = (Instant::now(), global::<Starting>());
    let looks_at = || nav::routes().with_untracked(|r| r.0.first().cloned());
    let from = looks_at();
    starting.set(Starting(Some(with.name().to_string())));
    while asked.elapsed() < COMES {
        off(tokio::time::sleep(Duration::from_millis(150))).await;
        let new = live.engine.started().into_iter().find(|a| !before.contains(a) && live.view.with_untracked(|v| v.terminal(a).is_some_and(chat::up)));
        if let Some(address) = new {
            starting.set(Starting(None));
            // Gone to another meanwhile, they aren't taken from it.
            if looks_at() == from {
                nav::to(Route::Talk(address));
            }
            return;
        }
    }
    starting.set(Starting(None));
    live.say(herdc_engine::Note::info(t!("{} hasn't come up", with.name()), t!("Its terminal may say why: look for it with ⌘K.")));
}

/// What is being started, in the bar over the conversation still shown;
/// nothing, what is there `else`.
pub fn starting(or_else: Text) -> View {
    let name = computed(|| global::<Starting>().with(|s| s.0.clone()));
    let idle = move || name.with(Option::is_none);
    view()
        .child(or_else.style_when(move || !idle(), |s| s.hidden()))
        .child(when(move || !idle(), move || {
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .test_id("starting")
                .child(ui::glyph("spinner", 13.0, theme::MUTED).animate_spin())
                .child(text(move || name.get().map(|n| t!("Starting {}…", n)).unwrap_or_default()).flex_shrink(1.0).text_size(theme::FOOTNOTE).text_color(theme::FOREGROUND).number_of_lines(1))
        }))
}
