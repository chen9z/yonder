//! What an agent did between its words: one quiet line saying so, opened
//! in place on its steps, and a step on what it was given and gave back
//! (asked for then: the conversation is told without them). At work, its
//! last few steps show by themselves.

use crate::i18n::t;
use crate::live::{live, off};
use crate::nav::{self, Route};
use crate::{chat, edited, theme, ui};
use herdc_engine::tools::transcript::did::{did, Did};
use herdc_engine::tools::transcript::feed::Out;
use herdc_engine::tools::transcript::{edits, Call, THINKING};
use herdc_engine::Note;
use nsh_core::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Steps shown of a run going on.
const LATEST: usize = 4;

/// Of what a step was given and gave back, shown at first: lines, and
/// characters of them.
const BACK: usize = 12;
const LONG: usize = 900;

/// Lines of an edit shown under its step; all of them are on the turn's own
/// page.
const EDIT: usize = 40;

/// The steps of a conversation opened or closed by a press, by their ids,
/// and what those open are, whole: a turn done, its rows are made anew.
#[derive(Clone)]
pub struct Pressed {
    open: Signal<HashMap<String, bool>>,
    whole: Rc<RefCell<HashMap<String, Call>>>,
}

impl Pressed {
    pub fn new() -> Pressed {
        Pressed { open: signal(HashMap::new()), whole: Rc::default() }
    }
}

/// What tools did, in words, the three that matter most: `edited 2 files,
/// ran 5 commands`; nothing done, that it thought.
pub fn did_said(did: &[(Did, usize)]) -> String {
    let said = |&(did, n): &(Did, usize)| match (did, n) {
        (Did::Edited, 1) => t!("edited 1 file").to_owned(),
        (Did::Edited, n) => t!("edited {} files", n),
        (Did::Ran, 1) => t!("ran 1 command").to_owned(),
        (Did::Ran, n) => t!("ran {} commands", n),
        (Did::Read, 1) => t!("read 1 file").to_owned(),
        (Did::Read, n) => t!("read {} files", n),
        (Did::Searched, 1) => t!("searched once").to_owned(),
        (Did::Searched, n) => t!("searched {} times", n),
        (Did::Web, 1) => t!("looked online once").to_owned(),
        (Did::Web, n) => t!("looked online {} times", n),
        (Did::Agents, 1) => t!("used 1 agent").to_owned(),
        (Did::Agents, n) => t!("used {} agents", n),
        (Did::Other, 1) => t!("1 step").to_owned(),
        (Did::Other, n) => t!("{} steps", n),
    };
    if did.is_empty() {
        return t!("thought").to_owned();
    }
    // Steps of no known kind say nothing beside those of one.
    let known = did.iter().filter(|(d, _)| did.len() == 1 || *d != Did::Other);
    known.take(3).map(said).collect::<Vec<_>>().join(t!(", "))
}

/// The quiet line over steps: what they did, `long` it took, open or not.
pub fn heading(said: impl Fn() -> String + Copy + 'static, long: impl Fn() -> String + Copy + 'static, turning: impl Fn() -> bool + 'static, failed: impl Fn() -> bool + 'static, open: impl Fn() -> bool + Copy + 'static, press: impl Fn() + 'static) -> View {
    view()
        .flex_row()
        .self_start()
        .max_w(percentage(1.0))
        .items_center()
        .gap(px(7.0))
        .h(px(26.0))
        .hit_slop(ui::reach(26.0))
        .pr(px(8.0))
        .map(ui::dims)
        .role(AccessibilityRole::Button)
        .label(said)
        .accessibility_state(move || AccessibilityState { expanded: Some(open()), ..Default::default() })
        .on_press(press)
        .child(when(turning, || ui::glyph("spinner", 13.0, theme::WORKING).animate_spin()))
        .child(text(said).flex_shrink(1.0).text_size(theme::FOOTNOTE).text_color(theme::MUTED).number_of_lines(1))
        .child(when(move || !long().is_empty(), move || text(long).flex_shrink(0.0).text_size(theme::FOOTNOTE).text_color(theme::DIM)))
        .child(when(failed, || ui::dot(|| Some("blocked"))))
        .child(ui::chevron(open, 13.0))
}

