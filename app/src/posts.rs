//! What Yonder typed in to an agent (`herdc_transcript::post`), shown as
//! a card, not as the person's words: what it is and its title; all of it
//! a tap away (ADR 0068).

use crate::i18n::t;
use crate::{chat, theme, ui};
use herdc_engine::tools::transcript::post::{posts, Post, What};
use herdc_engine::Note;
use nsh_base::{text_view, TextViewLinkPressEvent};
use nsh_core::prelude::*;

fn label(what: What) -> &'static str {
    match what {
        What::Typed => "",
        What::Message | What::Command => t!("From WeChat"),
        What::Reminder => t!("Scheduled"),
        What::Found => t!("Scheduled, what was found"),
        What::NotDone => t!("Scheduled, not done"),
        What::Came => t!("It has come"),
        What::NotCome => t!("It has not come"),
        What::Unclear => t!("Can't tell if it has come"),
        What::Answer => t!("Your answer"),
        What::PutAway => t!("Put away, no answer"),
        What::Given => t!("A job for it"),
        What::Back => t!("Sent back"),
        What::Failed => t!("Check failed"),
        What::Parts => t!("All its parts are done"),
        What::Stopped => t!("Asked to hand it in"),
        What::Added => t!("You added"),
        What::Dropped => t!("Called off"),
        What::Told => t!("From another part"),
        What::HandedIn => t!("Handed in, to look at"),
        What::Trouble => t!("To see how it goes"),
        What::Other => "Yonder",
    }
}

fn glyph(what: What) -> &'static str {
    match what {
        What::Reminder | What::Found | What::NotDone => "bell",
        What::Came | What::NotCome | What::Unclear => "clock",
        What::Answer | What::PutAway | What::Added | What::Told => "message-square-text",
        _ => "layers",
    }
}

/// Whether something is wrong with it.
fn wrong(what: What) -> bool {
    matches!(what, What::NotDone | What::NotCome | What::Unclear | What::Back | What::Failed | What::Stopped | What::Trouble)
}

/// What the last of `text`'s says, for a list: the person's words, or
/// what Yonder's is; whether they are the person's.
pub fn last(text: &str) -> (bool, String) {
    match posts(text).pop() {
        None => (true, String::new()),
        Some(p) if p.what.own() => (true, p.body),
        Some(p) => (false, [label(p.what), if p.title.is_empty() { &p.said } else { &p.title }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")),
    }
}

/// `text` as what is in it, if any of it came through Yonder; `at`, when
/// it was said.
pub fn shown(text: &str, at: u64, link: &crate::files::Press) -> Option<View> {
    let all = posts(text);
    if all.iter().all(|p| p.what == What::Typed) {
        return None;
    }
    Some(view().gap(px(10.0)).children(all.into_iter().map(|p| if p.what.own() { own(p, at).into_element() } else { card(p, at, link.clone()).into_element() })))
}

fn copied(words: &str) {
    ui::felt(ui::Felt::Held);
    drop(set_clipboard_text(words.to_owned()));
    if let Some(live) = crate::live::live() {
        live.say(Note::info(t!("Copied"), t!("The message is on the clipboard.")));
    }
}

/// The person's own, said elsewhere: their bubble, where from over it.
fn own(p: Post, at: u64) -> View {
    let (words, held) = (p.body.clone(), p.body);
    let from = [label(p.what).to_owned(), p.at.or((at > 0).then_some(at)).map(chat::time_of).unwrap_or_default()];
    let from = from.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    view()
        .items_end()
        .pl(px(48.0))
        .gap(px(4.0))
        .child(when(move || p.what != What::Typed, move || text(from.clone()).pr(px(6.0)).text_size(theme::CAPTION).text_color(theme::DIM)))
        .child(chat::bubble(move || words.clone(), || 0).active(|s| s.opacity(0.8)).on_long_press(move || copied(&held)))
}

fn card(p: Post, at: u64, link: crate::files::Press) -> View {
    let open = signal(false);
    let scale = use_context::<crate::prefs::Prefs>().expect("prefs").text;
    let (what, name) = (p.what, label(p.what));
    let ink = if wrong(what) { theme::WORKING } else { theme::MUTED };
    let at = p.at.or((at > 0).then_some(at)).map(chat::time_of).unwrap_or_default();
    let (title, said, body, held) = (p.title.clone(), p.said, p.body.clone(), p.body);
    view()
        .rounded(theme::CARD_RADIUS)
        .bg(theme::POPOVER)
        .border_1()
        .border_color(theme::BORDER)
        .overflow_hidden()
        .test_id("post")
        .child(
            view()
                .px(px(14.0))
                .py(px(11.0))
                .gap(px(5.0))
                .active(|s| s.bg(theme::HOVER))
                .role(AccessibilityRole::Button)
                .label([name, &p.title].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(": "))
                .accessibility_state(move || AccessibilityState { expanded: Some(open.get()), ..Default::default() })
                .on_press(move || {
                    ui::smoothly();
                    open.update(|o| *o = !*o);
                })
                .on_long_press(move || copied(&held))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(ui::glyph(glyph(what), 13.0, ink))
                        .child(text(name).flex_1().text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(ink).number_of_lines(1))
                        .child(text(at).text_size(theme::CAPTION).text_color(theme::DIM))
                        .child(ui::chevron(move || open.get(), 13.0)),
                )
                .children((!title.is_empty()).then(|| text(title).text_size(crate::zoom::of(theme::ROW, scale)).line_height(crate::zoom::of(px(21.0), scale)).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).number_of_lines(2)))
                .children((!said.is_empty()).then(|| text(said).text_size(crate::zoom::of(theme::CALLOUT, scale)).line_height(crate::zoom::of(px(20.0), scale)).text_color(theme::MUTED).number_of_lines(3))),
        )
        .child(when(move || open.get(), move || {
            let (doc, link) = (crate::pieces::parsed(&body).0, link.clone());
            view().border_t(px(1.0)).border_color(theme::BORDER).px(px(14.0)).py(px(12.0)).test_id("post-body").child(
                text_view()
                    .document(move || Some(doc.clone()))
                    .on_link_press(move |e: &TextViewLinkPressEvent| link(e))
                    .text_size(crate::zoom::of(theme::CALLOUT, scale))
                    .line_height(crate::zoom::of(px(21.0), scale))
                    .text_color(theme::MUTED),
            )
        }))
}
