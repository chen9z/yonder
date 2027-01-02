//! The bots: terminals Yonder started, known by their `yonder.bot` label
//! (`yonder bot exec` puts it on), so a new session, in a new terminal, is
//! still the bot. The home page lists first those running, those the
//! core has a template for (`yonder bot templates` writes one each) and
//! those seen running before (where each ran kept on the phone), the one
//! talked to first at the top; the app opens on it. A bot's page: the
//! agents working for it, the conversation with it (else its terminal);
//! not running, the button that starts it. What runs and the templates
//! are the core's; who is talked to first is Yonder's (ADR 0074); the rest
//! is the phone's own (ADR 0026).

use crate::i18n::t;
use crate::agents;
use crate::live::Live;
use crate::nav::{self, Route};
use crate::prefs::{Lead, Prefs};
use crate::{face, theme, ui};
use herdc_engine::{SpaceView, Template, View};
use herdc_model::programs;
use nsh_core::prelude::*;
use serde_json::{json, Value};

/// The label a bot's terminal has (`yonder bot exec` puts it on).
pub const LABEL: &str = "yonder.bot";

pub fn bot_of(t: &Value) -> Option<&str> {
    t["labels"][LABEL].as_str().filter(|b| !b.is_empty())
}

/// A terminal whose agent runs: not finished, nor back at its shell (an
/// agent saying how it is shows as itself: [`programs::of`]).
fn running(t: &Value) -> bool {
    t["state"] != "finished" && t["program"]["shell"] != true
}

/// The bots running on the computer, each once, by name.
pub fn bots(v: &View) -> Vec<String> {
    let mut out: Vec<String> = v.terminals.iter().filter(|t| running(t)).filter_map(|t| bot_of(t).map(str::to_owned)).collect();
    out.sort();
    out.dedup();
    out
}

/// The core's templates that start a bot: those `yonder bot templates`
/// writes, whose command ends `bot exec <its name>`.
fn templated(v: &View) -> impl Iterator<Item = &Template> {
    v.templates.iter().filter(|t| t.command.split_whitespace().rev().take(3).eq([t.name.as_str(), "exec", "bot"]))
}

/// Whether the core's template `name` starts a worker (`yonder bot
/// templates` writes `worker exec <its name>`): not a bot, though the
/// phone may have seen it run as one before it moved to workers/.
fn worker(v: &View, name: &str) -> bool {
    v.templates.iter().any(|t| t.name == name && t.command.split_whitespace().rev().take(3).eq([name, "exec", "worker"]))
}

/// `lead`, the bot talked to first, unless the core's templates say it is
/// a worker now; before they are known (none yet), it stands.
pub fn lead(v: &View, lead: Option<String>) -> Option<String> {
    lead.filter(|l| !worker(v, l))
}

/// The lead to let go, if the core's templates say it is a worker now.
fn moved(v: &View, lead: Option<&str>) -> Option<String> {
    lead.filter(|l| worker(v, l)).map(str::to_owned)
}

/// Once the core's templates say computer `id`'s lead is a worker (it
/// moved to workers/): it is no longer talked to first, and its page the
/// app opened on is closed. Nothing is let go before they are known.
pub fn let_go_of_workers(view: Signal<std::sync::Arc<View>>, prefs: Prefs, id: String) {
    effect(move || {
        let lead = prefs.lead(&id).map(|l| l.bot);
        let Some(gone) = view.with(|v| moved(v, lead.as_deref())) else { return };
        untracked(|| {
            prefs.choose_lead(&id, None);
            nav::routes().update(|r| r.0.retain(|at| *at != Route::Bot(gone.clone())));
        });
    });
}

/// How `bot` starts: its template's command, as `hc run` runs it (else
/// the one it last ran, unless it is a worker's now), in the space it
/// last ran in.
fn launch(v: &View, seen: &[Lead], bot: &str) -> Option<Lead> {
    let last = seen.iter().find(|b| b.bot == bot).filter(|_| !worker(v, bot));
    let command = templated(v)
        .find(|t| t.name == bot)
        .map(|t| vec!["sh".to_owned(), "-c".to_owned(), t.command.clone()])
        .or_else(|| last.map(|b| b.command.clone()))
        .filter(|c| !c.is_empty())?;
    Some(Lead { bot: bot.to_owned(), command, space: last.and_then(|b| b.space.clone()) })
}

/// A bot running: its terminal, how it is, how it was started.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub address: String,
    /// The terminal's status (`working`, `blocked`, `done`, `idle`).
    pub status: &'static str,
    /// Its harness's session reads as a conversation.
    pub talks: bool,
    /// Its command, without the shell a new tab puts around it.
    pub command: Vec<String>,
    /// The space it runs in.
    pub space: Option<String>,
    /// What runs in it, as the program table has it.
    pub program: Value,
    /// What it said last was looked at, here or on another device.
    pub seen: bool,
}

