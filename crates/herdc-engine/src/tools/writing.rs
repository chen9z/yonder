//! What an agent is writing, off its screen, before its session has it
//! (written there once whole): as Markdown, so it reads as it will once it
//! is there (ADR 0081).

use super::panel::{agy_field, blank, mark, rule, whole, wide, width};
use super::transcript::{self, Harness};
use herdc_term::{Row, Snapshot};

/// What it writes now: words, else what it thinks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Writing {
    /// Markdown.
    pub words: String,
    /// The end of its thinking, while there are no words.
    pub thinks: String,
}

impl Writing {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && self.thinks.is_empty()
    }
}

/// So much of its thinking is shown, in characters.
const THINKS: usize = 160;

/// What a row says, as wide as it is there.
fn says(row: &Row) -> String {
    let (mut line, mut at) = (String::new(), 0);
    for run in &row.runs {
        let col = usize::from(run.col);
        line.extend(std::iter::repeat_n(' ', col.saturating_sub(at)));
        line.push_str(&run.text);
        at = col + usize::from(run.width);
    }
    line.trim_end().to_owned()
}

/// What `harness` is writing on its `screen`: what is under the last thing
/// it did (or was told), none of what was `said` already. What a step
/// printed isn't words: Pi draws it on a ground of its own, codex and agy
/// begin it with a mark.
pub fn writing(harness: Harness, screen: &Snapshot, said: &[String]) -> Writing {
    let cols = usize::from(screen.cols);
    let text: Vec<String> = screen.lines.iter().map(says).collect();
    let lines: Vec<&str> = text.iter().map(String::as_str).collect();
    let runs = |i: usize| screen.lines[i].runs.iter().filter(|r| !r.text.trim().is_empty());
    let boxed = |i: usize| screen.lines[i].runs.iter().filter(|r| r.style.bg.is_some()).map(|r| usize::from(r.width)).sum::<usize>() * 2 >= cols;
    let spins = |l: &str| l.starts_with(|c| ('\u{2800}'..='\u{28ff}').contains(&c));
    let (end, indent) = match harness {
        // Its field's top may say `Working`.
        Harness::Pi => (lines.iter().rposition(|l| rule(l)).and_then(|bottom| lines[..bottom].iter().rposition(|l| l.starts_with('─'))), 1),
        Harness::Codex => {
            let field = lines.iter().rposition(|l| l.starts_with('›'));
            // Over it, for how long it works, and a tip.
            (field.map(|f| lines[..f].iter().rposition(|l| l.starts_with("Working (")).filter(|w| f - w < 8).unwrap_or(f)), 2)
        }
        // Over it, what it thinks in a word, and a tip.
        Harness::Agy => (agy_field(&lines).map(|f| (0..f.0).rfind(|&i| !blank(lines[i]) && !spins(lines[i]) && !lines[i].starts_with('└')).map_or(0, |i| i + 1)), 2),
        _ => return Writing::default(),
    };
    let Some(mut end) = end else { return Writing::default() };
    while end > 0 && (blank(lines[end - 1]) || harness == Harness::Pi && lines[end - 1].starts_with('─')) {
        end -= 1;
    }
    let done = |&i: &usize| {
        let line = lines[i];
        match harness {
            // Its words are set in from the edge, its rules aren't.
            Harness::Pi => boxed(i) || line.starts_with('─'),
            // `• Edited a.rs`: what it did is in bold, and so is a heading.
            Harness::Codex => {
                let did = line.starts_with("• ") && runs(i).nth(1).is_some_and(|r| r.style.bold && !r.text.trim_start().starts_with('#'));
                did || boxed(i) || line.starts_with('›') || line.trim_start().starts_with(['▸', '└'])
            }
            _ => line.starts_with(['●', '○', '▸', '…', '>']) || spins(line) || rule(line),
        }
    };
    let last = (0..end).rfind(done);
    let start = match last {
        // More of what a step printed, till it speaks.
        Some(i) if harness == Harness::Codex => (i + 1..end).find(|&i| lines[i].starts_with("• ")).unwrap_or(end),
        Some(i) => i + 1,
        None => 0,
    };
    let start = end - transcript::going(&text[start..end], said).len();
    let plain: Vec<String> = lines[start..end]
        .iter()
        .map(|l| {
            let l = if harness == Harness::Codex && l.starts_with("• ") { l.replacen("• ", "  ", 1) } else { (*l).to_owned() };
            l[indent.min(l.len() - l.trim_start_matches(' ').len())..].to_owned()
        })
        .collect();
    let thinks = |i: usize| runs(start + i).next().is_some() && runs(start + i).all(|r| r.style.italic) && !plain[i].starts_with('#');
    let across = cols.saturating_sub(indent);
    let words: Vec<String> = (0..plain.len()).map(|i| if thinks(i) { String::new() } else { plain[i].clone() }).collect();
    let words = markdown(&whole(harness, &words, across));
    if !words.is_empty() {
        return Writing { words, thinks: String::new() };
    }
    let thought = whole(harness, &plain, across).pop().unwrap_or_default();
    let long = thought.chars().count().saturating_sub(THINKS);
    let thinks = if long > 0 { format!("…{}", thought.chars().skip(long).collect::<String>()) } else { thought };
    Writing { words, thinks }
}

