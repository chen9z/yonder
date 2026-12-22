//! When the person is told the line is down: not while it is back in a
//! moment (the app put away a while loses it), and, told, not for a blink.

use nsh_core::platform::Lifecycle;
use nsh_core::prelude::*;
use std::time::{Duration, Instant};

/// Down this long, the app in front, it is said.
const QUIET: Duration = Duration::from_secs(5);
/// Said, it stays at least this long: to be read.
const LEAST: Duration = Duration::from_secs(2);
/// Down again this soon after it was back, it never was.
const HOLDS: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Up,
    Down,
    /// The app out of sight: nobody waits.
    Away,
}

/// One time the line was down: since when, said since when, back since when.
#[derive(Clone, Copy, Default)]
struct Quiet {
    down: Option<Instant>,
    said: Option<Instant>,
    up: Option<Instant>,
}

impl Quiet {
    /// Whether it is said now, and when to look again if nothing happens.
    fn step(&mut self, line: Line, now: Instant) -> (bool, Option<Duration>) {
        let left = |from: Instant, long: Duration| (from + long).checked_duration_since(now).filter(|d| !d.is_zero());
        // Back long enough, and said long enough: over.
        if let Some(up) = self.up
            && left(up, HOLDS).is_none()
            && self.said.is_none_or(|said| left(said, LEAST).is_none())
        {
            *self = Quiet::default();
        }
        match line {
            Line::Away => {
                *self = Quiet::default();
                (false, None)
            }
            Line::Down => {
                self.up = None;
                let wait = left(*self.down.get_or_insert(now), QUIET);
                if wait.is_none() {
                    self.said.get_or_insert(now);
                }
                (self.said.is_some(), wait.filter(|_| self.said.is_none()))
            }
            Line::Up if self.down.is_none() => (false, None),
            Line::Up => {
                let up = *self.up.get_or_insert(now);
                let stays = self.said.and_then(|said| left(said, LEAST));
                (stays.is_some(), stays.or_else(|| left(up, HOLDS)))
            }
        }
    }
}

/// Whether to say the line is down, `up` telling how it is: for as long as
/// the current owner lives.
pub fn said(up: impl Fn() -> bool + 'static) -> Signal<bool> {
    let (said, quiet, turn) = (signal(false), stored(Quiet::default()), stored(0u64));
    let line = computed(move || match lifecycle() {
        Lifecycle::Background => Line::Away,
        _ if up() => Line::Up,
        _ => Line::Down,
    });
    effect(move || look(line.get(), said, quiet, turn));
    said
}

fn look(line: Line, said: Signal<bool>, quiet: Stored<Quiet>, turn: Stored<u64>) {
    let mine = turn.get() + 1;
    turn.replace(mine);
    let mut now = quiet.get();
    let (says, again) = now.step(line, Instant::now());
    quiet.replace(now);
    if said.get_untracked() != says {
        said.set(says);
    }
    if let Some(after) = again {
        set_timeout(after, move || {
            if turn.get() == mine {
                look(line, said, quiet, turn);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps through `(at ms, line, said?)`.
    fn goes(steps: &[(u64, Line, bool)]) {
        let (mut q, start) = (Quiet::default(), Instant::now());
        for &(at, line, says) in steps {
            assert_eq!(q.step(line, start + Duration::from_millis(at)).0, says, "at {at}: {line:?}");
        }
    }

    #[test]
    fn back_in_a_moment_is_not_said() {
        goes(&[(0, Line::Up, false), (100, Line::Down, false), (5000, Line::Down, false), (5050, Line::Up, false), (7000, Line::Up, false)]);
    }

    #[test]
    fn said_it_stays_to_be_read() {
        goes(&[(0, Line::Down, false), (5000, Line::Down, true), (5100, Line::Up, true), (6900, Line::Up, true), (7000, Line::Up, false)]);
        goes(&[(0, Line::Down, false), (5000, Line::Down, true), (20_000, Line::Up, false)]);
    }

    #[test]
    fn a_line_that_comes_and_goes_is_down_all_along() {
        goes(&[(0, Line::Down, false), (3000, Line::Up, false), (3500, Line::Down, false), (5000, Line::Down, true)]);
        // Back for good, then down: another time.
        goes(&[(0, Line::Down, false), (3000, Line::Up, false), (4500, Line::Down, false), (9000, Line::Down, false), (9500, Line::Down, true)]);
    }

    #[test]
    fn out_of_sight_it_starts_over() {
        goes(&[(0, Line::Down, false), (5000, Line::Down, true), (5100, Line::Away, false), (60_000, Line::Down, false), (65_000, Line::Down, true)]);
    }

    #[test]
    fn it_looks_again_when_something_would_change() {
        let (mut q, t) = (Quiet::default(), Instant::now());
        assert_eq!(q.step(Line::Down, t).1, Some(QUIET));
        assert_eq!(q.step(Line::Down, t + QUIET).1, None, "said: until the line changes");
        assert_eq!(q.step(Line::Up, t + QUIET).1, Some(LEAST));
        assert_eq!(q.step(Line::Up, t + QUIET + LEAST), (false, None));
    }
}
