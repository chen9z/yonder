//! Agents in their terminals: how each is, the sub-agents it started, and
//! its page, a conversation or its terminal looked at. The list of them is
//! [`crate::talks`]'s.

use crate::i18n::t;
use crate::live::Live;
use crate::nav::{self, Route};
use crate::theme;
use crate::ui;
use herdc_engine::AgentView;
use nsh_core::prelude::*;
use serde_json::{json, Value};

/// A sub-agent: its depth under the agent, address, name and status word.
#[derive(Clone, Debug, PartialEq)]
pub struct Sub {
    pub depth: usize,
    pub address: String,
    pub name: String,
    pub status: Option<&'static str>,
    pub program: Value,
}

/// A terminal's status as the app shows it: working, blocked (it asks),
/// stopped at an error, done, idle; None when it says none.
pub(crate) fn status_of(t: &Value) -> Option<&'static str> {
    match t["status"].as_str() {
        Some("working") => Some("working"),
        Some("blocked") => Some("blocked"),
        Some("error") => Some("error"),
        Some("done") => Some("done"),
        Some("idle") => Some("idle"),
        _ => None,
    }
}

/// The status of the agent at `address`, in a space or in none.
pub(crate) fn status_at(v: &herdc_engine::View, address: &str) -> &'static str {
    v.agents.iter().find(|a| a.address == address).map(|a| a.status).or_else(|| v.terminal(address).and_then(status_of)).unwrap_or("idle")
}

/// Whether the terminal at `address` still runs, in a space or in none.
pub(crate) fn runs(v: &herdc_engine::View, address: &str) -> bool {
    v.terminal(address).is_some_and(|t| t["state"] != "finished")
}

