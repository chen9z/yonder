//! A bot's (or worker's) memory folder and scripts as the manual says to
//! keep them: notes of one dated entry a line, linking files that are
//! there, none too big for the day's history.

use std::path::{Path, PathBuf};

/// What is off in the folders of the bot in `dir`, each said once a file:
/// a file too big for the day's history, a note off the form.
pub fn problems(dir: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let folder = dir.join(crate::exec::MEMORY_DIR);
    let mut files = Vec::new();
    notes(&folder, 4, &mut files);
    files.sort();
    let mut kept = files.clone();
    notes(&dir.join("scripts"), 4, &mut kept);
    for file in &kept {
        let name = file.strip_prefix(dir).unwrap_or(file).display();
        if std::fs::metadata(file).is_ok_and(|m| m.len() > crate::history::FILE_LIMIT) {
            let limit = crate::history::FILE_LIMIT / 1024;
            problems.push(format!("{name} is over {limit} KiB; it is not committed with the day's history"));
        }
    }
    for file in files.iter().filter(|f| f.extension().is_some_and(|x| x == "md")) {
        let Ok(text) = std::fs::read_to_string(file) else { continue };
        let off = off_form(&folder, &text);
        if let Some((line, what)) = off.first() {
            let name = file.strip_prefix(dir).unwrap_or(file).display();
            let more = if off.len() > 1 { format!(" ({} more lines off the form)", off.len() - 1) } else { String::new() };
            problems.push(format!("{name}:{line}: {what}{more}; the manual says how notes are kept"));
        }
    }
    problems
}

/// The files in `dir` and the folders under it, `depth` deep, none
/// through a link.
fn notes(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        if kind.is_dir() && depth > 1 {
            notes(&path, depth - 1, out);
        } else if kind.is_file() {
            out.push(path);
        }
    }
}

/// Where a note in memory folder `folder` is off the form the manual
/// gives (Agent Memory Repo): each line after a heading one entry,
/// `- ... [added: YYYY-MM-DD]` (or `changed:`; the index's without), no paragraphs,
/// tables or code blocks, and each `[[link]]` to a file there. Line
/// numbers from 1.
fn off_form(folder: &Path, text: &str) -> Vec<(usize, String)> {
    let mut off = Vec::new();
    let mut index = false;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        if line.starts_with('#') {
            index = line.trim_end() == "## Index";
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let what = if line.trim_start().starts_with("```") {
            Some("a code block")
        } else if line.starts_with('|') {
            Some("a table")
        } else if !line.starts_with("- ") {
            Some("not one entry a line")
        } else if !index && !dated(line) {
            Some("an entry without [added: YYYY-MM-DD] at its end")
        } else {
            None
        };
        if let Some(what) = what {
            off.push((n, what.to_string()));
        }
        for link in links(line) {
            let file = if Path::new(link).extension().is_some() { link.to_string() } else { format!("{link}.md") };
            if !folder.join(&file).is_file() {
                off.push((n, format!("[[{link}]] is not a file in the memory folder")));
            }
        }
    }
    off.sort_by_key(|(n, _)| *n);
    off
}

/// Whether an entry ends `added: YYYY-MM-DD]`, or `changed: YYYY-MM-DD]`
/// once rewritten.
fn dated(line: &str) -> bool {
    let Some(rest) = line.trim_end().strip_suffix(']') else { return false };
    let date = rest.get(rest.len().saturating_sub(10)..).unwrap_or("");
    let shape = date.len() == 10 && date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() });
    shape && ["added: ", "changed: "].iter().any(|tag| rest[..rest.len() - 10].ends_with(tag))
}

/// The `[[links]]` in `line` outside `code`.
fn links(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (i, part) in line.split('`').enumerate() {
        if i % 2 == 1 {
            continue;
        }
        let mut rest = part;
        while let Some(at) = rest.find("[[") {
            let Some(end) = rest[at + 2..].find("]]") else { break };
            out.push(&rest[at + 2..at + 2 + end]);
            rest = &rest[at + 2 + end + 2..];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_off_the_form_is_said_line_by_line() {
        let dir = crate::test_dir("memory-form");
        std::fs::write(dir.join("there.md"), "").unwrap();
        let bad = "# gpu-box\n\nA paragraph.\n| a | b |\n- no date\n- [[gone]] [added: 2026-01-05]\n- rewritten [changed: 2026-01-06]\n- rewritten [source: s; changed: 2026-01-06]\n- seen [seen: 2026-01-06]\n## Index\n- [[there]] `[[code]]`\n";
        let off: Vec<String> = off_form(&dir, bad).into_iter().map(|(n, w)| format!("{n} {w}")).collect();
        assert_eq!(off, ["3 not one entry a line", "4 a table", "5 an entry without [added: YYYY-MM-DD] at its end", "6 [[gone]] is not a file in the memory folder", "9 an entry without [added: YYYY-MM-DD] at its end"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
