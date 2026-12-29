//! Whom one talks to besides the bots, the same on the phone and on the
//! desktop (docs/adr/0074): who is listed, under which project, in what
//! order, and what each is called. The desktop draws it in its left column
//! ([`crate::desk`]); the phone's rows are here, with what each said last.

use crate::i18n::t;
use crate::live::Live;
use crate::nav::{self, Route};
use crate::prefs::Prefs;
use crate::{agents, bots, chat, lasts, theme, ui};
use herdc_engine::View as World;
use nsh_core::prelude::*;
use serde_json::Value;

/// An agent to talk to, as every list has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Talk {
    pub address: String,
    pub route: Route,
    pub name: String,
    pub status: &'static str,
    pub program: Value,
}

/// A project (Herdr's space, else the folder) and who works in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    /// Its space's id, else its folder: stays as the name changes (a space
    /// not named goes by its folder, and spaces are known after agents).
    key: String,
    pub name: String,
    pub talks: Vec<Talk>,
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

/// The project terminal `t` is in: its key, its name, and where it comes
/// among all.
fn project_of(v: &World, t: &Value) -> (String, String, usize) {
    let space = crate::search::space_of(v, t, 0);
    let folder = t["folder"].as_str().unwrap_or_default().trim_end_matches('/');
    let name = space.map(|s| s.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| folder.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("~").to_owned());
    let id = space.map(|s| s.id.as_str()).or_else(|| t["labels"]["herdr.space"].as_str()).filter(|id| !id.is_empty());
    let key = id.map_or_else(|| format!("in {name}"), str::to_owned);
    (key, name, space.and_then(|s| v.spaces.iter().position(|o| o.id == s.id)).unwrap_or(usize::MAX))
}

/// What terminal `t` goes by wherever it is named: as its row says.
pub fn named(v: &World, t: &Value) -> String {
    called(v, t, &project_of(v, t).1)
}

/// Who a job's lead or whoever asks is: a bot by its name, a conversation
/// (`@t5`) by its project's, as the lists have it, and which of several
/// there it is (docs/adr/0077).
pub fn whom(v: &World, who: &str) -> String {
    let Some(at) = who.strip_prefix('@') else { return who.to_owned() };
    let Some(t) = v.terminal(at).filter(|t| t["state"] != "finished") else {
        return if crate::live::known(v) { t!("A conversation that is closed").to_owned() } else { at.to_owned() };
    };
    let (_, name, _) = project_of(v, t);
    let all = projects(v).into_iter().find(|p| p.name == name).map(|p| p.talks).unwrap_or_default();
    match all.iter().position(|t| t.address == at) {
        Some(n) if all.len() > 1 => format!("{name} · {}", n + 1),
        _ => name,
    }
}

/// How `t` is; done, and looked at since: idle.
fn status(v: &World, t: &Value) -> &'static str {
    match agents::status_at(v, t["address"].as_str().unwrap_or_default()) {
        "done" if bots::seen(t) => "idle",
        s => s,
    }
}

/// How many of those listed, bots too, need the person, else how many are
/// done; those at addresses `skip` says (shown already) left out.
pub fn waiting(v: &World, skip: impl Fn(&str) -> bool) -> (usize, &'static str) {
    let rows = v.terminals.iter().filter(|t| t["state"] != "finished" && (bots::bot_of(t).is_some() || lists(t)) && !t["address"].as_str().is_none_or(&skip));
    let all: Vec<&str> = rows.map(|t| status(v, t)).collect();
    let count = |s: &str| all.iter().filter(|a| **a == s).count();
    match count("blocked") {
        0 => (count("done"), "done"),
        blocked => (blocked, "blocked"),
    }
}

