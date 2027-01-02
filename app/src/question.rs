//! What an agent asks, as a card of its own (`docs/adr/0082`): all its
//! questions, answered here and sent at once; and, answered, what each was
//! answered.

use crate::asked::Answer;
use crate::i18n::t;
use crate::live::{off, Live};
use crate::{theme, ui};
use herdc_engine::tools::transcript::{Call, Choice, Question};
use herdc_engine::{Note, Viewer};
use nsh_base::input;
use nsh_core::keymap::When;
use nsh_core::prelude::*;
use std::collections::HashMap;
use std::rc::Rc;

/// What was chosen and written so far for what each agent asks: one may
/// look elsewhere before it is sent.
#[derive(Clone, Default, PartialEq)]
struct Drafts(HashMap<String, (Vec<Question>, Vec<Answer>)>);

fn answers_to(address: &str, asks: &[Question]) -> Vec<Answer> {
    let kept = global::<Drafts>().with_untracked(|d| d.0.get(address).filter(|(q, _)| q == asks).map(|(_, a)| a.clone()));
    kept.unwrap_or_else(|| vec![Answer::default(); asks.len()])
}

/// A word or two on what a question is about.
fn chip(words: String) -> Text {
    text(words).text_size(theme::CAPTION).font_weight(FontWeight::MEDIUM).text_color(theme::DIM)
}

/// A question's own line: what it is about, which of how many.
fn over(q: &Question, (at, of): (usize, usize)) -> Option<View> {
    let count = (of > 1).then(|| text(format!("{}/{of}", at + 1)).text_size(theme::CAPTION).text_color(theme::DIM));
    (count.is_some() || !q.header.is_empty()).then(|| view().flex_row().items_center().children((!q.header.is_empty()).then(|| chip(q.header.clone()))).child(view().flex_1()).children(count))
}

