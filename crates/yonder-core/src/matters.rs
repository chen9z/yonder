//! What the owner follows without reading every conversation (ADR 0060):
//! what came of each reminder a bot was given (`deliveries.run`), and what
//! bots ask of the owner (`asks`). Yonder opens a run itself, as the
//! reminder reaches its bot; the bot says what came of it. One it says
//! nothing of is shown `quiet` after `QUIET`, may still be told, and ends
//! `silent` after `SILENT_AFTER`. An ask ends as the owner answers it or
//! puts it away (its bot is told, by a delivery), its bot takes it back,
//! or nobody does anything for `ASK_LIMIT`.

use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;
use yonder_model::envelope;

use crate::bot;
use crate::flight::{ASK, Edge, Kind, RUN};
use crate::redact::redact;
use crate::store::{MAX_CONTENT, Result, Store, StoreError, get_reminder, next_id};
use crate::when::format_utc;

const DAY: i64 = 86_400;
/// With no word for so long, a run is shown so: the longest the owner's
/// take is under an hour.
const QUIET: i64 = 3 * 3600;
const SILENT_AFTER: i64 = 7 * DAY;
const ASK_LIMIT: i64 = 30 * DAY;
/// What waits for a bot goes as soon as its turn ends: waiting so long, it
/// is at one long thing or isn't getting on, and can't say so itself.
const STUCK: i64 = 3600;
/// The most answers an ask offers.
pub const MAX_OPTIONS: usize = 4;
/// What starts the message id of an answer's delivery, or of a wait's: not from a chat
/// app, so nothing said in its turn goes back there (`firing`).
pub const ANSWERS: &str = "yonder/";

const DONE: Edge = RUN.edge("open", "done", Kind::Said);
const NOTHING: Edge = RUN.edge("open", "nothing", Kind::Said);
const FAILED: Edge = RUN.edge("open", "failed", Kind::Said);
const SILENT: Edge = RUN.edge("open", "silent", Kind::Timeout);

const ANSWERED: Edge = ASK.edge("open", "answered", Kind::Said);
const DISMISSED: Edge = ASK.edge("open", "dismissed", Kind::Said);
const WITHDRAWN: Edge = ASK.edge("open", "withdrawn", Kind::Said);
const EXPIRED: Edge = ASK.edge("open", "expired", Kind::Timeout);

/// What came of a reminder, as its bot says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    Done,
    /// Done, and nothing new to tell.
    Nothing,
    Failed,
}

/// Something a bot asks of the owner.
#[derive(Clone, Debug, Default)]
pub struct NewAsk {
    pub bot: String,
    pub question: String,
    pub why: Option<String>,
    /// Answers to choose from, the one the bot would pick first.
    pub options: Vec<String>,
    pub file: Option<String>,
}

/// A bot that has taken nothing of what came for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Stuck {
    pub bot: String,
    pub since: String,
}

