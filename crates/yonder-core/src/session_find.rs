//! Finding a persistent bot's session id in the files its harness writes,
//! so that `pause` / `resume` go on with the same conversation without
//! `yonder bot session`. Only codex, pi and claude, only while the ledger
//! has no session for the bot; one found is never written over (only
//! `bot session` and `bot reset --yes` change it). Rather none than a
//! wrong one: a file counts only if its header's id is well formed, its
//! cwd is the bot's (the real path, byte for byte), its time is not before
//! the run started (less 2 s), and no other bot has the id; exactly one
//! such id is taken. Only the first lines of the newest few files are
//! read, only into memory: nothing of them is logged or printed.

use std::ffi::OsStr;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::Deserialize;
use yonder_model::{BotDef, BotKind, BotRunState};

use crate::botrun::{hc_cwd, log_event};
use crate::hc::HcBots;
use crate::store::Store;
use crate::when;

/// A file counts from this long before its run started.
pub const SLACK_SECS: i64 = 2;
/// The newest files looked at, each up to its first `LINES` lines.
pub const MAX_FILES: usize = 20;
pub const LINES: usize = 10;
/// At the end of a start: looked for once a second, this long at most.
pub const START_WAIT: Duration = Duration::from_secs(5);
/// The most of a file's head read here (a codex header is a few KB).
const MAX_HEAD: u64 = 1 << 20;

/// The harnesses whose sessions are found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harness {
    Codex,
    Pi,
    Claude,
}

impl Harness {
    /// `def`'s, by its harness's file name; none for pi given its own
    /// `--session-dir` (its files are not where they are looked for).
    pub fn of(def: &BotDef) -> Option<Harness> {
        match Path::new(&def.harness).file_name()?.to_str()? {
            "codex" => Some(Harness::Codex),
            "pi" if !def.args.iter().any(|a| a == "--session-dir" || a.starts_with("--session-dir=")) => Some(Harness::Pi),
            "claude" => Some(Harness::Claude),
            _ => None,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Harness::Codex => "codex",
            Harness::Pi => "pi",
            Harness::Claude => "claude",
        }
    }

    /// The lines of a file its header is in.
    fn lines(self) -> usize {
        if self == Harness::Claude { LINES } else { 1 }
    }
}

/// What a session file's header says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Head {
    pub id: String,
    pub cwd: String,
    /// Unix seconds.
    pub time: i64,
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    cwd: Option<String>,
    timestamp: Option<String>,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Payload {
    id: Option<String>,
    session_id: Option<String>,
    cwd: Option<String>,
    timestamp: Option<String>,
}

/// The header in a file's first lines, as `harness` writes it: codex's
/// first line `session_meta` (`payload.id`, else `payload.session_id`),
/// pi's first line `session`, claude's first line with `sessionId`, `cwd`
/// and `timestamp`, every `sessionId` in them the same. Only those fields
/// are read.
pub fn head_of(harness: Harness, lines: &[String]) -> Option<Head> {
    let parse = |l: &String| serde_json::from_str::<Line>(l).ok();
    let head = |id: Option<String>, cwd: Option<String>, t: Option<String>| Some(Head { id: id?, cwd: cwd?, time: rfc3339(&t?)? });
    match harness {
        Harness::Codex => {
            let line = parse(lines.first()?)?;
            let p = line.payload.filter(|_| line.kind.as_deref() == Some("session_meta"))?;
            head(p.id.or(p.session_id), p.cwd, p.timestamp)
        }
        Harness::Pi => {
            let line = parse(lines.first()?).filter(|l| l.kind.as_deref() == Some("session"))?;
            head(line.id, line.cwd, line.timestamp)
        }
        Harness::Claude => {
            let parsed: Vec<Line> = lines.iter().take(LINES).filter_map(parse).collect();
            let mut ids = parsed.iter().filter_map(|l| l.session_id.as_deref());
            let first = ids.next()?;
            if ids.any(|id| id != first) {
                return None;
            }
            let l = parsed.into_iter().find(|l| l.session_id.is_some() && l.cwd.is_some() && l.timestamp.is_some())?;
            head(l.session_id, l.cwd, l.timestamp)
        }
    }
}

