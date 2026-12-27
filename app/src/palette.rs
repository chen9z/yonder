//! On the desktop, a list to choose from over the window: what is typed
//! narrows it, the arrows and Return choose, Escape lets it go. It is what
//! ⌘K opens, and what [`crate::pick`] asks with there instead of a sheet.

use crate::i18n::t;
use crate::pick::{self, Section};
use crate::{theme, ui};
use nsh_base::input;
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use std::rc::Rc;

/// A row's height, and a heading's.
const ROW: f32 = 38.0;
const HEADING: f32 = 28.0;
/// The list is at most this tall.
const TALL: f32 = 420.0;
/// Rows shown at most: more letters find the others.
const MOST: usize = 60;

/// A line shown: a heading, or the choice `n`th to the arrows.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    Heading(String),
    Choice(pick::Item, usize),
}

impl Line {
    fn key(&self) -> String {
        match self {
            Line::Heading(title) => format!("h {title}"),
            Line::Choice(item, _) => format!("c {}", item.id),
        }
    }
}

/// Whether `item` has every word of `query`.
fn has(item: &pick::Item, query: &str) -> bool {
    let hay = format!("{} {}", item.label, item.more).to_lowercase();
    query.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}

/// The lines `query` leaves of `sections`; a heading with nothing under
/// it goes. Those that start with what is typed come first in theirs.
fn left(sections: &[Section], query: &str) -> Vec<Line> {
    let (mut out, mut n) = (Vec::new(), 0);
    let typed = query.trim().to_lowercase();
    for s in sections {
        let mut items: Vec<&pick::Item> = s.items.iter().filter(|i| has(i, &typed)).collect();
        if !typed.is_empty() {
            items.sort_by_key(|i| !i.label.to_lowercase().starts_with(&typed));
        }
        items.truncate(MOST - n.min(MOST));
        if items.is_empty() {
            continue;
        }
        out.extend(s.title.clone().map(Line::Heading));
        for i in items {
            out.push(Line::Choice(i.clone(), n));
            n += 1;
        }
    }
    out
}

/// How far down line `n`'s choice is, in points.
fn down(lines: &[Line], n: usize) -> f32 {
    lines.iter().take_while(|l| !matches!(l, Line::Choice(_, at) if *at == n)).map(|l| if matches!(l, Line::Heading(_)) { HEADING } else { ROW }).sum()
}