/// Whether the turn a terminal is done with was seen, as Herdr marks it.
pub(crate) fn seen(t: &Value) -> bool {
    let turn = t["turn"].as_u64().unwrap_or(0);
    t["labels"]["herdr.seen"].as_str().and_then(|s| s.parse::<u64>().ok()).is_some_and(|s| s >= turn)
}

/// Bot `bot`'s terminal, running; one that reads as a conversation first.
pub fn find(v: &View, bot: &str) -> Option<Found> {
    let theirs = || v.terminals.iter().filter(|t| running(t) && bot_of(t) == Some(bot));
    let t = theirs().find(|t| crate::chat::readable_record(t)).or_else(|| theirs().next())?;
    let argv: Vec<String> = t["argv"].as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    Some(Found {
        address: t["address"].as_str().unwrap_or_default().to_owned(),
        status: crate::agents::status_of(t).unwrap_or("idle"),
        talks: crate::chat::readable_record(t),
        command: programs::unwrapped(&argv).to_vec(),
        space: t["labels"]["herdr.space"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        program: t["program"].clone(),
        seen: seen(t),
    })
}

/// The bot this computer talks to first (followed): none while the
/// templates say it is a worker.
pub fn chosen(live: &Live) -> Memo<Option<String>> {
    let prefs = use_context::<Prefs>().expect("prefs");
    let (world, id) = (live.view, live.computer.id());
    computed(move || world.with(|v| lead(v, prefs.lead(&id).map(|l| l.bot))))
}

/// A bot as its row shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    /// Running, and how.
    pub found: Option<Found>,
}

/// The rows of the bots running, those with a template, `seen` (seen
/// running before) and `first` (talked to first), each once: it at the
/// top, the rest by name. One seen or first that is a worker now is not
/// a bot's row.
pub fn listed(v: &View, seen: &[String], first: Option<&str>) -> Vec<Row> {
    let defined = templated(v).map(|t| t.name.clone());
    let first = first.filter(|f| !worker(v, f));
    let seen = seen.iter().filter(|s| !worker(v, s)).cloned();
    let mut names: Vec<String> = bots(v).into_iter().chain(defined).chain(seen).chain(first.map(str::to_owned)).collect();
    names.sort();
    names.dedup();
    names.sort_by_key(|n| Some(n.as_str()) != first);
    names.into_iter().map(|name| Row { found: find(v, &name), name }).collect()
}

/// The bots seen running on computer `id` (followed), but those deleted
/// there since.
fn known(prefs: Prefs, id: &str) -> Vec<String> {
    prefs.bots(id).into_iter().map(|b| b.bot).filter(|b| !crate::matters::deleted(id, b)).collect()
}

/// The computer's bots, as the home page lists them (followed); how each
/// running is started is kept as it runs.
pub fn rows(live: &Live) -> Memo<Vec<Row>> {
    let prefs = use_context::<Prefs>().expect("prefs");
    let (world, id, first) = (live.view, live.computer.id(), chosen(live));
    let rows = {
        let id = id.clone();
        computed(move || {
            let seen = known(prefs, &id);
            let first = first.get();
            let rows = world.with(|v| listed(v, &seen, first.as_deref()));
            by_recent(rows, first.as_deref(), |bot| crate::lasts::last(&id, bot).map_or(0, |l| l.at))
        })
    };
    effect(move || {
        let mut names: Vec<String> = rows.with(|r| r.iter().map(|r| r.name.clone()).collect());
        names.sort();
        prefs.give_faces(&id, &names);
        for r in rows.get() {
            if let Some(f) = r.found.filter(|f| !f.command.is_empty()) {
                prefs.saw_bot(&id, &r.name, f.command, f.space);
            }
        }
    });
    rows
}

/// `rows`: `first` (talked to first) at the top, then what said something
/// last (`at`: when, 0 not known); the rest after, as they were.
pub fn by_recent(mut rows: Vec<Row>, first: Option<&str>, at: impl Fn(&str) -> u64) -> Vec<Row> {
    rows.sort_by_cached_key(|r| (Some(r.name.as_str()) != first, std::cmp::Reverse(at(&r.name))));
    rows
}

/// The bots on the home page: a row for each, a tap from its page.
pub fn bots_card(live: Live, rows: Memo<Vec<Row>>) -> impl IntoElement {
    let computer = live.computer.id();
    let asking = crate::matters::asking(&live);
    view().mt(px(4.0)).mx(theme::INSET).rounded(theme::CARD_RADIUS).overflow_hidden().child(each(move || rows.get(), |r| r.name.clone(), move |r, _| row(computer.clone(), r, asking)))
}

/// The words for how a bot is.
pub(crate) fn word(status: Option<&str>) -> &'static str {
    match status {
        None => t!("Not running"),
        Some("working") => t!("Working"),
        Some("blocked") => t!("Needs you"),
        Some("error") => t!("Stopped at an error"),
        Some("done") => t!("Done"),
        Some(_) => t!("Idle"),
    }
}

fn said(found: Option<&Found>) -> String {
    word(found.map(|f| f.status)).into()
}

