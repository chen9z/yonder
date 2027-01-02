//! The phone's own notifications, while the app is out of sight: an agent
//! that needs the person (or, asked for all, one that finished), and the
//! answer to what the person wrote; and what bots have for the person
//! ([`crate::matters`]). In front, the notes over the page say
//! it ([`crate::notes`]). They come for as long as Android lets the app
//! run and the line stand; nothing outside the app sends them.

use crate::i18n::t;
use crate::live::{known, Live};
use crate::notes::Notify;
use crate::prefs::Prefs;
use herdc_engine::Note;
use nsh_core::notifications::Notification;
use nsh_core::platform::Lifecycle;
use nsh_core::prelude::*;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Pressed as the app starts, the computer may take this long to say what
/// runs; then the app stays where it is.
const REACHED: Duration = Duration::from_secs(30);

/// The engine's word of an answer just told comes about when the view
/// that told it does: within this, it is the same news.
const SAME: Duration = Duration::from_secs(5);

/// By agent ([`id`]).
#[derive(Clone, Default, PartialEq)]
struct Wrote {
    /// Those the person wrote to, not answered since: the turn it was at.
    asked: BTreeMap<String, u64>,
    /// When each one's answer came.
    answered: BTreeMap<String, Instant>,
}

/// An agent's notification: a newer one takes its place. (macOS keeps of it
/// only what comes before a NUL.)
fn id(computer: &str, address: &str) -> String {
    format!("{computer} {address}")
}

/// The computer, and what on it, that the notification `id` is of.
fn of(id: &str) -> Option<(&str, &str)> {
    id.split_once(' ')
}

fn turn(t: &Value) -> u64 {
    t["turn"].as_u64().unwrap_or(0)
}

/// Whether `t`, written to at turn `asked`, has answered. Told by its turn,
/// not by seeing it work: a quick answer, or one that came while the line
/// was down, is never seen working.
fn has_answered(t: &Value, asked: u64) -> bool {
    turn(t) > asked && !matches!(t["status"].as_str(), Some("working" | "blocked" | "error"))
}

/// The person wrote to the agent at `address`: its answer is told. The
/// phone is asked to let the app tell it, once ever (Android 13 on).
pub fn wrote(live: &Live, address: &str) {
    let at = live.view.with_untracked(|v| v.terminals.iter().find(|t| t["address"] == address).map(turn)).unwrap_or(0);
    global::<Wrote>().update(|w| {
        w.asked.insert(id(&live.computer.id(), address), at);
    });
    if notify() != Notify::Off {
        spawn(async {
            request_notification_permission().await;
        });
    }
}

/// The setting of which news the person wants (Settings, Notifications): the
/// connection's tasks, which tell it, are outside the app's context.
#[derive(Clone, Default, PartialEq)]
struct Wanted(Option<Signal<Notify>>);

fn notify() -> Notify {
    global::<Wanted>().with_untracked(|w| w.0.map(|n| n.get_untracked())).unwrap_or_default()
}

/// Tells the answers to what the person wrote, as they come.
pub fn follow_answers(live: &Live) {
    let (live, wrote) = (live.clone(), global::<Wrote>());
    let computer = live.computer.id();
    effect(move || {
        let answers: Vec<String> = live.view.with(|v| {
            wrote.with_untracked(|w| {
                v.terminals.iter().filter_map(|t| {
                    let address = t["address"].as_str()?;
                    has_answered(t, *w.asked.get(&id(&computer, address))?).then(|| address.to_owned())
                }).collect()
            })
        });
        for address in answers {
            // Out of sight or not, it is answered.
            let id = id(&computer, &address);
            wrote.update(|w| {
                w.asked.remove(&id);
                w.answered.insert(id, Instant::now());
            });
            untracked(|| if notify() != Notify::Off && !is_news(&live, &address) { show(&live, &address, "done") });
        }
    });
}

/// Whether the agent at `address` is stopped at an error.
fn at_error(live: &Live, address: &str) -> bool {
    live.view.with_untracked(|v| crate::agents::status_at(v, address)) == "error"
}

/// Whether what the agent at `address` says last, or that it stopped at an
/// error, is told as news: a bot's is ([`crate::matters`]).
fn is_news(live: &Live, address: &str) -> bool {
    crate::matters::tells_news(live) && live.view.with_untracked(|v| v.terminal(address).and_then(crate::bots::bot_of).is_some())
}

/// Tells the engine's `note` about an agent, if it is one to tell.
pub fn tell(live: &Live, note: &Note) {
    let (Some(address), Some(alert)) = (crate::notes::about(note), note.alert) else { return };
    let id = id(&live.computer.id(), &address);
    // An answer: [`follow_answers`] tells it.
    let answer = alert == "done" && global::<Wrote>().with_untracked(|w| w.asked.contains_key(&id) || w.answered.get(&id).is_some_and(|at| at.elapsed() < SAME));
    if !answer && notify().shows(note) && !((alert == "done" || at_error(live, &address)) && is_news(live, &address)) {
        show(live, &address, alert);
    }
}

/// Whether the person looks elsewhere: on a desktop, at another window too.
fn out_of_sight() -> bool {
    let now = lifecycle();
    now == Lifecycle::Background || crate::desk::on() && now != Lifecycle::Active
}

