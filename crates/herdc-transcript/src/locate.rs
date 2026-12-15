//! Which session an agent in a terminal is in, asked of what runs there
//! and never guessed: a session shown as another agent's is worse than
//! none. agy holds its conversation's `presence/<id>.lock` open, codex
//! its rollout, and Claude Code writes `sessions/<pid>.json` naming its
//! session; pi holds nothing open, but tells the terminal (and hc keeps
//! it: `crate::feed::Source::reported`). [`LOOK`] lists, on the machine
//! the terminal is on, the processes under the terminal's and what they
//! hold; [`pick`] decides. Not one, or more than one: not known.

use std::collections::{BTreeSet, HashMap};

use crate::Harness;

/// `$1` the harness, `$2` the terminal's process: prints, a field a tab
/// apart, `home` and `$HOME` (as `lsof` has paths: links followed); `p`, a process under it (and it) with its
/// parent and whether it runs the harness; `f`, a file one holds open
/// that can be a session's (agy's lock, codex's rollout); `x`, an open
/// rollout and its `source` (a sub-agent's is not the terminal's); `c`,
/// a process and the session its Claude Code file names.
pub const LOOK: &str = r#"h=$1 root=$2
printf 'home\t%s\n' "$(cd "$HOME" 2>/dev/null && pwd -P || printf %s "$HOME")"
case $root in ''|*[!0-9]*) exit 0;; esac
procs=$(ps -A -ww -o pid= -o ppid= -o args= 2>/dev/null | awk -v root="$root" -v h="$h" '
function base(w) { sub(/.*\//, "", w); return w }
{ n++; pid[n] = $1; pp[n] = $2; a = base($3); b = base($4); run[n] = (a == h || ((a == "node" || a == "bun") && (b == h || b == h ".js"))) }
END {
  under[root] = 1; more = 1
  while (more) { more = 0; for (i = 1; i <= n; i++) if (!(pid[i] in under) && (pp[i] in under)) { under[pid[i]] = 1; more = 1 } }
  for (i = 1; i <= n; i++) if (pid[i] in under) printf "p\t%s\t%s\t%d\n", pid[i], pp[i], run[i]
}')
[ -n "$procs" ] || exit 0
printf '%s\n' "$procs"
pids=$(printf '%s\n' "$procs" | awk -F'\t' '{ printf "%s%s", s, $2; s = "," }')
files=$(if command -v lsof >/dev/null 2>&1; then
  lsof -nP -w -p "$pids" -Fpn 2>/dev/null | awk '/^p/ { p = substr($0, 2) } /^n/ { printf "f\t%s\t%s\n", p, substr($0, 2) }'
else
  for p in $(printf %s "$pids" | tr , ' '); do for d in /proc/$p/fd/*; do f=$(readlink "$d" 2>/dev/null) && printf 'f\t%s\t%s\n' "$p" "$f"; done; done
fi | awk -F'\t' '$3 ~ /\/presence\/[^\/]*\.lock$/ || $3 ~ /\/rollout-[^\/]*\.jsonl$/' | sort -u)
[ -n "$files" ] && printf '%s\n' "$files"
printf '%s\n' "$files" | awk -F'\t' '$3 ~ /\/rollout-[^\/]*\.jsonl$/ { print $3 }' | sort -u | while IFS= read -r f; do
  printf 'x\t%s\t%s\n' "$f" "$(head -n 1 "$f" 2>/dev/null | grep -o '"source":[^,]*' | head -n 1)"
done
if [ "$h" = claude ]; then
  for p in $(printf %s "$pids" | tr , ' '); do
    s=$(sed -n 's/.*"sessionId" *: *"\([^"]*\)".*/\1/p' "$HOME/.claude/sessions/$p.json" 2>/dev/null | head -n 1)
    [ -n "$s" ] && printf 'c\t%s\t%s\n' "$p" "$s"
  done
fi
exit 0"#;

/// What was found of an agent's session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// Its id: the file is looked for by it ([`crate::FIND`]).
    Id(String),
    /// The file itself.
    Path(String),
    /// None yet (nothing said in it): why.
    NotYet(String),
    /// Not known which (none of it running, or more than one): why.
    Unknown(String),
}

#[derive(Default)]
struct Facts {
    home: String,
    /// pid: (parent, whether it runs the harness).
    procs: HashMap<u32, (u32, bool)>,
    open: Vec<(u32, String)>,
    /// Rollouts a sub-agent writes.
    sub: BTreeSet<String>,
    claude: Vec<(u32, String)>,
}

fn facts(text: &str) -> Facts {
    let mut f = Facts::default();
    for line in text.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        let pid = |i: usize| parts.get(i).and_then(|p| p.trim().parse::<u32>().ok());
        match parts[0] {
            "home" => f.home = parts.get(1).copied().unwrap_or_default().to_owned(),
            "p" => {
                if let (Some(p), Some(pp)) = (pid(1), pid(2)) {
                    f.procs.insert(p, (pp, parts.get(3) == Some(&"1")));
                }
            }
            "f" => {
                if let (Some(p), Some(path)) = (pid(1), parts.get(2)) {
                    f.open.push((p, (*path).to_owned()));
                }
            }
            "x" if parts.get(2).is_some_and(|s| s.contains("subagent")) => {
                f.sub.insert(parts[1].to_owned());
            }
            "c" => {
                if let (Some(p), Some(id)) = (pid(1), parts.get(2).filter(|s| !s.is_empty())) {
                    f.claude.push((p, (*id).to_owned()));
                }
            }
            _ => {}
        }
    }
    f
}

/// The session of the `harness` in the terminal whose process is `root`,
/// from [`LOOK`]'s lines (`facts`). pi's is not found here.
pub fn pick(harness: Harness, root: u32, facts_text: &str) -> Found {
    let f = facts(facts_text);
    let name = harness.name();
    let depth = |mut p: u32| {
        let mut d = 0;
        while p != root {
            match f.procs.get(&p) {
                Some((pp, _)) if d < 64 => (p, d) = (*pp, d + 1),
                _ => return None,
            }
        }
        Some(d)
    };
    // The one nearest the terminal's process: one inside another (a
    // sub-agent it started) is not it.
    let runs: Vec<(u32, usize)> = f.procs.iter().filter(|(_, (_, r))| *r).filter_map(|(p, _)| Some((*p, depth(*p)?))).collect();
    let Some(near) = runs.iter().map(|r| r.1).min() else { return Found::Unknown(format!("no {name} running in the terminal")) };
    let nearest: Vec<u32> = runs.iter().filter(|r| r.1 == near).map(|r| r.0).collect();
    let [agent] = nearest[..] else { return Found::Unknown(format!("{} {name} running in the terminal side by side", nearest.len())) };
    // It and what it runs, but not another of its kind and what that runs.
    let mut tree = vec![agent];
    let mut i = 0;
    while i < tree.len() {
        let p = tree[i];
        tree.extend(f.procs.iter().filter(|(q, (pp, runs))| *pp == p && !runs && !tree.contains(q)).map(|(q, _)| *q).collect::<Vec<_>>());
        i += 1;
    }
    let held = |keep: &dyn Fn(&str) -> Option<String>| -> BTreeSet<String> { f.open.iter().filter(|(p, _)| tree.contains(p)).filter_map(|(_, path)| keep(path)).collect() };
    let one = |found: BTreeSet<String>, what: &str, make: fn(String) -> Found| match found.len() {
        0 => Found::NotYet(format!("{name} holds no {what}")),
        1 => make(found.into_iter().next().unwrap_or_default()),
        n => Found::Unknown(format!("{name} holds {n} {what}s")),
    };
    match harness {
        Harness::Agy => {
            let dir = format!("{}/.gemini/antigravity-cli/presence/", f.home);
            let ids = held(&|path| path.strip_prefix(&dir)?.strip_suffix(".lock").filter(|id| is_id(id)).map(str::to_lowercase));
            one(ids, "conversation", Found::Id)
        }
        Harness::Codex => {
            let rollouts = held(&|path| Some(path.to_owned()).filter(|p| p.contains("/rollout-") && p.ends_with(".jsonl") && !f.sub.contains(p)));
            one(rollouts, "rollout", Found::Path)
        }
        Harness::Claude => {
            let ids: BTreeSet<String> = f.claude.iter().filter(|(p, _)| tree.contains(p)).map(|(_, id)| id.clone()).filter(|id| is_id(id)).collect();
            one(ids, "session", Found::Id)
        }
        Harness::Pi => Found::Unknown("pi's session is what it told the terminal".into()),
    }
}

/// An id that can be in a path: letters, digits and dashes.
pub fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGY: &str = "home\t/h\np\t10\t1\t0\np\t11\t10\t1\np\t12\t11\t0\n";

    #[test]
    fn agy_is_in_the_conversation_whose_lock_it_holds() {
        let held = format!("{AGY}f\t11\t/h/.gemini/antigravity-cli/presence/2608DE24-164f-4e1e.lock\n");
        assert_eq!(pick(Harness::Agy, 10, &held), Found::Id("2608de24-164f-4e1e".into()));
        // Held by its child: still its own.
        let by_child = format!("{AGY}f\t12\t/h/.gemini/antigravity-cli/presence/ab-1.lock\n");
        assert_eq!(pick(Harness::Agy, 10, &by_child), Found::Id("ab-1".into()));
        assert!(matches!(pick(Harness::Agy, 10, AGY), Found::NotYet(_)));
        let two = format!("{held}f\t11\t/h/.gemini/antigravity-cli/presence/ab-2.lock\n");
        assert!(matches!(pick(Harness::Agy, 10, &two), Found::Unknown(_)));
        // Another's folder, or a name that is not an id: not one.
        let odd = format!("{AGY}f\t11\t/elsewhere/presence/ab-1.lock\nf\t11\t/h/.gemini/antigravity-cli/presence/../x.lock\n");
        assert!(matches!(pick(Harness::Agy, 10, &odd), Found::NotYet(_)));
    }

    #[test]
    fn the_agent_is_the_one_nearest_the_terminal_and_never_one_of_two() {
        // A shell (10) running agy (11), which runs another agy (13).
        let nested = "home\t/h\np\t10\t1\t0\np\t11\t10\t1\np\t13\t11\t1\nf\t13\t/h/.gemini/antigravity-cli/presence/sub-1.lock\nf\t11\t/h/.gemini/antigravity-cli/presence/top-1.lock\n";
        assert_eq!(pick(Harness::Agy, 10, nested), Found::Id("top-1".into()));
        // Two side by side under the shell: which is not known.
        let two = "home\t/h\np\t10\t1\t0\np\t11\t10\t1\np\t12\t10\t1\nf\t11\t/h/.gemini/antigravity-cli/presence/a-1.lock\n";
        assert!(matches!(pick(Harness::Agy, 10, two), Found::Unknown(_)));
        // None running (the terminal back at its shell), or nothing listed.
        assert!(matches!(pick(Harness::Agy, 10, "home\t/h\np\t10\t1\t0\n"), Found::Unknown(_)));
        assert!(matches!(pick(Harness::Agy, 10, "home\t/h\n"), Found::Unknown(_)));
        // A process not under the terminal's (its parent unknown): not it.
        assert!(matches!(pick(Harness::Agy, 10, "home\t/h\np\t10\t1\t0\np\t11\t99\t1\n"), Found::Unknown(_)));
    }

    #[test]
    fn codex_is_in_the_rollout_it_holds_not_its_sub_agents() {
        let r = "/h/.codex/sessions/2026/12/05/rollout-2026-12-05T00-33-25-01a2.jsonl";
        let s = "/h/.codex/sessions/2026/12/05/rollout-2026-12-05T00-40-00-01b3.jsonl";
        let base = format!("home\t/h\np\t20\t1\t1\nf\t20\t{r}\nx\t{r}\t\"source\":\"cli\"\n");
        assert_eq!(pick(Harness::Codex, 20, &base), Found::Path(r.into()));
        let with_sub = format!("{base}f\t20\t{s}\nx\t{s}\t\"source\":{{\"subagent\":{{\"thread_spawn\":{{}}}}}}\n");
        assert_eq!(pick(Harness::Codex, 20, &with_sub), Found::Path(r.into()));
        let two = format!("{base}f\t20\t{s}\nx\t{s}\t\"source\":\"exec\"\n");
        assert!(matches!(pick(Harness::Codex, 20, &two), Found::Unknown(_)));
        assert!(matches!(pick(Harness::Codex, 20, "home\t/h\np\t20\t1\t1\n"), Found::NotYet(_)));
    }

    #[test]
    fn claude_is_in_the_session_its_file_names() {
        let one = "home\t/h\np\t30\t1\t0\np\t31\t30\t1\nc\t31\t0b5e-c1\n";
        assert_eq!(pick(Harness::Claude, 30, one), Found::Id("0b5e-c1".into()));
        assert!(matches!(pick(Harness::Claude, 30, "home\t/h\np\t30\t1\t0\np\t31\t30\t1\nc\t31\t../x\n"), Found::NotYet(_)));
    }
}
