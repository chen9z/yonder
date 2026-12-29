//! `yonder`: reminders, kept in the ledger in Yonder's home
//! `$YONDER_HOME` (default `~/.yonder`), each delivered to the bot it is
//! for, with what came of it; what bots ask of the owner, and what they
//! wait for; the bots and workers defined there, started by hc from the
//! templates `yonder bot templates` writes; and `yonder daemon`, which fires the
//! reminders. On failure it
//! exits non-zero with one line on stderr: a stable code, what went wrong
//! and what to do next, such as `bad_time: ...; give a later --at`.

use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use clap::{Args, Parser, Subcommand};
use yonder_core::bot::{self, Bot, BotError, Kind};
use yonder_core::config::Config;
use yonder_core::edit::{self, EditError};
use yonder_core::exec;
use yonder_core::hc::{Hc, HcBots, NotRestarted};
use yonder_core::keychain::KeychainError;
use yonder_core::when::{self, Rule};
use yonder_core::{NewReminder, Store, StoreError, daemon, home, service, store};
use yonder_model::Reminder;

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
    if platforms.contains(&"wechat") {
        names.push("wechat");
    }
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
mod defs_cmd;
mod exec_cmd;
mod job_cmd;
mod matters_cmd;
mod wait_cmd;
mod wechat_cmd;

/// hc calls from `yonder` are never stopped early, only timed out.
static NEVER: AtomicBool = AtomicBool::new(false);

#[derive(Parser)]
#[command(name = "yonder", version, about = "Reminders for your bots, and the bots' SOUL.md, USER.md and memory, on hc")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Reminders: once or repeating.
    #[command(subcommand)]
    Remind(RemindCmd),
    /// What a bot asks of the owner: something only they can decide or do.
    #[command(subcommand)]
    Ask(matters_cmd::AskCmd),
    /// What a bot waits for: a command run now and then, no model running,
    /// until it says it has come; the bot is woken then.
    #[command(subcommand)]
    Wait(wait_cmd::WaitCmd),
    /// What the owner hands over: who does it, how it goes, and whether it
    /// is done.
    #[command(subcommand)]
    Job(job_cmd::JobCmd),
    /// What waits for the owner, what they handled, and what came of the
    /// reminders that went off.
    Matters {
        /// How far back.
        #[arg(long, default_value_t = 14)]
        days: u32,
        #[arg(long)]
        json: bool,
        /// Only if it isn't what had this `mark`: else `{"same":true}`.
        #[arg(long, requires = "json", hide = true)]
        had: Option<String>,
    },
    /// Internal: a reminder (by its id), a worker or a bot (by its name) as the
    /// owner's phone changes it, as JSON: without it, how it is now.
    #[command(hide = true)]
    Edit {
        id: String,
        to: Option<String>,
    },
    /// Internal: the bot talked to first on every device, as the owner
    /// chooses it there; '' for none.
    #[command(hide = true)]
    Lead { bot: String },
    /// Internal: when a repeat rule or a local time next goes off.
    #[command(hide = true)]
    Next { when: String },
    /// The daemon's state, and a launchd plist that runs it.
    #[command(subcommand)]
    Ctl(CtlCmd),
    /// Run in the background: fire reminders, deliver each to its bot.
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
    /// Serve the web page (the agents, a conversation with each) at
    /// LISTEN, this computer's own address or the tailnet's
    /// (100.x.y.z:4200); the daemon serves it too, at [web] listen in the
    /// config. Whoever reaches it is taken for the owner: no token.
    Serve {
        #[arg(long)]
        listen: String,
    },
    /// An agent's session as its conversation, for a screen (the phone):
    /// JSON Lines, header to end; pass the log's cursor back next time
    /// and only what changed comes.
    #[command(hide = true)]
    Feed(FeedArgs),
    /// For a screen: what it looks at (a JSON line on stdin each time that
    /// changes), told as it changes (JSON Lines), till stdin closes.
    #[command(hide = true)]
    Follow,
    /// Send text (TEXT, or stdin without it) to the bot's owner, where it
    /// is linked (WeChat). --file sends a picture or a file after it. Not
    /// from a worker.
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
    /// Start a bot again, for what was changed in its bot.toml or SOUL.md:
    /// its terminal is ended, and a new one started. Not while it is at
    /// work. One in agy that is kept or linked goes on with its
    /// conversation; the others begin a new one.
    Restart { name: String },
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
    /// Have a reminder go off now too, to see that it can be done; its own
    /// time stays.
    Now { id: String },
    /// Keep a reminder quiet for a while from now.
    Snooze {
        id: String,
        /// How long: 30m, 2h, 1d, 1h30m.
        #[arg(long, value_name = "DURATION")]
        by: String,
    },
    /// Cancel a reminder.
    Cancel { id: String },
    /// Say what came of a reminder that went off, once all of it is done.
    Done(matters_cmd::DoneArgs),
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
struct FeedArgs {
    /// Whose session it is: pi, claude, codex or agy.
    #[arg(long)]
    harness: String,
    /// Its terminal: `t7`, or `machine/t7` on another machine.
    #[arg(long, default_value = "")]
    terminal: String,
    /// The terminal's process.
    #[arg(long)]
    pid: Option<u32>,
    /// Its terminal's turn: its session is looked for again each turn.
    #[arg(long, default_value_t = 0)]
    turn: u64,
    #[arg(long, default_value = "")]
    cursor: String,
    /// Lines further back too.
    #[arg(long)]
    earlier: bool,
    /// One tool call, whole (what it was given and gave back), by its id;
    /// several, each with its own --call.
    #[arg(long)]
    call: Vec<String>,
    /// Only the last thing said, cut short (for a list of conversations).
    #[arg(long)]
    last: bool,
}

