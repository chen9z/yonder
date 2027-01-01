//! Files: the focused folder as a tree, folders opened as they are tapped,
//! git's marks on the files; a file's text a tap away, highlighted as its
//! name says. Read only, as the desktop's files mod is.

use crate::i18n::t;
use crate::live::{off, Live};
use crate::nav::{self, Route};
use crate::{theme, ui};
use herdc_engine::tools::files::{self, Listing, Preview, PER_FOLDER, TOTAL};
use herdc_engine::tools::transcript::named::{leads, linked, tidied, Found, Named};
use herdc_engine::tools::Place;
use herdc_engine::Note;
use nsh_base::{editor, EditorScrollBeyond, TextViewLinkPressEvent};
use nsh_core::element::NavPage;
use nsh_core::prelude::*;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Duration;

/// How often the tree is read again (the desktop also watches local
/// folders; through a core there is nothing to watch).
const EVERY: Duration = Duration::from_secs(10);

/// One row of the tree.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// Under the folder, `/` between parts.
    path: String,
    name: String,
    depth: usize,
    dir: bool,
    open: bool,
    mark: Option<char>,
}

#[derive(Clone, Copy)]
struct Tree {
    /// Read folders by path ("" the top).
    folders: Signal<HashMap<String, Listing>>,
    /// Folders opened, the top always.
    open: Signal<BTreeSet<String>>,
    marks: Signal<HashMap<String, char>>,
    error: Signal<Option<String>>,
    read: Signal<bool>,
}

impl Tree {
    fn rows(&self, root: &str) -> Vec<Row> {
        let mut rows = Vec::new();
        self.folders.with(|folders| {
            self.open.with(|open| {
                self.marks.with(|marks| walk(folders, open, marks, root, "", 0, &mut rows));
            })
        });
        rows
    }

    /// Whether some folder was cut short.
    fn limited(&self) -> bool {
        self.folders.with(|f| f.values().any(|l| l.limited)) || self.folders.with(|f| f.values().map(|l| l.entries.len()).sum::<usize>() >= TOTAL)
    }
}

fn walk(folders: &HashMap<String, Listing>, open: &BTreeSet<String>, marks: &HashMap<String, char>, root: &str, at: &str, depth: usize, rows: &mut Vec<Row>) {
    let Some(listing) = folders.get(at) else { return };
    for e in &listing.entries {
        if rows.len() >= TOTAL || depth > 40 {
            return;
        }
        let path = if at.is_empty() { e.name.clone() } else { format!("{at}/{}", e.name) };
        let is_open = e.dir && open.contains(&path);
        let mark = (!e.dir).then(|| marks.get(&format!("{root}/{path}")).copied()).flatten();
        rows.push(Row { path: path.clone(), name: e.name.clone(), depth, dir: e.dir, open: is_open, mark });
        if is_open {
            walk(folders, open, marks, root, &path, depth + 1, rows);
        }
    }
}

