//! A bot's reminders on its page, read from Yonder and never changed
//! here: its template's `yonder` (with that template's home) runs
//! `remind ls --json` through the core (ADR 0028). A chip each, soonest
//! first; a tap shows the whole of it.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::{theme, ui};
use herdc_engine::Template;
use nsh_core::prelude::*;
use serde::Deserialize;
use std::time::Duration;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Reminder {
    pub id: String,
    pub content: String,
    #[serde(default)]
    pub bot: Option<String>,
    #[serde(default)]
    pub every: Option<String>,
    #[serde(default)]
    pub next_fire_at: Option<String>,
    #[serde(default)]
    pub snooze_until: Option<String>,
}

impl Reminder {
    /// When it goes off next, in ms since 1970: snoozed till, else due.
    pub fn due(&self) -> Option<u64> {
        self.snooze_until.as_deref().or(self.next_fire_at.as_deref()).and_then(ms_of)
    }
}

/// How `bot`'s template runs Yonder, as a shell line: its command
/// (`exec <yonder> bot exec <bot>`) without `exec` and `bot exec <bot>`.
pub fn yonder(templates: &[Template], bot: &str) -> Option<String> {
    let t = templates.iter().find(|t| t.name == bot)?;
    let line = t.command.trim().strip_prefix("exec ")?.strip_suffix(&format!(" bot exec {bot}"))?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// How Yonder is run, as a shell line, as any bot's or worker's template
/// runs it (`exec <yonder> bot exec <name>`, `exec <yonder> worker exec
/// <name>`); None: Yonder isn't on the computer.
pub fn yonder_any(templates: &[Template]) -> Option<String> {
    templates.iter().find_map(|t| {
        let line = t.command.trim().strip_prefix("exec ")?;
        let (line, name) = line.rsplit_once(" exec ")?;
        let line = line.strip_suffix(" bot").or_else(|| line.strip_suffix(" worker"))?.trim();
        (!line.is_empty() && name == t.name).then(|| line.to_owned())
    })
}

/// `bot`'s active reminders, soonest first, as `yonder remind ls --json`
/// says (it lists every bot's).
pub fn of(listed: &[u8], bot: &str) -> Result<Vec<Reminder>, String> {
    let all: Vec<Reminder> = serde_json::from_slice(listed).map_err(|e| format!("yonder remind ls: {e}"))?;
    let mut mine: Vec<Reminder> = all.into_iter().filter(|r| r.bot.as_deref() == Some(bot)).collect();
    mine.sort_by_key(|r| r.due().unwrap_or(u64::MAX));
    Ok(mine)
}

/// A UTC time as Yonder writes it (`2026-01-05T09:00:00Z`), in ms.
pub(crate) fn ms_of(at: &str) -> Option<u64> {
    let b = at.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[10] != b'T' || !at.ends_with('Z') {
        return None;
    }
    let n = |r: std::ops::Range<usize>| at.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let secs = days_from_civil(y, m, d) * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?;
    u64::try_from(secs).ok().map(|s| s * 1000)
}

/// Days since 1970-01-01 of a date (Howard Hinnant's).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Its reminders under the header; nothing while there are none, or
/// Yonder can't be asked. Asked once the computer is reached and its
/// template says how Yonder runs: a page opened as the app starts (on the
/// bot talked to first, or where it was left) is made before that.
pub fn strip(live: Live, bot: String) -> impl IntoElement {
    let found = signal(Vec::<Reminder>::new());
    let shown = signal(None::<Reminder>);
    let asked = stored(false);
    let world = live.view;
    // The strip's: what the effect starts outlives its next run (the view
    // changes often as the app starts, and each change runs it again).
    let owner = Owner::current();
    effect(move || {
        let Some(line) = world.with(|v| v.connected().then(|| yonder(&v.templates, &bot)).flatten()) else { return };
        if asked.replace(true) {
            return;
        }
        let (live, bot) = (live.clone(), bot.clone());
        owner.run(|| spawn(async move {
            let Ok(there) = live.there(None) else {
                asked.replace(false);
                return;
            };
            let ran = off(async move { there.run(&["sh", "-c", &format!("{line} remind ls --json")], None, Duration::from_secs(15)).await }).await;
            match ran {
                Some(Ok(ran)) if ran.ok() => match of(&ran.stdout, &bot) {
                    Ok(mine) => found.set(mine),
                    Err(e) => log::warn!("{e}"),
                },
                Some(Ok(ran)) => log::warn!("yonder remind ls: {}", String::from_utf8_lossy(&ran.stderr).lines().next().unwrap_or("failed")),
                Some(Err(e)) => log::warn!("yonder remind ls: {e}"),
                None => {}
            }
        }));
    });
    view()
        .child(when(move || found.with(|f| !f.is_empty()), move || {
            scroll().horizontal().scrollbar(false).flex_grow(0.0).test_id("bot-reminders").child(
                view().flex_row().gap(px(8.0)).px(px(12.0)).pt(px(2.0)).pb(px(8.0)).child(each(
                    move || found.get(),
                    |r| r.id.clone(),
                    move |r, _| chip(r, shown),
                )),
            )
        }))
        .child(sheet(shown))
}

/// When it goes off, said shortly: `daily@08:00 · in 9h`. How long till,
/// not the time: the phone may be in another time zone than the computer,
/// whose time `every` is in.
pub(crate) fn when_said(r: &Reminder) -> String {
    [r.every.clone(), due_said(r)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// How long till it goes off.
pub(crate) fn due_said(r: &Reminder) -> Option<String> {
    r.due().map(|at| in_said(at).unwrap_or_else(|| t!("Due").to_owned()))
}

/// How long till `at` (ms); None under a minute, or past.
pub(crate) fn in_said(at: u64) -> Option<String> {
    till(at, crate::chat::now_ms()).map(|secs| t!("in {}", span(&herdc_engine::tools::worktree::ago(secs))))
}

/// How often it goes off, in words: not at what time, which `every` says
/// in the computer's zone.
pub(crate) fn often(every: &str) -> String {
    match every {
        e if e.starts_with("daily@") => t!("Every day").to_owned(),
        e if e.starts_with("weekly:") => t!("Every week").to_owned(),
        e => t!("Every {}", span(e)),
    }
}

/// `1h30m` in words; what isn't one, as it is.
fn span(short: &str) -> String {
    let mut out = String::new();
    let mut rest = short;
    while let Some(at) = rest.find(|c: char| !c.is_ascii_digit()).filter(|at| *at > 0) {
        let (n, unit) = rest.split_at(at);
        let end = unit.find(|c: char| c.is_ascii_digit()).unwrap_or(unit.len());
        out += &match &unit[..end] {
            "m" => t!("{}m", n),
            "h" => t!("{}h", n),
            "d" => t!("{}d", n),
            _ => return short.to_owned(),
        };
        rest = &unit[end..];
    }
    if rest.is_empty() { out } else { short.to_owned() }
}

/// Seconds from `now` till `at` (ms); None under a minute, or past.
fn till(at: u64, now: u64) -> Option<i64> {
    at.checked_sub(now).filter(|ms| *ms >= 60_000).map(|ms| (ms / 1000) as i64)
}

fn chip(r: ReadSignal<Reminder>, shown: Signal<Option<Reminder>>) -> impl IntoElement {
    let id = r.with_untracked(|r| format!("reminder:{}", r.id));
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(32.0))
        .pl(px(10.0))
        .pr(px(12.0))
        .rounded(px(16.0))
        .bg(theme::RAISED)
        .border_1()
        .border_color(theme::BORDER)
        .active(|st| st.scale(ui::PRESSED))
        .transition()
        .duration(ui::QUICK)
        .role(AccessibilityRole::Button)
        .test_id(&id)
        .label(move || r.with(|r| t!("Reminder, {}: {}", when_said(r), r.content)))
        .on_press(move || shown.set(Some(r.get_untracked())))
        .child(ui::glyph("clock", 14.0, theme::MUTED))
        .child(text(move || r.with(when_said)).text_size(theme::CALLOUT).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(ui::at_most(160.0, text(move || r.with(|r| r.content.clone())).text_size(theme::CALLOUT).text_color(theme::MUTED).number_of_lines(1)))
}

/// The whole of one: what it says, and when.
fn sheet(shown: Signal<Option<Reminder>>) -> impl IntoElement {
    let close = move || shown.set(None);
    let field = |label: &'static str, value: String| {
        view()
            .gap(px(2.0))
            .child(text(crate::i18n::tr(label)).text_size(theme::FOOTNOTE).text_color(theme::MUTED))
            .child(text(value).text_size(theme::BODY).text_color(theme::FOREGROUND).selectable(true))
    };
    ui::bottom_sheet().open(move || Some(shown.with(Option::is_some))).on_close(close).on_cancel(close).child(
        view().w_full().child(
            ui::sheet_panel().pb(move || px(safe_area().bottom.0 + 16.0)).child(ui::grabber().mb(px(12.0))).child(dynamic(move || {
                let Some(r) = shown.get() else { return view().into_element() };
                view()
                    .px(px(20.0))
                    .gap(px(14.0))
                    .test_id("reminder")
                    .child(text(r.id.clone()).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
                    .child(field("When", when_said(&r)))
                    .child(field("Says", r.content.clone()))
                    .child(text(t!("Changed with yonder remind on the computer.")).text_size(theme::FOOTNOTE).text_color(theme::DIM))
                    .into_element()
            })),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yonder_is_run_as_the_bot_s_template_runs_it() {
        let t = |name: &str, command: &str| Template { name: name.into(), description: String::new(), command: command.into() };
        let templates = [
            t("ops", "exec '/tmp/example/bin/yonder' bot exec ops"),
            t("nova", "exec env YONDER_HOME='/tmp/it'\\''s' '/tmp/example/bin/yonder' bot exec nova"),
            t("trainer", "python train.py"),
        ];
        assert_eq!(yonder(&templates, "ops").as_deref(), Some("'/tmp/example/bin/yonder'"));
        assert_eq!(yonder(&templates, "nova").as_deref(), Some("env YONDER_HOME='/tmp/it'\\''s' '/tmp/example/bin/yonder'"));
        assert_eq!(yonder_any(&templates).as_deref(), Some("'/tmp/example/bin/yonder'"));
        assert_eq!(yonder_any(&[t("scout", "exec '/tmp/example/bin/yonder' worker exec scout")]).as_deref(), Some("'/tmp/example/bin/yonder'"));
        assert_eq!(yonder_any(&[t("pi", "pi")]), None);
        assert_eq!(yonder(&templates, "trainer"), None);
        assert_eq!(yonder(&templates, "gpu-box"), None);
    }

    #[test]
    fn a_bot_s_own_are_kept_soonest_first() {
        let listed = br#"[
            {"id":"R-0002","content":"b","bot":"nova","next_fire_at":"2026-01-06T09:00:00Z","every":"daily@09:00"},
            {"id":"R-0003","content":"c","bot":"ops","next_fire_at":"2026-01-05T09:00:00Z"},
            {"id":"R-0001","content":"a","bot":"nova","next_fire_at":"2026-01-07T09:00:00Z","snooze_until":"2026-01-05T10:30:00Z","extra":1}
        ]"#;
        let mine = of(listed, "nova").unwrap();
        assert_eq!(mine.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["R-0001", "R-0002"]);
        assert_eq!(mine[0].due(), Some(1_767_609_000_000));
        assert!(of(b"oops", "nova").is_err());
    }

    #[test]
    fn times_are_read_as_yonder_writes_them() {
        assert_eq!(ms_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(ms_of("2026-01-05T09:00:00Z"), Some(1_767_603_600_000));
        assert_eq!(ms_of("2024-02-29T12:00:00Z"), Some(1_709_208_000_000));
        assert_eq!(ms_of("2026-01-05 09:00"), None);
    }

    #[test]
    fn when_is_how_long_till() {
        assert_eq!(till(9 * 3_600_000, 0), Some(9 * 3600));
        assert_eq!(till(59_000, 0), None);
        assert_eq!(till(0, 30_000), None);
    }
}
