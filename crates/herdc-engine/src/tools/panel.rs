//! What an agent's screen shows that its session file doesn't: what a
//! command of its own opened, a list or a page of its own ([`open`]), or
//! said back ([`came`]); what it is writing is [`super::writing`]. Read by
//! the shape of the screens of Pi 1.8, codex 0.177 and agy 1.6 (seen
//! 2026-12-27, ADR 0069).

use super::transcript::{self, Harness};
use super::There;
use std::ops::Range;

/// A rule across the screen.
pub(super) fn rule(line: &str) -> bool {
    line.trim_end().chars().count() > 3 && line.trim_end().chars().all(|c| c == '─')
}

pub(super) fn blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// agy's field: its rules, a line starting `>` under the first. (A list of
/// what works beside it, or what a command opened, is under it.)
pub(super) fn agy_field(lines: &[&str]) -> Option<(usize, usize)> {
    let mut bottom = lines.iter().rposition(|l| rule(l))?;
    loop {
        let top = lines[..bottom].iter().rposition(|l| rule(l))?;
        // One said before has a rule over it too, a shorter one.
        if lines[top + 1].starts_with('>') && lines[top].trim_end().chars().count() == lines[bottom].trim_end().chars().count() {
            return Some((top, bottom));
        }
        bottom = top;
    }
}

/// What `harness`'s screen shows above its field, without what the
/// conversation shows of it otherwise (the steps, the clock) and its tips;
/// empty when the field isn't found.
pub fn above(harness: Harness, screen: &str) -> Vec<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let (end, passed): (Option<usize>, fn(&str) -> bool) = match harness {
        Harness::Pi => return transcript::above(screen),
        Harness::Agy => (agy_field(&lines).map(|f| f.0), |l| l.starts_with("└ Tip:") || l.starts_with(['●', '○', '▸'])),
        Harness::Codex => (lines.iter().rposition(|l| l.starts_with('›')), |l| {
            let l = l.trim_start();
            l.starts_with("Working (") || l.starts_with(['└', '▸']) || l.starts_with("• Hook ")
        }),
        _ => return Vec::new(),
    };
    let end = end.unwrap_or(0);
    // Under what was said to it last, there as it was typed in (agy's
    // under a rule).
    let said = (0..end).rev().find(|&i| if harness == Harness::Agy { lines[i].starts_with("> ") && i > 0 && rule(lines[i - 1]) } else { lines[i].starts_with("› ") });
    let start = said.map_or(0, |i| i + 1 + lines[i + 1..end].iter().take_while(|l| l.starts_with("  ")).count());
    let mut out: Vec<String> = Vec::new();
    for line in lines[start..end].iter().filter(|l| !passed(l)) {
        // Its thinking summed up, after a spinner's dots.
        let line = line.trim_start_matches(|c| ('\u{2800}'..='\u{28ff}').contains(&c)).trim_end();
        if line.trim_start().starts_with("Running command") || (line.is_empty() && out.last().is_none_or(|l| l.is_empty())) {
            continue;
        }
        out.push(line.to_owned());
    }
    out.truncate(out.iter().rposition(|l| !l.is_empty()).map_or(0, |i| i + 1));
    out
}

pub(super) fn wide(c: char) -> bool {
    c >= '\u{1100}' && !('\u{2000}'..'\u{2e80}').contains(&c)
}

pub(super) fn width(line: &str) -> usize {
    line.chars().map(|c| if wide(c) { 2 } else { 1 }).sum()
}

/// The cells a list's mark (`• `, `12. `) takes at the start of `words`, 0
/// if there is none.
pub(super) fn mark(words: &str) -> usize {
    let digits = words.chars().take_while(char::is_ascii_digit).count();
    let after = if digits > 0 { words[digits..].strip_prefix('.') } else { words.strip_prefix(['•', '●', '-', '*']) };
    let Some(after) = after.filter(|l| l.starts_with(' ')) else { return 0 };
    digits + 1 + (after.len() - after.trim_start().len())
}

