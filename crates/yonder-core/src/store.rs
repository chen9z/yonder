//! The ledger: `ledger.db` in Yonder's home, SQLite in WAL mode so
//! the CLI and the daemon can use it at once. Changes run in immediate
//! transactions: a state is read and changed under one write lock.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use yonder_model::{Reminder, ReminderState};

use crate::redact::redact;
use crate::when::{Rule, format_utc};

/// The ledger's version (`PRAGMA user_version`): a new one is made at it
/// (`schema.sql`); one a version before is brought to it (`schema11.sql`).
const VERSION: i64 = 11;
const SCHEMA: &str = include_str!("schema.sql");
const FROM_10: &str = include_str!("schema11.sql");

/// The longest an open waits for another writer of the ledger.
const OPEN_WAIT: Duration = Duration::from_secs(5);

pub(crate) const REMINDER_COLS: &str = "id, content, state, next_fire_at, every_spec, snooze_until, check_cmd, check_hash, \
     check_once, check_until, last_checked_at, check_failures, check_error, last_fired_at, bot, created_at, updated_at";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no {0} {1}")]
    NotFound(&'static str, String),
    #[error("{id} is {state}, not {want}")]
    WrongState {
        id: String,
        state: String,
        want: &'static str,
    },
    #[error("{0} is empty")]
    Empty(&'static str),
    #[error("a check needs a repeat rule")]
    CheckNeedsEvery,
    #[error("{0} is {1} bytes, more than {MAX_CONTENT}")]
    TooLong(&'static str, usize),
    #[error("{0}")]
    Home(#[from] crate::home::HomeError),
    #[error("Yonder home {0}: {1}")]
    Dir(PathBuf, std::io::Error),
    #[error("the ledger is version {0}, newer than this yonder knows")]
    TooNew(i64),
    #[error("the ledger is version {0}, older than this yonder brings up to date (10)")]
    TooOld(i64),
    #[error("ledger: {0}")]
    Sql(#[from] rusqlite::Error),
}

impl StoreError {
    /// A word that names the error for scripts; stays the same across versions.
    pub fn code(&self) -> &'static str {
        match self {
            StoreError::NotFound(..) => "not_found",
            StoreError::WrongState { .. } => "wrong_state",
            StoreError::Empty(_) => "empty",
            StoreError::CheckNeedsEvery => "check_needs_every",
            StoreError::TooLong(..) => "bad_input",
            StoreError::Home(crate::home::HomeError::Relative(_)) => "bad_home",
            StoreError::Home(_) | StoreError::Dir(..) => "home",
            StoreError::TooNew(_) => "ledger_too_new",
            StoreError::TooOld(_) => "ledger_too_old",
            StoreError::Sql(_) => "ledger",
        }
    }
}

pub(crate) type Result<T> = std::result::Result<T, StoreError>;

/// The longest reminder, in bytes: its envelope must fit one message.
pub const MAX_CONTENT: usize = 4096;

/// Yonder's home (`home::dir`), or why there is none.
pub fn home_dir() -> Result<PathBuf> {
    Ok(crate::home::dir()?)
}

/// A reminder to add; times are Unix seconds.
#[derive(Clone, Debug)]
pub struct NewReminder {
    pub content: String,
    pub next_fire_at: i64,
    pub every: Option<Rule>,
    /// The check command and the hash of its first output.
    pub check: Option<(String, String)>,
    /// The check ends after its first change.
    pub check_once: bool,
    /// The check stops after this; None: never.
    pub check_until: Option<i64>,
    /// The bot it is delivered to.
    pub bot: String,
}

pub struct Store {
    pub(crate) conn: Connection,
}

impl Store {
    /// The ledger in Yonder's home.
    pub fn open_default() -> Result<Store> {
        Store::open(&home_dir()?)
    }

    /// The ledger in `dir`, made (only its owner can read it) if need be.
    pub fn open(dir: &Path) -> Result<Store> {
        crate::home::ensure(dir).map_err(|e| StoreError::Dir(dir.into(), e))?;
        let mut conn = Connection::open(dir.join("ledger.db"))?;
        conn.busy_timeout(OPEN_WAIT)?;
        wal(&conn)?;
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
        migrate(&mut conn)?;
        Ok(Store { conn })
    }

    #[cfg(test)]
    fn version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// How long to wait for another writer before giving up.
    pub fn set_busy_timeout(&self, wait: Duration) -> Result<()> {
        Ok(self.conn.busy_timeout(wait)?)
    }

    pub fn add_reminder(&mut self, new: &NewReminder, now: i64) -> Result<Reminder> {
        let content = redact(new.content.trim());
        if content.is_empty() {
            return Err(StoreError::Empty("the reminder"));
        }
        if content.len() > MAX_CONTENT {
            return Err(StoreError::TooLong("the reminder", content.len()));
        }
        if new.check.is_some() && new.every.is_none() {
            return Err(StoreError::CheckNeedsEvery);
        }
        if new.bot.trim().is_empty() {
            return Err(StoreError::Empty("the bot it is for"));
        }
        let now = format_utc(now);
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = next_id(&tx, "reminders", "R")?;
        let (cmd, hash) = new.check.clone().unzip();
        let until = new.check.as_ref().and(new.check_until).map(format_utc);
        tx.execute(
            "INSERT INTO reminders (id, content, state, next_fire_at, every_spec, check_cmd, check_hash, check_once, check_until,
                                    bot, created_at, updated_at)
             VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10)",
            params![
                id,
                content,
                format_utc(new.next_fire_at),
                new.every.map(|r| r.spec()),
                cmd,
                hash,
                new.check.is_some() && new.check_once,
                until,
                new.bot,
                now
            ],
        )?;
        let reminder = get_reminder(&tx, &id)?;
        tx.commit()?;
        Ok(reminder)
    }

    pub fn reminder(&self, id: &str) -> Result<Reminder> {
        get_reminder(&self.conn, id)
    }

    /// Active reminders, or all of them; soonest first.
    pub fn reminders(&self, all: bool) -> Result<Vec<Reminder>> {
        let filter = if all { "" } else { "WHERE state = 'active'" };
        self.query_reminders(filter, [])
    }

    /// Active reminders due at `now`, their snooze over. Changes nothing.
    pub fn due(&self, now: i64) -> Result<Vec<Reminder>> {
        self.query_reminders(
            "WHERE state = 'active' AND next_fire_at <= ?1 AND (snooze_until IS NULL OR snooze_until <= ?1)",
            [format_utc(now)],
        )
    }

    /// An active reminder kept quiet until `until`.
    pub fn snooze(&mut self, id: &str, until: i64, now: i64) -> Result<Reminder> {
        self.change_active(id, "snooze_until = ?2", format_utc(until), now)
    }

    pub fn cancel_reminder(&mut self, id: &str, now: i64) -> Result<Reminder> {
        self.change_active(
            id,
            "state = ?2",
            ReminderState::Cancelled.as_str().into(),
            now,
        )
    }

    fn change_active(&mut self, id: &str, set: &str, value: String, now: i64) -> Result<Reminder> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let r = get_reminder(&tx, id)?;
        if r.state != ReminderState::Active {
            return Err(StoreError::WrongState {
                id: r.id,
                state: r.state.to_string(),
                want: "active",
            });
        }
        tx.execute(
            &format!("UPDATE reminders SET {set}, updated_at = ?3 WHERE id = ?1"),
            params![id, value, format_utc(now)],
        )?;
        let r = get_reminder(&tx, id)?;
        tx.commit()?;
        Ok(r)
    }

    fn query_reminders(&self, filter: &str, args: impl rusqlite::Params) -> Result<Vec<Reminder>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {REMINDER_COLS} FROM reminders {filter}
             ORDER BY max(next_fire_at, coalesce(snooze_until, next_fire_at)), id"
        ))?;
        let reminders = stmt
            .query_map(args, reminder_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(reminders)
    }
}

