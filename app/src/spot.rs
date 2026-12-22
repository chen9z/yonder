//! Where a conversation is read: at its end as it grows, but never past
//! the message just sent (its answer is read from the start); or where the
//! person left it, kept on the phone for when it is opened again.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Within this of the end, the list is at the end and stays there as
/// the conversation grows.
const NEAR_END: f32 = 48.0;

/// What is left over a row brought to the top.
const OVER: f32 = 8.0;

/// A row, and how far under its top the page begins.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct At {
    row: String,
    under: f32,
}

/// A spot left, not at the end.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Left {
    at: At,
    /// The last row then: another, more was said since.
    last: String,
    /// The folded turns that were open.
    pub open: Vec<String>,
}

/// Where to scroll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    End,
    To(f32),
}

pub struct Spot {
    /// Each row's top, as last laid out.
    tops: HashMap<String, f32>,
    rows: Vec<String>,
    offset: f32,
    height: f32,
    /// Of the list on screen.
    window: f32,
    follows: bool,
    /// The message just sent, the row it is in: followed no further than it.
    sent: Option<String>,
    /// Held there while the rows change, until the person scrolls.
    held: Option<At>,
    /// Where it was last asked to scroll, and whether it got there.
    asked: Option<(f32, bool)>,
    /// The last row when it was left.
    last: Option<String>,
    /// The folded turns open now.
    pub open: Vec<String>,
}

impl Default for Spot {
    fn default() -> Self {
        Spot { tops: HashMap::new(), rows: Vec::new(), offset: 0.0, height: 0.0, window: 0.0, follows: true, sent: None, held: None, asked: None, last: None, open: Vec::new() }
    }
}

impl Spot {
    /// Opened where it was `left`.
    pub fn back_to(left: &Left) -> Spot {
        Spot { follows: false, held: Some(left.at.clone()), last: Some(left.last.clone()), open: left.open.clone(), ..Spot::default() }
    }

    /// The rows it has now.
    pub fn rows(&mut self, rows: Vec<String>) {
        let now: HashSet<&String> = rows.iter().collect();
        self.tops.retain(|row, _| now.contains(row) || self.sent.as_ref() == Some(row));
        // Left at a row no longer there: at the end, as one never left.
        if !rows.is_empty() && self.held.as_ref().is_some_and(|at| !now.contains(&at.row)) {
            self.held = None;
            self.follows = true;
        }
        self.rows = rows;
    }

    pub fn row_at(&mut self, row: &str, top: f32) {
        self.tops.insert(row.to_owned(), top);
    }

    /// As tall as `height` now; whether it grew.
    pub fn grew(&mut self, height: f32) -> bool {
        height > std::mem::replace(&mut self.height, height) + 1.0
    }

    pub fn window(&mut self, window: f32) {
        self.window = window;
    }

    /// Scrolled, by a finger or as asked.
    pub fn scrolled(&mut self, offset: f32, window: f32, height: f32) {
        (self.offset, self.window, self.height) = (offset, window, height);
        if let Some((to, there)) = &mut self.asked {
            if (offset - *to).abs() <= 1.0 {
                *there = true;
            } else if *there {
                self.held = None;
            }
        }
        if self.held.is_some() {
            return;
        }
        self.follows = offset >= self.end() - NEAR_END;
        // At the end past the message sent: read on, it follows as ever.
        if self.follows && self.sent_at().is_some_and(|top| top < offset - 1.0) {
            self.sent = None;
        }
    }

    /// Where to be now that rows were laid out; None: where it is.
    pub fn settle(&mut self) -> Option<Go> {
        let end = self.end();
        let to = match &self.held {
            Some(at) => (self.tops.get(&at.row)? + at.under).clamp(0.0, end),
            None if !self.follows => return None,
            None if self.sent.is_none() => end,
            None => self.sent_at()?.min(end),
        };
        if self.asked.is_none_or(|(was, _)| (was - to).abs() > 1.0) {
            self.asked = Some((to, false));
        }
        self.offset = to;
        Some(if to >= end { Go::End } else { Go::To(to) })
    }

    /// Whether more is under what shows.
    pub fn away(&self) -> bool {
        self.offset < self.end() - NEAR_END
    }

