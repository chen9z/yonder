//! yonderd listening to chat apps (I1): a thread for each linked bot
//! long-polls WeChat for messages and writes its owner's to the ledger
//! (`Store::heard`), where the rounds deliver them like reminders. A
//! listener ends when the daemon stops, when its link is unlinked,
//! revoked or linked again (the next round starts one for the new link),
//! or when WeChat stops taking the token (the link is revoked). It never
//! ends otherwise: a failed poll is tried again, 2 seconds later, then
//! twice as long up to 30; polls are a second apart at least. One ended
//! for no such reason (it panicked) is
//! started again by the next round. Its news (a line for the log, or
//! "messages came") goes to the daemon on a channel: the daemon's log
//! and ledger are its own. The owner's pictures and files are fetched
//! before their message is written, and the message says where they
//! were kept (`inbox`); a listener removes its bot's old ones as it
//! starts and once a day.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::daemon::LEDGER_WAIT;
use crate::inbox;
use crate::keychain::{Keychain, wechat_account};
use crate::links::{Heard, Link};
use crate::store::Store;
use crate::wechat::{self, Ilink, Inbound};
use crate::when;

const RETRY_FIRST: Duration = Duration::from_secs(2);
/// Polls are at least this far apart, should WeChat answer at once with
/// nothing again and again (it waits up to `LONG_POLL` for news).
const POLL_APART: Duration = Duration::from_secs(1);
const RETRY_MOST: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    Log(String),
    /// Messages were written for a bot: deliver now.
    Heard,
}

/// How a poll went.
#[derive(Debug, PartialEq, Eq)]
pub enum Polled {
    Heard(Heard),
    /// The link changed meanwhile: this listener is done.
    Changed,
    /// WeChat no longer takes the token: the link is revoked.
    Revoked,
}

/// One poll of `link` for messages, written down, with the owner's
/// pictures and files kept in `home` (`inbox`).
pub fn poll(
    store: &mut Store,
    ilink: &Ilink,
    link: &mut Link,
    token: &str,
    home: &Path,
) -> Result<Polled, String> {
    let mut got = match ilink.updates(&link.base_url, token, &link.cursor) {
        Err(wechat::Error::Revoked) => {
            store
                .revoke(
                    &link.bot,
                    &link.linked_at,
                    "WeChat no longer takes its token: link it again",
                    when::now(),
                )
                .map_err(|e| e.to_string())?;
            return Ok(Polled::Revoked);
        }
        got => got.map_err(|e| e.to_string())?,
    };
    for m in got
        .messages
        .iter_mut()
        .filter(|m| m.from == link.owner && !m.media.is_empty())
    {
        fetch(ilink, home, &link.bot, m);
    }
    let Some(heard) = store
        .heard(link, &got.cursor, &got.messages, when::now())
        .map_err(|e| e.to_string())?
    else {
        return Ok(Polled::Changed);
    };
    link.cursor = got.cursor;
    // "Typing…" to the owner while its bot works on it; shown or not.
    if heard.taken > 0
        && let Some(last) = got.messages.iter().rev().find(|m| m.from == link.owner)
    {
        let _ = ilink.typing(
            &link.base_url,
            token,
            &link.owner,
            last.context.as_deref(),
            true,
        );
    }
    Ok(Polled::Heard(heard))
}

/// Fetches the pictures and files of `m`, the owner's message to `bot`,
/// into today's folder; a line for each goes after its text: where it is
/// kept, or why not. Fetched again if the message comes again (written
/// over: the same name).
fn fetch(ilink: &Ilink, home: &Path, bot: &str, m: &mut Inbound) {
    let day = inbox::day(home, bot, when::now());
    let mut lines = Vec::new();
    for (n, media) in m.media.iter().enumerate() {
        let kept = match media.size {
            Some(size) if size > wechat::MAX_FILE => Err(format!(
                "{}, over {} MB",
                inbox::size(size),
                wechat::MAX_FILE >> 20
            )),
            _ => ilink
                .fetch(media)
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    let path = day.join(inbox::name(media, &m.id, n + 1, &bytes));
                    inbox::save(&path, &bytes)
                        .map(|()| (path, bytes.len() as u64))
                        .map_err(|e| format!("not saved: {e}"))
                }),
        };
        lines.push(match &kept {
            Ok((path, n)) => inbox::line(media, Ok((path, *n))),
            Err(why) => inbox::line(media, Err(why)),
        });
    }
    m.text = m
        .text
        .lines()
        .chain(lines.iter().map(String::as_str))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
}

/// Says `text` to `bot`'s owner on WeChat, in parts if long, with the
/// context of their latest message: how the daemon answers a command. A
/// token no longer taken revokes the link.
pub fn answer(store: &mut Store, bot: &str, text: &str) -> Result<(), String> {
    let link = store
        .link_of(bot)
        .map_err(|e| e.to_string())?
        .filter(|l| l.state == "linked")
        .ok_or_else(|| format!("{bot} is not linked to WeChat"))?;
    let token = Keychain::from_env()
        .get(&wechat_account(bot))
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{bot}'s WeChat token is not in the keychain"))?;
    let ilink = Ilink::from_env().map_err(|e| e.to_string())?;
    for part in wechat::parts(text) {
        match ilink.send(
            &link.base_url,
            &token,
            &link.owner,
            &part,
            link.context.as_deref(),
        ) {
            Err(wechat::Error::Revoked) => {
                let _ = store.revoke(
                    bot,
                    &link.linked_at,
                    "WeChat no longer takes its token: link it again",
                    when::now(),
                );
                return Err(wechat::Error::Revoked.to_string());
            }
            sent => sent.map_err(|e| e.to_string())?,
        }
    }
    Ok(())
}

