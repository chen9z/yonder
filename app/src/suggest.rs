//! Over the field: what may be meant by what is typed (`/` a command, `@` a
//! file of the agent's folder). Pressed, it goes in; with keys, the arrows
//! choose, Return or Tab puts it in, Escape puts the list away.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::theme;
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

const SHOWN: usize = 8;

/// With the phone's keyboard up, the room over it is small: more letters
/// find the others.
const SHORT: usize = 5;

/// Something it may be: what goes in, and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Meant {
    pub id: String,
    pub label: String,
    pub about: String,
}

/// Asked by Return before it sends: whether it was for the list.
pub type First = Rc<dyn Fn() -> bool>;

/// The list, and what Return does first: puts in the one chosen; while the
/// files are being read, nothing, but it isn't sent either. `take` gets the
/// one chosen.
pub fn list(those: Memo<Vec<Meant>>, reading: Memo<bool>, take: impl Fn(&Meant) + 'static) -> (impl IntoElement, First) {
    let take = Rc::new(take);
    // Put away for what is written now.
    let away = signal(None::<String>);
    let open = computed(move || away.with(|a| a.as_ref() != Some(&crate::terminal::draft())));
    let desk = crate::desk::on();
    let most = computed(move || if !desk && keyboard_height().0 > 0.0 { SHORT } else { SHOWN });
    let shown = computed(move || if open.get() { those.with(|t| t.iter().take(most.get()).cloned().collect()) } else { Vec::new() });
    let waits = computed(move || open.get() && reading.get());
    let at = signal(0usize);
    effect(move || {
        shown.with(|_| ());
        at.set(0);
    });
    let choose = {
        let take = take.clone();
        move || {
            let chosen = shown.with_untracked(|s| s.get(at.get_untracked()).cloned());
            if let Some(m) = &chosen {
                take(m);
            }
            chosen.is_some()
        }
    };
    let first = choose.clone();
    let list = when(move || waits.get() || !shown.with(Vec::is_empty), move || {
        let keys = KeyOptions { when: When::Always, repeat: true, ..Default::default() };
        for (key, by) in [("down", 1), ("up", -1)] {
            on_key_with(key, keys, move |_| {
                let n = shown.with_untracked(Vec::len) as isize;
                if n > 0 {
                    at.update(|a| *a = (*a as isize + by).rem_euclid(n) as usize);
                }
            });
        }
        let choose = choose.clone();
        on_key_with("tab", KeyOptions { when: When::Always, ..Default::default() }, move |_| { choose(); });
        on_key_with("escape", KeyOptions { when: When::Always, ..Default::default() }, move |_| away.set(Some(crate::terminal::written())));
        let take = take.clone();
        view()
            .mb(px(6.0))
            .p(px(5.0))
            .rounded(px(12.0))
            .bg(theme::POPOVER)
            .border_1()
            .border_color(theme::BORDER)
            .shadow_md()
            .test_id("commands")
            .child(when(move || shown.with(Vec::is_empty), || text(t!("Reading the files…")).px(px(10.0)).py(px(7.0)).text_size(theme::FOOTNOTE).text_color(theme::DIM)))
            .child(each(move || shown.get(), |m| m.id.clone(), move |m, n| {
                let take = take.clone();
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .h(px(if desk { 32.0 } else { 42.0 }))
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .active(|s| s.bg(theme::HOVER))
                    .bg(move || if desk && n.get() == at.get() { theme::now(theme::SELECTED) } else { Hsla::transparent_black() })
                    .hover(|s| s.bg(theme::HOVER))
                    .role(AccessibilityRole::Button)
                    .label(move || m.with(|m| m.label.clone()))
                    .test_id(&m.with_untracked(|m| m.id.clone()))
                    .on_press(move || take(&m.get_untracked()))
                    .child(text(move || m.with(|m| m.label.clone())).flex_shrink(1.0).text_size(theme::CALLOUT).font_family(theme::MONO).text_color(theme::FOREGROUND).number_of_lines(1))
                    .child(text(move || m.with(|m| m.about.clone())).flex_1().text_size(theme::FOOTNOTE).text_color(theme::DIM).number_of_lines(1))
            }))
    });
    (list, Rc::new(move || first() || waits.get_untracked()))
}

