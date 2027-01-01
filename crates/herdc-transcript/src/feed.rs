//! A conversation carried to a screen (`yonder feed`): read and told on
//! the computer the session file is on, so what goes to the phone is
//! what it shows, not the file (an agy session's last [`TAIL`] lines
//! can be megabytes of tool output).
//!
//! An answer is JSON Lines ([`Out`]): `header`, then `log` (the file,
//! whether it is only a guess, and the cursor to pass back), then `unchanged`, or `splice` and its
//! `row`s; `error` when it failed; `end` last. Nothing is kept between
//! calls: the cursor says what the screen has (the file, the line its
//! rows start from, how many lines were read, a hash of each row), so
//! the file is told again from that line and only the rows from the
//! first that differs are sent (a tool's result landing later changes
//! the row of its call), in the turns after too: whole, a long session is
//! some 200 KB, too much each turn for a phone on a slow line. `earlier` starts [`TAIL`] lines further back.
//! A row's tool calls come without what they were given and gave back
//! (an empty `input`, a result `""` once there is one, a picture `""`):
//! those are most of a session, and shown only for one call, asked for by its id (`call`).
//! What the context holds comes with `log` whenever the file was read
//! (an empty one: nothing says); not read, the screen keeps what it had.

use serde::{Deserialize, Serialize};

use crate::{Call, Context, Harness, Line, Read, Said, TAIL, Transcript, locate};

/// What an answer says it speaks; a screen checks it.
pub const PROTOCOL: u32 = 1;

/// A line of an answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Out {
    Header { protocol: u32 },
    /// The session file (None: none yet), the cursor for the next call,
    /// and whether it began before the rows (`cut`: earlier can be read);
    /// `guessed`: the file is only a guess (`locate`).
    Log {
        path: Option<String>,
        cursor: String,
        cut: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        guessed: bool,
        /// What the context holds, as the lines read say; None: not read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<Context>,
    },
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
    pub guessed: bool,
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
        format!("2:{}:{}:{}:{}:{}:{}:{}", self.key, u8::from(self.guessed), self.start, self.whole, self.total, rows.join(","), self.path)
    }

    /// None when it is not one (another version's, cut short).
    pub fn decode(text: &str) -> Option<Cursor> {
        let mut parts = text.splitn(8, ':');
        if parts.next()? != "2" {
            return None;
        }
        let key = parts.next()?.to_owned();
        let guessed = match parts.next()? {
            "0" => false,
            "1" => true,
            _ => return None,
        };
        let mut n = || parts.next()?.parse::<usize>().ok();
        let (start, whole, total) = (n()?, n()?, n()?);
        let rows = parts.next()?;
        let rows = if rows.is_empty() { Vec::new() } else { rows.split(',').map(|h| u32::from_str_radix(h, 16).ok()).collect::<Option<_>>()? };
        Some(Cursor { key, path: parts.next()?.to_owned(), guessed, start, whole, total, rows })
    }
}

/// What the session file is read from: this computer's disk, or another
/// machine's through hc.
pub trait Source {
    /// What `sh -c <script> sh <args>` printed on the machine the session is on.
    fn sh(&mut self, script: &str, args: &[String]) -> Result<String, String>;
    /// The command lines the programs in `terminal`, its process `pid`,
    /// told it to resume them with; None: none kept for it.
    fn reported(&mut self, terminal: &str, pid: u32) -> Result<Option<Vec<Vec<String>>>, String>;
    /// How many lines `path` has.
    fn lines(&mut self, path: &str) -> Result<usize, String>;
    /// `path`'s lines from `offset` (from 1, at most its lines) to its
    /// end, and how many it has.
    fn read(&mut self, path: &str, offset: usize) -> Result<(String, usize), String>;
}

