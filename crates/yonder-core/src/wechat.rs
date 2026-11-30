//! Personal WeChat through Tencent's iLink bot service
//! (`ilinkai.weixin.qq.com`), as Yonder calls it: the only place that
//! does. Linking is a QR code the owner scans with WeChat
//! (`get_bot_qrcode`, then `get_qrcode_status` until `confirmed`), which
//! gives the bot a token (kept in the keychain), its address and the
//! account that scanned: its owner, the only one it answers. Messages
//! come by long poll (`getupdates`, with a cursor); a reply carries the
//! `context_token` of the owner's latest message (`sendmessage`). Text
//! only: pictures and files are named, not fetched.
//!
//! The protocol follows Mingle's `src/channels/wechat/wechat.ts`
//! (MIT), itself after dsh-im's. iLink does not drop a message sent
//! twice, so a send that timed out may have arrived and is not sent
//! again. Answers may move a poll to another address of Tencent's
//! (`trusted_base`); a token goes nowhere else, and no redirect is
//! followed.

use std::io::Read;
use std::time::Duration;

use serde_json::{Value, json};

/// Where linking starts; `YONDER_ILINK_URL` (tests: only a loopback
/// `http://127.0.0.1:<port>/`) replaces it.
pub const QR_BASE: &str = "https://ilinkai.weixin.qq.com/";
const PROTOCOL_VERSION: &str = "2.4.6";
const CLIENT_VERSION: u32 = (2 << 16) | (4 << 8) | 6;
const BOT_TYPE: &str = "3";
/// A poll for messages or for a scan waits this long for news.
pub const LONG_POLL: Duration = Duration::from_secs(35);
const REQUEST: Duration = Duration::from_secs(15);
/// iLink cuts longer texts; a reply goes in parts of at most this many
/// characters.
pub const MAX_TEXT: usize = 1800;
/// How long a QR code is good for.
pub const QR_LIFETIME: Duration = Duration::from_secs(8 * 60);
/// Tokens of bots linked here a QR request carries (Tencent's client
/// sends its newest 10), so a scan by an account linked already says so.
pub const MAX_LOCAL_TOKENS: usize = 10;
/// iLink's answer for a token no longer good.
const REVOKED: &str = "-14";

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// No answer in time: a send may have arrived.
    #[error("no answer from WeChat in time")]
    Timeout,
    /// Never reached it, or no usable answer.
    #[error("{0}")]
    Network(String),
    /// iLink said no, with this code.
    #[error("WeChat refused ({0})")]
    Refused(String),
    /// The token is no longer good: link again.
    #[error("WeChat no longer takes this bot's token")]
    Revoked,
    /// An answer that cannot be used.
    #[error("{0}")]
    Bad(String),
}

/// A QR code to scan: its ticket, and the page that shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Qr {
    pub ticket: String,
    pub url: String,
}

/// Where a scan is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scan {
    Waiting,
    /// Scanned; confirming on the phone. Poll at `base` from now on.
    Scanned { base: String },
    /// The phone shows a code to type in.
    NeedsCode,
    /// Too many wrong codes.
    CodeBlocked,
    Expired,
    /// The account's bot is linked already (here, if tokens were sent).
    Bound,
    Confirmed(Linked),
    Other(String),
}

/// What a confirmed scan gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    pub token: String,
    /// The bot's id on iLink.
    pub account: String,
    /// The WeChat account that scanned.
    pub owner: String,
    /// Where its calls go.
    pub base: String,
}

/// A text message to the bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inbound {
    pub id: String,
    pub from: String,
    pub text: String,
    /// What a reply to it carries.
    pub context: Option<String>,
    /// When it was sent, in ms since 1970, if said.
    pub at_ms: Option<i64>,
}

/// What a poll for messages brought.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Updates {
    pub messages: Vec<Inbound>,
    /// The cursor to poll from next.
    pub cursor: String,
}

pub struct Ilink {
    agent: ureq::Agent,
    qr_base: String,
    /// Talking to a loopback test server: its http address is trusted.
    loopback: bool,
}