pub fn files_page(live: Live, place: Place) -> NavPage {
    let tree = Tree { folders: signal(HashMap::new()), open: signal(BTreeSet::from([String::new()])), marks: signal(HashMap::new()), error: signal(None), read: signal(false) };
    let root = place.folder.clone();
    let rows = {
        let root = root.clone();
        computed(move || tree.rows(&root))
    };
    {
        let (live, place) = (live.clone(), place.clone());
        spawn(nav::while_looked_at(Route::Files(place.clone()), EVERY, move || {
            let (live, place) = (live.clone(), place.clone());
            async move { refresh(&live, &place, tree).await }
        }));
    }
    let title = root.rsplit('/').find(|p| !p.is_empty()).unwrap_or("/").to_owned();
    // Pulled down, read again now rather than in up to 10 s.
    let refreshing = signal(false);
    let pulled = {
        let (live, place) = (live.clone(), place.clone());
        move || {
            refreshing.set(true);
            let (live, place) = (live.clone(), place.clone());
            spawn(async move {
                refresh(&live, &place, tree).await;
                refreshing.set(false);
            });
        }
    };
    ui::page(title).child(
        view()
            .flex_1()
            .bg(theme::CANVAS)
            // The list stops above the system's bar (the note on the limit,
            // if shown, reaches under it).
            .pb(move || px(if tree.limited() { 0.0 } else { safe_area().bottom.0 }))
            .child(
                list(move || rows.with(Vec::len), move |at| {
                    let (live, place) = (live.clone(), place.clone());
                    let row = move || rows.with(|r| r.get(at.index()).cloned());
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .mx(px(8.0))
                        .pl(move || px(6.0 + row().map_or(0, |r| r.depth) as f32 * 16.0))
                        .pr(px(10.0))
                        .h(px(if crate::desk::on() { 34.0 } else { 44.0 }))
                        .rounded(px(10.0))
                        .hover(|s| s.bg(theme::HOVER))
                        .active(|s| s.bg(theme::HOVER))
                        .role(AccessibilityRole::Button)
                        .label(move || row().map(|r| r.name).unwrap_or_default())
                        .accessibility_state(move || AccessibilityState {
                            expanded: row().filter(|r| r.dir).map(|r| r.open),
                            ..Default::default()
                        })
                        .on_press(move || {
                            let Some(r) = row() else { return };
                            if r.dir {
                                toggle(&live, &place, tree, r.path);
                            } else {
                                nav::push(Route::File { place: place.clone(), path: r.path, line: None, heading: None });
                            }
                        })
                        // A folder's chevron (a file's room for one), then what it is.
                        .child(dynamic(move || match row() {
                            Some(Row { dir: true, open, .. }) => ui::glyph(if open { "chevron-down" } else { "chevron-right" }, 12.0, theme::DIM).mx(px(1.0)).into_element(),
                            _ => view().w(px(14.0)).into_element(),
                        }))
                        .child(dynamic(move || match row() {
                            Some(Row { dir: true, open, .. }) => ui::glyph(if open { "folder-open" } else { "folder" }, 17.0, theme::MUTED).mr(px(4.0)).into_element(),
                            _ => ui::glyph("file", 17.0, theme::DIM).mr(px(4.0)).into_element(),
                        }))
                        .child(
                            text(move || row().map(|r| r.name).unwrap_or_default())
                                .flex_1()
                                .text_size(theme::ROW)
                                .text_color(theme::FOREGROUND)
                                .number_of_lines(1),
                        )
                        .child(
                            text(move || row().and_then(|r| r.mark).map(String::from).unwrap_or_default())
                                .font_family(theme::MONO)
                                .text_size(theme::FOOTNOTE)
                                .text_color(move || theme::now(mark_color(row().and_then(|r| r.mark)))),
                        )
                })
                .estimated_item_size(px(if crate::desk::on() { 34.0 } else { 44.0 }))
                .refreshing(move || refreshing.get())
                .on_refresh(pulled)
                .empty(
                    ui::empty(
                        "folder",
                        move || match tree.error.get() {
                            Some(e) => e,
                            None if !tree.read.get() => t!("Loading files…").into(),
                            None => t!("No files").into(),
                        },
                        "",
                    ),
                )
                .flex_1(),
            )
            .child(when(move || tree.limited(), || {
                view()
                    .px(px(16.0))
                    .py(px(8.0))
                    .pb(move || px(safe_area().bottom.0 + 8.0))
                    .bg(theme::RAISED)
                    .child(text(t!("File list limited to {} entries per folder and {} total", PER_FOLDER, TOTAL)).text_size(theme::CAPTION).text_color(theme::MUTED))
            })),
    )
}

pub fn mark_color(mark: Option<char>) -> AdaptiveColor {
    match mark {
        Some('A') => theme::ADDED,
        Some('D' | 'U') => theme::REMOVED,
        Some(_) => theme::WORKING,
        None => theme::MUTED,
    }
}

/// Reads the open folders again, the top first, and the marks.
async fn refresh(live: &Live, place: &Place, tree: Tree) {
    let there = match live.there(place.on.clone()) {
        Ok(there) => there,
        Err(e) => return tree.error.set(Some(e)),
    };
    let open: Vec<String> = tree.open.get_untracked().into_iter().collect();
    for path in open {
        if !tree.open.with_untracked(|o| o.contains(&path)) {
            continue;
        }
        load(&there, place, tree, path).await;
    }
    let (there2, root) = (there.clone(), place.folder.clone());
    if let Some(marks) = off(async move { files::marks(&there2, &root).await }).await {
        tree.marks.set(marks);
    }
    tree.read.set(true);
}

/// Reads one folder, keeping within [`TOTAL`] with the others.
async fn load(there: &herdc_engine::tools::There, place: &Place, tree: Tree, path: String) {
    let full = if path.is_empty() { place.folder.clone() } else { format!("{}/{path}", place.folder) };
    let there = there.clone();
    let Some(read) = off(async move { files::list(&there, &full).await }).await else { return };
    match read {
        Ok(mut listing) => {
            // Opened, then closed while it was read: not wanted any more.
            if !tree.open.with_untracked(|o| o.contains(&path)) {
                return;
            }
            let used: usize = tree.folders.with_untracked(|f| f.iter().filter(|(p, _)| **p != path).map(|(_, l)| l.entries.len()).sum());
            let room = PER_FOLDER.min(TOTAL.saturating_sub(used));
            if listing.entries.len() > room {
                listing.entries.truncate(room);
                listing.limited = true;
            }
            tree.folders.update(|f| drop(f.insert(path.clone(), listing)));
            if path.is_empty() {
                tree.error.set(None);
            }
        }
        // A folder that went away closes; the top says why.
        Err(e) if path.is_empty() => tree.error.set(Some(e)),
        Err(_) => close(tree, &path),
    }
}

