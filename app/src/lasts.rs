//! What each bot, and each other agent, said last, for the home page: told
//! by Yonder on the computer ([`crate::follow`]) while the page is looked
//! at. The bots' is kept on the phone, so the list shows it before
//! the computer is reached; and the last of it seen (the bot's
//! conversation on screen), so what came since is unread.

use crate::i18n::t;
use crate::live::Live;
use herdc_engine::tools::transcript::feed::{last_said, shortened};
use herdc_engine::tools::transcript::{Line, Said};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use std::collections::BTreeMap;

/// Where they are kept: each bot's (by [`key`]), and the id of the last
/// line seen.
const LASTS: &str = "bot-lasts";
const READ: &str = "bot-read";

#[derive(Clone, Default, PartialEq)]
struct Lasts {
    loaded: bool,
    said: BTreeMap<String, Line>,
    read: BTreeMap<String, String>,
}

fn lasts() -> Signal<Lasts> {
    let all = global::<Lasts>();
    if !all.with_untracked(|l| l.loaded) {
        let said = Storage::get_item(LASTS).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let read = Storage::get_item(READ).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        all.set(Lasts { loaded: true, said, read });
    }
    all
}

/// What an agent that is no bot goes by here: its terminal, on `computer`
/// itself (another machine's takes too long to ask). Not kept.
fn agent(address: &str) -> String {
    format!("@{address}")
}

/// Bot `bot` on computer `computer`.
fn key(computer: &str, bot: &str) -> String {
    format!("{computer}\0{bot}")
}

fn keep(l: &Lasts) {
    let said: BTreeMap<&String, &Line> = l.said.iter().filter(|(k, _)| !k.contains("\0@")).collect();
    for (name, value) in [(LASTS, serde_json::to_string(&said)), (READ, serde_json::to_string(&l.read))] {
        if let Err(full) = Storage::set_item(name, value.unwrap_or_default()) {
            log::warn!("{name} not kept: {full:?}");
        }
    }
}

/// What `bot` said last, as known (followed).
pub fn last(computer: &str, bot: &str) -> Option<Line> {
    let k = key(computer, bot);
    lasts().with(|l| l.said.get(&k).cloned())
}

/// What the agent at `address` said last (followed).
pub fn of_agent(computer: &str, address: &str) -> Option<Line> {
    last(computer, &agent(address))
}

/// What the agent at `address` said last, on one line (followed).
pub fn line_of(computer: &str, address: &str) -> Option<String> {
    of_agent(computer, address).map(|l| preview(&l)).filter(|l| !l.is_empty())
}

/// Whether what `bot` said last came after the last seen of it: not the
/// person's own words, nor anything seen.
pub fn unread(computer: &str, bot: &str) -> bool {
    let k = key(computer, bot);
    lasts().with(|l| {
        let Some(line) = l.said.get(&k) else { return false };
        !matches!(line.said, Said::You { .. }) && l.read.get(&k) != Some(&line.id)
    })
}

/// `bot`'s conversation, on screen, is at `rows`: the last thing said in
/// it is seen, and what it said last.
pub fn seen(computer: &str, bot: &str, rows: &[Line]) {
    let Some(line) = last_said(rows) else { return };
    let k = key(computer, bot);
    let all = lasts();
    let now = all.with_untracked(|l| (l.read.get(&k) != Some(&line.id) || l.said.get(&k).map(|l| &l.id) != Some(&line.id)).then(|| {
        let mut l = l.clone();
        l.read.insert(k.clone(), line.id.clone());
        l.said.insert(k.clone(), shortened(line.clone()));
        l
    }));
    if let Some(now) = now {
        keep(&now);
        all.set(now);
    }
}

/// What the agent in terminal `t` (that is `bot`) said last, as told.
pub fn took(computer: &str, t: &str, bot: Option<&str>, line: Line) {
    let k = key(computer, &bot.map_or_else(|| agent(t), str::to_owned));
    let all = lasts();
    if all.with_untracked(|l| l.said.get(&k) == Some(&line)) {
        return;
    }
    let mut now = all.get_untracked();
    now.said.insert(k, line);
    if bot.is_some() {
        keep(&now);
    }
    all.set(now);
}

