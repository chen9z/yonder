//! An agent's session as a conversation: Pi's, Claude Code's, codex's or
//! agy's ([`Harness`]), each from the file the harness writes. Below,
//! Pi's; the others are read the same way, line by line as the file
//! grows ([`claude`], [`codex`], [`agy`]).
//!
//! Pi keeps each session in a file of
//! its own (`~/.pi/agent/sessions/<folder>/<time>_<id>.jsonl`), one entry
//! a line, each naming the one before it: going back and compacting
//! branch it, so what is said now is the line from the last entry back.
//! The file is read as it grows (`file.read` gives lines from where it
//! left off), and told as what was said: the person's words, the
//! replies, the tools used between them. Going back to before one of
//! the person's messages is done as a person does it, by Pi's keys
//! ([`rewind`]).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;

pub mod did;
pub mod edits;
pub mod feed;
pub mod follow;
pub mod locate;
pub mod named;
pub mod post;

/// Lines read first: the end of a long session, not all of it.
pub const TAIL: usize = 800;

/// How much of a tool's result is kept (it is shown on its own page).
const RESULT: usize = 6000;

/// How much of what a tool was given is kept (a file written, an edit).
const INPUT: usize = 20000;

/// Whose session file it is: how it is found and read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Harness {
    #[default]
    Pi,
    /// Claude Code: `~/.claude/projects/<folder>/<id>.jsonl`, entries
    /// chained by `uuid` and `parentUuid`.
    Claude,
    /// codex: `~/.codex/sessions/<y>/<m>/<d>/rollout-<time>-<id>.jsonl`,
    /// one line after another (no chain).
    Codex,
    /// Antigravity's CLI: `~/.gemini/antigravity-cli/brain/<id>/
    /// .system_generated/logs/transcript_full.jsonl`, a step a line.
    Agy,
}

impl Harness {
    /// The harness a program's key (herdr's program table: `pi`,
    /// `claude`, `codex`; its path, too) or a report's app names, if one
    /// read here.
    pub fn of(name: &str) -> Option<Harness> {
        match name.rsplit('/').next().unwrap_or(name) {
            "pi" => Some(Harness::Pi),
            "claude" | "claude-code" => Some(Harness::Claude),
            "codex" => Some(Harness::Codex),
            "antigravity" | "agy" => Some(Harness::Agy),
            _ => None,
        }
    }

    /// Whether `turn` knows when its turns are over: Claude Code's answers
    /// are not known to end (not tried).
    pub fn turns(self) -> bool {
        self != Harness::Claude
    }

    /// Its name as `yonder feed --harness` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Harness::Pi => "pi",
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Agy => "agy",
        }
    }
}

/// One thing said, as the conversation shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", content = "v", rename_all = "snake_case")]
pub enum Said {
    /// What the person wrote.
    You { text: String, images: usize },
    /// What came through hc (`<hc from="t32 ivy">…</hc>`): another
    /// agent's words, `from` it (its address, maybe its name after); with
    /// no `from`, hc's own news (an agent it started ended). Pi takes it
    /// as the person's, and so does its tree.
    Told { from: Option<String>, text: String },
    /// The agent's words, Markdown.
    Reply(String),
    /// Tools used one after another, between words.
    Tools(Vec<Call>),
    /// What came before was summed up (Pi's compaction).
    Compacted,
    /// The model failed: why.
    Failed(String),
    /// Stopped before it was done (Esc).
    Stopped,
    /// The session itself changed, by a command (`/name`, `/model`).
    Changed(Change),
}

/// What a command changed: the session's name, the model, how hard it
/// thinks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", content = "v", rename_all = "snake_case")]
pub enum Change {
    Name(String),
    Model(String),
    Thinking(String),
}

/// A tool used: its name, what it was given (`said` in a line, `input`
/// whole: the command, the file written, an edit as `- `/`+ ` lines when
/// `diff`), and what came back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub said: String,
    pub input: String,
    pub diff: bool,
    pub result: Option<String>,
    pub error: bool,
    /// The pictures it gave back, each as a `data:` URI (empty where the
    /// conversation is told: asked for with the call).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
    /// What it asks the person.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<Question>,
    /// What each of `asks` was answered (empty: it wasn't), once it was.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<String>,
    /// The files it changed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<edits::Edit>,
}

/// A question an agent's tool asks, with the answers it offers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Question {
    /// What it is about, in a word or two, if said.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub header: String,
    pub question: String,
    /// Several may be chosen.
    pub multi: bool,
    pub options: Vec<Choice>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub label: String,
    /// What it means, if said.
    pub about: String,
}

/// What a tool asks the person: Pi's `ask_user_question` (the
/// `rpiv-ask-user-question` extension's), Claude Code's `AskUserQuestion`,
/// and agy's `ask_question`, its questions JSON in a string (as seen in
/// their files, 2026-12-22 and 2027-01-01).
fn asks(name: &str, args: &Value) -> Vec<Question> {
    if !matches!(name, "ask_user_question" | "ask_question" | "AskUserQuestion") {
        return Vec::new();
    }
    let said = args["questions"].as_str().and_then(|s| serde_json::from_str(&s.replace(|c: char| c.is_control(), " ")).ok());
    let all: &Value = said.as_ref().unwrap_or(&args["questions"]);
    let words = |v: &Value| v.as_str().unwrap_or_default().trim().to_owned();
    all.as_array()
        .into_iter()
        .flatten()
        .map(|q| Question {
            header: words(&q["header"]),
            question: words(&q["question"]),
            multi: q["multiSelect"] == true || q["is_multi_select"] == true,
            options: q["options"].as_array().into_iter().flatten().map(|o| if o.is_string() { Choice { label: words(o), ..Choice::default() } } else { Choice { label: words(&o["label"]), about: words(&o["description"]) } }).collect(),
        })
        .collect()
}

/// What each of `asks` was answered, as the tool gave it back (`said`):
/// Pi's and Claude Code's `"<question>"="<answer>"`, agy's `A1: <answer>`,
/// a line each. None of it read: no answers.
fn answers(asks: &[Question], said: &str) -> Vec<String> {
    let mut left = said;
    let mut out: Vec<String> = asks.iter().enumerate().map(|(i, q)| {
        if let Some(a) = said.lines().find_map(|l| l.strip_prefix(&format!("A{}: ", i + 1))) {
            return a.trim().to_owned();
        }
        let begins = format!("\"{}\"=\"", q.question);
        let Some((_, after)) = left.split_once(&begins) else { return String::new() };
        // To where the next begins, or the last quote: one may be in it.
        let next = asks[i + 1..].iter().filter_map(|q| after.find(&format!("\"{}\"=\"", q.question))).min();
        let whole = &after[..next.unwrap_or(after.len())];
        left = &after[whole.len()..];
        whole.rsplit_once('"').map_or(whole, |(a, _)| a).trim().to_owned()
    }).collect();
    if out.iter().all(String::is_empty) {
        out.clear();
    }
    out
}

/// A piece of the conversation, keyed to stay the same row as it grows;
/// `at` when it was said (ms since the epoch, 0: not known).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub id: String,
    pub said: Said,
    pub at: u64,
}

#[derive(Clone, Debug)]
enum Kind {
    You { text: String, images: usize },
    /// What it thought, its words and tool calls in order; how it leaves
    /// its turn.
    Answer { parts: Vec<Part>, end: End },
    /// What tools gave back (Claude Code gives back several in one entry).
    Results(Vec<Back>),
    Shell { command: String, output: String, failed: bool },
    Compacted,
    Change(Change),
    Other,
}

/// How an answer leaves its turn.
#[derive(Clone, Debug)]
enum End {
    /// Going on: a step on the way (tools to call), or not known to end.
    Going,
    /// The turn is over: the agent said all it would.
    Done,
    /// The model failed: why.
    Failed(String),
    /// Stopped before it was done (Esc, `/stop`).
    Stopped,
}

#[derive(Clone, Debug)]
enum Part {
    Thought(String),
    Words(String),
    Call(Call),
}

/// What a tool gave back: the call it answers, its text, its pictures
/// (`data:` URIs), whether it failed.
#[derive(Clone, Debug, Default)]
struct Back {
    call: String,
    text: String,
    pictures: Vec<String>,
    error: bool,
}

/// The name of a [`Call`] that is no tool's: what the model thought, whole
/// in its `input`.
pub const THINKING: &str = "thinking";

/// What was thought, if it says anything (some models give only its seal).
fn thought(text: &Value) -> Option<Part> {
    text.as_str().map(str::trim).filter(|t| !t.is_empty()).map(|t| Part::Thought(t.to_owned()))
}

fn data_uri(mime: &Value, data: &Value) -> Option<String> {
    Some(format!("data:{};base64,{}", mime.as_str()?, data.as_str()?))
}

#[derive(Clone, Debug)]
struct Entry {
    parent: Option<String>,
    kind: Kind,
    at: u64,
    /// Its line in the file (codex's are in this order).
    n: usize,
    /// The tokens it says are in the context, and the model, if it says.
    tokens: Option<u64>,
    model: Option<String>,
}

