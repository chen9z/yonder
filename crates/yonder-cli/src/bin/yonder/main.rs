//! `yonder`: reminders, kept in the ledger in Yonder's home
//! `$YONDER_HOME` (default `~/.yonder`), each delivered to the bot it is
//! for; the bots and workers defined there, started by hc from the
//! templates `yonder bot templates` writes; and `yonder daemon`, which fires the
//! reminders. On failure it
//! exits non-zero with one line on stderr: a stable code, what went wrong
//! and what to do next, such as `check_failed: exit:3; ...`.

use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use clap::{Args, Parser, Subcommand};
use yonder_core::bot::{self, Bot, BotError, Kind, Level};
use yonder_core::commands::Harness;
use yonder_core::config::Config;
use yonder_core::exec;
use yonder_core::firing::ECHO_CHARS;
use yonder_core::hc::{Hc, HcBots};
use yonder_core::keychain::{self, Keychain, KeychainError};
use yonder_core::redact::excerpt;
use yonder_core::when::{self, Rule};
use yonder_core::{NewReminder, Store, StoreError, check_exec, daemon, home, service, store};
use yonder_model::{BotDef, Reminder};

/// What agents are told about Yonder: `yonder manual`, and the end of the
/// context `yonder bot exec` gives a bot.
const MANUAL: &str = include_str!("../../manual.md");
/// The manual's part for a bot the owner talks to in chat, in pieces
/// (`@@ name` lines), each only for the bots it holds for (`chat_manual`).
const MANUAL_CHAT: &str = include_str!("../../manual-chat.md");
/// What a worker is told instead of the manual (`yonder worker exec`).
const MANUAL_WORKER: &str = include_str!("../../manual-worker.md");

/// The manual's part on chat for a bot linked to `platforms`: what holds
/// on any, then what holds on each. `answers`: its harness's last words
/// go back as the answer (`replies`); else it answers with `yonder send`.
fn chat_manual(platforms: &[&str], answers: bool) -> String {
    let piece = |name: &str| {
        MANUAL_CHAT.split("@@ ").find_map(|p| p.strip_prefix(name).and_then(|p| p.strip_prefix('\n'))).expect("a piece of manual-chat.md")
    };
    let mut names = vec!["head", if answers { "answers" } else { "answer-yourself" }, "send"];
    names.extend(["wechat", "feishu"].into_iter().filter(|p| platforms.contains(p)));
    names.push("commands");
    names.into_iter().map(piece).collect()
}

/// `print!` and `println!` that drop what they print once stdout is closed
/// (`yonder ctl status | head -1`): the command still does all it does and
/// ends as it would, without std's "failed printing to stdout" panic. Only
/// a closed pipe is dropped; any other failure to print still panics.
macro_rules! print {
    ($($t:tt)*) => { $crate::out(format_args!($($t)*)) };
}
macro_rules! println {
    () => { $crate::out(format_args!("\n")) };
    ($($t:tt)*) => { $crate::out(format_args!("{}\n", format_args!($($t)*))) };
}

fn out(text: std::fmt::Arguments) {
    if let Err(e) = std::io::Write::write_fmt(&mut std::io::stdout(), text)
        && e.kind() != std::io::ErrorKind::BrokenPipe
    {
        panic!("failed printing to stdout: {e}");
    }
}

mod daemon_cmd;
mod feishu_cmd;
mod wechat_cmd;

/// hc calls from `yonder` are never stopped early, only timed out.
static NEVER: AtomicBool = AtomicBool::new(false);

/// How long a check runs if --for does not say, and the most it may say.
const CHECK_FOR: &str = "7d";
const CHECK_FOR_MAX: i64 = 90 * 86400;

/// How long a bot's start waits for another start of it to be done (each
/// of its hc calls is bounded well within it).
const START_PATIENCE: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Parser)]
#[command(name = "yonder", version, about = "Reminders for your bots, and the bots' SOUL.md, USER.md and memory, on hc")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Reminders: once, repeating, or watching a command's output.
    #[command(subcommand)]
    Remind(RemindCmd),
    /// The daemon's state, and a launchd plist that runs it.
    #[command(subcommand)]
    Ctl(CtlCmd),
    /// Run in the background: fire reminders, run checks, deliver each to its bot.
    ///
    /// One per Yonder home; SIGTERM or SIGINT stop it within two seconds.
    /// Logs to logs/yonderd.log in Yonder's home; launchd runs it (see ctl
    /// service-plist).
    Daemon {
        /// One round, then exit.
        #[arg(long)]
        once: bool,
        /// The round's time instead of now: YYYY-MM-DDTHH:MM:SSZ.
        #[arg(long, value_name = "UTC", requires = "once")]
        now: Option<String>,
    },
    /// Bots, as defined in bots/ in Yonder's home: kept up and talked
    /// to, each in one terminal at a time.
    #[command(subcommand)]
    Bot(BotCmd),
    /// Workers, as defined in workers/ in Yonder's home: started for one
    /// job, as many at once as asked; they only read their memory.
    #[command(subcommand)]
    Worker(WorkerCmd),
    /// Personal WeChat: a bot its owner talks to there.
    #[command(subcommand)]
    Wechat(WechatCmd),
    /// Feishu: a bot its owner talks to there, alone or in a group.
    #[command(subcommand)]
    Feishu(FeishuCmd),
    /// Send text (TEXT, or stdin without it) to the bot's owner: on WeChat
    /// or Feishu, whichever it is linked to that they wrote on last (on
    /// Feishu, in their private chat with it). --file sends a picture or a
    /// file after it (WeChat only). Not from a worker.
    Send {
        text: Option<String>,
        #[arg(long = "file", value_name = "PATH")]
        files: Vec<std::path::PathBuf>,
        /// The bot it is from. In a bot's terminal ($YONDER_BOT), that bot
        /// unless said otherwise.
        #[arg(long, value_name = "BOT")]
        to: Option<String>,
    },
    /// How agents work with Yonder, for them to read.
    Manual,
    /// The end of the daemon's log (logs/yonderd.log in Yonder's home).
    Log {
        /// How many lines.
        #[arg(long, default_value_t = 50)]
        lines: usize,
    },
}

