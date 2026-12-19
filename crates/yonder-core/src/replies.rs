//! The bot's answer to what its owner said on WeChat (I1),
//! sent back to them there: the last thing it said in the turn the message started, as its
//! harness wrote it in its session file. hc says when the turn is over
//! (its `turn` went up and it is not working, `hc ls`), or for agy, agy
//! itself: done with the conversation (`Sessions::agy_idle`), or gone on
//! to what came in next (`Answered::closed`); the file says what was said: no hook in the harness, nothing typed or read off the
//! screen.
//!
//! The owner's message is found in the file by its envelope
//! (`[yonder kind=message id=<id> ...]`, at the start of a line; a body's
//! own is escaped, `envelope::escape`; one written before 2026-12-08 has
//! `via=<app> from=owner` before its id; one from Feishu, before it went,
//! `group=` after). What came in and what ends a turn is the
//! conversation's own reading of the file (`herdc_transcript::turn`). A
//! message that came while one was being answered (pi takes it into the
//! same turn) is answered with it, by the one answer at the end.
//!
//! The bot may hand the owner's words on to an agent of its harness.
//! What hc brought (`<hc from=...>`) has no owner's message: Yonder sends
//! them as no terminal. An envelope in more than one file is the bot's
//! where it came first: it came to the bot before it could be handed on.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use herdc_transcript::{Harness, Turn};
use rusqlite::params;

use crate::flight::{ANSWER, Edge, Kind};
use crate::store::{Result, Store};
use crate::when::format_utc;

/// How an owner's message starts in the bot's terminal; its id is
/// among the fields after.
const START: &str = "[yonder kind=message ";

/// What ended the turn that answers the owner's messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// Its last words (maybe none).
    Answer(String),
    /// It failed: the first line of why.
    Failed(String),
    /// It was stopped (`/stop`, Esc): `/stop` answered already.
    Stopped,
}

/// The owner's messages `ids` and the turn's end that answers them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
    pub ids: Vec<String>,
    pub said: Said,
    /// Something came in after its end: its turn is over, whatever its
    /// harness says now.
    pub closed: bool,
    /// The session file it is in, as `look` found it.
    pub file: Option<PathBuf>,
}

/// What a session file holds for the owner's messages looked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub answered: Vec<Answered>,
    /// In the file, with no end of a turn after them yet.
    pub open: Vec<String>,
}

/// The owner's message ids in `text`, envelopes at the start of a line,
/// not in what hc brought (`<hc from=...>` to `</hc>`).
pub fn ids_in(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let mut brought = false;
    for line in text.lines() {
        brought |= line.trim_start().strip_prefix("<hc").is_some_and(|rest| rest.starts_with([' ', '>']));
        let id = line.strip_prefix(START).and_then(|rest| rest.split_once(']')).and_then(|(fields, _)| fields.split(' ').find_map(|f| f.strip_prefix("id=")));
        if let Some(id) = id.filter(|id| !brought && !id.is_empty()) {
            ids.push(id.to_owned());
        }
        if line.contains("</hc>") {
            brought = false;
        }
    }
    ids
}

/// The first line of `text`; an API's error (`429 {"error":{"message":
/// "..."}}`, as pi writes it) its status and message only.
fn first_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("no reason given");
    let said = line.find('{').and_then(|at| {
        let v: serde_json::Value = serde_json::from_str(&line[at..]).ok()?;
        let message = v["error"]["message"].as_str().or(v["message"].as_str())?;
        let status = line[..at].trim();
        Some(if status.is_empty() { message.to_owned() } else { format!("{status}: {message}") })
    });
    said.as_deref().unwrap_or(line).chars().take(300).collect()
}

/// The harness of a bot running `agent` (as `hc ls` says), if its
/// answers are found in its session files.
pub fn answers_of(agent: Option<&str>) -> Option<Harness> {
    agent.and_then(Harness::of).filter(|h| h.turns())
}

/// When each id found came in first (None: the file does not say).
type Came = HashMap<String, Option<u64>>;

/// A session file's turns as read so far, for the owner's messages
/// looked for.
#[derive(Clone, Debug, Default)]
struct Turns {
    found: Found,
    /// Come in, in the turn going on.
    asked: Vec<String>,
    /// How that turn ended, if it did; it is over once something else
    /// comes in.
    end: Option<Said>,
    came: Came,
}

impl Turns {
    /// Takes in `text`, lines of the file after those taken.
    fn take(&mut self, h: Harness, text: &str, ids: &[&str]) {
        for line in text.lines() {
            match herdc_transcript::turn(h, line) {
                Some(Turn::In { text, at }) => {
                    if let Some(said) = self.end.take() {
                        self.found.answered.push(Answered { ids: std::mem::take(&mut self.asked), said, closed: true, file: None });
                    }
                    for id in ids_in(&text) {
                        if ids.contains(&id.as_str()) && !self.came.contains_key(&id) {
                            self.came.insert(id.clone(), at);
                            self.asked.push(id);
                        }
                    }
                }
                Some(_) if self.asked.is_empty() => {}
                Some(Turn::Done(words)) => self.end = Some(Said::Answer(words)),
                Some(Turn::Failed(why)) => self.end = Some(Said::Failed(first_line(&why))),
                Some(Turn::Stopped) => self.end = Some(Said::Stopped),
                None => {}
            }
        }
    }

    /// What the lines taken hold, and when each id found came in.
    fn close(mut self) -> (Found, Came) {
        match self.end {
            Some(said) => self.found.answered.push(Answered { ids: self.asked, said, closed: false, file: None }),
            None => self.found.open = self.asked,
        }
        (self.found, self.came)
    }
}