/// What the agent's context holds, as the last answer said: its tokens
/// (that request's and what it wrote back: what the next starts from;
/// None since a compaction, until the next answer) and the model.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Context {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// What a line of `h`'s says of the context: pi's answer its `usage`
/// (`totalTokens`: input, output and the cache read and written), Claude
/// Code's its `usage` (the same four), codex's `token_count` event its
/// last request's `total_tokens` (input with the cached, and output),
/// agy's answer its `input_tokens`, `cache_read_tokens` and
/// `output_tokens`; the model as each names it (codex's in its
/// `turn_context`, pi's `model_change` too), without a provider's path
/// (as seen in their files, 2026-12-20).
fn context_of(h: Harness, v: &Value) -> (Option<u64>, Option<String>) {
    let n = |v: &Value| v.as_u64();
    let sum = |v: &Value, keys: &[&str]| keys.iter().map(|k| v[*k].as_u64()).sum::<Option<u64>>();
    let (tokens, model) = match h {
        Harness::Pi => {
            let m = &v["message"];
            let answer = m["role"] == "assistant";
            let tokens = answer.then(|| n(&m["usage"]["totalTokens"])).flatten();
            (tokens, if answer { m["model"].as_str() } else { v["modelId"].as_str() })
        }
        Harness::Claude => {
            let m = &v["message"];
            // Its own notes (`<synthetic>`, no tokens) say nothing of it.
            let answer = v["type"] == "assistant" && v["isSidechain"] != true && v["isApiErrorMessage"] != true && m["model"] != "<synthetic>";
            let u = &m["usage"];
            let tokens = answer.then(|| sum(u, &["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "output_tokens"]).or_else(|| sum(u, &["input_tokens", "output_tokens"]))).flatten();
            (tokens, answer.then(|| m["model"].as_str()).flatten())
        }
        Harness::Codex => {
            let p = &v["payload"];
            match (v["type"].as_str(), p["type"].as_str()) {
                (Some("event_msg"), Some("token_count")) => (n(&p["info"]["last_token_usage"]["total_tokens"]), None),
                (Some("turn_context"), _) => (None, p["model"].as_str()),
                _ => (None, None),
            }
        }
        Harness::Agy if v["type"] == "PLANNER_RESPONSE" => (sum(v, &["input_tokens", "cache_read_tokens", "output_tokens"]).or_else(|| sum(v, &["input_tokens", "output_tokens"])), v["model"].as_str()),
        Harness::Agy => (None, None),
    };
    let model = model.filter(|m| !m.is_empty()).map(|m| m.rsplit('/').next().unwrap_or(m).to_owned());
    (tokens, model)
}

/// A session as read so far: from line `start` to line `read` of its
/// file (earlier lines can be read in later, before them).
#[derive(Clone, Debug, Default)]
pub struct Transcript {
    /// Whose file it is (Pi's by default).
    pub harness: Harness,
    entries: HashMap<String, Entry>,
    /// The entry on the last line read, and that line.
    last: Option<(usize, String)>,
    /// Lines of the file read (the next read starts after them).
    pub read: usize,
    /// The first line read (0: none yet).
    pub start: usize,
    /// Keeps the pictures tools gave back, not only how many: most of a
    /// session's bytes, wanted only with a call asked for whole.
    pub pictures: bool,
}

impl Transcript {
    /// None read yet, of `harness`'s file.
    pub fn new(harness: Harness) -> Transcript {
        Transcript { harness, ..Transcript::default() }
    }

    /// It began before the lines read: older entries aren't known.
    pub fn cut(&self) -> bool {
        self.start > 1
    }

    /// Takes in the lines a read gave (`first`: the first one's number),
    /// after those read or before them.
    pub fn take(&mut self, read: &Read) {
        let count = read.text.lines().count();
        for (i, line) in read.text.lines().enumerate() {
            self.add(line, read.first + i);
        }
        if self.start == 0 || read.first < self.start {
            self.start = read.first.max(1);
        }
        self.read = self.read.max(read.first.saturating_sub(1) + count);
    }

    fn add(&mut self, line: &str, n: usize) {
        let Ok(v) = serde_json::from_str::<Value>(line) else { return };
        let Some((id, parent, mut kind)) = entry(self.harness, &v, n) else { return };
        if let Kind::Results(all) = &mut kind
            && !self.pictures
        {
            all.iter_mut().flat_map(|b| &mut b.pictures).for_each(|p| *p = String::new());
        }
        // agy's steps in their order: one written again later replaces it.
        let n = if self.harness == Harness::Agy { v["step_index"].as_u64().map_or(n, |s| s as usize) } else { n };
        let at = when(&v).unwrap_or(0);
        let (tokens, model) = context_of(self.harness, &v);
        self.entries.insert(id.clone(), Entry { parent, kind, at, n, tokens, model });
        if self.last.as_ref().is_none_or(|(m, _)| n >= *m) {
            self.last = Some((n, id));
        }
    }
}

/// An entry of `h`'s (on line `n`): its id, the one before it, what it is.
fn entry(h: Harness, v: &Value, n: usize) -> Option<(String, Option<String>, Kind)> {
    match h {
        Harness::Pi => pi(v),
        Harness::Claude => claude::entry(v),
        Harness::Codex => codex::entry(v, n),
        Harness::Agy => agy::entry(v),
    }
}

/// What a line of `h`'s is, whether or not it has its id.
fn kind(h: Harness, v: &Value) -> Option<Kind> {
    match h {
        Harness::Pi => Some(pi_kind(v)),
        Harness::Claude => claude::entry(v).map(|e| e.2),
        Harness::Codex => codex::entry(v, 0).map(|e| e.2),
        Harness::Agy => agy::kind(v, v["step_index"].as_u64().unwrap_or(0)),
    }
}

/// When an entry was written: pi's and codex's `timestamp`, agy's
/// `created_at`.
fn when(v: &Value) -> Option<u64> {
    v["timestamp"].as_str().or(v["created_at"].as_str()).and_then(epoch_ms)
}

/// What a line of a session file says of a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Turn {
    /// What came in: the person's words, or another agent's, or a
    /// reminder; when (ms since the epoch), if the line says.
    In { text: String, at: Option<u64> },
    /// The turn is over; the agent's words in its last answer.
    Done(String),
    /// The model failed: why.
    Failed(String),
    /// Stopped before it was done.
    Stopped,
}

/// What `line` of `h`'s session file says of its turns, if anything:
/// read in the file's order, whatever branch it is on. A turn is over at
/// pi's answer with `stopReason` `stop` (`toolUse` is a step on the way;
/// `error` and `aborted` end it too), codex's not in its `commentary`
/// phase (`final_answer`) or its `turn_aborted` (stopped), agy's
/// `PLANNER_RESPONSE` done without tool calls (`CANCELED`: stopped) or its
/// `ERROR_MESSAGE`, as seen in their files (pi 1.7.0, codex-cli 0.172.0,
/// agy 1.5.22; agy writes nothing for a turn whose request failed).
/// codex's `task_complete` with an `error` fails it (codex-cli 0.177.3: no
/// credits left), and its `error` event (not seen in a file).
pub fn turn(h: Harness, line: &str) -> Option<Turn> {
    let v = serde_json::from_str::<Value>(line).ok()?;
    match kind(h, &v)? {
        Kind::You { text, .. } => Some(Turn::In { text, at: when(&v) }),
        Kind::Answer { end: End::Going, .. } => None,
        Kind::Answer { end: End::Failed(why), .. } => Some(Turn::Failed(why)),
        Kind::Answer { end: End::Stopped, .. } => Some(Turn::Stopped),
        Kind::Answer { parts, end: End::Done } => {
            let words: Vec<&str> = parts.iter().filter_map(|p| match p {
                Part::Words(w) => Some(w.as_str()),
                Part::Thought(_) | Part::Call(_) => None,
            }).collect();
            Some(Turn::Done(words.join("\n")))
        }
        _ => None,
    }
}

/// A Pi entry: its id, the one before it, what it is.
fn pi(v: &Value) -> Option<(String, Option<String>, Kind)> {
    let id = v["id"].as_str()?;
    Some((id.to_owned(), v["parentId"].as_str().map(str::to_owned), pi_kind(v)))
}

/// What a Pi entry is.
fn pi_kind(v: &Value) -> Kind {
    match v["type"].as_str() {
        Some("message") => message(&v["message"]),
        Some("compaction") => Kind::Compacted,
        Some("session_info") => v["name"].as_str().map_or(Kind::Other, |n| Kind::Change(Change::Name(n.to_owned()))),
        // The model without its provider's path.
        Some("model_change") => v["modelId"].as_str().map_or(Kind::Other, |m| Kind::Change(Change::Model(m.rsplit('/').next().unwrap_or(m).to_owned()))),
        Some("thinking_level_change") => v["thinkingLevel"].as_str().map_or(Kind::Other, |l| Kind::Change(Change::Thinking(l.to_owned()))),
        _ => Kind::Other,
    }
}

impl Transcript {
    /// What the context holds now, on the branch the last entry is on:
    /// the last answer's tokens (none past a compaction) and the last
    /// model named. None: nothing read says.
    pub fn context(&self) -> Option<Context> {
        let branch = self.branch();
        let mut on = branch.iter().rev().map(|(_, e)| e);
        let tokens = on.find_map(|e| if matches!(e.kind, Kind::Compacted) { Some(None) } else { e.tokens.map(Some) }).flatten();
        let model = branch.iter().rev().find_map(|(_, e)| e.model.clone());
        (tokens.is_some() || model.is_some()).then_some(Context { tokens, model })
    }

    /// The entries on the branch the last entry is on, oldest first
    /// (codex's and agy's: every one, in order).
    fn branch(&self) -> Vec<(String, &Entry)> {
        let mut branch = Vec::new();
        if matches!(self.harness, Harness::Codex | Harness::Agy) {
            branch = self.entries.iter().map(|(id, e)| (id.clone(), e)).collect();
            branch.sort_by_key(|(_, e)| e.n);
        } else {
            let mut at = self.last.as_ref().map(|(_, id)| id.clone());
            while let Some(id) = at {
                let Some(entry) = self.entries.get(&id) else { break };
                branch.push((id, entry));
                if branch.len() > self.entries.len() {
                    break;
                }
                at = entry.parent.clone();
            }
            branch.reverse();
        }
        branch
    }

    /// What is said now, oldest first: the branch the last entry is on
    /// (codex's and agy's: every one, in order).
    pub fn lines(&self) -> Vec<Line> {
        let mut branch = self.branch();
        // agy's failed tries, tried again and answered after: not failures.
        if self.harness == Harness::Agy {
            let answered = branch.iter().rposition(|(_, e)| matches!(&e.kind, Kind::Answer { parts, .. } if parts.iter().any(|p| !matches!(p, Part::Thought(_)))));
            let mut at = 0;
            branch.retain(|(_, e)| {
                at += 1;
                !(matches!(e.kind, Kind::Answer { end: End::Failed(_), .. }) && answered.is_some_and(|a| at - 1 < a))
            });
        }
        let results: HashMap<&str, &Back> = branch
            .iter()
            .filter_map(|(_, e)| match &e.kind {
                Kind::Results(all) => Some(all.iter().map(|b| (b.call.as_str(), b))),
                _ => None,
            })
            .flatten()
            .collect();
        let mut out: Vec<Line> = Vec::new();
        // One run of tools between words, however many answers it spans.
        let tool = |out: &mut Vec<Line>, call: Call, at: u64| match out.last_mut() {
            // What is asked is a line of its own.
            Some(Line { said: Said::Tools(calls), .. }) if calls.iter().chain([&call]).all(|c| c.asks.is_empty()) => calls.push(call),
            _ => out.push(Line { id: call.id.clone(), said: Said::Tools(vec![call]), at }),
        };
        for (id, entry) in branch {
            let at = entry.at;
            match &entry.kind {
                Kind::You { text, images } => {
                    let said = match told(text) {
                        Some((from, text)) => Said::Told { from, text },
                        None => Said::You { text: text.clone(), images: *images },
                    };
                    out.push(Line { id, said, at });
                }
                Kind::Answer { parts, end } => {
                    // Numbered without what was thought: a row's id is where
                    // it was left.
                    let (mut i, mut thoughts) = (0, 0);
                    for part in parts {
                        match part {
                            Part::Thought(words) => {
                                let first = words.lines().map(|l| l.trim().trim_matches('*')).find(|l| !l.is_empty()).unwrap_or_default();
                                let call = Call { id: format!("{id}:t{thoughts}"), name: THINKING.into(), said: cut(first, 80), input: cut(words, INPUT), result: Some(String::new()), ..Call::default() };
                                thoughts += 1;
                                tool(&mut out, call, at);
                                continue;
                            }
                            Part::Words(words) => out.push(Line { id: format!("{id}:{i}"), said: Said::Reply(words.clone()), at }),
                            Part::Call(call) => {
                                let result = results.get(call.id.as_str());
                                let answers = result.filter(|r| !r.error).map(|r| answers(&call.asks, &r.text)).unwrap_or_default();
                                let pictures = result.map(|r| r.pictures.clone()).unwrap_or_default();
                                tool(&mut out, Call { result: result.map(|r| r.text.clone()), error: result.is_some_and(|r| r.error), pictures, answers, ..call.clone() }, at);
                            }
                        }
                        i += 1;
                    }
                    match end {
                        End::Failed(why) => out.push(Line { id: format!("{id}:failed"), said: Said::Failed(why.clone()), at }),
                        End::Stopped => out.push(Line { id: format!("{id}:stopped"), said: Said::Stopped, at }),
                        End::Going | End::Done => {}
                    }
                }
                Kind::Shell { command, output, failed } => {
                    let call = Call { id: id.clone(), name: "!".into(), said: cut(command.lines().next().unwrap_or_default(), 160), input: command.clone(), result: Some(output.clone()), error: *failed, ..Call::default() };
                    tool(&mut out, call, at);
                }
                Kind::Compacted => out.push(Line { id, said: Said::Compacted, at }),
                // Once something was said: before, it is how it began.
                Kind::Change(change) if out.iter().any(|l| matches!(l.said, Said::You { .. } | Said::Told { .. })) => out.push(Line { id, said: Said::Changed(change.clone()), at }),
                Kind::Change(_) | Kind::Results(_) | Kind::Other => {}
            }
        }
        out
    }
}

fn message(m: &Value) -> Kind {
    let parts = || m["content"].as_array().map(Vec::as_slice).unwrap_or_default();
    match m["role"].as_str() {
        Some("user") => {
            let text = match &m["content"] {
                Value::String(s) => s.clone(),
                _ => parts().iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
            };
            Kind::You { text: text.trim().to_owned(), images: parts().iter().filter(|p| p["type"] == "image").count() }
        }
        Some("assistant") => {
            let parts = parts()
                .iter()
                .filter_map(|p| match p["type"].as_str() {
                    Some("thinking") => thought(&p["thinking"]),
                    Some("text") => p["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(|t| Part::Words(t.to_owned())),
                    Some("toolCall") => Some(Part::Call(call(p["id"].as_str().unwrap_or_default(), p["name"].as_str().unwrap_or_default(), &p["arguments"]))),
                    _ => None,
                })
                .collect();
            // `toolUse` is a step on the way.
            let end = match m["stopReason"].as_str() {
                Some("toolUse") => End::Going,
                Some("error") => End::Failed(m["errorMessage"].as_str().unwrap_or_default().to_owned()),
                Some("aborted") => End::Stopped,
                _ => End::Done,
            };
            Kind::Answer { parts, end }
        }
        Some("toolResult") => {
            let text = parts().iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n");
            let pictures = parts().iter().filter(|p| p["type"] == "image").filter_map(|p| data_uri(&p["mimeType"], &p["data"])).collect();
            Kind::Results(vec![Back { call: m["toolCallId"].as_str().unwrap_or_default().to_owned(), text: cut(&text, RESULT), pictures, error: m["isError"] == true }])
        }
        Some("bashExecution") => Kind::Shell {
            command: m["command"].as_str().unwrap_or_default().to_owned(),
            output: cut(m["output"].as_str().unwrap_or_default(), RESULT),
            failed: m["exitCode"].as_i64().is_some_and(|c| c != 0),
        },
        _ => Kind::Other,
    }
}

/// Words hc brought, as `<hc from="…">words</hc>`: who from (None: hc
/// itself), and the words.
fn told(text: &str) -> Option<(Option<String>, String)> {
    let rest = text.trim().strip_prefix("<hc")?;
    let (attrs, body) = rest.split_once('>')?;
    if !(attrs.is_empty() || attrs.starts_with(' ')) {
        return None;
    }
    let body = body.strip_suffix("</hc>")?;
    let from = attrs.split_once("from=\"").and_then(|(_, a)| a.split_once('"')).map(|(f, _)| f.trim().to_owned()).filter(|f| !f.is_empty());
    Some((from, body.trim().to_owned()))
}

/// What is between `open` and `close` in `text`, trimmed.
fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let (_, rest) = text.split_once(open)?;
    Some(rest.split_once(close)?.0.trim())
}

/// What a tool was given, in a line: the command, the file, the search.
fn given(name: &str, args: &Value) -> String {
    let first = |keys: &[&str]| keys.iter().find_map(|k| args[*k].as_str().or_else(|| args[*k][0].as_str()));
    let said = match name {
        "bash" => first(&["command"]),
        "read" | "write" | "edit" | "multiedit" => first(&["path", "file_path"]),
        _ => first(&["description", "command", "path", "pattern", "query", "queries", "url", "urls", "prompt"]),
    };
    let said = said.or_else(|| args.as_object()?.values().find_map(Value::as_str)).unwrap_or_default();
    cut(said.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim(), 160)
}

/// What a tool was given, whole: the command, the file and what was
/// written to it, an edit as a diff's lines (`- ` out, `+ ` in, `  ` as
/// they were); else its arguments as they were.
fn input(name: &str, args: &Value) -> (String, bool) {
    let s = |k: &str| args[k].as_str().unwrap_or_default();
    // Pi's `path`, Claude Code's `file_path`.
    let path = || if s("path").is_empty() { s("file_path") } else { s("path") };
    let (text, diff) = match name {
        "bash" => (s("command").to_owned(), false),
        "read" => (path().to_owned(), false),
        "write" => (format!("{}\n\n{}", path(), s("content")), false),
        "edit" | "multiedit" => {
            let edits = args["edits"].as_array().cloned().unwrap_or_else(|| vec![args.clone()]);
            let mut out = path().to_owned();
            for e in edits {
                out.push('\n');
                // Pi's `oldText`, Claude Code's `old_string`.
                let text = |key: &str, other: &str| e[key].as_str().or_else(|| e[other].as_str()).unwrap_or_default().to_owned();
                for line in edits::between(&text("oldText", "old_string"), &text("newText", "new_string")) {
                    out.push('\n');
                    out.push_str(&line);
                }
            }
            (out, true)
        }
        _ => (serde_json::to_string_pretty(args).unwrap_or_default(), false),
    };
    (text, diff)
}

/// An entry's time (`2026-11-05T17:59:34.063Z`), in ms since the epoch.
pub fn epoch_ms(iso: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| iso.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, min, s) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Its fraction of a second, in ms: `.5` is 500.
    let fraction: String = iso.get(19..).and_then(|f| f.strip_prefix('.')).unwrap_or_default().chars().take_while(char::is_ascii_digit).take(3).collect();
    // A point with no digits after: not a time.
    if fraction.is_empty() && iso.get(19..20) == Some(".") {
        return None;
    }
    let ms = format!("{fraction:0<3}").parse::<i64>().unwrap_or(0);
    // Days since 1970-01-01 of a civil date (Howard Hinnant's).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(((days * 24 + h) * 60 + min) * 60 * 1000 + s * 1000 + ms).ok()
}

fn cut(text: &str, at: usize) -> String {
    match text.char_indices().nth(at) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// A tool's name as the conversation shows it: Claude Code's `Bash`,
/// `Edit` as Pi's `bash`, `edit` (others as they are).
fn tool_name(name: &str) -> String {
    match name {
        "Bash" | "Read" | "Write" | "Edit" | "MultiEdit" => name.to_ascii_lowercase(),
        _ => name.to_owned(),
    }
}

/// A call to a tool as the conversation keeps it.
fn call(id: &str, name: &str, args: &Value) -> Call {
    let name = tool_name(name);
    let (input, diff) = input(&name, args);
    let asks = asks(&name, args);
    let said = asks.first().map_or_else(|| given(&name, args), |q| cut(&q.question, 160));
    Call { id: id.to_owned(), said, asks, edits: edits::edits(&name, &input), name, input: cut(&input, INPUT), diff, ..Call::default() }
}

/// Claude Code's session file: an entry a line, chained by `uuid` and
/// `parentUuid`; each block of an answer (words, a tool call) its own
/// entry. Lines that aren't the conversation (its requests to the API,
/// settings, snapshots) have no `uuid` and are passed over, as are a
/// subagent's (`isSidechain`) and what it adds itself (`isMeta`, the
/// summary a compaction starts from).
pub mod claude {
    use super::*;

    /// What it wraps around a command typed, its output and its notes:
    /// not the person's words.
    const WRAPPED: [&str; 6] = ["<local-command-caveat>", "<local-command-stdout>", "<local-command-stderr>", "<system-reminder>", "<task-notification>", "<command-message>"];

    pub(super) fn entry(v: &Value) -> Option<(String, Option<String>, Kind)> {
        let id = v["uuid"].as_str()?.to_owned();
        if v["isSidechain"] == true {
            return None;
        }
        let parent = v["parentUuid"].as_str().map(str::to_owned);
        let kind = match v["type"].as_str()? {
            // A compaction: the chain starts again, its place before kept.
            "system" if v["subtype"] == "compact_boundary" => return Some((id, v["logicalParentUuid"].as_str().or(parent.as_deref()).map(str::to_owned), Kind::Compacted)),
            "user" if v["isMeta"] == true || v["isCompactSummary"] == true => Kind::Other,
            "user" => user(&v["message"]["content"]),
            "assistant" => answer(v),
            _ => Kind::Other,
        };
        Some((id, parent, kind))
    }

    fn user(content: &Value) -> Kind {
        let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
        let results: Vec<Back> = parts
            .iter()
            .filter(|p| p["type"] == "tool_result")
            .map(|p| {
                let text = match &p["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(a) => a.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
                    _ => String::new(),
                };
                let pictures = p["content"].as_array().into_iter().flatten().filter(|x| x["type"] == "image").filter_map(|x| data_uri(&x["source"]["media_type"], &x["source"]["data"])).collect();
                Back { call: p["tool_use_id"].as_str().unwrap_or_default().to_owned(), text: cut(&text, RESULT), pictures, error: p["is_error"] == true }
            })
            .collect();
        if !results.is_empty() {
            return Kind::Results(results);
        }
        let text = match content {
            Value::String(s) => s.clone(),
            _ => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        };
        let text = text.trim();
        if text.starts_with("[Request interrupted by user") {
            return Kind::Answer { parts: Vec::new(), end: End::Stopped };
        }
        if WRAPPED.iter().any(|w| text.starts_with(w)) {
            return Kind::Other;
        }
        // A command typed (`/compact`): as it was typed.
        if let Some(name) = between(text, "<command-name>", "</command-name>") {
            let args = between(text, "<command-args>", "</command-args>").unwrap_or_default();
            let typed = if args.is_empty() { name.to_owned() } else { format!("{name} {args}") };
            return Kind::You { text: typed, images: 0 };
        }
        Kind::You { text: text.to_owned(), images: parts.iter().filter(|p| p["type"] == "image").count() }
    }

    fn answer(v: &Value) -> Kind {
        let m = &v["message"];
        let parts = m["content"].as_array().map(Vec::as_slice).unwrap_or_default();
        let words = || parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n");
        // An error said as an answer (the API refused, the limit hit).
        if v["isApiErrorMessage"] == true {
            return Kind::Answer { parts: Vec::new(), end: End::Failed(words()) };
        }
        let parts = parts
            .iter()
            .filter_map(|p| match p["type"].as_str() {
                Some("thinking") => thought(&p["thinking"]),
                Some("text") => p["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(|t| Part::Words(t.to_owned())),
                Some("tool_use") => Some(Part::Call(call(p["id"].as_str().unwrap_or_default(), p["name"].as_str().unwrap_or_default(), &p["input"]))),
                _ => None,
            })
            .collect();
        Kind::Answer { parts, end: End::Going }
    }

}

/// codex's session file (`rollout-…jsonl`): a record a line, in order;
/// what the model saw and said are `response_item`s (messages, tool
/// calls and what they gave back), the rest (settings, token counts,
/// events) is passed over but a turn stopped or failed. What codex adds
/// to the person's turn (its environment, AGENTS.md) and the
/// developer's messages aren't the person's words.
pub mod codex {
    use super::*;

    /// How what codex adds to a turn begins.
    const ADDED: [&str; 6] = ["<environment_context>", "<user_instructions>", "<permissions", "# AGENTS.md", "<INSTRUCTIONS>", "<user_shell_command>"];

    pub(super) fn entry(v: &Value, n: usize) -> Option<(String, Option<String>, Kind)> {
        let p = &v["payload"];
        let kind = match (v["type"].as_str()?, p["type"].as_str()) {
            ("compacted", _) => Kind::Compacted,
            // What the context holds, and the model: nothing said.
            ("event_msg", Some("token_count")) | ("turn_context", _) => Kind::Other,
            ("event_msg", Some("turn_aborted")) => Kind::Answer { parts: Vec::new(), end: End::Stopped },
            ("event_msg", Some("error")) => Kind::Answer { parts: Vec::new(), end: End::Failed(p["message"].as_str().unwrap_or_default().to_owned()) },
            ("event_msg", Some("task_complete")) => Kind::Answer { parts: Vec::new(), end: End::Failed(p["error"]["message"].as_str()?.to_owned()) },
            ("response_item", Some("message")) => message(p),
            ("response_item", Some("reasoning")) => {
                let words = p["summary"].as_array().into_iter().flatten().filter_map(|s| s["text"].as_str()).collect::<Vec<_>>().join("\n\n");
                Kind::Answer { parts: vec![thought(&Value::String(words))?], end: End::Going }
            }
            ("response_item", Some("function_call")) => {
                let args = p["arguments"].as_str().and_then(|a| serde_json::from_str::<Value>(a).ok()).unwrap_or(Value::Null);
                let args = shell_args(&args);
                Kind::Answer { parts: vec![Part::Call(call(p["call_id"].as_str().unwrap_or_default(), &shell_name(p["name"].as_str().unwrap_or_default()), &args))], end: End::Going }
            }
            ("response_item", Some("custom_tool_call")) => custom(p),
            ("response_item", Some("local_shell_call")) => {
                let args = shell_args(&p["action"]);
                Kind::Answer { parts: vec![Part::Call(call(p["call_id"].as_str().unwrap_or_default(), "bash", &args))], end: End::Going }
            }
            ("response_item", Some("function_call_output" | "custom_tool_call_output")) => {
                let (text, error) = output(&p["output"]);
                let pictures = p["output"].as_array().into_iter().flatten().filter_map(|x| x["image_url"].as_str()).filter(|u| u.starts_with("data:")).map(str::to_owned).collect();
                Kind::Results(vec![Back { call: p["call_id"].as_str().unwrap_or_default().to_owned(), text: cut(&text, RESULT), pictures, error }])
            }
            _ => return None,
        };
        Some((format!("c{n}"), None, kind))
    }

    fn message(p: &Value) -> Kind {
        let parts = p["content"].as_array().map(Vec::as_slice).unwrap_or_default();
        let text = parts.iter().filter_map(|c| c["text"].as_str()).collect::<Vec<_>>().join("\n");
        let text = text.trim();
        match p["role"].as_str() {
            Some("user") if ADDED.iter().any(|a| text.starts_with(a)) => Kind::Other,
            Some("user") => Kind::You { text: text.to_owned(), images: parts.iter().filter(|c| c["type"] == "input_image").count() },
            // Its `commentary` is on the way, its `final_answer` the end.
            Some("assistant") => {
                let words = Some(text).filter(|t| !t.is_empty()).map(|t| Part::Words(t.to_owned()));
                Kind::Answer { parts: words.into_iter().collect(), end: if p["phase"] == "commentary" { End::Going } else { End::Done } }
            }
            _ => Kind::Other,
        }
    }

    /// A shell tool's name as Pi's (`shell`, `exec_command` are `bash`).
    fn shell_name(name: &str) -> String {
        match name {
            "shell" | "exec_command" | "container.exec" => "bash".to_owned(),
            other => other.to_owned(),
        }
    }

    /// A shell call's arguments with the command as a line: codex gives
    /// it as words (`["bash", "-lc", "ls"]`) or a string (`cmd`).
    fn shell_args(args: &Value) -> Value {
        let words = args["command"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>());
        let line = match words.as_deref() {
            Some([sh, "-lc" | "-c", line]) if sh.ends_with("sh") => Some((*line).to_owned()),
            Some(words) => Some(words.join(" ")),
            None => args["cmd"].as_str().map(str::to_owned),
        };
        match line {
            Some(line) => json!({ "command": line }),
            None => args.clone(),
        }
    }

    /// A custom tool's call: `exec` runs a script that calls its tools
    /// (`tools.exec_command({cmd:"ls"})`: what it does is what shows);
    /// `apply_patch`, by itself or in such a script, a patch.
    fn custom(p: &Value) -> Kind {
        let id = p["call_id"].as_str().unwrap_or_default();
        let input = p["input"].as_str().unwrap_or_default();
        let c = match p["name"].as_str().unwrap_or_default() {
            "exec" if patch_in(input).is_some() => patched(id, &patch_in(input).unwrap_or_default()),
            "exec" => script(id, input),
            "apply_patch" => patched(id, input),
            other => call(id, other, &json!({ "input": input })),
        };
        Kind::Answer { parts: vec![Part::Call(c)], end: End::Going }
    }

    fn patched(id: &str, patch: &str) -> Call {
        let edits = edits::edits("patch", patch);
        let said = edits.first().map(|e| cut(&e.path, 160)).unwrap_or_default();
        Call { id: id.to_owned(), name: "patch".into(), said, input: cut(patch, INPUT), edits, ..Call::default() }
    }

    /// The patch a script applies, written in it as a string
    /// (`tools.apply_patch("*** Begin Patch\n…")`, or between backticks).
    fn patch_in(script: &str) -> Option<String> {
        const BEGINS: &str = "*** Begin Patch";
        let at = script.find("apply_patch").and_then(|_| script.find(BEGINS))?;
        match script[..at].chars().next_back()? {
            '"' => serde_json::Deserializer::from_str(&script[at - 1..]).into_iter::<String>().next()?.ok(),
            '`' => script[at..].split_once('`').map(|(patch, _)| patch.to_owned()),
            _ => None,
        }
    }

    /// What a script does: the commands it runs, else the tool it calls
    /// and what that was given first; else only that it is one. Its own
    /// code says nothing to whoever reads the conversation.
    fn script(id: &str, script: &str) -> Call {
        let commands = commands_in(script);
        if !commands.is_empty() {
            return call(id, "bash", &json!({ "command": commands.join("\n") }));
        }
        let (name, said) = match script.split_once("tools.") {
            Some((_, rest)) => {
                let (name, given) = rest.split_at(rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len()));
                let name = match name {
                    "web__run" => "web_search",
                    name => name.rsplit("__").next().unwrap_or(name),
                };
                (name, literals(given).next().map(|(_, l)| l).unwrap_or_default())
            }
            None => ("exec", String::new()),
        };
        Call { id: id.to_owned(), name: name.to_owned(), said: cut(said.lines().next().unwrap_or_default(), 160), input: cut(script, INPUT), ..Call::default() }
    }

    /// The commands a script runs: given as `cmd`, or to a helper it kept
    /// (`eval(load("u"))("ls")`), maybe after something else it kept
    /// (`load("env")+"ls"`).
    fn commands_in(script: &str) -> Vec<String> {
        let runs = |before: &str| {
            let mut before = before.trim_end();
            while let Some((rest, kept)) = before.strip_suffix('+').and_then(|b| b.trim_end().rsplit_once("load(")) {
                if !kept.ends_with(')') || kept.len() > 42 {
                    break;
                }
                before = rest.trim_end();
            }
            let helper = || {
                let kept = before.strip_suffix('(')?.trim_end().strip_suffix("))")?.rsplit_once("eval(load(")?.1;
                Some(!kept.contains(['(', ')', ';']))
            };
            before.strip_suffix(':').is_some_and(|b| b.ends_with("cmd") || b.ends_with("'cmd'")) || helper().unwrap_or(false)
        };
        literals(script).filter(|(before, _)| runs(before)).map(|(_, l)| l).filter(|l| !l.trim().is_empty()).collect()
    }

    /// The strings written in a script, each with the script before it (the
    /// short ones in it kept, as `'…'`).
    fn literals(script: &str) -> impl Iterator<Item = (String, String)> + '_ {
        let (mut chars, mut before) = (script.chars(), String::new());
        std::iter::from_fn(move || {
            let quote = loop {
                match chars.next()? {
                    q @ ('"' | '\'' | '`') => break q,
                    c => before.push(c),
                }
            };
            let mut text = String::new();
            loop {
                match chars.next()? {
                    c if c == quote => break,
                    '\\' => match chars.next()? {
                        'n' => text.push('\n'),
                        't' => text.push('\t'),
                        'r' | '\n' => {}
                        'u' | 'x' if chars.as_str().starts_with('{') => text.push('\u{fffd}'),
                        c @ ('u' | 'x') => {
                            let hex: String = chars.by_ref().take(if c == 'u' { 4 } else { 2 }).collect();
                            text.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'));
                        }
                        c => text.push(c),
                    },
                    c => text.push(c),
                }
            }
            let so_far = before.clone();
            before.push_str(&format!("'{}'", if text.len() <= 40 { text.replace(['(', ')', '\''], "") } else { String::new() }));
            Some((so_far, text))
        })
    }

    /// What a tool gave back, and whether it failed: the texts given;
    /// a command's (a JSON object with its `output` and `exit_code`, or
    /// `metadata.exit_code`) as its output.
    fn output(o: &Value) -> (String, bool) {
        let texts: Vec<&str> = match o {
            Value::String(s) => vec![s.as_str()],
            Value::Array(a) => a.iter().filter_map(|x| x["text"].as_str()).collect(),
            _ => Vec::new(),
        };
        for t in texts.iter().rev() {
            if let Ok(r) = serde_json::from_str::<Value>(t.trim())
                && let Some(out) = r["output"].as_str()
            {
                let code = r["exit_code"].as_i64().or_else(|| r["metadata"]["exit_code"].as_i64());
                return (out.to_owned(), code.is_some_and(|c| c != 0));
            }
        }
        (texts.join("\n").trim().to_owned(), false)
    }
}

/// agy's session file (`transcript_full.jsonl`): a step a line, numbered
/// (`step_index`), each written once it is whole. A reply's tool calls
/// have no ids: what call `k` of the reply at step `p` gave back is the
/// step right after it, `p + 1 + k` (as agy writes them). The person's
/// words are its `<USER_REQUEST>`; agy's own messages to the model aren't
/// shown.
pub mod agy {
    use super::*;

    pub(super) fn entry(v: &Value) -> Option<(String, Option<String>, Kind)> {
        let step = v["step_index"].as_u64()?;
        Some((format!("a{step}"), None, kind(v, step)?))
    }

    /// What step `step` is.
    pub(super) fn kind(v: &Value, step: u64) -> Option<Kind> {
        let text = || v["content"].as_str().unwrap_or_default();
        let kind = match v["type"].as_str()? {
            "USER_INPUT" => {
                let said = text();
                Kind::You { text: between(said, "<USER_REQUEST>", "</USER_REQUEST>").unwrap_or(said.trim()).to_owned(), images: 0 }
            }
            "PLANNER_RESPONSE" => {
                let words = Some(text().trim()).filter(|w| !w.is_empty()).map(|w| Part::Words(w.to_owned()));
                let calls = v["tool_calls"].as_array().into_iter().flatten().enumerate().map(|(k, c)| {
                    let (name, args) = tool(c["name"].as_str().unwrap_or_default(), &c["args"]);
                    Part::Call(call(&format!("a{}", step + 1 + k as u64), name, &args))
                });
                let calls: Vec<Part> = calls.collect();
                // Done without tool calls: its answer.
                let end = match v["status"].as_str() {
                    Some("CANCELED") => End::Stopped,
                    Some("DONE") if calls.is_empty() => End::Done,
                    _ => End::Going,
                };
                Kind::Answer { parts: thought(&v["thinking"]).into_iter().chain(words).chain(calls).collect(), end }
            }
            "GENERIC" => {
                let (output, code) = result(text());
                let error = v["error"].as_str().filter(|e| !e.is_empty());
                let output = if output.is_empty() { error.unwrap_or_default().to_owned() } else { output };
                Kind::Results(vec![Back { call: format!("a{step}"), text: cut(&output, RESULT), pictures: Vec::new(), error: v["status"] == "ERROR" || code.is_some_and(|c| c != 0) }])
            }
            "ERROR_MESSAGE" => Kind::Answer { parts: Vec::new(), end: End::Failed(v["error"].as_str().or(v["content"].as_str()).unwrap_or_default().to_owned()) },
            "CHECKPOINT" => Kind::Compacted,
            _ => return None,
        };
        Some(kind)
    }

    /// A tool as Pi's, with Pi's arguments: `run_command` is `bash`, the
    /// files' `read`, `write` and `edit` (one edit, or `Edits`); others as
    /// they are.
    fn tool<'a>(name: &'a str, args: &Value) -> (&'a str, Value) {
        let s = |k: &str| args[k].clone();
        let edit = |e: &Value| json!({ "oldText": e["Target"], "newText": e["Replacement"] });
        match name {
            "run_command" => ("bash", json!({ "command": s("CommandLine") })),
            "read_file" => ("read", json!({ "path": s("Path") })),
            "write_file" => ("write", json!({ "path": s("Path"), "content": s("Content") })),
            "edit_file" => {
                let edits: Vec<Value> = args["Edits"].as_array().map_or_else(|| vec![edit(args)], |all| all.iter().map(edit).collect());
                ("edit", json!({ "path": s("Path"), "edits": edits }))
            }
            other => (other, args.clone()),
        }
    }

    /// What a tool gave back, without the times agy puts first
    /// (`Created At:`, `Completed At:`, `Duration:`), and a command's exit
    /// code.
    fn result(text: &str) -> (String, Option<i64>) {
        let body: Vec<&str> = text.lines().skip_while(|l| l.starts_with("Created At:") || l.starts_with("Completed At:") || l.starts_with("Duration: ") || l.trim().is_empty()).collect();
        let code = body.iter().find_map(|l| l.strip_prefix("Command exited with code ")?.trim_end_matches('.').parse().ok());
        (body.join("\n").trim_end().to_owned(), code)
    }
}