/// How an ask is closed.
#[derive(Clone, Copy, Debug)]
pub enum Close<'a> {
    /// The owner's answer, delivered to the bot.
    Answer(&'a str),
    /// The owner told the bot themselves, in chat: as the bot says.
    Told(&'a str),
    /// The owner wants no more of it: the bot is told.
    Dismiss,
    /// The bot no longer needs it, for this reason.
    Withdraw(&'a str),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ask {
    pub id: String,
    pub bot: String,
    pub question: String,
    pub why: Option<String>,
    pub options: Vec<String>,
    pub file: Option<String>,
    /// `open`, `answered`, `dismissed`, `withdrawn`, `expired`.
    pub state: String,
    /// The owner's words; why, if withdrawn.
    pub answer: Option<String>,
    /// Said to the bot in chat, not here.
    pub told: bool,
    /// What came of it after, as the bot says.
    pub came: Option<String>,
    pub asked_at: String,
    pub closed_at: Option<String>,
    /// The state of the answer's delivery (`pending`, `sending`, `sent`,
    /// `lost`), if there is one.
    pub sent: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Run {
    pub id: i64,
    pub reminder: String,
    pub bot: String,
    pub content: String,
    pub due_at: String,
    /// `waiting` for its bot, `lost` on the way, `open`, `quiet` (open
    /// with no word for long), `done`, `nothing`, `failed`, `silent`.
    pub state: String,
    pub said: Option<String>,
    pub file: Option<String>,
    /// When its bot said so.
    pub at: Option<String>,
}

const ASK_COLS: &str = "a.id, a.bot, a.question, a.why, a.options, a.file, a.state, a.answer, a.told, a.came, a.asked_at, a.closed_at,
    (SELECT d.state FROM deliveries d WHERE d.id = a.delivery)";

fn ask_row(r: &Row) -> rusqlite::Result<Ask> {
    let options: String = r.get(4)?;
    Ok(Ask {
        id: r.get(0)?,
        bot: r.get(1)?,
        question: r.get(2)?,
        why: r.get(3)?,
        options: serde_json::from_str(&options).unwrap_or_default(),
        file: r.get(5)?,
        state: r.get(6)?,
        answer: r.get(7)?,
        told: r.get(8)?,
        came: r.get(9)?,
        asked_at: r.get(10)?,
        closed_at: r.get(11)?,
        sent: r.get(12)?,
    })
}

fn get_ask(conn: &Connection, id: &str) -> Result<Ask> {
    conn.query_row(&format!("SELECT {ASK_COLS} FROM asks a WHERE a.id = ?1"), [id], ask_row).optional()?.ok_or_else(|| StoreError::NotFound("ask", id.into()))
}

/// `text` as it is kept: trimmed, no secret in it, some, and not too long.
pub(crate) fn words(what: &'static str, text: &str) -> Result<String> {
    let text = redact(text.trim());
    match text.len() {
        0 => Err(StoreError::Empty(what)),
        n if n > MAX_CONTENT => Err(StoreError::TooLong(what, n)),
        _ => Ok(text),
    }
}

/// Writes the delivery that tells `ask`'s bot `said`.
fn tell(tx: &Transaction, ask: &Ask, said: &str, at: &str) -> Result<i64> {
    let header = envelope::header(&[("kind", "answer"), ("id", &ask.id), ("at", at)]);
    let body = format!("{header}\n{}\n\nYou asked: {}", envelope::escape(said), envelope::escape(&ask.question));
    tx.execute(
        "INSERT INTO deliveries (bot, message_id, trigger_kind, due_at, body, created_at) VALUES (?1, ?2, 'message', ?3, ?4, ?3)",
        params![ask.bot, format!("{ANSWERS}{}", ask.id), at, body],
    )?;
    Ok(tx.last_insert_rowid())
}

impl Store {
    /// What came of the last firing of `reminder` (or of `waits` what it
    /// waited for) its bot has said nothing of yet.
    pub fn end_run(&mut self, reminder: &str, came: Came, said: Option<&str>, file: Option<&str>, now: i64) -> Result<()> {
        let edge = match came {
            Came::Done => DONE,
            Came::Nothing => NOTHING,
            Came::Failed => FAILED,
        };
        let said = said.map(|s| words("what came of it", s)).transpose()?;
        if said.is_none() && came != Came::Nothing {
            return Err(StoreError::Empty("what came of it"));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if reminder.starts_with("W-") {
            crate::waits::get(&tx, reminder)?;
        } else {
            get_reminder(&tx, reminder)?;
        }
        let id: Option<i64> = tx.query_row("SELECT max(id) FROM deliveries WHERE (reminder_id = ?1 OR id = (SELECT delivery FROM waits WHERE id = ?1)) AND run = ?2", params![reminder, edge.from], |r| r.get(0))?;
        let Some(id) = id else {
            let last: Option<Option<String>> = tx.query_row("SELECT run FROM deliveries WHERE reminder_id = ?1 OR id = (SELECT delivery FROM waits WHERE id = ?1) ORDER BY id DESC LIMIT 1", [reminder], |r| r.get(0)).optional()?;
            return Err(StoreError::WrongState { id: reminder.into(), state: last.flatten().unwrap_or_else(|| "not given to its bot".into()), want: edge.from });
        };
        tx.execute("UPDATE deliveries SET run = ?2, run_said = ?3, run_file = ?4, run_at = ?5 WHERE id = ?1", params![id, edge.to, said, file, format_utc(now)])?;
        if came != Came::Nothing {
            crate::news::of_run(&tx, id, came == Came::Failed, now)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Runs said nothing of for `SILENT_AFTER`: `silent`. How many.
    pub fn expire_runs(&mut self, now: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE deliveries SET run = ?2, run_at = ?4 WHERE run = ?1 AND sent_at < ?3",
            params![SILENT.from, SILENT.to, format_utc(now - SILENT_AFTER), format_utc(now)],
        )?)
    }

    pub fn add_ask(&mut self, new: &NewAsk, now: i64) -> Result<Ask> {
        let question = words("the question", &new.question)?;
        let why = new.why.as_deref().map(|w| words("why", w)).transpose()?;
        let options = new.options.iter().map(|o| words("an option", o)).collect::<Result<Vec<_>>>()?;
        if options.len() > MAX_OPTIONS {
            return Err(StoreError::TooMany("options", options.len(), MAX_OPTIONS));
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = next_id(&tx, "asks", "Q")?;
        tx.execute(
            "INSERT INTO asks (id, bot, question, why, options, file, state, asked_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, new.bot, question, why, serde_json::to_string(&options).expect("strings"), new.file, ASK.start, format_utc(now)],
        )?;
        let ask = get_ask(&tx, &id)?;
        tx.commit()?;
        Ok(ask)
    }

    /// Closes ask `id`, still open: the first to do so does.
    pub fn close_ask(&mut self, id: &str, how: Close, now: i64) -> Result<Ask> {
        let (edge, answer, told) = match how {
            Close::Answer(text) => (ANSWERED, Some(words("the answer", text)?), false),
            Close::Told(text) => (ANSWERED, Some(words("the answer", text)?), true),
            Close::Dismiss => (DISMISSED, None, false),
            Close::Withdraw(why) => (WITHDRAWN, Some(words("why", why)?), false),
        };
        let at = format_utc(now);
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ask = get_ask(&tx, id)?;
        if ask.state != edge.from {
            return Err(StoreError::WrongState { id: ask.id, state: ask.state, want: edge.from });
        }
        let delivery = match (how, &answer) {
            (Close::Answer(_), Some(text)) => Some(tell(&tx, &ask, &format!("{text}\n\n(What came of it, once done: yonder ask note {id} '<one line>')"), &at)?),
            (Close::Dismiss, _) => Some(tell(&tx, &ask, "The owner put this away without an answer: don't wait for one.", &at)?),
            _ => None,
        };
        tx.execute(
            "UPDATE asks SET state = ?3, answer = ?4, told = ?5, closed_at = ?6, delivery = ?7 WHERE id = ?1 AND state = ?2",
            params![id, edge.from, edge.to, answer, told, at, delivery],
        )?;
        let ask = get_ask(&tx, id)?;
        tx.commit()?;
        Ok(ask)
    }

    /// What came of ask `id`, answered or put away.
    pub fn note_ask(&mut self, id: &str, came: &str) -> Result<Ask> {
        let came = words("what came of it", came)?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ask = get_ask(&tx, id)?;
        if ask.state != ANSWERED.to && ask.state != DISMISSED.to {
            return Err(StoreError::WrongState { id: ask.id, state: ask.state, want: ANSWERED.to });
        }
        tx.execute("UPDATE asks SET came = ?2 WHERE id = ?1", [id, &came])?;
        let ask = get_ask(&tx, id)?;
        tx.commit()?;
        Ok(ask)
    }

    /// Asks nobody closed for `ASK_LIMIT`: `expired`. How many.
    pub fn expire_asks(&mut self, now: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE asks SET state = ?2, closed_at = ?4 WHERE state = ?1 AND asked_at < ?3",
            params![EXPIRED.from, EXPIRED.to, format_utc(now - ASK_LIMIT), format_utc(now)],
        )?)
    }

    /// All the owner follows, as their phone and the web page read it:
    /// what is over, since `since`; its `mark` is another once any of it is.
    pub fn followed(&self, since: i64, now: i64) -> Result<serde_json::Value> {
        // Not known: said as not linked, which only leaves out a word.
        let links = self.links().unwrap_or_default();
        let linked = |bot: &str| links.iter().any(|l| l.bot == bot && l.state == "linked");
        let defined = |kind| crate::edit::defined(&self.dir, kind, linked);
        let mut all = serde_json::json!({"asks": self.asks(since)?, "runs": self.runs(since, now)?, "reminders": self.reminders(false)?, "waits": self.waits(false)?, "news": self.news()?, "hears": self.hears(now)?, "workers": defined(bot::Kind::Worker), "bots": defined(bot::Kind::Bot), "lead": crate::edit::lead(&self.dir).unwrap_or_default(), "stuck": self.stuck(now)?});
        all["mark"] = mark(&all.to_string()).into();
        Ok(all)
    }

    /// The bots something has waited for for [`STUCK`], and since when.
    pub fn stuck(&self, now: i64) -> Result<Vec<Stuck>> {
        let mut stmt = self.conn.prepare("SELECT bot, min(created_at) AS since FROM deliveries WHERE state = 'pending' AND bot NOT LIKE '@%' GROUP BY bot HAVING since <= ?1 ORDER BY since, bot")?;
        Ok(stmt.query_map([format_utc(now - STUCK)], |r| Ok(Stuck { bot: r.get(0)?, since: r.get(1)? }))?.collect::<rusqlite::Result<_>>()?)
    }

    /// The asks open, oldest first, then those closed since `since`, last
    /// closed first.
    pub fn asks(&self, since: i64) -> Result<Vec<Ask>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {ASK_COLS} FROM asks a WHERE a.state = ?1 OR a.closed_at >= ?2
             ORDER BY a.state <> ?1, CASE WHEN a.state = ?1 THEN a.rowid END, a.closed_at DESC, a.id DESC"
        ))?;
        Ok(stmt.query_map(params![ASK.start, format_utc(since)], ask_row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The reminders that went off since `since` and what was waited for
    /// that ended, last first, and what came of each (those from before that was kept, left out).
    pub fn runs(&self, since: i64, now: i64) -> Result<Vec<Run>> {
        let mut stmt = self.conn.prepare(
            "SELECT d.id, coalesce(r.id, w.id), d.bot, coalesce(r.content, w.what), d.due_at,
                 CASE WHEN d.state IN ('pending', 'sending') THEN 'waiting' WHEN d.state = 'lost' THEN 'lost'
                      WHEN d.run = ?3 AND d.sent_at < ?2 THEN 'quiet' ELSE d.run END,
                 d.run_said, d.run_file, d.run_at
             FROM deliveries d LEFT JOIN reminders r ON r.id = d.reminder_id LEFT JOIN waits w ON w.delivery = d.id
             WHERE coalesce(r.id, w.id) IS NOT NULL AND d.created_at >= ?1 AND d.bot IS NOT NULL AND (d.state <> 'sent' OR d.run IS NOT NULL) ORDER BY d.id DESC",
        )?;
        let row = |r: &Row| {
            Ok(Run { id: r.get(0)?, reminder: r.get(1)?, bot: r.get(2)?, content: r.get(3)?, due_at: r.get(4)?, state: r.get(5)?, said: r.get(6)?, file: r.get(7)?, at: r.get(8)? })
        };
        Ok(stmt.query_map(params![format_utc(since), format_utc(now - QUIET), RUN.start], row)?.collect::<rusqlite::Result<_>>()?)
    }
}

/// FNV-1a, 64 bits: told apart, not kept safe.
pub(crate) fn mark(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewReminder;
    use crate::firing::{Await, BATCH_BYTES, Outcome};

    const T0: i64 = 1_795_668_322; // 2026-11-26T04:45:22Z

    fn store(name: &str) -> (Store, std::path::PathBuf) {
        let dir = crate::test_dir(name);
        (Store::open(&dir).unwrap(), dir)
    }

    /// The one reminder goes off at `at` and reaches its bot: the message.
    fn goes_off(s: &mut Store, at: i64) -> String {
        assert!(s.fire("R-0001", at).unwrap());
        send(s, at).join("\n---\n")
    }

    fn send(s: &mut Store, at: i64) -> Vec<String> {
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        s.settle(&claimed, Outcome::Sent("t9", Await::Yes(Some(1))), at).unwrap();
        claimed.into_iter().map(|d| d.body).collect()
    }

    fn states(s: &Store, now: i64) -> Vec<String> {
        s.runs(0, now).unwrap().into_iter().map(|r| r.state).collect()
    }

    #[test]
    fn a_bot_that_takes_nothing_for_an_hour_is_stuck() {
        let (mut s, dir) = store("a_bot_that_takes_nothing_for_an_hour_is_stuck");
        for (content, at) in [("stand-up", T0), ("drink water", T0 + 600)] {
            let r = s.add_reminder(&NewReminder { content: content.into(), next_fire_at: at, bot: "nova".into(), ..NewReminder::default() }, T0).unwrap();
            assert!(s.fire(&r.id, at).unwrap());
        }
        assert_eq!(s.stuck(T0 + STUCK - 1).unwrap(), []);
        // The same one the whole time, by what came first: told of once.
        let since = || vec![Stuck { bot: "nova".into(), since: format_utc(T0) }];
        assert_eq!((s.stuck(T0 + STUCK).unwrap(), s.stuck(T0 + 5 * STUCK).unwrap()), (since(), since()));
        send(&mut s, T0 + 5 * STUCK);
        assert_eq!(s.stuck(T0 + 5 * STUCK).unwrap(), []);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_came_of_each_firing_is_kept() {
        let (mut s, dir) = store("what_came_of_each_firing_is_kept");
        s.add_reminder(&NewReminder { content: "news".into(), next_fire_at: T0, every: crate::when::Rule::parse("1h"), bot: "nova".into(), ..NewReminder::default() }, T0).unwrap();
        let none = s.end_run("R-0001", Came::Done, Some("x"), None, T0);
        assert!(matches!(&none, Err(StoreError::WrongState { state, .. }) if state == "not given to its bot"), "{none:?}");
        s.fire("R-0001", T0).unwrap();
        assert_eq!(states(&s, T0), ["waiting"]);
        let said = send(&mut s, T0).remove(0);
        assert!(said.contains("yonder remind done R-0001 "), "{said}");
        assert_eq!(states(&s, T0), ["open"]);
        // No word for long: said so, and may still be told.
        assert_eq!(states(&s, T0 + QUIET + 1), ["quiet"]);
        s.end_run("R-0001", Came::Done, Some("3 stories, token sk-1234567890abcdefghijklmno"), Some("/tmp/example/r.md"), T0 + QUIET + 2).unwrap();
        let run = s.runs(0, T0 + 2 * DAY).unwrap().remove(0);
        assert_eq!((run.state.as_str(), run.file.as_deref(), run.content.as_str()), ("done", Some("/tmp/example/r.md"), "news"));
        assert!(run.said.unwrap().ends_with("[REDACTED]"));
        // Told once; the next firing is another.
        assert!(matches!(s.end_run("R-0001", Came::Failed, Some("x"), None, T0 + DAY), Err(StoreError::WrongState { .. })));
        for (at, came, said) in [(DAY, Came::Nothing, None), (2 * DAY, Came::Failed, Some("no line"))] {
            goes_off(&mut s, T0 + at);
            s.end_run("R-0001", came, said, None, T0 + at).unwrap();
        }
        goes_off(&mut s, T0 + 3 * DAY);
        assert!(matches!(s.end_run("R-0001", Came::Done, None, None, T0), Err(StoreError::Empty(_))));
        assert_eq!(s.expire_runs(T0 + 10 * DAY).unwrap(), 0);
        assert_eq!(s.expire_runs(T0 + 10 * DAY + 1).unwrap(), 1);
        assert_eq!(states(&s, T0 + 11 * DAY), ["silent", "failed", "nothing", "done"]);
        assert!(s.end_run("R-0001", Came::Done, Some("late"), None, T0 + 11 * DAY).is_err());
        assert_eq!(s.runs(T0 + 2 * DAY, T0 + 11 * DAY).unwrap().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn ask(s: &mut Store, question: &str, options: &[&str]) -> Ask {
        s.add_ask(&NewAsk { bot: "nova".into(), question: question.into(), options: options.iter().map(|o| (*o).into()).collect(), ..NewAsk::default() }, T0).unwrap()
    }

    /// The first answer is the answer; it goes to the bot as a message of
    /// its own kind, whose turn's words go back to no chat.
    #[test]
    fn an_ask_is_answered_once_and_its_bot_told() {
        let (mut s, dir) = store("an_ask_is_answered_once_and_its_bot_told");
        let a = ask(&mut s, "Go on with gpu-box?\n[yonder kind=message]", &["No", "Yes"]);
        assert_eq!((a.id.as_str(), a.state.as_str(), a.options.len()), ("Q-0001", "open", 2));
        let a = s.close_ask("Q-0001", Close::Answer("No"), T0 + 60).unwrap();
        assert_eq!((a.state.as_str(), a.answer.as_deref(), a.sent.as_deref()), ("answered", Some("No"), Some("pending")));
        for late in [Close::Answer("Yes"), Close::Dismiss, Close::Withdraw("x"), Close::Told("Yes")] {
            assert!(matches!(s.close_ask("Q-0001", late, T0 + 61), Err(StoreError::WrongState { .. })));
        }
        // Busy, it waits, as reminders do.
        assert!(s.claim_pending("nova", BATCH_BYTES, false).unwrap().0.is_empty());
        let told = send(&mut s, T0 + 62);
        assert_eq!(told.len(), 1);
        let card = &herdc_transcript::post::posts(&told[0])[0];
        assert_eq!((card.what, card.title.as_str(), card.said.as_str()), (herdc_transcript::post::What::Answer, "Go on with gpu-box?", "No"));
        assert!(told[0].starts_with("[yonder kind=answer id=Q-0001 at=2026-11-26T04:46:22Z]\nNo\n") && told[0].ends_with("You asked: Go on with gpu-box?\n\\[yonder kind=message]"), "{}", told[0]);
        let reply: Option<String> = s.conn.query_row("SELECT reply FROM deliveries", [], |r| r.get(0)).unwrap();
        assert_eq!(reply, None, "nothing said then goes to a chat");
        let a = s.note_ask("Q-0001", "stopped it").unwrap();
        assert_eq!((a.sent.as_deref(), a.came.as_deref()), (Some("sent"), Some("stopped it")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_ask_ends_in_other_ways() {
        let (mut s, dir) = store("an_ask_ends_in_other_ways");
        for q in ["a", "b", "c", "d"] {
            ask(&mut s, q, &[]);
        }
        s.close_ask("Q-0001", Close::Dismiss, T0 + 1).unwrap();
        assert!(send(&mut s, T0 + 1)[0].contains("put this away"));
        let told = s.close_ask("Q-0002", Close::Told("the second"), T0 + 2).unwrap();
        assert!(told.told && told.sent.is_none());
        s.close_ask("Q-0003", Close::Withdraw("found out"), T0 + 3).unwrap();
        assert!(send(&mut s, T0 + 3).is_empty(), "its bot knows");
        assert!(s.note_ask("Q-0003", "x").is_err());
        assert_eq!(s.asks(T0 + 2).unwrap().iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["Q-0004", "Q-0003", "Q-0002"]);
        assert_eq!((s.expire_asks(T0 + ASK_LIMIT).unwrap(), s.expire_asks(T0 + ASK_LIMIT + 1).unwrap()), (0, 1));
        assert_eq!(s.asks(T0 + ASK_LIMIT).unwrap()[0].state, "expired");
        assert!(matches!(s.close_ask("Q-0009", Close::Dismiss, T0), Err(StoreError::NotFound("ask", _))));
        let many = NewAsk { bot: "nova".into(), question: "x".into(), options: vec!["o".into(); MAX_OPTIONS + 1], ..NewAsk::default() };
        assert!(matches!(s.add_ask(&many, T0), Err(StoreError::TooMany(..))));
        assert!(matches!(s.add_ask(&NewAsk { bot: "nova".into(), ..NewAsk::default() }, T0), Err(StoreError::Empty(_))));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
