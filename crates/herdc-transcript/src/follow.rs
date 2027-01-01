//! What a screen looks at, told to it as it changes (`yonder follow`,
//! `docs/adr/0075`): one line that stays open, instead of asking again and
//! again. The screen says what it looks at ([`Looks`], a JSON line each
//! time that changes); the computer says what is so and then only what
//! changed ([`Told`], JSON Lines). The phone and the web page speak the
//! same.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Line;
use crate::feed::Out;

/// What it says it speaks; a screen checks it.
pub const PROTOCOL: u32 = 1;

/// All a screen looks at now: what isn't in it is neither read nor told.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Looks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub talk: Option<Talk>,
    /// What each agent said last.
    pub lasts: bool,
    /// The agents there are (the phone has them from the core).
    pub agents: bool,
    /// What the owner follows: the mark of what it has ("": nothing).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matters: Option<String>,
    /// A word now and then though nothing changed: hearing none, the line
    /// is gone.
    pub beat: bool,
}

/// A conversation on the screen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Talk {
    /// Its terminal.
    pub t: String,
    /// Which look this is: another, and it is told from `cursor` on; the
    /// same, it goes on from what was told.
    pub n: u64,
    /// What the screen has of it (`feed::Cursor`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// How often earlier lines were asked for: once more, and they come.
    pub earlier: u32,
    /// What its terminal shows too.
    pub screen: bool,
}

/// What the computer says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "snake_case")]
pub enum Told {
    Header { protocol: u32 },
    /// An answer as `yonder feed` gives it, for look `n`; the first comes
    /// though nothing changed. `earlier`: with the lines asked for so often.
    Talk { n: u64, earlier: u32, outs: Vec<Out> },
    /// What its terminal shows, and its agent's status just then.
    Screen { n: u64, status: String, text: String },
    /// What the agent in terminal `t` said last, cut short.
    Last { t: String, #[serde(default, skip_serializing_if = "Option::is_none")] bot: Option<String>, line: Line },
    /// `wrong`: why they aren't known (`agents` null then).
    Agents { agents: Value, #[serde(default, skip_serializing_if = "Option::is_none")] wrong: Option<String> },
    /// What the owner follows, whole.
    Matters { all: Value },
    /// It is still what the screen has.
    Same,
    /// What changed in it since ([`changed`]).
    Changed { set: Value },
    Beat,
}

/// What `now` has that `was` had not, for [`apply`]: each field that
/// changed; of a list of things known by an `id`, those that changed and
/// the order they are all in.
pub fn changed(was: &Value, now: &Value) -> Value {
    let mut set = Map::new();
    for (k, v) in now.as_object().into_iter().flatten().filter(|(k, v)| was.get(k.as_str()) != Some(v)) {
        let to = match (ids(v), was.get(k).and_then(ids)) {
            (Some(ids), Some(_)) => {
                let had = was[k].as_array().expect("a list");
                let new: Vec<&Value> = v.as_array().expect("a list").iter().filter(|x| !had.contains(x)).collect();
                json!({"ids": ids, "new": new})
            }
            _ => json!({ "is": v }),
        };
        set.insert(k.clone(), to);
    }
    Value::Object(set)
}

/// The ids of a list of things that each have one.
fn ids(list: &Value) -> Option<Vec<&Value>> {
    list.as_array()?.iter().map(|x| x.get("id")).collect()
}

/// `was` with what changed; None: it doesn't fit, all of it is needed.
pub fn apply(was: &Value, set: &Value) -> Option<Value> {
    let mut now = was.as_object()?.clone();
    for (k, to) in set.as_object()? {
        let v = match (to.get("is"), to["ids"].as_array(), to["new"].as_array()) {
            (Some(v), ..) => v.clone(),
            (None, Some(ids), Some(new)) => {
                let had = was[k].as_array()?;
                Value::Array(ids.iter().map(|id| new.iter().chain(had).find(|x| x["id"] == *id).cloned()).collect::<Option<_>>()?)
            }
            _ => return None,
        };
        now.insert(k.clone(), v);
    }
    Some(Value::Object(now))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_goes_and_makes_the_same() {
        let was = json!({"asks": [], "waits": [{"id": "W-1", "state": "open"}, {"id": "W-2", "state": "open"}, {"id": "W-3", "state": "done"}], "lead": "nova", "workers": [{"name": "scout"}], "mark": "a"});
        let mut now = was.clone();
        now["waits"] = json!([{"id": "W-4", "state": "open"}, {"id": "W-2", "state": "done"}, {"id": "W-1", "state": "open"}]);
        now["workers"] = json!([{"name": "scout"}, {"name": "builder"}]);
        now["mark"] = json!("b");
        let set = changed(&was, &now);
        assert_eq!(set["waits"], json!({"ids": ["W-4", "W-2", "W-1"], "new": [{"id": "W-4", "state": "open"}, {"id": "W-2", "state": "done"}]}));
        assert_eq!(set.as_object().unwrap().keys().collect::<Vec<_>>(), ["mark", "waits", "workers"]);
        assert_eq!(apply(&was, &set), Some(now.clone()));
        assert_eq!(changed(&now, &now), json!({}));
        // A list empty before has all of it new.
        let asked = json!({"asks": [{"id": "Q-1"}]});
        assert_eq!(apply(&was, &changed(&was, &asked)).unwrap()["asks"], asked["asks"]);
        // Not what it was told from: nothing is guessed.
        assert_eq!(apply(&json!({"waits": []}), &set), None);
    }

    #[test]
    fn a_look_says_only_what_it_needs() {
        let looks = Looks { talk: Some(Talk { t: "t7".into(), n: 2, ..Talk::default() }), beat: true, ..Looks::default() };
        let said = serde_json::to_string(&looks).unwrap();
        assert_eq!(serde_json::from_str::<Looks>(&said).unwrap(), looks);
        assert_eq!(serde_json::from_str::<Looks>(r#"{"talk":{"t":"t7","n":2},"beat":true}"#).unwrap(), looks);
    }
}
