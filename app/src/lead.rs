//! The lead (chief of staff): the bot whose `bot.toml` says `lead = true`
//! (spec 1.1, L1), started and stopped by Yonder as the other bots are.
//! Nobody picks it here: the bots' list (`yonder bot ls --json`) says
//! which it is. On the phone it has a tab of its own: the conversation
//! with it ([`crate::chat`]), else its terminal, the agents working for
//! it over it; not running, why and the one button (start, resume). On
//! the desktop it is the roster's first row, a bot's page as the others'.

use crate::agents;
use crate::avatar::avatar;
use crate::bots;
use crate::live::Live;
use crate::nav::{self, Route};
use crate::{theme, ui};
use nsh_core::prelude::*;
use serde_json::json;
use yonder_model::bots::BotRow;

/// The lead's row of the bots' list: the one valid bot saying `lead =
/// true` (yonder lists two as invalid leads: neither is it).
pub fn row_of(rows: &[BotRow]) -> Option<&BotRow> {
    let mut leads = rows.iter().filter(|r| r.valid && r.lead);
    let one = leads.next();
    if leads.next().is_some() { None } else { one }
}

/// The lead as the bots' list last said it.
pub fn row(live: &Live) -> Memo<Option<BotRow>> {
    let listed = bots::listed(live);
    computed(move || listed.with(|(rows, _)| row_of(rows).cloned()))
}

/// The lead running: its terminal, as the core has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub address: String,
    /// The terminal's status (`working`, `blocked`, `done`, `idle`).
    pub status: &'static str,
    /// Its harness's session reads as a conversation.
    pub talks: bool,
    /// The session its ledger says it runs.
    pub session: Option<String>,
}

/// A terminal's status word, kept.
fn status_of(t: &serde_json::Value) -> &'static str {
    match t["status"].as_str() {
        Some("working") => "working",
        Some("blocked") => "blocked",
        Some("done") => "done",
        _ => "idle",
    }
}

/// The lead's terminal while it is ready and the core has it running.
pub fn found(live: &Live) -> Memo<Option<Found>> {
    let (row, world) = (row(live), live.view);
    computed(move || {
        let row = row.get()?;
        let address = row.address.clone().filter(|_| row.state == "ready")?;
        world.with(|v| {
            let t = v.terminals.iter().find(|t| t["address"] == address.as_str() && t["state"].as_str() != Some("finished"))?;
            Some(Found { name: row.name.clone(), address: address.clone(), status: status_of(t), talks: crate::chat::readable_record(t), session: row.session.clone() })
        })
    })
}

/// The lead's terminal now, if it runs (not followed: for a press).
pub fn address_now(live: &Live) -> Option<String> {
    let rows = bots::rows_now();
    let row = row_of(&rows).filter(|r| r.state == "ready")?;
    let address = row.address.clone()?;
    live.view.with_untracked(|v| v.terminals.iter().any(|t| t["address"] == address.as_str() && t["state"].as_str() != Some("finished"))).then_some(address)
}

/// What it and the agents working for it ask of the person: how many
/// need them; else whether it said something not read yet (done).
pub fn waiting(live: &Live) -> Memo<(usize, &'static str)> {
    let (found, world) = (found(live), live.view);
    computed(move || {
        let Some(lead) = found.get() else { return (0, "blocked") };
        let team = world.with(|v| agents::listed_subs(&v.terminals, &v.agents, &lead.address));
        match (lead.status == "blocked") as usize + team.iter().filter(|s| s.status == Some("blocked")).count() {
            0 => ((lead.status == "done") as usize, "done"),
            blocked => (blocked, "blocked"),
        }
    })
}

/// Its tab's name: the lead's, else "Lead".
pub fn name(live: &Live) -> Memo<String> {
    let row = row(live);
    computed(move || row.with(|r| r.as_ref().map(|r| r.name.clone()).unwrap_or_else(|| t!("Lead").into())))
}

