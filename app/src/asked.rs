//! Answering what an agent asks in its terminal: an option pressed, or
//! words of the person's own (`docs/adr/0058`). What is asked is known from
//! its session; what may be pressed, only from what its terminal shows
//! right then: not shown as expected, nothing is pressed.

use crate::live::off;
use crate::terminal::ENTER_AFTER;
use herdc_engine::Viewer;
use herdc_engine::tools::There;
use herdc_engine::tools::transcript::{self, Line, Question, Said};
use herdc_term::{Key, Mods};
use std::time::{Duration, Instant};

/// Words put in show within this, if they show at all.
const SHOWS: Duration = Duration::from_secs(2);

/// An option, a question and words written are told by this much of them:
/// the rest may be on the next line.
const TOLD_BY: usize = 10;

/// What the agent asks now, as its session says: its last call, not
/// answered.
pub fn asks(lines: &[Line]) -> Vec<Question> {
    match lines.last().map(|l| &l.said) {
        Some(Said::Tools(calls)) => calls.last().filter(|c| c.result.is_none()).map(|c| c.asks.clone()).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Without its spaces and line ends: wrapped or not, the same.
fn squeezed(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn head(s: &str) -> String {
    squeezed(s).chars().take(TOLD_BY).collect()
}

/// A numbered line of a list: chosen now, its number, its words.
fn numbered(line: &str) -> Option<(bool, usize, &str)> {
    let line = line.trim_start();
    let rest = line.strip_prefix(['❯', '>']).map(str::trim_start);
    let (n, words) = rest.unwrap_or(line).split_once('.')?;
    Some((rest.is_some(), n.parse().ok()?, words))
}

/// The question of `asks` that `screen` shows, one answer to choose, and
/// the number its marker is at (one past its options: the person's own
/// words).
fn shown(screen: &str, asks: &[Question]) -> Option<(usize, usize)> {
    let lines: Vec<&str> = screen.lines().collect();
    // The last list on it: one before it may be in what was said.
    let first = lines.iter().rposition(|l| numbered(l).is_some_and(|(_, n, _)| n == 1))?;
    let mut rows = Vec::new();
    for (marked, n, words) in lines[first..].iter().filter_map(|l| numbered(l)) {
        if n == rows.len() + 1 {
            rows.push((marked, squeezed(words)));
        }
    }
    let said = squeezed(screen);
    let fits = |q: &Question| !q.multi && !q.options.is_empty() && q.options.len() < 9 && rows.len() == q.options.len() + 1 && said.contains(&head(&q.question)) && q.options.iter().zip(&rows).all(|(o, (_, words))| words.starts_with(&head(&o.label)));
    let mut all = asks.iter().enumerate().filter(|(_, q)| fits(q));
    let (at, _) = all.next().filter(|_| all.next().is_none())?;
    let mut marked = rows.iter().enumerate().filter(|(_, r)| r.0).map(|(i, _)| i + 1);
    Some((at, marked.next().filter(|_| marked.next().is_none())?))
}

/// The question to show with its answers to press: the one on `screen`.
pub fn now(screen: &str, asks: &[Question]) -> Option<usize> {
    shown(screen, asks).map(|(at, _)| at)
}

/// Chooses option `n` (from 1) of question `at`. False: nothing pressed,
/// or it is still asked.
pub async fn choose(there: &There, terminal: &str, asks: &[Question], at: usize, n: usize) -> Result<bool, String> {
    let screen = transcript::screen(there, terminal).await?;
    // On the person's own words, a digit would be one of them.
    if !shown(&screen, asks).is_some_and(|(q, marker)| q == at && marker <= asks[at].options.len()) {
        return Ok(false);
    }
    transcript::keys(there, terminal, &[&n.to_string()]).await?;
    Ok(transcript::until(there, terminal, |s| now(s, asks) != Some(at)).await?.is_some())
}

/// Goes to where the person's own words are written, if one of `asks`
/// shows: on an option, words are passed over and Enter chooses it.
pub async fn own(there: &There, terminal: &str, asks: &[Question]) -> Result<bool, String> {
    let Some((at, marker)) = shown(&transcript::screen(there, terminal).await?, asks) else { return Ok(false) };
    let own = asks[at].options.len() + 1;
    if marker == own {
        return Ok(true);
    }
    transcript::keys(there, terminal, &[&own.to_string()]).await?;
    Ok(transcript::until(there, terminal, |s| shown(s, asks) == Some((at, own))).await?.is_some())
}

/// How often `words` show on `screen`: by how they begin or end (a field
/// scrolls), or folded into a mark, as harnesses fold a long paste.
fn seen(screen: &str, words: &str) -> usize {
    let (screen, words) = (squeezed(screen), squeezed(words));
    let tail: String = words.chars().skip(words.chars().count().saturating_sub(TOLD_BY)).collect();
    [head(&words), tail, "[paste#".into(), "[Pastedtext".into()].iter().filter(|t| !t.is_empty()).map(|t| screen.matches(t.as_str()).count()).sum()
}

/// Puts `words` in the terminal of `viewer` and presses Enter once they
/// show there: a program waiting for a choice passes them over, and Enter
/// would choose for the person. False: they don't show, Enter not pressed.
pub async fn write(viewer: &Viewer, words: &str, asking: impl Fn() -> bool) -> bool {
    let before = seen(&viewer.snapshot().text(), words);
    viewer.paste(words);
    let put = Instant::now();
    while put.elapsed() < SHOWS {
        off(tokio::time::sleep(ENTER_AFTER)).await;
        if seen(&viewer.snapshot().text(), words) > before {
            viewer.key(Key::Enter, Mods::NONE);
            return true;
        }
    }
    // One key was an answer (`y`): it asks no more.
    !asking()
}

#[cfg(test)]
mod tests {
    use super::*;
    use herdc_engine::tools::transcript::Choice;

    fn question(q: &str, options: &[&str]) -> Question {
        Question { question: q.into(), multi: false, options: options.iter().map(|o| Choice { label: (*o).into(), about: String::new() }).collect() }
    }

    /// Pi 1.8.0 with rpiv-ask-user-question 2.16.0, agy 1.6.2: as on their
    /// screens, 2026-12-22.
    const PI: &str = " Ask Fruit\n──────\n  Fruit\n Which fruit?\n❯ 1. Apple\n     Choose Apple.\n  2. Banana\n     Choose Banana.\n  3. Cherry\n     Choose Cherry.\n  4. Type something.\n──────\n Enter to select · ↑/↓ to navigate · n to add notes\n";
    const AGY: &str = "? Which fruit?\nQuestion\n──────\nQuestion 1/1: Which fruit?\n> 1. Apple\n  2. Banana\n  3. Cherry\n  4. Write-in...\n  ↑/↓ Navigate · enter Select · esc Skip\n";
    const AGY_OWN: &str = "Question 1/1: Which fruit?\n  1. Apple\n  2. Banana\n  3. Cherry\n> 4. Write-in...\n  Your answer:\n  enter Submit · esc Back\n";

    #[test]
    fn what_is_asked_is_what_the_screen_shows() {
        let fruit = question("Which fruit?", &["Apple", "Banana", "Cherry"]);
        let one = std::slice::from_ref(&fruit);
        assert_eq!((shown(PI, one), shown(AGY, one), shown(AGY_OWN, one)), (Some((0, 1)), Some((0, 1)), Some((0, 4))));
        // The second of two; a list in what was said before.
        let two = [question("Which color?", &["Red", "Blue"]), fruit.clone()];
        assert_eq!(shown(&format!("1. Red\n2. Blue\n{AGY}"), &two), Some((1, 1)));
        // Others: other options, one hidden, several to choose, its marker
        // nowhere, not told apart, answered.
        assert_eq!(shown(PI, &[question("Which fruit?", &["Apple", "Pear", "Cherry"])]), None);
        assert_eq!(shown(&AGY.replace("  3. Cherry\n", ""), one), None);
        assert_eq!(shown(PI, &[Question { multi: true, ..fruit.clone() }]), None);
        assert_eq!(shown(&PI.replace('❯', " "), one), None);
        assert_eq!(shown(PI, &[fruit.clone(), fruit.clone()]), None);
        assert_eq!(shown("? Which fruit?\n> Banana\n>\n", one), None);
    }

    #[test]
    fn a_long_option_on_two_lines_is_told_by_how_it_begins() {
        let q = question("确认处理范围？", &["(Recommended) 全部仓库都设为 private（知悉会清空 Star）", "先查看再决定"]);
        let screen = "Question 1/2: 确认处理范围？\n> 1. (Recommended) 全部仓库都设为\n     private（知悉会清空 Star）\n  2. 先查看再决定\n  3. Write-in...\n";
        assert_eq!(shown(screen, &[q]), Some((0, 1)));
    }

    #[test]
    fn words_put_in_show_or_were_passed_over() {
        assert_eq!(seen(PI, "mango 芒果"), 0);
        assert!(seen("❯ 4. mango 芒果 \n", "mango 芒果") > 0);
        // On screen already: once more is it.
        assert!(seen("> yes\n  no\nyes\n", "yes") > seen("> yes\n  no\n", "yes"));
        assert!(seen("a long answer that goes\n on", "a long answer that goes on and on") > 0, "its start");
        assert!(seen("[paste #1 +12 lines]", "many\nlines") > 0);
    }
}
