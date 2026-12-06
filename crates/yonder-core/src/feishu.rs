//! Feishu through a PersonalAgent app (I1), as Yonder calls it: the only
//! place that does. Linking is a QR code the owner scans with Feishu
//! (`accounts.feishu.cn/oauth/v1/app/registration`, `begin` then `poll`),
//! which makes an app for the bot and gives its id and secret (the
//! secret kept in the keychain) and the open_id of who scanned: its
//! owner, the only one it answers. Messages come over a long connection:
//! the id and secret buy a WebSocket address (`/callback/ws/endpoint`)
//! whose frames are protobuf (`pbbp2`'s `Frame`, by hand); an event's
//! frame is acknowledged once it is written down, else Feishu sends it
//! again; pings are frames too, not WebSocket's; a big event comes in
//! parts (`sum`, `seq`). The owner's messages in a private chat are
//! taken; in a group, only those that @-mention the bot (`addressed`).
//! Replies go with a tenant token the id and secret buy, as replies to
//! the owner's message: in the chat it was in.
//!
//! The protocol follows Multica's `server/internal/integrations/lark`
//! (read, not copied), itself after Feishu's Go SDK; its frames' bytes
//! are pinned to the SDK's by Multica's goldens. A send that timed out
//! may have arrived and is not sent again.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::wechat::Inbound;

/// Where linking starts, and where the IM API is; `YONDER_FEISHU_URL`
/// (tests: only a loopback `http://127.0.0.1:<port>`) replaces both.
pub const ACCOUNTS: &str = "https://accounts.feishu.cn";
pub const OPEN: &str = "https://open.feishu.cn";
const REQUEST: Duration = Duration::from_secs(15);
/// How long a QR code is good for, unless Feishu says.
pub const QR_LIFETIME: Duration = Duration::from_secs(600);
/// How often a long connection is pinged, unless Feishu says.
const PING: Duration = Duration::from_secs(120);
/// How long a long connection may say nothing (no pong either) before
/// it is taken for dead, at least.
const SILENT: Duration = Duration::from_secs(360);
/// How long the parts of a big event are waited for.
const PARTS_WAIT: Duration = Duration::from_secs(5);
/// How long a read of the long connection blocks at most.
const READ_SLICE: Duration = Duration::from_millis(200);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// No answer in time: a send may have arrived.
    #[error("no answer from Feishu in time")]
    Timeout,
    /// Never reached it, or the connection went.
    #[error("{0}")]
    Network(String),
    /// Feishu said no: its code and message.
    #[error("Feishu refused ({0})")]
    Refused(String),
    /// An answer that cannot be used.
    #[error("{0}")]
    Bad(String),
}

/// A QR code to scan: the address it holds, and how to poll for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Qr {
    pub device_code: String,
    pub url: String,
    pub every: Duration,
    pub lifetime: Duration,
}

/// Where a scan is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scan {
    Waiting,
    /// Polled too often: wait longer.
    SlowDown,
    Denied,
    Expired,
    /// Scanned with Lark (Feishu's international app), which Yonder does not reach.
    Lark,
    Confirmed(App),
    Other(String),
}

/// The app a confirmed scan made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub secret: String,
    /// The open_id of who scanned.
    pub owner: String,
}

/// Where a long connection goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub url: String,
    /// What its frames say they are for.
    pub service: i32,
    pub ping: Duration,
}

pub struct Feishu {
    agent: ureq::Agent,
    accounts: String,
    open: String,
    /// Talking to a loopback test server: plain http and ws.
    loopback: bool,
}

impl Feishu {
    /// Feishu, or the loopback server `YONDER_FEISHU_URL` names (tests).
    pub fn from_env() -> Result<Feishu, Error> {
        let config = ureq::Agent::config_builder().max_redirects(0).http_status_as_error(false).build();
        let mut feishu = Feishu { agent: config.into(), accounts: ACCOUNTS.into(), open: OPEN.into(), loopback: false };
        if let Some(url) = std::env::var("YONDER_FEISHU_URL").ok().filter(|u| !u.is_empty()) {
            let url = url.trim_end_matches('/');
            if !is_loopback(url) {
                return Err(Error::Bad(format!("YONDER_FEISHU_URL {url:?} is not http://127.0.0.1:<port>")));
            }
            (feishu.accounts, feishu.open, feishu.loopback) = (url.into(), url.into(), true);
        }
        Ok(feishu)
    }

    /// Where the IM API is.
    pub fn open_base(&self) -> &str {
        &self.open
    }