/// What session file `text` of harness `h` holds for the owner's
/// messages `ids`: for each, the end of the turn it came in, which may
/// answer several; those in it with none yet are open. Whatever comes in
/// after a turn ended starts another; what comes in before (pi takes it
/// into the turn going on) is answered with the rest.
pub fn answers(h: Harness, text: &str, ids: &[&str]) -> Found {
    let mut turns = Turns::default();
    turns.take(h, text, ids);
    turns.close().0
}

/// Where the harnesses keep their sessions: pi's `~/.pi/agent/sessions`
/// (a folder per working directory), codex's `~/.codex/sessions` (a
/// folder per day), agy's `~/.gemini/antigravity-cli/brain`
/// (`<conversation>/.system_generated/logs/transcript_full.jsonl`).
#[derive(Clone, Debug)]
pub struct Sessions {
    pub pi: PathBuf,
    pub codex: PathBuf,
    pub agy: PathBuf,
}

/// The file of agy's that has a conversation whole.
const AGY_FILE: &str = "transcript_full.jsonl";

impl Sessions {
    pub fn under(home: &Path) -> Sessions {
        Sessions { pi: home.join(".pi/agent/sessions"), codex: home.join(".codex/sessions"), agy: home.join(".gemini/antigravity-cli/brain") }
    }

    /// The session files of `h` written since `since`, newest first.
    pub fn files(&self, h: Harness, since: SystemTime) -> Vec<PathBuf> {
        let (root, depth) = match h {
            Harness::Pi => (&self.pi, 2),
            Harness::Codex => (&self.codex, 4),
            Harness::Agy => (&self.agy, 4),
            Harness::Claude => return Vec::new(),
        };
        let mut files = Vec::new();
        walk(root, depth, since, &mut files);
        if h == Harness::Agy {
            files.retain(|(p, _)| p.file_name().is_some_and(|n| n == AGY_FILE));
        }
        files.sort_by_key(|f| std::cmp::Reverse(f.1));
        files.into_iter().map(|(p, _)| p).collect()
    }

    /// Whether agy says it is done with the conversation of `file` (one of
    /// its transcripts): its row in `conversation_summaries.db` is idle.
    /// It is while a command it put in the background runs, which hc
    /// counts as working (agy 1.5.31). Not known: no.
    pub fn agy_idle(&self, file: &Path) -> bool {
        let Some(id) = file.strip_prefix(&self.agy).ok().and_then(|p| p.components().next()).and_then(|c| c.as_os_str().to_str()) else { return false };
        let Some(db) = self.agy.parent().map(|d| d.join("conversation_summaries.db")) else { return false };
        let Ok(conn) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX) else { return false };
        let _ = conn.busy_timeout(Duration::from_millis(500));
        conn.query_row("SELECT status FROM conversation_summaries WHERE conversation_id = ?1", [id], |r| r.get::<_, String>(0))
            .is_ok_and(|s| s == "CASCADE_RUN_STATUS_IDLE")
    }
}

/// The `.jsonl` files `depth` folders down from `dir` changed since `since`.
fn walk(dir: &Path, depth: usize, since: SystemTime, out: &mut Vec<(PathBuf, SystemTime)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        let Ok(meta) = e.metadata() else { continue };
        if depth > 1 && meta.is_dir() {
            walk(&path, depth - 1, since, out);
        } else if depth == 1
            && meta.is_file()
            && path.extension().is_some_and(|x| x == "jsonl")
            && let Ok(changed) = meta.modified()
            && changed >= since
        {
            out.push((path, changed));
        }
    }
}

/// Whether `text` has one of `ids` as an envelope's field, a quick look.
fn marked(text: &str, ids: &[&str]) -> bool {
    ids.iter().any(|id| text.contains(&format!(" id={id} ")))
}

/// What `files` (of harness `h`, newest first) hold for the owner's
/// messages `ids`, each file read whole that has one of them (a `/new`
/// in between moves the rest to another). Each id from the file it came
/// in first; of files that say the same time or none, the newest.
pub fn look(h: Harness, files: &[PathBuf], ids: &[&str]) -> Found {
    let mut read = Vec::new();
    for file in files {
        let Ok(bytes) = std::fs::read(file) else { continue };
        let whole = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        // The line being written may stop inside a character.
        let Some(text) = std::str::from_utf8(&bytes).ok().or_else(|| std::str::from_utf8(&bytes[..whole]).ok()) else { continue };
        if marked(text, ids) {
            let mut turns = Turns::default();
            turns.take(h, text, ids);
            read.push((file.as_path(), turns.close()));
        }
    }
    first_came(read)
}

/// What the files read (newest first) hold, each id from the file it
/// came in first.
fn first_came(read: Vec<(&Path, (Found, Came))>) -> Found {
    let first = |id: &String| read.iter().enumerate().filter_map(|(i, (_, (_, came)))| Some((came.get(id)?.unwrap_or(u64::MAX), i))).min().map(|(_, i)| i);
    let mut found = Found::default();
    for (i, (file, (here, _))) in read.iter().enumerate() {
        let ours = |id: &String| first(id) == Some(i);
        for a in &here.answered {
            let ids: Vec<String> = a.ids.iter().filter(|id| ours(id)).cloned().collect();
            if !ids.is_empty() {
                found.answered.push(Answered { ids, file: Some(file.to_path_buf()), ..a.clone() });
            }
        }
        found.open.extend(here.open.iter().filter(|id| ours(id)).cloned());
    }
    found
}

