//! A conversation carried to a screen (`yonder feed`): read and told on
//! the computer the session file is on, so what goes to the phone is
//! what it shows, not the file (an agy session's last [`TAIL`] lines
//! can be megabytes of tool output).
//!
//! An answer is JSON Lines ([`Out`]): `header`, then `log` (the file
//! and the cursor to pass back), then `unchanged`, or `splice` and its
//! `row`s; `error` when it failed; `end` last. Nothing is kept between
//! calls: the cursor says what the screen has (the file, the line its
//! rows start from, how many lines were read, a hash of each row), so
//! the file is told again from that line and only the rows from the
//! first that differs are sent (a tool's result landing later changes
//! the row of its call). `earlier` starts [`TAIL`] lines further back.
//! A row's tool calls come without what they were given and gave back
//! (an empty `input`, a result `""` once there is one): those are most of
//! a session, and shown only for one call, asked for by its id (`call`).

use serde::{Deserialize, Serialize};

use crate::locate::{Found, LOOK, is_id, pick};
use crate::{Call, FIND, Harness, Line, Read, Said, TAIL, Transcript};

/// What an answer says it speaks; a screen checks it.
pub const PROTOCOL: u32 = 1;

/// A line of an answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Out {
    Header { protocol: u32 },
    /// The session file (None: none yet), the cursor for the next call,
    /// and whether it began before the rows (`cut`: earlier can be read).
    Log { path: Option<String>, cursor: String, cut: bool },
    Unchanged,
    /// Rows from `at` on go; `count` rows are there after the `row`s
    /// that follow.
    Splice { at: usize, count: usize },
    Row(Line),
    /// One call whole, as asked for.
    Call(Call),
    Error { code: String, message: String },
    End { ok: bool },
}

/// Where a screen is: see the module's doc.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cursor {
    /// Whose session was looked for ([`key`]): another, looked for again.
    pub key: String,
    pub path: String,
    /// The line the rows start from (from 1; 0: none read).
    pub start: usize,
    /// Lines read whole (a line still being written is read again).
    pub whole: usize,
    /// Lines the file had.
    pub total: usize,
    pub rows: Vec<u32>,
}

impl Cursor {
    pub fn encode(&self) -> String {
        let rows: Vec<String> = self.rows.iter().map(|h| format!("{h:08x}")).collect();
        format!("1:{}:{}:{}:{}:{}:{}", self.key, self.start, self.whole, self.total, rows.join(","), self.path)
    }

    /// None when it is not one (another version's, cut short).
    pub fn decode(text: &str) -> Option<Cursor> {
        let mut parts = text.splitn(7, ':');
        if parts.next()? != "1" {
            return None;
        }
        let key = parts.next()?.to_owned();
        let mut n = || parts.next()?.parse::<usize>().ok();
        let (start, whole, total) = (n()?, n()?, n()?);
        let rows = parts.next()?;
        let rows = if rows.is_empty() { Vec::new() } else { rows.split(',').map(|h| u32::from_str_radix(h, 16).ok()).collect::<Option<_>>()? };
        Some(Cursor { key, path: parts.next()?.to_owned(), start, whole, total, rows })
    }
}

/// What the session file is read from: this computer's disk, or another
/// machine's through hc.
pub trait Source {
    /// Runs `script` ([`FIND`], [`LOOK`]) with `args` (`sh -c <script> sh
    /// <args>`) on the machine the session is on: what it printed.
    fn sh(&mut self, script: &str, args: &[String]) -> Result<String, String>;
    /// The process of terminal `terminal` (an address as hc has it).
    fn pid(&mut self, terminal: &str) -> Result<u32, String>;
    /// What the programs in `terminal` (its process `pid`) told it of how
    /// to resume them (their command lines; pi's: `pi --session <id>`),
    /// each still running; None when nothing of it is kept.
    fn reported(&mut self, terminal: &str, pid: u32) -> Result<Option<Vec<Vec<String>>>, String>;
    /// How many lines `path` has.
    fn lines(&mut self, path: &str) -> Result<usize, String>;
    /// `path`'s lines from `offset` (from 1, at most its lines) to its
    /// end, and how many it has.
    fn read(&mut self, path: &str, offset: usize) -> Result<(String, usize), String>;
}

