//! yonderd listening to chat apps (I1): a thread for each link of a bot
//! long-polls WeChat for messages, or holds Feishu's long connection, and
//! writes its owner's to the ledger (`Store::heard`), where the rounds
//! deliver them like reminders; an event from Feishu is acknowledged
//! once written, so one not written comes again. A listener ends when the
//! daemon stops, when its link is unlinked, revoked or linked again (the
//! next round starts one for the new link), or when WeChat stops taking
//! the token (the link is revoked). It never ends otherwise: a failed
//! poll or connection is tried again, 2 seconds later, then twice as long
//! up to 30; polls are a second apart at least. One ended for no such
//! reason (it panicked) is started again by the next round. Its news (a
//! line for the log, or "messages came") goes to the daemon on a channel:
//! the daemon's log and ledger are its own. The owner's pictures and
//! files on WeChat are fetched before their message is written, and the
//! message says where they were kept (`inbox`); a listener removes its
//! bot's old ones as it starts and once a day.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::daemon::LEDGER_WAIT;
use crate::feishu::{self, Feishu};
use crate::inbox;
use crate::keychain::{Keychain, feishu_account, wechat_account};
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
pub fn poll(store: &mut Store, ilink: &Ilink, link: &mut Link, token: &str, home: &Path) -> Result<Polled, String> {
    let mut got = match ilink.updates(&link.base_url, token, &link.cursor) {
        Err(wechat::Error::Revoked) => {
            store.revoke(link, "WeChat no longer takes its token: link it again", when::now()).map_err(|e| e.to_string())?;
            return Ok(Polled::Revoked);
        }
        got => got.map_err(|e| e.to_string())?,
    };
    for m in got.messages.iter_mut().filter(|m| m.from == link.owner && !m.media.is_empty()) {
        fetch(ilink, home, &link.bot, m);
    }
    let Some(heard) = store.heard(link, &got.cursor, &got.messages, when::now()).map_err(|e| e.to_string())? else {
        return Ok(Polled::Changed);
    };
    link.cursor = got.cursor;
    // "Typing…" to the owner while its bot works on it; shown or not.
    if heard.taken > 0
        && let Some(last) = got.messages.iter().rev().find(|m| m.from == link.owner)
    {
        let _ = ilink.typing(&link.base_url, token, &link.owner, last.context.as_deref(), true);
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
            Some(size) if size > wechat::MAX_FILE => Err(format!("{}, over {} MB", inbox::size(size), wechat::MAX_FILE >> 20)),
            _ => ilink.fetch(media).map_err(|e| e.to_string()).and_then(|bytes| {
                let path = day.join(inbox::name(media, &m.id, n + 1, &bytes));
                inbox::save(&path, &bytes).map(|()| (path, bytes.len() as u64)).map_err(|e| format!("not saved: {e}"))
            }),
        };
        lines.push(match &kept {
            Ok((path, n)) => inbox::line(media, Ok((path, *n))),
            Err(why) => inbox::line(media, Err(why)),
        });
    }
    m.text = m.text.lines().chain(lines.iter().map(String::as_str)).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
}

/// Says `text` to `bot`'s owner about their message `about`
/// (`<platform>/<its id>`), where it came: on WeChat in parts if long,
/// with the context of their latest message; on Feishu in reply to it
/// (in the chat it was in), else said in that chat (`said_in`). How the
/// daemon answers. A WeChat token no longer taken revokes the link.
pub fn answer(store: &mut Store, bot: &str, about: &str, text: &str) -> Result<(), String> {
    let (via, _) = about.split_once('/').unwrap_or((about, ""));
    let name = app(via);
    let link = store.link_of(bot, via).map_err(|e| e.to_string())?.filter(|l| l.state == "linked").ok_or_else(|| format!("{bot} is not linked to {name}"))?;
    let account = if via == "feishu" { feishu_account(bot) } else { wechat_account(bot) };
    let secret = Keychain::from_env().get(&account).map_err(|e| e.to_string())?.ok_or_else(|| format!("{bot}'s {name} secret is not in the keychain"))?;
    if via == "feishu" {
        let feishu = Feishu::from_env().map_err(|e| e.to_string())?;
        let token = feishu.token(&link.account, &secret).map_err(|e| e.to_string())?;
        return answer_feishu(store, &feishu, &token, bot, about, &link.owner, text).map_err(|e| e.to_string());
    }
    let ilink = Ilink::from_env().map_err(|e| e.to_string())?;
    for part in wechat::parts(text) {
        match ilink.send(&link.base_url, &secret, &link.owner, &part, link.context.as_deref()) {
            Err(wechat::Error::Revoked) => {
                let _ = store.revoke(&link, "WeChat no longer takes its token: link it again", when::now());
                return Err(wechat::Error::Revoked.to_string());
            }
            sent => sent.map_err(|e| e.to_string())?,
        }
    }
    Ok(())
}

