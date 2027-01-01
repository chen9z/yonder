//! `yonder job` (ADR 0063): what the owner hands over.

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use yonder_core::bot::{self, Kind};
use yonder_core::jobs::{By, Doer, Job, Judge, NewJob};
use yonder_core::waits::Look;
use yonder_core::{Store, store};

use crate::matters_cmd::there;
use crate::{Fail, defs_cmd, hc_for, local, print_json};

#[derive(Subcommand)]
pub enum JobCmd {
    /// Take on what the owner hands over: something not answered on the spot.
    New(NewArgs),
    /// Have WHO do it: a worker (started for it), a bot, a terminal (t5),
    /// or "me".
    Give { id: String, who: String },
    /// Hand it in, all of it done: it is checked then.
    Done {
        id: String,
        /// What came of it, in one line, for the owner.
        said: String,
        /// What there is to look at.
        #[arg(long)]
        file: Option<PathBuf>,
    },
    /// Say how it goes, or what it is stuck at.
    Say { id: String, said: String },
    /// It is done: how you know.
    Ok {
        id: String,
        why: Option<String>,
        /// The owner said so, in these words.
        #[arg(long)]
        owner: bool,
    },
    /// It is not done: back to whoever did it, with what is wrong (stdin
    /// without WHY).
    Back {
        id: String,
        why: Option<String>,
        /// The owner said so, in these words.
        #[arg(long)]
        owner: bool,
    },
    /// Say something to whoever does a job: to one at another part of the
    /// same whole, a question.
    Tell { id: String, said: String },
    /// Only the owner can tell whether it is done: show it to them.
    ToOwner { id: String },
    /// The owner said more on it: their words, which hold over earlier ones.
    Add { id: String, said: String },
    /// Another check: the one it was given stays on record. Run here.
    Check { id: String, command: String },
    /// The owner wants no more of it: whoever does it stops, undoing nothing.
    Drop { id: String },
    /// List the jobs.
    Ls {
        /// Those over too.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// One job, and all that happened to it.
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
pub struct NewArgs {
    /// What it is, in a few words.
    title: String,
    /// The owner's words, as they said them (a part has the whole's).
    #[arg(long, required_unless_present = "part_of", conflicts_with = "part_of", default_value = "", hide_default_value = true)]
    said: String,
    /// How it is known to be done.
    #[arg(long, value_name = "WHAT")]
    good: String,
    /// The command that tells: exit 0 it is done. Yonder runs it, here (or
    /// in --cwd), with this PATH, once it is handed in.
    #[arg(long, value_name = "COMMAND")]
    check: Option<String>,
    /// Only the owner can tell (how it looks or reads), or wants to see it.
    #[arg(long)]
    owner_judges: bool,
    /// What whoever does it needs to know besides, from this file (- for
    /// stdin).
    #[arg(long, value_name = "FILE")]
    brief: Option<String>,
    /// Where it is done, else here.
    #[arg(long)]
    cwd: Option<PathBuf>,
    /// Who does it, as with give.
    #[arg(long, value_name = "WHO")]
    give: Option<String>,
    /// The job this is a part of: given a minute after the last of them is
    /// written down. Who does the whole is told once all are over.
    #[arg(long, value_name = "ID", conflicts_with = "owner_judges")]
    part_of: Option<String>,
    /// The parts it comes after (J-0002,J-0003): it is given once they are
    /// done, with what came of them. Two that change the same files go one
    /// after the other.
    #[arg(long, value_name = "IDS", value_delimiter = ',', requires = "part_of", requires = "give")]
    after: Vec<String>,
    /// The bot that sees to it. In a bot's terminal ($YONDER_BOT), that bot
    /// unless said otherwise.
    #[arg(long, value_name = "BOT")]
    lead: Option<String>,
}

pub fn job(store: &mut Store, cmd: JobCmd, now: i64) -> Result<(), Fail> {
    let job = match cmd {
        JobCmd::New(args) => {
            hands_out()?;
            let lead = args.lead.or_else(|| var("YONDER_BOT"));
            if let Some(lead) = &lead {
                crate::a_bot(&store::home_dir()?, lead)?;
            }
            let judge = match (args.owner_judges, &args.check) {
                (true, _) => Judge::Owner,
                (_, Some(_)) => Judge::Check,
                _ => Judge::Lead,
            };
            let brief = args.brief.as_deref().map(|f| if f == "-" { stdin() } else { std::fs::read_to_string(f).map_err(|e| bad_input(format!("{f}: {e}"), "give a text file, or - for stdin")) }).transpose()?;
            let look = look(args.check.unwrap_or_default(), args.cwd.as_deref())?;
            let who = args.give.as_deref().filter(|_| args.part_of.is_some()).map(named).transpose()?;
            let job = store.add_job(&NewJob { title: args.title, said: args.said, good: args.good, brief, judge, look, lead, whole: args.part_of, after: args.after, who }, now)?;
            // Kept, though it is given to nobody. A part is given in its turn.
            match args.give.filter(|_| job.whole.is_none()) {
                Some(who) => give(store, &job.id, &who, now).inspect_err(|_| println!("{} kept, given to nobody yet", job.id))?,
                None => job,
            }
        }
        JobCmd::Give { id, who } => {
            hands_out()?;
            give(store, &id, &who, now)?
        }
        JobCmd::Done { id, said, file } => store.hand_in(&id, &said, there(file.as_deref())?.as_deref(), now)?,
        JobCmd::Say { id, said } => store.say_job(&id, &said, now)?,
        JobCmd::Ok { id, why, owner } => {
            let by = by(store, &id, owner, now)?;
            store.ok_job(&id, by, why.as_deref(), now)?
        }
        JobCmd::Back { id, why, owner } => {
            let by = by(store, &id, owner, now)?;
            let why = why.map_or_else(stdin, Ok)?;
            store.send_back(&id, by, &why, now)?
        }
        JobCmd::Tell { id, said } => {
            let (who, theirs) = me(store, &id, now)?;
            store.tell_job(&id, (&who, theirs.as_deref()), &said, now)?
        }
        JobCmd::ToOwner { id } => store.show_job(&id, now)?,
        JobCmd::Add { id, said } => store.add_to_job(&id, &said, now)?,
        JobCmd::Check { id, command } => store.check_job(&id, &look(command, None)?, now)?,
        JobCmd::Drop { id } => store.drop_job(&id, now)?,
        JobCmd::Ls { all, json } => {
            let jobs = store.jobs(if all { 0 } else { now }, now)?;
            if json {
                print_json(&jobs);
            } else if jobs.is_empty() {
                println!("no {}jobs", if all { "" } else { "open " });
            }
            if !json {
                jobs.iter().for_each(print_job);
            }
            return Ok(());
        }
        JobCmd::Show { id, json } => {
            let (job, log) = (store.job(&id, now)?, store.job_log(&id)?);
            if json {
                println!("{}", serde_json::json!({"job": job, "log": log}));
                return Ok(());
            }
            print_job(&job);
            println!("\n{}\n", store.task(&id, now)?);
            for e in log {
                println!("{}  {:<9}  {}", local(&e.at), e.what, e.said.as_deref().unwrap_or_default().replace('\n', "\n                             "));
            }
            return Ok(());
        }
    };
    print_job(&job);
    Ok(())
}

/// Has `who` do job `id`; a terminal started for it before, for another,
/// is ended.
fn give(store: &mut Store, id: &str, who: &str, now: i64) -> Result<Job, Fail> {
    let was = store.job(id, now)?;
    if was.state != "open" {
        return Err(Fail { code: "wrong_state", msg: format!("{id} is {}, not open", was.state), hint: "yonder job back sends one back that is not done" });
    }
    let home = store::home_dir()?;
    let hc = hc_for(&home)?;
    let is = |kind| match bot::find_in(&home, kind, who) {
        Ok(b) => defs_cmd::valid(&b).map(|_| true),
        Err(_) => Ok(false),
    };
    let own = || var("HC_TERMINAL_ID");
    let doer = if who == "me" {
        match (var("YONDER_BOT"), own()) {
            (Some(bot), _) => Doer { name: bot.clone(), target: bot, ours: false, told: false },
            (None, Some(at)) => at_terminal(&hc, &at)?,
            (None, None) => return Err(Fail { code: "no_doer", msg: "this is no hc terminal".into(), hint: "say who: a worker, a bot or a terminal" }),
        }
    } else if is(Kind::Bot)? {
        Doer { name: who.into(), target: who.into(), ours: false, told: false }
    } else if is(Kind::Worker)? {
        let (at, told) = hc.start_worker(who, id, &was.cwd, &store.task(id, now)?).map_err(|e| Fail { code: "not_started", msg: e.to_string(), hint: "see yonder worker check --live" })?;
        Doer { name: who.into(), target: format!("@{at}"), ours: true, told }
    } else {
        at_terminal(&hc, who)?
    };
    let job = store.give_job(id, &doer, now)?;
    if let Some(before) = was.target.filter(|t| was.ours && *t != doer.target) {
        // Gone already, as a rule.
        let _ = hc.kill(before.trim_start_matches('@'));
    }
    Ok(job)
}

fn at_terminal(hc: &yonder_core::hc::HcBots, at: &str) -> Result<Doer, Fail> {
    hc.doer_at(at).map_err(|msg| Fail { code: "no_doer", msg, hint: "say a worker (yonder worker ls), a bot (yonder bot ls) or a live terminal (hc ls)" })
}

/// `who` as Yonder finds them later: a bot or worker by name, `me` too, or
/// a terminal that is there.
fn named(who: &str) -> Result<String, Fail> {
    let home = store::home_dir()?;
    if who == "me" {
        return var("YONDER_BOT").or_else(|| var("HC_TERMINAL_ID")).ok_or(Fail { code: "no_doer", msg: "this is no hc terminal".into(), hint: "say who: a worker, a bot or a terminal" });
    }
    for kind in [Kind::Bot, Kind::Worker] {
        if let Ok(b) = bot::find_in(&home, kind, who) {
            return defs_cmd::valid(&b).map(|_| who.to_owned());
        }
    }
    at_terminal(&hc_for(&home)?, who).map(|_| who.to_owned())
}

/// Who says something to whoever does job `id`, and the job of theirs an
/// answer goes to: one beside it, or the whole.
fn me(store: &Store, id: &str, now: i64) -> Result<(String, Option<String>), Fail> {
    let at = [var("YONDER_BOT"), var("HC_TERMINAL_ID").map(|t| format!("@{t}"))];
    let to = store.job(id, now)?;
    let family = |j: &Job| j.whole.clone().unwrap_or_else(|| j.id.clone()) == to.whole.clone().unwrap_or_else(|| to.id.clone());
    let mine = store.jobs(now, now)?.into_iter().find(|j| j.id != id && j.target.is_some() && at.contains(&j.target) && family(j));
    match (mine, var("YONDER_WORKER"), var("YONDER_BOT")) {
        (Some(j), ..) => Ok((j.doer.unwrap_or_default(), Some(j.id))),
        (None, Some(w), _) => Err(Fail { code: "worker", msg: format!("{w} has no part in the same job as {id}"), hint: "say it with yonder job say, on your own job" }),
        (None, None, bot) => Ok((bot.unwrap_or_else(|| "The owner".into()), None)),
    }
}

/// Whoever does a job doesn't say it is done, unless the owner said so.
fn by(store: &Store, id: &str, owner: bool, now: i64) -> Result<By, Fail> {
    if owner {
        return Ok(By::Owner);
    }
    let target = store.job(id, now)?.target;
    let me = [var("YONDER_BOT"), var("HC_TERMINAL_ID").map(|t| format!("@{t}"))];
    if target.is_some() && me.contains(&target) {
        return Err(Fail { code: "own_job", msg: format!("{id} is yours to do, not to judge"), hint: "hand it in with yonder job done; --owner if the owner said so" });
    }
    Ok(By::Lead)
}

/// A worker hands nothing out (as it starts nobody: `exec_cmd`).
fn hands_out() -> Result<(), Fail> {
    match var("YONDER_WORKER") {
        Some(w) => Err(Fail { code: "worker", msg: format!("{w} is a worker, and hands out no jobs"), hint: "say with yonder job say what more is to be done" }),
        None => Ok(()),
    }
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn bad_input(msg: String, hint: &'static str) -> Fail {
    Fail { code: "bad_input", msg, hint }
}

fn stdin() -> Result<String, Fail> {
    std::io::read_to_string(std::io::stdin()).map_err(|e| bad_input(format!("stdin: {e}"), "give it as text"))
}

/// `command`, to be run in `cwd` (else here) with this PATH.
pub fn look(command: String, cwd: Option<&Path>) -> Result<Look, Fail> {
    let cwd = cwd.unwrap_or(Path::new(".")).canonicalize().map_err(|e| bad_input(format!("the folder: {e}"), "give a folder that is there"))?;
    let text = |what: &str, s: std::ffi::OsString| s.into_string().map_err(|_| bad_input(format!("{what} is not UTF-8"), "change it for this command"));
    Ok(Look { command, cwd: text("the folder's name", cwd.into_os_string())?, path: text("PATH", std::env::var_os("PATH").unwrap_or_default())? })
}

fn print_job(j: &Job) {
    let ended = j.ended_by.as_ref().map(|by| format!(" ({by})")).unwrap_or_default();
    let part = j.whole.as_ref().map(|w| format!(" (of {w})")).unwrap_or_default();
    println!("{}  {:<9}  {}  {:<16}  {}{part}", j.id, format!("{}{ended}", j.state), local(&j.moved_at), j.doer.as_deref().unwrap_or("nobody"), j.title);
    if j.waits {
        println!("    waits for {}, then {}", j.after.join(", "), j.who.as_deref().unwrap_or("nobody"));
    } else if let (Some(who), None, "open") = (&j.who, &j.doer, j.state.as_str()) {
        println!("    {who} begins in a minute, told of the parts written down by then");
    }
    for (what, said) in [("came of it", &j.result), ("file", &j.file), ("last heard", &j.news), ("trouble", &j.trouble)] {
        if let Some(said) = said {
            println!("    {what}: {said}");
        }
    }
}
