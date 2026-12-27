//! A kept agy bot goes on with its conversation (ADR 0031). agy's history
//! (`~/.gemini/antigravity-cli/history.jsonl`) says which folder a
//! conversation was in, not whose it is; so each folder agy runs in
//! through Yonder has one file, `run/agy-<hash>.json`, saying who took it
//! last and which starts of agy there may still run, read and written
//! whole under its lock.
//!
//! A bot takes a folder with every conversation id the history has then:
//! it goes on only with one not among them, so whatever was there before
//! (another's, or nobody knows whose) is never its own. Another starting
//! agy there takes the folder from it; taken again, the bot's own from
//! before are among the ids too. Nothing else is kept: no list of what
//! to skip, no second file to keep in step.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::bot::{self, Kind};
use crate::exec::{self, Lock};
use crate::hc::Holder;
use crate::seat::Start;

/// agy's history, under the user's home: a line a prompt, with the folder
/// (`workspace`, as it resolves) and the conversation it went to (agy
/// 1.5.22, its interactive mode only).
pub const HISTORY: &str = ".gemini/antigravity-cli/history.jsonl";

/// A bot started again in the conversation it was started in less than
/// this ago starts afresh: that conversation fails at once.
pub const RESUME_PATIENCE: i64 = 300;

/// agy's history, as much as Yonder reads of it: folder and conversation,
/// oldest first, and every conversation id in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    lines: Vec<(String, String)>,
    ids: BTreeSet<String>,
}

/// A line of agy's history, as much as is read of it.
#[derive(Deserialize)]
struct Entry {
    workspace: Option<String>,
    #[serde(rename = "conversationId")]
    conversation: Option<String>,
}

/// Why agy's history is not read: no bot goes on, nor takes a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// Not there, or empty: agy not used yet, or it is gone a while.
    Missing,
    Unreadable(String),
    /// Its last line not ended: agy is writing it.
    Writing,
    /// Line `n` (from 1) not as agy writes one.
    BadLine(usize),
}

impl Unread {
    /// Whether it stays so till the owner fixes the file (`yonder bot
    /// check` says so).
    pub fn stays(&self) -> bool {
        matches!(self, Unread::Unreadable(_) | Unread::BadLine(_))
    }
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unread::Missing => write!(f, "agy's history is not there, or empty"),
            Unread::Unreadable(e) => write!(f, "agy's history cannot be read ({e})"),
            Unread::Writing => write!(f, "agy's history is being written"),
            Unread::BadLine(n) => write!(f, "agy's history line {n} is not as agy writes it"),
        }
    }
}

impl History {
    /// agy's history, read whole or not at all. agy only appends to it
    /// (`agy conversations clean` and `compact` leave it as it is: agy
    /// 1.5.29, 2026-12-13), so a last line not ended is being written; any
    /// other line not as agy writes one (JSON, its conversation id of
    /// letters, digits and `-`: it goes into an argv) is not read past,
    /// as an id may be in it.
    pub fn parse(text: &str) -> Result<History, Unread> {
        if text.is_empty() {
            return Err(Unread::Missing);
        }
        if !text.ends_with('\n') {
            return Err(Unread::Writing);
        }
        let mut h = History::default();
        for (i, line) in text.lines().enumerate() {
            let entry: Entry = serde_json::from_str(line).map_err(|_| Unread::BadLine(i + 1))?;
            let Some(id) = entry.conversation else { continue };
            if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(Unread::BadLine(i + 1));
            }
            if let Some(folder) = entry.workspace {
                h.lines.push((folder, id.clone()));
            }
            h.ids.insert(id);
        }
        Ok(h)
    }

    /// The history in the user's home.
    pub fn read(user_home: &Path) -> Result<History, Unread> {
        match std::fs::read_to_string(user_home.join(HISTORY)) {
            Ok(text) => History::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Unread::Missing),
            Err(e) => Err(Unread::Unreadable(e.to_string())),
        }
    }

    /// Every conversation in it, whichever folder.
    pub fn ids(&self) -> BTreeSet<String> {
        self.ids.clone()
    }

    /// The conversation last talked in in `folder` (as it resolves).
    pub fn last_in(&self, folder: &Path) -> Option<&str> {
        self.lines.iter().rev().find(|(w, _)| Path::new(w) == folder).map(|(_, id)| id.as_str())
    }
}

