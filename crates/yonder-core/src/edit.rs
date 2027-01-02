//! What the owner changes by hand, on the phone or the web page
//! (ADR 0071, 0072): a reminder's words, its time and how to do it; a
//! worker's `worker.toml` or a bot's `bot.toml`, and its `SOUL.md`, each as
//! it is written. Both ask here, by the reminder's id or the name. What is saved says which text it
//! was made from (`was`): changed since by somebody else, it is refused,
//! not written over.

use std::path::{Path, PathBuf};

use rusqlite::{TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use yonder_model::{Reminder, ReminderState};

use crate::bot::{self, BotError, Kind, Level};
use crate::config::{self, Config, ConfigError};
use crate::{agy, exec};
use crate::hc::{HcBots, NotRestarted};
use crate::redact::redact;
use crate::runs::{self, Runs};
use crate::store::{self, Store, StoreError};
use crate::when::{self, Rule, format_utc};

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Bot(#[from] BotError),
    #[error("{0} was changed since it was read")]
    Changed(String),
    /// Not a time to come, nor a repeat rule.
    #[error("{0:?} is no time to come: use 6h, daily@21:30, weekly:1@09:00 (1 is Monday) or 2030-01-31 09:00")]
    When(String),
    #[error("{1}")]
    Invalid(Kind, String),
    #[error("{0}")]
    Input(String),
    #[error("{0}: {1}")]
    Io(PathBuf, std::io::Error),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Restart(#[from] NotRestarted),
}

impl EditError {
    /// A word that names the error for scripts; stays the same across versions.
    pub fn code(&self) -> &'static str {
        match self {
            EditError::Store(e) => e.code(),
            EditError::Bot(e) => e.code(),
            EditError::Changed(_) => "changed",
            EditError::When(_) => "bad_time",
            EditError::Invalid(Kind::Bot, _) => "bot_invalid",
            EditError::Invalid(Kind::Worker, _) => "worker_invalid",
            EditError::Input(_) => "bad_input",
            EditError::Io(..) => "home",
            EditError::Config(_) => "config",
            EditError::Restart(e) => e.code(),
        }
    }
}

type Result<T> = std::result::Result<T, EditError>;

#[derive(Deserialize)]
struct ToReminder {
    was: String,
    content: String,
    when: String,
    /// Empty: no file says how.
    how: String,
}

/// Only what it runs in and on, chosen: written in its definition as that
/// is now, whoever changed something else of it.
#[derive(Deserialize)]
struct ToRuns {
    runs: Runs,
}

#[derive(Deserialize)]
struct ToDefined {
    was: String,
    toml: String,
    soul: String,
}

/// Names what `texts` are.
fn mark(texts: &[&str]) -> String {
    let sum = Sha256::digest(texts.join("\0"));
    sum.iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// When `text` (a repeat rule, or a local time) next goes off after `now`.
fn next(text: &str, now: i64) -> Result<(i64, Option<Rule>)> {
    let found = match Rule::parse(text) {
        Some(rule) => rule.next_after(now).map(|t| (t, Some(rule))),
        None => when::parse_local(text.trim()).filter(|t| *t > now).map(|t| (t, None)),
    };
    found.ok_or_else(|| EditError::When(text.trim().into()))
}

/// That time, as this computer's clock will say it.
pub fn next_said(text: &str, now: i64) -> Result<String> {
    Ok(when::format_local(next(text, now)?.0))
}

fn local(utc: &str) -> String {
    when::parse_utc(utc).map_or_else(|| utc.into(), when::format_local)
}

fn when_of(r: &Reminder) -> String {
    r.every.clone().unwrap_or_else(|| local(&r.next_fire_at))
}

/// The text of `path`; empty if it isn't there. Not through a link.
fn text_of(path: &Path) -> Result<String> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(EditError::Io(path.into(), e)),
        Ok(m) if !m.is_file() => Err(EditError::Input(format!("{} is not a regular file; it is not read", path.display()))),
        Ok(_) => std::fs::read_to_string(path).map_err(|e| EditError::Io(path.into(), e)),
    }
}

/// `text` in `path`, whole or not at all.
fn put(path: &Path, text: &str) -> Result<()> {
    let aside = path.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&aside, text).and_then(|()| std::fs::rename(&aside, path)).map_err(|e| {
        let _ = std::fs::remove_file(&aside);
        EditError::Io(path.into(), e)
    })
}