/// A bot's face with what runs it on its corner.
fn portrait(computer: String, bot: String, found: Memo<Option<Found>>, size: f32) -> nsh_core::element::View {
    let prefs = use_context::<Prefs>().expect("prefs");
    let program = computed(move || found.with(|f| f.as_ref().map(|f| f.program.clone()).filter(|p| p["icon"].is_string())));
    face::face(move || prefs.face(&computer, &bot), move || found.with(|f| f.as_ref().map(|f| f.status)), size).child(when(move || program.with(Option::is_some), move || {
        view()
            .absolute()
            .right(px(-5.0))
            .bottom(px(-4.0))
            .w(px(22.0))
            .h(px(22.0))
            .rounded(px(11.0))
            .items_center()
            .justify_center()
            .bg(theme::RAISED)
            .border_2()
            .border_color(theme::POPOVER)
            .child(ui::program_icon(move || program.get().unwrap_or_default(), 13.0))
    }))
}

/// A bot's row: its face, its name, when it last said something and what
/// (how it is, while it works or needs you, or nothing was said); that it
/// asks for the person's word, instead of when; what came since it was
/// last seen stands out. A tap opens its page, a long
/// press offers another face.
fn row(computer: String, r: ReadSignal<Row>, asking: Memo<std::collections::BTreeSet<String>>) -> impl IntoElement {
    let name = move || r.with(|r| r.name.clone());
    let status = move || r.with(|r| said(r.found.as_ref()));
    let found = computed(move || r.with(|r| r.found.clone()));
    let last = {
        let computer = computer.clone();
        computed(move || crate::lasts::last(&computer, &name()))
    };
    let unread = {
        let computer = computer.clone();
        computed(move || !found.with(|f| f.as_ref().is_some_and(|f| f.seen)) && crate::lasts::unread(&computer, &name()))
    };
    let how = computed(move || found.with(|f| f.as_ref().map(|f| f.status)));
    let busy = computed(move || matches!(how.get(), Some("working" | "blocked" | "error")));
    let second = move || match last.get() {
        Some(l) if !busy.get() => crate::lasts::preview(&l),
        _ => status(),
    };
    let ink = move || match how.get() {
        Some(word @ ("working" | "blocked" | "error")) => theme::status(word),
        _ if unread.get() => theme::FOREGROUND,
        _ => theme::MUTED,
    };
    let time = move || last.get().filter(|l| l.at > 0).map(|l| crate::chat::time_of(l.at)).unwrap_or_default();
    let bot = r.with_untracked(|r| r.name.clone());
    let asks = computed(move || r.with(|r| asking.with(|a| a.contains(&r.name))));
    let (whose, held) = (computer.clone(), bot.clone());
    view()
        .flex_row()
        .items_center()
        .gap(px(16.0))
        .px(px(16.0))
        .min_h(px(72.0))
        .py(px(10.0))
        .map(ui::lit)
        .role(AccessibilityRole::Button)
        .label(move || format!("{}, {}", name(), status()))
        .test_id(&format!("bot:{bot}"))
        .on_press(move || nav::push(Route::Bot(r.with_untracked(|r| r.name.clone()))))
        .on_long_press(move || {
            ui::felt(ui::Felt::Held);
            face::choose(&whose, &held);
        })
        .child(portrait(computer, bot.clone(), found, 46.0))
        .child(
            view()
                .flex_1()
                .gap(px(3.0))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(text(name).flex_1().text_size(theme::BODY).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1))
                        .child(when(move || asks.get(), {
                            let bot = bot.clone();
                            move || text(t!("Needs your word")).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::WORKING).test_id(&format!("asks:{bot}"))
                        })
                        .otherwise({
                            let bot = bot.clone();
                            move || text(time).text_size(theme::CAPTION).text_color(move || if unread.get() { theme::now(theme::ACCENT) } else { theme::now(theme::DIM) }).test_id(&format!("bot-when:{bot}"))
                        })),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            text(second)
                                .flex_1()
                                .text_size(theme::FOOTNOTE)
                                .line_height(px(18.0))
                                .text_color(move || theme::now(ink()))
                                .number_of_lines(2)
                                .test_id(&format!("bot-last:{bot}")),
                        )
                        // One mark: at work or needing you, else unread.
                        .child(when(move || unread.get() && !busy.get(), {
                            let bot = bot.clone();
                            move || view().w(px(8.0)).h(px(8.0)).rounded(px(4.0)).bg(theme::ACCENT).role(AccessibilityRole::Text).label(t!("Unread")).test_id(&format!("unread:{bot}"))
                        }))
                        .child(when(move || busy.get() || how.get() == Some("done") && !unread.get(), move || ui::status_mark(move || how.get(), || true))),
                ),
        )
}