/// Puts the ledger in WAL mode (it stays so). A new one turns to WAL under
/// an exclusive lock, and SQLite does not wait for that lock when another
/// connection also holds the shared one (both waiting would deadlock): it
/// says busy at once, busy_timeout or not. Two programs opening a new
/// ledger at once (`yonder daemon` starting while `yonder ctl status`
/// looks) hit that; so try again while an open waits, until the other has
/// turned it.
fn wal(conn: &Connection) -> Result<()> {
    let until = Instant::now() + OPEN_WAIT;
    loop {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::DatabaseBusy && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            done => return done.map(drop).map_err(Into::into),
        }
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let version = |c: &Connection| c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    if version(conn)? == VERSION {
        return Ok(());
    }
    // Read again under the write lock: another process may be migrating.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match version(&tx)? {
        VERSION => return Ok(()),
        0 => tx.execute_batch(SCHEMA)?,
        10 => tx.execute_batch(FROM_10)?,
        v if v > VERSION => return Err(StoreError::TooNew(v)),
        v => return Err(StoreError::TooOld(v)),
    }
    tx.pragma_update(None, "user_version", VERSION)?;
    tx.commit()?;
    Ok(())
}

/// The next `T-0001`-style id of `table`.
pub(crate) fn next_id(conn: &Connection, table: &str, prefix: &str) -> Result<String> {
    let last: i64 = conn.query_row(
        &format!("SELECT coalesce(max(CAST(substr(id, 3) AS INTEGER)), 0) FROM {table}"),
        [],
        |r| r.get(0),
    )?;
    Ok(format!("{prefix}-{:04}", last + 1))
}