impl Ilink {
    /// iLink, or the loopback server `YONDER_ILINK_URL` names (tests).
    pub fn from_env() -> Result<Ilink, Error> {
        let config = ureq::Agent::config_builder().max_redirects(0).http_status_as_error(false).build();
        let mut ilink = Ilink { agent: config.into(), qr_base: QR_BASE.into(), loopback: false };
        if let Some(url) = std::env::var("YONDER_ILINK_URL").ok().filter(|u| !u.is_empty()) {
            if !is_loopback(&url) {
                return Err(Error::Bad(format!("YONDER_ILINK_URL {url:?} is not http://127.0.0.1:<port>/")));
            }
            ilink.qr_base = slash(&url);
            ilink.loopback = true;
        }
        Ok(ilink)
    }

    /// Where linking starts.
    pub fn qr_base(&self) -> &str {
        &self.qr_base
    }

    /// `raw` as a base address if it is Tencent's (https, a host under
    /// weixin.qq.com or wechat.com, port 443), else `fallback` when it
    /// says nothing.
    pub fn trusted_base(&self, raw: Option<&str>, fallback: &str) -> Result<String, Error> {
        let raw = raw.map(str::trim).unwrap_or_default();
        if raw.is_empty() {
            return Ok(fallback.into());
        }
        if self.loopback && is_loopback(raw) {
            return Ok(slash(raw));
        }
        let url = if raw.contains("://") { raw.to_owned() } else { format!("https://{raw}") };
        let rest = url.strip_prefix("https://").ok_or_else(|| Error::Bad(format!("WeChat gave an address outside Tencent: {raw:?}")))?;
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.strip_suffix(":443").unwrap_or(host).to_ascii_lowercase();
        if !tencent(&host) || path.contains(['?', '#']) {
            return Err(Error::Bad(format!("WeChat gave an address outside Tencent: {raw:?}")));
        }
        Ok(slash(&format!("https://{host}/{path}")))
    }

    fn call(&self, base: &str, endpoint: &str, body: Option<Value>, token: Option<&str>, wait: Duration) -> Result<Value, Error> {
        let url = format!("{base}{endpoint}");
        let answer = match body {
            Some(body) => dress(self.agent.post(&url), token, wait).content_type("application/json").send(body.to_string()),
            None => dress(self.agent.get(&url), token, wait).call(),
        };
        let mut answer = answer.map_err(|e| match e {
            ureq::Error::Timeout(_) => Error::Timeout,
            // Not the URL: it may hold a ticket.
            e => Error::Network(format!("WeChat unreachable: {}", short(&e.to_string()))),
        })?;
        let status = answer.status().as_u16();
        if status != 200 {
            return Err(Error::Network(format!("WeChat answered HTTP {status}")));
        }
        let mut text = String::new();
        answer.body_mut().as_reader().take(4 << 20).read_to_string(&mut text).map_err(|e| match e.kind() {
            std::io::ErrorKind::TimedOut => Error::Timeout,
            _ => Error::Network(format!("reading WeChat's answer: {e}")),
        })?;
        let value: Value = serde_json::from_str(&text).map_err(|_| Error::Bad("WeChat's answer is not JSON".into()))?;
        match refused(&value) {
            Some(code) if code == REVOKED => Err(Error::Revoked),
            Some(code) => Err(Error::Refused(code)),
            None => Ok(value),
        }
    }

    /// A new QR code; `local` are the tokens of bots linked here.
    pub fn begin(&self, local: &[String]) -> Result<Qr, Error> {
        let local: Vec<&String> = local.iter().take(MAX_LOCAL_TOKENS).collect();
        let got = self.call(&self.qr_base, &format!("ilink/bot/get_bot_qrcode?bot_type={BOT_TYPE}"), Some(json!({ "local_token_list": local })), None, REQUEST)?;
        let (Some(ticket), Some(url)) = (got["qrcode"].as_str(), got["qrcode_img_content"].as_str()) else {
            return Err(Error::Bad("WeChat gave no QR code".into()));
        };
        let page = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://").filter(|_| self.loopback));
        let host = page.map(|p| p.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase()).unwrap_or_default();
        if !(self.loopback && host.starts_with("127.0.0.1:")) && !tencent(host.strip_suffix(":443").unwrap_or(&host)) {
            return Err(Error::Bad("WeChat gave a QR page outside Tencent".into()));
        }
        // Whole: the page's address holds the ticket.
        Ok(Qr { ticket: ticket.into(), url: url.into() })
    }

