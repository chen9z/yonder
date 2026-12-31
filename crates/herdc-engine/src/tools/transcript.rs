//! What is done to an agent from its conversation (read and told on the
//! computer: `herdc_transcript::feed`, `yonder feed`): a message sent, a
//! picture put beside it, Pi gone back to before one of the person's
//! messages ([`rewind`]), Pi's screen read.

use super::There;
use serde_json::json;
use std::time::{Duration, Instant};

pub use herdc_transcript::*;

/// What Pi's status line (its last, under the field) says: how full its
/// context is (`45.8%/400k`; None: not known yet), the model, how hard
/// it thinks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Footer {
    pub used: Option<f32>,
    pub window: String,
    pub model: String,
    pub thinking: Option<String>,
}

/// Pi's status line, off its screen: the line with `<used>%/<window>`
/// (`?/<window>` before it knows), the model right of it (without its
/// provider's path), `• <level>` after. Pi puts at least two spaces
/// before the model, and cut short to fit, exactly two: the model is read
/// only past three, else it is empty (not known).
pub fn footer(screen: &str) -> Option<Footer> {
    // `45.8%/400k`: (Some(45.8), "400k"); `?/1.0M`: (None, "1.0M").
    let context = |w: &str| {
        let (used, window) = w.split_once('/')?;
        let sized = window.ends_with(['k', 'M']) && window[..window.len() - 1].parse::<f32>().is_ok();
        let used = if used == "?" { None } else { Some(used.strip_suffix('%')?.parse::<f32>().ok()?) };
        sized.then(|| (used, window.to_owned()))
    };
    let (line, (used, window)) = screen.lines().rev().find_map(|l| Some((l, l.split_whitespace().find_map(context)?)))?;
    let right = line.rsplit("   ").map(str::trim).find(|s| !s.is_empty() && !s.split_whitespace().any(|w| context(w).is_some())).unwrap_or_default();
    let (model, thinking) = match right.split_once(" • ") {
        Some((m, t)) => (m.trim(), Some(t.trim().to_owned()).filter(|t| !t.is_empty())),
        None => (right, None),
    };
    // Which provider's it is, said before a name several have.
    let model = model.strip_prefix('(').and_then(|m| m.split_once(") ")).map_or(model, |(_, m)| m.trim());
    Some(Footer {
        used,
        window,
        model: model.rsplit('/').next().unwrap_or(model).to_owned(),
        thinking,
    })
}

/// What Pi's screen shows above its field. Empty when the field isn't
/// found: its bottom the last rule (`────`), its top the line starting
/// with one above it (working, `── ⠼ Working ──`, the rule with its word
/// in it).
pub fn above(screen: &str) -> Vec<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let rule = |l: &str| l.starts_with('─') && l.trim_end().chars().all(|c| c == '─');
    let Some(bottom) = (0..lines.len()).rev().find(|&i| rule(lines[i])) else { return Vec::new() };
    let Some(top) = (0..bottom).rev().find(|&i| lines[i].starts_with('─')) else { return Vec::new() };
    // Above the field: blank lines (and other rules).
    let mut end = top;
    while end > 0 && (lines[end - 1].trim().is_empty() || lines[end - 1].starts_with('─')) {
        end -= 1;
    }
    lines[..end].iter().map(|l| l.trim_end().to_owned()).collect()
}

/// The turn going on as the lines [`above`] Pi's field show it, before its
/// session file does (Pi writes a message there once it is whole): those
/// under all that was `said` already.
pub fn going(above: &[String], said: &[String]) -> Vec<String> {
    let from = said.iter().filter_map(|s| ends_at(above, s)).max().map_or(0, |i| i + 1);
    above[from..].iter().skip_while(|l| l.is_empty()).cloned().collect()
}

/// The lowest of `lines` that `said` ends at: its last line, there in as
/// many as it was wrapped to (its beginning maybe gone over the top).
/// Letters and digits only: Markdown is drawn without its marks.
fn ends_at(lines: &[String], said: &str) -> Option<usize> {
    let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    // Enough to know a line by, its beginning not there.
    const KNOWN_BY: usize = 8;
    let last = said.lines().rev().map(bare).find(|l| !l.is_empty())?;
    let lines: Vec<String> = lines.iter().map(|l| bare(l)).collect();
    (0..lines.len()).rev().filter(|&i| !lines[i].is_empty()).find(|&i| {
        let mut left = last.as_str();
        for line in lines[..=i].iter().rev() {
            match left.strip_suffix(line.as_str()) {
                Some("") => return true,
                Some(rest) => left = rest,
                None => return false,
            }
        }
        last[left.len()..].chars().count() >= KNOWN_BY
    })
}