#[derive(Args)]
struct SetArgs {
    content: String,
    #[command(flatten)]
    when: When,
    /// The bot it is delivered to. In a bot's terminal ($YONDER_BOT), that
    /// bot unless said otherwise; in a worker's, it must be said.
    #[arg(long, value_name = "BOT")]
    to: Option<String>,
    /// How to do it, from this file (- for stdin): kept as
    /// reminders/<id>.md in Yonder's home, and delivered with it each time
    /// as that file says then.
    #[arg(long, value_name = "FILE")]
    how: Option<String>,
    /// The worker that does it, started anew each time: the bot is told
    /// what it found, or that it could not be done; nothing new is only
    /// kept.
    #[arg(long, value_name = "WORKER")]
    by: Option<String>,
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
            StoreError::NotFound("ask", _) => "see yonder matters",
            StoreError::NotFound("job", _) => "see yonder job ls --all",
            StoreError::NotFound("wait", _) => "see yonder wait ls --all",
            StoreError::NotFound(..) => "see yonder remind ls --all",
            StoreError::WrongState { id, .. } if id.starts_with("Q-") => "see yonder matters",
            StoreError::WrongState { id, .. } if id.starts_with("J-") => "see yonder job ls --all",
            StoreError::WrongState { id, .. } if id.starts_with("W-") => "see yonder wait ls --all and yonder matters",
            StoreError::WrongState { want: "open", .. } => "each time it goes off is told of once; see yonder matters",
            StoreError::WrongState { want: "over", .. } => "try again once it is; see yonder matters",
            StoreError::WrongState { .. } => "only active reminders change",
            StoreError::TooMany(..) => "leave some out: the owner can always answer in their own words",
            StoreError::Secret(_) => "read it from the keychain or a file inside the command",
            StoreError::Empty(_) => "give it some text",
            StoreError::TooLong(..) => "say it in fewer words; details can go in a file it names",
            StoreError::Home(home::HomeError::Relative(_)) => home::ABSOLUTE,
            StoreError::Home(_) | StoreError::Dir(..) => "set YONDER_HOME to a writable directory",
            StoreError::TooNew(_) => "use a newer yonder",
            StoreError::TooOld(_) => "bring it up to version 20 with a yonder from before version 21 first",
            StoreError::Part(_) => "yonder job show <id> has the whole and its parts",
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
        Cmd::Bot(cmd) => return defs_cmd::bot_cmd(cmd),
        Cmd::Worker(cmd) => return defs_cmd::worker_cmd(cmd),
        Cmd::Log { lines } => return show_log(lines),
        Cmd::Serve { listen } => return serve(&listen),
        Cmd::Feed(args) => return feed(args),
        Cmd::Follow => return follow(),
        Cmd::Send { text, files, to } => return send(text, files, to),
        Cmd::Wechat(WechatCmd::Link { name }) => return wechat_cmd::link(&name),
        Cmd::Wechat(WechatCmd::Send { text, files, to }) => return wechat_cmd::send(text, files, to),
        Cmd::Wechat(WechatCmd::Ls { json }) => return wechat_cmd::ls(json),
        Cmd::Wechat(WechatCmd::Unlink { name }) => return wechat_cmd::unlink(&name),
        Cmd::Manual => {
            print!("{MANUAL}\n{}", chat_manual(&["wechat"], true));
            return Ok(());
        }
        cmd => cmd,
    };
    let mut store = Store::open_default()?;
    let now = when::now();
    match cmd {
        Cmd::Remind(RemindCmd::Set(args)) => set_reminder(&mut store, args, now)?,
        Cmd::Ctl(CtlCmd::Status { json }) => status(&store, json)?,
        Cmd::Ctl(CtlCmd::ServicePlist) | Cmd::Daemon { .. } | Cmd::Bot(_) | Cmd::Worker(_) | Cmd::Manual | Cmd::Log { .. } | Cmd::Send { .. } | Cmd::Wechat(_) | Cmd::Feed { .. } | Cmd::Follow | Cmd::Serve { .. } => {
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
        Cmd::Remind(RemindCmd::Now { id }) => {
            if let Some(w) = std::env::var("YONDER_WORKER").ok().filter(|w| !w.is_empty()) {
                return Err(Fail { code: "worker", msg: format!("{w} is a worker, and has no reminder go off"), hint: "say in your report what should be run" });
            }
            let r = store.fire_now(&id, now)?;
            println!("{}{} goes off now; its own time stays {} local", r.id, done_by(&r), local(r.due_at()));
        }
        Cmd::Edit { id, to: None } => println!("{}", edit::read(&store, &id)?),
        Cmd::Edit { id, to: Some(to) } => {
            let to = serde_json::from_str(&to).map_err(|e| Fail { code: "bad_input", msg: e.to_string(), hint: "give what yonder edit <id> printed, changed" })?;
            let user_home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(std::path::PathBuf::from);
            println!("{}", edit::write(&mut store, &id, &to, user_home.as_deref(), now)?);
        }
        Cmd::Lead { bot } => edit::choose_lead(&yonder_core::home::dir().map_err(|e| Fail { code: "home", msg: e.to_string(), hint: "set HOME" })?, &bot)?,
        Cmd::Next { when } => println!("{}", edit::next_said(&when, now)?),
        Cmd::Remind(RemindCmd::Done(args)) => matters_cmd::done(&mut store, args, now)?,
        Cmd::Ask(cmd) => matters_cmd::ask(&mut store, cmd, now)?,
        Cmd::Wait(cmd) => wait_cmd::wait(&mut store, cmd, now)?,
        Cmd::Job(cmd) => job_cmd::job(&mut store, cmd, now)?,
        Cmd::Matters { days, json, had } => matters_cmd::matters(&store, days, json, had.as_deref(), now)?,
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
    let SetArgs { content, when, to, how, by: worker } = args;
    let bot = owner(to)?;
    if let Some(name) = &worker {
        defs_cmd::valid(&bot::find_in(&store::home_dir()?, Kind::Worker, name)?)?;
    }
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
    let new = NewReminder { content, next_fire_at, every, bot, how, worker };
    let r = store.add_reminder(&new, now)?;
    println!("{} set for {}{}: {}", r.id, new.bot, done_by(&r), r.content);
    if let Some(path) = store.how_path(&r) {
        println!("how to do it: {}", path.display());
    }
    println!("next: {} local ({}), {}", when::format_local(next_fire_at), r.next_fire_at, rule_of(&r));
    if r.worker.is_some() {
        println!("see now that it can be done: yonder remind now {}", r.id);
    }
    Ok(())
}

/// `yonder send`: as `yonder wechat send` would, once the bot has a link
/// (a revoked one too, to say so).
fn send(text: Option<String>, files: Vec<std::path::PathBuf>, to: Option<String>) -> Result<(), Fail> {
    not_a_worker()?;
    let bot = owner(to)?;
    if !Store::open_default()?.links()?.iter().any(|l| l.bot == bot && l.platform == "wechat") {
        return Err(Fail { code: "not_linked", msg: format!("{bot} is not linked to WeChat"), hint: "link it: yonder wechat link <bot>" });
    }
    wechat_cmd::send(text, files, Some(bot))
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
            defs_cmd::valid(&b)?;
            Ok(b)
        }
    }
}