/// A line for the log about what a poll heard, if anything.
pub fn told(bot: &str, heard: &Heard) -> Option<String> {
    match (heard.taken, heard.others) {
        (0, 0) => None,
        (n, 0) => Some(format!("heard {n} from {bot}'s owner on WeChat")),
        (n, o) => Some(format!(
            "heard {n} from {bot}'s owner on WeChat; dropped {o} from others"
        )),
    }
}

/// The listeners running, one per linked bot.
pub struct Listeners {
    home: PathBuf,
    stop: &'static AtomicBool,
    news: Sender<News>,
    running: HashMap<String, Running>,
}

struct Running {
    linked_at: String,
    mine: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Listeners {
    pub fn new(home: PathBuf, stop: &'static AtomicBool, news: Sender<News>) -> Listeners {
        Listeners {
            home,
            stop,
            news,
            running: HashMap::new(),
        }
    }

    /// One listener for each of `links` linked, none for others; one
    /// for an older link of the same bot stops. A bot whose token is not
    /// in the keychain is revoked.
    pub fn keep(&mut self, store: &mut Store, links: &[Link]) {
        let linked: HashMap<&str, &Link> = links
            .iter()
            .filter(|l| l.state == "linked")
            .map(|l| (l.bot.as_str(), l))
            .collect();
        self.running.retain(|bot, r| {
            let keep = linked
                .get(bot.as_str())
                .is_some_and(|l| l.linked_at == r.linked_at)
                && !r.thread.is_finished();
            if !keep {
                r.mine.store(true, Ordering::Relaxed);
            }
            keep
        });
        for (bot, link) in linked {
            if self.running.contains_key(bot) || self.stop.load(Ordering::Relaxed) {
                continue;
            }
            let token = match Keychain::from_env().get(&wechat_account(bot)) {
                Ok(Some(token)) => token,
                Ok(None) => {
                    let _ = store.revoke(
                        bot,
                        &link.linked_at,
                        "its token is not in the keychain: link it again",
                        when::now(),
                    );
                    let _ = self.news.send(News::Log(format!(
                        "{bot}'s WeChat token is not in the keychain; the link is revoked"
                    )));
                    continue;
                }
                Err(e) => {
                    let _ = self.news.send(News::Log(format!(
                        "{bot}'s WeChat token: {e}; trying next round"
                    )));
                    continue;
                }
            };
            let mine = Arc::new(AtomicBool::new(false));
            let linked_at = link.linked_at.clone();
            let (home, link, stop, news, flag) = (
                self.home.clone(),
                link.clone(),
                self.stop,
                self.news.clone(),
                mine.clone(),
            );
            let thread = std::thread::spawn(move || listen(home, link, token, flag, stop, news));
            self.running.insert(
                bot.to_owned(),
                Running {
                    linked_at,
                    mine,
                    thread,
                },
            );
        }
    }
}

fn listen(
    home: PathBuf,
    mut link: Link,
    token: String,
    mine: Arc<AtomicBool>,
    all: &'static AtomicBool,
    news: Sender<News>,
) {
    let stopped = || mine.load(Ordering::Relaxed) || all.load(Ordering::Relaxed);
    let say = |line: String| drop(news.send(News::Log(line)));
    let bot = link.bot.clone();
    let (ilink, mut store) = match Ilink::from_env().map_err(|e| e.to_string()).and_then(|i| {
        Store::open(&home)
            .map(|s| (i, s))
            .map_err(|e| e.to_string())
    }) {
        Ok(got) => got,
        Err(e) => return say(format!("not listening to {bot}'s WeChat: {e}")),
    };
    let _ = store.set_busy_timeout(LEDGER_WAIT);
    say(format!("listening to {bot}'s WeChat"));
    // None: not yet (an Instant a day back is before the clock's start on a
    // computer up less than a day, and panics).
    let mut tidied: Option<std::time::Instant> = None;
    let (mut wait, mut trouble) = (RETRY_FIRST, String::new());
    let pause = |until: std::time::Instant| {
        while !stopped() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    while !stopped() {
        if tidied.is_none_or(|t| t.elapsed() >= Duration::from_secs(86_400)) {
            tidied = Some(std::time::Instant::now());
            match inbox::tidy(&home, &bot, when::now()) {
                Ok(0) => {}
                Ok(n) => say(format!(
                    "removed {n} days of {bot}'s WeChat pictures and files, older than {} days",
                    inbox::KEEP_DAYS
                )),
                Err(e) => say(format!(
                    "removing {bot}'s old WeChat pictures and files: {e}"
                )),
            }
        }
        let began = std::time::Instant::now();
        match poll(&mut store, &ilink, &mut link, &token, &home) {
            Ok(Polled::Heard(heard)) => {
                if !trouble.is_empty() {
                    say(format!("{bot}'s WeChat answers again"));
                }
                (wait, trouble) = (RETRY_FIRST, String::new());
                if let Some(line) = told(&bot, &heard) {
                    say(line);
                }
                if heard.taken > 0 {
                    let _ = news.send(News::Heard);
                }
                pause(began + POLL_APART);
            }
            Ok(Polled::Changed) => return,
            Ok(Polled::Revoked) => {
                return say(format!(
                    "{bot}'s WeChat no longer takes its token; the link is revoked: yonder wechat link {bot}"
                ));
            }
            Err(e) => {
                if e != trouble {
                    say(format!("{bot}'s WeChat: {e}; trying again"));
                    trouble = e;
                }
                pause(std::time::Instant::now() + wait);
                wait = (wait * 2).min(RETRY_MOST);
            }
        }
    }
}
