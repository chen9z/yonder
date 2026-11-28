//! A bot in the desktop window's middle (U2), after Grok Bot and Mingle:
//! the conversation first (its session read as a conversation, else its
//! terminal with a field to write to it); a bot not running, starting or
//! paused says so with its face and the one thing to do; its details and
//! buttons behind the header's Settings tab. And the computer's three
//! levels for whoever is picked: the header's terminal button lit while it
//! works (status), its live terminal pinned on the right (preview), the
//! terminal over the whole middle until given back (takeover).

use crate::avatar::avatar;
use crate::live::Live;
use crate::theme::desk;
use crate::{bots, ui};
use nsh_core::prelude::*;
use yonder_model::bots::BotRow;

/// What a bot's conversation tab shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Main {
    /// Its terminal runs: read as a conversation (`readable`), else shown.
    /// `session`: the one its ledger says it runs.
    Talk { address: String, readable: bool, session: Option<String> },
    Starting,
    /// The owner's choice: neutral, with Resume.
    Paused,
    /// Not running; `why` it failed, when it did.
    Asleep { why: Option<String> },
    /// yonder says it runs, the core has no such terminal.
    Lost,
    /// Its definition is wrong (the details say how).
    Invalid,
}

/// What `row` shows, its terminal running (`alive`) or not, and the agent
/// the core sees there (`agent`, to know whether it reads as a
/// conversation).
pub fn main_of(row: &BotRow, alive: bool, readable: bool) -> Main {
    if !row.valid {
        return Main::Invalid;
    }
    match row.state.as_str() {
        "paused" => Main::Paused,
        "starting" => Main::Starting,
        "ready" => match (&row.address, alive) {
            (Some(address), true) => Main::Talk { address: address.clone(), readable, session: row.session.clone() },
            _ => Main::Lost,
        },
        "failed" => Main::Asleep { why: Some(row.reason.clone().unwrap_or_default()).filter(|w| !w.is_empty()) },
        _ => Main::Asleep { why: None },
    }
}

/// The header's two tabs for a bot (Mingle's Activity / Settings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Talk,
    Settings,
}

pub fn tab() -> Signal<Tab> {
    global::<Tab>()
}

/// How much of the picked one's computer shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    /// Only the header's button (lit while it works).
    #[default]
    Off,
    /// Its terminal pinned on the right, beside the conversation.
    Preview,
    /// Its terminal over the middle, until given back.
    Takeover,
}

pub fn level() -> Signal<Level> {
    global::<Level>()
}

/// The preview's width, and the window's narrowest with room for it
/// beside the roster and a conversation.
pub const SIDE: f32 = 460.0;
pub const ROOM: f32 = 1100.0;

/// Where the terminal goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Nowhere,
    Side,
    Full,
}

/// Whether the terminal goes beside what the middle shows: only beside a
/// conversation (a terminal shown already is not shown twice), and only
/// with room for both.
fn beside(width: f32, talks: bool) -> bool {
    talks && width >= ROOM
}

/// Where `level`'s terminal goes in a window `width` wide, the middle a
/// conversation (`talks`) or not: a preview without room for it takes the
/// middle.
pub fn shown(level: Level, width: f32, talks: bool) -> Shown {
    match level {
        Level::Off => Shown::Nowhere,
        Level::Preview if beside(width, talks) => Shown::Side,
        Level::Preview | Level::Takeover => Shown::Full,
    }
}

/// What the header's terminal button does from `now`: shows it (beside
/// the conversation where there is room, else over the middle), or puts
/// it away.
pub fn toggled(now: Level, width: f32, talks: bool) -> Level {
    match now {
        Level::Off if beside(width, talks) => Level::Preview,
        Level::Off => Level::Takeover,
        _ => Level::Off,
    }
}

/// A button of the desktop's: 32 pt, the accent's when `primary`.
pub fn button(words: String, primary: bool, id: &str, held: bool, press: impl Fn() + 'static) -> View {
    view()
        .flex_row()
        .flex_shrink(0.0)
        .items_center()
        .justify_center()
        .h(px(32.0))
        .px(px(14.0))
        .rounded(desk::R_ROW)
        .bg(if primary { desk::ACCENT_SOLID } else { desk::BG })
        .border_1()
        .border_color(if primary { desk::ACCENT_SOLID } else { desk::LINE2 })
        .opacity(if held { 0.55 } else { 1.0 })
        .hover(|s| s.opacity(0.85))
        .cursor_pointer()
        .window_drag(false)
        .role(AccessibilityRole::Button)
        .label(words.clone())
        .disabled(held)
        .test_id(id)
        .on_press(move || {
            if !held {
                press();
            }
        })
        .child(text(words).text_size(desk::CALLOUT).font_weight(FontWeight::MEDIUM).text_color(if primary { desk::ON_ACCENT } else { desk::INK }).number_of_lines(1))
}

