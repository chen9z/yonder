//! What a turn changed in files: under its last words, how many lines in
//! which; pressed, the lines themselves, read from the agent's edits, not
//! from git (ADR 0069).

use crate::i18n::t;
use crate::live::{off, Live};
use crate::{nav, theme, ui};
use herdc_engine::tools::transcript::edits::{self, Changed, Edit, Row};
use herdc_engine::tools::transcript::feed::Out;
use nsh_core::element::NavPage;
use nsh_core::prelude::*;
use std::sync::Arc;

/// Files named under a turn; the others are counted.
const NAMED: usize = 3;

/// Lines of one file shown at most.
const LINES: usize = 600;

fn counts(added: usize, removed: usize) -> View {
    let of = |sign: &str, n: usize, ink: AdaptiveColor| (n > 0).then(|| text(format!("{sign}{n}")).flex_shrink(0.0).text_size(theme::CAPTION).font_family(theme::MONO).text_color(ink));
    view().flex_row().flex_shrink(0.0).gap(px(6.0)).children(of("+", added, theme::ADDED)).children(of("−", removed, theme::REMOVED))
}

/// The name of the file at `path`, and the folder it is in.
fn named(path: &str) -> (String, String) {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    (name.to_owned(), folder.rsplit('/').next().unwrap_or("").to_owned())
}

/// Under a turn: its files; `calls` are the calls that changed them.
pub fn card(files: &[Edit], calls: Vec<String>) -> View {
    let (added, removed) = files.iter().fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
    let head = match files.len() {
        1 => named(&files[0].path).0,
        n => t!("Changed {} files", n),
    };
    let mut card = view()
        .self_start()
        .max_w(percentage(1.0))
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(theme::BORDER)
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .label(head.clone())
        .test_id("edited")
        .on_press(move || {
            if let Some(argv) = crate::chat::whole(&calls) {
                nav::push(nav::Route::Edited(Arc::new(argv)));
            }
        })
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(ui::glyph("file-diff", 14.0, theme::MUTED))
                .child(text(head).flex_shrink(1.0).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).number_of_lines(1))
                .child(counts(added, removed))
                .child(ui::glyph("chevron-right", 13.0, theme::DIM)),
        );
    // On the desktop, one line: the rest is beside, a press away.
    if files.len() > 1 && !crate::desk::on() {
        for f in files.iter().take(NAMED) {
            let (name, folder) = named(&f.path);
            card = card.child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(text(name).flex_shrink(0.0).max_w(percentage(0.6)).text_size(theme::CAPTION).font_family(theme::MONO).text_color(theme::MUTED).number_of_lines(1))
                    .child(text(folder).flex_shrink(1.0).text_size(theme::CAPTION).text_color(theme::DIM).number_of_lines(1))
                    .child(counts(f.added, f.removed)),
            );
        }
        if files.len() > NAMED {
            card = card.child(text(t!("and {} more", files.len() - NAMED)).text_size(theme::CAPTION).text_color(theme::DIM));
        }
    }
    card
}

/// The lines a turn changed, file by file; `argv` asks for its edits whole
/// (`yonder feed --call …`).
pub fn page(live: Live, argv: Arc<Vec<String>>) -> NavPage {
    let shown = signal(None::<Result<Vec<Changed>, String>>);
    spawn(async move {
        let got = match live.there(None) {
            Ok(computer) => off(crate::chat::on_computer(computer, (*argv).clone())).await.unwrap_or_else(|| Err(t!("Not connected").to_owned())),
            Err(e) => Err(e),
        };
        shown.set(Some(got.and_then(|text| {
            let mut calls = Vec::new();
            for line in text.lines() {
                match serde_json::from_str::<Out>(line) {
                    Ok(Out::Call(c)) => calls.push(c),
                    Ok(Out::Error { message, .. }) => return Err(message),
                    _ => {}
                }
            }
            Ok(edits::files(&calls))
        })));
    });
    ui::page(t!("What it changed")).child(scroll().flex_1().bg(if crate::desk::on() { theme::CANVAS } else { theme::BACKGROUND }).child(
        view().p(px(16.0)).pb(move || ui::bottom_inset() + px(16.0)).child(dynamic(move || match shown.get() {
            None => ui::glyph("spinner", 16.0, theme::DIM).animate_spin().into_element(),
            Some(Err(why)) => text(why).text_size(theme::CALLOUT).text_color(theme::MUTED).into_element(),
            Some(Ok(files)) => files.iter().fold(view().gap(px(20.0)), |v, f| v.child(file(f))).into_element(),
        })),
    ))
}

fn file(f: &Changed) -> View {
    let (added, removed) = f.counts();
    let mut lines = view().selectable(true).py(px(6.0)).rounded(px(10.0)).overflow_hidden().bg(theme::RAISED);
    // Lines of a kind that follow each other are one piece: a long change
    // isn't hundreds of views.
    let shown = &f.rows[..f.rows.len().min(LINES)];
    for run in shown.chunk_by(|a, b| std::mem::discriminant(a) == std::mem::discriminant(b)) {
        let (sign, ink, ground) = match &run[0] {
            Row::In(_) => ("+ ", theme::ADDED, Some(theme::ADDED_ROW)),
            Row::Out(_) => ("- ", theme::REMOVED, Some(theme::REMOVED_ROW)),
            Row::Same(_) => ("  ", theme::MUTED, None),
            Row::Apart => {
                lines = lines.child(view().h(px(1.0)).my(px(6.0)).bg(theme::BORDER));
                continue;
            }
        };
        let words: Vec<String> = run.iter().map(|r| if let Row::In(l) | Row::Out(l) | Row::Same(l) = r { format!("{sign}{l}") } else { String::new() }).collect();
        let piece = view().px(px(12.0)).py(px(1.0));
        let piece = if let Some(ground) = ground { piece.bg(ground) } else { piece };
        lines = lines.child(piece.child(text(words.join("\n")).font_family(theme::MONO).text_size(theme::FOOTNOTE).line_height(px(18.0)).text_color(ink)));
    }
    let more = f.rows.len() - shown.len();
    view()
        .gap(px(8.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(text(f.path.clone()).selectable(true).flex_shrink(1.0).text_size(theme::FOOTNOTE).font_family(theme::MONO).text_color(theme::FOREGROUND))
                .child(counts(added, removed)),
        )
        .child(lines)
        .children((more > 0).then(|| text(t!("and {} more lines", more)).text_size(theme::CAPTION).text_color(theme::DIM)))
}
