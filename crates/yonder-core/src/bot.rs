//! Bot definitions: `<home>/bots/<name>/bot.toml`, with the owner's
//! `SOUL.md` beside it and the bot's memory in `memory/` (its own, which
//! it changes itself; `memory/MEMORY.md` the entry point). Reading one never
//! fails: what is wrong with it is a list of problems, so one broken
//! definition never hides the others. Yonder only writes a new bot's
//! files (`create`, each made anew, never over one there); it never
//! changes them after: the bot does. Symbolic links are never followed: `bots/`, a
//! bot's directory or its `bot.toml` that is one is not read.

use std::path::{Path, PathBuf};

use yonder_model::BotDef;

/// The files a bot's directory may hold, in the order they are shown.
pub const FILES: &[&str] = &["bot.toml", "SOUL.md", "memory/MEMORY.md"];

/// The keys `bot.toml` knows; others are warned about and left alone.
const KNOWN: &[&str] = &[
    "name",
    "description",
    "kind",
    "machine",
    "cwd",
    "harness",
    "model",
    "args",
    "memory_id",
    "env",
    "labels",
];

/// The most `labels` a bot may have, and the longest value of one.
pub const MAX_LABELS: usize = 16;
pub const MAX_LABEL_VALUE: usize = 256;

/// Variables a bot's `env` may not name: the system's, and Yonder's own.
const RESERVED_ENV: &[&str] = &[
    "PATH", "HOME", "SHELL", "USER", "LOGNAME", "PWD", "TMPDIR", "TERM", "LANG", "TZ",
];
const RESERVED_ENV_PREFIXES: &[&str] = &["YONDER_", "LC_", "DYLD_", "LD_"];

/// What `bot new` writes in `description`, to be said over.
const PLACEHOLDER: &str = "TODO: ";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "error",
            Level::Warning => "warning",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub level: Level,
    pub message: String,
}

/// A bot's directory as read: its definition if it holds one, what is
/// wrong with it, and which of `FILES` are there.
#[derive(Clone, Debug)]
pub struct Bot {
    /// Its directory's name.
    pub name: String,
    pub dir: PathBuf,
    /// None when an error keeps it from being one.
    pub def: Option<BotDef>,
    /// Its terminal's labels besides Yonder's own (`labels`, each
    /// `key=value`, in bot.toml's order); none while any of them is wrong.
    pub labels: Vec<String>,
    pub problems: Vec<Problem>,
    pub files: Vec<(&'static str, PathBuf)>,
}

impl Bot {
    /// An error keeps it from being used.
    pub fn invalid(&self) -> bool {
        self.def.is_none()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum BotError {
    #[error("{0:?} is not a bot name")]
    BadName(String),
    #[error("bot {0} exists, at {1}")]
    Exists(String, PathBuf),
    #[error("no bot {0}")]
    NotFound(String),
    #[error("{0} is a symbolic link; it is not followed")]
    Link(PathBuf),
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
}

impl BotError {
    /// A word that names the error for scripts; stays the same across versions.
    pub fn code(&self) -> &'static str {
        match self {
            BotError::BadName(_) => "bad_name",
            BotError::Exists(..) => "bot_exists",
            BotError::NotFound(_) => "not_found",
            BotError::Link(_) => "symlink",
            BotError::Io(..) => "home",
        }
    }
}

/// `^[a-z][a-z0-9-]{0,31}$`.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && name.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `^[A-Z_][A-Z0-9_]*$`, and none of the reserved names.
pub fn env_problem(name: &str) -> Option<String> {
    let mut chars = name.chars();
    let well_formed = chars
        .next()
        .is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !well_formed {
        Some(format!(
            "env {name:?} is not a variable name: use A-Z, 0-9 and _, not starting with a digit"
        ))
    } else if RESERVED_ENV.contains(&name)
        || RESERVED_ENV_PREFIXES.iter().any(|p| name.starts_with(p))
    {
        Some(format!(
            "env {name} is the system's or Yonder's own; a bot cannot be given it"
        ))
    } else {
        None
    }
}

/// Whether `path` itself (not what it may point to) is a symbolic link.
fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// The bot in `dir`. A directory or `bot.toml` that is a symbolic link is
/// not read: the bot is invalid.
pub fn load(dir: &Path) -> Bot {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut bot = Bot {
        name,
        dir: dir.into(),
        def: None,
        labels: Vec::new(),
        problems: Vec::new(),
        files: Vec::new(),
    };
    if is_link(dir) {
        bot.problems.push(error(
            "the bot's directory is a symbolic link; it is not read".into(),
        ));
        return bot;
    }
    let regular = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file());
    bot.files = FILES
        .iter()
        .map(|f| (*f, dir.join(f)))
        .filter(|(_, p)| regular(p))
        .collect();
    let path = dir.join("bot.toml");
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bot.problems.push(error("no bot.toml".into()))
        }
        Err(e) => bot.problems.push(error(format!("reading bot.toml: {e}"))),
        Ok(m) if m.file_type().is_symlink() => bot
            .problems
            .push(error("bot.toml is a symbolic link; it is not read".into())),
        Ok(m) if !m.file_type().is_file() => bot.problems.push(error(
            "bot.toml is not a regular file; it is not read".into(),
        )),
        Ok(_) => match std::fs::read_to_string(&path) {
            Ok(text) => (bot.def, bot.labels, bot.problems) = read(&bot.name, &text),
            Err(e) => bot.problems.push(error(format!("reading bot.toml: {e}"))),
        },
    }
    let memory = bot
        .files
        .iter()
        .find(|(f, _)| *f == "memory/MEMORY.md")
        .and_then(|(_, p)| std::fs::metadata(p).ok());
    if let (Some(_), Some(m)) = (&bot.def, memory)
        && m.len() > crate::exec::MEMORY_LIMIT as u64
    {
        let limit = crate::exec::MEMORY_LIMIT / 1024;
        bot.problems.push(warning(format!("memory/MEMORY.md is {} KiB, over {limit} KiB; it is asked to trim it at its next start", m.len().div_ceil(1024))));
    }
    if bot.def.is_some() && regular(&dir.join("MEMORY.md")) {
        bot.problems.push(warning(
            "MEMORY.md beside bot.toml is not read; the bot's memory is memory/MEMORY.md".into(),
        ));
    }
    if bot.def.is_some() {
        let folder = dir.join(crate::exec::MEMORY_DIR);
        let mut files = Vec::new();
        notes(&folder, 4, &mut files);
        files.sort();
        for file in &files {
            let name = file.strip_prefix(dir).unwrap_or(file).display();
            if std::fs::metadata(file).is_ok_and(|m| m.len() > crate::history::FILE_LIMIT) {
                let limit = crate::history::FILE_LIMIT / 1024;
                bot.problems.push(warning(format!(
                    "{name} is over {limit} KiB; it is not committed with the day's history"
                )));
            }
        }
        for file in files
            .iter()
            .filter(|f| f.extension().is_some_and(|x| x == "md"))
        {
            let Ok(text) = std::fs::read_to_string(file) else {
                continue;
            };
            let off = off_form(&folder, &text);
            if let Some((line, what)) = off.first() {
                let name = file.strip_prefix(dir).unwrap_or(file).display();
                let more = if off.len() > 1 {
                    format!(" ({} more lines off the form)", off.len() - 1)
                } else {
                    String::new()
                };
                bot.problems.push(warning(format!(
                    "{name}:{line}: {what}{more}; the manual says how notes are kept"
                )));
            }
        }
    }
    bot
}

