//! What the person handed over (`docs/adr/0063`), as Yonder follows it:
//! its rows on the Tasks page ([`crate::matters`], which reads it), its
//! own page, and those at it on the home page and over the conversation
//! with the bot that leads it. Whether it is done is said by its check or
//! its lead; here the person looks, takes it, or says what is wrong.

use crate::i18n::t;
use crate::live::Live;
use crate::matters::{self, at, body, card, file_button, row, small};
use crate::nav::{self, Route};
use crate::reminders::ms_of;
use crate::ui::{self, Prompt};
use crate::{agents, theme};
use nsh_core::prelude::*;
use serde::Deserialize;
use std::collections::BTreeSet;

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
    pub moved_at: String,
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

    /// Its doer's terminal, unless that is a bot.
    fn terminal(&self) -> Option<&str> {
        self.target.as_deref()?.strip_prefix('@')
    }

    fn who(&self) -> &str {
        self.doer.as_deref().unwrap_or_default()
    }

    /// How it is, in a few words.
    pub fn how(&self) -> String {
        let lead = self.lead.as_deref().unwrap_or_default();
        match (self.state.as_str(), self.ended_by.as_deref()) {
            ("open", _) => match &self.trouble {
                Some(why) => trouble(why),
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
        Some(self.part(u64::MIN)).filter(|p| matches!(p, Part::Stuck | Part::Look | Part::Fresh))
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
        view().child(ui::card_heading(t!("At work on jobs"))).child(card(each(
            move || jobs.get(),
            |j| j.id.clone(),
            move |j, n| {
                let live = live.clone();
                let id = j.with_untracked(|j| j.id.clone());
                row(
                    format!("worker:{id}"),
                    move || j.with(|j| j.mark().to_owned()),
                    move || j.with(|j| j.who().to_owned()),
                    move || j.with(|j| j.title.clone()),
                    move || j.with(|j| at(&j.moved_at)),
                    move || n.get() > 0,
                    move || j.with_untracked(|j| if let Some(at) = j.terminal() { agents::open(&live, at) }),
                )
            },
        )))
    })
}

/// The jobs `bot` leads or does, not over yet, over its conversation.
pub fn of_bot(live: &Live, bot: &str) -> impl IntoElement {
    let (all, bot) = (matters::jobs(live), bot.to_owned());
    let mine = computed(move || all.with(|all| all.iter().filter(|j| [&j.lead, &j.target].iter().any(|b| b.as_deref() == Some(&bot)) && !matches!(j.part(0), Part::Over | Part::Fresh)).cloned().collect::<Vec<_>>()));
    when(move || mine.with(|m| !m.is_empty()), move || {
        scroll().horizontal().scrollbar(false).flex_grow(0.0).test_id("bot-jobs").child(view().flex_row().gap(px(8.0)).px(px(12.0)).pt(px(2.0)).pb(px(8.0)).child(each(
            move || mine.get(),
            |j| j.id.clone(),
            |j, _| {
                let id = j.with_untracked(|j| j.id.clone());
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(32.0))
                    .px(px(12.0))
                    .rounded(px(16.0))
                    .bg(theme::RAISED)
                    .border_1()
                    .border_color(theme::BORDER)
                    .active(|s| s.bg(theme::HOVER))
                    .role(AccessibilityRole::Button)
                    .label(move || j.with(|j| format!("{}, {}", j.title, j.how())))
                    .test_id(&format!("bot-job:{id}"))
                    .on_press(move || nav::push(Route::Job(id.clone())))
                    .child(ui::at_most(160.0, text(move || j.with(|j| j.title.clone())).text_size(theme::CALLOUT).text_color(theme::FOREGROUND).number_of_lines(1)))
                    .child(ui::at_most(140.0, text(move || j.with(Job::how)).text_size(theme::CALLOUT).text_color(theme::MUTED).number_of_lines(1)))
            },
        )))
    })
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

/// A line of a job's log, in words.
fn happened(e: &Entry) -> String {
    let said = e.said.clone().unwrap_or_default();
    let what = match e.what.as_str() {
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

/// One job, whole; what the person can do about it is under it.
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
    let (see, under) = (live.clone(), live);
    let section = |title: &'static str, inside: View| card(view().p(px(16.0)).gap(px(6.0)).child(text(title).text_size(theme::CAPTION).text_color(theme::DIM)).child(inside)).mt(px(10.0));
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
            let who = [j.who().to_owned(), j.how(), at(&j.moved_at)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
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
                .children(result.map(|r| section(t!("What came of it"), view().gap(px(10.0)).child(body(r, theme::FOREGROUND)).children(j.file.clone().map(|f| file_button(f, None, || {}))))))
                .child(section(t!("Done when"), view().gap(px(6.0)).child(body(j.good.clone(), theme::FOREGROUND)).child(small(check.into())).children(j.command.clone().map(|c| text(c).text_size(theme::CAPTION).font_family(theme::MONO).text_color(theme::DIM).selectable(true)))))
                .child(section(t!("Your words"), view().child(body(j.said.clone(), theme::FOREGROUND))))
                .child(when(move || log.with(|l| !l.is_empty()), move || {
                    section(t!("What happened"), view().gap(px(8.0)).child(each(move || log.get(), |e| format!("{e:?}"), |e, _| {
                        let e = e.get_untracked();
                        view().flex_row().gap(px(10.0)).child(small(happened(&e)).flex_1()).child(text(at(&e.at)).text_size(theme::CAPTION).text_color(theme::DIM))
                    })))
                }))
                .into_element()
        })))
        .child(dynamic(move || match job.with(|j| j.as_ref().map(|j| (j.id.clone(), j.state.clone()))) {
            Some((id, state)) => what_to_do(under.clone(), id, &state).into_element(),
            None => view().into_element(),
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
        "showing" => bar.child(ui::ghost_button(t!("Not right…"), wrong).h(px(48.0)).flex_1().disabled(off).test_id("job-back")).child(ui::button(t!("Take it"), take).flex_grow(2.0).basis(px(0.0)).disabled(off).test_id("job-ok")),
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
}
