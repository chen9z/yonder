//! What is written to an agent while its computer can't be reached: kept
//! on the phone and sent, in the order written, once it can be. One small
//! state machine, a message at most once (`docs/adr/0005`, `0057`):
//!
//! - `Waiting`: sent once the computer is there, the agent runs and asks
//!   nothing. A day on, it is `Held`.
//! - `Going`: kept as that before it goes. Taken, it is gone from here;
//!   surely not in (no line, a question), `Waiting` again; not sure, or the
//!   app stopped meanwhile, `Held`.
//! - `Held`: never sent by itself. It goes as it shows in the conversation,
//!   as the person takes it back into the field, or a week on.

use crate::i18n::t;
use crate::live::{known, off, Live};
use herdc_engine::tools::transcript::{self, Line, NotSent, Said};
use herdc_engine::{Note, View};
use nsh_core::prelude::*;
use nsh_core::storage::Storage;
use serde::{Deserialize, Serialize};
use std::time::Duration;

const KEY: &str = "later";

/// Kept at most.
const MOST: usize = 32;

const DAY: u64 = 24 * 3600 * 1000;

/// Written longer ago than this, a message may no longer be meant.
const OLD: u64 = DAY;

/// Held this long, nobody comes for it.
const KEPT: u64 = 7 * DAY;

/// Surely not in, it is tried again no sooner: the view may be behind.
const AGAIN: Duration = Duration::from_secs(2);

/// The phone's and the computer's clocks may be this far apart (ms).
const APART: u64 = 2000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Waiting,
    Going,
    Held(Why),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// It may have got there.
    Unsure,
    Old,
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Later {
    pub n: u64,
    /// To whom, as drafts are kept ([`crate::terminal::draft_key`]).
    pub who: String,
    /// Its name, to say it by.
    pub name: String,
    pub text: String,
    /// When it was written, and when it last went (ms).
    pub at: u64,
    pub went: u64,
    pub state: State,
}

#[derive(Clone, Default, PartialEq)]
struct All {
    loaded: bool,
    all: Vec<Later>,
}

/// The one taken last: its conversation shows it until it is in there.
#[derive(Clone, Default, PartialEq)]
pub struct Taken(pub Option<Later>);

fn list() -> Signal<All> {
    let l = global::<All>();
    if !l.with_untracked(|l| l.loaded) {
        let all = Storage::get_item(KEY).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        l.set(All { loaded: true, all });
    }
    l
}

/// Changes what is kept, if `f` does.
fn change(f: impl FnOnce(&mut Vec<Later>)) {
    let l = list();
    let was = l.with_untracked(|l| l.all.clone());
    let mut all = was.clone();
    f(&mut all);
    if all == was {
        return;
    }
    if let Err(e) = Storage::set_item(KEY, serde_json::to_string(&all).unwrap_or_default()) {
        log::warn!("messages to send later not kept: {e:?}");
    }
    l.set(All { loaded: true, all });
}

/// Those to `who`, in the order written (followed).
pub fn to(who: &str) -> Vec<Later> {
    list().with(|l| l.all.iter().filter(|m| m.who == who).cloned().collect())
}

/// Whether one to `who` is yet to go: what is written now goes after it.
pub fn before(who: &str) -> bool {
    list().with_untracked(|l| l.all.iter().any(|m| m.who == who && !matches!(m.state, State::Held(_))))
}

/// Keeps `text`, written `at`, for `who`; false: no more are kept.
pub fn add(who: &str, name: &str, text: &str, at: u64, state: State) -> bool {
    let mut kept = false;
    change(|all| {
        if all.len() < MOST {
            let n = all.iter().map(|m| m.n + 1).max().unwrap_or(0);
            all.push(Later { n, who: who.to_owned(), name: name.to_owned(), text: text.to_owned(), at, went: at, state });
            all.sort_by_key(|m| m.at);
            kept = true;
        }
    });
    kept
}

/// Message `n`'s words, no longer kept here; None while it goes.
pub fn take_back(n: u64) -> Option<String> {
    let mut words = None;
    change(|all| {
        if let Some(i) = all.iter().position(|m| m.n == n && m.state != State::Going) {
            words = Some(all.remove(i).text);
        }
    });
    words
}

