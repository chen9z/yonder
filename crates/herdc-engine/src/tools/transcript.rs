//! An agent's session as a conversation: Pi's, Claude Code's or codex's
//! ([`Harness`]), each from the file the harness writes. Below, Pi's;
//! Claude Code's and codex's are read the same way, line by line as the
//! file grows ([`claude`], [`codex`]).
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

use super::There;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};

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
}

impl Harness {
    /// The harness a program's key (herdr's program table: `pi`,
    /// `claude`, `codex`) or a report's app names, if one read here.
    pub fn of(name: &str) -> Option<Harness> {
        match name {
            "pi" => Some(Harness::Pi),
            "claude" | "claude-code" => Some(Harness::Claude),
            "codex" => Some(Harness::Codex),
            _ => None,
        }
    }

    /// The prefix of its session's label (`alma.session`: `pi:id:<id>`).
    fn label(self) -> &'static str {
        match self {
            Harness::Pi => "pi:id:",
            Harness::Claude => "claude:id:",
            Harness::Codex => "codex:id:",
        }
    }

    /// The label naming session `id` of this harness's, as a terminal's
    /// would (a bot's session as its ledger keeps it, when its terminal
    /// isn't labelled so).
    pub fn labelled(self, id: &str) -> String {
        format!("{}{id}", self.label())
    }

    /// The session id a terminal's label names, when it is this
    /// harness's (a terminal that ran another before keeps its label).
    pub fn id_in(self, label: &str) -> Option<&str> {
        label.strip_prefix(self.label()).filter(|id| {
            !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
    }
}

/// One thing said, as the conversation shows it.
#[derive(Clone, Debug, PartialEq)]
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
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Name(String),
    Model(String),
    Thinking(String),
}

/// A tool used: its name, what it was given (`said` in a line, `input`
/// whole: the command, the file written, an edit as `- `/`+ ` lines when
/// `diff`), and what came back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    pub id: String,
    pub name: String,
    pub said: String,
    pub input: String,
    pub diff: bool,
    pub result: Option<String>,
    pub error: bool,
}

/// A piece of the conversation, keyed to stay the same row as it grows;
/// `at` when it was said (ms since the epoch, 0: not known).
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: String,
    pub said: Said,
    pub at: u64,
}

#[derive(Clone, Debug)]
enum Kind {
    You {
        text: String,
        images: usize,
    },
    /// Its words and tool calls in order (thinking left out); how it ended.
    Answer {
        parts: Vec<Part>,
        failed: Option<String>,
        stopped: bool,
    },
    /// What tools gave back: the call each answers, the text, whether it
    /// failed (Claude Code gives back several in one entry).
    Results(Vec<(String, String, bool)>),
    Shell {
        command: String,
        output: String,
        failed: bool,
    },
    Compacted,
    Change(Change),
    Other,
}

#[derive(Clone, Debug)]
enum Part {
    Words(String),
    Call(Call),
}

#[derive(Clone, Debug)]
struct Entry {
    parent: Option<String>,
    kind: Kind,
    at: u64,
    /// Its line in the file (codex's are in this order).
    n: usize,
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
}

impl Transcript {
    /// None read yet, of `harness`'s file.
    pub fn new(harness: Harness) -> Transcript {
        Transcript {
            harness,
            ..Transcript::default()
        }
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
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let got = match self.harness {
            Harness::Pi => pi(&v),
            Harness::Claude => claude::entry(&v),
            Harness::Codex => codex::entry(&v, n),
        };
        let Some((id, parent, kind)) = got else {
            return;
        };
        let at = v["timestamp"].as_str().and_then(epoch_ms).unwrap_or(0);
        self.entries.insert(
            id.clone(),
            Entry {
                parent,
                kind,
                at,
                n,
            },
        );
        if self.last.as_ref().is_none_or(|(m, _)| n >= *m) {
            self.last = Some((n, id));
        }
    }
}

/// A Pi entry: its id, the one before it, what it is.
fn pi(v: &Value) -> Option<(String, Option<String>, Kind)> {
    {
        let id = v["id"].as_str()?;
        let parent = v["parentId"].as_str().map(str::to_owned);
        let kind = match v["type"].as_str() {
            Some("message") => message(&v["message"]),
            Some("compaction") => Kind::Compacted,
            Some("session_info") => v["name"]
                .as_str()
                .map_or(Kind::Other, |n| Kind::Change(Change::Name(n.to_owned()))),
            // The model without its provider's path.
            Some("model_change") => v["modelId"].as_str().map_or(Kind::Other, |m| {
                Kind::Change(Change::Model(m.rsplit('/').next().unwrap_or(m).to_owned()))
            }),
            Some("thinking_level_change") => v["thinkingLevel"].as_str().map_or(Kind::Other, |l| {
                Kind::Change(Change::Thinking(l.to_owned()))
            }),
            _ => Kind::Other,
        };
        Some((id.to_owned(), parent, kind))
    }
}

impl Transcript {
    /// What is said now, oldest first: the branch the last entry is on
    /// (codex's: every line, in order).
    pub fn lines(&self) -> Vec<Line> {
        let mut branch = Vec::new();
        if self.harness == Harness::Codex {
            branch = self.entries.iter().map(|(id, e)| (id.clone(), e)).collect();
            branch.sort_by_key(|(_, e)| e.n);
        } else {
            let mut at = self.last.as_ref().map(|(_, id)| id.clone());
            while let Some(id) = at {
                let Some(entry) = self.entries.get(&id) else {
                    break;
                };
                branch.push((id, entry));
                if branch.len() > self.entries.len() {
                    break;
                }
                at = entry.parent.clone();
            }
            branch.reverse();
        }
        let results: HashMap<&str, (&str, bool)> = branch
            .iter()
            .filter_map(|(_, e)| match &e.kind {
                Kind::Results(all) => Some(
                    all.iter()
                        .map(|(call, text, error)| (call.as_str(), (text.as_str(), *error))),
                ),
                _ => None,
            })
            .flatten()
            .collect();
        let mut out: Vec<Line> = Vec::new();
        // One run of tools between words, however many answers it spans.
        let tool = |out: &mut Vec<Line>, call: Call, at: u64| match out.last_mut() {
            Some(Line {
                said: Said::Tools(calls),
                ..
            }) => calls.push(call),
            _ => out.push(Line {
                id: call.id.clone(),
                said: Said::Tools(vec![call]),
                at,
            }),
        };
        for (id, entry) in branch {
            let at = entry.at;
            match &entry.kind {
                Kind::You { text, images } => {
                    let said = match told(text) {
                        Some((from, text)) => Said::Told { from, text },
                        None => Said::You {
                            text: text.clone(),
                            images: *images,
                        },
                    };
                    out.push(Line { id, said, at });
                }
                Kind::Answer {
                    parts,
                    failed,
                    stopped,
                } => {
                    for (i, part) in parts.iter().enumerate() {
                        match part {
                            Part::Words(words) => out.push(Line {
                                id: format!("{id}:{i}"),
                                said: Said::Reply(words.clone()),
                                at,
                            }),
                            Part::Call(call) => {
                                let result = results.get(call.id.as_str());
                                tool(
                                    &mut out,
                                    Call {
                                        result: result.map(|r| r.0.to_owned()),
                                        error: result.is_some_and(|r| r.1),
                                        ..call.clone()
                                    },
                                    at,
                                );
                            }
                        }
                    }
                    if let Some(why) = failed {
                        out.push(Line {
                            id: format!("{id}:failed"),
                            said: Said::Failed(why.clone()),
                            at,
                        });
                    } else if *stopped {
                        out.push(Line {
                            id: format!("{id}:stopped"),
                            said: Said::Stopped,
                            at,
                        });
                    }
                }
                Kind::Shell {
                    command,
                    output,
                    failed,
                } => {
                    let call = Call {
                        id: id.clone(),
                        name: "!".into(),
                        said: cut(command.lines().next().unwrap_or_default(), 160),
                        input: command.clone(),
                        result: Some(output.clone()),
                        error: *failed,
                        ..Call::default()
                    };
                    tool(&mut out, call, at);
                }
                Kind::Compacted => out.push(Line {
                    id,
                    said: Said::Compacted,
                    at,
                }),
                // Once something was said: before, it is how it began.
                Kind::Change(change)
                    if out
                        .iter()
                        .any(|l| matches!(l.said, Said::You { .. } | Said::Told { .. })) =>
                {
                    out.push(Line {
                        id,
                        said: Said::Changed(change.clone()),
                        at,
                    })
                }
                Kind::Change(_) | Kind::Results(_) | Kind::Other => {}
            }
        }
        out
    }
}