/// The bot talked to first, as `config.toml` says; none was ever chosen: None.
pub fn lead(home: &Path) -> Result<Option<String>> {
    Ok(Config::load(&crate::home::config_path(home))?.web.lead)
}

/// `bot` is talked to first from now on (empty: none), on every device.
pub fn choose_lead(home: &Path, bot: &str) -> Result<()> {
    if !bot.is_empty() {
        bot::find_in(home, Kind::Bot, bot)?;
    }
    let path = crate::home::config_path(home);
    // One that can't be read isn't written over.
    if lead(home)?.as_deref() == Some(bot) {
        return Ok(());
    }
    put(&path, &config::with_lead(&text_of(&path)?, bot))
}

fn is_reminder(id: &str) -> bool {
    id.starts_with("R-")
}

/// Reminder, worker or bot `id`, to be changed: its texts, and `was`.
pub fn read(store: &Store, id: &str) -> Result<Value> {
    if is_reminder(id) {
        let r = store.reminder(id)?;
        let how = store.how_path(&r).map_or(Ok(String::new()), |p| text_of(&p))?;
        return Ok(json!({
            "id": r.id, "content": r.content, "when": when_of(&r), "next": local(&r.next_fire_at), "how": how.trim_end(),
            "bot": r.bot, "worker": r.worker, "was": was_reminder(&r, &how),
        }));
    }
    let (kind, [toml, soul]) = files(store, id)?;
    let (toml, soul) = (text_of(&toml)?, text_of(&soul)?);
    let runs = bot::read(kind, id, &toml).0.map(|d| runs::of(&d));
    Ok(json!({"id": id, "kind": kind.word(), "toml": toml, "soul": soul, "runs": runs, "was": mark(&[&toml, &soul])}))
}

fn was_reminder(r: &Reminder, how: &str) -> String {
    mark(&[&r.content, &when_of(r), how])
}

/// What `name` is, and its two files.
fn files(store: &Store, name: &str) -> Result<(Kind, [PathBuf; 2])> {
    let b = match bot::find_in(&store.dir, Kind::Worker, name) {
        Err(BotError::NotFound(..)) => bot::find_in(&store.dir, Kind::Bot, name)?,
        found => found?,
    };
    if std::fs::symlink_metadata(&b.dir).is_ok_and(|m| m.is_symlink()) {
        return Err(BotError::Link(b.dir).into());
    }
    Ok((b.kind, [b.dir.join(b.kind.file()), b.dir.join(exec::SOUL)]))
}

/// Saves `given` (what `read` gave, changed) as reminder, worker or bot
/// `id`, from its next time (a bot's next start) on: what goes on now was
/// told already. How it is then, with `notes` if something in it is odd.
/// The template of a worker or bot is written again in `user_home`: hc
/// lists what it says one is for.
pub fn write(store: &mut Store, id: &str, given: &Value, user_home: Option<&Path>, now: i64) -> Result<Value> {
    let mut notes: Vec<String> = Vec::new();
    if is_reminder(id) {
        let to: ToReminder = serde_json::from_value(given.clone()).map_err(|e| EditError::Input(e.to_string()))?;
        store.change_reminder(id, &to, now)?;
    } else {
        let (kind, [toml, soul]) = files(store, id)?;
        let (toml_was, soul_was) = (text_of(&toml)?, text_of(&soul)?);
        let to = match ToRuns::deserialize(given) {
            // (`read` gives them too, beside the texts.)
            Ok(to) if given.get("toml").is_none() => {
                let toml = runs::with(&toml_was, &to.runs).map_err(|e| EditError::Invalid(kind, e))?;
                ToDefined { was: mark(&[&toml_was, &soul_was]), toml, soul: soul_was.clone() }
            }
            _ => serde_json::from_value(given.clone()).map_err(|e| EditError::Input(e.to_string()))?,
        };
        if to.was != mark(&[&toml_was, &soul_was]) {
            return Err(EditError::Changed(id.into()));
        }
        let (def, _, problems) = bot::read(kind, id, &to.toml);
        let Some(def) = def else {
            let wrong = problems.into_iter().find(|p| p.level == Level::Error).map(|p| p.message);
            return Err(EditError::Invalid(kind, wrong.unwrap_or_else(|| format!("it would be no {}", kind.word()))));
        };
        notes.extend(problems.into_iter().map(|p| p.message));
        for (path, was, text) in [(toml, toml_was, &to.toml), (soul, soul_was, &to.soul)] {
            if was != *text {
                put(&path, text)?;
            }
        }
        if let Some(Err(e)) = user_home.map(|h| exec::put_template(h, &store.dir, kind, id, &def.description)) {
            notes.push(format!("its hc template was not written: {e}"));
        }
    }
    let mut now_is = read(store, id)?;
    now_is["notes"] = json!(notes);
    Ok(now_is)
}

