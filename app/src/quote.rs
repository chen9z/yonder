//! What is quoted in what is written: a reply, by its first sentence, or
//! the words selected in one or in a note; and the presses that quote them.

use crate::i18n::t;
use crate::{theme, ui};
use nsh_core::element::TextSelectionEvent;
use nsh_core::prelude::*;
use std::time::Duration;

/// A reply's first sentence, as plain words, this long at most.
const QUOTED: usize = 40;

/// What was selected, chosen by hand: longer.
const PART: usize = 200;

/// A tap puts a selection out, the one that quotes it too, before it is
/// a press: it counts as selected this long after.
const PUT_OUT: Duration = Duration::from_millis(400);

/// Words selected.
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    said: String,
    /// Where in the view they are in, once the selecting is over.
    pub at: Option<Bounds<Points>>,
}

impl Words {
    /// None: nothing is selected any longer.
    pub fn of(e: &TextSelectionEvent) -> Option<Words> {
        let said = e.text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!said.is_empty()).then(|| Words { said, at: e.bounds.filter(|_| !e.dragging) })
    }

    /// As they stand in a quote.
    pub fn quoted(&self) -> String {
        cut(&self.said.replace('"', "'"), PART)
    }
}

/// The words selected in a reply: in which row, said when.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    row: String,
    at: u64,
    words: Words,
    /// Put out: gone in a moment.
    out: bool,
}

/// What is selected in the conversation, one part at most.
#[derive(Clone, Copy)]
pub struct Picked(Signal<Option<Part>>);

impl Picked {
    pub fn new() -> Picked {
        Picked(signal(None))
    }

    /// Something is.
    pub fn any(self) -> bool {
        self.0.with(Option::is_some)
    }

    /// Some of `row` is, now.
    pub fn in_row(self, row: &str) -> bool {
        self.0.with_untracked(|p| p.as_ref().is_some_and(|p| p.row == row))
    }

    /// Where in `row`; put out, nowhere.
    pub fn place(self, row: &str) -> Option<Bounds<Points>> {
        self.0.with(|p| p.as_ref().filter(|p| !p.out && p.row == row).and_then(|p| p.words.at))
    }

    /// `row` is gone: nothing says any more that its words aren't selected.
    pub fn gone(self, row: &str) {
        if self.in_row(row) {
            self.0.set(None);
        }
    }

    /// What is selected in `row`, said at `at`, is `words` now.
    pub fn pick(self, row: String, at: u64, words: Option<Words>) {
        if let Some(words) = words {
            return self.0.set(Some(Part { row, at, words, out: false }));
        }
        // Another reply's, selected since, stays.
        if !self.in_row(&row) {
            return;
        }
        self.0.update(|p| if let Some(p) = p { p.out = true });
        set_timeout(PUT_OUT, move || {
            if self.0.with_untracked(|p| p.as_ref().is_some_and(|p| p.out)) {
                self.0.set(None);
            }
        });
    }

    /// Quotes it in what is written.
    pub fn quote(self) {
        if let Some(p) = self.0.get_untracked() {
            crate::terminal::quote(&re(&p.words.quoted(), said_at(p.at)));
            self.0.set(None);
        }
    }
}

/// Quotes a reply, `words`, said at `at`.
pub fn reply(words: &str, at: u64) {
    crate::terminal::quote(&quoted(words, said_at(at)));
}

fn said_at(at: u64) -> Option<String> {
    (at > 0).then(|| crate::chat::time_of(at))
}

/// On the desktop, over the words selected, at `chosen` in the view it is
/// in: the press `id` that quotes them. It goes with them as they scroll.
pub fn by_words(chosen: Memo<Option<Bounds<Points>>>, id: &'static str, quote: impl Fn() + Clone + 'static) -> impl IntoElement {
    when(move || crate::desk::on() && chosen.with(Option::is_some), move || over_words(chosen, id, quote.clone()))
}

fn over_words(chosen: Memo<Option<Bounds<Points>>>, id: &'static str, quote: impl Fn() + 'static) -> View {
    let spot = element_ref();
    let at = move |of: fn(Bounds<Points>) -> Points| move || chosen.get().map_or(px(0.0), of);
    let press = view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(30.0))
        .px(px(11.0))
        .rounded(px(9.0))
        .bg(theme::POPOVER)
        .border_1()
        .border_color(theme::BORDER)
        .shadow_md()
        .active(|s| s.opacity(0.7))
        .role(AccessibilityRole::Button)
        .label(t!("Quote the selected words"))
        .test_id(id)
        .on_press(quote)
        .child(ui::glyph("text-quote", 13.0, theme::MUTED))
        .child(text(t!("Quote")).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND));
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .pointer_events(PointerEvents::BoxNone)
        .child(view().element_ref(&spot).absolute().pointer_events(PointerEvents::None).top(at(|b| b.origin.y)).left(at(|b| b.origin.x)).w(at(|b| b.size.width)).h(at(|b| b.size.height)))
        .child(overlay().anchor(&spot).placement(Placement::Top).offset(px(6.0)).child(press))
}

