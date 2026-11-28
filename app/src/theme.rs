//! Herdr's look: graphite in the dark, paper in the light, and the chrome
//! around them stepped from the terminal's background as herdr-app steps
//! it, so the phone and the desktop look like one app. Colors are
//! adaptive: the platform switches them with the appearance natively; a
//! canvas takes [`now`] of one.
//!
//! Adapted from herdr-app `src/settings.rs` (`GRAPHITE`, `PAPER`,
//! `resolve`), Apache-2.0.

use herdc_term::{Palette, Rgb};
use serde::{Deserialize, Serialize};
use nsh_core::color::{rgb, rgba};
use nsh_core::prelude::*;

const fn mix(a: u32, b: u32, t: f32) -> u32 {
    let mut out = 0;
    let mut shift = 0;
    while shift <= 16 {
        let (x, y) = (((a >> shift) & 255) as f32, ((b >> shift) & 255) as f32);
        out |= ((x * (1.0 - t) + y * t + 0.5) as u32) << shift;
        shift += 8;
    }
    out
}

const fn tone(light: u32, dark: u32) -> AdaptiveColor {
    AdaptiveColor { light: rgb(light).to_hsla(), dark: rgb(dark).to_hsla() }
}

const fn tone_a(light: u32, dark: u32) -> AdaptiveColor {
    AdaptiveColor { light: rgba(light).to_hsla(), dark: rgba(dark).to_hsla() }
}

const GRAPHITE_BG: u32 = 0x17191d;
const GRAPHITE_ANSI: [u32; 16] = [
    0x45484f, 0xdc8c95, 0xa6bd91, 0xd8be87, 0x96b2d7, 0xb5a2ce, 0x8cbdc3, 0xd2d4d9, 0x818793, 0xf0a5ad, 0xbad5a2, 0xead2a1, 0xb0cbef,
    0xcbb7e6, 0xa4d5db, 0xf0f0f2,
];
const PAPER_BG: u32 = 0xffffff;
const PAPER_ANSI: [u32; 16] = [
    0x25272c, 0xc62a2a, 0x1a7f37, 0x8f5d00, 0x1f62d0, 0x7a45c8, 0x0f6f74, 0x5f6068, 0x7b7e87, 0xd1242f, 0x1f883d, 0x9a6700, 0x0969da,
    0x8250df, 0x1b7c83, 0x111214,
];
/// The interface's text on each (not the terminal's).
const DARK_FG: u32 = 0xeeeeef;
const LIGHT_FG: u32 = 0x1b1b1e;
const WARM: u32 = 0xe8e8e2;

/// Behind terminals.
/// Light or dark as chosen in Settings: the phone's, unless one is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    #[default]
    System,
    Light,
    Dark,
}

impl Look {
    /// Asked of the platform: the colors here and its own controls follow.
    pub fn apply(self) {
        set_color_scheme(match self {
            Look::System => Appearance::System,
            Look::Light => Appearance::Light,
            Look::Dark => Appearance::Dark,
        });
    }
}

/// The status bar's icons, dark on light and light on dark: the
/// platform's own follow the phone, not the app.
pub fn status_bar() -> nsh_core::StatusBarSetting {
    nsh_core::StatusBarSetting::default().foreground(if dark() { nsh_core::StatusBarStyle::Light } else { nsh_core::StatusBarStyle::Dark })
}