/// `lines` of a screen `across` cells wide, those it broke for want of
/// room whole again: a narrower or wider one breaks them where it needs to.
/// agy breaks at spaces only, and what goes on after a mark is under it. A
/// table as wide as the screen is as it was drawn.
pub fn whole(harness: Harness, lines: &[String], across: usize) -> Vec<String> {
    /// Nothing that narrow is broken to tell by.
    const TELLS: usize = 40;
    /// Cells left empty at the right edge.
    const MARGIN: usize = 2;
    let begins = |l: &str| l.len() - l.trim_start().len();
    let drawn = |l: &str| l.trim_start().starts_with(|c| ('\u{2500}'..='\u{257f}').contains(&c));
    let mut out: Vec<String> = Vec::new();
    let (mut indent, mut row) = (0, "");
    for line in lines {
        let words = line.trim();
        let first = words.chars().next();
        // As much as had to fit: a word, or one character of those written
        // without spaces.
        let next = first.map_or(0, |c| match harness {
            Harness::Agy => words.split_whitespace().next().map_or(0, width),
            _ if wide(c) => 2,
            _ => words.chars().take_while(|c| !c.is_whitespace() && !wide(*c)).count(),
        });
        let goes_on = across >= TELLS && !row.trim().is_empty() && !words.is_empty() && mark(words) == 0 && !drawn(row) && !drawn(line) && begins(line) == indent && width(row) + 1 + next > across.saturating_sub(MARGIN);
        if goes_on && let Some(last) = out.last_mut() {
            let ends = last.chars().next_back();
            let full = |c: Option<char>| c.is_some_and(|c| wide(c) && !c.is_alphanumeric());
            if !(ends.is_some_and(wide) && first.is_some_and(wide) || full(ends) || full(first)) {
                last.push(' ');
            }
            last.push_str(words);
        } else {
            // What goes on after a mark is under its words.
            indent = match mark(line.trim_start()) {
                n if n == 0 || harness == Harness::Agy => begins(line),
                n => begins(line) + n,
            };
            out.push(line.clone());
        }
        row = line;
    }
    out
}

/// Whether `line` says which key leaves what is open (`esc close`, `esc Go
/// Back`; at work it says `esc to interrupt`).
fn leaves(line: &str) -> bool {
    let line = line.to_lowercase();
    line.match_indices("esc ").any(|(i, _)| {
        let own = line[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let does = line[i + 4..].trim_start();
        own && ["close", "back", "go back", "dismiss", "skip", "exit", "cancel", "quit"].iter().any(|w| does.starts_with(w))
    })
}

/// A list's place in it (`(1/57)`, `(3/4) [user]`).
fn counted(line: &str) -> bool {
    let Some((n, _)) = line.trim_start().strip_prefix('(').and_then(|l| l.split_once(')')) else { return false };
    n.split_once('/').is_some_and(|(a, b)| [a, b].iter().all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())))
}

/// The rows of what is open over `harness`'s field (a list to choose from,
/// a page of its own), None while its field is there. `before`: the rows
/// there before it opened, if known.
pub fn open(harness: Harness, screen: &str, before: &[String]) -> Option<Range<usize>> {
    let lines: Vec<&str> = screen.lines().collect();
    let mut end = lines.iter().rposition(|l| !blank(l))? + 1;
    let start = match harness {
        // In its field's place, between its rules, its status under them.
        Harness::Pi => {
            let bottom = lines.iter().rposition(|l| rule(l))?;
            let mut top = lines[..bottom].iter().rposition(|l| rule(l))?;
            if !lines[top..bottom].iter().any(|l| counted(l) || l.to_lowercase().contains("escape/ctrl+c to cancel")) {
                return None;
            }
            // The session tree has one more under its search.
            if lines[..top].iter().rev().take(4).any(|l| l.contains("Type to search")) {
                top = lines[..top].iter().rposition(|l| rule(l))?;
            }
            end = bottom;
            top + 1
        }
        Harness::Agy | Harness::Codex => {
            // agy's status may be under the keys.
            let last: Vec<&&str> = lines.iter().rev().filter(|l| !blank(l)).take(2).collect();
            if last.iter().any(|l| l.contains("? for shortcuts")) || !last.iter().any(|l| leaves(l)) {
                return None;
            }
            let fresh = || lines.iter().position(|l| !blank(l) && !before.contains(&squeezed(l))).filter(|_| !before.is_empty());
            // codex's is at the bottom, whatever room there is left over it.
            let apart = || (0..end).rev().find(|&i| i >= 3 && lines[i - 3..i].iter().all(|l| blank(l)));
            match agy_field(&lines).filter(|_| harness == Harness::Agy) {
                Some((_, bottom)) => bottom + 1,
                // A row further up may have been drawn anew since.
                None if harness == Harness::Codex => fresh().max(apart()).unwrap_or(0),
                None => fresh().or_else(apart).unwrap_or(0),
            }
        }
        _ => return None,
    };
    let shown = |i: &usize| !blank(lines[*i]);
    Some((start..end).find(shown)?..(start..end).rfind(shown)? + 1)
}

