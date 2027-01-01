//! Settings: the app's language, light or dark, what it tells; the
//! terminal's size, fit and keys; the computer's scheduled tasks, workers
//! and bots; the computer (its connection, its machines, leaving it) and
//! this phone's key. A page on the phone, the whole window on the desktop
//! ([`crate::desk`]).

use crate::i18n::t;
use crate::i18n::Language;
use crate::notes::Notify;
use crate::theme::Look;
use crate::live::{self, Live};
use crate::matters::{self, Kind};
use crate::prefs::Prefs;
use crate::nav::{self, Route};
use crate::{link, theme, ui};
use crate::ui::Act;
use herdc_engine::Link;
use nsh_core::notifications::NotificationPermission;
use nsh_core::platform::{Lifecycle, Os};
use nsh_core::prelude::*;

/// Where macOS lets the Mac app tell things, or not.
const NOTIFICATIONS: &str = "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=dev.yonder.mac";

/// What there is to set, by what it is about: one after another on the
/// phone's page, one at a time on the desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Group {
    #[default]
    General,
    Terminal,
    Scheduled,
    Workers,
    Bots,
    Computer,
}

impl Group {
    pub fn of(kind: Kind) -> Group {
        match kind {
            Kind::Scheduled => Group::Scheduled,
            Kind::Workers => Group::Workers,
            Kind::Bots => Group::Bots,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Group::General => t!("General"),
            Group::Terminal => t!("Terminal"),
            Group::Scheduled => t!("Scheduled"),
            Group::Workers => t!("Workers"),
            Group::Bots => t!("Bots"),
            Group::Computer => t!("Computer"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Group::General => "settings",
            Group::Terminal => "terminal",
            Group::Scheduled => "clock",
            Group::Workers => "layout-grid",
            Group::Bots => "bot",
            Group::Computer => "monitor",
        }
    }
}

/// The one the desktop shows.
pub fn group() -> Signal<Group> {
    global::<Group>()
}

pub fn settings_page(live: Live) -> nsh_core::element::NavPage {
    let desk = crate::desk::on();
    let page = move |inside: AnyElement| {
        // Scrolled above the system's bar, not under its buttons.
        view().flex_1().bg(theme::CANVAS).pb(move || px(safe_area().bottom.0)).child(scroll().flex_1().child(crate::desk::column(view().pt(px(4.0)).pb(px(24.0)).child(inside))))
    };
    if desk {
        let at = group();
        return ui::page(move || at.get().name().to_owned()).child(page(dynamic(move || match at.get() {
            Group::General => view().child(general(&live)).child(ui::card_heading(t!("ABOUT"))).child(about(&live)).into_element(),
            Group::Terminal => terminal().into_element(),
            Group::Scheduled => matters::scheduled(&live).into_element(),
            Group::Workers => listed(&live, Kind::Workers).into_element(),
            Group::Bots => listed(&live, Kind::Bots).into_element(),
            Group::Computer => computer(&live).into_element(),
        }).into_element()));
    }
    let titled = |title: &'static str, kind: Kind| {
        let (those, live) = (matters::set(&live, kind), live.clone());
        when(move || those.with(|s| !s.is_empty()), move || view().child(ui::card_heading(title)).child(listed(&live, kind)))
    };
    ui::page(t!("Settings")).child(page(
        view()
            .child(ui::card_heading(t!("GENERAL")))
            .child(general(&live))
            .child(ui::card_heading(t!("TERMINAL")))
            .child(terminal())
            .child({
                let (any, live) = (matters::any_scheduled(&live), live.clone());
                when(move || any.get(), move || view().child(ui::card_heading(t!("SCHEDULED"))).child(matters::scheduled(&live)))
            })
            .child(titled(t!("WORKERS"), Kind::Workers))
            .child(titled(t!("BOTS"), Kind::Bots))
            .child(ui::card_heading(t!("COMPUTER")))
            .child(computer(&live))
            .child(ui::card_heading(t!("THIS PHONE'S KEY")))
            .child(key(&live))
            .child(ui::card_heading(t!("ABOUT")))
            .child(about(&live))
            // Leaving, last and alone, as losing something goes.
            .child(view().pt(px(28.0)).child(ui::card(vec![action("log-out", t!("Leave this computer"), Act::Lose, live::close)])))
            .into_element(),
    ))
}

