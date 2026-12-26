//! How large a conversation's words are: pinched, or set in Settings;
//! kept on the phone, the same for every conversation.

use crate::spot::Spot;
use crate::theme;
use nsh_base::{TextViewPart, TextViewParts};
use nsh_core::element::ClaimRequest;
use nsh_core::prelude::*;
use nsh_core::{TouchEvent, TouchPhase};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Times the usual size: the least and the most, and a step between.
const LEAST: f32 = 0.8;
const MOST: f32 = 1.8;
const STEP: f32 = 0.1;

/// While pinched, the words are laid out anew at most this often.
const LOOK: Duration = Duration::from_millis(80);

/// The nearest size there is to `scale`.
pub fn nearest(scale: f32) -> f32 {
    if scale.is_finite() { ((scale / STEP).round() * STEP).clamp(LEAST, MOST) } else { 1.0 }
}

/// One step larger or smaller than `scale`.
pub fn step(scale: f32, up: bool) -> f32 {
    nearest(scale + if up { STEP } else { -STEP })
}

pub fn percent(scale: f32) -> i32 {
    (scale * 100.0).round() as i32
}

/// `size` at `scale`.
pub fn of(size: Points, scale: Signal<f32>) -> impl Fn() -> Points + Clone + 'static {
    move || px((size.0 * scale.get() * 2.0).round() / 2.0)
}

/// The sizes a Markdown view gives its parts itself, at `scale` too: each
/// with its line's height (nsh-base's `text_view/view.rs`).
pub fn parts(scale: Signal<f32>) -> TextViewParts {
    use TextViewPart as P;
    let sized = [
        (P::Heading1, 27.0, 27.0 * 1.25),
        (P::Heading2, 20.0, 27.0),
        (P::Heading3, 17.0, 23.0),
        (P::Heading4, 15.0, 20.0),
        (P::Heading5, 15.0, 20.0),
        (P::Heading6, 15.0, 20.0),
        (P::CodeBlockCode, 13.0, 21.0),
        (P::Table, 14.0, 21.5),
        (P::TableHeaderCell, 13.0, 21.5),
    ];
    let sized = sized.into_iter().fold(TextViewParts::new(), |all, (part, size, line)| all.part(part, move |s| s.text_size(of(px(size), scale)).line_height(of(px(line), scale))));
    // The copy button floats over the code: a ground of its own.
    let sized = sized.part(P::CodeBlockHeader, |s| s.bg(theme::POPOVER).rounded(px(6.0)));
    // In a line of text: its height is the line's.
    [P::Code, P::Keyboard, P::Small].into_iter().fold(sized, |all, part| all.part(part, move |s| s.text_size(of(px(13.0), scale))))
}

/// `now`, or the size `wanted` once that is well past the middle between
/// two: fingers held still don't turn it back and forth.
fn turned(now: f32, wanted: f32) -> f32 {
    if (wanted - now).abs() < STEP * 0.65 { now } else { nearest(wanted) }
}

/// How far apart the fingers down are, if two are.
fn apart(e: &TouchEvent) -> Option<f32> {
    let lifted = matches!(e.phase, TouchPhase::End | TouchPhase::Cancel);
    let down: Vec<_> = e.points.iter().filter(|p| !lifted || !p.changed).map(|p| p.page).collect();
    match down[..] {
        [a, b] => Some((a.x.0 - b.x.0).hypot(a.y.0 - b.y.0).max(1.0)),
        _ => None,
    }
}

/// Two fingers going on: how far apart they began, the size then, the size
/// they ask for now, and when it last changed.
#[derive(Clone, Copy)]
struct Pinch {
    began: f32,
    from: f32,
    wanted: f32,
    looked: Instant,
}

/// `content`, what a scroll view holds, its words at `scale`, which two
/// fingers on it change as they go; what is read stays where it is
/// (`spot`). By its touches, not `pinch_value`: on Android a scroll view
/// lets nothing around it take a second finger, and a text under the first
/// one keeps it from what is inside. Claimed, the scroll view leaves them.
pub fn pinched(scale: Signal<f32>, spot: Rc<RefCell<Spot>>, content: View) -> View {
    let pinch = stored(None::<Pinch>);
    let to = move |wanted: f32| {
        let was = scale.get_untracked();
        let now = turned(was, wanted);
        if percent(now) != percent(was) {
            spot.borrow_mut().hold_resized();
            scale.set(now);
            crate::ui::felt(crate::ui::Felt::Turned);
        }
    };
    content
        .claim_touches(TouchClaim::on_start().capture().ask(|r: &ClaimRequest| {
            if r.event.gesture.active_touches == 2 {
                r.claim();
            }
        }))
        .on_touch(move |e: &TouchEvent| match (apart(e), pinch.get()) {
            (Some(began), None) => {
                let from = scale.get_untracked();
                pinch.replace(Some(Pinch { began, from, wanted: from, looked: Instant::now() }));
            }
            (Some(now), Some(p)) => {
                let wanted = p.from * now / p.began;
                let look = p.looked.elapsed() >= LOOK;
                pinch.replace(Some(Pinch { wanted, looked: if look { Instant::now() } else { p.looked }, ..p }));
                if look {
                    to(wanted);
                }
            }
            (None, Some(p)) => {
                pinch.replace(None);
                to(p.wanted);
            }
            (None, None) => {}
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_a_step_within_the_least_and_the_most() {
        assert_eq!([0.1, 0.96, 1.04, 1.06, 9.0, f32::NAN].map(nearest).map(percent), [80, 100, 100, 110, 180, 100]);
        assert_eq!(percent(step(1.0, true)), 110);
        assert_eq!(percent(step(1.0, false)), 90);
        assert_eq!(percent(step(step(MOST, true), true)), 180);
        // Fingers trembling between two sizes stay at the one they are at.
        assert_eq!([1.04, 1.06, 1.07, 0.94].map(|w| percent(turned(1.0, w))), [100, 100, 110, 100]);
        assert_eq!(percent(turned(1.1, 1.04)), 110);
        // Up and back by steps: as it was.
        assert_eq!(percent((0..5).fold((0..5).fold(1.0, |s, _| step(s, true)), |s, _| step(s, false))), 100);
    }
}
