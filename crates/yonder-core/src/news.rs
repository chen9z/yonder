//! What is new for the owner (`news`, ADR 0085), shown over whatever
//! conversation they are in till they have seen it, on any device: a row is
//! there as long as it is unseen. No bot has to tell of it: what a bot said
//! last in a turn the owner started, or another agent did, or the owner's
//! answer, is read in its conversation once the turn is over (`results`);
//! what came of a reminder or a wait is what `remind done` says
//! (`Store::end_run`), not that turn's words. A bot stopped at an error is
//! told of too, and no longer once it goes on.

use herdc_transcript::post::{What, posts};
use herdc_transcript::{Line, Said};
use rusqlite::{OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;

use crate::redact::redact;
use crate::store::{Result, Store};
use crate::when::format_utc;

/// Unseen for this long, it is news no more.
const KEPT: i64 = 7 * 86_400;
/// At an error for this long, a bot is told of: its harness may try again.
const AT_ERROR: i64 = 180;
/// The daemon's last round this long ago: it isn't running, or hangs.
const HEARS: i64 = 120;
/// How much of what was said is kept: its conversation has it whole.
const SAID: usize = 600;

/// What a bot said last in a turn the owner wants to hear of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Its row in the conversation; empty, as its words: it is done, and
    /// its conversation can't be read.
    pub line: String,
    pub at: u64,
    pub said: String,
}

/// What `rows`, a conversation, has of turns over since `since` (ms).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    pub results: Vec<Outcome>,
    /// When the last of its turns ended; None: the last isn't over in it.
    pub upto: Option<u64>,
    /// Why the last one failed, and its row, if it did.
    pub failed: Option<(String, String)>,
}

/// Whether the owner wants to hear what comes of a turn `opened` so: by
/// their words typed there, by their answer, or by an agent.
fn wanted(opened: &Said) -> bool {
    match opened {
        Said::You { text, images } => *images > 0 && text.trim().is_empty() || posts(text).iter().any(|p| matches!(p.what, What::Typed | What::Answer)),
        Said::Told { .. } => true,
        _ => false,
    }
}

/// The agent a turn `opened` so was started by, if by one alone.
fn starter(opened: &[&Said]) -> Option<String> {
    let mut all = opened.iter().map(|o| if let Said::Told { from: Some(from), .. } = o { Some(from.clone()) } else { None });
    let first = all.next()??;
    all.all(|o| o.as_ref() == Some(&first)).then_some(first)
}

/// Whether the turn (`rows`) wrote back to `from` (`t32 ivy`): whoever
/// asked has it then, and tells the owner.
fn wrote_back(rows: &[Line], from: &str) -> bool {
    let to = |command: &str| {
        command.split("hc send").skip(1).any(|rest| rest.split(|c: char| c.is_whitespace() || "'\"`\\".contains(c)).filter(|w| !w.is_empty() && !w.starts_with('-')).take(1).any(|w| from.split_whitespace().any(|f| f == w)))
    };
    rows.iter().any(|r| matches!(&r.said, Said::Tools(calls) if calls.iter().any(|c| to(&c.input) || to(&c.said))))
}