/// `lines` as an agent draws its Markdown, as Markdown again.
fn markdown(lines: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    // In a list, what is indented is its own; else it is kept as it is.
    let mut listed = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].as_str();
        let words = line.trim_start();
        if words.starts_with("```") {
            let end = (i + 1..lines.len()).find(|&j| lines[j].trim() == "```").unwrap_or(lines.len());
            let code = &lines[i + 1..end];
            let edge = code.iter().filter(|l| !blank(l)).map(|l| l.len() - l.trim_start_matches(' ').len()).min().unwrap_or(0);
            out.extend([String::new(), words.to_owned()]);
            out.extend(code.iter().map(|l| l.get(edge..).unwrap_or_default().to_owned()));
            out.extend(["```".to_owned(), String::new()]);
            i = end + 1;
        } else if let Some((rows, next)) = table(lines, i) {
            out.push(String::new());
            for (n, row) in rows.iter().enumerate() {
                out.push(format!("| {} |", row.iter().map(|c| c.replace('|', "\\|").replace('<', "\\<")).collect::<Vec<_>>().join(" | ")));
                if n == 0 {
                    out.push(format!("|{}", " --- |".repeat(row.len())));
                }
            }
            out.push(String::new());
            (i, listed) = (next, false);
        } else {
            let begins = line.len() - words.len();
            let marked = mark(words) > 0;
            let escaped = words.replace('<', "\\<");
            // A line of its own, not going on from the one before.
            if !marked && !(listed && begins > 0) {
                match out.last_mut().filter(|l| !blank(words) && !l.is_empty()) {
                    Some(over) if !words.starts_with('#') && !over.starts_with('#') => over.push('\\'),
                    Some(_) => out.push(String::new()),
                    None => {}
                }
                listed &= blank(words);
                out.push(format!("{}{escaped}", "\u{a0}".repeat(begins)));
            } else {
                if marked && !listed && out.last().is_some_and(|l| !l.is_empty()) {
                    out.push(String::new());
                }
                listed = true;
                let escaped = escaped.strip_prefix(['•', '●']).map_or(escaped.clone(), |l| format!("-{l}"));
                out.push(format!("{}{escaped}", &line[..begins]));
            }
            i += 1;
        }
    }
    out.dedup_by(|a, b| a.is_empty() && b.is_empty());
    let text = out.join("\n");
    text.trim_matches('\n').to_owned()
}

