//! `yonder bot` and `yonder worker`: their definitions, made, listed,
//! shown and checked, their env, the hc templates that start them, and
//! (`exec_cmd`) what their terminals run.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use yonder_core::agy;
use yonder_core::bot::{self, Bot, BotError, Kind, Level};
use yonder_core::exec;
use yonder_core::keychain::{self, Keychain};
use yonder_model::BotDef;

use yonder_core::store;

use super::{BotCmd, EnvCmd, Fail, WorkerCmd, exec_cmd, hc_for};

/// What `yonder bot` and `yonder worker` each do, to theirs.
enum Def {
    New { name: String, harness: Option<String> },
    Ls { json: bool },
    Show { name: String, json: bool },
    Check { name: Option<String>, live: bool },
    Env(EnvCmd),
    Exec { name: String, in_shell: bool },
}

/// Yonder's home: as `--home` gives it (`exec` run again in its login
/// shell), else the usual one.
fn home_of(given: Option<&Path>) -> Result<PathBuf, Fail> {
    match given {
        Some(home) => yonder_core::home::dir_from(Some(home.into()), None).map_err(|e| Fail { code: "bad_input", msg: format!("--home: {e}"), hint: "not for typing yourself" }),
        None => Ok(store::home_dir()?),
    }
}

pub(super) fn bot_cmd(cmd: BotCmd) -> Result<(), Fail> {
    let home = home_of(match &cmd {
        BotCmd::Exec { home, .. } => home.as_deref(),
        _ => None,
    })?;
    let def = match cmd {
        BotCmd::Templates { names } => return templates(&home, names),
        BotCmd::New { name, harness } => Def::New { name, harness },
        BotCmd::Ls { json } => Def::Ls { json },
        BotCmd::Show { name, json } => Def::Show { name, json },
        BotCmd::Check { name, live } => Def::Check { name, live },
        BotCmd::Env(env) => Def::Env(env),
        BotCmd::Exec { name, in_shell, .. } => Def::Exec { name, in_shell },
    };
    defs(&home, Kind::Bot, def)
}

pub(super) fn worker_cmd(cmd: WorkerCmd) -> Result<(), Fail> {
    let home = home_of(match &cmd {
        WorkerCmd::Exec { home, .. } => home.as_deref(),
        _ => None,
    })?;
    let def = match cmd {
        WorkerCmd::New { name, harness } => Def::New { name, harness },
        WorkerCmd::Ls { json } => Def::Ls { json },
        WorkerCmd::Show { name, json } => Def::Show { name, json },
        WorkerCmd::Check { name, live } => Def::Check { name, live },
        WorkerCmd::Env(env) => Def::Env(env),
        WorkerCmd::Exec { name, in_shell, .. } => Def::Exec { name, in_shell },
    };
    defs(&home, Kind::Worker, def)
}

