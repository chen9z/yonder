//! The app's small parts: bars, buttons, rows, dots and the dialogs that
//! ask for a word or a yes.

use crate::i18n::t;
use crate::theme;
use nsh_base::{alert_dialog, dialog};
use nsh_base::input;
use nsh_core::prelude::*;
use nsh_core::Checked;

/// A row of the app's own top bar, under the status bar.
pub fn top_bar() -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .pt(move || px(safe_area().top.0))
        .px(px(4.0))
        .min_h(move || px(48.0 + safe_area().top.0))
        .bg(theme::CHROME)
        .border_b_1()
        .border_color(theme::BORDER)
}

/// Room around a press target `high` tall that a touch still reaches it
/// in, up to 44 pt: drawn small, pressed as a whole button.
pub fn reach(high: f32) -> EdgeInsets {
    let y = px(((44.0 - high) / 2.0).max(0.0));
    Edges { top: y, right: px(0.0), bottom: y, left: px(0.0) }
}

/// Where the keyboard is, as Tab moves it.
fn at_focus(v: View) -> View {
    v.focus_visible(|s| s.outline(px(2.0)).outline_color(theme::ACCENT))
}

/// Something pressed with no ground of its own: lit under the pointer, and
/// more as it is pressed.
pub fn lit(v: View) -> View {
    at_focus(v.hover(|s| s.bg(theme::HOVER)).active(|s| s.bg(if crate::desk::on() { theme::SELECTED } else { theme::HOVER })))
}

/// One with a ground, or words alone: fainter.
pub fn dims(v: View) -> View {
    at_focus(v.hover(|s| s.opacity(0.8)).active(|s| s.opacity(0.6)))
}

/// What a press does, by the pointer resting on it, and its keys.
pub fn tip(what: impl IntoReactive<SharedString>, keys: &'static str) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .h(px(26.0))
        .rounded(px(7.0))
        .bg(theme::POPOVER)
        .border_1()
        .border_color(theme::BORDER)
        .shadow_md()
        .child(text(what).text_size(theme::CAPTION).text_color(theme::FOREGROUND))
        .children((!keys.is_empty()).then(|| text(keys).text_size(theme::CAPTION).text_color(theme::DIM)))
}

/// A square press target with one of the lists' glyphs (`assets/chrome`).
pub fn icon_button(icon: &'static str, label: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .w(px(44.0))
        .h(px(44.0))
        .rounded(px(10.0))
        .items_center()
        .justify_center()
        .map(lit)
        .active(|s| s.scale(PRESSED))
        .transition()
        .duration(QUICK)
        .role(AccessibilityRole::Button)
        .label(label)
        .tooltip(tip(label, ""))
        .on_press(press)
        .child(glyph(icon, 22.0, theme::FOREGROUND))
}

/// How long a press's or a switch's change takes, in ms.
pub const QUICK: f32 = 140.0;
/// How long the layout takes to settle (a group folds, a row moves), in ms.
pub const SETTLE: f32 = 240.0;
/// How small a button goes while pressed.
pub const PRESSED: f32 = 0.92;

/// The next change of the layout moves into place rather than jumps: what
/// goes fades, what stays slides. Call it just before the change.
pub fn smoothly() {
    use nsh_core::{LayoutAnimation, LayoutCurve, LayoutTransition};
    animate_layout(LayoutAnimation::all(LayoutTransition::new(LayoutCurve::EaseInEaseOut, SETTLE)));
}

/// What a finger feels: a message gone, something stopped, a menu that
/// came up under it, another one chosen by a swipe, what didn't work. As
/// the phone's own touch feedback is set.
#[derive(Clone, Copy)]
pub enum Felt {
    Sent,
    Stopped,
    Held,
    Turned,
    Failed,
}

pub fn felt(what: Felt) {
    use nsh_core::{Haptic, HapticImpact, HapticNotification};
    haptic(match what {
        Felt::Sent => Haptic::Impact(HapticImpact::Light),
        Felt::Stopped => Haptic::Impact(HapticImpact::Medium),
        Felt::Held => Haptic::Impact(HapticImpact::Heavy),
        Felt::Turned => Haptic::Selection,
        Felt::Failed => Haptic::Notification(HapticNotification::Error),
    });
}

