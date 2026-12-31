//! Answering what an agent asks in its terminal: options chosen, words of
//! the person's own, all its questions at once (`docs/adr/0082`). What is asked is known from
//! its session; what may be pressed, only from what its terminal shows
//! right then: not shown as expected, nothing is pressed.

use crate::live::off;
use crate::terminal::ENTER_AFTER;
use herdc_engine::Viewer;
use herdc_engine::tools::There;
use herdc_engine::tools::transcript::{self, Line, Question, Said};
use herdc_term::{Key, Mods};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

/// Words put in show within this, if they show at all.
const SHOWS: Duration = Duration::from_secs(2);

/// How often a terminal is looked at, and how long nothing on it must stay
/// nothing.
const LOOKS: Duration = Duration::from_millis(120);
const STAYS: Duration = Duration::from_millis(600);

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

/// What the person answers a question with: options of it (from 0), words
/// of their own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub chosen: BTreeSet<usize>,
    pub own: String,
}

impl Answer {
    pub fn given(&self) -> bool {
        !self.chosen.is_empty() || !self.own.trim().is_empty()
    }

    /// Its own words on the one line there is for them.
    fn line(&self) -> String {
        self.own.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// A numbered line of a list: chosen now, its number, its words.
fn numbered(line: &str) -> Option<(bool, usize, &str)> {
    let line = line.trim_start();
    let rest = line.strip_prefix(['❯', '>']).map(str::trim_start);
    let (n, words) = rest.unwrap_or(line).split_once('.')?;
    Some((rest.is_some(), n.parse().ok()?, words))
}

/// A row's box, where several may be chosen, and its words.
fn boxed(words: &str) -> (Option<bool>, &str) {
    let words = words.trim_start();
    match words.strip_prefix('[').and_then(|w| w.split_once(']')) {
        Some((mark, rest)) if mark.chars().count() == 1 => (Some(mark != " "), rest),
        _ => (None, words),
    }
}

/// What a terminal shows of what is asked.
#[derive(Clone, Debug, PartialEq)]
enum Page {
    /// Question `at`: the row its marker is on (from 0; the options, then
    /// the person's own words, then the way on where there is one), the
    /// options with their boxes ticked, and what is written there.
    One { at: usize, marker: usize, ticked: BTreeSet<usize>, onward: bool, written: String },
    /// All answered, to be sent: whether its marker is on that.
    Review { sends: bool },
}

impl Page {
    /// Whether `act`, done on it, led to `now`: what else is drawn
    /// meanwhile, under the list too, says nothing of that.
    fn led_to(&self, now: &Page, act: &Do) -> bool {
        match (self, now, act) {
            (Page::One { at, .. }, Page::One { at: to, written, .. }, Do::Write(words)) if at == to => seen_in(written, words),
            (Page::One { at, marker, ticked, .. }, Page::One { at: to, marker: on, ticked: now, .. }, _) => (at, marker, ticked) != (to, on, now),
            _ => self != now,
        }
    }
}

/// What `screen` shows of `asks`; None: none of it, or not as expected.
fn page(screen: &str, asks: &[Question]) -> Option<Page> {
    let lines: Vec<&str> = screen.lines().collect();
    // The last list on it: one before it may be in what was said.
    let first = lines.iter().rposition(|l| numbered(l).is_some_and(|(_, n, _)| n == 1))?;
    let (mut rows, mut last) = (Vec::new(), first);
    for (i, l) in lines.iter().enumerate().skip(first) {
        if let Some((marked, n, words)) = numbered(l)
            && n == rows.len() + 1
        {
            let (ticked, words) = boxed(words);
            rows.push((marked, ticked, squeezed(words)));
            last = i;
        }
    }
    if rows.len() == 2 && rows[0].2 == "Submitanswers" && rows[1].2 == "Cancel" {
        return Some(Page::Review { sends: rows[0].0 });
    }
    let on = lines[last + 1..].iter().find_map(|l| {
        let l = l.trim();
        let rest = l.strip_prefix(['❯', '>']).map(str::trim_start);
        matches!(rest.unwrap_or(l), "Submit" | "Next").then_some(rest.is_some())
    });
    let said = squeezed(screen);
    let fits = |q: &Question| {
        let boxes = rows.iter().take(q.options.len()).all(|r| r.1.is_some() == q.multi);
        boxes && !q.options.is_empty() && q.options.len() < 9 && rows.len() == q.options.len() + 1 && said.contains(&head(&q.question)) && q.options.iter().zip(&rows).all(|(o, r)| r.2.starts_with(&head(&o.label)))
    };
    let mut all = asks.iter().enumerate().filter(|(_, q)| fits(q));
    let (at, _) = all.next().filter(|_| all.next().is_none())?;
    let mut marked = rows.iter().map(|r| r.0).chain(on).enumerate().filter(|(_, m)| *m).map(|(i, _)| i);
    let marker = marked.next().filter(|_| marked.next().is_none())?;
    let ticked = rows.iter().take(asks[at].options.len()).enumerate().filter(|(_, r)| r.1 == Some(true)).map(|(i, _)| i).collect();
    Some(Page::One { at, marker, ticked, onward: on.is_some(), written: squeezed(&lines[last..].join("\n")) })
}

/// Whether what `asks` asks is on `screen`, to be answered by a press.
pub fn now(screen: &str, asks: &[Question]) -> bool {
    page(screen, asks).is_some()
}

/// The next thing to do at a terminal.
#[derive(Clone, Debug, PartialEq)]
enum Do {
    Key(String),
    Write(String),
}

/// What is done on `page` for `asks` to be answered with `answers`. A digit
/// ticks or chooses an option but in the person's own words, where it is
/// one of them; the arrows go anywhere in each harness.
fn next(page: &Page, asks: &[Question], answers: &[Answer]) -> Option<Do> {
    let key = |k: &str| Some(Do::Key(k.to_owned()));
    let Page::One { at, marker, ticked, onward, written } = page else {
        return key(if *page == (Page::Review { sends: true }) { "enter" } else { "up" });
    };
    let (q, answer) = (&asks[*at], answers.get(*at)?);
    let (own, line) = (q.options.len(), answer.line());
    if q.multi && let Some(n) = answer.chosen.symmetric_difference(ticked).next() {
        return if *marker == own { key("up") } else { key(&(n + 1).to_string()) };
    }
    if !line.is_empty() && !seen_in(written, &line) {
        return match marker.cmp(&own) {
            Ordering::Less => key("down"),
            Ordering::Greater => key("up"),
            Ordering::Equal => Some(Do::Write(line)),
        };
    }
    if q.multi {
        return key(if *onward && *marker != own + 1 { "down" } else { "enter" });
    }
    match answer.chosen.first() {
        _ if !line.is_empty() => key(if *marker == own { "enter" } else { "down" }),
        Some(_) if *marker == own => key("up"),
        Some(n) => key(&(n + 1).to_string()),
        None => None,
    }
}

/// What the terminal shows of it; nothing, only once that stays so: a
/// screen is drawn piece by piece.
async fn look(there: &There, terminal: &str, asks: &[Question]) -> Result<Option<Page>, String> {
    let put = Instant::now();
    loop {
        let page = page(&transcript::screen(there, terminal).await?, asks);
        if page.is_some() || put.elapsed() > STAYS {
            return Ok(page);
        }
        tokio::time::sleep(LOOKS).await;
    }
}

/// Whether `act` on `page` is the last there is to do: what is asked next,
/// the same again maybe, is not of this.
fn ends(page: &Page, asks: &[Question], act: &Do) -> bool {
    match page {
        Page::Review { sends } => *sends,
        Page::One { marker, .. } => matches!(act, Do::Key(k) if asks.len() == 1 && !asks[0].multi && (k == "enter" || k.parse().is_ok_and(|n: usize| n <= asks[0].options.len() && *marker < asks[0].options.len()))),
    }
}

/// The page `act` led to from `was`, within [`SHOWS`].
async fn turned(there: &There, terminal: &str, asks: &[Question], was: &Page, act: &Do) -> Result<Option<Option<Page>>, String> {
    let put = Instant::now();
    while put.elapsed() < SHOWS {
        tokio::time::sleep(LOOKS).await;
        let now = match ends(was, asks, act) {
            true => page(&transcript::screen(there, terminal).await?, asks),
            false => look(there, terminal, asks).await?,
        };
        if now.as_ref().is_none_or(|now| was.led_to(now, act)) {
            return Ok(Some(now));
        }
    }
    Ok(None)
}

/// Answers all of `asks` in its terminal, a key at a time, each only on
/// what is seen to be there; words go through `paste`. False: it stopped
/// where it no longer saw what it should, nothing sent.
pub async fn give(there: &There, paste: UnboundedSender<String>, terminal: &str, asks: &[Question], answers: &[Answer]) -> Result<bool, String> {
    let Some(mut page) = look(there, terminal, asks).await? else { return Ok(false) };
    // From the first: some may have been answered there.
    while let Page::One { at: at @ 1.., marker, .. } = page {
        let key = if marker == asks[at].options.len() { "up" } else { "left" };
        transcript::keys(there, terminal, &[key]).await?;
        match turned(there, terminal, asks, &page, &Do::Key(key.into())).await? {
            Some(Some(now)) => page = now,
            _ => return Ok(false),
        }
    }
    let most = asks.iter().map(|q| 3 * q.options.len() + 8).sum::<usize>();
    for _ in 0..most {
        let Some(act) = next(&page, asks, answers) else { return Ok(false) };
        match &act {
            Do::Key(k) => transcript::keys(there, terminal, &[k]).await?,
            Do::Write(words) => _ = paste.send(words.clone()),
        }
        match turned(there, terminal, asks, &page, &act).await? {
            Some(Some(now)) => page = now,
            // Gone after the last of them, it was sent.
            Some(None) => return Ok(matches!(page, Page::Review { .. }) || matches!(page, Page::One { at, .. } if at + 1 == asks.len())),
            None => return Ok(false),
        }
    }
    Ok(false)
}

/// Lets what is asked go unanswered. False: it is still asked.
pub async fn skip(there: &There, terminal: &str, asks: &[Question]) -> Result<bool, String> {
    // In the person's own words, the first only leaves those.
    for _ in 0..3 {
        let Some(page) = look(there, terminal, asks).await? else { return Ok(true) };
        transcript::keys(there, terminal, &["esc"]).await?;
        if turned(there, terminal, asks, &page, &Do::Key("esc".into())).await? == Some(None) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Goes to where the person's own words are written, if one of `asks`
/// shows: on an option, words are passed over and Enter chooses it.
pub async fn own(there: &There, terminal: &str, asks: &[Question]) -> Result<bool, String> {
    let Some(mut page) = look(there, terminal, asks).await? else { return Ok(false) };
    for _ in 0..10 {
        let Page::One { at, marker, .. } = page else { return Ok(false) };
        let key = match marker.cmp(&asks[at].options.len()) {
            Ordering::Equal => return Ok(true),
            Ordering::Less => "down",
            Ordering::Greater => "up",
        };
        transcript::keys(there, terminal, &[key]).await?;
        match turned(there, terminal, asks, &page, &Do::Key(key.into())).await? {
            Some(Some(now)) => page = now,
            _ => return Ok(false),
        }
    }
    Ok(false)
}

/// Whether `words` are in what is `written` (squeezed), or a long paste is.
fn seen_in(written: &str, words: &str) -> bool {
    written.contains(&head(words)) || written.contains("[paste#") || written.contains("[Pastedtext")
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

    fn question(q: &str, multi: bool, options: &[&str]) -> Question {
        Question { question: q.into(), multi, options: options.iter().map(|o| Choice { label: (*o).into(), about: String::new() }).collect(), ..Question::default() }
    }

    fn asks() -> Vec<Question> {
        vec![question("Which fruit?", false, &["Apple", "Banana", "Cherry"]), question("Which extras?", true, &["Nuts", "Honey", "Cream"])]
    }

    fn answer(chosen: &[usize], own: &str) -> Answer {
        Answer { chosen: chosen.iter().copied().collect(), own: own.into() }
    }

    fn one(at: usize, marker: usize, ticked: &[usize], onward: bool) -> Page {
        Page::One { at, marker, ticked: ticked.iter().copied().collect(), onward, written: String::new() }
    }

    /// [`page`], but for what is written.
    fn seen_page(screen: &str, asks: &[Question]) -> Option<Page> {
        page(screen, asks).map(|p| match p {
            Page::One { at, marker, ticked, onward, .. } => Page::One { at, marker, ticked, onward, written: String::new() },
            p => p,
        })
    }

    /// Pi 1.8.0 with rpiv-ask-user-question 2.16.0, agy 1.6.7, Claude Code
    /// 2.1.358: as on their screens, 2027-01-01.
    const PI: &str = " Ask Fruit · Extras\n──────\n ←  □ Fruit   □ Extras   ✓ Submit  →\n Which fruit?\n❯ 1. Apple\n     A red one\n  2. Banana\n     A long one\n  3. Cherry\n     A small one\n  4. Type something.\n──────\n Enter to select · ↑/↓ to navigate · n to add notes\n";
    const PI_SEVERAL: &str = " ←  ■ Fruit   ■ Extras   ✓ Submit  →\n Which extras?\n  1. [✔] Nuts\n  Crunchy\n  2. [ ] Honey\n  Sweet\n  3. [✔] Cream\n  Rich\n❯ 4. [✔] salt \n  Submit\n──────\n Enter to select\n";
    const PI_REVIEW: &str = " Review your answers\n  ● Fruit\n    → Banana\n  ● Extras\n    → Nuts, Cream, salt\n──────\n Ready to submit your answers?\n❯ 1. Submit answers\n  2. Cancel\n Enter to select\n";
    const AGY: &str = "? Which fruit?\n? Which extras?\nQuestion\n──────\nQuestion 1/2: Which fruit?\n> 1. Apple (A red one)\n  2. Banana (A long one)\n  3. Cherry (A small one)\n  4. Write-in...\n  ↑/↓ navigate · → next · enter select · esc skip\n";
    const AGY_SEVERAL: &str = "? Which fruit?\n? Which extras?\nQuestion\n──────\nQuestion 2/2: Which extras?\n  1. [x] Nuts (Crunchy)\n  2. [ ] Honey (Sweet)\n  3. [x] Cream (Rich)\n> 4. Write-in...\n  Your answer:\n  salt\n  enter submit all · esc back\n";
    const CLAUDE: &str = "  Ask  Fruit ✔   Extras   Submit\n  Which extras?\n    1. [✔] Nuts\n           Crunchy\n    2. [ ] Honey\n           Sweet\n    3. [ ] Cream\n           Rich\n    4. [ ] Type something else\n  ❯    Next\n  ↑/↓ to navigate\n";

    #[test]
    fn what_is_asked_is_what_the_screen_shows() {
        let asks = asks();
        assert_eq!(seen_page(PI, &asks), Some(one(0, 0, &[], false)));
        assert_eq!(seen_page(AGY, &asks), Some(one(0, 0, &[], false)));
        assert_eq!(seen_page(PI_SEVERAL, &asks), Some(one(1, 3, &[0, 2], true)));
        assert_eq!(seen_page(AGY_SEVERAL, &asks), Some(one(1, 3, &[0, 2], false)));
        assert_eq!(seen_page(CLAUDE, &asks), Some(one(1, 4, &[0], true)));
        assert_eq!(page(PI_REVIEW, &asks), Some(Page::Review { sends: true }));
        // A list in what was said before.
        assert_eq!(seen_page(&format!("1. Red\n2. Blue\n{AGY}"), &asks), Some(one(0, 0, &[], false)));
        // Others: other options, one hidden, several to choose or not, its
        // marker nowhere, not told apart, answered.
        let fruit = &asks[..1];
        assert_eq!(page(PI, &[question("Which fruit?", false, &["Apple", "Pear", "Cherry"])]), None);
        assert_eq!(page(&AGY.replace("  3. Cherry (A small one)\n", ""), fruit), None);
        assert_eq!(page(PI, &[Question { multi: true, ..fruit[0].clone() }]), None);
        assert_eq!(page(&PI.replace('❯', " "), fruit), None);
        assert_eq!(page(PI, &[fruit[0].clone(), fruit[0].clone()]), None);
        assert_eq!(page("? Which fruit?\n> Banana\n>\n", fruit), None);
    }

    /// Each step leads to the next, whatever was ticked there before.
    #[test]
    fn each_key_is_for_what_is_seen_to_be_there() {
        let asks = asks();
        let does = |screen: &str, of: [Answer; 2]| next(&page(screen, &asks).unwrap(), &asks, &of).unwrap();
        let key = |k: &str| Do::Key(k.into());
        let both = || [answer(&[1], ""), answer(&[0, 2], "salt")];
        assert_eq!((does(PI, both()), does(AGY, both())), (key("2"), key("2")));
        // Words of one's own, on the row for them.
        assert_eq!(does(PI, [answer(&[], "mango"), answer(&[], "")]), key("down"));
        assert_eq!(does(&PI.replace('❯', " ").replace("  4.", "❯ 4."), [answer(&[], "ripe\nmango"), answer(&[], "")]), Do::Write("ripe mango".into()));
        assert_eq!(does(&PI.replace('❯', " ").replace("  4. Type something.", "❯ 4. mango"), [answer(&[], "mango"), answer(&[], "")]), key("enter"));
        // On that row a digit would be one of them.
        assert_eq!(does(&PI.replace('❯', " ").replace("  4.", "❯ 4."), both()), key("up"));
        // Several: what isn't as wanted, then the words, then on.
        assert_eq!(does(CLAUDE, both()), key("3"));
        assert_eq!(does(&CLAUDE.replace("3. [ ]", "3. [✔]"), both()), key("up"));
        assert_eq!(does(&CLAUDE.replace("3. [ ]", "3. [✔]"), [answer(&[1], ""), answer(&[0, 2], "")]), key("enter"));
        assert_eq!(does(PI_SEVERAL, [answer(&[1], ""), answer(&[0], "salt")]), key("up"));
        assert_eq!((does(PI_SEVERAL, both()), does(AGY_SEVERAL, both())), (key("down"), key("enter")));
        assert_eq!(does(PI_REVIEW, both()), key("enter"));
        assert_eq!(does(&PI_REVIEW.replace("❯ 1.", "  1.").replace("  2. C", "❯ 2. C"), both()), key("up"));
    }

    /// A key is not pressed again for something drawn under the list.
    #[test]
    fn what_else_is_drawn_leads_nowhere() {
        let asks = asks();
        let (was, digit) = (page(PI, &asks).unwrap(), Do::Key("2".into()));
        assert!(!was.led_to(&page(&format!("{PI}\n3 updates\n"), &asks).unwrap(), &digit));
        assert!(was.led_to(&page(PI_SEVERAL, &asks).unwrap(), &digit));
        let salt = Do::Write("salt".into());
        let several = page(PI_SEVERAL, &asks).unwrap();
        let empty = page(&PI_SEVERAL.replace("salt", "Type something."), &asks).unwrap();
        assert!(empty.led_to(&several, &salt) && !several.led_to(&empty, &salt));
    }

    #[test]
    fn the_last_key_is_known_as_such() {
        let (asks, key) = (asks(), |k: &str| Do::Key(k.into()));
        let (fruit, first) = (&asks[..1], page(PI, &asks).unwrap());
        assert!(ends(&first, fruit, &key("2")) && ends(&first, fruit, &key("enter")) && ends(&Page::Review { sends: true }, &asks, &key("enter")));
        assert!(!ends(&first, fruit, &key("down")) && !ends(&first, &asks, &key("2")) && !ends(&Page::Review { sends: false }, &asks, &key("up")));
    }

    #[test]
    fn a_long_option_on_two_lines_is_told_by_how_it_begins() {
        let q = question("确认处理范围？", false, &["(Recommended) 全部仓库都设为 private（知悉会清空 Star）", "先查看再决定"]);
        let screen = "Question 1/2: 确认处理范围？\n> 1. (Recommended) 全部仓库都设为\n     private（知悉会清空 Star）\n  2. 先查看再决定\n  3. Write-in...\n";
        assert_eq!(seen_page(screen, &[q]), Some(one(0, 0, &[], false)));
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