#[derive(Subcommand)]
enum BotCmd {
    /// Make a bot's directory: a commented bot.toml, an empty SOUL.md and
    /// memory/MEMORY.md for it to fill; then its hc template.
    New {
        name: String,
        /// The program it runs in: codex, pi, claude or another.
        #[arg(long)]
        harness: Option<String>,
    },
    /// List the bots, broken definitions too.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// A bot's fields and files.
    Show {
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Check the definitions, one bot's or all; exits 1 on any error.
    Check {
        name: Option<String>,
        /// Also what starting it needs: on this computer, its cwd there,
        /// its harness runnable.
        #[arg(long)]
        live: bool,
    },
    /// Write each bot's and worker's hc template
    /// (~/.config/herdr-core/templates/<name>.md), so hc run <name>, Herdr
    /// and the app start it with its SOUL.md, USER.md and memory; all of
    /// them if none are named. Templates Yonder did not write are left
    /// alone; its own for names in neither bots/ nor workers/ go.
    Templates {
        names: Vec<String>,
    },
    /// A bot's environment values, kept in the login keychain.
    #[command(subcommand)]
    Env(EnvCmd),
    /// Internal: what a bot's terminal runs (its template's command).
    /// Labels the terminal, gives the harness its context, its env from
    /// the keychain, and becomes it; not where it runs already, nor
    /// started by a worker. Not for typing yourself.
    Exec {
        name: String,
        /// Already in its login shell (`yonder bot exec` runs itself again
        /// there first).
        #[arg(long, hide = true)]
        in_shell: bool,
        /// Yonder's home, as the start before the login shell had it.
        #[arg(long, hide = true)]
        home: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
enum WorkerCmd {
    /// Make a worker's directory: a commented worker.toml, an empty
    /// SOUL.md and memory/MEMORY.md; then yonder bot templates writes its
    /// hc template.
    New {
        name: String,
        /// The program it runs in: codex, pi, claude or another.
        #[arg(long)]
        harness: Option<String>,
    },
    /// List the workers, broken definitions too.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// A worker's fields and files.
    Show {
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Check the definitions, one worker's or all; exits 1 on any error.
    Check {
        name: Option<String>,
        /// Also what starting it needs: on this computer, its cwd there,
        /// its harness runnable.
        #[arg(long)]
        live: bool,
    },
    /// A worker's environment values, kept in the login keychain.
    #[command(subcommand)]
    Env(EnvCmd),
    /// Internal: what a worker's terminal runs (its template's command).
    /// Labels the terminal, gives the harness its context, read-only, and
    /// becomes it; not when started by another worker. Not for typing
    /// yourself.
    Exec {
        name: String,
        /// Already in its login shell (`yonder worker exec` runs itself
        /// again there first).
        #[arg(long, hide = true)]
        in_shell: bool,
        /// Yonder's home, as the start before the login shell had it.
        #[arg(long, hide = true)]
        home: Option<std::path::PathBuf>,
    },
}

/// What `yonder bot` and `yonder worker` each do, to theirs.
enum Def {
    New { name: String, harness: Option<String> },
    Ls { json: bool },
    Show { name: String, json: bool },
    Check { name: Option<String>, live: bool },
    Env(EnvCmd),
    Exec { name: String, in_shell: bool },
}

#[derive(Subcommand)]
enum WechatCmd {
    /// Link a bot to WeChat: scan the QR code it shows with WeChat on your
    /// phone. Only the account that scans reaches the bot, and the bot
    /// answers only it; linking again replaces the link.
    Link { name: String },
    /// Send text to the bot's owner on WeChat: TEXT, or stdin without it
    /// (and without --file); then each --file, a picture if its name says
    /// so (.png, .jpg, .gif, ...), else a file, up to 100 MB each.
    Send {
        text: Option<String>,
        /// A picture or file to send after the text; again for more.
        #[arg(long = "file", value_name = "PATH")]
        files: Vec<std::path::PathBuf>,
        /// The bot it is from. In a bot's terminal ($YONDER_BOT), that bot
        /// unless said otherwise.
        #[arg(long, value_name = "BOT")]
        to: Option<String>,
    },
    /// The bots linked to WeChat, and when their owners last wrote.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Forget a bot's link and its token.
    Unlink { name: String },
}

#[derive(Subcommand)]
enum FeishuCmd {
    /// Link a bot to Feishu: scan the QR code it shows with Feishu on your
    /// phone, which makes an app for the bot. Only the account that scans
    /// reaches the bot, and the bot answers only it, in a private chat or
    /// in a group where it is @-mentioned; linking again replaces the link.
    Link { name: String },
    /// Send text to the bot's owner on Feishu, in their private chat with
    /// it: TEXT, or stdin without it.
    Send {
        text: Option<String>,
        /// The bot it is from. In a bot's terminal ($YONDER_BOT), that bot
        /// unless said otherwise.
        #[arg(long, value_name = "BOT")]
        to: Option<String>,
    },
    /// The bots linked to Feishu, and when their owners last wrote.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// Forget a bot's link and its app's secret (the app stays in Feishu).
    Unlink { name: String },
}

#[derive(Subcommand)]
enum EnvCmd {
    /// Keep the value of one of a bot's env variables, read from stdin (one
    /// trailing newline dropped), in the login keychain. It is never shown.
    Set { name: String, var: String },
}

#[derive(Subcommand)]
enum CtlCmd {
    /// Whether the daemon runs, its last round, and what waits to be delivered.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Print a launchd plist that runs `yonder daemon`; installing it is up to you.
    ServicePlist,
}

#[derive(Subcommand)]
enum RemindCmd {
    /// Set a reminder.
    Set(SetArgs),
    /// List active reminders, soonest first.
    Ls {
        /// Fired and cancelled ones too.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Keep a reminder quiet for a while from now.
    Snooze {
        id: String,
        /// How long: 30m, 2h, 1d, 1h30m.
        #[arg(long, value_name = "DURATION")]
        by: String,
    },
    /// Cancel a reminder.
    Cancel { id: String },
    /// Show, give or take away the file saying how to do a reminder.
    How {
        id: String,
        /// Its new text, from this file (- for stdin); without it, where
        /// its file is and what it says.
        #[arg(value_name = "FILE")]
        file: Option<String>,
        /// Take its file away.
        #[arg(long, conflicts_with = "file")]
        none: bool,
    },
    /// List the reminders due now; changes nothing.
    Due {
        /// Instead of now: YYYY-MM-DDTHH:MM:SSZ.
        #[arg(long, value_name = "UTC")]
        now: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
struct SetArgs {
    content: String,
    #[command(flatten)]
    when: When,
    /// A shell command run on each repeat; the reminder is about its
    /// output changing. Needs --every; it must succeed now.
    #[arg(long)]
    check: Option<String>,
    /// How long to keep checking: a duration up to 90d, or forever.
    #[arg(long = "for", value_name = "DURATION", requires = "check", default_value = CHECK_FOR)]
    check_for: String,
    /// Stop after the first change.
    #[arg(long, requires = "check")]
    once: bool,
    /// The bot it is delivered to. In a bot's terminal ($YONDER_BOT), that
    /// bot unless said otherwise; in a worker's, it must be said.
    #[arg(long, value_name = "BOT")]
    to: Option<String>,
    /// How to do it, from this file (- for stdin): kept as
    /// reminders/<id>.md in Yonder's home, and delivered with it each time
    /// as that file says then.
    #[arg(long, value_name = "FILE")]
    how: Option<String>,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct When {
    /// After a while: 30m, 2h, 1d, 1h30m.
    #[arg(long = "in", value_name = "DURATION")]
    after: Option<String>,
    /// At a local time: "YYYY-MM-DD HH:MM".
    #[arg(long, value_name = "TIME")]
    at: Option<String>,
    /// Repeating: 5m, 2h, 1d, daily@09:00, weekly:1@09:00 (1 is Monday).
    #[arg(long, value_name = "RULE")]
    every: Option<String>,
}

/// What `yonder` prints on failure: `code: message; hint`.
struct Fail {
    code: &'static str,
    msg: String,
    hint: &'static str,
}

impl From<StoreError> for Fail {
    fn from(e: StoreError) -> Fail {
        let hint = match &e {
            StoreError::NotFound(..) => "see yonder remind ls --all",
            StoreError::WrongState { .. } => "only active reminders change",
            StoreError::Empty(_) => "give it some text",
            StoreError::CheckNeedsEvery => "add --every",
            StoreError::TooLong(..) => "say it in fewer words; details can go in a file it names",
            StoreError::Home(home::HomeError::Relative(_)) => home::ABSOLUTE,
            StoreError::Home(_) | StoreError::Dir(..) => "set YONDER_HOME to a writable directory",
            StoreError::TooNew(_) => "use a newer yonder",
            StoreError::TooOld(_) => "bring it up to version 10 with a yonder from before version 11 first",
            StoreError::Sql(_) => "try again; if it stays, look at ledger.db in Yonder's home",
        };
        Fail { code: e.code(), msg: e.to_string(), hint }
    }
}

const DURATION_HINT: &str = "use 30m, 2h, 1d or 1h30m";

fn bad_duration(s: &str) -> Fail {
    Fail { code: "bad_time", msg: format!("{s:?} is not a duration"), hint: DURATION_HINT }
}

/// `now` and the duration `d` later, no later than the year 9999.
fn later(now: i64, d: &str) -> Result<i64, Fail> {
    let secs = when::parse_duration(d).ok_or_else(|| bad_duration(d))?;
    when::add(now, secs).ok_or(Fail {
        code: "bad_time",
        msg: format!("{d:?} from now is past the year 9999"),
        hint: "give a shorter duration",
    })
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) if !e.use_stderr() => {
            let _ = e.print();
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("usage: {}; see yonder --help", one_line(&e.render().to_string()));
            return ExitCode::from(2);
        }
    };
    match run(cli.cmd) {
        Ok(()) => ExitCode::SUCCESS,
        Err(f) => {
            if f.hint.is_empty() {
                eprintln!("{}: {}", f.code, one_line(&f.msg));
            } else {
                eprintln!("{}: {}; {}", f.code, one_line(&f.msg), f.hint);
            }
            ExitCode::FAILURE
        }
    }
}

/// A clap error, or any message, on one line: up to its usage section.
fn one_line(text: &str) -> String {
    let lines = text.lines().take_while(|l| !l.starts_with("Usage:") && !l.starts_with("For more"));
    let joined = lines.map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    joined.strip_prefix("error: ").unwrap_or(&joined).to_string()
}

fn run(cmd: Cmd) -> Result<(), Fail> {
    let cmd = match cmd {
        Cmd::Ctl(CtlCmd::ServicePlist) => return service_plist(),
        Cmd::Daemon { once, now } => return daemon_cmd::run(once, now),
        Cmd::Bot(cmd) => return bot_cmd(cmd),
        Cmd::Worker(cmd) => return worker_cmd(cmd),
        Cmd::Log { lines } => return show_log(lines),
        Cmd::Send { text, files, to } => return send(text, files, to),
        Cmd::Wechat(WechatCmd::Link { name }) => return wechat_cmd::link(&name),
        Cmd::Wechat(WechatCmd::Send { text, files, to }) => return wechat_cmd::send(text, files, to),
        Cmd::Wechat(WechatCmd::Ls { json }) => return wechat_cmd::ls(json),
        Cmd::Wechat(WechatCmd::Unlink { name }) => return wechat_cmd::unlink(&name),
        Cmd::Feishu(FeishuCmd::Link { name }) => return feishu_cmd::link(&name),
        Cmd::Feishu(FeishuCmd::Send { text, to }) => return feishu_cmd::send(text, to),
        Cmd::Feishu(FeishuCmd::Ls { json }) => return feishu_cmd::ls(json),
        Cmd::Feishu(FeishuCmd::Unlink { name }) => return feishu_cmd::unlink(&name),
        Cmd::Manual => {
            print!("{MANUAL}\n{}", chat_manual(&["wechat", "feishu"], true));
            return Ok(());
        }
        cmd => cmd,
    };
    let mut store = Store::open_default()?;
    let now = when::now();
    match cmd {
        Cmd::Remind(RemindCmd::Set(args)) => set_reminder(&mut store, args, now)?,
        Cmd::Ctl(CtlCmd::Status { json }) => status(&store, json)?,
        Cmd::Ctl(CtlCmd::ServicePlist) | Cmd::Daemon { .. } | Cmd::Bot(_) | Cmd::Worker(_) | Cmd::Manual | Cmd::Log { .. } | Cmd::Send { .. } | Cmd::Wechat(_) | Cmd::Feishu(_) => {
            unreachable!("handled before the ledger opens")
        }
        Cmd::Remind(RemindCmd::Ls { all, json }) => {
            let reminders = store.reminders(all)?;
            if json {
                print_json(&reminders);
            } else if reminders.is_empty() {
                println!("no {}reminders", if all { "" } else { "active " });
            } else {
                reminders.iter().for_each(print_reminder);
            }
        }
        Cmd::Remind(RemindCmd::Snooze { id, by }) => {
            print_reminder(&store.snooze(&id, later(now, &by)?, now)?);
        }
        Cmd::Remind(RemindCmd::Cancel { id }) => print_reminder(&store.cancel_reminder(&id, now)?),
        Cmd::Remind(RemindCmd::How { id, file, none }) => {
            let r = match (file, none) {
                (Some(file), _) => store.set_how(&id, Some(&read_how(&file)?), now)?,
                (None, true) => store.set_how(&id, None, now)?,
                (None, false) => store.reminder(&id)?,
            };
            match store.how_path(&r) {
                Some(path) => {
                    println!("{}: how to do it is in {}", r.id, path.display());
                    match std::fs::read_to_string(&path) {
                        Ok(text) => print!("{text}"),
                        Err(e) => println!("(it cannot be read: {e})"),
                    }
                }
                None => println!("{}: no file says how to do it", r.id),
            }
        }
        Cmd::Remind(RemindCmd::Due { now: at, json }) => {
            let at = match at {
                None => now,
                Some(s) => when::parse_utc(&s).ok_or(Fail {
                    code: "bad_time",
                    msg: format!("{s:?} is not a UTC time"),
                    hint: "use YYYY-MM-DDTHH:MM:SSZ",
                })?,
            };
            let due = store.due(at)?;
            if json {
                print_json(&due);
            } else {
                due.iter().for_each(print_reminder);
            }
        }
    }
    Ok(())
}

fn set_reminder(store: &mut Store, args: SetArgs, now: i64) -> Result<(), Fail> {
    let SetArgs { content, when, check, check_for, once, to, how } = args;
    let bot = owner(to)?;
    let how = how.as_deref().map(read_how).transpose()?;
    let (next_fire_at, every) = match (when.after, when.at, when.every) {
        (Some(d), _, _) => (later(now, &d)?, None),
        (_, Some(at), _) => {
            let t = when::parse_local(&at).ok_or(Fail {
                code: "bad_time",
                msg: format!("{at:?} is not a local time"),
                hint: "use \"YYYY-MM-DD HH:MM\"",
            })?;
            if t <= now {
                let msg = format!("{} is in the past", when::format_local(t));
                return Err(Fail { code: "bad_time", msg, hint: "give a later --at" });
            }
            (t, None)
        }
        (_, _, Some(spec)) => {
            let rule = Rule::parse(&spec).ok_or(Fail {
                code: "bad_rule",
                msg: format!("{spec:?} is not a repeat rule"),
                hint: "use 5m, 2h, 1d, daily@09:00 or weekly:1@09:00 (1 is Monday)",
            })?;
            let next = rule.next_after(now).ok_or(Fail {
                code: "bad_rule",
                msg: format!("{spec:?} next goes off past the year 9999"),
                hint: "give a shorter repeat",
            })?;
            (next, Some(rule))
        }
        (None, None, None) => unreachable!("clap requires one of --in, --at, --every"),
    };
    if check.is_some() && every.is_none() {
        return Err(StoreError::CheckNeedsEvery.into());
    }
    let check_until = match check_for.as_str() {
        "forever" => None,
        d if when::parse_duration(d).is_some_and(|s| s > CHECK_FOR_MAX) => {
            let msg = format!("--for {d} is longer than 90d");
            return Err(Fail { code: "bad_time", msg, hint: "give 90d or less, or forever" });
        }
        d => Some(later(now, d)?),
    };
    let mut baseline = None;
    let check = match check {
        None => None,
        Some(cmd) => {
            let out = check_exec::run(&cmd).map_err(|e| Fail {
                code: "check_failed",
                msg: e.to_string(),
                hint: "fix the command so it succeeds and prints what to watch, then set it again",
            })?;
            baseline = Some(out.stdout);
            Some((cmd, out.hash))
        }
    };
    let new = NewReminder { content, next_fire_at, every, check, check_once: once, check_until, bot, how };
    let r = store.add_reminder(&new, now)?;
    println!("{} set for {}: {}", r.id, new.bot, r.content);
    if let Some(path) = store.how_path(&r) {
        println!("how to do it: {}", path.display());
    }
    println!("next: {} local ({}), {}", when::format_local(next_fire_at), r.next_fire_at, rule_of(&r));
    if let Some(out) = baseline {
        let until = r.check_until.as_deref().map_or("forever".into(), local);
        let after = if r.check_once { ", or its first change" } else { "" };
        println!("checking until {until}{after}");
        println!("check baseline:\n{}", excerpt(&out, ECHO_CHARS));
    }
    Ok(())
}

/// `yonder send`: by the link the owner wrote on last (one revoked only
/// if none is linked, to say so), as `yonder wechat send` or `yonder
/// feishu send` would.
fn send(text: Option<String>, files: Vec<std::path::PathBuf>, to: Option<String>) -> Result<(), Fail> {
    not_a_worker()?;
    let bot = owner(to)?;
    let links = Store::open_default()?.links()?;
    let link = links.into_iter().filter(|l| l.bot == bot).max_by(|a, b| (a.state == "linked", &a.heard_at).cmp(&(b.state == "linked", &b.heard_at))).ok_or_else(|| Fail {
        code: "not_linked",
        msg: format!("{bot} is not linked to WeChat or Feishu"),
        hint: "link it: yonder wechat link <bot>, or yonder feishu link <bot>",
    })?;
    match link.platform.as_str() {
        "feishu" if !files.is_empty() => Err(Fail {
            code: "bad_input",
            msg: "files go only on WeChat, and the owner last wrote on Feishu".into(),
            hint: "send the text, saying where the file is on this computer",
        }),
        "feishu" => feishu_cmd::send(text, Some(bot)),
        _ => wechat_cmd::send(text, files, Some(bot)),
    }
}

/// The text of `file` (`-`: stdin), saying how to do a reminder.
fn read_how(file: &str) -> Result<String, Fail> {
    let read = if file == "-" { std::io::read_to_string(std::io::stdin()) } else { std::fs::read_to_string(file) };
    read.map_err(|e| Fail { code: "bad_input", msg: format!("{file}: {e}"), hint: "give a text file that says how to do it, or - for stdin" })
}

/// Who a reminder (or a message to the owner) is for: `--to`, else
/// `$YONDER_BOT` (set in a bot's terminal); a bot defined in bots/,
/// valid. A worker gets none: in a worker's terminal (`$YONDER_WORKER`)
/// it takes `--to`.
fn owner(to: Option<String>) -> Result<String, Fail> {
    let worker = std::env::var("YONDER_WORKER").ok().filter(|w| !w.is_empty());
    let name = match (to.filter(|n| !n.is_empty()), worker) {
        (Some(name), _) => name,
        (None, Some(w)) => {
            return Err(Fail { code: "no_bot", msg: format!("{w} is a worker, and gets no reminders"), hint: "add --to <bot> for one of the owner's bots" });
        }
        (None, None) => std::env::var("YONDER_BOT").ok().filter(|n| !n.is_empty()).ok_or(Fail {
            code: "no_bot",
            msg: "say which bot it is for".into(),
            hint: "add --to <bot> (in a bot's terminal it is that bot)",
        })?,
    };
    a_bot(&store::home_dir()?, &name)?;
    Ok(name)
}

/// The bot `name` in `home`, valid; a worker is not one.
fn a_bot(home: &std::path::Path, name: &str) -> Result<Bot, Fail> {
    match bot::find_in(home, Kind::Bot, name) {
        Err(e @ BotError::NotFound(..)) => match bot::elsewhere(home, Kind::Bot, name)? {
            Some(_) => Err(Fail { code: "not_a_bot", msg: format!("{name} is a worker"), hint: "reminders and chat are for bots; see yonder bot ls" }),
            None => Err(e.into()),
        },
        found => {
            let b = found?;
            valid(&b)?;
            Ok(b)
        }
    }
}

/// Saying something to the owner is a bot's: a worker (`$YONDER_WORKER`)
/// reports to whoever started it.
fn not_a_worker() -> Result<(), Fail> {
    match std::env::var("YONDER_WORKER").ok().filter(|w| !w.is_empty()) {
        Some(w) => Err(Fail { code: "worker", msg: format!("{w} is a worker: what goes to the owner in chat is for bots"), hint: "say it in your report to whoever started you (hc send)" }),
        None => Ok(()),
    }
}

fn status(store: &Store, json: bool) -> Result<(), Fail> {
    let dir = store::home_dir()?;
    let pid = daemon::running_pid(&dir).map_err(|e| Fail {
        code: "home",
        msg: format!("reading {}: {e}", daemon::lock_path(&dir).display()),
        hint: "check the permissions of Yonder's home",
    })?;
    let last = store.meta("last_tick_at")?;
    let (pending, lost) = (store.pending()?, store.lost()?);
    if json {
        let v = serde_json::json!({"running": pid.is_some(), "pid": pid, "last_tick_at": last, "pending": pending, "lost": lost});
        println!("{}", serde_json::to_string_pretty(&v).expect("plain data"));
        return Ok(());
    }
    match pid {
        Some(pid) => println!("daemon: running, pid {pid}"),
        None => println!("daemon: not running"),
    }
    match &last {
        Some(t) => println!("last round: {} local ({t})", local(t)),
        None => println!("last round: never"),
    }
    println!("pending deliveries: {pending}");
    println!("lost deliveries: {lost} (may or may not have arrived; never sent again)");
    Ok(())
}

fn service_plist() -> Result<(), Fail> {
    let config = Config::load_default().map_err(|e| Fail { code: "config", msg: e.to_string(), hint: "fix the config file" })?;
    let dir = store::home_dir()?;
    // This very yonder, as `yonder daemon`.
    let program = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| Fail {
        code: "no_program",
        msg: format!("where yonder runs from: {e}"),
        hint: "run yonder from a file that is still there",
    })?;
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let hc = Hc::bin(&config.hc.bin, &home);
    let mut env = vec![("PATH".to_string(), service::path_with(service::find_program(&hc).as_deref()))];
    env.push(("HOME".into(), home.display().to_string()));
    for key in ["YONDER_HOME", "YONDER_HC"] {
        if let Some(v) = std::env::var_os(key).filter(|v| !v.is_empty()) {
            env.push((key.into(), v.to_string_lossy().into_owned()));
        }
    }
    let log = dir.join("logs/yonderd.out");
    print!("{}", service::plist(&config.service.label, &program, &["daemon"], &env, &log));
    Ok(())
}

impl From<BotError> for Fail {
    fn from(e: BotError) -> Fail {
        let hint = match &e {
            BotError::BadName(_) => "use a-z, 0-9 and -, starting with a letter, at most 32",
            BotError::Exists(..) => "pick another name, or change the one there",
            BotError::Taken(..) => "pick another name, or move the one there",
            BotError::NotFound(Kind::Bot, _) => "see yonder bot ls",
            BotError::NotFound(Kind::Worker, _) => "see yonder worker ls",
            BotError::Link(_) => "make it a directory of its own, not a link",
            BotError::Io(..) => "check the permissions of Yonder's home",
        };
        Fail { code: e.code(), msg: e.to_string(), hint }
    }
}

fn bot_cmd(cmd: BotCmd) -> Result<(), Fail> {
    let home = match &cmd {
        BotCmd::Exec { home: Some(home), .. } => yonder_core::home::dir_from(Some(home.clone().into()), None).map_err(|e| Fail { code: "bad_input", msg: format!("--home: {e}"), hint: "not for typing yourself" })?,
        _ => store::home_dir()?,
    };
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

fn worker_cmd(cmd: WorkerCmd) -> Result<(), Fail> {
    let home = match &cmd {
        WorkerCmd::Exec { home: Some(home), .. } => yonder_core::home::dir_from(Some(home.clone().into()), None).map_err(|e| Fail { code: "bad_input", msg: format!("--home: {e}"), hint: "not for typing yourself" })?,
        _ => store::home_dir()?,
    };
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
            let (hc, mut live_wrong) = (live.then(hc_bots).transpose()?, false);
            let user_home = std::env::var_os("HOME");
            let codex_home = std::env::var_os("CODEX_HOME");
            for b in &all {
                let wrong = match (&hc, &b.def) {
                    (Some(hc), Some(def)) => exec::check_live(def, user_home.as_ref(), hc),
                    _ => Vec::new(),
                };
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
            if all.iter().any(|b| b.problems.iter().any(|p| p.level == Level::Error)) {
                return Err(Fail { code: invalid_code(kind), msg: format!("a {word}'s definition has errors"), hint: "fix what the error lines say" });
            }
            if live_wrong {
                return Err(Fail { code: "start_check", msg: format!("what a {word} needs to start is missing"), hint: "fix what the error lines say" });
            }
        }
        Def::Env(EnvCmd::Set { name, var }) => env_set(home, kind, &name, &var)?,
        Def::Exec { name, in_shell } => return start(home, kind, &name, in_shell),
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
    let mut both: Vec<&str> = found.iter().filter(|b| b.kind == Kind::Bot && found.iter().any(|w| w.kind == Kind::Worker && w.name == b.name)).map(|b| b.name.as_str()).collect();
    both.sort_unstable();
    both.dedup();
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

fn config() -> Result<Config, Fail> {
    Config::load_default().map_err(|e| Fail { code: "config", msg: e.to_string(), hint: "fix the config file" })
}

fn hc_bots() -> Result<HcBots, Fail> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    Ok(HcBots { bin: Hc::bin(&config()?.hc.bin, &home), stop: &NEVER })
}

/// hc for `bot exec`, as `hc_bots` finds it; when that is `hc` from a
/// PATH without it (an hc terminal has the core's short PATH), where hc
/// is installed (`exec::installed_hc`).
fn hc_here(home: &std::path::Path) -> Result<HcBots, Fail> {
    let config = Config::load(&yonder_core::home::config_path(home)).map_err(|e| Fail { code: "config", msg: e.to_string(), hint: "fix the config file" })?;
    let user_home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let mut hc = HcBots { bin: Hc::bin(&config.hc.bin, &user_home), stop: &NEVER };
    if hc.bin.as_os_str() == "hc"
        && !exec::on_path("hc", std::env::var_os("PATH").as_deref())
        && let Some(found) = exec::installed_hc(std::env::var_os("HOME").as_deref())
    {
        hc.bin = found;
    }
    Ok(hc)
}

/// The definition of a valid bot.
fn valid(b: &Bot) -> Result<&BotDef, Fail> {
    b.def.as_ref().ok_or_else(|| Fail {
        code: invalid_code(b.kind),
        msg: format!("{}: {}", b.name, first_error(b)),
        hint: match b.kind {
            Kind::Bot => "see yonder bot check",
            Kind::Worker => "see yonder worker check",
        },
    })
}

impl From<KeychainError> for Fail {
    fn from(e: KeychainError) -> Fail {
        let hint = match &e {
            KeychainError::BadValue(_) => "give it as printable ASCII on one line",
            KeychainError::BadName(_) => "use a keychain service name without spaces or quotes",
            KeychainError::Failed(_) => "check that the login keychain is unlocked",
        };
        Fail { code: e.code(), msg: e.to_string(), hint }
    }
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

/// A file the bot fills, made with `first` (and its folder) if it is not
/// there, and what it holds.
fn own_file(path: &std::path::Path, first: &str) -> Result<String, Fail> {
    use std::io::Write;
    let io = |e: std::io::Error| Fail { code: "home", msg: format!("{}: {e}", path.display()), hint: "check its permissions" };
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(io)?;
    }
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut f) => f.write_all(first.as_bytes()).map(|()| first.to_owned()).map_err(io),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => std::fs::read_to_string(path).map_err(io),
        Err(e) => Err(io(e)),
    }
}

/// A file a worker reads (made by nobody at its start), and what it holds.
fn read_only(path: &std::path::Path) -> Result<String, Fail> {
    std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Fail {
            code: "missing_file",
            msg: format!("{} is not there; a worker's start makes none of its files", path.display()),
            hint: "make it: yonder worker new makes SOUL.md and memory/MEMORY.md, a bot's start USER.md",
        },
        _ => Fail { code: "home", msg: format!("{}: {e}", path.display()), hint: "check its permissions" },
    })
}

/// Whether `cwd`, bot `b`'s, is one it gave and no other agy bot or
/// worker can be in: each other one running agy (only agy writes agy's
/// history) has a cwd of its own, another (as given and resolved). One
/// not read whole, or running agy without a cwd (in whatever folder it
/// was started from), and it is not known: it is not.
fn own_cwd(home: &std::path::Path, b: &Bot, cwd: Option<&std::path::Path>) -> bool {
    let Some(cwd) = cwd else {
        eprintln!("{}: no cwd of its own; it starts afresh", b.name);
        return false;
    };
    let user_home = std::env::var_os("HOME");
    let mut others = Vec::new();
    for kind in Kind::ALL {
        let Ok(all) = bot::list_in(home, kind) else {
            eprintln!("{}: whose its cwd is too is not known; it starts afresh", b.name);
            return false;
        };
        for o in all.iter().filter(|o| (o.kind, &o.name) != (b.kind, &b.name)) {
            let Some(def) = o.def.as_ref() else {
                eprintln!("{}: the {} {} is not read whole, so whether it runs agy in its cwd is not known; it starts afresh", b.name, o.kind.word(), o.name);
                return false;
            };
            if exec::program(&def.harness) != "agy" {
                continue;
            }
            match exec::cwd(def, user_home.as_ref()) {
                Ok(Some(theirs)) => others.push(theirs),
                _ => {
                    eprintln!("{}: the {} {} runs agy without a cwd of its own, maybe in this one; it starts afresh", b.name, o.kind.word(), o.name);
                    return false;
                }
            }
        }
    }
    let alone = exec::alone_in(cwd, &others);
    if !alone {
        eprintln!("{}: its cwd {} is another's too; it starts afresh", b.name, cwd.display());
    }
    alone
}

/// Why `name` does not start: the worker `worker` started it.
fn recursion(name: &str, worker: &str) -> Fail {
    Fail { code: "recursion", msg: format!("{name} would be started by the worker {worker}"), hint: "a worker starts no workers nor bots: it says in its report what should be started" }
}

/// Becomes the harness of bot (or worker, `kind`) `name`: refuses if a
/// worker started it (its terminal's parent is labelled `yonder.worker`,
/// or `$YONDER_WORKER` is set), or for a bot if it runs in another
/// terminal already, and whenever hc cannot say; labels its terminal
/// (taking the other kind's label away); writes its context
/// (`exec::context`, for a bot the manual's parts on WeChat and Feishu
/// only if it is linked there, for a worker its own manual) to `run/` in
/// Yonder's home (`exec::write_context`) and adds it (and for pi and agy
/// its SOUL.md, USER.md and memory/MEMORY.md) to the harness's system
/// prompt, with its env from the keychain and `YONDER_BOT`
/// (`YONDER_WORKER`; never both), in its cwd. A bot's missing files are
/// made; a worker's are not.
///
/// A bot or worker goes through its login shell first, holding nothing
/// (yonder runs itself again there, `in_shell`): a shell slow to start
/// holds no lock, label, start or folder (`agy_resume`). Then, under its lock (`exec::start_lock`), it
/// looks for another terminal of it, writes its start down
/// (`exec::starting_path`), labels its own and becomes its harness at
/// once: the lock goes with exec. Failing after its start is written,
/// that and its label go. Returns only on failure.
fn start(home: &std::path::Path, kind: Kind, name: &str, in_shell: bool) -> Result<(), Fail> {
    use std::os::unix::process::CommandExt;
    let b = bot::find_in(home, kind, name)?;
    let def = valid(&b)?;
    if let Some(worker) = std::env::var("YONDER_WORKER").ok().filter(|w| !w.is_empty()) {
        return Err(recursion(name, &worker));
    }
    let terminal = std::env::var("HC_TERMINAL_ID").ok().filter(|t| !t.is_empty()).ok_or_else(|| Fail {
        code: "no_terminal",
        msg: format!("{name} is not in an hc terminal: who started it, and where else it runs, are not known"),
        hint: "start it with hc run <name>, from Herdr or the app",
    })?;
    if !in_shell {
        let me = std::env::current_exe().map_err(|e| Fail { code: "exec_failed", msg: format!("where yonder is: {e}"), hint: "run yonder bot templates again" })?;
        let again: Vec<std::ffi::OsString> = vec![me.into(), kind.word().into(), "exec".into(), "--in-shell".into(), "--home".into(), home.into(), "--".into(), name.into()];
        let argv = exec::login_exec(again);
        let e = std::process::Command::new(&argv[0]).args(&argv[1..]).exec();
        return Err(Fail { code: "exec_failed", msg: format!("its login shell: {e}"), hint: "check SHELL" });
    }
    let linked: Vec<String> = match kind {
        Kind::Worker => Vec::new(),
        Kind::Bot => match Store::open(home).and_then(|s| s.links()) {
            Ok(links) => links.into_iter().filter(|l| l.bot == name && l.state == "linked").map(|l| l.platform).collect(),
            Err(e) => {
                eprintln!("warning: {name}: whether it is linked to WeChat or Feishu is not known ({e}); it starts without the manual's parts on them");
                vec![]
            }
        },
    };
    let keychain = Keychain::from_env();
    let mut values = Vec::new();
    for var in &def.env {
        match keychain.get(&keychain::account(name, var))? {
            Some(value) => values.push((var.as_str(), value)),
            None => {
                return Err(Fail { code: "env_missing", msg: var.clone(), hint: "keep it first: yonder bot env set <bot> <variable> < value-file" });
            }
        }
    }
    let (soul_path, user_path, memory_path) = (b.dir.join(exec::SOUL), home.join(exec::USER), exec::memory_path(&b.dir));
    let read = match kind {
        Kind::Worker => Some((read_only(&soul_path)?, read_only(&user_path)?, read_only(&memory_path)?)),
        Kind::Bot => None,
    };
    let hc = hc_here(home)?;
    match hc.started_by_worker(&terminal) {
        Ok(Some((_, worker))) => return Err(recursion(name, &worker)),
        Ok(None) => {}
        Err(e) => return Err(Fail { code: "recursion_unknown", msg: format!("whether a worker started {name} is not known ({e})"), hint: "it starts once hc says who started it; try again" }),
    }
    let run = home.join("run");
    let home_fail = |path: &std::path::Path, e: std::io::Error| Fail { code: "home", msg: format!("{}: {e}", path.display()), hint: "check the permissions of Yonder's home" };
    let mut labels = vec![exec::label_of(kind, name), format!("{}=", kind.other().label_key())];
    labels.extend(b.labels.iter().cloned());
    // A bot runs in one terminal: its messages and answers go to that one.
    // Its lock is held from looking for another until it becomes its
    // harness (let go at exec); hc not yet seeing its harness there, its
    // start is written down for the next one to see (`exec::occupied`).
    let starting = exec::starting_path(&run, name);
    let _lock = match kind {
        Kind::Worker => None,
        Kind::Bot => {
            let path = exec::start_lock(&run, name);
            let held = || Fail { code: "running_unknown", msg: format!("another start of {name} held its lock for {} s", START_PATIENCE.as_secs()), hint: "try again; whether it runs is not known" };
            Some(exec::Lock::take(&path, START_PATIENCE).map_err(|e| home_fail(&path, e))?.ok_or_else(held)?)
        }
    };
    if kind == Kind::Bot {
        let now = yonder_core::when::now();
        let holders = hc.holders(&exec::label_of(kind, name), Some(&terminal)).map_err(|e| Fail {
            code: "running_unknown",
            msg: format!("whether {name} already runs is not known ({e})"),
            hint: "it starts once hc says; try again",
        })?;
        let other = exec::occupied(&holders, std::fs::read_to_string(&starting).ok().as_deref(), now);
        if !other.is_empty() {
            return Err(Fail { code: "running", msg: format!("{name} already runs in {}", other.join(", ")), hint: "talk to it there (hc attach), or end it first (hc kill)" });
        }
        std::fs::write(&starting, format!("{terminal} {now}\n")).map_err(|e| home_fail(&starting, e))?;
    }
    if let Err(e) = hc.label(&terminal, &labels) {
        if kind == Kind::Bot {
            let _ = std::fs::remove_file(&starting);
        }
        return Err(Fail {
            code: "label_failed",
            msg: format!("{name}: its terminal is not labelled ({e})"),
            hint: "it starts only labelled, for reminders, the app and its next start to find it; try again",
        });
    }
    let mut owned = None;
    let failed = (|| -> Result<std::io::Error, Fail> {
        let (soul, user, memory) = match read {
            Some(read) => read,
            None => (own_file(&soul_path, "")?, own_file(&user_path, "")?, own_file(&memory_path, &bot::new_memory(name))?),
        };
        let manual = match kind {
            Kind::Worker => MANUAL_WORKER.to_owned(),
            Kind::Bot if linked.is_empty() => MANUAL.to_owned(),
            Kind::Bot => {
                let platforms: Vec<&str> = linked.iter().map(String::as_str).collect();
                let answers = !matches!(Harness::of(Some(exec::program(&def.harness))), Harness::Other);
                format!("{MANUAL}\n{}", chat_manual(&platforms, answers))
            }
        };
        let text = exec::context(kind, def, (&soul_path, &soul), (&user_path, &user), (&memory_path, &memory), &manual);
        let own = [soul_path.as_path(), &user_path, &memory_path];
        let file = exec::write_context(&run, name, &def.harness, &text, own).map_err(|e| home_fail(&run, e))?;
        let cwd = exec::cwd(def, std::env::var_os("HOME").as_ref()).map_err(|e| Fail { code: "bad_input", msg: e, hint: "fix cwd in its definition" })?;
        let here = match &cwd {
            Some(cwd) => cwd.clone(),
            None => std::env::current_dir().map_err(|e| Fail { code: "home", msg: format!("the current directory: {e}"), hint: "start it from a directory that exists" })?,
        };
        let mut trusted = vec![here.clone()];
        trusted.extend(here.canonicalize().ok().filter(|real| *real != here));
        let (mut argv, warnings) = exec::harness_argv(def, &file, &text, own, &trusted);
        for w in warnings {
            eprintln!("warning: {name}: {w}");
        }
        if exec::program(&def.harness) == "agy" {
            let (resumed, change) = agy_resume(home, &b, def, !linked.is_empty(), cwd.as_deref(), &here, (&hc, &terminal))?;
            owned = Some(change);
            if let Some(id) = resumed {
                eprintln!("{name}: going on with conversation {id}");
                argv.extend(["--conversation".to_owned(), id]);
            }
        }
        // In its login shell already: it becomes its harness.
        let argv: Vec<std::ffi::OsString> = argv.into_iter().map(Into::into).collect();
        let mut command = std::process::Command::new(&argv[0]);
        command.args(&argv[1..]).envs(values).env(kind.env(), name).env_remove(kind.other().env()).env("YONDER_HOME", home);
        // Its PWD the folder's own path, as a shell starting there has it,
        // not one handed down from where yonder ran.
        if let Some(cwd) = cwd {
            let pwd = cwd.canonicalize().unwrap_or_else(|_| cwd.clone());
            command.current_dir(&cwd).env("PWD", pwd);
        }
        Ok(command.exec())
    })();
    let fail = match failed {
        Ok(e) => Fail { code: "exec_failed", msg: format!("{}: {e}", def.harness), hint: "check the harness with yonder bot check --live" },
        Err(fail) => fail,
    };
    // Not started: nothing says it runs here, its lock still held; nor
    // that it ran agy in its folder.
    if let Some(owned) = owned {
        match exec::unown(&owned, OWNER_PATIENCE) {
            Ok(false) => eprintln!("warning: {}: written since by another start; left as it is", owned.path.display()),
            Ok(_) => {}
            Err(e) => eprintln!("warning: {}: not given back ({e})", owned.path.display()),
        }
    }
    if kind == Kind::Bot {
        if let Err(e) = std::fs::remove_file(&starting) {
            eprintln!("warning: {name}: {}: {e}", starting.display());
        }
        if let Err(e) = hc.label(&terminal, &[format!("{}=", kind.label_key())]) {
            eprintln!("warning: {name}: its terminal's {} label is not taken away ({e})", kind.label_key());
        }
    }
    Err(fail)
}

/// How long a start waits for another writing a folder's agy owner.
const OWNER_PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// The conversation agy goes on with for `b` (`def`), if any, and how it
/// wrote its folder's owner (`exec::Owning`), every start of agy writing
/// it and its line in the folder's `.live`. Only a bot the owner talks to
/// (kept, or `linked`) goes on, when its cwd is its own (`own_cwd`), no
/// other start of agy there may still run (its terminal live, labelled as
/// it was; hc not saying, it may), and its folder says it is its own:
/// agy's history knows a conversation only by its folder.
/// As written:
///
/// - a worker, or a bot it does not go on for: itself, or (a bot not
///   already) `unknown`; the ids the folder says to skip kept;
/// - a bot that goes on, the folder its own: itself, once what the folder
///   says to skip is on its skip list (`exec::skips`), going on with the
///   last one there unless skipped;
/// - its cwd another's too, or agy there another's still, whoever the
///   folder says: the last one there skipped, `unknown`;
/// - the folder another's, or `unknown`, its cwd its own: itself once the
///   last one there, and what is to be skipped, are skipped; else (history
///   not read, the skip list not read or written) `unknown`.
///
/// What a skip list does not take stays in the folder's file, for any bot
/// taking the folder to skip first.
#[allow(clippy::too_many_arguments)]
fn agy_resume(
    home: &std::path::Path,
    b: &Bot,
    def: &yonder_model::BotDef,
    linked: bool,
    cwd: Option<&std::path::Path>,
    here: &std::path::Path,
    (hc, terminal): (&HcBots, &str),
) -> Result<(Option<String>, exec::OwnerChange), Fail> {
    let run = home.join("run");
    let home_fail = |path: &std::path::Path, e: std::io::Error| Fail { code: "home", msg: format!("{}: {e}", path.display()), hint: "check the permissions of Yonder's home" };
    let me = format!("{}:{}", b.kind.word(), b.name);
    let path = exec::agy_owner_path(&run, here);
    let held = || home_fail(&path, std::io::Error::other(format!("held by another start for over {} s", OWNER_PATIENCE.as_secs())));
    // hc is asked before the folder's lock is taken, once a label (`.live`
    // is written whole); what it says holds for the starts it was asked
    // about, as of when it said it. A start written since runs.
    let seen = std::fs::read_to_string(path.with_extension("live")).map(|t| exec::parse_live(&t)).unwrap_or_default();
    let asked = holders_of(hc, seen.iter().filter(|r| r.terminal != terminal).filter_map(|r| exec::runner_label(&r.who)));
    let owning = exec::Owning::take(&path, OWNER_PATIENCE).map_err(|e| home_fail(&path, e))?.ok_or_else(held)?;
    let now = yonder_core::when::now();
    let (running, unsure) = exec::still_running(owning.running(), &seen, &asked, terminal);
    let mine = owning.who() == Some(me.as_str());
    let kept = owning.skips();
    let mut to_skip = kept.clone();
    let mut resumed = None;
    let who = if b.kind == Kind::Worker {
        me.clone()
    } else if !(def.keep || linked) {
        if mine { me.clone() } else { "unknown".to_owned() }
    } else {
        // agy's history, if read (not there: not known, as it may be gone
        // a while), and its last conversation in this folder.
        let history = std::env::var_os("HOME").and_then(|h| std::fs::read_to_string(std::path::PathBuf::from(h).join(exec::AGY_HISTORY)).ok());
        // Its folder is known by one path, as it is: agy's history says a
        // folder by a path, and what a link leads to changes.
        let real = here.canonicalize().ok().filter(|real| real == here);
        let last = history.as_deref().zip(real.as_ref()).and_then(|(h, real)| exec::agy_conversation(h, std::slice::from_ref(real)));
        let known = history.is_some();
        let skip_path = exec::skip_path(&run, &b.name);
        let skips = exec::skips(&skip_path).inspect_err(|e| eprintln!("warning: {}: {}: {e}; it starts afresh", b.name, skip_path.display())).ok();
        let others: Vec<String> = running.iter().filter(|r| r.who != me).map(|r| format!("{} in {}", r.who, r.terminal)).collect();
        if real.is_none() {
            eprintln!("{}: its cwd {} goes through a link; it starts afresh", b.name, here.display());
        }
        let alone = real.is_some()
            && own_cwd(home, b, cwd)
            && match (&unsure, others.is_empty()) {
                (Some(e), _) => {
                    eprintln!("{}: whether agy still runs in {} is not known ({e}); it starts afresh", b.name, here.display());
                    false
                }
                (None, false) => {
                    eprintln!("{}: agy still runs in {} as {}; it starts afresh", b.name, here.display(), others.join(", "));
                    false
                }
                (None, true) => true,
            };
        if !mine && let Some(o) = owning.who() {
            eprintln!("{}: agy last ran in {} as {o}; it starts afresh", b.name, here.display());
        }
        // A folder nobody wrote but where agy has a conversation (left by
        // a Yonder before it wrote folders, or by any other) is not its own
        // till that one is skipped.
        let own = alone && (mine || (owning.who().is_none() && known && last.is_none()));
        if !own {
            to_skip.extend(last.clone());
        }
        let mut seen = std::collections::BTreeSet::new();
        to_skip.retain(|id| seen.insert(id.clone()));
        let done: Vec<String>;
        (done, to_skip) = to_skip.into_iter().partition(|id| skips.is_some() && exec::skip(&skip_path, id).inspect_err(|e| eprintln!("warning: {}: {}: {e}", b.name, skip_path.display())).is_ok());
        if !to_skip.is_empty() {
            eprintln!("warning: {}: {} not on its skip list; the folder keeps them for any bot taking it to skip", b.name, to_skip.join(", "));
        }
        match (own, alone) {
            (true, _) if to_skip.is_empty() => {
                if let Some(skips) = &skips {
                    let marker = run.join(format!("{}.resume", b.name));
                    let last = last.filter(|id| !skips.contains(id) && !done.contains(id));
                    let (id, mark) = exec::resume(last, std::fs::read_to_string(&marker).ok().as_deref(), now);
                    std::fs::write(&marker, mark).map_err(|e| home_fail(&marker, e))?;
                    resumed = id;
                }
                me.clone()
            }
            (true, _) | (false, false) => "unknown".to_owned(),
            (false, true) if known && to_skip.is_empty() => me.clone(),
            (false, true) => {
                eprintln!("{}: what agy last had in {} is not known to be skipped; the folder is nobody's now", b.name, here.display());
                "unknown".to_owned()
            }
        }
    };
    // Each bot's skip list is its own: what the folder says to skip stays.
    let skips: Vec<String> = kept.into_iter().chain(to_skip).collect();
    let me = exec::Run { terminal: terminal.to_owned(), who: me, at: now, id: exec::Run::new_id() };
    let change = owning.set(&who, &skips, &running, &me).map_err(|e| home_fail(&path, e))?;
    Ok((resumed, change))
}

/// How long a start asks hc, all told, whether starts of agy in its folder
/// still run; those not asked by then are not known.
const ASK_PATIENCE: std::time::Duration = std::time::Duration::from_secs(20);

/// [`exec::Asked`] for each of `labels`, each asked once, all within
/// [`ASK_PATIENCE`].
fn holders_of(hc: &HcBots, labels: impl Iterator<Item = String>) -> exec::Asked {
    let until = std::time::Instant::now() + ASK_PATIENCE;
    let mut asked = exec::Asked::new();
    for label in labels {
        if asked.contains_key(&label) {
            continue;
        }
        let at = yonder_core::when::now();
        let said = match until.checked_duration_since(std::time::Instant::now()).filter(|left| !left.is_zero()) {
            Some(left) => hc.holders_within(&label, None, left),
            None => Err(format!("hc not asked about {label}: over {} s", ASK_PATIENCE.as_secs())),
        };
        asked.insert(label, (said, at));
    }
    asked
}

/// The end of yonderd's log.
fn show_log(lines: usize) -> Result<(), Fail> {
    let path = store::home_dir()?.join("logs").join("yonderd.log");
    println!("== yonderd.log (last {lines} lines) ==");
    match std::fs::read(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => println!("(none)"),
        Err(e) => println!("(cannot read it: {e})"),
        Ok(data) => {
            let text = String::from_utf8_lossy(&data);
            let kept: Vec<&str> = text.lines().collect();
            kept[kept.len().saturating_sub(lines)..].iter().for_each(|l| println!("{l}"));
        }
    }
    Ok(())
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

/// A ledger time as local `YYYY-MM-DD HH:MM`.
fn local(utc: &str) -> String {
    when::parse_utc(utc).map_or_else(|| utc.to_string(), when::format_local)
}

fn print_json<T: serde::Serialize>(items: &[T]) {
    println!("{}", serde_json::to_string_pretty(items).expect("plain data"));
}

fn print_reminder(r: &Reminder) {
    let mut extra = String::new();
    if r.due_at() != r.next_fire_at {
        extra += &format!("  snoozed until {}", local(r.due_at()));
    }
    if r.check_cmd.is_some() {
        let last = r.last_checked_at.as_deref().map_or("never".into(), local);
        extra += &format!("  [check: last {last}, {} failed", r.check_failures);
        if let Some(e) = r.check_error.as_ref().filter(|_| r.check_failures > 0) {
            extra += &format!(" ({e})");
        }
        extra += "]";
    }
    if let Some(how) = &r.how {
        extra += &format!("  [how: {}/{how}]", store::HOW_DIR);
    }
    let bot = r.bot.as_deref().unwrap_or("-");
    println!("{}  {:<9}  {}  {:<14}  {bot:<16}  {}{extra}", r.id, r.state, local(&r.next_fire_at), rule_of(r), r.content);
}

fn rule_of(r: &Reminder) -> &str {
    r.every.as_deref().unwrap_or("once")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each bot gets the pieces that hold for it, in order, each once.
    #[test]
    fn the_chat_manual_is_what_holds_for_the_bot() {
        let wechat = chat_manual(&["wechat"], true);
        assert!(wechat.starts_with("## Your owner in chat\n") && wechat.ends_with("`/new` starts you afresh.\n"), "{wechat}");
        assert!(wechat.contains("go back to them as") && wechat.contains("yonder send --file") && !wechat.contains("group="), "{wechat}");
        assert!(!wechat.contains("@@") && !wechat.contains("Nothing you say here reaches them"), "{wechat}");
        // A harness whose words are not sent back: it answers with yonder send.
        let other = chat_manual(&["feishu"], false);
        assert!(other.contains("Nothing you say here reaches them") && !other.contains("go back to them as"), "{other}");
        assert!(other.contains("group=<chat id>") && !other.contains("--file"), "{other}");
    }
}