/// A fold's chevron: down while open, turned right while folded.
pub fn chevron(open: impl Fn() -> bool + 'static, size: f32) -> impl IntoElement {
    glyph("chevron-down", size, theme::DIM).rotate(move || deg(if open() { 0.0 } else { -90.0 })).transition_transform().duration(SETTLE)
}

/// On or off, taking effect at once: a track the thumb slides along, in
/// the accent while on. (NSH's `switch` leaves its look to the app.)
pub fn toggle(on: Signal<bool>, label: &'static str) -> View {
    view()
        .w(px(44.0))
        .h(px(26.0))
        .p(px(3.0))
        .rounded(px(13.0))
        .flex_shrink(0.0)
        .bg(move || if on.get() { theme::now(theme::ACCENT) } else { theme::now(theme::INPUT) })
        .transition_colors()
        .duration(QUICK)
        .role(AccessibilityRole::Switch)
        .label(label)
        .accessibility_state(move || AccessibilityState { checked: Some(if on.get() { Checked::True } else { Checked::False }), ..Default::default() })
        .hit_slop(EdgeInsets::all(px(10.0)))
        .on_press(move || on.update(|o| *o = !*o))
        .child(
            view()
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(10.0))
                .bg(rgb(0xffffff))
                .translate_x(move || px(if on.get() { 18.0 } else { 0.0 }))
                .transition_transform()
                .duration(QUICK),
        )
}

/// What an [`action_row`] does: leads to a page, does something here, or
/// does something that loses something.
#[derive(Clone, Copy, PartialEq)]
pub enum Act {
    Go,
    Do,
    Lose,
}

/// A list row that is pressed: its words in the color of what it does, a
/// chevron where it leads to a page.
pub fn action_row(title: &'static str, act: Act, press: impl Fn() + 'static) -> View {
    let color = match act {
        Act::Go => theme::FOREGROUND,
        Act::Do => theme::ACCENT,
        Act::Lose => theme::BLOCKED,
    };
    view()
        .flex_row()
        .items_center()
        .px(px(16.0))
        .h(px(52.0))
        .map(lit)
        .role(AccessibilityRole::Button)
        .label(title)
        .on_press(press)
        .child(text(title).flex_1().text_size(theme::ROW).text_color(color).number_of_lines(1))
        .child(when(move || act == Act::Go, || glyph("chevron-right", 16.0, theme::DIM)))
}

/// The main action of a page.
pub fn button(label: impl IntoReactive<String> + 'static, press: impl Fn() + 'static) -> View {
    busy_button(label, || false, press)
}

/// The main action, turning while what it started goes on (`busy`, its
/// label saying what).
pub fn busy_button(label: impl IntoReactive<String> + 'static, busy: impl Fn() -> bool + 'static, press: impl Fn() + 'static) -> View {
    let label = label.into_reactive();
    view()
        .flex_row()
        .gap(px(10.0)) 
        .h(px(48.0))
        .px(px(20.0))
        .rounded(px(12.0))
        .items_center()
        .justify_center()
        .bg(theme::SOLID)
        .active(|s| s.opacity(0.8).scale(0.97))
        .transition()
        .duration(QUICK)
        .role(AccessibilityRole::Button)
        .on_press(press)
        .child(when(busy, || glyph("spinner", 16.0, theme::SOLID_FOREGROUND).animate_spin()))
        .child(text(move || label.get()).text_size(theme::BODY).font_weight(FontWeight::SEMIBOLD).text_color(theme::SOLID_FOREGROUND))
}

/// A quieter action.
pub fn ghost_button(label: &'static str, press: impl Fn() + 'static) -> View {
    view()
        .h(px(44.0))
        .px(px(16.0))
        .rounded(px(12.0))
        .items_center()
        .justify_center()
        .border_1()
        .border_color(theme::BORDER)
        .active(|s| s.bg(theme::HOVER).scale(0.97))
        .transition()
        .duration(QUICK)
        .role(AccessibilityRole::Button)
        .label(label)
        .on_press(press)
        .child(text(label).text_size(theme::ROW).text_color(theme::FOREGROUND))
}

