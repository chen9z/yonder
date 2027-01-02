//! The person's choices on this phone, kept in the app's storage.

use crate::face::Face;
use crate::i18n::t;
use crate::i18n::{self, Language};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use serde::{Deserialize, Serialize};

const PREFS: &str = "prefs";

#[derive(Clone, Copy)]
pub struct Prefs {
    /// The terminal's font size, in points.
    pub font: Signal<f32>,
    /// Times their usual size, a conversation's words ([`crate::zoom`]).
    pub text: Signal<f32>,
    /// Terminals shown are taken at the phone's grid (else they keep the
    /// desktop's, and typing does too).
    pub fit: Signal<bool>,
    /// The app's language (the phone's, unless chosen).
    pub language: Signal<Language>,
    /// Light or dark (the phone's, unless chosen).
    pub look: Signal<crate::theme::Look>,
    /// Which notes come over the page.
    pub notify: Signal<crate::notes::Notify>,
    /// The key bar's keys, in order ([`crate::keybar::KEYS`] ids).
    pub keys: Signal<Vec<String>>,
    /// The key bar shows over the keyboard (at first on a phone, not on a
    /// desktop, whose keyboard has the keys).
    pub bar: Signal<bool>,
    /// Machines folded on the home page, by computer and machine.
    pub folded: Signal<Vec<String>>,
    /// Each space's color ([`crate::ui::MARKS`]), by computer and space.
    pub colors: Signal<std::collections::BTreeMap<String, usize>>,
    /// The bot each computer talks to first ([`crate::bots`]), as its Yonder
    /// said last ([`crate::matters::follow_lead`]).
    leads: Signal<std::collections::BTreeMap<String, Lead>>,
    /// Each bot seen running, by computer, NUL, bot: how it was started.
    bots: Signal<std::collections::BTreeMap<String, Lead>>,
    faces: Signal<std::collections::BTreeMap<String, Face>>,
    aliases: Signal<std::collections::BTreeMap<String, String>>,
    /// Where each computer was left, by computer: opened again there.
    places: Signal<std::collections::BTreeMap<String, Place>>,
    /// How wide the desktop's left column is.
    pub left: Signal<f32>,
}

/// Where a computer was left: the pages over the home page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub pages: Vec<crate::nav::Page>,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    font: f32,
    text: f32,
    fit: bool,
    language: Language,
    look: crate::theme::Look,
    notify: crate::notes::Notify,
    keys: Vec<String>,
    bar: bool,
    folded: Vec<String>,
    colors: std::collections::BTreeMap<String, usize>,
    leads: std::collections::BTreeMap<String, Lead>,
    bots: std::collections::BTreeMap<String, Lead>,
    faces: std::collections::BTreeMap<String, Face>,
    aliases: std::collections::BTreeMap<String, String>,
    places: std::collections::BTreeMap<String, Place>,
    left: f32,
}

/// A bot: its `yonder.bot` label, and how it was last seen started (to
/// start it so again; a lead's is under `bots` now, as every bot's).
/// `bot` is never empty: [`choose_lead`](Prefs::choose_lead) and
/// [`saw_bot`](Prefs::saw_bot) are given one, and [`loaded`] drops what
/// 0.1.0 kept under `leads` (its fields aren't these, so they read as a
/// lead with no bot).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lead {
    pub bot: String,
    /// Its command, as a new tab runs it (no shell around it).
    pub command: Vec<String>,
    /// The space it ran in.
    pub space: Option<String>,
}

impl Default for Kept {
    fn default() -> Self {
        Kept { font: 12.0, text: 1.0, fit: true, language: Language::System, look: Default::default(), notify: Default::default(), keys: crate::keybar::at_first(), bar: !try_os().is_some_and(|os| os.is_desktop()), folded: Vec::new(), colors: Default::default(), leads: Default::default(), bots: Default::default(), faces: Default::default(), aliases: Default::default(), places: Default::default(), left: crate::desk::LEFT }
    }
}

impl Prefs {
    pub fn machine_name(self, computer: &str, machine: &str) -> String {
        let key = format!("{computer}\0{machine}");
        self.aliases.with(|a| a.get(&key).cloned()).unwrap_or_else(|| crate::link::host_label(machine).unwrap_or(t!("Machine")).into())
    }

    pub async fn rename_machine(self, live: &crate::live::Live, machine: &str) {
        let id = live.computer.id();
        let prompt = crate::ui::name_prompt(self.machine_name(&id, machine));
        if let Some(name) = live.words(prompt).await && !name.trim().is_empty() {
            self.aliases.update(|a| { a.insert(format!("{id}\0{machine}"), name.trim().into()); });
        }
    }