/// Has it told while the list is looked at (`looked`, followed: nothing
/// over it, the app in front).
pub fn follow(live: Live, looked: impl Fn() -> bool + 'static) {
    effect(move || {
        let looked = looked();
        live.follow.look(|l| l.lasts = looked);
    });
}

/// What it said, as a row shows it: one line, no markdown's marks; the
/// person's own said to be theirs.
pub fn preview(line: &Line) -> String {
    match &line.said {
        Said::You { text, .. } => match crate::posts::last(text) {
            (true, words) => t!("You: {}", plain(&words)),
            (false, what) => plain(&what),
        },
        Said::Told { from: Some(from), text } => {
            let name = from.split_once(char::is_whitespace).map_or(from.as_str(), |(_, n)| n.trim());
            format!("{name}: {}", plain(text))
        }
        Said::Reply(text) => plain(text),
        Said::Failed(why) => t!("Failed: {}", plain(why)),
        Said::Stopped => t!("Stopped").to_owned(),
        _ => String::new(),
    }
}

/// `text` on one line, without markdown's marks: headings', quotes',
/// lists', bold and code's, and where its links go.
pub fn plain(text: &str) -> String {
    let lines = text.lines().map(|l| {
        let l = l.trim_start();
        let l = l.trim_start_matches('#').trim_start_matches('>').trim_start();
        let l = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).unwrap_or(l);
        unlinked(l).replace("**", "").replace("__", "").replace('`', "")
    });
    lines.flat_map(|l| l.split_whitespace().map(str::to_owned).collect::<Vec<_>>()).collect::<Vec<_>>().join(" ")
}

/// `line` with each link's name for the link (`[a.rs](file:///…)`); one cut
/// short in where it goes too.
fn unlinked(line: &str) -> String {
    let (mut out, mut rest) = (String::new(), line);
    while let Some(mid) = rest.find("](") {
        // Its `[`, past the pairs in its name.
        let mut deep = 0;
        let open = rest[..mid].char_indices().rev().find(|(_, c)| {
            match c {
                ']' => deep += 1,
                '[' if deep == 0 => return true,
                '[' => deep -= 1,
                _ => {}
            }
            false
        });
        let Some((open, _)) = open else {
            out.push_str(&rest[..mid + 2]);
            rest = &rest[mid + 2..];
            continue;
        };
        out.push_str(rest[..open].strip_suffix('!').unwrap_or(&rest[..open]));
        out.push_str(&rest[open + 1..mid]);
        rest = &rest[mid + 2..];
        let mut deep = 0;
        let end = rest.char_indices().find(|(_, c)| {
            match c {
                '(' => deep += 1,
                ')' if deep == 0 => return true,
                ')' => deep -= 1,
                _ => {}
            }
            false
        });
        rest = end.map_or("", |(at, _)| &rest[at + 1..]);
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, said: Said) -> Line {
        Line { id: id.into(), said, at: 1 }
    }

    #[test]
    fn what_was_said_shows_on_one_line_without_its_marks() {
        assert_eq!(preview(&line("1", Said::Reply("## Done\n\n- **two** files, `a.rs`\n> ok".into()))), "Done two files, a.rs ok");
        assert_eq!(plain("go on\nplease"), "go on please");
        assert_eq!(preview(&line("1", Said::Told { from: Some("t9 ivy".into()), text: "all green".into() })), "ivy: all green");
    }

    #[test]
    fn a_link_shows_as_its_name() {
        for (said, shown) in [
            ("- see [digest.txt](file:///tmp/example/digest.txt), then go", "see digest.txt, then go"),
            ("[**a** (1).rs](file:///tmp/a%20(1).rs) and [b](x)", "a (1).rs and b"),
            ("![a chart](chart.png) up", "a chart up"),
            ("[v[0].rs](x) ok", "v[0].rs ok"),
            ("made [digest.txt](file:///tmp/exam", "made digest.txt"),
            ("- [x] done [1] (see it) a](b", "[x] done [1] (see it) a](b"),
        ] {
            assert_eq!(plain(said), shown);
        }
    }
}