/// The files in `dir` and the folders under it, `depth` deep, none
/// through a link.
fn notes(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        let path = e.path();
        if kind.is_dir() && depth > 1 {
            notes(&path, depth - 1, out);
        } else if kind.is_file() {
            out.push(path);
        }
    }
}

/// Where a note in memory folder `folder` is off the form the manual
/// gives (Agent Memory Repo): each line after a heading one entry,
/// `- ... [added: YYYY-MM-DD]` (the index's without), no paragraphs,
/// tables or code blocks, and each `[[link]]` to a file there. Line
/// numbers from 1.
pub fn off_form(folder: &Path, text: &str) -> Vec<(usize, String)> {
    let mut off = Vec::new();
    let mut index = false;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        if line.starts_with('#') {
            index = line.trim_end() == "## Index";
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let what = if line.trim_start().starts_with("```") {
            Some("a code block")
        } else if line.starts_with('|') {
            Some("a table")
        } else if !line.starts_with("- ") {
            Some("not one entry a line")
        } else if !index && !dated(line) {
            Some("an entry without [added: YYYY-MM-DD] at its end")
        } else {
            None
        };
        if let Some(what) = what {
            off.push((n, what.to_string()));
        }
        for link in links(line) {
            let file = if Path::new(link).extension().is_some() {
                link.to_string()
            } else {
                format!("{link}.md")
            };
            if !folder.join(&file).is_file() {
                off.push((n, format!("[[{link}]] is not a file in the memory folder")));
            }
        }
    }
    off.sort_by_key(|(n, _)| *n);
    off
}

/// Whether an entry ends `added: YYYY-MM-DD]`.
fn dated(line: &str) -> bool {
    let Some(rest) = line.trim_end().strip_suffix(']') else {
        return false;
    };
    let date = rest.get(rest.len().saturating_sub(10)..).unwrap_or("");
    let shape = date.len() == 10
        && date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    shape && rest[..rest.len() - 10].ends_with("added: ")
}