/// `YYYY-MM-DDTHH:MM:SS[.fraction]` and `Z` or `±HH:MM`, as Unix seconds.
pub fn rfc3339(s: &str) -> Option<i64> {
    if !s.is_ascii() || s.len() < 20 {
        return None;
    }
    let (base, rest) = s.split_at(19);
    let rest = match rest.strip_prefix('.') {
        Some(frac) if frac.starts_with(|c: char| c.is_ascii_digit()) => frac.trim_start_matches(|c: char| c.is_ascii_digit()),
        Some(_) => return None,
        None => rest,
    };
    let offset = match rest.as_bytes() {
        b"Z" | b"z" => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] if [h1, h2, m1, m2].iter().all(|c| c.is_ascii_digit()) => {
            let n = |a: &u8, b: &u8| i64::from(a - b'0') * 10 + i64::from(b - b'0');
            let secs = n(h1, h2) * 3600 + n(m1, m2) * 60;
            if *sign == b'-' { -secs } else { secs }
        }
        _ => return None,
    };
    Some(when::parse_utc(&format!("{base}Z"))? - offset)
}

/// `^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$`: safe as an argument of the next start.
pub fn valid_id(id: &str) -> bool {
    id.len() <= 128
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// pi's directory name for sessions in `real_cwd`: `/srv/work/ops` is
/// `--srv-work-ops--`.
pub fn pi_dir(real_cwd: &str) -> String {
    let inner: String = real_cwd.strip_prefix('/').unwrap_or(real_cwd).chars().map(|c| if matches!(c, '/' | '\\' | ':') { '-' } else { c }).collect();
    format!("--{inner}--")
}

/// What the files said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    None,
    One(String),
    /// This many different ids would do: none is taken.
    Many(usize),
}

/// The ids among `heads` that count for a run in `real_cwd` started at
/// `started`; `taken`: whether another bot has an id.
pub fn judge(heads: &[Head], real_cwd: &str, started: i64, taken: impl Fn(&str) -> bool) -> Found {
    let mut ids: Vec<&str> = Vec::new();
    for h in heads {
        if valid_id(&h.id) && h.cwd == real_cwd && h.time >= started - SLACK_SECS && !taken(&h.id) && !ids.contains(&h.id.as_str()) {
            ids.push(&h.id);
        }
    }
    match ids.as_slice() {
        [] => Found::None,
        [one] => Found::One((*one).to_owned()),
        many => Found::Many(many.len()),
    }
}

/// When a session is looked for: at the end of a start (`bot start`,
/// `resume`, `reset`), by `bot status`, before `bot pause` / `stop`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Start,
    Status,
    Ending,
}

/// Looks for `def`'s session if it is a persistent bot of a harness whose
/// files are known, has none in the ledger, and its run is ready; records
/// the one found (`bots.log`: `reason=captured:<id>`; more than one,
/// `ambiguous:<n>`, but not for `When::Status`). Nothing that goes wrong
/// here fails the command: it is as if none were found. `user_home` is
/// the user's HOME here (for a bot here).
pub fn capture(store: &Store, hc: &HcBots, def: &BotDef, home: &Path, user_home: Option<&OsStr>, at: When) -> Option<String> {
    let name = def.name.as_str();
    let harness = Harness::of(def).filter(|_| def.kind == BotKind::Persistent)?;
    if store.session(name).ok()?.is_some() {
        return None;
    }
    let run = store.bot_run(name).ok()??;
    if run.state != BotRunState::Ready {
        return None;
    }
    let started = when::parse_utc(&run.started_at)?;
    let user_home = user_home.map(|h| h.to_os_string());
    let cwd = hc_cwd(def, None, user_home.as_ref(), Path::new("/")).ok()??;
    let deadline = Instant::now() + START_WAIT;
    let found = loop {
        // Not to be looked at (hc not reached, no cwd): it will not be in a few seconds either.
        let Some((real, heads)) = look(harness, def, &cwd, user_home.as_deref(), started, hc) else {
            break Found::None;
        };
        let found = judge(&heads, &real, started, |id| store.session_of_another(name, id).unwrap_or(true));
        if at != When::Start || found != Found::None || Instant::now() >= deadline {
            break found;
        }
        std::thread::sleep(Duration::from_secs(1).min(deadline.saturating_duration_since(Instant::now())));
    };
    match found {
        Found::One(id) => {
            if !store.set_session_if_none(name, &id, when::now()).ok()? {
                return None;
            }
            log_event(home, name, "session", Some(&run.address), Some(&format!("captured:{id}")));
            Some(id)
        }
        Found::Many(n) if at != When::Status => {
            log_event(home, name, "session", Some(&run.address), Some(&format!("ambiguous:{n}")));
            None
        }
        _ => None,
    }
}