impl Store {
    fn change_reminder(&mut self, id: &str, to: &ToReminder, now: i64) -> Result<()> {
        let content = store::content_text(&to.content)?;
        let how = Some(to.how.as_str()).filter(|h| !h.trim().is_empty()).map(store::how_text).transpose()?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(StoreError::from)?;
        let r = store::get_reminder(&tx, id)?;
        if r.state != ReminderState::Active {
            return Err(StoreError::WrongState { id: r.id, state: r.state.to_string(), want: "active" }.into());
        }
        let file = self.dir.join(store::HOW_DIR).join(store::how_name(&r.id));
        let how_was = if r.how.is_some() { text_of(&file)? } else { String::new() };
        if to.was != was_reminder(&r, &how_was) {
            return Err(EditError::Changed(r.id));
        }
        // The same time as it has goes on as it was: 6h isn't begun again.
        if to.when.trim() != when_of(&r) {
            let (at, every) = next(&to.when, now)?;
            tx.execute(
                "UPDATE reminders SET next_fire_at = ?2, every_spec = ?3, snooze_until = NULL WHERE id = ?1",
                params![r.id, format_utc(at), every.map(|e| e.spec())],
            )
            .map_err(StoreError::from)?;
        }
        tx.execute(
            "UPDATE reminders SET content = ?2, how = ?3, updated_at = ?4 WHERE id = ?1",
            params![r.id, content, how.as_ref().map(|_| store::how_name(&r.id)), format_utc(now)],
        )
        .map_err(StoreError::from)?;
        if let Some(text) = &how {
            store::write_how(&self.dir, &r.id, text)?;
        }
        tx.commit().map_err(StoreError::from)?;
        if how.is_none() && r.how.is_some() {
            let _ = std::fs::remove_file(&file);
        }
        Ok(())
    }
}

/// Has bot `name` run as its files now say (`HcBots::restart`): one its
/// definition doesn't make a bot is left running. Its new terminal.
pub fn restart(home: &Path, hc: &HcBots, name: &str) -> Result<String> {
    let b = bot::find_in(home, Kind::Bot, name)?;
    if b.def.is_none() {
        let wrong = b.problems.into_iter().find(|p| p.level == Level::Error).map(|p| p.message);
        return Err(EditError::Invalid(Kind::Bot, wrong.unwrap_or_else(|| "it is no bot".into())));
    }
    Ok(hc.restart(name)?)
}