/// The card: `asks`, asked by the agent at `address`; what sends them goes
/// `under` it, unless one press answers.
pub fn card(live: Live, address: String, viewer: Rc<Viewer>, asks: Vec<Question>, under: Signal<Option<Under>>) -> AnyElement {
    let answers = signal(answers_to(&address, &asks));
    let sending = signal(false);
    // One of a few, and nothing else asked: chosen, it is answered.
    let sole = asks.len() == 1 && !asks[0].multi;
    let send = {
        let (live, address, asks) = (live.clone(), address.clone(), asks.clone());
        Rc::new(move |skips: bool| {
            if sending.get_untracked() || !(skips || answers.with_untracked(|a| a.iter().all(Answer::given))) {
                return;
            }
            sending.set(true);
            ui::felt(ui::Felt::Sent);
            // Answered, this goes from the screen with what is after it.
            global::<Drafts>().update(|d| _ = d.0.remove(&address));
            let (live, to, asks, viewer, with) = (live.clone(), address.clone(), asks.clone(), viewer.clone(), answers.get_untracked());
            spawn(async move {
                let (paste, mut words) = tokio::sync::mpsc::unbounded_channel::<String>();
                spawn(async move {
                    while let Some(words) = words.recv().await {
                        viewer.paste(&words);
                    }
                });
                let took = match live.there(crate::chat::machine_of(&live, &to)) {
                    Ok(there) => off(async move {
                        match skips {
                            true => crate::asked::skip(&there, &to, &asks).await,
                            false => crate::asked::give(&there, paste, &to, &asks, &with).await,
                        }
                    })
                    .await
                    .unwrap_or(Ok(false)),
                    Err(e) => Err(e),
                };
                if took == Ok(true) {
                    return;
                }
                sending.set(false);
                ui::felt(ui::Felt::Failed);
                live.say(Note::error(t!("Not answered"), took.err().unwrap_or_else(|| t!("Its terminal shows something else now: look there.").into())));
            });
        })
    };
    let answer = {
        let (address, asks) = (address.clone(), asks.clone());
        Rc::new(move |at: usize, f: &dyn Fn(&mut Answer)| {
            if sending.get_untracked() {
                return;
            }
            answers.update(|a| f(&mut a[at]));
            global::<Drafts>().update(|d| _ = d.0.insert(address.clone(), (asks.clone(), answers.get_untracked())));
        })
    };
    let choose = {
        let (answer, send, asks) = (answer.clone(), send.clone(), asks.clone());
        Rc::new(move |at: usize, n: usize| {
            ui::felt(ui::Felt::Turned);
            let multi = asks[at].multi;
            answer(at, &|a| {
                let had = a.chosen.contains(&n);
                if !multi {
                    a.chosen.clear();
                    a.own.clear();
                }
                match had && !sole {
                    true => _ = a.chosen.remove(&n),
                    false => _ = a.chosen.insert(n),
                }
            });
            if sole {
                send(false);
            }
        })
    };
    // Nothing written, a number answers the only question; typed into
    // another field (what is looked for, ⌘K's), it is that field's.
    let keys = (crate::desk::on() && asks.len() == 1).then(|| {
        let (choose, all) = (choose.clone(), asks[0].options.len().min(9));
        dynamic(move || {
            if crate::terminal::draft().is_empty() {
                let when = if crate::terminal::holds_keys() { When::Always } else { When::NotEditing };
                for n in 0..all {
                    let choose = choose.clone();
                    on_key_with(&(n + 1).to_string(), KeyOptions { when, ..Default::default() }, move |_| choose(0, n));
                }
            }
            view()
        })
    });
    let numbers = keys.is_some();
    let of = asks.len();
    let blocks = asks.iter().enumerate().map(|(at, q)| {
        let (choose, write) = (choose.clone(), answer.clone());
        let options = q.options.iter().enumerate().map(|(n, o)| {
            let choose = choose.clone();
            let on = move || answers.with(|a| a[at].chosen.contains(&n));
            option(o, (at, n), (q.multi, numbers), on, move || choose(at, n))
        });
        let multi = q.multi;
        view()
            .gap(px(8.0))
            .px(px(14.0))
            .pt(px(12.0))
            .pb(px(12.0))
            .style_when(move || at > 0, |s| s.border_t(px(1.0)).border_color(theme::BORDER))
            .test_id(&format!("question:{}", at + 1))
            .children(over(q, (at, of)))
            .child(text(q.question.clone()).text_size(theme::BODY).line_height(px(22.0)).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
            .child(view().mx(px(-8.0)).gap(px(1.0)).children(options).child(own(at, answers, move |words| {
                write(at, &|a| {
                    a.own = words.to_owned();
                    if !multi && !words.trim().is_empty() {
                        a.chosen.clear();
                    }
                })
            })))
    });
    // What sends several: in the field's place, always in sight.
    let ends = ends(answers, sending, sole, send);
    if !sole {
        let whole = Under(Rc::new(move || ends().into_element()));
        under.set(Some(whole.clone()));
        cleanup(move || if under.with_untracked(|u| u.as_ref() == Some(&whole)) { under.set(None) });
        return view().test_id("options").opacity(move || if sending.get() { 0.6_f32 } else { 1.0 }).children(blocks).children(keys).into_element();
    }
    view().test_id("options").opacity(move || if sending.get() { 0.6_f32 } else { 1.0 }).children(blocks).child(ends().px(px(14.0)).pb(px(12.0))).children(keys).into_element()
}

/// What a question has in the field's place, while it is answered on its
/// card.
#[derive(Clone)]
pub struct Under(Rc<dyn Fn() -> AnyElement>);

impl PartialEq for Under {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Under {
    /// On the ground the field has.
    pub fn bar(&self) -> View {
        let desk = crate::desk::on();
        let bar = view().child((self.0)());
        crate::desk::column(if desk { bar.px(px(24.0 + 14.0)).pt(px(6.0)).pb(px(18.0)) } else { bar.px(px(16.0)).py(px(11.0)).bg(theme::CHROME).border_t(px(1.0)).border_color(theme::BORDER) })
    }
}

/// The ways out of the card: none of it answered, or all sent; what is
/// still to be answered, between them.
fn ends(answers: Signal<Vec<Answer>>, sending: Signal<bool>, sole: bool, send: Rc<impl Fn(bool) + 'static>) -> impl Fn() -> View {
    let left = move || answers.with(|a| a.iter().filter(|a| !a.given()).count());
    let ready = move || left() == 0;
    move || {
        let (skip, submit) = (send.clone(), send.clone());
        view()
            .flex_row()
            .items_center()
            .child(
                view()
                    .h(px(34.0))
                    .hit_slop(ui::reach(34.0))
                    .justify_center()
                    .map(ui::dims)
                    .role(AccessibilityRole::Button)
                    .test_id("questions-skip")
                    .disabled(move || sending.get())
                    .on_press(move || skip(true))
                    .child(text(t!("Skip")).text_size(theme::CALLOUT).font_weight(FontWeight::MEDIUM).text_color(theme::MUTED)),
            )
            .child(view().flex_1())
            .child(when(move || !sole && !ready(), move || text(move || t!("{} left", left())).pr(px(12.0)).text_size(theme::FOOTNOTE).text_color(theme::DIM)))
            // Pressed, one of a few is the answer: only one's own words
            // are still to be sent.
            .child(when(move || !sole || sending.get() || answers.with(|a| !a[0].own.trim().is_empty()), move || {
                let submit = submit.clone();
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(34.0))
                    .hit_slop(ui::reach(34.0))
                    .px(px(16.0))
                    .rounded(px(17.0))
                    .bg(move || theme::now(if ready() { theme::SOLID } else { theme::RAISED }))
                    .map(ui::dims)
                    .role(AccessibilityRole::Button)
                    .test_id("questions-send")
                    .disabled(move || sending.get() || !ready())
                    .on_press(move || submit(false))
                    .child(when(move || sending.get(), || ui::glyph("spinner", 13.0, theme::SOLID_FOREGROUND).animate_spin()))
                    .child(text(t!("Submit")).text_size(theme::CALLOUT).font_weight(FontWeight::SEMIBOLD).text_color(move || theme::now(if ready() { theme::SOLID_FOREGROUND } else { theme::DIM })))
            }))
    }
}

/// An option to press: round where one is chosen, square where several may
/// be.
fn option(o: &Choice, (at, n): (usize, usize), (multi, numbers): (bool, bool), on: impl Fn() -> bool + Copy + 'static, press: impl Fn() + 'static) -> View {
    let about = o.about.clone();
    view()
        .flex_row()
        .gap(px(10.0))
        .min_h(px(if crate::desk::on() { 36.0 } else { 44.0 }))
        .px(px(8.0))
        .py(px(if crate::desk::on() { 7.0 } else { 10.0 }))
        .rounded(px(10.0))
        .bg(move || if on() { theme::now(theme::HOVER) } else { Hsla::transparent_black() })
        .map(ui::lit)
        .role(if multi { AccessibilityRole::Checkbox } else { AccessibilityRole::Radio })
        .accessibility_state(move || AccessibilityState { selected: on(), ..Default::default() })
        .label(o.label.clone())
        .test_id(&if at == 0 { format!("option:{}", n + 1) } else { format!("option:{}:{}", at + 1, n + 1) })
        .on_press(press)
        .child(
            view()
                .mt(px(2.0))
                .w(px(18.0))
                .h(px(18.0))
                .rounded(px(if multi { 5.0 } else { 9.0 }))
                .items_center()
                .justify_center()
                .border_1()
                .border_color(move || theme::now(if on() { theme::ACCENT } else { theme::IDLE }))
                .bg(move || if on() { theme::now(theme::ACCENT) } else { Hsla::transparent_black() })
                .child(when(on, || ui::glyph("check", 11.0, theme::ACCENT_FOREGROUND))),
        )
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(text(o.label.clone()).text_size(theme::ROW).line_height(px(22.0)).text_color(theme::FOREGROUND))
                .children((!about.is_empty()).then(|| text(about).text_size(theme::FOOTNOTE).line_height(px(18.0)).text_color(theme::MUTED))),
        )
        .children(numbers.then(|| text((n + 1).to_string()).mt(px(3.0)).text_size(theme::CAPTION).font_family(theme::MONO).text_color(theme::DIM)))
}