/// The `[[links]]` in `line` outside `code`.
fn links(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for (i, part) in line.split('`').enumerate() {
        if i % 2 == 1 {
            continue;
        }
        let mut rest = part;
        while let Some(at) = rest.find("[[") {
            let Some(end) = rest[at + 2..].find("]]") else {
                break;
            };
            out.push(&rest[at + 2..at + 2 + end]);
            rest = &rest[at + 2 + end + 2..];
        }
    }
    out
}

/// Every bot in `bots` (`home::bots_dir`), by name; none if it isn't there.
/// Entries that aren't directories, or start with `.`, are not bots; a
/// symbolic link is listed, as invalid.
pub fn list(bots: &Path) -> Result<Vec<Bot>, BotError> {
    if is_link(bots) {
        return Err(BotError::Link(bots.into()));
    }
    let entries = match std::fs::read_dir(bots) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(BotError::Io(bots.into(), e)),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| BotError::Io(bots.into(), e))?;
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        let kind = entry
            .file_type()
            .map_err(|e| BotError::Io(entry.path(), e))?;
        if !hidden && (kind.is_dir() || kind.is_symlink()) {
            found.push(load(&entry.path()));
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// The bot `name` in `bots`.
pub fn find(bots: &Path, name: &str) -> Result<Bot, BotError> {
    if !valid_name(name) {
        return Err(BotError::BadName(name.into()));
    }
    if is_link(bots) {
        return Err(BotError::Link(bots.into()));
    }
    let dir = bots.join(name);
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() || m.file_type().is_symlink() => Ok(load(&dir)),
        _ => Err(BotError::NotFound(name.into())),
    }
}

/// A new bot `name` in `home`'s `bots/`: its directory, a commented
/// `bot.toml`, an empty `SOUL.md`, and `memory/MEMORY.md` with only its
/// title and index heading. A new home is made
/// as `home::ensure` makes it. Never over one that exists, nor through a
/// symbolic link.
pub fn create(home: &Path, name: &str, harness: Option<&str>) -> Result<PathBuf, BotError> {
    if !valid_name(name) {
        return Err(BotError::BadName(name.into()));
    }
    let io = |p: &Path, e| BotError::Io(p.into(), e);
    crate::home::ensure(home).map_err(|e| io(home, e))?;
    let bots = crate::home::bots_dir(home);
    match std::fs::create_dir(&bots) {
        Err(_) if is_link(&bots) => return Err(BotError::Link(bots)),
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(io(&bots, e)),
        _ => {}
    }
    let dir = bots.join(name);
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(BotError::Exists(name.into(), dir));
        }
        Err(e) => return Err(io(&dir, e)),
    }
    for (file, text) in [
        ("bot.toml", template(name, harness)),
        ("SOUL.md", String::new()),
    ] {
        write_new(&dir.join(file), &text)?;
    }
    let memory = crate::exec::memory_path(&dir);
    let folder = memory.parent().expect("memory/MEMORY.md has a folder");
    std::fs::create_dir(folder).map_err(|e| io(folder, e))?;
    write_new(&memory, &new_memory(name))?;
    Ok(dir)
}

/// What a bot's memory starts with: its title and the index, empty.
pub fn new_memory(name: &str) -> String {
    format!("# Memory: {name}\n\n## Index\n")
}

/// `text` in a file made at `path`; an error if anything is there already
/// (a file, or a link), which is left as it is.
fn write_new(path: &Path, text: &str) -> Result<(), BotError> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| BotError::Io(path.into(), e))?;
    file.write_all(text.as_bytes())
        .map_err(|e| BotError::Io(path.into(), e))
}

/// The `bot.toml` that `create` writes. Its keys are at the top level, so
/// a line added at the end (such as `cwd = ...`) is one of them.
fn template(name: &str, harness: Option<&str>) -> String {
    let harness = toml_string(harness.unwrap_or(""));
    format!(
        "# The bot {name}. Check it with: yonder bot check {name}\n\
         name = \"{name}\"\n\
         description = \"{PLACEHOLDER}what {name} does, in one line\"\n\
         # local, or an hc machine name\n\
         machine = \"local\"\n\
         # codex | pi | claude | another program\n\
         harness = {harness}\n\
         # Where it works; left out, where its terminal starts.\n\
         # cwd = \"~/bots/{name}\"\n\
         # model = \"\"\n\
         # args = []\n\
         # Its Nowledge identity (NMEM_AGENT_ID).\n\
         # memory_id = \"{name}\"\n\
         # Names only; the values are kept in the keychain.\n\
         # env = [\"EXAMPLE_API_KEY\"]\n\
         # More labels on its terminal, key=value (yonder.bot=<name> is always there).\n\
         # labels = [\"herdr.space=...\"]\n"
    )
}

/// `s` as a TOML basic string.
pub fn toml_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn error(message: String) -> Problem {
    Problem {
        level: Level::Error,
        message,
    }
}