/// The bot's real cwd where it runs, and the headers of the newest files
/// there may be its session; None if they could not be looked at.
fn look(harness: Harness, def: &BotDef, cwd: &str, user_home: Option<&OsStr>, started: i64, hc: &HcBots) -> Option<(String, Vec<Head>)> {
    if def.machine == "local" {
        let real = std::fs::canonicalize(cwd).ok()?.to_str()?.to_owned();
        let heads = local_files(harness, Path::new(user_home?), &real, started).iter().filter_map(|p| head_of(harness, &read_head(p, harness.lines()))).collect();
        return Some((real, heads));
    }
    let minutes = ((when::now() - started + SLACK_SECS).max(0) + 59) / 60 + 1;
    let argv: Vec<String> = ["/bin/sh", "-c", FIND_THERE, "yonder-session", cwd, harness.word(), &minutes.to_string()].map(String::from).into();
    let out = hc.exec_on(&def.machine, &argv).ok()?;
    let (real, files) = parse_there(&String::from_utf8_lossy(&out))?;
    Some((real, files.iter().filter_map(|lines| head_of(harness, lines)).collect()))
}

/// The files here that may be a session in `real_cwd`, modified since
/// the run started (less the slack): the newest `MAX_FILES`.
fn local_files(harness: Harness, user_home: &Path, real_cwd: &str, started: i64) -> Vec<PathBuf> {
    let mut found = Vec::new();
    match harness {
        Harness::Codex => walk(&user_home.join(".codex/sessions"), usize::MAX, &mut found, &|n| n.starts_with("rollout-") && n.ends_with(".jsonl")),
        Harness::Pi => walk(&user_home.join(".pi/agent/sessions").join(pi_dir(real_cwd)), 0, &mut found, &|n| n.ends_with(".jsonl")),
        // In the folders in projects/, not in projects/ itself.
        Harness::Claude => {
            for dir in std::fs::read_dir(user_home.join(".claude/projects")).into_iter().flatten().flatten() {
                if dir.file_type().is_ok_and(|t| t.is_dir()) {
                    walk(&dir.path(), 0, &mut found, &|n| n.ends_with(".jsonl"));
                }
            }
        }
    }
    let since = started - SLACK_SECS;
    let mut recent: Vec<(i64, PathBuf)> = found
        .into_iter()
        .filter_map(|p| {
            let modified = std::fs::symlink_metadata(&p).ok()?.modified().ok()?;
            let secs = modified.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
            (secs >= since).then_some((secs, p))
        })
        .collect();
    recent.sort_by_key(|r| std::cmp::Reverse(r.0));
    recent.into_iter().take(MAX_FILES).map(|(_, p)| p).collect()
}

/// The regular files under `dir` (at most `depth` directories down) whose
/// name `wanted` takes; symbolic links are not followed.
fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>, wanted: &dyn Fn(&str) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && depth > 0 {
            walk(&entry.path(), depth - 1, found, wanted);
        } else if kind.is_file() && entry.file_name().to_str().is_some_and(wanted) {
            found.push(entry.path());
        }
    }
}