/// A file the app ships, by its path under `assets/`.
pub fn asset(path: &str) -> String {
    format!("asset:/@{}/{path}", env!("CARGO_PKG_NAME"))
}

/// One of the lists' glyphs (herdr-app's), in `color`.
pub fn glyph(name: &str, size: f32, color: AdaptiveColor) -> nsh_core::element::Image {
    image(asset(&format!("chrome/{name}.svg"))).w(px(size)).h(px(size)).flex_shrink(0.0).tint_color(color)
}

/// What runs, as its icon from herdr-app's program table: a one-color
/// glyph takes the text's color, a picture keeps its own. Nothing for a
/// program without one.
pub fn program_icon(program: impl Fn() -> serde_json::Value + 'static, size: f32) -> impl IntoElement {
    let icon = computed(move || {
        let p = program();
        p["icon"].as_str().map(|i| (i.to_owned(), p["tint"].as_bool().unwrap_or(true)))
    });
    dynamic(move || match icon.get() {
        Some((icon, tint)) => {
            let picture = image(asset(&icon)).w(px(size)).h(px(size)).flex_shrink(0.0);
            if tint { picture.tint_color(theme::FOREGROUND).into_element() } else { picture.into_element() }
        }
        None => view().into_element(),
    })
}

/// A status's color, faint: what a badge sits on.
pub fn faint(color: AdaptiveColor) -> impl Fn() -> Hsla {
    move || Hsla { a: 0.15, ..theme::now(color) }
}

/// An agent's status as the desktop's lists draw it: working turns, done
/// is a dot, idle a ring, and blocked says "Needs you", or `!` where a
/// heading already says it (`compact`).
// Adapted from herdr-app defaults/mods/agents/main.js, Apache-2.0.
pub fn status_mark(status: impl Fn() -> Option<&'static str> + 'static, compact: impl Fn() -> bool + 'static) -> impl IntoElement {
    let shown = computed(move || (status(), compact()));
    dynamic(move || match shown.get() {
        (Some("working"), _) => glyph("spinner", 12.0, theme::WORKING).mx(px(1.0)).animate_spin().into_element(),
        (Some("blocked"), true) => view()
            .w(px(14.0))
            .h(px(14.0))
            .rounded(px(4.0))
            .bg(faint(theme::BLOCKED))
            .items_center()
            .justify_center()
            .child(text("!").text_size(theme::SMALL).font_weight(FontWeight::BOLD).text_color(theme::BLOCKED))
            .into_element(),
        (Some("blocked"), false) => view()
            .px(px(6.0))
            .h(px(18.0))
            .rounded(px(5.0))
            .bg(faint(theme::BLOCKED))
            .justify_center()
            .child(text(t!("Needs you")).text_size(theme::SMALL).font_weight(FontWeight::SEMIBOLD).text_color(theme::BLOCKED))
            .into_element(),
        // Idle is the usual: nothing to say, as on the tabs and spaces.
        (Some("idle") | None, _) => view().w(px(7.0)).h(px(7.0)).mx(px(3.0)).into_element(),
        (Some(word), _) => view().w(px(7.0)).h(px(7.0)).mx(px(3.0)).rounded(px(3.5)).bg(theme::status(word)).into_element(),
    })
}

/// A tab's status as the desktop's tabs say it: turning while it works,
/// a dot when it needs you or is done, else nothing.
pub fn tab_status(status: impl Fn() -> Option<&'static str> + 'static) -> impl IntoElement {
    let shown = computed(status);
    dynamic(move || match shown.get() {
        Some("working") => glyph("spinner", 12.0, theme::WORKING).animate_spin().into_element(),
        Some(word @ ("blocked" | "done")) => view().w(px(6.0)).h(px(6.0)).rounded(px(3.0)).bg(theme::status(word)).into_element(),
        _ => view().into_element(),
    })
}