fn warning(message: String) -> Problem {
    Problem {
        level: Level::Warning,
        message,
    }
}

/// What is wrong with the label `item` (`key=value`) of `labels`, if anything.
pub fn label_problem(item: &str) -> Option<String> {
    let Some((key, value)) = item.split_once('=') else {
        return Some(format!("labels {item:?} has no =: write key=value"));
    };
    let mut chars = key.chars();
    let well_formed = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && key.len() <= 64
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    if key.is_empty() {
        Some(format!("labels {item:?} has no key before ="))
    } else if !well_formed {
        Some(format!(
            "labels {item:?}: the key {key:?} is not ^[a-z0-9][a-z0-9._-]{{0,63}}$"
        ))
    } else if key.starts_with("yonder.") {
        Some(format!(
            "labels {item:?}: keys starting yonder. are Yonder's own"
        ))
    } else if value.is_empty() {
        Some(format!("labels {item:?} has no value after ="))
    } else if value.chars().any(char::is_control) {
        Some(format!(
            "labels {item:?}: the value has a control character"
        ))
    } else if value.len() > MAX_LABEL_VALUE {
        Some(format!(
            "labels {item:?}: the value is {} bytes, more than {MAX_LABEL_VALUE}",
            value.len()
        ))
    } else {
        None
    }
}

/// The definition in `text`, the `bot.toml` of the directory `dir_name`,
/// if no error keeps it from being one; and every problem with it.
pub fn parse(dir_name: &str, text: &str) -> (Option<BotDef>, Vec<Problem>) {
    let (def, _, problems) = read(dir_name, text);
    (def, problems)
}

