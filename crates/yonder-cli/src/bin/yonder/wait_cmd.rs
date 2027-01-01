//! `yonder wait` (ADR 0062): what a bot waits for, no model running.

use clap::Subcommand;
use yonder_core::Store;
use yonder_core::waits::{EVERY, Found, LONGEST, Look, NewWait, Wait};
use yonder_core::when;

use crate::matters_cmd::{DoneArgs, done};
use crate::{DURATION_HINT, Fail, NEVER, bad_duration, local, owner, print_json};

const SET_LIKE: &str = "Such as:
  yonder wait set 'PR 412 of example/app is merged' --every 10m --for 3d \\
    --when 's=$(gh pr view 412 -R example/app --json state -q .state) || exit 2; test \"$s\" = MERGED' \\
    --then 'pull main, build it, install it, and say what changed'";

#[derive(Subcommand)]
pub enum WaitCmd {
    /// Wait for something: a command is run now and then until it says it
    /// has come, and the bot is woken then, or once it is out of time.
    #[command(after_help = SET_LIKE)]
    Set {
        /// What it waits for, in words.
        what: String,
        /// The command that tells: exit 0 it has come, 1 not yet, anything
        /// else it can't tell. Run here, with this PATH and little else of
        /// this environment; once now, to see that it can.
        #[arg(long = "when", value_name = "COMMAND")]
        command: String,
        /// What to do once it came. It comes back as written here: write it
        /// for yourself with this conversation forgotten.
        #[arg(long)]
        then: String,
        /// How often it is run: 1m at least, 1d at most.
        #[arg(long, value_name = "DURATION", default_value = "10m")]
        every: String,
        /// How long to wait at most: 30d at most.
        #[arg(long = "for", value_name = "DURATION", default_value = "1d")]
        at_most: String,
        /// The bot that is woken. In a bot's terminal ($YONDER_BOT), that
        /// bot unless said otherwise; in a worker's, it must be said.
        #[arg(long, value_name = "BOT")]
        to: Option<String>,
    },
    /// List what is waited for.
    Ls {
        /// What no longer is too.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Wait for it no more.
    Cancel { id: String },
    /// Say what came of it, once the bot was woken and all of it is done.
    Done(DoneArgs),
}

pub fn wait(store: &mut Store, cmd: WaitCmd, now: i64) -> Result<(), Fail> {
    match cmd {
        WaitCmd::Set { what, command, then, every, at_most, to } => {
            let bot = owner(to)?;
            let secs = |d: &str| when::parse_duration(d).ok_or_else(|| bad_duration(d));
            let (every, at_most) = (secs(&every)?, secs(&at_most)?);
            if !EVERY.contains(&every) {
                return Err(Fail { code: "bad_time", msg: "--every is from 1m to 1d".into(), hint: DURATION_HINT });
            }
            if !(every..=LONGEST).contains(&at_most) {
                return Err(Fail { code: "bad_time", msg: "--for is from one --every to 30d".into(), hint: DURATION_HINT });
            }
            let look = look(command)?;
            let said = match look.run(&NEVER) {
                Some(Found::NotYet(said)) => said,
                Some(Found::Came(said)) => return Err(Fail { code: "came_already", msg: format!("{what}: it has come already: {said}"), hint: "go on; nothing is waited for" }),
                Some(Found::Unclear(why)) => return Err(Fail { code: "unclear", msg: format!("the command can't tell: {why}"), hint: "it must exit 1 while it has not come, 0 once it has" }),
                None => unreachable!("never stopped"),
            };
            // The look took a while.
            let now = when::now().max(now);
            let w = store.add_wait(&NewWait { bot, what, then, look, every, until: now + at_most }, &said, now)?;
            println!("{} set for {}: {}", w.id, w.bot, w.what);
            println!("not come yet; run every {} until {} local. End your turn: you are woken by a message", span(every), local(&w.until));
        }
        WaitCmd::Ls { all, json } => {
            let waits = store.waits(all)?;
            if json {
                print_json(&waits);
            } else if waits.is_empty() {
                println!("nothing is waited for");
            } else {
                waits.iter().for_each(print_wait);
            }
        }
        WaitCmd::Cancel { id } => print_wait(&store.cancel_wait(&id, now)?),
        WaitCmd::Done(args) => done(store, args, now)?,
    }
    Ok(())
}

/// `command`, to be run here with this PATH.
fn look(command: String) -> Result<Look, Fail> {
    let bad = |msg: String, hint| Fail { code: "bad_input", msg, hint };
    let cwd = std::env::current_dir().map_err(|e| bad(format!("the folder: {e}"), "run it in a folder that is there"))?;
    let text = |what: &str, s: std::ffi::OsString| s.into_string().map_err(|_| bad(format!("{what} is not UTF-8"), "change it for this command"));
    Ok(Look { command, cwd: text("the folder's name", cwd.into_os_string())?, path: text("PATH", std::env::var_os("PATH").unwrap_or_default())? })
}

/// Seconds as `--every` takes them.
fn span(secs: i64) -> String {
    let parts = [(secs / 86_400, "d"), (secs % 86_400 / 3600, "h"), (secs % 3600 / 60, "m"), (secs % 60, "s")];
    parts.iter().filter(|(n, _)| *n > 0).map(|(n, unit)| format!("{n}{unit}")).collect()
}

fn print_wait(w: &Wait) {
    println!("{}  {:<9}  until {}  {:<16}  {}", w.id, w.state, local(&w.until), w.bot, w.what);
    println!("    every {}, last {}: {}", span(w.every), local(&w.looked_at), w.said.lines().next().unwrap_or("(printed nothing)"));
    if let Some(since) = &w.unclear_since {
        println!("    can't tell since {}", local(since));
    }
}
