//! `yonder serve`, the web page (ADR 0040): the owner's agents (`hc ls`,
//! bots first, known by their `yonder.bot` label) and the conversation
//! with one, told here as for the phone (`herdc_transcript::feed`); a
//! message sent to it as the phone sends one (`hc send`, as Yonder, not
//! as a terminal), its turn stopped (`hc interrupt`). Beside it, what
//! waits for the owner, what they handed over and what goes off by itself
//! (ADR 0060, 0063), answered and judged there as on the phone.
//!
//! It listens only on this computer's own address or the tailnet's
//! (Tailscale's 100.64.0.0/10 and fd7a:115c:a1e0::/48), with no token:
//! whoever is on the tailnet is the owner. A request naming another host
//! (a page elsewhere whose name was pointed here) is refused, and so is a
//! change asked for from another page (its `Origin`).

use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use herdc_transcript::Harness;
use herdc_transcript::feed::{Asked, Cursor};
use serde_json::{Value, json};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::bot::{self, Kind};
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
/// What is over is shown for so many days, as on the phone.
const DAYS: i64 = 14;
/// Requests answered at once; more are told to come back.
const AT_ONCE: usize = 16;

pub struct Web {
    pub hc: PathBuf,
    /// Yonder's home: its bots.
    pub home: PathBuf,
    pub stop: &'static AtomicBool,
}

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
    let (web, busy) = (Arc::new(web), Arc::new(AtomicUsize::new(0)));
    while !web.stop.load(Ordering::Relaxed) {
        let req = match server.recv_timeout(Duration::from_millis(500)) {
            Ok(Some(req)) => req,
            Ok(None) => continue,
            Err(_) => break,
        };
        if busy.fetch_add(1, Ordering::SeqCst) >= AT_ONCE {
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
    let answer = match (req.method(), path.as_str()) {
        (Method::Get, "/") => Response::from_string(PAGE).with_header(header("Content-Type", "text/html; charset=utf-8")).with_header(header("Cache-Control", "no-store")),
        (Method::Get, "/api/agents") => answer(agents(web)),
        (Method::Get, "/api/feed") => match feed(web, &q) {
            Ok(text) => Response::from_string(text).with_header(header("Content-Type", "application/x-ndjson")).with_header(header("Cache-Control", "no-store")),
            Err(e) => json_of(502, &json!({"error": e})),
        },
        (Method::Get, "/api/matters") => answer(matters(web)),
        (Method::Get, "/api/picture") => match picture(web, q.get("id").map_or("", String::as_str)) {
            Some((mime, bytes)) => Response::from_data(bytes).with_header(header("Content-Type", mime)).with_header(header("X-Content-Type-Options", "nosniff")).with_header(header("Cache-Control", "no-store")),
            None => plain(404, "no picture"),
        },
        (Method::Get, "/api/job") => answer(job(web, q.get("id").map_or("", String::as_str))),
        (Method::Post, "/api/send" | "/api/stop" | "/api/do") => {
            let origin = header_of(&req, "Origin").map(str::to_owned);
            let typed = header_of(&req, "Content-Type").is_some_and(|t| t.starts_with("application/json"));
            if origin.is_some_and(|o| o != format!("http://{host}")) || !typed {
                json_of(403, &json!({"error": "not from this page"}))
            } else {
                let mut body = String::new();
                match req.as_reader().take(BODY_MOST as u64 + 1).read_to_string(&mut body) {
                    Ok(n) if n <= BODY_MOST && path == "/api/do" => decide(web, &body),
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

/// The live terminals an agent runs in, bots first.
fn agents(web: &Web) -> Result<Value, String> {
    let hc = hc(web);
    let mut bots: HashMap<String, String> = HashMap::new();
    for b in bot::list_in(&web.home, Kind::Bot).map_err(|e| e.to_string())? {
        for holder in hc.holders(&Kind::Bot.label(&b.name), None).unwrap_or_default() {
            bots.insert(holder.address, b.name.clone());
        }
    }
    let mut agents: Vec<Value> = hc
        .terminals()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|t| t["state"].as_str().is_none_or(|s| s == "live"))
        .filter_map(|t| {
            let harness = t["agent"].as_str().and_then(Harness::of)?;
            let address = t["address"].as_str()?.to_owned();
            let bot = bots.get(&address);
            Some(json!({"address": address, "harness": harness.name(), "status": t["status"], "where": t["where"], "turn": t["turn"], "bot": bot, "name": t["name"], "template": t["template"], "parent": t["parent"], "cwd": t["cwd"]}))
        })
        .collect();
    agents.sort_by_key(|a| (a["bot"].is_null(), a["bot"].as_str().unwrap_or_default().to_owned(), a["where"].as_str().unwrap_or_default().to_owned()));
    Ok(json!({"agents": agents}))
}

/// `yonder feed`'s answer for terminal `t`, what it runs and where read
/// from its record (`hc get`).
fn feed(web: &Web, q: &HashMap<String, String>) -> Result<String, String> {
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
        call: q.get("call").filter(|c| !c.is_empty()).cloned(),
        last: q.get("last").is_some_and(|l| l == "1"),
    };
    let outs = crate::feed::answer(&hc, web.stop, &asked);
    Ok(outs.iter().map(|o| serde_json::to_string(o).unwrap_or_default() + "\n").collect())
}

fn matters(web: &Web) -> Result<Value, StoreError> {
    let now = when::now();
    Store::open(&web.home)?.followed(now - DAYS * 86_400, now)
}

/// One job, with all that happened to it.
fn job(web: &Web, id: &str) -> Result<Value, StoreError> {
    let store = Store::open(&web.home)?;
    Ok(json!({"job": store.job(id, when::now())?, "log": store.job_log(id)?}))
}

/// The picture handed in with a job; no other file is shown.
fn picture(web: &Web, id: &str) -> Option<(&'static str, Vec<u8>)> {
    let file = Store::open(&web.home).ok()?.job(id, when::now()).ok()?.file?;
    let mime = match file.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => return None,
    };
    let mut bytes = Vec::new();
    std::fs::File::open(file).ok()?.take(PICTURE_MOST + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= PICTURE_MOST).then_some((mime, bytes))
}

/// What the owner says of an ask or a job: `{"what", "id", "text"}`.
fn decide(web: &Web, body: &str) -> Answer {
    let Ok(v) = serde_json::from_str::<Value>(body) else { return json_of(400, &json!({"error": "not JSON"})) };
    let of = |k: &str| v[k].as_str().unwrap_or_default();
    let (id, text, now) = (of("id"), of("text"), when::now());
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