    /// Whether more was said since it was left, not come to yet.
    pub fn more_since(&self) -> bool {
        self.away() && self.last.as_ref().is_some_and(|last| self.rows.last().is_some_and(|now| now != last))
    }

    /// A finger scrolls it: no longer held.
    pub fn taken(&mut self) {
        self.held = None;
    }

    /// To the end, and on with it.
    pub fn follow_end(&mut self) {
        (self.follows, self.sent, self.held, self.last) = (true, None, None, None);
    }

    /// Sent, in `row`: followed until that is at the top.
    pub fn sent(&mut self, row: String) {
        self.follow_end();
        self.sent = Some(row);
    }

    /// The message sent, in `was` until now, shows in another row, or in
    /// none (it didn't go).
    pub fn sent_is(&mut self, was: &str, row: Option<String>) {
        if self.sent.as_deref() == Some(was) {
            self.sent = row;
        }
    }

    /// Whether where `row` is says where to be.
    pub fn goes_by(&self, row: &str) -> bool {
        self.sent.as_deref() == Some(row) || self.held.as_ref().is_some_and(|at| at.row == row)
    }

    /// Whether it stops short of the end for the message sent.
    pub fn stops_at_sent(&self) -> bool {
        self.held.is_none() && self.sent_at().is_some_and(|top| (self.offset - top).abs() <= 1.0)
    }

    /// Rows are about to come in above: what is at the top stays there.
    pub fn hold(&mut self) {
        self.held = self.here();
        self.asked = None;
    }

    /// Where it is left, with more under it; None at the end.
    pub fn left(&self) -> Option<Left> {
        // Gone before it got back there: still there.
        let at = if self.held.is_some() { self.held.clone() } else { self.here().filter(|_| self.away()) }?;
        let last = self.last.clone().filter(|_| self.more_since() || self.rows.is_empty()).or_else(|| self.rows.last().cloned())?;
        Some(Left { at, last, open: self.open.clone() })
    }

    fn here(&self) -> Option<At> {
        let top = |row: &String| self.tops.get(row).copied();
        let row = self.rows.iter().rfind(|r| top(r).is_some_and(|t| t <= self.offset)).or(self.rows.first())?;
        Some(At { row: row.clone(), under: self.offset - top(row)? })
    }

    fn end(&self) -> f32 {
        (self.height - self.window).max(0.0)
    }

    fn sent_at(&self) -> Option<f32> {
        Some((self.tops.get(self.sent.as_ref()?)? - OVER).max(0.0))
    }
}

/// The spots left ([`Left`]), each in whose conversation, the newest
/// last: in the app's storage, the newest [`KEPT`].
const SPOTS: &str = "spots";
const KEPT: usize = 32;

