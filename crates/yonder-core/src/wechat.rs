//! Personal WeChat through Tencent's iLink bot service
//! (`ilinkai.weixin.qq.com`), as Yonder calls it: the only place that
//! does. Linking is a QR code the owner scans with WeChat
//! (`get_bot_qrcode`, then `get_qrcode_status` until `confirmed`), which
//! gives the bot a token (kept in the keychain), its address and the
//! account that scanned: its owner, the only one it answers. Messages
//! come by long poll (`getupdates`, with a cursor); a reply carries the
//! `context_token` of the owner's latest message (`sendmessage`).
//! Pictures and files travel on Tencent's CDN (`novac2c.cdn.weixin.qq.com`),
//! each encrypted with a key of its own (AES-128-ECB): one that comes is
//! fetched and decrypted (`fetch`); one sent is encrypted with a fresh
//! key, uploaded where `getuploadurl` says, and sent as an item carrying
//! the key (`upload`, `send_item`). Videos are named, not fetched.
//!
//! The protocol follows Mingle's `src/channels/wechat/wechat.ts`
//! (MIT), itself after dsh-im's. iLink does not drop a message sent
//! twice, so a send that timed out may have arrived and is not sent
//! again. Answers may move a poll to another address of Tencent's
//! (`trusted_base`); a token goes nowhere else, and no redirect is
//! followed.

use std::io::Read;
use std::time::Duration;

use aes::Aes128;
use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use md5::{Digest, Md5};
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
/// Tencent's CDN, where pictures and files go; a test's loopback
/// server's `c2c/` instead.
const CDN: &str = "https://novac2c.cdn.weixin.qq.com/c2c/";
const CDN_HOST: &str = "novac2c.cdn.weixin.qq.com";
/// A picture or a file going to or from the CDN.
const CDN_WAIT: Duration = Duration::from_secs(120);
/// The biggest picture or file fetched or sent (Mingle's limit: not
/// iLink's, which is not known; it is held in memory to be encrypted).
pub const MAX_FILE: u64 = 100 * 1024 * 1024;
/// Names that make a file sent a picture.
const PICTURES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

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
    Scanned {
        base: String,
    },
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

/// A picture or a file in a message, on the CDN.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Media {
    pub picture: bool,
    /// A file's name, as sent (a picture has none).
    pub name: Option<String>,
    /// A file's size, as said.
    pub size: Option<u64>,
    /// Where to fetch it: the CDN's query, else a whole address.
    query: Option<String>,
    url: Option<String>,
    /// Its key, if one came that can be used.
    key: Option<[u8; 16]>,
}

/// A message to the bot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inbound {
    pub id: String,
    pub from: String,
    /// Its text, voice as WeChat transcribed it, videos named.
    pub text: String,
    /// Its pictures and files, to fetch.
    pub media: Vec<Media>,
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
    /// Where pictures and files go.
    cdn: String,
    /// Talking to a loopback test server: its http address is trusted.
    loopback: bool,
}