/// Down the left of steps, what says they are one run.
pub fn rail() -> View {
    view().ml(px(5.0)).pl(px(13.0)).border_l(px(2.0)).border_color(theme::BORDER)
}

/// The rail beside a row of a turn's way, over half the room (`gap`) to the
/// rows by it: drawn outside the row, its words are where they were.
pub fn beside(gap: f32) -> View {
    view().absolute().left(px(5.0)).top(px(-gap / 2.0)).bottom(px(-gap / 2.0)).w(px(2.0)).bg(theme::BORDER).pointer_events(PointerEvents::None)
}

/// A run of steps between words: `ms` it took (0: not known), or, `going`
/// on, since when its turn has gone (0: not known) while it is `at_work`.
pub fn run(calls: Memo<Vec<Call>>, ms: impl Fn() -> u64 + Copy + 'static, going: Memo<bool>, began: Memo<u64>, at_work: Memo<bool>) -> impl IntoElement {
    let stays = use_context::<chat::Stays>();
    // As pressed; not yet, those of a run going on show by themselves.
    let pressed = signal(None::<bool>);
    let open = computed(move || pressed.get().unwrap_or_else(|| going.get() && calls.with(|c| c.len() <= LATEST)));
    let turning = move || going.get() && at_work.get();
    let now = signal(chat::now_ms());
    let long = move || match (turning(), began.get(), now.get(), ms()) {
        (true, at, now, _) if at > 0 && now > at => chat::clock(now - at),
        (false, _, _, ms) if ms >= 1000 => chat::worked_for(ms),
        _ => String::new(),
    };
    let shown = computed(move || {
        calls.with(|c| match (open.get(), pressed.get()) {
            (true, _) => c.clone(),
            (_, None) if going.get() => c[c.len().saturating_sub(LATEST)..].to_vec(),
            _ => Vec::new(),
        })
    });
    view()
        .test_id("steps")
        .child(when(turning, move || {
            now.set(chat::now_ms());
            set_interval(Duration::from_secs(1), move || {
                if crate::desk::in_sight() {
                    now.set(chat::now_ms());
                }
            });
            view()
        }))
        .child(heading(
            move || calls.with(|c| did_said(&did(c))),
            long,
            turning,
            move || calls.with(|c| c.iter().any(|c| c.error)),
            move || open.get(),
            move || {
                chat::in_place(&stays);
                pressed.set(Some(!open.get_untracked()));
            },
        ))
        .child(when(move || shown.with(|s| !s.is_empty()), move || {
            let alone = open.get_untracked() && calls.with_untracked(|c| c.len() == 1 && c[0].result.is_some());
            rail().mt(px(4.0)).child(list(shown, alone))
        }))
}

/// Each of `calls`, a line; `alone`, the only one there is to see, it is
/// open at once (each open is asked for whole).
pub fn list(calls: Memo<Vec<Call>>, alone: bool) -> impl IntoElement {
    view().child(each(move || calls.get(), |c| c.id.clone(), move |c, _| one(c, alone)))
}

/// The glyph for a tool.
fn icon(name: &str) -> &'static str {
    match name {
        THINKING => "lightbulb",
        "bash" | "!" | "exec" => "terminal",
        "read" => "file",
        "write" | "edit" | "multiedit" | "patch" => "pencil",
        "grep" | "find" | "ls" | "ffgrep" | "fffind" | "web_search" | "source_check" => "search",
        "fetch_content" | "get_search_content" => "external-link",
        "Agent" | "SubagentWorkflow" | "subagent" => "layers",
        _ => "command",
    }
}

fn name_of(c: &Call) -> String {
    if c.name == THINKING { t!("Thinking").to_owned() } else { c.name.clone() }
}