/// `yonder bot` or `yonder worker` (`kind`), but for templates, which are both's.
fn defs(home: &std::path::Path, kind: Kind, def: Def) -> Result<(), Fail> {
    let (root, word) = (kind.root(home), kind.word());
    match def {
        Def::New { name, harness } => {
            let dir = bot::create(home, kind, &name, harness.as_deref())?;
            println!("{name} made: {}", dir.display());
            println!("next: fill in {} (and SOUL.md beside it), then yonder bot templates {name}", dir.join(kind.file()).display());
        }
        Def::Ls { json } => {
            let all = bot::list_in(home, kind)?;
            if json {
                let items: Vec<_> = all.iter().map(bot_json).collect();
                println!("{}", serde_json::to_string_pretty(&items).expect("plain data"));
            } else if all.is_empty() {
                println!("no {word}s in {}", root.display());
            }
            for b in all.iter().filter(|_| !json) {
                let files = b.files.iter().map(|(f, _)| *f).collect::<Vec<_>>().join(" ");
                match &b.def {
                    Some(d) => println!("{:<16}  {:<8}  {files}", b.name, d.harness),
                    None => println!("{:<16}  {:<8}  {}", b.name, "invalid", first_error(b)),
                }
            }
        }
        Def::Show { name, json } => {
            let b = bot::find_in(home, kind, &name)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&bot_json(&b)).expect("plain data"));
                return Ok(());
            }
            println!("{}  {}", b.name, b.dir.display());
            if let Some(d) = &b.def {
                let none = || "-".to_owned();
                let mut fields = vec![
                    ("description", d.description.clone()),
                    ("cwd", d.cwd.clone().unwrap_or_else(none)),
                    ("harness", d.harness.clone()),
                    ("model", d.model.clone().unwrap_or_else(none)),
                    ("args", format!("{:?}", d.args)),
                    ("env", format!("{:?}", d.env)),
                    ("vars", if d.vars.is_empty() { none() } else { d.vars.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", ") }),
                    ("labels", if b.labels.is_empty() { none() } else { b.labels.join(", ") }),
                ];
                if kind == Kind::Bot {
                    fields.push(("keep", if d.keep { "true: yonderd starts it when it has no live terminal".into() } else { "false".into() }));
                }
                for (key, value) in fields {
                    println!("  {key:<12} {value}");
                }
            }
            for (file, path) in &b.files {
                println!("  {file:<12} {}", path.display());
            }
            print_problems(&b, "  ");
        }
        Def::Check { name, live } => {
            let all = match name {
                Some(name) => vec![bot::find_in(home, kind, &name)?],
                None => bot::list_in(home, kind)?,
            };
            if all.is_empty() {
                println!("no {word}s in {}", root.display());
            }
            let (hc, mut live_wrong) = (live.then(|| hc_for(home)).transpose()?, false);
            let user_home = std::env::var_os("HOME");
            let codex_home = std::env::var_os("CODEX_HOME");
            for b in &all {
                let mut wrong = b.def.as_ref().map(|def| exec_cmd::lacking(home, b, def)).unwrap_or_default();
                if let (Some(hc), Some(def)) = (&hc, &b.def) {
                    wrong.extend(exec::check_live(def, user_home.as_ref(), hc));
                }
                let asks = b.def.as_ref().and_then(|d| exec::codex_asks_trust(d, user_home.as_ref(), codex_home.as_ref()));
                if b.problems.is_empty() && wrong.is_empty() && asks.is_none() {
                    println!("{}: ok", b.name);
                }
                print_problems(b, "");
                for w in &wrong {
                    println!("error: {}: {w}", b.name);
                }
                if let Some(a) = asks {
                    println!("warning: {}: {a}", b.name);
                }
                live_wrong |= !wrong.is_empty();
            }
            let agy = |b: &Bot| b.def.as_ref().is_some_and(|d| exec::program(&d.harness) == "agy");
            if kind == Kind::Bot
                && all.iter().any(agy)
                && let Some(home) = user_home.as_ref().filter(|h| !h.is_empty())
                && let Err(unread) = agy::History::read(Path::new(home))
                && unread.stays()
            {
                println!("warning: {unread}: agy bots start afresh, taking no folder, till it is fixed ({})", Path::new(home).join(agy::HISTORY).display());
            }
            if all.iter().any(|b| b.problems.iter().any(|p| p.level == Level::Error)) {
                return Err(Fail { code: invalid_code(kind), msg: format!("a {word}'s definition has errors"), hint: "fix what the error lines say" });
            }
            if live_wrong {
                return Err(Fail { code: "start_check", msg: format!("what a {word} needs to start is missing"), hint: "fix what the error lines say" });
            }
        }
        Def::Env(EnvCmd::Set { name, var }) => env_set(home, kind, &name, &var)?,
        Def::Exec { name, in_shell } => return exec_cmd::start(home, kind, &name, in_shell),
    }
    Ok(())
}

/// The code for a definition with errors.
fn invalid_code(kind: Kind) -> &'static str {
    match kind {
        Kind::Bot => "bot_invalid",
        Kind::Worker => "worker_invalid",
    }
}

/// This yonder's own path, for a template to run.
fn this_yonder() -> Result<std::path::PathBuf, Fail> {
    std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| Fail {
        code: "no_program",
        msg: format!("where yonder runs from: {e}"),
        hint: "run yonder by its path",
    })
}

