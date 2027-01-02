//! A Markdown file as it reads: what is said of it before its words folded
//! to a line, its headings to go to, `[[notes]]` and pictures found beside
//! it, a wide table as wide as it needs with the rest a pull away, and
//! words chosen in it quoted in the conversation it was opened from.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::nav::{self, Route};
use crate::pieces::{Piece, GAP};
use crate::prefs::Prefs;
use crate::{chat, desk, files, pictures, terminal, theme, ui, zoom};
use herdc_engine::tools::files as there;
use herdc_engine::tools::transcript::named::linked;
use herdc_engine::Note;
use nsh_base::text_view::{Block, Document, Image, Inline, Table, TextView, TextViewImageContext};
use nsh_base::{text_view, TextViewCodeAction, TextViewLinkPressEvent, TextViewPart};
use nsh_core::element::{InContext, NavPage, TextSelectionEvent};
use nsh_core::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// What is written of a file before its words, between two `---`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Front {
    pub status: Option<String>,
    pub date: Option<String>,
    pub tags: usize,
    pub sources: usize,
    /// How many things are said of it.
    pub all: usize,
    pub raw: String,
}

/// `text`'s front matter, if it has one, and the words after it.
pub fn front(text: &str) -> (Option<Front>, &str) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return (None, text) };
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if matches!(line.trim_end(), "---" | "...") {
            let raw = rest[..at].trim_end();
            // A rule, words, and a rule: not said of the file.
            let first = raw.lines().find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
            if !raw.is_empty() && !first.is_some_and(|l| key(l).is_some()) {
                break;
            }
            return (Some(told(raw)).filter(|f| f.all > 0), rest[at + line.len()..].trim_start_matches(['\n', '\r']));
        }
        at += line.len();
    }
    (None, text)
}

/// A line's `key: value`, not one inside another.
fn key(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    let is = !key.is_empty() && !key.contains(char::is_whitespace) && !key.starts_with(['-', '#']) && (value.is_empty() || value.starts_with(char::is_whitespace));
    is.then(|| (key, value.trim().trim_matches(['"', '\''])))
}

/// `2026-09-15` at the start of `s`.
fn day(s: &str) -> Option<&str> {
    let d = s.get(..10)?;
    d.bytes().enumerate().all(|(i, b)| if matches!(i, 4 | 7) { b == b'-' } else { b.is_ascii_digit() }).then_some(d)
}

fn told(raw: &str) -> Front {
    let mut f = Front { raw: raw.to_owned(), ..Front::default() };
    let mut dates: Vec<(usize, String)> = Vec::new();
    let mut within = "";
    // How far the items of the list being read are in.
    let mut depth = None::<usize>;
    for line in raw.lines() {
        if let Some((k, v)) = key(line) {
            (within, depth) = (k, None);
            f.all += 1;
            let listed = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')).map(|v| v.split(',').filter(|t| !t.trim().is_empty()).count());
            match k {
                "status" if !v.is_empty() => f.status = Some(v.to_owned()),
                "tags" => f.tags = listed.unwrap_or_else(|| v.split([',', ' ']).filter(|t| !t.is_empty()).count()),
                "sources" => f.sources = listed.unwrap_or(0),
                _ => {}
            }
            if let (Some(rank), Some(d)) = (["updated", "date", "modified", "created"].iter().position(|w| *w == k), day(v)) {
                dates.push((rank, d.to_owned()));
            }
        } else {
            let far = line.len() - line.trim_start().len();
            if line.trim_start().starts_with("- ") && *depth.get_or_insert(far) == far {
                match within {
                    "tags" => f.tags += 1,
                    "sources" => f.sources += 1,
                    _ => {}
                }
            }
            if let Some(d) = line.split_once(": ").and_then(|(_, v)| day(v.trim().trim_matches(['"', '\'']))) {
                dates.push((9, d.to_owned()));
            }
        }
    }
    f.date = dates.into_iter().min_by_key(|(rank, _)| *rank).map(|(_, d)| d);
    f
}

/// What a link to another note begins with, once [`noted`].
const WIKI: &str = "wiki:";

