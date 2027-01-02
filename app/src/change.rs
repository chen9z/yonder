//! A scheduled task, a worker or a bot, changed by hand (ADR 0071, 0072): its texts as
//! they are on the computer (`yonder edit`), saved there. What isn't saved
//! yet stays while the app runs, wherever one goes meanwhile. Changed
//! there since it was read, it isn't written over unasked.

use crate::i18n::t;
use crate::live::Live;
use crate::models::Runs;
use crate::matters::{self, quoted, small, yonder, yonder_within};
use crate::{theme, ui};
use nsh_base::input;
use nsh_core::element::NavPage;
use nsh_core::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

/// Typed no more for this long, a time is asked about.
const TYPED: Duration = Duration::from_millis(400);
/// Lower than this, a keyboard is only its bar (one put aside for keys of
/// hardware is), and leaves room for all.
const KEYBOARD: f32 = 120.0;
/// How long a bot has to end and be up again, as `yonder` waits for it.
const RESTART: Duration = Duration::from_secs(60);

/// What `yonder edit` prints.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Read {
    was: String,
    content: String,
    when: String,
    next: String,
    how: String,
    toml: String,
    soul: String,
    /// `worker` or `bot`.
    kind: String,
    /// What a worker or bot runs in and on; none: its definition is broken,
    /// or Yonder there is older.
    runs: Option<Runs>,
    notes: Vec<String>,
}

/// One of its texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Text {
    Content,
    When,
    How,
    Toml,
    Soul,
}

impl Text {
    fn key(self) -> &'static str {
        match self {
            Text::Content => "content",
            Text::When => "when",
            Text::How => "how",
            Text::Toml => "toml",
            Text::Soul => "soul",
        }
    }

    fn of(self, r: &Read) -> &str {
        match self {
            Text::Content => &r.content,
            Text::When => &r.when,
            Text::How => &r.how,
            Text::Toml => &r.toml,
            Text::Soul => &r.soul,
        }
    }
}

/// As it was read, and those of its texts that were changed since.
#[derive(Clone, Debug, Default, PartialEq)]
struct Change {
    read: Read,
    to: BTreeMap<Text, String>,
}

impl Change {
    fn text(&self, which: Text) -> &str {
        self.to.get(&which).map_or_else(|| which.of(&self.read), String::as_str)
    }

    fn write(&mut self, which: Text, words: &str) {
        if words == which.of(&self.read) {
            self.to.remove(&which);
        } else {
            self.to.insert(which, words.to_owned());
        }
    }

    /// Saved by choosing what it runs on, `read` is how it is now: what was
    /// written of the rest goes on, still against what that was written over.
    fn chose(&mut self, read: Read) {
        let was = (read.soul != self.read.soul && !self.to.is_empty()).then(|| self.read.was.clone());
        self.read = read;
        if let Some(was) = was {
            self.read.was = was;
        }
    }

    /// For `yonder edit`: a reminder's texts, or a worker's.
    fn json(&self, reminder: bool) -> String {
        let texts: &[Text] = if reminder { &[Text::Content, Text::When, Text::How] } else { &[Text::Toml, Text::Soul] };
        let mut all: serde_json::Map<String, serde_json::Value> = texts.iter().map(|t| (t.key().into(), self.text(*t).into())).collect();
        all.insert("was".into(), self.read.was.clone().into());
        serde_json::Value::Object(all).to_string()
    }
}

/// What isn't saved, by computer and whose it is.
#[derive(Clone, Default, PartialEq)]
struct Unsaved(BTreeMap<String, Change>);

/// What is said under the texts.
#[derive(Clone, Debug, Default, PartialEq)]
enum Said {
    #[default]
    Nothing,
    /// It was left with changes not saved.
    Left,
    Saved(String),
    /// Somebody else changed it since it was read.
    Meanwhile,
    Wrong(String),
    /// The bot is up again.
    Up,
    NotUp(String),
}

