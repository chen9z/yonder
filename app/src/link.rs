//! The computers this phone reaches, and the line to each: SSH over the
//! LAN or Tailscale, then herdr-core's own pipe. The password is kept on the
//! phone, sealed; a computer that has the phone's key (put there by hand,
//! Settings shows it) is signed in to with that.
//!
//! On a Mac the app runs on the computer itself: "This Mac" is reached
//! without SSH, through `hc connect` started here (`herdc_ssh::local`);
//! no key, host key or password is read or kept for it.

use herdc_engine::{Connector, Engine, Options, View};
use herdc_ssh::{Credential, Pipe, Remote, Session, Target};
use nsh_core::storage::Storage;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::vault;
use std::sync::{Arc, OnceLock};

const COMPUTERS: &str = "computers";
const OPEN: &str = "open";
const IDENTITY: &str = "phone.identity";
const PHONE_KEY: &str = "phone.key";
const PHONE_PUB: &str = "phone.pub";
/// What a computer showed last: `seen.<id>`.
const SEEN: &str = "seen.";
/// A view kept is at most so big (the storage holds 5 MiB in all): a
/// bigger one is kept without the terminals' records.
const SEEN_MOST: usize = 256 * 1024;

/// How the phone's key is kept, said for a diagnosis.
pub fn key_kept() -> &'static str {
    stored_key().map_or("none yet", |(kept, _)| vault::how(&kept))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Computer {
    /// What to call it (default: the host).
    pub name: String,
    /// A LAN name or address, or a Tailscale name.
    pub host: String,
    pub port: u16,
    pub user: String,
    /// The host key trusted the first time (`SHA256:...`).
    pub fingerprint: Option<String>,
    /// Sealed; None: the computer has the phone's key.
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "sealed", deserialize_with = "opened")]
    pub password: Option<String>,
    #[serde(default)]
    pub windows: bool,
    /// An `HC_SESSION` other than the default (tests).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The computer the app runs on (a Mac's own): no SSH, `hc connect`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

/// The id of [`Computer::this_mac`].
pub const THIS_MAC: &str = "this-mac";

fn sealed<S: serde::Serializer>(words: &Option<String>, to: S) -> Result<S::Ok, S::Error> {
    words.as_deref().map(vault::seal).transpose().map_err(serde::ser::Error::custom)?.serialize(to)
}

/// What can't be opened here (sealed on another phone) is gone: the
/// password is asked again.
fn opened<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(from)?.and_then(|kept| vault::open(&kept)))
}

impl Computer {
    /// The Mac the app runs on.
    pub fn this_mac() -> Computer {
        Computer { name: t!("This Mac").into(), host: String::new(), port: 0, user: String::new(), fingerprint: None, password: None, windows: false, session: None, local: true }
    }

    /// Where it is, as said while it is reached: its host, or "This Mac".
    pub fn place(&self) -> String {
        if self.local { t!("This Mac").into() } else { self.host.clone() }
    }

    /// `user@host:port`, and `/session` for a session other than the
    /// default; [`THIS_MAC`] for the Mac the app runs on.
    pub fn id(&self) -> String {
        if self.local {
            return THIS_MAC.into();
        }
        let session = self.session.as_ref().map(|s| format!("/{s}")).unwrap_or_default();
        format!("{}@{}:{}{session}", self.user, self.host, self.port)
    }

    pub fn target(&self) -> Target {
        Target { host: self.host.clone(), port: self.port, user: self.user.clone() }
    }

    pub fn pipe(&self) -> Pipe {
        let remote = if self.windows { Remote::Windows } else { Remote::Unix };
        Pipe::Core { remote, session: self.session.clone() }
    }

    fn credential(&self, key: &str) -> Credential {
        match &self.password {
            Some(p) => Credential::Password(p.clone()),
            None => Credential::Key { openssh: key.to_owned(), passphrase: None },
        }
    }
}

pub(crate) fn host_label(host: &str) -> Option<&str> {
    let host = host.trim();
    let target = host.rsplit('@').next().unwrap_or(host);
    let bare = target.trim_matches(['[', ']']).split('%').next().unwrap_or(target);
    (!host.is_empty() && bare.parse::<std::net::IpAddr>().is_err() && target.parse::<std::net::SocketAddr>().is_err()).then_some(host)
}