    /// The JSON of an answer, whatever its status: Feishu says why in it.
    fn read(&self, answer: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value, Error> {
        let mut answer = answer.map_err(|e| match e {
            ureq::Error::Timeout(_) => Error::Timeout,
            e => Error::Network(format!("Feishu unreachable: {}", short(&e.to_string()))),
        })?;
        let status = answer.status().as_u16();
        let mut text = String::new();
        answer.body_mut().as_reader().take(4 << 20).read_to_string(&mut text).map_err(|e| match e.kind() {
            std::io::ErrorKind::TimedOut => Error::Timeout,
            _ => Error::Network(format!("reading Feishu's answer: {e}")),
        })?;
        serde_json::from_str(&text).map_err(|_| Error::Network(format!("Feishu answered HTTP {status}, not JSON")))
    }

    /// An IM API call (`token`: a tenant's); refused unless its `code` is 0.
    fn call(&self, path: &str, token: Option<&str>, body: Option<Value>) -> Result<Value, Error> {
        let url = format!("{}{path}", self.open);
        let answer = match body {
            Some(body) => {
                let mut r = self.agent.post(&url).config().timeout_global(Some(REQUEST)).build();
                if let Some(token) = token {
                    r = r.header("Authorization", format!("Bearer {token}"));
                }
                r.content_type("application/json; charset=utf-8").send(body.to_string())
            }
            None => {
                let mut r = self.agent.get(&url).config().timeout_global(Some(REQUEST)).build();
                if let Some(token) = token {
                    r = r.header("Authorization", format!("Bearer {token}"));
                }
                r.call()
            }
        };
        let value = self.read(answer)?;
        match value["code"].as_i64() {
            Some(0) => Ok(value),
            code => Err(Error::Refused(format!("{}: {}", code.map_or("?".into(), |c| c.to_string()), short(value["msg"].as_str().unwrap_or_default())))),
        }
    }

    fn register(&self, form: &[(&str, &str)]) -> Result<Value, Error> {
        let url = format!("{}/oauth/v1/app/registration", self.accounts);
        self.read(self.agent.post(&url).config().timeout_global(Some(REQUEST)).build().send_form(form.iter().copied()))
    }

    /// A new QR code that makes a PersonalAgent app named `name`.
    pub fn begin(&self, name: &str) -> Result<Qr, Error> {
        let got = self.register(&[("action", "begin"), ("archetype", "PersonalAgent"), ("auth_method", "client_secret"), ("request_user_info", "open_id")])?;
        if let Some(e) = got["error"].as_str().filter(|e| !e.is_empty()) {
            return Err(Error::Refused(format!("{e}: {}", short(got["error_description"].as_str().unwrap_or_default()))));
        }
        let (Some(device_code), Some(url)) = (got["device_code"].as_str().filter(|c| !c.is_empty()), got["verification_uri_complete"].as_str().filter(|u| !u.is_empty())) else {
            return Err(Error::Bad("Feishu gave no QR code".into()));
        };
        let url = format!("{url}{}from=sdk&tp=sdk&source=yonder&name={}", if url.contains('?') { '&' } else { '?' }, query(name));
        let secs = |v: &Value| v.as_u64().filter(|&n| n > 0);
        let every = Duration::from_secs(secs(&got["interval"]).unwrap_or(5));
        let lifetime = secs(&got["expires_in"]).or(secs(&got["expire_in"])).map_or(QR_LIFETIME, Duration::from_secs);
        Ok(Qr { device_code: device_code.into(), url, every, lifetime })
    }

    /// Where the scan of `qr` is.
    pub fn scan(&self, qr: &Qr) -> Result<Scan, Error> {
        let got = self.register(&[("action", "poll"), ("device_code", &qr.device_code)])?;
        if got["user_info"]["tenant_brand"] == "lark" {
            return Ok(Scan::Lark);
        }
        if let (Some(id), Some(secret)) = (got["client_id"].as_str().filter(|s| !s.is_empty()), got["client_secret"].as_str().filter(|s| !s.is_empty())) {
            let Some(owner) = got["user_info"]["open_id"].as_str().filter(|s| !s.is_empty()) else {
                return Err(Error::Bad("Feishu made the app but did not say who scanned".into()));
            };
            return Ok(Scan::Confirmed(App { id: id.into(), secret: secret.into(), owner: owner.into() }));
        }
        Ok(match got["error"].as_str().unwrap_or_default() {
            "" | "authorization_pending" => Scan::Waiting,
            "slow_down" => Scan::SlowDown,
            "access_denied" => Scan::Denied,
            "expired_token" => Scan::Expired,
            other => Scan::Other(format!("{other}: {}", short(got["error_description"].as_str().unwrap_or_default()))),
        })
    }

    /// A tenant token of app `id`.
    pub fn token(&self, id: &str, secret: &str) -> Result<String, Error> {
        let got = self.call("/open-apis/auth/v3/tenant_access_token/internal", None, Some(json!({ "app_id": id, "app_secret": secret })))?;
        got["tenant_access_token"].as_str().filter(|t| !t.is_empty()).map(Into::into).ok_or_else(|| Error::Bad("Feishu gave no token".into()))
    }

    /// How a mention of the app's bot in a group is known: its open_id,
    /// its union_id (if Feishu lets the app see it) and its name, a line
    /// each.
    pub fn me(&self, token: &str) -> Result<String, Error> {
        let got = self.call("/open-apis/bot/v3/info", Some(token), None)?;
        let open_id = got["bot"]["open_id"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| Error::Bad("Feishu did not say the bot's open_id".into()))?;
        let union_id = self
            .call(&format!("/open-apis/contact/v3/users/{}?user_id_type=open_id", query(open_id)), Some(token), None)
            .ok()
            .and_then(|u| u["data"]["user"]["union_id"].as_str().map(String::from));
        let name = got["bot"]["app_name"].as_str().map(String::from);
        Ok([Some(open_id.to_owned()), union_id, name].into_iter().flatten().filter(|s| !s.trim().is_empty() && !s.contains('\n')).collect::<Vec<_>>().join("\n"))
    }

    /// Says `text` in reply to message `id`, in the chat it was in.
    pub fn reply(&self, token: &str, id: &str, text: &str) -> Result<(), Error> {
        let body = json!({ "msg_type": "text", "content": json!({ "text": text }).to_string() });
        self.call(&format!("/open-apis/im/v1/messages/{}/reply", query(id)), Some(token), Some(body)).map(drop)
    }

    /// Says `text` in chat `chat` (`oc_...`), or to user `chat` (an open_id, `ou_...`).
    pub fn send(&self, token: &str, chat: &str, text: &str) -> Result<(), Error> {
        let kind = if chat.starts_with("ou_") { "open_id" } else { "chat_id" };
        let body = json!({ "receive_id": chat, "msg_type": "text", "content": json!({ "text": text }).to_string() });
        self.call(&format!("/open-apis/im/v1/messages?receive_id_type={kind}"), Some(token), Some(body)).map(drop)
    }

    /// Where app `id`'s long connection goes now (each address is good once).
    pub fn endpoint(&self, id: &str, secret: &str) -> Result<Endpoint, Error> {
        let url = format!("{}/callback/ws/endpoint", self.open);
        let body = json!({ "AppID": id, "AppSecret": secret }).to_string();
        let r = self.agent.post(&url).config().timeout_global(Some(REQUEST)).build().header("locale", "zh");
        let got = self.read(r.content_type("application/json; charset=utf-8").send(body))?;
        if got["code"].as_i64() != Some(0) {
            return Err(Error::Refused(format!("{}: {}", got["code"], short(got["msg"].as_str().unwrap_or_default()))));
        }
        let url = got["data"]["URL"].as_str().unwrap_or_default();
        let wanted = if self.loopback { url.starts_with("ws://127.0.0.1:") } else { url.starts_with("wss://") };
        if !wanted {
            return Err(Error::Bad("Feishu gave no usable address for the long connection".into()));
        }
        let service = url
            .split_once('?')
            .and_then(|(_, q)| q.split('&').find_map(|kv| kv.strip_prefix("service_id=")))
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| Error::Bad("Feishu's long connection address has no service_id".into()))?;
        let ping = got["data"]["ClientConfig"]["PingInterval"].as_u64().filter(|&s| s > 0).map_or(PING, Duration::from_secs);
        Ok(Endpoint { url: url.into(), service, ping })
    }

