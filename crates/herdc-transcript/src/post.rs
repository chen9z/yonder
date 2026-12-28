//! What Yonder typed in for the owner or on its own (`[yonder kind=… id=…]`
//! and a body, `yonder-model`'s envelope), told apart from what the person
//! typed, and what of it a card shows (ADR 0068): what it is, a title, the
//! words that matter. How the bodies read is `yonder-core`'s; its tests hold
//! the two together.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// The person's own: typed there, or in WeChat (a command there).
    Typed,
    Message,
    Command,
    Reminder,
    /// What the worker that does a reminder says: what it found, or that
    /// it could not do it.
    Found,
    NotDone,
    /// What a bot waited for: it came, it didn't in time, it can't be told.
    Came,
    NotCome,
    Unclear,
    /// The owner's answer to what a bot asked, or that there is none.
    Answer,
    PutAway,
    /// A job: given to it, sent back, its check failed, all its parts over,
    /// stopped without handing in (or a worker at a reminder, without a word), words added, called off; another's words;
    /// to its lead: handed in, in trouble.
    Given,
    Back,
    Failed,
    Parts,
    Stopped,
    Added,
    Dropped,
    Told,
    HandedIn,
    Trouble,
    Other,
}

impl What {
    /// Whether these are the person's own words.
    pub fn own(self) -> bool {
        matches!(self, What::Typed | What::Message | What::Command)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Post {
    pub what: What,
    /// When it was sent, or due (ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    /// One line (empty for the person's own words).
    pub title: String,
    /// The words that matter beside it; often none.
    pub said: String,
    /// All of it, as the agent got it, without its header.
    pub body: String,
}

/// What a header line says, by name.
type Fields<'a> = Vec<(&'a str, &'a str)>;

/// `text`, a message, as what is in it: several are typed in at once.
pub fn posts(text: &str) -> Vec<Post> {
    let mut found: Vec<(Fields, Vec<String>)> = vec![Default::default()];
    for line in text.lines() {
        match header(line) {
            Some(fields) => found.push((fields, Vec::new())),
            None => found.last_mut().expect("never empty").1.push(unescaped(line)),
        }
    }
    let all = found.into_iter().map(|(fields, body)| (fields, body.join("\n").trim().to_owned()));
    all.filter(|(fields, body)| !fields.is_empty() || !body.is_empty()).map(|(fields, body)| post(&fields, body)).collect()
}

/// A header line's fields, if `line` is one.
fn header(line: &str) -> Option<Fields<'_>> {
    let inside = line.trim().strip_prefix("[yonder ")?.strip_suffix(']')?;
    let fields: Fields = inside.split_whitespace().filter_map(|f| f.split_once('=')).collect();
    let has = |k| fields.iter().any(|(key, _)| *key == k);
    (has("kind") && has("id")).then_some(fields)
}

/// A body's line starting `[yonder` came as `\[yonder`.
fn unescaped(line: &str) -> String {
    let words = line.trim_start();
    match words.strip_prefix("\\[yonder") {
        Some(rest) => format!("{}[yonder{rest}", &line[..line.len() - words.len()]),
        None => line.to_owned(),
    }
}

fn post(fields: &[(&str, &str)], body: String) -> Post {
    let field = |k: &str| fields.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
    let at = field("at").or_else(|| field("due")).and_then(crate::epoch_ms);
    let first = body.lines().next().unwrap_or_default();
    // What is before the first of `ends` in `text`.
    let until = |text: &str, ends: &[&str]| ends.iter().filter_map(|e| text.find(e)).min().map_or(text, |i| &text[..i]).trim().to_owned();
    // The rest of the line after `mark`.
    let after = |mark: &str| body.split_once(mark).map(|(_, rest)| rest.lines().next().unwrap_or_default().trim().to_owned());
    // A job's title goes before what became of it.
    let titled = |mark: &str| first.split_once(mark).map_or(first, |(t, _)| t).to_owned();
    let named = |what, title: String| (what, title, String::new());
    let (what, title, said) = match (field("kind").unwrap_or("typed"), field("end").unwrap_or_default()) {
        ("typed", _) => named(What::Typed, String::new()),
        ("message", _) => named(What::Message, String::new()),
        ("command", _) => named(What::Command, String::new()),
        ("remind", end @ ("done" | "failed")) => {
            let by = field("by").unwrap_or_default();
            let (what, mark) = if end == "done" { (What::Found, format!("\n\n{by} says: ")) } else { (What::NotDone, format!("\n\n{by} could not do it: ")) };
            (what, first.to_owned(), until(body.split_once(&mark).map_or("", |(_, w)| w), &["\nIts report: ", "\n\n"]))
        }
        ("remind", "stopped") => named(What::Stopped, titled(": you stopped")),
        ("remind", _) => {
            let asked = until(&body, &["\n\nHow to do it", "\n\nOnce it is all done"]);
            let (title, more) = asked.split_once('\n').unwrap_or((&asked, ""));
            (What::Reminder, title.to_owned(), more.trim().to_owned())
        }
        ("wait", end) => {
            let (what, mark) = match end {
                "came" => (What::Came, "It has come: "),
                "expired" => (What::NotCome, "It has not come in the time you gave it: "),
                _ => (What::Unclear, "it could not be told whether it has come: "),
            };
            named(what, after(mark).unwrap_or_else(|| first.to_owned()))
        }
        ("answer", _) => {
            let title = body.rsplit_once("You asked: ").map_or("", |(_, q)| q.lines().next().unwrap_or_default()).to_owned();
            let said = until(&body, &["\n\n(What came of it", "\n\nYou asked: "]);
            if said.starts_with("The owner put this away") { named(What::PutAway, title) } else { (What::Answer, title, said) }
        }
        ("job", "given") => named(What::Given, first.to_owned()),
        ("job", "back") => (What::Back, titled(": not done yet."), until(body.split_once(" says: ").map_or("", |(_, w)| w), &["\n\n"])),
        ("job", "failed") => (What::Failed, titled(": not done yet."), after("\n> ").unwrap_or_default()),
        ("job", "parts") => named(What::Parts, titled(": all its parts are over")),
        ("job", "stopped") => named(What::Stopped, titled(": you stopped")),
        ("job", "added") => (What::Added, titled(": the owner adds"), body.split_once('\n').map_or("", |(_, w)| w).trim().to_owned()),
        ("job", "dropped") => named(What::Dropped, titled(": the owner wants no more of it")),
        ("job", "told") => {
            let title = first.rsplit_once(": ").map_or(first, |(t, _)| t).to_owned();
            (What::Told, title, until(body.split_once('\n').map_or("", |(_, w)| w), &["\n\nAn answer, if it needs one"]))
        }
        ("job", "handed-in") => {
            let (who, said) = first.split_once(" says it is done: ").unwrap_or((first, ""));
            (What::HandedIn, who.rsplit_once(": ").map_or(who, |(t, _)| t).to_owned(), said.to_owned())
        }
        ("job", "trouble") => (What::Trouble, first.strip_prefix("See how this goes: ").unwrap_or(first).to_owned(), body.lines().nth(1).unwrap_or_default().to_owned()),
        _ => named(What::Other, first.to_owned()),
    };
    Post { what, at, title, said, body }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_told_apart_into_the_person_s_words_and_yonder_s() {
        let all = posts("one more\n[yonder kind=message id=7 at=2026-12-26T14:52:31Z]\nhi\n\\[yonder kind=x id=1]\n[yonder kind=remind id=R-0004 trigger=time due=2026-12-26T14:45:00Z]\nstand-up\nat ten\n\nHow to do it, as /tmp/r.md says now:\n\n# x");
        assert_eq!(all.iter().map(|p| p.what).collect::<Vec<_>>(), [What::Typed, What::Message, What::Reminder]);
        assert_eq!((all[0].body.as_str(), all[1].body.as_str()), ("one more", "hi\n[yonder kind=x id=1]"));
        assert_eq!((all[2].title.as_str(), all[2].said.as_str(), all[2].at), ("stand-up", "at ten", Some(1_798_296_300_000)));
        assert!(all[2].body.ends_with("# x") && all[1].what.own() && !all[2].what.own());
        // Said about, not sent: the person's own.
        for own in ["what is [yonder kind=remind id=R-1]?", "[yonder kind=remind]", "[yonderx kind=a id=b]"] {
            assert_eq!(posts(own).iter().map(|p| (p.what, p.body.as_str())).collect::<Vec<_>>(), [(What::Typed, own)]);
        }
        assert_eq!(posts("  \n"), []);
        // One not known shows all the same; one cut short too (a list's last line).
        assert_eq!(posts("[yonder kind=new id=1]\nsomething\nmore")[0].title, "something");
        let cut = &posts("[yonder kind=answer id=Q-1 at=t]\nNo\n\n(What came")[0];
        assert_eq!((cut.what, cut.title.as_str(), cut.at), (What::Answer, "", None));
    }
}