/// The `@…` at the end of what is written: what follows the `@`.
pub fn at_end(written: &str) -> Option<&str> {
    let start = written.rfind(char::is_whitespace).map_or(0, |i| i + written[i..].chars().next().map_or(0, char::len_utf8));
    written[start..].strip_prefix('@')
}

/// `written` with its last `@…` as `path`.
pub fn with_path(written: &str, path: &str) -> String {
    let typed = at_end(written).map_or(0, |t| t.len() + 1);
    format!("{}{path} ", &written[..written.len() - typed])
}

/// The files of `all` that `typed` may mean: every part of it in the path,
/// those with it in their name first, the shorter first.
pub fn files(all: &[String], typed: &str) -> Vec<String> {
    let typed = typed.to_lowercase();
    let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_lowercase();
    let mut found: Vec<&String> = all.iter().filter(|p| p.to_lowercase().contains(&typed)).collect();
    found.sort_by_key(|p| {
        let name = name(p);
        (!name.starts_with(&typed), !name.contains(&typed), p.len())
    });
    found.into_iter().take(SHOWN).cloned().collect()
}

/// Files looked for at most, and how long that may take.
const MANY: usize = 20_000;
const LOOK: Duration = Duration::from_secs(10);

/// By machine and folder, the files under it (those git doesn't ignore;
/// outside a repo, down to four folders).
#[derive(Clone, Default, PartialEq)]
struct Known(HashMap<(Option<String>, String), Rc<Vec<String>>>);

/// The files of `folder` on machine `on`, read each time they are `wanted`
/// anew (those known show meanwhile); and whether they are being read with
/// none known yet.
pub fn under(live: &Live, on: Option<String>, folder: impl Fn() -> Option<String> + 'static, wanted: Memo<bool>) -> (Memo<Rc<Vec<String>>>, Memo<bool>) {
    let known = global::<Known>();
    let folder = computed(folder);
    let reading = signal(false);
    let (live, at) = (live.clone(), on.clone());
    effect(move || {
        let Some(folder) = folder.get().filter(|_| wanted.get()) else { return };
        if reading.get_untracked() {
            return;
        }
        reading.set(true);
        let (live, on) = (live.clone(), at.clone());
        spawn(async move {
            // Not read (no line to it, too slow), none are offered.
            if let Ok(there) = live.there(on.clone()) {
                let within = folder.clone();
                let line = format!("git ls-files -co --exclude-standard 2>/dev/null || find . -maxdepth 4 -type f -not -path '*/.*' 2>/dev/null | sed 's|^\\./||' | head -{MANY}");
                let got = off(async move { there.run(&["sh", "-c", &line], Some(&within), LOOK).await }).await;
                if let Some(Ok(ran)) = got {
                    let all = ran.out().lines().take(MANY).map(str::to_owned).collect();
                    known.update(|k| { k.0.insert((on, folder), Rc::new(all)); });
                }
            }
            reading.set(false);
        });
    });
    let found = computed(move || folder.get().and_then(|f| known.with(|k| k.0.get(&(on.clone(), f)).cloned())));
    (computed(move || found.get().unwrap_or_default()), computed(move || wanted.get() && reading.get() && found.with(Option::is_none)))
}

#[cfg(test)]
mod tests {
    use super::{at_end, files, with_path};

    #[test]
    fn a_file_is_meant_by_the_word_being_typed_only() {
        assert_eq!(at_end("look at @src/ma"), Some("src/ma"));
        assert_eq!(at_end("@"), Some(""));
        assert_eq!(at_end("看　@主"), Some("主"));
        assert_eq!(at_end("me@host"), None);
        assert_eq!(at_end("@a b"), None);
        assert_eq!(with_path("look at @ma", "src/main.rs"), "look at src/main.rs ");
    }

    #[test]
    fn a_name_that_starts_so_leads() {
        let all = ["docs/main/notes.md", "src/domain.rs", "src/deep/main.rs", "src/main.rs"].map(String::from);
        assert_eq!(files(&all, "Main"), ["src/main.rs", "src/deep/main.rs", "src/domain.rs", "docs/main/notes.md"]);
    }
}
