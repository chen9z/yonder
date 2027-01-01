//! What is written to an agent, in its parts: what it quotes, the words,
//! the pictures sent with them. It is kept, sent and taken back as the one
//! text the agent reads (a quote a line before the words, each picture's
//! path a line after them); over the field each part shows as what it is,
//! put out by a press.

use crate::i18n::t;
use crate::{pictures, steps, terminal, theme, ui};
use nsh_core::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts {
    /// Whole lines, as [`crate::chat`] and the file page write them.
    pub quotes: Vec<String>,
    pub words: String,
    pub pictures: Vec<String>,
}

/// `Re "…"`, `Re [14:05] "…"`, `Re /tmp/example/a.md "…"`: as they are
/// written here, no quote's words have a `"` in them.
fn is_quote(line: &str) -> bool {
    let Some((from, words)) = line.strip_prefix("Re ").and_then(|l| l.strip_suffix('"')).and_then(|l| l.split_once('"')) else { return false };
    let whence = from.strip_suffix(' ').is_some_and(|f| f.starts_with('[') && f.ends_with(']') || from_root(f));
    !words.contains('"') && (from.is_empty() || whence)
}

fn from_root(path: &str) -> bool {
    path.starts_with('/') || path.as_bytes().get(1..3).is_some_and(|b| b == b":\\" || b == b":/")
}

/// A picture's path, whole.
fn is_picture(line: &str) -> bool {
    from_root(line) && pictures::picture_of(line).is_some()
}

/// What a quote's line quotes, the file it is from before it.
pub fn quoted_words(line: &str) -> String {
    let Some((from, words)) = line.strip_prefix("Re ").and_then(|l| l.split_once('"')) else { return line.to_owned() };
    let words = words.strip_suffix('"').unwrap_or(words);
    match from.trim() {
        "" => words.to_owned(),
        from if from.starts_with('[') => words.to_owned(),
        path => format!("{}: {words}", path.rsplit('/').next().unwrap_or(path)),
    }
}

impl Parts {
    pub fn of(text: &str) -> Parts {
        let mut lines: Vec<&str> = text.split('\n').collect();
        let quotes = lines.iter().take_while(|l| is_quote(l)).count();
        let quotes: Vec<String> = lines.drain(..quotes).map(str::to_owned).collect();
        let pictures = lines.iter().rev().take_while(|l| is_picture(l)).count();
        let pictures = lines.drain(lines.len() - pictures..).map(str::to_owned).collect();
        Parts { quotes, words: lines.join("\n"), pictures }
    }

    /// The text it is ([`Parts::of`] takes it apart again).
    pub fn whole(&self) -> String {
        let words = (!self.words.is_empty() || !self.quotes.is_empty() && self.pictures.is_empty()).then_some(&self.words);
        self.quotes.iter().chain(words).chain(&self.pictures).map(String::as_str).collect::<Vec<_>>().join("\n")
    }

    /// This, then `more` after it: quotes with quotes, pictures with
    /// pictures, each once.
    pub fn and(mut self, more: Parts) -> Parts {
        for (all, more) in [(&mut self.quotes, more.quotes), (&mut self.pictures, more.pictures)] {
            for m in more {
                if !all.contains(&m) {
                    all.push(m);
                }
            }
        }
        if self.words.trim().is_empty() {
            self.words = more.words;
        } else if !more.words.trim().is_empty() {
            self.words = format!("{}\n{}", self.words.trim_end(), more.words);
        }
        self
    }

    /// Whether there is something to send: a quote alone is not.
    pub fn none(&self) -> bool {
        self.words.trim().is_empty() && self.pictures.is_empty()
    }
}

/// Pictures sent from here, by where they landed: shown without being
/// fetched back.
#[derive(Clone, Default, PartialEq)]
struct Sent(HashMap<String, Arc<(String, f32)>>);

/// Kept at most.
const KEPT: usize = 12;

pub fn keep(path: &str, name: &str, bytes: &[u8]) {
    use nsh_core::platform::clipboard::{data_uri, image_size};
    let (Some(mime), Some((w, h))) = (pictures::picture_of(name), image_size(bytes).filter(|(w, h)| *w > 0 && *h > 0)) else { return };
    let picture = Arc::new((data_uri(mime, bytes), w as f32 / h as f32));
    global::<Sent>().update(|s| {
        if s.0.len() >= KEPT {
            s.0.clear();
        }
        s.0.insert(path.to_owned(), picture);
    });
}

/// How wide a picture shows over the field.
const ACROSS: f32 = 58.0;

