//! A long reply as pieces, each about a screen: where one is read is kept
//! by the piece it is in. How tall a text is is guessed until it comes near
//! the screen, so points from the top of a long one mean another place
//! each time it is made.

use nsh_base::text_view::{Block, Document, TextView};
use nsh_core::prelude::*;

/// Characters a reply has at least to be cut, and a piece.
const LONG: usize = 1600;
const PIECE: usize = 700;

/// The room between two blocks, and over a heading after another block, in
/// its size (nsh-base's `text_view/view.rs`): between two pieces, ours.
pub const GAP: f32 = 11.25;
const OVER_HEADING: [(f32, f32); 6] = [(27.0, 1.1), (20.0, 1.6), (17.0, 1.4), (15.0, 1.4), (15.0, 1.4), (15.0, 1.4)];

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    /// The whole, as written.
    Whole(SharedString),
    Blocks(Document),
}

impl Piece {
    pub fn markdown(&self) -> Option<SharedString> {
        match self {
            Piece::Whole(words) => Some(words.clone()),
            Piece::Blocks(_) => None,
        }
    }

    pub fn document(&self) -> Option<Document> {
        match self {
            Piece::Whole(_) => None,
            Piece::Blocks(doc) => Some(doc.clone()),
        }
    }

    /// The room over it more than [`GAP`], when it isn't the first: a
    /// heading first in its view leaves none.
    pub fn over(&self) -> f32 {
        match self {
            Piece::Blocks(doc) => match doc.blocks.first() {
                Some(Block::Heading { level, .. }) => {
                    let (size, above) = OVER_HEADING[usize::from(*level).clamp(1, 6) - 1];
                    (size * above - GAP).max(0.0)
                }
                _ => 0.0,
            },
            Piece::Whole(_) => 0.0,
        }
    }
}

/// `words` as pieces, cut between blocks: a short one whole, and one with
/// footnotes (numbered through it).
pub fn of(words: &str) -> Vec<Piece> {
    let whole = || vec![Piece::Whole(words.to_owned().into())];
    if words.chars().count() < LONG {
        return whole();
    }
    let doc = TextView::parse(words.to_owned(), None, None);
    if !doc.footnotes.is_empty() {
        return whole();
    }
    let mut pieces: Vec<Vec<Block>> = Vec::new();
    let mut long = PIECE;
    for block in doc.blocks {
        let one = Document::new(vec![block]);
        let more = one.plain_text().chars().count();
        // Not after a heading: it goes with what it is over.
        let headed = pieces.last().and_then(|p| p.last()).is_some_and(|b| matches!(b, Block::Heading { .. }));
        if long >= PIECE && !headed {
            pieces.push(Vec::new());
            long = 0;
        }
        long += more;
        if let Some(piece) = pieces.last_mut() {
            piece.extend(one.blocks);
        }
    }
    pieces.into_iter().map(|blocks| Piece::Blocks(Document::new(blocks))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_reply_is_cut_between_blocks_and_grows_at_its_end() {
        assert_eq!(of("short"), [Piece::Whole("short".into())]);
        let part = |n: usize| format!("## Part {n}\n\n{}\n\n- one\n- two\n\n", "word ".repeat(100));
        let long: String = (0..6).map(part).collect();
        let pieces = of(&long);
        assert!((3..=6).contains(&pieces.len()), "{}", pieces.len());
        // All of it, in order; none ends with a heading.
        let back: Vec<Block> = pieces.iter().filter_map(Piece::document).flat_map(|d| d.blocks).collect();
        assert_eq!(back, TextView::parse(long.clone(), None, None).blocks);
        for p in pieces.iter().filter_map(Piece::document) {
            assert!(!matches!(p.blocks.last(), Some(Block::Heading { .. })));
        }
        // More of it: those before the last are as they were.
        let more = of(&format!("{long}{}", part(6)));
        assert_eq!(more[..pieces.len() - 1], pieces[..pieces.len() - 1]);
        // Footnotes are numbered through it: whole.
        assert_eq!(of(&format!("{long}see[^1]\n\n[^1]: here")).len(), 1);
    }
}
