//! What each bot, and each other agent, said last, for the home page:
//! asked of Yonder on the computer (`yonder feed --last`, all that is due
//! in one go) while the page is looked at. The bots' is kept on the phone, so the list shows it before
//! the computer is reached; and the last of it seen (the bot's
//! conversation on screen), so what came since is unread.

use crate::i18n::t;
use crate::live::{off, Live};
use herdc_engine::tools::transcript::feed::{last_said, shortened, Shown};
use herdc_engine::tools::transcript::{Line, Said};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Where they are kept: each bot's (by [`key`]) as the answer that makes
/// it again ([`Shown::told`]), and the id of the last line seen.
const LASTS: &str = "bot-lasts";
const READ: &str = "bot-read";

/// One is asked again this often, or as soon as its turn or status
/// changes; more often while it works.
const EVERY: Duration = Duration::from_secs(15);
const WORKING: Duration = Duration::from_secs(4);

/// `yonder feed` for all of them, at most.
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Default, PartialEq)]
struct Lasts {
    loaded: bool,
    said: BTreeMap<String, Shown>,
    read: BTreeMap<String, String>,
}

fn lasts() -> Signal<Lasts> {
    let all = global::<Lasts>();
    if !all.with_untracked(|l| l.loaded) {
        let said: Vec<(String, String)> = Storage::get_item(LASTS).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let said = said
            .into_iter()
            .filter_map(|(k, told)| {
                let mut shown = Shown::default();
                shown.take(&told).ok()?;
                Some((k, shown))
            })
            .collect();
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
    let said: Vec<(&String, String)> = l.said.iter().filter(|(k, _)| !k.contains("\0@")).filter_map(|(k, s)| Some((k, s.told()?))).collect();
    for (name, value) in [(LASTS, serde_json::to_string(&said)), (READ, serde_json::to_string(&l.read))] {
        if let Err(full) = Storage::set_item(name, value.unwrap_or_default()) {
            log::warn!("{name} not kept: {full:?}");
        }
    }
}

/// What `bot` said last, as known (followed).
pub fn last(computer: &str, bot: &str) -> Option<Line> {
    let k = key(computer, bot);
    lasts().with(|l| l.said.get(&k).and_then(|s| s.rows.last().cloned()))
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
        let Some(line) = l.said.get(&k).and_then(|s| s.rows.last()) else { return false };
        !matches!(line.said, Said::You { .. }) && l.read.get(&k) != Some(&line.id)
    })
}

/// `bot`'s conversation, on screen, is at `rows`: the last thing said in
/// it is seen, and what it said last.
pub fn seen(computer: &str, bot: &str, rows: &[Line]) {
    let Some(line) = last_said(rows) else { return };
    let k = key(computer, bot);
    let all = lasts();
    let now = all.with_untracked(|l| (l.read.get(&k) != Some(&line.id) || l.said.get(&k).and_then(|s| s.rows.last()).map(|l| &l.id) != Some(&line.id)).then(|| {
        let mut l = l.clone();
        l.read.insert(k.clone(), line.id.clone());
        l.said.entry(k.clone()).or_default().rows = vec![shortened(line.clone())];
        l
    }));
    if let Some(now) = now {
        keep(&now);
        all.set(now);
    }
}

/// The line that runs Yonder's `feed --last` for each of `asked`, one
/// after another (each with its own answer, header to end).
fn script(yonder: &str, asked: &[Vec<String>]) -> String {
    let quoted = |a: &String| format!("'{}'", a.replace('\'', r"'\''"));
    asked.iter().map(|args| format!("{yonder} feed --last {}", args.iter().map(quoted).collect::<Vec<_>>().join(" "))).collect::<Vec<_>>().join("; ")
}

/// The answers in what the line printed, in order.
fn answers(out: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for line in out.lines() {
        if line.starts_with(r#"{"type":"header""#) {
            all.push(String::new());
        }
        if let Some(a) = all.last_mut() {
            a.push_str(line);
            a.push('\n');
        }
    }
    all
}

/// One to ask what it said last.
#[derive(Clone)]
struct Asked {
    /// A bot's name, or [`agent`].
    who: String,
    /// Its turn and its status: changed, it said something.
    state: (u64, String),
    args: Vec<String>,
}

/// The bots running, and the other agents with a row on the home page.
fn all_of(v: &herdc_engine::View) -> Vec<Asked> {
    v.terminals
        .iter()
        .filter(|t| t["state"] != "finished" && t["program"]["shell"] != true)
        .filter_map(|t| {
            let address = t["address"].as_str()?.to_owned();
            let who = match crate::bots::bot_of(t) {
                Some(bot) => bot.to_owned(),
                None if !address.contains('/') && crate::talks::lists(t) => agent(&address),
                None => return None,
            };
            let harness = crate::chat::harness_of(t)?;
            let turn = t["turn"].as_u64().unwrap_or(0);
            let mut args = vec!["--harness".to_owned(), harness.name().to_owned(), "--terminal".to_owned(), address, "--turn".to_owned(), turn.to_string()];
            if let Some(pid) = t["pid"].as_u64() {
                args.extend(["--pid".to_owned(), pid.to_string()]);
            }
            Some(Asked { who, state: (turn, t["status"].as_str().unwrap_or_default().to_owned()), args })
        })
        .collect()
}