    /// The bot computer `id`'s first tab talks to (followed).
    pub fn lead(self, id: &str) -> Option<Lead> {
        self.leads.with(|l| l.get(id).cloned())
    }

    /// Computer `id`'s first tab talks to `bot`, or there is none: how
    /// another bot was started goes with it.
    pub fn choose_lead(self, id: &str, bot: Option<String>) {
        self.leads.update(|l| match bot {
            Some(bot) if l.get(id).is_some_and(|k| k.bot == bot) => {}
            Some(bot) => {
                l.insert(id.to_owned(), Lead { bot, ..Lead::default() });
            }
            None => {
                l.remove(id);
            }
        });
    }

    /// Where computer `id` was left.
    pub fn place(self, id: &str) -> Option<Place> {
        self.places.with(|p| p.get(id).cloned()).filter(|p| !p.pages.is_empty())
    }

    /// Computer `id` is at `place` now; on the home page alone, it stays
    /// where it last was: the app opens on a conversation.
    pub fn set_place(self, id: &str, place: Place) {
        if !place.pages.is_empty() && self.places.with_untracked(|p| p.get(id) != Some(&place)) {
            self.places.update(|p| { p.insert(id.to_owned(), place); });
        }
    }

    /// The bots seen running on computer `id`, by name (followed).
    pub fn bots(self, id: &str) -> Vec<Lead> {
        let under = format!("{id}\0");
        self.bots.with(|b| b.range(under.clone()..).take_while(|(k, _)| k.starts_with(&under)).map(|(_, v)| v.clone()).collect())
    }

    /// Computer `id`'s `bot` seen running: how, kept when it changed.
    pub fn saw_bot(self, id: &str, bot: &str, command: Vec<String>, space: Option<String>) {
        let (key, seen) = (format!("{id}\0{bot}"), Lead { bot: bot.to_owned(), command, space });
        if self.bots.with_untracked(|b| b.get(&key) != Some(&seen)) {
            self.bots.update(|b| { b.insert(key, seen); });
        }
    }

    /// The face of computer `id`'s `bot` (followed).
    pub fn face(self, id: &str, bot: &str) -> Face {
        self.faces.with(|f| f.get(&format!("{id}\0{bot}")).copied()).unwrap_or_default()
    }

    pub fn set_face(self, id: &str, bot: &str, face: Face) {
        self.faces.update(|f| { f.insert(format!("{id}\0{bot}"), face); });
    }

    /// Each of computer `id`'s `bots` without a face given one, unlike the
    /// others'.
    pub fn give_faces(self, id: &str, bots: &[String]) {
        let under = format!("{id}\0");
        if bots.iter().all(|b| self.faces.with_untracked(|f| f.contains_key(&format!("{under}{b}")))) {
            return;
        }
        self.faces.update(|f| {
            for bot in bots {
                let taken: Vec<Face> = f.range(under.clone()..).take_while(|(k, _)| k.starts_with(&under)).map(|(_, v)| *v).collect();
                f.entry(format!("{under}{bot}")).or_insert_with(|| Face::unlike(&taken));
            }
        });
    }

    /// Computer `id`'s `bot` forgotten: not listed until seen running
    /// again, nor talked to first.
    pub fn forget_bot(self, id: &str, bot: &str) {
        batch(|| {
            self.bots.update(|b| { b.remove(&format!("{id}\0{bot}")); });
            self.faces.update(|f| { f.remove(&format!("{id}\0{bot}")); });
            if self.leads.with_untracked(|l| l.get(id).is_some_and(|l| l.bot == bot)) {
                self.leads.update(|l| { l.remove(id); });
            }
        });
    }

    /// A computer saved again under another id (`to`, the same computer):
    /// its machines' names, spaces' colors and folds go with
    /// it; forgotten or another one (None), they go.
    pub fn carry(self, from: &str, to: Option<&str>) {
        let mut kept = Kept { folded: self.folded.get_untracked(), colors: self.colors.get_untracked(), leads: self.leads.get_untracked(), bots: self.bots.get_untracked(), faces: self.faces.get_untracked(), aliases: self.aliases.get_untracked(), places: self.places.get_untracked(), ..Kept::default() };
        rekey(&mut kept, from, to);
        // At once: what reads one of them sees the others moved too.
        batch(|| {
            self.folded.set(kept.folded);
            self.colors.set(kept.colors);
            self.leads.set(kept.leads);
            self.bots.set(kept.bots);
            self.faces.set(kept.faces);
            self.aliases.set(kept.aliases);
            self.places.set(kept.places);
        });
    }