/// The spaces' colors, as the desktop gives them out.
// Adapted from herdr-app defaults/mods/spaces/main.js, Apache-2.0.
pub const MARKS: [u32; 6] = [0x22a99a, 0xe3814f, 0x5b8def, 0x8b7cf6, 0x3fae6a, 0xd9649a];

/// A space's mark: its first letter on its color.
pub fn space_mark(name: impl Fn() -> String + 'static, color: impl Fn() -> usize + 'static) -> View {
    view()
        .w(px(22.0))
        .h(px(22.0))
        .rounded(px(6.0))
        .flex_shrink(0.0)
        .bg(move || rgb(MARKS[color() % MARKS.len()]))
        .items_center()
        .justify_center()
        .child(
            text(move || name().chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "?".into()))
                .text_size(theme::CAPTION)
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(0xffffff)),
        )
}

/// A space's mark with what runs there on its corner: how an agent or a
/// terminal is listed (Agents, Jump to a terminal).
pub fn space_badge(name: impl Fn() -> String + 'static, color: impl Fn() -> usize + 'static, program: impl Fn() -> serde_json::Value + 'static) -> View {
    view().child(space_mark(name, color)).child(
        view()
            .absolute()
            .right(px(-5.0))
            .bottom(px(-5.0))
            .p(px(1.5))
            .rounded(px(5.0))
            .bg(theme::POPOVER)
            .child(program_icon(program, 11.0)),
    )
}

/// A sheet from the bottom, swiped down or tapped beside to close.
pub fn bottom_sheet() -> nsh_base::SheetElement {
    nsh_base::sheet().close_on_swipe(true).backdrop_class("bg-black/40")
}

/// `inside`, over every page while `open`: a sheet from the bottom; on the
/// desktop a panel in the middle, as what is looked for is. `inside`
/// scrolls by itself.
pub fn over(open: impl Fn() -> bool + Copy + 'static, close: impl Fn() + Copy + 'static, inside: impl Fn() -> AnyElement + Clone + 'static) -> impl IntoElement {
    if crate::desk::on() {
        return when(open, move || {
            on_key_with("escape", KeyOptions { when: nsh_core::keymap::When::Always, ..Default::default() }, move |_| close());
            view()
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .items_center()
                .justify_center()
                .bg(rgba(0x00000026))
                .test_id("over-out")
                .on_press(close)
                .child(
                    view()
                        .w(px(560.0))
                        .max_w(move || window().width - px(48.0))
                        .pt(px(18.0))
                        .pb(px(18.0))
                        .rounded(px(14.0))
                        .overflow_hidden()
                        .bg(theme::POPOVER)
                        .border_1()
                        .border_color(theme::BORDER)
                        .shadow_xl()
                        .on_press(|| {})
                        .child(inside()),
                )
        })
        .into_element();
    }
    bottom_sheet().open(move || Some(open())).on_close(close).on_cancel(close).child(view().w_full().child(sheet_panel().pb(move || px(safe_area().bottom.0 + 16.0)).child(grabber().mb(px(12.0))).child(inside()))).into_element()
}

/// On the desktop, over the words selected, at `chosen` in the view it is
/// in: the press `id` that quotes them. It goes with them as they scroll.
pub fn by_words(chosen: Signal<Option<Bounds<Points>>>, id: &'static str, quote: impl Fn() + 'static) -> View {
    let spot = element_ref();
    let at = move |of: fn(Bounds<Points>) -> Points| move || chosen.get().map_or(px(0.0), of);
    let press = view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(30.0))
        .px(px(11.0))
        .rounded(px(9.0))
        .bg(theme::POPOVER)
        .border_1()
        .border_color(theme::BORDER)
        .shadow_md()
        .active(|s| s.opacity(0.7))
        .role(AccessibilityRole::Button)
        .label(t!("Quote the selected words"))
        .test_id(id)
        .on_press(quote)
        .child(glyph("text-quote", 13.0, theme::MUTED))
        .child(text(t!("Quote")).text_size(theme::FOOTNOTE).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND));
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .pointer_events(PointerEvents::BoxNone)
        .child(view().element_ref(&spot).absolute().pointer_events(PointerEvents::None).top(at(|b| b.origin.y)).left(at(|b| b.origin.x)).w(at(|b| b.size.width)).h(at(|b| b.size.height)))
        .child(overlay().anchor(&spot).placement(Placement::Top).offset(px(6.0)).child(press))
}

