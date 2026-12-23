//! The key bar's keys: which, in what order (Settings, Key bar). The
//! terminal shows them as chosen, between Enter and Hide keyboard.

use crate::i18n::t;
use crate::prefs::Prefs;
use crate::{theme, ui};
use herdc_term::keys::Key;
use nsh_base::input;
use nsh_core::prelude::*;

/// What a key of the bar does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    Key(Key),
    /// Holds Ctrl or Alt for the next key.
    Ctrl,
    Alt,
    /// Types what it shows.
    Text,
    Paste,
}

/// Every key the bar can have: its id (as kept), what it shows, what it
/// does. The first [`AT_FIRST`] are on it until chosen otherwise; a phone
/// shows six or seven without a scroll: the arrows are among them.
pub const KEYS: &[(&str, &str, Does)] = &[
    ("esc", "Esc", Does::Key(Key::Escape)),
    ("left", "←", Does::Key(Key::Left)),
    ("down", "↓", Does::Key(Key::Down)),
    ("up", "↑", Does::Key(Key::Up)),
    ("right", "→", Does::Key(Key::Right)),
    ("tab", "Tab", Does::Key(Key::Tab)),
    ("ctrl", "Ctrl", Does::Ctrl),
    ("alt", "Alt", Does::Alt),
    ("paste", "Paste", Does::Paste),
    ("|", "|", Does::Text),
    ("~", "~", Does::Text),
    ("/", "/", Does::Text),
    ("-", "-", Does::Text),
    ("home", "Home", Does::Key(Key::Home)),
    ("end", "End", Does::Key(Key::End)),
    ("pgup", "PgUp", Does::Key(Key::PageUp)),
    ("pgdn", "PgDn", Does::Key(Key::PageDown)),
    ("\\", "\\", Does::Text),
    ("`", "`", Does::Text),
    (":", ":", Does::Text),
    (";", ";", Does::Text),
    ("_", "_", Does::Text),
    ("$", "$", Does::Text),
    ("*", "*", Does::Text),
    ("&", "&", Does::Text),
    ("'", "'", Does::Text),
    ("\"", "\"", Does::Text),
    ("<", "<", Does::Text),
    (">", ">", Does::Text),
    ("[", "[", Does::Text),
    ("]", "]", Does::Text),
    ("{", "{", Does::Text),
    ("}", "}", Does::Text),
    ("del", "Del", Does::Key(Key::Delete)),
    ("ins", "Ins", Does::Key(Key::Insert)),
    ("f1", "F1", Does::Key(Key::F(1))),
    ("f2", "F2", Does::Key(Key::F(2))),
    ("f3", "F3", Does::Key(Key::F(3))),
    ("f4", "F4", Does::Key(Key::F(4))),
    ("f5", "F5", Does::Key(Key::F(5))),
    ("f6", "F6", Does::Key(Key::F(6))),
    ("f7", "F7", Does::Key(Key::F(7))),
    ("f8", "F8", Does::Key(Key::F(8))),
    ("f9", "F9", Does::Key(Key::F(9))),
    ("f10", "F10", Does::Key(Key::F(10))),
    ("f11", "F11", Does::Key(Key::F(11))),
    ("f12", "F12", Does::Key(Key::F(12))),
];

pub const AT_FIRST: usize = 17;

/// The bar as it is at first.
pub fn at_first() -> Vec<String> {
    KEYS[..AT_FIRST].iter().map(|(id, ..)| (*id).to_owned()).collect()
}

/// The bar at first up to build 152, the arrows out of sight.
const BEFORE: [&str; AT_FIRST] = ["esc", "tab", "ctrl", "alt", "paste", "left", "down", "up", "right", "|", "~", "/", "-", "home", "end", "pgup", "pgdn"];

/// The bar as `kept`: one never changed is as it is at first now.
pub fn kept(kept: Vec<String>) -> Vec<String> {
    if kept == BEFORE { at_first() } else { kept }
}

/// What key `id` shows and does.
pub fn find(id: &str) -> Option<(&'static str, Does)> {
    KEYS.iter().find(|(k, ..)| *k == id).map(|(_, shows, does)| (*shows, *does))
}

/// A key of the person's own: the words it types, a line's end after
/// them for Enter (`say:/compact\n`).
pub fn said(id: &str) -> Option<&str> {
    id.strip_prefix("say:")
}

/// What key `id` shows: one of [`KEYS`], or the words of one's own (↵
/// after them when it presses Enter too).
pub fn face(id: &str) -> Option<String> {
    match said(id) {
        Some(words) => Some(match words.strip_suffix('\n') {
            Some(words) => format!("{words} ↵"),
            None => words.to_owned(),
        }),
        None => find(id).map(|(shows, _)| shows.to_owned()),
    }
}