/// The computers listed to open: on a Mac, "This Mac" first, kept or not.
pub fn listed() -> Vec<Computer> {
    let mut all = computers();
    if crate::desktop() && !all.iter().any(|c| c.local) {
        all.insert(0, Computer::this_mac());
    }
    all
}

pub fn computers() -> Vec<Computer> {
    let mut all: Vec<Computer> = Storage::get_item(COMPUTERS).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    // Old versions used the literal address (optionally with a session suffix).
    for computer in &mut all {
        // In the app's language now.
        if computer.local {
            computer.name = t!("This Mac").into();
            continue;
        }
        let automatic = computer.session.as_ref().map_or_else(|| computer.host.clone(), |s| format!("{} · {s}", computer.host));
        if computer.name == automatic && host_label(&computer.host).is_none() {
            let cached = seen(&computer.id()).and_then(|s| s.view.machines.into_iter().find(|m| m.name.is_none())?.host);
            let name = cached.as_deref().and_then(host_label).unwrap_or(t!("Computer"));
            computer.name = computer.session.as_ref().map_or_else(|| name.to_owned(), |s| format!("{name} · {s}"));
        }
    }
    all
}

/// Keeps `computer` first (the one opened last), replacing its old entry.
pub fn remember(computer: &Computer) -> Result<(), String> {
    let mut all = computers();
    all.retain(|c| c.id() != computer.id());
    all.insert(0, computer.clone());
    keep(&all)
}

/// The computer the app was on when it stopped, to open again (none once
/// the person left it).
pub fn reopen() -> Option<Computer> {
    let id = Storage::get_item(OPEN)?;
    computers().into_iter().find(|c| c.id() == id)
}

pub fn set_open(id: Option<&str>) {
    match id {
        Some(id) => drop(Storage::set_item(OPEN, id)),
        None => Storage::remove_item(OPEN),
    }
}

/// Forgets computer `id` and what it showed; false: it couldn't be kept
/// so (said), nothing changed.
pub fn forget(id: &str) -> bool {
    let mut all = computers();
    all.retain(|c| c.id() != id);
    if let Err(error) = keep(&all) {
        storage_error(error);
        return false;
    }
    Storage::remove_item(&format!("{SEEN}{id}"));
    if let Some(dir) = views_folder() {
        forget_view_in(&dir, id);
    }
    true
}

fn forget_view_in(dir: &std::path::Path, id: &str) {
    let _ = std::fs::remove_file(dir.join(view_name(id)));
}

/// The folder the engines keep this phone's own choices in (off a phone,
/// none: each test starts with the layout's own).
fn views_folder() -> Option<std::path::PathBuf> {
    crate::app_folder("files/views")
}

/// Where computer `id`'s engine keeps this phone's own choices, as the
/// desktop keeps `view.json`: the tab each space shows, focus, zoom, tabs
/// put away and what was seen. Named by the id's bytes (it has `@`, `:`, `/`).
pub fn view_file(id: &str) -> Option<std::path::PathBuf> {
    Some(views_folder()?.join(view_name(id)))
}

fn view_name(id: &str) -> String {
    let name: String = id.bytes().map(|b| format!("{b:02x}")).collect();
    format!("{name}.json")
}

/// Whether `now` is the computer `previous` was, saved again: its key,
/// user and session the same.
pub fn same(previous: &Computer, now: &Computer) -> bool {
    previous.fingerprint.is_some() && previous.fingerprint == now.fingerprint && previous.user == now.user && previous.session == now.session
}

/// A computer saved again under another id: its choices go with it when
/// it is the same one (its key, user and session), else they go.
pub fn carry_view(previous: &Computer, now: &Computer) {
    if let Some(dir) = views_folder() {
        carry_view_in(&dir, previous, now);
    }
}

fn carry_view_in(dir: &std::path::Path, previous: &Computer, now: &Computer) {
    let (from, to) = (previous.id(), now.id());
    let (old, new) = (dir.join(view_name(&from)), dir.join(view_name(&to)));
    if from == to || !old.exists() {
        return;
    }
    if same(previous, now) && !new.exists() {
        let _ = std::fs::rename(&old, &new);
    } else {
        let _ = std::fs::remove_file(&old);
    }
}