/// The agents to talk to ([`lists`]), by project, in Herdr's order.
pub fn projects(v: &World) -> Vec<Project> {
    let mut out: Vec<(usize, Project)> = Vec::new();
    for t in &v.terminals {
        let Some(address) = t["address"].as_str() else { continue };
        if !lists(t) {
            continue;
        }
        let (key, name, at) = project_of(v, t);
        let talk = Talk { address: address.to_owned(), route: Route::Talk(address.to_owned()), name: called(v, t, &name), status: status(v, t), program: t["program"].clone() };
        match out.iter_mut().find(|(_, p)| p.name == name) {
            Some((first, p)) => {
                if at < *first {
                    (*first, p.key) = (at, key);
                }
                p.talks.push(talk);
            }
            None => out.push((at, Project { key, name, talks: vec![talk] })),
        }
    }
    out.sort_by_key(|(at, _)| *at);
    out.into_iter().map(|(_, p)| p).collect()
}

/// A line of the desktop's left column under the bots: a project's name, or one of
/// its agents.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Project(String, bool, Option<&'static str>),
    Talk(Talk),
}

impl Line {
    pub fn key(&self) -> String {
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

pub fn lines(all: &[Project], folded: impl Fn(&str) -> bool) -> Vec<Line> {
    all.iter()
        .flat_map(|p| {
            let shut = folded(&p.name);
            let talks = if shut { Vec::new() } else { p.talks.clone() };
            std::iter::once(Line::Project(p.name.clone(), !shut, shut.then(|| pressing(&p.talks)).flatten())).chain(talks.into_iter().map(Line::Talk))
        })
        .collect()
}

/// How a project's fold is kept among [`Prefs::folded`].
pub fn fold_key(project: &str) -> String {
    format!("project:{project}")
}

// ---- the phone's ------------------------------------------------------------

/// The agents by project, under the bots.
pub fn list(live: Live) -> impl IntoElement {
    let world = live.view;
    let all = computed(move || world.with(|v| projects(v)));
    view().child(each(move || all.get(), |p| p.key.clone(), move |p, _| project(live.clone(), p)))
}

/// A project's agents under its name; folded, the most pressing of them.
fn project(live: Live, p: ReadSignal<Project>) -> impl IntoElement {
    let folded = use_context::<Prefs>().expect("prefs").folded;
    let name = move || p.with(|p| p.name.clone());
    let open = computed(move || !folded.with(|f| f.contains(&fold_key(&name()))));
    view()
        .child(
            ui::group_heading(move || open.get(), name, || theme::now(theme::DIM), move || p.with(|p| p.talks.len()))
                .label(move || t!("Fold or unfold {}", name()))
                .on_press(move || {
                    ui::smoothly();
                    let key = fold_key(&untracked(name));
                    folded.update(|f| if f.contains(&key) { f.retain(|k| *k != key) } else { f.push(key.clone()) });
                })
                .child(when(move || !open.get(), move || ui::status_mark(move || p.with(|p| pressing(&p.talks)), || true))),
        )
        .child(when(move || open.get(), move || {
            let live = live.clone();
            view().mx(theme::INSET).rounded(theme::CARD_RADIUS).overflow_hidden().child(each(move || p.with(|p| p.talks.clone()), |t| t.address.clone(), move |t, _| row(live.clone(), t)))
        }))
}

/// An agent's row, as a bot's: what runs, its name, when it last said
/// something and what. A tap is its conversation; held, it can be stopped.
fn row(live: Live, t: ReadSignal<Talk>) -> impl IntoElement {
    let (address, computer) = (t.with_untracked(|t| t.address.clone()), live.computer.id());
    let last = {
        let address = address.clone();
        computed(move || lasts::of_agent(&computer, &address))
    };
    let status = move || t.with(|t| t.status);
    let name = move || t.with(|t| t.name.clone());
    let said = move || last.get().map(|l| lasts::preview(&l)).filter(|l| !l.is_empty()).unwrap_or_else(|| t.with(|t| t.program["name"].as_str().unwrap_or_default().to_owned()));
    let time = move || last.get().filter(|l| l.at > 0).map(|l| chat::time_of(l.at)).unwrap_or_default();
    let held = address.clone();
    view()
        .flex_row()
        .items_center()
        .gap(px(16.0))
        .px(px(16.0))
        .min_h(px(64.0))
        .py(px(8.0))
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .label(move || format!("{}, {}", name(), bots::word(Some(status()))))
        .test_id(&format!("talk:{address}"))
        .on_press(move || nav::push(t.with_untracked(|t| t.route.clone())))
        .on_long_press(move || {
            ui::felt(ui::Felt::Held);
            let (live, address, called) = (live.clone(), held.clone(), untracked(name));
            spawn(async move {
                use crate::pick::{self, Item};
                if pick::one(&called, vec![Item::glyph("kill", t!("Stop it"), "square").danger()]).await.is_some() {
                    agents::stop(live, address).await;
                }
            });
        })
        .child(view().w(px(46.0)).items_center().child(
            view().w(px(38.0)).h(px(38.0)).rounded(px(11.0)).bg(theme::RAISED).items_center().justify_center().child(ui::program_icon(move || t.with(|t| t.program.clone()), 20.0)),
        ))
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(text(name).flex_1().text_size(theme::BODY).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).number_of_lines(1))
                        .child(text(time).text_size(theme::CAPTION).text_color(theme::DIM)),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(text(said).flex_1().text_size(theme::FOOTNOTE).line_height(px(18.0)).text_color(theme::MUTED).number_of_lines(1))
                        .child(ui::status_mark(move || Some(status()).filter(|s| *s != "idle"), || true)),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    fn who_leads_or_asks_is_called_as_the_lists_call_it() {
        let mut v = world();
        // The only one of its project; the second of another; a bot.
        assert_eq!([whom(&v, "@t2"), whom(&v, "@t1"), whom(&v, "@t3"), whom(&v, "nova")], ["nova", "ops · 1", "ops · 2", "nova"]);
        // Not reached yet, nobody knows whether it is closed.
        assert_eq!([whom(&v, "@t8"), whom(&v, "@t77")], ["t8", "t77"]);
        v.terminals.retain(|t| t["address"] != "t1");
        assert_eq!(whom(&v, "@t3"), "ops");
    }

    /// A row made again under a finger loses its press.
    #[test]
    fn a_project_stays_the_same_one_as_its_space_comes_to_be_known_and_is_renamed() {
        let of = |v: &World| projects(v).into_iter().find(|p| p.talks.iter().any(|t| t.address == "t2")).map(|p| (p.key, p.name)).unwrap();
        let mut v = world();
        v.terminals[1]["folder"] = "/tmp/example/lately".into();
        let mut early = v.clone();
        early.spaces.clear();
        assert_eq!(of(&early), ("s1".into(), "lately".into()));
        assert_eq!(of(&v), ("s1".into(), "nova".into()));
        v.spaces[0].name = "other".into();
        assert_eq!(of(&v), ("s1".into(), "other".into()));
    }

    #[test]
    fn a_project_folded_says_what_presses_most_in_it() {
        let all = projects(&world());
        let shown = lines(&all, |p| p == "lab");
        assert_eq!(shown.last(), Some(&Line::Project("lab".into(), false, Some("blocked"))));
        assert_eq!(shown[0], Line::Project("nova".into(), true, None));
    }

    #[test]
    fn what_waits_is_what_is_listed_and_not_what_was_seen() {
        let mut v = world();
        // t4 is blocked; t2 is done, t1 done and seen.
        assert_eq!(waiting(&v, |_| false), (1, "blocked"));
        assert_eq!(waiting(&v, |a| a == "t4"), (1, "done"));
        // A bot counts, one at a job doesn't: it has no row.
        v.terminals[4]["status"] = "blocked".into();
        v.terminals[5]["status"] = "blocked".into();
        assert_eq!(waiting(&v, |_| false), (2, "blocked"));
    }

    #[test]
    fn one_goes_by_its_row_s_name_everywhere() {
        let v = world();
        assert_eq!(named(&v, &v.terminals[3]), "Tidy up", "without its project's");
    }
}