/// The first `n` lines of the file at `path` (fewer if it is shorter, or
/// stops being text, or its head is over `MAX_HEAD`).
fn read_head(path: &Path, n: usize) -> Vec<String> {
    let Ok(file) = std::fs::File::open(path) else { return Vec::new() };
    let mut reader = std::io::BufReader::new(std::io::Read::take(file, MAX_HEAD));
    let mut lines = Vec::new();
    while lines.len() < n {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => lines.push(line.trim_end_matches(['\n', '\r']).to_owned()),
        }
    }
    lines
}

/// Run with `hc exec --on <machine>`, its arguments (never pasted into it)
/// the bot's cwd as hc's `--cwd` takes it, the harness and how many
/// minutes back to look: from the machine's home it goes to the cwd and
/// prints `R <pwd -P>`; then for each of the newest 20 files there that
/// may be a session, modified in those minutes, `F <path>` and its header
/// lines (the first, claude's first 10), each as `L <line>`. Exit 10: the
/// cwd is not there.
pub const FIND_THERE: &str = concat!(
    r#"cd -- "$HOME" 2>/dev/null; cd -- "$1" 2>/dev/null || exit 10; r=$(pwd -P) || exit 10; n=$3; printf 'R %s\n' "$r"; "#,
    r#"case $2 in codex) d=$HOME/.codex/sessions; k=1; set -- -name 'rollout-*.jsonl';; "#,
    r#"pi) d=$HOME/.pi/agent/sessions/--$(printf %s "$r" | sed -e 's|^/||' -e 's|[/\\:]|-|g')--; k=1; set -- -maxdepth 1 -name '*.jsonl';; "#,
    r#"claude) d=$HOME/.claude/projects; k=10; set -- -mindepth 2 -maxdepth 2 -name '*.jsonl';; *) exit 0;; esac; "#,
    r#"[ -d "$d" ] || exit 0; find "$d" "$@" -type f -mmin "-$n" -exec ls -t {} + 2>/dev/null | head -n 20 | "#,
    r#"while IFS= read -r f; do printf 'F %s\n' "$f"; awk -v k="$k" 'NR>k{exit} {print "L " $0}' "$f" 2>/dev/null; done"#,
);