/// A bottom sheet's panel: as wide as the window up to 560 pt, centered,
/// its top rounded. What goes in, and the room under it, the caller's.
pub fn sheet_panel() -> View {
    view().w_full().max_w(px(560.0)).self_center().rounded_t(px(18.0)).bg(theme::CHROME).pt(px(8.0))
}

/// The bar on a sheet's top that says it pulls down.
pub fn grabber() -> View {
    view().w(px(36.0)).h(px(4.0)).rounded(px(2.0)).bg(theme::BORDER).self_center()
}

/// `inside` at most `wide` across, cut short. In a row as wide as what it
/// holds (a strip that scrolls) a text's own `max_w` cuts the text, but
/// the row still takes the text's whole width (nsh 0.4): a box doesn't.
pub fn at_most(wide: f32, inside: impl IntoElement) -> View {
    view().max_w(px(wide)).child(inside)
}

/// A count on a corner of what it counts (agents waiting), in `color`;
/// placed by the caller, touches go through it.
pub fn badge(count: impl Fn() -> usize + 'static, color: impl Fn() -> Hsla + 'static) -> View {
    view()
        .absolute()
        .min_w(px(16.0))
        .h(px(16.0))
        .px(px(4.0))
        .rounded(px(8.0))
        .items_center()
        .justify_center()
        .bg(color)
        .pointer_events(PointerEvents::None)
        .child(text(move || count().to_string()).text_size(theme::SMALL).text_color(theme::SOLID_FOREGROUND))
}

/// An agent's status as a dot (nothing when it has none).
pub fn dot(status: impl Fn() -> Option<&'static str> + 'static) -> View {
    let status = std::rc::Rc::new(status);
    let shown = status.clone();
    view()
        .w(px(8.0))
        .h(px(8.0))
        .rounded(px(4.0))
        .bg(move || match shown() {
            Some(word) => theme::now(theme::status(word)),
            None => Hsla::transparent_black(),
        })
}

/// A labeled field of a form; `keyboard` says what it takes (a host or a
/// user name: `Url`, which keeps a pinyin or kana keyboard from composing).
pub fn field(label: &'static str, value: Signal<String>, keyboard: KeyboardType) -> View {
    let focused = signal(false);
    view()
        .gap(px(6.0))
        .child(text(label).text_size(theme::FOOTNOTE).text_color(theme::MUTED))
        .child(
            input()
                .test_id(&label.to_lowercase())
                .keyboard_type(keyboard)
                .value(move || value.get())
                .on_change(move |t: &str| value.set(t.to_owned()))
                .on_focus(move || focused.set(true))
                .on_blur(move || focused.set(false))
                .auto_capitalize(AutoCapitalize::None)
                .auto_correct(false)
                .rounded(px(10.0))
                .border_1()
                .border_color(move || if focused.get() { theme::now(theme::ACCENT) } else { theme::now(theme::INPUT) })
                .bg(theme::BACKGROUND)
                .px(px(12.0))
                .h(px(46.0))
                .text_size(theme::BODY)
                .text_color(theme::FOREGROUND)
                .placeholder_color(move || theme::now(theme::DIM)),
        )
}

/// A list row: a title, what it is under it, and what it leads to.
pub fn row(title: impl Fn() -> String + 'static, detail: impl Fn() -> String + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(16.0))
        .min_h(px(56.0))
        .py(px(8.0))
        .map(lit)
        .child(
            view()
                .flex_1()
                .gap(px(2.0))
                .child(text(title).text_size(theme::ROW).text_color(theme::FOREGROUND).number_of_lines(1))
                .child(text(detail).text_size(theme::CAPTION).text_color(theme::MUTED).number_of_lines(1)),
        )
}

