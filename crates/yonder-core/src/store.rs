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
/// (`schema.sql`); one a version older is brought to it (`schema16.sql`).
const VERSION: i64 = 16;
const SCHEMA: &str = include_str!("schema.sql");
const FROM_15: &str = include_str!("schema16.sql");

/// The longest an open waits for another writer of the ledger.
const OPEN_WAIT: Duration = Duration::from_secs(5);

pub(crate) const REMINDER_COLS: &str = "id, content, state, next_fire_at, every_spec, snooze_until, last_fired_at, bot, created_at, updated_at, how";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("no {0} {1}")]
    NotFound(&'static str, String),
    #[error("{id} is {state}, not {want}")]
    WrongState { id: String, state: String, want: &'static str },
    #[error("{0} is empty")]
    Empty(&'static str),
    #[error("{0} is {1} bytes, more than {MAX_CONTENT}")]
    TooLong(&'static str, usize),
    #[error("{0}")]
    Home(#[from] crate::home::HomeError),
    #[error("Yonder home {0}: {1}")]
    Dir(PathBuf, std::io::Error),
    #[error("the ledger is version {0}, newer than this yonder knows")]
    TooNew(i64),
    #[error("the ledger is version {0}, older than this yonder brings up to date (15)")]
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

/// Where the files saying how to do reminders are, in Yonder's home: one
/// a reminder, `<id>.md`.
pub const HOW_DIR: &str = "reminders";

/// The longest file saying how to do a reminder, in bytes: it goes whole
/// into each delivery, which must fit one message.
pub const MAX_HOW: usize = 64 << 10;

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
    /// The bot it is delivered to.
    pub bot: String,
    /// How to do it, written to its file in [`HOW_DIR`].
    pub how: Option<String>,
}

pub struct Store {
    pub(crate) conn: Connection,
    /// Yonder's home, where the ledger is.
    pub(crate) dir: PathBuf,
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
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = OFF;")?;
        migrate(&mut conn)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(Store { conn, dir: dir.into() })
    }

    #[cfg(test)]
    fn version(&self) -> Result<i64> {
        Ok(self.conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
    }

    /// A copy of the whole ledger in `dir` (made if need be, only its
    /// owner can read it), `ledger-<day>.db`, written again if there is
    /// one; only the newest `kept` of those stay (another file there, such
    /// as one an upgrade left, is not one of them). What links, reminders and
    /// deliveries were, kept beside the bots' daily commit, which leaves
    /// the ledger out.
    pub fn back_up(&self, dir: &Path, day: &str, kept: usize) -> Result<PathBuf> {
        crate::home::ensure(dir).map_err(|e| StoreError::Dir(dir.into(), e))?;
        let to = dir.join(format!("ledger-{day}.db"));
        let gone = |p: &Path| std::fs::remove_file(p).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) });
        gone(&to).map_err(|e| StoreError::Dir(dir.into(), e))?;
        self.conn.execute("VACUUM INTO ?1", [to.to_string_lossy()])?;
        // SQLite makes it as the umask says; only its owner may read it, like the ledger.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o600)).map_err(|e| StoreError::Dir(to.clone(), e))?;
        let mut made: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| StoreError::Dir(dir.into(), e))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                let day = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("ledger-")?.strip_suffix(".db"));
                day.is_some_and(crate::when::is_day)
            })
            .collect();
        made.sort();
        for old in made.iter().rev().skip(kept) {
            gone(old).map_err(|e| StoreError::Dir(dir.into(), e))?;
        }
        Ok(to)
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
        if new.bot.trim().is_empty() {
            return Err(StoreError::Empty("the bot it is for"));
        }
        let how = new.how.as_deref().map(how_text).transpose()?;
        let now = format_utc(now);
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = next_id(&tx, "reminders", "R")?;
        let file = match &how {
            Some(text) => Some(write_how(&self.dir, &id, text)?),
            None => None,
        };
        let added = tx.execute(
            "INSERT INTO reminders (id, content, state, next_fire_at, every_spec, bot, created_at, updated_at, how)
             VALUES (?1, ?2, 'active', ?3, ?4, ?5, ?6, ?6, ?7)",
            params![
                id,
                content,
                format_utc(new.next_fire_at),
                new.every.map(|r| r.spec()),
                new.bot,
                now,
                file.as_ref().map(|_| how_name(&id)),
            ],
        );
        let done = added.map_err(StoreError::from).and_then(|_| get_reminder(&tx, &id)).and_then(|r| Ok(tx.commit().map(|_| r)?));
        if done.is_err()
            && let Some(file) = file
        {
            let _ = std::fs::remove_file(file);
        }
        done
    }

    /// The file saying how to do `r`, if it has one.
    pub fn how_path(&self, r: &Reminder) -> Option<PathBuf> {
        r.how.as_ref().map(|name| self.dir.join(HOW_DIR).join(name))
    }

    /// Gives reminder `id` a file saying how to do it, `text` (what was
    /// there is replaced); or, with None, takes its file away.
    pub fn set_how(&mut self, id: &str, text: Option<&str>, now: i64) -> Result<Reminder> {
        let text = text.map(how_text).transpose()?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let r = get_reminder(&tx, id)?;
        let name = match &text {
            Some(text) => {
                write_how(&self.dir, &r.id, text)?;
                Some(how_name(&r.id))
            }
            None => {
                if let Some(path) = r.how.as_ref().map(|name| self.dir.join(HOW_DIR).join(name)) {
                    std::fs::remove_file(&path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }).map_err(|e| StoreError::Dir(path, e))?;
                }
                None
            }
        };
        tx.execute("UPDATE reminders SET how = ?2, updated_at = ?3 WHERE id = ?1", params![r.id, name, format_utc(now)])?;
        let r = get_reminder(&tx, id)?;
        tx.commit()?;
        Ok(r)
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
        self.change_active(id, "state = ?2", ReminderState::Cancelled.as_str().into(), now)
    }

    fn change_active(&mut self, id: &str, set: &str, value: String, now: i64) -> Result<Reminder> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let r = get_reminder(&tx, id)?;
        if r.state != ReminderState::Active {
            return Err(StoreError::WrongState { id: r.id, state: r.state.to_string(), want: "active" });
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
        let reminders = stmt.query_map(args, reminder_row)?.collect::<rusqlite::Result<_>>()?;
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
            Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == rusqlite::ErrorCode::DatabaseBusy && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5));
            }
            done => return done.map(drop).map_err(Into::into),
        }
    }
}