/// What `FIND_THERE` printed: the real cwd, and each file's lines. None
/// without the cwd.
pub fn parse_there(out: &str) -> Option<(String, Vec<Vec<String>>)> {
    let mut real = None;
    let mut files: Vec<Vec<String>> = Vec::new();
    for line in out.lines() {
        if let Some(r) = line.strip_prefix("R ") {
            real.get_or_insert_with(|| r.to_owned());
        } else if line.starts_with("F ") && real.is_some() {
            files.push(Vec::new());
        } else if let (Some(l), Some(file)) = (line.strip_prefix("L "), files.last_mut()) {
            file.push(l.to_owned());
        }
    }
    Some((real?, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_795_668_322; // 2026-11-26T04:45:22Z
    const TS: &str = "2026-11-26T04:45:22.123Z";

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|l| (*l).to_owned()).collect()
    }

    fn def(harness: &str, args: &[&str]) -> BotDef {
        BotDef {
            name: "ops".into(),
            description: "x".into(),
            kind: BotKind::Persistent,
            machine: "local".into(),
            cwd: Some("/tmp/example".into()),
            harness: harness.into(),
            model: None,
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            memory_id: None,
            env: Vec::new(),
            lead: false,
        }
    }

    #[test]
    fn harnesses_are_known_by_their_file_name() {
        assert_eq!(Harness::of(&def("/opt/bin/codex", &[])), Some(Harness::Codex));
        assert_eq!(Harness::of(&def("claude", &[])), Some(Harness::Claude));
        assert_eq!(Harness::of(&def("pi", &["--model", "m"])), Some(Harness::Pi));
        assert_eq!(Harness::of(&def("pi", &["--session-dir", "/tmp/example/s"])), None);
        assert_eq!(Harness::of(&def("pi", &["--session-dir=/tmp/example/s"])), None);
        assert_eq!(Harness::of(&def("/bin/sh", &[])), None);
        assert_eq!(Harness::of(&def("codex-old", &[])), None);
    }

    #[test]
    fn the_three_headers_are_read() {
        let long = "x".repeat(5000);
        let codex = format!(
            r#"{{"type":"session_meta","timestamp":"{TS}","payload":{{"id":"019a-c","session_id":"other","cwd":"/srv/work/ops","timestamp":"{TS}","base_instructions":{{"text":"{long}"}}}}}}"#
        );
        let head = Head { id: "019a-c".into(), cwd: "/srv/work/ops".into(), time: T };
        assert_eq!(head_of(Harness::Codex, &[codex]), Some(head));
        // No payload.id: its session_id.
        let codex = format!(r#"{{"type":"session_meta","payload":{{"session_id":"s2","cwd":"/srv","timestamp":"{TS}"}}}}"#);
        assert_eq!(head_of(Harness::Codex, &[codex]).map(|h| h.id), Some("s2".into()));
        let pi = format!(r#"{{"type":"session","version":3,"id":"p1","timestamp":"{TS}","cwd":"/srv/work/ops"}}"#);
        assert_eq!(head_of(Harness::Pi, &[pi]).map(|h| (h.id, h.time)), Some(("p1".into(), T)));
        let claude = lines(&[
            r#"{"type":"mode","sessionId":"c1"}"#,
            r#"{"type":"file-history-snapshot"}"#,
            "not json",
            r#"{"type":"system","sessionId":"c1","cwd":"/srv/work/ops","timestamp":"2026-11-26T12:45:22+08:00"}"#,
        ]);
        assert_eq!(head_of(Harness::Claude, &claude), Some(Head { id: "c1".into(), cwd: "/srv/work/ops".into(), time: T }));
    }

    #[test]
    fn wrong_headers_are_none() {
        let bad = |h: Harness, text: &[&str]| assert_eq!(head_of(h, &lines(text)), None, "{text:?}");
        bad(Harness::Codex, &["{\"type\":\"session_meta\",\"payload\":{\"id\":"]);
        bad(Harness::Codex, &[r#"{"type":"event_msg","payload":{"id":"a","cwd":"/srv","timestamp":"2026-11-26T04:45:22Z"}}"#]);
        bad(Harness::Codex, &[r#"{"type":"session_meta","payload":{"id":"a","cwd":"/srv"}}"#]);
        bad(Harness::Codex, &[r#"{"type":"session_meta","payload":{"id":"a","cwd":"/srv","timestamp":"yesterday"}}"#]);
        bad(Harness::Codex, &[]);
        bad(Harness::Pi, &[r#"{"type":"message","id":"a","cwd":"/srv","timestamp":"2026-11-26T04:45:22Z"}"#]);
        bad(Harness::Pi, &[r#"{"type":"session","id":3,"cwd":"/srv","timestamp":"2026-11-26T04:45:22Z"}"#]);
        // Two sessions in one file's head: not taken.
        bad(Harness::Claude, &[r#"{"sessionId":"a"}"#, r#"{"sessionId":"b","cwd":"/srv","timestamp":"2026-11-26T04:45:22Z"}"#]);
        bad(Harness::Claude, &[r#"{"sessionId":"a","cwd":"/srv"}"#]);
    }

    #[test]
    fn times_and_ids() {
        assert_eq!(rfc3339("2026-11-26T04:45:22Z"), Some(T));
        assert_eq!(rfc3339("2026-11-26T04:45:22.5Z"), Some(T));
        assert_eq!(rfc3339("2026-11-25T23:45:22-05:00"), Some(T));
        for bad in ["2026-11-26T04:45:22", "2026-11-26T04:45:22.Z", "2026-11-26 04:45", "2026-11-26T04:45:22+0800", "2026-13-26T04:45:22Z"] {
            assert_eq!(rfc3339(bad), None, "{bad}");
        }
        for good in ["019a0000-0000-7000-8000-000000000001", "a", "A_b-9", &"a".repeat(128)] {
            assert!(valid_id(good), "{good}");
        }
        for bad in ["", "bad;id", "-a", "_a", "a b", "../a", "a/b", &"a".repeat(129), "é"] {
            assert!(!valid_id(bad), "{bad}");
        }
        assert_eq!(pi_dir("/srv/work/ops"), "--srv-work-ops--");
        assert_eq!(pi_dir("/c:\\x"), "--c--x--");
    }

    #[test]
    fn only_one_that_counts_is_taken() {
        let h = |id: &str, cwd: &str, time: i64| Head { id: id.into(), cwd: cwd.into(), time };
        let free = |_: &str| false;
        assert_eq!(judge(&[h("a", "/srv/ops", T)], "/srv/ops", T, free), Found::One("a".into()));
        // The slack: 2 s before the start, not 3.
        assert_eq!(judge(&[h("a", "/srv/ops", T - 2)], "/srv/ops", T, free), Found::One("a".into()));
        assert_eq!(judge(&[h("a", "/srv/ops", T - 3)], "/srv/ops", T, free), Found::None);
        // Not its cwd: below it, above it, or not the same bytes.
        for cwd in ["/srv/ops/sub", "/srv", "/srv/ops/", "/SRV/ops"] {
            assert_eq!(judge(&[h("a", cwd, T)], "/srv/ops", T, free), Found::None, "{cwd}");
        }
        assert_eq!(judge(&[h("bad;id", "/srv/ops", T)], "/srv/ops", T, free), Found::None);
        // Two: none; one id in two files is one.
        assert_eq!(judge(&[h("a", "/srv/ops", T), h("b", "/srv/ops", T + 1)], "/srv/ops", T, free), Found::Many(2));
        assert_eq!(judge(&[h("a", "/srv/ops", T), h("a", "/srv/ops", T + 1)], "/srv/ops", T, free), Found::One("a".into()));
        // Another bot's: not this one's, and the other may still be the one.
        let heads = [h("a", "/srv/ops", T), h("b", "/srv/ops", T)];
        assert_eq!(judge(&heads, "/srv/ops", T, |id| id == "a"), Found::One("b".into()));
    }

    #[test]
    fn what_the_script_there_prints_is_read() {
        let out = "R /home/me/bots/trainer\nF /home/me/.codex/sessions/2026/11/26/rollout-1.jsonl\nL {\"a\":1}\nF /x\nL one\nL two\njunk\n";
        let (real, files) = parse_there(out).unwrap();
        assert_eq!(real, "/home/me/bots/trainer");
        assert_eq!(files, [vec!["{\"a\":1}".to_owned()], vec!["one".to_owned(), "two".to_owned()]]);
        assert_eq!(parse_there("F /x\nL one\n"), None);
        assert_eq!(parse_there("").map(|(_, f)| f.len()), None);
    }

    #[test]
    fn the_script_finds_the_newest_heads_there() {
        let home = crate::test_dir("session-find-there");
        let work = home.join("bots/trainer");
        std::fs::create_dir_all(&work).unwrap();
        let real = std::fs::canonicalize(&work).unwrap().display().to_string();
        let pi = home.join(".pi/agent/sessions").join(pi_dir(&real));
        std::fs::create_dir_all(&pi).unwrap();
        std::fs::write(pi.join("s_p1.jsonl"), "{\"type\":\"session\"}\nsecond\n").unwrap();
        std::fs::write(pi.join("notes.txt"), "no\n").unwrap();
        let run = |harness: &str| {
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", FIND_THERE, "yonder-session", "bots/trainer", harness, "5"])
                .env("HOME", &home)
                .current_dir("/")
                .output()
                .unwrap();
            (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
        };
        let (code, out, err) = run("pi");
        assert_eq!((code, err.as_str()), (Some(0), ""));
        let (r, files) = parse_there(&out).unwrap();
        assert_eq!((r, files), (real.clone(), vec![vec!["{\"type\":\"session\"}".to_owned()]]));
        // No sessions at all: only where it is.
        assert_eq!(run("codex").1, format!("R {real}\n"));
        let gone = std::process::Command::new("/bin/sh").args(["-c", FIND_THERE, "x", "nowhere", "codex", "5"]).env("HOME", &home).output().unwrap();
        assert_eq!(gone.status.code(), Some(10));
        std::fs::remove_dir_all(home).unwrap();
    }
}