/// Whose session a screen asks for: the terminal's harness, its label
/// (`alma.session`, may be empty), the terminal (its address, its
/// process if known) and its turn.
#[derive(Clone, Debug, Default)]
pub struct Asked {
    pub harness: Harness,
    pub label: String,
    pub terminal: String,
    pub pid: Option<u32>,
    pub turn: u64,
    pub cursor: Option<Cursor>,
    pub earlier: bool,
    /// One call, whole, instead of the rows: its id.
    pub call: Option<String>,
}

/// Which session is meant: the one the label names, else the one the
/// terminal's agent is in, looked for again each turn (a `/new`).
pub fn key(asked: &Asked) -> String {
    let named = asked.harness.id_in(&asked.label).is_some();
    let what = if named { format!("{:?}\n{}", asked.harness, asked.label) } else { format!("{:?}\n{}\n{}", asked.harness, asked.turn, asked.terminal) };
    format!("{:08x}", hash(what.as_bytes()))
}

/// FNV-1a, 32 bits: rows told apart, not kept safe.
fn hash(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |h, b| (h ^ u32::from(*b)).wrapping_mul(0x0100_0193))
}

fn row_hash(line: &Line) -> u32 {
    hash(serde_json::to_string(line).unwrap_or_default().as_bytes())
}

/// The answer to `asked`, whole: `header` to `end`.
pub fn answer(src: &mut impl Source, asked: &Asked) -> Vec<Out> {
    let mut out = vec![Out::Header { protocol: PROTOCOL }];
    match told(src, asked) {
        Ok(more) => {
            out.extend(more);
            out.push(Out::End { ok: true });
        }
        Err(Failed(code, message)) => {
            out.push(Out::Error { code: code.into(), message });
            out.push(Out::End { ok: false });
        }
    }
    out
}