/// `answer` on Feishu, with `token`: in reply to `about`; not taken (the
/// message gone, say), said in its chat instead (`said_in`).
fn answer_feishu(store: &Store, feishu: &Feishu, token: &str, bot: &str, about: &str, owner: &str, text: &str) -> Result<(), feishu::Error> {
    let id = about.split_once('/').map_or("", |(_, id)| id);
    let replied = if id.is_empty() { Err(feishu::Error::Refused("no message to reply to".into())) } else { feishu.reply(token, id, text) };
    match replied {
        Err(feishu::Error::Refused(_)) => feishu.send(token, &said_in(store, bot, about, owner), text),
        done => done,
    }
}

/// The Feishu chat the owner's message `about` was said in: its group (its
/// envelope's `group`), else their private chat with the bot (`owner`,
/// their open_id); also when that is not known. Never the chat they wrote
/// in last: that may be a group the answer is not for.
fn said_in(store: &Store, bot: &str, about: &str, owner: &str) -> String {
    store.group_of(bot, about).ok().flatten().unwrap_or_else(|| owner.to_owned())
}

/// The app's name: `wechat` is WeChat, `feishu` Feishu.
pub fn app(platform: &str) -> &'static str {
    match platform {
        "feishu" => "Feishu",
        _ => "WeChat",
    }
}

/// A line for the log about what a poll heard, if anything.
pub fn told(bot: &str, platform: &str, heard: &Heard) -> Option<String> {
    let name = app(platform);
    match (heard.taken, heard.others) {
        (0, 0) => None,
        (n, 0) => Some(format!("heard {n} from {bot}'s owner on {name}")),
        (n, o) => Some(format!("heard {n} from {bot}'s owner on {name}; dropped {o} from others")),
    }
}

/// Writes down what Feishu's event `payload` says to `link`'s bot: a
/// message from its owner, in a private chat or @-mentioning it in a
/// group; one to it from anyone else is dropped, and counted; one in a
/// group not to it, only dropped. None if the link changed meanwhile.
pub fn hear_feishu(store: &mut Store, link: &Link, payload: &[u8]) -> Result<Option<Heard>, String> {
    let Some(said) = feishu::said(payload) else { return Ok(Some(Heard::default())) };
    let me = link.me.as_deref().unwrap_or_default();
    if !said.addressed(me) {
        return Ok(Some(Heard::default()));
    }
    store.heard(link, "", &[said.inbound(me)], when::now()).map_err(|e| e.to_string())
}

/// The listeners running, one per link.
pub struct Listeners {
    home: PathBuf,
    stop: &'static AtomicBool,
    news: Sender<News>,
    running: HashMap<(String, String), Running>,
}

struct Running {
    linked_at: String,
    mine: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

impl Listeners {
    pub fn new(home: PathBuf, stop: &'static AtomicBool, news: Sender<News>) -> Listeners {
        Listeners { home, stop, news, running: HashMap::new() }
    }