/// One line a bot or worker: its template written, updated, unchanged, or
/// why not. Both folders are read whole first: one not read whole, or any
/// name both a bot's and a worker's (asked for or not), and nothing is
/// written. When all are asked for, Yonder's own templates for names in
/// neither folder are removed; one whose definition is broken is kept.
/// Exits 1 if any could not be written.
fn templates(home: &std::path::Path, names: Vec<String>) -> Result<(), Fail> {
    let user_home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(std::path::PathBuf::from).ok_or(Fail {
        code: "no_home",
        msg: "HOME is not set".into(),
        hint: "hc reads templates from ~/.config/herdr-core/templates; set HOME",
    })?;
    let dir = exec::templates_dir(&user_home);
    let yonder = this_yonder()?;
    // The defaults are left out of the command: a terminal has its own.
    let given_home = std::env::var_os("YONDER_HOME").filter(|h| !h.is_empty()).map(|_| home);
    let service = std::env::var("YONDER_KEYCHAIN_SERVICE").ok().filter(|s| !s.is_empty());
    let mut found: Vec<Bot> = Vec::new();
    for kind in Kind::ALL {
        found.extend(bot::list_in(home, kind)?);
    }
    // hc's templates are one folder: while a name is both, which one hc
    // starts by it is anyone's guess, whatever is asked for.
    let named = |kind| found.iter().filter(|b| b.kind == kind).map(|b| b.name.as_str()).collect::<BTreeSet<_>>();
    let both: Vec<&str> = named(Kind::Bot).intersection(&named(Kind::Worker)).copied().collect();
    if !both.is_empty() {
        return Err(Fail {
            code: "name_taken",
            msg: format!("{} each a bot and a worker; which one hc would start is not known", both.join(", ")),
            hint: "keep each name in one of bots/ and workers/; no template was written",
        });
    }
    let all = names.is_empty();
    let mut chosen: Vec<Result<&Bot, (String, String)>> = Vec::new();
    if all {
        chosen.extend(found.iter().map(Ok));
    }
    for name in names {
        let theirs: Vec<&Bot> = found.iter().filter(|b| b.name == name).collect();
        match theirs.is_empty() {
            _ if !bot::valid_name(&name) => chosen.push(Err((name.clone(), BotError::BadName(name).to_string()))),
            true => chosen.push(Err((name.clone(), format!("no bot or worker {name}")))),
            false => chosen.extend(theirs.into_iter().map(Ok)),
        }
    }
    let io = |path: &std::path::Path, e: std::io::Error| Fail { code: "templates", msg: format!("{}: {e}", path.display()), hint: "check its permissions" };
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    let mut incomplete = Vec::new();
    for item in chosen {
        let b = match item {
            Ok(b) => b,
            Err((name, e)) => {
                println!("error: {name}: {e}");
                incomplete.push(name);
                continue;
            }
        };
        let Some(def) = &b.def else {
            println!("error: {}: {}", b.name, first_error(b));
            incomplete.push(b.name.clone());
            continue;
        };
        let path = dir.join(format!("{}.md", b.name));
        let text = exec::template(&b.name, &def.description, &exec::template_command(&yonder, b.kind, &b.name, given_home, service.as_deref()));
        let there = match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => Some(std::fs::read_to_string(&path).unwrap_or_default()),
            Ok(_) => None,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
            Err(e) => return Err(io(&path, e)),
        };
        let word = match there {
            Some(t) if t == text => "unchanged",
            Some(t) if t.is_empty() || exec::ours(&t) => {
                let new = path.with_extension("md.yonder-new");
                std::fs::write(&new, &text).and_then(|_| std::fs::rename(&new, &path)).map_err(|e| io(&path, e))?;
                if t.is_empty() { "written" } else { "updated" }
            }
            _ => {
                println!("{}: not written: {} is not Yonder's (left alone; move it away to let Yonder write one)", b.name, path.display());
                incomplete.push(b.name.clone());
                continue;
            }
        };
        println!("{}: {word}, {}", b.name, path.display());
    }
    if all {
        let entries = std::fs::read_dir(&dir).map_err(|e| io(&dir, e))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".md")) else { continue };
            let regular = entry.file_type().is_ok_and(|t| t.is_file());
            if regular && !found.iter().any(|b| b.name == name) && exec::ours(&std::fs::read_to_string(&path).unwrap_or_default()) {
                std::fs::remove_file(&path).map_err(|e| io(&path, e))?;
                println!("{name}: removed {}, no such bot or worker here", path.display());
            }
        }
    }
    if incomplete.is_empty() {
        return Ok(());
    }
    Err(Fail { code: "templates_incomplete", msg: incomplete.join(", "), hint: "see the lines above" })
}

/// The definition of a valid bot.
pub(super) fn valid(b: &Bot) -> Result<&BotDef, Fail> {
    b.def.as_ref().ok_or_else(|| Fail {
        code: invalid_code(b.kind),
        msg: format!("{}: {}", b.name, first_error(b)),
        hint: match b.kind {
            Kind::Bot => "see yonder bot check",
            Kind::Worker => "see yonder worker check",
        },
    })
}

