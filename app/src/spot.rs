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

/// A row and the piece of it ([`crate::pieces`]), and how far under that
/// one's top the page begins.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct At {
    row: String,
    #[serde(default)]
    piece: usize,
    under: f32,
    /// How tall that was, when that is about to change with its words'
    /// size: as far into it as before, not as many points.
    #[serde(skip)]
    of: Option<f32>,
}

/// A spot left, not at the end.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Left {
    at: At,
    /// The last row then: another, more was said since.
    last: String,
    /// The folded turns that were open.
    pub open: Vec<String>,
    /// The rows on screen, if the person scrolled there: a turn's steps
    /// among them aren't folded away.
    #[serde(default)]
    on: Vec<String>,
    /// Whose rows they are: a session's file (codex's and agy's rows are
    /// numbered in it, the same in each).
    #[serde(default)]
    session: Option<String>,
}

/// Where to scroll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    End,
    To(f32),
}

pub struct Spot {
    /// Each row's top and height, as last laid out.
    tops: HashMap<String, (f32, f32)>,
    /// The same of a row's pieces, from its top.
    pieces: HashMap<String, Vec<(f32, f32)>>,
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
    /// Held only for a change of the rows (not till it is back where it was
    /// left): at the end after it, the end is followed.
    passing: bool,
    /// Something opens or folds where it was pressed, not laid out yet: held
    /// at the end too.
    pressed: bool,
    /// Where it was last asked to scroll, and, once there, how tall it was.
    asked: Option<(f32, Option<f32>)>,
    /// Where it was before it was asked to scroll, until it is there: the
    /// list may still say so late.
    before: Vec<f32>,
    /// The last row when it was left.
    last: Option<String>,
    /// The folded turns open now.
    pub open: Vec<String>,
    /// As [`Left`]'s, until it is back there.
    on: Vec<String>,
    session: Option<String>,
}

impl Default for Spot {
    fn default() -> Self {
        Spot { tops: HashMap::new(), pieces: HashMap::new(), rows: Vec::new(), offset: 0.0, height: 0.0, window: 0.0, follows: true, sent: None, held: None, passing: false, pressed: false, asked: None, before: Vec::new(), last: None, open: Vec::new(), on: Vec::new(), session: None }
    }
}

impl Spot {
    /// Opened where it was `left`.
    pub fn back_to(left: &Left) -> Spot {
        Spot { follows: false, held: Some(left.at.clone()), last: Some(left.last.clone()), open: left.open.clone(), on: left.on.clone(), session: left.session.clone(), ..Spot::default() }
    }

    /// The rows to come are of the session in `file`: a place in another
    /// is none in it.
    pub fn session(&mut self, file: &str) {
        if self.session.as_ref().is_some_and(|was| was != file) {
            (self.held, self.last, self.follows) = (None, None, true);
            self.on.clear();
        }
        self.session = Some(file.to_owned());
    }

    /// The row what is read begins in; none while it goes by the end.
    pub fn reading(&self) -> Option<String> {
        match &self.held {
            Some(at) => Some(at.row.clone()),
            None if self.follows => None,
            None => self.here().map(|at| at.row),
        }
    }

    /// The rows the person reads: those on screen; none while it goes by
    /// the end.
    pub fn on_screen(&self) -> Vec<String> {
        match &self.held {
            Some(at) if !self.tops.contains_key(&at.row) => {
                let row = Some(&at.row).filter(|row| !self.on.contains(row));
                return self.on.iter().chain(row).cloned().collect();
            }
            None if self.follows => return Vec::new(),
            // Held for what was pressed, and still at the end after it.
            Some(_) if self.passing && !self.pressed && !self.away() => return Vec::new(),
            _ => {}
        }
        self.shows()
    }

    /// The rows on screen, read or going by.
    pub fn shows(&self) -> Vec<String> {
        let (from, to) = (self.offset, self.offset + self.window);
        self.rows.iter().filter(|r| self.tops.get(*r).is_some_and(|(top, tall)| *top < to && top + tall > from)).cloned().collect()
    }