    /// The long connection to `at`.
    pub fn connect(&self, at: &Endpoint) -> Result<Conn, Error> {
        let rest = at.url.split_once("://").map_or("", |(_, r)| r);
        let authority = rest.split(['/', '?']).next().unwrap_or_default();
        let tls = at.url.starts_with("wss://");
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().map_err(|_| Error::Bad(format!("a bad port in {authority:?}")))?),
            None => (authority, if tls { 443 } else { 80 }),
        };
        let net = |e: std::io::Error| Error::Network(format!("Feishu's long connection: {e}"));
        let addr = (host, port).to_socket_addrs().map_err(net)?.next().ok_or_else(|| Error::Network(format!("{host} has no address")))?;
        let tcp = TcpStream::connect_timeout(&addr, REQUEST).map_err(net)?;
        tcp.set_read_timeout(Some(REQUEST)).map_err(net)?;
        tcp.set_write_timeout(Some(REQUEST)).map_err(net)?;
        let stream = if tls {
            let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|e| Error::Network(e.to_string()))?
                .with_root_certificates(roots)
                .with_no_client_auth();
            let name = rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|e| Error::Bad(e.to_string()))?;
            let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| Error::Network(e.to_string()))?;
            Stream::Tls(Box::new(rustls::StreamOwned::new(conn, tcp)))
        } else {
            Stream::Plain(tcp)
        };
        let (ws, _) = tungstenite::client::client(at.url.as_str(), stream).map_err(|e| Error::Network(format!("Feishu's long connection: {}", short(&e.to_string()))))?;
        ws.get_ref().tcp().set_read_timeout(Some(READ_SLICE)).map_err(net)?;
        let now = Instant::now();
        Ok(Conn { ws, service: at.service, ping: at.ping, pinged: now, heard: now, parts: HashMap::new() })
    }
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Stream {
    fn tcp(&self) -> &TcpStream {
        match self {
            Stream::Plain(s) => s,
            Stream::Tls(s) => s.get_ref(),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.read(buf),
            Stream::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::Plain(s) => s.write(buf),
            Stream::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::Plain(s) => s.flush(),
            Stream::Tls(s) => s.flush(),
        }
    }
}