/// Whether worker `name` would start now: its definition, its files and
/// env, its harness, its hc template, and that it won't stop at a question
/// nobody is there to answer. What it finds would else come out only when
/// a reminder of its goes off.
pub(super) fn startable(home: &Path, name: &str) -> Result<(), Fail> {
    let b = bot::find_in(home, Kind::Worker, name)?;
    let def = valid(&b)?;
    let user_home = std::env::var_os("HOME").filter(|h| !h.is_empty());
    let mut wrong = exec_cmd::lacking(home, &b, def);
    wrong.extend(exec::check_live(def, user_home.as_ref(), &hc_for(home)?));
    wrong.extend(exec::codex_asks_trust(def, user_home.as_ref(), std::env::var_os("CODEX_HOME").as_ref()));
    let template = user_home.map(|h| exec::templates_dir(Path::new(&h)).join(format!("{name}.md")));
    if !template.as_ref().is_some_and(|t| t.is_file()) {
        wrong.push(format!("it has no hc template: yonder bot templates {name}"));
    }
    if wrong.is_empty() {
        return Ok(());
    }
    Err(Fail { code: "start_check", msg: format!("{name} would not start: {}", wrong.join("; ")), hint: "fix that, then try again" })
}

/// Keeps a value, read from stdin and never shown, in the keychain.
fn env_set(home: &std::path::Path, kind: Kind, name: &str, var: &str) -> Result<(), Fail> {
    let b = bot::find_in(home, kind, name)?;
    let def = valid(&b)?;
    if let Some(problem) = bot::env_problem(var) {
        return Err(Fail { code: "bad_env", msg: problem, hint: "use one of the names in the bot's env" });
    }
    if !def.env.iter().any(|v| v == var) {
        return Err(Fail {
            code: "env_not_declared",
            msg: format!("{name} has no {var} in its env"),
            hint: "add it to env in its bot.toml first",
        });
    }
    let value = read_secret(&format!("{var} for {name} (not shown): "))
        .map_err(|e| Fail { code: "bad_input", msg: format!("reading the value: {e}"), hint: "pipe it in on stdin" })?;
    let keychain = Keychain::from_env();
    keychain.set(&keychain::account(name, var), &value)?;
    println!("{name}: {var} kept in the keychain ({})", keychain.service);
    Ok(())
}

/// All of stdin less one trailing newline; from a terminal, one line,
/// asked for on stderr and not echoed.
fn read_secret(prompt: &str) -> std::io::Result<String> {
    use std::io::{BufRead, Read};
    // SAFETY: asks about fd 0.
    if unsafe { libc::isatty(0) } == 0 {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text)?;
        return Ok(text.strip_suffix('\n').map(String::from).unwrap_or(text));
    }
    eprint!("{prompt}");
    // SAFETY: a termios we own, read and set on fd 0, put back below.
    let mut term: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(0, &mut term) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut quiet = term;
    quiet.c_lflag &= !libc::ECHO;
    unsafe { libc::tcsetattr(0, libc::TCSANOW, &quiet) };
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    unsafe { libc::tcsetattr(0, libc::TCSANOW, &term) };
    eprintln!();
    read?;
    Ok(line.strip_suffix('\n').map(String::from).unwrap_or(line))
}

fn first_error(b: &Bot) -> &str {
    b.problems.iter().find(|p| p.level == Level::Error).map_or("", |p| p.message.as_str())
}

/// `error: <bot>: <what>` or `warning: ...`, one a line.
fn print_problems(b: &Bot, indent: &str) {
    for p in &b.problems {
        println!("{indent}{}: {}: {}", p.level.as_str(), b.name, p.message);
    }
}

/// A bot for --json: its fields at the top (none when invalid), its
/// directory, its files by name, and its problems.
fn bot_json(b: &Bot) -> serde_json::Value {
    let mut v = match &b.def {
        Some(d) => serde_json::to_value(d).expect("plain data"),
        None => serde_json::json!({ "name": b.name }),
    };
    let files: serde_json::Map<_, _> = b.files.iter().map(|(f, p)| ((*f).to_owned(), p.display().to_string().into())).collect();
    let problems: Vec<_> = b.problems.iter().map(|p| serde_json::json!({ "level": p.level.as_str(), "message": p.message })).collect();
    if b.def.is_some() {
        v["labels"] = b.labels.clone().into();
    }
    v["valid"] = b.def.is_some().into();
    v["dir"] = b.dir.display().to_string().into();
    v["files"] = files.into();
    v["problems"] = problems.into();
    v
}