/// `code: what; hint`, as yonder says it, for the person.
fn plain(err: &str) -> String {
    if err.starts_with("bad_time: ") {
        return t!("Not a time to come. Write 6h, daily@21:30, weekly:1@09:00 (1 is Monday) or 2030-01-31 09:00").into();
    }
    let what = err.split_once(": ").filter(|(code, _)| code.chars().all(|c| c.is_ascii_lowercase() || c == '_')).map_or(err, |(_, what)| what);
    what.rsplit_once("; ").map_or(what, |(what, _)| what).to_owned()
}

async fn ask(live: &Live, words: String) -> Result<String, String> {
    said_of(yonder(live, &words).await)
}

fn said_of(ran: Result<Result<String, String>, String>) -> Result<String, String> {
    match ran {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(e)) | Err(e) => Err(if e.is_empty() { t!("Not connected").into() } else { e }),
    }
}

async fn read(live: &Live, id: &str) -> Result<Read, String> {
    let out = ask(live, format!("edit {}", quoted(id))).await.map_err(|e| plain(&e))?;
    serde_json::from_str(&out).map_err(|e| e.to_string())
}

/// The page of reminder, worker or bot `id`; `title`, what it goes by.
pub fn page(live: Live, id: String, title: String) -> NavPage {
    let reminder = id.starts_with("R-");
    let unsaved = global::<Unsaved>();
    let key = format!("{}\0{id}", live.computer.id());
    let kept = unsaved.with_untracked(|u| u.0.get(&key).cloned());
    let said = signal(if kept.is_some() { Said::Left } else { Said::Nothing });
    let at = signal(kept);
    let saving = signal(false);
    let typing = signal(None::<Text>);
    // When it goes off next, as the computer says: none while it is asked.
    let next = signal(None::<Result<String, String>>);
    if at.with_untracked(Option::is_none) {
        let (live, id) = (live.clone(), id.clone());
        spawn(async move {
            match read(&live, &id).await {
                Ok(read) => at.set(Some(Change { read, to: BTreeMap::new() })),
                Err(e) => said.set(Said::Wrong(e)),
            }
        });
    }
    effect(move || {
        let now = at.get().filter(|c| !c.to.is_empty());
        let key = key.clone();
        if unsaved.with_untracked(|u| u.0.get(&key) != now.as_ref()) {
            unsaved.update(|u| {
                match now {
                    Some(c) => u.0.insert(key, c),
                    None => u.0.remove(&key),
                };
            });
        }
    });
    let when_ = computed(move || at.with(|c| c.as_ref().map(|c| (c.text(Text::When).trim().to_owned(), c.read.clone()))));
    if reminder {
        let live = live.clone();
        effect(move || {
            let Some((words, read)) = when_.get() else { return };
            if words == read.when {
                return next.set(Some(Ok(read.next)));
            }
            next.set(None);
            let live = live.clone();
            set_timeout(TYPED, move || {
                let same = move |words: &str| when_.with_untracked(|w| w.as_ref().is_some_and(|(w, _)| w == words));
                if same(&words) {
                    spawn(async move {
                        let answer = ask(&live, format!("next -- {}", quoted(&words))).await;
                        if same(&words) {
                            next.set(Some(answer.map(|t| t.trim().to_owned()).map_err(|e| plain(&e))));
                        }
                    });
                }
            });
        });
    }
    let changed = computed(move || at.with(|c| c.as_ref().is_some_and(|c| !c.to.is_empty())));

    let save = {
        let (live, id) = (live.clone(), id.clone());
        move || {
            let Some(c) = at.get_untracked().filter(|c| !c.to.is_empty()) else { return };
            if saving.get_untracked() {
                return;
            }
            saving.set(true);
            let (live, id) = (live.clone(), id.clone());
            live.clone().outlive(async move {
                let did = ask(&live, format!("edit {} {}", quoted(&id), quoted(&c.json(reminder)))).await;
                saving.set(false);
                match did.and_then(|out| serde_json::from_str::<Read>(&out).map_err(|e| e.to_string())) {
                    Ok(read) => {
                        ui::felt(ui::Felt::Sent);
                        said.set(Said::Saved(read.notes.join("\n")));
                        // Typed while it was saved: not saved yet.
                        at.update(|now| {
                            if let Some(now) = now {
                                let typed: Vec<(Text, String)> = now.to.iter().filter(|(t, words)| c.to.get(t) != Some(words)).map(|(t, w)| (*t, w.clone())).collect();
                                *now = Change { read, to: BTreeMap::new() };
                                typed.iter().for_each(|(t, w)| now.write(*t, w));
                            }
                        });
                    }
                    Err(e) => {
                        ui::felt(ui::Felt::Failed);
                        said.set(if e.starts_with("changed: ") { Said::Meanwhile } else { Said::Wrong(plain(&e)) });
                    }
                }
            });
        }
    };
    // What it runs in and on, chosen: saved at once, and nothing else of it.
    let choose = {
        let (live, id) = (live.clone(), id.clone());
        Rc::new(move |runs: Runs| {
            let (live, id) = (live.clone(), id.clone());
            saving.set(true);
            live.clone().outlive(async move {
                let did = ask(&live, format!("edit {} {}", quoted(&id), quoted(&serde_json::json!({ "runs": runs }).to_string()))).await;
                saving.set(false);
                match did.and_then(|out| serde_json::from_str::<Read>(&out).map_err(|e| e.to_string())) {
                    Ok(read) => {
                        ui::felt(ui::Felt::Sent);
                        said.set(Said::Saved(read.notes.join("\n")));
                        at.update(|c| if let Some(c) = c { c.chose(read) });
                    }
                    Err(e) => {
                        ui::felt(ui::Felt::Failed);
                        said.set(Said::Wrong(plain(&e)));
                    }
                }
            });
        })
    };
    // Read anew: theirs, or mine again over it.
    let anew = {
        let (live, id, save) = (live.clone(), id.clone(), save.clone());
        move |mine: bool| {
            let (live, id, save) = (live.clone(), id.clone(), save.clone());
            spawn(async move {
                match read(&live, &id).await {
                    Ok(read) => {
                        at.update(|c| {
                            let to = c.take().filter(|_| mine).map(|c| c.to).unwrap_or_default();
                            let mut now = Change { read, to: BTreeMap::new() };
                            to.iter().for_each(|(t, w)| now.write(*t, w));
                            *c = Some(now);
                        });
                        said.set(Said::Nothing);
                        if mine {
                            save();
                        }
                    }
                    Err(e) => said.set(Said::Wrong(e)),
                }
            });
        }
    };

    // A bot goes on as it was till it starts again: not while it works.
    let restarting = signal(false);
    let bot = computed(move || at.with(|c| c.as_ref().is_some_and(|c| c.read.kind == "bot")));
    let up = {
        let (world, id) = (live.view, id.clone());
        computed(move || world.with(|v| crate::bots::find(v, &id)))
    };
    let busy = computed(move || up.with(|f| f.as_ref().is_some_and(|f| matches!(f.status, "working" | "blocked"))));
    let restart = {
        let (live, id) = (live.clone(), id.clone());
        move || {
            let (live, id) = (live.clone(), id.clone());
            live.clone().outlive(async move {
                if let Some(now) = up.get_untracked() {
                    // Only a conversation in the program it is to run in goes on.
                    let agy = live.view.with_untracked(|v| v.terminals.iter().find(|t| t["address"] == now.address.as_str()).and_then(crate::chat::harness_of)) == Some(herdc_engine::tools::transcript::Harness::Agy);
                    let then = if agy && matters::goes_on(&live, &id) { t!("It goes on with this conversation.") } else { t!("It begins a new conversation.") };
                    if !ui::agree(&t!("Restart {}?", id), then, t!("Restart it")).await {
                        return;
                    }
                }
                restarting.set(true);
                let did = said_of(yonder_within(&live, &format!("bot restart {}", quoted(&id)), RESTART).await);
                restarting.set(false);
                ui::felt(if did.is_ok() { ui::Felt::Sent } else { ui::Felt::Failed });
                said.set(match did {
                    Ok(_) => Said::Up,
                    Err(e) if e.starts_with("busy: ") => Said::NotUp(t!("it, or an agent it started, is at work").into()),
                    Err(e) => Said::NotUp(plain(&e)),
                });
            });
        }
    };

    // While the keyboard leaves little room, only what is written in, so
    // it is as tall as can be.
    let alone = move |which: Text| keyboard_height().0 < KEYBOARD || typing.get().is_none_or(|t| t == which);
    let field = move |which: Text, tall: Option<f32>| {
        let mono = matches!(which, Text::When | Text::Toml);
        input()
            .test_id(which.key())
            .multiline(which != Text::When)
            .value(move || at.with(|c| c.as_ref().map(|c| c.text(which).to_owned()).unwrap_or_default()))
            .on_change(move |words: &str| {
                at.update(|c| {
                    if let Some(c) = c {
                        c.write(which, words);
                    }
                });
                if said.with_untracked(|s| *s != Said::Nothing) {
                    said.set(Said::Nothing);
                }
            })
            .on_focus(move || typing.set(Some(which)))
            .on_blur(move || {
                if typing.get_untracked() == Some(which) {
                    typing.set(None);
                }
            })
            .auto_correct(!mono)
            .auto_capitalize(AutoCapitalize::None)
            .rounded(px(12.0))
            .border_1()
            .border_color(theme::INPUT)
            .bg(theme::BACKGROUND)
            .px(px(12.0))
            .py(px(10.0))
            .text_size(if mono { theme::CALLOUT } else { theme::BODY })
            .line_height(px(22.0))
            .text_color(theme::FOREGROUND)
            .map(|i| if mono { i.font_family(theme::MONO) } else { i })
            .map(|i| match tall {
                Some(h) => i.h(px(h)),
                None => i.flex_1(),
            })
    };
    let label = |words: &'static str| text(words).px(px(4.0)).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::MUTED);
    let block = move |which: Text, name: &'static str, tall: Option<f32>| {
        let hidden = move || !alone(which);
        view()
            .px(theme::INSET)
            .pt(px(10.0))
            .gap(px(6.0))
            .map(|v| if tall.is_none() { v.flex_1() } else { v })
            .style_with(move |s| if hidden() { s.hidden() } else { s })
            .child(label(name))
            .child(field(which, tall))
    };
    // Not while its definition is being written by hand: that says it too.
    let runs = {
        let live = live.clone();
        let is = computed(move || at.with(|c| c.as_ref().and_then(|c| c.read.runs.clone())));
        let off = computed(move || saving.get() || at.with(|c| c.as_ref().is_some_and(|c| c.to.contains_key(&Text::Toml))));
        let row = element_ref();
        move || {
            let (live, choose, from) = (live.clone(), choose.clone(), row);
            let said = move || is.with(|r| r.as_ref().map(Runs::said).unwrap_or_default());
            let hidden = move || is.with(Option::is_none) || keyboard_height().0 >= KEYBOARD && typing.with(Option::is_some);
            view().px(theme::INSET).pt(px(10.0)).gap(px(6.0)).style_with(move |s| if hidden() { s.hidden() } else { s }).child(label(t!("Runs on"))).child(
                view()
                    .element_ref(&row)
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(44.0))
                    .px(px(12.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(theme::INPUT)
                    .map(ui::lit)
                    .role(AccessibilityRole::Button)
                    .label(move || format!("{} {}", t!("Runs on"), said()))
                    .test_id("change-runs")
                    .disabled(move || off.get())
                    .opacity(move || if off.get() { 0.45_f32 } else { 1.0 })
                    .on_press(move || {
                        if let Some(is) = is.get_untracked() {
                            let choose = choose.clone();
                            crate::models::define(live.clone(), is, from, Rc::new(move |runs| choose(runs)));
                        }
                    })
                    .child(text(said).flex_1().text_size(theme::BODY).text_color(theme::FOREGROUND).number_of_lines(1))
                    .child(ui::glyph("chevron-down", 14.0, theme::DIM)),
            )
        }
    };
    let blocks = move || {
        if reminder {
            view()
                .flex_1()
                .child(block(Text::Content, t!("Title"), Some(66.0)))
                .child(block(Text::When, t!("When"), Some(44.0)).child(text(move || match next.get() {
                    None => String::new(),
                    Some(Ok(at)) => t!("Next {}, by the computer's clock", at),
                    Some(Err(why)) => why,
                }).px(px(4.0)).text_size(theme::FOOTNOTE).text_color(move || theme::now(if next.with(|n| matches!(n, Some(Err(_)))) { theme::BLOCKED } else { theme::ADDED }))))
                .child(block(Text::How, t!("How to do it"), None))
        } else {
            let name = if bot.get_untracked() { "bot.toml" } else { "worker.toml" };
            view().flex_1().child(runs()).child(block(Text::Toml, name, Some(190.0))).child(block(Text::Soul, "SOUL.md", None))
        }
    };
    let quiet = |name: &'static str, id: &'static str, press: Box<dyn Fn()>| {
        view()
            .h(px(36.0))
            .px(px(14.0))
            .rounded(px(10.0))
            .bg(theme::RAISED)
            .justify_center()
            .role(AccessibilityRole::Button)
            .label(name)
            .test_id(id)
            .map(ui::dims)
            .on_press(press)
            .child(text(name).text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
    };
    let again = move || {
        let restart = restart.clone();
        let off = move || restarting.get() || busy.get() || changed.get();
        let words = move || if restarting.get() { t!("Restarting…") } else if up.with(Option::is_some) { t!("Restart it") } else { t!("Start it") };
        view()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .px(px(20.0))
            .pt(px(8.0))
            .child(
                text(move || if up.with(Option::is_none) { t!("Not running") } else if busy.get() { t!("At work: it can be restarted once it stops") } else { t!("Goes on as it was till it is restarted") })
                    .flex_1()
                    .text_size(theme::FOOTNOTE)
                    .text_color(theme::MUTED),
            )
            .child(
                view()
                    .h(px(36.0))
                    .px(px(14.0))
                    .rounded(px(10.0))
                    .bg(theme::RAISED)
                    .justify_center()
                    .role(AccessibilityRole::Button)
                    .label(words)
                    .test_id("change-restart")
                    .disabled(off)
                    .opacity(move || if off() { 0.45_f32 } else { 1.0 })
                    .map(ui::dims)
                    .on_press(restart)
                    .child(text(words).text_size(theme::FOOTNOTE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND)),
            )
    };
    let says = move || {
        let line = |words: String, ink: AdaptiveColor| view().px(px(20.0)).pt(px(8.0)).gap(px(8.0)).test_id("change-says").child(text(words).text_size(theme::FOOTNOTE).text_color(ink));
        match said.get() {
            Said::Nothing => view().into_element(),
            Said::Left => line(t!("Your changes from before aren't saved yet").into(), theme::MUTED)
                .child(view().flex_row().child(quiet(t!("Undo my changes"), "change-undo", Box::new(move || {
                    at.update(|c| if let Some(c) = c { c.to.clear() });
                    said.set(Said::Nothing);
                }))))
                .into_element(),
            Said::Up => line(t!("It is up again, as changed").into(), theme::ADDED).into_element(),
            Said::NotUp(why) => line(t!("Not restarted: {}", why), theme::BLOCKED).into_element(),
            Said::Saved(notes) => line([if bot.get_untracked() { t!("Saved. Restart it to have it so") } else { t!("Saved, from its next time on") }, notes.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n"), theme::ADDED).into_element(),
            Said::Meanwhile => {
                let (theirs, mine) = (anew.clone(), anew.clone());
                line(t!("Not saved: it was changed since you opened it, by a bot maybe").into(), theme::BLOCKED)
                    .child(
                        view()
                            .flex_row()
                            .gap(px(8.0))
                            .child(quiet(t!("Drop mine"), "change-theirs", Box::new(move || theirs(false))))
                            .child(quiet(t!("Save mine over it"), "change-mine", Box::new(move || mine(true)))),
                    )
                    .into_element()
            }
            Said::Wrong(why) => line(t!("Not saved: {}", why), theme::BLOCKED).into_element(),
        }
    };
    ui::page_with(title, when(move || changed.get(), move || {
            let save = save.clone();
            view()
                .px(px(14.0))
                .h(px(40.0))
                .justify_center()
                .role(AccessibilityRole::Button)
                .label(t!("Save"))
                .test_id("change-save")
                .map(ui::dims)
                .on_press(save)
                .child(text(move || if saving.get() { t!("Saving…") } else { t!("Save") }).text_size(theme::BODY).font_weight(FontWeight::SEMIBOLD).text_color(theme::ACCENT))
        }))
        .child(
            crate::desk::column(view().flex_1())
                .pb(move || px(ui::bottom_inset().0 + 12.0))
                .test_id(&format!("change:{id}"))
                .child(when(move || bot.get() && keyboard_height().0 < KEYBOARD, again))
                .child(when(move || at.with(Option::is_some), blocks).otherwise(move || view().p(px(32.0)).child(when(move || said.with(|s| *s == Said::Nothing), || small(t!("Loading…").into())))))
                .child(dynamic(says)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_differs_is_a_change() {
        let mut c = Change { read: Read { was: "a1".into(), content: "news".into(), when: "6h".into(), how: "look".into(), ..Default::default() }, to: BTreeMap::new() };
        c.write(Text::Content, "it's news");
        c.write(Text::When, "1h");
        c.write(Text::When, "6h");
        assert_eq!((c.to.len(), c.text(Text::Content), c.text(Text::How)), (1, "it's news", "look"));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&c.json(true)).unwrap(), serde_json::json!({"was": "a1", "content": "it's news", "when": "6h", "how": "look"}));
        assert_eq!(serde_json::from_str::<serde_json::Value>(&c.json(false)).unwrap(), serde_json::json!({"was": "a1", "toml": "", "soul": ""}));
    }

    #[test]
    fn what_was_written_stays_as_another_model_is_chosen() {
        let read = |was: &str, toml: &str, soul: &str| Read { was: was.into(), toml: toml.into(), soul: soul.into(), ..Default::default() };
        let mut c = Change { read: read("a1", "one", "look"), to: BTreeMap::new() };
        c.write(Text::Soul, "look twice");
        c.chose(read("a2", "two", "look"));
        assert_eq!((c.read.was.as_str(), c.text(Text::Toml), c.text(Text::Soul)), ("a2", "two", "look twice"));
        // Changed by a bot meanwhile: still told of, as it is saved.
        c.chose(read("a3", "three", "theirs"));
        assert_eq!((c.read.was.as_str(), c.text(Text::Soul)), ("a2", "look twice"));
    }

    #[test]
    fn what_yonder_says_is_said_plainly() {
        assert_eq!(plain("worker_invalid: worker.toml line 5: unclosed array; nothing was changed"), "worker.toml line 5: unclosed array");
        assert_eq!(plain("no such thing"), "no such thing");
    }
}
