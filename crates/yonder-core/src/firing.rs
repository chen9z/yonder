//! What yonderd does to the ledger: fire due reminders and keep the
//! deliveries, each to its bot (`deliveries.bot`: its reminder's, or the
//! one a message came to, `links`). Each step is one immediate
//! transaction, and a firing is written as a delivery in the same one
//! that moves its reminder on. A delivery is sent at most
//! once: one that may have arrived is `lost`, never sent again.

use std::path::Path;

use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use yonder_model::{Reminder, ReminderState, envelope};

use crate::redact::redact;
use crate::store::{HOW_DIR, MAX_HOW, Result, Store, get_reminder};
use crate::when::{Rule, format_utc};

/// The most bytes of envelopes in one message to a bot.
pub const BATCH_BYTES: usize = 256 << 10;
/// Envelopes in one message are apart by this.
pub const SEPARATOR: &str = "\n\n";

/// A firing written down as a delivery.
#[derive(Clone, Debug, PartialEq)]
pub struct Fired {
    pub reminder_id: String,
    pub content: String,
}

/// How a command from the owner starts its envelope (`links::envelope_of`).
pub const COMMAND: &str = "[yonder kind=command ";

/// An envelope on its way to a bot.
#[derive(Clone, Debug, PartialEq)]
pub struct Delivery {
    pub id: i64,
    /// Its reminder's id, or the message's (`wechat/<id>`).
    pub what: String,
    pub body: String,
}

impl Delivery {
    /// The owner's command it is, if it is one: never typed as it is, but
    /// done by the daemon (`commands`), and answered.
    pub fn command(&self) -> Option<crate::commands::Command> {
        if !self.body.starts_with(COMMAND) {
            return None;
        }
        crate::commands::parse(&envelope::open(&self.body)?.body)
    }
}

