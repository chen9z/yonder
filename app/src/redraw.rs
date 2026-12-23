//! An agent's terminal turned to is taken at the phone's grid, and its
//! program draws itself again for it: clears, then fills, over a few
//! hundred milliseconds. Until it is done, the terminal shows as it was
//! left ([`left`]), not each step on the way; then all at once.
//!
//! Over: drawn again and still for a moment; at the latest [`LONGEST`]
//! after the terminal was reached, or [`UNREACHED`] when it isn't.

use herdc_term::Snapshot;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Still for so long, it won't draw itself again (agy takes 240 ms to
/// begin, or to fill what it cleared).
const STILL: Duration = Duration::from_millis(300);
/// Seen cleared and filled again, or never resized: only what comes with it.
const TOGETHER: Duration = Duration::from_millis(50);
/// One that never rests (a spinner turning) shows as it is by then.
const LONGEST: Duration = Duration::from_millis(1000);
const UNREACHED: Duration = Duration::from_secs(3);

pub struct Redraw {
    made: Instant,
    reached: Option<Instant>,
    changed: Instant,
    /// Its grid is another than it had: it draws itself again.
    resized: bool,
    /// The most rows seen with something on them, as it was left too.
    most: usize,
    /// Filled since it was reached; then cleared.
    filled: bool,
    cleared: bool,
}

/// The terminal at a frame.
pub struct Now {
    pub attached: bool,
    /// It has the grid it will keep.
    pub sized: bool,
    pub changed: bool,
    /// Rows with something on them.
    pub rows: usize,
}

impl Redraw {
    pub fn new(now: Instant, resized: bool, left: Option<&Snapshot>) -> Redraw {
        Redraw { made: now, reached: None, changed: now, resized, most: left.map_or(0, rows), filled: false, cleared: false }
    }

    pub fn resized(&mut self) {
        self.resized = true;
    }

    /// Whether it is over, `now` being so.
    pub fn over(&mut self, at: Instant, now: &Now) -> bool {
        if now.changed {
            self.changed = at;
        }
        if now.attached {
            self.reached.get_or_insert(at);
        }
        let Some(reached) = self.reached else { return at - self.made >= UNREACHED };
        if at - reached >= LONGEST {
            return true;
        }
        self.most = self.most.max(now.rows);
        if now.rows == 0 || now.rows * 3 < self.most {
            self.cleared |= self.filled;
            return false;
        }
        self.filled = true;
        let still = if self.cleared || !self.resized { TOGETHER } else { STILL };
        now.sized && at - self.changed >= still
    }
}

/// How many rows of `s` have something on them.
pub fn rows(s: &Snapshot) -> usize {
    s.lines.iter().filter(|r| r.runs.iter().any(|run| !run.text.trim().is_empty())).count()
}

thread_local! {
    static LEFT: RefCell<Option<(String, Left)>> = const { RefCell::new(None) };
}

/// A terminal as it was left, and the room it had (to be drawn in before
/// the page made again is laid out).
#[derive(Clone)]
pub struct Left {
    pub shown: Arc<Snapshot>,
    pub room: (f32, f32),
}

/// The terminal of `who`, left so: one is kept, the last.
pub fn leave(who: String, left: Left) {
    let _ = LEFT.try_with(|l| *l.borrow_mut() = Some((who, left)));
}

/// How the terminal of `who` was left.
pub fn left(who: &str) -> Option<Left> {
    LEFT.with(|l| l.borrow().as_ref().filter(|(w, _)| w == who).map(|(_, s)| s.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// When it is over, told `(ms, rows)` as they change, a frame each 16 ms.
    fn over(resized: bool, most: usize, changes: &[(u64, usize)]) -> u64 {
        let made = Instant::now();
        let mut r = Redraw::new(made, resized, None);
        r.most = most;
        let (mut next, mut rows) = (0, 0);
        for ms in (0..5000).step_by(16) {
            let mut changed = false;
            while next < changes.len() && changes[next].0 <= ms {
                (rows, changed) = (changes[next].1, true);
                next += 1;
            }
            if r.over(made + Duration::from_millis(ms), &Now { attached: next > 0, sized: true, changed, rows }) {
                return ms;
            }
        }
        panic!("never over");
    }

    /// As agy did on a Galaxy Note10, its steps timed there.
    #[test]
    fn it_shows_once_drawn_again() {
        // First seen: as it was at the old grid, cleared but its last row, filled.
        let first = over(true, 0, &[(14, 0), (48, 39), (70, 1), (305, 40)]);
        assert!((305..400).contains(&first), "{first}");
        // Turned to again: cleared already when reached.
        let again = over(true, 40, &[(12, 0), (60, 1), (210, 40)]);
        assert!((210..560).contains(&again), "{again}");
    }

    #[test]
    fn it_never_waits_long() {
        // Not resized: nothing is drawn again.
        assert!(over(false, 40, &[(12, 40)]) < 100);
        // Never still, or left empty: as it is, a second after it was reached.
        let spins: Vec<(u64, usize)> = (1..100).map(|n| (n * 40, 30)).collect();
        assert!((1000..1100).contains(&over(true, 30, &spins)));
        assert!((1000..1100).contains(&over(true, 30, &[(12, 0)])));
        // Not reached: its own notice shows.
        assert!((3000..3100).contains(&over(true, 30, &[])));
    }
}