/// The phone's title on its tab: the lead's face, name and how it is;
/// the computer's name while there is none.
pub fn title(live: Live) -> impl IntoElement {
    let (row, found) = (row(&live), found(&live));
    let name = live.computer.name.clone();
    let who = computed(move || row.with(|r| r.as_ref().map(|r| (r.name.clone(), r.state.clone()))));
    dynamic(move || match who.get() {
        None => text(name.clone()).flex_1().pl(px(4.0)).text_size(theme::TITLE).font_weight(FontWeight::BOLD).text_color(theme::FOREGROUND).number_of_lines(1).into_element(),
        Some((called, state)) => {
            let look = computed(move || found.with(|f| match f.as_ref().map(|f| f.status) {
                Some("working") => "working",
                Some("blocked") => "blocked",
                Some(_) => "ready",
                None => look_of(&state),
            }));
            let look = move || look.get();
            let face = called.clone();
            view()
                .flex_1()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .pl(px(4.0))
                .h(px(48.0))
                .label(t!("Lead: {}", called))
                .child(dynamic(move || avatar(&face, look(), 32.0).into_element()))
                .child(
                    view()
                        .flex_shrink(1.0)
                        .gap(px(1.0))
                        .child(text(called).text_size(theme::HEADLINE).font_weight(FontWeight::BOLD).text_color(theme::FOREGROUND).number_of_lines(1))
                        .child(text(move || bots::state_word(look())).text_size(theme::CAPTION).text_color(theme::MUTED).number_of_lines(1)),
                )
                .into_element()
        }
    })
}

/// A bot's state as its face shows it.
fn look_of(state: &str) -> &'static str {
    match state {
        "starting" => "starting",
        "failed" => "failed",
        "paused" => "paused",
        "gone" => "gone",
        "unknown" => "unknown",
        _ => "stopped",
    }
}

/// Whether the lead shows as a conversation now: read so, and not turned
/// to its terminal.
pub fn talking(live: &Live) -> Memo<bool> {
    let found = found(live);
    computed(move || found.with(|f| f.as_ref().is_some_and(|f| f.talks)) && crate::chat::talking().get().0)
}

/// What the lead's tab shows.
#[derive(Clone, Debug, PartialEq)]
enum Page {
    /// Running: its terminal, as a conversation or not.
    Running(Found, bool),
    /// Listed, not running: its name, state, why it failed.
    Asleep(String, String, Option<String>),
    /// None says `lead = true`; why the list may be wrong (not read yet).
    None(Option<String>),
}

/// The lead's tab: the agents working for it, the conversation (or its
/// terminal), and what the person says to it; not running, why and the
/// button that starts or resumes it; none, how to make one.
pub fn lead_page(live: Live) -> impl IntoElement {
    let (row, found, listed) = (row(&live), found(&live), bots::listed(&live));
    let talking = talking(&live);
    let page = computed(move || match (found.get(), row.get()) {
        (Some(f), _) => Page::Running(f, talking.get()),
        (None, Some(r)) => Page::Asleep(r.name, r.state, r.reason),
        (None, None) => Page::None(listed.with(|(_, note)| note.clone())),
    });
    dynamic(move || match page.get() {
        Page::Running(f, talks) => {
            let shown = live.clone();
            view()
                .flex_1()
                .child(team(live.clone(), f.address.clone()))
                .child(if talks {
                    crate::chat::chat(shown, f.address, f.name, f.session).into_element()
                } else {
                    crate::terminal::talk(shown.engine.clone(), f.address, f.name).into_element()
                })
                .into_element()
        }
        Page::Asleep(name, state, reason) => asleep(live.clone(), name, &state, reason).into_element(),
        Page::None(note) => empty(t!("No lead yet").into(), note.unwrap_or_else(|| t!("Write lead = true in the bot.toml of one persistent bot on this computer: it is the lead, and shows here.").into()), None).into_element(),
    })
}