/// What a computer showed when it was last connected, and when (seconds
/// since 1970): drawn while it is reached again, and listed with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub at: u64,
    pub view: View,
    /// The terminals this phone started there: still the phone's, at its
    /// grid, once the app starts again.
    #[serde(default)]
    pub started: Vec<String>,
}

pub fn seen(id: &str) -> Option<Seen> {
    serde_json::from_str(&Storage::get_item(&format!("{SEEN}{id}"))?).ok()
}

/// Keeps what computer `id` shows now, and which terminals the phone started.
pub fn keep_seen(id: &str, view: &View, started: Vec<String>) {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut seen = Seen { at, view: view.clone(), started };
    let mut kept = serde_json::to_string(&seen).unwrap_or_default();
    if kept.len() > SEEN_MOST {
        seen.view.terminals.clear();
        kept = serde_json::to_string(&seen).unwrap_or_default();
    }
    if let Err(full) = Storage::set_item(format!("{SEEN}{id}"), kept) {
        log::warn!("{full}");
    }
}

fn keep(all: &[Computer]) -> Result<(), String> {
    // Serialize completely before replacing the saved list. Encryption errors
    // must neither erase the list nor write a plaintext fallback.
    let json = serde_json::to_string(all).map_err(|e| e.to_string())?;
    Storage::set_item(COMPUTERS, json).map_err(|e| e.to_string())
}

fn stored_key() -> Option<(String, String)> {
    Storage::get_item(IDENTITY).and_then(|s| serde_json::from_str(&s).ok())
        .or_else(|| Storage::get_item(PHONE_KEY).zip(Storage::get_item(PHONE_PUB)))
}

/// This phone's own SSH key: (private OpenSSH, public line), made once and
/// kept sealed. One that can't be opened here (the app's data came from
/// another phone, or from before it was installed again) is replaced: the
/// computers then ask for the password once more.
pub fn phone_key() -> Result<(String, String), String> {
    static KEY: std::sync::Mutex<Option<(String, String)>> = std::sync::Mutex::new(None);
    let mut known = KEY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(key) = known.as_ref() { return Ok(key.clone()); }
    let key = match stored_key().and_then(|(private, public)| Some((vault::open(&private)?, public))) {
        Some(key) => key,
        None => herdc_ssh::generate_key("herdc").map_err(|e| e.to_string())?,
    };
    let sealed = vault::seal(&key.0)?;
    let json = serde_json::to_string(&(sealed, &key.1)).map_err(|e| e.to_string())?;
    Storage::set_item(IDENTITY, json).map_err(|e| e.to_string())?;
    Storage::remove_item(PHONE_KEY);
    Storage::remove_item(PHONE_PUB);
    *known = Some(key.clone());
    Ok(key)
}

/// Where the engine, viewers and SSH live: a runtime of their own, there
/// whenever a page asks (NSH enters its runtime only in tasks).
pub fn runtime() -> tokio::runtime::Handle {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("herdc").enable_all().build().expect("a runtime")
    });
    runtime.handle().clone()
}

/// Why a computer kept without its key's fingerprint isn't dialed.
const NOT_TRUSTED: &str = "This computer's key was never trusted. Edit the connection to check it.";

/// Logs in with what the phone keeps for `computer`: only to the key the
/// person trusted when adding it (one never trusted is no computer's).
async fn login(computer: &Computer, key: &str) -> Result<Session, String> {
    let Some(trusted) = computer.fingerprint.as_deref() else { return Err(NOT_TRUSTED.to_owned()) };
    let greeted = herdc_ssh::greet(&computer.target(), Some(trusted)).await.map_err(|e| e.to_string())?;
    greeted.login(&computer.user, &computer.credential(key)).await.map_err(|e| e.to_string())
}

/// The password a line logs in with: typed again once it was refused.
pub type Password = Arc<std::sync::Mutex<Option<String>>>;

/// How long the core is given to answer on an SSH session.
const CORE_WITHIN: std::time::Duration = std::time::Duration::from_secs(15);