/// Lines a read gave: from `first` (from 1), and how many the file has.
#[derive(Clone, Debug, Default)]
pub struct Read {
    pub text: String,
    pub first: usize,
    pub lines: usize,
}

/// `$1` the harness, `$2` a session's id: its file's path, if written.
pub const FIND: &str = r#"case $1 in
pi) for f in "$HOME"/.pi/agent/sessions/*/*_"$2".jsonl; do [ -f "$f" ] && { printf %s "$f"; exit 0; }; done;;
claude) for f in "$HOME"/.claude/projects/*/"$2".jsonl; do [ -f "$f" ] && { printf %s "$f"; exit 0; }; done;;
agy) f="$HOME/.gemini/antigravity-cli/brain/$2/.system_generated/logs/transcript_full.jsonl"; [ -f "$f" ] && printf %s "$f";;
esac
exit 0"#;

/// Pi's folder for the sessions started in `cwd`.
pub fn folder(cwd: &str) -> String {
    format!("--{}--", cwd.trim_start_matches(['/', '\\']).replace(['/', '\\', ':'], "-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of the file at `path` replaced.
    fn one(path: &str) -> edits::Edit {
        edits::Edit { path: path.into(), added: 1, removed: 1 }
    }

    fn thought(id: &str, words: &str) -> Call {
        Call { id: id.into(), name: THINKING.into(), said: words.into(), input: words.into(), result: Some(String::new()), ..Call::default() }
    }

    fn read(lines: &[Value], first: usize) -> Read {
        Read { text: lines.iter().map(|l| format!("{l}\n")).collect(), first, lines: first + lines.len() - 1 }
    }

    #[test]
    fn a_session_is_told_as_words_and_the_tools_between_them() {
        let lines = [
            json!({"type": "session", "id": "s"}),
            json!({"type": "message", "id": "1", "parentId": null, "message": {"role": "user", "content": [{"type": "text", "text": "check the disk"}, {"type": "image"}]}}),
            json!({"type": "message", "id": "2", "parentId": "1", "message": {"role": "assistant", "stopReason": "toolUse", "content": [
                {"type": "thinking", "thinking": "hm"}, {"type": "text", "text": "Looking."},
                {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "df -h\nexit"}}]}}),
            json!({"type": "message", "id": "3", "parentId": "2", "message": {"role": "toolResult", "toolCallId": "c1", "content": [{"type": "text", "text": "90% used"}, {"type": "image", "mimeType": "image/png", "data": "iVBO"}]}}),
            json!({"type": "custom", "id": "4", "parentId": "3"}),
            json!({"type": "message", "id": "5", "parentId": "4", "message": {"role": "assistant", "content": [
                {"type": "toolCall", "id": "c2", "name": "read", "arguments": {"path": "/etc/fstab"}}]}}),
            json!({"type": "message", "id": "6", "parentId": "5", "message": {"role": "toolResult", "toolCallId": "c2", "isError": true, "content": [{"type": "text", "text": "denied"}]}}),
            json!({"type": "message", "id": "7", "parentId": "6", "message": {"role": "assistant", "stopReason": "stop", "content": [{"type": "text", "text": "**90%** used."}]}}),
        ];
        let mut t = Transcript::default();
        t.take(&read(&lines, 1));
        assert_eq!(t.read, 8);
        assert!(!t.cut());
        let said: Vec<Said> = t.lines().into_iter().map(|l| l.said).collect();
        assert_eq!(said, vec![
            Said::You { text: "check the disk".into(), images: 1 },
            Said::Tools(vec![thought("2:t0", "hm")]),
            Said::Reply("Looking.".into()),
            Said::Tools(vec![
                Call { id: "c1".into(), name: "bash".into(), said: "df -h".into(), input: "df -h\nexit".into(), result: Some("90% used".into()), pictures: vec![String::new()], ..Call::default() },
                Call { id: "c2".into(), name: "read".into(), said: "/etc/fstab".into(), input: "/etc/fstab".into(), result: Some("denied".into()), error: true, ..Call::default() },
            ]),
            Said::Reply("**90%** used.".into()),
        ]);
        // Its words' ids don't count what was thought.
        assert!(t.lines().iter().any(|l| l.id == "2:0" && l.said == Said::Reply("Looking.".into())));
        // The pictures themselves, when wanted.
        let mut t = Transcript { pictures: true, ..Transcript::default() };
        t.take(&read(&lines, 1));
        assert!(t.lines().iter().any(|l| matches!(&l.said, Said::Tools(c) if c[0].pictures == ["data:image/png;base64,iVBO"])));
    }

    #[test]
    fn what_is_said_now_is_the_branch_the_last_entry_is_on_read_as_it_grows() {
        let mut t = Transcript::default();
        // Read from line 10: what came before isn't known.
        t.take(&read(&[
            json!({"type": "message", "id": "a", "parentId": "x", "message": {"role": "user", "content": "first"}}),
            json!({"type": "message", "id": "b", "parentId": "a", "message": {"role": "assistant", "stopReason": "error", "errorMessage": "502", "content": []}}),
        ], 10));
        assert!(t.cut());
        assert_eq!(t.read, 11);
        // Gone back to `a`'s parent: a new branch; then compacted, stopped.
        t.take(&read(&[
            json!({"type": "message", "id": "c", "parentId": "x", "message": {"role": "user", "content": "again"}}),
            json!({"type": "compaction", "id": "d", "parentId": "c", "summary": "…"}),
            json!({"type": "message", "id": "e", "parentId": "d", "message": {"role": "assistant", "stopReason": "aborted", "content": [{"type": "thinking"}]}}),
        ], 12));
        assert_eq!(t.read, 14);
        let said: Vec<Said> = t.lines().into_iter().map(|l| l.said).collect();
        assert_eq!(said, vec![Said::You { text: "again".into(), images: 0 }, Said::Compacted, Said::Stopped]);
        t.take(&read(&[json!({"type": "message", "id": "f", "parentId": "a", "message": {"role": "assistant", "stopReason": "error", "errorMessage": "502", "content": []}})], 15));
        let said: Vec<Said> = t.lines().into_iter().map(|l| l.said).collect();
        assert_eq!(said, vec![Said::You { text: "first".into(), images: 0 }, Said::Failed("502".into())]);
    }

    fn said(t: &Transcript) -> Vec<Said> {
        t.lines().into_iter().map(|l| l.said).collect()
    }

    /// Shaped as Claude Code 2.1 writes them (seen in real sessions; the
    /// words made up).
    #[test]
    fn a_claude_code_session_is_its_chain_without_its_requests_subagents_and_notes() {
        let base = |uuid: &str, parent: Option<&str>| json!({"uuid": uuid, "parentUuid": parent, "isSidechain": false, "timestamp": "2026-11-28T10:00:00.000Z", "sessionId": "s1", "cwd": "/work/nova"});
        let with = |mut v: Value, more: Value| {
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let lines = [
            json!({"type": "mode", "mode": "default", "sessionId": "s1"}),
            json!({"type": "api-request", "sessionId": "s1", "id": "r1", "params": {}}),
            with(base("1", None), json!({"type": "system", "subtype": "informational", "content": "hello"})),
            with(base("2", Some("1")), json!({"type": "user", "message": {"role": "user", "content": "check the disk"}})),
            with(base("3", Some("2")), json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": "<system-reminder>x</system-reminder>"}})),
            with(base("4", Some("3")), json!({"type": "assistant", "message": {"role": "assistant", "stop_reason": "tool_use", "content": [{"type": "thinking", "thinking": "hm"}]}})),
            with(base("5", Some("4")), json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": "Looking."}]}})),
            with(base("6", Some("5")), json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "tu1", "name": "Bash", "input": {"command": "df -h", "description": "Disk use"}}]}})),
            with(base("7", Some("6")), json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "tu2", "name": "Edit", "input": {"file_path": "/etc/x", "old_string": "a", "new_string": "b"}}]}})),
            // A subagent's, beside the chain.
            with(base("s1", Some("7")), json!({"type": "assistant", "isSidechain": true, "message": {"role": "assistant", "content": [{"type": "text", "text": "subagent"}]}})),
            with(base("8", Some("7")), json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "tu1", "content": "90% used", "is_error": false},
                {"type": "tool_result", "tool_use_id": "tu2", "content": [{"type": "text", "text": "denied"}], "is_error": true}]}})),
            with(base("9", Some("8")), json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": "[Request interrupted by user for tool use]"}]}})),
            with(base("10", Some("9")), json!({"type": "user", "message": {"role": "user", "content": "<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args>keep it short</command-args>"}})),
            with(base("11", Some("10")), json!({"type": "user", "message": {"role": "user", "content": "<local-command-stdout>done</local-command-stdout>"}})),
            // Compacted: the chain starts again, its place kept.
            with(base("12", None), json!({"type": "system", "subtype": "compact_boundary", "logicalParentUuid": "11", "content": "Conversation compacted"})),
            with(base("13", Some("12")), json!({"type": "user", "isCompactSummary": true, "message": {"role": "user", "content": "This session is being continued…"}})),
            with(base("14", Some("13")), json!({"type": "user", "message": {"role": "user", "content": "<hc from=\"t3 ops\">\nall green\n</hc>"}})),
            with(base("15", Some("14")), json!({"type": "assistant", "isApiErrorMessage": true, "message": {"role": "assistant", "content": [{"type": "text", "text": "API Error: 529"}]}})),
            json!({"type": "last-prompt", "lastPrompt": "x", "leafUuid": "15", "sessionId": "s1"}),
        ];
        let mut t = Transcript::new(Harness::Claude);
        t.take(&read(&lines, 1));
        assert_eq!(said(&t), vec![
            Said::You { text: "check the disk".into(), images: 0 },
            Said::Tools(vec![thought("4:t0", "hm")]),
            Said::Reply("Looking.".into()),
            Said::Tools(vec![
                Call { id: "tu1".into(), name: "bash".into(), said: "df -h".into(), input: "df -h".into(), result: Some("90% used".into()), ..Call::default() },
                Call { id: "tu2".into(), name: "edit".into(), said: "/etc/x".into(), input: "/etc/x\n\n- a\n+ b".into(), diff: true, result: Some("denied".into()), error: true, edits: vec![one("/etc/x")], ..Call::default() },
            ]),
            Said::Stopped,
            Said::You { text: "/compact keep it short".into(), images: 0 },
            Said::Compacted,
            Said::Told { from: Some("t3 ops".into()), text: "all green".into() },
            Said::Failed("API Error: 529".into()),
        ]);
    }

    /// Shaped as agy 1.5 writes them (seen in real sessions; the words
    /// made up): a step a line, a reply's calls answered by the steps
    /// right after it, a step written again replacing the first.
    #[test]
    fn an_agy_session_is_its_steps_in_order_calls_answered_by_the_next() {
        let step = |n: u64, kind: &str, more: Value| {
            let mut v = json!({"step_index": n, "source": "MODEL", "type": kind, "status": "DONE", "created_at": "2026-12-04T14:02:02Z"});
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let lines = [
            step(0, "USER_INPUT", json!({"content": "<USER_REQUEST>\ncheck the disk\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nlocal time\n</ADDITIONAL_METADATA>"})),
            step(1, "SYSTEM_MESSAGE", json!({"content": "<SYSTEM_MESSAGE>rules</SYSTEM_MESSAGE>"})),
            step(2, "PLANNER_RESPONSE", json!({"content": "Looking.", "thinking": "hm", "tool_calls": [
                {"name": "run_command", "args": {"CommandLine": "df -h", "toolSummary": "disk"}},
                {"name": "edit_file", "args": {"Path": "/tmp/example/notes.md", "Edits": [{"Target": "a", "Replacement": "b"}]}}]})),
            step(3, "GENERIC", json!({"content": "Created At: 2026-12-04T14:02:03Z\nCompleted At: 2026-12-04T14:02:04Z\nCommand exited with code 1.\n\nCommand output:\n90% used", "error": ""})),
            step(4, "GENERIC", json!({"content": "Created At: 2026-12-04T14:02:05Z\nMade 1 replacement", "error": ""})),
            step(5, "PLANNER_RESPONSE", json!({"content": "**90%** used.", "tool_calls": []})),
            step(6, "USER_INPUT", json!({"content": "<USER_REQUEST>\n<hc from=\"t3 ops\">all green</hc>\n</USER_REQUEST>"})),
            step(7, "PLANNER_RESPONSE", json!({"status": "CANCELED", "content": "", "tool_calls": []})),
            // Tried again and answered: not a failure; the last one is.
            step(8, "ERROR_MESSAGE", json!({"error": "API error (attempt 1)"})),
            step(9, "PLANNER_RESPONSE", json!({"content": "Done.", "tool_calls": []})),
            step(10, "CHECKPOINT", json!({"content": "# Resuming"})),
            step(11, "ERROR_MESSAGE", json!({"error": "API error (attempt 3)"})),
            // Only thought after it: nothing answered.
            step(12, "PLANNER_RESPONSE", json!({"content": "", "thinking": "again", "tool_calls": []})),
            // Written again after a resume: it replaces the first.
            step(5, "PLANNER_RESPONSE", json!({"content": "**91%** used.", "tool_calls": []})),
        ];
        let mut t = Transcript::new(Harness::Agy);
        t.take(&read(&lines, 1));
        assert_eq!(said(&t), vec![
            Said::You { text: "check the disk".into(), images: 0 },
            Said::Tools(vec![thought("a2:t0", "hm")]),
            Said::Reply("Looking.".into()),
            Said::Tools(vec![
                Call { id: "a3".into(), name: "bash".into(), said: "df -h".into(), input: "df -h".into(), result: Some("Command exited with code 1.\n\nCommand output:\n90% used".into()), error: true, ..Call::default() },
                Call { id: "a4".into(), name: "edit".into(), said: "/tmp/example/notes.md".into(), input: "/tmp/example/notes.md\n\n- a\n+ b".into(), diff: true, edits: vec![one("/tmp/example/notes.md")], result: Some("Made 1 replacement".into()), ..Call::default() },
            ]),
            Said::Reply("**91%** used.".into()),
            Said::Told { from: Some("t3 ops".into()), text: "all green".into() },
            Said::Stopped,
            Said::Reply("Done.".into()),
            Said::Compacted,
            Said::Failed("API error (attempt 3)".into()),
            Said::Tools(vec![thought("a12:t0", "again")]),
        ]);
        assert_eq!(t.lines()[0].at, epoch_ms("2026-12-04T14:02:02Z").unwrap());
        assert_eq!((Harness::of("antigravity"), Harness::of("agy")), (Some(Harness::Agy), Some(Harness::Agy)));
    }

    /// As Pi's question extension and agy write them (2026-12-22).
    #[test]
    fn what_a_tool_asks_is_told_and_what_it_was_answered() {
        let asked = |t: &Transcript| t.lines().into_iter().find_map(|l| if let Said::Tools(c) = l.said { Some((c[0].said.clone(), c[0].asks.clone())) } else { None }).unwrap();
        let fruit = |about: &str| Question { header: "Fruit".into(), question: "Which fruit?".into(), multi: false, options: ["Apple", "Banana"].map(|l| Choice { label: l.into(), about: about.into() }).into() };

        let mut pi = Transcript::new(Harness::Pi);
        let entry = |id: &str, parent: &str, message: Value| json!({"type": "message", "id": id, "parentId": parent, "timestamp": "2026-12-22T18:53:29.670Z", "message": message});
        let mut lines = vec![entry("e1", "", json!({"role": "user", "content": "ask me"})), entry("e2", "e1", json!({"role": "assistant", "stopReason": "toolUse", "content": [{"type": "toolCall", "id": "c1", "name": "ask_user_question", "arguments": {"questions": [
            {"question": "Which fruit?", "header": "Fruit", "multiSelect": false, "options": [{"label": "Apple", "description": "Good"}, {"label": "Banana", "description": "Good"}]}]}}]}))];
        pi.take(&read(&lines, 1));
        assert_eq!(asked(&pi), ("Which fruit?".into(), vec![fruit("Good")]));
        lines.push(entry("e3", "e2", json!({"role": "toolResult", "toolCallId": "c1", "content": [{"type": "text", "text": "Banana"}]})));
        let mut pi = Transcript::new(Harness::Pi);
        pi.take(&read(&lines, 1));
        assert_eq!(asked(&pi).1, vec![fruit("Good")]);

        // Its questions are JSON in a string, a line end in one as it is.
        let mut agy = Transcript::new(Harness::Agy);
        let step = json!({"step_index": 2, "source": "MODEL", "type": "PLANNER_RESPONSE", "status": "DONE", "created_at": "2026-12-22T18:53:26Z", "tool_calls": [{"name": "ask_question", "args": {"questions": "[{\"is_multi_select\":true,\"options\":[\"Apple\",\"Banana\"],\"question\":\"Which\nfruit?\"}]"}}]});
        agy.take(&read(&[step], 1));
        assert_eq!(asked(&agy).1, vec![Question { header: String::new(), multi: true, ..fruit("") }]);
    }

    /// As each of them writes it (2027-01-01); a quote in an answer is of it.
    #[test]
    fn what_was_answered_is_read_of_what_the_tool_gave_back() {
        let asks = ["Which fruit?", "Which extras?"].map(|q| Question { question: q.into(), ..Question::default() });
        let both = vec!["Banana".to_owned(), "Nuts, Cream, salt".to_owned()];
        for said in [
            r#"User has answered your questions: "Which fruit?"="Banana". "Which extras?"="Nuts, Cream, salt". You can now continue with the user's answers in mind."#,
            r#"The user answered: "Which fruit?"="Banana", "Which extras?"="Nuts, Cream, salt". Read the answers carefully."#,
            "A1: Banana\nA2: Nuts, Cream, salt",
        ] {
            assert_eq!(answers(&asks, said), both, "{said}");
        }
        assert_eq!(answers(&asks, r#"The user answered: "Which extras?"="the "best" one"."#), ["", "the \"best\" one"]);
        assert_eq!(answers(&asks, "User declined to answer questions"), Vec::<String>::new());
    }

    /// Shaped as codex 0.172 writes them (seen in real sessions; the
    /// words made up).
    #[test]
    fn a_codex_session_is_its_lines_in_order_without_what_codex_adds() {
        let item = |payload: Value| json!({"timestamp": "2026-11-28T10:00:00.000Z", "type": "response_item", "payload": payload});
        let text = |role: &str, kind: &str, words: &str| item(json!({"type": "message", "role": role, "content": [{"type": kind, "text": words}]}));
        let lines = [
            json!({"type": "session_meta", "payload": {"id": "c1", "cwd": "/work/nova"}}),
            text("developer", "input_text", "<permissions instructions>…"),
            text("user", "input_text", "# AGENTS.md instructions for /work/nova\n…"),
            text("user", "input_text", "<environment_context>\n  <cwd>/work/nova</cwd>\n</environment_context>"),
            json!({"type": "turn_context", "payload": {"cwd": "/work/nova"}}),
            json!({"type": "event_msg", "payload": {"type": "task_started"}}),
            item(json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "check the disk"}, {"type": "input_image", "image_url": "data:"}]})),
            item(json!({"type": "reasoning", "summary": [], "encrypted_content": "x"})),
            text("assistant", "output_text", "Looking."),
            item(json!({"type": "reasoning", "summary": [{"type": "summary_text", "text": "**Checking the disk**\n\nIt may be full."}], "encrypted_content": "x"})),
            item(json!({"type": "custom_tool_call", "call_id": "k1", "name": "exec", "input": "text(await tools.exec_command({cmd:\"df -h\",max_output_tokens:4000}));\n"})),
            item(json!({"type": "custom_tool_call_output", "call_id": "k1", "output": [
                {"type": "input_text", "text": "Script completed\nWall time 0.1 seconds\nOutput:\n"},
                {"type": "input_text", "text": "{\"chunk_id\":\"a1\",\"exit_code\":1,\"output\":\"90% used\"}"}]})),
            item(json!({"type": "function_call", "call_id": "k2", "name": "shell", "arguments": "{\"command\":[\"bash\",\"-lc\",\"ls /tmp/example\"]}"})),
            item(json!({"type": "function_call_output", "call_id": "k2", "output": "a\nb"})),
            item(json!({"type": "custom_tool_call", "call_id": "k3", "name": "apply_patch", "input": "*** Begin Patch\n*** Update File: notes.md\n@@\n-a\n+b\n*** End Patch"})),
            item(json!({"type": "custom_tool_call", "call_id": "k5", "name": "exec", "input": "text(await tools.apply_patch(\"*** Begin Patch\\n*** Update File: notes.md\\n@@\\n-a\\n+b\\n*** End Patch\"));"})),
            text("assistant", "output_text", "**90%** used."),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": {}}}),
            json!({"type": "event_msg", "payload": {"type": "task_complete", "last_agent_message": "x"}}),
            text("user", "input_text", "<hc from=\"t3 ops\">\nall green\n</hc>"),
            json!({"type": "event_msg", "payload": {"type": "turn_aborted", "reason": "interrupted"}}),
            json!({"type": "compacted", "payload": {"message": ""}}),
            json!({"type": "event_msg", "payload": {"type": "error", "message": "stream disconnected"}}),
            json!({"type": "event_msg", "payload": {"type": "task_complete", "last_agent_message": null, "error": {"message": "You\u{2019}ve hit your usage limit.", "codex_error_info": "usage_limit_exceeded"}}}),
        ];
        let mut t = Transcript::new(Harness::Codex);
        t.take(&read(&lines, 1));
        let patch = "*** Begin Patch\n*** Update File: notes.md\n@@\n-a\n+b\n*** End Patch";
        assert_eq!(said(&t), vec![
            Said::You { text: "check the disk".into(), images: 1 },
            Said::Reply("Looking.".into()),
            Said::Tools(vec![
                Call { said: "Checking the disk".into(), ..thought("c10:t0", "**Checking the disk**\n\nIt may be full.") },
                Call { id: "k1".into(), name: "bash".into(), said: "df -h".into(), input: "df -h".into(), result: Some("90% used".into()), error: true, ..Call::default() },
                Call { id: "k2".into(), name: "bash".into(), said: "ls /tmp/example".into(), input: "ls /tmp/example".into(), result: Some("a\nb".into()), ..Call::default() },
                Call { id: "k3".into(), name: "patch".into(), said: "notes.md".into(), input: patch.into(), edits: vec![one("notes.md")], ..Call::default() },
                Call { id: "k5".into(), name: "patch".into(), said: "notes.md".into(), input: patch.into(), edits: vec![one("notes.md")], ..Call::default() },
            ]),
            Said::Reply("**90%** used.".into()),
            Said::Told { from: Some("t3 ops".into()), text: "all green".into() },
            Said::Stopped,
            Said::Compacted,
            Said::Failed("stream disconnected".into()),
            Said::Failed("You\u{2019}ve hit your usage limit.".into()),
        ]);
    }

    /// What codex's scripts run is what shows, however it is written in
    /// them; no command in one, its tool; neither, nothing of its code.
    #[test]
    fn a_codex_script_is_the_commands_it_runs() {
        let of = |script: &str| {
            let line = json!({"type": "response_item", "payload": {"type": "custom_tool_call", "call_id": "k", "name": "exec", "input": script}});
            let mut t = Transcript::new(Harness::Codex);
            t.take(&read(&[line], 1));
            let Some(Said::Tools(calls)) = said(&t).pop() else { panic!("{script}") };
            (calls[0].name.clone(), calls[0].said.clone(), calls[0].input.clone())
        };
        let ran = |command: &str| ("bash".to_owned(), command.lines().next().unwrap().to_owned(), command.to_owned());
        assert_eq!(of(r#"text(await tools.exec_command({"cmd":"df -h"}))"#), ran("df -h"));
        assert_eq!(of("text((await tools.exec_command({cmd:`sed -n '1,9p' a.rs; echo \\`x\\``,max_output_tokens:9})).output)"), ran("sed -n '1,9p' a.rs; echo `x`"));
        // A helper it kept, and gives commands.
        assert_eq!(of(r#"store("u","async cmd=>text((await tools.exec_command({cmd})).output)");await eval(load("u"))("cat a.md\nls")"#), ran("cat a.md\nls"));
        assert_eq!(of("await eval(load('run'))(load('tmp')+`set -e; ls`)"), ran("set -e; ls"));
        // Several: all of them.
        assert_eq!(of("text(await tools.exec_command({cmd:'pwd'}));await eval(load(\"u\"))(`ls;`)"), ran("pwd\nls;"));
        let tool = |script: &str| { let (name, said, input) = of(script); assert_eq!(input, script); (name, said) };
        assert_eq!(tool("text((await tools.mcp__mem__memory_search({query:\"disk of gpu-box\",limit:2})).content)"), ("memory_search".into(), "disk of gpu-box".into()));
        assert_eq!(tool("text(await tools.web__run({search_query:[{q:'rust 2027'}]}))"), ("web_search".into(), "rust 2027".into()));
        assert_eq!(tool("text(await tools.write_stdin({session_id:3,chars:\"\"}))"), ("write_stdin".into(), String::new()));
        assert_eq!(tool("await eval(load(\"read\"))(59,154)"), ("exec".into(), String::new()));
        assert_eq!(tool("text('not closed"), ("exec".into(), String::new()));
    }

    /// Each harness's last answer says how many tokens its context holds
    /// and which model; past a compaction, none until the next answer; a
    /// pi gone back to an earlier message, its branch's.
    #[test]
    fn the_context_is_the_tokens_the_last_answer_says_and_the_model() {
        let ctx = |h: Harness, lines: &[Value]| {
            let mut t = Transcript::new(h);
            t.take(&read(lines, 1));
            t.context()
        };
        let c = |tokens: Option<u64>, model: &str| Some(Context { tokens, model: Some(model.to_owned()) });
        // pi: its answer's usage, the model without its provider's path.
        let you = |id: &str, parent: Option<&str>| json!({"type": "message", "id": id, "parentId": parent, "message": {"role": "user", "content": [{"type": "text", "text": "hi"}]}});
        let pi = |id: &str, parent: &str, total: u64| json!({"type": "message", "id": id, "parentId": parent, "message": {"role": "assistant", "model": "auto/model-x", "stopReason": "stop",
            "usage": {"input": 2, "output": 8, "cacheRead": 90, "cacheWrite": 0, "totalTokens": total}, "content": [{"type": "text", "text": "ok"}]}});
        assert_eq!(ctx(Harness::Pi, &[you("1", None)]), None);
        let lines = [you("1", None), pi("2", "1", 100), you("3", Some("2")), pi("4", "3", 2500)];
        assert_eq!(ctx(Harness::Pi, &lines), c(Some(2500), "model-x"));
        // Gone back to the first answer (`/tree`): its count.
        let mut back = lines.to_vec();
        back.push(you("5", Some("2")));
        assert_eq!(ctx(Harness::Pi, &back), c(Some(100), "model-x"));
        back.push(json!({"type": "compaction", "id": "6", "parentId": "5"}));
        assert_eq!(ctx(Harness::Pi, &back), c(None, "model-x"));
        back.push(json!({"type": "model_change", "id": "7", "parentId": "6", "modelId": "other/model-y"}));
        assert_eq!(ctx(Harness::Pi, &back), c(None, "model-y"));

        // codex: the last request's total, the model in its turn's context.
        let count = |total: u64| json!({"type": "event_msg", "payload": {"type": "token_count", "info": {
            "total_token_usage": {"total_tokens": 900_000}, "last_token_usage": {"input_tokens": 118_362, "cached_input_tokens": 114_939, "output_tokens": total - 118_362, "total_tokens": total}, "model_context_window": 258_400}}});
        let codex = [
            json!({"type": "turn_context", "payload": {"cwd": "/work/nova", "model": "model-z"}}),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": null}}),
            count(120_000),
            json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "done"}]}}),
            count(131_419),
        ];
        assert_eq!(ctx(Harness::Codex, &codex), c(Some(131_419), "model-z"));
        let mut compacted = codex.to_vec();
        compacted.push(json!({"type": "compacted", "payload": {"message": ""}}));
        assert_eq!(ctx(Harness::Codex, &compacted), c(None, "model-z"));

        // agy: what came in uncached, read from the cache, and what went out.
        let agy = [json!({"step_index": 3, "type": "PLANNER_RESPONSE", "status": "DONE", "content": "ok", "model": "model-g", "input_tokens": 2218, "cache_read_tokens": 397_050, "output_tokens": 2513})];
        assert_eq!(ctx(Harness::Agy, &agy), c(Some(401_781), "model-g"));

        // Claude Code: the four; its own notes (no tokens) change nothing.
        let claude = |id: &str, parent: &str, model: &str, usage: Value| json!({"type": "assistant", "uuid": id, "parentUuid": parent, "message": {"model": model, "usage": usage, "content": [{"type": "text", "text": "ok"}]}});
        let used = json!({"input_tokens": 2, "cache_creation_input_tokens": 20_149, "cache_read_input_tokens": 1000, "output_tokens": 81});
        let zero = json!({"input_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0, "output_tokens": 0});
        let lines = [
            json!({"type": "user", "uuid": "u1", "parentUuid": null, "message": {"content": "hi"}}),
            claude("a1", "u1", "group/model-c", used),
            claude("a2", "a1", "<synthetic>", zero),
        ];
        assert_eq!(ctx(Harness::Claude, &lines), c(Some(21_232), "model-c"));
    }

    #[test]
    fn a_harness_is_known_by_its_program() {
        assert_eq!(Harness::of("claude-code"), Some(Harness::Claude));
        assert_eq!(Harness::of("codex"), Some(Harness::Codex));
        assert_eq!(Harness::of("shell"), None);
    }

    #[test]
    fn earlier_lines_read_in_later_go_before_and_the_last_stays_last() {
        let user = |id: &str, parent: &str, text: &str| json!({"type": "message", "id": id, "parentId": parent, "timestamp": "2026-11-05T17:59:34.063Z", "message": {"role": "user", "content": text}});
        let mut t = Transcript::default();
        t.take(&read(&[user("c", "b", "three")], 3));
        assert!(t.cut());
        t.take(&read(&[user("a", "", "one"), user("b", "a", "two")], 1));
        assert!(!t.cut());
        assert_eq!(t.read, 3);
        let said: Vec<String> = t.lines().into_iter().map(|l| match l.said { Said::You { text, .. } => text, _ => String::new() }).collect();
        assert_eq!(said, ["one", "two", "three"]);
        assert_eq!(t.lines()[0].at, 1_793_901_574_063);
    }

    #[test]
    fn an_edit_is_given_as_the_lines_it_took_out_and_put_in() {
        let (input, diff) = input("edit", &json!({"path": "a.md", "edits": [{"oldText": "x\ny", "newText": "z"}]}));
        assert!(diff);
        assert_eq!(input, "a.md\n\n- x\n- y\n+ z");
        assert_eq!(input_of("bash", json!({"command": "ls\npwd", "timeout": 5})), "ls\npwd");
        assert_eq!(epoch_ms("1970-01-02T00:00:01.5Z"), Some(86_401_500));
    }

    fn input_of(name: &str, args: Value) -> String {
        input(name, &args).0
    }

    /// What ends a turn as `turn` reads it, beyond what the answers' own
    /// tests show: codex's error, and Claude Code's answers never.
    #[test]
    fn a_turn_is_over_where_its_harness_says() {
        let line = |v: Value| v.to_string();
        let codex = |p: Value| line(json!({"type": "event_msg", "timestamp": "2026-12-04T14:02:02Z", "payload": p}));
        assert_eq!(turn(Harness::Codex, &codex(json!({"type": "error", "message": "stream disconnected"}))), Some(Turn::Failed("stream disconnected".into())));
        assert_eq!(turn(Harness::Codex, &codex(json!({"type": "task_complete"}))), None);
        assert_eq!(turn(Harness::Codex, &codex(json!({"type": "task_complete", "error": null}))), None);
        assert_eq!(turn(Harness::Codex, &codex(json!({"type": "task_complete", "error": {"message": "no credits"}}))), Some(Turn::Failed("no credits".into())));
        let said = |phase: &str| line(json!({"type": "response_item", "payload": {"type": "message", "role": "assistant", "phase": phase, "content": [{"type": "output_text", "text": "hm"}]}}));
        assert_eq!((turn(Harness::Codex, &said("commentary")), turn(Harness::Codex, &said("final_answer"))), (None, Some(Turn::Done("hm".into()))));
        let claude = line(json!({"type": "assistant", "uuid": "u1", "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "done"}]}}));
        assert!(turn(Harness::Claude, &claude).is_none() && !Harness::Claude.turns() && Harness::Agy.turns());
        let agy = line(json!({"type": "ERROR_MESSAGE", "status": "DONE", "content": "quota"}));
        assert_eq!(turn(Harness::Agy, &agy), Some(Turn::Failed("quota".into())));
        let asked = line(json!({"type": "USER_INPUT", "created_at": "2026-12-04T14:02:02Z", "content": "<USER_REQUEST>\nhi\n</USER_REQUEST>"}));
        assert_eq!(turn(Harness::Agy, &asked), Some(Turn::In { text: "hi".into(), at: epoch_ms("2026-12-04T14:02:02Z") }));
        assert_eq!(epoch_ms("2026-12-04T14:02:02.Z"), None);
    }

    #[test]
    fn what_hc_brought_is_told_apart_from_the_person_s_words() {
        assert_eq!(told(r#"<hc from="t32 ivy">我是 ivy</hc>"#), Some((Some("t32 ivy".into()), "我是 ivy".into())));
        assert_eq!(told("<hc from=\"t1q\" reach=\"hc send t1q when done\">go\nnow</hc>"), Some((Some("t1q".into()), "go\nnow".into())));
        assert_eq!(told("<hc>t2r ops exited (exit 0). Read: hc read t2r</hc>"), Some((None, "t2r ops exited (exit 0). Read: hc read t2r".into())));
        // Not one: words of the person that only mention it.
        assert_eq!(told("what does <hc> mean?"), None);
        assert_eq!(told("<hcx>a</hcx>"), None);
    }

    #[test]
    fn what_a_command_changed_shows_once_something_was_said() {
        let lines = [
            json!({"type": "model_change", "id": "m", "parentId": null, "modelId": "remote/claude/claude-opus-5-5"}),
            json!({"type": "message", "id": "1", "parentId": "m", "message": {"role": "user", "content": "hi"}}),
            json!({"type": "session_info", "id": "2", "parentId": "1", "name": "探针"}),
            json!({"type": "thinking_level_change", "id": "3", "parentId": "2", "thinkingLevel": "low"}),
            json!({"type": "model_change", "id": "4", "parentId": "3", "modelId": "gpt-6"}),
        ];
        let mut t = Transcript::default();
        t.take(&read(&lines, 1));
        let said: Vec<Said> = t.lines().into_iter().map(|l| l.said).collect();
        assert_eq!(said, vec![
            Said::You { text: "hi".into(), images: 0 },
            Said::Changed(Change::Name("探针".into())),
            Said::Changed(Change::Thinking("low".into())),
            Said::Changed(Change::Model("gpt-6".into())),
        ]);
    }

    #[test]
    fn pi_keeps_a_folder_s_sessions_under_its_path_with_dashes() {
        assert_eq!(folder("/Users/me/workspace/nova"), "--Users-me-workspace-nova--");
        assert_eq!(folder("/Users/me/.config/x"), "--Users-me-.config-x--");
        assert_eq!(given("web_search", &json!({"queries": ["a b", "c"]})), "a b");
        assert_eq!(given("mystery", &json!({"n": 1, "what": "this"})), "this");
    }
}