    /// `was` saved again as `now`: its choices go with it if it is the
    /// same computer (another address), else they go.
    pub fn saved_again(self, was: &crate::link::Computer, now: &crate::link::Computer) {
        let (from, to) = (was.id(), now.id());
        if from != to {
            self.carry(&from, crate::link::same(was, now).then_some(to.as_str()));
        }
    }

    /// Loads them, and keeps them as they change.
    pub fn provide() -> Prefs {
        let kept = Storage::get_item(PREFS).map(|t| loaded(&t)).unwrap_or_default();
        let language = i18n::chosen();
        language.set(kept.language);
        let prefs = Prefs { font: signal(kept.font), text: signal(crate::zoom::nearest(kept.text)), fit: signal(kept.fit), language, look: signal(kept.look), notify: signal(kept.notify), keys: signal(kept.keys), bar: signal(kept.bar), folded: signal(kept.folded), colors: signal(kept.colors), leads: signal(kept.leads), bots: signal(kept.bots), faces: signal(kept.faces), aliases: signal(kept.aliases), places: signal(kept.places), left: signal(kept.left) };
        effect(move || {
            let kept = Kept { font: prefs.font.get(), text: prefs.text.get(), fit: prefs.fit.get(), language: prefs.language.get(), look: prefs.look.get(), notify: prefs.notify.get(), keys: prefs.keys.get(), bar: prefs.bar.get(), folded: prefs.folded.get(), colors: prefs.colors.get(), leads: prefs.leads.get(), bots: prefs.bots.get(), faces: prefs.faces.get(), aliases: prefs.aliases.get(), places: prefs.places.get(), left: prefs.left.get() };
            let _ = Storage::set_item(PREFS, serde_json::to_string(&kept).unwrap_or_default());
        });
        effect(move || prefs.look.get().apply());
        provide_context(prefs);
        prefs
    }
}

/// `from`'s entries as `to`'s (not over those it has), or gone. Keys:
/// `aliases`, `colors`, `bots`, `faces` by computer, NUL, machine, space or bot;
/// `leads` and `places` by computer; `folded` a JSON `[computer, machine]`.
fn rekey(kept: &mut Kept, from: &str, to: Option<&str>) {
    if to == Some(from) {
        return;
    }
    // A key of `from`'s: what it becomes (None: gone); not one, None.
    fn moved<V>(map: &mut std::collections::BTreeMap<String, V>, key: impl Fn(&str) -> Option<Option<String>>) {
        let mine: Vec<String> = map.keys().filter(|k| key(k).is_some()).cloned().collect();
        for k in mine {
            if let (Some(v), Some(Some(new))) = (map.remove(&k), key(&k)) {
                map.entry(new).or_insert(v);
            }
        }
    }
    let under = |k: &str| k.strip_prefix(from)?.strip_prefix('\0').map(|rest| to.map(|to| format!("{to}\0{rest}")));
    moved(&mut kept.aliases, under);
    moved(&mut kept.colors, under);
    moved(&mut kept.bots, under);
    moved(&mut kept.faces, under);
    moved(&mut kept.leads, |k| (k == from).then(|| to.map(str::to_owned)));
    moved(&mut kept.places, |k| (k == from).then(|| to.map(str::to_owned)));
    let folds = std::mem::take(&mut kept.folded);
    for f in folds {
        let new = match serde_json::from_str::<(String, Option<String>)>(&f) {
            Ok((computer, machine)) if computer == from => to.map(|to| serde_json::to_string(&(to, machine)).unwrap_or_default()),
            _ => Some(f),
        };
        if let Some(new) = new.filter(|n| !kept.folded.contains(n)) {
            kept.folded.push(new);
        }
    }
}