impl Ilink {
    /// iLink, or the loopback server `YONDER_ILINK_URL` names (tests).
    pub fn from_env() -> Result<Ilink, Error> {
        let config = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .build();
        let mut ilink = Ilink {
            agent: config.into(),
            qr_base: QR_BASE.into(),
            cdn: CDN.into(),
            loopback: false,
        };
        if let Some(url) = std::env::var("YONDER_ILINK_URL")
            .ok()
            .filter(|u| !u.is_empty())
        {
            if !is_loopback(&url) {
                return Err(Error::Bad(format!(
                    "YONDER_ILINK_URL {url:?} is not http://127.0.0.1:<port>/"
                )));
            }
            ilink.qr_base = slash(&url);
            ilink.cdn = format!("{}c2c/", ilink.qr_base);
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
        let url = if raw.contains("://") {
            raw.to_owned()
        } else {
            format!("https://{raw}")
        };
        let rest = url.strip_prefix("https://").ok_or_else(|| {
            Error::Bad(format!("WeChat gave an address outside Tencent: {raw:?}"))
        })?;
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host
            .strip_suffix(":443")
            .unwrap_or(host)
            .to_ascii_lowercase();
        if !tencent(&host) || path.contains(['?', '#']) {
            return Err(Error::Bad(format!(
                "WeChat gave an address outside Tencent: {raw:?}"
            )));
        }
        Ok(slash(&format!("https://{host}/{path}")))
    }

    fn call(
        &self,
        base: &str,
        endpoint: &str,
        body: Option<Value>,
        token: Option<&str>,
        wait: Duration,
    ) -> Result<Value, Error> {
        let url = format!("{base}{endpoint}");
        let answer = match body {
            Some(body) => dress(self.agent.post(&url), token, wait)
                .content_type("application/json")
                .send(body.to_string()),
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
        answer
            .body_mut()
            .as_reader()
            .take(4 << 20)
            .read_to_string(&mut text)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::TimedOut => Error::Timeout,
                _ => Error::Network(format!("reading WeChat's answer: {e}")),
            })?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| Error::Bad("WeChat's answer is not JSON".into()))?;
        match refused(&value) {
            Some(code) if code == REVOKED => Err(Error::Revoked),
            Some(code) => Err(Error::Refused(code)),
            None => Ok(value),
        }
    }

    /// A new QR code; `local` are the tokens of bots linked here.
    pub fn begin(&self, local: &[String]) -> Result<Qr, Error> {
        let local: Vec<&String> = local.iter().take(MAX_LOCAL_TOKENS).collect();
        let got = self.call(
            &self.qr_base,
            &format!("ilink/bot/get_bot_qrcode?bot_type={BOT_TYPE}"),
            Some(json!({ "local_token_list": local })),
            None,
            REQUEST,
        )?;
        let (Some(ticket), Some(url)) =
            (got["qrcode"].as_str(), got["qrcode_img_content"].as_str())
        else {
            return Err(Error::Bad("WeChat gave no QR code".into()));
        };
        let page = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://").filter(|_| self.loopback));
        let host = page
            .map(|p| {
                p.split(['/', '?', '#'])
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
        if !(self.loopback && host.starts_with("127.0.0.1:"))
            && !tencent(host.strip_suffix(":443").unwrap_or(&host))
        {
            return Err(Error::Bad("WeChat gave a QR page outside Tencent".into()));
        }
        // Whole: the page's address holds the ticket.
        Ok(Qr {
            ticket: ticket.into(),
            url: url.into(),
        })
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
            "scaned_but_redirect" => Scan::Scanned {
                base: self.trusted_base(got["redirect_host"].as_str(), base)?,
            },
            "need_verifycode" => Scan::NeedsCode,
            "verify_code_blocked" => Scan::CodeBlocked,
            "expired" => Scan::Expired,
            "binded_redirect" => Scan::Bound,
            "confirmed" => {
                let linked = Linked {
                    token: s("bot_token"),
                    account: s("ilink_bot_id"),
                    owner: s("ilink_user_id"),
                    base: self.trusted_base(got["baseurl"].as_str(), base)?,
                };
                if linked.token.is_empty() || linked.account.is_empty() || linked.owner.is_empty() {
                    return Err(Error::Bad(
                        "WeChat confirmed without the bot's token or owner".into(),
                    ));
                }
                Scan::Confirmed(linked)
            }
            other => Scan::Other(other.into()),
        })
    }

    /// Messages since `cursor`, waiting up to `LONG_POLL` for some.
    pub fn updates(&self, base: &str, token: &str, cursor: &str) -> Result<Updates, Error> {
        let body = json!({ "get_updates_buf": cursor, "base_info": base_info() });
        let got = match self.call(
            base,
            "ilink/bot/getupdates",
            Some(body),
            Some(token),
            LONG_POLL + Duration::from_secs(5),
        ) {
            // An idle long poll ends in a timeout: nothing new.
            Err(Error::Timeout) => {
                return Ok(Updates {
                    messages: Vec::new(),
                    cursor: cursor.into(),
                });
            }
            got => got?,
        };
        let messages = got["msgs"]
            .as_array()
            .map(|m| m.iter().filter_map(inbound).collect())
            .unwrap_or_default();
        let cursor = got["get_updates_buf"]
            .as_str()
            .filter(|c| !c.is_empty())
            .unwrap_or(cursor)
            .to_owned();
        Ok(Updates { messages, cursor })
    }

    /// Sends `text` (at most `MAX_TEXT` characters) to `to`, carrying
    /// `context`. `Timeout` may have arrived.
    pub fn send(
        &self,
        base: &str,
        token: &str,
        to: &str,
        text: &str,
        context: Option<&str>,
    ) -> Result<(), Error> {
        self.send_item(
            base,
            token,
            to,
            json!({ "type": 1, "text_item": { "text": text } }),
            context,
        )
    }

    /// Sends one item (text, or a picture or file `upload` gave) to `to`,
    /// carrying `context`. `Timeout` may have arrived.
    pub fn send_item(
        &self,
        base: &str,
        token: &str,
        to: &str,
        item: Value,
        context: Option<&str>,
    ) -> Result<(), Error> {
        let mut msg = json!({
            "from_user_id": "",
            "to_user_id": to,
            "client_id": format!("yonder-{:08x}{:08x}", random_u32(), random_u32()),
            "message_type": 2,
            "message_state": 2,
            "item_list": [item],
        });
        if let Some(context) = context {
            msg["context_token"] = context.into();
        }
        self.call(
            base,
            "ilink/bot/sendmessage",
            Some(json!({ "msg": msg, "base_info": base_info() })),
            Some(token),
            REQUEST,
        )
        .map(drop)
    }

    /// The picture or file `m`, fetched from the CDN and decrypted: at
    /// most `MAX_FILE`. No token goes with it.
    pub fn fetch(&self, m: &Media) -> Result<Vec<u8>, Error> {
        let key = m
            .key
            .ok_or_else(|| Error::Bad("WeChat sent no usable key for it".into()))?;
        let url = self.download_url(m)?;
        let mut answer = self
            .agent
            .get(&url)
            .config()
            .timeout_global(Some(CDN_WAIT))
            .build()
            .call()
            .map_err(|e| match e {
                ureq::Error::Timeout(_) => Error::Timeout,
                e => Error::Network(format!(
                    "WeChat's CDN unreachable: {}",
                    short(&e.to_string())
                )),
            })?;
        let status = answer.status().as_u16();
        if status != 200 {
            return Err(Error::Network(format!(
                "WeChat's CDN answered HTTP {status}"
            )));
        }
        let mut bytes = Vec::new();
        answer
            .body_mut()
            .as_reader()
            .take(MAX_FILE + 17)
            .read_to_end(&mut bytes)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::TimedOut => Error::Timeout,
                _ => Error::Network(format!("reading it from WeChat's CDN: {e}")),
            })?;
        if bytes.len() as u64 > MAX_FILE + 16 {
            return Err(Error::Bad(format!("over {} MB", MAX_FILE >> 20)));
        }
        decrypt(&bytes, &key)
    }

    /// Where `m` is fetched from: the CDN, with its query, or its whole
    /// address if it is the CDN's (`/c2c/...`, https, no user, no port
    /// but 443).
    fn download_url(&self, m: &Media) -> Result<String, Error> {
        if let Some(q) = m.query.as_deref().filter(|q| !q.is_empty()) {
            return Ok(format!(
                "{}download?encrypted_query_param={}",
                self.cdn,
                query(q)
            ));
        }
        let url = m.url.as_deref().unwrap_or_default().trim();
        if self.loopback && url.starts_with(&self.cdn) || cdn_url(url, "/c2c/") {
            return Ok(url.split('#').next().unwrap_or_default().to_owned());
        }
        Err(Error::Bad(if url.is_empty() {
            "it has no address to fetch it from".into()
        } else {
            "its address is not WeChat's CDN".into()
        }))
    }

    /// Puts `bytes` (named `name`) on the CDN for `to`, encrypted with a
    /// fresh key: the item to send it with (`send_item`), a picture's or a
    /// file's. Nothing is sent to `to` yet, so a failure here never
    /// arrived; the CDN is tried 3 times.
    pub fn upload(
        &self,
        base: &str,
        token: &str,
        to: &str,
        bytes: &[u8],
        name: &str,
        picture: bool,
    ) -> Result<Value, Error> {
        let (key, file_key) = (random_bytes()?, hex(&random_bytes()?));
        let sealed = encrypt(bytes, &key);
        let ask = json!({
            "filekey": file_key,
            "media_type": if picture { 1 } else { 3 },
            "to_user_id": to,
            "rawsize": bytes.len(),
            "rawfilemd5": hex(&Md5::digest(bytes)),
            "filesize": sealed.len(),
            "no_need_thumb": true,
            "aeskey": hex(&key),
            "base_info": base_info(),
        });
        let got = self.call(
            base,
            "ilink/bot/getuploadurl",
            Some(ask),
            Some(token),
            REQUEST,
        )?;
        let target = self.upload_url(&got, &file_key)?;
        let mut tries = 0;
        let param = loop {
            tries += 1;
            let sent = self
                .agent
                .post(&target)
                .header("content-type", "application/octet-stream")
                .config()
                .timeout_global(Some(CDN_WAIT))
                .build()
                .send(&sealed[..]);
            let why = match sent {
                Ok(answer) => match answer.status().as_u16() {
                    200 => match answer
                        .headers()
                        .get("x-encrypted-param")
                        .and_then(|v| v.to_str().ok())
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                    {
                        Some(param) => break param.to_owned(),
                        None => {
                            return Err(Error::Bad(
                                "WeChat's CDN took it without saying where it is".into(),
                            ));
                        }
                    },
                    status @ 400..=499 => return Err(Error::Refused(format!("CDN HTTP {status}"))),
                    status => format!("WeChat's CDN answered HTTP {status}"),
                },
                Err(ureq::Error::Timeout(_)) => "WeChat's CDN did not answer in time".into(),
                Err(e) => format!("WeChat's CDN unreachable: {}", short(&e.to_string())),
            };
            if tries == 3 {
                return Err(Error::Network(why));
            }
        };
        let media = json!({ "encrypt_query_param": param, "aes_key": base64(hex(&key).as_bytes()), "encrypt_type": 1 });
        Ok(if picture {
            json!({ "type": 2, "image_item": { "media": media, "mid_size": sealed.len() } })
        } else {
            json!({ "type": 4, "file_item": { "media": media, "file_name": name, "len": bytes.len().to_string() } })
        })
    }

    /// Where `getuploadurl`'s answer says to upload: its whole address,
    /// or the CDN's `upload` with its query; only the CDN's.
    fn upload_url(&self, got: &Value, file_key: &str) -> Result<String, Error> {
        if let Some(url) = got["upload_full_url"]
            .as_str()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            let at = url.split(['?', '#']).next().unwrap_or_default();
            if self.loopback && at == format!("{}upload", self.cdn)
                || cdn_url(url, "/c2c/upload") && at.ends_with("/c2c/upload")
            {
                return Ok(url.split('#').next().unwrap_or_default().to_owned());
            }
            return Err(Error::Bad(
                "WeChat gave an upload address outside its CDN".into(),
            ));
        }
        match got["upload_param"]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            Some(param) => Ok(format!(
                "{}upload?encrypted_query_param={}&filekey={}",
                self.cdn,
                query(param),
                query(file_key)
            )),
            None => Err(Error::Bad("WeChat gave no upload address".into())),
        }
    }

    /// Shows (or stops showing) "typing…" to `to`.
    pub fn typing(
        &self,
        base: &str,
        token: &str,
        to: &str,
        context: Option<&str>,
        on: bool,
    ) -> Result<(), Error> {
        let mut ask = json!({ "ilink_user_id": to, "base_info": base_info() });
        if let Some(context) = context {
            ask["context_token"] = context.into();
        }
        let config = self.call(base, "ilink/bot/getconfig", Some(ask), Some(token), REQUEST)?;
        let Some(ticket) = config["typing_ticket"].as_str() else {
            return Ok(());
        };
        let body = json!({ "ilink_user_id": to, "typing_ticket": ticket, "status": if on { 1 } else { 2 }, "base_info": base_info() });
        self.call(
            base,
            "ilink/bot/sendtyping",
            Some(body),
            Some(token),
            REQUEST,
        )
        .map(drop)
    }
}