/// `text` as it is kept to say how to do a reminder: trimmed, not empty,
/// not too long, and with no secret in it.
fn how_text(text: &str) -> Result<String> {
    let text = redact(text.trim());
    if text.is_empty() {
        return Err(StoreError::Empty("how to do it"));
    }
    if text.len() > MAX_HOW {
        return Err(StoreError::TooLong("how to do it", text.len()));
    }
    Ok(text + "\n")
}

/// The name of reminder `id`'s file saying how to do it.
fn how_name(id: &str) -> String {
    format!("{id}.md")
}

/// Writes `text` as reminder `id`'s file saying how to do it, whole or
/// not at all (beside it first, then moved over it).
fn write_how(home: &Path, id: &str, text: &str) -> Result<PathBuf> {
    let dir = home.join(HOW_DIR);
    let fail = |e| StoreError::Dir(dir.clone(), e);
    crate::home::ensure(&dir).map_err(fail)?;
    let file = dir.join(how_name(id));
    let aside = dir.join(format!(".{}.{}", how_name(id), std::process::id()));
    std::fs::write(&aside, text).and_then(|_| std::fs::rename(&aside, &file)).map_err(|e| {
        let _ = std::fs::remove_file(&aside);
        fail(e)
    })?;
    Ok(file)
}

/// Makes the ledger, or brings it up to date, with foreign keys off (a
/// table they point at is made anew), then checks they all still hold.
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
        15 => tx.execute_batch(FROM_15)?,
        v if v > VERSION => return Err(StoreError::TooNew(v)),
        v => return Err(StoreError::TooOld(v)),
    }
    let broken: Option<String> = tx.query_row("SELECT \"table\" FROM pragma_foreign_key_check", [], |r| r.get(0)).optional()?;
    if let Some(table) = broken {
        return Err(StoreError::Sql(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
            Some(format!("a row of {table} points at nothing after the upgrade")),
        )));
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
    conn.query_row(&format!("SELECT {REMINDER_COLS} FROM reminders WHERE id = ?1"), [id], reminder_row)
        .optional()?
        .ok_or_else(|| StoreError::NotFound("reminder", id.into()))
}

fn word<T>(row: &Row, i: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    let s: String = row.get(i)?;
    parse(&s).ok_or_else(|| rusqlite::Error::FromSqlConversionFailure(i, Type::Text, format!("unknown state {s:?}").into()))
}