/// How a send of claimed deliveries went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    /// Arrived at this terminal.
    Sent(&'a str),
    /// Surely did not arrive, for this reason: send again.
    Retry(&'a str),
    /// May have arrived: never send again.
    Lost(&'a str),
}

impl Store {
    /// Moves a due reminder on: it becomes a delivery and fires (once) or
    /// goes to its next time (repeating). None if it is not due, not
    /// active, or its firing was written already.
    pub fn fire(&mut self, id: &str, now: i64) -> Result<Option<Fired>> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let r = get_reminder(&tx, id)?;
        let at = format_utc(now);
        if r.state != ReminderState::Active || r.due_at() > at.as_str() {
            return Ok(None);
        }
        let fired = deliver(&tx, &self.dir, &r, &at)?;
        match r.every.as_deref().and_then(Rule::parse).and_then(|rule| rule.next_after(now)) {
            Some(next) => move_on(&tx, id, next, &at)?,
            None => end(&tx, id, ReminderState::Fired, &at)?,
        }
        tx.commit()?;
        Ok(fired)
    }

    /// Deliveries waiting for their bots.
    pub fn pending(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row("SELECT count(*) FROM deliveries WHERE state = 'pending'", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    /// The bots something waits for, the one waited for longest first, and
    /// how many wait for each.
    pub fn pending_bots(&self) -> Result<Vec<(String, usize)>> {
        let mut stmt = self.conn.prepare(
            "SELECT bot, count(*) FROM deliveries WHERE state = 'pending' AND bot IS NOT NULL GROUP BY bot ORDER BY min(id)",
        )?;
        let bots = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as usize)))?.collect::<rusqlite::Result<_>>()?;
        Ok(bots)
    }

    /// What waits for `bot`, lost for `why` (it is no longer defined, so
    /// nothing would ever take it). How many.
    pub fn lose_pending(&mut self, bot: &str, why: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE deliveries SET state = 'lost', last_error = ?2 WHERE state = 'pending' AND bot = ?1",
            params![bot, why],
        )?)
    }

    /// Deliveries that may or may not have arrived, never sent again.
    pub fn lost(&self) -> Result<usize> {
        let n: i64 = self.conn.query_row("SELECT count(*) FROM deliveries WHERE state = 'lost'", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    /// The oldest deliveries pending for `bot` that fit in one message of
    /// `budget` bytes (at least one), marked as being sent; the rest wait for the
    /// next. One too big for any message is lost instead, so it holds up
    /// nothing; those come back second. A command goes alone: the first
    /// if it is one, else up to the first. The owner's messages and
    /// commands go first and never with reminders (one turn answers what
    /// came in it: a reminder's work would be sent back as the answer);
    /// reminders go only while the bot is idle, not in the middle of a
    /// turn, which the owner may be waiting on.
    pub fn claim_pending(&mut self, bot: &str, budget: usize, idle: bool) -> Result<(Vec<Delivery>, Vec<Delivery>)> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (mut claimed, mut too_big, mut size) = (Vec::new(), Vec::new(), 0);
        {
            let mut stmt = tx.prepare(
                "SELECT id, coalesce(reminder_id, message_id), body, reminder_id IS NULL FROM deliveries WHERE state = 'pending' AND bot = ?1 ORDER BY id",
            )?;
            let all: Vec<(Delivery, bool)> = stmt
                .query_map([bot], |r| Ok((Delivery { id: r.get(0)?, what: r.get(1)?, body: r.get(2)? }, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?;
            let owners = all.iter().any(|(_, owner)| *owner);
            if !owners && !idle {
                return Ok((vec![], vec![]));
            }
            for d in all.into_iter().filter(|(_, owner)| *owner == owners).map(|(d, _)| d) {
                let more = if claimed.is_empty() { d.body.len() } else { SEPARATOR.len() + d.body.len() };
                if d.body.starts_with(COMMAND) {
                    if claimed.is_empty() {
                        claimed.push(d);
                    }
                    break;
                } else if d.body.len() > budget {
                    too_big.push(d);
                } else if size + more > budget {
                    break;
                } else {
                    size += more;
                    claimed.push(d);
                }
            }
        }
        for d in &claimed {
            tx.execute("UPDATE deliveries SET state = 'sending', attempts = attempts + 1 WHERE id = ?1", [d.id])?;
        }
        for d in &too_big {
            let why = format!("{} bytes, more than one message holds ({budget})", d.body.len());
            tx.execute("UPDATE deliveries SET state = 'lost', last_error = ?2 WHERE id = ?1", params![d.id, why])?;
        }
        tx.commit()?;
        Ok((claimed, too_big))
    }

    /// The commands pending for `bot`, oldest first, marked as being sent:
    /// for a bot not running, whose messages wait but whose commands are
    /// answered at once.
    pub fn claim_commands(&mut self, bot: &str) -> Result<Vec<Delivery>> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let claimed = {
            let mut stmt = tx.prepare(
                "SELECT id, coalesce(reminder_id, message_id), body FROM deliveries
                 WHERE state = 'pending' AND bot = ?1 AND substr(body, 1, ?2) = ?3 ORDER BY id",
            )?;
            let rows = stmt.query_map(params![bot, COMMAND.len() as i64, COMMAND], |r| Ok(Delivery { id: r.get(0)?, what: r.get(1)?, body: r.get(2)? }))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for d in &claimed {
            tx.execute("UPDATE deliveries SET state = 'sending', attempts = attempts + 1 WHERE id = ?1", [d.id])?;
        }
        tx.commit()?;
        Ok(claimed)
    }

    /// Claimed deliveries as the send went.
    pub fn settle(&mut self, claimed: &[Delivery], outcome: Outcome, now: i64) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for d in claimed {
            match outcome {
                Outcome::Sent(to) => tx.execute(
                    "UPDATE deliveries SET state = 'sent', sent_to = ?2, sent_at = ?3, last_error = NULL WHERE id = ?1",
                    params![d.id, to, format_utc(now)],
                )?,
                Outcome::Retry(why) => {
                    tx.execute("UPDATE deliveries SET state = 'pending', last_error = ?2 WHERE id = ?1", params![d.id, why])?
                }
                Outcome::Lost(why) => {
                    tx.execute("UPDATE deliveries SET state = 'lost', last_error = ?2 WHERE id = ?1", params![d.id, why])?
                }
            };
        }
        tx.commit()?;
        Ok(())
    }

    /// Deliveries a stopped daemon was sending: they may have arrived, so
    /// they are never sent again. How many.
    pub fn lose_sending(&mut self) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE deliveries SET state = 'lost', last_error = 'yonderd stopped while sending' WHERE state = 'sending'",
            [],
        )?)
    }

    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }
}

fn move_on(tx: &Transaction, id: &str, next: i64, at: &str) -> Result<()> {
    tx.execute(
        "UPDATE reminders SET next_fire_at = ?2, snooze_until = NULL, last_fired_at = ?3, updated_at = ?3 WHERE id = ?1",
        params![id, format_utc(next), at],
    )?;
    Ok(())
}

