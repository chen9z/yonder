//! A worker's go at a reminder it does (`reminders.worker`, ADR 0070): a
//! `shift`. As the reminder goes off its worker is started anew, with all
//! it is to do; its bot takes no part. The worker says what came of it:
//! nothing new is kept (`deliveries.run`) and wakes nobody; what it found,
//! or that it could not be done, goes to the reminder's bot, which tells
//! the owner what is worth it as of any reminder (`matters`). However else it
//! ends (never started, crashed, its model gone, stopped without a word
//! and told so to no avail, out of time), it is one that could not be done. One reminder has one
//! shift at a time: the next is due once the last is over.

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use yonder_model::{Reminder, envelope};

use crate::firing::{how_of, told};
use crate::flight::{DELIVERY, Edge, Kind, SHIFT};
use crate::hc::NotGiven;
use crate::matters::{ANSWERS, Came, words};
use crate::redact::redact;
use crate::store::{Result, Store, StoreError, get_reminder};
use crate::when::format_utc;

/// Tried to be started for so long.
const START_LIMIT: i64 = 600;
/// The longest one takes.
const LIMIT: i64 = 2 * 3600;
/// Stopped this long without a word, it is told so; stuck or gone this
/// long, it is over.
const STOPPED: i64 = 600;
const STUCK: i64 = 120;
/// Stopped without a word, it is told so this often; then it is over.
const NUDGES: i64 = 3;
/// Its terminal is kept for so long after: to end its turn; one that could
/// not be done, to be looked at.
const KEPT: i64 = 120;
const FAILED_KEPT: i64 = 86_400;
/// How much of the terminal's last lines is told of one that broke off.
const SHOWN: usize = 8;

const STARTED: Edge = SHIFT.edge("due", "open", Kind::Went);
const NOT_STARTED: Edge = SHIFT.edge("due", "failed", Kind::Timeout);
const DONE: Edge = SHIFT.edge("open", "done", Kind::Said);
const NOTHING: Edge = SHIFT.edge("open", "nothing", Kind::Said);
const FAILED: Edge = SHIFT.edge("open", "failed", Kind::Said);
const BROKE_OFF: Edge = SHIFT.edge("open", "failed", Kind::Gone);
const OUT_OF_TIME: Edge = SHIFT.edge("open", "failed", Kind::Timeout);

/// One to be started: its worker, and all it is to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub id: String,
    pub who: String,
    pub cwd: String,
    pub task: String,
}

/// How its worker stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    Working,
    Stopped,
    Blocked,
    Error,
    Gone,
}

impl Stands {
    fn word(self) -> &'static str {
        match self {
            Stands::Working => "",
            Stands::Stopped => "stopped",
            Stands::Blocked => "blocked",
            Stands::Error => "error",
            Stands::Gone => "gone",
        }
    }

    fn trouble(self) -> &'static str {
        match self {
            Stands::Blocked => "it waits for an answer in its terminal",
            Stands::Error => "it stopped at an error",
            Stands::Stopped => "it stopped without saying what came of it",
            Stands::Working | Stands::Gone => "its session is gone",
        }
    }
}

/// Why one still open is over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Broke {
    /// It will not go on, for this reason.
    Off(&'static str),
    /// It took too long: its terminal is to be ended now.
    OutOfTime,
}

/// Writes that `r`'s worker is to start, for the time it was due (`trigger`
/// as in `firing::deliver`); false if
/// the one before is not over.
pub(crate) fn due(tx: &Transaction, home: &std::path::Path, r: &Reminder, worker: &str, trigger: &str, at: &str) -> Result<bool> {
    let going: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM shifts WHERE reminder = ?1 AND state IN (?2, ?3))", params![r.id, SHIFT.start, STARTED.to], |r| r.get(0))?;
    if going {
        return Ok(false);
    }
    let header = envelope::header(&[("kind", "remind"), ("id", &r.id), ("trigger", trigger), ("due", r.due_at())]);
    let how = how_of(home, r, "").map(|how| format!("\n\n{how}")).unwrap_or_default();
    let task = format!("{header}\n{}{how}\n\n{}", envelope::escape(&r.content), told("remind", &r.id));
    tx.execute(
        "INSERT INTO shifts (reminder, worker, task, due_at, state, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (reminder, due_at) DO NOTHING",
        params![r.id, worker, task, r.due_at(), SHIFT.start, at],
    )?;
    Ok(true)
}

