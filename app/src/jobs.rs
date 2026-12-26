//! What the person handed over (`docs/adr/0063`), as Yonder follows it:
//! its rows on the Tasks page ([`crate::matters`], which reads it), its
//! own page, and those at it on the home page and over the conversation
//! with the bot that leads it. Whether it is done is said by its check or
//! its lead; here the person looks, takes it, or says what is wrong.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::matters::{self, at, body, card, file_button, row, small};
use crate::nav::{self, Route};
use crate::reminders::ms_of;
use crate::ui::{self, Prompt};
use crate::{agents, theme};
use nsh_core::prelude::*;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Job {
    pub id: String,
    pub title: String,
    pub said: String,
    pub good: String,
    pub command: Option<String>,
    pub command_was: Option<String>,
    pub lead: Option<String>,
    pub doer: Option<String>,
    /// A bot's name, or `@<its terminal>`.
    pub target: Option<String>,
    pub ours: bool,
    pub state: String,
    pub ended_by: Option<String>,
    pub result: Option<String>,
    pub file: Option<String>,
    pub trouble: Option<String>,
    pub needs_owner: bool,
    pub back: i64,
    pub opened_at: String,
    pub moved_at: String,
    /// The job it is a part of, the parts of that it comes after, and
    /// who does it then.
    pub whole: Option<String>,
    pub after: Vec<String>,
    pub waits: bool,
    pub who: Option<String>,
    /// How many parts it is in itself, and how many are done.
    pub parts: i64,
    pub parts_done: i64,
}

/// Where a part is on its whole's board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Doing,
    Checked,
    NotBegun,
    Over,
}

/// Where a job is on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Nobody else sees to its trouble.
    Stuck,
    /// Only the person can tell whether it is done.
    Look,
    /// Done within a day, by somebody else's word.
    Fresh,
    Going,
    Over,
}

impl Job {
    pub fn part(&self, now: u64) -> Part {
        const FRESH: u64 = 24 * 3600 * 1000;
        match self.state.as_str() {
            "open" if self.needs_owner => Part::Stuck,
            "open" | "checking" | "looking" => Part::Going,
            "showing" => Part::Look,
            "done" if matches!(self.ended_by.as_deref(), Some("check" | "lead")) && ms_of(&self.moved_at).is_some_and(|at| now < at + FRESH) => Part::Fresh,
            _ => Part::Over,
        }
    }

    /// A part is its lead's to see to: the person is shown the whole, and a
    /// part only when it needs them.
    pub fn told_with_whole(&self) -> bool {
        self.whole.is_some() && !matches!(self.part(0), Part::Stuck | Part::Look)
    }

    /// Something is about to come of it by itself: its check runs, or its
    /// turn has come and it is given.
    pub fn moves(&self) -> bool {
        self.state == "checking" || self.whole.is_some() && self.column() == Column::NotBegun && self.who.is_some() && !self.waits
    }

    fn column(&self) -> Column {
        match self.state.as_str() {
            "open" if self.doer.is_some() || self.trouble.is_some() => Column::Doing,
            "open" => Column::NotBegun,
            "checking" | "looking" | "showing" => Column::Checked,
            _ => Column::Over,
        }
    }

    /// Whether `bot` has to do with it, as its conversation says: a part
    /// only with whoever does it.
    fn is_of(&self, bot: &str) -> bool {
        self.target.as_deref() == Some(bot) || self.whole.is_none() && self.lead.as_deref() == Some(bot)
    }

    /// Its doer's terminal, unless that is a bot.
    fn terminal(&self) -> Option<&str> {
        self.target.as_deref()?.strip_prefix('@')
    }

    fn who(&self) -> &str {
        self.doer.as_deref().or(self.who.as_deref()).unwrap_or_default()
    }