/// Those to `who` that may have got there and are among `lines` did.
pub fn shown(who: &str, lines: &[Line]) {
    change(|all| all.retain(|m| !(m.who == who && got_there(m, lines))));
}

fn got_there(m: &Later, lines: &[Line]) -> bool {
    m.state == State::Held(Why::Unsure) && lines.iter().any(|l| l.at + APART >= m.went && matches!(&l.said, Said::You { text, .. } if text == m.text.trim()))
}

/// What is to be done with a message.
#[derive(Clone, Debug, PartialEq)]
enum Does {
    Send(String),
    Hold(Why),
}

/// What to do now on `computer`, showing `v`: with the first yet to go to
/// each, none while one goes.
fn next(all: &[Later], v: &View, computer: &str, now: u64) -> Vec<(u64, Does)> {
    if !known(v) {
        return Vec::new();
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for m in all.iter().filter(|m| !matches!(m.state, State::Held(_))) {
        let Some(to) = m.who.strip_prefix(computer).and_then(|w| w.strip_prefix('\0')) else { continue };
        if seen.contains(&m.who.as_str()) {
            continue;
        }
        seen.push(&m.who);
        if m.state == State::Going {
            continue;
        }
        if now.saturating_sub(m.at) > OLD {
            out.push((m.n, Does::Hold(Why::Old)));
            continue;
        }
        // A bot wherever it runs now; a terminal gone, the core says so.
        let address = match to.strip_prefix("bot:") {
            Some(bot) => crate::bots::find(v, bot).map(|f| f.address),
            None => Some(to.to_owned()),
        };
        let Some(address) = address else { continue };
        let there = address.split_once('/').is_none_or(|(machine, _)| v.machines.iter().any(|m| m.name.as_deref() == Some(machine) && m.state == "connected"));
        if there && v.terminal(&address).is_none_or(|t| t["status"] != "blocked") {
            out.push((m.n, Does::Send(address)));
        }
    }
    out
}

fn set(n: u64, state: State) {
    change(|all| {
        if let Some(m) = all.iter_mut().find(|m| m.n == n) {
            m.state = state;
        }
    });
}

/// Held, and said: its conversation may not be on screen.
fn hold(live: &Live, n: u64, why: Why) {
    let Some(name) = list().with_untracked(|l| l.all.iter().find(|m| m.n == n).map(|m| m.name.clone())) else { return };
    live.say(Note::error(t!("Your message to {}", name), said(&why)));
    set(n, State::Held(why));
}

/// Why a message is held.
pub fn said(why: &Why) -> String {
    match why {
        Why::Unsure => t!("It may have got there: the line went as it was sent.").into(),
        Why::Old => t!("Not sent: it waited more than a day.").into(),
        Why::Refused(why) => format!("{}: {why}", t!("Not sent")),
    }
}

/// Sends what waits for `live`'s computer whenever it can be, for as long
/// as the connection is kept.
pub fn follow(live: &Live) {
    let computer = live.computer.id();
    let of = format!("{computer}\0");
    // Going as the app stopped, or as another computer was opened: nobody
    // hears any more whether it got there.
    let cut: Vec<u64> = list().with_untracked(|l| l.all.iter().filter(|m| m.who.starts_with(&of) && m.state == State::Going).map(|m| m.n).collect());
    for n in cut {
        hold(live, n, Why::Unsure);
    }
    let now = crate::chat::now_ms();
    change(|all| all.retain(|m| !(matches!(m.state, State::Held(_)) && now.saturating_sub(m.at) > KEPT)));
    let (live, all, owner) = (live.clone(), list(), Owner::current());
    effect(move || {
        let does = live.view.with(|v| all.with(|l| next(&l.all, v, &computer, crate::chat::now_ms())));
        untracked(|| {
            for (n, does) in does {
                match does {
                    Does::Hold(why) => hold(&live, n, why),
                    Does::Send(address) => owner.run(|| go(live.clone(), n, address)),
                }
            }
        });
    });
}

fn go(live: Live, n: u64, address: String) {
    let mut words = None;
    change(|all| {
        if let Some(m) = all.iter_mut().find(|m| m.n == n) {
            (m.state, m.went) = (State::Going, crate::chat::now_ms());
            words = Some(m.text.clone());
        }
    });
    let Some(words) = words else { return };
    crate::away::wrote(&live, &address);
    spawn(async move {
        let went = match live.there(crate::chat::machine_of(&live, &address)) {
            Ok(there) => off(async move { transcript::send(&there, &address, &words).await }).await.unwrap_or(Err(NotSent::Unsure(String::new()))),
            Err(_) => Err(NotSent::NoLine),
        };
        match went {
            Ok(()) => {
                let mut taken = None;
                change(|all| {
                    if let Some(i) = all.iter().position(|m| m.n == n) {
                        taken = Some(all.remove(i));
                    }
                });
                global::<Taken>().set(Taken(taken));
            }
            Err(NotSent::NoLine | NotSent::Blocked) => {
                off(tokio::time::sleep(AGAIN)).await;
                set(n, State::Waiting);
            }
            Err(NotSent::Refused(why)) => hold(&live, n, Why::Refused(why)),
            Err(NotSent::Unsure(_)) => hold(&live, n, Why::Unsure),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use herdc_engine::{Link, Machine};
    use serde_json::json;

    fn message(n: u64, to: &str, at: u64, state: State) -> Later {
        Later { n, who: format!("mac\0{to}"), name: to.into(), text: "go on".into(), at, went: at, state }
    }

    fn view(status: &str) -> View {
        let machine = |name: Option<&str>, state: &str| Machine { name: name.map(str::to_owned), state: state.into(), layout: "ready", error: None, host: None };
        View {
            link: Link::Connected { core: "mac".into(), version: "1".into() },
            machines: vec![machine(None, "connected"), machine(Some("gpu-box"), "unreachable")],
            terminals: vec![json!({ "address": "t7", "status": status, "state": "live", "labels": { "yonder.bot": "nova" } }), json!({ "address": "t9", "status": "working", "state": "live" })],
            ..View::default()
        }
    }

    #[test]
    fn each_gets_its_first_once_it_is_there_and_asks_nothing() {
        let all = [message(1, "bot:nova", 10, State::Held(Why::Unsure)), message(2, "bot:nova", 11, State::Waiting), message(3, "bot:nova", 12, State::Waiting), message(4, "t9", 13, State::Waiting)];
        let send = |n, to: &str| (n, Does::Send(to.to_owned()));
        assert_eq!(next(&all, &view("idle"), "mac", 20), [send(2, "t7"), send(4, "t9")]);
        // Asked something, its words would answer that.
        assert_eq!(next(&all, &view("blocked"), "mac", 20), [send(4, "t9")]);
        // Not reached; another computer.
        assert_eq!(next(&all, &View { link: Link::Connecting, ..view("idle") }, "mac", 20), []);
        assert_eq!(next(&all, &view("idle"), "studio", 20), []);
        // One going: the rest after it.
        let going = [message(2, "bot:nova", 11, State::Going), message(3, "bot:nova", 12, State::Waiting)];
        assert_eq!(next(&going, &view("idle"), "mac", 20), []);
        // A bot not running, a machine away: they wait; not over a day.
        let away = [message(1, "bot:ops", 10, State::Waiting), message(2, "gpu-box/t3", 10, State::Waiting)];
        assert_eq!(next(&away, &view("idle"), "mac", 10 + OLD), []);
        assert_eq!(next(&away, &view("idle"), "mac", 11 + OLD), [(1, Does::Hold(Why::Old)), (2, Does::Hold(Why::Old))]);
    }

    #[test]
    fn one_that_may_have_got_there_did_if_it_shows_since() {
        let line = |at, text: &str| Line { id: "a".into(), at, said: Said::You { text: text.into(), images: 0 } };
        let m = message(1, "t9", 100_000, State::Held(Why::Unsure));
        assert!(got_there(&m, &[line(99_000, "go on")]));
        assert!(!got_there(&m, &[line(50_000, "go on"), line(100_001, "stop")]), "an older one, other words");
        assert!(!got_there(&message(1, "t9", 100_000, State::Waiting), &[line(100_001, "go on")]), "it never went");
    }
}
