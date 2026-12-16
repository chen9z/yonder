//! Which session the agent in a terminal is in, asked of what runs
//! there: agy holds its conversation's presence lock, codex its rollout,
//! Claude Code names it in `sessions/<pid>.json`, pi tells the terminal
//! (OSC 7577) and hc keeps it. A pi that never told is guessed at
//! ([`GUESS`]), and said to be.

use std::collections::{BTreeSet, HashMap};

use crate::feed::{Asked, Source};
use crate::{FIND, Harness};

/// `$1` the harness, `$2` the terminal's process: what [`facts`] reads.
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
    f="$HOME/.claude/sessions/$p.json"
    [ -f "$f" ] && printf 'c\t%s\t%s\n' "$p" "$(tr -d '\n' < "$f")"
  done
fi
exit 0"#;

/// `$1` the terminal's process: every process under it and every pi, with
/// how long each has run, and where each pi runs. What [`guessed`] reads.
pub const GUESS: &str = r#"root=$1
printf 'now\t%s\n' "$(date +%s)"
printf 'home\t%s\n' "$(cd "$HOME" 2>/dev/null && pwd -P || printf %s "$HOME")"
case $root in ''|*[!0-9]*) exit 0;; esac
procs=$(ps -A -ww -o pid= -o ppid= -o etime= -o args= 2>/dev/null | awk -v root="$root" '
function base(w) { sub(/.*\//, "", w); return w }
function secs(e,  p, n, d, s, i) { d = 0; if (split(e, p, "-") == 2) { d = p[1]; e = p[2] } n = split(e, p, ":"); s = 0; for (i = 1; i <= n; i++) s = s * 60 + p[i]; return d * 86400 + s }
{ n++; pid[n] = $1; pp[n] = $2; age[n] = secs($3); a = base($4); b = base($5); pi[n] = (a == "pi" || ((a == "node" || a == "bun") && (b == "pi" || b == "pi.js"))) }
END {
  under[root] = 1; more = 1
  while (more) { more = 0; for (i = 1; i <= n; i++) if (!(pid[i] in under) && (pp[i] in under)) { under[pid[i]] = 1; more = 1 } }
  for (i = 1; i <= n; i++) if ((pid[i] in under) || pi[i]) printf "p\t%s\t%s\t%d\t%d\n", pid[i], pp[i], pi[i], age[i]
}')
[ -n "$procs" ] || exit 0
printf '%s\n' "$procs"
pis=$(printf '%s\n' "$procs" | awk -F'\t' '$4 == 1 { printf "%s%s", s, $2; s = "," }')
[ -n "$pis" ] || exit 0
if command -v lsof >/dev/null 2>&1; then
  lsof -nP -w -a -d cwd -p "$pis" -Fpn 2>/dev/null | awk '/^p/ { p = substr($0, 2) } /^n/ { printf "d\t%s\t%s\n", p, substr($0, 2) }'
else
  for p in $(printf %s "$pis" | tr , ' '); do d=$(readlink "/proc/$p/cwd" 2>/dev/null) && printf 'd\t%s\t%s\n' "$p" "$d"; done
fi
exit 0"#;

/// `$1` a folder: now, and its session file written last, and when.
pub const NEWEST: &str = r#"f=$(ls -t "$1" 2>/dev/null | grep '\.jsonl$' | head -n 1)
[ -n "$f" ] || exit 0
t=$(stat -c %Y "$1/$f" 2>/dev/null || stat -f %m "$1/$f" 2>/dev/null)
printf '%s\t%s\t%s/%s\n' "$(date +%s)" "$t" "$1" "$f"
exit 0"#;

/// A session file, and whether it is only a guess.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub path: String,
    pub guessed: bool,
}

#[derive(Debug, PartialEq)]
enum Found {
    Id(String),
    Path(String),
    NotYet,
    Unknown(String),
}

/// The session file of the agent `asked` is about; None: nothing said yet.
pub fn session(src: &mut impl Source, asked: &Asked) -> Result<Option<Session>, String> {
    let h = asked.harness;
    let pid = asked.pid.ok_or("its terminal's process isn't known")?;
    let found = match h {
        Harness::Pi => match src.reported(&asked.terminal, pid)? {
            Some(words) => told(words),
            None => return guess(src, pid),
        },
        _ => held(h, pid, &src.sh(LOOK, &[h.name().into(), pid.to_string()])?),
    };
    let path = match found {
        Found::Id(id) if is_id(&id) => Some(src.sh(FIND, &[h.name().into(), id])?).filter(|p| p.ends_with(".jsonl")),
        Found::Id(id) => return Err(format!("{id:?} is no session's id")),
        Found::Path(path) => Some(path),
        Found::NotYet => None,
        Found::Unknown(why) => return Err(why),
    };
    Ok(path.map(|path| Session { path, guessed: false }))
}

/// A pi that never told its session (its terminal gives it no
/// OSC7577_TOKEN, as one an older hc made): the session file of its
/// folder written last, when it is the only pi there and the file was
/// written since it started. Another pi in the folder (in a terminal or
/// not) and it is not guessed: it could be that one's.
fn guess(src: &mut impl Source, root: u32) -> Result<Option<Session>, String> {
    let never = "pi never told this terminal its session (its terminal gives it no OSC7577_TOKEN, as one an older hc made)";
    let f = facts(&src.sh(GUESS, &[root.to_string()])?);
    let me = nearest(&f, root, "pi").map_err(|why| format!("{never}, and {why}"))?;
    let Some(cwd) = f.cwd.get(&me) else { return Err(format!("{never}, and where it runs isn't known")) };
    let others = f.procs.iter().filter(|(p, (_, runs))| *runs && **p != me && f.cwd.get(p).is_none_or(|c| c == cwd)).count();
    if others > 0 {
        return Err(format!("{never}, and {others} other pi run in {cwd}, so it can't be guessed"));
    }
    let folder = format!("{}/.pi/agent/sessions/{}", f.home, crate::folder(cwd));
    let newest = src.sh(NEWEST, &[folder])?;
    let mut fields = newest.trim_end_matches('\n').splitn(3, '\t');
    let (Some(now), Some(written), Some(path)) = (fields.next(), fields.next(), fields.next()) else { return Ok(None) };
    let (Ok(now), Ok(written)) = (now.parse::<u64>(), written.parse::<u64>()) else { return Ok(None) };
    let started = now.saturating_sub(f.age.get(&me).copied().unwrap_or(u64::MAX));
    // ps says how long, to the second: a second's slack.
    Ok((written + 1 >= started).then(|| Session { path: path.to_owned(), guessed: true }))
}

fn is_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn told(words: Vec<Vec<String>>) -> Found {
    let sessions: BTreeSet<&String> = words
        .iter()
        .filter(|w| w.first().is_some_and(|p| p.rsplit('/').next() == Some("pi")))
        .filter_map(|w| w.iter().position(|a| a == "--session").and_then(|i| w.get(i + 1)))
        .collect();
    match sessions.into_iter().collect::<Vec<_>>()[..] {
        [] => Found::NotYet,
        [path] if path.starts_with('/') => Found::Path(path.clone()),
        [id] => Found::Id(id.clone()),
        ref more => Found::Unknown(format!("pi told of {} sessions", more.len())),
    }
}

#[derive(Default)]
struct Facts {
    home: String,
    /// pid: (parent, whether it runs the harness).
    procs: HashMap<u32, (u32, bool)>,
    /// Seconds each has run, and where each pi runs (`GUESS`).
    age: HashMap<u32, u64>,
    cwd: HashMap<u32, String>,
    open: Vec<(u32, String)>,
    subagents: BTreeSet<String>,
    claude: Vec<(u32, String)>,
}

fn facts(text: &str) -> Facts {
    let mut f = Facts::default();
    for line in text.lines() {
        let Some((kind, rest)) = line.split_once('\t') else { continue };
        let pid_and = |rest: &str| rest.split_once('\t').and_then(|(p, more)| Some((p.parse::<u32>().ok()?, more.to_owned())));
        match kind {
            "home" => f.home = rest.to_owned(),
            "p" => {
                if let Some((p, more)) = pid_and(rest) {
                    let mut more = more.split('\t');
                    if let (Some(Ok(pp)), Some(runs)) = (more.next().map(str::parse), more.next()) {
                        f.procs.insert(p, (pp, runs == "1"));
                    }
                    if let Some(Ok(age)) = more.next().map(str::parse) {
                        f.age.insert(p, age);
                    }
                }
            }
            "d" => {
                if let Some((p, cwd)) = pid_and(rest) {
                    f.cwd.insert(p, cwd);
                }
            }
            "f" => f.open.extend(pid_and(rest)),
            "x" => {
                if let Some((path, source)) = rest.rsplit_once('\t')
                    && source.contains("subagent")
                {
                    f.subagents.insert(path.to_owned());
                }
            }
            "c" => {
                if let Some((p, json)) = pid_and(rest)
                    && let Ok(v) = serde_json::from_str::<serde_json::Value>(&json)
                    && v["pid"].as_u64() == Some(u64::from(p))
                    && let Some(id) = v["sessionId"].as_str()
                {
                    f.claude.push((p, id.to_owned()));
                }
            }
            _ => {}
        }
    }
    f
}

/// The agent nearest the terminal's process `root`: not another of its
/// kind under it, nor one of two side by side.
fn nearest(f: &Facts, root: u32, name: &str) -> Result<u32, String> {
    let depth = |mut p: u32| {
        let mut d = 0;
        while p != root {
            let (pp, _) = f.procs.get(&p).filter(|_| d < 64)?;
            (p, d) = (*pp, d + 1);
        }
        Some(d)
    };
    let runs: Vec<(u32, usize)> = f.procs.iter().filter(|(_, (_, r))| *r).filter_map(|(p, _)| Some((*p, depth(*p)?))).collect();
    let Some(near) = runs.iter().map(|r| r.1).min() else { return Err(format!("no {name} running in the terminal")) };
    let nearest: Vec<u32> = runs.iter().filter(|r| r.1 == near).map(|r| r.0).collect();
    match nearest[..] {
        [agent] => Ok(agent),
        _ => Err(format!("{} {name} running in the terminal side by side", nearest.len())),
    }
}

/// What the agent nearest the terminal's process holds, not what another
/// of its kind under it holds.
fn held(h: Harness, root: u32, look: &str) -> Found {
    let f = facts(look);
    let name = h.name();
    let agent = match nearest(&f, root, name) {
        Ok(agent) => agent,
        Err(why) => return Found::Unknown(why),
    };
    let mut tree = vec![agent];
    let mut i = 0;
    while i < tree.len() {
        let p = tree[i];
        tree.extend(f.procs.iter().filter(|(q, (pp, runs))| *pp == p && !runs && !tree.contains(q)).map(|(q, _)| *q).collect::<Vec<_>>());
        i += 1;
    }
    let open = f.open.iter().filter(|(p, _)| tree.contains(p)).map(|(_, path)| path);
    let presence = format!("{}/.gemini/antigravity-cli/presence/", f.home);
    let found: BTreeSet<String> = match h {
        Harness::Agy => open.filter_map(|path| Some(path.strip_prefix(&presence)?.strip_suffix(".lock")?.to_lowercase())).collect(),
        Harness::Codex => open.filter(|path| path.contains("/rollout-") && path.ends_with(".jsonl") && !f.subagents.contains(*path)).cloned().collect(),
        _ => f.claude.iter().filter(|(p, _)| tree.contains(p)).map(|(_, id)| id.clone()).collect(),
    };
    let mut found = found.into_iter();
    match (found.next(), found.len()) {
        (None, _) => Found::NotYet,
        (Some(path), 0) if h == Harness::Codex => Found::Path(path),
        (Some(id), 0) => Found::Id(id),
        (_, more) => Found::Unknown(format!("{name} holds {} sessions", more + 1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGY: &str = "home\t/h\np\t10\t1\t0\np\t11\t10\t1\np\t12\t11\t0\n";
    const LOCKS: &str = "/h/.gemini/antigravity-cli/presence";

    #[test]
    fn agy_is_in_the_conversation_whose_lock_it_holds() {
        let held_ = format!("{AGY}f\t11\t{LOCKS}/2608DE24-164f-4e1e.lock\n");
        assert_eq!(held(Harness::Agy, 10, &held_), Found::Id("2608de24-164f-4e1e".into()));
        // Held by its child: still its own.
        assert_eq!(held(Harness::Agy, 10, &format!("{AGY}f\t12\t{LOCKS}/ab-1.lock\n")), Found::Id("ab-1".into()));
        assert_eq!(held(Harness::Agy, 10, AGY), Found::NotYet);
        assert!(matches!(held(Harness::Agy, 10, &format!("{held_}f\t11\t{LOCKS}/ab-2.lock\n")), Found::Unknown(_)));
        assert_eq!(held(Harness::Agy, 10, &format!("{AGY}f\t11\t/elsewhere/presence/ab-1.lock\n")), Found::NotYet);
    }

    #[test]
    fn the_agent_is_the_one_nearest_the_terminal_and_never_one_of_two() {
        // A shell (10) running agy (11), which runs another agy (13).
        let nested = format!("home\t/h\np\t10\t1\t0\np\t11\t10\t1\np\t13\t11\t1\nf\t13\t{LOCKS}/sub-1.lock\nf\t11\t{LOCKS}/top-1.lock\n");
        assert_eq!(held(Harness::Agy, 10, &nested), Found::Id("top-1".into()));
        let two = format!("home\t/h\np\t10\t1\t0\np\t11\t10\t1\np\t12\t10\t1\nf\t11\t{LOCKS}/a-1.lock\n");
        assert!(matches!(held(Harness::Agy, 10, &two), Found::Unknown(_)));
        assert!(matches!(held(Harness::Agy, 10, "home\t/h\np\t10\t1\t0\n"), Found::Unknown(_)));
        assert!(matches!(held(Harness::Agy, 10, "home\t/h\n"), Found::Unknown(_)));
        // Not under the terminal's process.
        assert!(matches!(held(Harness::Agy, 10, "home\t/h\np\t10\t1\t0\np\t11\t99\t1\n"), Found::Unknown(_)));
    }

    #[test]
    fn codex_is_in_the_rollout_it_holds_not_its_sub_agents() {
        let r = "/h/.codex/sessions/2026/12/05/rollout-2026-12-05T00-33-25-01a2.jsonl";
        let s = "/h/.codex/sessions/2026/12/05/rollout-2026-12-05T00-40-00-01b3.jsonl";
        let base = format!("home\t/h\np\t20\t1\t1\nf\t20\t{r}\nx\t{r}\t\"source\":\"cli\"\n");
        assert_eq!(held(Harness::Codex, 20, &base), Found::Path(r.into()));
        let with_sub = format!("{base}f\t20\t{s}\nx\t{s}\t\"source\":{{\"subagent\":{{\"thread_spawn\":{{}}}}}}\n");
        assert_eq!(held(Harness::Codex, 20, &with_sub), Found::Path(r.into()));
        assert!(matches!(held(Harness::Codex, 20, &format!("{base}f\t20\t{s}\nx\t{s}\t\"source\":\"exec\"\n")), Found::Unknown(_)));
        assert_eq!(held(Harness::Codex, 20, "home\t/h\np\t20\t1\t1\n"), Found::NotYet);
    }

    #[test]
    fn claude_is_in_the_session_its_own_file_names() {
        let file = |pid: u32| format!("home\t/h\np\t30\t1\t0\np\t31\t30\t1\nc\t31\t{{\"pid\": {pid},\t\"sessionId\": \"0b5e-c1\", \"procStart\": \"x\"}}\n");
        assert_eq!(held(Harness::Claude, 30, &file(31)), Found::Id("0b5e-c1".into()));
        assert_eq!(held(Harness::Claude, 30, &file(77)), Found::NotYet);
    }

    #[test]
    fn pi_is_in_the_session_it_told_the_terminal_to_resume() {
        let w = |argv: &[&str]| vec![argv.iter().map(|a| (*a).to_owned()).collect()];
        assert_eq!(told(w(&["pi", "--session", "01a2-c0ca", "--append-system-prompt", "x"])), Found::Id("01a2-c0ca".into()));
        assert_eq!(told(w(&["/usr/local/bin/pi", "--session", "/s/a.jsonl"])), Found::Path("/s/a.jsonl".into()));
        assert_eq!(told(w(&["codex", "resume", "x"])), Found::NotYet);
        assert_eq!(told(vec![]), Found::NotYet);
        let two = vec![vec!["pi".into(), "--session".into(), "a".into()], vec!["pi".into(), "--session".into(), "b".into()]];
        assert!(matches!(told(two), Found::Unknown(_)));
    }

    /// What `GUESS` and `NEWEST` print, as a pi's terminal would have them.
    struct Machine {
        procs: String,
        newest: String,
        asked: Vec<String>,
    }

    impl Source for Machine {
        fn sh(&mut self, script: &str, args: &[String]) -> Result<String, String> {
            self.asked.extend(args.iter().cloned());
            Ok(if script == GUESS { self.procs.clone() } else { self.newest.clone() })
        }
        fn reported(&mut self, _: &str, _: u32) -> Result<Option<Vec<Vec<String>>>, String> {
            Ok(None)
        }
        fn lines(&mut self, _: &str) -> Result<usize, String> {
            Ok(0)
        }
        fn read(&mut self, _: &str, _: usize) -> Result<(String, usize), String> {
            Ok((String::new(), 0))
        }
    }

    /// A shell (40) running pi (41) for 100 seconds in /w/nova, at 1000.
    const PI: &str = "now\t1000\nhome\t/h\np\t40\t1\t0\t500\np\t41\t40\t1\t100\nd\t41\t/w/nova\n";

    fn guessed(procs: &str, newest: &str) -> (Result<Option<Session>, String>, Vec<String>) {
        let mut m = Machine { procs: procs.into(), newest: newest.into(), asked: Vec::new() };
        let asked = Asked { harness: Harness::Pi, terminal: "t7".into(), pid: Some(40), ..Asked::default() };
        (session(&mut m, &asked), m.asked)
    }

    #[test]
    fn a_pi_that_never_told_is_guessed_at_only_alone_in_its_folder() {
        let file = "/h/.pi/agent/sessions/--w-nova--/s1.jsonl";
        let (got, asked) = guessed(PI, &format!("1000\t950\t{file}\n"));
        assert_eq!(got, Ok(Some(Session { path: file.into(), guessed: true })));
        assert_eq!(asked, ["40", "/h/.pi/agent/sessions/--w-nova--"]);
        // Written before it started (at 900): not its; a second's slack.
        assert_eq!(guessed(PI, &format!("1000\t898\t{file}\n")).0, Ok(None));
        assert!(guessed(PI, &format!("1000\t899\t{file}\n")).0.unwrap().is_some());
        assert_eq!(guessed(PI, "").0, Ok(None));
        // Another pi there, in a terminal or not, or one whose folder isn't
        // known: not guessed. One elsewhere changes nothing.
        let not = |procs: String| guessed(&procs, &format!("1000\t950\t{file}\n")).0.unwrap_err();
        assert!(not(format!("{PI}p\t77\t1\t1\t9\nd\t77\t/w/nova\n")).contains("1 other pi run in /w/nova"));
        assert!(not(format!("{PI}p\t77\t1\t1\t9\n")).contains("1 other pi"));
        assert!(guessed(&format!("{PI}p\t77\t1\t1\t9\nd\t77\t/w/ops\n"), &format!("1000\t950\t{file}\n")).0.unwrap().is_some());
        // No pi in the terminal, or where it runs not known.
        assert!(not("now\t1000\nhome\t/h\np\t40\t1\t0\t500\n".into()).contains("no pi running in the terminal"));
        assert!(not("now\t1000\nhome\t/h\np\t40\t1\t0\t500\np\t41\t40\t1\t100\n".into()).contains("where it runs isn't known"));
    }
}
