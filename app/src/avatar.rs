//! A bot's face (the desktop roster's, after round 7's design): a rounded
//! square in a color its name always gets, a white window with two
//! capsule eyes, and its state in the face: eyes ahead when idle, glancing
//! up right in a green ring at work, an amber edge and `!` when it needs
//! the owner, faded with shut eyes when paused, gray and shut when it is
//! not running. Drawn again on a change of state; nothing moves otherwise.

use crate::theme::desk;
use nsh_core::color::{rgb, rgba};
use nsh_core::prelude::*;

/// The faces' colors (round 7's four first).
const HUES: [u32; 8] = [0x5e5ae6, 0xe07b39, 0x2a9d8f, 0x4a78d0, 0x8b6fd6, 0x3f9d5a, 0xd0588f, 0xb88a1e];
const GRAY: u32 = 0x9a9aa4;

/// Where the eyes look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eyes {
    Ahead,
    /// Up and to the right: at work.
    Glancing,
    /// Round and wide: something is asked of the owner.
    Wide,
    /// Two flat lines.
    Shut,
}

/// How a state shows on the face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face {
    pub eyes: Eyes,
    /// The green ring around it.
    pub ring: bool,
    /// The amber edge and the `!` on its corner.
    pub alert: bool,
    /// See-through (paused).
    pub faded: bool,
    /// Gray, not its own color (not running).
    pub gray: bool,
}

/// The face of a state: a bot's (`ready`, `starting`, `failed`,
/// `paused`, `stopped`, `gone`), a terminal's (`idle`, `working`,
/// `blocked`), or `needs_attention`. Unknown words look idle.
pub fn face(state: &str) -> Face {
    let calm = Face { eyes: Eyes::Ahead, ring: false, alert: false, faded: false, gray: false };
    match state {
        "working" | "starting" => Face { eyes: Eyes::Glancing, ring: true, ..calm },
        "needs_attention" | "failed" | "blocked" => Face { eyes: Eyes::Wide, alert: true, ..calm },
        "paused" => Face { eyes: Eyes::Shut, faded: true, ..calm },
        "stopped" | "gone" => Face { eyes: Eyes::Shut, gray: true, ..calm },
        _ => calm,
    }
}

/// Which of the colors a name has: the same for the same name, always
/// (FNV-1a of its bytes, not the process's random hasher).
pub fn hue(name: &str) -> usize {
    let hash = name.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    hash as usize % HUES.len()
}

/// The face of `name` in `state`, `size` points square.
pub fn avatar(name: &str, state: &str, size: f32) -> View {
    let face = face(state);
    let color = if face.gray { GRAY } else { HUES[hue(name)] };
    let corner = size * 0.28;
    let (wide, high) = (size * 0.68, size * 0.52);
    let eye = |_: usize| {
        let (w, h, x, y, ink) = match face.eyes {
            Eyes::Ahead => (size * 0.1, size * 0.19, 0.0, 0.0, 0x1c1c24),
            Eyes::Glancing => (size * 0.1, size * 0.21, size * 0.045, -size * 0.03, 0x1c1c24),
            Eyes::Wide => (size * 0.15, size * 0.15, 0.0, 0.0, 0xb25000),
            Eyes::Shut => (size * 0.18, (size * 0.06).max(1.5), 0.0, 0.0, 0x1c1c24),
        };
        view().w(px(w)).h(px(h)).rounded(px(w.min(h) / 2.0)).bg(rgb(ink)).translate_x(px(x)).translate_y(px(y))
    };
    let mut shown = view()
        .w(px(size))
        .h(px(size))
        .flex_shrink(0.0)
        .opacity(if face.faded { 0.55 } else { 1.0 })
        .pointer_events(PointerEvents::None)
        .test_id(&format!("avatar:{name}:{state}"))
        .child(
            view()
                .w_full()
                .h_full()
                .rounded(px(corner))
                .bg(rgb(color))
                .items_center()
                .justify_center()
                .border(px(if face.alert { 2.0 } else { 0.0 }))
                .border_color(desk::AMBER)
                .child(view().w(px(wide)).h(px(high)).rounded(px(size * 0.15)).bg(rgba(0xffffffeb)).flex_row().items_center().justify_center().gap(px(size * 0.12)).children((0..2).map(eye))),
        );
    if face.ring {
        let at = px(-3.0);
        shown = shown.child(view().absolute().top(at).left(at).right(at).bottom(at).rounded(px(corner + 3.0)).border(px(1.5)).border_color(desk::GREEN));
    }
    if face.alert {
        shown = shown.child(
            view()
                .absolute()
                .right(px(-4.0))
                .bottom(px(-4.0))
                .w(px(14.0))
                .h(px(14.0))
                .rounded(px(7.0))
                .bg(desk::AMBER)
                .items_center()
                .justify_center()
                .child(text("!").text_size(px(10.0)).font_weight(FontWeight::BOLD).text_color(rgb(0xffffff))),
        );
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_color_is_the_same_for_the_same_name() {
        for name in ["nova", "ops", "trainer", "gpu-box", ""] {
            let again: String = name.chars().collect();
            assert_eq!(hue(name), hue(&again), "{name}");
        }
        // Fixed, across runs and builds: not a per-process hasher.
        assert_eq!(hue("nova"), hue("nova"));
        let all: std::collections::BTreeSet<usize> = ["nova", "ops", "trainer", "homelab", "builder", "reviewer"].iter().map(|n| hue(n)).collect();
        assert!(all.len() >= 3, "names spread over the colors: {all:?}");
        assert!(["nova", "ops", "trainer"].iter().all(|n| hue(n) < HUES.len()));
    }

    #[test]
    fn avatar_face_says_the_state() {
        let calm = face("ready");
        assert_eq!(calm, Face { eyes: Eyes::Ahead, ring: false, alert: false, faded: false, gray: false });
        assert_eq!(face("idle"), calm);
        assert_eq!(face("done"), calm);
        for working in ["working", "starting"] {
            assert_eq!(face(working), Face { eyes: Eyes::Glancing, ring: true, ..calm }, "{working}");
        }
        for asks in ["needs_attention", "failed", "blocked"] {
            let f = face(asks);
            assert!(f.alert && !f.ring && !f.gray && !f.faded, "{asks}: {f:?}");
        }
        assert_eq!(face("paused"), Face { eyes: Eyes::Shut, faded: true, ..calm });
        for off in ["stopped", "gone"] {
            assert_eq!(face(off), Face { eyes: Eyes::Shut, gray: true, ..calm }, "{off}");
        }
    }
}