fn toggle(live: &Live, place: &Place, tree: Tree, path: String) {
    if tree.open.with_untracked(|o| o.contains(&path)) {
        return close(tree, &path);
    }
    tree.open.update(|o| {
        o.insert(path.clone());
    });
    let Ok(there) = live.there(place.on.clone()) else { return };
    let place = place.clone();
    spawn(async move { load(&there, &place, tree, path).await });
}

/// Closes a folder and every one under it.
fn close(tree: Tree, path: &str) {
    let under = |p: &str| p == path || p.strip_prefix(path).is_some_and(|r| r.starts_with('/'));
    tree.open.update(|o| o.retain(|p| !under(p)));
    tree.folders.update(|f| f.retain(|p, _| !under(p)));
}

/// The page of the file at `path`: from `/`, in its own folder, else in
/// `place`'s; ending in `/`, the folder's.
pub fn route(place: Place, path: String, line: Option<u32>) -> Route {
    let Some((folder, name)) = path.strip_prefix('/').and(path.rsplit_once('/')) else {
        return Route::File { place, path, line, heading: None };
    };
    let place = Place { folder: if folder.is_empty() { "/" } else { folder }.to_owned(), ..place };
    if name.is_empty() {
        Route::Files(place)
    } else {
        Route::File { place, path: name.to_owned(), line, heading: None }
    }
}

/// `route`, a file's, at its `heading`.
pub fn headed(route: Route, heading: Option<&str>) -> Route {
    match route {
        Route::File { place, path, line: None, .. } => Route::File { place, path, line: None, heading: heading.filter(|h| !h.is_empty()).map(str::to_owned) },
        route => route,
    }
}

/// A press on a link in what computer `on` wrote (in folder `base`, for a
/// file's): a file of its opens on its page here, a folder on Files;
/// another link outside the app.
pub fn press_link(on: Option<String>, base: Option<String>) -> impl Fn(&TextViewLinkPressEvent) + Clone + 'static {
    move |e| match linked(&e.url, base.as_deref()) {
        Some((path, line)) => nav::push(headed(route(Place { on: on.clone(), folder: "/".into() }, path, line), e.url.split_once('#').map(|(_, h)| crate::note::decoded(h)).as_deref())),
        None if !e.url.starts_with('#') => drop(open_url(e.url.to_string())),
        None => {}
    }
}

/// A press on a link in a conversation.
pub type Press = Rc<dyn Fn(&TextViewLinkPressEvent)>;

/// [`Press`] for what an agent on computer `on` wrote: a file it names is
/// looked for there, `whence` (its folder, and those it used by that name)
/// said as it is pressed.
pub fn press_named(live: Live, on: Option<String>, whence: impl Fn(&str) -> (String, Vec<String>) + 'static) -> Press {
    let looking = Rc::new(Cell::new(false));
    Rc::new(move |e| {
        let (path, line) = match leads(&e.url) {
            Some(Named::Page(url)) => return drop(open_url(url)),
            Some(Named::Record(id)) => return crate::matters::look_at(&live, &id),
            Some(Named::File(path, line)) => (path, line),
            None => return,
        };
        if looking.replace(true) {
            return;
        }
        let (live, on, looking, (cwd, used)) = (live.clone(), on.clone(), looking.clone(), whence(&path));
        live.clone().outlive(async move {
            let found = match live.there(on.clone()) {
                Ok(there) => {
                    let path = path.clone();
                    off(async move { files::find(&there, &cwd, &path, &used).await }).await.unwrap_or_else(|| Err(String::new()))
                }
                Err(e) => Err(e),
            };
            looking.set(false);
            match found {
                Ok(Found::At(at)) => nav::push(route(Place { on, folder: "/".into() }, tidied(&at), line)),
                Ok(Found::Many(n)) => live.say(Note::info(t!("{} files are named so", n), path)),
                Ok(Found::Nowhere) => live.say(Note::info(t!("No such file on its computer"), path)),
                // No `sh` there: its own page says what of it.
                Err(_) if path.starts_with('/') => nav::push(route(Place { on, folder: "/".into() }, path, line)),
                Err(e) => live.say(Note::error(t!("Can't look for it"), e)),
            }
        });
    })
}