/// Bot `bot`'s page: the agents working for it, the conversation (or its
/// terminal) and a field to write to it; not running, the button that
/// starts it as it last ran, and one that forgets it.
pub fn bot_page(live: Live, bot: String, on_top: Memo<bool>) -> nsh_core::element::NavPage {
    let world = live.view;
    let found = {
        let bot = bot.clone();
        computed(move || world.with(|v| find(v, &bot)))
    };
    // Made again only when it starts or stops.
    let page = computed(move || found.with(|f| f.as_ref().map(|f| f.address.clone())));
    // Turned only when its session can be read.
    let turns = computed(move || found.with(|f| f.as_ref().is_some_and(|f| f.talks)));
    let talks = computed(move || turns.get() && page.with(|a| a.as_deref().is_none_or(crate::chat::talking)));
    let name = bot.clone();
    ui::page(bot.clone()).map(|p| if nav::first() { crate::home::with_menu(p) } else { p }).header_title(switcher(live.clone(), bot.clone())).header_right(dynamic(move || match page.get().filter(|_| turns.get()) {
        Some(address) => crate::chat::turn_button(address).into_element(),
        None => view().into_element(),
    })).child(view().flex_1().pb(ui::bottom_inset).child(dynamic(move || match page.get() {
        Some(address) => view().flex_1().child(team(live.clone(), address.clone())).child(crate::chat::talk_or_terminal(live.clone(), address, name.clone(), talks, on_top)).into_element(),
        None => asleep(live.clone(), name.clone()).into_element(),
    })))
}

/// A bot's page's title: its name, how it is, a press from the others (a dot while
/// one of them is done or needs you).
fn switcher(live: Live, bot: String) -> impl IntoElement {
    let prefs = use_context::<Prefs>().expect("prefs");
    let (world, id, first) = (live.view, live.computer.id(), chosen(&live));
    let all = computed(move || {
        let seen = known(prefs, &id);
        world.with(|v| listed(v, &seen, first.get().as_deref()))
    });
    let calls = {
        let bot = bot.clone();
        computed(move || all.with(|rows| calling(rows, &bot)))
    };
    let (name, label) = (bot.clone(), t!("{}, switch bot", bot.clone()));
    let computer = live.computer.id();
    let how = {
        let bot = bot.clone();
        computed(move || all.with(|rows| rows.iter().find(|r| r.name == bot).and_then(|r| r.found.as_ref()).map(|f| f.status)))
    };
    let mine = {
        let (computer, bot) = (computer.clone(), bot.clone());
        face::face(move || prefs.face(&computer, &bot), move || how.get(), 26.0)
    };
    let held = {
        let bot = bot.clone();
        computed(move || all.with(|rows| rows.iter().find(|r| r.name == bot).and_then(|r| r.found.as_ref()).map(|f| f.address.clone())).and_then(|a| crate::chat::tokens_held(&a)))
    };
    // Pulled aside, it follows some of the way; far enough, the next bot
    // running (to the left), or the one before.
    let pulled = signal(0.0f32);
    let other = {
        let bot = bot.clone();
        move |by: f32| all.with_untracked(|rows| beside(rows, &bot, by < 0.0))
    };
    let turned = other.clone();
    // Inside what is pressed, not it: on Android a pan ends the presses
    // around it, not its own.
    let title = view()
        .translate_x(move || px(pulled.get()))
        .claim_touches(TouchClaim::on_pan(PanActivation::horizontal(px(12.0), px(12.0))))
        .on_responder_move(move |e: &ResponderEvent| {
            let by = e.gesture.delta.x.0;
            // None beside it: it barely gives.
            pulled.set((by * if other(by).is_some() { 0.5 } else { 0.1 }).clamp(-60.0, 60.0));
        })
        .on_responder_terminate(move |_: &ResponderEvent| pulled.set(0.0))
        .on_responder_release(move |e: &ResponderEvent| {
            let by = e.gesture.delta.x.0;
            pulled.set(0.0);
            if by.abs() >= TURNS && let Some(other) = turned(by) {
                ui::felt(ui::Felt::Turned);
                nav::replace(Route::Bot(other));
            }
        })
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(40.0))
        .px(px(6.0))
        .test_id("bot-title")
        .child(mine)
        .child(
            view()
                .child(ui::at_most(150.0, text(name).text_size(theme::BODY).line_height(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1)))
                .child(view().test_id("bot-how").child(text(move || [Some(word(how.get()).to_owned()), held.get()].into_iter().flatten().collect::<Vec<_>>().join(" · ")).text_size(theme::SMALL).line_height(px(14.0)).text_color(theme::MUTED).number_of_lines(1))),
        )
        .child(ui::glyph("chevron-down", 14.0, theme::DIM))
        .child(when(move || calls.get().is_some(), move || ui::dot(move || calls.get())));
    view()
        .rounded(px(8.0))
        .map(ui::lit)
        .role(AccessibilityRole::Button)
        .label(label)
        .test_id("bot-switch")
        .on_press(move || switch(prefs, computer.clone(), all.get_untracked(), bot.clone()))
        .child(title)
}

/// The title pulled this far is another bot's page.
const TURNS: f32 = 48.0;

/// The bot running after `bot` among `rows` (before it, if not `next`),
/// around from the last to the first; None, no other runs.
fn beside(rows: &[Row], bot: &str, next: bool) -> Option<String> {
    let at = rows.iter().position(|r| r.name == bot)?;
    let n = rows.len();
    (1..n).map(|i| &rows[(at + if next { i } else { n - i }) % n]).find(|r| r.found.is_some()).map(|r| r.name.clone())
}

