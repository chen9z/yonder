//! What a run of tools did, counted: so many files edited, commands run.

use crate::Call;

/// What a tool does, what matters most to whoever reads it first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Did {
    Edited,
    Ran,
    Read,
    Searched,
    Web,
    Agents,
    Other,
}

impl Did {
    fn of(name: &str) -> Did {
        match name {
            "edit" | "write" | "multiedit" | "patch" | "NotebookEdit" => Did::Edited,
            "bash" | "!" | "exec" => Did::Ran,
            "read" => Did::Read,
            "grep" | "find" | "ls" | "ffgrep" | "fffind" | "Grep" | "Glob" | "LS" => Did::Searched,
            "web_search" | "search_web" | "source_check" | "fetch_content" | "get_search_content" | "WebFetch" | "WebSearch" => Did::Web,
            "Agent" | "Task" | "SubagentWorkflow" | "subagent" | "invoke_subagent" => Did::Agents,
            _ => Did::Other,
        }
    }
}

/// How many of each, in [`Did`]'s order; a file read or edited again is
/// still one, an edit that failed none; what was thought isn't counted.
pub fn did<'a>(calls: impl IntoIterator<Item = &'a Call>) -> Vec<(Did, usize)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = std::collections::BTreeMap::new();
    for c in calls.into_iter().filter(|c| c.name != crate::THINKING) {
        let did = match Did::of(&c.name) {
            Did::Edited if c.error => Did::Other,
            did => did,
        };
        // A patch is of several files.
        if did == Did::Edited && !c.edits.is_empty() {
            for e in &c.edits {
                if seen.insert((false, e.path.as_str())) {
                    *out.entry(did).or_insert(0) += 1;
                }
            }
            continue;
        }
        if !matches!(did, Did::Edited | Did::Read) || seen.insert((did == Did::Read, c.said.as_str())) {
            *out.entry(did).or_insert(0) += 1;
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_are_counted_by_what_they_do_a_file_once() {
        let call = |name: &str, said: &str| Call { name: name.into(), said: said.into(), ..Call::default() };
        let calls = [call("bash", "ls"), call("read", "a.rs"), call("edit", "a.rs"), call("bash", "ls"), call("edit", "a.rs"), call("write", "b.rs"), call("read", "a.rs"), call("schedule", "x")];
        assert_eq!(did(&calls), [(Did::Edited, 2), (Did::Ran, 2), (Did::Read, 1), (Did::Other, 1)]);
        assert_eq!(did(&[]), []);
        assert_eq!(did(&[call(crate::THINKING, "hm"), call("bash", "ls")]), [(Did::Ran, 1)]);
        let failed = Call { error: true, ..call("edit", "c.rs") };
        assert_eq!(did(&[call("edit", "a.rs"), failed.clone()]), [(Did::Edited, 1), (Did::Other, 1)]);
        assert_eq!(did(&[failed]), [(Did::Other, 1)]);
    }
}