/// Whose session a screen asks for: the terminal's (`t7`, `machine/t7`).
#[derive(Clone, Debug, Default)]
pub struct Asked {
    pub harness: Harness,
    pub terminal: String,
    pub pid: Option<u32>,
    pub turn: u64,
    pub cursor: Option<Cursor>,
    pub earlier: bool,
    /// These calls, whole, instead of the rows: their ids.
    pub calls: Vec<String>,
    /// Only the last thing said ([`last_said`]), cut short: a list of
    /// conversations shows it. Its cursor has no rows: changed, it comes
    /// again.
    pub last: bool,
}

/// The last thing said, as a list of conversations shows it: the
/// person's words, another agent's, the agent's, or how its turn ended;
/// not its steps, nor what a command changed.
pub fn last_said(rows: &[Line]) -> Option<&Line> {
    rows.iter().rev().find(|l| matches!(l.said, Said::You { .. } | Said::Told { from: Some(_), .. } | Said::Reply(_) | Said::Failed(_) | Said::Stopped))
}

/// How much of the last thing said comes with `last`.
const LAST: usize = 240;

/// A line as `last` tells it: its words cut short.
pub fn shortened(mut line: Line) -> Line {
    let cut = |t: &mut String| {
        if let Some((at, _)) = t.char_indices().nth(LAST) {
            t.truncate(at);
        }
    };
    match &mut line.said {
        Said::You { text, .. } | Said::Told { text, .. } | Said::Reply(text) | Said::Failed(text) => cut(text),
        _ => {}
    }
    line
}

/// Lines a screen's rows may come from before a new turn is told from
/// near its end again.
const GROWN: usize = 2 * TAIL;

/// Which session is meant: the one the terminal's agent is in, looked
/// for again each turn (a `/new`).
pub fn key(asked: &Asked) -> String {
    let what = format!("{:?}\n{}\n{}", asked.harness, asked.turn, asked.terminal);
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
        Err((code, message)) => {
            out.push(Out::Error { code: code.into(), message });
            out.push(Out::End { ok: false });
        }
    }
    out
}

/// The rows of `asked`'s session's last [`TAIL`] lines, whole; none: no
/// session yet.
pub fn lines(src: &mut impl Source, asked: &Asked) -> Result<Vec<Line>, String> {
    let Some(s) = locate::session(src, asked)?.filter(|s| s.path.ends_with(".jsonl")) else { return Ok(Vec::new()) };
    let total = src.lines(&s.path)?;
    if total == 0 {
        return Ok(Vec::new());
    }
    let first = (total.saturating_sub(TAIL) + 1).max(1);
    let (mut text, lines) = src.read(&s.path, first)?;
    text.truncate(text.rfind('\n').map_or(0, |i| i + 1));
    let mut t = Transcript::new(asked.harness);
    t.take(&Read { text, first, lines });
    Ok(t.lines())
}

/// Between `header` and `end`; failed: `locate` or `read`, and why.
fn told(src: &mut impl Source, asked: &Asked) -> Result<Vec<Out>, (&'static str, String)> {
    let key = key(asked);
    let before = asked.cursor.clone();
    let session = match before.as_ref().filter(|c| c.key == key && !c.path.is_empty()) {
        Some(c) => Some(locate::Session { path: c.path.clone(), guessed: c.guessed }),
        None => locate::session(src, asked).map_err(|why| ("locate", format!("can't tell which session it is: {why}")))?,
    };
    match session.filter(|s| s.path.ends_with(".jsonl")) {
        Some(s) => rows(src, asked, key, before.filter(|c| c.path == s.path), s).map_err(|e| ("read", e)),
        None => Ok(vec![Out::Log { path: None, cursor: Cursor { key, ..Cursor::default() }.encode(), cut: false, guessed: false, context: Some(Context::default()) }, Out::Splice { at: 0, count: 0 }]),
    }
}