fn reminder_row(r: &Row) -> rusqlite::Result<Reminder> {
    Ok(Reminder {
        id: r.get(0)?,
        content: r.get(1)?,
        state: word(r, 2, ReminderState::parse)?,
        next_fire_at: r.get(3)?,
        every: r.get(4)?,
        snooze_until: r.get(5)?,
        last_fired_at: r.get(6)?,
        bot: r.get(7)?,
        created_at: r.get(8)?,
        updated_at: r.get(9)?,
        how: r.get(10)?,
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

    /// A day's copy has what the ledger has; the oldest beyond those kept go.
    #[test]
    fn the_ledger_is_copied_a_day_at_a_time() {
        let (mut s, dir) = store("the_ledger_is_copied_a_day_at_a_time");
        s.add_reminder(&NewReminder { content: "stand-up".into(), next_fire_at: T0 + 60, every: None, bot: "nova".into(), how: None }, T0).unwrap();
        let backups = dir.join("backups");
        for day in ["2026-01-01", "2026-01-02", "2026-01-03", "2026-01-03"] {
            s.back_up(&backups, day, 2).unwrap();
        }
        let mut left: Vec<String> = std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["ledger-2026-01-02.db", "ledger-2026-01-03.db"]);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(backups.join("ledger-2026-01-03.db")).unwrap().permissions().mode() & 0o777, 0o600);
        let copy = Connection::open(backups.join("ledger-2026-01-03.db")).unwrap();
        let n: i64 = copy.query_row("SELECT count(*) FROM reminders", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Only a day's copy (`ledger-<YYYY-MM-DD>.db`, a real day) counts
    /// towards those kept or goes: one an upgrade or the owner left stays.
    #[test]
    fn only_a_day_s_copy_goes_with_the_days() {
        let (s, dir) = store("only_a_day_s_copy_goes_with_the_days");
        let backups = dir.join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        let others = ["ledger-v15-pre-upgrade-20261218.db", "ledger-before-test.db", "ledger-2026-02-30.db"];
        for name in others {
            std::fs::write(backups.join(name), "").unwrap();
        }
        for day in ["2026-12-06", "2026-12-07", "2026-12-08"] {
            s.back_up(&backups, day, 2).unwrap();
        }
        let mut left: Vec<String> = std::fs::read_dir(&backups).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        let mut want = vec!["ledger-2026-12-07.db", "ledger-2026-12-08.db"];
        want.extend(others);
        want.sort();
        assert_eq!(left, want);
        std::fs::remove_dir_all(dir).unwrap();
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
                        Store::open(&dir).map(|s| s.version().unwrap()).map_err(|e| format!("{e:?}"))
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
            bot: "nova".into(),
            how: None,
        }
    }

    fn count(s: &Store, table: &str) -> i64 {
        s.conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn opens_in_wal_mode() {
        let (s, dir) = store("opens_in_wal_mode");
        let pragma = |name: &str| s.conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get::<_, rusqlite::types::Value>(0)).unwrap();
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
        let objects: Vec<(String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|o| o.unwrap()).collect();
        let mut shape = Vec::new();
        for (kind, name) in objects {
            let mut cols = conn.prepare(&format!("SELECT name, type, \"notnull\", dflt_value, pk FROM pragma_table_info('{name}')")).unwrap();
            let cols: Vec<String> = cols
                .query_map([], |r| Ok(format!("{} {} {} {:?} {}", r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, bool>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, i64>(4)?)))
                .unwrap()
                .map(|c| c.unwrap())
                .collect();
            shape.push(format!("{kind} {name}: {}", cols.join(", ")));
        }
        shape
    }

    /// `reminders` as version 15 had it, watching commands.
    const REMINDERS_15: &str = "
        CREATE TABLE reminders (
            id TEXT PRIMARY KEY, content TEXT NOT NULL,
            state TEXT NOT NULL CHECK (state IN ('active', 'fired', 'cancelled', 'expired')),
            next_fire_at TEXT NOT NULL, every_spec TEXT, snooze_until TEXT, last_fired_at TEXT,
            check_cmd TEXT, check_hash TEXT, check_once INTEGER NOT NULL DEFAULT 0 CHECK (check_once IN (0, 1)),
            check_until TEXT, last_checked_at TEXT, check_failures INTEGER NOT NULL DEFAULT 0, check_error TEXT,
            check_alerted INTEGER NOT NULL DEFAULT 0 CHECK (check_alerted IN (0, 1)),
            bot TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, how TEXT,
            CHECK (check_cmd IS NULL OR (every_spec IS NOT NULL AND check_hash IS NOT NULL))
        );
        CREATE INDEX idx_rem_active ON reminders(state, next_fire_at);";

    /// A version 15 ledger keeps everything but what its reminders watched,
    /// ending as a new one is made: one still watching is cancelled, the
    /// deliveries checks made stay, and foreign keys hold again.
    #[test]
    fn a_version_15_ledger_is_brought_up_to_date() {
        let dir = crate::test_dir("a_version_15_ledger_is_brought_up_to_date");
        let conn = Connection::open(dir.join("ledger.db")).unwrap();
        conn.execute_batch(&format!("{SCHEMA}\nDROP TABLE reminders;\n{REMINDERS_15}")).unwrap();
        conn.pragma_update(None, "user_version", 15).unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             INSERT INTO reminders (id, content, state, next_fire_at, every_spec, last_fired_at, created_at, updated_at, bot, how)
                 VALUES ('R-0001', 'old', 'fired', 'n', NULL, 'f', 't', 't', 'ops', 'R-0001.md');
             INSERT INTO reminders (id, content, state, next_fire_at, every_spec, check_cmd, check_hash, created_at, updated_at, bot)
                 VALUES ('R-0002', 'watching', 'active', 'n', '5m', 'true', 'h', 't', 't', 'ops');
             INSERT INTO reminders (id, content, state, next_fire_at, every_spec, check_cmd, check_hash, created_at, updated_at, bot)
                 VALUES ('R-0003', 'watched', 'expired', 'n', '5m', 'true', 'h', 't', 't', 'ops');
             INSERT INTO reminders (id, content, state, next_fire_at, every_spec, snooze_until, created_at, updated_at, bot)
                 VALUES ('R-0004', 'stand-up', 'active', 'n', 'daily@09:00', 's', 't', 't', 'ops');
             INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, state, created_at) VALUES ('ops', 'R-0001', 'time', 'a', 'x', 'sent', 't');
             INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, state, created_at) VALUES ('ops', 'R-0002', 'check_changed', 'a', 'x', 'pending', 't');
             INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, state, created_at) VALUES ('ops', 'R-0003', 'check_expired', 'a', 'x', 'sent', 't');
             INSERT INTO deliveries (bot, message_id, trigger_kind, due_at, body, state, created_at, reply, reply_turn) VALUES ('ops', 'wechat/7', 'message', 'b', 'y', 'sent', 't', 'waiting', 3);
             INSERT INTO links (bot, platform, account, owner, base_url, cursor, context, state, linked_at, heard_at, updated_at)
                 VALUES ('ops', 'wechat', 'b1', 'o1', 'https://ilinkai.weixin.qq.com/', 'k9', 'c1', 'linked', 'l', 'h', 'u');
             INSERT INTO held (bot, platform, text, state, held_at, updated_at) VALUES ('ops', 'wechat', 'later', 'held', 'h', 'u');
             INSERT INTO meta VALUES ('last_tick_at', 'z');",
        )
        .unwrap();
        drop(conn);
        let mut s = Store::open(&dir).unwrap();
        assert_eq!(s.version().unwrap(), VERSION);
        let r = |s: &Store, id: &str| s.reminder(id).unwrap();
        let old = r(&s, "R-0001");
        assert_eq!((old.state, old.bot.as_deref(), old.how.as_deref(), old.last_fired_at.as_deref()), (ReminderState::Fired, Some("ops"), Some("R-0001.md"), Some("f")));
        let watching = r(&s, "R-0002");
        assert_eq!(watching.state, ReminderState::Cancelled);
        assert_ne!(watching.updated_at, "t");
        assert_eq!(r(&s, "R-0003").state, ReminderState::Expired);
        let kept = r(&s, "R-0004");
        assert_eq!((kept.state, kept.every.as_deref(), kept.snooze_until.as_deref(), kept.updated_at.as_str()), (ReminderState::Active, Some("daily@09:00"), Some("s"), "t"));
        let mut stmt = s.conn.prepare("SELECT coalesce(reminder_id, message_id), trigger_kind, state FROM deliveries ORDER BY id").unwrap();
        let deliveries: Vec<(String, String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(|d| d.unwrap()).collect();
        drop(stmt);
        let want = [("R-0001", "time", "sent"), ("R-0002", "check_changed", "pending"), ("R-0003", "check_expired", "sent"), ("wechat/7", "message", "sent")];
        assert_eq!(deliveries, want.map(|(a, b, c)| (a.to_string(), b.to_string(), c.to_string())));
        let link = s.link_of("ops", "wechat").unwrap().unwrap();
        assert_eq!((link.cursor.as_str(), link.context.as_deref(), link.heard_at.as_deref()), ("k9", Some("c1"), Some("h")));
        let reply: String = s.conn.query_row("SELECT reply FROM deliveries WHERE message_id = 'wechat/7'", [], |r| r.get(0)).unwrap();
        assert_eq!(reply, "waiting");
        assert_eq!(s.meta("last_tick_at").unwrap().as_deref(), Some("z"));
        assert_eq!(count(&s, "held"), 1);
        // Foreign keys are on again, and point at the new table.
        let orphan = s.conn.execute("INSERT INTO deliveries (bot, reminder_id, trigger_kind, due_at, body, created_at) VALUES ('ops', 'R-0009', 'time', 'a', 'x', 't')", []);
        assert!(orphan.is_err(), "{orphan:?}");
        assert!(s.conn.execute("DELETE FROM reminders WHERE id = 'R-0001'", []).is_err());
        assert_eq!(s.add_reminder(&once("next", T0), T0).unwrap().id, "R-0005");
        let (new, new_dir) = store("a_version_15_ledger_is_brought_up_to_date_new");
        assert_eq!(shape(&s.conn), shape(&new.conn));
        drop((s, new));
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(new_dir).unwrap();
    }

    #[test]
    fn refuses_a_ledger_too_old_to_bring_up_to_date() {
        let dir = crate::test_dir("refuses_a_ledger_too_old_to_bring_up_to_date");
        let conn = Connection::open(dir.join("ledger.db")).unwrap();
        conn.execute_batch("CREATE TABLE reminders (id TEXT PRIMARY KEY);").unwrap();
        conn.pragma_update(None, "user_version", 14).unwrap();
        drop(conn);
        assert!(matches!(Store::open(&dir), Err(StoreError::TooOld(14))));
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
        let r = s.add_reminder(&once("HF_TOKEN=hf_abcdefgh expires; rotate sk-1234567890abcdefghijklmno", T0 + 60), T0).unwrap();
        assert_eq!(r.content, "HF_TOKEN=[REDACTED] expires; rotate [REDACTED]");
        let raw: String = s.conn.query_row("SELECT content FROM reminders", [], |r| r.get(0)).unwrap();
        assert!(!raw.contains("sk-"));
        // Long ones and ones for nobody are not kept.
        let long = once(&"x".repeat(MAX_CONTENT + 1), T0);
        assert!(matches!(s.add_reminder(&long, T0), Err(StoreError::TooLong(_, n)) if n == MAX_CONTENT + 1));
        let nobody = NewReminder { bot: " ".into(), ..once("water", T0) };
        assert!(matches!(s.add_reminder(&nobody, T0), Err(StoreError::Empty(_))));
        assert_eq!(count(&s, "reminders"), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn due_snooze_and_cancel() {
        let (mut s, dir) = store("due_snooze_and_cancel");
        let r = s.add_reminder(&once("drink water", T0 + 120), T0).unwrap();
        assert_eq!((r.id.as_str(), r.state), ("R-0001", ReminderState::Active));
        assert_eq!(r.next_fire_at, "2026-11-26T04:47:22Z");
        let ids = |s: &Store, t| s.due(t).unwrap().into_iter().map(|r| r.id).collect::<Vec<_>>();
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
        assert_eq!(s.reminders(true).unwrap()[0].state, ReminderState::Cancelled);
        let again = s.snooze("R-0001", T0 + 9000, T0 + 30);
        assert!(matches!(again, Err(StoreError::WrongState { .. })), "{again:?}");
        assert_eq!(s.reminder("R-0001").unwrap().snooze_until.as_deref(), Some("2026-11-26T05:45:22Z"));
        assert!(matches!(s.cancel_reminder("R-0002", T0), Err(StoreError::NotFound("reminder", _))));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reminders_with_rules_and_bots() {
        let (mut s, dir) = store("reminders_with_rules_and_bots");
        let rule = Rule::parse("5m").unwrap();
        let new = NewReminder { content: "trainer log".into(), next_fire_at: rule.next_after(T0).unwrap(), every: Some(rule), bot: "trainer".into(), how: None };
        let r = s.add_reminder(&new, T0).unwrap();
        assert_eq!(r.every.as_deref(), Some("5m"));
        assert_eq!(r.bot.as_deref(), Some("trainer"));

        // Soonest first.
        s.add_reminder(&once("sooner", T0 + 60), T0).unwrap();
        let order: Vec<_> = s.reminders(false).unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(order, ["R-0002", "R-0001"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