fn spots() -> Vec<(String, Left)> {
    nsh_core::storage::Storage::get_item(SPOTS).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Where `who`'s conversation was left.
pub fn left(who: &str) -> Option<Left> {
    spots().into_iter().find(|(w, _)| w == who).map(|(_, left)| left)
}

/// Keeps where `who`'s conversation is left; at its end, nothing.
pub fn keep(who: &str, left: Option<Left>) {
    let was = spots();
    let mut now = was.clone();
    now.retain(|(w, _)| w != who);
    now.extend(left.map(|l| (who.to_owned(), l)));
    let over = now.len().saturating_sub(KEPT);
    now.drain(..over);
    if now != was
        && let Err(full) = nsh_core::storage::Storage::set_item(SPOTS, serde_json::to_string(&now).unwrap_or_default())
    {
        log::warn!("a spot not kept: {full:?}");
    }
}

/// The agent whose newest words are asked for (a note of it pressed): its
/// conversation goes to its end, wherever it was left.
#[derive(Clone, Default, PartialEq)]
pub struct Newest(pub Option<String>);

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of these heights, laid out in a window of 100: where it goes.
    fn lay(p: &mut Spot, rows: &[(&str, f32)]) -> Option<Go> {
        p.rows(rows.iter().map(|(r, _)| (*r).to_owned()).collect());
        p.window(100.0);
        let mut y = 0.0;
        for (row, tall) in rows {
            p.row_at(row, y);
            y += tall;
        }
        p.grew(y);
        let go = p.settle();
        // The list says so.
        if go.is_some() {
            let (offset, height) = (p.offset, p.height);
            p.scrolled(offset, 100.0, height);
        }
        go
    }

    #[test]
    fn it_follows_the_end_but_not_past_the_message_sent() {
        let mut p = Spot::default();
        assert_eq!(lay(&mut p, &[("a", 300.0)]), Some(Go::End));
        p.sent("m".into());
        assert_eq!(lay(&mut p, &[("a", 300.0), ("m", 40.0)]), Some(Go::End));
        // The answer still fits under it.
        assert_eq!(lay(&mut p, &[("a", 300.0), ("m", 40.0), ("b", 30.0)]), Some(Go::End));
        assert!(!p.away());
        // It doesn't any more: the message at the top, and there it stays.
        assert_eq!(lay(&mut p, &[("a", 300.0), ("m", 40.0), ("b", 500.0)]), Some(Go::To(292.0)));
        assert!(p.away() && p.stops_at_sent());
        assert_eq!(lay(&mut p, &[("a", 300.0), ("m", 40.0), ("b", 900.0)]), None);
        assert_eq!(p.offset, 292.0);
        // Read to the end by hand: followed again, past it.
        p.scrolled(1140.0, 100.0, 1240.0);
        assert_eq!(lay(&mut p, &[("a", 300.0), ("m", 40.0), ("b", 950.0)]), Some(Go::End));
        assert!(!p.away());
    }

    #[test]
    fn a_message_sent_moving_to_its_own_row_is_waited_for() {
        let mut p = Spot::default();
        lay(&mut p, &[("a", 300.0)]);
        p.sent("sent:0".into());
        lay(&mut p, &[("a", 300.0), ("sent:0", 40.0)]);
        // In its session with a long answer at once: its row isn't laid
        // out yet as the whole is.
        p.sent_is("sent:0", Some("m".into()));
        p.rows(vec!["a".into(), "m".into(), "b".into()]);
        p.grew(1000.0);
        assert_eq!(p.settle(), None);
        p.row_at("m", 300.0);
        assert_eq!(p.settle(), Some(Go::To(292.0)));
    }

    #[test]
    fn scrolled_up_it_stays_and_is_opened_there_again() {
        let mut p = Spot::default();
        let rows = [("a", 300.0), ("b", 300.0), ("c", 300.0)];
        lay(&mut p, &rows);
        assert_eq!(p.left(), None, "at the end");
        p.scrolled(350.0, 100.0, 900.0);
        assert_eq!(lay(&mut p, &[("a", 300.0), ("b", 300.0), ("c", 600.0)]), None);
        p.open = vec!["f".into()];
        let left = p.left().unwrap();
        assert_eq!(left, Left { at: At { row: "b".into(), under: 50.0 }, last: "c".into(), open: vec!["f".into()] });
        // Opened again, more before it: there, and held as rows change.
        let mut p = Spot::back_to(&left);
        assert_eq!(p.left(), Some(left.clone()), "gone before it was laid out");
        assert_eq!(lay(&mut p, &[("z", 100.0), ("a", 300.0), ("b", 300.0), ("c", 300.0)]), Some(Go::To(450.0)));
        assert_eq!(lay(&mut p, &[("z", 120.0), ("a", 300.0), ("b", 300.0), ("c", 300.0)]), Some(Go::To(470.0)));
        assert!(p.away() && !p.more_since());
        lay(&mut p, &[("z", 120.0), ("a", 300.0), ("b", 300.0), ("c", 300.0), ("d", 10.0)]);
        assert!(p.more_since());
        assert_eq!(p.left().unwrap().last, "c", "still not come to");
        // Scrolled by hand: no longer held.
        p.scrolled(200.0, 100.0, 1020.0);
        assert_eq!(lay(&mut p, &[("z", 10.0), ("a", 300.0), ("b", 300.0), ("c", 300.0)]), None);
        // Its row gone (another session): the end.
        let mut p = Spot::back_to(&left);
        assert_eq!(lay(&mut p, &[("x", 300.0)]), Some(Go::End));
    }

    #[test]
    fn earlier_lines_come_in_above_what_is_read() {
        let mut p = Spot::default();
        lay(&mut p, &[("b", 300.0), ("c", 300.0)]);
        p.scrolled(20.0, 100.0, 600.0);
        p.hold();
        assert_eq!(lay(&mut p, &[("a", 400.0), ("b", 300.0), ("c", 300.0)]), Some(Go::To(420.0)));
    }
}
