//! `yonder serve`, the web page (ADR 0040): the owner's agents (`hc`,
//! bots first, known by their `yonder.bot` label) and the conversation
//! with one, told here as for the phone (`herdc_transcript::feed`); a
//! message sent to it as the phone sends one (`hc send`, as Yonder, not
//! as a terminal), its turn stopped (`hc interrupt`). Beside it, what
//! waits for the owner, what they handed over and what goes off by itself
//! (ADR 0060, 0063), answered and judged there as on the phone; its words
//! and the workers are changed there too (`edit`, ADR 0071). A file
//! an agent names in its words opens (ADR 0067); no other does. What the
//! page looks at is told to it as it changes, over one answer that stays
//! open (`follow`, ADR 0075); it asks for nothing again and again.
//!
//! It listens only on this computer's own address or the tailnet's
//! (Tailscale's 100.64.0.0/10 and fd7a:115c:a1e0::/48), with no token:
//! whoever is on the tailnet is the owner. A request naming another host
//! (a page elsewhere whose name was pointed here) is refused, and so is a
//! change asked for from another page (its `Origin`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, LazyLock, Mutex};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use flate2::Compression;
use flate2::write::GzEncoder;
use herdc_transcript::did::did;
use herdc_transcript::edits::{self, Row};
use herdc_transcript::feed::{Asked, Cursor, Out};
use herdc_transcript::follow::{Looks, Told};
use herdc_transcript::named::{self, Found, Named};
use herdc_transcript::{Harness, Line, Said, post};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::edit::{self, EditError};
use crate::follow::{Follow, Word};
use crate::hc::{Deliver, Hc, HcBots};
use crate::jobs::By;
use crate::matters::Close;
use crate::store::{Store, StoreError};
use crate::when;

const PAGE: &str = include_str!("web/index.html");
/// A message sent from the page, at most.
const BODY_MOST: usize = 256 << 10;
/// A picture shown on it, at most.
const PICTURE_MOST: u64 = 16 << 20;
/// A file's text shown on it, at most.
const TEXT_MOST: u64 = 1 << 20;
/// Requests answered at once; more are told to come back.
const AT_ONCE: usize = 16;
/// Pages told what changes at once, each a thread.
const PAGES: usize = 32;

/// The page as it goes, and what it is known by.
static PACKED: LazyLock<(Vec<u8>, String)> = LazyLock::new(|| {
    let mut to = GzEncoder::new(Vec::new(), Compression::best());
    to.write_all(PAGE.as_bytes()).expect("in memory");
    (to.finish().expect("in memory"), format!("\"{}\"", crate::matters::mark(PAGE)))
});

pub struct Web {
    pub hc: PathBuf,
    /// Yonder's home: its bots.
    pub home: PathBuf,
    pub stop: &'static AtomicBool,
    pub screens: Screens,
}

/// The pages being told, by the id each gave itself: what one looks at
/// from now on goes to its own.
#[derive(Default)]
pub struct Screens(Mutex<HashMap<String, Sender<Word>>>);

/// This computer's own address, or one on the tailnet.
pub fn on_tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || (v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64),
        IpAddr::V6(v6) => v6.is_loopback() || v6.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// Listens on `at` (`100.x.y.z:4200`), if it is on the tailnet.
pub fn listen(at: &str) -> Result<Server, String> {
    let addr: SocketAddr = at.parse().map_err(|e| format!("{at}: {e}"))?;
    if !on_tailnet(addr.ip()) {
        return Err(format!("{at} is neither this computer's own address nor the tailnet's (100.64.0.0/10)"));
    }
    Server::http(addr).map_err(|e| format!("{at}: {e}"))
}