/// A bot or worker, as a folder's file has it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Agent {
    pub kind: Kind,
    pub name: String,
}

impl Agent {
    /// The label its terminal has while it runs there.
    pub fn label(&self) -> String {
        self.kind.label(&self.name)
    }
}

impl std::fmt::Display for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.kind.word(), self.name)
    }
}

/// A start of agy in a folder: where and when, who, and an id of its own
/// (`Run::new_id`), no other start's though in the same terminal, as the
/// same one, that second.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    #[serde(flatten)]
    pub start: Start,
    pub agent: Agent,
    pub id: String,
}

impl Run {
    /// An id for a start: its process and the clock, to the nanosecond.
    pub fn new_id() -> String {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        format!("{}-{nanos}", std::process::id())
    }

    /// Whether it may still run agy, as `holders` (the live terminals
    /// labelled as it was: `hc::HcBots::holders`) said at `now`
    /// (`Start::runs_in`).
    pub fn may_run(&self, holders: &[Holder], now: i64) -> bool {
        holders.iter().any(|h| self.start.runs_in(h, now))
    }
}

/// Who took a folder last.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "lowercase")]
pub enum Owner {
    /// Nobody, or whose its last conversation is is not known.
    #[default]
    Unknown,
    Worker { name: String },
    /// A bot, its own every conversation there not `before` (what agy's
    /// history had when it took the folder); `tried`, the one it last
    /// started in, and when.
    Bot { name: String, before: BTreeSet<String>, tried: Option<Tried> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tried {
    pub id: String,
    pub at: i64,
}

impl Owner {
    fn is_bot(&self, me: &str) -> bool {
        matches!(self, Owner::Bot { name, .. } if name == me)
    }
}

/// A folder's file: written one time more (`time`) at each start of agy
/// there, who took it last, and the starts there that may still run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub time: u64,
    pub owner: Owner,
    pub runs: Vec<Run>,
}

/// Whether a bot goes on with its last conversation when started again:
/// one in agy the owner talks to (kept, or `linked` to a chat).
pub fn goes_on(def: &yonder_model::BotDef, linked: bool) -> bool {
    crate::exec::program(&def.harness) == "agy" && (def.keep || linked)
}

/// Where folder `folder`'s file is (`folder` as it resolves), in `run`.
pub fn state_path(run: &Path, folder: &Path) -> PathBuf {
    use sha2::{Digest, Sha256};
    use std::os::unix::ffi::OsStrExt;
    let hash = Sha256::digest(folder.as_os_str().as_bytes());
    let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    run.join(format!("agy-{hex}.json"))
}

/// The file at `path`: none if it is not there; one not read, or not
/// read whole, is an error, never taken for none.
pub fn read_state(path: &Path) -> std::io::Result<State> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e),
    }
}

fn write_state(path: &Path, state: &State) -> std::io::Result<()> {
    if *state == State::default() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    exec::write_whole(path, &serde_json::to_string_pretty(state).map_err(std::io::Error::other)?)
}

fn lock_path(path: &Path) -> PathBuf {
    path.with_extension("lock")
}

/// A folder's file, its lock held till it is written.
pub struct Folder {
    path: PathBuf,
    state: State,
    _held: Lock,
}

/// What one start wrote: the folder's file as it was before, and which
/// time and run were its.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub before: State,
    pub time: u64,
    pub run: String,
}