/// Bot `name`'s conversation tab, as `main` says.
pub fn talk(live: Live, name: String, main: Main) -> View {
    let (doing, failed) = untracked(|| bots::acting(&name));
    let act = |verb: &'static str| {
        let (live, name) = (live.clone(), name.clone());
        move || bots::act(&live, verb, &name)
    };
    let held = doing.is_some();
    match main {
        Main::Talk { address, readable: true, session } => view().flex_1().child(crate::chat::chat(live, address, name, session)),
        Main::Talk { address, readable: false, .. } => view().flex_1().child(crate::terminal::talk(live.engine.clone(), address, name)),
        Main::Starting => empty(&name, "starting", t!("{} is starting", name), t!("Waiting until it is ready (90 s at most).").into(), None, failed),
        Main::Paused => view()
            .flex_1()
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(desk::S12)
                    .mx(desk::S24)
                    .mt(desk::S16)
                    .p(desk::S12)
                    .rounded(desk::R_CARD)
                    .bg(desk::BG2)
                    .border_1()
                    .border_color(desk::LINE)
                    .test_id("bot-paused")
                    .child(ui::glyph("pause", 16.0, desk::INK2))
                    .child(
                        view()
                            .flex_1()
                            .gap(px(2.0))
                            .child(text(t!("{} is paused", name)).text_size(desk::ROW).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).number_of_lines(1))
                            .child(text(t!("Its session is kept on its computer; resumed, it carries on.")).text_size(desk::CAPTION).text_color(desk::INK2).number_of_lines(2)),
                    )
                    .child(button(if held { t!("Resuming…").into() } else { t!("Resume").into() }, true, "bot-resume-main", held, act("resume"))),
            )
            .child(empty(&name, "paused", String::new(), String::new(), None, failed)),
        Main::Asleep { why } => {
            let start = button(if held { t!("Starting…").into() } else { t!("Start {}", name) }, true, "bot-start-main", held, act("start"));
            let callout = why.map(|why| {
                view()
                    .flex_row()
                    .gap(desk::S8)
                    .p(desk::S12)
                    .rounded(desk::R_CARD)
                    .bg(desk::AMBER_TINT)
                    .border_1()
                    .border_color(desk::AMBER)
                    .max_w(px(420.0))
                    .test_id("bot-failed")
                    .child(text("!").text_size(desk::CALLOUT).font_weight(FontWeight::BOLD).text_color(desk::AMBER))
                    .child(text(t!("It didn't come up last time: {}", why)).flex_shrink(1.0).text_size(desk::CALLOUT).text_color(desk::AMBER).number_of_lines(3))
            });
            let look = if callout.is_some() { "failed" } else { "stopped" };
            empty_under(callout, &name, look, t!("{} isn't running", name), t!("Its last session is kept; started, it carries on.").into(), Some(start), failed)
        }
        Main::Lost => {
            let settings = button(t!("Open its settings").into(), false, "bot-lost-settings", false, || tab().set(Tab::Settings));
            empty(&name, "unknown", t!("Can't see {}'s terminal", name), t!("yonder says it runs, but this computer's core has no such terminal. Its settings say more.").into(), Some(settings), failed)
        }
        Main::Invalid => {
            let settings = button(t!("Open its settings").into(), false, "bot-invalid-settings", false, || tab().set(Tab::Settings));
            empty(&name, "failed", t!("{}'s definition has errors", name), t!("Fix it on the computer (yonder bot check). Its settings say what is wrong.").into(), Some(settings), failed)
        }
    }
}

/// A bot with nothing to read: its face 56 pt, a title, a line, the one
/// thing to do; what yonder said when that last failed.
fn empty(name: &str, look: &str, title: String, said: String, action: Option<View>, failed: Option<String>) -> View {
    empty_under(None, name, look, title, said, action, failed)
}

/// [`empty`], with `above` its face (why it failed).
fn empty_under(above: Option<View>, name: &str, look: &str, title: String, said: String, action: Option<View>, failed: Option<String>) -> View {
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .px(desk::S32)
        .gap(desk::S12)
        .test_id("bot-empty")
        .children(above.map(|a| view().pb(desk::S12).child(a)))
        .child(avatar(name, look, 56.0))
        .children((!title.is_empty()).then(|| text(title).text_size(desk::TITLE).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).text_center().number_of_lines(2)))
        .children((!said.is_empty()).then(|| text(said).max_w(px(420.0)).text_size(desk::CALLOUT).line_height(px(19.0)).text_color(desk::INK2).text_center()))
        .children(action.map(|a| view().pt(desk::S4).child(a)))
        .children(failed.map(|line| text(line).max_w(px(420.0)).text_size(desk::CAPTION).text_color(desk::RED).text_center().number_of_lines(3).test_id("bot-error")))
}