fn coded(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"/._-~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn decoded(s: &str) -> String {
    let (mut out, bytes) = (Vec::with_capacity(s.len()), s.as_bytes());
    let mut i = 0;
    while i < bytes.len() {
        let byte = (bytes[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(byte.unwrap_or(bytes[i]));
        i += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `words` with its `[[note|name]]`s as links and its `![[picture]]`s as
/// pictures; those in code stay as written.
pub fn noted(words: &str) -> String {
    let mut out = String::with_capacity(words.len() + 64);
    // The mark that opened a block of code, and how many of it.
    let mut fence = None::<(char, usize)>;
    for line in words.split_inclusive('\n') {
        let start = line.trim();
        let mark = start.chars().next().filter(|c| matches!(c, '`' | '~')).map(|c| (c, run(start, c))).filter(|(_, n)| *n >= 3);
        let after = mark.map_or("", |(_, n)| &start[n..]);
        match (fence, mark) {
            (Some((open, least)), Some((c, n))) if c == open && n >= least && after.is_empty() => fence = None,
            (Some(_), _) => {}
            (None, Some((c, _))) if c == '~' || !after.contains('`') => fence = mark,
            _ => {
                spans(line, &mut out);
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

/// How many of `c` `s` begins with.
fn run(s: &str, c: char) -> usize {
    s.chars().take_while(|x| *x == c).count()
}

/// [`names`] of `line` but in its code: between as many `` ` `` as opened it.
fn spans(mut line: &str, out: &mut String) {
    while let Some(at) = line.find('`') {
        names(&line[..at], out);
        let open = run(&line[at..], '`');
        let (mark, rest) = line[at..].split_at(open);
        let mut from = 0;
        let close = loop {
            let Some(next) = rest[from..].find('`').map(|n| from + n) else { break None };
            match run(&rest[next..], '`') {
                n if n == open => break Some(next + n),
                n => from = next + n,
            }
        };
        out.push_str(mark);
        // One nothing closes is a mark as any other.
        out.push_str(&rest[..close.unwrap_or(0)]);
        line = &rest[close.unwrap_or(0)..];
    }
    names(line, out);
}

fn names(mut rest: &str, out: &mut String) {
    while let Some((before, after)) = rest.split_once("[[") {
        let Some((inside, more)) = after.split_once("]]").filter(|(i, _)| !i.trim().is_empty() && !i.contains(['[', '\n'])) else {
            out.push_str(before);
            out.push_str("[[");
            rest = after;
            continue;
        };
        // In a table its bar is written `\|`.
        let (to, name) = inside.split_once("\\|").or_else(|| inside.split_once('|')).unwrap_or((inside, ""));
        let to = to.trim();
        let picture = before.ends_with('!');
        let name = if name.trim().is_empty() || picture { to.trim_start_matches('#') } else { name.trim() };
        let name = name.replace(['[', ']'], "").replace('|', "\\|");
        out.push_str(before);
        out.push_str(&format!("[{name}]({WIKI}{})", coded(to)));
        rest = more;
    }
    out.push_str(rest);
}

/// Something to go to: how deep, its words, its anchor, the piece it is.
#[derive(Clone, Debug, PartialEq)]
struct Head {
    level: u8,
    words: String,
    anchor: String,
    piece: usize,
}

/// A piece of a file: some of its blocks, or a table by itself.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    Words(Piece),
    Table(Table),
}

/// Characters a piece has before another is begun.
const PIECE: usize = 900;

/// `words` cut at its headings, its tables and where it is long; its
/// footnotes with the last piece.
fn parts(words: &str) -> (Vec<Part>, Vec<Head>) {
    let doc = TextView::parse(noted(words), None, None);
    let (mut out, mut heads) = (Vec::<Part>::new(), Vec::new());
    let mut blocks = Vec::<Block>::new();
    let mut long = 0;
    fn put(blocks: &mut Vec<Block>, out: &mut Vec<Part>) {
        if !blocks.is_empty() {
            out.push(Part::Words(Piece::Blocks(Document::new(std::mem::take(blocks)))));
        }
    }
    for block in doc.blocks {
        let headed = matches!(blocks.last(), Some(Block::Heading { .. }));
        match block {
            Block::Table(table) => {
                put(&mut blocks, &mut out);
                long = 0;
                out.push(Part::Table(table));
                continue;
            }
            Block::Heading { level, ref content, ref anchor, .. } => {
                put(&mut blocks, &mut out);
                long = 0;
                heads.push(Head { level, words: content.iter().map(Inline::plain_text).collect::<String>().trim().to_owned(), anchor: anchor.clone().unwrap_or_default(), piece: out.len() });
            }
            _ if long >= PIECE && !headed => {
                put(&mut blocks, &mut out);
                long = 0;
            }
            _ => {}
        }
        long += block.plain_text().chars().count();
        blocks.push(block);
    }
    if !doc.footnotes.is_empty() {
        let mut last = Document::new(std::mem::take(&mut blocks));
        last.footnotes = doc.footnotes;
        out.push(Part::Words(Piece::Blocks(last)));
    }
    put(&mut blocks, &mut out);
    (out, heads)
}

/// The piece a link within the file goes to.
fn within(url: &str, heads: &[Head], pieces: usize) -> Option<usize> {
    let to = decoded(url.strip_prefix('#')?);
    if to.starts_with("footnote-") {
        return pieces.checked_sub(1);
    }
    heads.iter().find(|h| h.anchor == to || h.words == to).map(|h| h.piece)
}

/// How wide `line` is, in the size it is written: CJK a whole one.
fn wide(line: &str) -> f32 {
    line.chars().map(|c| if c == ' ' { 0.3 } else if ('\u{1100}'..'\u{115f}').contains(&c) || c >= '\u{2e80}' { 1.0 } else { 0.58 }).sum()
}

const CELL: f32 = 14.0;

/// The width of each column of `table`, its words in no more than `most`.
fn columns(table: &Table, most: f32) -> Vec<f32> {
    let mut all = vec![0.0f32; table.columns()];
    for row in std::iter::once(&table.head).chain(&table.rows) {
        let mut at = 0;
        for cell in row {
            if let (1, Some(w)) = (cell.span(), all.get_mut(at)) {
                let words: String = cell.content.iter().map(Inline::plain_text).collect();
                *w = words.lines().map(wide).fold(*w, f32::max);
            }
            at += cell.span();
        }
    }
    all.into_iter().map(|w| (w * CELL + 27.0).clamp(52.0, most)).collect()
}

/// A column's words are no wider than this in the file; with the table by
/// itself, than that.
const COLUMN: f32 = 190.0;
const COLUMN_ALONE: f32 = 300.0;

fn table_view(table: &Table, most: f32, link: files::Press, scale: Signal<f32>) -> (View, Memo<f32>) {
    let widths = columns(table, most);
    let sum: f32 = widths.iter().sum();
    let tracks = move || SharedString::from(widths.iter().map(|w| format!("minmax({:.0}px, {w:.0}fr)", (w * scale.get()).floor())).collect::<Vec<_>>().join(" "));
    provide_context(zoom::parts(scale).part(TextViewPart::TableGrid, move |s| s.grid_template_columns(tracks.clone()).min_w(px(0.0))));
    let doc = Document::new(vec![Block::Table(table.clone())]);
    let shown = view().child(text_view().document(move || Some(doc.clone())).table_scrollbar(false).on_link_press(move |e: &TextViewLinkPressEvent| link(e)).text_color(theme::FOREGROUND));
    (shown, computed(move || sum * scale.get() + 2.0))
}

/// A table to show by itself, and where its file is: its links go from
/// there.
#[derive(Debug, PartialEq)]
pub struct Alone {
    table: Table,
    on: Option<String>,
    base: String,
}

/// A table in the file in `base` on machine `on`: wider than there is room,
/// it is pulled across, fading where more of it is, and shown by itself
/// with a press.
fn table(table: &Table, on: Option<String>, base: String, link: files::Press, scale: Signal<f32>) -> View {
    let (inside, needs) = table_view(table, COLUMN, link, scale);
    let (room, at) = (signal(0.0f32), signal(0.0f32));
    let more = computed(move || room.get() > 0.0 && needs.get() > room.get() + 1.0);
    let rest = computed(move || more.get() && at.get() + room.get() < needs.get() - 2.0);
    let whole = Arc::new(Alone { table: table.clone(), on, base });
    view()
        .on_layout(move |b: &Bounds<Points>| if room.get_untracked() != b.size.width.0 { room.set(b.size.width.0) })
        .test_id("table")
        .child(
            scroll()
                .horizontal()
                .scrollbar(false)
                .on_scroll(move |e: &ScrollEvent| at.set(e.offset.x.0))
                .child(inside.w(move || px(needs.get().max(room.get())))),
        )
        .child(when(move || rest.get(), || {
            view().absolute().top(px(0.0)).bottom(px(0.0)).right(px(0.0)).w(px(44.0)).pointer_events(PointerEvents::None).bg_linear_to_r().gradient_from(clear()).gradient_to(theme::BACKGROUND)
        }))
        .child(when(move || more.get(), move || {
            let whole = whole.clone();
            view()
                .absolute()
                .top(px(4.0))
                .right(px(4.0))
                .w(px(28.0))
                .h(px(28.0))
                .hit_slop(ui::reach(28.0))
                .rounded(px(7.0))
                .items_center()
                .justify_center()
                .bg(theme::POPOVER)
                .border_1()
                .border_color(theme::BORDER)
                .map(ui::dims)
                .role(AccessibilityRole::Button)
                .label(t!("The table by itself"))
                .test_id("table-whole")
                .on_press(move || nav::push(Route::Table(whole.clone())))
                .child(ui::glyph("maximize-2", 13.0, theme::MUTED))
        }))
}

/// The page's ground, seen through.
fn clear() -> AdaptiveColor {
    let (light, dark) = (theme::BACKGROUND.light, theme::BACKGROUND.dark);
    AdaptiveColor { light: Hsla { a: 0.0, ..light }, dark: Hsla { a: 0.0, ..dark } }
}

/// A table by itself, pulled every way.
pub fn table_page(live: Live, of: &Alone) -> NavPage {
    let scale = use_context::<Prefs>().expect("prefs").text;
    let link = pressed(live, of.on.clone(), of.base.clone(), |_| {});
    let (inside, needs) = table_view(&of.table, COLUMN_ALONE, link, scale);
    let room = signal(0.0f32);
    ui::page(t!("Table")).child(
        scroll().flex_1().bg(theme::BACKGROUND).test_id("table-alone").on_layout(move |b: &Bounds<Points>| room.set(b.size.width.0)).child(
            scroll().horizontal().child(inside.selectable(true).p(px(12.0)).pb(move || ui::bottom_inset() + px(16.0)).w(move || px((needs.get() + 24.0).max(room.get())))),
        ),
    )
}

/// Pictures the file shows, by how it names them, once they are here.
type Pictures = Rc<RefCell<HashMap<String, Arc<(String, f32)>>>>;

/// A picture of the file's: a page's, or one on machine `on`, beside the
/// file in `base` or found as a note is.
fn picture(live: Live, on: Option<String>, base: String, image: &Image, here: Pictures) -> View {
    let (src, alt) = (image.src.clone(), image.alt.clone());
    if src.contains("://") && !src.starts_with("file://") || src.starts_with("data:") {
        let natural = signal(None::<(f32, f32)>);
        let from = src.clone();
        spawn(async move {
            if let Ok(s) = image_size(from).await {
                natural.set(Some((s.width.0 as f32, s.height.0 as f32)).filter(|(w, h)| *w > 0.0 && *h > 0.0));
            }
        });
        return view().child(dynamic(move || match natural.get() {
            Some((w, h)) => view().w(px(w)).max_w(percentage(1.0)).child(nsh_core::element::image(src.clone()).w_full().aspect_ratio(w / h).object_fit(ResizeMode::Contain)).into_element(),
            None => text(alt.clone()).text_size(theme::FOOTNOTE).text_color(theme::MUTED).into_element(),
        }));
    }
    let shown = signal(None::<Option<(String, f32)>>);
    let known = here.borrow().get(&src).cloned();
    match known {
        Some(p) => shown.set(Some(Some((*p).clone()))),
        None => {
            let src = src.clone();
            spawn(async move {
                let named = src.strip_prefix(WIKI);
                let mut got = match linked(&src, Some(&base)).filter(|_| named.is_none()) {
                    Some((path, _)) => pictures::fetched(live.clone(), on.clone(), path).await,
                    None => None,
                };
                // Not beside the file: where a note of that name would be.
                let name = decoded(named.unwrap_or(&src));
                if got.is_none() && !name.starts_with('/') && !name.starts_with("file:") && let Ok(Some(path)) = found(&live, on.clone(), &base, &name).await {
                    got = pictures::fetched(live, on, path).await;
                }
                if let Some(p) = &got {
                    here.borrow_mut().insert(src, Arc::new(p.clone()));
                }
                shown.set(Some(got));
            });
        }
    }
    view().child(dynamic(move || match shown.get() {
        Some(Some((uri, wide))) => nsh_core::element::image(uri).test_id("note-picture").w_full().aspect_ratio(wide).max_h(px(420.0)).rounded(px(10.0)).object_fit(ResizeMode::Contain).into_element(),
        Some(None) => view().flex_row().items_center().gap(px(6.0)).child(ui::glyph("image", 13.0, theme::DIM)).child(text(t!("No picture: {}", alt.clone())).text_size(theme::FOOTNOTE).text_color(theme::MUTED)).into_element(),
        None => ui::glyph("spinner", 14.0, theme::DIM).animate_spin().into_element(),
    }))
}

/// Where the note or picture named `name` in a file of `base` is.
async fn found(live: &Live, on: Option<String>, base: &str, name: &str) -> Result<Option<String>, String> {
    let there = live.there(on)?;
    let (base, name) = (base.to_owned(), name.split('#').next().unwrap_or_default().to_owned());
    off(async move { there::note(&there, &base, &name).await }).await.unwrap_or_else(|| Err(String::new()))
}

/// A press on a link in the file in `base` on machine `on`: `within` is told
/// one to a part of it; another note is looked for while the page is there.
fn pressed(live: Live, on: Option<String>, base: String, within: impl Fn(&str) + 'static) -> files::Press {
    let away = files::press_link(on.clone(), Some(base.clone()));
    let owner = Owner::current();
    Rc::new(move |e: &TextViewLinkPressEvent| {
        if e.url.starts_with('#') {
            return within(&e.url);
        }
        let Some(name) = e.url.strip_prefix(WIKI).map(decoded) else { return away(e) };
        if name.starts_with('#') {
            return within(&name);
        }
        let (live, on, base) = (live.clone(), on.clone(), base.clone());
        owner.run(|| spawn(async move {
            match found(&live, on.clone(), &base, &name).await {
                Ok(Some(at)) => nav::push(files::headed(files::route(herdc_engine::tools::Place { on, folder: "/".into() }, at, None), name.split_once('#').map(|(_, h)| h))),
                Ok(None) => live.say(Note::info(t!("No such note"), name)),
                Err(e) => live.say(Note::error(t!("Can't look for it"), e)),
            }
        }));
    })
}

/// The conversation under the page, which what is quoted goes to.
fn talk() -> Option<usize> {
    nav::routes().with(|r| r.0.iter().rposition(|r| matches!(r, Route::Talk(_) | Route::Bot(_))))
}

/// A quote's words, at most.
const QUOTED: usize = 200;

/// `text`, the Markdown file at `full` on machine `on`, as it reads; `go`
/// is told a piece to show by the page's contents; shown from `heading`.
pub fn reads(live: Live, on: Option<String>, full: String, words: &str, go: Signal<Option<usize>>, heading: Option<String>) -> View {
    let scale = use_context::<Prefs>().expect("prefs").text;
    provide_context(zoom::parts(scale));
    let base = full.rsplit_once('/').map_or("/", |(folder, _)| folder).to_owned();
    let (said, words) = front(words);
    let (parts, heads) = parts(words);
    let refs: Rc<Vec<ElementRef>> = Rc::new(parts.iter().map(|_| element_ref()).collect());
    let show = {
        let refs = refs.clone();
        move |n: usize| {
            let refs = refs.clone();
            let reveal = move || if let Some(r) = refs.get(n) {
                r.reveal(RevealOptions::default().animated(false));
            };
            reveal();
            // Again once those over it have their real heights.
            for after in [60, 250] {
                let reveal = reveal.clone();
                set_timeout(std::time::Duration::from_millis(after), reveal);
            }
        }
    };
    {
        let show = show.clone();
        effect(move || if let Some(n) = go.get() {
            show(n);
            untracked(|| go.set(None));
        });
    }
    let count = parts.len();
    if let Some(n) = heading.and_then(|h| within(&format!("#{}", coded(&h)), &heads, count)) {
        show(n);
    }
    let link = pressed(live.clone(), on.clone(), base.clone(), move |to| if let Some(n) = within(to, &heads, count) {
        show(n);
    });
    let (table_on, table_base) = (on.clone(), base.clone());
    let here = Pictures::default();
    let images = {
        let (live, on, base, here) = (live, on, base, here.clone());
        Rc::new(move |i: &InContext<Image, TextViewImageContext>| picture(live.clone(), on.clone(), base.clone(), &i.0, here.clone()))
    };
    let picked = signal(String::new());
    let body = parts.into_iter().enumerate().fold(view().gap(px(GAP)), |v, (i, part)| {
        let (link, images, here) = (link.clone(), images.clone(), here.clone());
        let over = if let Part::Words(p) = &part { p.over() } else { 0.0 };
        let row = view().element_ref(&refs[i]).mt(move || px(if i == 0 { 0.0 } else { over * scale.get() }));
        v.child(match part {
            Part::Table(of) => {
                let (on, base) = (table_on.clone(), table_base.clone());
                row.child(dynamic(move || table(&of, on.clone(), base.clone(), link.clone(), scale)))
            }
            Part::Words(piece) => row.child(
                text_view()
                    .document(move || piece.document())
                    .render_image(move |i: &InContext<Image, TextViewImageContext>| images(i))
                    .on_image_press(move |i: &Image| if let Some(p) = here.borrow().get(&i.src) {
                        nav::push(Route::Picture(p.clone()));
                    })
                    .on_link_press(move |e: &TextViewLinkPressEvent| link(e))
                    .code_block_actions(vec![TextViewCodeAction::new("copy").with_label(t!("Copy"))])
                    .text_size(zoom::of(theme::ROW, scale))
                    .line_height(zoom::of(px(23.0), scale))
                    .text_color(theme::FOREGROUND),
            ),
        })
    });
    let chosen = signal(None::<Bounds<Points>>);
    let quote = move || {
        let words = picked.get_untracked();
        if words.is_empty() {
            return;
        }
        terminal::quote(&format!("Re {full} \"{}\"", chat::cut(&words.replace('"', "'"), QUOTED)));
        // Beside it, on the desktop; under it, on a phone.
        if let Some(at) = untracked(talk).filter(|_| !desk::on()) {
            nav::truncate(at + 1);
        }
    };
    view()
        .flex_1()
        .child(
            scroll().flex_1().test_id("note").child(
                view()
                    .p(px(16.0))
                    .pb(px(32.0))
                    .gap(px(14.0))
                    .children(said.map(about))
                    .child(
                        view()
                            .selectable(true)
                            .on_text_selection_change(move |e: &TextSelectionEvent| {
                                picked.set(e.text.split_whitespace().collect::<Vec<_>>().join(" "));
                                chosen.set(e.bounds.filter(|_| !e.dragging && !e.text.trim().is_empty()));
                            })
                            .child(body)
                            .child(when(move || desk::on() && chosen.with(Option::is_some) && talk().is_some(), {
                                let quote = quote.clone();
                                move || ui::by_words(chosen, "quote-file", quote.clone())
                            })),
                    ),
            ),
        )
        // (On a phone the handles are by the words.)
        .child(when(move || !desk::on() && picked.with(|p| !p.is_empty()) && talk().is_some(), move || {
            view()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(7.0))
                .h(px(46.0))
                .border_t(px(1.0))
                .border_color(theme::BORDER)
                .bg(theme::CHROME)
                .map(ui::dims)
                .role(AccessibilityRole::Button)
                .label(t!("Quote in the conversation"))
                .test_id("quote-file")
                .on_press(quote.clone())
                .child(ui::glyph("text-quote", 15.0, theme::MUTED))
                .child(text(t!("Quote in the conversation")).text_size(theme::CALLOUT).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND))
        }))
}

/// What is said of the file, a line; pressed, all of it.
fn about(f: Front) -> View {
    let open = signal(false);
    let mut words: Vec<String> = f.date.into_iter().collect();
    for (n, one, many) in [(f.tags, t!("1 tag"), t!("{} tags", f.tags)), (f.sources, t!("1 source"), t!("{} sources", f.sources))] {
        match n {
            0 => {}
            1 => words.push(one.to_owned()),
            _ => words.push(many),
        }
    }
    if words.is_empty() {
        words.push(t!("{} things said of it", f.all));
    }
    let (words, raw) = (words.join(" · "), f.raw);
    let label = [f.status.clone().unwrap_or_default(), words.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    view()
        .rounded(px(10.0))
        .bg(theme::RAISED)
        .overflow_hidden()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(9.0))
                .px(px(11.0))
                .h(px(36.0))
                .map(ui::lit)
                .role(AccessibilityRole::Button)
                .label(label)
                .test_id("front")
                .accessibility_state(move || AccessibilityState { expanded: Some(open.get()), ..Default::default() })
                .on_press(move || {
                    ui::smoothly();
                    open.update(|o| *o = !*o);
                })
                .children(f.status.map(|s| view().px(px(7.0)).h(px(21.0)).rounded(px(5.0)).justify_center().bg(theme::SELECTED).child(text(s).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))))
                .child(text(words).flex_1().text_size(theme::FOOTNOTE).text_color(theme::MUTED).number_of_lines(1))
                .child(ui::chevron(move || open.get(), 13.0)),
        )
        .child(when(move || open.get(), move || {
            view().px(px(12.0)).pt(px(4.0)).pb(px(12.0)).selectable(true).child(text(raw.clone()).test_id("front-all").font_family(theme::MONO).text_size(theme::CAPTION).line_height(px(18.0)).text_color(theme::MUTED))
        }))
}

/// How many headings there are before they are worth a list.
const HEADS: usize = 3;

/// The headings of `words` to go to, if there are enough: each one's
/// piece, how deep it is under the shallowest, and its words.
pub fn contents(words: &str) -> Vec<(usize, usize, String)> {
    let (_, words) = front(words);
    let (_, mut heads) = parts(words);
    // The file's own name over it all is no part of it.
    if heads.iter().filter(|h| h.level == 1).count() == 1 && heads.first().is_some_and(|h| h.level == 1) {
        heads.remove(0);
    }
    if heads.len() < HEADS {
        return Vec::new();
    }
    let least = heads.iter().map(|h| h.level).min().unwrap_or(1);
    heads.into_iter().filter(|h| h.level < least + 3).map(|h| (h.piece, usize::from(h.level - least), h.words)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\ntype: Comparison\ntitle: \"A: b\"\ntags: [one, two, three]\nstatus: draft\ngenerated:\n  by: nova\n  at: 2026-09-15T16:29:56Z\nsources:\n  - id: a\n    note: x\n    parts:\n      - deeper\n  - id: b\n---\n\n# A\n\nSee [[entities/open-x|Open X]].\n\n## One\n\nwords[^1]\n\n| a | b |\n|---|---|\n| [[c\\|C]] | 2 |\n\n### Deeper\n\nmore\n\n## Two 二\n\nend\n\n[^1]: the note\n";

    #[test]
    fn what_is_said_of_a_file_is_taken_off_its_words() {
        let (said, words) = front(NOTE);
        let said = said.unwrap();
        assert_eq!((said.status.as_deref(), said.date.as_deref(), said.tags, said.sources, said.all), (Some("draft"), Some("2026-09-15"), 3, 2, 6));
        assert!(words.starts_with("# A"));
        assert!(said.raw.starts_with("type: Comparison") && said.raw.ends_with("- id: b"));
        // Its own date before one deeper in it.
        assert_eq!(front("---\ncreated: 2026-01-02\nupdated: 2026-03-04\n---\nx").0.unwrap().date.as_deref(), Some("2026-03-04"));
        assert_eq!(front("---\ntags:\n  - a\n  - b\n---\nx").0.unwrap().tags, 2);
        // A rule and words, one never closed, none: as written.
        for text in ["---\n\nWords here.\n\n---\nmore", "---\ntitle: x\nnever closed", "# A\n---\nb: c\n---\n", ""] {
            assert_eq!(front(text), (None, text), "{text:?}");
        }
    }

    #[test]
    fn a_note_named_is_a_link_to_it_but_not_in_code() {
        assert_eq!(noted("See [[a/b c|B]], [[d]] and ![[p q.png]]."), "See [B](wiki:a/b%20c), [d](wiki:d) and ![p q.png](wiki:p%20q.png).");
        assert_eq!(noted("| [[x\\|X y]] |"), "| [X y](wiki:x) |");
        for same in ["`[[a]]` b", "```sh\nif [[ -f x ]]; then\n```\n", "a [[ b", "[[]]", "x[0][1]"] {
            assert_eq!(noted(same), same);
        }
        assert_eq!(noted("a ` b [[c]]"), "a ` b [c](wiki:c)", "a mark nothing closes is none");
        // Code closed only by as many marks as opened it.
        for same in ["`` ` [[a]] ``", "````md\n```\n[[a]]\n```\n[[b]]\n````\n", "~~~\n```\n[[a]]\n~~~\n", "```\n[[a]]\n``` not the end\n[[b]]\n```\n"] {
            assert_eq!(noted(same), same);
        }
        assert_eq!(noted("```` a ```` [[b]]"), "```` a ```` [b](wiki:b)");
        assert_eq!(noted("```\nx\n```\n[[b]]"), "```\nx\n```\n[b](wiki:b)");
        assert_eq!(decoded(&coded("二/b c#d")), "二/b c#d");
    }

    #[test]
    fn a_file_is_cut_at_its_headings_and_tables_and_its_parts_found() {
        let (all, heads) = parts(front(NOTE).1);
        let kinds: Vec<bool> = all.iter().map(|p| matches!(p, Part::Table(_))).collect();
        assert_eq!(kinds, [false, false, true, false, false]);
        assert_eq!(heads.iter().map(|h| (h.words.as_str(), h.piece)).collect::<Vec<_>>(), [("A", 0), ("One", 1), ("Deeper", 3), ("Two 二", 4)]);
        assert_eq!((within("#deeper", &heads, 5), within("#Two%20二", &heads, 5), within("#footnote-1", &heads, 5), within("#gone", &heads, 5), within("a.md", &heads, 5)), (Some(3), Some(4), Some(4), None, None));
        let Part::Words(Piece::Blocks(last)) = &all[4] else { panic!() };
        assert_eq!(last.footnotes.len(), 1);
        assert_eq!(contents(NOTE), [(1, 0, "One".to_owned()), (3, 1, "Deeper".to_owned()), (4, 0, "Two 二".to_owned())]);
        assert_eq!(contents("# A\n\n## b\n\n## c"), [], "too few");
        // A long one is cut without headings too, all of it kept in order.
        let long: String = (0..40).map(|n| format!("Paragraph {n} {}\n\n", "word ".repeat(20))).collect();
        let (all, _) = parts(&long);
        assert!(all.len() > 3, "{}", all.len());
        let back: Vec<Block> = all.iter().filter_map(|p| if let Part::Words(p) = p { p.document() } else { None }).flat_map(|d| d.blocks).collect();
        assert_eq!(back, TextView::parse(long, None, None).blocks);
    }

    #[test]
    fn a_column_is_as_wide_as_its_words_up_to_the_most() {
        let doc = TextView::parse("| | b |\n|---|---|\n| 二二 | a very long cell that goes on and on and on |".into(), None, None);
        let Block::Table(t) = &doc.blocks[0] else { panic!() };
        let all = columns(t, 190.0);
        assert_eq!((all[0], all[1]), (55.0, 190.0));
    }
}