/// The rows of a screen, to tell what comes after from ([`open`], [`came`]):
/// without their spaces, which differ after an emoji by who reads it.
pub fn rows(screen: &str) -> Vec<String> {
    screen.lines().map(squeezed).filter(|l| !l.is_empty()).collect()
}

fn squeezed(line: &str) -> String {
    line.split_whitespace().collect()
}

/// What a command said back above the field: from the first line not there
/// `before`.
pub fn came(harness: Harness, screen: &str, before: &[String]) -> Vec<String> {
    let above = above(harness, screen);
    let from = above.iter().position(|l| !blank(l) && !rule(l) && !before.contains(&squeezed(l)));
    from.map(|i| above[i..].iter().filter(|l| !rule(l)).cloned().collect()).unwrap_or_default()
}

/// Closes what is open at `terminal`, as Esc does (a search first, then
/// its list): whether the field is there again.
pub async fn close(there: &There, terminal: &str, harness: Harness) -> Result<bool, String> {
    for _ in 0..3 {
        let screen = transcript::screen(there, terminal).await?;
        if open(harness, &screen, &[]).is_none() {
            return Ok(true);
        }
        transcript::keys(there, terminal, &["esc"]).await?;
        transcript::until(there, terminal, |s| *s != *screen).await?;
    }
    Ok(open(harness, &transcript::screen(there, terminal).await?, &[]).is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "────────────────────────";

    #[test]
    fn what_agy_and_codex_are_writing_is_above_their_field() {
        let agy = |under: &str| format!("▸ Thought for 20s\n\n  I will look.\n\n● Running (ls) (ctrl+o to expand)\n⣽ Weighing the two ways\n└ Tip: Use /diff.\n{LINE}\n>\n{LINE}\n{under}esc to cancel      auto · Neon\n");
        assert_eq!(above(Harness::Agy, &agy("")), ["  I will look.", "", " Weighing the two ways"]);
        assert_eq!(above(Harness::Agy, &format!("{LINE}\n> do\n  it\n{}", agy("")))[0], "  I will look.");
        // What works beside it is under its field.
        assert_eq!(above(Harness::Agy, &agy(&format!("● Agent(scout)  6s\n{LINE}\n"))).len(), 3);
        assert_eq!(above(Harness::Agy, "$ ls\n"), Vec::<String>::new());
        let codex = "› explain it\n\n• Hook failed\n  └ not allowed\n\n• I’ll read it first.\n    ▸ Ran cat a.md\n\n• It says two\n  things\n\n\n\nWorking (9s • esc to interrupt)\n  └ Tip: /export\n\n› Ask Codex to do anything\n\n  model · ~/x\n  ? for shortcuts\n";
        assert_eq!(above(Harness::Codex, codex), ["• I’ll read it first.", "", "• It says two", "  things"]);
        assert_eq!(transcript::going(&above(Harness::Codex, codex), &["I’ll read it first.".into()]), ["• It says two", "  things"]);
    }

    #[test]
    fn lines_broken_for_want_of_room_are_whole_again() {
        let of = |l: &[&str]| l.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>();
        let said = of(&["• Rivers carry water from the hills down to", "  the sea, and with it sand", "  and stones.", "", "  let a = 1;", "    b"]);
        assert_eq!(whole(Harness::Pi, &said, 46), ["• Rivers carry water from the hills down to the sea, and with it sand", "  and stones.", "", "  let a = 1;", "    b"]);
        assert_eq!(whole(Harness::Pi, &said, 80), said);
        assert_eq!(whole(Harness::Pi, &of(&["  河流把山上的水带到海里，也带去泥沙，", "  沿途的 agent", "  都看见"]), 42), ["  河流把山上的水带到海里，也带去泥沙，沿途的 agent", "  都看见"]);
        assert_eq!(whole(Harness::Pi, &said, 0), said);
        assert_eq!(whole(Harness::Agy, &of(&["1. Rivers carry water down to", "一路带到海里去的泥沙和石头 stay", "2. Stones"]), 46), ["1. Rivers carry water down to 一路带到海里去的泥沙和石头 stay", "2. Stones"]);
        // A numbered one's under its words too.
        assert_eq!(whole(Harness::Pi, &of(&["1. Rivers carry water from the hills down to", "   the sea", "2. Stones"]), 46), ["1. Rivers carry water from the hills down to the sea", "2. Stones"]);
    }

    #[test]
    fn a_list_or_a_page_open_over_the_field_is_told_from_the_field() {
        let field = [
            (Harness::Agy, format!("  done; press esc close\n{LINE}\n>\n{LINE}\n? for shortcuts     auto · Neon\n")),
            (Harness::Agy, format!("  hi\n{LINE}\n>\n{LINE}\nesc to cancel     auto · Neon\n")),
            (Harness::Codex, "• hi\n\n› Ask Codex\n\n  model · ~/x · fix esc close\n  ← for agents · ? for shortcuts\n".into()),
            (Harness::Codex, "• hi\n\n› Ask Codex\n\n  model\n  ← for agents · esc to interrupt\n".into()),
            (Harness::Pi, format!(" (1/2) done\n{LINE}\n\n{LINE}\n~/x\n0.0%/500k (auto)\n")),
        ];
        for (h, screen) in &field {
            assert_eq!(open(*h, screen, &[]), None, "{screen}");
        }
        let shown = |h, screen: &str, before: &str| -> Option<(String, String)> {
            let lines: Vec<&str> = screen.lines().collect();
            open(h, screen, &rows(before)).map(|r| (lines[r.start].trim().to_owned(), lines[r.end - 1].trim().to_owned()))
        };
        let is = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        let model = format!("  hi\n{LINE}\n>\n{LINE}\nSwitch Model\n\n> Neon\n  Carbon\n\nesc Go Back\n");
        assert_eq!(shown(Harness::Agy, &model, ""), is("Switch Model", "esc Go Back"));
        assert_eq!(shown(Harness::Agy, "\nUsage\n\n  97%\n\n  ↑/↓ Scroll · esc Close\n          auto · Neon\n", "hi"), is("Usage", "auto · Neon"));
        let codex = "• hi\n\n\n\n\n  Select Model\n\n\n› 1. a\n  2. b\n\n  enter select · esc back\n";
        assert_eq!(shown(Harness::Codex, codex, ""), is("Select Model", "enter select · esc back"));
        assert_eq!(shown(Harness::Codex, &codex.replace("\n\n\n\n\n", "\n\n"), "• hi"), is("Select Model", "enter select · esc back"));
        // A line above it drawn anew meanwhile isn't part of it.
        assert_eq!(shown(Harness::Codex, &format!("✨  Update\n{codex}"), "✨ Update\n• ho"), is("Select Model", "enter select · esc back"));
        let pi = |inside: &str| format!(" hi\n{LINE}\n{inside}\n{LINE}\n~/x\n0.0%/500k (auto)\n");
        assert_eq!(shown(Harness::Pi, &pi("Thinking Level\n→ ✓ high\n\n  Escape/Ctrl+C to cancel"), ""), is("Thinking Level", "Escape/Ctrl+C to cancel"));
        assert_eq!(shown(Harness::Pi, &pi("Resume Session\n>\n› one\n  (1/49)"), ""), is("Resume Session", "(1/49)"));
        assert_eq!(shown(Harness::Pi, &pi(&format!("   Session Tree\n  Type to search:\n{LINE}\n\n  (3/4) [user]\n")), ""), is("Session Tree", "(3/4) [user]"));
    }

    #[test]
    fn what_a_command_said_back_is_what_was_not_there() {
        let before = rows(&format!("  hi\n{LINE}\n>\n{LINE}\n? for shortcuts\n"));
        let after = format!("  hi\n\n> /model\n  ⎿  Set to Neon\n\n{LINE}\n>\n{LINE}\n? for shortcuts\n");
        assert_eq!(came(Harness::Agy, &after, &before), ["> /model", "  ⎿  Set to Neon"]);
        assert_eq!(came(Harness::Agy, &format!("  hi\n{LINE}\n>\n{LINE}\n"), &before), Vec::<String>::new());
    }
}