/// Why an answer failed: `locate` (which session is not known) or
/// `read`, and what happened.
struct Failed(&'static str, String);

impl From<String> for Failed {
    fn from(message: String) -> Failed {
        Failed("read", message)
    }
}

/// The session file of the agent `asked` is about: the one its label
/// names, else the one it is in (see [`crate::locate`]); None while
/// there is none (nothing said yet).
fn locate(src: &mut impl Source, asked: &Asked) -> Result<Option<String>, Failed> {
    let h = asked.harness;
    let found = if let Some(id) = h.id_in(&asked.label) {
        Found::Id(id.to_owned())
    } else {
        let pid = match asked.pid {
            Some(pid) => pid,
            None => src.pid(&asked.terminal)?,
        };
        match h {
            Harness::Pi => told_by(src.reported(&asked.terminal, pid)?),
            _ => pick(h, pid, &src.sh(LOOK, &[h.name().into(), pid.to_string()])?),
        }
    };
    match found {
        Found::Id(id) => Ok(Some(src.sh(FIND, &[h.name().into(), id])?).filter(|p| p.ends_with(".jsonl"))),
        Found::Path(path) => Ok(Some(path)),
        Found::NotYet(_) => Ok(None),
        Found::Unknown(why) => Err(Failed("locate", format!("which session is its is not known: {why}"))),
    }
}

/// pi's session, from what the terminal's programs told it: `--session`.
pub fn told_by(words: Option<Vec<Vec<String>>>) -> Found {
    let Some(words) = words else { return Found::Unknown("pi never told the terminal its session (one started before it did)".into()) };
    let sessions: std::collections::BTreeSet<&str> = words
        .iter()
        .filter(|w| w.first().is_some_and(|p| p.rsplit('/').next() == Some("pi")))
        .filter_map(|w| w.iter().position(|a| a == "--session").and_then(|i| w.get(i + 1)))
        .map(String::as_str)
        .collect();
    match sessions.into_iter().collect::<Vec<_>>()[..] {
        [] => Found::NotYet("nothing said yet".into()),
        [id] if is_id(id) => Found::Id(id.to_owned()),
        [path] if path.starts_with('/') && path.ends_with(".jsonl") => Found::Path(path.to_owned()),
        [other] => Found::Unknown(format!("pi's session is {other:?}")),
        ref more => Found::Unknown(format!("pi told of {} sessions", more.len())),
    }
}

fn told(src: &mut impl Source, asked: &Asked) -> Result<Vec<Out>, Failed> {
    let key = key(asked);
    let before = asked.cursor.clone().filter(|c| c.key == key);
    let path = match before.as_ref().filter(|c| !c.path.is_empty()) {
        Some(c) => c.path.clone(),
        None => locate(src, asked)?.unwrap_or_default(),
    };
    if !path.ends_with(".jsonl") {
        let cursor = Cursor { key, ..Cursor::default() };
        return Ok(vec![Out::Log { path: None, cursor: cursor.encode(), cut: false }, Out::Splice { at: 0, count: 0 }]);
    }
    let before = before.filter(|c| c.path == path);
    let total = src.lines(&path)?;
    if let Some(c) = &before
        && !asked.earlier
        && asked.call.is_none()
        && total == c.total
        && c.whole == c.total
    {
        return Ok(vec![Out::Log { path: Some(path), cursor: c.encode(), cut: c.start > 1 }, Out::Unchanged]);
    }
    let tail = (total.saturating_sub(TAIL) + 1).max(1);
    // Shorter than read (made again): from its end, as at first.
    let kept = before.as_ref().filter(|c| c.start > 0 && total >= c.whole && c.start <= total.max(1));
    let mut start = kept.map_or(tail, |c| c.start);
    if asked.earlier {
        start = start.saturating_sub(TAIL).max(1);
    }
    let (mut text, total) = if total == 0 { (String::new(), 0) } else { src.read(&path, start)? };
    // A line still being written waits for the next call.
    text.truncate(text.rfind('\n').map_or(0, |i| i + 1));
    let whole = start - 1 + text.lines().count();
    let mut t = Transcript::new(asked.harness);
    t.take(&Read { text, first: start, lines: total });
    let rows = t.lines();
    if let Some(id) = &asked.call {
        let call = rows.iter().filter_map(|l| if let Said::Tools(calls) = &l.said { Some(calls) } else { None }).flatten().find(|c| c.id == *id);
        return call.map(|c| vec![Out::Call(c.clone())]).ok_or_else(|| format!("no call {id} in the lines read").into());
    }
    let rows: Vec<Line> = rows.into_iter().map(slim).collect();
    let hashes: Vec<u32> = rows.iter().map(row_hash).collect();
    let same_start = kept.filter(|c| c.start == start && !asked.earlier);
    let at = same_start.map_or(0, |c| c.rows.iter().zip(&hashes).take_while(|(a, b)| a == b).count());
    let cursor = Cursor { key, path: path.clone(), start, whole, total, rows: hashes };
    let log = Out::Log { path: Some(path), cursor: cursor.encode(), cut: start > 1 };
    if same_start.is_some_and(|c| c.rows.len() == rows.len() && at == rows.len()) {
        return Ok(vec![log, Out::Unchanged]);
    }
    let count = rows.len();
    let mut out = vec![log, Out::Splice { at, count }];
    out.extend(rows.into_iter().skip(at).map(Out::Row));
    Ok(out)
}

/// A row as it goes: its calls without what they were given and gave back.
fn slim(mut line: Line) -> Line {
    if let Said::Tools(calls) = &mut line.said {
        for c in calls {
            c.input.clear();
            if let Some(r) = &mut c.result {
                r.clear();
            }
        }
    }
    line
}

/// What a screen keeps of answers: the rows, whether they begin after
/// the session does, and the cursor to ask with next.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub rows: Vec<Line>,
    pub cut: bool,
    pub cursor: Option<String>,
    /// The session file (None: none yet).
    pub path: Option<String>,
}