/// What else can be done with a file shown: its source or how it reads
/// (`reading`, of Markdown), its text (all of it, or `cut`) and its path
/// copied.
fn more(live: &Live, full: String, words: Option<SharedString>, cut: bool, reading: Option<Signal<bool>>) {
    let live = live.clone();
    spawn(async move {
        use crate::pick::{self, Item};
        let turn = reading.map(|r| if r.get_untracked() { Item::glyph("turn", t!("Show the source"), "type") } else { Item::glyph("turn", t!("Show as it reads"), "file") });
        let copy = words.is_some().then(|| Item::glyph("copy", if cut { t!("Copy what is shown") } else { t!("Copy all of it") }, "copy"));
        let items = turn.into_iter().chain(copy).chain([Item::glyph("path", t!("Copy its path"), "clipboard")]).collect();
        let copied = match pick::one(t!("This file"), items).await.as_deref() {
            Some("turn") => return reading.into_iter().for_each(|r| r.update(|r| *r = !*r)),
            Some("copy") => words.unwrap_or_default().to_string(),
            Some("path") => full,
            _ => return,
        };
        drop(set_clipboard_text(copied));
        live.say(Note::info(t!("Copied"), t!("It's on the clipboard.")));
    });
}

/// A small press at the right of a file's header.
fn corner(icon: &'static str, label: &'static str, id: &str, act: impl Fn() + 'static) -> View {
    let (across, size) = if crate::desk::on() { (30.0, 16.0) } else { (40.0, 20.0) };
    view().w(px(across)).h(px(across)).rounded(px(8.0)).items_center().justify_center().hover(|s| s.bg(theme::HOVER)).active(|s| s.bg(theme::HOVER)).role(AccessibilityRole::Button).label(label).test_id(id).on_press(act).child(ui::glyph(icon, size, theme::FOREGROUND))
}