    /// How it is, in a few words.
    pub fn how(&self) -> String {
        let lead = self.lead.as_deref().unwrap_or_default();
        match (self.state.as_str(), self.ended_by.as_deref()) {
            ("open", _) => match &self.trouble {
                Some(why) => trouble(why),
                None if self.whole.is_some() && self.doer.is_none() => t!("Not begun").into(),
                None if self.parts_done < self.parts => t!("{} of {} done", self.parts_done, self.parts),
                None if self.back > 0 => t!("Being put right").into(),
                None => t!("Under way").into(),
            },
            ("checking", _) => t!("Being checked").into(),
            ("looking", _) => t!("{} looks at it", lead),
            ("showing", _) => t!("For you to look at").into(),
            ("dropped", _) => t!("Called off").into(),
            ("expired", _) => t!("Nobody was at it").into(),
            (_, Some("check")) if self.command_was.is_some() => t!("Its check passed, though changed").into(),
            (_, Some("check")) => t!("Its check passed").into(),
            (_, Some("lead")) => t!("{} looked at it", lead),
            (_, Some("unseen")) => t!("You never looked").into(),
            _ => t!("You took it").into(),
        }
    }

    /// The word its [`matters::mark`] goes by.
    fn mark(&self) -> &'static str {
        match self.state.as_str() {
            "open" if self.trouble.is_some() => "quiet",
            "open" | "checking" | "looking" => "open",
            "showing" | "dropped" | "expired" => if self.state == "showing" { "quiet" } else { "nothing" },
            _ => "done",
        }
    }

    /// Where it is now, if it wasn't when it `was` and the person is told.
    fn moved(&self, was: Option<&Job>) -> Option<Part> {
        let is = |j: &Job| (j.needs_owner, j.state.clone());
        if was.map(is) == Some(is(self)) {
            return None;
        }
        Some(self.part(u64::MIN)).filter(|p| matches!(p, Part::Stuck | Part::Look | Part::Fresh) && !self.told_with_whole())
    }

    /// What is told of it, now that it is so, that `was` had not: a title,
    /// and what it says.
    pub fn news(&self, was: Option<&Job>) -> Option<(String, String)> {
        let result = self.result.clone().unwrap_or_default();
        match self.moved(was)? {
            Part::Stuck => Some((t!("{} needs you", self.title), self.how())),
            Part::Look => Some((t!("{} · for you to look at", self.title), result)),
            Part::Fresh => Some((format!("{} · {}", self.title, self.how()), result)),
            _ => None,
        }
    }
}

/// What Yonder says is wrong with one, in the person's language.
fn trouble(why: &str) -> String {
    match why {
        "it waits for an answer in its terminal" => t!("It waits for an answer in its terminal"),
        "it stopped at an error" => t!("It stopped at an error"),
        "it stopped without handing it in" => t!("It stopped without handing it in"),
        "its session is gone" | "the session that did it is over" => t!("Its session is gone"),
        "there was no word for 12 hours" => t!("No word for 12 hours"),
        "nobody was given it" => t!("Nobody was given it"),
        "its check failed three times in a row" => t!("Its check failed three times in a row"),
        _ => why,
    }
    .to_owned()
}