/// Where the person's own answer to question `at` is written.
fn own(at: usize, answers: Signal<Vec<Answer>>, write: impl Fn(&str) + 'static) -> View {
    let words = move || answers.with(|a| a[at].own.clone());
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(8.0))
        .min_h(px(if crate::desk::on() { 36.0 } else { 44.0 }))
        .child(view().w(px(18.0)).items_center().child(ui::glyph("pencil", 14.0, theme::MUTED)))
        .child(
            input()
                .test_id(&format!("own:{}", at + 1))
                .flex_1()
                .auto_correct(false)
                .value(words)
                .on_change(move |t: &str| write(t))
                .placeholder(t!("Something else…"))
                .placeholder_color(move || theme::now(theme::DIM))
                .text_size(theme::ROW)
                .text_color(theme::FOREGROUND),
        )
}

/// What `c` asked, and what each was answered.
pub fn answered(c: &Call) -> View {
    let of = c.asks.len();
    let rows = c.asks.iter().enumerate().map(|(at, q)| {
        let said = c.answers.get(at).filter(|a| !a.is_empty()).cloned();
        view()
            .gap(px(5.0))
            .px(px(14.0))
            .py(px(10.0))
            .style_when(move || at > 0, |s| s.border_t(px(1.0)).border_color(theme::BORDER))
            .children(over(q, (at, of)))
            .child(text(q.question.clone()).text_size(theme::FOOTNOTE).line_height(px(19.0)).text_color(theme::MUTED))
            .child(match said {
                Some(said) => view()
                    .flex_row()
                    .gap(px(7.0))
                    .child(view().mt(px(4.0)).child(ui::glyph("check", 13.0, theme::DIM)))
                    .child(text(said).flex_1().text_size(theme::ROW).line_height(px(22.0)).text_color(theme::FOREGROUND)),
                None => view().child(text(t!("No answer")).text_size(theme::FOOTNOTE).text_color(theme::DIM)),
            })
    });
    view().rounded(px(14.0)).border_1().border_color(theme::BORDER).bg(theme::POPOVER).test_id("answered").children(rows)
}