/// Dials `computer`'s core, logging in again only once the SSH session is
/// gone. `first`: a session the person just logged in with. A password
/// refused is not tried again (the computer would count each try against
/// the account) until another is put in `password`.
pub fn connector(computer: Computer, key: String, first: Option<Session>, password: Password) -> Connector {
    let held = Arc::new(tokio::sync::Mutex::new((first, None::<String>)));
    Arc::new(move || {
        let (held, mut computer, key, password) = (held.clone(), computer.clone(), key.clone(), password.clone());
        Box::pin(async move {
            let mut held = held.lock().await;
            let (held, refused) = &mut *held;
            if held.as_ref().is_none_or(Session::is_closed) {
                computer.password = password.lock().unwrap().clone();
                let wrong = herdc_ssh::Error::WrongPassword.to_string();
                if computer.password.is_some() && *refused == computer.password {
                    return Err(wrong);
                }
                let session = login(&computer, &key).await;
                if session.as_ref().err() == Some(&wrong) {
                    refused.clone_from(&computer.password);
                }
                *held = Some(session?);
            }
            let session = held.as_ref().expect("a session");
            // A session the network dropped without a word looks open:
            // given up on after a while, and logged in afresh next time.
            let core = match tokio::time::timeout(CORE_WITHIN, session.connect_core(&computer.pipe())).await {
                Ok(core) => core.map_err(|e| e.to_string()),
                Err(_) => {
                    *held = None;
                    return Err("The computer didn't answer in time".to_owned());
                }
            };
            if core.is_err() && held.as_ref().is_some_and(Session::is_closed) {
                *held = None;
            }
            core
        })
    })
}

/// Dials this Mac's own core: `hc connect` started here, found where the
/// login shell (`$SHELL -lic`) finds it, else in the usual places
/// (`herdc_ssh::local`). Found once, it is used while it is there.
/// Called again after each loss, with the engine's backoff.
#[cfg(not(target_os = "android"))]
pub fn local_connector() -> Connector {
    let found = Arc::new(std::sync::Mutex::new(None::<std::path::PathBuf>));
    Arc::new(move || {
        let found = found.clone();
        Box::pin(async move {
            use herdc_ssh::local;
            let known = found.lock().unwrap().clone().filter(|hc| local::runnable(hc));
            let hc = match known {
                Some(hc) => hc,
                None => {
                    let (shell, places) = where_hc_is_looked_for();
                    let hc = local::find_hc(&shell, &places).await.ok_or_else(|| herdc_ssh::HC_MISSING.to_owned())?;
                    *found.lock().unwrap() = Some(hc.clone());
                    hc
                }
            };
            match tokio::time::timeout(CORE_WITHIN, local::connect(&hc)).await {
                Ok(core) => core.map_err(|e| e.to_string()),
                Err(_) => Err("herdr-core didn't answer in time".to_owned()),
            }
        })
    })
}

