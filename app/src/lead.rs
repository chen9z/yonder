//! The lead: the bot this phone talks to first, chosen in Settings for
//! each computer (spec 6). It is known by its terminal's `yonder.bot`
//! label, which `yonder bot exec` puts on it, so a new session, in a new
//! terminal, is still it. It has the first home tab: the agents working
//! for it, the conversation with it (else its terminal); not running, a
//! button that starts it again as it was last seen started.

use crate::agents;
use crate::live::Live;
use crate::nav::{self, Route};
use crate::prefs::Prefs;
use crate::{theme, ui};
use herdc_engine::View;
use herdc_model::programs;
use nsh_core::prelude::*;
use serde_json::{json, Value};

/// The label a bot's terminal has (`yonder bot exec` puts it on).
pub const LABEL: &str = "yonder.bot";

fn bot_of(t: &Value) -> Option<&str> {
    t["labels"][LABEL].as_str().filter(|b| !b.is_empty())
}

/// A terminal whose agent runs: not finished, nor back at its shell (an
/// agent saying how it is shows as itself: [`programs::of`]).
fn running(t: &Value) -> bool {
    t["state"] != "finished" && t["program"]["shell"] != true
}

/// The bots running on the computer, each once, by name.
pub fn bots(v: &View) -> Vec<String> {
    let mut out: Vec<String> = v.terminals.iter().filter(|t| running(t)).filter_map(|t| bot_of(t).map(str::to_owned)).collect();
    out.sort();
    out.dedup();
    out
}

/// The lead running: its terminal, how it is, how it was started.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub address: String,
    /// The terminal's status (`working`, `blocked`, `done`, `idle`).
    pub status: &'static str,
    /// Its harness's session reads as a conversation.
    pub talks: bool,
    /// Its command, without the shell a new tab puts around it.
    pub command: Vec<String>,
    /// The space it runs in.
    pub space: Option<String>,
}