/// Whether one that is so now, last asked `was`, is asked again.
fn due(now: &(u64, String), was: Option<&((u64, String), Instant)>) -> bool {
    was.is_none_or(|(state, at)| state != now || at.elapsed() >= if now.1 == "working" { WORKING } else { EVERY })
}

/// Keeps what they said last up to date while the home page is
/// looked at (`looked`: nothing over it, the app in front).
pub fn follow(live: Live, looked: impl Fn() -> bool + 'static) {
    let computer = live.computer.id();
    spawn(async move {
        let mut was: BTreeMap<String, ((u64, String), Instant)> = BTreeMap::new();
        let mut looking = false;
        loop {
            let now_looking = looked();
            if now_looking && !looking {
                was.clear();
            }
            looking = now_looking;
            let mut asked = if looking { live.view.with_untracked(|v| all_of(v)) } else { Vec::new() };
            asked.retain(|a| due(&a.state, was.get(&a.who)));
            let yonder = live.view.with_untracked(|v| crate::reminders::yonder_any(&v.templates));
            if !asked.is_empty()
                && let Some(yonder) = yonder
                && let Ok(there) = live.there(None)
            {
                was.extend(asked.iter().map(|a| (a.who.clone(), (a.state.clone(), Instant::now()))));
                let all = lasts();
                let with_cursors: Vec<Vec<String>> = all.with_untracked(|l| {
                    asked
                        .iter()
                        .map(|a| {
                            let mut args = a.args.clone();
                            if let Some(c) = l.said.get(&key(&computer, &a.who)).and_then(|s| s.cursor.clone()) {
                                args.extend(["--cursor".to_owned(), c]);
                            }
                            args
                        })
                        .collect()
                });
                let line = script(&yonder, &with_cursors);
                let ran = off(async move { there.run(&["sh", "-c", &line], None, TIMEOUT).await }).await;
                match ran {
                    Some(Ok(ran)) => {
                        let got = answers(&ran.out());
                        if got.len() == asked.len() {
                            let mut now = all.get_untracked();
                            let mut changed = false;
                            for (a, answer) in asked.iter().zip(got) {
                                let shown = now.said.entry(key(&computer, &a.who)).or_default();
                                match shown.take(&answer) {
                                    Ok(c) => changed |= c,
                                    Err(e) => log::debug!("{}'s last line: {e}", a.who),
                                }
                            }
                            if changed {
                                keep(&now);
                                all.set(now);
                            }
                        } else {
                            let why = String::from_utf8_lossy(&ran.stderr).lines().next().unwrap_or_default().to_owned();
                            log::warn!("last lines: {} answers for {} asked {why}", got.len(), asked.len());
                        }
                    }
                    Some(Err(e)) => log::warn!("last lines: {e}"),
                    None => {}
                }
            }
            off(tokio::time::sleep(Duration::from_millis(500))).await;
        }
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
fn plain(text: &str) -> String {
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
    fn one_is_asked_again_when_it_moved_or_after_a_while() {
        let (idle, works) = ((3, "idle".to_owned()), (3, "working".to_owned()));
        let ago = |s| Instant::now().checked_sub(Duration::from_secs(s)).unwrap();
        assert!(due(&idle, None) && due(&idle, Some(&(works.clone(), ago(0)))) && due(&idle, Some(&((2, "idle".into()), ago(0)))));
        assert!(!due(&idle, Some(&(idle.clone(), ago(5)))) && due(&idle, Some(&(idle.clone(), ago(16)))));
        assert!(!due(&works, Some(&(works.clone(), ago(1)))) && due(&works, Some(&(works.clone(), ago(5)))));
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

    #[test]
    fn each_bot_is_asked_in_one_line_and_its_answer_is_told_apart() {
        let line = script("'/tmp/example/yonder'", &[vec!["--terminal".into(), "t1".into()], vec!["--cursor".into(), "2:k:0:1:1:1::/a b/it's.jsonl".into()]]);
        assert_eq!(line, r#"'/tmp/example/yonder' feed --last '--terminal' 't1'; '/tmp/example/yonder' feed --last '--cursor' '2:k:0:1:1:1::/a b/it'\''s.jsonl'"#);
        let out = "{\"type\":\"header\",\"protocol\":1}\n{\"type\":\"unchanged\"}\n{\"type\":\"end\",\"ok\":true}\n{\"type\":\"header\",\"protocol\":1}\n{\"type\":\"end\",\"ok\":false}\n";
        let got = answers(out);
        assert_eq!(got.len(), 2);
        assert!(got[0].contains("unchanged") && got[1].contains("false"));
        assert!(answers("error: unexpected argument '--last'").is_empty());
    }
}