/// Shift `id`, moved along `edge`; what came of it is written for its bot,
/// or, with nothing new, only kept.
fn end(tx: &Transaction, id: i64, edge: Edge, said: &str, file: Option<&str>, now: i64) -> Result<()> {
    let at = format_utc(now);
    if tx.execute("UPDATE shifts SET state = ?3, at = ?4 WHERE id = ?1 AND state = ?2", params![id, edge.from, edge.to, at])? == 0 {
        let state = tx.query_row("SELECT state FROM shifts WHERE id = ?1", [id], |r| r.get(0))?;
        return Err(StoreError::WrongState { id: format!("shift {id}"), state, want: edge.from });
    }
    let (reminder, worker, due): (String, String, String) = tx.query_row("SELECT reminder, worker, due_at FROM shifts WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    // Told no more to go on.
    tx.execute("DELETE FROM deliveries WHERE state = ?1 AND message_id LIKE ?2", params![DELIVERY.start, format!("{ANSWERS}{reminder}-{id}/%")])?;
    let r = get_reminder(tx, &reminder)?;
    let nothing = edge == NOTHING;
    let mut body = envelope::header(&[("kind", "remind"), ("id", &r.id), ("due", &due), ("by", &worker), ("end", edge.to)]);
    body += &format!("\n{}\n\n{worker} {}: {}", envelope::escape(&r.content), if edge.to == FAILED.to { "could not do it" } else { "says" }, envelope::escape(said));
    if let Some(file) = file {
        body += &format!("\nIts report: {file}");
    }
    let next = if edge.to == FAILED.to { "See to it, if it can't wait for its next time." } else { "The owner knows nothing of it yet: whether it is worth their time is yours to say." };
    body += &format!("\n\n{next} {}", told("remind", &r.id));
    tx.execute(
        "INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, state, created_at, sent_at, run, run_said, run_file, run_at)
         VALUES (?1, ?2, 'time', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT (reminder_id, trigger_kind, due_at) DO NOTHING",
        params![
            r.bot,
            r.id,
            due,
            body,
            // Nothing new goes to nobody.
            if nothing { "sent" } else { DELIVERY.start },
            at,
            nothing.then_some(&at),
            nothing.then_some(edge.to),
            nothing.then_some(said),
            file.filter(|_| nothing),
            nothing.then_some(&at),
        ],
    )?;
    Ok(())
}

/// What a terminal showing `screen` said last, as it is told of one that
/// could not go on: rules and blank lines left out.
pub(crate) fn last_lines(screen: &str) -> String {
    let lines: Vec<&str> = screen.lines().map(str::trim_end).filter(|l| l.chars().any(char::is_alphanumeric)).collect();
    let last = lines[lines.len().saturating_sub(SHOWN)..].iter().map(|l| format!("\n> {}", l.chars().take(200).collect::<String>())).collect::<String>();
    if last.is_empty() { last } else { format!("\nIts terminal showed last:{last}") }
}

impl Store {
    /// The workers to start, each with what it is to do; `Ready::id` names
    /// the shift's terminal, so that one started and not written down is
    /// found again.
    pub fn due_shifts(&self) -> Result<Vec<(i64, Ready)>> {
        let cwd = self.dir.display().to_string();
        let mut stmt = self.conn.prepare("SELECT id, reminder, worker, task FROM shifts WHERE state = ?1 ORDER BY id")?;
        let row = |r: &rusqlite::Row| {
            let (id, reminder): (i64, String) = (r.get(0)?, r.get(1)?);
            Ok((id, Ready { id: format!("{reminder}-{id}"), who: r.get(2)?, cwd: cwd.clone(), task: r.get(3)? }))
        };
        Ok(stmt.query_map([SHIFT.start], row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// Shift `id`'s worker is at `terminal`.
    pub fn shift_started(&mut self, id: i64, terminal: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE shifts SET state = ?3, terminal = ?4, live = 1, at = ?5 WHERE id = ?1 AND state = ?2",
            params![id, STARTED.from, STARTED.to, terminal, format_utc(now)],
        )?;
        Ok(())
    }

    /// Shift `id`'s worker did not start: over, if it never would, or once
    /// it was tried for `START_LIMIT`. Whether it is.
    pub fn shift_not_started(&mut self, id: i64, not: &NotGiven, now: i64) -> Result<bool> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let since: String = tx.query_row("SELECT at FROM shifts WHERE id = ?1", [id], |r| r.get(0))?;
        if !not.for_good && since > format_utc(now - START_LIMIT) {
            return Ok(false);
        }
        end(&tx, id, NOT_STARTED, &redact(&format!("it did not start: {}", not.why)), None, now)?;
        tx.commit()?;
        Ok(true)
    }

    /// The shifts going on, and the terminal of each.
    pub fn open_shifts(&self) -> Result<Vec<(i64, String)>> {
        let mut stmt = self.conn.prepare("SELECT id, terminal FROM shifts WHERE state = ?1 ORDER BY id")?;
        Ok(stmt.query_map([STARTED.to], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    /// How shift `id`'s worker stands at `now`; why it is over, if it is.
    /// One that stopped without a word is told to go on, `NUDGES` times.
    pub fn watch_shift(&mut self, id: i64, stands: Stands, now: i64) -> Result<Option<Broke>> {
        let (was, since, started, nudged): (Option<String>, Option<String>, String, i64) =
            self.conn.query_row("SELECT stands, stands_since, at, nudged FROM shifts WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        if started <= format_utc(now - LIMIT) {
            return Ok(Some(Broke::OutOfTime));
        }
        if was.as_deref().unwrap_or_default() != stands.word() {
            self.conn.execute("UPDATE shifts SET stands = nullif(?2, ''), stands_since = ?3 WHERE id = ?1", params![id, stands.word(), format_utc(now)])?;
            return Ok(None);
        }
        let limit = match stands {
            Stands::Working => return Ok(None),
            Stands::Stopped => STOPPED,
            Stands::Blocked | Stands::Error | Stands::Gone => STUCK,
        };
        let long = since.is_some_and(|s| s <= format_utc(now - limit));
        if long && stands == Stands::Stopped && nudged < NUDGES {
            self.nudge(id, nudged + 1, now)?;
            return Ok(None);
        }
        Ok(long.then(|| Broke::Off(stands.trouble())))
    }

    /// Tells shift `id`'s worker, for the `nth` time, that it stopped.
    fn nudge(&mut self, id: i64, nth: i64, now: i64) -> Result<()> {
        let at = format_utc(now);
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (reminder, content, terminal): (String, String, String) =
            tx.query_row("SELECT r.id, r.content, s.terminal FROM shifts s JOIN reminders r ON r.id = s.reminder WHERE s.id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        let header = envelope::header(&[("kind", "remind"), ("id", &reminder), ("end", "stopped"), ("at", &at)]);
        let title = content.lines().next().unwrap_or_default();
        let body = format!("{header}\n{}: you stopped, and did not say what came of it.\n\nWhat is not done yet, do now.\n\n{}", envelope::escape(title), told("remind", &reminder));
        tx.execute("UPDATE shifts SET nudged = ?2, stands_since = ?3 WHERE id = ?1", params![id, nth, at])?;
        tx.execute(
            "INSERT INTO deliveries (bot, message_id, trigger_kind, due_at, body, created_at) VALUES (?1, ?2, 'message', ?3, ?4, ?3)",
            params![format!("@{terminal}"), format!("{ANSWERS}{reminder}-{id}/{nth}"), at, body],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Shift `id` is over, as `watch_shift` said; `screen` is what its
    /// terminal shows.
    pub fn break_off_shift(&mut self, id: i64, broke: &Broke, screen: &str, now: i64) -> Result<()> {
        let (edge, mut why) = match broke {
            Broke::Off(why) => (BROKE_OFF, (*why).to_owned()),
            Broke::OutOfTime => (OUT_OF_TIME, format!("it was not done in {} hours, and was ended", LIMIT / 3600)),
        };
        why += &last_lines(screen);
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        end(&tx, id, edge, &redact(&why), None, now)?;
        tx.commit()?;
        Ok(())
    }

    /// What came of `reminder`, as the worker at `terminal` says; false if
    /// it was not started for it. One over already stays as it ended.
    pub fn end_shift(&mut self, reminder: &str, terminal: &str, came: Came, said: Option<&str>, file: Option<&str>, now: i64) -> Result<bool> {
        let edge = match came {
            Came::Done => DONE,
            Came::Nothing => NOTHING,
            Came::Failed => FAILED,
        };
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let shift: Option<(i64, String)> =
            tx.query_row("SELECT id, state FROM shifts WHERE reminder = ?1 AND terminal = ?2 ORDER BY id DESC LIMIT 1", [reminder, terminal], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let Some((id, state)) = shift else { return Ok(false) };
        if state != edge.from {
            return Err(StoreError::WrongState { id: reminder.into(), state, want: edge.from });
        }
        // What was looked at is said too: else "nothing" can't be told from
        // not having looked.
        let said = words("what came of it", said.unwrap_or_default())?;
        end(&tx, id, edge, &said, file, now)?;
        tx.commit()?;
        Ok(true)
    }

    /// The terminals of shifts over for a while, no longer theirs: to be
    /// ended. With `id`, that shift's, now.
    pub fn spent_shifts(&mut self, id: Option<i64>, now: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "UPDATE shifts SET live = 0 WHERE live AND CASE WHEN ?1 IS NOT NULL THEN id = ?1
                 ELSE (state IN ('done', 'nothing') AND at <= ?2) OR (state = 'failed' AND at <= ?3) END RETURNING terminal",
        )?;
        Ok(stmt.query_map(params![id, format_utc(now - KEPT), format_utc(now - FAILED_KEPT)], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use herdc_transcript::post::{What, posts};

    use super::*;
    use crate::NewReminder;
    use crate::firing::{Await, BATCH_BYTES, Outcome};

    const T0: i64 = 1_795_668_322; // 2026-11-26T04:45:22Z

    fn store(name: &str) -> (Store, std::path::PathBuf) {
        let dir = crate::test_dir(name);
        let mut s = Store::open(&dir).unwrap();
        let new = NewReminder { content: "the releases\nof all six".into(), next_fire_at: T0, every: crate::when::Rule::parse("1h"), bot: "nova".into(), how: Some("1. look".into()), worker: Some("scout".into()) };
        s.add_reminder(&new, T0).unwrap();
        (s, dir)
    }

    /// The reminder goes off at `at`, and its worker is at `t5`: its task.
    fn goes_off(s: &mut Store, at: i64) -> String {
        s.fire("R-0001", at).unwrap().unwrap();
        let (id, shift) = s.due_shifts().unwrap().remove(0);
        s.shift_started(id, "t5", at).unwrap();
        shift.task
    }

    /// What reaches the bot.
    fn send(s: &mut Store, at: i64) -> Vec<String> {
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        s.settle(&claimed, Outcome::Sent("t9", Await::Yes(Some(1))), at).unwrap();
        claimed.into_iter().map(|d| d.body).collect()
    }

    fn run(s: &Store) -> (String, Option<String>) {
        let run = s.runs(0, T0 + 3700).unwrap().remove(0);
        (run.state, run.said)
    }

    #[test]
    fn what_a_worker_found_is_its_bot_s_to_tell() {
        let (mut s, dir) = store("what_a_worker_found_is_its_bot_s_to_tell");
        let task = goes_off(&mut s, T0);
        let card = &posts(&task)[0];
        assert_eq!((card.what, card.title.as_str(), card.said.as_str()), (What::Reminder, "the releases", "of all six"));
        assert!(task.contains("\n\n1. look\n") && task.contains("--nothing-new") && !task.contains("change it there"), "{task}");
        assert!(send(&mut s, T0).is_empty() && s.runs(0, T0).unwrap().is_empty(), "its bot takes no part");

        // Of another's, or of what it wasn't started for, it says nothing.
        assert!(!s.end_shift("R-0001", "t6", Came::Done, Some("x"), None, T0).unwrap());
        // Nor nothing at all.
        assert!(matches!(s.end_shift("R-0001", "t5", Came::Nothing, None, None, T0), Err(StoreError::Empty(_))));
        assert!(s.end_shift("R-0001", "t5", Came::Done, Some("2 are out"), Some("/tmp/example/r.md"), T0 + 60).unwrap());
        assert!(matches!(s.end_shift("R-0001", "t5", Came::Failed, Some("x"), None, T0 + 61), Err(StoreError::WrongState { .. })));
        assert_eq!(run(&s).0, "waiting");
        let told = send(&mut s, T0 + 62).remove(0);
        let card = &posts(&told)[0];
        assert_eq!((card.what, card.title.as_str(), card.said.as_str()), (What::Found, "the releases", "2 are out"));
        assert!(told.contains("Its report: /tmp/example/r.md\n") && told.contains("yonder remind done R-0001 "), "{told}");
        // The owner is told by the bot, as of any reminder.
        assert_eq!(run(&s), ("open".into(), None));
        s.end_run("R-0001", Came::Nothing, Some("small ones"), None, T0 + 90).unwrap();
        assert_eq!(run(&s), ("nothing".into(), Some("small ones".into())));

        goes_off(&mut s, T0 + 3600);
        s.end_shift("R-0001", "t5", Came::Failed, Some("no network"), None, T0 + 3601).unwrap();
        let told = send(&mut s, T0 + 3602).remove(0);
        let card = &posts(&told)[0];
        assert_eq!((card.what, card.said.as_str(), run(&s).0.as_str()), (What::NotDone, "no network", "open"));

        goes_off(&mut s, T0 + 7200);
        s.end_shift("R-0001", "t5", Came::Nothing, Some("looked at 6"), None, T0 + 7201).unwrap();
        assert!(send(&mut s, T0 + 7202).is_empty());
        assert_eq!(run(&s), ("nothing".into(), Some("looked at 6".into())));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// One that stopped is told so; done before it is told, it is told no
    /// more.
    #[test]
    fn one_that_stopped_is_told_to_go_on() {
        let (mut s, dir) = store("one_that_stopped_is_told_to_go_on");
        goes_off(&mut s, T0);
        let told = |s: &mut Store| s.claim_pending("@t5", BATCH_BYTES, true).unwrap().0;
        for at in [T0, T0 + 600] {
            assert_eq!(s.watch_shift(1, Stands::Stopped, at).unwrap(), None);
        }
        let said = told(&mut s).remove(0).body;
        let card = &posts(&said)[0];
        assert_eq!((card.what, card.title.as_str()), (What::Stopped, "the releases"));
        assert!(said.contains("yonder remind done R-0001 '"), "{said}");
        assert_eq!(s.watch_shift(1, Stands::Stopped, T0 + 1200).unwrap(), None);
        s.end_shift("R-0001", "t5", Came::Nothing, Some("x"), None, T0 + 1201).unwrap();
        assert!(told(&mut s).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Told to go now, it does as at its time, which stays as it was.
    #[test]
    fn one_goes_now_and_at_its_time() {
        let (mut s, dir) = store("one_goes_now_and_at_its_time");
        s.fire_now("R-0001", T0 - 1800).unwrap();
        let (id, shift) = s.due_shifts().unwrap().remove(0);
        assert!(shift.task.starts_with("[yonder kind=remind id=R-0001 trigger=now due=2026-11-26T04:15:22Z]\n") && shift.task.contains("1. look"), "{}", shift.task);
        s.shift_started(id, "t5", T0 - 1800).unwrap();
        let again = s.fire_now("R-0001", T0 - 1790);
        assert!(matches!(&again, Err(StoreError::WrongState { state, .. }) if state == "being done by scout"), "{again:?}");
        s.end_shift("R-0001", "t5", Came::Done, Some("2 are out"), None, T0 - 1700).unwrap();
        assert!(send(&mut s, T0 - 1700)[0].contains("scout says: 2 are out"));
        assert_eq!(s.reminder("R-0001").unwrap().next_fire_at, format_utc(T0));
        assert!(goes_off(&mut s, T0).contains(" trigger=time "));
        s.cancel_reminder("R-0001", T0).unwrap();
        assert!(matches!(s.fire_now("R-0001", T0), Err(StoreError::WrongState { want: "active", .. })));
        // One its bot does, snoozed or not.
        s.add_reminder(&NewReminder { content: "stand-up".into(), next_fire_at: T0 + 600, bot: "nova".into(), ..NewReminder::default() }, T0).unwrap();
        s.snooze("R-0002", T0 + 900, T0).unwrap();
        s.fire_now("R-0002", T0 + 5).unwrap();
        assert!(send(&mut s, T0 + 5)[0].starts_with("[yonder kind=remind id=R-0002 trigger=now "));
        assert_eq!(s.reminder("R-0002").unwrap().due_at(), format_utc(T0 + 900));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// While one goes on the next is not begun, nor forgotten.
    #[test]
    fn one_at_a_time() {
        let (mut s, dir) = store("one_at_a_time");
        goes_off(&mut s, T0);
        assert_eq!(s.fire("R-0001", T0 + 3600).unwrap(), None);
        assert_eq!(s.due(T0 + 3600).unwrap().len(), 1);
        s.end_shift("R-0001", "t5", Came::Nothing, Some("x"), None, T0 + 3700).unwrap();
        goes_off(&mut s, T0 + 3700);
        assert!(s.due(T0 + 3700).unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
