//! The bot's answer to what its owner said on WeChat (I1), sent back to
//! them: the last thing it said in the turn the message started, as its
//! harness wrote it in its session file. hc says when the turn is over
//! (its `turn` went up and it is not working, `hc ls`); the file says
//! what was said: no hook in the harness, nothing typed or read off the
//! screen.
//!
//! The owner's message is found in the file by its envelope
//! (`[yonder kind=message via=wechat from=owner id=<id> ...]`, at the
//! start of a line; a body's own is escaped, `envelope::escape`). What
//! ends a turn: pi's assistant message with `stopReason` `stop` (`toolUse`
//! is a step on the way; `error` and `aborted` end it too), codex's
//! assistant message not in its `commentary` phase (`final_answer`), or
//! its `turn_aborted` event (stopped), agy's `PLANNER_RESPONSE` done
//! without tool calls (`CANCELED`: stopped) or its `ERROR_MESSAGE`, as
//! seen in their files (pi 1.7.0, codex-cli 0.172.0, agy 1.5.22; agy
//! writes nothing for a turn whose request failed). A message that
//! came while one was being answered (pi takes it into the same turn) is
//! answered with it, by the one answer at the end.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::params;

use crate::commands::Harness;
use crate::store::{Result, Store};
use crate::when::format_utc;

/// How an owner's message starts in the bot's terminal, up to its id.
pub const MARK: &str = "[yonder kind=message via=wechat from=owner id=";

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
}

/// What a session file holds for the owner's messages looked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub answered: Vec<Answered>,
    /// In the file, with no end of a turn after them yet.
    pub open: Vec<String>,
}

impl Found {
    /// Every id it has, answered or open.
    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.answered
            .iter()
            .flat_map(|a| a.ids.iter())
            .chain(self.open.iter())
    }
}

enum Event {
    /// What came in (the owner's, a reminder, another agent's).
    In(String),
    /// A turn's end.
    End(Said),
}

/// The owner's message ids in `text`, envelopes at the start of a line.
pub fn ids_in(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix(MARK))
        .filter_map(|rest| {
            rest.split([' ', ']'])
                .next()
                .filter(|id| !id.is_empty())
                .map(String::from)
        })
        .collect()
}

/// The text parts of a message's `content`: a string, or the `text` of
/// its parts of `kinds`.
fn texts(content: &serde_json::Value, kinds: &[&str]) -> String {
    if let Some(s) = content.as_str() {
        return s.to_owned();
    }
    let parts = content.as_array().into_iter().flatten();
    let texts: Vec<&str> = parts
        .filter(|p| p["type"].as_str().is_some_and(|t| kinds.contains(&t)))
        .filter_map(|p| p["text"].as_str())
        .collect();
    texts.join("\n")
}

/// The first line of `text`; an API's error (`429 {"error":{"message":
/// "..."}}`, as pi writes it) its status and message only.
fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("no reason given");
    let said = line.find('{').and_then(|at| {
        let v: serde_json::Value = serde_json::from_str(&line[at..]).ok()?;
        let message = v["error"]["message"].as_str().or(v["message"].as_str())?;
        let status = line[..at].trim();
        Some(if status.is_empty() {
            message.to_owned()
        } else {
            format!("{status}: {message}")
        })
    });
    said.as_deref().unwrap_or(line).chars().take(300).collect()
}