fn rows(src: &mut impl Source, asked: &Asked, key: String, before: Option<Cursor>, session: locate::Session) -> Result<Vec<Out>, String> {
    let locate::Session { path, guessed } = session;
    let total = src.lines(&path)?;
    if let Some(c) = &before
        && !asked.earlier
        && asked.calls.is_empty()
        && c.key == key
        && total == c.total
        && c.whole == c.total
    {
        return Ok(vec![Out::Log { path: Some(path), cursor: c.encode(), cut: c.start > 1, guessed, context: None }, Out::Unchanged]);
    }
    let tail = (total.saturating_sub(TAIL) + 1).max(1);
    // Shorter than read (made again), or grown long since, as a turn
    // begins: from its end, as at first.
    let kept = before.as_ref().filter(|c| c.start > 0 && total >= c.whole && c.start <= total.max(1) && (c.key == key || asked.earlier || total - c.start < GROWN));
    let mut start = kept.map_or(tail, |c| c.start);
    if asked.earlier {
        start = start.saturating_sub(TAIL).max(1);
    }
    let (mut text, total) = if total == 0 { (String::new(), 0) } else { src.read(&path, start)? };
    // A line still being written waits for the next call.
    text.truncate(text.rfind('\n').map_or(0, |i| i + 1));
    let whole = start - 1 + text.lines().count();
    let mut t = Transcript { pictures: !asked.calls.is_empty(), ..Transcript::new(asked.harness) };
    t.take(&Read { text, first: start, lines: total });
    let rows = t.lines();
    if !asked.calls.is_empty() {
        let all = rows.iter().filter_map(|l| if let Said::Tools(calls) = &l.said { Some(calls) } else { None }).flatten();
        let found: Vec<Out> = all.filter(|c| asked.calls.contains(&c.id)).map(|c| Out::Call(c.clone())).collect();
        return if found.is_empty() { Err(format!("no call {} in the lines read", asked.calls.join(", "))) } else { Ok(found) };
    }
    let context = Some(t.context().unwrap_or_default());
    if asked.last {
        let line = last_said(&rows).cloned().map(shortened);
        let cursor = Cursor { key, path: path.clone(), guessed, start, whole, total, rows: Vec::new() };
        let mut out = vec![Out::Log { path: Some(path), cursor: cursor.encode(), cut: start > 1, guessed, context }, Out::Splice { at: 0, count: usize::from(line.is_some()) }];
        out.extend(line.map(Out::Row));
        return Ok(out);
    }
    let rows: Vec<Line> = rows.into_iter().map(slim).collect();
    let hashes: Vec<u32> = rows.iter().map(row_hash).collect();
    let same_start = kept.filter(|c| c.start == start && !asked.earlier);
    let at = same_start.map_or(0, |c| c.rows.iter().zip(&hashes).take_while(|(a, b)| a == b).count());
    let cursor = Cursor { key, path: path.clone(), guessed, start, whole, total, rows: hashes };
    let log = Out::Log { path: Some(path), cursor: cursor.encode(), cut: start > 1, guessed, context };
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
    /// The file is only a guess.
    pub guessed: bool,
    /// What the context holds (None: not known).
    pub context: Option<Context>,
}