pub const BACKGROUND: AdaptiveColor = tone(PAPER_BG, GRAPHITE_BG);
/// Bars and sidebars.
pub const CHROME: AdaptiveColor = tone(mix(PAPER_BG, WARM, 0.6), mix(GRAPHITE_BG, 0, 0.32));
/// Behind cards and lists.
pub const CANVAS: AdaptiveColor = tone(mix(PAPER_BG, WARM, 0.2), mix(GRAPHITE_BG, 0, 0.16));
/// Dialogs and sheets.
pub const POPOVER: AdaptiveColor = tone(PAPER_BG, mix(GRAPHITE_BG, 0xffffff, 0.06));
pub const RAISED: AdaptiveColor = tone(mix(PAPER_BG, 0, 0.035), mix(GRAPHITE_BG, 0xffffff, 0.09));
pub const HOVER: AdaptiveColor = tone_a(0x0000000c, 0xffffff0e);
pub const SELECTED: AdaptiveColor = tone_a(0x00000012, 0xffffff17);
pub const BORDER: AdaptiveColor = tone_a(0x00000017, 0xffffff18);
pub const INPUT: AdaptiveColor = tone_a(0x00000026, 0xffffff24);
pub const FOREGROUND: AdaptiveColor = tone(LIGHT_FG, DARK_FG);
pub const MUTED: AdaptiveColor = tone(mix(PAPER_BG, LIGHT_FG, 0.66), mix(GRAPHITE_BG, DARK_FG, 0.6));
pub const DIM: AdaptiveColor = tone(mix(PAPER_BG, LIGHT_FG, 0.46), mix(GRAPHITE_BG, DARK_FG, 0.38));
pub const ACCENT: AdaptiveColor = tone(PAPER_ANSI[4], GRAPHITE_ANSI[4]);
pub const ACCENT_FOREGROUND: AdaptiveColor = tone(PAPER_BG, GRAPHITE_BG);
/// The main action's button.
pub const SOLID: AdaptiveColor = tone(LIGHT_FG, DARK_FG);
pub const SOLID_FOREGROUND: AdaptiveColor = tone(0xffffff, mix(GRAPHITE_BG, 0, 0.28));
/// Lines a diff adds and removes, and their rows.
pub const ADDED: AdaptiveColor = tone(PAPER_ANSI[2], GRAPHITE_ANSI[2]);
pub const REMOVED: AdaptiveColor = tone(PAPER_ANSI[1], GRAPHITE_ANSI[1]);
pub const ADDED_ROW: AdaptiveColor = tone(mix(PAPER_BG, PAPER_ANSI[2], 0.12), mix(GRAPHITE_BG, GRAPHITE_ANSI[2], 0.14));
pub const REMOVED_ROW: AdaptiveColor = tone(mix(PAPER_BG, PAPER_ANSI[1], 0.12), mix(GRAPHITE_BG, GRAPHITE_ANSI[1], 0.14));
pub const WORKING: AdaptiveColor = tone(0x9a6700, 0xe5c07b);
pub const BLOCKED: AdaptiveColor = tone(0xc93c2c, 0xf0705f);
pub const DONE: AdaptiveColor = tone(0x2f6fe4, 0x76a8ff);
pub const IDLE: AdaptiveColor = tone(mix(PAPER_BG, LIGHT_FG, 0.38), mix(GRAPHITE_BG, DARK_FG, 0.38));

/// What an agent's status word shows as.
pub fn status(word: &str) -> AdaptiveColor {
    match word {
        "working" => WORKING,
        "blocked" => BLOCKED,
        "done" => DONE,
        _ => IDLE,
    }
}

/// One color of an adaptive pair for the appearance shown (reactive).
pub fn now(color: AdaptiveColor) -> Hsla {
    if dark() { color.dark } else { color.light }
}

/// The terminal palette for the appearance shown (reactive).
pub fn palette() -> Palette {
    let hex = |c: u32| Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    if dark() {
        Palette {
            foreground: hex(0xd2d4d9),
            background: hex(GRAPHITE_BG),
            cursor: hex(0xd2d4d9),
            selection: hex(0x394454),
            ansi: GRAPHITE_ANSI.map(hex),
        }
    } else {
        Palette {
            foreground: hex(0x25272c),
            background: hex(PAPER_BG),
            cursor: hex(0x25272c),
            selection: hex(0xcfdcf5),
            ansi: PAPER_ANSI.map(hex),
        }
    }
}