/// iLink's headers on a request, the token's when there is one, and its
/// time limit.
fn dress<B>(
    mut r: ureq::RequestBuilder<B>,
    token: Option<&str>,
    wait: Duration,
) -> ureq::RequestBuilder<B> {
    r = r
        .header("iLink-App-Id", "bot")
        .header("iLink-App-ClientVersion", CLIENT_VERSION.to_string());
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
        let cut = rest[MAX_TEXT / 2..MAX_TEXT]
            .iter()
            .rposition(|&c| c == '\n')
            .map_or(MAX_TEXT, |i| MAX_TEXT / 2 + i + 1);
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
/// read; pictures and files kept to fetch (named, when there is nothing
/// to fetch them with); videos only named.
pub fn inbound(m: &Value) -> Option<Inbound> {
    if m["message_type"].as_i64() == Some(2) {
        return None;
    }
    let from = m["from_user_id"]
        .as_str()
        .map(str::trim)
        .filter(|f| !f.is_empty())?;
    let id = match &m["message_id"] {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => m["client_id"]
            .as_str()
            .filter(|c| !c.is_empty())?
            .to_owned(),
    };
    let (mut said, mut media) = (Vec::new(), Vec::new());
    for item in m["item_list"].as_array().into_iter().flatten() {
        let text = |k: &str| {
            item[k]["text"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let got = match item["type"].as_i64() {
            Some(1) => text("text_item"),
            Some(3) => text("voice_item").or(Some("[voice, not transcribed]".into())),
            Some(2) => match media_of(&item["image_item"], true) {
                Some(m) => {
                    media.push(m);
                    None
                }
                None => Some("[picture, not shown here]".into()),
            },
            Some(4) => match media_of(&item["file_item"], false) {
                Some(m) => {
                    media.push(m);
                    None
                }
                None => Some(format!(
                    "[file {:?}, not fetched]",
                    item["file_item"]["file_name"].as_str().unwrap_or("file")
                )),
            },
            Some(5) => Some("[video, not shown here]".into()),
            _ => None,
        };
        said.extend(got);
    }
    Some(Inbound {
        id,
        from: from.into(),
        text: said.join("\n"),
        media,
        context: m["context_token"]
            .as_str()
            .filter(|c| !c.is_empty())
            .map(str::to_owned),
        at_ms: m["create_time_ms"].as_i64(),
    })
}

/// A picture's (`image_item`) or file's (`file_item`) item as a thing to
/// fetch, if it says where it is.
fn media_of(item: &Value, picture: bool) -> Option<Media> {
    let s = |v: &Value| {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let (query, url) = (
        s(&item["media"]["encrypt_query_param"]),
        s(&item["media"]["full_url"]),
    );
    if query.is_none() && url.is_none() {
        return None;
    }
    let size = match &item["len"] {
        Value::String(n) => n.trim().parse().ok(),
        n => n.as_u64(),
    };
    let name = s(&item["file_name"]).filter(|_| !picture);
    Some(Media {
        picture,
        name,
        size: size.filter(|_| !picture),
        query,
        url,
        key: media_key(item),
    })
}

/// A media item's key: 32 hex digits in `aeskey`, or `media.aes_key` in
/// base64, of the 16 bytes or of their 32 hex digits.
fn media_key(item: &Value) -> Option<[u8; 16]> {
    if let Some(h) = item["aeskey"]
        .as_str()
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        return unhex(h);
    }
    let raw = unbase64(item["media"]["aes_key"].as_str()?.trim())?;
    match raw.len() {
        16 => raw.try_into().ok(),
        32 => unhex(std::str::from_utf8(&raw).ok()?),
        _ => None,
    }
}

/// `url` an https address of the CDN whose path starts `path`, with no
/// user and no port but 443.
fn cdn_url(url: &str, path: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let (host, rest) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    host.strip_suffix(":443")
        .unwrap_or(host)
        .eq_ignore_ascii_case(CDN_HOST)
        && rest.starts_with(path)
}

/// Whether a file named `name` goes as a picture.
pub fn is_picture(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| PICTURES.iter().any(|p| p.eq_ignore_ascii_case(ext)))
}

/// `bytes` encrypted with `key`: AES-128-ECB, PKCS#7 padding.
pub fn encrypt(bytes: &[u8], key: &[u8; 16]) -> Vec<u8> {
    let cipher = Aes128::new_from_slice(key).expect("16 bytes");
    let pad = 16 - bytes.len() % 16;
    let mut out = bytes.to_vec();
    out.extend(std::iter::repeat_n(pad as u8, pad));
    for chunk in out.as_chunks_mut::<16>().0 {
        let mut block = aes::Block::from(*chunk);
        cipher.encrypt_block(&mut block);
        chunk.copy_from_slice(&block);
    }
    out
}

/// `sealed` decrypted with `key`; damaged (not whole blocks, bad
/// padding) is an error.
pub fn decrypt(sealed: &[u8], key: &[u8; 16]) -> Result<Vec<u8>, Error> {
    let damaged = || Error::Bad("WeChat sent it damaged".into());
    if sealed.is_empty() || !sealed.len().is_multiple_of(16) {
        return Err(damaged());
    }
    let cipher = Aes128::new_from_slice(key).expect("16 bytes");
    let mut out = sealed.to_vec();
    for chunk in out.as_chunks_mut::<16>().0 {
        let mut block = aes::Block::from(*chunk);
        cipher.decrypt_block(&mut block);
        chunk.copy_from_slice(&block);
    }
    let pad = *out.last().expect("not empty") as usize;
    if !(1..=16).contains(&pad) || !out[out.len() - pad..].iter().all(|&b| b as usize == pad) {
        return Err(damaged());
    }
    out.truncate(out.len() - pad);
    Ok(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(h: &str) -> Option<[u8; 16]> {
    if h.len() != 32 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&h[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// 16 random bytes, from the system: a key, never guessed.
fn random_bytes() -> Result<[u8; 16], Error> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| Error::Bad(format!("no random key: {e}")))?;
    Ok(bytes)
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
    !host.contains(['@', ':'])
        && ["weixin.qq.com", "wechat.com"]
            .iter()
            .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

fn is_loopback(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:").is_some_and(|rest| {
        let port = rest.split('/').next().unwrap_or_default();
        !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
            && !rest[port.len()..].contains(['?', '#', '@'])
    })
}

fn slash(url: &str) -> String {
    if url.ends_with('/') {
        url.to_owned()
    } else {
        format!("{url}/")
    }
}

/// The first line of an error, not too long.
fn short(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

/// `s` safe in a query string.
fn query(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn random_u32() -> u32 {
    let mut bytes = [0u8; 4];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .is_err()
    {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        bytes = (t.subsec_nanos() ^ std::process::id()).to_le_bytes();
    }
    u32::from_le_bytes(bytes)
}

/// Standard base64 (padded), or None.
fn unbase64(text: &str) -> Option<Vec<u8>> {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    if text.is_empty() || !text.len().is_multiple_of(4) {
        return None;
    }
    let body = text.trim_end_matches('=');
    if text.len() - body.len() > 2 {
        return None;
    }
    let mut out = Vec::new();
    let (mut n, mut bits) = (0u32, 0);
    for c in body.bytes() {
        n = n << 6 | ABC.iter().position(|&a| a == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
        }
    }
    Some(out)
}

fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                ABC[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// A picture or file to fetch, for tests elsewhere.
#[cfg(test)]
pub(crate) fn test_media(picture: bool, name: Option<&str>) -> Media {
    Media {
        picture,
        name: name.map(Into::into),
        size: None,
        query: Some("q".into()),
        url: None,
        key: Some([0; 16]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ilink(loopback: bool) -> Ilink {
        let (qr_base, cdn) = if loopback {
            ("http://127.0.0.1:9/", "http://127.0.0.1:9/c2c/")
        } else {
            (QR_BASE, CDN)
        };
        Ilink {
            agent: ureq::Agent::new_with_defaults(),
            qr_base: qr_base.into(),
            cdn: cdn.into(),
            loopback,
        }
    }

    #[test]
    fn only_tencent_s_addresses_are_used() {
        let i = ilink(false);
        assert_eq!(i.trusted_base(None, QR_BASE).unwrap(), QR_BASE);
        assert_eq!(i.trusted_base(Some(" "), QR_BASE).unwrap(), QR_BASE);
        assert_eq!(
            i.trusted_base(Some("sz.ilinkai.weixin.qq.com"), QR_BASE)
                .unwrap(),
            "https://sz.ilinkai.weixin.qq.com/"
        );
        assert_eq!(
            i.trusted_base(Some("https://ILINK.wechat.com:443/x"), QR_BASE)
                .unwrap(),
            "https://ilink.wechat.com/x/"
        );
        for bad in [
            "http://ilinkai.weixin.qq.com",
            "https://weixin.qq.com.example.org",
            "https://evil-weixin.qq.com",
            "https://a.weixin.qq.com:8443",
            "https://u@a.weixin.qq.com",
            "https://a.weixin.qq.com/?x",
            "http://127.0.0.1:9/",
        ] {
            assert!(i.trusted_base(Some(bad), QR_BASE).is_err(), "{bad}");
        }
        // A test's loopback server, only when it is the one set.
        assert_eq!(
            ilink(true)
                .trusted_base(Some("http://127.0.0.1:9"), QR_BASE)
                .unwrap(),
            "http://127.0.0.1:9/"
        );
        assert!(
            ilink(true)
                .trusted_base(Some("http://127.0.0.1:9@x/"), QR_BASE)
                .is_err()
        );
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
            Some(Inbound {
                id: "7".into(),
                from: "o9@im.wechat".into(),
                text: "hi\ncall mum\n[picture, not shown here]\n[file \"a.pdf\", not fetched]"
                    .into(),
                media: vec![],
                context: Some("ctx".into()),
                at_ms: Some(1_795_668_322_000)
            })
        );
        // Its own, echoed back; no sender; no id.
        assert_eq!(
            inbound(&json!({ "message_id": 8, "from_user_id": "b", "message_type": 2 })),
            None
        );
        assert_eq!(inbound(&json!({ "message_id": 8 })), None);
        assert_eq!(inbound(&json!({ "from_user_id": "o9" })), None);
        assert_eq!(
            inbound(&json!({ "client_id": "c1", "from_user_id": "o9" })).map(|m| m.id),
            Some("c1".into())
        );
    }

    /// As iLink sends them (Mingle's reading): a picture's key in hex in
    /// `aeskey`, a file's in base64 in `media.aes_key`, of its hex digits
    /// or of its bytes.
    #[test]
    fn pictures_and_files_are_kept_to_fetch() {
        let key_hex = "000102030405060708090a0b0c0d0e0f";
        let key = unhex(key_hex).unwrap();
        let m = json!({
            "message_id": 9, "from_user_id": "o9", "item_list": [
                { "type": 1, "text_item": { "text": "see" } },
                { "type": 2, "image_item": { "aeskey": key_hex, "media": { "encrypt_query_param": "p1" }, "mid_size": 100 } },
                { "type": 4, "file_item": { "file_name": "a.pdf", "len": "2048", "media": { "encrypt_query_param": "p2", "aes_key": base64(key_hex.as_bytes()) } } },
                { "type": 4, "file_item": { "file_name": "b.txt", "len": 5, "media": { "full_url": "https://novac2c.cdn.weixin.qq.com/c2c/download?x=1", "aes_key": base64(&key) } } },
                { "type": 4, "file_item": { "file_name": "c.txt", "media": { "encrypt_query_param": "p4", "aes_key": "bm9wZQ==" } } },
            ],
        });
        let got = inbound(&m).unwrap();
        assert_eq!(got.text, "see");
        let pic = Media {
            picture: true,
            name: None,
            size: None,
            query: Some("p1".into()),
            url: None,
            key: Some(key),
        };
        let pdf = Media {
            picture: false,
            name: Some("a.pdf".into()),
            size: Some(2048),
            query: Some("p2".into()),
            url: None,
            key: Some(key),
        };
        assert_eq!(got.media[..2], [pic.clone(), pdf]);
        assert_eq!((got.media[2].size, got.media[2].key), (Some(5), Some(key)));
        // A key that cannot be used: kept, and fetching it says so.
        assert_eq!(got.media[3].key, None);
        assert!(
            matches!(ilink(false).fetch(&got.media[3]), Err(Error::Bad(e)) if e.contains("no usable key"))
        );
        // Where they are fetched from: the CDN only.
        let i = ilink(false);
        assert_eq!(
            i.download_url(&pic).unwrap(),
            "https://novac2c.cdn.weixin.qq.com/c2c/download?encrypted_query_param=p1"
        );
        assert_eq!(
            i.download_url(&got.media[2]).unwrap(),
            "https://novac2c.cdn.weixin.qq.com/c2c/download?x=1"
        );
        let at = |url: &str| Media {
            query: None,
            url: Some(url.into()),
            ..pic.clone()
        };
        for bad in [
            "http://novac2c.cdn.weixin.qq.com/c2c/x",
            "https://novac2c.cdn.weixin.qq.com.example.org/c2c/x",
            "https://u@novac2c.cdn.weixin.qq.com/c2c/x",
            "https://novac2c.cdn.weixin.qq.com:8443/c2c/x",
            "https://novac2c.cdn.weixin.qq.com/other",
            "",
        ] {
            assert!(i.download_url(&at(bad)).is_err(), "{bad}");
        }
        assert_eq!(
            ilink(true).download_url(&pic).unwrap(),
            "http://127.0.0.1:9/c2c/download?encrypted_query_param=p1"
        );
        // No address at all: only named.
        let none = json!({ "message_id": 9, "from_user_id": "o9", "item_list": [{ "type": 2, "image_item": {} }, { "type": 4, "file_item": { "file_name": "d.zip" } }] });
        assert_eq!(
            inbound(&none).map(|m| (m.text, m.media.len())),
            Some((
                "[picture, not shown here]\n[file \"d.zip\", not fetched]".into(),
                0
            ))
        );
    }

    /// AES-128 as FIPS-197 gives it (appendix C.1), then padding: a
    /// whole block more for a whole one; damaged is refused.
    #[test]
    fn files_are_sealed_with_their_key() {
        let key = unhex("000102030405060708090a0b0c0d0e0f").unwrap();
        let plain = unhex("00112233445566778899aabbccddeeff").unwrap();
        let sealed = encrypt(&plain, &key);
        assert_eq!(hex(&sealed[..16]), "69c4e0d86a7b0430d8cdb78070b4c55a");
        assert_eq!(sealed.len(), 32);
        assert_eq!(decrypt(&sealed, &key).unwrap(), plain);
        for text in [&b""[..], b"x", &[7u8; 100]] {
            assert_eq!(decrypt(&encrypt(text, &key), &key).unwrap(), text);
        }
        assert!(decrypt(&sealed[..17], &key).is_err() && decrypt(&[], &key).is_err());
        assert!(decrypt(&sealed, &[1; 16]).is_err());
        assert_eq!(
            hex(&Md5::digest(b"abc")),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(unbase64("MTIzNDU="), Some(b"12345".to_vec()));
        assert_eq!(unbase64(&base64(&key)).map(|k| k.len()), Some(16));
        assert_eq!(unbase64("abc"), None);
        assert_eq!(unbase64("ab!="), None);
        assert!(
            is_picture("a.PNG")
                && is_picture("x.jpeg")
                && !is_picture("a.pdf")
                && !is_picture("png")
        );
    }

    #[test]
    fn uploads_go_to_the_cdn_only() {
        let i = ilink(false);
        let url = |v: Value| i.upload_url(&v, "fk");
        assert_eq!(
            url(json!({ "upload_param": "a b" })).unwrap(),
            "https://novac2c.cdn.weixin.qq.com/c2c/upload?encrypted_query_param=a%20b&filekey=fk"
        );
        assert_eq!(
            url(json!({ "upload_full_url": "https://novac2c.cdn.weixin.qq.com/c2c/upload?x=1" }))
                .unwrap(),
            "https://novac2c.cdn.weixin.qq.com/c2c/upload?x=1"
        );
        for bad in [
            "https://evil.example/c2c/upload",
            "https://novac2c.cdn.weixin.qq.com/c2c/download",
            "https://novac2c.cdn.weixin.qq.com/c2c/upload/../x",
        ] {
            assert!(url(json!({ "upload_full_url": bad })).is_err(), "{bad}");
        }
        assert!(url(json!({})).is_err());
    }

    #[test]
    fn long_replies_go_in_parts() {
        assert_eq!(parts("  hi \n"), vec!["hi"]);
        assert!(parts(" ").is_empty());
        let long = "字".repeat(MAX_TEXT * 2 + 5);
        let p = parts(&long);
        assert_eq!(
            p.iter().map(|p| p.chars().count()).collect::<Vec<_>>(),
            vec![MAX_TEXT, MAX_TEXT, 5]
        );
        // At a line break near the end.
        let lines = format!("{}\n{}", "a".repeat(MAX_TEXT - 10), "b".repeat(20));
        assert_eq!(
            parts(&lines),
            vec!["a".repeat(MAX_TEXT - 10), "b".repeat(20)]
        );
    }

    #[test]
    fn refusals_and_small_pieces() {
        assert_eq!(refused(&json!({ "ret": 0 })), None);
        assert_eq!(refused(&json!({ "ret": "0", "errcode": 0 })), None);
        assert_eq!(refused(&json!({ "ret": -14 })), Some("-14".into()));
        assert_eq!(
            refused(&json!({ "errcode": "846605" })),
            Some("846605".into())
        );
        assert_eq!(base64(b"12345"), "MTIzNDU=");
        assert_eq!(base64(b"1234"), "MTIzNA==");
        assert_eq!(base64(b"123"), "MTIz");
        assert_eq!(query("a b&c=1"), "a%20b%26c%3D1");
        assert!(is_loopback("http://127.0.0.1:8080/"));
        assert!(!is_loopback("http://127.0.0.1.example.org:80/"));
        assert!(!is_loopback("http://127.0.0.1:/"));
    }
}