/// What the bots other than `bot` ask of the person: the most pressing
/// of needing them and being done, if any is.
fn calling(rows: &[Row], bot: &str) -> Option<&'static str> {
    let of = |s: &str| rows.iter().any(|r| r.name != bot && r.found.as_ref().is_some_and(|f| f.status == s));
    if of("blocked") || of("error") {
        Some("blocked")
    } else if of("done") {
        Some("done")
    } else {
        None
    }
}

/// The bots to choose from, each with how it is, another chosen being the
/// page instead of `bot`'s; and another face for it.
fn switch(prefs: Prefs, computer: String, rows: Vec<Row>, bot: String) {
    spawn(async move {
        use crate::pick::{self, Icon, Item, Section};
        let items = rows
            .into_iter()
            .map(|r| {
                let status = r.found.as_ref().map(|f| f.status);
                let icon = Icon::Bot(untracked(|| prefs.face(&computer, &r.name)), status);
                Item { status, ..Item::new(format!("bot:{}", r.name), r.name.clone(), icon).checked(r.name == bot) }
            })
            .collect();
        let own = vec![Item::glyph("change", t!("Change what it is"), "settings"), Item::glyph("face", t!("Change how it looks"), "pencil")];
        let picked = pick::menu(t!("Bots"), vec![Section { title: None, items }, Section { title: None, items: own }]).await;
        match picked.as_deref() {
            Some("face") => return face::choose(&computer, &bot),
            Some("change") => return nav::push(Route::Change { id: bot.clone(), title: bot }),
            _ => {}
        }
        if let Some(other) = picked.as_deref().and_then(|p| p.strip_prefix("bot:")).filter(|p| *p != bot) {
            nav::replace(Route::Bot(other.to_owned()));
        }
    });
}

/// A bot not running: started from here, else once on the computer
/// first; one without a template forgotten (one with comes back).
pub(crate) fn asleep(live: Live, bot: String) -> impl IntoElement {
    let prefs = use_context::<Prefs>().expect("prefs");
    let id = live.computer.id();
    let seen = untracked(|| prefs.bots(&id));
    let (startable, defined) = live.view.with_untracked(|v| (launch(v, &seen, &bot).is_some(), templated(v).any(|t| t.name == bot)));
    let said = if startable {
        t!("Started, it is a new session in the space it last ran in (else the one named after it); its SOUL.md and MEMORY.md go with it.").to_owned()
    } else {
        t!("Start it once on the computer (in Herdr, its space's +); after that it starts from here too.").to_owned()
    };
    let act = startable.then(|| {
        let (live, bot) = (live.clone(), bot.clone());
        ui::button(t!("Start {}", bot.clone()), move || start(&live, &bot)).test_id("bot-start")
    });
    let mine = {
        let (id, bot) = (id.clone(), bot.clone());
        face::face(move || prefs.face(&id, &bot), || None, 72.0)
    };
    let forget = (!defined).then(|| {
        let (bot, label) = (bot.clone(), t!("Forget {}", bot.clone()));
        view()
            .px(px(12.0))
            .h(px(40.0))
            .justify_center()
            .role(AccessibilityRole::Button)
            .test_id("bot-forget")
            .on_press(move || {
                prefs.forget_bot(&id, &bot);
                nav::back();
            })
            .child(text(label).text_size(theme::BODY).text_color(theme::MUTED))
    });
    view()
        .flex_1()
        .items_center()
        .justify_center()
        .px(px(32.0))
        .gap(px(12.0))
        .test_id("bot-asleep")
        .child(mine)
        .child(text(t!("{} isn't running", bot)).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).text_center())
        .child(text(said).text_size(theme::CALLOUT).line_height(px(20.0)).text_color(theme::MUTED).text_center())
        .children(act.map(|a| view().pt(px(8.0)).child(a)))
        .children(forget)
}

/// Starts `bot` ([`launch`]): a new tab running its command, in the
/// space it ran in; in none (`hc run`) or that space closed, in the space
/// named after it, made if there's none.
fn start(live: &Live, bot: &str) {
    let prefs = use_context::<Prefs>().expect("prefs");
    let seen = prefs.bots(&live.computer.id());
    let Some((name, args)) = live.view.with_untracked(|v| launch(v, &seen, bot).map(|l| start_command(&v.spaces, &l))) else { return };
    live.run(name, args);
}

/// The engine command that starts `seen` (see [`start`]).
fn start_command(spaces: &[SpaceView], seen: &Lead) -> (&'static str, Value) {
    let bot = &seen.bot;
    match space_for(spaces, seen.space.as_deref(), bot) {
        Some(space) => ("tab.new", json!({ "name": bot, "space": space, "argv": seen.command })),
        // On this machine (""), not the shown space's: bots run here (ADR 0023).
        None => ("space.new", json!({ "name": bot, "tab": bot, "argv": seen.command, "machine": "" })),
    }
}

