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
use nsh_core::prelude::*;
use serde_json::{json, Value};

/// The label a bot's terminal has (`yonder bot exec` puts it on).
pub const LABEL: &str = "yonder.bot";

/// Shells: an agent's terminal back at one is not it running.
const SHELLS: &[&str] = &["sh", "bash", "zsh", "fish", "dash", "ksh", "-sh", "-bash", "-zsh"];

fn bot_of(t: &Value) -> Option<&str> {
    t["labels"][LABEL].as_str().filter(|b| !b.is_empty())
}

/// A terminal whose agent runs: not finished, and its agent saying how
/// it is (the core forgets that when it ends) or not back at its shell.
fn running(t: &Value) -> bool {
    let says = t.pointer("/report/app").and_then(Value::as_str).is_some_and(|a| !a.is_empty());
    t["state"].as_str() != Some("finished") && (says || !t["foreground"]["name"].as_str().is_some_and(|n| SHELLS.contains(&n)))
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
    let mut theirs: Vec<&Value> = v.terminals.iter().filter(|t| running(t) && bot_of(t) == Some(bot)).collect();
    theirs.sort_by_key(|t| !crate::chat::readable_record(t));
    let t = theirs.first()?;
    let status = match t["status"].as_str() {
        Some("working") => "working",
        Some("blocked") => "blocked",
        Some("done") => "done",
        _ => "idle",
    };
    let argv: Vec<String> = t["argv"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    Some(Found {
        address: t["address"].as_str().unwrap_or_default().to_owned(),
        status,
        talks: crate::chat::readable_record(t),
        command: command_of(&argv),
        space: t["labels"]["herdr.space"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
    })
}

/// A terminal's command without the shell a tab starts it in: Herdr's
/// (`zsh -lic '"$@"; exec "$0" -li' zsh <command>`) and this app's
/// (`sh -c <script> sh <command>`) both put it at argv[4..].
fn command_of(argv: &[String]) -> Vec<String> {
    let wrapped = argv.len() > 4 && matches!(argv[1].as_str(), "-c" | "-ic" | "-lc" | "-lic") && (argv[2].contains("\"$@\"") || argv[0] == "sh");
    if wrapped { argv[4..].to_vec() } else { argv.to_vec() }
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
            view()
                .flex_1()
                .child(team(live.clone(), address.clone()))
                .child(if talks {
                    crate::chat::chat(live.clone(), address, name).into_element()
                } else {
                    crate::terminal::talk(live.engine.clone(), address, name).into_element()
                })
                .into_element()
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
    let (live, bot) = (live.clone(), bot.to_owned());
    let space = lead.space.filter(|s| live.view.with_untracked(|v| v.spaces.iter().any(|sp| sp.id == *s)));
    spawn(async move {
        if let Some(space) = space {
            let (engine, args) = (live.engine.clone(), json!({ "name": bot, "space": space, "argv": lead.command }));
            if let Some(Ok(_)) = crate::live::off(async move { engine.run("tab.new", args).await }).await {
                return;
            }
        }
        live.run("tab.new", json!({ "name": bot, "argv": lead.command }));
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

    fn terminal(address: &str, bot: &str, state: &str, foreground: &str, app: &str) -> Value {
        json!({
            "address": address, "state": state, "status": "blocked",
            "labels": { "yonder.bot": bot, "herdr.space": "sp1" },
            "foreground": { "name": foreground },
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

    #[test]
    fn a_command_loses_the_shell_its_tab_put_around_it() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(command_of(&words(&["sh", "-c", "shell=…", "sh", "pi", "--x"])), ["pi", "--x"]);
        assert_eq!(command_of(&words(&["/bin/zsh", "-lic", "\"$@\"; exec \"$0\" -li", "/bin/zsh", "pi"])), ["pi"]);
        // Not a tab's shell: as it is.
        assert_eq!(command_of(&words(&["pi", "-c", "x", "y", "z"])), ["pi", "-c", "x", "y", "z"]);
        assert_eq!(command_of(&words(&["sh", "-c", "pi"])), ["sh", "-c", "pi"]);
    }
}