    /// Where the scan of `qr` is, asked at `base` (the QR base until it
    /// says to move), with the code typed in, if any. Waits up to
    /// `LONG_POLL` for news; none is `Waiting`.
    pub fn scan(&self, base: &str, qr: &Qr, code: Option<&str>) -> Result<Scan, Error> {
        let mut endpoint = format!("ilink/bot/get_qrcode_status?qrcode={}", query(&qr.ticket));
        if let Some(code) = code {
            endpoint.push_str(&format!("&verify_code={}", query(code)));
        }
        let got = match self.call(base, &endpoint, None, None, LONG_POLL) {
            Err(Error::Timeout) => return Ok(Scan::Waiting),
            got => got?,
        };
        let s = |k: &str| got[k].as_str().unwrap_or_default().to_owned();
        Ok(match got["status"].as_str().unwrap_or_default() {
            "wait" => Scan::Waiting,
            "scaned" => Scan::Scanned { base: base.into() },
            "scaned_but_redirect" => Scan::Scanned { base: self.trusted_base(got["redirect_host"].as_str(), base)? },
            "need_verifycode" => Scan::NeedsCode,
            "verify_code_blocked" => Scan::CodeBlocked,
            "expired" => Scan::Expired,
            "binded_redirect" => Scan::Bound,
            "confirmed" => {
                let linked = Linked { token: s("bot_token"), account: s("ilink_bot_id"), owner: s("ilink_user_id"), base: self.trusted_base(got["baseurl"].as_str(), base)? };
                if linked.token.is_empty() || linked.account.is_empty() || linked.owner.is_empty() {
                    return Err(Error::Bad("WeChat confirmed without the bot's token or owner".into()));
                }
                Scan::Confirmed(linked)
            }
            other => Scan::Other(other.into()),
        })
    }

    /// Messages since `cursor`, waiting up to `LONG_POLL` for some.
    pub fn updates(&self, base: &str, token: &str, cursor: &str) -> Result<Updates, Error> {
        let body = json!({ "get_updates_buf": cursor, "base_info": base_info() });
        let got = match self.call(base, "ilink/bot/getupdates", Some(body), Some(token), LONG_POLL + Duration::from_secs(5)) {
            // An idle long poll ends in a timeout: nothing new.
            Err(Error::Timeout) => return Ok(Updates { messages: Vec::new(), cursor: cursor.into() }),
            got => got?,
        };
        let messages = got["msgs"].as_array().map(|m| m.iter().filter_map(inbound).collect()).unwrap_or_default();
        let cursor = got["get_updates_buf"].as_str().filter(|c| !c.is_empty()).unwrap_or(cursor).to_owned();
        Ok(Updates { messages, cursor })
    }

    /// Sends `text` (at most `MAX_TEXT` characters) to `to`, carrying
    /// `context`. `Timeout` may have arrived.
    pub fn send(&self, base: &str, token: &str, to: &str, text: &str, context: Option<&str>) -> Result<(), Error> {
        let mut msg = json!({
            "from_user_id": "",
            "to_user_id": to,
            "client_id": format!("yonder-{:08x}{:08x}", random_u32(), random_u32()),
            "message_type": 2,
            "message_state": 2,
            "item_list": [{ "type": 1, "text_item": { "text": text } }],
        });
        if let Some(context) = context {
            msg["context_token"] = context.into();
        }
        self.call(base, "ilink/bot/sendmessage", Some(json!({ "msg": msg, "base_info": base_info() })), Some(token), REQUEST).map(drop)
    }

    /// Shows (or stops showing) "typing…" to `to`.
    pub fn typing(&self, base: &str, token: &str, to: &str, context: Option<&str>, on: bool) -> Result<(), Error> {
        let mut ask = json!({ "ilink_user_id": to, "base_info": base_info() });
        if let Some(context) = context {
            ask["context_token"] = context.into();
        }
        let config = self.call(base, "ilink/bot/getconfig", Some(ask), Some(token), REQUEST)?;
        let Some(ticket) = config["typing_ticket"].as_str() else { return Ok(()) };
        let body = json!({ "ilink_user_id": to, "typing_ticket": ticket, "status": if on { 1 } else { 2 }, "base_info": base_info() });
        self.call(base, "ilink/bot/sendtyping", Some(body), Some(token), REQUEST).map(drop)
    }
}