/// The space a bot starts in: `last`, still open; else the one on this
/// computer named after it; None: a new one.
fn space_for(spaces: &[SpaceView], last: Option<&str>, bot: &str) -> Option<String> {
    let open = |id: &str| spaces.iter().any(|s| s.id == id);
    last.filter(|id| open(id)).map(str::to_owned).or_else(|| spaces.iter().find(|s| s.named && s.name == bot && s.machine.is_none()).map(|s| s.id.clone()))
}

/// Settings' choice of the bot this computer talks to first: those
/// running or seen running, the one chosen, or none; kept by Yonder on
/// the computer, for every device.
pub fn pick(live: &Live) {
    let prefs = use_context::<Prefs>().expect("prefs");
    let live = live.clone();
    spawn(async move {
        use crate::pick::{self, Icon, Item};
        let id = live.computer.id();
        let now = live.view.with_untracked(|v| lead(v, untracked(|| prefs.lead(&id)).map(|l| l.bot)));
        let seen = untracked(|| known(prefs, &id));
        let bots: Vec<String> = live.view.with_untracked(|v| listed(v, &seen, now.as_deref())).into_iter().map(|r| r.name).collect();
        let mut items = vec![Item::new("none", t!("None"), Icon::None).checked(now.is_none())];
        items.extend(bots.iter().map(|b| Item::new(format!("bot:{b}"), b.clone(), Icon::Bot(untracked(|| prefs.face(&id, b)), Some("idle"))).checked(now.as_ref() == Some(b))));
        let Some(picked) = pick::one(t!("Talk to first"), items).await else { return };
        let bot = picked.strip_prefix("bot:").map(str::to_owned);
        // Without Yonder there, it is this device's alone.
        if live.view.with_untracked(|v| crate::reminders::yonder_any(&v.templates).is_none()) {
            return prefs.choose_lead(&id, bot);
        }
        live.clone().outlive(async move {
            if let Err(why) = crate::matters::choose_lead(&live, bot.as_deref().unwrap_or_default()).await {
                live.say(herdc_engine::Note::info(t!("Not saved: {}", why), ""));
            }
        });
    });
}

/// The agents working for it (those it started, theirs too), each a tap
/// from its terminal; nothing while there are none.
pub(crate) fn team(live: Live, address: String) -> impl IntoElement {
    let world = live.view;
    let subs = computed(move || world.with(|v| agents::listed_subs(&v.terminals, &v.agents, &address)));
    when(move || subs.with(|s| !s.is_empty()), move || {
        let live = live.clone();
        scroll()
            .horizontal()
            .scrollbar(false)
            .flex_grow(0.0)
            .child(
                view().flex_row().gap(px(8.0)).px(px(12.0)).pt(px(2.0)).pb(px(8.0)).child(each(
                    move || subs.get(),
                    |s| s.address.clone(),
                    move |s, _| member(live.clone(), s),
                )),
            )
    })
}