/// What the agent at `address` is called: a bot by its name, else
/// as its row says.
fn named(v: &herdc_engine::View, address: &str) -> Option<String> {
    let t = v.terminal(address);
    let bot = t.and_then(crate::bots::bot_of).map(str::to_owned);
    bot.or_else(|| t.map(|t| crate::talks::named(v, t)))
}

/// The phone's notification that the agent at `address` is `alert`, if the
/// app is out of sight: a bot by its name, and where it is.
fn show(live: &Live, address: &str, alert: &str) {
    if !out_of_sight() {
        return;
    }
    let name = live.view.with_untracked(|v| named(v, address)).unwrap_or_else(|| t!("An agent").to_owned());
    let place = live.computer.name.clone();
    let title = match alert {
        "blocked" if at_error(live, address) => t!("{} stopped at an error", name),
        "blocked" => t!("{} needs you", name),
        _ => t!("{} finished", name),
    };
    let shown = show_notification(Notification::new(id(&live.computer.id(), address), title, place));
    spawn(async move {
        if !shown.await {
            log::info!("a notification was not shown: not let, or not here");
        }
    });
}

/// What starts the rest of a [`matter`]'s notification id: no terminal's
/// address does.
const MATTER: &str = "matter:";

/// Tells something a bot has for the person (`which`: its own id), whether the
/// app is out of sight or, `alone` (the only news), in front.
pub fn matter(live: &Live, which: &str, title: String, body: String, alone: bool) {
    if notify() == Notify::Off {
        return;
    }
    if out_of_sight() {
        let shown = show_notification(Notification::new(id(&live.computer.id(), &format!("{MATTER}{which}")), title, body));
        spawn(async move {
            if !shown.await {
                log::info!("a notification was not shown: not let, or not here");
            }
        });
    } else if alone {
        // Pressed, it shows it ([`crate::matters::show`]).
        let action = Some(herdc_engine::Action { name: crate::matters::SHOW.into(), args: which.into() });
        live.say(Note { action, ..Note::info(title, body) });
    }
}

/// `which` was seen: its notification, if one shows, goes.
pub fn no_matter(live: &Live, which: &str) {
    close_notification(id(&live.computer.id(), &format!("{MATTER}{which}")));
}

/// Starts with the app: which news `prefs` wants, and the notifications
/// pressed, for as long as it runs: each opens its agent.
pub fn start(prefs: Prefs) {
    global::<Wanted>().set(Wanted(Some(prefs.notify)));
    spawn(async {
        loop {
            let pressed = next_notification_press().await.id;
            let Some((computer, address)) = of(&pressed) else { continue };
            // Its window may be closed, only out of sight.
            crate::desk::front();
            let since = Instant::now();
            // The press may have started the app: once it knows what runs.
            while since.elapsed() < REACHED {
                let live = crate::live::live().filter(|l| l.computer.id() == computer);
                if let (Some(live), Some(which)) = (&live, address.strip_prefix(MATTER)) {
                    crate::matters::show(live, which);
                    break;
                }
                if let Some(live) = live
                    && live.view.with_untracked(|v| known(v))
                {
                    if live.view.with_untracked(|v| crate::agents::runs(v, address)) {
                        crate::notes::show(&live, address);
                    } else {
                        live.say(Note::info(t!("It is gone"), t!("The agent this was about has stopped.")));
                    }
                    break;
                }
                crate::live::off(tokio::time::sleep(Duration::from_millis(200))).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{has_answered, id, named, of};
    use serde_json::json;

    #[test]
    fn a_notification_s_id_comes_back_whole_from_the_system() {
        let told = id("me@here:0", "matter:news-1:nova");
        assert!(!told.contains(char::is_control), "cut there by macOS");
        assert_eq!(of(&told), Some(("me@here:0", "matter:news-1:nova")));
    }

    #[test]
    fn an_agent_in_no_space_is_told_by_its_name() {
        let view = herdc_engine::View {
            terminals: vec![
                json!({ "address": "t1", "program": { "name": "Codex" }, "report": { "title": "Fix the build" } }),
                json!({ "address": "t2", "program": { "name": "Codex" }, "labels": { "yonder.bot": "nova" } }),
            ],
            ..Default::default()
        };
        assert_eq!(named(&view, "t1").as_deref(), Some("Fix the build"));
        assert_eq!(named(&view, "t2").as_deref(), Some("nova"));
        assert_eq!(named(&view, "t3"), None);
    }

    #[test]
    fn an_answer_is_a_later_turn_no_longer_worked_on() {
        assert!(has_answered(&json!({ "turn": 4, "status": "idle" }), 3), "never seen working");
        assert!(!has_answered(&json!({ "turn": 3, "status": "idle" }), 3), "not begun");
        assert!(!has_answered(&json!({ "turn": 4, "status": "working" }), 3));
        assert!(!has_answered(&json!({ "turn": 4, "status": "blocked" }), 3), "it asks: told as that");
        assert!(!has_answered(&json!({ "turn": 4, "status": "error" }), 3), "so is an error");
    }
}