/// Stops the agent at `terminal` (Esc, as the core's interrupt presses
/// it): what came of it (`stopped`, `still_working`, ...).
pub async fn interrupt(there: &There, terminal: &str) -> Result<String, String> {
    let got = there.core.call_timeout("terminal.interrupt", json!({ "terminal": terminal, "timeout": 5 }), Duration::from_secs(20)).await.map_err(|e| e.to_string())?;
    Ok(got["outcome"].as_str().unwrap_or_default().to_owned())
}

/// Puts a file (a picture) beside the agent at `terminal`, on its
/// machine: where it landed, for the message to say.
pub async fn put(there: &There, terminal: &str, name: &str, bytes: &[u8]) -> Result<String, String> {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let got = there.core.call_timeout("terminal.put", json!({ "terminal": terminal, "name": name, "data": data }), Duration::from_secs(120)).await.map_err(|e| e.to_string())?;
    got["path"].as_str().map(str::to_owned).ok_or_else(|| "terminal.put: no path".to_owned())
}

/// Why a message didn't go in: surely (the first three), or perhaps.
#[derive(Clone, Debug, PartialEq)]
pub enum NotSent {
    /// The line was down: nothing was asked.
    NoLine,
    /// It waits for an answer in its terminal.
    Blocked,
    /// The core said no before typing.
    Refused(String),
    /// It may be in.
    Unsure(String),
}

/// Error kinds of `terminal.send` raised before anything is typed
/// (`yonder-core`'s `hc.rs` has how each was checked).
const REFUSED_BEFORE_TYPING: [&str; 4] = ["not_found", "machine_unknown", "invalid_params", "status_mismatch"];

/// Says `text` to the agent at `terminal` as `hc send` does: pasted,
/// then Enter, once nobody is typing to it.
pub async fn send(there: &There, terminal: &str, text: &str) -> Result<(), NotSent> {
    if there.core.is_closed() {
        return Err(NotSent::NoLine);
    }
    there.core.call_timeout("terminal.send", json!({ "terminal": terminal, "text": text }), Duration::from_secs(90)).await.map(|_| ()).map_err(|e| match &e {
        herdc_wire::Error::Rpc { kind: Some(kind), .. } if kind == "blocked" => NotSent::Blocked,
        herdc_wire::Error::Rpc { kind: Some(kind), .. } if REFUSED_BEFORE_TYPING.contains(&kind.as_str()) => NotSent::Refused(e.to_string()),
        _ => NotSent::Unsure(e.to_string()),
    })
}

/// How long Pi is given to show what a key did.
const SHOWN: Duration = Duration::from_secs(4);

/// Pi takes a second Ctrl+C within this as "quit".
const TWICE: Duration = Duration::from_millis(500);

/// Why going back didn't happen: nothing changed in Pi, or it went back
/// and the words weren't sent after (its field emptied again).
#[derive(Clone, Debug, PartialEq)]
pub enum Rewound {
    Unchanged(String),
    Moved(String),
}