impl Folder {
    /// The file at `path`, locked; None if another held its lock all of
    /// `patience`.
    pub fn take(path: &Path, patience: std::time::Duration) -> std::io::Result<Option<Folder>> {
        let Some(held) = Lock::take(&lock_path(path), patience)? else { return Ok(None) };
        Ok(Some(Folder { path: path.to_owned(), state: read_state(path)?, _held: held }))
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// `owner` written, one time more, with `running` and this start `me`
    /// (what ran in its terminal before is gone). The lock let go.
    pub fn write(self, owner: Owner, running: Vec<Run>, me: Run) -> std::io::Result<Change> {
        let mut runs: Vec<Run> = running.into_iter().filter(|r| r.start.terminal != me.start.terminal).collect();
        let run = me.id.clone();
        runs.push(me);
        let time = self.state.time + 1;
        write_state(&self.path, &State { time, owner, runs })?;
        Ok(Change { path: self.path, before: self.state, time, run })
    }
}

/// `change` undone, its start not having become agy: its run taken out;
/// the folder as it was before if nothing wrote it since (that time
/// still), whether it was. Its lock held all of `patience` is an error.
pub fn undo(change: &Change, patience: std::time::Duration) -> std::io::Result<bool> {
    let held = || std::io::Error::other(format!("{}: held by another start", change.path.display()));
    let _held = Lock::take(&lock_path(&change.path), patience)?.ok_or_else(held)?;
    let now = read_state(&change.path)?;
    let still: Vec<Run> = now.runs.iter().filter(|r| r.id != change.run).cloned().collect();
    let undone = now.time == change.time;
    let state = match undone {
        true => State { runs: change.before.runs.iter().filter(|r| still.contains(r)).cloned().collect(), ..change.before.clone() },
        false => State { runs: still, ..now },
    };
    write_state(&change.path, &state)?;
    Ok(undone)
}

/// What hc said of a label, and when (secs) it was asked: its live
/// terminals, or why that is not known.
#[derive(Clone, Debug)]
pub struct Said {
    pub at: i64,
    pub holders: Result<Vec<Holder>, String>,
}

/// What hc said of each label.
pub type Asked = BTreeMap<String, Said>;

/// Of the starts a folder's file lists (`runs`, under its lock), those
/// that may still run, and why that is not known of some, if so. None in
/// `terminal` (a start runs in it now). What hc said (`asked`, before the
/// lock) holds only for the starts in `seen` (the file then), as of when
/// it said it; a start written since runs.
pub fn still_running(runs: &[Run], seen: &[Run], asked: &Asked, terminal: &str) -> (Vec<Run>, Option<String>) {
    let (mut running, mut unsure) = (Vec::new(), None);
    for r in runs.iter().filter(|r| r.start.terminal != terminal) {
        match asked.get(&r.agent.label()).filter(|_| seen.contains(r)) {
            Some(Said { at, holders: Ok(holders) }) if !r.may_run(holders, *at) => {}
            Some(Said { holders: Err(e), .. }) => {
                unsure.get_or_insert(e.clone());
                running.push(r.clone());
            }
            _ => running.push(r.clone()),
        }
    }
    (running, unsure)
}

/// Whether `folder` (as it resolves) is bot `me`'s alone: it has a cwd,
/// each other bot or worker running agy (only agy writes agy's history)
/// has a cwd of its own and another (as given and resolved), and no start
/// of agy there by another may still run (`running`; not known,
/// `unsure`). Why not, if not. `user_home` is for a cwd under `~`.
pub fn alone(home: &Path, user_home: Option<&std::ffi::OsString>, me: &Agent, cwd: Option<&Path>, running: &[Run], unsure: Option<&str>) -> Result<(), String> {
    let cwd = cwd.ok_or("no cwd of its own")?;
    let mut others = Vec::new();
    for kind in Kind::ALL {
        let all = bot::list_in(home, kind).map_err(|e| format!("whose its cwd is too is not known ({e})"))?;
        for o in all.iter().filter(|o| (o.kind, &o.name) != (me.kind, &me.name)) {
            let def = o.def.as_ref().ok_or_else(|| format!("the {} {} is not read whole: whether it runs agy in its cwd is not known", o.kind.word(), o.name))?;
            if exec::program(&def.harness) != "agy" {
                continue;
            }
            match exec::cwd(def, user_home) {
                Ok(Some(theirs)) => others.push(theirs),
                _ => return Err(format!("the {} {} runs agy without a cwd of its own, maybe in this one", o.kind.word(), o.name)),
            }
        }
    }
    if !alone_in(cwd, &others) {
        return Err(format!("its cwd {} is another's too", cwd.display()));
    }
    if let Some(e) = unsure {
        return Err(format!("whether agy still runs there is not known ({e})"));
    }
    let others: Vec<String> = running.iter().filter(|r| r.agent != *me).map(|r| format!("{} in {}", r.agent, r.start.terminal)).collect();
    match others.is_empty() {
        true => Ok(()),
        false => Err(format!("agy still runs there as {}", others.join(", "))),
    }
}

/// Whether `cwd` is none of `others`, as given or as resolved.
fn alone_in(cwd: &Path, others: &[PathBuf]) -> bool {
    let real = cwd.canonicalize().ok();
    !others.iter().any(|o| o == cwd || (real.is_some() && o.canonicalize().ok() == real))
}

/// Who starts agy in a folder.
pub enum Starter {
    Worker(String),
    /// A bot; `goes_on` for one the owner talks to (kept, or linked).
    Bot { name: String, goes_on: Option<GoingOn> },
}

/// What a bot going on with its conversation goes by: whether the folder
/// is its alone (`alone`), and agy's history.
pub struct GoingOn {
    pub alone: Result<(), String>,
    pub history: Result<History, Unread>,
}

/// Who the folder is written to be, the conversation agy goes on with,
/// and why a bot that goes on does not, if it does not.
#[derive(Debug, PartialEq, Eq)]
pub struct Decision {
    pub owner: Owner,
    pub resume: Option<String>,
    pub afresh: Option<String>,
}

/// What a start in `folder` (as it resolves), at `now`, does with it,
/// `owner` having taken it last:
///
/// - a worker takes it;
/// - a bot that does not go on keeps it if it is its own, else leaves it
///   nobody's: it is about to talk there;
/// - a bot that goes on, the folder not its alone: nobody's;
/// - the folder its own: it goes on with its last conversation there, if
///   that is not from before it took it, and it was not started in that
///   one under [`RESUME_PATIENCE`] ago (that one fails at once: agy
///   exits so on a conversation `agy conversations clean` took away);
///   when it was, or agy's history is not read, `tried` stays as it was;
/// - another's, or nobody's: it takes it, with every id agy's history has
///   now; that not read, nobody's.
pub fn decide(owner: &Owner, starter: &Starter, folder: &Path, now: i64) -> Decision {
    let quiet = |owner: Owner| Decision { owner, resume: None, afresh: None };
    let afresh = |owner: Owner, why: String| Decision { owner, resume: None, afresh: Some(why) };
    let (me, going) = match starter {
        Starter::Worker(name) => return quiet(Owner::Worker { name: name.clone() }),
        Starter::Bot { name, goes_on: None } if owner.is_bot(name) => return quiet(owner.clone()),
        Starter::Bot { goes_on: None, .. } => return quiet(Owner::Unknown),
        Starter::Bot { name, goes_on: Some(going) } => (name, going),
    };
    if let Err(why) = &going.alone {
        return afresh(Owner::Unknown, why.clone());
    }
    match (owner, &going.history) {
        (Owner::Bot { name, before, tried }, Ok(history)) if name == me => {
            let Some(last) = history.last_in(folder).filter(|id| !before.contains(*id)) else { return quiet(owner.clone()) };
            if tried.as_ref().is_some_and(|t| t.id == last && now - t.at < RESUME_PATIENCE) {
                return afresh(owner.clone(), format!("{last} was started in under {RESUME_PATIENCE} s ago"));
            }
            let tried = Some(Tried { id: last.to_owned(), at: now });
            Decision { owner: Owner::Bot { name: name.clone(), before: before.clone(), tried }, resume: Some(last.to_owned()), afresh: None }
        }
        (_, Err(why)) if owner.is_bot(me) => afresh(owner.clone(), why.to_string()),
        (_, Ok(history)) => {
            let owner = Owner::Bot { name: me.clone(), before: history.ids(), tried: None };
            afresh(owner, "the folder was not its own: it takes it, with what agy had there till now".into())
        }
        (_, Err(why)) => afresh(Owner::Unknown, format!("the folder is not its own, and {why}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seat::START_GRACE;

    fn bot(name: &str) -> Agent {
        Agent { kind: Kind::Bot, name: name.into() }
    }

    fn run(terminal: &str, agent: Agent, at: i64) -> Run {
        Run { start: Start { terminal: terminal.into(), at }, agent, id: format!("{terminal}-{at}") }
    }

    fn history(lines: &[(&str, &str)]) -> History {
        let lines: Vec<(String, String)> = lines.iter().map(|(w, id)| (w.to_string(), id.to_string())).collect();
        History { ids: lines.iter().map(|(_, id)| id.clone()).collect(), lines }
    }

    const WORK: &str = "/tmp/example/work";

    /// The last conversation in a folder, and every id in it; nothing
    /// while agy writes it, or with a line not as agy writes one.
    #[test]
    fn agy_s_history_is_read_whole_or_not_at_all() {
        let lines = [
            r#"{"display":"a","workspace":"/tmp/example/work","conversationId":"c-0"}"#,
            r#"{"display":"a","workspace":"/tmp/example/work","conversationId":"c-1"}"#,
            r#"{"display":"b","workspace":"/tmp/example/other","conversationId":"c-2"}"#,
            r#"{"display":"e","conversationId":"c-4"}"#,
            r#"{"display":"/quit","workspace":"/tmp/example/work","type":"slash_command"}"#,
        ];
        let text = lines.map(|l| format!("{l}\n")).concat();
        let h = History::parse(&text).unwrap();
        assert_eq!(h.last_in(Path::new(WORK)), Some("c-1"));
        assert_eq!(h.last_in(Path::new("/tmp/example/ops")), None);
        assert_eq!(h.ids(), ["c-0", "c-1", "c-2", "c-4"].map(String::from).into());
        assert_eq!(History::parse(""), Err(Unread::Missing));
        assert_eq!(History::parse(&text[..text.len() - 1]), Err(Unread::Writing));
        let cut = r#"{"workspace":"/tmp/exa{"display":"d","workspace":"/tmp/example/work","conversationId":"c-3"}"#;
        for bad in ["not json", cut, r#"{"conversationId":"x; rm -rf"}"#, r#"{"conversationId":""}"#, r#"{"conversationId":7}"#, r#"{"workspace":7,"conversationId":"c-5"}"#, "7", ""] {
            assert_eq!(History::parse(&format!("{text}{bad}\n{}\n", lines[0])), Err(Unread::BadLine(6)), "{bad}");
        }
        // Read from the user's home; only what stays so till it is fixed is
        // for the owner to hear of.
        let dir = crate::test_dir("agy-history");
        assert_eq!(History::read(&dir), Err(Unread::Missing));
        std::fs::create_dir_all(dir.join(HISTORY).parent().unwrap()).unwrap();
        std::fs::write(dir.join(HISTORY), "").unwrap();
        assert_eq!(History::read(&dir), Err(Unread::Missing));
        std::fs::remove_file(dir.join(HISTORY)).unwrap();
        std::fs::create_dir(dir.join(HISTORY)).unwrap();
        assert!(History::read(&dir).is_err_and(|e| matches!(e, Unread::Unreadable(_)) && e.stays()));
        std::fs::remove_dir(dir.join(HISTORY)).unwrap();
        std::fs::write(dir.join(HISTORY), &text).unwrap();
        assert_eq!(History::read(&dir), Ok(h));
        std::fs::write(dir.join(HISTORY), format!("{text}not json\n")).unwrap();
        let unread = History::read(&dir).unwrap_err();
        assert!(unread.stays() && !Unread::Writing.stays() && !Unread::Missing.stays());
        assert_eq!(unread.to_string(), "agy's history line 6 is not as agy writes it");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Each way a start can find a folder, and what it does.
    #[test]
    fn a_start_decides_by_who_took_the_folder() {
        let at = |owner: &Owner, starter: Starter| decide(owner, &starter, Path::new(WORK), 1000);
        let on = |alone: Result<(), String>, history: Result<History, Unread>| Starter::Bot { name: "trainer".into(), goes_on: Some(GoingOn { alone, history }) };
        let had = history(&[(WORK, "c-1"), ("/tmp/example/other", "c-2")]);
        let mine = |before: &[&str], tried: Option<Tried>| Owner::Bot { name: "trainer".into(), before: before.iter().map(|s| s.to_string()).collect(), tried };
        let ops = Owner::Worker { name: "ops".into() };

        // Nobody's, or another's: taken, with every id there is; its own
        // from then on.
        for owner in [Owner::Unknown, ops.clone(), Owner::Bot { name: "nova".into(), before: BTreeSet::new(), tried: None }] {
            let d = at(&owner, on(Ok(()), Ok(had.clone())));
            assert_eq!((d.owner, d.resume), (mine(&["c-1", "c-2"], None), None), "{owner:?}");
        }
        // Its own: what came since, not what was there before.
        let since = history(&[(WORK, "c-1"), (WORK, "c-3"), (WORK, "c-1")]);
        assert_eq!(at(&mine(&["c-1", "c-2"], None), on(Ok(()), Ok(since))).resume, None);
        let since = history(&[(WORK, "c-1"), (WORK, "c-3")]);
        let d = at(&mine(&["c-1"], None), on(Ok(()), Ok(since.clone())));
        assert_eq!((d.owner, d.resume.as_deref(), d.afresh), (mine(&["c-1"], Some(Tried { id: "c-3".into(), at: 1000 })), Some("c-3"), None));
        // Started in it under five minutes ago: afresh, as tried then (so
        // till five minutes from then); five minutes ago, or another one
        // since, again.
        let tried = |at| Some(Tried { id: "c-3".into(), at });
        let d = at(&mine(&["c-1"], tried(940)), on(Ok(()), Ok(since.clone())));
        assert_eq!((d.resume, d.owner, d.afresh.is_some()), (None, mine(&["c-1"], tried(940)), true));
        let d = at(&mine(&["c-1"], tried(1000 - RESUME_PATIENCE)), on(Ok(()), Ok(since.clone())));
        assert_eq!((d.resume.as_deref(), d.owner), (Some("c-3"), mine(&["c-1"], tried(1000))));
        let newer = history(&[(WORK, "c-3"), (WORK, "c-5")]);
        assert_eq!(at(&mine(&["c-1"], tried(990)), on(Ok(()), Ok(newer))).resume.as_deref(), Some("c-5"));
        // Nothing since it took it: afresh, quietly, as it was.
        let d = at(&mine(&["c-1"], tried(990)), on(Ok(()), Ok(history(&[(WORK, "c-1")]))));
        assert_eq!(d, Decision { owner: mine(&["c-1"], tried(990)), resume: None, afresh: None });
        // History not read: its own still, as it was, afresh, saying why;
        // not its own: nobody's.
        let d = at(&mine(&["c-1"], tried(990)), on(Ok(()), Err(Unread::BadLine(3))));
        assert_eq!((d.owner, d.resume, d.afresh.as_deref()), (mine(&["c-1"], tried(990)), None, Some("agy's history line 3 is not as agy writes it")));
        let d = at(&ops, on(Ok(()), Err(Unread::Missing)));
        assert_eq!((d.owner, d.afresh.as_deref()), (Owner::Unknown, Some("the folder is not its own, and agy's history is not there, or empty")));
        // Not its alone: nobody's, whoever it was.
        let d = at(&mine(&["c-1"], None), on(Err("shared".into()), Ok(since)));
        assert_eq!((d.owner, d.resume, d.afresh.as_deref()), (Owner::Unknown, None, Some("shared")));
        // A bot that does not go on keeps its own, else leaves it nobody's.
        let quiet = || Starter::Bot { name: "trainer".into(), goes_on: None };
        assert_eq!(at(&mine(&["c-1"], None), quiet()).owner, mine(&["c-1"], None));
        assert_eq!(at(&ops, quiet()).owner, Owner::Unknown);
        // A worker takes it, and never goes on; one named as the bot is not
        // it.
        let d = at(&mine(&["c-1"], None), Starter::Worker("ops".into()));
        assert_eq!((d.owner, d.resume), (ops, None));
        assert_eq!(at(&Owner::Worker { name: "trainer".into() }, quiet()).owner, Owner::Unknown);
    }

    /// A folder is a bot's alone only as far as is known: it has a cwd,
    /// every other bot or worker running agy has one of its own and
    /// another (through a link too), every definition is read whole, and
    /// no other start of agy may run there. Another harness does not count.
    #[test]
    fn a_folder_is_a_bot_s_alone_only_as_far_as_is_known() {
        let home = crate::test_dir("agy-alone");
        let (work, other) = (home.join("work"), home.join("other"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let define = |kind: Kind, name: &str, rest: &str| {
            let dir = home.join(format!("{}s", kind.word())).join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(kind.file()), format!("name = \"{name}\"\ndescription = \"x\"\n{rest}")).unwrap();
        };
        let gone = |kind: Kind, name: &str| std::fs::remove_dir_all(home.join(format!("{}s", kind.word())).join(name)).unwrap();
        let cwd = |p: &Path| format!("cwd = \"{}\"\n", p.display());
        let trainer = bot("trainer");
        let alone = |running: &[Run], unsure: Option<&str>| super::alone(&home, None, &trainer, Some(&work), running, unsure);
        define(Kind::Bot, "trainer", &format!("harness = \"agy\"\n{}", cwd(&work)));
        define(Kind::Bot, "nova", &format!("harness = \"agy\"\n{}", cwd(&other)));
        define(Kind::Worker, "ops", "harness = \"pi\"\n");
        assert_eq!(alone(&[], None), Ok(()));
        assert!(super::alone(&home, None, &trainer, None, &[], None).is_err());
        // An agy worker without a cwd; a bot's in the same folder, through a
        // link; one not read whole.
        define(Kind::Worker, "ops", "harness = \"agy\"\n");
        assert!(alone(&[], None).unwrap_err().contains("worker ops"));
        gone(Kind::Worker, "ops");
        std::os::unix::fs::symlink(&work, home.join("link")).unwrap();
        define(Kind::Bot, "nova", &format!("harness = \"agy\"\n{}", cwd(&home.join("link"))));
        assert!(alone(&[], None).unwrap_err().contains("another's"));
        define(Kind::Bot, "nova", "harness = [\n");
        assert!(alone(&[], None).unwrap_err().contains("bot nova"));
        gone(Kind::Bot, "nova");
        assert_eq!(alone(&[], None), Ok(()));
        // Another's agy still there, or not known if so; its own is not
        // another's.
        let ops = Agent { kind: Kind::Worker, name: "ops".into() };
        assert!(alone(&[run("t6", ops, 1)], None).unwrap_err().contains("worker ops in t6"));
        assert_eq!(alone(&[run("t4", trainer.clone(), 1)], None), Ok(()));
        assert!(alone(&[], Some("hc ls: no")).unwrap_err().contains("hc ls: no"));
        // A cwd not there is none of another's.
        assert!(alone_in(&home.join("gone"), &[other]));
        std::fs::remove_dir_all(home).unwrap();
    }

    /// What hc said before the lock holds for the starts it was asked
    /// about, as of then: one written since runs (though in the same
    /// terminal, as the same one, that second); one at a shell when asked,
    /// inside its grace then, runs though it is later.
    #[test]
    fn what_hc_said_holds_for_what_it_was_asked() {
        let ops = Agent { kind: Kind::Worker, name: "ops".into() };
        let (gone, late, slow) = (run("t6", ops.clone(), 1000), run("t8", ops.clone(), 2000), run("t9", ops.clone(), 1000));
        let again = Run { id: "again".into(), ..gone.clone() };
        let mut asked = Asked::new();
        asked.insert(ops.label(), Said { at: 1295, holders: Ok(vec![Holder { address: "t9".into(), shell: true }]) });
        let runs = [gone.clone(), late.clone(), slow.clone(), again.clone(), run("t5", bot("trainer"), 1)];
        let (running, unsure) = still_running(&runs, &[gone.clone(), slow.clone()], &asked, "t5");
        assert_eq!((running, unsure), (vec![late, slow, again], None));
        asked.insert(ops.label(), Said { at: 1295, holders: Err("hc ls: no".into()) });
        let (running, unsure) = still_running(std::slice::from_ref(&gone), std::slice::from_ref(&gone), &asked, "t5");
        assert_eq!((running, unsure.as_deref()), (vec![gone.clone()], Some("hc ls: no")));
        // Its terminal live: its harness up; at a shell, only in its grace.
        let up = [Holder { address: "t6".into(), shell: false }];
        let shell = [Holder { address: "t6".into(), shell: true }];
        assert!(gone.may_run(&up, 99_999) && gone.may_run(&shell, 1000 + START_GRACE - 1));
        assert!(!gone.may_run(&shell, 1000 + START_GRACE) && !gone.may_run(&[], 1000));
    }

    /// A folder's file is written whole, one time more each start; a start
    /// undone gives it back only if nothing wrote it since, and always
    /// takes its run out. One not read is an error, never none.
    #[test]
    fn a_folder_is_given_back_only_as_it_was_written() {
        let dir = crate::test_dir("agy-folder");
        let path = state_path(&dir, Path::new(WORK));
        assert_eq!(path, state_path(&dir, Path::new(WORK)));
        assert_ne!(path, state_path(&dir, Path::new("/tmp/example/other")));
        let wait = std::time::Duration::from_secs(1);
        let ops = Agent { kind: Kind::Worker, name: "ops".into() };
        let worker = Owner::Worker { name: "ops".into() };
        let take = || Folder::take(&path, wait).unwrap().unwrap();
        let first = take().write(worker.clone(), vec![], run("t1", ops.clone(), 1)).unwrap();
        assert!(undo(&first, wait).unwrap());
        assert!(!path.exists());
        let kept = take().write(worker.clone(), vec![], run("t1", ops.clone(), 1)).unwrap();
        // Two starts, one after the other: the first, failing late, leaves
        // the second's alone but for its own run.
        let running = take().state().runs.clone();
        let a = take().write(Owner::Unknown, running, run("t2", bot("trainer"), 2)).unwrap();
        let running = take().state().runs.clone();
        let b = take().write(worker.clone(), running, run("t3", ops.clone(), 3)).unwrap();
        assert!(!undo(&a, wait).unwrap());
        let now = read_state(&path).unwrap();
        assert_eq!((now.time, now.owner, now.runs.iter().map(|r| r.start.terminal.as_str()).collect::<Vec<_>>()), (3, worker.clone(), vec!["t1", "t3"]));
        // The second, alone: as it was before it, without the first's run.
        assert!(undo(&b, wait).unwrap());
        let now = read_state(&path).unwrap();
        assert_eq!((now.time, now.owner, now.runs.len()), (2, Owner::Unknown, 1));
        assert_eq!(kept.time, 1);
        // Held: it waits, then says so.
        let held = take();
        assert!(Folder::take(&path, std::time::Duration::from_millis(50)).unwrap().is_none());
        assert!(undo(&b, std::time::Duration::from_millis(50)).is_err());
        drop(held);
        std::fs::write(&path, "{").unwrap();
        assert!(Folder::take(&path, wait).is_err() && undo(&b, wait).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