/// The comings in and turns' ends in session file `text`, in order.
fn events(h: Harness, text: &str) -> Vec<Event> {
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        match h {
            Harness::Pi if v["type"] == "message" => {
                let m = &v["message"];
                match m["role"].as_str() {
                    Some("user") => out.push(Event::In(texts(&m["content"], &["text"]))),
                    Some("assistant") => match m["stopReason"].as_str() {
                        Some("toolUse") => {}
                        Some("error") => out.push(Event::End(Said::Failed(first_line(
                            m["errorMessage"].as_str().unwrap_or(""),
                        )))),
                        Some("aborted") => out.push(Event::End(Said::Stopped)),
                        _ => out.push(Event::End(Said::Answer(texts(&m["content"], &["text"])))),
                    },
                    _ => {}
                }
            }
            Harness::Codex if v["type"] == "response_item" && v["payload"]["type"] == "message" => {
                let p = &v["payload"];
                match p["role"].as_str() {
                    Some("user") => out.push(Event::In(texts(&p["content"], &["input_text"]))),
                    Some("assistant") if p["phase"] != "commentary" => out.push(Event::End(
                        Said::Answer(texts(&p["content"], &["output_text"])),
                    )),
                    _ => {}
                }
            }
            Harness::Codex
                if v["type"] == "event_msg" && v["payload"]["type"] == "turn_aborted" =>
            {
                out.push(Event::End(Said::Stopped))
            }
            Harness::Agy => match (v["type"].as_str(), v["status"].as_str()) {
                (Some("USER_INPUT"), _) => {
                    out.push(Event::In(v["content"].as_str().unwrap_or("").to_owned()))
                }
                (Some("PLANNER_RESPONSE"), Some("CANCELED")) => out.push(Event::End(Said::Stopped)),
                (Some("PLANNER_RESPONSE"), Some("DONE"))
                    if v["tool_calls"].as_array().is_none_or(Vec::is_empty) =>
                {
                    out.push(Event::End(Said::Answer(
                        v["content"].as_str().unwrap_or("").to_owned(),
                    )))
                }
                (Some("ERROR_MESSAGE"), _) => out.push(Event::End(Said::Failed(first_line(
                    v["error"].as_str().or(v["content"].as_str()).unwrap_or(""),
                )))),
                _ => {}
            },
            _ => {}
        }
    }
    out
}

/// What session file `text` of harness `h` holds for the owner's
/// messages `ids`: for each, the end of the turn it came in, which may
/// answer several; those in it with none yet are open. Whatever comes in
/// after a turn ended starts another; what comes in before (pi takes it
/// into the turn going on) is answered with the rest.
pub fn answers(h: Harness, text: &str, ids: &[&str]) -> Found {
    let mut found = Found::default();
    let (mut asked, mut end, mut seen) = (Vec::new(), None, HashSet::new());
    for e in events(h, text) {
        match e {
            Event::In(text) => {
                if let Some(said) = end.take()
                    && !asked.is_empty()
                {
                    found.answered.push(Answered {
                        ids: std::mem::take(&mut asked),
                        said,
                    });
                }
                for id in ids_in(&text) {
                    if ids.contains(&id.as_str()) && seen.insert(id.clone()) {
                        asked.push(id);
                    }
                }
            }
            Event::End(said) if !asked.is_empty() => end = Some(said),
            Event::End(_) => {}
        }
    }
    match end {
        Some(said) if !asked.is_empty() => found.answered.push(Answered { ids: asked, said }),
        _ => found.open = asked,
    }
    found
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
        Sessions {
            pi: home.join(".pi/agent/sessions"),
            codex: home.join(".codex/sessions"),
            agy: home.join(".gemini/antigravity-cli/brain"),
        }
    }

    /// The session files of `h` written since `since`, newest first.
    pub fn files(&self, h: Harness, since: SystemTime) -> Vec<PathBuf> {
        let (root, depth) = match h {
            Harness::Pi => (&self.pi, 2),
            Harness::Codex => (&self.codex, 4),
            Harness::Agy => (&self.agy, 4),
            Harness::Other => return Vec::new(),
        };
        let mut files = Vec::new();
        walk(root, depth, since, &mut files);
        if h == Harness::Agy {
            files.retain(|(p, _)| p.file_name().is_some_and(|n| n == AGY_FILE));
        }
        files.sort_by_key(|f| std::cmp::Reverse(f.1));
        files.into_iter().map(|(p, _)| p).collect()
    }
}