/// An event that came, whole, to acknowledge once written down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    frame: Frame,
    pub payload: Vec<u8>,
}

/// A long connection: pinged when due, taken for dead when silent long.
pub struct Conn {
    ws: WebSocket<Stream>,
    service: i32,
    ping: Duration,
    pinged: Instant,
    heard: Instant,
    parts: Parts,
}

/// Big events' parts so far, by message id, since when.
type Parts = HashMap<String, (Instant, Vec<Option<Vec<u8>>>)>;

impl Conn {
    fn put(&mut self, f: &Frame) -> Result<(), Error> {
        self.ws.send(Message::Binary(f.encode().into())).map_err(|e| Error::Network(format!("Feishu's long connection: {e}")))
    }

    /// The next event, waiting up to `wait`; None if none came whole.
    pub fn next(&mut self, wait: Duration) -> Result<Option<Event>, Error> {
        let until = Instant::now() + wait;
        loop {
            if self.pinged.elapsed() >= self.ping {
                self.pinged = Instant::now();
                self.put(&Frame::control(self.service, "ping"))?;
            }
            if self.heard.elapsed() >= SILENT.max(self.ping * 3) {
                return Err(Error::Network("Feishu's long connection went silent".into()));
            }
            let bytes = match self.ws.read() {
                Ok(Message::Binary(b)) => b,
                Ok(Message::Close(_)) => return Err(Error::Network("Feishu closed the long connection".into())),
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    if Instant::now() >= until {
                        return Ok(None);
                    }
                    continue;
                }
                Err(e) => return Err(Error::Network(format!("Feishu's long connection: {}", short(&e.to_string())))),
            };
            self.heard = Instant::now();
            let Some(frame) = Frame::decode(&bytes) else { continue };
            if frame.method == CONTROL {
                match frame.header("type") {
                    Some("ping") => self.put(&Frame::control(self.service, "pong"))?,
                    Some("pong") => {
                        let said: Value = frame.payload.as_deref().and_then(|p| serde_json::from_slice(p).ok()).unwrap_or_default();
                        if let Some(s) = said["PingInterval"].as_u64().filter(|&s| s > 0 && s < 86_400) {
                            self.ping = Duration::from_secs(s);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(event) = self.whole(frame) {
                return Ok(Some(event));
            }
        }
    }

    /// `frame`'s event, if it is whole now.
    fn whole(&mut self, frame: Frame) -> Option<Event> {
        let n = |key: &str| frame.header(key).and_then(|v| v.parse::<usize>().ok());
        let (sum, seq) = (n("sum").unwrap_or(1), n("seq").unwrap_or(0));
        let payload = frame.payload.clone().unwrap_or_default();
        if sum <= 1 {
            return Some(Event { frame, payload });
        }
        self.parts.retain(|_, (since, _)| since.elapsed() < PARTS_WAIT);
        let id = frame.header("message_id")?.to_owned();
        if seq >= sum {
            return None;
        }
        let (_, parts) = self.parts.entry(id.clone()).or_insert_with(|| (Instant::now(), vec![None; sum]));
        if parts.len() != sum {
            return None;
        }
        parts[seq] = Some(payload);
        if parts.iter().any(Option::is_none) {
            return None;
        }
        let (_, parts) = self.parts.remove(&id)?;
        Some(Event { frame, payload: parts.into_iter().flatten().flatten().collect() })
    }

    /// Tells Feishu `event` was taken: it is not sent again.
    pub fn ack(&mut self, event: &Event) -> Result<(), Error> {
        self.put(&event.frame.ack())
    }
}

const CONTROL: i32 = 0;

/// `pbbp2.Frame`: required fields and the strings always written, the
/// payload when there is one, as the SDK writes them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Frame {
    seq_id: u64,
    log_id: u64,
    service: i32,
    method: i32,
    headers: Vec<(String, String)>,
    payload_encoding: String,
    payload_type: String,
    payload: Option<Vec<u8>>,
    log_id_new: String,
}

fn varint(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn bytes(out: &mut Vec<u8>, field: u8, b: &[u8]) {
    out.push(field << 3 | 2);
    varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

/// A field's value: a number, or bytes.
enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// The fields of a message, by number.
fn fields(mut b: &[u8]) -> Option<Vec<(u64, Field<'_>)>> {
    fn read_varint(b: &mut &[u8]) -> Option<u64> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = b.split_first()?;
            *b = rest;
            n |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Some(n);
            }
        }
        None
    }
    let mut out = Vec::new();
    while !b.is_empty() {
        let tag = read_varint(&mut b)?;
        let value = match tag & 7 {
            0 => Field::Number(read_varint(&mut b)?),
            2 => {
                let len = usize::try_from(read_varint(&mut b)?).ok()?;
                let (v, rest) = (b.get(..len)?, b.get(len..)?);
                b = rest;
                Field::Bytes(v)
            }
            1 => {
                b = b.get(8..)?;
                continue;
            }
            5 => {
                b = b.get(4..)?;
                continue;
            }
            _ => return None,
        };
        out.push((tag >> 3, value));
    }
    Some(out)
}

impl Frame {
    fn control(service: i32, kind: &str) -> Frame {
        Frame { service, method: CONTROL, headers: vec![("type".into(), kind.into())], ..Frame::default() }
    }

