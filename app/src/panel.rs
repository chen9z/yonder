//! The desktop window's right column (U4, after Mingle's): what needs the
//! owner (a bot that didn't start, one asking in its terminal; none, the
//! group is not there), who is at work, and the reminders with their
//! checks. Nothing asks in a dialog: cancelling a reminder is confirmed
//! in its own row. From [`bot_view::ROOM`] wide it is a column beside the
//! middle (the terminal's preview takes its place); narrower, the
//! header's button opens it over the middle's right.

use crate::bot_view::{self, button};
use crate::live::{off, Live};
use crate::shell::{self, Member, Pick, Roster};
use crate::theme::{self, desk};
use crate::{bots, ui};
use nsh_core::prelude::*;
use std::time::Duration;
use yonder_model::Reminder;

/// The column's width (points).
pub const WIDTH: f32 = 312.0;
/// How often the reminders are read again while the window shows.
const EVERY: Duration = Duration::from_secs(10);
/// Failures in a row from which a check is failing (the core tells the
/// lead at the third).
const FAILING: u32 = 3;

/// Whether a window `width` wide has room for the column beside.
pub fn beside(width: f32) -> bool {
    width >= bot_view::ROOM
}

/// Narrower: the column opened over the middle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Open(pub bool);

pub fn open() -> Signal<Open> {
    global::<Open>()
}

/// What needs the owner, and who is at work, in the roster's order: a
/// face that fails or asks needs the owner; one that works is at work,
/// and so is every one-off job starting or running (they are no members
/// of the roster: this is where they show, L1).
pub fn sorted(r: &Roster) -> (Vec<Member>, Vec<Member>) {
    let all = || std::iter::once(&r.lead).chain(&r.members).chain(&r.active);
    let needs = all().filter(|m| matches!(m.look, "failed" | "blocked")).cloned().collect();
    let working = std::iter::once(&r.lead).chain(&r.members).filter(|m| m.look == "working").chain(&r.active).cloned().collect();
    (needs, working)
}

/// `2026-11-26T04:46:22Z` (the ledger's times, UTC) as ms since 1970.
pub fn ms_of(at: &str) -> Option<u64> {
    let n = |from: usize, to: usize| at.get(from..to)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, min, s) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Days from the civil date (Howard Hinnant's).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    u64::try_from((days * 86_400 + h * 3600 + min * 60 + s) * 1000).ok()
}

/// How often a reminder goes off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Every<'a> {
    /// `daily@09:00`: the time.
    Daily(&'a str),
    /// `weekly:1@09:00`: the day (0 Monday .. 6 Sunday) and the time.
    Weekly(usize, &'a str),
    /// `5m`, `2h`, `1d`, or what isn't known: as written.
    Plain(&'a str),
}

pub fn every_of(every: &str) -> Every<'_> {
    let every = every.strip_prefix("every ").unwrap_or(every);
    if let Some(at) = every.strip_prefix("daily@") {
        return Every::Daily(at);
    }
    let weekly = every.strip_prefix("weekly:").and_then(|r| r.split_once('@'));
    match weekly.and_then(|(day, at)| Some((day.parse::<usize>().ok().filter(|d| (1..=7).contains(d))? - 1, at))) {
        Some((day, at)) => Every::Weekly(day, at),
        None => Every::Plain(every),
    }
}

fn every_words(every: &str) -> String {
    match every_of(every) {
        Every::Daily(at) => t!("Daily {}", at),
        Every::Weekly(day, at) => {
            let days = [t!("Monday"), t!("Tuesday"), t!("Wednesday"), t!("Thursday"), t!("Friday"), t!("Saturday"), t!("Sunday")];
            t!("Every {} {}", days[day], at)
        }
        Every::Plain(every) => t!("Every {}", every),
    }
}

/// When it goes off next, and whether that is the end of a snooze (a
/// snooze that ends before its time is no more).
pub fn next_of(r: &Reminder) -> (&str, bool) {
    match r.snooze_until.as_deref() {
        Some(until) if until > r.next_fire_at.as_str() => (until, true),
        _ => (&r.next_fire_at, false),
    }
}

/// When it goes off next, in words; repeating, how often too.
fn when_words(r: &Reminder) -> String {
    let (at, snoozed) = next_of(r);
    let time = ms_of(at).map_or_else(|| at.to_owned(), crate::chat::time_of);
    let next = if snoozed { t!("Snoozed until {}", time) } else { t!("Next {}", time) };
    match &r.every {
        Some(every) => format!("{} · {next}", every_words(every)),
        None => next,
    }
}

/// How its check stands: none; fine; failed lately; failing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    None,
    Fine,
    Failed,
    Failing,
}