/// Session files as read so far, kept between looks while the same
/// messages are waited on: what `look` finds, a file that grew read from
/// the end of its last whole line, one that did not change not read. The
/// harnesses only add to them; one that is another file now (cut short,
/// made anew, written over) is read again whole. In memory only: the
/// first look after a start reads them all whole.
#[derive(Debug, Default)]
pub struct Tails {
    /// What they were read for.
    harness: Option<Harness>,
    ids: Vec<String>,
    files: HashMap<PathBuf, Tail>,
}

/// A session file read up to the end of its last whole line.
#[derive(Debug)]
struct Tail {
    /// Its device and inode.
    file: (u64, u64),
    /// Its length and when it changed, as last read.
    len: u64,
    changed: Option<SystemTime>,
    /// Where its last whole line ends, and the bytes before (some), to
    /// tell it is still the file read.
    whole: u64,
    before: Vec<u8>,
    turns: Turns,
    marked: bool,
    /// Its lines are not all UTF-8.
    broken: bool,
    /// What is after its last whole line: one being written.
    rest: Vec<u8>,
}

/// How many bytes before the end of what is read tell the same file.
const BEFORE: usize = 64;

impl Tail {
    fn new(file: (u64, u64)) -> Tail {
        Tail { file, len: 0, changed: None, whole: 0, before: Vec::new(), turns: Turns::default(), marked: false, broken: false, rest: Vec::new() }
    }

    /// `old` (if any) brought up to `path` as it is now.
    fn read(old: Option<Tail>, path: &Path, h: Harness, ids: &[&str]) -> std::io::Result<Tail> {
        let meta = std::fs::metadata(path)?;
        let (file, changed) = ((meta.dev(), meta.ino()), meta.modified().ok());
        let mut tail = match old {
            Some(t) if t.file == file && t.whole <= meta.len() => t,
            _ => Tail::new(file),
        };
        if (tail.len, tail.changed) == (meta.len(), changed) && changed.is_some() {
            return Ok(tail);
        }
        let mut f = std::fs::File::open(path)?;
        let from = tail.whole - tail.before.len() as u64;
        f.seek(SeekFrom::Start(from))?;
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes)?;
        if !bytes.starts_with(&tail.before) {
            return Tail::read(None, path, h, ids);
        }
        let new = &bytes[tail.before.len()..];
        let whole = new.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        match std::str::from_utf8(&new[..whole]) {
            Ok(text) => {
                tail.marked |= marked(text, ids);
                // Nothing looked for is going on, nor mentioned: nothing to take.
                if !tail.turns.asked.is_empty() || ids.iter().any(|id| text.contains(&format!("id={id}"))) {
                    tail.turns.take(h, text, ids);
                }
            }
            Err(_) => tail.broken = true,
        }
        let end = tail.before.len() + whole;
        tail.before = bytes[end.saturating_sub(BEFORE)..end].to_vec();
        tail.rest = new[whole..].to_vec();
        tail.whole += whole as u64;
        (tail.len, tail.changed) = (from + bytes.len() as u64, changed);
        Ok(tail)
    }

    /// What it holds, if it has one of `ids`, as `look` reads it whole.
    fn found(&self, h: Harness, ids: &[&str]) -> Option<(Found, Came)> {
        if self.broken {
            return None;
        }
        let rest = std::str::from_utf8(&self.rest).unwrap_or_default();
        if !self.marked && !marked(rest, ids) {
            return None;
        }
        let mut turns = self.turns.clone();
        turns.take(h, rest, ids);
        Some(turns.close())
    }
}

impl Tails {
    /// `look`, reading only what was added since the last.
    pub fn look(&mut self, h: Harness, files: &[PathBuf], ids: &[&str]) -> Found {
        if self.harness != Some(h) || self.ids != ids {
            self.files.clear();
            self.harness = Some(h);
            self.ids = ids.iter().map(|id| id.to_string()).collect();
        }
        let mut read = Vec::new();
        for path in files {
            let old = self.files.remove(path);
            let Ok(tail) = Tail::read(old, path, h, ids) else { continue };
            read.extend(tail.found(h, ids).map(|f| (path.as_path(), f)));
            self.files.insert(path.clone(), tail);
        }
        first_came(read)
    }
}

/// The most of an answer sent: the rest is in the terminal.
pub const MAX_ANSWER: usize = 8000;

/// What the owner is sent for `said` by `bot`; None for nothing.
pub fn text_of(bot: &str, said: &Said) -> Option<String> {
    match said {
        Said::Stopped => None,
        Said::Failed(why) => Some(format!("{bot} failed: {why}")),
        Said::Answer(t) if t.trim().is_empty() => Some(format!("({bot} finished without a word)")),
        Said::Answer(t) if t.len() > MAX_ANSWER => {
            let mut end = MAX_ANSWER;
            while !t.is_char_boundary(end) {
                end -= 1;
            }
            Some(format!("{}\n…(the rest is in {bot}'s terminal)", t[..end].trim_end()))
        }
        Said::Answer(t) => Some(t.trim().to_owned()),
    }
}

/// An owner's message waiting for its bot's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// Its delivery.
    pub id: i64,
    pub bot: String,
    /// The app it came by: `wechat`.
    pub via: String,
    /// The app's id for it (its envelope's).
    pub message: String,
    /// The terminal it went to.
    pub to: String,
    /// hc's turn of that terminal when it went in.
    pub turn: Option<u64>,
    /// When it went in.
    pub sent_at: i64,
}

/// How long a message is waited on for its answer: past it, `expired`.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(12 * 3600);

const CUT_OFF: Edge = ANSWER.edge("answering", "failed", Kind::Restart);