fn message(m: &Value) -> Kind {
    let parts = || {
        m["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    };
    match m["role"].as_str() {
        Some("user") => {
            let text = match &m["content"] {
                Value::String(s) => s.clone(),
                _ => parts()
                    .iter()
                    .filter_map(|p| p["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            Kind::You {
                text: text.trim().to_owned(),
                images: parts().iter().filter(|p| p["type"] == "image").count(),
            }
        }
        Some("assistant") => {
            let parts = parts()
                .iter()
                .filter_map(|p| match p["type"].as_str() {
                    Some("text") => p["text"]
                        .as_str()
                        .map(str::trim)
                        .filter(|t| !t.is_empty())
                        .map(|t| Part::Words(t.to_owned())),
                    Some("toolCall") => Some(Part::Call(call(
                        p["id"].as_str().unwrap_or_default(),
                        p["name"].as_str().unwrap_or_default(),
                        &p["arguments"],
                    ))),
                    _ => None,
                })
                .collect();
            let failed = (m["stopReason"] == "error")
                .then(|| m["errorMessage"].as_str().unwrap_or_default().to_owned());
            Kind::Answer {
                parts,
                failed,
                stopped: m["stopReason"] == "aborted",
            }
        }
        Some("toolResult") => {
            let text = parts()
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            Kind::Results(vec![(
                m["toolCallId"].as_str().unwrap_or_default().to_owned(),
                cut(&text, RESULT),
                m["isError"] == true,
            )])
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
    let from = attrs
        .split_once("from=\"")
        .and_then(|(_, a)| a.split_once('"'))
        .map(|(f, _)| f.trim().to_owned())
        .filter(|f| !f.is_empty());
    Some((from, body.trim().to_owned()))
}

/// What Pi's status line (its last, under the field) says: how full its
/// context is (`45.8%/400k`; None: not known yet), the model, how hard
/// it thinks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Footer {
    pub used: Option<f32>,
    pub window: String,
    pub model: String,
    pub thinking: Option<String>,
}

/// Pi's status line, off its screen: the line with `<used>%/<window>`
/// (`?/<window>` before it knows), the model right of it (without its
/// provider's path), `• <level>` after. Pi puts at least two spaces
/// before the model, and cut short to fit, exactly two: the model is read
/// only past three, else it is empty (not known).
pub fn footer(screen: &str) -> Option<Footer> {
    // `45.8%/400k`: (Some(45.8), "400k"); `?/1.0M`: (None, "1.0M").
    let context = |w: &str| {
        let (used, window) = w.split_once('/')?;
        let sized =
            window.ends_with(['k', 'M']) && window[..window.len() - 1].parse::<f32>().is_ok();
        let used = if used == "?" {
            None
        } else {
            Some(used.strip_suffix('%')?.parse::<f32>().ok()?)
        };
        sized.then(|| (used, window.to_owned()))
    };
    let (line, (used, window)) = screen
        .lines()
        .rev()
        .find_map(|l| Some((l, l.split_whitespace().find_map(context)?)))?;
    let right = line
        .rsplit("   ")
        .map(str::trim)
        .find(|s| !s.is_empty() && !s.split_whitespace().any(|w| context(w).is_some()))
        .unwrap_or_default();
    let (model, thinking) = match right.split_once(" • ") {
        Some((m, t)) => (
            m.trim(),
            Some(t.trim().to_owned()).filter(|t| !t.is_empty()),
        ),
        None => (right, None),
    };
    Some(Footer {
        used,
        window,
        model: model.rsplit('/').next().unwrap_or(model).to_owned(),
        thinking,
    })
}

/// The turn going on as Pi's screen shows it, before its session file
/// does (Pi writes a message there once it is whole): the last lines
/// above its field, at most `most` (the words it is writing, its
/// thinking, a command's output). Empty when the field isn't found: its
/// bottom the last rule (`────`), its top the line starting with one
/// above it (working, `── ⠼ Working ──`, the rule with its word in it).
pub fn going(screen: &str, most: usize) -> Vec<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let rule = |l: &str| l.starts_with('─') && l.trim_end().chars().all(|c| c == '─');
    let Some(bottom) = (0..lines.len()).rev().find(|&i| rule(lines[i])) else {
        return Vec::new();
    };
    let Some(top) = (0..bottom).rev().find(|&i| lines[i].starts_with('─')) else {
        return Vec::new();
    };
    // Above the field: blank lines (and other rules).
    let mut end = top;
    while end > 0 && (lines[end - 1].trim().is_empty() || lines[end - 1].starts_with('─')) {
        end -= 1;
    }
    let shown: Vec<String> = lines[end.saturating_sub(most)..end]
        .iter()
        .map(|l| l.trim_end().to_owned())
        .collect();
    shown.into_iter().skip_while(|l| l.is_empty()).collect()
}

/// What a tool was given, in a line: the command, the file, the search.
fn given(name: &str, args: &Value) -> String {
    let first = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| args[*k].as_str().or_else(|| args[*k][0].as_str()))
    };
    let said = match name {
        "bash" => first(&["command"]),
        "read" | "write" | "edit" | "multiedit" => first(&["path", "file_path"]),
        _ => first(&[
            "description",
            "command",
            "path",
            "pattern",
            "query",
            "queries",
            "url",
            "urls",
            "prompt",
        ]),
    };
    let said = said
        .or_else(|| args.as_object()?.values().find_map(Value::as_str))
        .unwrap_or_default();
    cut(
        said.lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default()
            .trim(),
        160,
    )
}

/// What a tool was given, whole: the command, the file and what was
/// written to it, an edit as the lines it took out (`- `) and put in
/// (`+ `: a diff, then); else its arguments as they were.
fn input(name: &str, args: &Value) -> (String, bool) {
    let s = |k: &str| args[k].as_str().unwrap_or_default();
    // Pi's `path`, Claude Code's `file_path`.
    let path = || {
        if s("path").is_empty() {
            s("file_path")
        } else {
            s("path")
        }
    };
    let (text, diff) = match name {
        "bash" => (s("command").to_owned(), false),
        "read" => (path().to_owned(), false),
        "write" => (format!("{}\n\n{}", path(), s("content")), false),
        "edit" | "multiedit" => {
            let edits = args["edits"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![args.clone()]);
            let mut out = path().to_owned();
            for e in edits {
                out.push('\n');
                // Pi's `oldText`, Claude Code's `old_string`.
                for (sign, key, other) in [
                    ("- ", "oldText", "old_string"),
                    ("+ ", "newText", "new_string"),
                ] {
                    let text = e[key]
                        .as_str()
                        .or_else(|| e[other].as_str())
                        .unwrap_or_default();
                    for line in text.lines() {
                        out.push_str(&format!("\n{sign}{line}"));
                    }
                }
            }
            (out, true)
        }
        _ => (
            serde_json::to_string_pretty(args).unwrap_or_default(),
            false,
        ),
    };
    (cut(&text, INPUT), diff)
}

/// An entry's time (`2026-11-05T17:59:34.063Z`), in ms since the epoch.
fn epoch_ms(iso: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| iso.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, min, s) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // Its fraction of a second, in ms: `.5` is 500.
    let fraction: String = iso
        .get(19..)
        .and_then(|f| f.strip_prefix('.'))
        .unwrap_or_default()
        .chars()
        .take_while(char::is_ascii_digit)
        .take(3)
        .collect();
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
    Call {
        id: id.to_owned(),
        said: given(&name, args),
        name,
        input,
        diff,
        ..Call::default()
    }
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
    const WRAPPED: [&str; 6] = [
        "<local-command-caveat>",
        "<local-command-stdout>",
        "<local-command-stderr>",
        "<system-reminder>",
        "<task-notification>",
        "<command-message>",
    ];

    pub(super) fn entry(v: &Value) -> Option<(String, Option<String>, Kind)> {
        let id = v["uuid"].as_str()?.to_owned();
        if v["isSidechain"] == true {
            return None;
        }
        let parent = v["parentUuid"].as_str().map(str::to_owned);
        let kind = match v["type"].as_str()? {
            // A compaction: the chain starts again, its place before kept.
            "system" if v["subtype"] == "compact_boundary" => {
                return Some((
                    id,
                    v["logicalParentUuid"]
                        .as_str()
                        .or(parent.as_deref())
                        .map(str::to_owned),
                    Kind::Compacted,
                ));
            }
            "user" if v["isMeta"] == true || v["isCompactSummary"] == true => Kind::Other,
            "user" => user(&v["message"]["content"]),
            "assistant" => answer(v),
            _ => Kind::Other,
        };
        Some((id, parent, kind))
    }

    fn user(content: &Value) -> Kind {
        let parts = content.as_array().map(Vec::as_slice).unwrap_or_default();
        let results: Vec<(String, String, bool)> = parts
            .iter()
            .filter(|p| p["type"] == "tool_result")
            .map(|p| {
                let text = match &p["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(a) => a
                        .iter()
                        .filter_map(|x| x["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => String::new(),
                };
                (
                    p["tool_use_id"].as_str().unwrap_or_default().to_owned(),
                    cut(&text, RESULT),
                    p["is_error"] == true,
                )
            })
            .collect();
        if !results.is_empty() {
            return Kind::Results(results);
        }
        let text = match content {
            Value::String(s) => s.clone(),
            _ => parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        };
        let text = text.trim();
        if text.starts_with("[Request interrupted by user") {
            return Kind::Answer {
                parts: Vec::new(),
                failed: None,
                stopped: true,
            };
        }
        if WRAPPED.iter().any(|w| text.starts_with(w)) {
            return Kind::Other;
        }
        // A command typed (`/compact`): as it was typed.
        if let Some(name) = between(text, "<command-name>", "</command-name>") {
            let args = between(text, "<command-args>", "</command-args>").unwrap_or_default();
            let typed = if args.is_empty() {
                name.to_owned()
            } else {
                format!("{name} {args}")
            };
            return Kind::You {
                text: typed,
                images: 0,
            };
        }
        Kind::You {
            text: text.to_owned(),
            images: parts.iter().filter(|p| p["type"] == "image").count(),
        }
    }

    fn answer(v: &Value) -> Kind {
        let m = &v["message"];
        let parts = m["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let words = || {
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        // An error said as an answer (the API refused, the limit hit).
        if v["isApiErrorMessage"] == true {
            return Kind::Answer {
                parts: Vec::new(),
                failed: Some(words()),
                stopped: false,
            };
        }
        let parts = parts
            .iter()
            .filter_map(|p| match p["type"].as_str() {
                Some("text") => p["text"]
                    .as_str()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(|t| Part::Words(t.to_owned())),
                Some("tool_use") => Some(Part::Call(call(
                    p["id"].as_str().unwrap_or_default(),
                    p["name"].as_str().unwrap_or_default(),
                    &p["input"],
                ))),
                _ => None,
            })
            .collect();
        Kind::Answer {
            parts,
            failed: None,
            stopped: false,
        }
    }

    fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
        let (_, rest) = text.split_once(open)?;
        Some(rest.split_once(close)?.0.trim())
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
    const ADDED: [&str; 6] = [
        "<environment_context>",
        "<user_instructions>",
        "<permissions",
        "# AGENTS.md",
        "<INSTRUCTIONS>",
        "<user_shell_command>",
    ];

    pub(super) fn entry(v: &Value, n: usize) -> Option<(String, Option<String>, Kind)> {
        let p = &v["payload"];
        let kind = match (v["type"].as_str()?, p["type"].as_str()) {
            ("compacted", _) => Kind::Compacted,
            ("event_msg", Some("turn_aborted")) => Kind::Answer {
                parts: Vec::new(),
                failed: None,
                stopped: true,
            },
            ("event_msg", Some("error")) => Kind::Answer {
                parts: Vec::new(),
                failed: Some(p["message"].as_str().unwrap_or_default().to_owned()),
                stopped: false,
            },
            ("response_item", Some("message")) => message(p),
            ("response_item", Some("function_call")) => {
                let args = p["arguments"]
                    .as_str()
                    .and_then(|a| serde_json::from_str::<Value>(a).ok())
                    .unwrap_or(Value::Null);
                let args = shell_args(&args);
                Kind::Answer {
                    parts: vec![Part::Call(call(
                        p["call_id"].as_str().unwrap_or_default(),
                        &shell_name(p["name"].as_str().unwrap_or_default()),
                        &args,
                    ))],
                    failed: None,
                    stopped: false,
                }
            }
            ("response_item", Some("custom_tool_call")) => custom(p),
            ("response_item", Some("local_shell_call")) => {
                let args = shell_args(&p["action"]);
                Kind::Answer {
                    parts: vec![Part::Call(call(
                        p["call_id"].as_str().unwrap_or_default(),
                        "bash",
                        &args,
                    ))],
                    failed: None,
                    stopped: false,
                }
            }
            ("response_item", Some("function_call_output" | "custom_tool_call_output")) => {
                let (text, error) = output(&p["output"]);
                Kind::Results(vec![(
                    p["call_id"].as_str().unwrap_or_default().to_owned(),
                    cut(&text, RESULT),
                    error,
                )])
            }
            _ => return None,
        };
        Some((format!("c{n}"), None, kind))
    }

    fn message(p: &Value) -> Kind {
        let parts = p["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let text = parts
            .iter()
            .filter_map(|c| c["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let text = text.trim();
        match p["role"].as_str() {
            Some("user") if ADDED.iter().any(|a| text.starts_with(a)) => Kind::Other,
            Some("user") => Kind::You {
                text: text.to_owned(),
                images: parts.iter().filter(|c| c["type"] == "input_image").count(),
            },
            Some("assistant") if !text.is_empty() => Kind::Answer {
                parts: vec![Part::Words(text.to_owned())],
                failed: None,
                stopped: false,
            },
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
        let words = args["command"]
            .as_array()
            .map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>());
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
    /// (`tools.exec_command({cmd:"ls"})`: the command is what shows);
    /// `apply_patch` a patch.
    fn custom(p: &Value) -> Kind {
        let id = p["call_id"].as_str().unwrap_or_default();
        let input = p["input"].as_str().unwrap_or_default();
        let c = match p["name"].as_str().unwrap_or_default() {
            "exec" => match command_in(input) {
                Some(cmd) => call(id, "bash", &json!({ "command": cmd })),
                None => call(id, "exec", &json!({ "script": input })),
            },
            "apply_patch" => {
                let file = input
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("*** Update File: ")
                            .or_else(|| l.strip_prefix("*** Add File: "))
                    })
                    .unwrap_or_default();
                Call {
                    id: id.to_owned(),
                    name: "patch".into(),
                    said: cut(file, 160),
                    input: cut(input, INPUT),
                    ..Call::default()
                }
            }
            other => call(id, other, &json!({ "input": input })),
        };
        Kind::Answer {
            parts: vec![Part::Call(c)],
            failed: None,
            stopped: false,
        }
    }

    /// The command a script runs (`cmd:"…"` or `"cmd":"…"`, a JSON
    /// string either way); None when it isn't one call of a command.
    fn command_in(script: &str) -> Option<String> {
        let at = script
            .find("cmd:\"")
            .map(|i| i + 4)
            .or_else(|| script.find("\"cmd\":\"").map(|i| i + 6))?;
        let mut de = serde_json::Deserializer::from_str(&script[at..]).into_iter::<String>();
        de.next()?.ok()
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
                let code = r["exit_code"]
                    .as_i64()
                    .or_else(|| r["metadata"]["exit_code"].as_i64());
                return (out.to_owned(), code.is_some_and(|c| c != 0));
            }
        }
        (texts.join("\n").trim().to_owned(), false)
    }
}

/// Lines a read gave: from `first` (from 1), and how many the file has.
#[derive(Clone, Debug, Default)]
pub struct Read {
    pub text: String,
    pub first: usize,
    pub lines: usize,
}

/// The session file of `harness`'s agent running in `cwd`: the one
/// its terminal's label names (`alma.session`: `pi:id:<id>`; named and
/// not there yet: none, not another), else the newest there (codex's:
/// the newest of the last two days begun in `cwd`).
pub async fn find(
    there: &There,
    harness: Harness,
    label: Option<&str>,
    cwd: &str,
) -> Result<Option<String>, String> {
    let id = label.and_then(|l| harness.id_in(l)).unwrap_or_default();
    let (name, folder) = match harness {
        Harness::Pi => ("pi", folder(cwd)),
        Harness::Claude => ("claude", claude_folder(cwd)),
        Harness::Codex => ("codex", String::new()),
    };
    let ran = there
        .run(
            &["sh", "-c", FIND, "sh", name, id, &folder, cwd],
            None,
            Duration::from_secs(15),
        )
        .await?;
    Ok(Some(ran.out()).filter(|p| ran.ok() && p.ends_with(".jsonl")))
}

/// [`find`]'s script: `$1` the harness, `$2` the id, `$3` the folder,
/// `$4` the cwd; prints the file's path.
const FIND: &str = r#"case $1 in
pi) d="$HOME/.pi/agent/sessions"
  if [ -n "$2" ]; then for f in "$d"/*/*_"$2".jsonl; do [ -f "$f" ] && printf %s "$f"; done; exit 0; fi
  ls -t "$d/$3"/*.jsonl 2>/dev/null | head -n 1 | tr -d '\n';;
claude) d="$HOME/.claude/projects"
  if [ -n "$2" ]; then for f in "$d"/*/"$2".jsonl; do [ -f "$f" ] && printf %s "$f"; done; exit 0; fi
  ls -t "$d/$3"/*.jsonl 2>/dev/null | head -n 1 | tr -d '\n';;
codex) d="$HOME/.codex/sessions"
  if [ -n "$2" ]; then find "$d" -name "rollout-*-$2.jsonl" 2>/dev/null | head -n 1 | tr -d '\n'; exit 0; fi
  for f in $(find "$d" -name 'rollout-*.jsonl' -mtime -2 2>/dev/null | xargs ls -t 2>/dev/null); do
    head -n 1 "$f" | grep -qF "\"cwd\":\"$4\"" && { printf %s "$f"; exit 0; }
  done;;
esac"#;

/// Pi's folder for the sessions started in `cwd`.
fn folder(cwd: &str) -> String {
    format!(
        "--{}--",
        cwd.trim_start_matches(['/', '\\'])
            .replace(['/', '\\', ':'], "-")
    )
}

/// Claude Code's folder for the sessions started in `cwd`: every
/// character not a letter or digit a dash (`/work/nova` is `-work-nova`).
fn claude_folder(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The lines after the first `from`; the first time (`from` 0), only
/// the last [`TAIL`]. A line still being written waits for the next read.
pub async fn read(there: &There, path: &str, from: usize) -> Result<Read, String> {
    let call = |params: Value| async move {
        there
            .core
            .call_timeout("file.read", params, Duration::from_secs(30))
            .await
            .map_err(|e| e.to_string())
    };
    let on = there.on.clone();
    let mut start = from + 1;
    if from == 0 {
        let size = call(json!({ "path": path, "on": on, "offset": 1, "limit": 0 })).await?;
        start = (size["lines"].as_u64().unwrap_or(0) as usize).saturating_sub(TAIL) + 1;
    }
    // After what was read: from its last line, given again and dropped
    // (hc refuses an offset past the end, as when nothing was added).
    let again = usize::from(from > 0);
    let got = match call(json!({ "path": path, "on": on, "offset": start - again })).await {
        Ok(got) => got,
        // Not that long now (made again): its length says so.
        Err(e) if from > 0 => {
            let size = call(json!({ "path": path, "on": on, "offset": 1, "limit": 0 })).await?;
            let lines = size["lines"].as_u64().unwrap_or(0) as usize;
            return if lines < from {
                Ok(Read {
                    text: String::new(),
                    first: start,
                    lines,
                })
            } else {
                Err(e)
            };
        }
        Err(e) => return Err(e),
    };
    let mut text = got["text"].as_str().unwrap_or_default().to_owned();
    if again == 1 {
        text = text
            .split_once('\n')
            .map(|(_, rest)| rest.to_owned())
            .unwrap_or_default();
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.truncate(text.rfind('\n').map_or(0, |i| i + 1));
    }
    Ok(Read {
        text,
        first: start,
        lines: got["lines"].as_u64().unwrap_or(0) as usize,
    })
}

/// The lines before line `before` (from 1), at most [`TAIL`] of them:
/// what came before what was read.
pub async fn earlier(there: &There, path: &str, before: usize) -> Result<Read, String> {
    let first = before.saturating_sub(TAIL).max(1);
    if before <= first {
        return Ok(Read {
            first,
            ..Read::default()
        });
    }
    let got = there
        .core
        .call_timeout(
            "file.read",
            json!({ "path": path, "on": there.on, "offset": first, "limit": before - first }),
            Duration::from_secs(30),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(Read {
        text: got["text"].as_str().unwrap_or_default().to_owned(),
        first,
        lines: got["lines"].as_u64().unwrap_or(0) as usize,
    })
}

/// Stops the agent at `terminal` (Esc, as the core's interrupt presses
/// it): what came of it (`stopped`, `still_working`, ...).
pub async fn interrupt(there: &There, terminal: &str) -> Result<String, String> {
    let got = there
        .core
        .call_timeout(
            "terminal.interrupt",
            json!({ "terminal": terminal, "timeout": 5 }),
            Duration::from_secs(20),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(got["outcome"].as_str().unwrap_or_default().to_owned())
}

/// Puts a file (a picture) beside the agent at `terminal`, on its
/// machine: where it landed, for the message to say.
pub async fn put(
    there: &There,
    terminal: &str,
    name: &str,
    bytes: &[u8],
) -> Result<String, String> {
    use base64::Engine as _;
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let got = there
        .core
        .call_timeout(
            "terminal.put",
            json!({ "terminal": terminal, "name": name, "data": data }),
            Duration::from_secs(120),
        )
        .await
        .map_err(|e| e.to_string())?;
    got["path"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "terminal.put: no path".to_owned())
}

/// Says `text` to the agent at `terminal` as `hc send` does: pasted,
/// then Enter, once nobody is typing to it.
pub async fn send(there: &There, terminal: &str, text: &str) -> Result<(), String> {
    there
        .core
        .call_timeout(
            "terminal.send",
            json!({ "terminal": terminal, "text": text }),
            Duration::from_secs(90),
        )
        .await
        .map(|_| ())
        .map_err(|e| match e {
            herdc_wire::Error::Rpc {
                kind: Some(kind), ..
            } if kind == "blocked" => "blocked".to_owned(),
            other => other.to_string(),
        })
}

/// How long Pi is given to show what a key did.
const SHOWN: Duration = Duration::from_secs(4);

/// Pi takes a second Ctrl+C within this as "quit".
const TWICE: Duration = Duration::from_millis(500);

/// Why going back didn't happen: nothing changed in Pi, or it went back
/// and the words weren't sent after (its field emptied again).
#[derive(Clone, Debug, PartialEq)]
pub enum Rewound {
    Unchanged(String),
    Moved(String),
}

/// Goes back in the session of the Pi at `terminal` to just before one
/// of the person's messages, `said`, with `later` of theirs after it on
/// the branch shown. Done by its keys as a person would: its field
/// emptied (and seen empty: nothing else open), `/tree`, its own messages
/// only, up to that one, no summary; the screen read at each step, and
/// nothing chosen unless it shows the message. Its field is left empty
/// for the words written instead, whatever came of it.
pub async fn rewind(
    there: &There,
    terminal: &str,
    said: &str,
    later: usize,
) -> Result<(), Rewound> {
    let unchanged = |why: String| Rewound::Unchanged(why);
    let emptied = Instant::now();
    keys(there, terminal, &["ctrl+c"])
        .await
        .map_err(unchanged)?;
    let free = |s: &str| {
        tree(s).is_none()
            && !s.contains("Summarize branch?")
            && editor(s).is_some_and(|e| e.is_empty())
    };
    until(there, terminal, free)
        .await
        .map_err(unchanged)?
        .ok_or_else(|| unchanged("Something is open in its terminal; nothing changed.".into()))?;
    keys(there, terminal, &["/", "t", "r", "e", "e", "enter"])
        .await
        .map_err(unchanged)?;
    let went = choose(there, terminal, said, later).await;
    let moved = match went {
        Ok(()) => None,
        Err((entered, why)) => {
            // Out of the tree (and its question): nothing chosen, then.
            let mut out = false;
            for _ in 0..3 {
                match screen(there, terminal).await {
                    Ok(s) if tree(&s).is_some() || s.contains("Summarize branch?") => {
                        keys(there, terminal, &["esc"]).await.map_err(unchanged)?;
                        out = true;
                    }
                    _ => break,
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            if !entered || out {
                return Err(Rewound::Unchanged(why));
            }
            Some(why)
        }
    };
    // The message, put back in its field: out again, for the new words.
    tokio::time::sleep((TWICE + Duration::from_millis(200)).saturating_sub(emptied.elapsed()))
        .await;
    let cleared = async {
        keys(there, terminal, &["ctrl+c"]).await?;
        until(there, terminal, |s| editor(s).is_some_and(|e| e.is_empty()))
            .await?
            .ok_or_else(|| "Its field didn't empty.".to_owned())
    };
    match (moved, cleared.await) {
        (None, Ok(_)) => Ok(()),
        (Some(why), _) | (None, Err(why)) => Err(Rewound::Moved(why)),
    }
}

/// In the tree: the person's messages only, up to `said`, chosen,
/// without a summary of what is left. Failing, whether its Enter went.
async fn choose(
    there: &There,
    terminal: &str,
    said: &str,
    later: usize,
) -> Result<(), (bool, String)> {
    let before = |why: String| (false, why);
    let after = |why: String| (true, why);
    until(there, terminal, |s| tree(s).is_some())
        .await
        .map_err(before)?
        .ok_or_else(|| before("Its session tree didn't open.".into()))?;
    let only = |s: &str| tree(s).is_some_and(|c| c.contains("[user]"));
    // Ctrl+U turns "theirs only" on and off: on, once.
    if !screen(there, terminal).await.is_ok_and(|s| only(&s)) {
        keys(there, terminal, &["ctrl+u"]).await.map_err(before)?;
        if until(there, terminal, only)
            .await
            .map_err(before)?
            .is_none()
        {
            keys(there, terminal, &["ctrl+u"]).await.map_err(before)?;
            until(there, terminal, only)
                .await
                .map_err(before)?
                .ok_or_else(|| before("Its tree didn't show only your messages.".into()))?;
        }
    }
    if later > 0 {
        keys(there, terminal, &vec!["up"; later])
            .await
            .map_err(before)?;
    }
    until(there, terminal, |s| chosen(s).is_some_and(|r| is(r, said)))
        .await
        .map_err(before)?
        .ok_or_else(|| {
            before("That message isn't where it was in its tree; nothing changed.".into())
        })?;
    keys(there, terminal, &["enter"]).await.map_err(after)?;
    // Back there, the message in its field (which was emptied for it); a
    // long one shows its end there: Pi's word for it, then.
    let back = |s: &str| {
        tree(s).is_none()
            && !s.contains("Summarize branch?")
            && editor(s).is_some_and(|e| starts(&e, said))
    };
    let asked = until(there, terminal, |s| {
        s.contains("Summarize branch?") || back(s)
    })
    .await
    .map_err(after)?
    .ok_or_else(|| after("It didn't go back.".into()))?;
    if asked.contains("Summarize branch?") {
        if !asked.lines().any(|l| l.contains("→ No summary")) {
            return Err(after("It asked about a summary in a way not known.".into()));
        }
        keys(there, terminal, &["enter"]).await.map_err(after)?;
        let done = |s: &str| {
            back(s)
                || (tree(s).is_none()
                    && !s.contains("Summarize branch?")
                    && s.contains("Navigated to selected point"))
        };
        until(there, terminal, done)
            .await
            .map_err(after)?
            .ok_or_else(|| after("It didn't go back.".into()))?;
    }
    Ok(())
}

async fn keys(there: &There, terminal: &str, keys: &[&str]) -> Result<(), String> {
    there
        .core
        .call_timeout(
            "terminal.keys",
            json!({ "terminal": terminal, "keys": keys }),
            Duration::from_secs(30),
        )
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What the terminal shows now (its [`footer`], what is [`going`]).
pub async fn screen(there: &There, terminal: &str) -> Result<String, String> {
    let got = there
        .core
        .call_timeout(
            "terminal.read",
            json!({ "terminal": terminal }),
            Duration::from_secs(15),
        )
        .await
        .map_err(|e| e.to_string())?;
    Ok(got["text"].as_str().unwrap_or_default().to_owned())
}

/// The screen once it shows `what`, read again until [`SHOWN`] passed.
async fn until(
    there: &There,
    terminal: &str,
    what: impl Fn(&str) -> bool,
) -> Result<Option<String>, String> {
    let end = Instant::now() + SHOWN;
    loop {
        let s = screen(there, terminal).await?;
        if what(&s) {
            return Ok(Some(s));
        }
        if Instant::now() > end {
            return Ok(None);
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// Pi's tree, open: what its count (`(3/4) [user]`) says after itself.
fn tree(screen: &str) -> Option<&str> {
    let lines: Vec<&str> = screen.lines().collect();
    count_at(&lines).and_then(|i| counted(lines[i]))
}

/// Where the tree's count is: a `(i/n)` line with a rule next under it,
/// its search above (not words of the conversation that look so).
fn count_at(lines: &[&str]) -> Option<usize> {
    let ruled = |i: usize| {
        lines[i + 1..]
            .iter()
            .find(|l| !l.trim().is_empty())
            .is_some_and(|l| rule(l))
    };
    let at = (0..lines.len())
        .rev()
        .find(|&i| counted(lines[i]).is_some() && ruled(i))?;
    lines[..at]
        .iter()
        .any(|l| l.contains("Type to search"))
        .then_some(at)
}

/// A line's count (`(3/4) [user]`): what it says after itself.
fn counted(line: &str) -> Option<&str> {
    let (count, rest) = line.trim_start().strip_prefix('(')?.split_once(')')?;
    let (at, of) = count.split_once('/')?;
    (!at.is_empty() && !of.is_empty() && count.chars().all(|c| c.is_ascii_digit() || c == '/'))
        .then(|| rest.trim())
}

/// A rule across the screen.
fn rule(line: &str) -> bool {
    line.chars().count() > 3 && line.chars().all(|c| c == '─')
}

/// The row of the tree chosen (`› `), above its count.
fn chosen(screen: &str) -> Option<&str> {
    let lines: Vec<&str> = screen.lines().collect();
    let count = count_at(&lines)?;
    lines[..count]
        .iter()
        .rev()
        .find(|l| l.starts_with('›'))
        .copied()
}

/// Whether a row of the tree is the person's message `said`, on the
/// branch shown (`•`): as much of it as the row shows.
fn is(row: &str, said: &str) -> bool {
    row.split_once("user: ").is_some_and(|(before, shown)| {
        before.contains('•') && starts(shown.trim_end_matches('…'), said)
    })
}

/// Whether `shown` is `said`, spaces and lines aside (a field wraps
/// words, Chinese anywhere), or how it starts (cut where the screen
/// ends): at least its first few letters, and not longer.
fn starts(shown: &str, said: &str) -> bool {
    let flat = |s: &str| s.split_whitespace().collect::<String>();
    let (shown, said) = (flat(shown), flat(said));
    let (n, of) = (shown.chars().count(), said.chars().count());
    n > 0 && n <= of && n >= of.min(6) && said.starts_with(&shown)
}

/// What Pi's field holds: the lines between the last two rules across
/// the screen.
fn editor(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let last = lines.iter().rposition(|l| rule(l))?;
    let first = lines[..last].iter().rposition(|l| rule(l))?;
    Some(
        lines[first + 1..last]
            .iter()
            .map(|l| l.trim())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(lines: &[Value], first: usize) -> Read {
        Read {
            text: lines.iter().map(|l| format!("{l}\n")).collect(),
            first,
            lines: first + lines.len() - 1,
        }
    }

    #[test]
    fn a_session_is_told_as_words_and_the_tools_between_them() {
        let lines = [
            json!({"type": "session", "id": "s"}),
            json!({"type": "message", "id": "1", "parentId": null, "message": {"role": "user", "content": [{"type": "text", "text": "check the disk"}, {"type": "image"}]}}),
            json!({"type": "message", "id": "2", "parentId": "1", "message": {"role": "assistant", "stopReason": "toolUse", "content": [
                {"type": "thinking", "thinking": "hm"}, {"type": "text", "text": "Looking."},
                {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "df -h\nexit"}}]}}),
            json!({"type": "message", "id": "3", "parentId": "2", "message": {"role": "toolResult", "toolCallId": "c1", "content": [{"type": "text", "text": "90% used"}]}}),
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
        assert_eq!(
            said,
            vec![
                Said::You {
                    text: "check the disk".into(),
                    images: 1
                },
                Said::Reply("Looking.".into()),
                Said::Tools(vec![
                    Call {
                        id: "c1".into(),
                        name: "bash".into(),
                        said: "df -h".into(),
                        input: "df -h\nexit".into(),
                        result: Some("90% used".into()),
                        ..Call::default()
                    },
                    Call {
                        id: "c2".into(),
                        name: "read".into(),
                        said: "/etc/fstab".into(),
                        input: "/etc/fstab".into(),
                        result: Some("denied".into()),
                        error: true,
                        ..Call::default()
                    },
                ]),
                Said::Reply("**90%** used.".into()),
            ]
        );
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
        assert_eq!(
            said,
            vec![
                Said::You {
                    text: "again".into(),
                    images: 0
                },
                Said::Compacted,
                Said::Stopped
            ]
        );
        t.take(&read(&[json!({"type": "message", "id": "f", "parentId": "a", "message": {"role": "assistant", "stopReason": "error", "errorMessage": "502", "content": []}})], 15));
        let said: Vec<Said> = t.lines().into_iter().map(|l| l.said).collect();
        assert_eq!(
            said,
            vec![
                Said::You {
                    text: "first".into(),
                    images: 0
                },
                Said::Failed("502".into())
            ]
        );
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
            v.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            v
        };
        let lines = [
            json!({"type": "mode", "mode": "default", "sessionId": "s1"}),
            json!({"type": "api-request", "sessionId": "s1", "id": "r1", "params": {}}),
            with(
                base("1", None),
                json!({"type": "system", "subtype": "informational", "content": "hello"}),
            ),
            with(
                base("2", Some("1")),
                json!({"type": "user", "message": {"role": "user", "content": "check the disk"}}),
            ),
            with(
                base("3", Some("2")),
                json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": "<system-reminder>x</system-reminder>"}}),
            ),
            with(
                base("4", Some("3")),
                json!({"type": "assistant", "message": {"role": "assistant", "stop_reason": "tool_use", "content": [{"type": "thinking", "thinking": "hm"}]}}),
            ),
            with(
                base("5", Some("4")),
                json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": "Looking."}]}}),
            ),
            with(
                base("6", Some("5")),
                json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "tu1", "name": "Bash", "input": {"command": "df -h", "description": "Disk use"}}]}}),
            ),
            with(
                base("7", Some("6")),
                json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "tu2", "name": "Edit", "input": {"file_path": "/etc/x", "old_string": "a", "new_string": "b"}}]}}),
            ),
            // A subagent's, beside the chain.
            with(
                base("s1", Some("7")),
                json!({"type": "assistant", "isSidechain": true, "message": {"role": "assistant", "content": [{"type": "text", "text": "subagent"}]}}),
            ),
            with(
                base("8", Some("7")),
                json!({"type": "user", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "tu1", "content": "90% used", "is_error": false},
                {"type": "tool_result", "tool_use_id": "tu2", "content": [{"type": "text", "text": "denied"}], "is_error": true}]}}),
            ),
            with(
                base("9", Some("8")),
                json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": "[Request interrupted by user for tool use]"}]}}),
            ),
            with(
                base("10", Some("9")),
                json!({"type": "user", "message": {"role": "user", "content": "<command-name>/compact</command-name>\n<command-message>compact</command-message>\n<command-args>keep it short</command-args>"}}),
            ),
            with(
                base("11", Some("10")),
                json!({"type": "user", "message": {"role": "user", "content": "<local-command-stdout>done</local-command-stdout>"}}),
            ),
            // Compacted: the chain starts again, its place kept.
            with(
                base("12", None),
                json!({"type": "system", "subtype": "compact_boundary", "logicalParentUuid": "11", "content": "Conversation compacted"}),
            ),
            with(
                base("13", Some("12")),
                json!({"type": "user", "isCompactSummary": true, "message": {"role": "user", "content": "This session is being continued…"}}),
            ),
            with(
                base("14", Some("13")),
                json!({"type": "user", "message": {"role": "user", "content": "<hc from=\"t3 ops\">\nall green\n</hc>"}}),
            ),
            with(
                base("15", Some("14")),
                json!({"type": "assistant", "isApiErrorMessage": true, "message": {"role": "assistant", "content": [{"type": "text", "text": "API Error: 529"}]}}),
            ),
            json!({"type": "last-prompt", "lastPrompt": "x", "leafUuid": "15", "sessionId": "s1"}),
        ];
        let mut t = Transcript::new(Harness::Claude);
        t.take(&read(&lines, 1));
        assert_eq!(
            said(&t),
            vec![
                Said::You {
                    text: "check the disk".into(),
                    images: 0
                },
                Said::Reply("Looking.".into()),
                Said::Tools(vec![
                    Call {
                        id: "tu1".into(),
                        name: "bash".into(),
                        said: "df -h".into(),
                        input: "df -h".into(),
                        result: Some("90% used".into()),
                        ..Call::default()
                    },
                    Call {
                        id: "tu2".into(),
                        name: "edit".into(),
                        said: "/etc/x".into(),
                        input: "/etc/x\n\n- a\n+ b".into(),
                        diff: true,
                        result: Some("denied".into()),
                        error: true
                    },
                ]),
                Said::Stopped,
                Said::You {
                    text: "/compact keep it short".into(),
                    images: 0
                },
                Said::Compacted,
                Said::Told {
                    from: Some("t3 ops".into()),
                    text: "all green".into()
                },
                Said::Failed("API Error: 529".into()),
            ]
        );
    }

    /// Shaped as codex 0.172 writes them (seen in real sessions; the
    /// words made up).
    #[test]
    fn a_codex_session_is_its_lines_in_order_without_what_codex_adds() {
        let item = |payload: Value| json!({"timestamp": "2026-11-28T10:00:00.000Z", "type": "response_item", "payload": payload});
        let text = |role: &str, kind: &str, words: &str| {
            item(
                json!({"type": "message", "role": role, "content": [{"type": kind, "text": words}]}),
            )
        };
        let lines = [
            json!({"type": "session_meta", "payload": {"id": "c1", "cwd": "/work/nova"}}),
            text("developer", "input_text", "<permissions instructions>…"),
            text(
                "user",
                "input_text",
                "# AGENTS.md instructions for /work/nova\n…",
            ),
            text(
                "user",
                "input_text",
                "<environment_context>\n  <cwd>/work/nova</cwd>\n</environment_context>",
            ),
            json!({"type": "turn_context", "payload": {"cwd": "/work/nova"}}),
            json!({"type": "event_msg", "payload": {"type": "task_started"}}),
            item(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "check the disk"}, {"type": "input_image", "image_url": "data:"}]}),
            ),
            item(json!({"type": "reasoning", "summary": [], "encrypted_content": "x"})),
            text("assistant", "output_text", "Looking."),
            item(
                json!({"type": "custom_tool_call", "call_id": "k1", "name": "exec", "input": "text(await tools.exec_command({cmd:\"df -h\",max_output_tokens:4000}));\n"}),
            ),
            item(
                json!({"type": "custom_tool_call_output", "call_id": "k1", "output": [
                {"type": "input_text", "text": "Script completed\nWall time 0.1 seconds\nOutput:\n"},
                {"type": "input_text", "text": "{\"chunk_id\":\"a1\",\"exit_code\":1,\"output\":\"90% used\"}"}]}),
            ),
            item(
                json!({"type": "function_call", "call_id": "k2", "name": "shell", "arguments": "{\"command\":[\"bash\",\"-lc\",\"ls /tmp/example\"]}"}),
            ),
            item(json!({"type": "function_call_output", "call_id": "k2", "output": "a\nb"})),
            item(
                json!({"type": "custom_tool_call", "call_id": "k3", "name": "apply_patch", "input": "*** Begin Patch\n*** Update File: notes.md\n@@\n-a\n+b\n*** End Patch"}),
            ),
            text("assistant", "output_text", "**90%** used."),
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": {}}}),
            json!({"type": "event_msg", "payload": {"type": "task_complete", "last_agent_message": "x"}}),
            text(
                "user",
                "input_text",
                "<hc from=\"t3 ops\">\nall green\n</hc>",
            ),
            json!({"type": "event_msg", "payload": {"type": "turn_aborted", "reason": "interrupted"}}),
            json!({"type": "compacted", "payload": {"message": ""}}),
            json!({"type": "event_msg", "payload": {"type": "error", "message": "stream disconnected"}}),
        ];
        let mut t = Transcript::new(Harness::Codex);
        t.take(&read(&lines, 1));
        let patch = "*** Begin Patch\n*** Update File: notes.md\n@@\n-a\n+b\n*** End Patch";
        assert_eq!(
            said(&t),
            vec![
                Said::You {
                    text: "check the disk".into(),
                    images: 1
                },
                Said::Reply("Looking.".into()),
                Said::Tools(vec![
                    Call {
                        id: "k1".into(),
                        name: "bash".into(),
                        said: "df -h".into(),
                        input: "df -h".into(),
                        result: Some("90% used".into()),
                        error: true,
                        ..Call::default()
                    },
                    Call {
                        id: "k2".into(),
                        name: "bash".into(),
                        said: "ls /tmp/example".into(),
                        input: "ls /tmp/example".into(),
                        result: Some("a\nb".into()),
                        ..Call::default()
                    },
                    Call {
                        id: "k3".into(),
                        name: "patch".into(),
                        said: "notes.md".into(),
                        input: patch.into(),
                        ..Call::default()
                    },
                ]),
                Said::Reply("**90%** used.".into()),
                Said::Told {
                    from: Some("t3 ops".into()),
                    text: "all green".into()
                },
                Said::Stopped,
                Said::Compacted,
                Said::Failed("stream disconnected".into()),
            ]
        );
    }

    #[test]
    fn a_harness_is_known_by_its_program_and_its_label_names_its_session() {
        assert_eq!(Harness::of("claude-code"), Some(Harness::Claude));
        assert_eq!(Harness::of("codex"), Some(Harness::Codex));
        assert_eq!(Harness::of("shell"), None);
        assert_eq!(Harness::Codex.id_in("codex:id:01a1-c9"), Some("01a1-c9"));
        assert_eq!(Harness::Codex.id_in("pi:id:01a1"), None);
        assert_eq!(Harness::Claude.id_in("claude:id:../x"), None);
        // A bot's session from its ledger, as its label would name it.
        assert_eq!(
            Harness::Codex.id_in(&Harness::Codex.labelled("01a1-c9")),
            Some("01a1-c9")
        );
        assert_eq!(claude_folder("/work/my.nova_1"), "-work-my-nova-1");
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
        let said: Vec<String> = t
            .lines()
            .into_iter()
            .map(|l| match l.said {
                Said::You { text, .. } => text,
                _ => String::new(),
            })
            .collect();
        assert_eq!(said, ["one", "two", "three"]);
        assert_eq!(t.lines()[0].at, 1_793_901_574_063);
    }

    #[test]
    fn an_edit_is_given_as_the_lines_it_took_out_and_put_in() {
        let (input, diff) = input(
            "edit",
            &json!({"path": "a.md", "edits": [{"oldText": "x\ny", "newText": "z"}]}),
        );
        assert!(diff);
        assert_eq!(input, "a.md\n\n- x\n- y\n+ z");
        assert_eq!(
            input_of("bash", json!({"command": "ls\npwd", "timeout": 5})),
            "ls\npwd"
        );
        assert_eq!(epoch_ms("1970-01-02T00:00:01.5Z"), Some(86_401_500));
    }

    fn input_of(name: &str, args: Value) -> String {
        input(name, &args).0
    }

    #[test]
    fn what_hc_brought_is_told_apart_from_the_person_s_words() {
        assert_eq!(
            told(r#"<hc from="t32 ivy">我是 ivy</hc>"#),
            Some((Some("t32 ivy".into()), "我是 ivy".into()))
        );
        assert_eq!(
            told("<hc from=\"t1q\" reach=\"hc send t1q when done\">go\nnow</hc>"),
            Some((Some("t1q".into()), "go\nnow".into()))
        );
        assert_eq!(
            told("<hc>t2r ops exited (exit 0). Read: hc read t2r</hc>"),
            Some((None, "t2r ops exited (exit 0). Read: hc read t2r".into()))
        );
        // Not one: words of the person that only mention it.
        assert_eq!(told("what does <hc> mean?"), None);
        assert_eq!(told("<hcx>a</hcx>"), None);
    }

    #[test]
    fn pi_s_status_line_says_its_context_model_and_thinking() {
        let screen = "  hi\n────\n\n────\n~/workspace/nova (main)\n↑230 ↓75k R11M W2.2M CH99.8% $21.260 45.8%/400k (auto)   remote-magpie/claude/claude-opus-5-5 • medium\n";
        assert_eq!(
            footer(screen),
            Some(Footer {
                used: Some(45.8),
                window: "400k".into(),
                model: "claude-opus-5-5".into(),
                thinking: Some("medium".into())
            })
        );
        let fresh = "~/x\n?/1.0M   gpt-6-sol\n";
        assert_eq!(
            footer(fresh),
            Some(Footer {
                used: None,
                window: "1.0M".into(),
                model: "gpt-6-sol".into(),
                thinking: None
            })
        );
        assert_eq!(footer("$ ls\nREADME.md\n"), None);
        // Too narrow for it (a terminal fitted to a phone): cut short after
        // two spaces, the model not known; the context still is.
        let cut = "~/x\n↑76 ↓9.0k R1.2M W352k CH0.0% $2.191 14.1%/400k (auto)  remot\n";
        assert_eq!(
            footer(cut),
            Some(Footer {
                used: Some(14.1),
                window: "400k".into(),
                model: String::new(),
                thinking: None
            })
        );
    }

    #[test]
    fn pi_s_turn_going_on_is_the_last_lines_above_its_field() {
        // As a working Pi's screen is (its field's top the Working rule).
        let screen = "\n you\n\n Let me look at the logs first.\n\n $ tail -3 /tmp/example/log\n\n one\n two\n\n Elapsed 1.2s\n\n\n── ⠼ Working ──────────\n\n──────────────────────\n~/workspace/nova (main)\n↑2.6k ↓1.1M 12.0%/400k (auto)\n";
        assert_eq!(
            going(screen, 8),
            [
                " Let me look at the logs first.",
                "",
                " $ tail -3 /tmp/example/log",
                "",
                " one",
                " two",
                "",
                " Elapsed 1.2s"
            ]
        );
        assert_eq!(going(screen, 3), [" two", "", " Elapsed 1.2s"]);
        // A draft in the field: still above it.
        let draft = " Thinking it over\n──────\n half a message\n──────\n~/x\n";
        assert_eq!(going(draft, 8), [" Thinking it over"]);
        // No field: nothing.
        assert!(going("$ ls\nREADME.md\n", 8).is_empty());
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
        assert_eq!(
            said,
            vec![
                Said::You {
                    text: "hi".into(),
                    images: 0
                },
                Said::Changed(Change::Name("探针".into())),
                Said::Changed(Change::Thinking("low".into())),
                Said::Changed(Change::Model("gpt-6".into())),
            ]
        );
    }

    #[test]
    fn pi_s_tree_and_field_are_read_off_its_screen() {
        // As Pi 1.5 drew them: its tree, only the person's messages.
        let rule = "─".repeat(40);
        let open = format!(
            "  Type to search:\n{rule}\n  • user: alpha one\n  ├⊟ • user: beta two\n› │     • user: gamma three\n  └─ user: beta two\n  (3/4) [user]\n{rule}\n/tmp/p\n0.0%/400k (auto)      (magpie) claude-opus-5-5 • high\n"
        );
        assert_eq!(tree(&open), Some("[user]"));
        assert_eq!(counted("  (6/8)"), Some(""));
        assert_eq!(counted("(magpie) x"), None);
        assert_eq!(tree("(magpie) x\n 0.0%/400k (auto)\n"), None);
        // Words of the conversation shaped like its count, over the field:
        // not the tree (no search above, or no rule under).
        assert_eq!(
            tree(&format!(" done (1/2)\n (1/2)\n{rule}\n\n{rule}\n")),
            None
        );
        assert_eq!(
            tree(&format!(
                "  Type to search:\n{rule}\n› • user: a\n  (1/1)\n\n{rule}\n"
            )),
            Some("")
        );
        assert_eq!(
            tree(&format!(
                " Type to search the docs\n (1/2)\n reply\n{rule}\n\n{rule}\n"
            )),
            None
        );
        let row = chosen(&open).unwrap();
        assert_eq!(row, "› │     • user: gamma three");
        assert!(is(row, "gamma\nthree"));
        assert!(!is(row, "gamma"));
        assert!(is(
            "› ├⊟ • user: a long message cut wh…",
            "a long message cut where the screen ends"
        ));
        assert!(
            !is("› └─ user: beta two", "beta two"),
            "not on the branch shown"
        );
        // Gone back: the message in its field, between the last two rules.
        let back = format!(
            " alpha one\n reply one\n Navigated to selected point\n{rule}\nbeta two\n{rule}\n/tmp/p\n"
        );
        assert_eq!(editor(&back).as_deref(), Some("beta two"));
        assert!(starts(&editor(&back).unwrap(), "beta two"));
        // A field wraps where it must: Chinese anywhere.
        assert!(starts("把这个改成\n中文的", "把这个改成中文的说明"));
        assert!(!starts("把这个改成中文的说明吧", "把这个改成中文的说明"));
        assert_eq!(editor(&format!("{rule}\n\n{rule}\n")).as_deref(), Some(""));
    }

    #[test]
    fn pi_keeps_a_folder_s_sessions_under_its_path_with_dashes() {
        assert_eq!(
            folder("/Users/me/workspace/nova"),
            "--Users-me-workspace-nova--"
        );
        assert_eq!(folder("/Users/me/.config/x"), "--Users-me-.config-x--");
        assert_eq!(
            given("web_search", &json!({"queries": ["a b", "c"]})),
            "a b"
        );
        assert_eq!(given("mystery", &json!({"n": 1, "what": "this"})), "this");
    }
}