/// The workers or the bots: a press to change one.
fn listed(live: &Live, kind: Kind) -> View {
    let those = matters::set(live, kind);
    view().child(when(move || those.with(|s| !s.is_empty()), move || matters::set_card(those)).otherwise(move || if kind == Kind::Workers {
        ui::empty("layout-grid", || t!("No workers yet").into(), t!("One is made on the computer: yonder worker new."))
    } else {
        ui::empty("bot", || t!("No bots yet").into(), t!("One is made on the computer: yonder bot new."))
    }))
}

fn computer(live: &Live) -> View {
    let world = live.view;
    let desk = crate::desk::on();
    let place = live.computer.host.clone();
    let core = computed(move || {
        world.with(|v| match &v.link {
            Link::Connected { version, .. } => format!("herdr-core {version}"),
            Link::Connecting => t!("Connecting…").into(),
            Link::Lost { error } => crate::i18n::tr_string(&link::Lost::of(error).said(&place)),
        })
    });
    // The line's state, as a dot by the computer's name.
    let state = computed(move || world.with(|v| match &v.link {
        Link::Connected { .. } => theme::ADDED,
        Link::Connecting => theme::WORKING,
        Link::Lost { .. } => theme::BLOCKED,
    }));
    let name = live.computer.name.clone();
    view()
        .child(ui::card(
            [
                Some(setting("monitor", move || name.clone(), move || core.get())
                    .child(view().w(px(8.0)).h(px(8.0)).mr(px(4.0)).rounded(px(4.0)).bg(move || theme::now(state.get())))),
                (!desk).then(|| action("plug", t!("Edit connection"), Act::Go, || nav::push(Route::EditConnection))),
                Some(action("server", t!("Add a machine…"), Act::Go, || nav::push(Route::AddMachine))),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ))
}

fn terminal() -> View {
    let prefs = use_context::<Prefs>().expect("prefs");
    // What is a phone's alone isn't set on the desktop.
    let desk = crate::desk::on();
    view()
        .child(ui::card([
            Some(setting("type", || t!("Font size").into(), move || t!("{} pt", prefs.font.get())).child(
                view()
                    .flex_row()
                    .items_center()
                    .h(px(34.0))
                    .rounded(px(10.0))
                    .bg(theme::HOVER)
                    .child(step("minus", t!("Smaller text"), move || prefs.font.update(|f| *f = (*f - 1.0).max(crate::terminal::FONT.0))))
                    .child(view().w(px(1.0)).h(px(16.0)).bg(theme::BORDER))
                    .child(step("plus", t!("Larger text"), move || prefs.font.update(|f| *f = (*f + 1.0).min(crate::terminal::FONT.1)))),
            )),
            (!desk).then(|| setting("smartphone", || t!("Fit terminals to the phone").into(), String::new).child(ui::toggle(prefs.fit, t!("Fit terminals to the phone")))),
            (!desk).then(|| leads(setting("keyboard", || t!("Key bar").into(), move || t!("{} keys", prefs.keys.with(Vec::len))), || nav::push(Route::KeyBar))),
        ].into_iter().flatten().collect()))
        .children((!desk).then(|| ui::card_footer(t!("Fitted, the terminal you look at takes the phone's rows and columns; else it keeps the desktop's size, drawn smaller."))))
}

fn general(live: &Live) -> View {
    let prefs = use_context::<Prefs>().expect("prefs");
    let desk = crate::desk::on();
    // The system keeps the app from telling anything: looked at again on
    // coming back from its settings.
    let refused = signal(false);
    effect(move || {
        if lifecycle() == Lifecycle::Active {
            spawn(async move { refused.set(notification_permission().await == NotificationPermission::Denied) });
        }
    });
    let lead_live = live.clone();
    let lead_now = crate::bots::chosen(&lead_live);
    view()
        .child(ui::card(vec![
            setting("type", || t!("Conversation text").into(), move || format!("{}%", crate::zoom::percent(prefs.text.get()))).child(
                view()
                    .flex_row()
                    .items_center()
                    .h(px(34.0))
                    .rounded(px(10.0))
                    .bg(theme::HOVER)
                    .child(step("minus", t!("Smaller conversation text"), move || prefs.text.update(|s| *s = crate::zoom::step(*s, false))))
                    .child(view().w(px(1.0)).h(px(16.0)).bg(theme::BORDER))
                    .child(step("plus", t!("Larger conversation text"), move || prefs.text.update(|s| *s = crate::zoom::step(*s, true)))),
            ),
            leads(
                setting("languages", || t!("Language").into(), move || match prefs.language.get() {
                    Language::System => t!("System").into(),
                    Language::English => "English".into(),
                    Language::Chinese => "中文".into(),
                }),
                move || {
                    spawn(async move {
                        use crate::pick::{self, Icon, Item};
                        let now = prefs.language.get_untracked();
                        let items = vec![
                            Item::new("system", t!("System"), Icon::None).checked(now == Language::System),
                            Item::new("en", "English", Icon::None).checked(now == Language::English),
                            Item::new("zh", "中文", Icon::None).checked(now == Language::Chinese),
                        ];
                        match pick::one(t!("Language"), items).await.as_deref() {
                            Some("system") => prefs.language.set(Language::System),
                            Some("en") => prefs.language.set(Language::English),
                            Some("zh") => prefs.language.set(Language::Chinese),
                            _ => {}
                        }
                    });
                },
            ),
            // Light or dark, whatever the phone's is.
            leads(
                setting("contrast", || t!("Appearance").into(), move || match prefs.look.get() {
                    Look::System => t!("System").into(),
                    Look::Light => t!("Light").into(),
                    Look::Dark => t!("Dark").into(),
                }),
                move || {
                    spawn(async move {
                        use crate::pick::{self, Icon, Item};
                        let now = prefs.look.get_untracked();
                        let items = vec![
                            Item::new("system", t!("System"), Icon::None).checked(now == Look::System),
                            Item::new("light", t!("Light"), Icon::None).checked(now == Look::Light),
                            Item::new("dark", t!("Dark"), Icon::None).checked(now == Look::Dark),
                        ];
                        match pick::one(t!("Appearance"), items).await.as_deref() {
                            Some("system") => prefs.look.set(Look::System),
                            Some("light") => prefs.look.set(Look::Light),
                            Some("dark") => prefs.look.set(Look::Dark),
                            _ => {}
                        }
                    });
                },
            ),
            // Which agents' news comes over the page.
            leads(
                setting("bell", || t!("Notes").into(), move || match prefs.notify.get() {
                    now if now != Notify::Off && refused.get() => t!("Turned off in the system's settings").into(),
                    Notify::Important => t!("Important only").into(),
                    Notify::All => t!("All").into(),
                    Notify::Off => t!("Off").into(),
                }),
                move || {
                    if desk && refused.get_untracked() {
                        drop(open_url(NOTIFICATIONS));
                        return;
                    }
                    spawn(async move {
                        use crate::pick::{self, Icon, Item};
                        let now = prefs.notify.get_untracked();
                        let items = vec![
                            Item::new("important", t!("Important only"), Icon::None).checked(now == Notify::Important),
                            Item::new("all", t!("All"), Icon::None).checked(now == Notify::All),
                            Item::new("off", t!("Off"), Icon::None).checked(now == Notify::Off),
                        ];
                        match pick::one(t!("Notes"), items).await.as_deref() {
                            Some("important") => prefs.notify.set(Notify::Important),
                            Some("all") => prefs.notify.set(Notify::All),
                            Some("off") => prefs.notify.set(Notify::Off),
                            _ => {}
                        }
                    });
                },
            ),
            // The bot the first home tab talks to, by its terminal's
            // `yonder.bot` label.
            leads(
                setting("lead", || t!("Talk to first").into(), {
                    move || lead_now.get().unwrap_or_else(|| t!("None").into())
                }),
                {
                    let live = lead_live.clone();
                    move || crate::bots::pick(&live)
                },
            ),
        ]))
        .child(ui::card_footer(t!("The bot you talk to first is the first listed, and the app first opens on it: one for the phone, the Mac and the web page.")))
}

/// The key SSH logs in with.
fn key(live: &Live) -> View {
    let copied = live.clone();
    let public = link::phone_key().map(|(_, public)| public).unwrap_or_else(|error| t!("Cannot load the phone's key: {}", error));
    let short = short_key(&public);
    view()
        .child(ui::card(vec![action_saying("copy", t!("Copy the public key"), short, Act::Do, move || {
            drop(set_clipboard_text(public.clone()));
            copied.say(herdc_engine::Note::info(t!("Copied"), t!("Add it to ~/.ssh/authorized_keys on the computer.")));
        })]))
        .child(ui::card_footer(t!("On a computer, in ~/.ssh/authorized_keys, it logs the phone in without the password.")))
}

fn about(live: &Live) -> View {
    let prefs = use_context::<Prefs>().expect("prefs");
    let about = live.clone();
    view()
        .child(ui::card(vec![
            setting("info", || "Yonder".into(), version),
            action("stethoscope", t!("Copy diagnostics"), Act::Do, move || {
                drop(set_clipboard_text(diagnostics(&about, prefs)));
                about.say(herdc_engine::Note::info(t!("Copied"), t!("Paste it where you tell what went wrong.")));
            }),
        ]))
}

/// A setting that leads to a page or a choice: pressed, with a chevron.
fn leads(row: View, press: impl Fn() + 'static) -> View {
    row.hover(|s| s.bg(theme::HOVER)).active(|s| s.bg(theme::HOVER)).role(AccessibilityRole::Button).on_press(press).child(ui::glyph("chevron-right", 16.0, theme::DIM))
}

/// A row that does something: its glyph and words in the color of what
/// it does, a chevron where it leads to a page.
fn action(icon: &'static str, title: &'static str, act: Act, press: impl Fn() + 'static) -> View {
    action_saying(icon, title, String::new(), act, press)
}

/// An action's row with what it works on under its words, when `said`.
fn action_saying(icon: &'static str, title: &'static str, said: String, act: Act, press: impl Fn() + 'static) -> View {
    let ink = match act {
        Act::Go => theme::FOREGROUND,
        Act::Do => theme::ACCENT,
        Act::Lose => theme::BLOCKED,
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .px(px(16.0))
        .h(px(if crate::desk::on() { 46.0 } else { 52.0 }))
        .hover(|s| s.bg(theme::HOVER))
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .label(title)
        .on_press(press)
        .child(ui::glyph(icon, if crate::desk::on() { 18.0 } else { 20.0 }, if act == Act::Go { theme::MUTED } else { ink }))
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(text(title).text_size(theme::ROW).text_color(ink).number_of_lines(1))
                .children((!said.is_empty()).then(|| text(said).text_size(theme::CAPTION).text_color(theme::MUTED).number_of_lines(1))),
        )
        .children((act == Act::Go).then(|| ui::glyph("chevron-right", 16.0, theme::DIM)))
}

/// The phone's key, short: its kind and its end (`ssh-ed25519 …/v/Nlz`);
/// words that aren't a key (why it couldn't be loaded) as they are.
fn short_key(public: &str) -> String {
    let mut parts = public.split_whitespace();
    match (parts.next(), parts.next()) {
        (Some(kind), Some(key)) if kind.starts_with("ssh-") && key.len() > 8 => format!("{kind} …{}", &key[key.len() - 8..]),
        _ => public.to_owned(),
    }
}

/// The app's release build number and source revision (`apk.sh`).
fn version() -> String {
    let build = option_env!("HERDC_BUILD").map(|b| format!(" ({b}, {})", option_env!("HERDC_COMMIT").unwrap_or("?"))).unwrap_or_default();
    format!("{}{build}", env!("CARGO_PKG_VERSION"))
}

/// What to tell when something goes wrong: the app, the phone, the
/// computer and how the line to it is; no secrets (the computer's
/// address and user are said, its password and the phone's key aren't).
fn diagnostics(live: &Live, prefs: Prefs) -> String {
    let (major, minor) = os_version();
    let size = window();
    let c = &live.computer;
    let mut out = vec![
        format!("Yonder {}", version()),
        format!("{} {major}.{minor} · {:.0}×{:.0} pt · {}", system(), size.width.0, size.height.0, locale().as_str()),
        format!("font {} pt · fit {} · language {:?}", prefs.font.get_untracked(), prefs.fit.get_untracked(), prefs.language.get_untracked()),
        format!("key: {}", link::key_kept()),
        format!("computer: {}@{}:{}{}", c.user, c.host, c.port, c.session.as_ref().map(|s| format!(" · session {s}")).unwrap_or_default()),
    ];
    live.view.with_untracked(|v| {
        out.push(format!("link: {}", serde_json::to_string(&v.link).unwrap_or_default()));
        for m in &v.machines {
            let error = m.error.as_ref().map(|e| format!(" ({e})")).unwrap_or_default();
            out.push(format!("machine {}: {} · layout {}{error}", m.name.as_deref().unwrap_or("(core)"), m.state, m.layout));
        }
        let tabs: usize = v.spaces.iter().map(|s| s.tabs.len()).sum();
        out.push(format!("{} spaces · {tabs} tabs · {} terminals · {} agents", v.spaces.len(), v.terminals.len(), v.agents.len()));
    });
    out.join("\n")
}

/// What it runs on, as that calls itself.
fn system() -> &'static str {
    match os() {
        Os::Android => "Android",
        Os::MacOs => "macOS",
        _ => platform_name(),
    }
}