impl Shown {
    /// Takes in an answer (its JSON Lines); whether the rows changed.
    /// An error, or an answer not of [`PROTOCOL`], changes nothing.
    pub fn take(&mut self, answer: &str) -> Result<bool, String> {
        self.take_outs(answer.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).map_err(|e| format!("{e}: {l:.80}"))).collect::<Result<_, _>>()?)
    }

    /// [`Shown::take`], its lines read already.
    pub fn take_outs(&mut self, outs: Vec<Out>) -> Result<bool, String> {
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
                Out::Log { path, cursor, cut, guessed, context } => {
                    changed |= path != self.path || cut != self.cut || guessed != self.guessed;
                    (self.path, self.cursor, self.cut, self.guessed) = (path, Some(cursor), cut, guessed);
                    if let Some(context) = context.map(|c| Some(c).filter(|c| *c != Context::default())) {
                        changed |= context != self.context;
                        self.context = context;
                    }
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

    /// This, as one answer told whole: taken into a screen that has
    /// nothing, it is this again (a screen keeps what it showed so). None
    /// before an answer came: no cursor to go on with.
    pub fn told(&self) -> Option<String> {
        let cursor = self.cursor.clone()?;
        let mut outs = vec![Out::Header { protocol: PROTOCOL }, Out::Log { path: self.path.clone(), cursor, cut: self.cut, guessed: self.guessed, context: Some(self.context.clone().unwrap_or_default()) }, Out::Splice { at: 0, count: self.rows.len() }];
        outs.extend(self.rows.iter().cloned().map(Out::Row));
        outs.push(Out::End { ok: true });
        outs.iter().map(|o| serde_json::to_string(o).map(|l| l + "\n")).collect::<Result<String, _>>().ok()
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
        look: String,
        /// What `GUESS` and `NEWEST` print.
        guess: (String, String),
        ids: Vec<String>,
        words: Option<Vec<Vec<String>>>,
    }

    impl Source for Files {
        fn sh(&mut self, script: &str, args: &[String]) -> Result<String, String> {
            if script == crate::locate::LOOK {
                return Ok(self.look.clone());
            }
            if script == crate::locate::GUESS {
                return Ok(self.guess.0.clone());
            }
            if script == crate::locate::NEWEST {
                return Ok(self.guess.1.clone());
            }
            self.finds += 1;
            self.ids.push(args[1].clone());
            Ok(self.found.clone())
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
        Asked { harness: Harness::Pi, terminal: "t7".into(), pid: Some(10), turn: 3, cursor: cursor.and_then(Cursor::decode), earlier: false, calls: Vec::new(), last: false }
    }

    /// A pi that told the terminal of session a1, whose file is `path`.
    fn told(path: &str) -> Files {
        Files { found: path.into(), words: Some(vec![vec!["pi".into(), "--session".into(), "a1".into()]]), ..Files::default() }
    }

    fn through(shown: &mut Shown, outs: &[Out]) -> bool {
        let text: String = outs.iter().map(|o| serde_json::to_string(o).unwrap() + "\n").collect();
        shown.take(&text).unwrap()
    }

    #[test]
    fn a_screen_gets_the_rows_then_only_those_from_the_first_that_changed() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = told(&path);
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
        let mut src = told(&path);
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

    /// A turn later the session is looked for again; the same one, only
    /// what came since goes, until much has.
    #[test]
    fn a_turn_later_only_what_came_since_is_sent() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = told(&path);
        src.files.insert(path.clone(), user("1", None, "hi") + &said("2", "1", "hello"));
        let mut shown = Shown::default();
        through(&mut shown, &answer(&mut src, &asked(None)));
        src.files.get_mut(&path).unwrap().push_str(&said("3", "2", "more"));
        let next = |turn, cursor: Option<&str>| Asked { turn, ..asked(cursor) };
        let more = answer(&mut src, &next(4, shown.cursor.as_deref()));
        assert_eq!((src.finds, &more[2]), (2, &Out::Splice { at: 2, count: 3 }));
        assert_eq!(more.len(), 5);
        assert!(through(&mut shown, &more));
        // Nothing since: so said; from then on the file isn't looked for.
        let same = answer(&mut src, &next(5, shown.cursor.as_deref()));
        assert_eq!((src.finds, &same[2]), (3, &Out::Unchanged));
        through(&mut shown, &same);
        assert_eq!(answer(&mut src, &next(5, shown.cursor.as_deref()))[2], Out::Unchanged);
        assert_eq!(src.finds, 3);
        // Much since: from near its end.
        let much: String = (0..GROWN).map(|i| user(&format!("m{i}"), Some(&if i == 0 { "3".into() } else { format!("m{}", i - 1) }), "x")).collect();
        src.files.get_mut(&path).unwrap().push_str(&much);
        assert_eq!(answer(&mut src, &next(6, shown.cursor.as_deref()))[2], Out::Splice { at: 0, count: TAIL });
        // Another session in its terminal: all of that one.
        src.found = "/s/b.jsonl".into();
        src.files.insert("/s/b.jsonl".into(), user("1", None, "hi"));
        assert_eq!(answer(&mut src, &next(7, shown.cursor.as_deref()))[2], Out::Splice { at: 0, count: 1 });
    }

    #[test]
    fn another_session_or_none_is_looked_for_again() {
        let mut src = told("");
        let none = answer(&mut src, &asked(None));
        assert_eq!(none[1], Out::Log { path: None, cursor: match &none[1] { Out::Log { cursor, .. } => cursor.clone(), _ => unreachable!() }, cut: false, guessed: false, context: Some(Context::default()) });
        assert_eq!(none[2], Out::Splice { at: 0, count: 0 });
        src.found = "/s/b.jsonl".into();
        src.files.insert("/s/b.jsonl".into(), user("1", None, "new"));
        let cursor = match &none[1] { Out::Log { cursor, .. } => cursor.clone(), _ => unreachable!() };
        let got = answer(&mut src, &asked(Some(&cursor)));
        assert_eq!(got[2], Out::Splice { at: 0, count: 1 });
        // Another turn: looked for again.
        let mut other = asked(Some(&cursor));
        other.turn += 1;
        answer(&mut src, &other);
        assert_eq!(src.finds, 3);
    }

    #[test]
    fn an_unnamed_session_is_the_one_its_agent_says_or_holds_or_a_guess_said_to_be_one() {
        let path = "/s/x.jsonl".to_owned();
        let mut src = told(&path);
        src.files.insert(path.clone(), user("1", None, "hi"));
        let pi = asked(None);
        src.words = Some(vec![vec!["pi".into(), "--session".into(), "01a2-7a69".into()]]);
        assert!(matches!(&answer(&mut src, &pi)[1], Out::Log { path: Some(p), .. } if *p == path));
        assert_eq!(src.ids, ["01a2-7a69"]);
        // Past a `/new`.
        src.words = Some(vec![]);
        assert!(matches!(&answer(&mut src, &pi)[1], Out::Log { path: None, .. }));
        // An older pi, which never told: not guessed with another pi in
        // its folder; alone, guessed, and said to be, from the cursor too.
        src.words = None;
        let procs = "now\t1000\nhome\t/h\np\t10\t1\t1\t100\nd\t10\t/w\np\t11\t1\t1\t5\nd\t11\t/w\n";
        src.guess = (procs.into(), format!("1000\t990\t{path}\n"));
        let out = answer(&mut src, &pi);
        assert!(matches!(&out[1], Out::Error { code, .. } if code == "locate"), "{out:?}");
        assert_eq!(out.last(), Some(&Out::End { ok: false }));
        src.guess.0.truncate(procs.find("p\t11").unwrap());
        let mut shown = Shown::default();
        through(&mut shown, &answer(&mut src, &pi));
        assert_eq!((shown.path.as_deref(), shown.guessed), (Some(path.as_str()), true));
        src.guess = Default::default();
        let again = answer(&mut src, &asked(shown.cursor.as_deref()));
        assert!(matches!(&again[1], Out::Log { guessed: true, .. }), "{again:?}");
        src.look = "home\t/h\np\t10\t1\t1\nf\t10\t/h/.gemini/antigravity-cli/presence/2608de24-164f.lock\n".into();
        let agy = Asked { harness: Harness::Agy, ..pi.clone() };
        assert!(matches!(&answer(&mut src, &agy)[1], Out::Log { path: Some(p), .. } if *p == path));
        assert_eq!(src.ids.last().map(String::as_str), Some("2608de24-164f"));
        src.look += "f\t10\t/h/.gemini/antigravity-cli/presence/ab-2.lock\n";
        assert!(matches!(&answer(&mut src, &agy)[1], Out::Error { code, .. } if code == "locate"));
        let gone = Asked { pid: None, ..agy };
        assert!(matches!(&answer(&mut src, &gone)[1], Out::Error { code, .. } if code == "locate"));
    }

    #[test]
    fn a_call_comes_without_what_it_was_given_and_gave_back_until_asked_for() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = told(&path);
        let ran = json!({"type": "message", "id": "2", "parentId": "1", "message": {"role": "assistant", "stopReason": "toolUse", "content": [
            {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "df -h"}}]}}).to_string() + "\n";
        let back = json!({"type": "message", "id": "3", "parentId": "2", "message": {"role": "toolResult", "toolCallId": "c1", "content": [{"type": "text", "text": "90% used"}]}}).to_string() + "\n";
        src.files.insert(path, user("1", None, "disk?") + &ran + &back);
        let mut shown = Shown::default();
        through(&mut shown, &answer(&mut src, &asked(None)));
        let crate::Said::Tools(calls) = &shown.rows[1].said else { panic!("{:?}", shown.rows) };
        assert_eq!((calls[0].said.as_str(), calls[0].input.as_str(), calls[0].result.as_deref()), ("df -h", "", Some("")));
        let mut one = asked(shown.cursor.as_deref());
        one.calls = vec!["c1".into()];
        let whole = answer(&mut src, &one);
        let Out::Call(call) = &whole[1] else { panic!("{whole:?}") };
        assert_eq!((call.input.as_str(), call.result.as_deref()), ("df -h", Some("90% used")));
        one.calls = vec!["c9".into()];
        assert!(matches!(&answer(&mut src, &one)[1], Out::Error { .. }));
    }

    #[test]
    fn a_screen_told_whole_is_the_same_and_goes_on_from_its_cursor() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = told(&path);
        let ran = json!({"type": "message", "id": "2", "parentId": "1", "message": {"role": "assistant", "stopReason": "toolUse", "content": [
            {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "df -h"}}]}}).to_string() + "\n";
        src.files.insert(path.clone(), user("1", None, "disk?") + &ran + &said("3", "2", "90%"));
        assert_eq!(Shown::default().told(), None);
        let mut shown = Shown::default();
        through(&mut shown, &answer(&mut src, &asked(None)));
        let mut again = Shown::default();
        assert!(again.take(&shown.told().unwrap()).unwrap());
        assert_eq!(again, shown);
        // Its cursor, as kept: nothing new is unchanged; a line more, it alone.
        assert_eq!(answer(&mut src, &asked(again.cursor.as_deref()))[2], Out::Unchanged);
        src.files.get_mut(&path).unwrap().push_str(&user("4", Some("3"), "thanks"));
        assert_eq!(answer(&mut src, &asked(again.cursor.as_deref()))[2], Out::Splice { at: 3, count: 4 });
    }

    /// What the context holds comes as the file is read, stays while it
    /// isn't, and goes past a compaction; told whole, it is kept. An
    /// answer without it (an older `yonder`) leaves it, and a line with a
    /// field this one doesn't know (a newer one) is still read.
    #[test]
    fn the_context_comes_as_the_file_is_read_and_stays_while_it_is_not() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = told(&path);
        let answered = |id: &str, parent: &str, total: u64| json!({"type": "message", "id": id, "parentId": parent, "message": {"role": "assistant", "model": "p/model-x", "stopReason": "stop",
            "usage": {"totalTokens": total}, "content": [{"type": "text", "text": "ok"}]}}).to_string() + "\n";
        src.files.insert(path.clone(), user("1", None, "hi") + &answered("2", "1", 1234));
        let mut shown = Shown::default();
        through(&mut shown, &answer(&mut src, &asked(None)));
        let at = |tokens: Option<u64>| Some(Context { tokens, model: Some("model-x".into()) });
        assert_eq!(shown.context, at(Some(1234)));
        // Not read again: not said, kept.
        let again = answer(&mut src, &asked(shown.cursor.as_deref()));
        assert!(matches!(&again[1], Out::Log { context: None, .. }), "{again:?}");
        assert!(!through(&mut shown, &again));
        assert_eq!(shown.context, at(Some(1234)));
        let mut whole = Shown::default();
        whole.take(&shown.told().unwrap()).unwrap();
        assert_eq!(whole.context, at(Some(1234)));
        // Compacted: no count until the next answer.
        src.files.get_mut(&path).unwrap().push_str(&(json!({"type": "compaction", "id": "3", "parentId": "2"}).to_string() + "\n"));
        let more = answer(&mut src, &asked(shown.cursor.as_deref()));
        assert!(through(&mut shown, &more));
        assert_eq!(shown.context, at(None));
        src.files.get_mut(&path).unwrap().push_str(&answered("4", "3", 300));
        let more = answer(&mut src, &asked(shown.cursor.as_deref()));
        through(&mut shown, &more);
        assert_eq!(shown.context, at(Some(300)));
        // From an older yonder, and to an older screen.
        let old = format!("{{\"type\":\"header\",\"protocol\":1}}\n{{\"type\":\"log\",\"path\":\"{path}\",\"cursor\":\"x\",\"cut\":false,\"more\":1}}\n{{\"type\":\"unchanged\"}}\n{{\"type\":\"end\",\"ok\":true}}\n");
        shown.take(&old).unwrap();
        assert_eq!(shown.context, at(Some(300)));
    }

    /// Asked for the last thing said only: that line, cut short, not the
    /// steps after it; unchanged while the file is; another when it grows.
    #[test]
    fn the_last_thing_said_comes_alone_and_again_once_it_changes() {
        let path = "/s/a1.jsonl".to_owned();
        let mut src = told(&path);
        let ran = json!({"type": "message", "id": "3", "parentId": "2", "message": {"role": "assistant", "stopReason": "toolUse", "content": [
            {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}]}}).to_string() + "\n";
        let long = "界".repeat(LAST + 10);
        src.files.insert(path.clone(), user("1", None, "hi") + &said("2", "1", &long) + &ran);
        let last = |cursor: Option<&str>, src: &mut Files| answer(src, &Asked { last: true, ..asked(cursor) });
        let mut shown = Shown::default();
        assert!(through(&mut shown, &last(None, &mut src)));
        assert_eq!(shown.rows.len(), 1);
        assert_eq!(shown.rows[0].said, crate::Said::Reply("界".repeat(LAST)));
        let cursor = shown.cursor.clone().unwrap();
        assert!(Cursor::decode(&cursor).unwrap().rows.is_empty());
        assert_eq!(last(Some(&cursor), &mut src)[2], Out::Unchanged);
        src.files.get_mut(&path).unwrap().push_str(&user("4", Some("3"), "thanks"));
        let more = last(Some(&cursor), &mut src);
        assert!(through(&mut shown, &more));
        assert_eq!(shown.rows.iter().map(|l| &l.said).collect::<Vec<_>>(), [&crate::Said::You { text: "thanks".into(), images: 0 }]);
        // Nothing said yet: no row.
        src.files.insert(path.clone(), json!({"type": "session", "id": "s"}).to_string() + "\n");
        let none = last(None, &mut src);
        assert_eq!(none[2], Out::Splice { at: 0, count: 0 });
    }

    #[test]
    fn a_cursor_says_where_a_screen_is_and_a_broken_one_is_none() {
        let c = Cursor { key: "0a0b".into(), path: "/a:b/c.jsonl".into(), guessed: true, start: 3, whole: 9, total: 10, rows: vec![1, 0xdead_beef] };
        assert_eq!(Cursor::decode(&c.encode()), Some(c));
        assert_eq!(Cursor::decode("2:x"), None);
        assert_eq!(Cursor::decode("2:k:0:1:2"), None);
        assert_eq!(Cursor::decode("1:0a0b:3:9:10:00000001:/a.jsonl"), None, "another version's");
        let mut shown = Shown::default();
        assert!(shown.take(r#"{"type":"header","protocol":2}"#).is_err());
        assert!(shown.take(r#"{"type":"header","protocol":1}"#).is_err());
    }
}