/// The lead not running: as its state says, with the one button.
fn asleep(live: Live, name: String, state: &str, reason: Option<String>) -> impl IntoElement {
    let (title, said, verb): (String, String, Option<(&'static str, String)>) = match state {
        "starting" => (t!("{} is starting", name), t!("Waiting until it is ready (90 s at most).").into(), None),
        // yonder says it runs; the core has no such terminal.
        "ready" => (t!("Can't see {}'s terminal", name), t!("yonder says it runs, but this computer's core has no such terminal. Its settings say more.").into(), None),
        "paused" => (t!("{} is paused", name), t!("Its session is kept on its computer; resumed, it carries on.").into(), Some(("resume", t!("Resume").into()))),
        "failed" => (t!("{} isn't running", name), reason.map_or_else(|| t!("It didn't start last time.").into(), |why| t!("Didn't start last time: {}", why)), Some(("start", t!("Start {}", name)))),
        _ => (t!("{} isn't running", name), t!("Its last session is kept; started, it carries on.").into(), Some(("start", t!("Start {}", name)))),
    };
    let act = verb.map(move |(verb, words)| {
        let (doing, failed) = untracked(|| bots::acting(&name));
        let label = if doing.is_some() { t!("Working on it…").to_owned() } else { words };
        let button = ui::button(label, move || bots::act(&live, verb, &name)).test_id("lead-act");
        view().gap(px(8.0)).items_center().child(button).children(failed.map(|f| text(f).text_size(theme::CAPTION).text_color(theme::BLOCKED).text_center().number_of_lines(3)))
    });
    empty(title, said, act)
}

/// No lead to talk to: why, and what can be done.
fn empty(title: String, said: String, act: Option<View>) -> impl IntoElement {
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .px(px(32.0))
        .gap(px(12.0))
        .test_id("lead-empty")
        .child(ui::glyph("lead", 40.0, theme::DIM))
        .child(text(title).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).text_center())
        .child(text(said).text_size(theme::CALLOUT).line_height(px(20.0)).text_color(theme::MUTED).text_center())
        .children(act.map(|a| view().pt(px(8.0)).child(a)))
}

/// The agents working for it (those it started, theirs too), each a tap
/// from its terminal; nothing while there are none.
fn team(live: Live, address: String) -> impl IntoElement {
    let world = live.view;
    let subs = computed(move || world.with(|v| agents::listed_subs(&v.terminals, &v.agents, &address)));
    when(move || subs.with(|s| !s.is_empty()), move || {
        let live = live.clone();
        scroll()
            .horizontal()
            .scrollbar(false)
            .flex_grow(0.0)
            .child(
                view().flex_row().gap(px(8.0)).px(px(12.0)).pt(px(2.0)).pb(px(8.0)).child(each(
                    move || subs.get(),
                    |s| s.address.clone(),
                    move |s, _| member(live.clone(), s),
                )),
            )
    })
}

/// One agent working for it: what runs, its name, how it is.
fn member(live: Live, s: ReadSignal<agents::Sub>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(32.0))
        .pl(px(10.0))
        .pr(px(8.0))
        .rounded(px(16.0))
        .bg(theme::RAISED)
        .border_1()
        .border_color(theme::BORDER)
        .active(|st| st.scale(ui::PRESSED))
        .transition()
        .duration(ui::QUICK)
        .role(AccessibilityRole::Button)
        .label(move || s.with(|s| t!("{}, sub-agent", s.name)))
        .on_press(move || {
            let address = s.with_untracked(|s| s.address.clone());
            if live.view.with_untracked(|v| v.agents.iter().any(|a| a.address == address)) {
                live.run("agent.focus", json!({ "terminal": address }));
                nav::workspace();
            } else {
                nav::push(Route::Peek(address));
            }
        })
        .child(ui::program_icon(move || s.with(|s| s.program.clone()), 14.0))
        .child(text(move || s.with(|s| s.name.clone())).max_w(px(140.0)).text_size(theme::CALLOUT).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(ui::status_mark(move || s.with(|s| s.status), || true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(name: &str, lead: bool, valid: bool) -> BotRow {
        BotRow { name: name.into(), valid, lead, kind: "persistent".into(), ..BotRow::default() }
    }

    #[test]
    fn the_lead_is_the_one_valid_bot_saying_so() {
        assert_eq!(row_of(&[bot("ops", false, true)]), None);
        let rows = [bot("ops", false, true), bot("nova", true, true)];
        assert_eq!(row_of(&rows).map(|r| r.name.as_str()), Some("nova"));
        // An invalid one is not it; two are none.
        assert_eq!(row_of(&[bot("nova", true, false)]), None);
        assert_eq!(row_of(&[bot("nova", true, true), bot("homelab", true, true)]), None);
    }
}