/// Bot `bot`'s terminal, running; one that reads as a conversation first.
pub fn find(v: &View, bot: &str) -> Option<Found> {
    let theirs = || v.terminals.iter().filter(|t| running(t) && bot_of(t) == Some(bot));
    let t = theirs().find(|t| crate::chat::readable_record(t)).or_else(|| theirs().next())?;
    let argv: Vec<String> = t["argv"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    Some(Found {
        address: t["address"].as_str().unwrap_or_default().to_owned(),
        status: crate::agents::status_of(t).unwrap_or("idle"),
        talks: crate::chat::readable_record(t),
        command: programs::unwrapped(&argv).to_vec(),
        space: t["labels"]["herdr.space"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
    })
}

/// The bot this computer's first tab talks to (followed).
pub fn chosen(live: &Live) -> Memo<Option<String>> {
    let prefs = use_context::<Prefs>().expect("prefs");
    let id = live.computer.id();
    computed(move || prefs.lead(&id).map(|l| l.bot))
}

/// The lead's terminal while it runs; how it was started kept as seen.
pub fn found(live: &Live) -> Memo<Option<Found>> {
    let prefs = use_context::<Prefs>().expect("prefs");
    let (chosen, world, id) = (chosen(live), live.view, live.computer.id());
    let found = computed(move || chosen.get().and_then(|bot| world.with(|v| find(v, &bot))));
    effect(move || {
        if let (Some(bot), Some(f)) = (chosen.get(), found.get()) {
            prefs.saw_lead(&id, &bot, f.command, f.space);
        }
    });
    found
}

/// What it asks of the person: blocked, else said something not read.
pub fn waiting(found: Memo<Option<Found>>) -> Memo<(usize, &'static str)> {
    computed(move || match found.with(|f| f.as_ref().map(|f| f.status)) {
        Some("blocked") => (1, "blocked"),
        Some("done") => (1, "done"),
        _ => (0, "blocked"),
    })
}

/// What its tab shows.
#[derive(Clone, Debug, PartialEq)]
enum Page {
    /// Running: its terminal, as a conversation or not.
    Running(String, bool),
    /// Not running: its name, and whether it can be started from here.
    Asleep(String, bool),
}

/// The lead's tab: the agents working for it, the conversation (or its
/// terminal) and a field to write to it; not running, the button that
/// starts it as it last ran.
pub fn lead_page(live: Live, found: Memo<Option<Found>>) -> impl IntoElement {
    let prefs = use_context::<Prefs>().expect("prefs");
    let id = live.computer.id();
    let talking = computed(|| crate::chat::talking().get().0);
    let page = computed(move || match found.get() {
        Some(f) => Page::Running(f.address, f.talks && talking.get()),
        None => {
            let lead = prefs.lead(&id).unwrap_or_default();
            Page::Asleep(lead.bot, !lead.command.is_empty())
        }
    });
    dynamic(move || match page.get() {
        Page::Running(address, talks) => {
            let name = untracked(|| prefs.lead(&live.computer.id())).map(|l| l.bot).unwrap_or_default();
            view().flex_1().child(team(live.clone(), address.clone())).child(crate::chat::talk_or_terminal(live.clone(), address, name, talks)).into_element()
        }
        Page::Asleep(bot, startable) => asleep(live.clone(), bot, startable).into_element(),
    })
}

/// The lead not running: started from here as it last ran, else once on
/// the computer first.
fn asleep(live: Live, bot: String, startable: bool) -> impl IntoElement {
    let said = if startable {
        t!("Started, it is a new session in the space it last ran in; its SOUL.md and MEMORY.md go with it.").to_owned()
    } else {
        t!("Start it once on the computer (in Herdr, its space's +); after that it starts from here too.").to_owned()
    };
    let act = startable.then(|| {
        let (live, bot) = (live.clone(), bot.clone());
        ui::button(t!("Start {}", bot.clone()), move || start(&live, &bot)).test_id("lead-start")
    });
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .px(px(32.0))
        .gap(px(12.0))
        .test_id("lead-asleep")
        .child(ui::glyph("lead", 40.0, theme::DIM))
        .child(text(t!("{} isn't running", bot)).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).text_center())
        .child(text(said).text_size(theme::CALLOUT).line_height(px(20.0)).text_color(theme::MUTED).text_center())
        .children(act.map(|a| view().pt(px(8.0)).child(a)))
}

/// Starts the lead as it last ran: a new tab running its command, in its
/// space; that space closed (it was the space's last tab), in the shown
/// one (none, a new space).
fn start(live: &Live, bot: &str) {
    let prefs = use_context::<Prefs>().expect("prefs");
    let Some(lead) = prefs.lead(&live.computer.id()).filter(|l| l.bot == bot && !l.command.is_empty()) else { return };
    let space = lead.space.filter(|s| live.view.with_untracked(|v| v.spaces.iter().any(|sp| sp.id == *s)));
    live.run("tab.new", json!({ "name": bot, "space": space, "argv": lead.command }));
}

/// Settings' choice of the bot this computer's first tab talks to: those
/// running, the one chosen (running or not), or none.
pub fn pick(live: &Live) {
    let prefs = use_context::<Prefs>().expect("prefs");
    let live = live.clone();
    spawn(async move {
        use crate::pick::{self, Icon, Item};
        let id = live.computer.id();
        let now = prefs.lead(&id).map(|l| l.bot);
        let mut bots = live.view.with_untracked(|v| bots(v));
        if let Some(now) = &now
            && !bots.contains(now)
        {
            bots.push(now.clone());
        }
        let mut items = vec![Item::new("none", t!("None"), Icon::None).checked(now.is_none())];
        items.extend(bots.iter().map(|b| Item::new(format!("bot:{b}"), b.clone(), Icon::Glyph("lead")).checked(now.as_ref() == Some(b))));
        match pick::one(t!("Talk to first"), items).await.as_deref() {
            Some("none") => prefs.choose_lead(&id, None),
            Some(picked) => prefs.choose_lead(&id, picked.strip_prefix("bot:").map(str::to_owned)),
            None => {}
        }
    });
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

/// One agent working for it: what runs, its name, how it is; a tap opens
/// it as the Agents list does.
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
            if agents::readable(&live, &address) {
                nav::push(Route::Talk(address));
            } else if live.view.with_untracked(|v| v.agents.iter().any(|a| a.address == address)) {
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

    /// As the engine has it: `program` from its report, else what runs.
    fn terminal(address: &str, bot: &str, state: &str, foreground: &str, app: &str) -> Value {
        json!({
            "address": address, "state": state, "status": "blocked",
            "labels": { "yonder.bot": bot, "herdr.space": "sp1" },
            "program": programs::of(Some(app), &[foreground.to_owned()]),
            "report": { "app": app },
            "argv": ["/bin/zsh", "-lic", "\"$@\"; exec \"$0\" -li", "/bin/zsh", "/tmp/example/yonder", "bot", "exec", bot],
        })
    }

    #[test]
    fn the_lead_is_found_by_its_label_running_and_talking_first() {
        let mut v = View {
            terminals: vec![
                terminal("t1", "nova", "finished", "pi", "pi"),
                terminal("t2", "nova", "live", "zsh", ""),
                terminal("t3", "ops", "live", "codex", "codex"),
            ],
            ..View::default()
        };
        // Finished, or back at its shell: not running.
        assert_eq!(find(&v, "nova"), None);
        assert_eq!(bots(&v), ["ops"]);
        v.terminals.push(terminal("t4", "nova", "live", "node", "unknown"));
        v.terminals.push(terminal("t5", "nova", "live", "node", "pi"));
        let f = find(&v, "nova").unwrap();
        assert_eq!((f.address.as_str(), f.status, f.talks), ("t5", "blocked", true));
        assert_eq!(f.command, ["/tmp/example/yonder", "bot", "exec", "nova"]);
        assert_eq!(f.space.as_deref(), Some("sp1"));
        assert_eq!(bots(&v), ["nova", "ops"]);
    }
}