/// The table drawn at line `i`, by rows, and the line after it.
fn table(lines: &[String], i: usize) -> Option<(Vec<Vec<String>>, usize)> {
    let ruled = |l: &str| !blank(l) && l.chars().all(|c| matches!(c, '\u{2500}'..='\u{257f}' | ' '));
    // A row in as many lines as its longest cell was broken to.
    let add = |row: &mut Vec<String>, cells: Vec<String>| {
        row.resize(row.len().max(cells.len()), String::new());
        for (had, cell) in row.iter_mut().zip(cells).filter(|(_, c)| !c.is_empty()) {
            if !had.is_empty() && !(had.ends_with(wide) && cell.starts_with(wide)) {
                had.push(' ');
            }
            had.push_str(&cell);
        }
    };
    let mut rows: Vec<Vec<String>> = vec![Vec::new()];
    let mut at = i;
    if lines[i].trim_start().starts_with('┌') {
        while let Some(line) = lines.get(at).map(|l| l.trim()).filter(|l| l.starts_with(['┌', '├', '│', '└'])) {
            match line.strip_prefix('│') {
                Some(cells) => add(rows.last_mut()?, cells.trim_end_matches('│').split('│').map(|c| c.trim().to_owned()).collect()),
                None if line.starts_with('├') => rows.push(Vec::new()),
                None => {}
            }
            at += 1;
        }
    } else {
        // Its head over a heavy rule, a piece for each column (codex).
        let under = lines.get(i + 1).filter(|l| l.contains('━') && ruled(l) && !blank(&lines[i]))?;
        let starts: Vec<usize> = under.char_indices().filter(|&(b, c)| c == '━' && !under[..b].ends_with('━')).map(|(b, _)| width(&under[..b])).collect();
        let cells = |line: &str| {
            let (mut cells, mut col) = (vec![String::new(); starts.len()], 0);
            for c in line.chars() {
                cells[starts.iter().rposition(|s| *s <= col).unwrap_or(0)].push(c);
                col += if wide(c) { 2 } else { 1 };
            }
            cells.into_iter().map(|c| c.trim().to_owned()).collect::<Vec<_>>()
        };
        add(rows.last_mut()?, cells(&lines[i]));
        at += 1;
        // What isn't set in from the edge is said after it.
        while let Some(line) = lines.get(at).filter(|l| ruled(l) || l.starts_with(' ')) {
            if ruled(line) { rows.push(Vec::new()) } else { add(rows.last_mut()?, cells(line)) }
            at += 1;
        }
    }
    rows.retain(|r| !r.is_empty());
    let across = rows.iter().map(Vec::len).max().filter(|n| *n > 0)?;
    rows.iter_mut().for_each(|r| r.resize(across, String::new()));
    Some((rows, at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use herdc_term::{Palette, Screen};

    const COLS: usize = 60;

    fn screen(drawn: &str) -> Snapshot {
        let mut s = Screen::new(COLS as u16, 40, Palette::default());
        s.feed(drawn.replace('\n', "\r\n").as_bytes());
        s.snapshot()
    }

    /// A line on a ground of its own, to the edge.
    fn boxed(line: &str) -> String {
        format!("\x1b[48;2;37;65;49m{line}\x1b[K\x1b[0m")
    }

    /// As a working Pi's screen is, `over` its field.
    fn pi(over: &str) -> Snapshot {
        let line = "─".repeat(COLS);
        screen(&format!("{over}\n\n── ⠼ Working {}\n\n{line}\n~/workspace/nova (main)\n↑2.6k 12.0%/400k (auto)", "─".repeat(COLS - 13)))
    }

    fn words(harness: Harness, screen: &Snapshot, said: &[&str]) -> String {
        writing(harness, screen, &said.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()).words
    }

    #[test]
    fn what_pi_writes_is_under_the_last_step_it_did() {
        let step = [" $ ls", "", " left over by a tool", " Took 0.0s"].map(boxed).join("\n");
        assert_eq!(words(Harness::Pi, &pi(&format!(" First.\n\n{step}\n\n Now the se")), &[]), "Now the se");
        // The step just begun: nothing.
        assert!(writing(Harness::Pi, &pi(&format!(" First.\n\n{step}")), &[]).is_empty());
        // Written down already, it shows as that.
        assert_eq!(words(Harness::Pi, &pi(" Two things, both of them done.\n\n go on\n\n I g"), &["Two things, both of them done.", "go on"]), "I g");
        // Thinking, till it says something.
        let thought = "\x1b[3m Weighing it.\n\n The left is heavier\x1b[0m";
        assert_eq!(writing(Harness::Pi, &pi(thought), &[]), Writing { words: String::new(), thinks: "The left is heavier".into() });
        assert_eq!(writing(Harness::Pi, &pi(&format!("{thought}\n\n The left")), &[]), Writing { words: "The left".into(), thinks: String::new() });
        // No field, or no agent's we know.
        assert!(writing(Harness::Pi, &screen("$ ls\nREADME.md"), &[]).is_empty());
        assert!(writing(Harness::Claude, &pi(" Hi"), &[]).is_empty());
    }

    #[test]
    fn what_codex_and_agy_write_is_not_what_they_did() {
        let codex = |over: &str| screen(&format!("› explain it\n\n• Hook failed\n  └ not allowed\n\n• I’ll read it first.\n    ▸ Ran cat a.md\n\n• \x1b[1mEdited\x1b[0m b.rs (+1 -1)\n    2 - one\n    + Show details\n\n{over}\n\n\nWorking (9s • esc to interrupt)\n  └ Tip: /export\n\n› Ask Codex to do anything\n\n  model · ~/x"));
        assert_eq!(words(Harness::Codex, &codex("• It says two\n\n• \x1b[1;3m### Why\x1b[0m\n\n  Because"), &[]), "It says two\n\n### Why\n\nBecause");
        assert_eq!(words(Harness::Codex, &codex(""), &[]), "");
        let line = "─".repeat(COLS);
        let agy = |over: &str| screen(&format!("▸ Thought for 20s\n\n  I will look.\n\n● Running (ls) (ctrl+o to expand)\n{over}\n⣽ Weighing the two ways\n└ Tip: Use /diff.\n{line}\n>\n{line}\nesc to cancel      auto · Neon"));
        assert_eq!(words(Harness::Agy, &agy("\n  It has:\n  • one\n      • of <two>"), &[]), "It has:\n\n- one\n    - of \\<two>");
        assert_eq!(words(Harness::Agy, &agy(""), &[]), "");
    }

    #[test]
    fn what_was_drawn_is_markdown_again() {
        let of = |l: &str| markdown(&l.lines().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(of("So:\n### Why\none\n  two"), "So:\n\n### Why\n\none\\\n\u{a0}\u{a0}two");
        assert_eq!(of("```rust\n  fn a() {\n\n      b\n"), "```rust\nfn a() {\n\n    b\n```");
        // Pi's table, a cell broken over two lines.
        assert_eq!(of("┌───┬─────┐\n│ a │ b   │\n├───┼─────┤\n│ 1 │ one │\n│   │ day │\n└───┴─────┘\nSo it is"), "| a | b |\n| --- | --- |\n| 1 | one day |\n\nSo it is");
        // As wide as its screen.
        let wide = format!(" ┌{0}┬{0}┐\n │ a{1}│ b{1}│\n ├{0}┼{0}┤\n │ 1{1}│ 2{1}│\n └{0}┴{0}┘", "─".repeat(27), " ".repeat(25));
        assert_eq!(words(Harness::Pi, &pi(&wide), &[]), "| a | b |\n| --- | --- |\n| 1 | 2 |");
        // Codex's, and what it says right under it.
        assert_eq!(of(" 文件    结果\n━━━━━━  ━━━━━━\n a.txt   未改\n──────  ──────\n b.rs    已改\nSo it is"), "| 文件 | 结果 |\n| --- | --- |\n| a.txt | 未改 |\n| b.rs | 已改 |\n\nSo it is");
    }
}
