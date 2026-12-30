//! Words the person sends often, kept on the phone for every bot: chosen
//! from a sheet into what is written (not sent: they read it first),
//! saved from the field or from a message of theirs, put away there.

use crate::i18n::t;
use crate::pick::{self, Item, Section};
use herdc_engine::Note;
use nsh_core::prelude::*;
use nsh_core::storage::Storage;

/// Where they are kept, in the order saved.
const KEY: &str = "phrases";

/// Kept at most; saving another lets the oldest go.
pub const MOST: usize = 30;

/// A phrase in the sheet: its first line, this long at most.
const SHOWN: usize = 60;

#[derive(Clone, Default, PartialEq)]
struct Phrases {
    loaded: bool,
    all: Vec<String>,
}

fn phrases() -> Signal<Phrases> {
    let p = global::<Phrases>();
    if !p.with_untracked(|p| p.loaded) {
        let all = Storage::get_item(KEY).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        p.set(Phrases { loaded: true, all });
    }
    p
}

fn keep(all: Vec<String>) {
    if let Err(e) = Storage::set_item(KEY, serde_json::to_string(&all).unwrap_or_default()) {
        log::warn!("phrases not kept: {e:?}");
    }
    phrases().set(Phrases { loaded: true, all });
}

/// Those kept, in the order saved.
pub fn all() -> Vec<String> {
    phrases().with_untracked(|p| p.all.clone())
}

/// `all` with `words` saved: trimmed, last, once; the oldest let go past
/// [`MOST`]. Blank words change nothing.
pub fn with(all: &[String], words: &str) -> Vec<String> {
    let words = words.trim();
    if words.is_empty() {
        return all.to_vec();
    }
    let mut now: Vec<String> = all.iter().filter(|p| p.as_str() != words).cloned().collect();
    now.push(words.to_owned());
    let over = now.len().saturating_sub(MOST);
    now.drain(..over);
    now
}

/// Saves `words`, saying so.
pub fn save(words: &str) {
    if words.trim().is_empty() {
        return;
    }
    keep(with(&all(), words));
    if let Some(live) = crate::live::live() {
        live.say(Note::info(t!("Saved"), t!("It's in your phrases.")));
    }
}

/// How a phrase shows in the sheet: its first line, cut short.
pub fn label(words: &str) -> String {
    let first = words.lines().next().unwrap_or_default().trim();
    let more = words.trim().lines().count() > 1;
    match first.char_indices().nth(SHOWN) {
        Some((cut, _)) => format!("{}…", &first[..cut]),
        None if more => format!("{first} …"),
        None => first.to_owned(),
    }
}

/// The sheet: a phrase chosen goes into what is written; what is written
/// can be saved; one can be put away.
pub async fn choose() {
    let all = all();
    let written = crate::terminal::words_now();
    let mut doing = Vec::new();
    if !written.trim().is_empty() && !all.iter().any(|p| p == written.trim()) {
        doing.push(Item::glyph("save", t!("Save what's written"), "plus"));
    }
    if !all.is_empty() {
        doing.push(Item::glyph("remove", t!("Remove one…"), "trash-2"));
    }
    if all.is_empty() && doing.is_empty() {
        if let Some(live) = crate::live::live() {
            live.say(Note::info(t!("No phrases yet"), t!("Write one, then save it here; or hold a message of yours.")));
        }
        return;
    }
    let mut sections = Vec::new();
    if !all.is_empty() {
        sections.push(Section { title: None, items: all.iter().enumerate().map(|(i, p)| Item::glyph(format!("{i}"), label(p), "message-square-text")).collect() });
    }
    if !doing.is_empty() {
        sections.push(Section { title: None, items: doing });
    }
    match pick::menu(t!("Phrases"), sections).await.as_deref() {
        Some("save") => save(&written),
        Some("remove") => {
            let items = all.iter().enumerate().map(|(i, p)| Item::glyph(format!("{i}"), label(p), "trash-2").danger()).collect();
            if let Some(i) = pick::one(t!("Remove a phrase"), items).await.and_then(|i| i.parse::<usize>().ok()) {
                keep(all.into_iter().enumerate().filter(|(j, _)| *j != i).map(|(_, p)| p).collect());
            }
        }
        Some(i) => {
            if let Some(words) = i.parse::<usize>().ok().and_then(|i| all.get(i)) {
                crate::terminal::add_to_draft(words);
            }
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(all: &[&str]) -> Vec<String> {
        all.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn saved_once_last_and_the_oldest_go() {
        assert_eq!(with(&v(&["继续", "看看日志"]), "  继续\n"), v(&["看看日志", "继续"]), "trimmed, once, last");
        assert_eq!(with(&v(&["a"]), " \n "), v(&["a"]), "blank changes nothing");
        let full: Vec<String> = (0..MOST).map(|i| i.to_string()).collect();
        let now = with(&full, "new");
        assert_eq!((now.len(), now.first().map(String::as_str), now.last().map(String::as_str)), (MOST, Some("1"), Some("new")));
    }

    #[test]
    fn a_phrase_shows_its_first_line_cut_short() {
        assert_eq!(label("继续"), "继续");
        assert_eq!(label("跑测试\n然后提交"), "跑测试 …");
        let long = "字".repeat(SHOWN + 5);
        assert_eq!(label(&long), format!("{}…", "字".repeat(SHOWN)));
    }
}
