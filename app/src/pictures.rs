//! A picture on the computer: fetched, and shown by itself.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::{theme, ui};
use nsh_core::prelude::*;
use std::time::Duration;

/// The most of a picture that is fetched to be shown.
const PICTURE_MOST: usize = 6 << 20;

/// What kind of picture `file` is, by its name.
pub fn picture_of(file: &str) -> Option<&'static str> {
    match file.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

/// The picture at `file` on computer `on`, and how many times as wide as
/// high; None till it is here, `Some(None)` where it can't be shown.
pub fn loaded(live: Live, on: Option<String>, file: String) -> Signal<Option<Option<(String, f32)>>> {
    let shown = signal(None);
    spawn(async move { shown.set(Some(fetched(live, on, file).await)) });
    shown
}

/// [`loaded`], once it is here.
pub async fn fetched(live: Live, on: Option<String>, file: String) -> Option<(String, f32)> {
    let mime = picture_of(&file)?;
    let there = live.there(on).ok()?;
    let most = PICTURE_MOST.to_string();
    let ran = off(async move { there.run(&["head", "-c", &most, &file], None, Duration::from_secs(30)).await }).await?.ok()?;
    let (w, h) = nsh_core::platform::clipboard::image_size(&ran.stdout).filter(|(w, h)| ran.ok() && ran.stdout.len() < PICTURE_MOST && *w > 0 && *h > 0)?;
    Some((nsh_core::platform::clipboard::data_uri(mime, &ran.stdout), w as f32 / h as f32))
}

/// A picture by itself.
pub fn picture_page(picture: &(String, f32)) -> nsh_core::element::NavPage {
    ui::page("").child(whole(picture))
}

/// The picture file at `file` on computer `on`, by itself.
pub fn picture_file(live: Live, on: Option<String>, name: String, file: String) -> nsh_core::element::NavPage {
    let shown = loaded(live, on, file);
    ui::page(name).child(dynamic(move || match shown.get() {
        Some(Some(picture)) => whole(&picture).into_element(),
        Some(None) => text(t!("Cannot preview this file (binary, too large, or unreadable)")).p(px(32.0)).text_size(theme::CALLOUT).text_color(theme::MUTED).text_center().into_element(),
        None => view().into_element(),
    }))
}

/// A picture as wide or as high as the screen; two fingers make it larger.
fn whole(picture: &(String, f32)) -> impl IntoElement {
    let (uri, wide) = picture.clone();
    // Under the header.
    let room = || {
        let (all, edges) = (window(), safe_area());
        (all.width.0, (all.height.0 - edges.top.0 - edges.bottom.0 - 56.0).max(100.0))
    };
    let width = move || {
        let (w, h) = room();
        w.min(h * wide)
    };
    scroll()
        .flex_1()
        .zoom_range(1.0, 6.0)
        .center_content(true)
        .mb(move || safe_area().bottom)
        .test_id("picture")
        .child(view().min_h(move || px(room().1)).items_center().justify_center().child(image(uri).w(move || px(width())).h(move || px(width() / wide)).object_fit(ResizeMode::Contain)))
}