impl Shown {
    /// Takes in an answer (its JSON Lines); whether the rows changed.
    /// An error, or an answer not of [`PROTOCOL`], changes nothing.
    pub fn take(&mut self, answer: &str) -> Result<bool, String> {
        let outs: Vec<Out> = answer.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).map_err(|e| format!("{e}: {l:.80}"))).collect::<Result<_, _>>()?;
        match outs.first() {
            Some(Out::Header { protocol: PROTOCOL }) => {}
            Some(Out::Header { protocol }) => return Err(format!("it speaks protocol {protocol}, this {PROTOCOL}")),
            _ => return Err("no header".into()),
        }
        if !matches!(outs.last(), Some(Out::End { .. })) {
            return Err("cut short".into());
        }
        if let Some(Out::Error { message, .. }) = outs.iter().find(|o| matches!(o, Out::Error { .. })) {
            return Err(message.clone());
        }
        let mut changed = false;
        let mut rows = Vec::new();
        let mut splice = None;
        for o in outs {
            match o {
                Out::Log { path, cursor, cut } => {
                    changed |= path != self.path || cut != self.cut;
                    (self.path, self.cursor, self.cut) = (path, Some(cursor), cut);
                }
                Out::Splice { at, count } => splice = Some((at, count)),
                Out::Row(line) => rows.push(line),
                _ => {}
            }
        }
        if let Some((at, count)) = splice {
            self.rows.truncate(at);
            self.rows.extend(rows);
            if self.rows.len() != count {
                // Out of step: ask for all of it next time.
                self.cursor = None;
            }
            changed = true;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Files {
        files: HashMap<String, String>,
        found: String,
        finds: usize,
        reads: Vec<usize>,
        /// What [`LOOK`] prints, and the ids [`FIND`] was asked for.
        look: String,
        ids: Vec<String>,
        words: Option<Vec<Vec<String>>>,
    }

    impl Source for Files {
        fn sh(&mut self, script: &str, args: &[String]) -> Result<String, String> {
            if script == LOOK {
                return Ok(self.look.clone());
            }
            self.finds += 1;
            self.ids.push(args[1].clone());
            Ok(self.found.clone())
        }
        fn pid(&mut self, _: &str) -> Result<u32, String> {
            Ok(10)
        }
        fn reported(&mut self, _: &str, _: u32) -> Result<Option<Vec<Vec<String>>>, String> {
            Ok(self.words.clone())
        }
        fn lines(&mut self, path: &str) -> Result<usize, String> {
            Ok(self.files.get(path).map_or(0, |t| t.split_inclusive('\n').count()))
        }
        fn read(&mut self, path: &str, offset: usize) -> Result<(String, usize), String> {
            self.reads.push(offset);
            let text = self.files.get(path).ok_or("no file")?;
            let lines: Vec<&str> = text.split_inclusive('\n').collect();
            Ok((lines[offset - 1..].concat(), lines.len()))
        }
    }

    fn user(id: &str, parent: Option<&str>, text: &str) -> String {
        json!({"type": "message", "id": id, "parentId": parent, "message": {"role": "user", "content": [{"type": "text", "text": text}]}}).to_string() + "\n"
    }

    fn said(id: &str, parent: &str, text: &str) -> String {
        json!({"type": "message", "id": id, "parentId": parent, "message": {"role": "assistant", "stopReason": "stop", "content": [{"type": "text", "text": text}]}}).to_string() + "\n"
    }

    fn asked(cursor: Option<&str>) -> Asked {
        Asked { harness: Harness::Pi, label: "pi:id:a1".into(), terminal: "t7".into(), pid: None, turn: 3, cursor: cursor.and_then(Cursor::decode), earlier: false, call: None }
    }

    fn through(shown: &mut Shown, outs: &[Out]) -> bool {
        let text: String = outs.iter().map(|o| serde_json::to_string(o).unwrap() + "\n").collect();
        shown.take(&text).unwrap()
    }

    #[test]
    fn a_screen_gets_the_rows_then_only_those_from_the_first_that_changed() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = Files { found: path.clone(), ..Files::default() };
        src.files.insert(path.clone(), user("1", None, "hi") + &said("2", "1", "hello"));
        let mut shown = Shown::default();
        assert!(through(&mut shown, &answer(&mut src, &asked(None))));
        assert_eq!(shown.rows.iter().map(|l| &l.said).collect::<Vec<_>>(), [&crate::Said::You { text: "hi".into(), images: 0 }, &crate::Said::Reply("hello".into())]);
        assert_eq!(shown.path.as_deref(), Some(path.as_str()));
        assert!(!shown.cut);
        // Nothing new: unchanged, the file neither looked for nor read.
        let again = answer(&mut src, &asked(shown.cursor.as_deref()));
        assert_eq!(again[2], Out::Unchanged);
        assert_eq!((src.finds, src.reads.len()), (1, 1));
        // A line, then half of the next: the rows after the last kept come.
        src.files.get_mut(&path).unwrap().push_str(&(user("3", Some("2"), "and?") + r#"{"type":"mess"#));
        let more = answer(&mut src, &asked(shown.cursor.as_deref()));
        assert_eq!(more[2], Out::Splice { at: 2, count: 3 });
        assert_eq!(more.len(), 5);
        assert!(through(&mut shown, &more));
        assert_eq!(shown.rows.len(), 3);
        // The half line is read again once whole.
        let path_text = src.files.get_mut(&path).unwrap();
        path_text.truncate(path_text.rfind('\n').unwrap() + 1);
        path_text.push_str(&said("4", "3", "that's all"));
        let last = answer(&mut src, &asked(shown.cursor.as_deref()));
        assert_eq!(last[2], Out::Splice { at: 3, count: 4 });
        assert!(through(&mut shown, &last));
        assert_eq!(shown.rows[3].said, crate::Said::Reply("that's all".into()));
    }

    #[test]
    fn a_long_session_is_its_tail_and_earlier_lines_are_asked_for() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = Files { found: path.clone(), ..Files::default() };
        let mut text = user("0", None, "m0");
        for i in 1..TAIL + 10 {
            text += &user(&i.to_string(), Some(&(i - 1).to_string()), &format!("m{i}"));
        }
        src.files.insert(path, text);
        let mut shown = Shown::default();
        through(&mut shown, &answer(&mut src, &asked(None)));
        assert!(shown.cut);
        assert_eq!(shown.rows.len(), TAIL);
        let mut back = asked(shown.cursor.as_deref());
        back.earlier = true;
        let earlier = answer(&mut src, &back);
        assert_eq!(earlier[2], Out::Splice { at: 0, count: TAIL + 10 });
        through(&mut shown, &earlier);
        assert!(!shown.cut);
        assert_eq!(shown.rows[0].said, crate::Said::You { text: "m0".into(), images: 0 });
        // And from there on.
        assert_eq!(answer(&mut src, &asked(shown.cursor.as_deref()))[2], Out::Unchanged);
    }

    #[test]
    fn another_session_or_none_is_looked_for_again() {
        let mut src = Files::default();
        let none = answer(&mut src, &asked(None));
        assert_eq!(none[1], Out::Log { path: None, cursor: match &none[1] { Out::Log { cursor, .. } => cursor.clone(), _ => unreachable!() }, cut: false });
        assert_eq!(none[2], Out::Splice { at: 0, count: 0 });
        src.found = "/s/b.jsonl".into();
        src.files.insert("/s/b.jsonl".into(), user("1", None, "new"));
        let cursor = match &none[1] { Out::Log { cursor, .. } => cursor.clone(), _ => unreachable!() };
        let got = answer(&mut src, &asked(Some(&cursor)));
        assert_eq!(got[2], Out::Splice { at: 0, count: 1 });
        // Labelled with another session: looked for again.
        let mut other = asked(Some(&cursor));
        other.label = "pi:id:b2".into();
        answer(&mut src, &other);
        assert_eq!(src.finds, 3);
    }

    #[test]
    fn an_unnamed_session_is_the_one_its_agent_says_or_holds_and_never_a_guess() {
        let path = "/s/x.jsonl".to_owned();
        let mut src = Files { found: path.clone(), ..Files::default() };
        src.files.insert(path.clone(), user("1", None, "hi"));
        let mut pi = asked(None);
        pi.label.clear();
        // pi: the session it told the terminal of.
        src.words = Some(vec![vec!["pi".into(), "--session".into(), "01a2-7a69".into()]]);
        assert!(matches!(&answer(&mut src, &pi)[1], Out::Log { path: Some(p), .. } if *p == path));
        assert_eq!(src.ids, ["01a2-7a69"]);
        // Told of none yet (a `/new`): nothing said yet.
        src.words = Some(vec![]);
        assert!(matches!(&answer(&mut src, &pi)[1], Out::Log { path: None, .. }));
        // Never told (an older pi): not known, not the newest file.
        src.words = None;
        let out = answer(&mut src, &pi);
        assert!(matches!(&out[1], Out::Error { code, .. } if code == "locate"), "{out:?}");
        assert_eq!(out.last(), Some(&Out::End { ok: false }));
        // agy: the conversation whose lock it holds.
        src.look = "home\t/h\np\t10\t1\t1\nf\t10\t/h/.gemini/antigravity-cli/presence/2608de24-164f.lock\n".into();
        let agy = Asked { harness: Harness::Agy, ..pi.clone() };
        assert!(matches!(&answer(&mut src, &agy)[1], Out::Log { path: Some(p), .. } if *p == path));
        assert_eq!(src.ids.last().map(String::as_str), Some("2608de24-164f"));
        // Holding two: not known.
        src.look += "f\t10\t/h/.gemini/antigravity-cli/presence/ab-2.lock\n";
        assert!(matches!(&answer(&mut src, &agy)[1], Out::Error { code, .. } if code == "locate"));
    }

    #[test]
    fn pi_says_its_session_as_how_to_resume_it() {
        let w = |argv: &[&str]| Some(vec![argv.iter().map(|a| (*a).to_owned()).collect()]);
        assert_eq!(told_by(w(&["pi", "--session", "01a2-c0ca", "--append-system-prompt", "x"])), Found::Id("01a2-c0ca".into()));
        assert_eq!(told_by(w(&["/usr/local/bin/pi", "--session", "/s/a.jsonl"])), Found::Path("/s/a.jsonl".into()));
        assert!(matches!(told_by(w(&["pi", "--session", "../x"])), Found::Unknown(_)));
        assert!(matches!(told_by(w(&["codex", "resume", "x"])), Found::NotYet(_)));
        let two = Some(vec![vec!["pi".into(), "--session".into(), "a".into()], vec!["pi".into(), "--session".into(), "b".into()]]);
        assert!(matches!(told_by(two), Found::Unknown(_)));
    }

    #[test]
    fn a_call_comes_without_what_it_was_given_and_gave_back_until_asked_for() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = Files { found: path.clone(), ..Files::default() };
        let ran = json!({"type": "message", "id": "2", "parentId": "1", "message": {"role": "assistant", "stopReason": "toolUse", "content": [
            {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "df -h"}}]}}).to_string() + "\n";
        let back = json!({"type": "message", "id": "3", "parentId": "2", "message": {"role": "toolResult", "toolCallId": "c1", "content": [{"type": "text", "text": "90% used"}]}}).to_string() + "\n";
        src.files.insert(path, user("1", None, "disk?") + &ran + &back);
        let mut shown = Shown::default();
        through(&mut shown, &answer(&mut src, &asked(None)));
        let crate::Said::Tools(calls) = &shown.rows[1].said else { panic!("{:?}", shown.rows) };
        assert_eq!((calls[0].said.as_str(), calls[0].input.as_str(), calls[0].result.as_deref()), ("df -h", "", Some("")));
        let mut one = asked(shown.cursor.as_deref());
        one.call = Some("c1".into());
        let whole = answer(&mut src, &one);
        let Out::Call(call) = &whole[1] else { panic!("{whole:?}") };
        assert_eq!((call.input.as_str(), call.result.as_deref()), ("df -h", Some("90% used")));
        one.call = Some("c9".into());
        assert!(matches!(&answer(&mut src, &one)[1], Out::Error { .. }));
    }

    #[test]
    fn a_cursor_says_where_a_screen_is_and_a_broken_one_is_none() {
        let c = Cursor { key: "0a0b".into(), path: "/a:b/c.jsonl".into(), start: 3, whole: 9, total: 10, rows: vec![1, 0xdead_beef] };
        assert_eq!(Cursor::decode(&c.encode()), Some(c));
        assert_eq!(Cursor::decode("2:x"), None);
        assert_eq!(Cursor::decode("1:k:1:2"), None);
        let mut shown = Shown::default();
        assert!(shown.take(r#"{"type":"header","protocol":2}"#).is_err());
        assert!(shown.take(r#"{"type":"header","protocol":1}"#).is_err());
    }
}
