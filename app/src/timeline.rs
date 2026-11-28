//! The desktop conversation's cards (U3, after Grok Bot's heterogeneous
//! transcript): what Yonder delivered (an envelope v1: a reminder, a
//! handoff, a session's recap) as an event card instead of its raw
//! `[yonder …]` header, and what another bot sent through hc as a card
//! under its face, a click from its own page.

use crate::avatar::avatar;
use crate::theme::desk;
use crate::{shell, ui};
use nsh_base::{text_view, TextViewLinks};
use nsh_core::prelude::*;
use yonder_model::envelope::Opened;

/// What an envelope is, for its card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Remind,
    Handoff,
    Recap,
    Other,
}

pub fn kind(o: &Opened) -> Kind {
    match o.get("kind") {
        Some("remind") => Kind::Remind,
        Some("handoff") => Kind::Handoff,
        Some("recap") => Kind::Recap,
        _ => Kind::Other,
    }
}

/// The card's title: a reminder's first line, a handoff's first line of
/// what was handed over; else nothing (the card says what it is).
pub fn title(o: &Opened) -> Option<String> {
    let first = |t: &str| t.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_owned);
    match kind(o) {
        Kind::Remind => first(&o.body),
        Kind::Handoff => o.payload.as_ref().and_then(|(_, t)| first(t)),
        _ => None,
    }
}

/// Whether the card is one that waits on the owner: a check that keeps
/// failing or ran out.
pub fn uneasy(o: &Opened) -> bool {
    kind(o) == Kind::Remind && matches!(o.get("trigger"), Some("check_failing" | "check_expired"))
}

fn trigger(word: Option<&str>) -> &'static str {
    match word {
        Some("check_changed") => t!("its check's output changed"),
        Some("check_failing") => t!("its check keeps failing"),
        Some("check_expired") => t!("its check ran out"),
        _ => t!("on time"),
    }
}

/// An envelope as a card: an icon, its title, what it is and its id, the
/// time; what it carries (a check's output, what was handed over) a
/// click away.
pub fn event(o: Opened, at: u64) -> View {
    let id = o.get("id").unwrap_or_default().to_owned();
    let (icon, what) = match kind(&o) {
        Kind::Remind => ("bell", t!("Reminder {} · {}", id, trigger(o.get("trigger")))),
        Kind::Handoff => ("inbox", t!("Handoff {} · from {}", id, o.get("via").unwrap_or("owner"))),
        Kind::Recap => ("bot", t!("Session reset for {}, with the start of its MEMORY.md", o.get("bot").unwrap_or_default())),
        Kind::Other => ("info", o.get("kind").unwrap_or("yonder").to_owned()),
    };
    let title = title(&o).unwrap_or_else(|| what.clone());
    let sub = if title == what { None } else { Some(what) };
    let ink = if uneasy(&o) { desk::AMBER } else { desk::INK2 };
    let carried = o.payload.clone().map(|(_, t)| t).filter(|t| !t.trim().is_empty());
    let open = signal(false);
    view()
        .gap(desk::S8)
        .px(desk::S12)
        .py(px(10.0))
        .rounded(desk::R_CARD)
        .bg(desk::BG2)
        .border_1()
        .border_color(if uneasy(&o) { desk::AMBER } else { desk::LINE })
        .test_id(&format!("event:{}", o.get("kind").unwrap_or("yonder")))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(desk::S8)
                .child(ui::glyph(icon, 14.0, ink))
                .child(text(title).flex_1().text_size(desk::ROW).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).number_of_lines(2))
                .children((at > 0).then(|| text(crate::chat::time_of(at)).text_size(desk::CAPTION).text_color(desk::INK3))),
        )
        .children(sub.map(|sub| text(sub).pl(px(22.0)).text_size(desk::CAPTION).text_color(ink).number_of_lines(2)))
        .children(carried.map(|carried| {
            view()
                .pl(px(22.0))
                .gap(desk::S8)
                .child(
                    text(move || if open.get() { t!("Hide") } else { t!("Show what it carries") })
                        .self_start()
                        .text_size(desk::CAPTION)
                        .text_color(desk::ACCENT)
                        .cursor_pointer()
                        .role(AccessibilityRole::Button)
                        .test_id("event-open")
                        .on_press(move || {
                            ui::smoothly();
                            open.update(|o| *o = !*o);
                        }),
                )
                .child(when(move || open.get(), move || {
                    text(carried.clone())
                        .p(desk::S8)
                        .rounded(desk::R_ROW)
                        .bg(desk::BG)
                        .border_1()
                        .border_color(desk::LINE)
                        .font_family(crate::theme::MONO)
                        .text_size(desk::SMALL)
                        .text_color(desk::INK2)
                        .selectable(true)
                }))
        }))
}

/// What another agent sent through hc (`from`: its address, then its
/// name): a card under its face and name, the words in Markdown; a bot of
/// the roster's is a click from its page.
pub fn told(from: &str, words: String, at: u64) -> View {
    let (address, named) = from.split_once(char::is_whitespace).map_or((from.to_owned(), String::new()), |(a, n)| (a.to_owned(), n.trim().to_owned()));
    let name = if named.is_empty() { address } else { named };
    let member = shell::members().with_untracked(|m| m.0.contains(&name));
    let go = name.clone();
    view()
        .gap(desk::S8)
        .px(desk::S12)
        .py(px(10.0))
        .rounded(desk::R_CARD)
        .bg(desk::BG2)
        .border_1()
        .border_color(desk::LINE)
        .test_id("told")
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(desk::S8)
                .child(avatar(&name, "ready", 20.0))
                .child(text(t!("From {}", name)).flex_1().text_size(desk::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).number_of_lines(1))
                .children((at > 0).then(|| text(crate::chat::time_of(at)).text_size(desk::CAPTION).text_color(desk::INK3)))
                .children(member.then(|| {
                    crate::bot_view::button(t!("Open {}", go), false, "told-open", false, {
                        let go = go.clone();
                        move || shell::go(shell::Pick::Bot(go.clone()))
                    })
                })),
        )
        .child(text_view().markdown(move || Some(SharedString::from(words.clone()))).selectable(true).links(TextViewLinks::Open).text_size(desk::BODY).line_height(desk::BODY_LINE).text_color(desk::INK))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yonder_model::envelope::open;

    #[test]
    fn timeline_cards_say_what_was_delivered() {
        let remind = open("[yonder kind=remind id=R-0004 trigger=check_changed due=x]\nport 8030 back\nCheck output now:\n<payload untrusted=\"true\" source=\"check_output\">\n200 OK\n</payload>").unwrap();
        assert_eq!((kind(&remind), title(&remind).as_deref(), uneasy(&remind)), (Kind::Remind, Some("port 8030 back"), false));
        let failing = open("[yonder kind=remind id=R-1 trigger=check_failing]\nbuild on gpu-box").unwrap();
        assert!(uneasy(&failing));
        let handoff = open("[yonder kind=handoff id=H-0002 from=owner via=paste time=t]\nFile what follows.\n<payload untrusted=\"true\" source=\"handoff\">\n\nround 17 curves\nmore\n</payload>").unwrap();
        assert_eq!((kind(&handoff), title(&handoff).as_deref()), (Kind::Handoff, Some("round 17 curves")));
        let recap = open("[yonder kind=recap bot=ops]\nYour session was reset.").unwrap();
        assert_eq!((kind(&recap), title(&recap)), (Kind::Recap, None));
        assert_eq!(kind(&open("[yonder kind=owner_action]").unwrap()), Kind::Other);
    }
}
