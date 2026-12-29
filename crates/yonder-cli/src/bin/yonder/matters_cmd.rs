//! `yonder ask`, `yonder remind done` and `yonder matters` (ADR 0060):
//! what the owner follows, and what the phone's Tasks page reads and does.

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use yonder_core::Store;
use yonder_core::matters::{Ask, Came, Close, NewAsk, Run};

use crate::{Fail, local, not_a_worker, talks};

#[derive(Subcommand)]
pub enum AskCmd {
    /// Ask the owner for something: their phone tells them, and their
    /// answer comes back as a message.
    Set {
        question: String,
        /// What they need to know to answer.
        #[arg(long)]
        why: Option<String>,
        /// An answer to choose; again for more (4 at most), the one you
        /// would pick first. They can always answer in their own words.
        #[arg(long = "option", value_name = "ANSWER")]
        options: Vec<String>,
        /// A file with more on it.
        #[arg(long)]
        file: Option<PathBuf>,
        /// Who asks: a bot, or the conversation at a terminal (t5). Whoever
        /// sets it, unless said otherwise.
        #[arg(long, value_name = "WHO")]
        to: Option<String>,
    },
    /// The owner answered it in chat, in these words.
    Told { id: String, answer: String },
    /// It needs no answer any more: why.
    Withdraw { id: String, why: String },
    /// What came of it, once it was answered.
    Note { id: String, came: String },
    /// The owner's answer (stdin without ANSWER), sent to its bot; what
    /// their phone does.
    Answer { id: String, answer: Option<String> },
    /// The owner wants no more of it: its bot is told so.
    Dismiss { id: String },
}

#[derive(Args)]
pub struct DoneArgs {
    id: String,
    /// What came of it, in one line.
    #[arg(required_unless_present = "nothing_new")]
    said: Option<String>,
    /// All went well, and there is nothing new: kept, the owner not told.
    #[arg(long, conflicts_with = "failed")]
    nothing_new: bool,
    /// It could not be done.
    #[arg(long)]
    failed: bool,
    /// Its report.
    #[arg(long)]
    file: Option<PathBuf>,
}

/// `file` as it is found from anywhere; it must be there.
pub fn there(file: Option<&Path>) -> Result<Option<String>, Fail> {
    file.map(|f| f.canonicalize().map(|p| p.display().to_string()).map_err(|e| Fail { code: "bad_input", msg: format!("{}: {e}", f.display()), hint: "give a file that is there" })).transpose()
}

pub fn done(store: &mut Store, args: DoneArgs, now: i64) -> Result<(), Fail> {
    let came = match (args.nothing_new, args.failed) {
        (true, _) => Came::Nothing,
        (_, true) => Came::Failed,
        _ => Came::Done,
    };
    let (said, file) = (args.said.as_deref(), there(args.file.as_deref())?);
    let var = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
    // A worker started for it says so for itself; anyone else, for its bot.
    let own = match var("YONDER_WORKER").and(var("HC_TERMINAL_ID")) {
        Some(at) => store.end_shift(&args.id, &at, came, said, file.as_deref(), now)?,
        None => false,
    };
    if !own {
        store.end_run(&args.id, came, said, file.as_deref(), now)?;
    }
    println!("{}: kept", args.id);
    Ok(())
}

pub fn ask(store: &mut Store, cmd: AskCmd, now: i64) -> Result<(), Fail> {
    let ask = match cmd {
        AskCmd::Set { question, why, options, file, to } => {
            not_a_worker()?;
            let bot = talks(to)?.ok_or(Fail { code: "no_bot", msg: "say who asks".into(), hint: "add --to <bot>, or an agent's terminal (t5)" })?;
            let new = NewAsk { bot, question, why, options, file: there(file.as_deref())? };
            let ask = store.add_ask(&new, now)?;
            println!("{} asked; the answer comes to {} as a message", ask.id, ask.bot.trim_start_matches('@'));
            return Ok(());
        }
        AskCmd::Told { id, answer } => store.close_ask(&id, Close::Told(&answer), now)?,
        AskCmd::Withdraw { id, why } => store.close_ask(&id, Close::Withdraw(&why), now)?,
        AskCmd::Note { id, came } => store.note_ask(&id, &came)?,
        AskCmd::Answer { id, answer } => {
            let answer = match answer {
                Some(a) => a,
                None => std::io::read_to_string(std::io::stdin()).map_err(|e| Fail { code: "bad_input", msg: format!("stdin: {e}"), hint: "give the answer as text" })?,
            };
            store.close_ask(&id, Close::Answer(&answer), now)?
        }
        AskCmd::Dismiss { id } => store.close_ask(&id, Close::Dismiss, now)?,
    };
    print_ask(&ask);
    Ok(())
}

pub fn matters(store: &Store, days: u32, json: bool, had: Option<&str>, now: i64) -> Result<(), Fail> {
    let since = now - i64::from(days) * 86_400;
    if json {
        let all = store.followed(since, now)?;
        if had.is_some_and(|had| all["mark"] == had) {
            println!("{{\"same\":true}}");
        } else {
            println!("{all}");
        }
        return Ok(());
    }
    let (asks, runs) = (store.asks(since)?, store.runs(since, now)?);
    if asks.is_empty() && runs.is_empty() {
        println!("nothing in {days} days");
    }
    asks.iter().for_each(print_ask);
    runs.iter().for_each(print_run);
    Ok(())
}

fn print_ask(a: &Ask) {
    println!("{}  {:<9}  {}  {:<16}  {}", a.id, a.state, local(a.closed_at.as_deref().unwrap_or(&a.asked_at)), a.bot, a.question);
    for (what, said) in [("answer", &a.answer), ("came of it", &a.came), ("file", &a.file)] {
        if let Some(said) = said {
            println!("    {what}: {said}");
        }
    }
    if a.sent.as_deref() == Some("undelivered") {
        println!("    never told: the conversation that asked is closed");
    }
}

fn print_run(r: &Run) {
    println!("{}  {:<9}  {}  {:<16}  {}", r.reminder, r.state, local(&r.due_at), r.bot, r.said.as_deref().unwrap_or(&r.content));
    if let Some(file) = &r.file {
        println!("    file: {file}");
    }
}
