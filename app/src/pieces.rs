//! A long reply as pieces, each about a screen: where one is read is kept
//! by the piece it is in. How tall a text is is guessed until it comes near
//! the screen, so points from the top of a long one mean another place
//! each time it is made.

use herdc_engine::tools::transcript::named::{named, records, Named};
use nsh_base::text_view::{Block, Document, Inline, TextView};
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

    /// Its words, without markup.
    pub fn says(&self) -> String {
        match self {
            Piece::Whole(words) => parsed(words).0.plain_text(),
            Piece::Blocks(doc) => doc.plain_text(),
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

/// `words`, each line of it a line when shown: Markdown would run lines
/// with no empty one between into one paragraph, and agents mean them
/// apart. In a code block they are already.
fn broken(words: &str) -> String {
    let (mut out, mut fence) = (String::with_capacity(words.len() + 16), None::<&str>);
    for line in words.split_inclusive('\n') {
        let start = line.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|m| start.starts_with(m));
        let was = fence;
        match fence {
            Some(open) if mark == Some(open) => fence = None,
            None => fence = mark,
            _ => {}
        }
        match line.strip_suffix('\n') {
            Some(said) if was.is_none() && mark.is_none() && !said.trim().is_empty() => {
                out.push_str(said.trim_end());
                out.push_str("  \n");
            }
            _ => out.push_str(line),
        }
    }
    out
}

/// `words` as pieces, cut between blocks: a short one whole, and one with
/// footnotes (numbered through it).
pub fn of(words: &str) -> Vec<Piece> {
    let words = &broken(words);
    let short = words.chars().count() < LONG;
    if short && !words.contains('`') && records(words).is_empty() {
        return vec![Piece::Whole(words.to_owned().into())];
    }
    let (doc, linked) = parsed(words);
    if short || !doc.footnotes.is_empty() {
        return vec![if linked { Piece::Blocks(doc) } else { Piece::Whole(words.to_owned().into()) }];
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

/// `words` with the files and pages their code names, and Yonder's numbers,
/// as links to them (as they are written: `crate::files::Press` finds
/// them), and whether there are any.
pub fn parsed(words: &str) -> (Document, bool) {
    let mut doc = TextView::parse(words.to_owned(), None, None);
    let mut any = link_blocks(&mut doc.blocks);
    for note in &mut doc.footnotes {
        any |= link_blocks(&mut note.children);
    }
    (doc, any)
}

fn link_blocks(blocks: &mut [Block]) -> bool {
    let mut any = false;
    for block in blocks {
        any |= match block {
            Block::Paragraph { content, .. } | Block::Heading { content, .. } => link_code(content),
            Block::Blockquote { children, .. } => link_blocks(children),
            Block::List { items, .. } => items.iter_mut().fold(false, |any, i| link_blocks(&mut i.children) | any),
            Block::Table(table) => table.head.iter_mut().chain(table.rows.iter_mut().flatten()).fold(false, |any, c| link_code(&mut c.content) | any),
            Block::Details { summary, children, .. } => link_code(summary) | link_blocks(children),
            _ => false,
        };
    }
    any
}

/// Text with Yonder's numbers in it, cut around them.
fn link_records(inlines: &mut Vec<Inline>) -> bool {
    let has = |i: &Inline| matches!(i, Inline::Text { text } if !records(text).is_empty());
    if !inlines.iter().any(has) {
        return false;
    }
    *inlines = std::mem::take(inlines)
        .into_iter()
        .flat_map(|inline| {
            let Inline::Text { text } = &inline else { return vec![inline] };
            let (mut out, mut from) = (Vec::new(), 0);
            let plain = |s: &str| Inline::Text { text: s.to_owned() };
            for at in records(text) {
                out.extend((from < at.start).then(|| plain(&text[from..at.start])));
                out.push(Inline::Link { url: text[at.clone()].to_owned(), title: None, content: vec![plain(&text[at.clone()])] });
                from = at.end;
            }
            out.extend((from < text.len()).then(|| plain(&text[from..])));
            out
        })
        .collect();
    true
}

fn link_code(inlines: &mut Vec<Inline>) -> bool {
    let mut any = link_records(inlines);
    for inline in inlines {
        any |= match inline {
            Inline::Code { code } => match named(code) {
                Some(is) => {
                    let url = match is {
                        Named::Page(url) => url,
                        Named::File(..) | Named::Record(_) => code.trim().to_owned(),
                    };
                    *inline = Inline::Link { url, title: None, content: vec![inline.clone()] };
                    true
                }
                None => false,
            },
            Inline::Strong { content } | Inline::Emphasis { content } | Inline::Strikethrough { content } | Inline::Underline { content } => link_code(content),
            _ => false,
        };
    }
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_said_is_a_line_shown() {
        assert_eq!(super::broken("Done: `a`\nRisk: none\n\n```\na\nb\n```\n- x\nend"), "Done: `a`  \nRisk: none  \n\n```\na\nb\n```\n- x  \nend");
        let shown = |words: &str| super::parsed(&super::broken(words)).0.plain_text();
        assert!(shown("Done: `a`\nRisk: none").contains("a\nRisk"), "{:?}", shown("Done: `a`\nRisk: none"));
        assert_eq!(shown("| a | b |\n|---|---|\n| 1 | 2 |"), super::parsed("| a | b |\n|---|---|\n| 1 | 2 |").0.plain_text(), "a table is one yet");
    }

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

    #[test]
    fn code_that_names_a_file_or_a_page_is_a_link_to_it() {
        fn urls(inlines: &[Inline], out: &mut Vec<String>) {
            for i in inlines {
                match i {
                    Inline::Link { url, .. } => out.push(url.clone()),
                    Inline::Strong { content } => urls(content, out),
                    _ => {}
                }
            }
        }
        let (doc, linked) = parsed("See `src/a.rs:12` and **`~/b.md`**, not `ls -l` nor [`c.md`](https://example.com).\n\n| `10.0.0.5:80/x` |\n|---|\n| `d.md` |\n\n- `e.md`\n");
        assert!(linked);
        let mut all = Vec::new();
        for b in &doc.blocks {
            match b {
                Block::Paragraph { content, .. } => urls(content, &mut all),
                Block::Table(t) => t.head.iter().chain(t.rows.iter().flatten()).for_each(|c| urls(&c.content, &mut all)),
                Block::List { items, .. } => items.iter().flat_map(|i| &i.children).for_each(|b| if let Block::Paragraph { content, .. } = b { urls(content, &mut all) }),
                _ => {}
            }
        }
        assert_eq!(all, ["src/a.rs:12", "~/b.md", "https://example.com", "http://10.0.0.5:80/x", "d.md", "e.md"]);
        assert!(matches!(of("In `a.rs`")[..], [Piece::Blocks(_)]));
        assert_eq!(of("Run `ls`"), [Piece::Whole("Run `ls`".into())]);
        // Yonder's numbers, as code or not; the words around them stay.
        let (doc, _) = parsed("Of R-0021, **W-0019** and `Q-0006`: [R-0004](https://example.com).");
        assert_eq!(doc.plain_text().trim(), "Of R-0021, W-0019 and Q-0006: R-0004.");
        let Block::Paragraph { content, .. } = &doc.blocks[0] else { panic!() };
        let mut all = Vec::new();
        urls(content, &mut all);
        assert_eq!(all, ["R-0021", "W-0019", "Q-0006", "https://example.com"]);
        assert!(matches!(of("Stop R-0021?")[..], [Piece::Blocks(_)]));
    }
}