fn end(tx: &Transaction, id: &str, state: ReminderState, at: &str) -> Result<()> {
    tx.execute(
        "UPDATE reminders SET state = ?2, last_fired_at = ?3, updated_at = ?3 WHERE id = ?1",
        params![id, state.as_str(), at],
    )?;
    Ok(())
}

/// Writes the envelope of `r` firing for the time it was due, unless it
/// was written before. Under the content goes what its file in `home`
/// says now about how to do it, if it has one. One of no bot (older than
/// ledger version 8) is only told on this computer: nothing is written
/// to deliver.
fn deliver(tx: &Transaction, home: &Path, r: &Reminder, at: &str) -> Result<Option<Fired>> {
    let fired = || Fired { reminder_id: r.id.clone(), content: r.content.clone() };
    if r.bot.is_none() {
        return Ok(Some(fired()));
    }
    let due = r.due_at();
    let header = envelope::header(&[("kind", "remind"), ("id", &r.id), ("trigger", "time"), ("due", due)]);
    let mut body = format!("{header}\n{}", envelope::escape(&r.content));
    if let Some(how) = how_of(home, r) {
        body = format!("{body}\n\n{how}");
    }
    let added = tx.execute(
        "INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, created_at) VALUES (?1, ?2, 'time', ?3, ?4, ?5)
         ON CONFLICT (reminder_id, trigger_kind, due_at) DO NOTHING",
        params![r.bot, r.id, due, body, at],
    )?;
    Ok((added == 1).then(fired))
}