    /// The rows it has now. What is read stays where it is when those over
    /// it change; its row gone, `find` says which one has it now, else it
    /// is the nearest left over it.
    pub fn rows(&mut self, rows: Vec<String>, find: impl Fn(&str) -> Option<String>) {
        let now: HashSet<&String> = rows.iter().collect();
        if self.held.is_some() && self.passing && !self.pressed && !self.away() {
            (self.held, self.follows) = (None, true);
        }
        // Back where it was left, or never away from it.
        let live = self.held.as_ref().is_none_or(|at| self.tops.contains_key(&at.row));
        if let Some(row) = self.reading().filter(|_| !rows.is_empty()) {
            let over = |rows: &[String]| rows.iter().position(|r| *r == row).map(|i| rows[..i].to_vec());
            if self.held.is_none() && over(&self.rows) != over(&rows) {
                self.hold();
            }
            if !now.contains(&row) {
                let near = || over(&self.rows)?.into_iter().rev().find(|r| now.contains(r));
                if let Some(to) = find(&row).filter(|r| now.contains(r)).or_else(near) {
                    self.held = Some(At { row: to, ..At::default() });
                    self.asked = None;
                }
            }
            self.passing |= live;
        }
        self.tops.retain(|row, _| now.contains(row) || self.sent.as_ref() == Some(row));
        self.pieces.retain(|row, _| now.contains(row));
        // Left at a row no longer there: at the end, as one never left.
        if !rows.is_empty() && self.held.as_ref().is_some_and(|at| !now.contains(&at.row)) {
            self.held = None;
            self.follows = true;
        }
        self.rows = rows;
    }

    pub fn row_at(&mut self, row: &str, top: f32, tall: f32) {
        self.tops.insert(row.to_owned(), (top, tall));
    }

    /// `row`'s piece `n` is `top` under its top, `tall` tall.
    pub fn piece_at(&mut self, row: &str, n: usize, top: f32, tall: f32) {
        let pieces = self.pieces.entry(row.to_owned()).or_default();
        if pieces.len() <= n {
            pieces.resize(n + 1, (f32::INFINITY, 0.0));
        }
        pieces[n] = (top, tall);
    }

    /// Top and height of `row`'s piece `n`, else its own.
    fn of(&self, row: &str, n: usize) -> Option<(f32, f32)> {
        let (top, tall) = *self.tops.get(row)?;
        Some(self.pieces.get(row).and_then(|p| p.get(n)).filter(|p| p.0.is_finite()).map_or((top, tall), |p| (top + p.0, p.1)))
    }

    /// About where `row` is, not laid out yet: a long list makes its rows
    /// only near the screen, those between two made all as tall till then.
    fn about(&self, row: &str) -> Option<f32> {
        let at = self.rows.iter().position(|r| r == row)?;
        let laid = |i: usize| self.tops.get(&self.rows[i]).map(|t| (i, *t));
        let (from, over) = (0..at).rev().find_map(laid).map_or((0, 0.0), |(i, (top, tall))| (i + 1, top + tall));
        let (to, under) = (at + 1..self.rows.len()).find_map(laid).map_or((self.rows.len(), self.height), |(i, (top, _))| (i, top));
        Some(over + (under - over) * (at - from) as f32 / (to - from) as f32)
    }

    /// As tall as `height` now; whether it grew.
    pub fn grew(&mut self, height: f32) -> bool {
        self.pressed = false;
        height > std::mem::replace(&mut self.height, height) + 1.0
    }

    pub fn window(&mut self, window: f32) {
        self.window = window;
    }