/// Answers requests until `web.stop`, each in a thread of its own.
pub fn serve(server: Server, web: Web) {
    let Some(me) = server.server_addr().to_ip() else { return };
    let (web, busy, pages) = (Arc::new(web), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    while !web.stop.load(Ordering::Relaxed) {
        let req = match server.recv_timeout(Duration::from_millis(500)) {
            Ok(Some(req)) => req,
            Ok(None) => continue,
            Err(_) => break,
        };
        let (busy, most) = if req.url().starts_with(FOLLOW) { (&pages, PAGES) } else { (&busy, AT_ONCE) };
        if busy.fetch_add(1, Ordering::SeqCst) >= most {
            busy.fetch_sub(1, Ordering::SeqCst);
            let _ = req.respond(plain(503, "busy, try again"));
            continue;
        }
        let (web, busy) = (web.clone(), busy.clone());
        std::thread::spawn(move || {
            respond(&web, me, req);
            busy.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

type Answer = Response<std::io::Cursor<Vec<u8>>>;

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("a header")
}

fn plain(code: u16, text: &str) -> Answer {
    Response::from_string(text).with_status_code(code).with_header(header("Content-Type", "text/plain; charset=utf-8"))
}

fn json_of(code: u16, v: &Value) -> Answer {
    Response::from_string(v.to_string()).with_status_code(code).with_header(header("Content-Type", "application/json")).with_header(header("Cache-Control", "no-store"))
}

fn answer<E: std::fmt::Display>(did: Result<Value, E>) -> Answer {
    did.map_or_else(|e| json_of(502, &json!({"error": e.to_string()})), |v| json_of(200, &v))
}

fn header_of<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

/// Whether `host` (a request's `Host`) names where it listens: its
/// address, `localhost` when that is this computer's own, or a name on
/// the tailnet (`*.ts.net`, MagicDNS).
pub fn host_ok(host: &str, me: SocketAddr) -> bool {
    let port = me.port();
    let (name, p) = match host.rsplit_once(':') {
        Some((n, p)) if !n.ends_with(':') && p.parse::<u16>().is_ok() => (n, p.parse::<u16>().ok()),
        _ => (host, None),
    };
    if p.is_some_and(|p| p != port) || (p.is_none() && port != 80) {
        return false;
    }
    let name = name.trim_start_matches('[').trim_end_matches(']');
    name.parse::<IpAddr>().is_ok_and(|ip| ip == me.ip()) || (me.ip().is_loopback() && name == "localhost") || name.ends_with(".ts.net")
}

fn respond(web: &Web, me: SocketAddr, mut req: Request) {
    let host = header_of(&req, "Host").unwrap_or_default().to_owned();
    if !host_ok(&host, me) {
        let _ = req.respond(plain(403, "not this host"));
        return;
    }
    let (path, query) = req.url().split_once('?').map_or((req.url().to_owned(), String::new()), |(p, q)| (p.to_owned(), q.to_owned()));
    let q = query_of(&query);
    if (req.method(), path.as_str()) == (&Method::Get, FOLLOW) {
        return follow(web, req, &q);
    }
    let answer = match (req.method(), path.as_str()) {
        (Method::Get, "/") => page(&req),
        (Method::Get, "/api/feed") => match feed(web, &q) {
            Ok(text) => Response::from_string(text).with_header(header("Content-Type", "application/x-ndjson")).with_header(header("Cache-Control", "no-store")),
            Err(e) => json_of(502, &json!({"error": e})),
        },
        (Method::Get, "/api/edits") => answer(edited(web, &q)),
        (Method::Get, "/api/file") => file(web, &q).unwrap_or_else(|(code, why)| json_of(code, &json!({"error": why}))),
        (Method::Get, "/api/picture") => match picture(web, q.get("id").map_or("", String::as_str)) {
            Some((mime, bytes)) => shown(mime, bytes),
            None => plain(404, "no picture"),
        },
        (Method::Get, "/api/job") => answer(job(web, q.get("id").map_or("", String::as_str))),
        (Method::Get, "/api/edit") => edited_by_hand(Store::open(&web.home).map_err(EditError::from).and_then(|s| edit::read(&s, q.get("id").map_or("", String::as_str)))),
        (Method::Get, "/api/next") => edited_by_hand(edit::next_said(q.get("when").map_or("", String::as_str), when::now()).map(Value::from)),
        (Method::Post, "/api/send" | "/api/stop" | "/api/do" | "/api/edit" | "/api/look") => {
            let origin = header_of(&req, "Origin").map(str::to_owned);
            let typed = header_of(&req, "Content-Type").is_some_and(|t| t.starts_with("application/json"));
            if origin.is_some_and(|o| o != format!("http://{host}")) || !typed {
                json_of(403, &json!({"error": "not from this page"}))
            } else {
                let mut body = String::new();
                match req.as_reader().take(BODY_MOST as u64 + 1).read_to_string(&mut body) {
                    Ok(n) if n <= BODY_MOST && path == "/api/look" => look(web, &body),
                    Ok(n) if n <= BODY_MOST && path == "/api/do" => decide(web, &body),
                    Ok(n) if n <= BODY_MOST && path == "/api/edit" => change(web, &body),
                    Ok(n) if n <= BODY_MOST => act(web, &path, &body),
                    _ => json_of(413, &json!({"error": "too long"})),
                }
            }
        }
        _ => plain(404, "not here"),
    };
    let _ = req.respond(answer);
}

/// `a=1&b=x%20y`, decoded.
fn query_of(query: &str) -> HashMap<String, String> {
    query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (decode(k), decode(v))).collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                let hex = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
                out.push(hex(b[i + 1]) << 4 | hex(b[i + 2]));
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hc(web: &Web) -> HcBots {
    HcBots { bin: web.hc.clone(), stop: web.stop }
}

const FOLLOW: &str = "/api/follow";

fn packs(req: &Request) -> bool {
    header_of(req, "Accept-Encoding").is_some_and(|e| e.contains("gzip"))
}

/// The page, unless the browser has it as it is.
fn page(req: &Request) -> Answer {
    let (packed, tag) = &*PACKED;
    let told = |r: Answer| r.with_header(header("Cache-Control", "no-cache")).with_header(header("ETag", tag)).with_header(header("Vary", "Accept-Encoding"));
    if header_of(req, "If-None-Match") == Some(tag) {
        return told(Response::from_data(Vec::new()).with_status_code(304));
    }
    let html = header("Content-Type", "text/html; charset=utf-8");
    told(if packs(req) { Response::from_data(packed.clone()).with_header(header("Content-Encoding", "gzip")) } else { Response::from_data(PAGE) }.with_header(html))
}

/// Tells the page `id` what it looks at (`looks`, then what [`look`] is
/// told) as it changes, till it goes: found out as a word no longer goes
/// out, a beat at the latest.
fn follow(web: &Web, req: Request, q: &HashMap<String, String>) {
    let (Some(id), Some(Ok(looks))) = (q.get("id").filter(|id| !id.is_empty()), q.get("looks").map(|l| serde_json::from_str::<Looks>(l))) else {
        let _ = req.respond(json_of(400, &json!({"error": "no id, or nothing looked at"})));
        return;
    };
    let packed = packs(&req);
    let (to, words) = channel();
    let _ = to.send(Word::Looks(Looks { beat: true, ..looks }));
    web.screens.0.lock().unwrap().insert(id.clone(), to.clone());
    let mut raw = req.into_writer();
    let run = || -> std::io::Result<()> {
        let encoding = if packed { "Content-Encoding: gzip\r\n" } else { "" };
        write!(raw, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nTransfer-Encoding: chunked\r\n{encoding}\r\n")?;
        {
            let mut chunks = Chunks(&mut raw);
            let mut out: Box<dyn Write> = if packed { Box::new(GzEncoder::new(&mut chunks, Compression::default())) } else { Box::new(&mut chunks) };
            let mut tell = |told: &Told| {
                out.write_all((as_shown(told) + "\n").as_bytes())?;
                out.flush()
            };
            Follow { hc: &hc(web), home: &web.home }.run(to, words, &mut tell)?;
        }
        raw.write_all(b"0\r\n\r\n")?;
        raw.flush()
    };
    let _ = run();
    web.screens.0.lock().unwrap().remove(id);
}

/// What page `id` looks at from now on: `{"id", "looks"}`; 410: it isn't
/// being told anything (any more), and asks to be.
fn look(web: &Web, body: &str) -> Answer {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return json_of(400, &json!({"error": "not JSON"})) };
    let Ok(looks) = serde_json::from_value::<Looks>(v["looks"].clone()) else { return json_of(400, &json!({"error": "nothing looked at"})) };
    let to = web.screens.0.lock().unwrap().get(v["id"].as_str().unwrap_or_default()).cloned();
    match to.map(|to| to.send(Word::Looks(Looks { beat: true, ..looks }))) {
        Some(Ok(())) => json_of(200, &json!({"ok": true})),
        _ => json_of(410, &json!({"error": "gone"})),
    }
}

/// HTTP's chunks: each write one, as it is.
struct Chunks<W>(W);

impl<W: Write> Write for Chunks<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if !bytes.is_empty() {
            write!(self.0, "{:x}\r\n", bytes.len())?;
            self.0.write_all(bytes)?;
            self.0.write_all(b"\r\n")?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// What is told, its lines as the page shows them ([`shown_line`]).
fn as_shown(told: &Told) -> String {
    match told {
        Told::Talk { n, earlier, outs } => format!(r#"{{"k":"talk","n":{n},"earlier":{earlier},"outs":[{}]}}"#, outs.iter().map(shown_line).collect::<Vec<_>>().join(",")),
        Told::Last { t, line, .. } => format!(r#"{{"k":"last","t":{},"line":{}}}"#, json!(t), shown_line(&Out::Row(line.clone()))),
        told => serde_json::to_string(told).unwrap_or_default(),
    }
}

/// `yonder feed`'s answer for terminal `t`, what it runs and where read
/// from its record (`hc get`).
fn feed(web: &Web, q: &HashMap<String, String>) -> Result<String, String> {
    let (asked, _) = asked(web, q)?;
    Ok(crate::feed::answer(&hc(web), web.stop, &asked).iter().map(|o| shown_line(o) + "\n").collect())
}

/// A line of an answer; with a reply, what it names (the page a
/// name is, `#` and its number for what Yonder keeps, or null for a file), with tools, what they did, with the owner's
/// words, which of them are Yonder's.
fn shown_line(o: &Out) -> String {
    let more = match o {
        Out::Row(Line { said: Said::Reply(words), .. }) => {
            let names: HashMap<String, Option<String>> = named::names(words).into_iter().map(|(name, is)| (name, match is {
                Named::Page(url) => Some(url),
                Named::Record(id) => Some(format!("#{id}")),
                Named::File(..) => None,
            })).collect();
            Some(("names", json!(names)))
        }
        Out::Row(Line { said: Said::You { text, .. }, .. }) => Some(("posts", json!(post::posts(text)))),
        Out::Row(Line { said: Said::Tools(calls), .. }) => Some(("did", json!(did(calls)))),
        _ => None,
    };
    let mut row = serde_json::to_string(o).unwrap_or_default();
    if let Some((what, v)) = more
        && row.pop().is_some()
    {
        row += &format!(",\"{what}\":{v}}}");
    }
    row
}

/// What the calls `q` names changed, file by file: each line and whether it
/// went in (`+`), out (`-`) or stayed (`=`), a new place in the file `@`.
fn edited(web: &Web, q: &HashMap<String, String>) -> Result<Value, String> {
    let (asked, _) = asked(web, q)?;
    let mut calls = Vec::new();
    for o in crate::feed::answer(&hc(web), web.stop, &asked) {
        match o {
            Out::Call(c) => calls.push(c),
            Out::Error { message, .. } => return Err(message),
            _ => {}
        }
    }
    let line = |r: &Row| match r {
        Row::In(l) => json!(["+", l]),
        Row::Out(l) => json!(["-", l]),
        Row::Same(l) => json!(["=", l]),
        Row::Apart => json!(["@", ""]),
    };
    let files: Vec<Value> = edits::files(&calls).iter().map(|f| json!({"path": f.path, "rows": f.rows.iter().map(line).collect::<Vec<_>>()})).collect();
    Ok(json!({ "files": files }))
}

/// What `q` asks of terminal `t`, and the folder its agent is in.
fn asked(web: &Web, q: &HashMap<String, String>) -> Result<(Asked, String), String> {
    let t = q.get("t").filter(|t| !t.is_empty()).ok_or("no terminal (t=)")?;
    let hc = hc(web);
    let r = hc.record(t).map_err(|e| e.to_string())?;
    let of = |p: &str| r.pointer(p).and_then(Value::as_str);
    let harness = of("/status/app").and_then(Harness::of).or_else(|| of("/foreground/name").and_then(Harness::of)).ok_or("no conversation: not an agent's terminal")?;
    let asked = Asked {
        harness,
        terminal: t.clone(),
        pid: r["pid"].as_u64().and_then(|p| u32::try_from(p).ok()),
        turn: r["turn"].as_u64().unwrap_or(0),
        cursor: q.get("cursor").and_then(|c| Cursor::decode(c)),
        earlier: q.get("earlier").is_some_and(|e| e == "1"),
        calls: q.get("call").map(|c| c.split(',').filter(|c| !c.is_empty()).map(str::to_owned).collect()).unwrap_or_default(),
        last: q.get("last").is_some_and(|l| l == "1"),
    };
    Ok((asked, of("/foreground/cwd").or_else(|| of("/cwd")).unwrap_or("/").to_owned()))
}

/// The file terminal `t`'s agent names `name` in the conversation the page
/// shows (`cursor`): its text, a folder's entries, or that it is a picture
/// (its bytes with `raw=1`). What it doesn't name there isn't given.
fn file(web: &Web, q: &HashMap<String, String>) -> Result<Answer, (u16, String)> {
    let failed = |e: String| (502, e);
    let name = q.get("name").map_or("", String::as_str);
    let (mut asked, cwd) = asked(web, q).map_err(failed)?;
    // All the page has, told again from where it begins.
    asked.cursor = asked.cursor.map(|c| Cursor { whole: 0, total: 0, rows: Vec::new(), ..c });
    (asked.earlier, asked.last, asked.calls) = (false, false, Vec::new());
    let hc = hc(web);
    let rows: Vec<Line> = crate::feed::answer(&hc, web.stop, &asked).into_iter().filter_map(|o| if let Out::Row(l) = o { Some(l) } else { None }).collect();
    let is = rows.iter().find_map(|l| if let Said::Reply(words) = &l.said { named::names(words).remove(name) } else { None });
    let Some(Named::File(path, line)) = is else { return Err((404, "not named".into())) };
    let sh = |script: &str, args: &[String]| crate::feed::sh(&hc, web.stop, &asked.terminal, script, args);
    let out = sh(named::FIND, &[vec![cwd, path.clone()], named::used(&rows, &path)].concat()).map_err(failed)?;
    let at = match named::found(&out) {
        Found::At(at) => named::tidied(&at),
        Found::Many(n) => return Err((404, format!("many {n}"))),
        Found::Nowhere => return Err((404, "nowhere".into())),
    };
    if at.ends_with('/') {
        let entries = sh("ls -1Ap -- \"$1\" | head -n 500", std::slice::from_ref(&at)).map_err(failed)?;
        return Ok(json_of(200, &json!({"path": at, "entries": entries.lines().collect::<Vec<_>>()})));
    }
    let here = !asked.terminal.contains('/');
    if let Some(mime) = mime(&at) {
        if q.get("raw").is_none_or(|r| r != "1") {
            return if here { Ok(json_of(200, &json!({"path": at, "picture": true}))) } else { Err((404, "a picture elsewhere".into())) };
        }
        let bytes = bytes(&at, PICTURE_MOST).filter(|_| here).ok_or((404, "no picture".to_owned()))?;
        return Ok(shown(mime, bytes));
    }
    let text = if here {
        bytes(&at, TEXT_MOST).and_then(|b| String::from_utf8(b).ok())
    } else {
        let most = (TEXT_MOST + 1).to_string();
        Some(sh("head -c \"$2\" -- \"$1\"", &[at.clone(), most]).map_err(failed)?).filter(|t| t.len() as u64 <= TEXT_MOST)
    };
    let text = text.filter(|t| !t.contains('\0')).ok_or((404, "no text".to_owned()))?;
    Ok(json_of(200, &json!({"path": at, "line": line, "text": text})))
}

/// All of a file, if it is one and no larger than `most`.
fn bytes(path: &str, most: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    std::fs::File::open(path).ok()?.take(most + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= most).then_some(bytes)
}

/// What kind of picture `file` is, by its name.
fn mime(file: &str) -> Option<&'static str> {
    match file.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

fn shown(mime: &str, bytes: Vec<u8>) -> Answer {
    Response::from_data(bytes).with_header(header("Content-Type", mime)).with_header(header("X-Content-Type-Options", "nosniff")).with_header(header("Cache-Control", "no-store"))
}

/// One job, with all that happened to it.
fn job(web: &Web, id: &str) -> Result<Value, StoreError> {
    let store = Store::open(&web.home)?;
    Ok(json!({"job": store.job(id, when::now())?, "log": store.job_log(id)?}))
}

/// The picture handed in with a job; no other file by this way.
fn picture(web: &Web, id: &str) -> Option<(&'static str, Vec<u8>)> {
    let file = Store::open(&web.home).ok()?.job(id, when::now()).ok()?.file?;
    Some((mime(&file)?, bytes(&file, PICTURE_MOST)?))
}

/// What was read to be changed, or how it is once it was.
fn edited_by_hand(did: Result<Value, EditError>) -> Answer {
    did.map_or_else(|e| json_of(if e.code() == "changed" { 409 } else { 422 }, &json!({"error": e.to_string(), "code": e.code()})), |v| json_of(200, &v))
}

/// A reminder, a worker or a bot as the owner changed it (`edit::read`'s, with
/// its `id`).
fn change(web: &Web, body: &str) -> Answer {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return json_of(400, &json!({"error": "not JSON"})) };
    let user_home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    let id = v["id"].as_str().unwrap_or_default();
    edited_by_hand(Store::open(&web.home).map_err(EditError::from).and_then(|mut s| edit::write(&mut s, id, &v, user_home.as_deref(), when::now())))
}

/// What the owner says of an ask or a job, that a reminder is to go off
/// now, or a bot to start again: `{"what", "id", "text"}`.
fn decide(web: &Web, body: &str) -> Answer {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return json_of(400, &json!({"error": "not JSON"})) };
    let of = |k: &str| v[k].as_str().unwrap_or_default();
    let (id, text, now) = (of("id"), of("text"), when::now());
    if of("what") == "restart" {
        return edited_by_hand(edit::restart(&web.home, &hc(web), id).map(|at| json!({"ok": true, "address": at})));
    }
    let mut store = match Store::open(&web.home) {
        Ok(store) => store,
        Err(e) => return answer(Err(e)),
    };
    let did = match of("what") {
        "answer" => store.close_ask(id, Close::Answer(text), now).map(drop),
        "dismiss" => store.close_ask(id, Close::Dismiss, now).map(drop),
        "ok" => store.ok_job(id, By::Owner, None, now).map(drop),
        "back" => store.send_back(id, By::Owner, text, now).map(drop),
        "drop" => store.drop_job(id, now).map(drop),
        "now" => store.fire_now(id, now).map(drop),
        _ => return json_of(400, &json!({"error": "no such thing to do"})),
    };
    answer(did.map(|()| json!({"ok": true})))
}

/// A message sent (`/api/send`, `{"t", "text"}`), or its turn stopped
/// (`/api/stop`, `{"t"}`).
fn act(web: &Web, path: &str, body: &str) -> Answer {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return json_of(400, &json!({"error": "not JSON"})) };
    let Some(t) = v["t"].as_str().filter(|t| !t.is_empty()) else { return json_of(400, &json!({"error": "no terminal"})) };
    let mut hc = Hc { bin: web.hc.clone(), home: web.home.clone(), stop: web.stop };
    let done = if path == "/api/send" {
        match v["text"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
            Some(text) => hc.send(t, text).map(drop).map_err(|e| e.to_string()),
            None => return json_of(400, &json!({"error": "nothing to send"})),
        }
    } else {
        hc.interrupt(t).map(drop)
    };
    match done {
        Ok(()) => json_of(200, &json!({"ok": true})),
        Err(e) => json_of(502, &json!({"error": e})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_computer_and_the_tailnet_are_listened_on() {
        for ok in ["127.0.0.1", "100.64.0.1", "100.101.102.103", "100.127.255.254", "::1", "fd7a:115c:a1e0::1"] {
            assert!(on_tailnet(ok.parse().unwrap()), "{ok}");
        }
        for not in ["0.0.0.0", "192.168.1.5", "100.128.0.1", "100.63.255.255", "::", "fd00::1"] {
            assert!(!on_tailnet(not.parse().unwrap()), "{not}");
        }
        assert!(listen("0.0.0.0:0").is_err());
    }

    #[test]
    fn a_request_must_name_where_it_listens() {
        let me: SocketAddr = "100.101.102.103:4200".parse().unwrap();
        assert!(host_ok("100.101.102.103:4200", me));
        assert!(host_ok("mini.tail1234.ts.net:4200", me));
        assert!(!host_ok("100.101.102.103:4201", me));
        assert!(!host_ok("evil.example:4200", me));
        assert!(!host_ok("localhost:4200", me));
        assert!(!host_ok("", me));
        let here: SocketAddr = "127.0.0.1:4200".parse().unwrap();
        assert!(host_ok("localhost:4200", here));
        let six: SocketAddr = "[::1]:4200".parse().unwrap();
        assert!(host_ok("[::1]:4200", six));
    }

    #[test]
    fn a_query_is_decoded() {
        let q = query_of("t=gpu-box%2Ft7&cursor=1%3Aab%3A3&x=a+b");
        assert_eq!((q["t"].as_str(), q["cursor"].as_str(), q["x"].as_str()), ("gpu-box/t7", "1:ab:3", "a b"));
        assert_eq!(decode("%zz%4"), "%zz%4");
        assert_eq!(decode("%e4%b8%ad%"), "中%");
    }
}