/// A group's heading over its card, the same on Agents and Spaces: the
/// fold's chevron, its title in `ink`, how many, then what the caller adds
/// at its end. A tap folds the group (the caller's `on_press`).
pub fn group_heading(open: impl Fn() -> bool + 'static, title: impl Fn() -> String + 'static, ink: impl Fn() -> Hsla + 'static, count: impl Fn() -> usize + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .mx(theme::INSET)
        .mt(px(10.0))
        .pl(px(10.0))
        .pr(px(4.0))
        .h(px(36.0))
        .rounded(px(8.0))
        .map(lit)
        .role(AccessibilityRole::Button)
        .child(chevron(open, 12.0))
        .child(text(title).flex_shrink(1.0).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(ink).number_of_lines(1))
        .child(text(move || count().to_string()).text_size(theme::CAPTION).text_color(theme::DIM))
        .child(view().flex_1())
}

/// A row's line on its card, above it, from where its words start (after
/// a 22 pt mark): for rows that move on their own (a space dragged).
pub fn row_line() -> View {
    view().absolute().top(px(0.0)).left(px(46.0)).right(px(0.0)).h(px(1.0)).bg(theme::BORDER)
}

/// What a card's rows need said, under it in small words.
pub fn card_footer(said: &'static str) -> View {
    view().px(px(32.0)).pt(px(8.0)).child(text(said).text_size(theme::CAPTION).line_height(px(17.0)).text_color(theme::DIM))
}

/// A card's heading, in line with its rows' words.
pub fn card_heading(title: &'static str) -> View {
    view()
        .px(px(32.0))
        .pt(px(22.0))
        .pb(px(8.0))
        .child(text(title).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::DIM))
}

/// A card, for what goes on it.
pub fn on_card() -> View {
    view().mx(theme::INSET).rounded(theme::CARD_RADIUS).overflow_hidden().bg(theme::POPOVER).border_1().border_color(theme::BORDER)
}

/// Where there is nothing yet: what would be here (`icon`), that there is
/// none, and `how` it comes, when that needs saying.
pub fn empty(icon: &'static str, said: impl Fn() -> String + 'static, how: &'static str) -> View {
    view()
        .items_center()
        .px(px(32.0))
        .py(px(56.0))
        .gap(px(6.0))
        .child(view().w(px(52.0)).h(px(52.0)).mb(px(8.0)).rounded(px(26.0)).bg(theme::RAISED).items_center().justify_center().child(glyph(icon, 22.0, theme::MUTED)))
        .child(text(said).text_size(theme::ROW).font_weight(FontWeight::MEDIUM).text_color(theme::FOREGROUND).text_center())
        .children((!how.is_empty()).then(|| text(how).max_w(px(320.0)).text_size(theme::FOOTNOTE).line_height(px(19.0)).text_color(theme::MUTED).text_center()))
}

/// Rows that go together, on a card, a line between each from where their
/// words start (after a row's glyph).
pub fn card(rows: Vec<View>) -> View {
    let last = rows.len().saturating_sub(1);
    on_card().children(rows.into_iter().enumerate().map(move |(at, row)| {
        view().child(row).children((at < last).then(|| view().h(px(1.0)).ml(px(50.0)).bg(theme::BORDER)))
    }))
}

/// A section's heading in a list.
pub fn heading(title: impl Fn() -> String + 'static) -> View {
    view()
        .px(px(16.0))
        .pt(px(18.0))
        .pb(px(6.0))
        .child(text(title).text_size(theme::CAPTION).font_weight(FontWeight::SEMIBOLD).text_color(theme::DIM))
}

/// A page pushed over the workspace, its header in the app's colors (the
/// system's own is light whatever the app is).
pub fn page(title: impl IntoReactive<SharedString>) -> nsh_core::element::NavPage {
    page_with(title, view())
}

