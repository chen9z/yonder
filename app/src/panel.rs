//! What a command opened on an agent's screen (its list of models, what is
//! left of its limits), or said back there, shown in its conversation: with
//! the keys to answer it, and the way out of it (ADR 0069). Something open
//! there takes what is typed next, so it shows too when it was opened at the
//! computer, and is closed before a message goes in.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::{chat, terminal, theme, ui};
use herdc_engine::tools::panel;
use herdc_engine::tools::transcript::Harness;
use herdc_engine::Note;
use herdc_term::{Row, Snapshot};
use nsh_core::prelude::*;
use std::rc::Rc;
use std::time::Duration;

/// Shown from when a command went in, or something open was seen.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// The command; empty, it was opened at the computer.
    pub command: String,
    /// The rows of the screen before it.
    pub before: Rc<Vec<String>>,
}

/// Rows shown at most: a page longer than this scrolls by its own keys.
const ROWS: usize = 48;

/// Nothing opened nor said within this: nothing to show. (After one
/// closed, what it says may come a little later.)
const COMES: Duration = Duration::from_secs(6);

/// Columns left empty before what an agent puts at its screen's right
/// edge (its version, its model): not of what is read.
const EDGE: usize = 24;

/// Closes what is open at `address`; says so when it doesn't.
fn leave(live: &Live, address: &str, harness: Harness, shown: Signal<Option<Panel>>) {
    let (live, address) = (live.clone(), address.to_owned());
    spawn(async move {
        let closed = match live.there(chat::machine_of(&live, &address)) {
            Ok(there) => off(async move { panel::close(&there, &address, harness).await }).await.unwrap_or(Ok(false)),
            Err(e) => Err(e),
        };
        match closed {
            Ok(true) => shown.set(None),
            Ok(false) => live.say(Note::error(t!("Still open"), t!("Esc didn't close it: look at its terminal."))),
            Err(e) => live.say(Note::error(t!("Still open"), e)),
        }
    });
}

pub fn card(live: Live, address: String, harness: Harness, p: Panel, shown: Signal<Option<Panel>>) -> impl IntoElement {
    let before = p.before.clone();
    let (drawn, viewer, screen) = {
        let before = before.clone();
        terminal::watched(live.engine.clone(), &address, move |s| crop(s, panel::open(harness, &s.text(), &before)))
    };
    let open = {
        let before = before.clone();
        computed(move || screen.with(|s| panel::open(harness, s, &before).is_some()))
    };
    let command = p.command;
    let asked = !command.is_empty();
    let said = computed(move || if open.get() || !asked { Vec::new() } else { screen.with(|s| panel::came(harness, s, &before)) });
    // Neither for a while: it goes.
    effect(move || {
        if !open.get() && said.with(Vec::is_empty) {
            set_timeout(COMES, move || if !open.get_untracked() && said.with_untracked(Vec::is_empty) {
                ui::smoothly();
                shown.set(None);
            });
        }
    });
    let name = if asked { command } else { t!("Open in its terminal").to_owned() };
    let act = |label: &'static str, id: &'static str, press: Rc<dyn Fn()>| {
        view()
            .px(px(8.0))
            .h(px(30.0))
            .hit_slop(ui::reach(30.0))
            .justify_center()
            .rounded(px(8.0))
            .active(|s| s.bg(theme::HOVER))
            .role(AccessibilityRole::Button)
            .test_id(id)
            .on_press(move || press())
            .child(text(label).text_size(theme::FOOTNOTE).text_color(theme::ACCENT))
    };
    let done: Rc<dyn Fn()> = Rc::new(move || {
        ui::smoothly();
        if open.get_untracked() { leave(&live, &address, harness, shown) } else { shown.set(None) }
    });
    view()
        .gap(px(10.0))
        .p(px(12.0))
        .rounded(px(14.0))
        .border_1()
        .border_color(theme::BORDER)
        .bg(theme::POPOVER)
        .test_id("panel")
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(ui::glyph("terminal", 14.0, theme::MUTED))
                .child(text(name).flex_1().text_size(theme::CALLOUT).font_family(theme::MONO).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
                .child(act(t!("Close"), "panel-close", done)),
        )
        .child(dynamic(move || {
            if open.get() {
                return view().gap(px(10.0)).child(drawn()).child(terminal::key_row(viewer.clone())).into_element();
            }
            let said = said.get();
            if said.is_empty() {
                return ui::glyph("spinner", 14.0, theme::DIM).animate_spin().into_element();
            }
            let from = said.len().saturating_sub(ROWS);
            view().selectable(true).test_id("panel-said").child(text(said[from..].join("\n")).text_size(theme::FOOTNOTE).font_family(theme::MONO).line_height(px(18.0)).text_color(theme::MUTED)).into_element()
        }))
}

/// The rows of `s` that are open, as wide as what is read in them.
fn crop(s: &Snapshot, open: Option<std::ops::Range<usize>>) -> Snapshot {
    let rows = open.unwrap_or(0..0);
    let mut lines = s.lines[rows.start..rows.end.min(rows.start + ROWS).min(s.lines.len())].to_vec();
    let start = |row: &Row| row.runs.iter().find(|r| !r.text.trim().is_empty()).map(|r| r.col + (r.text.chars().count() - r.text.trim_start().chars().count()) as u16);
    let mut cols = 1;
    // Those that begin at the left first: one that goes on under a column
    // of theirs is read with them, one further right isn't.
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|&i| start(&lines[i]).unwrap_or(0));
    for i in order {
        let row = &mut lines[i];
        // Up to a wide gap.
        let mut end = start(row).filter(|c| *c < cols).unwrap_or(0);
        for run in &row.runs {
            let (blank, lead) = (run.text.trim_end().is_empty() && run.style.bg.is_none(), run.text.chars().count() - run.text.trim_start().chars().count());
            if blank {
                continue;
            }
            if usize::from(run.col) + lead > usize::from(end) + EDGE {
                break;
            }
            end = run.col + run.width;
        }
        row.runs.retain(|r| r.col < end);
        cols = cols.max(end);
    }
    while lines.last().is_some_and(|r| r.runs.iter().all(|r| r.text.trim().is_empty())) {
        lines.pop();
    }
    Snapshot { cols, rows: lines.len().max(1) as u16, lines, cursor: None, scrolled: 0, history: 0, background: s.background, foreground: s.foreground }
}

#[cfg(test)]
mod tests {
    use super::*;
    use herdc_term::Run;

    #[test]
    fn what_goes_on_under_a_column_is_kept_and_what_is_at_the_edge_isn_t() {
        let row = |runs: &[(u16, &str)]| Row { runs: runs.iter().map(|(col, t)| Run { col: *col, width: t.chars().count() as u16, text: (*t).into(), style: Default::default() }).collect() };
        let s = Snapshot {
            cols: 100,
            rows: 5,
            lines: vec![row(&[(0, "said before")]), row(&[(0, "1. Neon"), (28, "Fast model for"), (90, "v1.2")]), row(&[(0, "                            coding")]), row(&[]), row(&[(80, "auto")])],
            cursor: None,
            scrolled: 0,
            history: 0,
            background: Default::default(),
            foreground: Default::default(),
        };
        let shown = crop(&s, Some(1..5));
        assert_eq!(shown.lines.iter().map(|r| r.runs.iter().map(|r| r.text.trim()).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec!["1. Neon", "Fast model for"], vec!["coding"]]);
        assert_eq!(shown.cols, 42);
        assert_eq!(crop(&s, None).lines.len(), 0);
    }
}