/// A job's row: its name, how it is and who has it, since when.
pub fn job_row(j: ReadSignal<Job>, below: impl Fn() -> bool + 'static) -> impl IntoElement {
    let id = j.with_untracked(|j| j.id.clone());
    row(
        format!("job:{id}"),
        move || j.with(|j| j.mark().to_owned()),
        move || j.with(|j| j.title.clone()),
        move || j.with(|j| [j.how(), j.who().to_owned()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")),
        move || j.with(|j| at(&j.moved_at)),
        below,
        move || nav::push(Route::Job(id.clone())),
    )
}

/// The terminals started for jobs still going, by address.
pub fn at_work(live: &Live) -> Memo<Vec<Job>> {
    let jobs = matters::jobs(live);
    computed(move || jobs.with(|all| all.iter().filter(|j| j.part(0) == Part::Going || j.part(0) == Part::Stuck).filter(|j| j.ours && j.terminal().is_some()).cloned().collect()))
}

pub fn terminals(jobs: &[Job]) -> BTreeSet<String> {
    jobs.iter().filter_map(|j| j.terminal().map(str::to_owned)).collect()
}

/// Those at work, on the home page: a tap is the conversation with one.
pub fn workers(live: Live, jobs: Memo<Vec<Job>>) -> impl IntoElement {
    when(move || jobs.with(|j| !j.is_empty()), move || {
        let live = live.clone();
        view().child(ui::card_heading(t!("At work on jobs"))).child(view().mx(theme::INSET).child(each(
            move || jobs.get(),
            |j| j.id.clone(),
            move |j, _| {
                let live = live.clone();
                let id = j.with_untracked(|j| j.id.clone());
                row(
                    format!("worker:{id}"),
                    move || j.with(|j| j.mark().to_owned()),
                    move || j.with(|j| j.who().to_owned()),
                    move || j.with(|j| j.title.clone()),
                    move || j.with(|j| at(&j.moved_at)),
                    || false,
                    move || j.with_untracked(|j| if let Some(at) = j.terminal() { agents::open(&live, at) }),
                )
            },
        )))
    })
}

/// The jobs `bot` leads or does: its conversation shows each where it was
/// handed over.
pub fn led_by(live: &Live, bot: impl Fn() -> Option<String> + 'static) -> Memo<Vec<Job>> {
    let all = matters::jobs(live);
    computed(move || {
        let Some(bot) = bot() else { return Vec::new() };
        all.with(|all| all.iter().filter(|j| j.is_of(&bot)).cloned().collect())
    })
}

/// A job in the conversation it was handed over in: its name, how it is,
/// a press from its page.
pub fn in_talk(j: ReadSignal<Job>) -> impl IntoElement {
    let id = j.with_untracked(|j| j.id.clone());
    let press = id.clone();
    let ink = move || j.with(|j| match j.mark() {
        "done" => theme::now(theme::ADDED),
        "quiet" => theme::now(theme::WORKING),
        _ => theme::now(theme::DIM),
    });
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .min_h(px(44.0))
        .px(px(14.0))
        .py(px(8.0))
        .rounded(px(12.0))
        .bg(theme::POPOVER)
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .label(move || j.with(|j| format!("{}, {}", j.title, j.how())))
        .test_id(&format!("talk-job:{id}"))
        .on_press(move || nav::push(Route::Job(press.clone())))
        .child(text(move || j.with(|j| j.title.clone())).flex_1().text_size(theme::ROW).text_color(theme::FOREGROUND).number_of_lines(1))
        .child(ui::at_most(150.0, text(move || j.with(Job::how)).text_size(theme::FOOTNOTE).text_color(ink).number_of_lines(1)))
        .child(ui::glyph("chevron-right", 13.0, theme::DIM))
}

/// How many of the jobs `bot` leads or does are for the person to look at,
/// and how many are under way: under its name, over its conversation.
pub fn of_bot(live: &Live, bot: &str) -> Memo<Option<String>> {
    let (all, bot) = (matters::jobs(live), bot.to_owned());
    computed(move || {
        let count = |part| all.with(|all| all.iter().filter(|j| j.is_of(&bot) && j.part(0) == part).count());
        let said = [(count(Part::Look), t!("{} to look at", count(Part::Look))), (count(Part::Going), t!("{} under way", count(Part::Going)))];
        let said: Vec<String> = said.into_iter().filter(|(n, _)| *n > 0).map(|(_, s)| s).collect();
        (!said.is_empty()).then(|| said.join(" · "))
    })
}

/// A job to look at: its name, and what came of it.
pub fn look_card(j: ReadSignal<Job>) -> impl IntoElement {
    let id = j.with_untracked(|j| j.id.clone());
    let press = id.clone();
    card(
        view()
            .p(px(16.0))
            .gap(px(4.0))
            .child(matters::calls(t!("For you to look at"), move || j.with(|j| [j.who().to_owned(), at(&j.moved_at)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "))))
            .child(text(move || j.with(|j| j.title.clone())).text_size(theme::BODY).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(2))
            .child(text(move || j.with(|j| j.result.clone().unwrap_or_default())).text_size(theme::FOOTNOTE).text_color(theme::MUTED).number_of_lines(2)),
    )
    .active(|s| s.bg(theme::HOVER))
    .role(AccessibilityRole::Button)
    .test_id(&format!("job:{id}"))
    .on_press(move || nav::push(Route::Job(press.clone())))
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct Entry {
    at: String,
    what: String,
    said: Option<String>,
}

#[derive(Deserialize)]
struct Shown {
    log: Vec<Entry>,
}

/// A line of a job's log, in words; `part`: of a part's.
fn happened(e: &Entry, part: bool) -> String {
    let said = e.said.clone().unwrap_or_default();
    let what = match e.what.as_str() {
        "opened" if part => return t!("Made a part").into(),
        "gathered" => return t!("All its parts are over").into(),
        "told" => return said,
        "opened" => return t!("You handed it over").into(),
        "given" => return t!("Given to {}", said),
        "trouble" => return trouble(&said),
        "nudged" => return t!("Told that it stopped without handing in").into(),
        "said" => t!("How it goes"),
        "added" => t!("You added"),
        "handed in" => t!("Handed in"),
        "passed" => t!("Its check passed"),
        "failed" => t!("Its check failed"),
        "check" => t!("Another check"),
        "back" => t!("Sent back"),
        "done" => t!("Done"),
        "dropped" => t!("Called off"),
        other => other,
    };
    if said.is_empty() { what.into() } else { format!("{what}: {said}") }
}

/// The most of a picture that is fetched to be shown.
const PICTURE_MOST: usize = 6 << 20;

/// What kind of picture `file` is, by its name.
pub fn picture_of(file: &str) -> Option<&'static str> {
    match file.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

/// The picture at `file` on computer `on`, and how many times as wide as
/// high; None till it is here, `Some(None)` where it can't be shown.
fn loaded(live: Live, on: Option<String>, file: String) -> Signal<Option<Option<(String, f32)>>> {
    let shown = signal(None);
    let mime = picture_of(&file).unwrap_or_default();
    spawn(async move {
        let Ok(there) = live.there(on) else { return shown.set(Some(None)) };
        let most = PICTURE_MOST.to_string();
        let ran = off(async move { there.run(&["head", "-c", &most, &file], None, Duration::from_secs(30)).await }).await;
        let picture = ran.and_then(Result::ok).filter(|ran| ran.ok() && ran.stdout.len() < PICTURE_MOST).and_then(|ran| {
            let (w, h) = nsh_core::platform::clipboard::image_size(&ran.stdout).filter(|(w, h)| *w > 0 && *h > 0)?;
            Some((nsh_core::platform::clipboard::data_uri(mime, &ran.stdout), w as f32 / h as f32))
        });
        shown.set(Some(picture));
    });
    shown
}

/// The picture at `file` on the computer, as wide as there is room;
/// nothing till it is here, nor where it can't be shown.
fn picture(live: Live, file: String) -> impl IntoElement {
    let shown = loaded(live, None, file);
    dynamic(move || match shown.get().flatten() {
        Some((uri, wide)) => {
            let whole = Arc::new((uri.clone(), wide));
            view()
                .role(AccessibilityRole::Button)
                .label(t!("Enlarge the picture"))
                .test_id("job-picture")
                .active(|s| s.opacity(0.8))
                .on_press(move || nav::push(Route::Picture(whole.clone())))
                .child(image(uri).w_full().aspect_ratio(wide).max_h(px(420.0)).rounded(px(10.0)).object_fit(ResizeMode::Contain))
                .into_element()
        }
        None => view().into_element(),
    })
}

/// A picture by itself.
pub fn picture_page(picture: &(String, f32)) -> nsh_core::element::NavPage {
    ui::page("").child(whole(picture))
}

/// The picture file at `file` on computer `on`, by itself.
pub fn picture_file(live: Live, on: Option<String>, name: String, file: String) -> nsh_core::element::NavPage {
    let shown = loaded(live, on, file);
    ui::page(name).child(dynamic(move || match shown.get() {
        Some(Some(picture)) => whole(&picture).into_element(),
        Some(None) => text(t!("Cannot preview this file (binary, too large, or unreadable)")).p(px(32.0)).text_size(theme::CALLOUT).text_color(theme::MUTED).text_center().into_element(),
        None => view().into_element(),
    }))
}

/// A picture as wide or as high as the screen; two fingers make it larger.
fn whole(picture: &(String, f32)) -> impl IntoElement {
    let (uri, wide) = picture.clone();
    // Under the header.
    let room = || {
        let (all, edges) = (window(), safe_area());
        (all.width.0, (all.height.0 - edges.top.0 - edges.bottom.0 - 56.0).max(100.0))
    };
    let width = move || {
        let (w, h) = room();
        w.min(h * wide)
    };
    scroll()
        .flex_1()
        .zoom_range(1.0, 6.0)
        .center_content(true)
        .mb(move || safe_area().bottom)
        .test_id("picture")
        .child(view().min_h(move || px(room().1)).items_center().justify_center().child(image(uri).w(move || px(width())).h(move || px(width() / wide)).object_fit(ResizeMode::Contain)))
}

/// What a part's second line says; `all`, the parts beside it.
fn beside(j: &Job, all: &[Job]) -> String {
    let undone = |id: &&String| all.iter().find(|p| p.id == **id).filter(|p| p.state != "done" && p.state != "closed");
    let after: Vec<&str> = j.after.iter().filter_map(|id| undone(&id)).map(|p| p.title.as_str()).collect();
    let how = match j.column() {
        Column::NotBegun if !after.is_empty() => t!("After {}", after.join(t!(", "))),
        Column::Over => [j.how(), j.result.clone().unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
        _ => j.how(),
    };
    if j.column() == Column::Over || j.who().is_empty() { how } else { format!("{} · {how}", j.who()) }
}

/// The parts of job `id`, by where they are; how far it is, over them.
fn board(live: &Live, id: String) -> impl IntoElement {
    let jobs = matters::jobs(live);
    let parts = computed(move || {
        let mut parts: Vec<Job> = jobs.with(|all| all.iter().filter(|j| j.whole.as_deref() == Some(&id)).cloned().collect());
        parts.sort_by(|a, b| (a.id.len(), &a.id).cmp(&(b.id.len(), &b.id)));
        parts
    });
    let column = move |which: Column, title: &'static str| {
        let mine = computed(move || parts.with(|p| p.iter().filter(|j| j.column() == which).cloned().collect::<Vec<_>>()));
        when(move || mine.with(|m| !m.is_empty()), move || {
            view()
                .child(text(move || format!("{title} {}", mine.with(Vec::len))).px(px(24.0)).pt(px(14.0)).pb(px(6.0)).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::MUTED))
                .child(card(each(move || mine.get(), |j| j.id.clone(), move |j, n| {
                    let id = j.with_untracked(|j| j.id.clone());
                    row(
                        format!("part:{id}"),
                        move || j.with(|j| if j.column() == Column::NotBegun { "nothing".to_owned() } else { j.mark().to_owned() }),
                        move || j.with(|j| j.title.clone()),
                        move || parts.with(|p| j.with(|j| beside(j, p))),
                        move || j.with(|j| if j.column() == Column::NotBegun { String::new() } else { at(&j.moved_at) }),
                        move || n.get() > 0,
                        move || nav::push(Route::Job(id.clone())),
                    )
                })))
        })
    };
    when(move || parts.with(|p| !p.is_empty()), move || {
        let bar = each(
            move || parts.with(|p| p.iter().filter(|j| !matches!(j.state.as_str(), "dropped" | "expired")).cloned().collect::<Vec<_>>()),
            |j| j.id.clone(),
            |j, _| {
                let ink = move || {
                    j.with(|j| match j.column() {
                        _ if j.trouble.is_some() => theme::now(theme::WORKING),
                        Column::Over => theme::now(theme::ADDED),
                        Column::NotBegun => theme::now(theme::SELECTED),
                        _ => theme::now(theme::ACCENT),
                    })
                };
                view().flex_1().h(px(4.0)).rounded(px(2.0)).bg(ink)
            },
        );
        view()
            .pb(px(8.0))
            .test_id("board")
            .child(view().flex_row().gap(px(4.0)).px(px(24.0)).pt(px(14.0)).child(bar))
            .child(column(Column::Doing, t!("Being done")))
            .child(column(Column::Checked, t!("Being looked at")))
            .child(column(Column::NotBegun, t!("Not begun")))
            .child(column(Column::Over, t!("Finished")))
    })
}

/// One job, whole: what came of it first; what the person can do about it
/// is under it.
pub fn job_page(live: Live, id: String) -> nsh_core::element::NavPage {
    let jobs = matters::jobs(&live);
    let job = {
        let id = id.clone();
        computed(move || jobs.with(|all| all.iter().find(|j| j.id == id).cloned()))
    };
    let log = signal(Vec::<Entry>::new());
    // Read again as it changes.
    {
        let (live, id) = (live.clone(), id.clone());
        effect(move || {
            job.get();
            let (live, id) = (live.clone(), id.clone());
            spawn(async move {
                if let Ok(Ok(text)) = matters::yonder(&live, &format!("job show {id} --json")).await
                    && let Ok(shown) = serde_json::from_str::<Shown>(&text)
                {
                    log.set(shown.log);
                }
            });
        });
    }
    let (see, see_it, on_board, under) = (live.clone(), live.clone(), live.clone(), live);
    let told = signal(false);
    // Beside what it is: quieter.
    let line = |title: &'static str, inside: View| {
        view().flex_row().gap(px(12.0)).px(px(24.0)).py(px(8.0)).child(text(title).w(px(76.0)).pt(px(2.0)).text_size(theme::FOOTNOTE).text_color(theme::DIM)).child(inside.flex_1())
    };
    ui::page("")
        .header_right(dynamic(move || {
            let live = see.clone();
            match job.get().and_then(|j| j.target) {
                Some(target) => view()
                    .px(px(12.0))
                    .h(px(40.0))
                    .justify_center()
                    .role(AccessibilityRole::Button)
                    .label(t!("Open chat"))
                    .test_id("job-chat")
                    .on_press(move || match target.strip_prefix('@') {
                        Some(at) => agents::open(&live, at),
                        None => nav::to(Route::Bot(target.clone())),
                    })
                    .child(text(t!("Open chat")).text_size(theme::BODY).text_color(theme::ACCENT))
                    .into_element(),
                None => view().into_element(),
            }
        }))
        .child(view().flex_1().pb(ui::bottom_inset).child(scroll().flex_1().child(dynamic(move || {
            let Some(j) = job.get() else {
                return view().p(px(32.0)).child(small(t!("It is gone").into())).into_element();
            };
            let beside = jobs.with_untracked(|all| beside(&j, all));
            let whole = j.whole.as_ref().map(|w| (w.clone(), jobs.with_untracked(|all| all.iter().find(|j| j.id == *w).map(|j| j.title.clone())).unwrap_or_else(|| w.clone())));
            let how = if j.column() == Column::NotBegun && !j.after.is_empty() { beside } else { [j.who().to_owned(), j.how()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ") };
            let who = [how, at(&j.moved_at)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let check = match (&j.command, j.ended_by.as_deref()) {
                (None, _) => t!("No check"),
                (Some(_), _) if j.command_was.is_some() => t!("Its check was changed"),
                (Some(_), Some(_)) => t!("Its check passed"),
                _ => t!("Checked once handed in"),
            };
            // Sent back, what it handed in is no result any more.
            let result = j.result.clone().filter(|_| j.state != "open");
            view()
                .pb(px(16.0))
                .test_id(&format!("job-page:{}", j.id))
                .child(view().px(px(24.0)).pt(px(8.0)).gap(px(6.0)).child(text(j.title.clone()).text_size(theme::TITLE).font_weight(FontWeight::BOLD).text_color(theme::FOREGROUND).selectable(true)).child(small(who)))
                .children(result.map(|r| {
                    let file = j.file.clone();
                    let shown = file.clone().filter(|f| picture_of(f).is_some());
                    card(view().p(px(16.0)).gap(px(10.0)).child(body(r, theme::FOREGROUND)).children(shown.map(|f| picture(see_it.clone(), f))).children(file.map(|f| file_button(f, None, || {})))).mt(px(12.0)).mb(px(8.0))
                }))
                .child(board(&on_board, j.id.clone()))
                .children(whole.map(|(id, title)| {
                    line(t!("Part of"), view().child(text(title.clone()).text_size(theme::BODY).text_color(theme::ACCENT)))
                        .active(|s| s.bg(theme::HOVER))
                        .role(AccessibilityRole::Button)
                        .label(format!("{} {title}", t!("Part of")))
                        .test_id("job-whole")
                        .mt(px(8.0))
                        .on_press(move || nav::to(Route::Job(id.clone())))
                }))
                .child(line(t!("Your words"), view().child(body(j.said.clone(), theme::FOREGROUND))))
                .child(line(t!("Done when"), view().gap(px(4.0)).child(body(j.good.clone(), theme::FOREGROUND)).child(small(check.into())).children(j.command.clone().map(|c| text(c).text_size(theme::CAPTION).font_family(theme::MONO).text_color(theme::DIM).selectable(true)))))
                .child(when(move || log.with(|l| !l.is_empty()), {
                    let (back, part) = (j.back, j.whole.is_some());
                    move || {
                        let steps = move || if back > 0 { t!("Sent back {} times", back) } else { t!("{} steps", log.with(Vec::len)) };
                        let head = line(t!("What happened"), view().flex_row().items_center().child(text(steps).text_size(theme::FOOTNOTE).text_color(theme::MUTED).flex_1()).child(ui::chevron(move || told.get(), 14.0)))
                            .active(|s| s.bg(theme::HOVER))
                            .role(AccessibilityRole::Button)
                            .label(t!("What happened"))
                            .test_id("job-log")
                            .on_press(move || {
                                ui::smoothly();
                                told.update(|o| *o = !*o)
                            });
                        view().child(head).child(when(move || told.get(), move || {
                            view().px(px(24.0)).pt(px(4.0)).gap(px(8.0)).child(each(move || log.get(), |e| format!("{e:?}"), move |e, _| {
                                let e = e.get_untracked();
                                view().flex_row().gap(px(10.0)).child(small(happened(&e, part)).flex_1()).child(text(at(&e.at)).text_size(theme::CAPTION).text_color(theme::DIM))
                            }))
                        }))
                    }
                }))
                .into_element()
        })))
        .child(dynamic(move || match job.with(|j| j.as_ref().map(|j| (j.id.clone(), j.state.clone(), j.whole.is_some()))) {
            // What is wrong with a part done is said of the whole.
            Some((id, state, part)) if !(part && state == "done") => what_to_do(under.clone(), id, &state).into_element(),
            _ => view().into_element(),
        })))
}

/// Taken, or not right; not wanted any more, while somebody is at it.
fn what_to_do(live: Live, id: String, state: &str) -> View {
    let (all, world, whose) = (matters::going(), live.view, id.clone());
    let going = computed(move || all.with(|g| g.contains(&whose)));
    let off = move || going.get() || !world.with(|v| v.connected());
    let wrong = {
        let (live, id) = (live.clone(), id.clone());
        move || {
            let (live, id) = (live.clone(), id.clone());
            live.clone().outlive(async move {
                let who = matters::draft_key(&live, &id);
                let prompt = Prompt { title: t!("What is not right?").into(), placeholder: t!("In a line: it goes back with that").into(), value: crate::terminal::draft_of(&who), done: t!("Send"), masked: false, kept: Some(who) };
                if let Some(words) = live.words(prompt).await.filter(|w| !w.trim().is_empty()) {
                    matters::act(&live, &id, format!("job back {id} --owner -- {}", matters::quoted(&words)));
                }
            });
        }
    };
    let take = {
        let (live, id) = (live.clone(), id.clone());
        move || matters::act(&live, &id, format!("job ok {id} --owner"))
    };
    let drop = move || {
        let (live, id) = (live.clone(), id.clone());
        spawn(async move {
            if ui::confirm(t!("Call it off?"), t!("Whoever is at it stops; what is changed stays as it is."), t!("Call off")).await {
                matters::act(&live, &id, format!("job drop {id}"));
            }
        });
    };
    let bar = view().flex_row().gap(px(10.0)).px(theme::INSET).py(px(10.0)).opacity(move || if off() { 0.5_f32 } else { 1.0 });
    match state {
        "showing" => bar.child(ui::ghost_button(t!("Not right…"), wrong).h(px(48.0)).flex_1().disabled(off).test_id("job-back")).child(ui::button(t!("Take it"), take).flex_grow(2.0).basis(px(0.0)).disabled(off).bg(theme::ACCENT).test_id("job-ok")),
        "done" => bar.child(ui::ghost_button(t!("Not right…"), wrong).flex_1().disabled(off).test_id("job-back")),
        "open" => bar.child(ui::ghost_button(t!("Call it off"), drop).flex_1().disabled(off).test_id("job-drop")),
        _ => view(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(state: &str, by: Option<&str>) -> Job {
        Job { id: "J-0001".into(), title: "t".into(), state: state.into(), ended_by: by.map(str::to_owned), lead: Some("nova".into()), moved_at: "2026-01-05T09:00:00Z".into(), ..Job::default() }
    }

    #[test]
    fn a_job_is_where_the_person_has_to_do_with_it() {
        let now = ms_of("2026-01-06T08:00:00Z").unwrap();
        let later = ms_of("2026-01-06T10:00:00Z").unwrap();
        assert_eq!(job("open", None).part(now), Part::Going);
        assert_eq!(Job { needs_owner: true, ..job("open", None) }.part(now), Part::Stuck);
        assert_eq!(job("showing", None).part(now), Part::Look);
        assert_eq!((job("done", Some("check")).part(now), job("done", Some("check")).part(later)), (Part::Fresh, Part::Over));
        assert_eq!(job("done", Some("owner")).part(now), Part::Over);
        assert_eq!(job("dropped", None).part(now), Part::Over);
    }

    #[test]
    fn what_became_of_a_job_is_told_once_and_what_the_person_did_is_not() {
        let told = |was: Job, now: Job| now.moved(Some(&was));
        assert_eq!(job("open", None).moved(None), None);
        assert_eq!(told(job("open", None), job("looking", None)), None, "somebody sees to it");
        assert_eq!(told(job("looking", None), job("done", Some("lead"))), Some(Part::Fresh));
        assert_eq!(told(job("done", Some("lead")), job("done", Some("lead"))), None);
        assert_eq!(told(job("checking", None), job("showing", None)), Some(Part::Look));
        assert_eq!(told(job("showing", None), job("done", Some("owner"))), None);
        let stuck = Job { needs_owner: true, ..job("open", None) };
        assert_eq!(told(job("open", None), stuck.clone()), Some(Part::Stuck));
        assert_eq!(told(stuck.clone(), stuck), None);
    }

    /// A part is told of only when nobody else sees to it.
    #[test]
    fn a_part_is_told_of_with_its_whole() {
        let part = |j: Job| Job { whole: Some("J-0009".into()), ..j };
        let news = |now: Job| now.moved(Some(&part(job("open", None))));
        assert_eq!(news(part(job("done", Some("check")))), None);
        assert_eq!(news(part(Job { needs_owner: true, ..job("open", None) })), Some(Part::Stuck));
        assert!(part(job("open", None)).told_with_whole() && !job("open", None).told_with_whole());
        // Its lead's conversation tells of the whole, its doer's of the part.
        let j = Job { target: Some("ops".into()), ..part(job("open", None)) };
        assert_eq!((j.is_of("nova"), j.is_of("ops"), job("open", None).is_of("nova")), (false, true, true));
        let given = Job { doer: Some("ops".into()), ..j.clone() };
        let next = Job { who: Some("builder".into()), ..part(job("open", None)) };
        assert!(next.moves() && !Job { waits: true, ..next.clone() }.moves() && !Job { doer: Some("builder".into()), ..next }.moves());
        assert_eq!((j.column(), given.column(), part(job("looking", None)).column()), (Column::NotBegun, Column::Doing, Column::Checked));
    }
}