    fn header(&self, key: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// The answer to this data frame: it, saying 200.
    fn ack(&self) -> Frame {
        Frame { payload: Some(br#"{"code":200,"headers":null,"data":null}"#.to_vec()), ..self.clone() }
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (field, n) in [(1u8, self.seq_id), (2, self.log_id), (3, self.service as u32 as u64), (4, self.method as u32 as u64)] {
            out.push(field << 3);
            varint(&mut out, n);
        }
        for (k, v) in &self.headers {
            let mut h = Vec::new();
            bytes(&mut h, 1, k.as_bytes());
            bytes(&mut h, 2, v.as_bytes());
            bytes(&mut out, 5, &h);
        }
        bytes(&mut out, 6, self.payload_encoding.as_bytes());
        bytes(&mut out, 7, self.payload_type.as_bytes());
        if let Some(p) = &self.payload {
            bytes(&mut out, 8, p);
        }
        bytes(&mut out, 9, self.log_id_new.as_bytes());
        out
    }

    fn decode(b: &[u8]) -> Option<Frame> {
        let text = |v: &[u8]| String::from_utf8_lossy(v).into_owned();
        let mut f = Frame::default();
        for (field, value) in fields(b)? {
            match (field, value) {
                (1, Field::Number(n)) => f.seq_id = n,
                (2, Field::Number(n)) => f.log_id = n,
                (3, Field::Number(n)) => f.service = n as i32,
                (4, Field::Number(n)) => f.method = n as i32,
                (5, Field::Bytes(h)) => {
                    let (mut k, mut v) = (String::new(), String::new());
                    for (field, value) in fields(h)? {
                        match (field, value) {
                            (1, Field::Bytes(s)) => k = text(s),
                            (2, Field::Bytes(s)) => v = text(s),
                            _ => {}
                        }
                    }
                    f.headers.push((k, v));
                }
                (6, Field::Bytes(s)) => f.payload_encoding = text(s),
                (7, Field::Bytes(s)) => f.payload_type = text(s),
                (8, Field::Bytes(p)) => f.payload = Some(p.to_vec()),
                (9, Field::Bytes(s)) => f.log_id_new = text(s),
                _ => {}
            }
        }
        Some(f)
    }
}

/// A message to the bot, as its event has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub id: String,
    pub from: String,
    pub chat: String,
    pub group: bool,
    /// Its text, with mentions as their keys (`@_user_1`).
    pub text: String,
    /// Who it @-mentions: key, open_id, union_id, name.
    pub mentions: Vec<[String; 4]>,
    pub at_ms: Option<i64>,
}

/// The message an event is (`im.message.receive_v1`); None for another
/// event, or one that cannot be read.
pub fn said(payload: &[u8]) -> Option<Said> {
    let v: Value = serde_json::from_slice(payload).ok()?;
    if v["header"]["event_type"] != "im.message.receive_v1" {
        return None;
    }
    let (m, sender) = (&v["event"]["message"], &v["event"]["sender"]);
    let s = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let id = s(&m["message_id"]);
    if id.is_empty() {
        return None;
    }
    let content: Value = m["content"].as_str().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default();
    let mentions = m["mentions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| [s(&x["key"]), s(&x["id"]["open_id"]), s(&x["id"]["union_id"]), s(&x["name"])])
        .collect();
    Some(Said {
        id,
        from: s(&sender["sender_id"]["open_id"]),
        chat: s(&m["chat_id"]),
        group: m["chat_type"] == "group",
        text: text_of(m["message_type"].as_str().unwrap_or_default(), &content),
        mentions,
        at_ms: m["create_time"].as_str().and_then(|t| t.parse().ok()),
    })
}

/// The text of a message of `kind`: text and rich text read, pictures and
/// files named.
fn text_of(kind: &str, content: &Value) -> String {
    match kind {
        "text" => content["text"].as_str().unwrap_or_default().to_owned(),
        "post" => {
            let paragraphs = content["content"].as_array().into_iter().flatten();
            let lines = paragraphs.map(|p| {
                let spans = p.as_array().into_iter().flatten();
                spans
                    .filter_map(|s| match s["tag"].as_str()? {
                        "text" | "code_block" => s["text"].as_str().map(String::from),
                        "a" => Some(format!("{} ({})", s["text"].as_str().unwrap_or_default(), s["href"].as_str().unwrap_or_default())),
                        "at" => Some(format!("@{}", s["user_name"].as_str().unwrap_or_default())),
                        "img" => Some("[picture]".into()),
                        "media" => Some("[video]".into()),
                        _ => None,
                    })
                    .collect::<String>()
            });
            let title = content["title"].as_str().filter(|t| !t.is_empty()).map(String::from);
            title.into_iter().chain(lines).collect::<Vec<_>>().join("\n")
        }
        "image" => "[picture: Feishu's pictures are not fetched]".into(),
        "file" => format!("[file {:?}: Feishu's files are not fetched]", content["file_name"].as_str().unwrap_or_default()),
        "audio" => "[voice message]".into(),
        "media" | "video" => "[video]".into(),
        "sticker" => "[sticker]".into(),
        other => format!("[a {other} message]"),
    }
}

impl Said {
    /// Whether it is for the bot known as `me` (`Feishu::me`'s lines): in
    /// a private chat always, in a group if it @-mentions the bot.
    pub fn addressed(&self, me: &str) -> bool {
        !self.group || self.mentions.iter().any(|m| is_me(m, me))
    }

    /// It as the bot takes it: mentions of the bot gone, others `@name`.
    pub fn inbound(&self, me: &str) -> Inbound {
        let mut text = self.text.clone();
        let mut mentions = self.mentions.clone();
        // `@_user_10` before `@_user_1`.
        mentions.sort_by_key(|m| std::cmp::Reverse(m[0].len()));
        for m in mentions.iter().filter(|m| !m[0].is_empty()) {
            let instead = if is_me(m, me) { String::new() } else { format!("@{}", m[3]) };
            text = text.replace(&m[0], &instead);
        }
        let text = text.lines().map(str::trim).collect::<Vec<_>>().join("\n").trim().to_owned();
        Inbound { id: self.id.clone(), from: self.from.clone(), text, media: vec![], context: Some(self.chat.clone()).filter(|c| !c.is_empty()), at_ms: self.at_ms, group: self.group.then(|| self.chat.clone()) }
    }
}

/// Whether mention `m` (key, open_id, union_id, name) is of the bot `me`
/// names: by an id, else by its name (each app sees others' open_ids its
/// own way).
fn is_me(m: &[String; 4], me: &str) -> bool {
    me.lines().map(str::trim).filter(|l| !l.is_empty()).any(|l| m[1..].iter().any(|x| x == l))
}

fn is_loopback(url: &str) -> bool {
    url.strip_prefix("http://127.0.0.1:").is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
}

/// The first line of an error, not too long.
fn short(text: &str) -> String {
    text.lines().next().unwrap_or_default().chars().take(200).collect()
}

/// `s` safe in a query string or a path.
fn query(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Feishu as a loopback test server at `url` has it.
    pub(crate) fn at(url: &str) -> Feishu {
        Feishu { agent: ureq::Agent::config_builder().http_status_as_error(false).build().into(), accounts: url.into(), open: url.into(), loopback: true }
    }

    /// A one-shot HTTP server answering every request with `body`.
    fn http(body: String) -> String {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                while reader.read_line(&mut head).unwrap_or(0) > 2 && !head.ends_with("\r\n\r\n") {}
                let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|n| n.trim().parse::<usize>().unwrap())).unwrap_or(0);
                let mut sent = vec![0; length];
                reader.read_exact(&mut sent).unwrap();
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        url
    }

    /// The long connection: Feishu's ping answered, its own pinged when
    /// due, an event in two parts taken whole and acknowledged.
    #[test]
    fn the_long_connection_takes_events_whole_and_acknowledges_them() {
        let ws = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let ws_url = format!("ws://127.0.0.1:{}/ws?device_id=d&service_id=7", ws.local_addr().unwrap().port());
        let base = http(json!({ "code": 0, "data": { "URL": ws_url, "ClientConfig": { "PingInterval": 1 } } }).to_string());
        let (got_tx, got) = std::sync::mpsc::channel::<Frame>();
        let payload = event("om_1", "ou_owner", "oc_p", false, "hello", json!([]));
        let (one, two) = payload.split_at(payload.len() / 2);
        let (one, two) = (one.to_vec(), two.to_vec());
        std::thread::spawn(move || {
            let (stream, _) = ws.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            let put = |ws: &mut WebSocket<TcpStream>, f: Frame| ws.send(Message::Binary(f.encode().into())).unwrap();
            put(&mut ws, Frame::control(7, "ping"));
            for (seq, part) in [one, two].into_iter().enumerate() {
                let headers = [("type", "event"), ("message_id", "m1"), ("sum", "2"), ("seq", if seq == 0 { "0" } else { "1" })];
                put(&mut ws, Frame { seq_id: 9, service: 7, method: 1, headers: headers.map(|(k, v)| (k.into(), v.into())).into(), payload: Some(part), ..Frame::default() });
            }
            while let Ok(Message::Binary(b)) = ws.read() {
                if got_tx.send(Frame::decode(&b).unwrap()).is_err() {
                    break;
                }
            }
        });
        let feishu = at(&base);
        let endpoint = feishu.endpoint("cli_1", "s").unwrap();
        assert_eq!((endpoint.service, endpoint.ping), (7, Duration::from_secs(1)));
        let mut conn = feishu.connect(&endpoint).unwrap();
        let event = conn.next(Duration::from_secs(5)).unwrap().expect("an event");
        assert_eq!(event.payload, payload);
        assert_eq!(said(&event.payload).unwrap().text, "hello");
        conn.ack(&event).unwrap();
        assert_eq!(conn.next(Duration::from_millis(1500)).unwrap(), None);
        let frames: Vec<Frame> = got.try_iter().collect();
        let kinds: Vec<&str> = frames.iter().map(|f| f.header("type").unwrap_or_default()).collect();
        assert_eq!(kinds, ["pong", "event", "ping"]);
        let ack = &frames[1];
        assert_eq!((ack.seq_id, ack.header("message_id"), ack.payload.as_deref()), (9, Some("m1"), Some(&br#"{"code":200,"headers":null,"data":null}"#[..])));
        // Refused, with Feishu's code and words.
        let refused = at(&http(json!({ "code": 1000040345, "msg": "app not found" }).to_string()));
        assert_eq!(refused.endpoint("cli_1", "s"), Err(Error::Refused("1000040345: app not found".into())));
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Multica's goldens of the SDK's bytes (`ws_frame_test.go`).
    #[test]
    fn frames_are_written_as_the_sdk_writes_them() {
        assert_eq!(hex(&Frame::control(7, "ping").encode()), "08001000180720002a0c0a0474797065120470696e6732003a004a00");
        assert_eq!(hex(&Frame::control(42, "pong").encode()), "08001000182a20002a0c0a04747970651204706f6e6732003a004a00");
        assert_eq!(hex(&Frame::default().encode()), "080010001800200032003a004a00");
        let full = Frame {
            seq_id: 42,
            log_id: 99,
            service: 7,
            method: 1,
            headers: vec![("type".into(), "event".into()), ("message_id".into(), "om-1".into())],
            payload_encoding: "json".into(),
            payload_type: "im.message.receive_v1".into(),
            payload: Some(br#"{"schema":"2.0"}"#.to_vec()),
            log_id_new: "log-new".into(),
        };
        let bytes = full.encode();
        assert_eq!(
            hex(&bytes),
            "082a1063180720012a0d0a047479706512056576656e742a120a0a6d6573736167655f696412046f6d2d3132046a736f6e3a15696d2e6d6573736167652e726563656976655f763142107b22736368656d61223a22322e30227d4a076c6f672d6e6577"
        );
        assert_eq!(Frame::decode(&bytes), Some(full.clone()));
        // An answer is the frame, saying 200.
        let ack = Frame::decode(&full.ack().encode()).unwrap();
        assert_eq!((ack.seq_id, ack.headers.clone(), ack.payload.as_deref()), (42, full.headers, Some(&br#"{"code":200,"headers":null,"data":null}"#[..])));
        // Unknown fields are passed over; cut-off bytes are not a frame.
        let mut more = Frame::control(5, "ping").encode();
        more.extend_from_slice(&[0xf8, 0x01, 0x63]);
        assert_eq!(Frame::decode(&more).unwrap().service, 5);
        assert_eq!(Frame::decode(&bytes[..bytes.len() - 3]), None);
    }

    pub(crate) fn event(id: &str, from: &str, chat: &str, group: bool, text: &str, mentions: Value) -> Vec<u8> {
        json!({
            "schema": "2.0",
            "header": { "event_id": format!("e-{id}"), "event_type": "im.message.receive_v1", "app_id": "cli_1" },
            "event": {
                "sender": { "sender_id": { "open_id": from }, "sender_type": "user" },
                "message": {
                    "message_id": id, "chat_id": chat, "chat_type": if group { "group" } else { "p2p" }, "message_type": "text",
                    "content": json!({ "text": text }).to_string(), "mentions": mentions, "create_time": "1795668317000"
                }
            }
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn a_group_s_message_is_the_bot_s_when_it_mentions_it() {
        let me = "ou_nova\non_nova\nnova";
        let p2p = said(&event("om_1", "ou_owner", "oc_p", false, "/new", json!([]))).unwrap();
        assert!(p2p.addressed(me));
        let got = p2p.inbound(me);
        assert_eq!((got.id.as_str(), got.from.as_str(), got.text.as_str(), got.context.as_deref(), got.at_ms), ("om_1", "ou_owner", "/new", Some("oc_p"), Some(1_795_668_317_000)));
        let mention = |key: &str, open: &str, union: &str, name: &str| json!({ "key": key, "id": { "open_id": open, "union_id": union }, "name": name });
        let both = json!([mention("@_user_1", "ou_x", "on_nova", "nova"), mention("@_user_2", "ou_y", "on_ops", "ops")]);
        let group = said(&event("om_2", "ou_owner", "oc_g", true, "@_user_1 /stop and ask @_user_2", both)).unwrap();
        assert!(group.addressed(me));
        assert_eq!(group.inbound(me).text, "/stop and ask @ops");
        // Known by its name when the ids are another app's.
        let by_name = said(&event("om_3", "ou_owner", "oc_g", true, "@_user_1 hi", json!([mention("@_user_1", "ou_z", "", "nova")]))).unwrap();
        assert!(by_name.addressed(me));
        let other = said(&event("om_4", "ou_owner", "oc_g", true, "@_user_1 hi", json!([mention("@_user_1", "ou_y", "on_ops", "ops")]))).unwrap();
        assert!(!other.addressed(me));
        assert!(!said(&event("om_5", "ou_owner", "oc_g", true, "all of you", json!([]))).unwrap().addressed(me));
        // Not a message.
        assert_eq!(said(br#"{"header":{"event_type":"im.chat.member.bot.added_v1"},"event":{}}"#), None);
        assert_eq!(said(b"not json"), None);
    }

    #[test]
    fn rich_text_is_read_and_pictures_named() {
        let post = json!({ "title": "Plan", "content": [[{ "tag": "text", "text": "see " }, { "tag": "a", "text": "this", "href": "https://example.org" }], [{ "tag": "img", "image_key": "k" }]] });
        assert_eq!(text_of("post", &post), "Plan\nsee this (https://example.org)\n[picture]");
        assert_eq!(text_of("file", &json!({ "file_name": "a.pdf" })), "[file \"a.pdf\": Feishu's files are not fetched]");
        assert_eq!(text_of("share_chat", &json!({})), "[a share_chat message]");
    }
}
