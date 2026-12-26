//! What an agent changed in files, read from its edits themselves
//! (Pi's and agy's `edit` and `write`, Claude Code's, codex's patches):
//! how many lines in and out, and which (ADR 0069).

use crate::Call;
use serde::{Deserialize, Serialize};

/// One file a call changed: lines put in, lines taken out. (A file
/// written whole: all of it put in; what it was isn't known.)
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    pub path: String,
    pub added: usize,
    pub removed: usize,
}

/// A line of a change: put in, taken out, there before and after; or
/// where another part of the file begins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    In(String),
    Out(String),
    Same(String),
    Apart,
}

/// A file as several calls changed it, in their order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    pub path: String,
    pub rows: Vec<Row>,
}

impl Changed {
    pub fn counts(&self) -> (usize, usize) {
        let of = |f: fn(&Row) -> bool| self.rows.iter().filter(|r| f(r)).count();
        (of(|r| matches!(r, Row::In(_))), of(|r| matches!(r, Row::Out(_))))
    }
}

/// Longer than this, two texts aren't compared line by line (their
/// lines multiplied): one goes, the other comes.
const COMPARED: usize = 250_000;

/// `old` made `new`, its lines as a diff's: `- `, `+ `, and `  ` for one
/// that stays.
pub(crate) fn between(old: &str, new: &str) -> Vec<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (x, y) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut out: Vec<String> = a[..head].iter().map(|l| format!("  {l}")).collect();
    if x.len() * y.len() <= COMPARED {
        // The longest lines in common, from each place to the end.
        let wide = y.len() + 1;
        let mut common = vec![0u32; (x.len() + 1) * wide];
        for i in (0..x.len()).rev() {
            for j in (0..y.len()).rev() {
                common[i * wide + j] = if x[i] == y[j] { common[(i + 1) * wide + j + 1] + 1 } else { common[(i + 1) * wide + j].max(common[i * wide + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < x.len() || j < y.len() {
            if i < x.len() && j < y.len() && x[i] == y[j] {
                out.push(format!("  {}", x[i]));
                (i, j) = (i + 1, j + 1);
            } else if j == y.len() || (i < x.len() && common[(i + 1) * wide + j] >= common[i * wide + j + 1]) {
                out.push(format!("- {}", x[i]));
                i += 1;
            } else {
                out.push(format!("+ {}", y[j]));
                j += 1;
            }
        }
    } else {
        out.extend(x.iter().map(|l| format!("- {l}")));
        out.extend(y.iter().map(|l| format!("+ {l}")));
    }
    out.extend(a[a.len() - tail..].iter().map(|l| format!("  {l}")));
    out
}

/// What the tool `name`, given `input` (as [`Call::input`] has it), changed,
/// file by file; nothing for one that edits none.
fn changed(name: &str, input: &str) -> Vec<Changed> {
    let (path, rest) = input.split_once('\n').unwrap_or((input, ""));
    let rest = rest.strip_prefix('\n').unwrap_or(rest);
    let of = |rows: Vec<Row>| vec![Changed { path: path.trim().to_owned(), rows }];
    match name {
        "write" => of(rest.lines().map(|l| Row::In(l.to_owned())).collect()),
        "edit" | "multiedit" => of(rest.lines().map(row).collect()),
        "patch" => {
            let mut out: Vec<Changed> = Vec::new();
            for line in input.lines() {
                if let Some(path) = ["*** Add File: ", "*** Update File: ", "*** Delete File: "].iter().find_map(|h| line.strip_prefix(h)) {
                    out.push(Changed { path: path.trim().to_owned(), rows: Vec::new() });
                } else if let Some(file) = out.last_mut() {
                    match line.split_at_checked(1) {
                        _ if line.starts_with("***") => {}
                        _ if line.starts_with("@@") => file.rows.extend((!file.rows.is_empty()).then_some(Row::Apart)),
                        Some(("+", l)) => file.rows.push(Row::In(l.to_owned())),
                        Some(("-", l)) => file.rows.push(Row::Out(l.to_owned())),
                        Some((" ", l)) => file.rows.push(Row::Same(l.to_owned())),
                        _ => file.rows.push(Row::Same(line.to_owned())),
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

/// A line of [`between`]'s.
fn row(line: &str) -> Row {
    match line.get(..2) {
        Some("+ ") => Row::In(line[2..].to_owned()),
        Some("- ") => Row::Out(line[2..].to_owned()),
        Some("  ") => Row::Same(line[2..].to_owned()),
        _ if line.is_empty() => Row::Apart,
        _ => Row::Same(line.to_owned()),
    }
}

pub(crate) fn edits(name: &str, input: &str) -> Vec<Edit> {
    let all = changed(name, input).into_iter().filter(|c| !c.path.is_empty());
    all.map(|c| {
        let (added, removed) = c.counts();
        Edit { path: c.path, added, removed }
    })
    .collect()
}

/// Whether two paths name the same file: one may be said from the root,
/// the other from the agent's folder.
fn same(a: &str, b: &str) -> bool {
    let ends = |long: &str, short: &str| !short.starts_with('/') && long.strip_suffix(short.trim_start_matches("./")).is_some_and(|l| l.ends_with('/'));
    a == b || ends(a, b) || ends(b, a)
}

/// What `calls` changed, each file once, those that failed or aren't done
/// left out: as the conversation has them ([`Call::edits`]).
pub fn totals<'a>(calls: impl IntoIterator<Item = &'a Call>) -> Vec<Edit> {
    let mut out: Vec<Edit> = Vec::new();
    for e in calls.into_iter().filter(|c| !c.error && c.result.is_some()).flat_map(|c| &c.edits) {
        match out.iter_mut().find(|o| same(&o.path, &e.path)) {
            Some(had) => (had.added, had.removed) = (had.added + e.added, had.removed + e.removed),
            None => out.push(e.clone()),
        }
    }
    out
}

/// The files `calls` (whole) changed, each once, those that failed left out.
pub fn files<'a>(calls: impl IntoIterator<Item = &'a Call>) -> Vec<Changed> {
    let mut out: Vec<Changed> = Vec::new();
    for c in calls.into_iter().filter(|c| !c.error).flat_map(|c| changed(&c.name, &c.input)) {
        match out.iter_mut().find(|o| same(&o.path, &c.path)) {
            Some(had) => {
                had.rows.push(Row::Apart);
                had.rows.extend(c.rows);
            }
            None => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_is_the_lines_that_differ() {
        assert_eq!(between("a\nb\nc\nd", "a\nx\nc\ny\nd"), ["  a", "- b", "+ x", "  c", "+ y", "  d"]);
        assert_eq!(between("", "a"), ["+ a"]);
        assert_eq!(between("same", "same"), ["  same"]);
        let (old, new) = ("o\n".repeat(600), "n\n".repeat(600));
        assert_eq!(between(&old, &new).len(), 1200);
    }

    #[test]
    fn a_turn_s_edits_are_its_files_each_once() {
        let patch = "*** Begin Patch\n*** Update File: a.md\n@@\n-- old\n+- new\n+more\n@@ fn x\n same\n-gone\n*** Add File: b.md\n+hi\n*** End Patch";
        let call = |name: &str, input: &str, error| Call { name: name.into(), input: input.into(), error, ..Call::default() };
        let calls = [call("patch", patch, false), call("edit", "b.md\n\n  hi\n+ there\n\n- x", false), call("write", "c.md\n\n1\n\n2", false), call("edit", "d.md\n\n+ no", true), call("bash", "ls\n+ x", false)];
        let all = files(&calls);
        assert_eq!(all.iter().map(|c| (c.path.as_str(), c.counts())).collect::<Vec<_>>(), [("a.md", (2, 2)), ("b.md", (2, 1)), ("c.md", (3, 0))]);
        assert_eq!(all[0].rows[..4], [Row::Out("- old".into()), Row::In("- new".into()), Row::In("more".into()), Row::Apart]);
        assert_eq!(all[1].rows, [Row::In("hi".into()), Row::Apart, Row::Same("hi".into()), Row::In("there".into()), Row::Apart, Row::Out("x".into())]);
        assert_eq!(edits("patch", patch), [Edit { path: "a.md".into(), added: 2, removed: 2 }, Edit { path: "b.md".into(), added: 1, removed: 0 }]);
        assert_eq!(edits("read", "a.md"), []);
        let done = |path: &str, error, result: Option<&str>| Call { error, result: result.map(str::to_owned), edits: vec![Edit { path: path.into(), added: 1, removed: 2 }], ..Call::default() };
        let calls = [done("/x/src/a.rs", false, Some("")), done("src/a.rs", false, Some("")), done("a.rs", true, Some("")), done("b.rs", false, None), done("/y/ba.rs", false, Some(""))];
        assert_eq!(totals(&calls), [Edit { path: "/x/src/a.rs".into(), added: 2, removed: 4 }, Edit { path: "/y/ba.rs".into(), added: 1, removed: 2 }]);
        assert!(!same("/x/ba.rs", "a.rs") && !same("/x/a.rs", "/a.rs") && same("./a.rs", "/x/a.rs"));
    }
}