/// One agent working for it: what runs, its name, how it is; a tap opens
/// it as the Agents list does.
fn member(live: Live, s: ReadSignal<agents::Sub>) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(32.0))
        .pl(px(10.0))
        .pr(px(8.0))
        .rounded(px(16.0))
        .bg(theme::RAISED)
        .border_1()
        .border_color(theme::BORDER)
        .active(|st| st.scale(ui::PRESSED))
        .transition()
        .duration(ui::QUICK)
        .role(AccessibilityRole::Button)
        .label(move || s.with(|s| t!("{}, sub-agent", s.name)))
        .on_press(move || {
            agents::open(&live, &s.with_untracked(|s| s.address.clone()));
        })
        .child(ui::program_icon(move || s.with(|s| s.program.clone()), 14.0))
        .child(ui::at_most(140.0, text(move || s.with(|s| s.name.clone())).text_size(theme::CALLOUT).text_color(theme::FOREGROUND).number_of_lines(1)))
        .child(ui::status_mark(move || s.with(|s| s.status), || true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the engine has it: `program` from its report, else what runs.
    fn terminal(address: &str, bot: &str, state: &str, foreground: &str, app: &str) -> Value {
        json!({
            "address": address, "state": state, "status": "blocked",
            "labels": { "yonder.bot": bot, "herdr.space": "sp1" },
            "program": programs::of(Some(app), &[foreground.to_owned()]),
            "report": { "app": app },
            "argv": ["/bin/zsh", "-lic", "\"$@\"; exec \"$0\" -li", "/bin/zsh", "/tmp/example/yonder", "bot", "exec", bot],
        })
    }

    #[test]
    fn a_bot_is_found_by_its_label_running_and_talking_first() {
        let mut v = View {
            terminals: vec![
                terminal("t1", "nova", "finished", "pi", "pi"),
                terminal("t2", "nova", "live", "zsh", ""),
                terminal("t3", "ops", "live", "codex", "codex"),
            ],
            ..View::default()
        };
        // Finished, or back at its shell: not running.
        assert_eq!(find(&v, "nova"), None);
        assert_eq!(bots(&v), ["ops"]);
        v.terminals.push(terminal("t4", "nova", "live", "node", "unknown"));
        v.terminals.push(terminal("t5", "nova", "live", "node", "pi"));
        let f = find(&v, "nova").unwrap();
        assert_eq!((f.address.as_str(), f.status, f.talks), ("t5", "blocked", true));
        assert_eq!(f.command, ["/tmp/example/yonder", "bot", "exec", "nova"]);
        assert_eq!(f.space.as_deref(), Some("sp1"));
        assert_eq!(bots(&v), ["nova", "ops"]);
    }

    #[test]
    fn what_said_something_last_comes_first_the_rest_as_they_were() {
        let rows = |names: &[&str]| names.iter().map(|n| Row { name: (*n).into(), found: None }).collect::<Vec<_>>();
        let names = |rows: Vec<Row>| rows.into_iter().map(|r| r.name).collect::<Vec<_>>();
        let at = |bot: &str| match bot { "ops" => 300, "nova" => 100, _ => 0 };
        let all = ["trainer", "scout", "nova", "ops", "zed"];
        assert_eq!(names(by_recent(rows(&all), None, at)), ["ops", "nova", "trainer", "scout", "zed"]);
        // The one talked to first stays at the top, whoever spoke last.
        assert_eq!(names(by_recent(rows(&all), Some("nova"), at)), ["nova", "ops", "trainer", "scout", "zed"]);
        assert_eq!(names(by_recent(rows(&all), Some("zed"), at)), ["zed", "ops", "nova", "trainer", "scout"]);
    }

    #[test]
    fn another_bot_needing_you_comes_before_one_done_and_the_bot_itself_not_at_all() {
        let mut v = View { terminals: vec![terminal("t1", "nova", "live", "pi", "pi"), terminal("t2", "ops", "live", "codex", "codex")], ..View::default() };
        v.terminals[0]["status"] = "done".into();
        v.terminals[1]["status"] = "idle".into();
        let rows = |v: &View| listed(v, &["trainer".to_owned()], None);
        assert_eq!(calling(&rows(&v), "ops"), Some("done"));
        assert_eq!(calling(&rows(&v), "nova"), None);
        v.terminals[1]["status"] = "blocked".into();
        assert_eq!(calling(&rows(&v), "trainer"), Some("blocked"));
        assert_eq!(calling(&rows(&v), "ops"), Some("done"));
    }

    #[test]
    fn the_title_pulled_is_the_next_bot_running_around_the_list() {
        let v = View { terminals: vec![terminal("t1", "nova", "live", "pi", "pi"), terminal("t2", "ops", "live", "codex", "codex"), terminal("t3", "zed", "live", "pi", "pi")], ..View::default() };
        // scout isn't running: passed over.
        let rows = listed(&v, &["scout".to_owned()], None);
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["nova", "ops", "scout", "zed"]);
        let beside = |bot, next| super::beside(&rows, bot, next);
        assert_eq!((beside("ops", true).as_deref(), beside("ops", false).as_deref()), (Some("zed"), Some("nova")));
        assert_eq!((beside("zed", true).as_deref(), beside("nova", false).as_deref()), (Some("nova"), Some("zed")));
        assert_eq!(super::beside(&rows[..1], "nova", true), None);
    }

    #[test]
    fn the_one_talked_to_first_is_listed_first_then_the_rest_by_name() {
        let v = View { terminals: vec![terminal("t1", "ops", "live", "codex", "codex"), terminal("t2", "nova", "live", "pi", "pi")], ..View::default() };
        let names = |rows: Vec<Row>| rows.into_iter().map(|r| (r.name, r.found.is_some())).collect::<Vec<_>>();
        // Seen before and not running: listed, not running; each once.
        let seen = ["trainer".to_owned(), "ops".to_owned()];
        assert_eq!(names(listed(&v, &seen, Some("trainer"))), [("trainer".into(), false), ("nova".into(), true), ("ops".into(), true)]);
        assert_eq!(names(listed(&v, &[], None)), [("nova".into(), true), ("ops".into(), true)]);
        assert!(listed(&View::default(), &[], None).is_empty());
    }

    #[test]
    fn a_bot_with_a_template_is_listed_and_started_from_it() {
        let template = |name: &str, command: &str| Template { name: name.into(), description: String::new(), command: command.into() };
        let v = View {
            templates: vec![template("trainer", "exec '/tmp/example/yonder' bot exec trainer"), template("scout", "pi"), template("ops", "exec /tmp/example/yonder bot exec nova")],
            ..View::default()
        };
        // The owner's own templates, or one for another bot: not bots.
        let names: Vec<_> = listed(&v, &[], None).into_iter().map(|r| (r.name, r.found.is_some())).collect();
        assert_eq!(names, [("trainer".into(), false)]);
        // Its template's command, in the space it last ran in.
        let seen = [Lead { bot: "trainer".into(), command: vec!["/tmp/example/old".into()], space: Some("sp1".into()) }];
        let sh = |c: &str| vec!["sh".to_owned(), "-c".to_owned(), c.to_owned()];
        assert_eq!(launch(&v, &seen, "trainer"), Some(Lead { bot: "trainer".into(), command: sh("exec '/tmp/example/yonder' bot exec trainer"), space: Some("sp1".into()) }));
        assert_eq!(launch(&v, &[], "trainer").map(|l| l.space), Some(None));
        // Without one: as it last ran; never seen either, not from here.
        let ops = [Lead { bot: "ops".into(), command: vec!["/tmp/example/yonder".into()], space: None }];
        assert_eq!(launch(&v, &ops, "ops").map(|l| l.command), Some(vec!["/tmp/example/yonder".to_owned()]));
        assert_eq!(launch(&v, &[], "ops"), None);
    }

    /// A bot moved to workers/ (its template now `worker exec`) is no
    /// longer a row, seen before or talked to first, nor started as it last
    /// ran; one still running as a bot is.
    #[test]
    fn a_bot_moved_to_workers_is_no_row() {
        let template = |name: &str, command: &str| Template { name: name.into(), description: String::new(), command: command.into() };
        let mut v = View {
            templates: vec![template("nova", "exec '/tmp/example/yonder' bot exec nova"), template("ops", "exec '/tmp/example/yonder' worker exec ops")],
            ..View::default()
        };
        let names = |rows: Vec<Row>| rows.into_iter().map(|r| r.name).collect::<Vec<_>>();
        let seen = ["ops".to_owned(), "trainer".to_owned()];
        assert_eq!(names(listed(&v, &seen, Some("ops"))), ["nova", "trainer"]);
        let old = [Lead { bot: "ops".into(), command: vec!["/tmp/example/yonder".into(), "bot".into(), "exec".into(), "ops".into()], space: Some("sp1".into()) }];
        assert_eq!(launch(&v, &old, "ops"), None);
        v.terminals.push(terminal("t1", "ops", "live", "pi", "pi"));
        assert_eq!(names(listed(&v, &seen, None)), ["nova", "ops", "trainer"]);
    }

    /// A lead moved to workers/ is talked to first no longer, once the
    /// templates say so; before they are known, and while its template
    /// starts a bot, it stands.
    #[test]
    fn a_lead_moved_to_workers_is_let_go_once_known() {
        let template = |name: &str, command: &str| Template { name: name.into(), description: String::new(), command: command.into() };
        let mut v = View::default();
        assert_eq!((lead(&v, Some("ops".into())), moved(&v, Some("ops"))), (Some("ops".into()), None));
        v.templates = vec![template("nova", "exec '/tmp/example/yonder' bot exec nova")];
        assert_eq!((lead(&v, Some("ops".into())), moved(&v, Some("ops"))), (Some("ops".into()), None));
        assert_eq!((lead(&v, Some("nova".into())), moved(&v, Some("nova"))), (Some("nova".into()), None));
        v.templates.push(template("ops", "exec '/tmp/example/yonder' worker exec ops"));
        assert_eq!((lead(&v, Some("ops".into())), moved(&v, Some("ops"))), (None, Some("ops".into())));
        assert_eq!((lead(&v, Some("nova".into())), moved(&v, Some("nova"))), (Some("nova".into()), None));
        assert_eq!((lead(&v, None), moved(&v, None)), (None, None));
    }

    #[test]
    fn it_starts_where_it_ran_else_in_the_space_named_after_it() {
        let space = |id: &str, name: &str, named: bool, machine: Option<&str>| -> SpaceView {
            serde_json::from_value(json!({ "id": id, "index": 1, "name": name, "named": named, "folder": "/tmp/example", "machine": machine,
                "branch": null, "active": false, "status": null, "tabs": [] })).unwrap()
        };
        let spaces = [space("sp1", "work", true, None), space("sp2", "nova", true, Some("gpu-box")), space("sp3", "nova", false, None), space("sp4", "nova", true, None)];
        assert_eq!(space_for(&spaces, Some("sp1"), "nova").as_deref(), Some("sp1"));
        // Its space closed, or it ran in none: the one named after it, here.
        assert_eq!(space_for(&spaces, Some("sp9"), "nova").as_deref(), Some("sp4"));
        assert_eq!(space_for(&spaces, None, "nova").as_deref(), Some("sp4"));
        // None: a new one.
        assert_eq!(space_for(&spaces, None, "ops"), None);
        // Made on this machine, whatever space is shown.
        let seen = Lead { bot: "ops".into(), command: vec!["/tmp/example/yonder".into()], space: Some("sp9".into()) };
        let (name, args) = start_command(&spaces, &seen);
        assert_eq!((name, &args["machine"], &args["name"]), ("space.new", &json!(""), &json!("ops")));
        let nova = Lead { bot: "nova".into(), ..seen };
        assert_eq!(start_command(&spaces, &nova), ("tab.new", json!({ "name": "nova", "space": "sp4", "argv": ["/tmp/example/yonder"] })));
    }
}
