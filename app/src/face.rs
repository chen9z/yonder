//! A bot's face: a shape in a color, with two eyes that say how it is.
//! Each bot is given one not used yet, and the person may choose another
//! ([`host`]). The phone's own (`docs/adr/0061`).

use crate::i18n::t;
use crate::prefs::Prefs;
use crate::{theme, ui};
use nsh_core::color::rgb;
use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};

/// The shapes (`assets/chrome/face-*.svg`), each with how far under the
/// middle its eyes are, of its height.
const SHAPES: [(&str, f32); 8] =
    [("circle", 0.0), ("square", 0.0), ("hexagon", 0.0), ("cloud", 0.08), ("triangle", 0.13), ("pebble", 0.0), ("drop", 0.12), ("pill", 0.0)];
/// White eyes are seen on each, in the light and in the dark.
const COLORS: [u32; 8] = [0x3b7cf0, 0xee7327, 0x2a9f63, 0x8b5cf6, 0xe04f96, 0x1296a5, 0xdc4545, 0xbf8a0c];

/// A shape and a color, by their places above.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Face {
    pub shape: usize,
    pub color: usize,
}

impl Face {
    /// The shape and the color fewest of `taken` have.
    pub fn unlike(taken: &[Face]) -> Face {
        let least = |n: usize, of: fn(&Face) -> usize| (0..n).min_by_key(|i| taken.iter().filter(|f| of(f) == *i).count()).unwrap_or(0);
        Face { shape: least(SHAPES.len(), |f| f.shape), color: least(COLORS.len(), |f| f.color) }
    }
}

/// `face`, `size` wide; its eyes shut while it isn't running (no
/// `status`), wide while it needs the person.
pub fn face(face: impl Fn() -> Face + 'static, status: impl Fn() -> Option<&'static str> + 'static, size: f32) -> View {
    let looks = computed(move || (face(), status()));
    let picture = move |name: String| image(ui::asset(&format!("chrome/{name}.svg"))).absolute().top(px(0.0)).left(px(0.0)).w(px(size)).h(px(size));
    view().w(px(size)).h(px(size)).flex_shrink(0.0).child(dynamic(move || {
        let (face, status) = looks.get();
        let (shape, down) = SHAPES[face.shape % SHAPES.len()];
        let eyes = match status {
            None => "shut",
            Some("blocked") => "wide",
            Some(_) => "open",
        };
        view()
            .w(px(size))
            .h(px(size))
            .opacity(if status.is_none() { 0.45 } else { 1.0 })
            .child(picture(format!("face-{shape}")).tint_color(rgb(COLORS[face.color % COLORS.len()])))
            .child(picture(format!("eyes-{eyes}")).tint_color(rgb(0xffffff)).translate_y(px(size * down)))
    }))
}

/// Whose face is being chosen: the computer, the bot.
#[derive(Clone, Default, PartialEq)]
struct Choosing(Option<(String, String)>);

/// Asks for another face for computer `id`'s `bot`.
pub fn choose(id: &str, bot: &str) {
    dismiss_keyboard();
    global::<Choosing>().set(Choosing(Some((id.to_owned(), bot.to_owned()))));
}

/// The sheet a face is chosen on, over every page: each press is it.
pub fn host() -> impl IntoElement {
    let prefs = use_context::<Prefs>().expect("prefs");
    let choosing = global::<Choosing>();
    let close = move || choosing.set(Choosing(None));
    ui::bottom_sheet().open(move || Some(choosing.with(|c| c.0.is_some()))).on_close(close).on_cancel(close).child(dynamic(move || {
        let Some((id, bot)) = choosing.get().0 else { return view().into_element() };
        let now = {
            let (id, bot) = (id.clone(), bot.clone());
            computed(move || prefs.face(&id, &bot))
        };
        let set = move |to: Face| {
            ui::felt(ui::Felt::Turned);
            prefs.set_face(&id, &bot, to);
        };
        let (shaped, colored) = (set.clone(), set);
        // A choice: round it, a ring while it is the one.
        let choice = |chosen: Memo<bool>, label: String, inside: View| {
            view()
                .w(px(68.0))
                .h(px(60.0))
                .rounded(px(16.0))
                .items_center()
                .justify_center()
                .border_2()
                .border_color(move || if chosen.get() { theme::now(theme::ACCENT) } else { rgb(0).to_hsla().alpha(0.0) })
                .active(|s| s.bg(theme::HOVER))
                .role(AccessibilityRole::Button)
                .accessibility_state(move || AccessibilityState { selected: chosen.get(), ..Default::default() })
                .label(label)
                .child(inside)
        };
        let grid = |cells: Vec<View>| view().flex_row().flex_wrap().justify_center().gap(px(8.0)).max_w(px(304.0)).self_center().children(cells);
        let heading = |s: &'static str| text(s).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::DIM).text_center();
        let shapes = (0..SHAPES.len()).map(|shape| {
            let set = shaped.clone();
            choice(computed(move || now.get().shape == shape), t!("Shape {}", shape + 1), face(move || Face { shape, ..now.get() }, || Some("idle"), 40.0))
                .test_id(&format!("face-shape:{shape}"))
                .on_press(move || set(Face { shape, ..now.get_untracked() }))
        });
        let colors = (0..COLORS.len()).map(|color| {
            let set = colored.clone();
            choice(computed(move || now.get().color == color), t!("Color {}", color + 1), view().w(px(32.0)).h(px(32.0)).rounded(px(16.0)).bg(rgb(COLORS[color])))
                .test_id(&format!("face-color:{color}"))
                .on_press(move || set(Face { color, ..now.get_untracked() }))
        });
        let name = choosing.with_untracked(|c| c.0.as_ref().map(|c| c.1.clone())).unwrap_or_default();
        view()
            .w_full()
            .child(
                ui::sheet_panel()
                    .test_id("face")
                    .pb(move || px(safe_area().bottom.0 + 20.0))
                    .gap(px(12.0))
                    .child(ui::grabber())
                    .child(view().items_center().gap(px(8.0)).pt(px(8.0)).child(face(move || now.get(), || Some("idle"), 84.0)).child(text(name).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND)))
                    .child(heading(t!("Shape")))
                    .child(grid(shapes.collect()))
                    .child(heading(t!("Color")))
                    .child(grid(colors.collect())),
            )
            .into_element()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_is_given_a_face_unlike_the_others() {
        let mut taken = Vec::new();
        for _ in 0..SHAPES.len() {
            let next = Face::unlike(&taken);
            assert!(taken.iter().all(|f: &Face| f.shape != next.shape && f.color != next.color), "{taken:?} {next:?}");
            taken.push(next);
        }
        // One chosen by hand is taken too.
        assert_eq!(Face::unlike(&[Face { shape: 0, color: 1 }]), Face { shape: 1, color: 0 });
    }
}