/// The workers, or the bots, as a list shows them: what each is for and
/// runs on, or what is wrong with it; of a bot, whether it `goes_on` with
/// its conversation once started again, `linked` to a chat or not.
pub fn defined(home: &Path, kind: Kind, linked: impl Fn(&str) -> bool) -> Vec<Value> {
    let all = bot::list_in(home, kind).unwrap_or_default();
    all.into_iter()
        .map(|b| match &b.def {
            Some(d) => json!({"name": b.name, "description": redact(&d.description), "harness": exec::program(&d.harness), "model": d.model, "goes_on": kind == Kind::Bot && agy::goes_on(d, linked(&b.name))}),
            None => json!({"name": b.name, "wrong": b.problems.iter().find(|p| p.level == Level::Error).map(|p| p.message.as_str())}),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NewReminder;

    const T0: i64 = 1_795_668_322; // 2026-11-26T04:45:22Z

    fn with(given: &Value, changes: Value) -> Value {
        let mut to = given.clone();
        changes.as_object().unwrap().iter().for_each(|(k, v)| to[k] = v.clone());
        to
    }

    fn home(name: &str) -> (Store, PathBuf) {
        let dir = crate::test_dir(name);
        (Store::open(&dir).unwrap(), dir)
    }

    #[test]
    fn a_reminder_s_words_time_and_how_are_changed() {
        let (mut s, dir) = home("edit-reminder");
        let new = NewReminder { content: "the releases".into(), next_fire_at: T0 + 100, every: Rule::parse("6h"), bot: "nova".into(), how: Some("look at six".into()), worker: None };
        let id = s.add_reminder(&new, T0).unwrap().id;
        let read = |s: &Store| super::read(s, &id).unwrap();
        let first = read(&s);
        assert_eq!((&first["content"], &first["when"], &first["how"]), (&json!("the releases"), &json!("6h"), &json!("look at six")));

        // Its words only: its time goes on.
        let due = s.reminder(&id).unwrap().next_fire_at;
        write(&mut s, &id, &with(&first, json!({"content": " the new releases ", "how": "look at seven"})), None, T0 + 10).unwrap();
        let r = s.reminder(&id).unwrap();
        assert_eq!((r.content.as_str(), &r.next_fire_at), ("the new releases", &due));
        assert_eq!(std::fs::read_to_string(dir.join("reminders").join(format!("{id}.md"))).unwrap(), "look at seven\n");

        // From what was read before that: refused, and nothing is changed.
        let late = write(&mut s, &id, &with(&first, json!({"content": "mine"})), None, T0 + 11).unwrap_err();
        assert_eq!((late.code(), s.reminder(&id).unwrap().content.as_str()), ("changed", "the new releases"));
        // As is it when a bot wrote the file itself.
        let seen = read(&s);
        std::fs::write(dir.join("reminders").join(format!("{id}.md")), "look at eight\n").unwrap();
        assert_eq!(write(&mut s, &id, &seen, None, T0 + 12).unwrap_err().code(), "changed");
        // That it went off meanwhile changes nothing of it.
        let seen = read(&s);
        assert!(s.fire(&id, T0 + 200).unwrap());

        // Another time, and no file how.
        let to = write(&mut s, &id, &with(&seen, json!({"when": "daily@21:30", "how": " "})), None, T0 + 201).unwrap();
        let r = s.reminder(&id).unwrap();
        assert!(to["next"].as_str().unwrap().ends_with(" 21:30") && to["how"] == "" && r.how.is_none() && r.every.as_deref() == Some("daily@21:30"));
        assert!(!dir.join("reminders").join(format!("{id}.md")).exists());
        // Once, at a time to come.
        let once = write(&mut s, &id, &with(&to, json!({"when": "2030-01-31 09:00"})), None, T0 + 202).unwrap();
        assert_eq!((&once["when"], s.reminder(&id).unwrap().every), (&json!("2030-01-31 09:00"), None));
        for wrong in ["2020-01-31 09:00", "at nine", "daily@25:00", ""] {
            assert_eq!(write(&mut s, &id, &with(&once, json!({"when": wrong})), None, T0 + 203).unwrap_err().code(), "bad_time", "{wrong}");
        }
        assert_eq!(write(&mut s, &id, &with(&once, json!({"content": " "})), None, T0 + 203).unwrap_err().code(), "empty");
        s.cancel_reminder(&id, T0 + 204).unwrap();
        assert_eq!(write(&mut s, &id, &once, None, T0 + 205).unwrap_err().code(), "wrong_state");
    }

    #[test]
    fn a_worker_s_files_are_changed_as_written() {
        let (mut s, dir) = home("edit-worker");
        let at = dir.join("workers/scout");
        std::fs::create_dir_all(&at).unwrap();
        let toml = "# mine\nname = \"scout\"\ndescription = \"looks\"\nharness = \"pi\"\n";
        std::fs::write(at.join("worker.toml"), toml).unwrap();
        std::fs::write(at.join("SOUL.md"), "Look.\n").unwrap();
        let first = read(&s, "scout").unwrap();
        assert_eq!((&first["toml"], &first["soul"]), (&json!(toml), &json!("Look.\n")));

        // Broken, it is not saved.
        let broken = write(&mut s, "scout", &with(&first, json!({"toml": "name = \"scout\"\nharness = \"pi\n", "soul": "no"})), Some(&dir), T0).unwrap_err();
        assert!(broken.code() == "worker_invalid" && broken.to_string().contains("line 2"), "{broken}");
        assert_eq!(read(&s, "scout").unwrap(), first);

        // Saved as written; what is odd in it is said; hc's template too.
        let better = toml.replace("looks", "looks closely") + "modle = \"x\"\n";
        let saved = write(&mut s, "scout", &with(&first, json!({"toml": better, "soul": "Look closely.\n"})), Some(&dir), T0).unwrap();
        assert_eq!((std::fs::read_to_string(at.join("worker.toml")).unwrap(), std::fs::read_to_string(at.join("SOUL.md")).unwrap()), (better, "Look closely.\n".into()));
        assert!(saved["notes"][0].as_str().unwrap().contains("modle"), "{saved}");
        assert!(std::fs::read_to_string(exec::templates_dir(&dir).join("scout.md")).unwrap().contains("description: looks closely\n"));
        assert_eq!(std::fs::read_dir(&at).unwrap().count(), 2);

        assert_eq!(write(&mut s, "scout", &first, Some(&dir), T0).unwrap_err().code(), "changed");
        assert_eq!(read(&s, "trainer").unwrap_err().code(), "not_found");
        assert_eq!(read(&s, "../scout").unwrap_err().code(), "bad_name");
        let workers = |dir: &Path| defined(dir, Kind::Worker, |_| false);
        assert_eq!(workers(&dir)[0]["description"], "looks closely");

        // One broken by hand can be mended here.
        std::fs::write(at.join("worker.toml"), "name =").unwrap();
        assert!(workers(&dir)[0]["wrong"].is_string());
        let mended = with(&read(&s, "scout").unwrap(), json!({"toml": toml}));
        write(&mut s, "scout", &mended, Some(&dir), T0).unwrap();
    }

    #[test]
    fn what_a_worker_runs_on_is_chosen_whatever_else_was_changed() {
        let (mut s, dir) = home("edit-runs");
        let at = dir.join("workers/scout");
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("worker.toml"), "name = \"scout\"\ndescription = \"looks\"\nharness = \"pi\"\n").unwrap();
        std::fs::write(at.join("SOUL.md"), "Look.\n").unwrap();
        assert_eq!(read(&s, "scout").unwrap()["runs"], json!({"harness": "pi", "model": "", "level": ""}));
        std::fs::write(at.join("SOUL.md"), "Look twice.\n").unwrap();
        let to = json!({"harness": "codex", "model": "gpt-x", "level": "high"});
        let now = write(&mut s, "scout", &json!({"runs": to}), None, T0).unwrap();
        assert_eq!((&now["runs"], &now["soul"]), (&to, &json!("Look twice.\n")));
        assert!(now["toml"].as_str().unwrap().contains("model_reasoning_effort=\"high\""), "{now}");
        // With its texts, it is those that are saved.
        let texts = with(&now, json!({"toml": "name = \"scout\"\ndescription = \"looks\"\nharness = \"pi\"\n"}));
        assert_eq!(write(&mut s, "scout", &texts, None, T0).unwrap()["runs"]["harness"], "pi");
        assert_eq!(write(&mut s, "scout", &json!({"runs": {"harness": "nope", "model": "x", "level": ""}}), None, T0).unwrap_err().code(), "worker_invalid");
    }

    #[test]
    fn a_bot_s_files_are_changed_too() {
        let (mut s, dir) = home("edit-bot");
        let at = dir.join("bots/nova");
        std::fs::create_dir_all(&at).unwrap();
        let toml = "name = \"nova\"\ndescription = \"leads\"\nharness = \"agy\"\n";
        std::fs::write(at.join("bot.toml"), toml).unwrap();
        let first = read(&s, "nova").unwrap();
        assert_eq!((&first["kind"], &first["toml"], &first["soul"]), (&json!("bot"), &json!(toml), &json!("")));
        let goes_on = |linked: bool| defined(&dir, Kind::Bot, |_| linked)[0]["goes_on"].clone();
        assert_eq!((goes_on(false), goes_on(true)), (json!(false), json!(true)));

        let broken = write(&mut s, "nova", &with(&first, json!({"toml": "name ="})), Some(&dir), T0).unwrap_err();
        assert_eq!(broken.code(), "bot_invalid");
        // `keep` is a bot's: no note that it isn't known.
        let saved = write(&mut s, "nova", &with(&first, json!({"toml": format!("{toml}keep = true\n"), "soul": "Lead.\n"})), Some(&dir), T0).unwrap();
        assert_eq!((&saved["notes"], std::fs::read_to_string(at.join("SOUL.md")).unwrap()), (&json!([]), "Lead.\n".into()));
        assert_eq!(goes_on(false), true);
        assert!(std::fs::read_to_string(exec::templates_dir(&dir).join("nova.md")).unwrap().contains("bot exec"));
        assert_eq!(write(&mut s, "nova", &first, Some(&dir), T0).unwrap_err().code(), "changed");
    }
}