/// On a phone, over the field while words are selected: which, and the
/// press that quotes them. Not by them, where the phone's handles take the
/// touch.
pub fn over_field(picked: Picked) -> View {
    let words = stored(String::new());
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(36.0))
        .px(px(20.0))
        .hit_slop(ui::reach(36.0))
        .map(ui::dims)
        .role(AccessibilityRole::Button)
        .label(t!("Quote the selected words"))
        .test_id("quote-part")
        .on_press(move || picked.quote())
        .child(ui::glyph("text-quote", 14.0, theme::MUTED))
        // (As it goes, what it said.)
        .child(
            text(move || {
                if let Some(w) = picked.0.with(|p| p.as_ref().map(|p| p.words.said.clone())) {
                    words.replace(w);
                }
                words.get()
            })
            .flex_1()
            .text_size(theme::FOOTNOTE)
            .text_color(theme::MUTED)
            .number_of_lines(1),
        )
        .child(text(t!("Quote")).text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
}

/// What says which reply the person's words are about: when it was said
/// and its first sentence (`Re [14:05] "…"`), as Loomr quotes.
fn quoted(words: &str, when: Option<String>) -> String {
    re(&first_sentence(words), when)
}

fn re(said: &str, when: Option<String>) -> String {
    match when {
        Some(when) => format!("Re [{when}] \"{said}\""),
        None => format!("Re \"{said}\""),
    }
}

/// `words`, at most `most` characters.
pub fn cut(words: &str, most: usize) -> String {
    match words.char_indices().nth(most - 1) {
        Some((at, _)) if words.chars().count() > most => format!("{}…", words[..at].trim_end_matches([' ', ',', '，', '、', ';', '；', ':', '：', '-'])),
        _ => words.to_owned(),
    }
}

/// The first sentence of Markdown `words` with words in it, as plain
/// text (no code, marks, links' addresses or tables' rules), cut short at
/// [`QUOTED`].
fn first_sentence(words: &str) -> String {
    let mut fenced = false;
    for line in words.lines() {
        let t = line.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let plain = plain(t);
        if !plain.chars().any(char::is_alphanumeric) {
            continue;
        }
        let end = plain.char_indices().find(|&(i, c)| matches!(c, '。' | '！' | '？' | '!' | '?') || c == '.' && plain[i + 1..].chars().next().is_none_or(char::is_whitespace));
        let sentence = match end {
            Some((i, _)) if plain[..i].chars().any(char::is_alphanumeric) => &plain[..i],
            _ => plain.as_str(),
        };
        let sentence = sentence.replace('"', "'");
        return cut(&sentence, QUOTED);
    }
    String::new()
}

/// A Markdown line as plain words: its quote, heading or list mark, the
/// addresses of its links and pictures, and its emphasis taken out.
pub fn plain(line: &str) -> String {
    let mut s = line.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
    s = s.trim_start_matches('#').trim_start();
    for mark in ["- [ ] ", "- [x] ", "- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(mark) {
            s = rest;
            break;
        }
    }
    if let Some((n, rest)) = s.split_once(['.', ')'])
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
        && rest.starts_with(' ')
    {
        s = rest;
    }
    // [text](address) and ![text](address): the text.
    let mut out = String::new();
    let mut rest = s.trim_matches('|');
    while let Some(open) = rest.find('[') {
        let (before, after) = rest.split_at(open);
        out.push_str(before.strip_suffix('!').unwrap_or(before));
        match after[1..].split_once("](").and_then(|(text, more)| Some((text, more.split_once(')')?.1))) {
            Some((text, more)) if !text.contains('[') => {
                out.push_str(text);
                rest = more;
            }
            _ => {
                out.push('[');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    let out = out.replace("**", "").replace("__", "").replace("~~", "").replace('`', "");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_is_quoted_by_its_first_sentence_in_plain_words() {
        assert_eq!(quoted("改好了。测试都过了。", Some("14:05".into())), "Re [14:05] \"改好了\"");
        assert_eq!(quoted("Done. Tests pass.", None), "Re \"Done\"");
        assert_eq!(first_sentence("## **结论**：可以合并\n\n细节……"), "结论：可以合并");
        assert_eq!(first_sentence("```sh\nls -la\n```\n---\n- 看 [文档](https://example.com/a) 里的 `foo` 一节"), "看 文档 里的 foo 一节", "code, rules, list marks, addresses, backticks out");
        assert_eq!(first_sentence("| a | b |\n|---|---|"), "a | b");
        assert_eq!(first_sentence("1. 先跑 v0.4.1 的 check.sh"), "先跑 v0.4.1 的 check.sh", "a dot in a word ends nothing");
        assert_eq!(first_sentence("他说 \"好\""), "他说 '好'", "quotes inside don't close it");
        let long = "字".repeat(50);
        assert_eq!(first_sentence(&long), format!("{}…", "字".repeat(QUOTED - 1)));
        assert_eq!(first_sentence("  \n```\n\n```"), "");
    }
}