/// What a step's line says after its glyph: what matters of it, and, quieter,
/// where. A file by its name, its folder after; a command from what it does,
/// not from the folder it goes to first; a tool with no glyph of its own by
/// its name.
fn words_of(c: &Call) -> (String, String) {
    match icon(&c.name) {
        "file" | "pencil" => match c.said.rsplit_once('/') {
            Some((folder, name)) if !name.is_empty() => (name.to_owned(), at_home(folder)),
            _ => (c.said.clone(), String::new()),
        },
        // (One of codex's own, which says nothing of what it does.)
        "terminal" if c.said.is_empty() => (t!("A script").to_owned(), String::new()),
        "terminal" => (does(&c.said).to_owned(), String::new()),
        "command" => (c.name.clone(), c.said.clone()),
        _ => (c.said.clone(), String::new()),
    }
}

/// `path` from `~`, in anyone's home.
fn at_home(path: &str) -> String {
    let rest = ["/Users/", "/home/"].iter().find_map(|h| path.strip_prefix(h));
    rest.map_or_else(|| path.to_owned(), |r| r.split_once('/').map_or_else(|| "~".to_owned(), |(_, r)| format!("~/{r}")))
}

/// `command` without the `cd …;` and `. ./env.sh &&` it begins with.
fn does(command: &str) -> &str {
    let mut left = command.trim();
    while ["cd ", ". ", "source "].iter().any(|b| left.starts_with(b))
        && let Some(at) = left.find([';', '&', '|', '"', '\'', '$', '('])
        && let Some(rest) = left[at..].strip_prefix("&&").or_else(|| left[at..].strip_prefix(';'))
        && !rest.trim().is_empty()
    {
        left = rest.trim_start();
    }
    left
}

fn one(c: ReadSignal<Call>, alone: bool) -> impl IntoElement {
    let stays = use_context::<chat::Stays>();
    let pressed = use_context::<Pressed>().expect("a conversation");
    let id = c.with_untracked(|c| c.id.clone());
    let open = {
        let (all, id) = (pressed.open, id.clone());
        computed(move || all.with(|o| o.get(&id).copied()).unwrap_or(alone))
    };
    let kept = pressed.whole.clone();
    let (runs, failed) = (move || c.with(|c| c.result.is_none()), move || c.with(|c| c.error));
    let changed = computed(move || c.with(|c| if c.error { (0, 0) } else { c.edits.iter().fold((0, 0), |(a, r), e| (a + e.added, r + e.removed)) }));
    let glyph = c.with_untracked(|c| icon(&c.name));
    let words = computed(move || c.with(words_of));
    let main = text(move || words.with(|w| w.0.clone())).flex_shrink(1.0).text_size(theme::CAPTION).text_color(theme::MUTED).number_of_lines(1);
    let main = if glyph == "terminal" { main.font_family(theme::MONO) } else { main };
    // Where it is gives way first.
    let place = text(move || words.with(|w| w.1.clone())).flex_1().text_size(theme::CAPTION).text_color(theme::DIM).number_of_lines(1);
    view()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(28.0))
                .map(ui::dims)
                .role(AccessibilityRole::Button)
                .label(move || c.with(|c| format!("{} {}", name_of(c), c.said)))
                .accessibility_state(move || AccessibilityState { expanded: Some(open.get()), ..Default::default() })
                .on_press(move || {
                    chat::in_place(&stays);
                    let now = !open.get_untracked();
                    if !now {
                        pressed.whole.borrow_mut().remove(&id);
                    }
                    pressed.open.update(|o| {
                        o.insert(id.clone(), now);
                    });
                })
                .child(ui::glyph(glyph, 13.0, theme::DIM))
                .child(main)
                .child(place)
                .child(when(move || c.with(|c| !c.pictures.is_empty()), || ui::glyph("image", 12.0, theme::DIM)))
                .child(dynamic(move || {
                    let (added, removed) = changed.get();
                    edited::counts(added, removed)
                }))
                .child(when(failed, || ui::glyph("x", 13.0, theme::BLOCKED)))
                .child(when(runs, || ui::glyph("spinner", 12.0, theme::WORKING).animate_spin()))
                .child(when(move || !runs(), move || ui::chevron(move || open.get(), 12.0))),
        )
        .child(when(move || open.get(), move || whole(c, kept.clone())))
}