pub(crate) fn get_reminder(conn: &Connection, id: &str) -> Result<Reminder> {
    conn.query_row(
        &format!("SELECT {REMINDER_COLS} FROM reminders WHERE id = ?1"),
        [id],
        reminder_row,
    )
    .optional()?
    .ok_or_else(|| StoreError::NotFound("reminder", id.into()))
}

fn word<T>(row: &Row, i: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    let s: String = row.get(i)?;
    parse(&s).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            i,
            Type::Text,
            format!("unknown state {s:?}").into(),
        )
    })
}

fn reminder_row(r: &Row) -> rusqlite::Result<Reminder> {
    Ok(Reminder {
        id: r.get(0)?,
        content: r.get(1)?,
        state: word(r, 2, ReminderState::parse)?,
        next_fire_at: r.get(3)?,
        every: r.get(4)?,
        snooze_until: r.get(5)?,
        check_cmd: r.get(6)?,
        check_hash: r.get(7)?,
        check_once: r.get(8)?,
        check_until: r.get(9)?,
        last_checked_at: r.get(10)?,
        check_failures: r.get(11)?,
        check_error: r.get(12)?,
        last_fired_at: r.get(13)?,
        bot: r.get(14)?,
        created_at: r.get(15)?,
        updated_at: r.get(16)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_795_668_322; // 2026-11-26T04:45:22Z

    fn store(name: &str) -> (Store, PathBuf) {
        let dir = crate::test_dir(name);
        (Store::open(&dir).unwrap(), dir)
    }

    /// Two programs opening a new ledger at once (yonder daemon starting
    /// while `yonder ctl status` looks) both get it, made once.
    #[test]
    fn a_new_ledger_opened_at_once_opens_for_all() {
        for round in 0..40 {
            let dir = crate::test_dir(&format!("store-at-once-{round}"));
            let start = std::sync::Arc::new(std::sync::Barrier::new(4));
            let opens: Vec<_> = (0..4)
                .map(|_| {
                    let (dir, start) = (dir.clone(), start.clone());
                    std::thread::spawn(move || {
                        start.wait();
                        Store::open(&dir)
                            .map(|s| s.version().unwrap())
                            .map_err(|e| format!("{e:?}"))
                    })
                })
                .collect();
            for open in opens {
                assert_eq!(open.join().unwrap(), Ok(VERSION), "round {round}");
            }
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    fn once(content: &str, at: i64) -> NewReminder {
        NewReminder {
            content: content.into(),
            next_fire_at: at,
            every: None,
            check: None,
            check_once: false,
            check_until: None,
            bot: "nova".into(),
        }
    }

    fn count(s: &Store, table: &str) -> i64 {
        s.conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn opens_in_wal_mode() {
        let (s, dir) = store("opens_in_wal_mode");
        let pragma = |name: &str| {
            s.conn
                .query_row(&format!("PRAGMA {name}"), [], |r| {
                    r.get::<_, rusqlite::types::Value>(0)
                })
                .unwrap()
        };
        use rusqlite::types::Value::{Integer, Text};
        assert_eq!(pragma("journal_mode"), Text("wal".into()));
        assert_eq!(pragma("foreign_keys"), Integer(1));
        assert_eq!(pragma("synchronous"), Integer(1)); // NORMAL
        assert_eq!(pragma("user_version"), Integer(VERSION));
        drop(s);
        // Opening again keeps what is there.
        let mut s = Store::open(&dir).unwrap();
        s.add_reminder(&once("again", T0), T0).unwrap();
        drop(s);
        assert_eq!(Store::open(&dir).unwrap().reminders(true).unwrap().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Each table's columns and the ledger's indexes, as SQLite has them.
    fn shape(conn: &Connection) -> Vec<String> {
        let mut stmt = conn.prepare("SELECT type, name FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name").unwrap();
        let objects: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|o| o.unwrap())
            .collect();
        let mut shape = Vec::new();
        for (kind, name) in objects {
            let mut cols = conn
                .prepare(&format!(
                    "SELECT name, type, \"notnull\", dflt_value FROM pragma_table_info('{name}')"
                ))
                .unwrap();
            let cols: Vec<String> = cols
                .query_map([], |r| {
                    Ok(format!(
                        "{} {} {} {:?}",
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, Option<String>>(3)?
                    ))
                })
                .unwrap()
                .map(|c| c.unwrap())
                .collect();
            shape.push(format!("{kind} {name}: {}", cols.join(", ")));
        }
        shape
    }

    /// A version 10 ledger loses the tables of what Yonder no longer
    /// does and keeps everything else, ending as a new one is made.
    #[test]
    fn a_version_10_ledger_is_brought_up_to_date() {
        let dir = crate::test_dir("a_version_10_ledger_is_brought_up_to_date");
        let conn = Connection::open(dir.join("ledger.db")).unwrap();
        conn.execute_batch(include_str!("ledger-v10.sql")).unwrap();
        conn.pragma_update(None, "user_version", 10).unwrap();
        conn.execute_batch(
            "INSERT INTO reminders (id, content, state, next_fire_at, every_spec, check_cmd, check_hash, created_at, updated_at, bot)
                 VALUES ('R-0001', 'uptime', 'active', 'n', '5m', 'uptime', 'ab', 't', 't', 'ops');
             INSERT INTO reminders (id, content, state, next_fire_at, created_at, updated_at) VALUES ('R-0002', 'old', 'fired', 'n', 't', 't');
             INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, state, attempts, created_at) VALUES ('ops', 'R-0001', 'time', 'a', 'x', 'sent', 1, 't');
             INSERT INTO deliveries (bot, message_id, trigger_kind, due_at, body, state, created_at, reply, reply_turn) VALUES ('ops', 'wechat/7', 'message', 'b', 'y', 'sent', 't', 'waiting', 3);
             INSERT INTO bot_runs (bot, address, state, started_at, updated_at) VALUES ('ops', 't7', 'ready', 't', 't');
             INSERT INTO meta VALUES ('last_tick_at', 'z');",
        )
        .unwrap();
        drop(conn);
        let mut s = Store::open(&dir).unwrap();
        assert_eq!(s.version().unwrap(), VERSION);
        let r = s.reminder("R-0001").unwrap();
        assert_eq!(
            (r.check_cmd.as_deref(), r.bot.as_deref()),
            (Some("uptime"), Some("ops"))
        );
        assert_eq!(s.reminder("R-0002").unwrap().bot, None);
        let rows: Vec<String> = {
            let mut stmt = s.conn.prepare("SELECT id || ' ' || coalesce(reminder_id, '-') || ' ' || coalesce(reply, '-') || ' ' || coalesce(reply_turn, '-') FROM deliveries ORDER BY id").unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert_eq!(rows, ["1 R-0001 - -", "2 - waiting 3"]);
        assert_eq!(s.meta("last_tick_at").unwrap().as_deref(), Some("z"));
        let fk: i64 = s
            .conn
            .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(fk, 0);
        // Deliveries still point at reminders, and new ones go on from the last id.
        assert!(s.conn.execute("INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, created_at) VALUES ('ops', 'R-0009', 'time', 'c', 'x', 't')", []).is_err());
        s.conn.execute("INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, created_at) VALUES ('ops', 'R-0001', 'time', 'c', 'x', 't')", []).unwrap();
        assert_eq!(s.conn.last_insert_rowid(), 3);
        let (new, new_dir) = store("a_version_10_ledger_is_brought_up_to_date_new");
        assert_eq!(shape(&s.conn), shape(&new.conn));
        s.add_reminder(
            &NewReminder {
                content: "next".into(),
                next_fire_at: 0,
                every: None,
                check: None,
                check_once: false,
                check_until: None,
                bot: "ops".into(),
            },
            0,
        )
        .unwrap();
        drop((s, new));
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(new_dir).unwrap();
    }

    #[test]
    fn refuses_a_ledger_too_old_to_bring_up_to_date() {
        let dir = crate::test_dir("refuses_a_ledger_too_old_to_bring_up_to_date");
        let conn = Connection::open(dir.join("ledger.db")).unwrap();
        conn.execute_batch("CREATE TABLE reminders (id TEXT PRIMARY KEY);")
            .unwrap();
        conn.pragma_update(None, "user_version", 9).unwrap();
        drop(conn);
        assert!(matches!(Store::open(&dir), Err(StoreError::TooOld(9))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refuses_a_newer_ledger() {
        let (s, dir) = store("refuses_a_newer_ledger");
        s.conn.pragma_update(None, "user_version", 99).unwrap();
        drop(s);
        assert!(matches!(Store::open(&dir), Err(StoreError::TooNew(99))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn redacts_what_it_stores() {
        let (mut s, dir) = store("redacts_what_it_stores");
        let r = s
            .add_reminder(
                &once(
                    "HF_TOKEN=hf_abcdefgh expires; rotate sk-1234567890abcdefghijklmno",
                    T0 + 60,
                ),
                T0,
            )
            .unwrap();
        assert_eq!(r.content, "HF_TOKEN=[REDACTED] expires; rotate [REDACTED]");
        let raw: String = s
            .conn
            .query_row("SELECT content FROM reminders", [], |r| r.get(0))
            .unwrap();
        assert!(!raw.contains("sk-"));
        // Long ones and ones for nobody are not kept.
        let long = once(&"x".repeat(MAX_CONTENT + 1), T0);
        assert!(
            matches!(s.add_reminder(&long, T0), Err(StoreError::TooLong(_, n)) if n == MAX_CONTENT + 1)
        );
        let nobody = NewReminder {
            bot: " ".into(),
            ..once("water", T0)
        };
        assert!(matches!(
            s.add_reminder(&nobody, T0),
            Err(StoreError::Empty(_))
        ));
        assert_eq!(count(&s, "reminders"), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn due_snooze_and_cancel() {
        let (mut s, dir) = store("due_snooze_and_cancel");
        let r = s.add_reminder(&once("drink water", T0 + 120), T0).unwrap();
        assert_eq!((r.id.as_str(), r.state), ("R-0001", ReminderState::Active));
        assert_eq!(r.next_fire_at, "2026-11-26T04:47:22Z");
        let ids = |s: &Store, t| {
            s.due(t)
                .unwrap()
                .into_iter()
                .map(|r| r.id)
                .collect::<Vec<_>>()
        };
        assert!(ids(&s, T0).is_empty());
        assert_eq!(ids(&s, T0 + 120), ["R-0001"]);
        assert_eq!(ids(&s, T0 + 180), ["R-0001"]);
        // Looking does not change it.
        assert_eq!(s.reminder("R-0001").unwrap(), r);

        let snoozed = s.snooze("R-0001", T0 + 3600, T0 + 10).unwrap();
        assert_eq!(snoozed.due_at(), "2026-11-26T05:45:22Z");
        assert!(ids(&s, T0 + 180).is_empty());
        assert_eq!(ids(&s, T0 + 3600), ["R-0001"]);

        s.cancel_reminder("R-0001", T0 + 20).unwrap();
        assert!(ids(&s, T0 + 7200).is_empty());
        assert!(s.reminders(false).unwrap().is_empty());
        assert_eq!(
            s.reminders(true).unwrap()[0].state,
            ReminderState::Cancelled
        );
        let again = s.snooze("R-0001", T0 + 9000, T0 + 30);
        assert!(
            matches!(again, Err(StoreError::WrongState { .. })),
            "{again:?}"
        );
        assert_eq!(
            s.reminder("R-0001").unwrap().snooze_until.as_deref(),
            Some("2026-11-26T05:45:22Z")
        );
        assert!(matches!(
            s.cancel_reminder("R-0002", T0),
            Err(StoreError::NotFound("reminder", _))
        ));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reminders_with_rules_checks_and_bots() {
        let (mut s, dir) = store("reminders_with_rules_checks_and_bots");
        let rule = Rule::parse("5m").unwrap();
        let new = NewReminder {
            content: "trainer log".into(),
            next_fire_at: rule.next_after(T0).unwrap(),
            every: Some(rule),
            check: Some(("tail -1 /tmp/example/log".into(), "ab".repeat(32))),
            check_once: true,
            check_until: Some(T0 + 7 * 86400),
            bot: "trainer".into(),
        };
        let r = s.add_reminder(&new, T0).unwrap();
        assert_eq!(r.every.as_deref(), Some("5m"));
        assert!(r.check_once);
        assert_eq!(r.check_until.as_deref(), Some("2026-12-03T04:45:22Z"));
        assert_eq!((r.check_failures, r.last_checked_at.as_deref()), (0, None));
        assert_eq!(r.check_cmd.as_deref(), Some("tail -1 /tmp/example/log"));
        assert_eq!(r.bot.as_deref(), Some("trainer"));

        // A check without a rule: nothing written.
        let no_rule = NewReminder {
            every: None,
            ..new.clone()
        };
        assert!(matches!(
            s.add_reminder(&no_rule, T0),
            Err(StoreError::CheckNeedsEvery)
        ));
        assert_eq!(count(&s, "reminders"), 1);

        // Soonest first.
        s.add_reminder(&once("sooner", T0 + 60), T0).unwrap();
        let order: Vec<_> = s
            .reminders(false)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(order, ["R-0002", "R-0001"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