/// The kept choices, from what was saved. A lead without a bot is not
/// one: 0.1.0 kept each computer's main agent under `leads` by its
/// terminal, read now as a lead with no name (an empty first tab). How a
/// lead was started, kept with it before every bot's was, goes to `bots`.
fn loaded(saved: &str) -> Kept {
    let mut kept: Kept = serde_json::from_str(saved).unwrap_or_default();
    kept.keys = crate::keybar::kept(kept.keys);
    kept.leads.retain(|_, l| !l.bot.is_empty());
    for (id, lead) in &mut kept.leads {
        let seen = Lead { bot: lead.bot.clone(), command: std::mem::take(&mut lead.command), space: lead.space.take() };
        if !seen.command.is_empty() {
            kept.bots.entry(format!("{id}\0{}", seen.bot)).or_insert(seen);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_main_agent_kept_by_0_1_0_is_no_lead() {
        let kept = loaded(r#"{"font":14.0,"leads":{"a":{"address":"t5","space":"s1","space_name":"Home","app":"pi"},"b":{"bot":"nova","command":["yonder","bot","exec","nova"],"space":"s2"}}}"#);
        assert_eq!(kept.font, 14.0, "the rest kept");
        // The key bar of before, never changed: the arrows come earlier.
        let bar = loaded(r#"{"keys":["esc","tab","ctrl","alt","paste","left","down","up","right","|","~","/","-","home","end","pgup","pgdn"]}"#);
        assert_eq!(bar.keys, crate::keybar::at_first());
        assert_eq!(kept.leads.keys().collect::<Vec<_>>(), ["b"]);
        assert_eq!(kept.leads["b"], Lead { bot: "nova".into(), ..Lead::default() });
        // How it was started is kept as every bot's is.
        assert_eq!(kept.bots.keys().collect::<Vec<_>>(), ["b\0nova"]);
        assert_eq!((kept.bots["b\0nova"].command.len(), kept.bots["b\0nova"].space.as_deref()), (4, Some("s2")));
    }

    #[test]
    fn a_computer_s_choices_go_with_it_or_go() {
        let mut kept = Kept::default();
        kept.aliases.insert("a\0vps".into(), "Cloud".into());
        kept.aliases.insert("ab\0vps".into(), "Other".into());
        kept.colors.insert("a\0s1".into(), 3);
        kept.bots.insert("a\0nova".into(), Lead { bot: "nova".into(), ..Lead::default() });
        kept.faces.insert("a\0nova".into(), Face { shape: 2, color: 3 });
        kept.leads.insert("a".into(), Lead { bot: "nova".into(), ..Lead::default() });
        kept.leads.insert("ab".into(), Lead { bot: "ops".into(), ..Lead::default() });
        kept.places.insert("a".into(), Place { pages: vec![crate::nav::Page::Talk("t5".into())] });
        kept.folded = vec![serde_json::to_string(&("a", Some("vps"))).unwrap(), serde_json::to_string(&("b", None::<String>)).unwrap()];
        // Saved again as `c`: all of `a`'s go with it, no other's.
        let mut moved = Kept { aliases: kept.aliases.clone(), colors: kept.colors.clone(), folded: kept.folded.clone(), leads: kept.leads.clone(), bots: kept.bots.clone(), faces: kept.faces.clone(), places: kept.places.clone(), ..Kept::default() };
        rekey(&mut moved, "a", Some("c"));
        assert_eq!(moved.places.keys().collect::<Vec<_>>(), ["c"]);
        assert_eq!(serde_json::to_value(&moved.places["c"]).unwrap(), serde_json::json!({"pages": [{"talk": "t5"}]}));
        assert_eq!(moved.aliases.get("c\0vps").map(String::as_str), Some("Cloud"));
        assert_eq!(moved.aliases.get("ab\0vps").map(String::as_str), Some("Other"));
        assert_eq!(moved.colors.get("c\0s1"), Some(&3));
        assert_eq!(moved.bots.keys().collect::<Vec<_>>(), ["c\0nova"]);
        assert_eq!(moved.faces.get("c\0nova"), Some(&Face { shape: 2, color: 3 }));
        assert_eq!(moved.leads.keys().collect::<Vec<_>>(), ["ab", "c"]);
        assert_eq!(moved.leads["c"].bot, "nova");
        assert_eq!(moved.folded, [serde_json::to_string(&("c", Some("vps"))).unwrap(), serde_json::to_string(&("b", None::<String>)).unwrap()]);
        // Onto one that has its own: its own stay.
        let mut onto = Kept { aliases: kept.aliases.clone(), ..Kept::default() };
        onto.aliases.insert("b\0vps".into(), "Mine".into());
        rekey(&mut onto, "a", Some("b"));
        assert_eq!(onto.aliases.get("b\0vps").map(String::as_str), Some("Mine"));
        // Forgotten: `a`'s go, the rest stay.
        rekey(&mut kept, "a", None);
        assert_eq!(kept.aliases.keys().collect::<Vec<_>>(), ["ab\0vps"]);
        assert!(kept.colors.is_empty() && kept.bots.is_empty() && kept.faces.is_empty() && kept.places.is_empty());
        assert_eq!(kept.leads.keys().collect::<Vec<_>>(), ["ab"]);
        assert_eq!(kept.folded.len(), 1);
    }
}