/// A step whole, asked for as it opens, and again once it has given back;
/// `kept` while it is open.
fn whole(c: ReadSignal<Call>, kept: Rc<RefCell<HashMap<String, Call>>>) -> impl IntoElement {
    let id = c.with_untracked(|c| c.id.clone());
    let got = signal(kept.borrow().get(&id).cloned().map(Ok::<Call, String>));
    let done = computed(move || c.with(|c| c.result.is_some()));
    let asked = use_context::<chat::Asked>();
    effect(move || {
        let done = done.get();
        if kept.borrow().get(&id).is_some_and(|c| c.result.is_some() || !done) {
            return;
        }
        let (id, kept, argv) = (id.clone(), kept.clone(), asked.as_ref().and_then(|a| a.whole(std::slice::from_ref(&id))));
        untracked(|| {
            spawn(async move {
                let said = ask(argv).await;
                if let Ok(call) = &said {
                    kept.borrow_mut().insert(id, call.clone());
                }
                got.set(Some(said));
            });
        });
    });
    view().pl(px(21.0)).pb(px(8.0)).test_id("step").child(dynamic(move || match got.get() {
        None => ui::glyph("spinner", 13.0, theme::DIM).animate_spin().into_element(),
        Some(Err(why)) => text(t!("Can't show it: {}", why)).text_size(theme::CAPTION).text_color(theme::MUTED).into_element(),
        Some(Ok(call)) => body(call).into_element(),
    }))
}

async fn ask(argv: Option<Vec<String>>) -> Result<Call, String> {
    let argv = argv.ok_or("")?;
    let there = live().ok_or("")?.there(None)?;
    let text = off(chat::on_computer(there, argv)).await.unwrap_or_else(|| Err(t!("Not connected").to_owned()))?;
    let said = text.lines().find_map(|l| match serde_json::from_str::<Out>(l) {
        Ok(Out::Call(c)) => Some(Ok(c)),
        Ok(Out::Error { message, .. }) => Some(Err(message)),
        _ => None,
    });
    said.unwrap_or_else(|| Err("not in the answer".into()))
}

fn body(c: Call) -> View {
    if c.name == THINKING {
        return view().selectable(true).child(text(c.input).text_size(theme::FOOTNOTE).line_height(px(20.0)).text_color(theme::MUTED));
    }
    let back = c.result.clone().unwrap_or_default();
    let copied = format!("{}\n\n{back}", c.input);
    let changes = if c.edits.is_empty() { Vec::new() } else { edits::files([&c]) };
    let told = c.input.trim() != c.said.trim() || c.name == "bash";
    let given = match changes.is_empty() {
        true if told => Some(some_of(c.input.clone(), "step-input", theme::FOREGROUND).px(px(10.0)).py(px(8.0)).rounded(px(8.0)).bg(theme::RAISED)),
        true => None,
        false => Some(changes.iter().fold(view().gap(px(8.0)).test_id("step-input"), |v, f| v.child(edited::lines(f, EDIT)))),
    };
    // An edit that went well has nothing to say back.
    let says = !back.trim().is_empty() && (changes.is_empty() || c.error);
    let failed = c.error;
    view()
        .gap(px(6.0))
        .children(given)
        .children(says.then(|| some_of(back, "step-result", if failed { theme::BLOCKED } else { theme::DIM })))
        .children((!c.pictures.is_empty()).then(|| c.pictures.iter().filter_map(|p| thumb(p)).fold(view().flex_row().flex_wrap().gap(px(8.0)), |v, p| v.child(p))))
        .child(
            view()
                .absolute()
                .top(px(4.0))
                .right(px(4.0))
                .p(px(5.0))
                .rounded(px(6.0))
                .bg(theme::RAISED)
                .hit_slop(EdgeInsets::all(px(8.0)))
                .map(ui::dims)
                .role(AccessibilityRole::Button)
                .label(t!("Copy the step"))
                .on_press(move || {
                    drop(set_clipboard_text(copied.clone()));
                    if let Some(live) = live() {
                        live.say(Note::info(t!("Copied"), t!("What it was given and gave back is on the clipboard.")));
                    }
                })
                .child(ui::glyph("copy", 13.0, theme::DIM)),
        )
}