/// One half of the font size's − / +.
fn step(icon: &'static str, label: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .w(px(44.0))
        .h_full()
        .items_center()
        .justify_center()
        .active(|s| s.bg(theme::HOVER))
        .role(AccessibilityRole::Button)
        .label(label)
        .on_press(press)
        .child(ui::glyph(icon, 16.0, theme::FOREGROUND))
}

/// A setting's row: its glyph, what it is, what it is now (when it says
/// something), and its controls after. The desktop has the room for it all
/// in a line.
fn setting(icon: &'static str, title: impl Fn() -> String + 'static, now: impl Fn() -> String + 'static) -> View {
    if crate::desk::on() {
        return view()
            .flex_row()
            .items_center()
            .gap(px(14.0))
            .px(px(16.0))
            .py(px(6.0))
            .min_h(px(46.0))
            .child(ui::glyph(icon, 18.0, theme::MUTED))
            .child(text(title).flex_shrink(0.0).text_size(theme::ROW).text_color(theme::FOREGROUND))
            .child(text(now).flex_1().text_right().text_size(theme::CALLOUT).text_color(theme::MUTED).number_of_lines(2));
    }
    view()
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .px(px(16.0))
        .py(px(10.0))
        .min_h(px(58.0))
        .child(ui::glyph(icon, 20.0, theme::MUTED))
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(text(title).text_size(theme::ROW).text_color(theme::FOREGROUND))
                .child(dynamic(move || {
                    let now = now();
                    if now.is_empty() { view().into_element() } else { text(now).text_size(theme::CAPTION).text_color(theme::MUTED).into_element() }
                })),
        )
}