/// The login shell asked where hc is, and the places looked in after it.
#[cfg(not(target_os = "android"))]
fn where_hc_is_looked_for() -> (std::path::PathBuf, Vec<std::path::PathBuf>) {
    #[cfg(feature = "test-vault")]
    if let Some(kept) = LOOK_FOR_HC.lock().unwrap().clone() {
        return kept;
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let shell = herdc_ssh::local::login_shell(std::env::var_os("SHELL").as_deref());
    (shell, herdc_ssh::local::usual_places(home.as_deref()))
}

/// The headless tests' shell and places for hc (never the person's).
#[cfg(feature = "test-vault")]
pub static LOOK_FOR_HC: std::sync::Mutex<Option<(std::path::PathBuf, Vec<std::path::PathBuf>)>> = std::sync::Mutex::new(None);

/// Whether `computer`'s SSH port takes a connection now.
pub async fn reachable(computer: &Computer) -> bool {
    let dial = tokio::net::TcpStream::connect((computer.host.as_str(), computer.port));
    matches!(tokio::time::timeout(std::time::Duration::from_secs(1), dial).await, Ok(Ok(_)))
}

/// The display facts new terminals start with (herdr-core `Display`).
pub fn display(palette: &herdc_term::Palette, cell: (f32, f32)) -> Value {
    json!({
        "fg": palette.foreground.hex(),
        "bg": palette.background.hex(),
        "cursor": palette.cursor.hex(),
        "cell": [cell.0.round() as u32, cell.1.round() as u32],
    })
}

/// Starts the engine for `computer` on the app's runtime.
/// `size`: the grid new terminals start at until a pane says its own.
pub fn open(computer: &Computer, first: Option<Session>, display: Value, size: (u16, u16), password: Password) -> Result<Engine, String> {
    let _entered = runtime().enter();
    let store = view_file(&computer.id());
    let options = Options { store, size: Some(size), display };
    // This Mac: no SSH, so no key is read or made.
    #[cfg(not(target_os = "android"))]
    if computer.local {
        return Ok(Engine::start(local_connector(), options));
    }
    let (key, _) = phone_key()?;
    Ok(Engine::start(connector(computer.clone(), key, first, password), options))
}

#[cfg(test)]
mod tests {
    use super::Lost;

    #[test]
    fn each_computer_has_a_view_file_of_its_own() {
        assert_eq!(super::view_name("me@h:22"), "6d6540683a3232.json");
        assert_ne!(super::view_name("me@h:22/a"), super::view_name("me@h:22/b"));
    }

    #[test]
    fn a_computer_whose_key_was_never_trusted_is_not_dialed() {
        // Port 9 of a documentation address: it would hang, were it dialed.
        let pc = super::Computer { name: "pc".into(), host: "192.0.2.1".into(), port: 9, user: "me".into(), fingerprint: None, password: None, windows: false, session: None, local: false };
        let got = super::runtime().block_on(super::login(&pc, ""));
        assert_eq!(got.err().as_deref(), Some(super::NOT_TRUSTED));
    }

    #[test]
    fn a_computer_s_choices_go_with_it_or_go() {
        let dir = std::env::temp_dir().join(format!("yonder-views-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pc = super::Computer { name: "pc".into(), host: "10.0.0.2".into(), port: 22, user: "me".into(), fingerprint: Some("SHA256:a".into()), password: None, windows: false, session: None, local: false };
        let file = |c: &super::Computer| dir.join(super::view_name(&c.id()));
        let kept = |c: &super::Computer| std::fs::write(file(c), "{}").unwrap();
        // Reached at another address, the same computer: its choices move.
        kept(&pc);
        let moved = super::Computer { host: "pc.local".into(), ..pc.clone() };
        assert_ne!(pc.id(), moved.id());
        super::carry_view_in(&dir, &pc, &moved);
        assert!(!file(&pc).exists() && file(&moved).exists());
        // Another computer there (another key), or another user: they go.
        let other = super::Computer { host: "10.0.0.3".into(), fingerprint: Some("SHA256:b".into()), ..moved.clone() };
        super::carry_view_in(&dir, &moved, &other);
        assert!(!file(&moved).exists() && !file(&other).exists());
        kept(&pc);
        let them = super::Computer { user: "you".into(), ..pc.clone() };
        super::carry_view_in(&dir, &pc, &them);
        assert!(!file(&pc).exists() && !file(&them).exists());
        // Forgotten, its file goes, and no other's.
        kept(&pc);
        kept(&moved);
        super::forget_view_in(&dir, &pc.id());
        assert!(!file(&pc).exists() && file(&moved).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn why_a_line_went() {
        assert_eq!(Lost::of("cannot reach 10.0.0.2: Network is unreachable (os error 101)"), Lost::NoNetwork);
        assert_eq!(Lost::of("cannot reach 10.0.0.2: Connection refused (os error 61)"), Lost::Refused);
        assert!(Lost::of("lost the connection to the core").network());
        let login = Lost::of("the computer refused the login (it accepts: publickey)");
        assert!(!login.network());
        assert_eq!(login.said("pc"), "The computer refused the login (it accepts: publickey)");
        assert_eq!(Lost::of(herdc_ssh::HC_MISSING), Lost::NoHc);
        assert!(!Lost::NoHc.network());
    }
}

/// Keeps `computer` as it is now, where it is in the list.
pub fn update(computer: &Computer) -> Result<(), String> {
    replace(&computer.id(), computer)
}

pub fn replace(previous: &str, computer: &Computer) -> Result<(), String> {
    let mut all = computers();
    let id = computer.id();
    if previous != id && all.iter().any(|c| c.id() == id) {
        return Err(t!("This connection is already saved.").into());
    }
    let entry = all.iter_mut().find(|c| c.id() == previous).ok_or(t!("Connection not found."))?;
    let was = std::mem::replace(entry, computer.clone());
    keep(&all)?;
    carry_view(&was, computer);
    // What it showed last goes with it too, the same computer; else it goes.
    if previous != id {
        let old = format!("{SEEN}{previous}");
        if let Some(seen) = Storage::get_item(&old).filter(|_| same(&was, computer)) {
            let _ = Storage::set_item(format!("{SEEN}{id}"), seen);
        }
        Storage::remove_item(&old);
    }
    Ok(())
}


/// Why the line is down.
#[derive(Clone, Debug, PartialEq)]
pub enum Lost {
    NoNetwork,
    Refused,
    Silent,
    Unknown,
    Unreachable,
    Dropped,
    WrongPassword,
    /// This Mac has no hc to start.
    NoHc,
    /// Not the network: the login, the key, Herdr itself.
    Other(String),
}

impl Lost {
    pub fn of(error: &str) -> Lost {
        if let Some(io) = error.strip_prefix("cannot reach ").and_then(|e| e.split_once(": ")).map(|(_, io)| io.to_ascii_lowercase()) {
            return if io.contains("unreachable") || io.contains("no route") {
                Lost::NoNetwork
            } else if io.contains("refused") {
                Lost::Refused
            } else if io.contains("timed out") {
                Lost::Silent
            } else if io.contains("lookup") || io.contains("resolve") || io.contains("not known") {
                Lost::Unknown
            } else {
                Lost::Unreachable
            };
        }
        if error == herdc_ssh::Error::WrongPassword.to_string() { return Lost::WrongPassword; }
        if error == herdc_ssh::HC_MISSING { return Lost::NoHc; }
        if error == "lost the connection to the core" || error.contains("no reply from the core") {
            return Lost::Dropped;
        }
        Lost::Other(error.to_owned())
    }

    /// Whether it is the network (then the computer is looked for until it
    /// answers again).
    pub fn network(&self) -> bool {
        !matches!(self, Lost::Other(_) | Lost::WrongPassword | Lost::NoHc)
    }

    /// As the person reads it, when nothing tries again (adding a computer).
    pub fn why(&self, host: &str) -> String {
        match self {
            Lost::NoNetwork => t!("No network.").to_owned(),
            Lost::Refused => t!("{} isn't taking SSH connections.", host),
            Lost::Silent => t!("{} doesn't answer.", host),
            Lost::Unknown => t!("Can't find {} on this network.", host),
            Lost::Unreachable => t!("Can't reach {}.", host),
            _ => crate::i18n::tr_string(&self.said(host)),
        }
    }

    /// As the person reads it.
    pub fn said(&self, host: &str) -> String {
        match self {
            Lost::NoNetwork => t!("No network. Reconnecting when it's back…").to_owned(),
            Lost::Refused => t!("{} isn't taking SSH connections. Trying again…", host),
            Lost::Silent => t!("{} doesn't answer. Trying again…", host),
            Lost::Unknown => t!("Can't find {} on this network. Trying again…", host),
            Lost::Unreachable => t!("Can't reach {}. Trying again…", host),
            Lost::Dropped => t!("Connection lost. Reconnecting…").to_owned(),
            Lost::WrongPassword => t!("{} didn't take the password kept for it.", host),
            Lost::NoHc => t!("hc isn't on this Mac. Install Herdr (hc on your PATH or in ~/.local/bin); Yonder connects once it's there.").to_owned(),
            Lost::Other(error) => {
                let mut chars = error.chars();
                chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
            }
        }
    }
}


/// Surface persistence failures instead of silently losing credentials.
pub fn storage_error(error: String) {
    nsh_core::prelude::spawn(async move {
        crate::ui::confirm("Cannot save credentials", &error, "OK").await;
    });
}