/// `all` as a terminal shows it, to select from: its first lines, the others
/// a press away.
fn some_of(all: String, id: &'static str, ink: AdaptiveColor) -> View {
    let all = all.trim_end().to_owned();
    let lines = all.lines().take(BACK).collect::<Vec<_>>().join("\n");
    let start = crate::quote::cut(&lines, LONG);
    let less = start.trim_end() != all;
    let more = all.lines().count().saturating_sub(start.lines().count());
    let stays = use_context::<chat::Stays>();
    let open = signal(false);
    view()
        .gap(px(4.0))
        .child(view().selectable(true).child(
            text(move || if open.get() { all.clone() } else { start.clone() }).test_id(id).font_family(theme::MONO).text_size(theme::CAPTION).line_height(px(17.0)).text_color(ink),
        ))
        .child(when(move || less && !open.get(), move || {
            let stays = stays.clone();
            text(if more > 0 { t!("{} more lines", more) } else { t!("Show all").to_owned() })
                .self_start()
                .py(px(3.0))
                .hit_slop(ui::reach(22.0))
                .text_size(theme::CAPTION)
                .text_color(theme::ACCENT)
                .role(AccessibilityRole::Button)
                .on_press(move || {
                    chat::in_place(&stays);
                    open.set(true);
                })
        }))
}

/// A picture a tool gave back, small; pressed, by itself.
fn thumb(uri: &str) -> Option<View> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(uri.split_once("base64,")?.1).ok()?;
    let (w, h) = nsh_core::platform::clipboard::image_size(&bytes).filter(|(w, h)| *w > 0 && *h > 0)?;
    Some(small(Arc::new((uri.to_owned(), w as f32 / h as f32)), 104.0))
}

/// `picture` (its data, its width over its height) as wide as `across`
/// allows, pressed, by itself.
pub fn small(picture: Arc<(String, f32)>, across: f32) -> View {
    let (uri, wide) = (picture.0.clone(), picture.1);
    view()
        .role(AccessibilityRole::ImageButton)
        .label(t!("Enlarge the picture"))
        .test_id("thumb")
        .map(ui::dims)
        .on_press(move || nav::push(Route::Picture(picture.clone())))
        .child(image(uri).w(px(across)).h(px((across / wide).clamp(across * 0.4, across * 1.4))).rounded(px(8.0)).border_1().border_color(theme::BORDER).object_fit(ResizeMode::Cover))
}

/// The same, cut to a square.
pub fn square(picture: Arc<(String, f32)>, across: f32) -> View {
    let uri = picture.0.clone();
    view()
        .role(AccessibilityRole::ImageButton)
        .label(t!("Enlarge the picture"))
        .map(ui::dims)
        .on_press(move || nav::push(Route::Picture(picture.clone())))
        .child(image(uri).w(px(across)).h(px(across)).rounded(px(10.0)).object_fit(ResizeMode::Cover))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_says_what_matters_of_it() {
        let said = |name: &str, said: &str| words_of(&Call { name: name.into(), said: said.into(), ..Call::default() });
        let both = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(said("read", "/home/me/work/src/a.rs"), both("a.rs", "~/work/src"));
        assert_eq!(said("edit", "/Users/me/b.md"), both("b.md", "~"));
        assert_eq!(said("write", "/etc/hosts"), both("hosts", "/etc"));
        assert_eq!(said("read", "c.rs"), both("c.rs", ""));
        assert_eq!(said("bash", "cd /home/me/work; . ./env.sh && cargo test | tail"), both("cargo test | tail", ""));
        // Nothing else to say, or not sure where it ends.
        for whole in ["cd /home/me/work", "cd /home/me/work;", "cd \"/a; b\"; ls", "cd $(git root); ls", "cd /x || exit", "ls; cd /x; ls"] {
            assert_eq!(said("bash", whole).0, whole);
        }
        assert_eq!(said("grep", "keep_up"), both("keep_up", ""));
        assert_eq!(said("update_goal", "complete"), both("update_goal", "complete"));
    }
}