/// [`page`], with `corner` at the right of its header. The desktop has no
/// header of its own: [`crate::desk::head`] is it.
pub fn page_with(title: impl IntoReactive<SharedString>, corner: impl IntoElement) -> nsh_core::element::NavPage {
    let page = nsh_base::nav_page();
    let page = if crate::desk::on() { page.header(crate::desk::head(title, corner)) } else { page.title(title).header_right(corner) };
    page
        .status_bar(theme::status_bar)
        .header_style_with(|s| s.bg(theme::CHROME).text_color(theme::FOREGROUND).tint_color(theme::FOREGROUND))
        .bg(theme::CANVAS)
        .pl(move || safe_area().left)
        .pr(move || safe_area().right)
}

/// What covers the bottom of the screen: the keyboard (which counts the
/// system's bar under it) or, without one, that bar.
pub fn bottom_inset() -> Points {
    keyboard_height().max(safe_area().bottom)
}

/// A terminal's title as a narrow screen shows it: no spinner, no
/// invisible characters, and no leading marker like Codex's
/// `[ ! ] Action Required | ` (its status says as much).
pub fn title(raw: &str) -> String {
    let shown: String = herdc_engine::shown_title(raw)
        .chars()
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}'))
        .collect();
    let shown = shown.trim();
    match shown.split_once(" | ") {
        Some((marker, rest)) if marker.starts_with('[') && !rest.trim().is_empty() => rest.trim().to_owned(),
        _ => shown.to_owned(),
    }
}

/// Before panes close (one, or a tab's): an agent among them working or
/// waiting is asked about first, a phone being easy to mistap. Whether
/// to go on.
pub async fn close_ok(panes: &[herdc_engine::PaneView], tab: bool) -> bool {
    let Some(p) = panes.iter().find(|p| matches!(p.status, Some("working" | "blocked"))) else { return true };
    let (who, how) = (title(&p.title), crate::i18n::tr(p.status.unwrap_or_default()));
    if tab {
        confirm(t!("Close tab?"), &t!("{} is {}. Closing the tab ends it.", who, how), t!("Close")).await
    } else {
        confirm(t!("Close pane?"), &t!("{} is {}. Closing the pane ends it.", who, how), t!("Close")).await
    }
}

/// Asks yes or no; true for yes.
pub async fn confirm(title: &str, message: &str, yes: &str) -> bool {
    let answer = alert_dialog()
        .title(title.to_owned())
        .description(message.to_owned())
        .cancel("no", t!("Cancel"))
        .destructive("yes", yes.to_owned())
        .show()
        .await;
    answer.ok().and_then(|a| a.action).is_some_and(|a| a == "yes")
}

/// Asks yes or no where yes loses nothing (trusting, going on); true for yes.
pub async fn agree(title: &str, message: &str, yes: &str) -> bool {
    let answer = alert_dialog()
        .title(title.to_owned())
        .description(message.to_owned())
        .cancel("no", t!("Cancel"))
        .action("yes", yes.to_owned())
        .show()
        .await;
    answer.ok().and_then(|a| a.action).is_some_and(|a| a == "yes")
}

/// A question that wants words: shown while `asking` holds one.
#[derive(Clone, Debug, PartialEq)]
pub struct Prompt {
    pub title: String,
    pub placeholder: String,
    pub value: String,
    pub done: &'static str,
    /// Words not to show (a password).
    pub masked: bool,
    /// More than a name: several lines, kept as a draft under this
    /// ([`crate::terminal::keep_draft`]) till whoever asked lets it go.
    pub kept: Option<String>,
}

/// The dialog of [`Prompt`]s: `answer` gets the words (None: cancelled).
pub fn name_prompt(value: String) -> Prompt {
    Prompt { title: t!("Rename").into(), placeholder: t!("Display name").into(), value, done: t!("OK"), masked: false, kept: None }
}