pub fn results(rows: &[Line], since: u64) -> Heard {
    let opens = |l: &Line| matches!(l.said, Said::You { .. } | Said::Told { .. });
    let ends = |l: &Line| matches!(l.said, Said::Reply(_) | Said::Failed(_) | Said::Stopped);
    let rows: Vec<&Line> = rows.iter().filter(|l| !matches!(l.said, Said::Changed(_) | Said::Compacted)).collect();
    let mut heard = Heard::default();
    let mut at = rows.iter().position(|l| opens(l)).unwrap_or(rows.len());
    while at < rows.len() {
        // What came in while it worked is in the same turn.
        let next = (at + 1..rows.len()).find(|n| opens(rows[*n]) && ends(rows[n - 1])).unwrap_or(rows.len());
        let turn: Vec<Line> = rows[at..next].iter().map(|l| (*l).clone()).collect();
        at = next;
        let last = turn.last().expect("its opening at least");
        heard.upto = ends(last).then_some(last.at);
        heard.failed = if let Said::Failed(why) = &last.said { Some((why.clone(), last.id.clone())) } else { None };
        let Said::Reply(words) = &last.said else { continue };
        let opened: Vec<&Said> = turn.iter().filter(|l| opens(l)).map(|l| &l.said).collect();
        if last.at > since && !words.trim().is_empty() && opened.iter().any(|o| wanted(o)) && !starter(&opened).is_some_and(|from| wrote_back(&turn, &from)) {
            heard.results.push(Outcome { line: last.id.clone(), at: last.at, said: words.trim().to_owned() });
        }
    }
    heard
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct News {
    pub id: i64,
    pub bot: String,
    /// Its words, or of a bot at an error, why; empty: not known.
    pub said: String,
    /// It could not be done; or the bot is stopped at an error.
    pub failed: bool,
    /// Its row in the bot's conversation.
    pub line: Option<String>,
    /// What it came of, a reminder or a wait: its id, and what it is.
    pub of: Option<String>,
    pub title: Option<String>,
    pub file: Option<String>,
    pub at: String,
}

fn kept(said: &str) -> String {
    redact(&said.chars().take(SAID).collect::<String>())
}

/// What came of delivery `id` (a reminder's, or a wait's) is news.
pub(crate) fn of_run(tx: &Transaction, id: i64, failed: bool, now: i64) -> Result<()> {
    tx.execute("INSERT INTO news (bot, said, failed, delivery, at) SELECT bot, coalesce(run_said, ''), ?2, id, ?3 FROM deliveries WHERE id = ?1 AND bot IS NOT NULL", params![id, failed, format_utc(now)])?;
    Ok(())
}

impl Store {
    /// Whether what bots say is heard now: the daemon runs. If not, that
    /// one is done is told by whoever watches its terminal.
    pub fn hears(&self, now: i64) -> Result<bool> {
        Ok(self.meta("last_tick_at")?.is_some_and(|at| at >= format_utc(now - HEARS)))
    }

    /// What the owner has not seen, newest first.
    pub fn news(&self) -> Result<Vec<News>> {
        let mut stmt = self.conn.prepare(
            "SELECT n.id, n.bot, n.said, n.failed, n.line, coalesce(r.id, w.id), coalesce(r.content, w.what), d.run_file, n.at
             FROM news n LEFT JOIN deliveries d ON d.id = n.delivery LEFT JOIN reminders r ON r.id = d.reminder_id LEFT JOIN waits w ON w.delivery = d.id ORDER BY n.id DESC",
        )?;
        let row = |r: &Row| Ok(News { id: r.get(0)?, bot: r.get(1)?, said: r.get(2)?, failed: r.get(3)?, line: r.get(4)?, of: r.get(5)?, title: r.get(6)?, file: r.get(7)?, at: r.get(8)? });
        Ok(stmt.query_map([], row)?.collect::<rusqlite::Result<_>>()?)
    }

    /// The owner has seen `ids`: one gone already is no mistake (seen on
    /// another device).
    pub fn seen(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for id in ids {
            tx.execute("DELETE FROM news WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn expire_news(&mut self, now: i64) -> Result<usize> {
        Ok(self.conn.execute("DELETE FROM news WHERE at < ?1", [format_utc(now - KEPT)])?)
    }

    /// Up to which turn of which terminal `bot` was heard, and till when
    /// (ms); None: never.
    pub fn heard_to(&self, bot: &str) -> Result<Option<(String, u64)>> {
        Ok(self.meta(&format!("heard:{bot}"))?.and_then(|h| h.rsplit_once(' ').and_then(|(turn, at)| Some((turn.to_owned(), at.parse().ok()?)))))
    }

    /// `bot` is heard up to `turn`, till `at`, with these `results`.
    pub fn hear(&mut self, bot: &str, turn: &str, at: u64, results: &[Outcome]) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for r in results {
            tx.execute("INSERT INTO news (bot, said, line, at) VALUES (?1, ?2, nullif(?3, ''), ?4)", params![bot, kept(&r.said), r.line, format_utc((r.at / 1000) as i64)])?;
        }
        tx.execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value", params![format!("heard:{bot}"), format!("{turn} {at}")])?;
        tx.commit()?;
        Ok(())
    }

    /// Whether `bot`, at an error or not (`is`), is to be told of now: once,
    /// after a while of it. Going on, it is news no more.
    pub fn at_error(&mut self, bot: &str, is: bool, now: i64) -> Result<bool> {
        const TOLD: &str = "told";
        let key = format!("error:{bot}");
        let was: Option<String> = self.conn.query_row("SELECT value FROM meta WHERE key = ?1", [&key], |r| r.get(0)).optional()?;
        match (is, was) {
            (false, None) => Ok(false),
            (false, Some(_)) => {
                let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute("DELETE FROM meta WHERE key = ?1", [&key])?;
                tx.execute("DELETE FROM news WHERE bot = ?1 AND failed AND delivery IS NULL", [bot])?;
                tx.commit()?;
                Ok(false)
            }
            (true, None) => self.set_meta(&key, &format_utc(now)).map(|()| false),
            (true, Some(since)) => Ok(since != TOLD && since <= format_utc(now - AT_ERROR)),
        }
    }

    /// `bot` is stopped at an error: why, and its row in the conversation,
    /// if its session says.
    pub fn stopped_at(&mut self, bot: &str, why: Option<(&str, &str)>, now: i64) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO news (bot, said, failed, line, at) VALUES (?1, ?2, 1, ?3, ?4)", params![bot, kept(why.map_or("", |w| w.0)), why.map(|w| w.1), format_utc(now)])?;
        tx.execute("UPDATE meta SET value = 'told' WHERE key = ?1", [format!("error:{bot}")])?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use herdc_transcript::Call;

    fn rows(all: &[(Said, u64)]) -> Vec<Line> {
        all.iter().enumerate().map(|(n, (said, at))| Line { id: format!("l{n}"), said: said.clone(), at: *at }).collect()
    }
    fn you(text: &str) -> Said {
        Said::You { text: text.into(), images: 0 }
    }
    fn told(from: &str) -> Said {
        Said::Told { from: Some(from.into()), text: "done".into() }
    }
    fn says(text: &str) -> Said {
        Said::Reply(text.into())
    }
    fn ran(command: &str) -> Said {
        Said::Tools(vec![Call { name: "bash".into(), input: command.into(), ..Call::default() }])
    }
    fn said(all: &[(Said, u64)], since: u64) -> Vec<String> {
        results(&rows(all), since).results.into_iter().map(|r| r.said).collect()
    }

    #[test]
    fn what_comes_of_the_owner_s_words_and_of_an_agent_s_is_heard() {
        let all = [
            (you("put it up"), 1),
            (ran("hc send t7 'put it up'"), 2),
            (says("Taken on"), 3),
            (told("t7 ops"), 10),
            (ran("curl -I x"), 11),
            (says("It is up"), 12),
            (you("[yonder kind=remind id=R-0001 trigger=time due=2026-01-05T00:00:00Z]\nlook"), 20),
            (says("Nothing new there"), 21),
            (you("[yonder kind=answer id=Q-0001 at=2026-01-05T00:00:00Z]\nStop it\n\nYou asked: Stop gpu-box?"), 30),
            (says("Stopped it"), 31),
        ];
        assert_eq!(said(&all, 0), ["Taken on", "It is up", "Stopped it"]);
        assert_eq!(said(&all, 12), ["Stopped it"], "heard before");
        let heard = results(&rows(&all), 0);
        assert_eq!((heard.upto, heard.results[1].line.as_str()), (Some(31), "l5"));
    }

    #[test]
    fn what_goes_back_to_the_agent_that_asked_is_that_one_s_to_tell() {
        let turn = |command: &str| said(&[(told("t7 nova"), 1), (ran(command), 2), (says("Handed in"), 3)], 0);
        assert!(turn("hc send t7 'all done'").is_empty() && turn("cd x && hc send --json nova \"done\"").is_empty());
        assert_eq!(turn("hc send t8 'you too'"), ["Handed in"]);
        // The owner wrote there too: they are to hear.
        assert_eq!(said(&[(told("t7 nova"), 1), (you("how is it?"), 2), (ran("hc send t7 'x'"), 3), (says("Done"), 4)], 0), ["Done"]);
    }

    #[test]
    fn a_turn_not_over_in_the_file_is_not_heard_yet() {
        let on = rows(&[(you("go"), 1), (says("Let me look"), 2), (ran("ls"), 3)]);
        assert_eq!(results(&on, 0), Heard::default());
        // What came in while it worked is answered with it.
        assert_eq!(said(&[(you("go"), 1), (ran("ls"), 2), (told("t7"), 3), (says("Both done"), 4)], 0), ["Both done"]);
        let failed = results(&rows(&[(you("go"), 1), (Said::Failed("429 no credits".into()), 2)]), 0);
        assert_eq!((failed.results.len(), failed.failed), (0, Some(("429 no credits".into(), "l1".into()))));
        assert!(results(&rows(&[(you("go"), 1), (Said::Stopped, 2)]), 0).results.is_empty());
    }

    const T0: i64 = 1_795_668_322;

    #[test]
    fn news_is_there_till_seen_or_a_week_old() {
        let dir = crate::test_dir("news_is_there_till_seen_or_a_week_old");
        let mut s = Store::open(&dir).unwrap();
        assert_eq!(s.heard_to("nova").unwrap(), None);
        assert!(!s.hears(T0).unwrap(), "no daemon ran yet");
        s.set_meta("last_tick_at", &format_utc(T0)).unwrap();
        assert!(s.hears(T0 + HEARS).unwrap() && !s.hears(T0 + HEARS + 1).unwrap());
        let of = |n: u64| Outcome { line: format!("l{n}"), at: (T0 as u64 + n) * 1000, said: format!("result {n}, token sk-1234567890abcdefghijklmno") };
        s.hear("nova", "t9 4", 7, &[of(1), of(2)]).unwrap();
        assert_eq!(s.heard_to("nova").unwrap(), Some(("t9 4".into(), 7)));
        let all = s.news().unwrap();
        assert_eq!(all.iter().map(|n| n.line.as_deref()).collect::<Vec<_>>(), [Some("l2"), Some("l1")]);
        assert!(!all[0].said.contains("abcdef"), "{}", all[0].said);
        s.seen(&[all[0].id, 99]).unwrap();
        assert_eq!(s.news().unwrap().len(), 1);
        // An id is never given twice: a phone tells by it what is new.
        s.hear("nova", "t9 5", 8, &[of(3)]).unwrap();
        assert!(s.news().unwrap()[0].id > all[0].id);
        assert_eq!((s.expire_news(T0 + KEPT).unwrap(), s.expire_news(T0 + KEPT + 4).unwrap()), (0, 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_bot_at_an_error_is_told_of_once_and_till_it_goes_on() {
        let dir = crate::test_dir("a_bot_at_an_error_is_told_of_once_and_till_it_goes_on");
        let mut s = Store::open(&dir).unwrap();
        assert!(!s.at_error("nova", true, T0).unwrap() && !s.at_error("nova", true, T0 + AT_ERROR - 1).unwrap());
        assert!(s.at_error("nova", true, T0 + AT_ERROR).unwrap());
        s.stopped_at("nova", Some(("no credits", "l9")), T0 + AT_ERROR).unwrap();
        assert!(!s.at_error("nova", true, T0 + 9000).unwrap());
        s.hear("nova", "t9 4", 7, &[Outcome { line: "l1".into(), at: T0 as u64 * 1000, said: "up".into() }]).unwrap();
        assert!(!s.at_error("nova", false, T0 + 9001).unwrap());
        assert_eq!(s.news().unwrap().into_iter().map(|n| n.said).collect::<Vec<_>>(), ["up"]);
        // Once more: told anew.
        s.at_error("nova", true, T0 + 9100).unwrap();
        assert!(s.at_error("nova", true, T0 + 9100 + AT_ERROR).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