/// iLink's headers on a request, the token's when there is one, and its
/// time limit.
fn dress<B>(mut r: ureq::RequestBuilder<B>, token: Option<&str>, wait: Duration) -> ureq::RequestBuilder<B> {
    r = r.header("iLink-App-Id", "bot").header("iLink-App-ClientVersion", CLIENT_VERSION.to_string());
    if let Some(token) = token {
        r = r
            .header("AuthorizationType", "ilink_bot_token")
            .header("X-WECHAT-UIN", base64(random_u32().to_string().as_bytes()))
            .header("Authorization", format!("Bearer {token}"));
    }
    r.config().timeout_global(Some(wait)).build()
}

/// `text` in parts iLink sends whole: at most `MAX_TEXT` characters each,
/// cut after a line break where one is near the end.
pub fn parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest: Vec<char> = text.trim().chars().collect();
    while rest.len() > MAX_TEXT {
        let cut = rest[MAX_TEXT / 2..MAX_TEXT].iter().rposition(|&c| c == '\n').map_or(MAX_TEXT, |i| MAX_TEXT / 2 + i + 1);
        parts.push(rest[..cut].iter().collect::<String>().trim_end().to_owned());
        rest.drain(..cut);
    }
    if !rest.is_empty() {
        parts.push(rest.into_iter().collect());
    }
    parts
}