/// The terminal pinned on the right: its name and address, Take over and
/// close, then the terminal live.
pub fn side(live: Live, address: String) -> View {
    view()
        .w(px(SIDE))
        .h_full()
        .bg(desk::WING)
        .border_l_1()
        .border_color(desk::LINE)
        .test_id("terminal-preview")
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(desk::S8)
                .h(px(40.0))
                .px(desk::S12)
                .border_b_1()
                .border_color(desk::LINE)
                .child(text(t!("Terminal")).text_size(desk::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK))
                .child(text(address.clone()).flex_1().text_size(desk::SMALL).text_color(desk::INK3).number_of_lines(1))
                .child(button(t!("Take over").into(), false, "terminal-take-over", false, || level().set(Level::Takeover)))
                .child(
                    view()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(desk::R_ROW)
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(desk::BG3))
                        .cursor_pointer()
                        .role(AccessibilityRole::Button)
                        .label(t!("Close"))
                        .test_id("terminal-close")
                        .on_press(|| level().set(Level::Off))
                        .child(ui::glyph("x", 14.0, desk::INK2)),
                ),
        )
        .child(view().flex_1().child(crate::terminal::terminal(live.engine.clone(), address, crate::terminal::Swipes::Nothing)))
}

/// The terminal over the middle: an amber bar saying whose it is and that
/// the keys go to it, with Give back; then the terminal.
pub fn takeover(live: Live, name: String, address: String) -> View {
    view()
        .flex_1()
        .test_id("terminal-takeover")
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(desk::S12)
                .h(px(44.0))
                .px(desk::S16)
                .bg(desk::AMBER_TINT)
                .border_b_1()
                .border_color(desk::AMBER)
                .child(text(t!("You have {}'s terminal: what you type goes to it.", name)).flex_1().text_size(desk::CALLOUT).font_weight(FontWeight::MEDIUM).text_color(desk::AMBER).number_of_lines(1))
                .child(button(t!("Give it back").into(), true, "terminal-give-back", false, || level().set(Level::Off))),
        )
        .child(view().flex_1().child(crate::terminal::terminal(live.engine.clone(), address, crate::terminal::Swipes::Nothing)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bot(state: &str, address: Option<&str>) -> BotRow {
        BotRow { name: "ops".into(), valid: true, state: state.into(), address: address.map(String::from), ..BotRow::default() }
    }

    #[test]
    fn a_bot_shows_its_conversation_only_while_its_terminal_runs() {
        let talk = Main::Talk { address: "t7".into(), readable: false, session: None };
        assert_eq!(main_of(&bot("ready", Some("t7")), true, false), talk);
        assert_eq!(main_of(&bot("ready", Some("t7")), true, true), Main::Talk { address: "t7".into(), readable: true, session: None });
        assert_eq!(main_of(&bot("ready", Some("t7")), false, false), Main::Lost);
        assert_eq!(main_of(&bot("ready", None), true, false), Main::Lost);
        assert_eq!(main_of(&bot("starting", Some("t7")), true, false), Main::Starting);
        assert_eq!(main_of(&bot("paused", None), false, false), Main::Paused);
        for off in ["stopped", "gone", "unknown"] {
            assert_eq!(main_of(&bot(off, None), false, false), Main::Asleep { why: None }, "{off}");
        }
        let failed = BotRow { reason: Some("Hooks need review".into()), ..bot("failed", None) };
        assert_eq!(main_of(&failed, false, false), Main::Asleep { why: Some("Hooks need review".into()) });
        assert_eq!(main_of(&bot("failed", None), false, false), Main::Asleep { why: None });
        assert_eq!(main_of(&BotRow { valid: false, ..bot("ready", Some("t7")) }, true, false), Main::Invalid);
    }

    #[test]
    fn narrow_window_takes_the_terminal_over_the_middle_not_beside_it() {
        assert_eq!(shown(Level::Off, 1440.0, true), Shown::Nowhere);
        assert_eq!(shown(Level::Preview, 1440.0, true), Shown::Side);
        assert_eq!(shown(Level::Preview, 1100.0, true), Shown::Side);
        assert_eq!(shown(Level::Preview, 1099.0, true), Shown::Full);
        assert_eq!(shown(Level::Takeover, 1440.0, true), Shown::Full);
        // The header's button: beside where it fits, else taken over; put away.
        assert_eq!(toggled(Level::Off, 1240.0, true), Level::Preview);
        assert_eq!(toggled(Level::Off, 900.0, true), Level::Takeover);
        assert_eq!(toggled(Level::Preview, 1240.0, true), Level::Off);
        assert_eq!(toggled(Level::Takeover, 1240.0, true), Level::Off);
    }

    #[test]
    fn a_terminal_shown_already_is_taken_over_not_previewed_twice() {
        assert_eq!(toggled(Level::Off, 1440.0, false), Level::Takeover);
        assert_eq!(shown(Level::Preview, 1440.0, false), Shown::Full);
    }
}