/// The `.jsonl` files `depth` folders down from `dir` changed since `since`.
fn walk(dir: &Path, depth: usize, since: SystemTime, out: &mut Vec<(PathBuf, SystemTime)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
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

/// What `files` (of harness `h`) hold for the owner's messages `ids`,
/// each file read whole that has one of them. Each id from the first
/// file that has it (a `/new` in between moves the rest to another).
pub fn look(h: Harness, files: &[PathBuf], ids: &[&str]) -> Found {
    let mut found = Found::default();
    let mut left: Vec<&str> = ids.to_vec();
    for file in files {
        if left.is_empty() {
            break;
        }
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        if !left.iter().any(|id| text.contains(&format!("{MARK}{id} "))) {
            continue;
        }
        let here = answers(h, &text, &left);
        let had: HashSet<&String> = here.ids().collect();
        left.retain(|id| !had.contains(&id.to_string()));
        found.answered.extend(here.answered);
        found.open.extend(here.open);
    }
    found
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
            Some(format!(
                "{}\n…(the rest is in {bot}'s terminal)",
                t[..end].trim_end()
            ))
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
    /// WeChat's id for it (its envelope's).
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

impl Store {
    /// The owner's messages among `ids` (deliveries just sent to a pi or
    /// codex, at hc's `turn`) wait for their answer.
    pub fn await_answers(&mut self, ids: &[i64], turn: Option<u64>) -> Result<()> {
        let tx = self.conn.transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE deliveries SET reply = 'waiting', reply_turn = ?2 WHERE id = ?1 AND state = 'sent' AND message_id LIKE 'wechat/%' AND reply IS NULL",
                params![id, turn.map(|t| t as i64)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The owner's messages waiting for an answer, oldest first.
    pub fn waiting_answers(&self) -> Result<Vec<Waiting>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, bot, substr(message_id, 8), sent_to, reply_turn, CAST(strftime('%s', sent_at) AS INTEGER)
             FROM deliveries WHERE reply = 'waiting' ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Waiting {
                id: r.get(0)?,
                bot: r.get(1)?,
                message: r.get(2)?,
                to: r.get(3)?,
                turn: r.get::<_, Option<i64>>(4)?.map(|t| t as u64),
                sent_at: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Moves the answers of `ids` from `from` to `to` (with `why`); how
    /// many moved. One already moved on is left as it is.
    pub fn move_answers(
        &mut self,
        ids: &[i64],
        from: &str,
        to: &str,
        why: Option<&str>,
        now: i64,
    ) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut moved = 0;
        for id in ids {
            moved += tx.execute(
                "UPDATE deliveries SET reply = ?3, reply_error = ?4, replied_at = ?5 WHERE id = ?1 AND reply = ?2",
                params![id, from, to, why, format_utc(now)],
            )?;
        }
        tx.commit()?;
        Ok(moved)
    }

    /// At yonderd's start: answers it was sending when it stopped are
    /// `failed` (they may have gone; never sent again).
    pub fn fail_answering(&mut self) -> Result<usize> {
        Ok(self.conn.execute("UPDATE deliveries SET reply = 'failed', reply_error = 'yonderd stopped while answering' WHERE reply = 'answering'", [])?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(id: &str, text: &str) -> String {
        format!("{MARK}{id} at=2026-11-30T15:58:32Z]\n{text}")
    }

    /// Lines as pi 1.7.0 writes them (cut down, the text made up).
    fn pi(role: &str, stop: Option<&str>, content: serde_json::Value) -> String {
        let mut m = serde_json::json!({"role": role, "content": content});
        if let Some(s) = stop {
            m["stopReason"] = s.into();
        }
        serde_json::json!({"type": "message", "id": "a1", "parentId": "a0", "message": m})
            .to_string()
    }

    fn user(text: &str) -> String {
        pi(
            "user",
            None,
            serde_json::json!([{"type": "text", "text": text}]),
        )
    }

    fn said(stop: &str, text: &str) -> String {
        pi(
            "assistant",
            Some(stop),
            serde_json::json!([{"type": "thinking", "thinking": "hm"}, {"type": "text", "text": text}]),
        )
    }

    fn file(lines: &[String]) -> String {
        let mut text =
            r#"{"type":"session","version":3,"id":"s1","cwd":"/tmp/example"}"#.to_string();
        for l in lines {
            text += "\n";
            text += l;
        }
        text + "\n"
    }

    fn answer(ids: &[&str], text: &str) -> Answered {
        Answered {
            ids: ids.iter().map(|s| s.to_string()).collect(),
            said: Said::Answer(text.into()),
        }
    }

    #[test]
    fn the_owner_s_messages_are_known_by_their_envelope_at_a_line_s_start() {
        let two = format!("{}\n\n---\n\n{}", env("111", "hi"), env("222", "and"));
        assert_eq!(ids_in(&two), ["111", "222"]);
        // A body's envelope is escaped; one inside a line is not one.
        assert!(ids_in(&format!("x\n\\{MARK}333 at=t]\nsee {MARK}444 ")).is_empty());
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
            pi(
                "toolResult",
                None,
                serde_json::json!([{"type": "text", "text": "ok"}]),
            ),
            said("stop", "I am nova."),
            user("[yonder kind=remind id=r1]\nwater"),
            said("stop", "drunk"),
        ]);
        let found = answers(Harness::Pi, &text, &["111"]);
        assert_eq!(
            found,
            Found {
                answered: vec![answer(&["111"], "I am nova.")],
                open: vec![]
            }
        );
    }

    /// Two in one message, then one that came while it worked (pi takes it
    /// into the turn): one answer for the three, at the turn's end. A turn
    /// still going leaves its messages open.
    #[test]
    fn what_comes_in_during_a_turn_is_answered_with_it() {
        let both = format!("{}\n\n---\n\n{}", env("111", "a"), env("222", "b"));
        let text = file(&[
            user(&both),
            said("toolUse", "on it"),
            user(&env("333", "also c")),
            said("stop", "a, b and c"),
        ]);
        assert_eq!(
            answers(Harness::Pi, &text, &["111", "222", "333"]).answered,
            [answer(&["111", "222", "333"], "a, b and c")]
        );
        let going = file(&[user(&env("111", "a")), said("toolUse", "on it")]);
        assert_eq!(
            answers(Harness::Pi, &going, &["111"]),
            Found {
                answered: vec![],
                open: vec!["111".into()]
            }
        );
        // Each turn its own: the second message came after the first's end.
        let two = file(&[
            user(&env("111", "a")),
            said("stop", "A"),
            user(&env("222", "b")),
            said("stop", "B"),
        ]);
        assert_eq!(
            answers(Harness::Pi, &two, &["111", "222"]).answered,
            [answer(&["111"], "A"), answer(&["222"], "B")]
        );
        // Not looked for: left alone.
        assert_eq!(
            answers(Harness::Pi, &two, &["222"]).answered,
            [answer(&["222"], "B")]
        );
    }

    /// A retry that worked replaces the error; one that did not, or a stop,
    /// ends the turn so.
    #[test]
    fn a_turn_ends_in_an_error_or_a_stop_too() {
        let failed = pi("assistant", Some("error"), serde_json::json!([]));
        let failed = failed.replace(
            r#""stopReason":"error""#,
            r#""stopReason":"error","errorMessage":"429 too many\ndetails""#,
        );
        let text = file(&[
            user(&env("111", "a")),
            failed.clone(),
            said("stop", "fine now"),
        ]);
        assert_eq!(
            answers(Harness::Pi, &text, &["111"]).answered,
            [answer(&["111"], "fine now")]
        );
        let text = file(&[user(&env("111", "a")), failed]);
        assert_eq!(
            answers(Harness::Pi, &text, &["111"]).answered[0].said,
            Said::Failed("429 too many".into())
        );
        // An API's error, as pi wrote one: its status and message.
        assert_eq!(
            first_line(
                r#"429 {"error":{"message":"session limit, resets 3pm","type":"rate_limit_error"},"type":"error"}"#
            ),
            "429: session limit, resets 3pm"
        );
        assert_eq!(first_line("{not json"), "{not json");
        let text = file(&[user(&env("111", "a")), said("aborted", "")]);
        assert_eq!(
            answers(Harness::Pi, &text, &["111"]).answered[0].said,
            Said::Stopped
        );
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
            item(
                "assistant",
                Some("final_answer"),
                "output_text",
                "all green",
            ),
            r#"{"type":"event_msg","payload":{"type":"task_complete"}}"#.into(),
        ]);
        assert_eq!(
            answers(Harness::Codex, &text, &["111"]).answered,
            [answer(&["111"], "all green")]
        );
        // Stopped (`/stop`, Esc): its turn_aborted ends it.
        let stopped = file(&[
            item("user", None, "input_text", &env("222", "sleep 60")),
            item("assistant", Some("commentary"), "output_text", "running it"),
            item("developer", None, "input_text", "<turn_aborted>"),
            r#"{"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"x"}}"#.into(),
        ]);
        assert_eq!(
            answers(Harness::Codex, &stopped, &["222"]).answered[0].said,
            Said::Stopped
        );
        assert!(answers(Harness::Other, &text, &["111"]).answered.is_empty());
    }

    /// agy 1.5.22's transcript_full.jsonl (cut down): what it says on the
    /// way has tool calls, its answer none.
    #[test]
    fn agy_s_answer_is_its_response_without_tool_calls() {
        let step = |kind: &str, status: &str, extra: serde_json::Value| {
            let mut v = serde_json::json!({"step_index": 0, "source": "MODEL", "type": kind, "status": status, "created_at": "2026-12-03T01:21:09Z"});
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            v.to_string()
        };
        let asked = |id: &str, text: &str| {
            step(
                "USER_INPUT",
                "DONE",
                serde_json::json!({"content": format!("<USER_REQUEST>\n{}\n</USER_REQUEST>", env(id, text))}),
            )
        };
        let text = file(&[
            asked("111", "status?"),
            step(
                "SYSTEM_MESSAGE",
                "DONE",
                serde_json::json!({"content": "rules"}),
            ),
            step(
                "PLANNER_RESPONSE",
                "DONE",
                serde_json::json!({"content": "checking", "tool_calls": [{"name": "run_command"}]}),
            ),
            step(
                "GENERIC",
                "DONE",
                serde_json::json!({"content": "Command exited with code 0."}),
            ),
            step(
                "PLANNER_RESPONSE",
                "DONE",
                serde_json::json!({"content": "all green"}),
            ),
        ]);
        assert_eq!(
            answers(Harness::Agy, &text, &["111"]).answered,
            [answer(&["111"], "all green")]
        );
        let stopped = file(&[
            asked("222", "sleep 60"),
            step("PLANNER_RESPONSE", "CANCELED", serde_json::json!({})),
        ]);
        assert_eq!(
            answers(Harness::Agy, &stopped, &["222"]).answered[0].said,
            Said::Stopped
        );
        let failed = file(&[
            asked("333", "hi"),
            step(
                "ERROR_MESSAGE",
                "DONE",
                serde_json::json!({"error": "API error (attempt 1): connection reset"}),
            ),
        ]);
        assert_eq!(
            answers(Harness::Agy, &failed, &["333"]).answered[0].said,
            Said::Failed("API error (attempt 1): connection reset".into())
        );
        // A request that failed is not written: the message stays open.
        assert_eq!(
            answers(Harness::Agy, &file(&[asked("444", "hi")]), &["444"]).open,
            ["444"]
        );
    }

    #[test]
    fn what_the_owner_is_sent() {
        assert_eq!(
            text_of("nova", &Said::Answer("  hi \n".into())).unwrap(),
            "hi"
        );
        assert_eq!(
            text_of("nova", &Said::Answer(" ".into())).unwrap(),
            "(nova finished without a word)"
        );
        assert_eq!(
            text_of("nova", &Said::Failed("429".into())).unwrap(),
            "nova failed: 429"
        );
        assert_eq!(text_of("nova", &Said::Stopped), None);
        let long = text_of("nova", &Said::Answer("好".repeat(3000))).unwrap();
        assert!(
            long.len() < MAX_ANSWER + 60 && long.ends_with("…(the rest is in nova's terminal)")
        );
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
        std::fs::write(
            folder.join("old.jsonl"),
            file(&[user(&env("111", "a")), said("stop", "A")]),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(
            folder.join("new.jsonl"),
            file(&[user(&env("222", "b")), said("toolUse", "hm")]),
        )
        .unwrap();
        std::fs::write(folder.join("notes.txt"), "x").unwrap();
        let since = SystemTime::now() - Duration::from_secs(60);
        let files = s.files(Harness::Pi, since);
        assert_eq!(
            files
                .iter()
                .map(|f| f.file_name().unwrap().to_str().unwrap())
                .collect::<Vec<_>>(),
            ["new.jsonl", "old.jsonl"]
        );
        assert!(
            s.files(Harness::Pi, SystemTime::now() + Duration::from_secs(60))
                .is_empty()
        );
        assert!(s.files(Harness::Codex, since).is_empty());
        let logs = s.agy.join("c1/.system_generated/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("transcript_full.jsonl"), "").unwrap();
        std::fs::write(logs.join("transcript.jsonl"), "").unwrap();
        assert_eq!(
            s.files(Harness::Agy, since),
            [logs.join("transcript_full.jsonl")]
        );
        let found = look(Harness::Pi, &files, &["111", "222", "333"]);
        assert_eq!(
            found,
            Found {
                answered: vec![answer(&["111"], "A")],
                open: vec!["222".into()]
            }
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