/// An iLink message as Yonder takes it: not the bot's own (type 2), from
/// someone, with an id. Text and voice (as WeChat transcribed it) are
/// read; pictures, files and videos are only named.
pub fn inbound(m: &Value) -> Option<Inbound> {
    if m["message_type"].as_i64() == Some(2) {
        return None;
    }
    let from = m["from_user_id"].as_str().map(str::trim).filter(|f| !f.is_empty())?;
    let id = match &m["message_id"] {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => m["client_id"].as_str().filter(|c| !c.is_empty())?.to_owned(),
    };
    let mut said = Vec::new();
    for item in m["item_list"].as_array().into_iter().flatten() {
        let text = |k: &str| item[k]["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_owned);
        let got = match item["type"].as_i64() {
            Some(1) => text("text_item"),
            Some(3) => text("voice_item").or(Some("[voice, not transcribed]".into())),
            Some(2) => Some("[picture, not shown here]".into()),
            Some(4) => Some(format!("[file {:?}, not fetched]", item["file_item"]["file_name"].as_str().unwrap_or("file"))),
            Some(5) => Some("[video, not shown here]".into()),
            _ => None,
        };
        said.extend(got);
    }
    Some(Inbound {
        id,
        from: from.into(),
        text: said.join("\n"),
        context: m["context_token"].as_str().filter(|c| !c.is_empty()).map(str::to_owned),
        at_ms: m["create_time_ms"].as_i64(),
    })
}

/// A non-zero `ret` or `errcode`, as text.
fn refused(v: &Value) -> Option<String> {
    for field in [&v["ret"], &v["errcode"]] {
        match field {
            Value::Number(n) if n.as_i64() != Some(0) => return Some(n.to_string()),
            Value::String(s) if !s.is_empty() && s != "0" => return Some(s.clone()),
            _ => {}
        }
    }
    None
}

fn base_info() -> Value {
    json!({ "channel_version": PROTOCOL_VERSION, "bot_agent": "Yonder/0.1" })
}

/// A host of Tencent's: weixin.qq.com, wechat.com or under them; no
/// port, no user.
fn tencent(host: &str) -> bool {
    !host.contains(['@', ':']) && ["weixin.qq.com", "wechat.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

fn is_loopback(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:").is_some_and(|rest| {
        let port = rest.split('/').next().unwrap_or_default();
        !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && !rest[port.len()..].contains(['?', '#', '@'])
    })
}

fn slash(url: &str) -> String {
    if url.ends_with('/') { url.to_owned() } else { format!("{url}/") }
}

/// The first line of an error, not too long.
fn short(text: &str) -> String {
    text.lines().next().unwrap_or_default().chars().take(200).collect()
}

/// `s` safe in a query string.
fn query(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn random_u32() -> u32 {
    let mut bytes = [0u8; 4];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes)).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        bytes = (t.subsec_nanos() ^ std::process::id()).to_le_bytes();
    }
    u32::from_le_bytes(bytes)
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ilink(loopback: bool) -> Ilink {
        Ilink { agent: ureq::Agent::new_with_defaults(), qr_base: QR_BASE.into(), loopback }
    }

    #[test]
    fn only_tencent_s_addresses_are_used() {
        let i = ilink(false);
        assert_eq!(i.trusted_base(None, QR_BASE).unwrap(), QR_BASE);
        assert_eq!(i.trusted_base(Some(" "), QR_BASE).unwrap(), QR_BASE);
        assert_eq!(i.trusted_base(Some("sz.ilinkai.weixin.qq.com"), QR_BASE).unwrap(), "https://sz.ilinkai.weixin.qq.com/");
        assert_eq!(i.trusted_base(Some("https://ILINK.wechat.com:443/x"), QR_BASE).unwrap(), "https://ilink.wechat.com/x/");
        for bad in ["http://ilinkai.weixin.qq.com", "https://weixin.qq.com.example.org", "https://evil-weixin.qq.com", "https://a.weixin.qq.com:8443", "https://u@a.weixin.qq.com", "https://a.weixin.qq.com/?x", "http://127.0.0.1:9/"] {
            assert!(i.trusted_base(Some(bad), QR_BASE).is_err(), "{bad}");
        }
        // A test's loopback server, only when it is the one set.
        assert_eq!(ilink(true).trusted_base(Some("http://127.0.0.1:9"), QR_BASE).unwrap(), "http://127.0.0.1:9/");
        assert!(ilink(true).trusted_base(Some("http://127.0.0.1:9@x/"), QR_BASE).is_err());
    }

    #[test]
    fn messages_are_read_as_text() {
        let m = json!({
            "message_id": 7, "from_user_id": "o9@im.wechat", "message_type": 1, "context_token": "ctx",
            "create_time_ms": 1_795_668_322_000i64,
            "item_list": [
                { "type": 1, "text_item": { "text": " hi " } },
                { "type": 3, "voice_item": { "text": "call mum" } },
                { "type": 2, "image_item": {} },
                { "type": 4, "file_item": { "file_name": "a.pdf" } },
            ],
        });
        assert_eq!(
            inbound(&m),
            Some(Inbound { id: "7".into(), from: "o9@im.wechat".into(), text: "hi\ncall mum\n[picture, not shown here]\n[file \"a.pdf\", not fetched]".into(), context: Some("ctx".into()), at_ms: Some(1_795_668_322_000) })
        );
        // Its own, echoed back; no sender; no id.
        assert_eq!(inbound(&json!({ "message_id": 8, "from_user_id": "b", "message_type": 2 })), None);
        assert_eq!(inbound(&json!({ "message_id": 8 })), None);
        assert_eq!(inbound(&json!({ "from_user_id": "o9" })), None);
        assert_eq!(inbound(&json!({ "client_id": "c1", "from_user_id": "o9" })).map(|m| m.id), Some("c1".into()));
    }

    #[test]
    fn long_replies_go_in_parts() {
        assert_eq!(parts("  hi \n"), vec!["hi"]);
        assert!(parts(" ").is_empty());
        let long = "字".repeat(MAX_TEXT * 2 + 5);
        let p = parts(&long);
        assert_eq!(p.iter().map(|p| p.chars().count()).collect::<Vec<_>>(), vec![MAX_TEXT, MAX_TEXT, 5]);
        // At a line break near the end.
        let lines = format!("{}\n{}", "a".repeat(MAX_TEXT - 10), "b".repeat(20));
        assert_eq!(parts(&lines), vec!["a".repeat(MAX_TEXT - 10), "b".repeat(20)]);
    }

    #[test]
    fn refusals_and_small_pieces() {
        assert_eq!(refused(&json!({ "ret": 0 })), None);
        assert_eq!(refused(&json!({ "ret": "0", "errcode": 0 })), None);
        assert_eq!(refused(&json!({ "ret": -14 })), Some("-14".into()));
        assert_eq!(refused(&json!({ "errcode": "846605" })), Some("846605".into()));
        assert_eq!(base64(b"12345"), "MTIzNDU=");
        assert_eq!(base64(b"1234"), "MTIzNA==");
        assert_eq!(base64(b"123"), "MTIz");
        assert_eq!(query("a b&c=1"), "a%20b%26c%3D1");
        assert!(is_loopback("http://127.0.0.1:8080/"));
        assert!(!is_loopback("http://127.0.0.1.example.org:80/"));
        assert!(!is_loopback("http://127.0.0.1:/"));
    }
}