/// The live terminals `parent` started, depth first (the desktop's tree).
pub fn subs(terminals: &[Value], parent: &str) -> Vec<Sub> {
    fn walk(terminals: &[Value], parent: &str, depth: usize, out: &mut Vec<Sub>) {
        for t in terminals.iter().filter(|t| t["parent"] == parent && t["state"] != "finished") {
            let Some(address) = t["address"].as_str() else { continue };
            let name = ["name", "template"].iter().find_map(|k| t[*k].as_str()).or(t["program"]["name"].as_str()).unwrap_or(address);
            // A sub-agent's done needs nobody: it reports to its lead.
            let status = match status_of(t) {
                Some("done") => Some("idle"),
                s => s,
            };
            out.push(Sub { depth, address: address.to_owned(), name: name.to_owned(), status, program: t["program"].clone() });
            if depth < 8 {
                walk(terminals, address, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(terminals, parent, 0, &mut out);
    out
}

/// Kept children use their listed status before done becomes idle.
// Adapted from herdr-app defaults/mods/agents/main.js, Apache-2.0.
pub fn listed_subs(terminals: &[Value], agents: &[AgentView], parent: &str) -> Vec<Sub> {
    let mut children = subs(terminals, parent);
    for child in &mut children {
        if let Some(kept) = agents.iter().find(|a| a.address == child.address) {
            child.status = Some(if kept.status == "done" { "idle" } else { kept.status });
        }
    }
    children
}

/// Stops an agent, once the person says so.
pub(crate) async fn stop(live: Live, address: String) {
    if ui::confirm(t!("Stop this agent?"), t!("It ends with its sub-agents."), t!("Stop")).await {
        live.run("terminal.kill", json!({ "terminal": address }));
    }
}

/// Shows the agent at `address`: as a conversation, if it reads as one;
/// else its pane in the workspace; else its terminal, looked at.
pub(crate) fn open(live: &Live, address: &str) {
    if readable(live, address) {
        nav::push(Route::Talk(address.to_owned()));
    } else if live.view.with_untracked(|v| v.agents.iter().any(|a| a.address == address)) {
        live.run("agent.focus", json!({ "terminal": address }));
        nav::workspace();
    } else {
        nav::push(Route::Peek(address.to_owned()));
    }
}

/// Whether the agent in terminal `address` reads as a conversation now.
pub(crate) fn readable(live: &Live, address: &str) -> bool {
    live.view.with_untracked(|v| v.terminal(address).is_some_and(crate::chat::readable_record))
}

/// What the agent at `address` goes by, as its row says.
fn name_of(world: Signal<std::sync::Arc<herdc_engine::View>>, address: String) -> impl Fn() -> String + Clone + 'static {
    move || world.with(|v| v.terminal(&address).map_or_else(|| address.clone(), |t| crate::talks::named(v, t)))
}

/// An agent as a conversation ([`crate::chat`]): what it said and did,
/// and a field to write to it; the header's one button turns it to its
/// terminal (still written to under it) and back.
pub fn talk_page(live: Live, address: String, on_top: Memo<bool>) -> nsh_core::element::NavPage {
    let name = name_of(live.view, address.clone());
    let talking = {
        let address = address.clone();
        computed(move || crate::chat::talking(&address))
    };
    // Its field says what runs: its name is over it, and may be long.
    let program = live.view.with_untracked(|v| v.terminal(&address).and_then(|t| t["program"]["name"].as_str().map(str::to_owned))).unwrap_or_default();
    let how = {
        let (world, of, at) = (live.view, address.clone(), address.clone());
        move || [world.with(|v| v.terminal(&of).map(|t| crate::bots::word(status_of(t)).to_owned())), crate::chat::tokens_held(&at)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    };
    let title = view()
        .px(px(6.0))
        .child(ui::at_most(190.0, text(name.clone()).text_size(theme::BODY).line_height(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1)))
        .child(text(how).test_id("how").text_size(theme::SMALL).line_height(px(14.0)).text_color(theme::MUTED).number_of_lines(1));
    ui::page(name)
        .map(|p| if nav::first() { crate::home::with_menu(p) } else { p })
        .header_title(title)
        .header_right(crate::chat::turn_button(address.clone()))
        // Above the keyboard, as the workspace's terminal is.
        .child(view().flex_1().pb(ui::bottom_inset).child(crate::bots::team(live.clone(), address.clone())).child(
            crate::chat::talk_or_terminal(live, address, program, talking, on_top),
        ))
}

/// A terminal without a pane, shown as it is: keep it (a pane of its own,
/// in a new tab) or go to the pane that shows it.
pub fn peek_page(live: Live, address: String) -> nsh_core::element::NavPage {
    let world = live.view;
    let name = name_of(world, address.clone());
    let in_pane = {
        let address = address.clone();
        computed(move || world.with(|v| v.spaces.iter().flat_map(|s| &s.tabs).flat_map(|t| &t.panes).any(|p| p.terminal.as_deref() == Some(&address))))
    };
    let act = {
        let (live, address) = (live.clone(), address.clone());
        move || {
            if in_pane.get_untracked() {
                live.run("pane.focus", json!({ "terminal": address }));
            } else {
                live.run("terminal.keep", json!({ "terminal": address }));
            }
            nav::workspace();
        }
    };
    ui::page(name)
        .header_right(
            view()
                .px(px(12.0))
                .h(px(40.0))
                .justify_center()
                .role(AccessibilityRole::Button)
                .on_press(act)
                .child(text(move || if in_pane.get() { t!("Go to") } else { t!("Keep") }).text_size(theme::BODY).text_color(theme::ACCENT)),
        )
        .child(crate::terminal::terminal(live.engine.clone(), address, crate::terminal::Swipes::Nothing))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    fn agent() -> herdc_engine::AgentView {
        serde_json::from_value(json!({ "address": "t1", "pane": "p1", "space": "s1", "space_name": "Project", "machine": null,
            "tab": "tab", "tab_index": 1, "tab_name": "1", "status": "working", "app": null, "program": {},
            "title": "", "seq": 1, "pinned": false, "focused": false })).unwrap()
    }

    #[test]
    fn a_kept_sub_agent_goes_by_its_listed_status_and_done_needs_nobody() {
        let mut kept = agent();
        (kept.address, kept.status) = ("t2".into(), "blocked");
        let terminals = [json!({"address": "t2", "parent": "t1", "state": "live", "status": "working"})];
        assert_eq!(super::listed_subs(&terminals, &[kept.clone()], "t1")[0].status, Some("blocked"));
        kept.status = "done";
        assert_eq!(super::listed_subs(&terminals, &[kept], "t1")[0].status, Some("idle"));
    }

    #[test]
    fn sub_agents_come_depth_first_and_finished_ones_go() {
        let terminals = [
            json!({"address": "t2", "parent": "t1", "name": "helper", "status": "working", "state": "live"}),
            json!({"address": "t3", "parent": "t2", "template": "reviewer", "status": "error", "state": "live"}),
            json!({"address": "t4", "parent": "t1", "program": {"name": "Codex"}, "state": "live"}),
            json!({"address": "t5", "parent": "t1", "name": "gone", "state": "finished"}),
        ];
        let shown: Vec<_> = super::subs(&terminals, "t1").into_iter().map(|s| (s.depth, s.name, s.status)).collect();
        assert_eq!(
            shown,
            [(0, "helper".into(), Some("working")), (1, "reviewer".into(), Some("error")), (0, "Codex".into(), None)]
        );
    }
}