pub fn prompt_dialog(asking: Signal<Option<Prompt>>, answer: impl Fn(Option<String>) + 'static) -> impl IntoElement {
    let answer = std::rc::Rc::new(answer);
    when(move || asking.with(Option::is_some), move || {
        let p = asking.get_untracked().expect("a prompt");
        let words = signal(p.value.clone());
        let finish = {
            let answer = answer.clone();
            move |given: Option<String>| {
                asking.set(None);
                answer(given);
            }
        };
        let finish = std::rc::Rc::new(finish);
        let (cancel, submit, done) = (finish.clone(), finish.clone(), finish.clone());
        let (long, kept) = (p.kept.is_some(), p.kept.clone());
        dialog().animation(ModalAnimation::Fade).on_cancel(move || cancel(None)).child(
            view()
                .flex_1()
                .bg(rgba(0x00000066))
                .items_center()
                .justify_center()
                .pb(move || px(keyboard_height().0))
                .child(
                    view()
                        .w(px(320.0))
                        .gap(px(14.0))
                        .p(px(20.0))
                        .rounded(px(16.0))
                        .bg(theme::POPOVER)
                        .border_1()
                        .border_color(theme::BORDER)
                        .on_press(|| {})
                        .child(text(p.title.clone()).text_size(theme::HEADLINE).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND))
                        .child(
                            input()
                                .test_id("prompt")
                                .masked(p.masked)
                                .value(move || words.get())
                                .on_change(move |t: &str| {
                                    words.set(t.to_owned());
                                    if let Some(who) = &kept {
                                        crate::terminal::keep_draft(who, t);
                                    }
                                })
                                .on_submit(move |t: &str| {
                                    if !long {
                                        submit(Some(t.to_owned()));
                                    }
                                })
                                .multiline(long)
                                .placeholder(p.placeholder.clone())
                                .placeholder_color(move || theme::now(theme::DIM))
                                .auto_focus(true)
                                .auto_correct(long)
                                .auto_capitalize(if long { AutoCapitalize::Sentences } else { AutoCapitalize::None })
                                .return_key_type(if long { ReturnKeyType::Default } else { ReturnKeyType::Done })
                                .rounded(px(10.0))
                                .border_1()
                                .border_color(theme::INPUT)
                                .px(px(12.0))
                                .text_size(theme::BODY)
                                .text_color(theme::FOREGROUND)
                                .map(|field| if long { field.py(px(10.0)).line_height(px(22.0)).min_h(px(96.0)).max_h(move || px(window().height.0 * 0.3)) } else { field.h(px(44.0)) }),
                        )
                        .child(
                            view()
                                .flex_row()
                                .justify_end()
                                .gap(px(8.0))
                                .child(ghost_button(t!("Cancel"), {
                                    let finish = finish.clone();
                                    move || finish(None)
                                }))
                                .child(button(p.done.to_owned(), move || done(Some(words.get_untracked())))),
                        ),
                ),
        )
    })
}

/// `title` without one of `names` at its start or end, and what joins it
/// there (` | `, ` - `, ` · `): what an agent adds of where it works
/// (`π - nova`), where the space already says it.
pub fn without(title: &str, names: &[String]) -> String {
    for name in names.iter().filter(|n| !n.is_empty()) {
        if title == name {
            return String::new();
        }
        for join in [" | ", " - ", " – ", " — ", " · ", ": "] {
            let rest = title.strip_suffix(&format!("{join}{name}")).or_else(|| title.strip_prefix(&format!("{name}{join}")));
            if let Some(rest) = rest {
                return rest.trim().to_owned();
            }
        }
    }
    title.to_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn titles_lose_the_space_s_name() {
        let names = ["nova".to_owned(), "nova".to_owned()];
        let without = |t: &str| super::without(t, &names);
        assert_eq!(without("π - nova"), "π");
        assert_eq!(without("nova"), "");
        assert_eq!(without("检查输入框回车键缺失 | nova"), "检查输入框回车键缺失");
        assert_eq!(without("nova · notes"), "notes");
        assert_eq!(without("nova2 | fix"), "nova2 | fix");
        assert_eq!(super::without("Fix it", &[]), "Fix it");
    }

    #[test]
    fn titles_lose_markers_and_what_cannot_be_seen() {
        assert_eq!(super::title("[ ! ] Action Required | Create notes\u{feff}\u{feff}"), "Create notes");
        assert_eq!(super::title("\u{2733} Fix the build"), "Fix the build");
        assert_eq!(super::title("a | b"), "a | b");
        assert_eq!(super::title("[x] | "), "[x] |");
    }
}