pub fn rgb_of(c: Rgb) -> Hsla {
    rgb(((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32).to_hsla()
}

/// The terminal's font family.
pub const MONO: &str = "monospace";

// The words' sizes, by what they are (after Apple's text styles, a step
// smaller: a phone of terminals). One role, one size, on every page.
/// A page's own title (home, the computers).
pub const TITLE: Points = px(20.0);
/// A sheet's or a dialog's title.
pub const HEADLINE: Points = px(18.0);
/// What is typed, and the choices and buttons on sheets.
pub const BODY: Points = px(16.0);
/// A list row's title.
pub const ROW: Points = px(15.0);
/// Words beside a title or inside a row; small buttons.
pub const CALLOUT: Points = px(14.0);
/// Notes, empty lists, what went wrong.
pub const FOOTNOTE: Points = px(13.0);
/// Under a row's title; headings, times, footers.
pub const CAPTION: Points = px(12.0);
/// Badges, counts, the bottom bar's labels.
pub const SMALL: Points = px(11.0);

/// A card's room from the screen's edge, and its corners.
pub const INSET: Points = px(16.0);
pub const CARD_RADIUS: Points = px(14.0);

/// The desktop app's own (macOS, [`crate::desktop`]): round 7's palette,
/// light and dark, its compact type and 4 pt spacing. The phone keeps the
/// ones above. What the window's later parts (U2–U4) use is here too.
#[allow(dead_code)]
pub mod desk {
    use super::{tone, AdaptiveColor};
    use nsh_core::prelude::*;

    /// The middle's canvas.
    pub const BG: AdaptiveColor = tone(0xffffff, 0x18191d);
    /// The roster and the right column.
    pub const WING: AdaptiveColor = tone(0xf5f5f7, 0x131417);
    /// Folded steps, event cards, code.
    pub const BG2: AdaptiveColor = tone(0xf7f7f8, 0x212329);
    /// A row under the pointer; the owner's own words.
    pub const BG3: AdaptiveColor = tone(0xefeff2, 0x2a2d35);
    /// The roster's picked row.
    pub const SEL: AdaptiveColor = tone(0xe5e5ec, 0x323640);
    /// Between columns, round cards; round fields and buttons.
    pub const LINE: AdaptiveColor = tone(0xeaeaef, 0x2a2d36);
    pub const LINE2: AdaptiveColor = tone(0xd8d8e0, 0x3b3f4c);
    /// Words; what is said beside them; times and placeholders.
    pub const INK: AdaptiveColor = tone(0x1c1c21, 0xeeeef2);
    pub const INK2: AdaptiveColor = tone(0x5a5a63, 0xa8acb8);
    pub const INK3: AdaptiveColor = tone(0x8a8a94, 0x787c8a);
    pub const ACCENT: AdaptiveColor = tone(0x524ed2, 0x8e8bff);
    pub const ACCENT_TINT: AdaptiveColor = tone(0xf1f0fd, 0x252447);
    /// A solid button's own (white words on it).
    pub const ACCENT_SOLID: AdaptiveColor = tone(0x524ed2, 0x5b57e0);
    pub const ON_ACCENT: AdaptiveColor = tone(0xffffff, 0xffffff);
    /// At work, checked, done.
    pub const GREEN: AdaptiveColor = tone(0x289856, 0x48c77e);
    pub const GREEN_TINT: AdaptiveColor = tone(0xeaf7ef, 0x193326);
    /// Needs the owner.
    pub const AMBER: AdaptiveColor = tone(0xb26200, 0xf0b254);
    pub const AMBER_TINT: AdaptiveColor = tone(0xfff6e8, 0x382a14);
    /// Failed past retrying; dangerous.
    pub const RED: AdaptiveColor = tone(0xc9372c, 0xf27263);
    pub const RED_TINT: AdaptiveColor = tone(0xfdf0ef, 0x3b1d1b);

    /// A page header's name.
    pub const TITLE: Points = px(15.0);
    /// What is said and typed, and its line.
    pub const BODY: Points = px(14.0);
    pub const BODY_LINE: Points = px(21.5);
    /// A roster row's name, a card's title.
    pub const ROW: Points = px(13.5);
    /// Buttons, folded steps, lines that help.
    pub const CALLOUT: Points = px(13.0);
    /// Under a name: its state and machine.
    pub const CAPTION: Points = px(12.0);
    /// Group headings, times, key caps.
    pub const SMALL: Points = px(11.5);

    /// The 4 pt grid.
    pub const S4: Points = px(4.0);
    pub const S8: Points = px(8.0);
    pub const S12: Points = px(12.0);
    pub const S16: Points = px(16.0);
    pub const S20: Points = px(20.0);
    pub const S24: Points = px(24.0);
    pub const S32: Points = px(32.0);

    /// Key caps; buttons, fields and rows; cards; the field to write in.
    pub const R_KEY: Points = px(6.0);
    pub const R_ROW: Points = px(8.0);
    pub const R_CARD: Points = px(12.0);
    pub const R_INPUT: Points = px(14.0);

    /// The roster's width and the headers' height (one line across).
    pub const SIDEBAR: f32 = 228.0;
    pub const HEADER: f32 = 52.0;
}
