//! Under a turn done: what came of it, and the presses on its reply.

use crate::chat::time_of;
use crate::i18n::t;
use crate::quote::{self, Picked};
use crate::{edited as changed, theme, ui};
use herdc_engine::tools::transcript::edits;
use herdc_engine::Note;
use nsh_core::prelude::*;

/// Under a turn done: what it changed in files, and once for all of it
/// the presses that copy its last words and quote them (what is selected
/// in one of its `replies`, instead), and when.
///
/// On the desktop its presses show by the pointer on the turn, as the
/// newest's do always: under each of many replies they are only noise.
pub fn foot(files: &[edits::Edit], calls: Vec<String>, said: Option<(u64, String)>, replies: Vec<String>) -> View {
    let pointed = use_context::<Pointed>().expect("a conversation");
    let whose = replies.clone();
    let shows = computed(move || !crate::desk::on() || [pointed.at.get(), pointed.last.get()].into_iter().flatten().any(|r| whose.contains(&r)));
    let mine = replies.last().cloned();
    let picked = use_context::<Picked>().expect("a conversation");
    let changed = (!files.is_empty()).then(|| changed::button(files, calls));
    let when = said.as_ref().map(|s| s.0).filter(|at| *at > 0).map(|at| text(time_of(at)).text_size(theme::CAPTION).text_color(theme::DIM));
    let presses = said.map(|(at, words)| {
        let (quoted_words, replies) = (words.clone(), replies.clone());
        view()
            .flex_row()
            .items_center()
            .gap(px(if crate::desk::on() { 4.0 } else { 12.0 }))
            .child(under_reply(t!("Copy the reply"), "copy-reply", "copy", move || {
                drop(set_clipboard_text(words.clone()));
                if let Some(live) = crate::live::live() {
                    live.say(Note::info(t!("Copied"), t!("The reply is on the clipboard.")));
                }
            }))
            .child(under_reply(t!("Quote the reply"), "quote-reply", "text-quote", move || {
                if replies.iter().any(|r| picked.in_row(r)) {
                    picked.quote();
                } else {
                    quote::reply(&quoted_words, at);
                }
            }))
    });
    view().flex_row().items_center().gap(px(12.0)).mt(px(-6.0)).child(view().flex_1().flex_row().children(changed))
        .children(presses.map(|p| p.opacity(move || if shows.get() { 1.0_f32 } else { 0.0 }).transition_opacity().duration(ui::QUICK)))
        .children(when)
        .map(|v| pointed.on(v, mine))
}

/// The reply the pointer is on, and the newest.
#[derive(Clone, Copy)]
pub struct Pointed {
    pub at: Signal<Option<String>>,
    pub last: Memo<Option<String>>,
}

impl Pointed {
    /// `v` is of reply `row`.
    pub fn on(self, v: View, row: Option<String>) -> View {
        let Some(row) = row.filter(|_| crate::desk::on()) else { return v };
        let left = row.clone();
        v.on_mouse_enter(move |_: &MouseEvent| self.at.set(Some(row.clone()))).on_mouse_leave(move |_: &MouseEvent| {
            if self.at.with_untracked(|a| a.as_ref() == Some(&left)) {
                self.at.set(None);
            }
        })
    }
}

/// A small press under a reply.
fn under_reply(label: &str, id: &str, glyph: &str, act: impl Fn() + 'static) -> View {
    view()
        .w(px(28.0))
        .h(px(28.0))
        .hit_slop(ui::reach(28.0))
        .rounded(px(14.0))
        .items_center()
        .justify_center()
        .map(ui::lit)
        .role(AccessibilityRole::Button)
        .label(label.to_owned())
        .tooltip(ui::tip(label.to_owned(), ""))
        .test_id(id)
        .on_press(act)
        .child(ui::glyph(glyph, 14.0, if crate::desk::on() { theme::DIM } else { theme::MUTED }))
}