impl Store {
    /// The owner's messages waiting for an answer, oldest first.
    pub fn waiting_answers(&self) -> Result<Vec<Waiting>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, bot, substr(message_id, 1, instr(message_id, '/') - 1), substr(message_id, instr(message_id, '/') + 1), sent_to, reply_turn,
                 CAST(strftime('%s', sent_at) AS INTEGER)
             FROM deliveries WHERE reply = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map([ANSWER.start], |r| {
            Ok(Waiting {
                id: r.get(0)?,
                bot: r.get(1)?,
                via: r.get(2)?,
                message: r.get(3)?,
                to: r.get(4)?,
                turn: r.get::<_, Option<i64>>(5)?.map(|t| t as u64),
                sent_at: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Moves the answers of `ids` along `edge` (with `why`); how many
    /// moved. One already moved on is left as it is.
    pub fn move_answers(&mut self, ids: &[i64], edge: Edge, why: Option<&str>, now: i64) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut moved = 0;
        for id in ids {
            moved += tx.execute(
                "UPDATE deliveries SET reply = ?3, reply_error = ?4, replied_at = ?5 WHERE id = ?1 AND reply = ?2",
                params![id, edge.from, edge.to, why, format_utc(now)],
            )?;
        }
        tx.commit()?;
        Ok(moved)
    }

    /// At yonderd's start: answers it was sending when it stopped are
    /// `failed` (they may have gone; never sent again).
    pub fn fail_answering(&mut self) -> Result<usize> {
        Ok(self.conn.execute("UPDATE deliveries SET reply = ?2, reply_error = 'yonderd stopped while answering' WHERE reply = ?1", [CUT_OFF.from, CUT_OFF.to])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MARK: &str = "[yonder kind=message id=";

    fn env(id: &str, text: &str) -> String {
        format!("{MARK}{id} at=2026-11-30T15:58:32Z]\n{text}")
    }

    /// Lines as pi 1.7.0 writes them (cut down, the text made up).
    fn pi(role: &str, stop: Option<&str>, content: serde_json::Value) -> String {
        let mut m = serde_json::json!({"role": role, "content": content});
        if let Some(s) = stop {
            m["stopReason"] = s.into();
        }
        serde_json::json!({"type": "message", "id": "a1", "parentId": "a0", "message": m}).to_string()
    }

    fn user(text: &str) -> String {
        pi("user", None, serde_json::json!([{"type": "text", "text": text}]))
    }

    fn said(stop: &str, text: &str) -> String {
        pi("assistant", Some(stop), serde_json::json!([{"type": "thinking", "thinking": "hm"}, {"type": "text", "text": text}]))
    }

    fn file(lines: &[String]) -> String {
        let mut text = r#"{"type":"session","version":3,"id":"s1","cwd":"/tmp/example"}"#.to_string();
        for l in lines {
            text += "\n";
            text += l;
        }
        text + "\n"
    }

    fn answer(ids: &[&str], text: &str) -> Answered {
        Answered { ids: ids.iter().map(|s| s.to_string()).collect(), said: Said::Answer(text.into()), closed: false, file: None }
    }

    /// `answer`, something having come in after it.
    fn closed(ids: &[&str], text: &str) -> Answered {
        Answered { closed: true, ..answer(ids, text) }
    }

    /// `answer`, as found in `file`.
    fn in_file(a: Answered, file: &Path) -> Answered {
        Answered { file: Some(file.to_path_buf()), ..a }
    }

    #[test]
    fn the_owner_s_messages_are_known_by_their_envelope_at_a_line_s_start() {
        let two = format!("{}\n\n---\n\n{}", env("111", "hi"), env("222", "and"));
        assert_eq!(ids_in(&two), ["111", "222"]);
        // A body's envelope is escaped; one inside a line is not one.
        assert!(ids_in(&format!("x\n\\{MARK}333 at=t]\nsee {MARK}444 ")).is_empty());
        assert_eq!(ids_in("[yonder kind=message id=om_5 at=t group=oc_1]\nhi"), ["om_5"]);
        // As written before the app was left out, in a conversation gone on with.
        assert_eq!(ids_in("[yonder kind=message via=wechat from=owner id=7 at=t]\nhi"), ["7"]);
        assert!(ids_in("[yonder kind=message id= at=t]").is_empty());
        assert!(ids_in("[yonder kind=message id=8 at=t").is_empty());
        assert!(ids_in("[yonder kind=remind id=R-0001 trigger=time due=t]").is_empty());
    }

    /// pi: the steps on the way (`toolUse`, even with words) are not the
    /// answer; the turn's last words are. What came in before or after is
    /// not looked for.
    #[test]
    fn pi_s_answer_is_its_last_words_in_the_turn() {
        let text = file(&[
            user("an earlier one"),
            said("stop", "earlier"),
            user(&env("111", "who are you?")),
            said("toolUse", "let me look"),
            pi("toolResult", None, serde_json::json!([{"type": "text", "text": "ok"}])),
            said("stop", "I am nova."),
            user("[yonder kind=remind id=r1]\nwater"),
            said("stop", "drunk"),
        ]);
        let found = answers(Harness::Pi, &text, &["111"]);
        assert_eq!(found, Found { answered: vec![closed(&["111"], "I am nova.")], open: vec![] });
    }

    /// Two in one message, then one that came while it worked (pi takes it
    /// into the turn): one answer for the three, at the turn's end. A turn
    /// still going leaves its messages open.
    #[test]
    fn what_comes_in_during_a_turn_is_answered_with_it() {
        let both = format!("{}\n\n---\n\n{}", env("111", "a"), env("222", "b"));
        let text = file(&[user(&both), said("toolUse", "on it"), user(&env("333", "also c")), said("stop", "a, b and c")]);
        assert_eq!(answers(Harness::Pi, &text, &["111", "222", "333"]).answered, [answer(&["111", "222", "333"], "a, b and c")]);
        let going = file(&[user(&env("111", "a")), said("toolUse", "on it")]);
        assert_eq!(answers(Harness::Pi, &going, &["111"]), Found { answered: vec![], open: vec!["111".into()] });
        // Each turn its own: the second message came after the first's end.
        let two = file(&[user(&env("111", "a")), said("stop", "A"), user(&env("222", "b")), said("stop", "B")]);
        assert_eq!(answers(Harness::Pi, &two, &["111", "222"]).answered, [closed(&["111"], "A"), answer(&["222"], "B")]);
        // Not looked for: left alone.
        assert_eq!(answers(Harness::Pi, &two, &["222"]).answered, [answer(&["222"], "B")]);
    }

    /// A retry that worked replaces the error; one that did not, or a stop,
    /// ends the turn so.
    #[test]
    fn a_turn_ends_in_an_error_or_a_stop_too() {
        let failed = pi("assistant", Some("error"), serde_json::json!([]));
        let failed = failed.replace(r#""stopReason":"error""#, r#""stopReason":"error","errorMessage":"429 too many\ndetails""#);
        let text = file(&[user(&env("111", "a")), failed.clone(), said("stop", "fine now")]);
        assert_eq!(answers(Harness::Pi, &text, &["111"]).answered, [answer(&["111"], "fine now")]);
        let text = file(&[user(&env("111", "a")), failed]);
        assert_eq!(answers(Harness::Pi, &text, &["111"]).answered[0].said, Said::Failed("429 too many".into()));
        // An API's error, as pi wrote one: its status and message.
        assert_eq!(first_line(r#"429 {"error":{"message":"session limit, resets 3pm","type":"rate_limit_error"},"type":"error"}"#), "429: session limit, resets 3pm");
        assert_eq!(first_line("{not json"), "{not json");
        let text = file(&[user(&env("111", "a")), said("aborted", "")]);
        assert_eq!(answers(Harness::Pi, &text, &["111"]).answered[0].said, Said::Stopped);
    }

    /// codex 0.172.0's rollout (cut down): its `commentary` is on the way,
    /// its `final_answer` the answer.
    #[test]
    fn codex_s_answer_is_its_final_answer() {
        let item = |role: &str, phase: Option<&str>, kind: &str, text: &str| {
            let mut p = serde_json::json!({"type": "message", "role": role, "content": [{"type": kind, "text": text}]});
            if let Some(phase) = phase {
                p["phase"] = phase.into();
            }
            serde_json::json!({"timestamp": "2026-11-30T15:58:33Z", "type": "response_item", "payload": p}).to_string()
        };
        let text = file(&[
            item("developer", None, "input_text", "rules"),
            item("user", None, "input_text", "# AGENTS.md"),
            item("user", None, "input_text", &env("111", "status?")),
            item("assistant", Some("commentary"), "output_text", "checking"),
            r#"{"type":"response_item","payload":{"type":"function_call","name":"exec"}}"#.into(),
            item("assistant", Some("final_answer"), "output_text", "all green"),
            r#"{"type":"event_msg","payload":{"type":"task_complete"}}"#.into(),
        ]);
        assert_eq!(answers(Harness::Codex, &text, &["111"]).answered, [answer(&["111"], "all green")]);
        // Stopped (`/stop`, Esc): its turn_aborted ends it.
        let stopped = file(&[
            item("user", None, "input_text", &env("222", "sleep 60")),
            item("assistant", Some("commentary"), "output_text", "running it"),
            item("developer", None, "input_text", "<turn_aborted>"),
            r#"{"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"x"}}"#.into(),
        ]);
        assert_eq!(answers(Harness::Codex, &stopped, &["222"]).answered[0].said, Said::Stopped);
        assert!(answers(Harness::Claude, &text, &["111"]).answered.is_empty());
    }

    /// agy 1.5.22's transcript_full.jsonl (cut down): what it says on the
    /// way has tool calls, its answer none.
    #[test]
    fn agy_s_answer_is_its_response_without_tool_calls() {
        let step = |kind: &str, status: &str, extra: serde_json::Value| {
            let mut v = serde_json::json!({"step_index": 0, "source": "MODEL", "type": kind, "status": status, "created_at": "2026-12-03T01:21:09Z"});
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v.to_string()
        };
        let asked = |id: &str, text: &str| step("USER_INPUT", "DONE", serde_json::json!({"content": format!("<USER_REQUEST>\n{}\n</USER_REQUEST>", env(id, text))}));
        let text = file(&[
            asked("111", "status?"),
            step("SYSTEM_MESSAGE", "DONE", serde_json::json!({"content": "rules"})),
            step("PLANNER_RESPONSE", "DONE", serde_json::json!({"content": "checking", "tool_calls": [{"name": "run_command"}]})),
            step("GENERIC", "DONE", serde_json::json!({"content": "Command exited with code 0."})),
            step("PLANNER_RESPONSE", "DONE", serde_json::json!({"content": "all green"})),
        ]);
        assert_eq!(answers(Harness::Agy, &text, &["111"]).answered, [answer(&["111"], "all green")]);
        // What came in next (agy took it in after its answer): that turn is over.
        let next = text.clone() + &asked("555", "and?") + "\n";
        assert_eq!(answers(Harness::Agy, &next, &["111", "555"]), Found { answered: vec![closed(&["111"], "all green")], open: vec!["555".into()] });
        let stopped = file(&[asked("222", "sleep 60"), step("PLANNER_RESPONSE", "CANCELED", serde_json::json!({}))]);
        assert_eq!(answers(Harness::Agy, &stopped, &["222"]).answered[0].said, Said::Stopped);
        let failed = file(&[asked("333", "hi"), step("ERROR_MESSAGE", "DONE", serde_json::json!({"error": "API error (attempt 1): connection reset"}))]);
        assert_eq!(answers(Harness::Agy, &failed, &["333"]).answered[0].said, Said::Failed("API error (attempt 1): connection reset".into()));
        // A request that failed is not written: the message stays open.
        assert_eq!(answers(Harness::Agy, &file(&[asked("444", "hi")]), &["444"]).open, ["444"]);
    }

    #[test]
    fn what_the_owner_is_sent() {
        assert_eq!(text_of("nova", &Said::Answer("  hi \n".into())).unwrap(), "hi");
        assert_eq!(text_of("nova", &Said::Answer(" ".into())).unwrap(), "(nova finished without a word)");
        assert_eq!(text_of("nova", &Said::Failed("429".into())).unwrap(), "nova failed: 429");
        assert_eq!(text_of("nova", &Said::Stopped), None);
        let long = text_of("nova", &Said::Answer("好".repeat(3000))).unwrap();
        assert!(long.len() < MAX_ANSWER + 60 && long.ends_with("…(the rest is in nova's terminal)"));
    }

    /// Files are found by their harness's layout and when they changed,
    /// and read for the ids they have; an id in an older file (before a
    /// `/new`) is found there.
    #[test]
    fn session_files_are_looked_through_for_the_messages() {
        let dir = crate::test_dir("replies-files");
        let s = Sessions::under(&dir);
        let folder = s.pi.join("--tmp-example--");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("old.jsonl"), file(&[user(&env("111", "a")), said("stop", "A")])).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(folder.join("new.jsonl"), file(&[user(&env("222", "b")), said("toolUse", "hm")])).unwrap();
        std::fs::write(folder.join("notes.txt"), "x").unwrap();
        let since = SystemTime::now() - Duration::from_secs(60);
        let files = s.files(Harness::Pi, since);
        assert_eq!(files.iter().map(|f| f.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["new.jsonl", "old.jsonl"]);
        assert!(s.files(Harness::Pi, SystemTime::now() + Duration::from_secs(60)).is_empty());
        assert!(s.files(Harness::Codex, since).is_empty());
        let logs = s.agy.join("c1/.system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("transcript_full.jsonl"), "").unwrap();
        std::fs::write(logs.join("transcript.jsonl"), "").unwrap();
        assert_eq!(s.files(Harness::Agy, since), [logs.join("transcript_full.jsonl")]);
        let found = look(Harness::Pi, &files, &["111", "222", "333"]);
        assert_eq!(found, Found { answered: vec![in_file(answer(&["111"], "A"), &files[1])], open: vec!["222".into()] });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `line` as pi writes it, at `time`.
    fn at(time: &str, line: String) -> String {
        let mut v: serde_json::Value = serde_json::from_str(&line).unwrap();
        v["timestamp"] = time.into();
        v.to_string()
    }

    /// Session files written in this order, the last the newest.
    fn written(name: &str, files: &[(&str, String)]) -> (PathBuf, Vec<PathBuf>) {
        let dir = crate::test_dir(name);
        let mut paths = Vec::new();
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::write(&path, text).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            paths.insert(0, path);
        }
        (dir, paths)
    }

    /// The bot hands the owner's words on to a worker of its harness (`hc
    /// send`): the worker's file is the newer one and has the envelope at a
    /// line's start, inside hc's `<hc from=...>`. It is not the bot's: its
    /// answer is the bot's, whether the worker is done or not.
    #[test]
    fn the_owner_s_words_handed_on_are_not_the_bot_s_answer() {
        let asked = format!("{}\n\n{}", env("111", "a"), env("222", "b"));
        let bot = file(&[at("2026-11-30T15:58:33.100Z", user(&asked)), at("2026-11-30T15:59:40.000Z", said("stop", "asked ops; a and b"))]);
        let handed = format!("<hc from=\"t1 nova\">\n{asked}\nplease look\n</hc>");
        let going = file(&[at("2026-11-30T15:58:50.000Z", user(&handed)), at("2026-11-30T15:58:55.000Z", said("toolUse", "looking"))]);
        let done = file(&[at("2026-11-30T15:58:50.000Z", user(&handed)), at("2026-11-30T15:59:50.000Z", said("stop", "ops's own words"))]);
        for (name, worker) in [("replies-handed-going", going), ("replies-handed-done", done)] {
            let (dir, files) = written(name, &[("bot.jsonl", bot.clone()), ("worker.jsonl", worker)]);
            let theirs = Found { answered: vec![in_file(answer(&["111", "222"], "asked ops; a and b"), &files[1])], open: vec![] };
            assert_eq!(look(Harness::Pi, &files, &["111", "222"]), theirs, "{name}");
            std::fs::remove_dir_all(dir).unwrap();
        }
        // On one line with hc's tag (as hc wrote it to pi), or past a line
        // of the words handed on, not an envelope either.
        assert!(ids_in(&format!("<hc from=\"t1 nova\">{asked}\n</hc>")).is_empty());
        assert_eq!(ids_in(&format!("<hc from=\"t1 nova\">see\n{}\n</hc>\n{}", env("111", "a"), env("222", "b"))), ["222"]);
        // agy's, in its request: Yonder's (as agy 1.5.31 wrote them), and handed on.
        assert_eq!(ids_in(&format!("<USER_REQUEST>\n{asked}\n</USER_REQUEST>")), ["111", "222"]);
        assert!(ids_in(&format!("<USER_REQUEST>\n<hc from=\"t1 nova\">\n{asked}\n</hc>\n</USER_REQUEST>")).is_empty());
        // When it came, as pi and codex write it and as agy does.
        let millis = herdc_transcript::epoch_ms;
        assert_eq!(millis("2026-11-30T15:58:33.1Z"), Some(1_796_054_313_100));
        assert_eq!(millis("2026-11-30T15:58:33.123456Z"), Some(1_796_054_313_123));
        assert_eq!(millis("2026-11-30T15:58:33Z"), Some(1_796_054_313_000));
        assert_eq!(millis("2026-11-30T15:58:33.x1Z"), None);
    }

    /// A bot's session files growing for 60 looks after a history of about
    /// `history` bytes: `each` is given the files, newest first, and the
    /// messages waited on, after each look's lines are written. Between
    /// looks come messages, steps, answers and others' turns, a line cut
    /// halfway (in a character, too), one whole but for its end; a `/new`
    /// at look 30; a worker's
    /// file, the owner's words handed on, cut short (40), written over from
    /// its start (44: a `/fork` of the bot's, its last message as it came);
    /// another's made anew longer (48) and gone (52).
    fn growing(name: &str, history: usize, mut each: impl FnMut(usize, &[PathBuf], &[&str])) {
        use std::io::{Seek, Write};
        let dir = crate::test_dir(name);
        let path = |f: &str| dir.join(f);
        let add = |f: &str, text: &str| std::fs::OpenOptions::new().create(true).append(true).open(path(f)).unwrap().write_all(text.as_bytes()).unwrap();
        let mut clock = 1_796_000_000;
        let mut tick = || {
            clock += 1;
            format_utc(clock)
        };
        let big = "ok ".repeat(1400) + "好";
        let result = |text: &str| pi("toolResult", None, serde_json::json!([{"type": "text", "text": text}]));
        let mut text = file(&[]);
        let mut k = 0;
        while text.len() < history {
            for l in [user(&env(&format!("old{k}"), "earlier")), said("toolUse", "looking"), result(&big), said("stop", &format!("old {k}"))] {
                text += &at(&tick(), l);
                text += "\n";
            }
            k += 1;
        }
        add("a.jsonl", &text);
        let (mut bot, mut ids, mut half, mut asked) = ("a.jsonl", Vec::new(), String::new(), String::new());
        for round in 0..60 {
            let id = format!("m{}", round / 6);
            if round == 30 {
                bot = "b.jsonl";
                add(bot, &file(&[]));
            }
            let mut line = |l: String| at(&tick(), l) + "\n";
            match round % 6 {
                0 => {
                    ids.push(id.clone());
                    asked = line(user(&env(&id, "how goes it?")));
                    add(bot, &asked);
                }
                1 => add(bot, &(line(said("toolUse", "let me see")) + &line(result(&big)))),
                2 => {
                    let whole = line(said("toolUse", &format!("好{}", "看".repeat(round))));
                    let cut = if round == 14 { whole.find('看').unwrap() + 1 } else { whole.len() / 2 };
                    std::fs::OpenOptions::new().append(true).open(path(bot)).unwrap().write_all(&whole.as_bytes()[..cut]).unwrap();
                    half = whole;
                }
                3 => {
                    let written = std::fs::read(path(bot)).unwrap();
                    let start = written.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                    let done = half.as_bytes()[written.len() - start..].to_vec();
                    std::fs::OpenOptions::new().append(true).open(path(bot)).unwrap().write_all(&done).unwrap();
                    add(bot, &line(result(&big)));
                }
                // Once whole before its line's end is.
                4 if round == 22 => add(bot, line(said("stop", &format!("answer to {id}"))).trim_end()),
                4 => add(bot, &line(said("stop", &format!("answer to {id}")))),
                5 if round == 23 => add(bot, &(String::from("\n") + &line(user("[yonder kind=remind id=R-1]\nwater")))),
                _ => add(bot, &(line(user("[yonder kind=remind id=R-1]\nwater")) + &line(said("stop", "drunk")))),
            }
            match round {
                13 => add("w.jsonl", &(file(&[]) + &line(user(&format!("<hc from=\"t1 nova\">\n{}\n</hc>", env("m2", "how goes it?")))) + &line(said("stop", "the worker's")))),
                19 => add("v.jsonl", &(file(&[]) + &line(user(&env("m3", "how goes it?"))) + &line(said("stop", "the other's")))),
                40 => {
                    let w = std::fs::OpenOptions::new().write(true).open(path("w.jsonl")).unwrap();
                    w.set_len(40).unwrap();
                    add("w.jsonl", &(String::from("\n") + &line(user(&env("m6", "how goes it?")))));
                }
                44 => {
                    let mut w = std::fs::OpenOptions::new().write(true).open(path("w.jsonl")).unwrap();
                    w.seek(std::io::SeekFrom::Start(0)).unwrap();
                    w.write_all((file(&[]) + &asked + &line(said("stop", "over it")) + &" ".repeat(400) + "\n").as_bytes()).unwrap();
                }
                48 => {
                    std::fs::remove_file(path("v.jsonl")).unwrap();
                    add("v.jsonl", &(file(&[]) + &line(user(&env("m8", "how goes it?"))) + &line(result(&big)) + &line(said("stop", "anew"))));
                }
                52 => std::fs::remove_file(path("v.jsonl")).unwrap(),
                _ => {}
            }
            // The messages still waited on: the last three.
            let waited: Vec<&str> = ids.iter().rev().take(3).map(String::as_str).collect();
            each(round, &[path("v.jsonl"), path("w.jsonl"), path("b.jsonl"), path("a.jsonl")], &waited);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Each look at files growing (`growing`) read on from where the last
    /// left off (`Tails`) and whole (`look`): the same, every time. How
    /// long each took, the first's and the second's.
    fn read_on_and_whole(name: &str, history: usize) -> (Vec<Duration>, Vec<Duration>) {
        let (mut tails, mut on, mut whole, mut seen) = (Tails::default(), Vec::new(), Vec::new(), Found::default());
        growing(name, history, |round, files, ids| {
            let t = std::time::Instant::now();
            let read_on = tails.look(Harness::Pi, files, ids);
            on.push(t.elapsed());
            let t = std::time::Instant::now();
            let read_whole = look(Harness::Pi, files, ids);
            whole.push(t.elapsed());
            assert_eq!(read_on, read_whole, "look {round} for {ids:?}");
            seen.answered.extend(read_whole.answered);
            seen.open.extend(read_whole.open);
        });
        // What was looked for was found: answers, open ones, the fork's
        // (m7, as it came at the same time) and nothing handed on.
        let said: Vec<String> = seen.answered.iter().map(|a| format!("{:?}", a.said)).collect();
        assert!(said.iter().any(|s| s.contains("answer to m9")) && said.iter().any(|s| s.contains("over it")), "{said:?}");
        assert!(!said.iter().any(|s| s.contains("the worker's") || s.contains("the other's")) && !seen.open.is_empty());
        (on, whole)
    }

    #[test]
    fn what_is_read_on_from_where_the_last_look_left_off_is_what_is_read_whole() {
        read_on_and_whole("replies-read-on", 1 << 20);
    }

    /// How long looks took: the median, the longest and all.
    fn spread(mut took: Vec<Duration>) -> String {
        let all: Duration = took.iter().sum();
        took.sort();
        format!("median {:?}, longest {:?}, all {all:?}", took[took.len() / 2], took[took.len() - 1])
    }

    /// E1: `cargo test --release -p yonder-core --lib reading_on -- --ignored
    /// --nocapture`, the history `E1_BYTES` (16 MiB if not said). With
    /// `E1_FILE` (of `E1_HARNESS`), a session file of this computer's too:
    /// written again from its half in 60 pieces cut anywhere, looked
    /// through for its last three of the owner's messages.
    #[test]
    #[ignore]
    fn reading_on_takes_a_fraction_of_reading_whole() {
        let history: usize = std::env::var("E1_BYTES").ok().and_then(|b| b.parse().ok()).unwrap_or(16 << 20);
        let (on, whole) = read_on_and_whole("replies-e1", history);
        eprintln!("E1: {history} bytes, 60 looks; read on: {}; whole: {}", spread(on), spread(whole));
        let (Ok(real), Some(h)) = (std::env::var("E1_FILE"), std::env::var("E1_HARNESS").ok().as_deref().and_then(Harness::of)) else { return };
        let bytes = std::fs::read(real).unwrap();
        let all = ids_in(&String::from_utf8_lossy(&bytes).replace("\\n", "\n"));
        let ids: Vec<&str> = all.iter().rev().take(3).map(String::as_str).collect();
        let dir = crate::test_dir("replies-e1-real");
        let files = [dir.join("transcript.jsonl")];
        let (mut tails, mut on, mut whole, mut written) = (Tails::default(), Vec::new(), Vec::new(), 0);
        for round in 0..60 {
            let upto = bytes.len() / 2 + (bytes.len() - bytes.len() / 2) * (round + 1) / 60 - if round % 7 == 3 { 37 } else { 0 };
            std::io::Write::write_all(&mut std::fs::OpenOptions::new().create(true).append(true).open(&files[0]).unwrap(), &bytes[written..upto]).unwrap();
            written = upto;
            let t = std::time::Instant::now();
            let read_on = tails.look(h, &files, &ids);
            on.push(t.elapsed());
            let t = std::time::Instant::now();
            assert_eq!(read_on, look(h, &files, &ids), "look {round}");
            whole.push(t.elapsed());
        }
        let t = std::time::Instant::now();
        let parsed = answers(h, &String::from_utf8_lossy(&bytes), &ids);
        let once = t.elapsed();
        eprintln!("E1 real: {} bytes, {} of its {} messages; read on: {}; whole: {}; one parse of it whole {once:?} ({} answered)", bytes.len(), ids.len(), all.len(), spread(on), spread(whole), parsed.answered.len());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Handed on some other way (as the words a worker starts with, `hc
    /// run`): the envelope came to the bot first, so the file it came in
    /// earliest is the bot's. A `/new` moves what comes after to another.
    #[test]
    fn the_envelope_is_the_bot_s_where_it_came_first() {
        let bot = file(&[at("2026-11-30T15:58:33.100Z", user(&env("111", "a"))), at("2026-11-30T15:59:40.000Z", said("stop", "A"))]);
        let worker = file(&[at("2026-11-30T15:58:33.900Z", user(&env("111", "a"))), at("2026-11-30T15:59:50.000Z", said("stop", "the worker's"))]);
        let after_new = file(&[at("2026-11-30T16:10:00.000Z", user(&env("222", "b"))), at("2026-11-30T16:10:09.000Z", said("stop", "B"))]);
        let (dir, files) = written("replies-first", &[("bot.jsonl", bot), ("worker.jsonl", worker), ("new.jsonl", after_new)]);
        let found = look(Harness::Pi, &files, &["111", "222"]);
        assert_eq!(found, Found { answered: vec![in_file(answer(&["222"], "B"), &files[0]), in_file(answer(&["111"], "A"), &files[2])], open: vec![] });
        std::fs::remove_dir_all(dir).unwrap();
    }
}