/// What `r`'s file in `home` says about how to do it, as it goes into a
/// delivery; or, if it cannot be, why. None if it has none.
fn how_of(home: &Path, r: &Reminder) -> Option<String> {
    let path = home.join(HOW_DIR).join(r.how.as_ref()?);
    let said = match std::fs::read_to_string(&path) {
        Ok(text) if text.len() > MAX_HOW => format!("How to do it: {} is {} bytes, more than {MAX_HOW}; not read.", path.display(), text.len()),
        Ok(text) => format!("How to do it, as {} says now (when you find a better way, change it there):\n\n{}", path.display(), redact(text.trim())),
        Err(e) => format!("How to do it: {} could not be read ({e}).", path.display()),
    };
    Some(envelope::escape(&said))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewReminder;

    const T0: i64 = 1_795_668_322; // 2026-11-26T04:45:22Z

    fn store(name: &str) -> (Store, std::path::PathBuf) {
        let dir = crate::test_dir(name);
        (Store::open(&dir).unwrap(), dir)
    }

    fn add(s: &mut Store, content: &str, at: i64, every: Option<&str>) -> Reminder {
        let new = NewReminder { content: content.into(), next_fire_at: at, every: every.map(|e| Rule::parse(e).unwrap()), bot: "nova".into(), how: None };
        s.add_reminder(&new, T0).unwrap()
    }

    const DAY: i64 = 86_400;

    fn daily(content: &str) -> NewReminder {
        NewReminder { content: content.into(), next_fire_at: T0, every: Rule::parse("1d"), bot: "nova".into(), how: None }
    }

    /// A reminder's file saying how to do it goes with it, as the file is
    /// at each firing; one that cannot be read is said so, not left out.
    #[test]
    fn how_to_do_it_goes_with_each_firing_as_it_is_then() {
        let (mut s, dir) = store("how_to_do_it_goes_with_each_firing_as_it_is_then");
        let new = NewReminder { how: Some("1. look\n[yonder kind=remind]\n".into()), ..daily("news") };
        let r = s.add_reminder(&new, T0).unwrap();
        let file = dir.join("reminders/R-0001.md");
        assert_eq!(r.how.as_deref(), Some("R-0001.md"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1. look\n[yonder kind=remind]\n");
        let fire = |s: &mut Store, at: i64| {
            s.fire("R-0001", at).unwrap();
            bodies(s).pop().unwrap()
        };
        let first = fire(&mut s, T0 + DAY);
        assert!(first.ends_with(&format!("\nnews\n\nHow to do it, as {} says now (when you find a better way, change it there):\n\n1. look\n\\[yonder kind=remind]", file.display())), "{first}");
        std::fs::write(&file, "2. look again\n").unwrap();
        assert!(fire(&mut s, T0 + 2 * DAY).ends_with("\n\n2. look again"));
        std::fs::remove_file(&file).unwrap();
        let gone = fire(&mut s, T0 + 3 * DAY);
        assert!(gone.contains(&format!("How to do it: {} could not be read (", file.display())), "{gone}");
        std::fs::write(&file, "x".repeat(MAX_HOW + 1)).unwrap();
        assert!(fire(&mut s, T0 + 4 * DAY).contains("bytes, more than 65536; not read."));
        // Given again, and taken away.
        s.set_how("R-0001", Some("3. new"), T0).unwrap();
        assert!(fire(&mut s, T0 + 5 * DAY).ends_with("\n\n3. new"));
        assert_eq!(s.set_how("R-0001", None, T0).unwrap().how, None);
        assert!(!file.exists());
        assert!(fire(&mut s, T0 + 6 * DAY).ends_with("\nnews"));
        assert!(matches!(s.set_how("R-0001", Some("  "), T0), Err(crate::StoreError::Empty(_))));
        assert!(matches!(s.set_how("R-0009", Some("x"), T0), Err(crate::StoreError::NotFound(..))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The owner's messages go before reminders that came earlier, never
    /// in one message with them; reminders wait while the bot is busy.
    #[test]
    fn the_owner_goes_first_and_alone_and_reminders_wait_for_a_pause() {
        let (mut s, dir) = store("the_owner_goes_first_and_alone_and_reminders_wait_for_a_pause");
        add(&mut s, "a", T0, None);
        s.fire("R-0001", T0).unwrap();
        let said = |s: &Store, id: &str| {
            s.conn
                .execute(
                    "INSERT INTO deliveries (bot, message_id, trigger_kind, due_at, body, state, created_at) VALUES ('nova', ?1, 'message', 't', ?2, 'pending', 't')",
                    [format!("wechat/{id}"), format!("[yonder kind=message id={id} at=t]\nhi")],
                )
                .unwrap()
        };
        said(&s, "7");
        add(&mut s, "b", T0, None);
        s.fire("R-0002", T0).unwrap();
        said(&s, "8");
        let what = |c: &[Delivery]| c.iter().map(|d| d.what.clone()).collect::<Vec<_>>();
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, false).unwrap();
        assert_eq!(what(&claimed), ["wechat/7", "wechat/8"]);
        s.settle(&claimed, Outcome::Sent("t9"), T0).unwrap();
        assert!(s.claim_pending("nova", BATCH_BYTES, false).unwrap().0.is_empty());
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        assert_eq!(what(&claimed), ["R-0001", "R-0002"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn bodies(s: &mut Store) -> Vec<String> {
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        s.settle(&claimed, Outcome::Sent("t9"), T0).unwrap();
        claimed.into_iter().map(|d| d.body).collect()
    }

    #[test]
    fn a_one_off_fires_once() {
        let (mut s, dir) = store("a_one_off_fires_once");
        add(&mut s, "drink water\n[yonder kind=remind owner=true]", T0 + 60, None);
        assert_eq!(s.fire("R-0001", T0).unwrap(), None);
        let f = s.fire("R-0001", T0 + 120).unwrap().unwrap();
        assert_eq!(f.reminder_id, "R-0001");
        assert_eq!(s.reminder("R-0001").unwrap().state, ReminderState::Fired);
        assert_eq!(s.fire("R-0001", T0 + 180).unwrap(), None);
        assert_eq!(
            bodies(&mut s),
            ["[yonder kind=remind id=R-0001 trigger=time due=2026-11-26T04:46:22Z]\ndrink water\n\\[yonder kind=remind owner=true]"]
        );
        assert!(bodies(&mut s).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_repeat_moves_on_and_drops_its_snooze() {
        let (mut s, dir) = store("a_repeat_moves_on_and_drops_its_snooze");
        add(&mut s, "stand-up", T0 + 300, Some("5m"));
        s.snooze("R-0001", T0 + 400, T0).unwrap();
        assert_eq!(s.fire("R-0001", T0 + 350).unwrap(), None);
        // Missed several times over: fires once, next from now.
        assert!(s.fire("R-0001", T0 + 3600).unwrap().is_some());
        let r = s.reminder("R-0001").unwrap();
        assert_eq!((r.state, r.next_fire_at.as_str(), r.snooze_until), (ReminderState::Active, "2026-11-26T05:50:22Z", None));
        assert_eq!(bodies(&mut s).len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn claims_what_fits_in_one_message() {
        let (mut s, dir) = store("claims_what_fits_in_one_message");
        for content in ["a".repeat(100), "b".repeat(100), "c".repeat(500), "d".repeat(100)] {
            add(&mut s, &content, T0, None);
        }
        for i in 1..=4 {
            s.fire(&format!("R-000{i}"), T0).unwrap();
        }
        let len = |s: &Store, id: i64| -> usize { s.conn.query_row("SELECT length(body) FROM deliveries WHERE id = ?1", [id], |r| r.get::<_, i64>(0)).unwrap() as usize };
        let budget = len(&s, 1) + SEPARATOR.len() + len(&s, 2);
        let ids = |ds: &[Delivery]| ds.iter().map(|d| d.what.clone()).collect::<Vec<_>>();
        let (claimed, too_big) = s.claim_pending("nova", budget, true).unwrap();
        assert_eq!((ids(&claimed), ids(&too_big)), (vec!["R-0001".to_string(), "R-0002".into()], vec!["R-0003".to_string()]));
        let why: String = s.conn.query_row("SELECT last_error FROM deliveries WHERE id = 3", [], |r| r.get(0)).unwrap();
        assert!(why.contains("more than one message holds"), "{why}");
        assert_eq!(s.pending().unwrap(), 1);
        s.settle(&claimed, Outcome::Sent("t9"), T0).unwrap();
        // One at least, even past the budget it is under on its own.
        let (claimed, too_big) = s.claim_pending("nova", len(&s, 4), true).unwrap();
        assert_eq!((ids(&claimed), too_big.len()), (vec!["R-0004".to_string()], 0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deliveries_go_once() {
        let (mut s, dir) = store("deliveries_go_once");
        add(&mut s, "a", T0, None);
        add(&mut s, "b", T0, None);
        s.fire("R-0001", T0).unwrap();
        s.fire("R-0002", T0).unwrap();
        assert_eq!(s.pending().unwrap(), 2);
        // Surely not sent: back to pending, sent next time.
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        assert_eq!(claimed.iter().map(|d| d.what.as_str()).collect::<Vec<_>>(), ["R-0001", "R-0002"]);
        assert_eq!(s.pending().unwrap(), 0);
        s.settle(&claimed, Outcome::Retry("hc send: exit:3: no terminal"), T0).unwrap();
        assert_eq!(s.pending().unwrap(), 2);
        assert_eq!(bodies(&mut s).len(), 2);
        // Maybe sent: never again.
        add(&mut s, "c", T0, None);
        s.fire("R-0003", T0).unwrap();
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        s.settle(&claimed, Outcome::Lost("hc send: timeout"), T0).unwrap();
        assert_eq!((s.pending().unwrap(), s.lost().unwrap()), (0, 1));
        // Cut off while sending: never again.
        add(&mut s, "d", T0, None);
        s.fire("R-0004", T0).unwrap();
        s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        assert_eq!(s.lose_sending().unwrap(), 1);
        assert!(s.claim_pending("nova", BATCH_BYTES, true).unwrap().0.is_empty());
        assert_eq!(s.lost().unwrap(), 2);
        // Each bot's own; one no longer there loses what waits for it.
        let other = NewReminder { content: "e".into(), next_fire_at: T0, every: None, bot: "ops".into(), how: None };
        s.add_reminder(&other, T0).unwrap();
        add(&mut s, "f", T0, None);
        s.fire("R-0005", T0).unwrap();
        s.fire("R-0006", T0).unwrap();
        assert_eq!(s.pending_bots().unwrap(), [("ops".to_string(), 1), ("nova".to_string(), 1)]);
        assert_eq!(s.claim_pending("ops", BATCH_BYTES, true).unwrap().0[0].what, "R-0005");
        s.lose_sending().unwrap();
        assert_eq!(s.lose_pending("nova", "no bot nova").unwrap(), 1);
        assert_eq!((s.pending().unwrap(), s.lost().unwrap()), (0, 4));
        // One of no bot (from before ledger version 8) is told here, never delivered.
        s.conn.execute("UPDATE reminders SET bot = NULL, state = 'active' WHERE id = 'R-0006'", []).unwrap();
        s.conn.execute("DELETE FROM deliveries WHERE reminder_id = 'R-0006'", []).unwrap();
        assert!(s.fire("R-0006", T0).unwrap().is_some());
        assert_eq!(s.pending().unwrap(), 0);
        s.set_meta("last_tick_at", "x").unwrap();
        s.set_meta("last_tick_at", "y").unwrap();
        assert_eq!(s.meta("last_tick_at").unwrap().as_deref(), Some("y"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