/// Who leads a job or asks the owner something, as Yonder finds them later:
/// a bot, or the conversation at a terminal (`t5`), kept as `@t5`
/// (ADR 0077). Unless named, whoever this is run by; None: a shell.
fn talks(name: Option<String>) -> Result<Option<String>, Fail> {
    let home = store::home_dir()?;
    let var = |k| std::env::var(k).ok().filter(|v: &String| !v.is_empty());
    let at = |t: &str| hc_for(&home)?.agent_at(t).map_err(|msg| Fail { code: "no_agent", msg, hint: "say a bot (yonder bot ls) or an agent's terminal (hc ls)" });
    let Some(name) = name.filter(|n| !n.is_empty()).or_else(|| var("YONDER_BOT")) else {
        return var("HC_TERMINAL_ID").map_or(Ok(None), |t| at(&t));
    };
    let terminal = name.trim_start_matches('@');
    let digits = terminal.rsplit('/').next().and_then(|t| t.strip_prefix('t')).unwrap_or_default();
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || bot::find_in(&home, Kind::Bot, &name).is_ok() {
        return a_bot(&home, &name).map(|_| Some(name));
    }
    match at(terminal)? {
        Some(who) => Ok(Some(who)),
        None => Err(Fail { code: "no_agent", msg: format!("no agent runs at {terminal}"), hint: "say a bot (yonder bot ls) or an agent's terminal (hc ls)" }),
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

impl From<EditError> for Fail {
    fn from(e: EditError) -> Fail {
        match e {
            EditError::Store(e) => e.into(),
            EditError::Bot(e) => e.into(),
            EditError::Restart(NotRestarted::Ended(..)) => Fail { code: e.code(), msg: e.to_string(), hint: "mend what is wrong, then the same again" },
            e => Fail { code: e.code(), msg: e.to_string(), hint: "nothing was changed" },
        }
    }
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

/// `yonder serve`: the web page, until it is stopped.
fn serve(listen: &str) -> Result<(), Fail> {
    let home = yonder_core::home::dir().map_err(|e| Fail { code: "home", msg: e.to_string(), hint: "set HOME" })?;
    let hc = hc_for(&home)?;
    let server = yonder_core::web::listen(listen).map_err(|msg| Fail { code: "listen", msg, hint: "give this computer's own address (127.0.0.1) or its tailnet one (tailscale ip -4), with a port" })?;
    eprintln!("the web page is at http://{listen}");
    yonder_core::web::serve(server, yonder_core::web::Web { hc: hc.bin, home, stop: &NEVER, screens: Default::default() });
    Ok(())
}

/// `yonder feed`: the answer's lines, whatever it says (an `error` line
/// is its failure, the exit 0: herdc_transcript::feed).
fn feed(args: FeedArgs) -> Result<(), Fail> {
    use herdc_transcript::feed::{Asked, Cursor};
    let harness = herdc_transcript::Harness::of(&args.harness).ok_or_else(|| Fail { code: "usage", msg: format!("no harness {:?}", args.harness), hint: "pi, claude, codex or agy" })?;
    let asked = Asked { harness, terminal: args.terminal, pid: args.pid, turn: args.turn, cursor: Cursor::decode(&args.cursor), earlier: args.earlier, calls: args.call, last: args.last };
    let home = yonder_core::home::dir().map_err(|e| Fail { code: "home", msg: e.to_string(), hint: "set HOME" })?;
    let outs = yonder_core::feed::answer(&hc_for(&home)?, &NEVER, &asked);
    let mut out = String::new();
    for o in outs {
        out.push_str(&serde_json::to_string(&o).unwrap_or_default());
        out.push('\n');
    }
    print!("{out}");
    Ok(())
}

fn follow() -> Result<(), Fail> {
    use std::io::{BufRead, Write};
    use yonder_core::follow::{Follow, Word};
    let home = yonder_core::home::dir().map_err(|e| Fail { code: "home", msg: e.to_string(), hint: "set HOME" })?;
    let (to, words) = std::sync::mpsc::channel();
    let looks = to.clone();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            // Another version's word: what is looked at stays.
            let Ok(l) = serde_json::from_str(&line) else { continue };
            if looks.send(Word::Looks(l)).is_err() {
                break;
            }
        }
        let _ = looks.send(Word::Gone);
    });
    let mut out = std::io::stdout().lock();
    let mut tell = |told: &_| {
        let mut line = serde_json::to_vec(told)?;
        line.push(b'\n');
        out.write_all(&line)?;
        out.flush()
    };
    // Its screen gone, there is nobody to tell why.
    let _ = Follow { hc: &hc_for(&home)?, home: &home }.run(to, words, &mut tell);
    Ok(())
}