/// `parse`, and the bot's `labels` (none while any of them is wrong).
pub fn read(dir_name: &str, text: &str) -> (Option<BotDef>, Vec<String>, Vec<Problem>) {
    let mut problems = Vec::new();
    let table: toml::Table = match toml::from_str(text) {
        Ok(table) => table,
        Err(e) => {
            let line = e
                .span()
                .map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
            let at = line.map_or(String::new(), |l| format!(" line {l}"));
            let said = e.message().lines().next().unwrap_or("not TOML").trim();
            return (
                None,
                Vec::new(),
                vec![error(format!("bot.toml{at}: {said}"))],
            );
        }
    };
    let mut string = |key: &str, required: bool| -> Option<String> {
        match table.get(key) {
            None if required => {
                problems.push(error(format!("{key} is required")));
                None
            }
            None => None,
            Some(toml::Value::String(s)) if required && s.trim().is_empty() => {
                problems.push(error(format!("{key} is required, and empty")));
                None
            }
            Some(toml::Value::String(s)) => Some(s.clone()),
            Some(_) => {
                problems.push(error(format!("{key} must be a string")));
                None
            }
        }
    };
    let name = string("name", true);
    let description = string("description", true);
    let machine = string("machine", false);
    let cwd = string("cwd", false).filter(|c| !c.trim().is_empty());
    let harness = string("harness", true);
    let model = string("model", false).filter(|m| !m.is_empty());
    let memory_id = string("memory_id", false).filter(|m| !m.is_empty());
    let mut strings = |key: &str| -> Vec<String> {
        match table.get(key) {
            None => Vec::new(),
            Some(toml::Value::Array(items)) if items.iter().all(toml::Value::is_str) => items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
            Some(_) => {
                problems.push(error(format!("{key} must be a list of strings")));
                Vec::new()
            }
        }
    };
    let args = strings("args");
    let env = strings("env");
    let mut labels = strings("labels");

    if !valid_name(dir_name) {
        problems.push(error(format!(
            "the directory {dir_name:?} is not a bot name: ^[a-z][a-z0-9-]{{0,31}}$"
        )));
    }
    if let Some(name) = &name {
        if !valid_name(name) {
            problems.push(error(format!(
                "name {name:?} is not a bot name: ^[a-z][a-z0-9-]{{0,31}}$"
            )));
        } else if name != dir_name {
            problems.push(error(format!(
                "name {name:?} is not its directory's name {dir_name:?}"
            )));
        }
    }
    if description
        .as_deref()
        .is_some_and(|d| d.starts_with(PLACEHOLDER))
    {
        problems.push(warning(
            "description is still the placeholder bot new wrote".into(),
        ));
    }
    if let Some(cwd) = cwd
        .as_deref()
        .filter(|c| !c.starts_with('/') && !c.starts_with("~/"))
    {
        problems.push(error(format!(
            "cwd {cwd:?} is neither absolute nor under ~/"
        )));
    }
    if table.contains_key("kind") {
        problems.push(warning(
            "kind is no longer read: a bot works in its cwd, else where its terminal starts".into(),
        ));
    }
    for (i, var) in env.iter().enumerate() {
        if let Some(p) = env_problem(var) {
            problems.push(error(p));
        } else if env[..i].contains(var) {
            problems.push(warning(format!("env {var} is named twice")));
        }
    }
    let before = problems.len();
    if labels.len() > MAX_LABELS {
        problems.push(error(format!(
            "labels has {} items, more than {MAX_LABELS}",
            labels.len()
        )));
    }
    for (i, item) in labels.iter().enumerate() {
        let key = item.split_once('=').map(|(k, _)| k);
        if let Some(p) = label_problem(item) {
            problems.push(error(p));
        } else if labels[..i]
            .iter()
            .any(|l| l.split_once('=').map(|(k, _)| k) == key)
        {
            problems.push(error(format!(
                "labels {item:?}: the key {} is there twice",
                key.unwrap_or_default()
            )));
        }
    }
    if problems.len() > before {
        labels.clear();
    }
    for key in table.keys().filter(|k| !KNOWN.contains(&k.as_str())) {
        problems.push(warning(format!("unknown field {key}, left alone")));
    }

    let def = match (name, description, harness) {
        (Some(name), Some(description), Some(harness))
            if !problems.iter().any(|p| p.level == Level::Error) =>
        {
            Some(BotDef {
                name,
                description,
                machine: machine
                    .filter(|m| !m.trim().is_empty())
                    .unwrap_or_else(|| "local".into()),
                cwd,
                harness,
                model,
                args,
                memory_id,
                env,
            })
        }
        _ => None,
    };
    (def, labels, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(problems: &[Problem]) -> Vec<&str> {
        problems
            .iter()
            .filter(|p| p.level == Level::Error)
            .map(|p| p.message.as_str())
            .collect()
    }

    const TRAINER: &str = "name = \"trainer\"\ndescription = \"GPU training\"\ncwd = \"~/bots/trainer\"\nharness = \"codex\"\n";

    #[test]
    fn names() {
        for good in [
            "trainer",
            "ops",
            "a",
            "nova-2",
            "a234567890123456789012345678901b",
        ] {
            assert!(valid_name(good), "{good}");
        }
        for bad in [
            "",
            "Trainer",
            "2ops",
            "-ops",
            "ops_1",
            "a2345678901234567890123456789012c",
            "nova.x",
            "../ops",
        ] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn env_names() {
        assert_eq!(env_problem("EXAMPLE_API_KEY"), None);
        assert_eq!(env_problem("_X1"), None);
        for bad in [
            "example",
            "1X",
            "A-B",
            "",
            "PATH",
            "HOME",
            "SHELL",
            "YONDER_HOME",
            "LC_ALL",
            "DYLD_INSERT_LIBRARIES",
        ] {
            assert!(env_problem(bad).is_some(), "{bad}");
        }
    }

    #[test]
    fn a_whole_definition() {
        let text = format!(
            "{TRAINER}model = \"m1\"\nargs = [\"--no-daemon\"]\nmemory_id = \"trainer\"\nenv = [\"EXAMPLE_API_KEY\"]\nmachine = \"gpu-box\"\n"
        );
        let (def, problems) = parse("trainer", &text);
        assert_eq!(problems, []);
        let def = def.unwrap();
        assert_eq!(
            (def.machine.as_str(), def.cwd.as_deref()),
            ("gpu-box", Some("~/bots/trainer"))
        );
        assert_eq!(
            (def.args, def.env),
            (
                vec!["--no-daemon".to_owned()],
                vec!["EXAMPLE_API_KEY".to_owned()]
            )
        );
        // Left out: local.
        assert_eq!(parse("trainer", TRAINER).0.unwrap().machine, "local");
    }

    #[test]
    fn what_is_wrong_is_said_one_by_one() {
        let (def, problems) = parse(
            "trainer",
            "kind = \"daemon\"\nname = \"ops\"\nenv = [\"PATH\", \"x\"]\n",
        );
        assert!(def.is_none());
        let said_all = errors(&problems);
        for said in [
            "description is required",
            "harness is required",
            "not its directory's name",
            "env PATH",
            "env \"x\"",
        ] {
            assert!(
                said_all.iter().any(|e| e.contains(said)),
                "{said}: {said_all:?}"
            );
        }
        // kind, from before: said to be left alone.
        let (def, problems) = parse(
            "ops",
            "name = \"ops\"\ndescription = \"x\"\nkind = \"persistent\"\nharness = \"pi\"\n",
        );
        assert!(def.is_some_and(|d| d.cwd.is_none()));
        assert_eq!(
            problems,
            [warning(
                "kind is no longer read: a bot works in its cwd, else where its terminal starts"
                    .into()
            )]
        );
        for cwd in ["work/x", "~", "~nova/x", "./x"] {
            let (def, problems) = parse("trainer", &TRAINER.replace("~/bots/trainer", cwd));
            assert!(def.is_none(), "{cwd}");
            assert_eq!(
                errors(&problems),
                [format!("cwd {cwd:?} is neither absolute nor under ~/").as_str()]
            );
        }
        let (def, problems) = parse(
            "ops",
            "name = \"ops\"\ndescription = \"x\"\nharness = \"pi\"\n",
        );
        assert_eq!((def.is_some(), problems.len()), (true, 0));
        let (_, problems) = parse(
            "ops",
            "name = 3\ndescription = \"\"\nharness = \"pi\"\nargs = \"-x\"\n",
        );
        assert_eq!(
            errors(&problems),
            [
                "name must be a string",
                "description is required, and empty",
                "args must be a list of strings"
            ]
        );
    }

    #[test]
    fn labels_are_kept_in_order() {
        let text = format!(
            "{TRAINER}labels = [\"herdr.space=sp1\", \"where=homelab / ops\", \"a.b_c-9=x=y\"]\n"
        );
        let (def, labels, problems) = read("trainer", &text);
        assert_eq!((def.is_some(), problems), (true, vec![]));
        assert_eq!(
            labels,
            ["herdr.space=sp1", "where=homelab / ops", "a.b_c-9=x=y"]
        );
        let (def, labels, problems) = read("trainer", TRAINER);
        assert_eq!((def.is_some(), labels.len(), problems.len()), (true, 0, 0));
        // 16, a 64-character key and a 256-byte value are allowed.
        let most: Vec<String> = (0..MAX_LABELS).map(|i| format!("\"k{i}=v\"")).collect();
        let long = format!("\"{}={}\"", "k".repeat(64), "v".repeat(MAX_LABEL_VALUE));
        for list in [most.join(", "), long] {
            let (def, labels, problems) = read("trainer", &format!("{TRAINER}labels = [{list}]\n"));
            assert!(def.is_some() && !labels.is_empty(), "{problems:?}");
        }
    }

    #[test]
    fn wrong_labels_are_errors() {
        let many: Vec<String> = (0..=MAX_LABELS).map(|i| format!("\"k{i}=v\"")).collect();
        let cases = [
            ("[\"herdr.space\"]", "labels \"herdr.space\" has no ="),
            ("[\"=x\"]", "labels \"=x\" has no key"),
            ("[\"herdr.space=\"]", "labels \"herdr.space=\" has no value"),
            (
                "[\"Herdr.space=x\"]",
                "labels \"Herdr.space=x\": the key \"Herdr.space\" is not",
            ),
            ("[\".x=1\"]", "the key \".x\" is not"),
            ("[\"a b=1\"]", "the key \"a b\" is not"),
            (
                "[\"yonder.bot=evil\"]",
                "labels \"yonder.bot=evil\": keys starting yonder. are Yonder's own",
            ),
            (
                "[\"a=line\\nbreak\"]",
                "labels \"a=line\\nbreak\": the value has a control character",
            ),
            (
                "[\"a=tab\\there\"]",
                "labels \"a=tab\\there\": the value has a control character",
            ),
            (
                "[\"a=1\", \"a=2\"]",
                "labels \"a=2\": the key a is there twice",
            ),
            (
                &format!("[{}]", many.join(", ")),
                "labels has 17 items, more than 16",
            ),
            ("\"herdr.space=sp1\"", "labels must be a list of strings"),
            ("[\"a=1\", 2]", "labels must be a list of strings"),
        ];
        for (list, said) in cases {
            let (def, labels, problems) = read("trainer", &format!("{TRAINER}labels = {list}\n"));
            assert!(def.is_none() && labels.is_empty(), "{list}");
            assert!(
                errors(&problems).iter().any(|e| e.contains(said)),
                "{list}: {said}: {problems:?}"
            );
        }
        let long = format!("[\"k={}\"]", "v".repeat(MAX_LABEL_VALUE + 1));
        let (def, _, problems) = read("trainer", &format!("{TRAINER}labels = {long}\n"));
        assert!(def.is_none());
        assert!(
            errors(&problems)[0].ends_with("the value is 257 bytes, more than 256"),
            "{problems:?}"
        );
        let key = format!("[\"{}=v\"]", "k".repeat(65));
        assert!(
            read("trainer", &format!("{TRAINER}labels = {key}\n"))
                .0
                .is_none()
        );
    }

    #[test]
    fn unknown_fields_only_warn() {
        let (def, problems) = parse("trainer", &format!("{TRAINER}colour = \"red\"\n"));
        assert!(def.is_some());
        assert_eq!(
            problems,
            [warning("unknown field colour, left alone".into())]
        );
    }

    #[test]
    fn a_syntax_error_says_its_line() {
        let (def, problems) = parse("broken", "name = \"broken\"\nkind = \n");
        assert!(def.is_none());
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].message.starts_with("bot.toml line 2: "),
            "{:?}",
            problems[0]
        );
    }

    #[test]
    fn links_are_never_followed() {
        use std::os::unix::fs::symlink;
        let home = crate::test_dir("bot-links");
        let bots = home.join("bots");
        // Somewhere else, a good definition: never read through a link.
        let elsewhere = home.join("elsewhere/ops");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(
            elsewhere.join("bot.toml"),
            "name = \"ops\"\ndescription = \"x\"\nharness = \"pi\"\n",
        )
        .unwrap();
        create(&home, "trainer", Some("pi")).unwrap();
        symlink(&elsewhere, bots.join("ops")).unwrap();
        std::fs::create_dir(bots.join("nova")).unwrap();
        symlink(elsewhere.join("bot.toml"), bots.join("nova/bot.toml")).unwrap();
        std::fs::create_dir(bots.join("gpu")).unwrap();
        std::fs::create_dir(bots.join("gpu/bot.toml")).unwrap();
        let all = list(&bots).unwrap();
        let said: Vec<_> = all
            .iter()
            .map(|b| {
                (
                    b.name.as_str(),
                    b.def.is_some(),
                    errors(&b.problems).join(""),
                )
            })
            .collect();
        assert_eq!(
            said,
            [
                (
                    "gpu",
                    false,
                    "bot.toml is not a regular file; it is not read".to_owned()
                ),
                (
                    "nova",
                    false,
                    "bot.toml is a symbolic link; it is not read".into()
                ),
                (
                    "ops",
                    false,
                    "the bot's directory is a symbolic link; it is not read".into()
                ),
                ("trainer", true, String::new()),
            ]
        );
        assert!(
            all.iter()
                .find(|b| b.name == "ops")
                .unwrap()
                .files
                .is_empty()
        );
        assert!(find(&bots, "ops").unwrap().invalid());
        // bots/ itself a link: nothing is read through it, nothing made in it.
        let other = crate::test_dir("bot-links-home");
        symlink(&bots, other.join("bots")).unwrap();
        assert!(matches!(list(&other.join("bots")), Err(BotError::Link(_))));
        assert!(matches!(
            find(&other.join("bots"), "trainer"),
            Err(BotError::Link(_))
        ));
        assert!(matches!(
            create(&other, "homelab", None),
            Err(BotError::Link(_))
        ));
        assert!(!bots.join("homelab").exists());
        std::fs::remove_dir_all(other).unwrap();
        std::fs::remove_dir_all(home).unwrap();
    }

    /// K1: a bot's memory/MEMORY.md over 25 KiB, with a cwd or not, is
    /// a warning, not an error; so is a MEMORY.md left beside bot.toml.
    #[test]
    fn a_memory_over_the_limit_is_warned_of() {
        let home = crate::test_dir("bot-memory-limit");
        let bots = home.join("bots");
        create(&home, "trainer", Some("codex")).unwrap();
        std::fs::write(bots.join("trainer/bot.toml"), TRAINER).unwrap();
        create(&home, "ops", Some("pi")).unwrap();
        let big = format!(
            "- {} [added: 2026-01-05]",
            "x".repeat(crate::exec::MEMORY_LIMIT - 21)
        );
        for b in ["trainer", "ops"] {
            std::fs::write(bots.join(b).join("memory/MEMORY.md"), &big).unwrap();
        }
        let warned = |b: &str| {
            find(&bots, b)
                .unwrap()
                .problems
                .into_iter()
                .filter(|p| p.message.contains("MEMORY.md"))
                .collect::<Vec<_>>()
        };
        let over = warning(
            "memory/MEMORY.md is 26 KiB, over 25 KiB; it is asked to trim it at its next start"
                .into(),
        );
        assert_eq!(warned("trainer"), std::slice::from_ref(&over));
        assert_eq!(warned("ops"), [over]);
        std::fs::write(
            bots.join("trainer/memory/MEMORY.md"),
            big.replacen("xx", "x", 1),
        )
        .unwrap();
        assert!(warned("trainer").is_empty());
        std::fs::write(bots.join("trainer/MEMORY.md"), "old").unwrap();
        assert_eq!(
            warned("trainer"),
            [warning(
                "MEMORY.md beside bot.toml is not read; the bot's memory is memory/MEMORY.md"
                    .into()
            )]
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    /// A note off the manual's form is warned of, at its first line off,
    /// once a file; so is a file in memory/ too big to be committed.
    #[test]
    fn notes_off_the_form_are_warned_of() {
        let home = crate::test_dir("bot-memory-form");
        let bots = home.join("bots");
        create(&home, "trainer", Some("codex")).unwrap();
        std::fs::write(bots.join("trainer/bot.toml"), TRAINER).unwrap();
        let memory = bots.join("trainer/memory");
        std::fs::create_dir(memory.join("machines")).unwrap();
        std::fs::write(
            memory.join("machines/gpu-box.md"),
            "# gpu-box\n\n- 2 GPUs [source: /tmp/example/s.jsonl; added: 2026-01-05]\n",
        )
        .unwrap();
        std::fs::write(memory.join("MEMORY.md"), "# Memory: trainer\n\n- see `[[x]]` [added: 2026-01-05]\n\n## Index\n- [[machines/gpu-box]]\n").unwrap();
        let warned = || {
            find(&bots, "trainer")
                .unwrap()
                .problems
                .into_iter()
                .map(|p| p.message)
                .filter(|m| m.contains("manual"))
                .collect::<Vec<_>>()
        };
        assert!(warned().is_empty(), "{:?}", warned());
        let bad =
            "# gpu-box\n\nA paragraph.\n| a | b |\n- no date\n- [[gone]] [added: 2026-01-05]\n";
        std::fs::write(memory.join("machines/gpu-box.md"), bad).unwrap();
        assert_eq!(
            warned(),
            [
                "memory/machines/gpu-box.md:3: not one entry a line (3 more lines off the form); the manual says how notes are kept"
            ]
        );
        let off: Vec<String> = off_form(&memory, bad)
            .into_iter()
            .map(|(n, w)| format!("{n} {w}"))
            .collect();
        assert_eq!(
            off,
            [
                "3 not one entry a line",
                "4 a table",
                "5 an entry without [added: YYYY-MM-DD] at its end",
                "6 [[gone]] is not a file in the memory folder"
            ]
        );
        std::fs::write(memory.join("machines/gpu-box.md"), "# gpu-box\n").unwrap();
        std::fs::write(
            memory.join("machines/dump.json"),
            vec![b'x'; crate::history::FILE_LIMIT as usize + 1],
        )
        .unwrap();
        let big = find(&bots, "trainer")
            .unwrap()
            .problems
            .into_iter()
            .map(|p| p.message)
            .filter(|m| m.contains("KiB"))
            .collect::<Vec<_>>();
        assert_eq!(
            big,
            [
                "memory/machines/dump.json is over 1024 KiB; it is not committed with the day's history"
            ]
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn new_files_never_replace_what_is_there() {
        let dir = crate::test_dir("bot-write-new");
        let path = dir.join("bot.toml");
        std::fs::write(&path, "someone's").unwrap();
        assert!(matches!(write_new(&path, "ours"), Err(BotError::Io(..))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "someone's");
        // Nor through a link: what it points to stays as it is.
        std::os::unix::fs::symlink(&path, dir.join("SOUL.md")).unwrap();
        assert!(write_new(&dir.join("SOUL.md"), "ours").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "someone's");
        write_new(&dir.join("MEMORY.md"), "ours").unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("MEMORY.md")).unwrap(),
            "ours"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_bot_in_a_new_home_keeps_it_the_owners() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::test_dir("bot-new-home");
        let home = dir.join("home");
        create(&home, "trainer", None).unwrap();
        assert_eq!(
            std::fs::metadata(&home).unwrap().permissions().mode() & 0o777,
            0o700
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn new_bots_are_listed_and_never_written_over() {
        let home = crate::test_dir("bots");
        let bots = home.join("bots");
        let dir = create(&home, "trainer", Some("codex")).unwrap();
        for f in ["bot.toml", "SOUL.md", "memory/MEMORY.md"] {
            assert!(dir.join(f).is_file(), "{f}");
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("memory/MEMORY.md")).unwrap(),
            "# Memory: trainer\n\n## Index\n"
        );
        assert!(matches!(
            create(&home, "trainer", None),
            Err(BotError::Exists(..))
        ));
        assert!(matches!(
            create(&home, "Trainer", None),
            Err(BotError::BadName(_))
        ));
        // Fresh: good (the description a placeholder), with no cwd.
        let bot = find(&bots, "trainer").unwrap();
        assert!(!bot.invalid(), "{:?}", bot.problems);
        assert_eq!(bot.def.unwrap().harness, "codex");
        // With no --harness, it needs one.
        create(&home, "ops", None).unwrap();
        assert_eq!(
            errors(&find(&bots, "ops").unwrap().problems),
            ["harness is required, and empty"]
        );
        // A broken one is listed with the others.
        std::fs::create_dir(bots.join("broken")).unwrap();
        std::fs::create_dir(bots.join(".git")).unwrap();
        std::fs::write(bots.join("notes.txt"), "").unwrap();
        let names: Vec<_> = list(&bots)
            .unwrap()
            .into_iter()
            .map(|b| (b.name, b.def.is_some()))
            .collect();
        assert_eq!(
            names,
            [
                ("broken".to_owned(), false),
                ("ops".into(), false),
                ("trainer".into(), true)
            ]
        );
        assert!(matches!(find(&bots, "nova"), Err(BotError::NotFound(_))));
        assert!(list(&home.join("nothing")).unwrap().is_empty());
        std::fs::remove_dir_all(home).unwrap();
    }
}