/// Goes back in the session of the Pi at `terminal` to just before one
/// of the person's messages, `said`, with `later` of theirs after it on
/// the branch shown. Done by its keys as a person would: its field
/// emptied (and seen empty: nothing else open), `/tree`, its own messages
/// only, up to that one, no summary; the screen read at each step, and
/// nothing chosen unless it shows the message. Its field is left empty
/// for the words written instead, whatever came of it.
pub async fn rewind(there: &There, terminal: &str, said: &str, later: usize) -> Result<(), Rewound> {
    let unchanged = |why: String| Rewound::Unchanged(why);
    let emptied = Instant::now();
    keys(there, terminal, &["ctrl+c"]).await.map_err(unchanged)?;
    let free = |s: &str| tree(s).is_none() && !s.contains("Summarize branch?") && editor(s).is_some_and(|e| e.is_empty());
    until(there, terminal, free).await.map_err(unchanged)?.ok_or_else(|| unchanged("Something is open in its terminal; nothing changed.".into()))?;
    keys(there, terminal, &["/", "t", "r", "e", "e", "enter"]).await.map_err(unchanged)?;
    let went = choose(there, terminal, said, later).await;
    let moved = match went {
        Ok(()) => None,
        Err((entered, why)) => {
            // Out of the tree (and its question): nothing chosen, then.
            let mut out = false;
            for _ in 0..3 {
                match screen(there, terminal).await {
                    Ok(s) if tree(&s).is_some() || s.contains("Summarize branch?") => {
                        keys(there, terminal, &["esc"]).await.map_err(unchanged)?;
                        out = true;
                    }
                    _ => break,
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            if !entered || out {
                return Err(Rewound::Unchanged(why));
            }
            Some(why)
        }
    };
    // The message, put back in its field: out again, for the new words.
    tokio::time::sleep((TWICE + Duration::from_millis(200)).saturating_sub(emptied.elapsed())).await;
    let cleared = async {
        keys(there, terminal, &["ctrl+c"]).await?;
        until(there, terminal, |s| editor(s).is_some_and(|e| e.is_empty())).await?.ok_or_else(|| "Its field didn't empty.".to_owned())
    };
    match (moved, cleared.await) {
        (None, Ok(_)) => Ok(()),
        (Some(why), _) | (None, Err(why)) => Err(Rewound::Moved(why)),
    }
}

/// In the tree: the person's messages only, up to `said`, chosen,
/// without a summary of what is left. Failing, whether its Enter went.
async fn choose(there: &There, terminal: &str, said: &str, later: usize) -> Result<(), (bool, String)> {
    let before = |why: String| (false, why);
    let after = |why: String| (true, why);
    until(there, terminal, |s| tree(s).is_some()).await.map_err(before)?.ok_or_else(|| before("Its session tree didn't open.".into()))?;
    let only = |s: &str| tree(s).is_some_and(|c| c.contains("[user]"));
    // Ctrl+U turns "theirs only" on and off: on, once.
    if !screen(there, terminal).await.is_ok_and(|s| only(&s)) {
        keys(there, terminal, &["ctrl+u"]).await.map_err(before)?;
        if until(there, terminal, only).await.map_err(before)?.is_none() {
            keys(there, terminal, &["ctrl+u"]).await.map_err(before)?;
            until(there, terminal, only).await.map_err(before)?.ok_or_else(|| before("Its tree didn't show only your messages.".into()))?;
        }
    }
    if later > 0 {
        keys(there, terminal, &vec!["up"; later]).await.map_err(before)?;
    }
    until(there, terminal, |s| chosen(s).is_some_and(|r| is(r, said))).await.map_err(before)?.ok_or_else(|| before("That message isn't where it was in its tree; nothing changed.".into()))?;
    keys(there, terminal, &["enter"]).await.map_err(after)?;
    // Back there, the message in its field (which was emptied for it); a
    // long one shows its end there: Pi's word for it, then.
    let back = |s: &str| tree(s).is_none() && !s.contains("Summarize branch?") && editor(s).is_some_and(|e| starts(&e, said));
    let asked = until(there, terminal, |s| s.contains("Summarize branch?") || back(s)).await.map_err(after)?.ok_or_else(|| after("It didn't go back.".into()))?;
    if asked.contains("Summarize branch?") {
        if !asked.lines().any(|l| l.contains("→ No summary")) {
            return Err(after("It asked about a summary in a way not known.".into()));
        }
        keys(there, terminal, &["enter"]).await.map_err(after)?;
        let done = |s: &str| back(s) || (tree(s).is_none() && !s.contains("Summarize branch?") && s.contains("Navigated to selected point"));
        until(there, terminal, done).await.map_err(after)?.ok_or_else(|| after("It didn't go back.".into()))?;
    }
    Ok(())
}

pub async fn keys(there: &There, terminal: &str, keys: &[&str]) -> Result<(), String> {
    there.core.call_timeout("terminal.keys", json!({ "terminal": terminal, "keys": keys }), Duration::from_secs(30)).await.map(|_| ()).map_err(|e| e.to_string())
}

/// What the terminal shows now (its [`footer`], what is [`going`]).
pub async fn screen(there: &There, terminal: &str) -> Result<String, String> {
    let got = there.core.call_timeout("terminal.read", json!({ "terminal": terminal }), Duration::from_secs(15)).await.map_err(|e| e.to_string())?;
    Ok(got["text"].as_str().unwrap_or_default().to_owned())
}

/// The screen once it shows `what`, read again until [`SHOWN`] passed.
pub async fn until(there: &There, terminal: &str, what: impl Fn(&str) -> bool) -> Result<Option<String>, String> {
    let end = Instant::now() + SHOWN;
    loop {
        let s = screen(there, terminal).await?;
        if what(&s) {
            return Ok(Some(s));
        }
        if Instant::now() > end {
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// Pi's tree, open: what its count (`(3/4) [user]`) says after itself.
fn tree(screen: &str) -> Option<&str> {
    let lines: Vec<&str> = screen.lines().collect();
    count_at(&lines).and_then(|i| counted(lines[i]))
}

/// Where the tree's count is: a `(i/n)` line with a rule next under it,
/// its search above (not words of the conversation that look so).
fn count_at(lines: &[&str]) -> Option<usize> {
    let ruled = |i: usize| lines[i + 1..].iter().find(|l| !l.trim().is_empty()).is_some_and(|l| rule(l));
    let at = (0..lines.len()).rev().find(|&i| counted(lines[i]).is_some() && ruled(i))?;
    lines[..at].iter().any(|l| l.contains("Type to search")).then_some(at)
}

/// A line's count (`(3/4) [user]`): what it says after itself.
fn counted(line: &str) -> Option<&str> {
    let (count, rest) = line.trim_start().strip_prefix('(')?.split_once(')')?;
    let (at, of) = count.split_once('/')?;
    (!at.is_empty() && !of.is_empty() && count.chars().all(|c| c.is_ascii_digit() || c == '/')).then(|| rest.trim())
}

/// A rule across the screen.
fn rule(line: &str) -> bool {
    line.chars().count() > 3 && line.chars().all(|c| c == '─')
}

/// The row of the tree chosen (`› `), above its count.
fn chosen(screen: &str) -> Option<&str> {
    let lines: Vec<&str> = screen.lines().collect();
    let count = count_at(&lines)?;
    lines[..count].iter().rev().find(|l| l.starts_with('›')).copied()
}

/// Whether a row of the tree is the person's message `said`, on the
/// branch shown (`•`): as much of it as the row shows.
fn is(row: &str, said: &str) -> bool {
    row.split_once("user: ").is_some_and(|(before, shown)| before.contains('•') && starts(shown.trim_end_matches('…'), said))
}

/// Whether `shown` is `said`, spaces and lines aside (a field wraps
/// words, Chinese anywhere), or how it starts (cut where the screen
/// ends): at least its first few letters, and not longer.
fn starts(shown: &str, said: &str) -> bool {
    let flat = |s: &str| s.split_whitespace().collect::<String>();
    let (shown, said) = (flat(shown), flat(said));
    let (n, of) = (shown.chars().count(), said.chars().count());
    n > 0 && n <= of && n >= of.min(6) && said.starts_with(&shown)
}

/// What Pi's field holds: the lines between the last two rules across
/// the screen.
fn editor(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let last = lines.iter().rposition(|l| rule(l))?;
    let first = lines[..last].iter().rposition(|l| rule(l))?;
    Some(lines[first + 1..last].iter().map(|l| l.trim()).collect::<Vec<_>>().join("\n").trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pi_s_status_line_says_its_context_model_and_thinking() {
        let screen = "  hi\n────\n\n────\n~/workspace/nova (main)\n↑230 ↓75k R11M W2.2M CH99.8% $21.260 45.8%/400k (auto)   remote-magpie/claude/claude-opus-5-5 • medium\n";
        assert_eq!(footer(screen), Some(Footer { used: Some(45.8), window: "400k".into(), model: "claude-opus-5-5".into(), thinking: Some("medium".into()) }));
        let fresh = "~/x\n?/1.0M   gpt-6-sol\n";
        assert_eq!(footer(fresh), Some(Footer { used: None, window: "1.0M".into(), model: "gpt-6-sol".into(), thinking: None }));
        assert_eq!(footer("0.0%/500k (auto)      (openai) gpt-6-sol • high").unwrap().model, "gpt-6-sol");
        assert_eq!(footer("$ ls\nREADME.md\n"), None);
        // Too narrow for it (a terminal fitted to a phone): cut short after
        // two spaces, the model not known; the context still is.
        let cut = "~/x\n↑76 ↓9.0k R1.2M W352k CH0.0% $2.191 14.1%/400k (auto)  remot\n";
        assert_eq!(footer(cut), Some(Footer { used: Some(14.1), window: "400k".into(), model: String::new(), thinking: None }));
    }

    #[test]
    fn pi_s_turn_going_on_is_the_last_lines_above_its_field() {
        // As a working Pi's screen is (its field's top the Working rule).
        let screen = "\n you\n\n Let me look at the logs first.\n\n $ tail -3 /tmp/example/log\n\n one\n two\n\n Elapsed 1.2s\n\n\n── ⠼ Working ──────────\n\n──────────────────────\n~/workspace/nova (main)\n↑2.6k ↓1.1M 12.0%/400k (auto)\n";
        assert_eq!(going(&above(screen), &["you".into()]), [" Let me look at the logs first.", "", " $ tail -3 /tmp/example/log", "", " one", " two", "", " Elapsed 1.2s"]);
        // A draft in the field: still above it.
        let draft = " Thinking it over\n──────\n half a message\n──────\n~/x\n";
        assert_eq!(going(&above(draft), &[]), [" Thinking it over"]);
        // No field: nothing.
        assert!(above("$ ls\nREADME.md\n").is_empty());
    }

    #[test]
    fn what_was_said_already_is_not_going_on() {
        let on = |screen: &str, said: &[&str]| going(&screen.lines().map(str::to_owned).collect::<Vec<_>>(), &said.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        // Just sent: the answer before it (wrapped, its marks not drawn)
        // and the message are all there is.
        let before = "Two things:\n\n- **One** is `done`.\n- The other waits for the\n  first, see [notes](http://x/n)";
        let before = before.replace("the\n  first", "the first");
        let screen = " Two things:\n\n - One is done.\n - The other waits for\n   the first, see notes (http://x/n)\n\n\n push it";
        assert!(on(screen, &[&before, "push it"]).is_empty());
        // Not in the session yet: the answer isn't shown again all the same.
        assert_eq!(on(screen, &[&before]), [" push it"]);
        // What it writes since; the words of the message in it are its own.
        assert_eq!(on(&format!("{screen}\n\n I push it now"), &[&before, "push it"]), [" I push it now"]);
        // Its beginning over the top of the screen.
        assert_eq!(on("   the first, see notes (http://x/n)\n\n Next", &[&before]), [" Next"]);
        assert_eq!(on(" n\n\n Next", &[&before]), [" n", "", " Next"], "too little to tell");
        // Long gone from the screen: all of it is since.
        assert_eq!(on(" one\n two", &[&before, "push it"]), [" one", " two"]);
    }

    #[test]
    fn pi_s_tree_and_field_are_read_off_its_screen() {
        // As Pi 1.5 drew them: its tree, only the person's messages.
        let rule = "─".repeat(40);
        let open = format!("  Type to search:\n{rule}\n  • user: alpha one\n  ├⊟ • user: beta two\n› │     • user: gamma three\n  └─ user: beta two\n  (3/4) [user]\n{rule}\n/tmp/p\n0.0%/400k (auto)      (magpie) claude-opus-5-5 • high\n");
        assert_eq!(tree(&open), Some("[user]"));
        assert_eq!(counted("  (6/8)"), Some(""));
        assert_eq!(counted("(magpie) x"), None);
        assert_eq!(tree("(magpie) x\n 0.0%/400k (auto)\n"), None);
        // Words of the conversation shaped like its count, over the field:
        // not the tree (no search above, or no rule under).
        assert_eq!(tree(&format!(" done (1/2)\n (1/2)\n{rule}\n\n{rule}\n")), None);
        assert_eq!(tree(&format!("  Type to search:\n{rule}\n› • user: a\n  (1/1)\n\n{rule}\n")), Some(""));
        assert_eq!(tree(&format!(" Type to search the docs\n (1/2)\n reply\n{rule}\n\n{rule}\n")), None);
        let row = chosen(&open).unwrap();
        assert_eq!(row, "› │     • user: gamma three");
        assert!(is(row, "gamma\nthree"));
        assert!(!is(row, "gamma"));
        assert!(is("› ├⊟ • user: a long message cut wh…", "a long message cut where the screen ends"));
        assert!(!is("› └─ user: beta two", "beta two"), "not on the branch shown");
        // Gone back: the message in its field, between the last two rules.
        let back = format!(" alpha one\n reply one\n Navigated to selected point\n{rule}\nbeta two\n{rule}\n/tmp/p\n");
        assert_eq!(editor(&back).as_deref(), Some("beta two"));
        assert!(starts(&editor(&back).unwrap(), "beta two"));
        // A field wraps where it must: Chinese anywhere.
        assert!(starts("把这个改成\n中文的", "把这个改成中文的说明"));
        assert!(!starts("把这个改成中文的说明吧", "把这个改成中文的说明"));
        assert_eq!(editor(&format!("{rule}\n\n{rule}\n")).as_deref(), Some(""));
    }
}