fn config_of(home: &std::path::Path) -> Result<Config, Fail> {
    Config::load(&yonder_core::home::config_path(home)).map_err(|e| Fail { code: "config", msg: e.to_string(), hint: "fix the config file" })
}

/// hc as Yonder's home `home` configures it (its config, not one a
/// profile's YONDER_HOME names); when that is `hc` from a PATH without it
/// (an hc terminal has the core's short PATH), where hc is installed
/// (`exec::installed_hc`).
fn hc_for(home: &std::path::Path) -> Result<HcBots, Fail> {
    let config = config_of(home)?;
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
    if let Some(how) = &r.how {
        extra += &format!("  [how: {}/{how}]", store::HOW_DIR);
    }
    let bot = format!("{}{}", r.bot.as_deref().unwrap_or("-"), done_by(r));
    println!("{}  {:<9}  {}  {:<14}  {bot:<16}  {}{extra}", r.id, r.state, local(&r.next_fire_at), rule_of(r), r.content);
}

fn done_by(r: &Reminder) -> String {
    r.worker.as_ref().map(|w| format!(", by {w}")).unwrap_or_default()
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
        let other = chat_manual(&["wechat"], false);
        assert!(other.contains("Nothing you say here reaches them") && !other.contains("go back to them as"), "{other}");
    }
}