/// One file's text, or the picture it is; Markdown is shown as it reads
/// ([`crate::note`]), its source a press away.
/// At `line`, its source opens there, the line marked; at `heading`, as it
/// reads.
pub fn file_page(live: Live, place: Place, path: String, line: Option<u32>, heading: Option<String>) -> NavPage {
    let full = format!("{}/{path}", place.folder);
    if crate::pictures::picture_of(&path).is_some() {
        let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
        return crate::pictures::picture_file(live, place.on, name, full);
    }
    let shown = signal(None::<Preview>);
    let (on, at, talks) = (place.on.clone(), full.clone(), live.clone());
    {
        let live = live.clone();
        spawn(async move {
            let preview = match live.there(place.on.clone()) {
                Ok(there) => off(async move { files::preview(&there, &full).await }).await,
                Err(_) => Some(Preview::Unreadable),
            };
            shown.set(preview);
        });
    }
    let code = move || shown.with(|p| match p {
        Some(Preview::Text { text, .. }) if !text.is_empty() => Some(SharedString::from(text.clone())),
        _ => None,
    });
    let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
    // As large as the terminal's text (Settings, or a pinch there).
    let font = use_context::<crate::prefs::Prefs>().expect("prefs").font.get_untracked();
    // The editor reads the language from the file's name (`main.rs`, `Dockerfile`).
    let language = SharedString::from(name.clone());
    let markdown = [".md", ".markdown"].iter().any(|e| name.to_ascii_lowercase().ends_with(e));
    let reading = signal(markdown && line.is_none());
    let ed = component_ref::<nsh_base::Editor>();
    let go = signal(None::<usize>);
    // Gone to once: the source shown and left, it is read from its start.
    let heading = Cell::new(heading);
    let heads = computed(move || if markdown && reading.get() { shown.with(|p| if let Some(Preview::Text { text, .. }) = p { crate::note::contents(text) } else { Vec::new() }) } else { Vec::new() });
    let to_head = move || {
        spawn(async move {
            use crate::pick::{self, Icon, Item};
            let items = heads.with_untracked(|h| h.iter().enumerate().map(|(i, (_, deep, words))| Item::new(format!("{i}"), format!("{}{words}", "\u{2003}".repeat(*deep)), Icon::None)).collect());
            if let Some(i) = pick::one(t!("Contents"), items).await.and_then(|i| i.parse::<usize>().ok()) {
                go.set(heads.with_untracked(|h| h.get(i).map(|h| h.0)));
            }
        });
    };
    let presses = {
        let (live, full) = (live.clone(), at.clone());
        view()
            .flex_row()
            .items_center()
            .child(when(move || heads.with(|h| !h.is_empty()), move || corner("list", t!("Contents"), "contents", to_head)))
            .child(corner("ellipsis", t!("More"), "file-more", move || more(&live, full.clone(), code(), shown.with_untracked(|p| matches!(p, Some(Preview::Text { cut: true, .. }))), markdown.then_some(reading))))
    };
    let page = ui::page_with(name.clone(), presses);
    let page = if crate::desk::on() { page } else {
        // The end of its folder says which of several it is.
        let folder = at.rsplit_once('/').map_or("", |(folder, _)| folder).split('/').rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("/");
        page.header_title(
            view()
                .child(ui::at_most(210.0, text(name).text_size(theme::BODY).line_height(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(theme::FOREGROUND).number_of_lines(1)))
                .child(ui::at_most(210.0, text(folder).text_size(theme::SMALL).line_height(px(14.0)).text_color(theme::MUTED).number_of_lines(1))),
        )
    };
    page
        .child(view().flex_1().bg(theme::BACKGROUND).pb(move || px(safe_area().bottom.0)).child(dynamic(move || {
            if code().is_none() {
                return view().p(px(32.0)).items_center().child(
                    text(move || shown.with(|p| p.as_ref().map_or(t!("Loading file…"), |p| p.said().unwrap_or(t!("Empty file"))).to_owned()))
                        .text_size(theme::ROW)
                        .text_color(theme::MUTED),
                ).into_element();
            }
            if reading.get() {
                return code().map(|words| crate::note::reads(talks.clone(), on.clone(), at.clone(), &words, go, heading.take()).into_element()).unwrap_or_else(|| view().into_element());
            }
            if let Some(line) = line {
                set_timeout(Duration::from_millis(80), move || {
                    if let Some(ed) = ed.api::<nsh_base::EditorApi>() {
                        ed.go_to_line(line - 1);
                    }
                });
            }
            editor()
                .component_ref(&ed)
                .default_value(code())
                .language(Some(language.clone()))
                .read_only(true)
                .soft_wrap(true)
                .active_line(line.is_some())
                .scroll_beyond_last_line(EditorScrollBeyond::from(false))
                .font_family(Some(SharedString::from(theme::MONO)))
                .font_size(px(font))
                .line_height(px((font * 1.5).round()))
                .flex_1()
                .into_element()
        })))
}

/// A line of code at `font` points: its number in the gutter, the text
/// wrapped after.
pub fn code_line(
    font: f32,
    number: impl Fn() -> Option<u64> + 'static,
    line: impl Fn() -> String + 'static,
    row: impl Fn() -> AdaptiveColor + 'static,
    color: impl Fn() -> AdaptiveColor + 'static,
) -> View {
    view()
        .flex_row()
        .bg(move || theme::now(row()))
        .px(px(4.0))
        .child(
            text(move || number().map(|n| n.to_string()).unwrap_or_default())
                .w(px((font * 3.4).round()))
                .pr(px(8.0))
                .text_right()
                .font_family(theme::MONO)
                .text_size(px(font))
                .line_height(px((font * 1.5).round()))
                .text_color(theme::DIM),
        )
        .child(text(line).flex_1().font_family(theme::MONO).text_size(px(font)).line_height(px((font * 1.5).round())).text_color(move || theme::now(color())).selectable(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_from_the_root_opens_in_its_own_folder() {
        let place = Place { on: Some("gpu-box".into()), folder: "/work".into() };
        assert_eq!(route(place.clone(), "/tmp/example/a.md".into(), Some(3)), Route::File { place: Place { on: Some("gpu-box".into()), folder: "/tmp/example".into() }, path: "a.md".into(), line: Some(3), heading: None });
        assert_eq!(route(place.clone(), "/a.md".into(), None), Route::File { place: Place { on: Some("gpu-box".into()), folder: "/".into() }, path: "a.md".into(), line: None, heading: None });
        assert!(matches!(headed(route(place.clone(), "/a.md".into(), None), Some("B")), Route::File { heading: Some(h), .. } if h == "B"));
        assert!(matches!(headed(route(place.clone(), "/a.md".into(), Some(3)), Some("L3")), Route::File { line: Some(3), heading: None, .. }));
        assert_eq!(route(place.clone(), "/tmp/example/".into(), None), Route::Files(Place { on: Some("gpu-box".into()), folder: "/tmp/example".into() }));
        assert_eq!(route(place.clone(), "src/a.rs".into(), None), Route::File { place, path: "src/a.rs".into(), line: None, heading: None });
    }
}