    /// One listener for each of `links` linked, none for others; one
    /// for an older link of the same bot and app stops. A link whose
    /// token or secret is not in the keychain is revoked.
    pub fn keep(&mut self, store: &mut Store, links: &[Link]) {
        let linked: HashMap<(String, String), &Link> = links.iter().filter(|l| l.state == "linked").map(|l| ((l.bot.clone(), l.platform.clone()), l)).collect();
        self.running.retain(|key, r| {
            let keep = linked.get(key).is_some_and(|l| l.linked_at == r.linked_at) && !r.thread.is_finished();
            if !keep {
                r.mine.store(true, Ordering::Relaxed);
            }
            keep
        });
        for (key, link) in linked {
            if self.running.contains_key(&key) || self.stop.load(Ordering::Relaxed) {
                continue;
            }
            let (bot, name) = (&link.bot, app(&link.platform));
            let account = if link.platform == "feishu" { feishu_account(bot) } else { wechat_account(bot) };
            let secret = match Keychain::from_env().get(&account) {
                Ok(Some(secret)) => secret,
                Ok(None) => {
                    let _ = store.revoke(link, "its secret is not in the keychain: link it again", when::now());
                    let _ = self.news.send(News::Log(format!("{bot}'s {name} secret is not in the keychain; the link is revoked")));
                    continue;
                }
                Err(e) => {
                    let _ = self.news.send(News::Log(format!("{bot}'s {name} secret: {e}; trying next round")));
                    continue;
                }
            };
            let mine = Arc::new(AtomicBool::new(false));
            let linked_at = link.linked_at.clone();
            let (home, link, stop, news, flag) = (self.home.clone(), link.clone(), self.stop, self.news.clone(), mine.clone());
            let thread = if link.platform == "feishu" {
                std::thread::spawn(move || listen_feishu(home, link, secret, flag, stop, news))
            } else {
                std::thread::spawn(move || listen(home, link, secret, flag, stop, news))
            };
            self.running.insert(key, Running { linked_at, mine, thread });
        }
    }
}

/// Holds `link`'s long connection to Feishu, app secret `secret`,
/// writing down its owner's messages, until stopped or the link changes.
fn listen_feishu(home: PathBuf, link: Link, secret: String, mine: Arc<AtomicBool>, all: &'static AtomicBool, news: Sender<News>) {
    let stopped = || mine.load(Ordering::Relaxed) || all.load(Ordering::Relaxed);
    let say = |line: String| drop(news.send(News::Log(line)));
    let bot = link.bot.clone();
    let (feishu, mut store) = match Feishu::from_env().map_err(|e| e.to_string()).and_then(|f| Store::open(&home).map(|s| (f, s)).map_err(|e| e.to_string())) {
        Ok(got) => got,
        Err(e) => return say(format!("not listening to {bot}'s Feishu: {e}")),
    };
    let _ = store.set_busy_timeout(LEDGER_WAIT);
    say(format!("listening to {bot}'s Feishu"));
    let (mut wait, mut trouble) = (RETRY_FIRST, String::new());
    while !stopped() {
        let went = feishu.endpoint(&link.account, &secret).and_then(|at| feishu.connect(&at)).map_err(|e| e.to_string()).and_then(|mut conn| {
            if !trouble.is_empty() {
                say(format!("{bot}'s Feishu answers again"));
            }
            (wait, trouble) = (RETRY_FIRST, String::new());
            while !stopped() {
                let Some(event) = conn.next(Duration::from_millis(500)).map_err(|e| e.to_string())? else { continue };
                // Not written: not acknowledged, so it comes again.
                let Some(heard) = hear_feishu(&mut store, &link, &event.payload)? else { return Ok(true) };
                conn.ack(&event).map_err(|e| e.to_string())?;
                if let Some(line) = told(&bot, "feishu", &heard) {
                    say(line);
                }
                if heard.taken > 0 {
                    let _ = news.send(News::Heard);
                }
            }
            Ok(false)
        });
        match went {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => {
                if e != trouble {
                    say(format!("{bot}'s Feishu: {e}; trying again"));
                    trouble = e;
                }
                let until = std::time::Instant::now() + wait;
                while !stopped() && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(100));
                }
                wait = (wait * 2).min(RETRY_MOST);
            }
        }
    }
}