/// The words of a key that shows them, and whether Enter follows (a ↵
/// drawn after them).
pub fn words(shows: &str) -> (&str, bool) {
    match shows.strip_suffix(" ↵") {
        Some(words) => (words, true),
        None => (shows, false),
    }
}

/// What a reader says for a key that shows a sign (and the list calls it).
pub fn spoken(shows: &str) -> String {
    if let (words, true) = words(shows) {
        return t!("{}, then Enter", words);
    }
    let said = match shows {
        "↵" => t!("Enter"),
        "←" => t!("Left"),
        "↓" => t!("Down"),
        "↑" => t!("Up"),
        "→" => t!("Right"),
        "|" => t!("Pipe"),
        "~" => t!("Tilde"),
        "/" => t!("Slash"),
        "-" => t!("Dash"),
        "Paste" => t!("Paste"),
        "⌄" => t!("Hide keyboard"),
        "✎" => t!("Write a message"),
        _ => shows,
    };
    said.to_owned()
}

/// Settings, Key bar: whether it shows, the keys on it, to move or take
/// off, and the others to put on.
pub fn keybar_page() -> nsh_core::element::NavPage {
    let prefs = use_context::<Prefs>().expect("prefs");
    let keys = prefs.keys;
    let others = computed(move || keys.with(|on| KEYS.iter().map(|(id, ..)| *id).filter(|id| !on.iter().any(|k| k == id)).collect::<Vec<_>>()));
    ui::page(t!("Key bar")).child(
        // With the keyboard up (one's own key typed), + adds at the first tap.
        scroll().flex_1().bg(theme::CANVAS).keyboard_taps(KeyboardTaps::Handled).child(
            view()
                .pb(move || ui::bottom_inset() + px(24.0))
                // Off at first on a desktop: its keyboard has these keys.
                .child(ui::card(vec![ui::row(|| t!("Show the key bar").into(), String::new).child(ui::toggle(prefs.bar, t!("Show the key bar")))]).mt(px(12.0)))
                .child(ui::heading(|| t!("ON THE BAR").into()))
                .child(each(move || keys.get(), |id| id.clone(), move |id, _| on_bar(keys, id)))
                .child(ui::heading(|| t!("MORE KEYS").into()))
                .child(
                    view().flex_row().flex_wrap().px(px(12.0)).gap(px(6.0)).child(each(
                        move || others.get(),
                        |id| *id,
                        move |id, _| {
                            let id = id.get_untracked();
                            let shows = find(id).map_or(id, |(shows, _)| shows);
                            view()
                                .min_w(px(48.0))
                                .h(px(40.0))
                                .px(px(10.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(theme::BORDER)
                                .items_center()
                                .justify_center()
                                .active(|s| s.bg(theme::HOVER))
                                .role(AccessibilityRole::Button)
                                .label(t!("Add {}", spoken(shows)))
                                .on_press(move || keys.update(|k| k.push(id.to_owned())))
                                .child(text(shows).font_family(theme::MONO).text_size(theme::CALLOUT).text_color(theme::FOREGROUND))
                        },
                    )),
                )
                .child(ui::heading(|| t!("YOUR OWN").into()))
                .child(own_key(keys))
                .child(ui::action_row(t!("As at first"), ui::Act::Do, move || keys.set(at_first())).mt(px(12.0))),
        ),
    )
}

/// A key of one's own to put on the bar: words it types (`/compact`, `y`,
/// `git status`), Enter after them unless said otherwise.
fn own_key(keys: Signal<Vec<String>>) -> View {
    let (words, enter) = (signal(String::new()), signal(true));
    let add = move || {
        let typed = words.get_untracked();
        if typed.trim().is_empty() {
            return;
        }
        let id = format!("say:{typed}{}", if enter.get_untracked() { "\n" } else { "" });
        keys.update(|k| {
            if !k.contains(&id) {
                k.push(id);
            }
        });
        words.set(String::new());
    };
    let none = move || words.with(|w| w.trim().is_empty());
    view()
        .px(px(12.0))
        .gap(px(4.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    input()
                        .test_id("own-key")
                        .flex_1()
                        .value(move || words.get())
                        .on_change(move |t: &str| words.set(t.to_owned()))
                        .on_submit(move |_: &str| add())
                        .placeholder(t!("Words it types, like /compact"))
                        .placeholder_color(move || theme::now(theme::DIM))
                        .auto_correct(false)
                        .auto_capitalize(AutoCapitalize::None)
                        .return_key_type(ReturnKeyType::Done)
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(theme::INPUT)
                        .bg(theme::BACKGROUND)
                        .px(px(12.0))
                        .h(px(44.0))
                        .font_family(theme::MONO)
                        .text_size(theme::ROW)
                        .text_color(theme::FOREGROUND),
                )
                .child(
                    view()
                        .w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(10.0))
                        .items_center()
                        .justify_center()
                        .bg(theme::SOLID)
                        .active(|s| s.opacity(0.7))
                        .role(AccessibilityRole::Button)
                        .label(t!("Add the key"))
                        .disabled(none)
                        .disabled_style(|s| s.opacity(0.3))
                        .on_press(add)
                        .child(ui::glyph("plus", 20.0, theme::SOLID_FOREGROUND)),
                ),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .px(px(4.0))
                .h(px(48.0))
                .child(text(t!("Then press Enter")).flex_1().text_size(theme::ROW).text_color(theme::FOREGROUND))
                .child(ui::toggle(enter, t!("Then press Enter"))),
        )
}

/// One of a key's quiet controls; nothing to do (the first one up), faint.
fn control(icon: &'static str, label: String, ink: AdaptiveColor, idle: impl Fn() -> bool + 'static, press: impl Fn() + 'static) -> View {
    view()
        .w(px(40.0))
        .h(px(40.0))
        .rounded(px(10.0))
        .items_center()
        .justify_center()
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .label(label)
        .disabled(idle)
        .disabled_style(|s| s.opacity(0.25))
        .on_press(press)
        .child(ui::glyph(icon, 18.0, ink))
}

/// A key on the bar: earlier, later, off.
fn on_bar(keys: Signal<Vec<String>>, id: ReadSignal<String>) -> View {
    let id = id.get_untracked();
    let shows = face(&id).unwrap_or_else(|| "?".to_owned());
    let at = {
        let id = id.clone();
        move |k: &Vec<String>| k.iter().position(|o| *o == id)
    };
    let (first, last) = {
        let (a, b) = (at.clone(), at.clone());
        (move || keys.with(|k| a(k) == Some(0)), move || keys.with(|k| b(k).is_some_and(|i| i + 1 == k.len())))
    };
    let step = move |by: isize| {
        let at = at.clone();
        move || {
            keys.update(|k| {
                if let Some(i) = at(k) {
                    let to = (i as isize + by).clamp(0, k.len() as isize - 1) as usize;
                    k.swap(i, to);
                }
            })
        }
    };
    let name = spoken(&shows);
    let own = said(&id).is_some();
    view()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .px(px(16.0))
        .min_h(px(48.0))
        // One's own key says its words in full, ↵ after them for Enter.
        .child({
            let (words, enter) = words(&shows);
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .min_w(px(56.0))
                .max_w(px(if own { 240.0 } else { 56.0 }))
                .child(text(words.to_owned()).font_family(theme::MONO).text_size(theme::ROW).text_color(theme::FOREGROUND).number_of_lines(1).flex_shrink(1.0))
                .children(enter.then(|| ui::glyph("corner-down-left", 14.0, theme::MUTED)))
        })
        .child(text(if name == shows || own { String::new() } else { name.clone() }).flex_1().text_size(theme::FOOTNOTE).text_color(theme::MUTED))
        .child(control("arrow-up", t!("{} earlier", name), theme::MUTED, first, step(-1)))
        .child(control("arrow-down", t!("{} later", name), theme::MUTED, last, step(1)))
        .child(control("x", t!("Take {} off", name), theme::DIM, || false, move || keys.update(|k| k.retain(|o| *o != id))))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_arrows_are_in_sight_on_a_bar_never_changed() {
        let old: Vec<String> = super::BEFORE.map(str::to_owned).to_vec();
        let now = super::kept(old.clone());
        assert_eq!(now[..6], ["esc", "left", "down", "up", "right", "tab"]);
        let sorted = |mut k: Vec<String>| { k.sort(); k };
        assert_eq!(sorted(now), sorted(old.clone()), "the same keys");
        // The person's own: as they made it.
        let own = old[1..].to_vec();
        assert_eq!(super::kept(own.clone()), own);
    }

    #[test]
    fn own_keys_show_their_words_and_enter() {
        assert_eq!(super::face("say:/compact\n").as_deref(), Some("/compact ↵"));
        assert_eq!(super::face("say:git status").as_deref(), Some("git status"));
        assert_eq!(super::face("esc").as_deref(), Some("Esc"));
        assert_eq!(super::face("gone"), None);
    }
}