pub fn check_of(r: &Reminder) -> Check {
    match (&r.check_cmd, r.check_failures) {
        (None, _) => Check::None,
        (Some(_), 0) => Check::Fine,
        (Some(_), n) if n < FAILING => Check::Failed,
        _ => Check::Failing,
    }
}

/// The reminders of the computer shown, as last read.
#[derive(Clone, Debug, Default, PartialEq)]
struct Reminders {
    computer: String,
    rows: Vec<Reminder>,
    loaded: bool,
    error: Option<String>,
    /// The one whose cancelling is being confirmed in its row.
    asking: Option<String>,
    /// The one an action runs on, and which.
    busy: Option<(String, &'static str)>,
    /// The one whose last action failed, and what yonder said.
    failed: Option<(String, String)>,
}

fn reminders() -> Signal<Reminders> {
    global::<Reminders>()
}

async fn refresh(live: Live) {
    let id = live.computer.id();
    if reminders().with_untracked(|r| r.computer != id) {
        reminders().set(Reminders { computer: id.clone(), ..Reminders::default() });
    }
    let read = match live.there(None) {
        Ok(there) => off(bots::run(there, ["remind", "ls", "--json"].map(String::from).into(), Duration::from_secs(30))).await,
        Err(e) => Some(Err(e)),
    };
    let Some(read) = read else { return };
    let read = read.and_then(|out| yonder_model::bots::json_array::<Reminder>(&out));
    reminders().update(|r| {
        if r.computer != id {
            return;
        }
        match read {
            Ok(rows) => {
                if r.asking.as_ref().is_some_and(|a| !rows.iter().any(|x| &x.id == a)) {
                    r.asking = None;
                }
                (r.rows, r.loaded, r.error) = (rows, true, None);
            }
            Err(why) => r.error = Some(why),
        }
    });
}

/// Reads the reminders for as long as the window can be seen and is
/// connected, as the roster's bots are read ([`bots::keep_reading`]).
pub async fn keep_reading(live: Live) {
    let mut last: Option<std::time::Instant> = None;
    loop {
        let up = lifecycle() != nsh_core::platform::Lifecycle::Background && live.view.with_untracked(|v| v.connected());
        if !up {
            last = None;
        } else if last.is_none_or(|at| at.elapsed() >= EVERY) {
            refresh(live.clone()).await;
            last = Some(std::time::Instant::now());
        }
        off(tokio::time::sleep(Duration::from_secs(1))).await;
    }
}

/// Runs `yonder remind <verb> <id> [more]`, one at a time; then reads them
/// again. A failure is said in its row.
fn act(live: &Live, verb: &'static str, id: &str, more: &'static [&'static str]) {
    if reminders().with_untracked(|r| r.busy.is_some()) {
        return;
    }
    let there = match live.there(None) {
        Ok(there) => there,
        Err(e) => return reminders().update(|r| r.failed = Some((id.to_owned(), crate::i18n::tr_string(&e)))),
    };
    reminders().update(|r| {
        r.busy = Some((id.to_owned(), verb));
        (r.failed, r.asking) = (None, None);
    });
    let (live, id) = (live.clone(), id.to_owned());
    live.clone().spawn(async move {
        let args: Vec<String> = ["remind", verb, id.as_str()].into_iter().chain(more.iter().copied()).map(String::from).collect();
        let ran = off(bots::run(there, args, Duration::from_secs(60))).await;
        reminders().update(|r| {
            r.busy = None;
            if let Some(Err(why)) = ran {
                r.failed = Some((id.clone(), why));
            }
        });
        refresh(live).await;
    });
}

/// The column: what needs the owner, who is at work, the reminders.
pub fn panel(live: Live, roster: Memo<Roster>, over: bool) -> View {
    let sorted = computed(move || roster.with(sorted));
    let shown = reminders();
    let acts = live.clone();
    let mut column = view()
        .w(px(WIDTH))
        .h_full()
        .bg(desk::WING)
        .border_l_1()
        .border_color(desk::LINE)
        .test_id(if over { "panel-over" } else { "panel" });
    if over {
        column = column.absolute().top(px(0.0)).right(px(0.0)).bottom(px(0.0)).shadow_lg();
    }
    column.child(scroll().flex_1().child(
        view()
            .px(desk::S12)
            .pb(desk::S16)
            .child(dynamic(move || {
                let needs = sorted.with(|s| s.0.clone());
                let live = live.clone();
                if needs.is_empty() {
                    return view().into_element();
                }
                view()
                    .child(heading(format!("{} · {}", t!("Needs you"), needs.len()), desk::AMBER))
                    .children(needs.into_iter().map(move |m| need(live.clone(), m)))
                    .into_element()
            }))
            .child(dynamic(move || {
                let working = sorted.with(|s| s.1.clone());
                if working.is_empty() {
                    return view().into_element();
                }
                view()
                    .child(heading(format!("{} · {}", t!("Working now"), working.len()), desk::INK3))
                    .children(working.into_iter().map(at_work))
                    .into_element()
            }))
            .child(dynamic(move || {
                let r = shown.get();
                let mut group = view().child(heading(if r.rows.is_empty() { t!("Reminders").to_owned() } else { format!("{} · {}", t!("Reminders"), r.rows.len()) }, desk::INK3));
                if r.loaded && r.rows.is_empty() {
                    group = group.child(quiet(t!("No reminders").into(), "reminders-none"));
                }
                if !r.loaded && r.error.is_none() {
                    group = group.child(quiet(t!("Loading reminders…").into(), "reminders-loading"));
                }
                let live = acts.clone();
                group = group.children(r.rows.iter().map(|x| reminder(live.clone(), x, &r)));
                if let Some(why) = r.error.clone() {
                    group = group.child(quiet(why, "reminders-note"));
                }
                group.into_element()
            })),
    ))
}

fn heading(words: String, ink: AdaptiveColor) -> View {
    view().pt(desk::S16).pb(desk::S8).child(text(words).text_size(desk::SMALL).font_weight(FontWeight::SEMIBOLD).text_color(ink).number_of_lines(1))
}

fn quiet(words: String, id: &str) -> View {
    view().pb(desk::S8).test_id(id).child(text(words).text_size(desk::CAPTION).text_color(desk::INK3).number_of_lines(3))
}

fn card(id: String, uneasy: bool) -> View {
    view()
        .gap(desk::S8)
        .p(desk::S12)
        .mb(desk::S8)
        .rounded(desk::R_CARD)
        .bg(if uneasy { desk::AMBER_TINT } else { desk::BG2 })
        .border_1()
        .border_color(if uneasy { desk::AMBER } else { desk::LINE })
        .test_id(&id)
}

/// A bot that needs the owner: one that didn't start (why, Retry and its
/// page), or one asking in its terminal (Take over: its terminal over the
/// middle at once, the third level).
fn need(live: Live, m: Member) -> View {
    let asking = m.look == "blocked";
    // The lead's row is named for its bot (it needs the owner only then).
    let name = match &m.pick {
        Pick::Bot(name) => name.clone(),
        Pick::Lead => m.name.clone(),
        Pick::Terminals => String::new(),
    };
    let (title, said) = if asking { (t!("{} is waiting for you", m.name), t!("It asked something in its terminal.").to_owned()) } else { (t!("{} didn't start", m.name), m.sub.clone()) };
    let mut buttons = view().flex_row().gap(desk::S8);
    if asking {
        let pick = m.pick.clone();
        buttons = buttons.child(button(t!("Take over its terminal").into(), true, &format!("need-takeover:{}", m.name), false, move || {
            shell::go(pick.clone());
            open().set(Open(false));
            bot_view::level().set(bot_view::Level::Takeover);
        }));
    } else if !name.is_empty() {
        let held = untracked(|| bots::acting(&name).0.is_some());
        let (live, retry) = (live.clone(), name.clone());
        buttons = buttons.child(button(if held { t!("Starting…").into() } else { t!("Retry").into() }, true, &format!("need-retry:{}", m.name), held, move || bots::act(&live, "start", &retry)));
        let pick = m.pick.clone();
        buttons = buttons.child(button(t!("Open").into(), false, &format!("need-open:{}", m.name), false, move || {
            open().set(Open(false));
            shell::go(pick.clone());
        }));
    }
    card(format!("need:{}", m.name), true)
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(desk::S8)
                .child(ui::glyph(if asking { "info" } else { "bot" }, 14.0, desk::AMBER))
                .child(text(title).flex_1().text_size(desk::ROW).font_weight(FontWeight::SEMIBOLD).text_color(desk::INK).number_of_lines(2)),
        )
        .child(text(said).text_size(desk::CAPTION).text_color(desk::AMBER).number_of_lines(3))
        .child(buttons)
}

/// One at work: a dot, its name, a click from its page.
fn at_work(m: Member) -> View {
    let pick = m.pick.clone();
    view()
        .flex_row()
        .items_center()
        .gap(desk::S8)
        .px(desk::S8)
        .py(px(6.0))
        .rounded(desk::R_ROW)
        .hover(|s| s.bg(desk::BG3))
        .cursor_pointer()
        .role(AccessibilityRole::Button)
        .label(format!("{}, {}", m.name, m.sub))
        .test_id(&format!("working:{}", m.name))
        .on_press(move || {
            open().set(Open(false));
            shell::go(pick.clone());
        })
        .child(view().w(px(8.0)).h(px(8.0)).rounded(px(4.0)).bg(desk::ACCENT))
        .child(text(m.name).flex_shrink(0.0).text_size(desk::ROW).font_weight(FontWeight::MEDIUM).text_color(desk::INK).number_of_lines(1))
        .child(text(m.sub).flex_1().text_size(desk::CAPTION).text_color(desk::INK3).number_of_lines(1))
}

/// A quiet button in a reminder's row.
fn ghost(words: String, ink: AdaptiveColor, id: String, press: impl Fn() + 'static) -> View {
    view()
        .px(desk::S8)
        .py(px(3.0))
        .rounded(desk::R_ROW)
        .hover(|s| s.bg(desk::BG3))
        .cursor_pointer()
        .role(AccessibilityRole::Button)
        .label(words.clone())
        .test_id(&id)
        .on_press(press)
        .child(text(words).text_size(desk::CAPTION).font_weight(FontWeight::MEDIUM).text_color(ink).number_of_lines(1))
}

/// A reminder: what it says, when; its check's command and how it
/// stands; Snooze an hour and Cancel, confirmed in the row.
fn reminder(live: Live, r: &Reminder, all: &Reminders) -> View {
    let id = r.id.clone();
    let check = check_of(r);
    let first = r.content.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or(&r.id).to_owned();
    let busy = all.busy.as_ref().filter(|(b, _)| *b == id).map(|(_, verb)| *verb);
    let failed = all.failed.as_ref().filter(|(f, _)| *f == id).map(|(_, why)| why.clone());
    let asking = all.asking.as_deref() == Some(id.as_str());
    let mut row = card(format!("remind:{id}"), false)
        .child(
            view()
                .flex_row()
                .gap(desk::S8)
                .child(view().pt(px(2.0)).child(ui::glyph("bell", 13.0, desk::INK2)))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(text(first).text_size(desk::ROW).font_weight(FontWeight::MEDIUM).text_color(desk::INK).number_of_lines(2))
                        .child(text(when_words(r)).text_size(desk::CAPTION).text_color(desk::INK3).number_of_lines(1)),
                ),
        );
    if let Some(cmd) = r.check_cmd.clone() {
        let (dot, said) = match check {
            Check::Fine => (desk::GREEN, None),
            Check::Failed => (desk::AMBER, None),
            _ => (desk::RED, Some(t!("Check failing"))),
        };
        row = row.child(
            view()
                .flex_row()
                .items_center()
                .gap(desk::S8)
                .pl(px(21.0))
                .child(view().w(px(7.0)).h(px(7.0)).rounded(px(4.0)).bg(dot).test_id(&format!("check:{id}:{check:?}")))
                .child(text(cmd.clone()).flex_1().font_family(theme::MONO).text_size(desk::SMALL).text_color(desk::INK2).number_of_lines(1).label(cmd))
                .children(said.map(|s| {
                    view().px(px(6.0)).py(px(1.0)).rounded(px(4.0)).bg(desk::RED_TINT).child(text(s).text_size(px(11.0)).font_weight(FontWeight::MEDIUM).text_color(desk::RED).number_of_lines(1))
                })),
        );
    }
    let actions = if let Some(verb) = busy {
        view().pl(px(13.0)).child(quiet(if verb == "cancel" { t!("Cancelling…").into() } else { t!("Snoozing…").into() }, "remind-busy"))
    } else if asking {
        let (cancel, keep) = (live.clone(), id.clone());
        let doomed = id.clone();
        view()
            .flex_row()
            .items_center()
            .gap(desk::S4)
            .pl(px(13.0))
            .test_id(&format!("remind-asking:{id}"))
            .child(text(t!("Cancel this reminder?")).flex_1().pl(desk::S8).text_size(desk::CAPTION).text_color(desk::INK2).number_of_lines(1))
            .child(ghost(t!("Cancel it").into(), desk::RED, format!("remind-confirm:{id}"), move || act(&cancel, "cancel", &doomed, &[])))
            .child(ghost(t!("Keep").into(), desk::INK2, format!("remind-keep:{id}"), move || {
                ui::smoothly();
                reminders().update(|r| r.asking = None);
                let _ = &keep;
            }))
    } else {
        let (snooze, which) = (live.clone(), id.clone());
        let ask = id.clone();
        view()
            .flex_row()
            .gap(desk::S4)
            .pl(px(13.0))
            .child(ghost(t!("Snooze 1 hour").into(), desk::INK2, format!("remind-snooze:{id}"), move || act(&snooze, "snooze", &which, &["--by", "1h"])))
            .child(ghost(t!("Cancel").into(), desk::INK2, format!("remind-cancel:{id}"), move || {
                ui::smoothly();
                reminders().update(|r| r.asking = Some(ask.clone()));
            }))
    };
    row = row.child(actions);
    if let Some(why) = failed {
        row = row.child(text(why).pl(px(21.0)).text_size(desk::CAPTION).text_color(desk::RED).number_of_lines(2));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use yonder_model::ReminderState;

    fn member(name: &str, look: &'static str, pick: Pick) -> Member {
        Member { name: name.into(), look, pick, ..Member::default() }
    }

    fn reminder(every: Option<&str>, check: Option<&str>, failures: u32) -> Reminder {
        Reminder {
            id: "R-0001".into(),
            content: "drink water".into(),
            state: ReminderState::Active,
            next_fire_at: "2026-11-26T04:46:22Z".into(),
            every: every.map(String::from),
            snooze_until: None,
            check_cmd: check.map(String::from),
            check_hash: None,
            check_once: false,
            check_until: None,
            last_checked_at: None,
            check_failures: failures,
            check_error: None,
            last_fired_at: None,
            bot: Some("nova".into()),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn the_column_shows_beside_from_1100pt() {
        assert!(beside(1100.0));
        assert!(beside(1440.0));
        assert!(!beside(1099.0));
        assert!(!beside(800.0));
    }

    #[test]
    fn needs_you_holds_who_failed_or_asks_at_work_who_works() {
        let r = Roster {
            lead: member("nova", "blocked", Pick::Lead),
            members: vec![member("ops", "working", Pick::Bot("ops".into())), member("trainer", "failed", Pick::Bot("trainer".into())), member("idle", "stopped", Pick::Bot("idle".into())), member("watch", "paused", Pick::Bot("watch".into()))],
            active: vec![member("builder", "working", Pick::Bot("builder".into())), member("scout", "starting", Pick::Bot("scout".into()))],
            note: None,
        };
        let names = |v: Vec<Member>| v.into_iter().map(|m| m.name).collect::<Vec<_>>();
        let (needs, working) = sorted(&r);
        assert_eq!(names(needs), ["nova", "trainer"]);
        // A one-off job only starting is at work too: nowhere else shows it.
        assert_eq!(names(working), ["ops", "builder", "scout"]);
        let calm = Roster { lead: member("nova", "idle", Pick::Lead), ..Roster::default() };
        assert_eq!(sorted(&calm), (vec![], vec![]));
    }

    #[test]
    fn ledger_times_read_as_utc() {
        assert_eq!(ms_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(ms_of("2025-01-15T12:00:00Z"), Some(1_736_942_400_000));
        assert_eq!(ms_of("2024-02-29T00:00:01Z"), Some(1_709_164_801_000));
        assert_eq!(ms_of("2026-11-05T17:59:34.063Z"), Some(1_793_901_574_000));
        for not in ["", "soon", "2026-13-01T00:00:00Z", "2026-11-05"] {
            assert_eq!(ms_of(not), None, "{not}");
        }
    }

    #[test]
    fn reminders_say_how_often_and_how_their_check_stands() {
        assert_eq!(every_of("5m"), Every::Plain("5m"));
        assert_eq!(every_of("every 2h"), Every::Plain("2h"));
        assert_eq!(every_of("daily@09:00"), Every::Daily("09:00"));
        assert_eq!(every_of("weekly:1@09:00"), Every::Weekly(0, "09:00"));
        assert_eq!(every_of("weekly:7@21:00"), Every::Weekly(6, "21:00"));
        assert_eq!(every_of("weekly:9@21:00"), Every::Plain("weekly:9@21:00"));
        assert_eq!(every_of("weekly:0@21:00"), Every::Plain("weekly:0@21:00"));
        assert_eq!(check_of(&reminder(None, None, 5)), Check::None);
        assert_eq!(check_of(&reminder(None, Some("curl -sf x"), 0)), Check::Fine);
        assert_eq!(check_of(&reminder(None, Some("curl -sf x"), 2)), Check::Failed);
        assert_eq!(check_of(&reminder(None, Some("curl -sf x"), 3)), Check::Failing);
        assert_eq!(next_of(&reminder(None, None, 0)), ("2026-11-26T04:46:22Z", false));
        let snoozed = Reminder { snooze_until: Some("2026-11-26T09:00:00Z".into()), ..reminder(None, None, 0) };
        assert_eq!(next_of(&snoozed), ("2026-11-26T09:00:00Z", true));
        let early = Reminder { snooze_until: Some("2026-11-26T01:00:00Z".into()), ..reminder(None, None, 0) };
        assert_eq!(next_of(&early), ("2026-11-26T04:46:22Z", false));
    }
}