fn listen(home: PathBuf, mut link: Link, token: String, mine: Arc<AtomicBool>, all: &'static AtomicBool, news: Sender<News>) {
    let stopped = || mine.load(Ordering::Relaxed) || all.load(Ordering::Relaxed);
    let say = |line: String| drop(news.send(News::Log(line)));
    let bot = link.bot.clone();
    let (ilink, mut store) = match Ilink::from_env().map_err(|e| e.to_string()).and_then(|i| Store::open(&home).map(|s| (i, s)).map_err(|e| e.to_string())) {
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
                Ok(n) => say(format!("removed {n} days of {bot}'s WeChat pictures and files, older than {} days", inbox::KEEP_DAYS)),
                Err(e) => say(format!("removing {bot}'s old WeChat pictures and files: {e}")),
            }
        }
        let began = std::time::Instant::now();
        match poll(&mut store, &ilink, &mut link, &token, &home) {
            Ok(Polled::Heard(heard)) => {
                if !trouble.is_empty() {
                    say(format!("{bot}'s WeChat answers again"));
                }
                (wait, trouble) = (RETRY_FIRST, String::new());
                if let Some(line) = told(&bot, "wechat", &heard) {
                    say(line);
                }
                if heard.taken > 0 {
                    let _ = news.send(News::Heard);
                }
                pause(began + POLL_APART);
            }
            Ok(Polled::Changed) => return,
            Ok(Polled::Revoked) => return say(format!("{bot}'s WeChat no longer takes its token; the link is revoked: yonder wechat link {bot}")),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feishu::tests::event;
    use serde_json::{json, Value};

    /// An answer that cannot be a reply goes to the chat its message was
    /// said in: its group, else the private chat; never the chat the owner
    /// wrote in last (here a group).
    #[test]
    fn an_answer_not_taken_as_a_reply_stays_in_its_chat() {
        let dir = crate::test_dir("an_answer_not_taken_as_a_reply_stays_in_its_chat");
        let mut s = Store::open(&dir).unwrap();
        let link = s.link("nova", "feishu", "cli_1", "ou_owner", "https://open.feishu.cn", Some("ou_nova\nnova"), 0).unwrap();
        let nova = json!([{ "key": "@_user_1", "id": { "open_id": "ou_nova" }, "name": "nova" }]);
        hear_feishu(&mut s, &link, &event("om_1", "ou_owner", "oc_p", false, "in private", json!([]))).unwrap();
        hear_feishu(&mut s, &link, &event("om_2", "ou_owner", "oc_g", true, "@_user_1 in the group", nova)).unwrap();
        assert_eq!(s.link_of("nova", "feishu").unwrap().unwrap().context.as_deref(), Some("oc_g"));
        assert_eq!(said_in(&s, "nova", "feishu/om_1", "ou_owner"), "ou_owner");
        assert_eq!(said_in(&s, "nova", "feishu/om_2", "ou_owner"), "oc_g");
        assert_eq!(said_in(&s, "nova", "feishu/", "ou_owner"), "ou_owner");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A loopback Feishu refusing every reply (code 230011, the message
    /// withdrawn) and taking every other message; each request's path and
    /// body, as it came.
    fn refusing_replies() -> (String, std::sync::mpsc::Receiver<(String, Value)>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
                reader.read_line(&mut first).unwrap();
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap();
                    }
                    line.clear();
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
                let answer = if path.ends_with("/reply") { json!({ "code": 230011, "msg": "the message was withdrawn" }) } else { json!({ "code": 0, "data": {} }) }.to_string();
                let _ = tx.send((path, serde_json::from_slice(&body).unwrap_or(Value::Null)));
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
            }
        });
        (url, rx)
    }

    /// Feishu refusing the reply: the answer to a group message goes to
    /// that group, to a private one to the owner, though they wrote in
    /// another group since.
    #[test]
    fn an_answer_feishu_does_not_take_as_a_reply_goes_to_its_chat() {
        let dir = crate::test_dir("an_answer_feishu_does_not_take_as_a_reply_goes_to_its_chat");
        let mut s = Store::open(&dir).unwrap();
        let link = s.link("nova", "feishu", "cli_1", "ou_owner", "https://open.feishu.cn", Some("ou_nova\nnova"), 0).unwrap();
        let nova = json!([{ "key": "@_user_1", "id": { "open_id": "ou_nova" }, "name": "nova" }]);
        hear_feishu(&mut s, &link, &event("om_1", "ou_owner", "oc_p", false, "in private", json!([]))).unwrap();
        hear_feishu(&mut s, &link, &event("om_2", "ou_owner", "oc_g", true, "@_user_1 in a group", nova.clone())).unwrap();
        hear_feishu(&mut s, &link, &event("om_3", "ou_owner", "oc_h", true, "@_user_1 in another", nova)).unwrap();
        assert_eq!(s.link_of("nova", "feishu").unwrap().unwrap().context.as_deref(), Some("oc_h"));
        let (url, got) = refusing_replies();
        let feishu = crate::feishu::tests::at(&url);
        let asked = |about: &str, text: &str| {
            answer_feishu(&s, &feishu, "t-1", "nova", about, "ou_owner", text).unwrap();
            let wait = std::time::Duration::from_secs(5);
            let id = about.split_once('/').unwrap().1;
            let (reply, sent) = (got.recv_timeout(wait).unwrap(), got.recv_timeout(wait).unwrap());
            assert_eq!(reply.0, format!("/open-apis/im/v1/messages/{id}/reply"));
            (sent.0, sent.1["receive_id"].as_str().unwrap_or_default().to_owned(), sent.1["content"].as_str().unwrap_or_default().to_owned())
        };
        let to_group = asked("feishu/om_2", "for the group");
        assert_eq!(to_group, ("/open-apis/im/v1/messages?receive_id_type=chat_id".into(), "oc_g".into(), json!({ "text": "for the group" }).to_string()));
        let to_owner = asked("feishu/om_1", "for you");
        assert_eq!(to_owner, ("/open-apis/im/v1/messages?receive_id_type=open_id".into(), "ou_owner".into(), json!({ "text": "for you" }).to_string()));
        assert!(got.try_recv().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// On Feishu its owner's messages to the bot are taken: in a private
    /// chat, or @-mentioning it in a group; another's are dropped.
    #[test]
    fn feishu_takes_the_owner_s_messages_to_its_bot() {
        let dir = crate::test_dir("feishu_takes_the_owner_s_messages_to_its_bot");
        let mut s = Store::open(&dir).unwrap();
        let link = s.link("nova", "feishu", "cli_1", "ou_owner", "https://open.feishu.cn", Some("ou_nova\nnova"), 0).unwrap();
        let hear = |s: &mut Store, payload: &[u8]| hear_feishu(s, &link, payload).unwrap().map(|h| (h.taken, h.others));
        let nova = json!([{ "key": "@_user_1", "id": { "open_id": "ou_nova" }, "name": "nova" }]);
        assert_eq!(hear(&mut s, &event("om_1", "ou_owner", "oc_p", false, "hi", json!([]))), Some((1, 0)));
        assert_eq!(hear(&mut s, &event("om_2", "ou_owner", "oc_g", true, "to the rest", json!([]))), Some((0, 0)));
        assert_eq!(hear(&mut s, &event("om_3", "ou_else", "oc_p", false, "spam", json!([]))), Some((0, 1)));
        assert_eq!(hear(&mut s, &event("om_6", "ou_ops", "oc_g", true, "done", json!([]))), Some((0, 0)));
        assert_eq!(hear(&mut s, &event("om_4", "ou_owner", "oc_g", true, "@_user_1 status?", nova)), Some((1, 0)));
        assert_eq!(hear(&mut s, br#"{"header":{"event_type":"im.chat.updated_v1"}}"#), Some((0, 0)));
        let (claimed, _) = s.claim_pending("nova", crate::firing::BATCH_BYTES, true).unwrap();
        assert_eq!(claimed.iter().map(|d| d.what.as_str()).collect::<Vec<_>>(), ["feishu/om_1", "feishu/om_4"]);
        assert!(claimed[1].body.ends_with("]\nstatus?"), "{}", claimed[1].body);
        assert_eq!(s.link_of("nova", "feishu").unwrap().unwrap().context.as_deref(), Some("oc_g"));
        s.unlink("nova", "feishu").unwrap();
        assert_eq!(hear_feishu(&mut s, &link, &event("om_5", "ou_owner", "oc_p", false, "late", json!([]))).unwrap(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