/// Over the field: what is quoted, and the pictures (on machine `on`) that
/// go with the words, more of them on their way while `busy`.
pub fn over(on: Option<String>, busy: impl Fn() -> bool + Copy + 'static) -> impl IntoElement {
    let parts = computed(|| Parts::of(&terminal::draft()));
    let quotes = move || parts.with(|p| p.quotes.clone());
    let pictures = move || parts.with(|p| p.pictures.clone());
    view()
        .child(each(quotes, |q| q.clone(), |q, _| {
            let line = q.get_untracked();
            let out = line.clone();
            view()
                .flex_row()
                .items_center()
                .gap(px(9.0))
                .pl(px(14.0))
                .pr(px(6.0))
                .pt(px(8.0))
                .test_id("quoted")
                .child(view().w(px(3.0)).h(px(20.0)).rounded(px(1.5)).bg(theme::ACCENT))
                .child(text(quoted_words(&line)).flex_1().text_size(theme::FOOTNOTE).text_color(theme::MUTED).number_of_lines(1))
                .child(
                    view()
                        .w(px(30.0))
                        .h(px(26.0))
                        .hit_slop(ui::reach(26.0))
                        .items_center()
                        .justify_center()
                        .active(|s| s.opacity(0.5))
                        .role(AccessibilityRole::Button)
                        .label(t!("Quote it no more"))
                        .test_id("unquote")
                        .on_press(move || terminal::part(|p| p.quotes.retain(|q| *q != out)))
                        .child(ui::glyph("x", 13.0, theme::MUTED)),
                )
        }))
        .child(when(move || busy() || parts.with(|p| !p.pictures.is_empty()), move || {
            let on = on.clone();
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .px(px(14.0))
                .pt(px(10.0))
                .child(each(pictures, |p| p.clone(), move |p, _| tile(on.clone(), p.get_untracked())))
                .child(when(busy, || {
                    view().w(px(ACROSS)).h(px(ACROSS)).rounded(px(10.0)).bg(theme::HOVER).items_center().justify_center().child(ui::glyph("spinner", 16.0, theme::MUTED).animate_spin())
                }))
        }))
}

fn tile(on: Option<String>, path: String) -> View {
    let known = global::<Sent>().with_untracked(|s| s.0.get(&path).cloned());
    let shown = match known {
        Some(picture) => signal(Some(Some((*picture).clone()))),
        None => match crate::live::live() {
            Some(live) => pictures::loaded(live, on, path.clone()),
            None => signal(Some(None)),
        },
    };
    let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
    view()
        .w(px(ACROSS))
        .h(px(ACROSS))
        .test_id("attached")
        .child(dynamic(move || match shown.get() {
            Some(Some(picture)) => steps::square(Arc::new(picture), ACROSS).into_element(),
            // Not here yet, or not to be shown: its name.
            _ => view()
                .w(px(ACROSS))
                .h(px(ACROSS))
                .p(px(5.0))
                .rounded(px(10.0))
                .bg(theme::HOVER)
                .items_center()
                .justify_center()
                .child(text(name.clone()).text_size(theme::SMALL).text_color(theme::MUTED).number_of_lines(2))
                .into_element(),
        }))
        .child(
            view()
                .absolute()
                .top(px(-6.0))
                .right(px(-6.0))
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(10.0))
                .hit_slop(EdgeInsets::all(px(8.0)))
                .items_center()
                .justify_center()
                .bg(theme::SOLID)
                .active(|s| s.opacity(0.7))
                .role(AccessibilityRole::Button)
                .label(t!("Take the picture out"))
                .test_id("detach")
                .on_press(move || terminal::part(|p| p.pictures.retain(|p| *p != path)))
                .child(ui::glyph("x", 11.0, theme::SOLID_FOREGROUND)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_its_parts_and_whole_again() {
        let all = "Re [14:05] \"done\"\nlook at\n\nboth\n/tmp/example/files/t1/1.png\n/tmp/example/files/t1/2.jpg";
        let parts = Parts::of(all);
        assert_eq!((parts.quotes.len(), parts.words.as_str(), parts.pictures.len()), (1, "look at\n\nboth", 2));
        assert_eq!(parts.whole(), all);
        // Every way it may be empty, and words with line ends of their own.
        for text in ["", "a", "a\n", "\n", "a\n\n/x.png", "/x.png", "Re [1:02] \"q\"\n", "Re [1:02] \"q\"\nw", "Re [1:02] \"q\"\n/x.png", "Re \"q\"\nRe \"r\"\nw\n/x.png"] {
            assert_eq!(Parts::of(text).whole(), text, "{text:?}");
        }
        // Typed on: only the words change.
        for words in ["", "x", "x\n", "\nx"] {
            let now = Parts { words: words.into(), ..Parts::of(all) };
            assert_eq!(Parts::of(&now.whole()), now, "{words:?}");
        }
    }

    #[test]
    fn a_path_in_the_words_and_a_command_stay_words() {
        for text in ["see /tmp/a.png", "/model", "/tmp/a.rs", "/tmp/a.png\nis wrong", "Re the \"build\" of today", "Re launch notes \"draft\"", "Re \"a\" or \"b\"", "Re \"", "a.png"] {
            assert_eq!(Parts::of(text), Parts { words: text.into(), ..Parts::default() }, "{text:?}");
        }
    }

    #[test]
    fn more_is_put_with_its_own_kind_once() {
        let had = Parts::of("Re \"q\"\nwhy\n/x.png");
        assert_eq!(had.clone().and(Parts::of("go on")).whole(), "Re \"q\"\nwhy\ngo on\n/x.png");
        assert_eq!(had.clone().and(Parts::of("/y.png")).whole(), "Re \"q\"\nwhy\n/x.png\n/y.png");
        assert_eq!(Parts::of("first").and(had.clone()).whole(), "Re \"q\"\nfirst\nwhy\n/x.png");
        assert_eq!(had.clone().and(had.clone()).pictures.len(), 1);
        assert!(Parts::of("Re \"q\"\n ").none() && !Parts::of("/x.png").none());
    }

    #[test]
    fn a_quote_says_its_words_and_the_file_they_are_from() {
        assert_eq!(quoted_words("Re [14:05] \"done\""), "done");
        assert_eq!(quoted_words("Re \"done\""), "done");
        assert_eq!(quoted_words("Re /tmp/example/a.md \"one 'two'\""), "a.md: one 'two'");
    }
}