    /// Scrolled, by a finger or as asked.
    pub fn scrolled(&mut self, offset: f32, window: f32, height: f32) {
        let near = |to: f32| (offset - to).abs() <= 1.0;
        if self.asked.is_some_and(|(to, _)| !near(to)) && self.before.iter().any(|was| near(*was)) {
            return;
        }
        self.before.clear();
        (self.offset, self.window, self.height) = (offset, window, height);
        if let Some((to, there)) = &mut self.asked {
            // Scrolled as tall as it was, the person did; else its rows
            // took their real heights (guessed until near the screen),
            // and the list moved with them.
            if (offset - *to).abs() <= 1.0 {
                *there = Some(height);
            } else if there.is_some_and(|was| (was - height).abs() <= 1.0) {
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
            Some(at) => {
                let to = match self.of(&at.row, at.piece) {
                    Some((top, tall)) => top + at.under * at.of.filter(|was| *was > 0.0).map_or(1.0, |was| tall / was),
                    None => self.about(&at.row)?,
                };
                to.clamp(0.0, end)
            }
            None if !self.follows => return None,
            None if self.sent.is_none() => end,
            None => self.sent_at()?.min(end),
        };
        if self.asked.is_none_or(|(was, _)| (was - to).abs() > 1.0) {
            self.asked = Some((to, None));
            self.before.push(self.offset);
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

    /// The last row when it was left.
    pub fn left_at(&self) -> Option<String> {
        self.last.clone()
    }

    /// A finger scrolls it: no longer held.
    pub fn taken(&mut self) {
        self.held = None;
        self.before.clear();
    }

    /// To the end, and on with it.
    pub fn follow_end(&mut self) {
        (self.follows, self.sent, self.held, self.last) = (true, None, None, None);
    }

    /// To `row`, a little under the top, and held there.
    pub fn show(&mut self, row: &str) {
        self.follow_end();
        (self.follows, self.asked) = (false, None);
        self.held = Some(At { row: row.to_owned(), under: -OVER, ..At::default() });
    }

    /// The last of `among` over what is at the top (`up`), else the first
    /// under it.
    pub fn beside(&self, among: &[String], up: bool) -> Option<String> {
        let mut placed = among.iter().filter_map(|row| Some((row, self.tops.get(row).map(|t| t.0).or_else(|| self.about(row))? - OVER)));
        if up { placed.rfind(|(_, top)| *top < self.offset - 2.0) } else { placed.find(|(_, top)| *top > self.offset + 2.0) }.map(|(row, _)| row.clone())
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

    /// Whether where `row` is says where to be: any does, of a row not laid
    /// out yet.
    pub fn goes_by(&self, row: &str) -> bool {
        self.sent.as_deref() == Some(row) || self.held.as_ref().is_some_and(|at| at.row == row || !self.tops.contains_key(&at.row))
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

    /// Something is about to open or fold where it was pressed: what is at
    /// the top stays there, at the end too.
    pub fn hold_pressed(&mut self) {
        self.hold();
        (self.passing, self.pressed) = (true, true);
    }

    /// The words are about to change size: what is at the top stays there;
    /// at the end, it stays at the end.
    pub fn hold_resized(&mut self) {
        if !self.away() {
            return;
        }
        self.held = self.here().map(|at| At { of: self.of(&at.row, at.piece).map(|t| t.1), ..at });
        self.asked = None;
    }

    /// Where it is left, with more under it; None at the end.
    pub fn left(&self) -> Option<Left> {
        // Gone before it got back there: still there.
        let at = if self.held.as_ref().is_some_and(|at| !self.tops.contains_key(&at.row)) { self.held.clone() } else { self.here().filter(|_| self.away()) }?;
        let last = self.last.clone().filter(|_| self.more_since() || self.rows.is_empty()).or_else(|| self.rows.last().cloned())?;
        Some(Left { at, last, open: self.open.clone(), on: self.on_screen(), session: self.session.clone() })
    }

    fn here(&self) -> Option<At> {
        let top = |row: &String| self.tops.get(row).map(|t| t.0);
        let row = self.rows.iter().rfind(|r| top(r).is_some_and(|t| t <= self.offset)).or(self.rows.first())?;
        let piece = self.pieces.get(row).and_then(|p| p.iter().rposition(|p| top(row).is_some_and(|t| t + p.0 <= self.offset))).unwrap_or(0);
        Some(At { row: row.clone(), piece, under: self.offset - self.of(row, piece)?.0, of: None })
    }

    fn end(&self) -> f32 {
        (self.height - self.window).max(0.0)
    }

    fn sent_at(&self) -> Option<f32> {
        Some((self.tops.get(self.sent.as_ref()?)?.0 - OVER).max(0.0))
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
        p.rows(rows.iter().map(|(r, _)| (*r).to_owned()).collect(), |_| None);
        p.window(100.0);
        let mut y = 0.0;
        for (row, tall) in rows {
            p.row_at(row, y, *tall);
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
    fn what_opens_at_the_end_stays_where_it_was_pressed_and_folded_follows_again() {
        let mut s = Spot::default();
        assert_eq!(lay(&mut s, &[("a", 60.0), ("fold", 20.0), ("z", 60.0)]), Some(Go::End));
        s.hold_pressed();
        assert_eq!(lay(&mut s, &[("a", 60.0), ("fold", 20.0), ("1", 200.0), ("z", 60.0)]), Some(Go::To(40.0)));
        assert!(s.away() && !s.on_screen().is_empty());
        s.hold_pressed();
        lay(&mut s, &[("a", 60.0), ("fold", 20.0), ("z", 60.0)]);
        assert!(!s.away());
        assert!(s.on_screen().is_empty(), "at the end, a turn done folds");
        assert_eq!(lay(&mut s, &[("a", 60.0), ("fold", 20.0), ("z", 60.0), ("new", 50.0)]), Some(Go::End));
    }

    #[test]
    fn it_goes_from_one_row_of_some_to_the_next_and_holds_there() {
        let mut s = Spot::default();
        let rows: Vec<String> = ["a", "b", "c", "d"].map(String::from).to_vec();
        s.rows(rows.clone(), |_| None);
        for (i, row) in rows.iter().enumerate() {
            s.row_at(row, i as f32 * 400.0, 400.0);
        }
        s.scrolled(1000.0, 600.0, 1600.0);
        let yours = ["a".to_owned(), "c".to_owned()];
        assert_eq!(s.beside(&yours, true).as_deref(), Some("c"), "its top is over what shows");
        s.show("c");
        assert_eq!(s.settle(), Some(super::Go::To(800.0 - super::OVER)));
        s.scrolled(800.0 - super::OVER, 600.0, 1600.0);
        assert_eq!(s.beside(&yours, true).as_deref(), Some("a"));
        assert_eq!(s.beside(&yours, false), None);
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
    fn where_it_was_told_late_is_no_scroll() {
        // Opened, laid out empty, then with its rows: asked to the end,
        // the list says only now that it was at the top.
        let mut p = Spot::default();
        p.window(100.0);
        p.settle();
        p.rows(vec!["a".into()], |_| None);
        p.grew(900.0);
        assert_eq!(p.settle(), Some(Go::End));
        p.scrolled(0.0, 100.0, 900.0);
        p.grew(1000.0);
        assert_eq!(p.settle(), Some(Go::End));
        p.scrolled(800.0, 100.0, 1000.0);
        p.scrolled(900.0, 100.0, 1000.0);
        assert!(!p.away());
        // There, or a finger on it: back at the top is the person's.
        p.scrolled(0.0, 100.0, 1000.0);
        assert!(p.away() && p.settle().is_none());
        p.follow_end();
        p.settle();
        p.taken();
        p.scrolled(0.0, 100.0, 1000.0);
        assert!(p.away() && p.settle().is_none());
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
        p.rows(vec!["a".into(), "m".into(), "b".into()], |_| None);
        p.grew(1000.0);
        assert_eq!(p.settle(), None);
        p.row_at("m", 300.0, 40.0);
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
        assert_eq!(left, Left { at: At { row: "b".into(), piece: 0, under: 50.0, of: None }, last: "c".into(), open: vec!["f".into()], on: vec!["b".into()], session: None });
        // Opened again, more before it: there, and held as rows change.
        let mut p = Spot::back_to(&left);
        assert_eq!(p.left(), Some(left.clone()), "gone before it was laid out");
        assert_eq!(lay(&mut p, &[("z", 100.0), ("a", 300.0), ("b", 300.0), ("c", 300.0)]), Some(Go::To(450.0)));
        assert_eq!(lay(&mut p, &[("z", 120.0), ("a", 300.0), ("b", 300.0), ("c", 300.0)]), Some(Go::To(470.0)));
        assert!(p.away() && !p.more_since());
        lay(&mut p, &[("z", 120.0), ("a", 300.0), ("b", 300.0), ("c", 300.0), ("d", 10.0)]);
        assert!(p.more_since());
        assert_eq!(p.left().unwrap().last, "c", "still not come to");
        // Rows measured as they come near, the list moved by itself: held.
        p.scrolled(500.0, 100.0, 1060.0);
        assert_eq!(lay(&mut p, &[("z", 150.0), ("a", 300.0), ("b", 300.0), ("c", 300.0), ("d", 10.0)]), Some(Go::To(500.0)));
        lay(&mut p, &[("z", 120.0), ("a", 300.0), ("b", 300.0), ("c", 300.0), ("d", 10.0)]);
        // Scrolled by hand: no longer held.
        p.scrolled(200.0, 100.0, 1030.0);
        assert_eq!(lay(&mut p, &[("z", 10.0), ("a", 300.0), ("b", 300.0), ("c", 300.0)]), None);
        // Its row gone (another session): the end.
        let mut p = Spot::back_to(&left);
        assert_eq!(lay(&mut p, &[("x", 300.0)]), Some(Go::End));
    }

    #[test]
    fn a_row_not_made_yet_is_gone_to_about_where_it_is() {
        let left = Left { at: At { row: "r60".into(), under: 30.0, ..At::default() }, last: "r99".into(), on: vec!["r60".into()], ..Left::default() };
        let mut p = Spot::back_to(&left);
        p.rows((0..100).map(|n| format!("r{n}")).collect(), |_| None);
        p.window(100.0);
        for n in 0..32 {
            p.row_at(&format!("r{n}"), n as f32 * 50.0, 50.0);
        }
        p.grew(5000.0);
        assert!(p.goes_by("r3"));
        assert_eq!(p.settle(), Some(Go::To(3000.0)));
        p.scrolled(3000.0, 100.0, 5000.0);
        assert_eq!(p.left(), Some(left), "gone before it was made");
        // Those near made, taller: between them, then right there.
        p.row_at("r58", 2900.0, 200.0);
        p.row_at("r62", 3400.0, 200.0);
        p.grew(5300.0);
        assert_eq!(p.settle(), Some(Go::To(3200.0)));
        p.scrolled(3200.0, 100.0, 5300.0);
        p.row_at("r60", 3250.0, 80.0);
        assert_eq!(p.settle(), Some(Go::To(3280.0)));
        assert!(!p.goes_by("r3"));
    }

    #[test]
    fn a_place_in_a_long_reply_is_in_a_piece_of_it() {
        let mut p = Spot::default();
        lay(&mut p, &[("a", 100.0), ("b", 1000.0)]);
        for (n, top) in [(1, 400.0), (0, 0.0), (2, 700.0)] {
            p.piece_at("b", n, top, 300.0);
        }
        p.scrolled(530.0, 100.0, 1100.0);
        let left = p.left().unwrap();
        assert_eq!(left.at, At { row: "b".into(), piece: 1, under: 30.0, of: None });
        // Made again, what is over that piece guessed another height.
        let mut p = Spot::back_to(&left);
        p.piece_at("b", 0, 0.0, 340.0);
        p.piece_at("b", 1, 340.0, 300.0);
        assert_eq!(lay(&mut p, &[("a", 100.0), ("b", 940.0)]), Some(Go::To(470.0)));
    }

    #[test]
    fn earlier_lines_come_in_above_what_is_read() {
        let mut p = Spot::default();
        lay(&mut p, &[("b", 300.0), ("c", 300.0)]);
        p.scrolled(20.0, 100.0, 600.0);
        p.hold();
        assert_eq!(lay(&mut p, &[("a", 400.0), ("b", 300.0), ("c", 300.0)]), Some(Go::To(420.0)));
    }

    #[test]
    fn what_is_read_stays_as_rows_over_it_go_and_come() {
        let rows = [("a", 300.0), ("b", 300.0), ("c", 300.0)];
        let read = || {
            let mut p = Spot::default();
            p.session("one");
            lay(&mut p, &rows);
            p.scrolled(350.0, 100.0, 900.0);
            p
        };
        // Said after it: nothing moves (a finger may be on it).
        let mut p = read();
        assert_eq!(lay(&mut p, &[rows[0], rows[1], rows[2], ("d", 300.0)]), None);
        // Those over it gone, or more there.
        assert_eq!(lay(&mut p, &[("b", 300.0), ("c", 300.0)]), Some(Go::To(50.0)));
        assert_eq!(lay(&mut p, &[("z", 40.0), ("b", 300.0), ("c", 300.0)]), Some(Go::To(90.0)));
        // Its own gone: where it is now, else the nearest left over it.
        let mut p = read();
        p.rows(vec!["a".into(), "f".into()], |r| (r == "b").then(|| "f".into()));
        assert_eq!(p.reading().as_deref(), Some("f"));
        let mut p = read();
        p.rows(vec!["a".into(), "c".into()], |_| None);
        assert_eq!(p.reading().as_deref(), Some("a"));
        // So little left that it is all on screen: the end, followed on.
        let mut p = read();
        lay(&mut p, &[("a", 60.0)]);
        assert_eq!(lay(&mut p, &[("a", 60.0), ("d", 300.0)]), Some(Go::End));
        // On screen, only what the person scrolled to.
        assert_eq!(read().on_screen(), ["b"]);
        assert!(Spot::default().on_screen().is_empty());
        // Another session, its rows named the same: at its end.
        let left = read().left().unwrap();
        let mut p = Spot::back_to(&left);
        p.session("two");
        assert_eq!(lay(&mut p, &rows), Some(Go::End));
        let mut p = Spot::back_to(&left);
        p.session("one");
        assert_eq!(lay(&mut p, &rows), Some(Go::To(350.0)));
    }

    #[test]
    fn larger_words_leave_what_is_read_where_it_is() {
        let mut p = Spot::default();
        lay(&mut p, &[("a", 100.0), ("b", 1000.0)]);
        // Halfway down the second; twice as tall, still halfway.
        p.scrolled(600.0, 100.0, 1100.0);
        p.hold_resized();
        assert_eq!(lay(&mut p, &[("a", 200.0), ("b", 2000.0)]), Some(Go::To(1200.0)));
        // At the end: still at the end.
        p.scrolled(2100.0, 100.0, 2200.0);
        p.hold_resized();
        assert_eq!(lay(&mut p, &[("a", 100.0), ("b", 1000.0)]), Some(Go::End));
    }
}
