//! A bot runs in one terminal (its messages and answers go to that one):
//! its start takes its seat, its lock (`run/<name>.lock`, held from
//! looking for another terminal of it until it becomes its harness: let go
//! at `exec`) and its start written down (`run/<name>.starting`) for the
//! next start to see while hc does not yet see its harness there. A
//! worker, as many at once as asked, takes none (ADR 0034).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bot::Kind;
use crate::exec::Lock;
use crate::hc::Holder;

/// A terminal at a shell counts as running what started there this long
/// after its start: its harness is not up yet. After, it is one the
/// harness left (as the daemon waits, `daemon::SLOW_START`).
pub const START_GRACE: i64 = 300;

/// A start of a harness: its terminal, and when (secs).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    pub terminal: String,
    pub at: i64,
}

impl Start {
    /// Whether `holder` (a live terminal labelled as it, as hc said at
    /// `now`) runs it: its terminal, its harness up there, or at a shell
    /// under [`START_GRACE`] after it started.
    pub fn runs_in(&self, holder: &Holder, now: i64) -> bool {
        holder.address == self.terminal && (!holder.shell || now - self.at < START_GRACE)
    }

    /// As `run/<name>.starting` has it: `<terminal> <secs>`.
    fn parse(text: &str) -> Option<Start> {
        let (terminal, at) = text.trim().split_once(' ')?;
        Some(Start { terminal: terminal.to_owned(), at: at.parse().ok()? })
    }
}

/// The terminals among `holders` where a bot runs, or is starting: any
/// whose harness says what it is; one at a shell only as its last start
/// (`last`) runs there.
fn occupied(holders: &[Holder], last: Option<&Start>, now: i64) -> Vec<String> {
    holders.iter().filter(|h| !h.shell || last.is_some_and(|s| s.runs_in(h, now))).map(|h| h.address.clone()).collect()
}

/// What a start holds of its name till it becomes its harness.
pub enum Seat {
    Bot { starting: PathBuf, _lock: Lock },
    Worker,
}

#[derive(Debug)]
pub enum SeatError {
    /// Another start held its lock all of the patience given.
    Held,
    /// hc did not say where it runs.
    Unknown(String),
    /// It runs, or is starting, in these terminals.
    Running(Vec<String>),
    Io(PathBuf, std::io::Error),
}

impl Seat {
    /// The seat of `name` (a `kind`) in `run`, for a start in `terminal`:
    /// its lock, waited for up to `patience`; then where it runs, as hc
    /// says (`holders`: its live terminals but `terminal`), none.
    pub fn take(run: &Path, kind: Kind, name: &str, terminal: &str, patience: Duration, holders: impl FnOnce() -> Result<Vec<Holder>, String>) -> Result<Seat, SeatError> {
        if kind == Kind::Worker {
            return Ok(Seat::Worker);
        }
        let lock = run.join(format!("{name}.lock"));
        let lock = Lock::take(&lock, patience).map_err(|e| SeatError::Io(lock, e))?.ok_or(SeatError::Held)?;
        let now = crate::when::now();
        let holders = holders().map_err(SeatError::Unknown)?;
        let starting = run.join(format!("{name}.starting"));
        let last = std::fs::read_to_string(&starting).ok().and_then(|t| Start::parse(&t));
        let other = occupied(&holders, last.as_ref(), now);
        if !other.is_empty() {
            return Err(SeatError::Running(other));
        }
        match std::fs::write(&starting, format!("{terminal} {now}\n")) {
            Ok(()) => Ok(Seat::Bot { starting, _lock: lock }),
            Err(e) => Err(SeatError::Io(starting, e)),
        }
    }

    /// Given back, not started: its start no longer written down (its
    /// lock let go when it is dropped).
    pub fn leave(&self) -> std::io::Result<()> {
        match self {
            Seat::Bot { starting, .. } => std::fs::remove_file(starting).map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", starting.display()))),
            Seat::Worker => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A terminal of the bot at a shell is it while it starts there, and
    /// not long after; one whose harness says what it is always is.
    #[test]
    fn a_bot_starting_at_a_shell_holds_its_name() {
        let holders = [Holder { address: "t1".into(), shell: true }, Holder { address: "t2".into(), shell: false }, Holder { address: "t3".into(), shell: true }];
        let at = |text: &str| occupied(&holders, Start::parse(text).as_ref(), 1000);
        assert_eq!(occupied(&holders, None, 1000), ["t2"]);
        assert_eq!(at("t1 900\n"), ["t1", "t2"]);
        assert_eq!(at("t1 600\n"), ["t2"]);
        assert_eq!(at(&format!("t1 {}", 1000 - START_GRACE + 1)), ["t1", "t2"]);
        assert_eq!(at(&format!("t1 {}", 1000 - START_GRACE)), ["t2"]);
        assert_eq!(at("t9 990"), ["t2"]);
        assert_eq!(at("garbled"), ["t2"]);
        assert!(occupied(&[], Start::parse("t1 999").as_ref(), 1000).is_empty());
    }

    /// Of two starts of a bot at once, the second waits for the first, and
    /// finds it starting; given back, its start is no longer written. A
    /// worker takes no seat.
    #[test]
    fn a_bot_s_seat_is_one_at_a_time() {
        let run = crate::test_dir("seat");
        let wait = Duration::from_millis(100);
        let none = || Ok(vec![]);
        let first = Seat::take(&run, Kind::Bot, "ops", "t1", wait, none).unwrap();
        assert!(matches!(Seat::take(&run, Kind::Bot, "ops", "t2", wait, none), Err(SeatError::Held)));
        assert!(Seat::take(&run, Kind::Bot, "nova", "t2", wait, || Err("no hc".into())).is_err_and(|e| matches!(e, SeatError::Unknown(_))));
        assert!(matches!(Seat::take(&run, Kind::Worker, "ops", "t2", wait, none), Ok(Seat::Worker)));
        drop(first);
        let shell = || Ok(vec![Holder { address: "t1".into(), shell: true }]);
        assert!(matches!(Seat::take(&run, Kind::Bot, "ops", "t2", wait, shell), Err(SeatError::Running(at)) if at == ["t1"]));
        assert!(std::fs::read_to_string(run.join("ops.starting")).unwrap().starts_with("t1 "));
        let second = Seat::take(&run, Kind::Bot, "ops", "t2", wait, none).unwrap();
        second.leave().unwrap();
        assert!(!run.join("ops.starting").exists());
        drop(second);
        assert!(Seat::take(&run, Kind::Bot, "ops", "t3", wait, shell).is_ok());
        std::fs::remove_dir_all(run).unwrap();
    }
}