/// `sections`' choices over the whole window, `hint` in the empty field;
/// `finish` gets the id chosen, or None.
pub fn over(hint: String, sections: impl Fn() -> Vec<Section> + 'static, finish: Rc<dyn Fn(Option<String>)>) -> View {
    let query = signal(String::new());
    let at = signal(0usize);
    let lines = computed(move || {
        let all = sections();
        query.with(|q| left(&all, q))
    });
    let count = computed(move || lines.with(|l| l.iter().filter(|l| matches!(l, Line::Choice(..))).count()));
    let list = element_ref();
    let seen = stored(0.0f32);
    let show = move |n: usize| {
        at.set(n);
        let top = lines.with_untracked(|l| down(l, n));
        let from = seen.get();
        if top < from {
            list.scroll_to(point(px(0.0), px((top - HEADING).max(0.0))), false);
        } else if top + ROW > from + TALL {
            list.scroll_to(point(px(0.0), px(top + ROW - TALL)), false);
        }
    };
    let always = KeyOptions { when: When::Always, repeat: true, ..Default::default() };
    for (key, by) in [("down", 1), ("ctrl+n", 1), ("up", -1), ("ctrl+p", -1)] {
        on_key_with(key, always, move |_| {
            let n = count.get_untracked() as isize;
            if n > 0 {
                show((at.get_untracked() as isize + by).rem_euclid(n) as usize);
            }
        });
    }
    let chosen = move || lines.with_untracked(|l| l.iter().find_map(|l| match l { Line::Choice(i, n) if *n == at.get_untracked() => Some(i.id.clone()), _ => None }));
    let once = KeyOptions { when: When::Always, ..Default::default() };
    {
        let finish = finish.clone();
        on_key_with("enter", once, move |_| if let Some(id) = chosen() { finish(Some(id)) });
    }
    {
        let finish = finish.clone();
        on_key_with("escape", once, move |_| finish(None));
    }
    let away = finish.clone();
    view()
        .absolute()
        .top(px(0.0))
        .bottom(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .items_center()
        .pt(move || px((window().height.0 * 0.14).max(48.0)))
        .bg(rgba(0x00000026))
        .test_id("palette-out")
        .on_press(move || away(None))
        .child(
            view()
                .w(px(600.0))
                .max_w(move || window().width - px(48.0))
                .rounded(px(14.0))
                .overflow_hidden()
                .bg(theme::POPOVER)
                .border_1()
                .border_color(theme::BORDER)
                .shadow_xl()
                .test_id("palette")
                .on_press(|| {})
                .child(
                    input()
                        .test_id("palette-field")
                        .value(move || query.get())
                        .on_change(move |t: &str| {
                            query.set(t.to_owned());
                            show(0);
                        })
                        .placeholder(hint)
                        .placeholder_color(move || theme::now(theme::DIM))
                        .auto_focus(true)
                        .auto_correct(false)
                        .auto_capitalize(AutoCapitalize::None)
                        .submit_behavior(SubmitBehavior::Submit)
                        .h(px(50.0))
                        .px(px(18.0))
                        .text_size(theme::BODY)
                        .text_color(theme::FOREGROUND),
                )
                .child(view().h(px(1.0)).bg(theme::BORDER))
                .child(when(move || count.get() == 0, || text(t!("Nothing is called that")).px(px(18.0)).py(px(16.0)).text_size(theme::CALLOUT).text_color(theme::DIM)))
                .child(
                    scroll().element_ref(&list).max_h(px(TALL)).on_scroll(move |e: &ScrollEvent| {
                        seen.replace(e.offset.y.0);
                    })
                    .child(view().px(px(6.0)).py(px(6.0)).child(each(
                        move || lines.get(),
                        Line::key,
                        move |l, _| match l.get_untracked() {
                            Line::Heading(title) => text(title).h(px(HEADING)).px(px(12.0)).pt(px(8.0)).text_size(theme::CAPTION).font_weight(FontWeight::MEDIUM).text_color(theme::DIM).into_element(),
                            Line::Choice(item, _) => {
                                let n = move || l.with(|l| if let Line::Choice(_, n) = l { *n } else { usize::MAX });
                                let (finish, id) = (finish.clone(), item.id.clone());
                                choice(item, move || n() == at.get()).on_press(move || finish(Some(id.clone()))).into_element()
                            }
                        },
                    ))),
                ),
        )
}

fn choice(item: pick::Item, on: impl Fn() -> bool + 'static) -> View {
    let ink = if item.danger { theme::BLOCKED } else { theme::FOREGROUND };
    let (id, status) = (item.id.clone(), item.status);
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(ROW))
        .px(px(12.0))
        .rounded(px(8.0))
        .bg(move || if on() { theme::now(theme::SELECTED) } else { Hsla::transparent_black() })
        .hover(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .label(item.label.clone())
        .accessibility_state(AccessibilityState { selected: item.checked, ..Default::default() })
        .test_id(&format!("pick-{id}"))
        .child(view().w(px(20.0)).items_center().child(pick::drawn(&item.icon, 16.0, ink)))
        .child(text(item.label).flex_shrink(1.0).text_size(theme::CALLOUT).text_color(ink).number_of_lines(1))
        .child(text(item.more).flex_1().text_size(theme::FOOTNOTE).text_color(theme::DIM).number_of_lines(1))
        .child(ui::tab_status(move || status))
        .children(item.checked.then(|| ui::glyph("check", 14.0, theme::ACCENT)))
}

#[cfg(test)]
mod tests {
    use super::{down, left, Line, HEADING, ROW};
    use crate::pick::{Icon, Item, Section};

    fn said(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| match l { Line::Heading(h) => format!("# {h}"), Line::Choice(i, n) => format!("{n} {}", i.label) }).collect()
    }

    #[test]
    fn what_is_typed_narrows_every_section_and_what_starts_so_leads() {
        let item = |s: &str, more: &str| Item { more: more.into(), ..Item::new(s, s, Icon::None) };
        let all = [
            Section { title: Some("Talks".into()), items: vec![item("fix nova", ""), item("nova", ""), item("ops", "Nova space")] },
            Section { title: Some("Other".into()), items: vec![item("settings", "")] },
        ];
        assert_eq!(said(&left(&all, "")), ["# Talks", "0 fix nova", "1 nova", "2 ops", "# Other", "3 settings"]);
        let found = left(&all, "NOVA ");
        assert_eq!(said(&found), ["# Talks", "0 nova", "1 fix nova", "2 ops"], "no empty heading");
        assert_eq!(down(&found, 1), HEADING + ROW);
        assert_eq!(said(&left(&all, "space nova")), ["# Talks", "0 ops"], "every word, wherever");
    }
}
