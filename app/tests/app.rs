//! The app as a person uses it, headless: adding a computer (a test one:
//! SSH here, an isolated herdr-core behind it, never the user's), then
//! working in it.

use herdc_testkit::computer::{self, Options};
use herdc_testkit::Session;
use nsh_core::prelude::{point, px, size};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{DialogAnswer, Headless, MemoryStorage};
use std::time::Duration;

const SLOW: Duration = Duration::from_secs(30);

fn hc_terminals(session: &Session) -> Vec<serde_json::Value> {
    let out = session.hc(&["--json", "ls"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    v.as_array().or(v["terminals"].as_array()).cloned().unwrap_or_default()
}

/// Waits for the tab strip to show tab `n` (the bar under it says only
/// where the space is, then).
fn shows_tab(app: &mut Headless, n: usize) {
    let tab = format!("role:tab[{n}]");
    app.wait_until(&format!("tab {n} shown"), SLOW, |screen| screen.selected(&tab) == Ok(true)).unwrap();
}

/// Picks choice `id` from the app's sheet of choices, once it shows.
fn pick(app: &mut Headless, id: &str) {
    let row = format!("id:pick-{id}");
    app.wait_for_within(&row, SLOW).unwrap();
    app.press(&row).unwrap();
}

/// Answers the next dialog by pressing `button`, checking it says `says`.
fn answer(app: &mut Headless, button: &'static str, says: &'static str) {
    app.on_dialog(move |d| {
        let all = format!("{:?} {:?} {:?}", d.title, d.message, d.buttons);
        assert!(all.contains(says), "a dialog saying {says:?}: {all}");
        DialogAnswer::Press(button.to_owned())
    });
}

/// `secs` as a conversation dates what was said before yesterday:
/// month/day hour:minute, in the local zone.
#[cfg(unix)]
fn local_time(secs: i64) -> String {
    let at = secs as libc::time_t;
    // SAFETY: `localtime_r` writes only into `tm`, which outlives the call.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    assert!(!unsafe { libc::localtime_r(&at, &mut tm) }.is_null());
    format!("{}/{} {:02}:{:02}", tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

/// The computers kept hold `password` sealed: not the words, and opened,
/// the words.
fn kept_sealed(storage: &MemoryStorage, password: &str) {
    let stored = storage.entries();
    assert!(!format!("{stored:?}").contains(password), "{stored:?}");
    let raw = stored.iter().find(|(k, _)| k.as_str() == "computers").map(|(_, v)| v.clone()).unwrap_or_default();
    let computers: Vec<serde_json::Value> = serde_json::from_str(&raw).unwrap();
    let kept = computers.iter().filter_map(|c| c["password"].as_str()).collect::<Vec<_>>();
    assert!(kept.iter().any(|k| herdc_app::opened_for_tests(k).as_deref() == Some(password)), "{kept:?}");
}

#[test]
fn adds_a_computer_then_works_there() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = Session::new();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();

    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    let storage = MemoryStorage::new(Vec::<(String, String)>::new());
    config.storage = Some(storage.clone());
    // The links the app opens, recorded rather than opened.
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    {
        let opened = opened.clone();
        config.host.handle_open_url(move |request| {
            opened.lock().unwrap().push(request.url().to_owned());
            request.handled();
        });
    }
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:Connect").unwrap();

    // The way in: the host key is shown to compare, then the password goes.
    app.type_text("id:display name", "Studio").unwrap();
    app.type_text("id:computer", "127.0.0.1").unwrap();
    app.type_text("id:user", "me").unwrap();
    app.clear("id:port").unwrap();
    app.type_text("id:port", &served.port.to_string()).unwrap();
    app.type_text("id:password", "open sesame").unwrap();
    let fingerprint = Box::leak(served.fingerprint.clone().into_boxed_str());
    answer(&mut app, "Trust", fingerprint);
    app.press("text:Connect").unwrap();
    app.wait_for_within("label:Spaces", SLOW).unwrap();
    app.press("label:Spaces").unwrap();
    app.wait_for_within("text:No spaces yet", SLOW).unwrap();
    // Nothing is left on the computer: the password is kept, sealed.
    assert!(!session.path(".ssh/authorized_keys").exists(), "a key was left");
    kept_sealed(&storage, "open sesame");

    // A space starts a terminal on the computer.
    app.press("role:button[New space]").unwrap();
    app.wait_for_within("label:More", SLOW).unwrap();
    app.wait_until("a terminal on the computer", SLOW, |_| !hc_terminals(&session).is_empty()).unwrap();
    // It starts at the phone's grid, not the core's 200x120.
    let first = hc_terminals(&session)[0]["address"].as_str().unwrap().to_owned();
    let record: serde_json::Value = serde_json::from_slice(&session.hc(&["--json", "get", &first]).stdout).unwrap();
    let record = record.get("terminal").cloned().unwrap_or(record);
    assert!(record["cols"].as_u64().is_some_and(|c| c < 100), "{record:#}");

    // Typing reaches its shell.
    app.wait_for_within("id:terminal-input", SLOW).unwrap();
    app.type_text("id:terminal-input", "touch typed-on-the-phone\n").unwrap();
    if let Err(e) = app.wait_until("the typed command's file", SLOW, |_| session.path("typed-on-the-phone").exists()) {
        let t = hc_terminals(&session)[0]["address"].as_str().unwrap_or_default().to_owned();
        let screen = session.hc(&["read", &t]);
        panic!("{e}\nits screen:\n{}{}", String::from_utf8_lossy(&screen.stdout), String::from_utf8_lossy(&screen.stderr));
    }

    // Enter on the bar executes the command without relying on the IME action.
    app.type_text("id:terminal-input", "touch entered-on-the-phone").unwrap();
    assert!(!session.path("entered-on-the-phone").exists());
    app.press("label:Enter").unwrap();
    app.wait_until("the command submitted with Enter", SLOW, |_| session.path("entered-on-the-phone").exists()).unwrap();

    // The key bar's Ctrl holds for the next key, with the keyboard still up.
    app.type_text("id:terminal-input", "sleep 100\n").unwrap();
    // (Headless runs don't play a scroll view's tap dismissing the keyboard:
    // that the bar needs `KeyboardTaps::Always` was found on a phone.)
    app.press("text:Ctrl").unwrap();
    app.type_text("id:terminal-input", "c").unwrap();
    app.wait_until("Ctrl-C to stop the sleep", SLOW, |_| {
        let t = hc_terminals(&session)[0]["address"].as_str().unwrap_or_default().to_owned();
        String::from_utf8_lossy(&session.hc(&["read", &t]).stdout).contains("^C")
    })
    .unwrap();

    // A hardware keyboard's Ctrl+C reaches the program too: the shell runs
    // what's typed next at once, not after the sleep.
    app.type_text("id:terminal-input", "sleep 201\n").unwrap();
    app.press_key("ctrl+c").unwrap();
    app.type_text("id:terminal-input", "echo after-$((40+2))\n").unwrap();
    app.wait_until("Ctrl+C from a hardware keyboard", SLOW, |_| {
        let t = hc_terminals(&session)[0]["address"].as_str().unwrap_or_default().to_owned();
        String::from_utf8_lossy(&session.hc(&["read", &t]).stdout).lines().any(|l| l.trim() == "after-42")
    })
    .unwrap();

    // A swipe down goes back through history, and let go it goes on.
    app.type_text("id:terminal-input", "seq 1 300\n").unwrap();
    app.wait_until("300 lines", SLOW, |_| {
        let t = hc_terminals(&session)[0]["address"].as_str().unwrap_or_default().to_owned();
        String::from_utf8_lossy(&session.hc(&["read", &t]).stdout).lines().any(|l| l.trim() == "300")
    })
    .unwrap();
    // 60 points are 3 lines; flung, it goes several times as far.
    app.drag("id:terminal", point(px(0.0), px(60.0))).unwrap();
    app.wait_until("a fling", SLOW, |s| {
        s.texts().iter().find_map(|t| t.strip_suffix(" lines back")?.parse::<u32>().ok()).is_some_and(|n| n >= 9)
    })
    .unwrap();
    app.press("label:Back to the latest output").unwrap();

    // Held, it pastes what the clipboard has.
    app.set_clipboard(Some("touch pasted-on-the-phone\n".to_owned()));
    app.long_press("id:terminal").unwrap();
    pick(&mut app, "paste");
    app.wait_until("the pasted command's file", SLOW, |_| session.path("pasted-on-the-phone").exists()).unwrap();

    // Or opens the text to select; Copy all copies it.
    app.long_press("id:terminal").unwrap();
    pick(&mut app, "select");
    app.wait_for_within("label:Copy all", SLOW).unwrap();
    app.press("label:Copy all").unwrap();
    let copied = app.screen().clipboard().map(str::to_owned).unwrap_or_default();
    assert!(copied.contains("sleep 100"), "copied: {copied:?}");

    // Held, it offers the links on screen, and opens one.
    app.type_text("id:terminal-input", "echo see https://example.com/pull/7.\n").unwrap();
    app.wait_until("the link on screen", SLOW, |_| {
        let t = hc_terminals(&session)[0]["address"].as_str().unwrap_or_default().to_owned();
        String::from_utf8_lossy(&session.hc(&["read", &t]).stdout).lines().any(|l| l.trim() == "see https://example.com/pull/7.")
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    app.long_press("id:terminal").unwrap();
    app.wait_for_within("label:Open example.com/pull/7", SLOW).unwrap();
    pick(&mut app, "link:0");
    app.wait_until("the link opened", SLOW, |_| opened.lock().unwrap().contains(&"https://example.com/pull/7".to_owned())).unwrap();

    // Or a message written whole, sent as one paste and Enter.
    app.long_press("id:terminal").unwrap();
    pick(&mut app, "write");
    app.wait_for_within("id:compose", SLOW).unwrap();
    app.type_text("id:compose", "touch written-on-the-phone").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("the written command's file", SLOW, |_| session.path("written-on-the-phone").exists()).unwrap();

    // What a program copies (OSC 52) reaches the phone's clipboard.
    app.type_text("id:terminal-input", "printf '\\033]52;c;aGVsbG8=\\a'\n").unwrap();
    app.wait_until("the program's copy", SLOW, |screen| screen.clipboard() == Some("hello")).unwrap();

    // A swipe across goes between tabs: right to the one before, left to the next.
    // (`+` offers a terminal, the agents installed, a space or a worktree.)
    app.press("label:New").unwrap();
    pick(&mut app, "terminal");
    shows_tab(&mut app, 2);
    // The tabs are dots under the name, the shown one selected; a tap shows another.
    app.press("role:tab[1]").unwrap();
    shows_tab(&mut app, 1);
    app.press("role:tab[2]").unwrap();
    shows_tab(&mut app, 2);
    // Put away, a tab is counted after the dots, and comes back from there.
    app.long_press("role:tab[2]").unwrap();
    pick(&mut app, "settle");
    app.wait_for_within("label:1 put away", SLOW).unwrap();
    shows_tab(&mut app, 1);
    app.press("label:1 put away").unwrap();
    app.wait_for_within("label:2", SLOW).unwrap();
    app.press("label:2").unwrap();
    shows_tab(&mut app, 2);
    app.wait_for_within("role:tab[1]", SLOW).unwrap();
    app.drag("id:terminal", point(px(200.0), px(0.0))).unwrap();
    shows_tab(&mut app, 1);
    app.drag("id:terminal", point(px(-200.0), px(0.0))).unwrap();
    shows_tab(&mut app, 2);

    // Files shows the folder the shell is in.
    app.press("label:More").unwrap();
    app.press("label:Files").unwrap();
    app.wait_for_within("text:typed-on-the-phone", SLOW).unwrap();
    // A file opens in its language.
    std::fs::write(session.path("hello.rs"), "fn main() {\n    println!(\"hello from the phone\");\n}\n").unwrap();
    app.wait_for_within("text:hello.rs", SLOW).unwrap();
    app.press("text:hello.rs").unwrap();
    app.wait_until("the file's text", SLOW, |s| s.texts().concat().contains("hello from the phone")).unwrap();
    app.back().unwrap();
    // Markdown is shown as it reads, its source a press away.
    std::fs::write(session.path("notes.md"), "# Read me\n\nSome *words*.\n").unwrap();
    app.wait_for_within("text:notes.md", SLOW).unwrap();
    app.press("text:notes.md").unwrap();
    app.wait_until("the heading", SLOW, |s| s.texts().iter().any(|t| t.trim() == "Read me")).unwrap();
    assert!(!app.screen().texts().concat().contains("# Read me"), "{:?}", app.screen().texts());
    app.press("label:Show the source").unwrap();
    app.wait_until("the source", SLOW, |s| s.texts().concat().contains("# Read me")).unwrap();
    app.back().unwrap();
    app.back().unwrap();

    // Held, the terminal opens a file it names, from the shell's folder.
    app.type_text("id:terminal-input", "echo error at ./hello.rs:2:5\n").unwrap();
    app.wait_until("the path on screen", SLOW, |_| {
        hc_terminals(&session).iter().any(|t| {
            String::from_utf8_lossy(&session.hc(&["read", t["address"].as_str().unwrap_or_default()]).stdout).lines().any(|l| l.trim() == "error at ./hello.rs:2:5")
        })
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    app.long_press("id:terminal").unwrap();
    app.wait_for_within("label:Open hello.rs:2:5", SLOW).unwrap();
    pick(&mut app, "file:0");
    app.wait_until("the named file's text", SLOW, |s| s.texts().concat().contains("hello from the phone")).unwrap();
    app.back().unwrap();

    // Back home: the spaces, and no agents yet; a space opens again.
    app.press("label:Spaces and agents").unwrap();
    app.press("label:Agents").unwrap();
    app.wait_for_within("text:No agent status yet. Agents show up here when they report their status. Older versions and agents inside tmux may not.", SLOW).unwrap();
    // Or any terminal, found by its space's name: a tap shows it.
    app.press("label:Jump to a terminal").unwrap();
    app.type_text("id:search", "hom").unwrap();
    let first = hc_terminals(&session)[0]["address"].as_str().unwrap_or_default().to_owned();
    app.wait_for_within(&format!("id:jump-{first}"), SLOW).unwrap();
    app.type_text("id:search", "e nothing-is-called-this").unwrap();
    app.wait_for_within("text:No terminal is called that", SLOW).unwrap();
    app.back().unwrap();
    app.press("label:Spaces").unwrap();
    app.press("text:home").unwrap();
    app.wait_for_within("label:More", SLOW).unwrap();

    // Wide (a tablet, landscape): split right, then drag the seam left; the
    // panes share the tab anew, and the terminals are sized to them.
    app.set_viewport(size(px(1000.0), px(700.0))).unwrap();
    app.press("label:More").unwrap();
    app.press("label:Split right").unwrap();
    app.wait_for_within("label:Pane size", SLOW).unwrap();
    let new = hc_terminals(&session).last().unwrap()["address"].as_str().unwrap().to_owned();
    let cols = |app: &mut Headless, mark: &str| {
        app.type_text("id:terminal-input >> nth=1", &format!("echo {mark} $(stty size)\n")).unwrap();
        let seen = |_: &_| -> u32 {
            let read = String::from_utf8_lossy(&session.hc(&["read", &new]).stdout).into_owned();
            read.lines().rev().find_map(|l| l.trim().strip_prefix(&format!("{mark} "))?.split(' ').nth(1)?.parse().ok()).unwrap_or(0)
        };
        app.wait_until("the pane's width", SLOW, |s| seen(s) > 0).unwrap();
        seen(app.screen())
    };
    let before = cols(&mut app, "half");
    app.drag("label:Pane size", point(px(-200.0), px(0.0))).unwrap();
    let mut after = 0;
    for round in 0..20 {
        after = cols(&mut app, &format!("wider{round}"));
        if after > before {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(after > before + 10, "{before} columns, then {after}");
    app.set_viewport(size(px(400.0), px(800.0))).unwrap();

    // Settings copies what to tell when something goes wrong, without secrets.
    app.press("label:More").unwrap();
    app.press("label:Settings").unwrap();
    // The fit switch turns (said in the diagnostics), and back.
    app.press("role:switch").unwrap();
    app.press("label:Copy diagnostics").unwrap();
    let said = app.screen().clipboard().map(str::to_owned).unwrap_or_default();
    for part in ["Yonder 0.1.0", "computer: me@127.0.0.1:", "link: {\"state\":\"connected\"", "1 spaces · 2 tabs", "fit false"] {
        assert!(said.contains(part), "{part:?} not in {said}");
    }
    assert!(!said.contains("open sesame") && !said.contains("ssh-ed25519"), "{said}");
    app.press("role:switch").unwrap();
    app.back().unwrap();
    // Its note goes in a few seconds, though the page that said it has.
    app.wait_for_within("text:Copied", SLOW).unwrap();
    app.wait_until("the note gone", SLOW, |s| !s.texts().contains(&"Copied")).unwrap();
    // The key bar is the person's: Esc off, F5 on, and the terminal's bar so.
    app.press("label:More").unwrap();
    app.press("label:Settings").unwrap();
    app.press("text:Key bar").unwrap();
    app.press("label:Take Esc off").unwrap();
    app.press("label:Add F5").unwrap();
    // And one of their own, which types its words and Enter.
    app.type_text("id:own-key", "touch said-on-the-bar").unwrap();
    app.press("label:Add the key").unwrap();
    app.wait_for("label:touch said-on-the-bar, then Enter later").unwrap();
    app.back().unwrap();
    app.back().unwrap();
    app.type_text("id:terminal-input", "").unwrap();
    app.wait_for_within("text:F5", SLOW).unwrap();
    app.wait_for("label:Enter").unwrap();
    assert!(!app.screen().texts().contains(&"Esc"), "{:?}", app.screen().texts());
    app.press("label:touch said-on-the-bar, then Enter").unwrap();
    app.wait_until("the own key's command", SLOW, |_| session.path("said-on-the-bar").exists()).unwrap();

    // What it shows is kept, to draw first next time.
    assert!(storage.entries().iter().any(|(k, _)| k.starts_with("seen.me@127.0.0.1")), "nothing seen kept");

    // Add a machine: the computer's ssh config hosts, and a target it can't reach said so.
    std::fs::create_dir_all(session.path(".ssh")).unwrap();
    std::fs::write(session.path(".ssh/config"), "Host vps\n  HostName 10.0.0.7\n  User can\n").unwrap();
    app.press("label:Spaces and agents").unwrap();
    // What home's menu had is in Settings: the sort of the agents too.
    app.press("label:Settings").unwrap();
    app.wait_for_within("text:Priority", SLOW).unwrap();
    app.press("text:Sort agents").unwrap();
    pick(&mut app, "grouped");
    app.wait_for_within("text:Grouped by space", SLOW).unwrap();
    app.press("text:Sort agents").unwrap();
    pick(&mut app, "priority");
    // Light or dark, chosen over the phone's, and kept.
    app.press("text:Appearance").unwrap();
    pick(&mut app, "dark");
    app.wait_for_within("text:Dark", SLOW).unwrap();
    app.wait_until("kept", SLOW, |_| storage.entries().iter().any(|(k, v)| k == "prefs" && v.contains(r#""look":"Dark""#))).unwrap();
    app.press("text:Appearance").unwrap();
    pick(&mut app, "system");
    app.wait_until("the phone's again", SLOW, |s| s.count("text:Dark") == Ok(0)).unwrap();
    app.press("label:Add a machine…").unwrap();
    app.wait_for_within("text:can@10.0.0.7", SLOW).unwrap();
    app.type_text("id:machine-target", "nobody@127.0.0.1:1").unwrap();
    app.press("label:Add the machine typed").unwrap();
    app.wait_until("why it wasn't added", SLOW, |screen| screen.texts().iter().any(|t| t.contains("Couldn't add") || t.contains("unreachable") || t.contains("refused"))).unwrap();
    app.back().unwrap();
}

#[test]
fn opens_again_on_the_computer_it_was_on_in_its_language() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = Session::new();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let computer = serde_json::json!({
        "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
        "fingerprint": served.fingerprint, "password": "open sesame",
    });
    let id = format!("me@127.0.0.1:{}", served.port);
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        ("open".to_owned(), id),
        ("prefs".to_owned(), r#"{"language":"Chinese"}"#.to_owned()),
    ]));
    let mut app = Headless::start(config).unwrap();

    // Straight into the computer, in Chinese.
    app.wait_for_within("label:空间", SLOW).unwrap();
    app.press("label:空间").unwrap();
    app.wait_for_within("text:还没有空间", SLOW).unwrap();
    // Its menu: leaving goes back to the computers, and stays there.
    app.press("label:设置").unwrap();
    app.press("label:断开这台电脑").unwrap();
    app.wait_for_within("text:电脑", SLOW).unwrap();
}

#[test]
fn a_password_refused_is_asked_for_again_not_tried_again() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = Session::new();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    // The computer's password changed since it was kept.
    let computer = serde_json::json!({
        "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
        "fingerprint": served.fingerprint, "password": "the old one",
    });
    let id = format!("me@127.0.0.1:{}", served.port);
    let storage = MemoryStorage::new(vec![("computers".to_owned(), serde_json::json!([computer]).to_string()), ("open".to_owned(), id)]);
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();

    app.wait_for_within("text:127.0.0.1 didn't take the password kept for it.", SLOW).unwrap();
    app.press("label:Enter the password").unwrap();
    app.type_text("id:prompt", "open sesame").unwrap();
    app.press("text:Connect").unwrap();
    app.wait_for_within("label:Spaces", SLOW).unwrap();
    app.press("label:Spaces").unwrap();
    app.wait_for_within("text:No spaces yet", SLOW).unwrap();
    // The new one is kept, sealed.
    kept_sealed(&storage, "open sesame");
}

#[test]
fn what_a_computer_showed_last_is_drawn_while_it_is_not_there() {
    // Nobody answers on its port.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let computer = serde_json::json!({ "name": "127.0.0.1", "host": "127.0.0.1", "port": port, "user": "me", "fingerprint": "SHA256:x" });
    let id = format!("me@127.0.0.1:{port}");
    let root = serde_json::to_value(herdc_model::model::Tab::new("tab", "1", "p1", "t1").root).unwrap();
    let space = |id: &str, name: &str, status: Option<&str>, active: bool| {
        serde_json::json!({
            "id": id, "index": 1, "name": name, "named": true, "folder": "~", "machine": null, "branch": "main",
            "active": active, "status": status,
            "tabs": [{ "id": format!("{id}-tab"), "index": 1, "name": "1", "named": false, "active": true, "status": status,
                "settled": false, "settled_at": null, "changed_at": null, "working_since": null, "focused": "p1", "zoomed": null,
                "root": root, "panes": [] }],
        })
    };
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - 600;
    // proj is on another machine of the computer's.
    let mut proj = space("s1", "proj", Some("blocked"), true);
    proj["machine"] = "gpu".into();
    let seen = serde_json::json!({ "at": at, "view": {
        "link": { "state": "connected", "core": "desk", "version": "0.1.18" }, "home": "/home/me",
        "machines": [{ "name": null, "state": "connected", "layout": "ready", "error": null, "host": "desk" },
            { "name": "gpu", "state": "connected", "layout": "ready", "error": null, "host": "gpu" }],
        "spaces": [proj, space("s2", "notes", Some("idle"), false)],
        "agents": [], "terminals": [], "focused": null,
    }});
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        (format!("seen.{id}"), seen.to_string()),
    ]));
    let mut app = Headless::start(config).unwrap();

    // The computers list its spaces as they were, and when.
    app.wait_for("text:desk").unwrap();
    app.wait_for("label:proj").unwrap();
    app.wait_for("label:notes").unwrap();
    assert!(app.screen().texts().iter().any(|t| t.contains("10m ago")), "{:?}", app.screen().texts());

    app.long_press("label:desk").unwrap();
    pick(&mut app, "rename");
    app.wait_for("id:prompt").unwrap();
    app.clear("id:prompt").unwrap();
    app.type_text("id:prompt", "Studio desk").unwrap();
    app.press("text:OK").unwrap();
    app.wait_for("text:Studio desk").unwrap();
    assert!(!app.screen().texts().iter().any(|t| t.contains("127.0.0.1")));

    // Opened at one, it is drawn before the computer answers (it won't).
    app.press("label:notes").unwrap();
    app.wait_for_within("text:proj", SLOW).unwrap();
    // Said to be on that machine, reached through the computer.
    app.wait_for("text:· gpu · Studio desk").unwrap();
    app.press("label:Spaces and agents").unwrap();
    app.press("label:Spaces").unwrap();
    app.wait_for_within("text:notes", SLOW).unwrap();
    app.long_press("label:Fold or unfold gpu").unwrap();
    app.clear("id:prompt").unwrap();
    app.type_text("id:prompt", "GPU server").unwrap();
    app.press("text:OK").unwrap();
    app.wait_for("label:Fold or unfold GPU server").unwrap();
}

#[test]
fn edits_a_saved_connection_only_after_it_works() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = Session::new();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let original = serde_json::json!({
        "name": "Studio", "host": "127.0.0.1", "port": 1, "user": "me",
        "fingerprint": served.fingerprint, "password": "open sesame",
    });
    let storage = MemoryStorage::new(vec![("computers".into(), serde_json::json!([original]).to_string())]);
    let saved = || {
        let raw = storage.entries().into_iter().find(|(k, _)| k == "computers").unwrap().1;
        serde_json::from_str::<Vec<serde_json::Value>>(&raw).unwrap()
    };
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("label:Studio").unwrap();
    app.long_press("label:Studio").unwrap();
    pick(&mut app, "edit");
    app.clear("id:port").unwrap();
    app.type_text("id:port", "65536").unwrap();
    app.press("text:Test and save").unwrap();
    app.wait_for("text:Enter a port from 1 to 65535.").unwrap();
    assert_eq!(saved(), vec![original.clone()]);
    app.clear("id:port").unwrap();
    app.type_text("id:port", &served.port.to_string()).unwrap();
    app.type_text("id:password", "incorrect").unwrap();
    app.press("text:Test and save").unwrap();
    app.wait_for_within("text:Wrong user name or password.", SLOW).unwrap();
    assert_eq!(saved(), vec![original]);
    app.clear("id:password").unwrap();
    app.press("text:Test and save").unwrap();
    app.wait_for_within("label:Studio", SLOW).unwrap();
    let entries = saved();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["port"], served.port);
    let password = entries[0]["password"].as_str().unwrap();
    assert!(password != "open sesame" && herdc_app::opened_for_tests(password).as_deref() == Some("open sesame"), "{password}");
    assert_eq!(entries[0]["fingerprint"], served.fingerprint);

    app.press("label:Studio").unwrap();
    app.wait_for_within("label:Settings", SLOW).unwrap();
    app.press("label:Settings").unwrap();
    app.press("label:Edit connection").unwrap();
    app.clear("id:display name").unwrap();
    app.type_text("id:display name", "Mini").unwrap();
    app.press("text:Test and save").unwrap();
    // Saved once it works, and back (its own field says Mini before that).
    app.wait_until("saved and back", SLOW, |s| s.count("id:display name") == Ok(0)).unwrap();
    app.wait_for_within("text:Mini", SLOW).unwrap();
    assert_eq!(saved()[0]["name"], "Mini");
    app.press("label:Spaces").unwrap();
    // Connected again under its new name, spaces can be made.
    app.wait_until("connected again", SLOW, |s| s.enabled("label:New space") == Ok(true)).unwrap();
    app.press("label:New space").unwrap();
    app.wait_for_within("label:More", SLOW).unwrap();
    app.press("label:More").unwrap();
    app.press("label:Settings").unwrap();
    app.press("label:Edit connection").unwrap();
    app.type_text("id:password", "incorrect").unwrap();
    app.press("text:Test and save").unwrap();
    app.wait_for_within("text:Wrong user name or password.", SLOW).unwrap();
    // Nothing saved: back is the way out (no Cancel under a back arrow).
    app.back().unwrap();
    app.back().unwrap();
    app.wait_for_within("id:terminal-input", SLOW).unwrap();
    app.type_text("id:terminal-input", "touch still-connected\n").unwrap();
    app.wait_until("original terminal still accepts input", SLOW, |_| session.path("still-connected").exists()).unwrap();

}

#[test]
fn another_session_is_a_computer_of_its_own() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = Session::new();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    let storage = MemoryStorage::new(Vec::<(String, String)>::new());
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:Connect").unwrap();
    app.type_text("id:display name", "Studio · two").unwrap();
    app.type_text("id:computer", "127.0.0.1").unwrap();
    app.type_text("id:user", "me").unwrap();
    app.clear("id:port").unwrap();
    app.type_text("id:password", "nope").unwrap();

    // Trying, Connect says what it does and takes no press; something
    // that never answers is given up on.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    app.type_text("id:port", &silent.local_addr().unwrap().port().to_string()).unwrap();
    app.press("text:Connect").unwrap();
    app.wait_for("text:Reaching the computer…").unwrap();
    assert!(!app.screen().enabled("text:Reaching the computer…").unwrap());
    app.wait_for_within("text:127.0.0.1 doesn't answer.", SLOW).unwrap();
    assert!(app.screen().enabled("text:Connect").unwrap());
    drop(silent);
    app.clear("id:port").unwrap();
    app.type_text("id:port", &served.port.to_string()).unwrap();
    // Hidden, unless asked.
    app.press("label:Show the password").unwrap();
    app.wait_for("text:Hide").unwrap();

    // Words a shell would take apart are not a session.
    // A session is a seldom thing: under More options.
    app.press("label:More options").unwrap();
    app.type_text("id:session", "two; ls").unwrap();
    app.press("text:Connect").unwrap();
    app.wait_for("text:A session is letters, digits and . _ - / only.").unwrap();

    app.clear("id:session").unwrap();
    app.type_text("id:session", "two").unwrap();
    let fingerprint = Box::leak(served.fingerprint.clone().into_boxed_str());
    answer(&mut app, "Trust", fingerprint);

    // A wrong password is said so, at once.
    app.press("text:Connect").unwrap();
    app.wait_for_within("text:Wrong user name or password.", SLOW).unwrap();

    app.clear("id:password").unwrap();
    app.type_text("id:password", "open sesame").unwrap();
    app.press("text:Connect").unwrap();
    app.wait_for_within("label:Spaces", SLOW).unwrap();
    app.press("label:Spaces").unwrap();
    app.wait_for_within("text:No spaces yet", SLOW).unwrap();
    app.press("role:button[New space]").unwrap();
    app.wait_for_within("label:More", SLOW).unwrap();
    // Its terminal is that session's: the default one has none.
    std::thread::sleep(Duration::from_secs(1));
    assert!(hc_terminals(&session).is_empty(), "{:?}", hc_terminals(&session));
    let stored = format!("{:?}", storage.entries());
    assert!(stored.contains(&format!("me@127.0.0.1:{}/two", served.port)), "{stored}");

    // At home, a space's handle drags it below the next.
    app.press("label:New").unwrap();
    pick(&mut app, "terminal");
    shows_tab(&mut app, 2);
    app.press("label:Spaces and agents").unwrap();
    app.long_press("text:home").unwrap();
    pick(&mut app, "rename");
    app.wait_for_within("text:Rename space", SLOW).unwrap();
    app.type_text("id:prompt", "first space").unwrap();
    app.press("text:OK").unwrap();
    app.press("label:New space").unwrap();
    app.wait_until("a second space", SLOW, |_| hc_terminals_of(&session, "two") == 3).unwrap();
    app.press("label:Spaces and agents").unwrap();
    let order = |screen: &nsh_testing::Screen| {
        let texts = screen.texts();
        (texts.iter().rposition(|t| *t == "first space"), texts.iter().rposition(|t| *t == "home"))
    };
    app.wait_until("both spaces listed", SLOW, |s| matches!(order(s), (Some(a), Some(b)) if a < b)).unwrap();
    // Handles only show while reordering, from a space's menu.
    assert_eq!(app.screen().count("label:Move first space"), Ok(0));
    app.long_press("text:first space").unwrap();
    pick(&mut app, "reorder");
    app.wait_for("label:Done").unwrap();
    app.drag("label:Move first space", point(px(0.0), px(80.0))).unwrap();
    app.wait_until("the first space below the second", SLOW, |s| matches!(order(s), (Some(a), Some(b)) if a > b)).unwrap();
    app.press("label:Done").unwrap();
    app.wait_for("label:New space").unwrap();

    // Held, a space renames: home and the computer have the new name.
    app.long_press("text:home").unwrap();
    pick(&mut app, "rename");
    app.wait_for_within("text:Rename space", SLOW).unwrap();
    app.type_text("id:prompt", "named").unwrap();
    app.press("text:OK").unwrap();
    app.wait_for_within("text:named", SLOW).unwrap();

    // Opened again, it is on the space it showed last (not the first).
    app.press("text:first space").unwrap();
    let on_first = || {
        storage.entries().iter().filter(|(k, _)| k.starts_with("seen.")).any(|(_, v)| {
            let seen: serde_json::Value = serde_json::from_str(v).unwrap_or_default();
            seen["view"]["spaces"].as_array().into_iter().flatten().any(|s| s["name"] == "first space" && s["active"] == true)
        })
    };
    // Storage changes nothing on screen: looked at every second.
    let since = std::time::Instant::now();
    while !on_first() {
        assert!(since.elapsed() < Duration::from_secs(30), "first space not kept as the space seen last");
        std::thread::sleep(Duration::from_secs(1));
    }
    // With the terminals the phone started there.
    assert!(storage.entries().iter().any(|(k, v)| k.starts_with("seen.") && v.contains(r#""started":["t1","t2","t3"]"#)), "{:?}", storage.entries());
    drop(app);
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    // What it showed last is drawn first: looked at once the computer has answered.
    std::thread::sleep(Duration::from_secs(5));
    // Its workspace: the space's name over the computer (its tabs on the strip).
    app.wait_until("open on first space", SLOW, |s| s.texts().windows(2).any(|w| w[0] == "first space" && w[1].ends_with("Studio · two"))).unwrap();
}

/// How many terminals session `name` of the test computer has.
fn hc_terminals_of(session: &Session, name: &str) -> usize {
    let out = session.command(herdc_testkit::core_binary()).env("HC_SESSION", name).args(["--json", "ls"]).output().unwrap();
    serde_json::from_slice::<serde_json::Value>(&out.stdout).map_or(0, |v| v["terminals"].as_array().map_or(0, Vec::len))
}

#[test]
fn a_terminal_the_desktop_holds_is_the_phones_once_shown() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    // The desktop holds a space's terminal at its wide grid.
    let _entered = runtime.enter();
    let connect = {
        let session = session.clone();
        std::sync::Arc::new(move || {
            let session = session.clone();
            Box::pin(async move { Ok(session.connect().await) }) as _
        })
    };
    let desktop = herdc_engine::Engine::start(connect, herdc_engine::Options { size: Some((145, 45)), ..Default::default() });
    let made = runtime.block_on(async {
        let mut tries = 0;
        loop {
            match desktop.run("space.new", serde_json::json!({"name": "wide"})).await {
                Ok(made) => break made,
                Err(_) if tries < 100 => (tries += 1, tokio::time::sleep(Duration::from_millis(100)).await).1,
                Err(e) => panic!("{e}"),
            }
        }
    });
    let terminal = made["terminal"].as_str().unwrap().to_owned();
    // Another, the one the desktop shows now.
    let other = runtime.block_on(desktop.run("space.new", serde_json::json!({"name": "other"}))).unwrap()["terminal"].as_str().unwrap().to_owned();
    // As the phone saw it last, at the wide one: drawn at once, before the
    // computer answers.
    let mut view = desktop.watch();
    let view = runtime.block_on(async {
        while view.borrow_and_update().spaces.iter().filter(|s| s.tabs.iter().any(|t| t.panes.iter().any(|p| p.live))).count() < 2 {
            view.changed().await.unwrap();
        }
        view.borrow().clone()
    });
    let mut seen = serde_json::json!({ "at": 1, "view": *view });
    for space in seen["view"]["spaces"].as_array_mut().unwrap() {
        space["active"] = (space["name"] == "wide").into();
    }
    let hold = |t: &str| desktop.viewer(t, herdc_engine::Mode::Type { cols: 145, rows: 45 }, herdc_term::Palette::default());
    let _held = (hold(&terminal), hold(&other));
    let cols_of = |t: &str| {
        let r: serde_json::Value = serde_json::from_slice(&session.hc(&["--json", "get", t]).stdout).unwrap_or_default();
        r.get("terminal").unwrap_or(&r)["cols"].as_u64().unwrap_or(0)
    };
    let cols = || cols_of(&terminal);
    let mut app = Headless::start({
        let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
        let computer = serde_json::json!({
            "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
            "fingerprint": served.fingerprint, "password": "open sesame",
        });
        config.storage = Some(MemoryStorage::new(vec![
            ("computers".to_owned(), serde_json::json!([computer]).to_string()),
            ("open".to_owned(), format!("me@127.0.0.1:{}", served.port)),
            (format!("seen.me@127.0.0.1:{}", served.port), seen.to_string()),
        ]));
        config
    })
    .unwrap();
    app.wait_until("held at the desktop's grid", SLOW, |_| cols() == 145 && cols_of(&other) == 145).unwrap();

    // Opened straight at it, the phone takes it at its own grid: the
    // desktop's, shrunk to fit, is too small to read.
    app.wait_for_within("text:wide", SLOW).unwrap();
    app.wait_until("the terminal at the phone's grid", SLOW, |_| (1..100).contains(&cols())).unwrap();
    // The desktop's space, not drawn a moment before the phone's is selected
    // again, keeps its terminal as it is.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(cols_of(&other), 145);
}

#[test]
fn home_makes_no_space_before_the_computer_has_said_its_layout() {
    // Nobody answers on its port, and nothing of it is remembered.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let computer = serde_json::json!({ "name": "desk", "host": "127.0.0.1", "port": port, "user": "me", "fingerprint": "SHA256:x" });
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        ("open".to_owned(), format!("me@127.0.0.1:{port}")),
    ]));
    let mut app = Headless::start(config).unwrap();
    // Home says it's loading, not that there are no spaces, and its New
    // space takes no press: one made now would go nowhere.
    app.wait_for("label:Settings").unwrap();
    app.press("label:Spaces").unwrap();
    app.wait_for("text:Loading…").unwrap();
    let texts = app.screen().texts();
    assert!(!texts.contains(&"No spaces yet"), "{texts:?}");
    assert!(!app.screen().enabled("label:New space").unwrap());
}

#[test]
fn an_agent_s_row_pulled_left_shows_its_buttons_and_stopping_is_asked() {
    // Drawn from what the computer showed last; nobody answers on its port.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let computer = serde_json::json!({ "name": "desk", "host": "127.0.0.1", "port": port, "user": "me", "fingerprint": "SHA256:x" });
    let root = serde_json::to_value(herdc_model::model::Tab::new("tab", "1", "p1", "t1").root).unwrap();
    let agent = serde_json::json!({ "address": "t1", "pane": "p1", "space": "s1", "space_name": "proj", "machine": null,
        "tab": "tab", "tab_index": 1, "tab_name": "1", "status": "working", "app": null, "program": {},
        "title": "Fix the build", "seq": 1, "pinned": false, "focused": false });
    let seen = serde_json::json!({ "at": 0, "view": {
        "link": { "state": "connected", "core": "desk", "version": "0.1.18" }, "home": "/home/me",
        "machines": [{ "name": null, "state": "connected", "layout": "ready", "error": null, "host": "desk" }],
        "spaces": [{ "id": "s1", "index": 1, "name": "proj", "named": true, "folder": "~", "machine": null, "branch": "main",
            "active": true, "status": "working",
            "tabs": [{ "id": "tab", "index": 1, "name": "1", "named": false, "active": true, "status": "working",
                "settled": false, "settled_at": null, "changed_at": null, "working_since": null, "focused": "p1", "zoomed": null,
                "root": root, "panes": [] }] }],
        "agents": [agent], "terminals": [], "focused": null,
    }});
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        (format!("seen.me@127.0.0.1:{port}"), seen.to_string()),
    ]));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("label:proj").unwrap();
    app.press("label:proj").unwrap();
    app.wait_for_within("label:Spaces and agents", SLOW).unwrap();
    app.press("label:Spaces and agents").unwrap();
    app.wait_for_within("text:Fix the build", SLOW).unwrap();

    // A little to the left: back, closed.
    app.drag("text:Fix the build", point(px(-30.0), px(0.0))).unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    assert_eq!(app.screen().count("id:swipe-stop"), Ok(0));
    // Far enough: open on its buttons, and it stays so; nothing asked yet.
    app.drag("text:Fix the build", point(px(-160.0), px(0.0))).unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    app.wait_for("id:swipe-stop").unwrap();
    app.wait_for("id:swipe-pin").unwrap();
    assert!(app.screen().dialogs().is_empty());
    // Its Stop asks first (and the row is left as it was, closed).
    answer(&mut app, "Cancel", "Stop this agent?");
    app.press("id:swipe-stop").unwrap();
    app.wait_until("asked to stop it", SLOW, |s| s.dialogs().len() == 1).unwrap();
    app.wait_until("closed again", SLOW, |s| s.count("id:swipe-stop") == Ok(0)).unwrap();
    app.wait_for("text:Fix the build").unwrap();
    // Opened again, a tap on the row closes it (and shows nothing).
    app.drag("text:Fix the build", point(px(-160.0), px(0.0))).unwrap();
    app.wait_for("id:swipe-stop").unwrap();
    app.press("text:Fix the build").unwrap();
    app.wait_until("closed by a tap", SLOW, |s| s.count("id:swipe-stop") == Ok(0)).unwrap();
    app.wait_for("text:Fix the build").unwrap();
}

#[test]
fn an_agent_made_the_main_one_has_a_tab_of_its_own_and_the_app_opens_on_it() {
    // Drawn from what the computer showed last; nobody answers on its port.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let computer = serde_json::json!({ "name": "desk", "host": "127.0.0.1", "port": port, "user": "me", "fingerprint": "SHA256:x" });
    let root = serde_json::to_value(herdc_model::model::Tab::new("tab", "1", "p1", "t1").root).unwrap();
    let agent = serde_json::json!({ "address": "t1", "pane": "p1", "space": "s1", "space_name": "proj", "machine": null,
        "tab": "tab", "tab_index": 1, "tab_name": "1", "status": "working", "app": "pi", "program": {},
        "title": "Fix the build", "seq": 1, "pinned": false, "focused": false });
    // What it handed work to: a terminal it started.
    let helper = serde_json::json!({ "address": "t2", "parent": "t1", "state": "live", "status": "working", "name": "helper", "program": {} });
    let seen = serde_json::json!({ "at": 0, "view": {
        "link": { "state": "connected", "core": "desk", "version": "0.1.18" }, "home": "/home/me",
        "machines": [{ "name": null, "state": "connected", "layout": "ready", "error": null, "host": "desk" }],
        "spaces": [{ "id": "s1", "index": 1, "name": "proj", "named": true, "folder": "~", "machine": null, "branch": "main",
            "active": true, "status": "working",
            "tabs": [{ "id": "tab", "index": 1, "name": "1", "named": false, "active": true, "status": "working",
                "settled": false, "settled_at": null, "changed_at": null, "working_since": null, "focused": "p1", "zoomed": null,
                "root": root, "panes": [] }] }],
        "agents": [agent], "terminals": [helper], "focused": null,
    }});
    let storage = MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        (format!("seen.me@127.0.0.1:{port}"), seen.to_string()),
    ]);
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    app.wait_for("label:proj").unwrap();
    app.press("label:proj").unwrap();
    app.wait_for_within("label:Spaces and agents", SLOW).unwrap();
    app.press("label:Spaces and agents").unwrap();

    // None yet: its tab says what it is for.
    app.wait_for_within("label:Main", SLOW).unwrap();
    app.press("label:Main").unwrap();
    app.wait_for_within("id:choose-lead", SLOW).unwrap();
    // An agent's menu makes it the one, and its tab shows: the agent, what
    // works for it, a field to write to it.
    app.press("label:Agents").unwrap();
    app.wait_for_within("text:Fix the build", SLOW).unwrap();
    app.long_press("text:Fix the build").unwrap();
    pick(&mut app, "lead");
    app.wait_for_within("label:Main agent: proj", SLOW).unwrap();
    app.wait_for("id:talk").unwrap();
    app.wait_for("label:helper, sub-agent").unwrap();
    // Pi's, it shows as a conversation; its terminal is a press away.
    app.press("label:Show the terminal").unwrap();
    app.wait_for_within("id:terminal", SLOW).unwrap();
    app.press("label:Show the conversation").unwrap();
    app.wait_until("the conversation again", SLOW, |s| s.count("id:terminal") == Ok(0)).unwrap();
    // Not sent (nobody answers here): said so, and the words kept.
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Not sent", SLOW).unwrap();
    // No tabs on its page; back is Agents, where they are.
    assert_eq!(app.screen().count("label:Spaces"), Ok(0));
    app.back().unwrap();
    app.wait_until("on Agents", SLOW, |s| s.count("id:talk") == Ok(0) && s.count("label:Spaces") == Ok(1)).unwrap();
    app.wait_for("text:Fix the build").unwrap();
    drop(app);

    // Opened again, the app shows it, not the space it was on.
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(storage);
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    assert_eq!(app.screen().count("label:Spaces and agents"), Ok(0));
    // Settings let it go.
    app.press("label:Settings").unwrap();
    app.wait_for_within("text:Main agent", SLOW).unwrap();
    app.press("text:Main agent").unwrap();
    pick(&mut app, "none");
    app.wait_for_within("text:None", SLOW).unwrap();
}

/// A Pi as far as a phone can tell: it says it is Pi and how it is, and
/// keeps its session in a file as Pi does. A line said to it is a turn
/// (a step, then words); `ask` asks in its terminal until answered; `slow`
/// works until a key comes (Esc, stopping it).
/// Pi as far as the conversation sees it: its session written as it is
/// told things, its status said; `/tree` drawn as Pi draws it (its
/// count, `[user]` on Ctrl+U, `› ` the one chosen, "Summarize branch?",
/// the message back in its field between rules, out on Ctrl+C), going
/// back to before the one chosen; `/name` names the session.
const FAKE_PI: &str = r#"f="$HOME/.pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl"
u="$f.yours"
mkdir -p "${f%/*}"
printf '{"type":"session","id":"s"}\n' > "$f"
: > "$u"
trap '' INT
n=0; p=""
rule=────────────────
say() { printf '\033]7501;state=%s:app=pi\033\\' "$1"; }
add() { n=$((n+1)); printf '{"type":"message","id":"e%s","parentId":"%s","timestamp":"2026-11-05T17:59:34.063Z","message":%s}\n' "$n" "$p" "$1" >> "$f"; p="e$n"; }
you() { printf 'e%s|%s|%s\n' "$((n+1))" "$p" "$1" >> "$u"; add "{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"$1\"}]}"; }
key() { dd bs=1 count=1 2>/dev/null; }
field() { printf '%s\n\n%s\n~/fake\n↑1 ↓2 12.5%%/400k (auto)   fake/model-x • high\n' "$rule" "$rule"; }
show() {
  printf '\033[2J\033[H  Type to search:\n%s\n' "$rule"; i=0
  while IFS='|' read -r id par text; do i=$((i+1)); if [ "$i" = "$sel" ]; then m='›'; else m=' '; fi; printf '%s • user: %s\n' "$m" "$text"; done < "$u"
  printf '  (%s/%s)%s\n%s\n~\n' "$sel" "$all" "$only" "$rule"
}
tree() {
  stty -icanon -isig -echo -icrnl min 1 time 0
  all=$(wc -l < "$u" | tr -d ' '); sel=$all; only=""; asked=""
  show
  while :; do
    k=$(key)
    if [ "$k" = "$(printf '\025')" ]; then if [ -z "$only" ]; then only=" [user]"; else only=""; fi
    elif [ "$k" = "$(printf '\033')" ]; then k=$(key)$(key); [ "$k" = "[A" ] || [ "$k" = "OA" ] && sel=$((sel-1))
    elif [ "$k" = "$(printf '\r')" ]; then
      if [ -z "$asked" ]; then asked=1; printf '\033[2J\033[H Summarize branch?\n → No summary\n   Summarize\n'; continue; fi
      line=$(sed -n "${sel}p" "$u"); p=$(printf '%s' "$line" | cut -d'|' -f2); text=$(printf '%s' "$line" | cut -d'|' -f3)
      head -n $((sel-1)) "$u" > "$u.t"; mv "$u.t" "$u"
      printf '\033[2J\033[H Navigated to selected point\n%s\n%s\n%s\n~\n' "$rule" "$text" "$rule"
      while [ "$(key)" != "$(printf '\003')" ]; do :; done
      printf '\033[2J\033[H%s\n\n%s\n~\n' "$rule" "$rule"
      break
    fi
    show
  done
  stty icanon isig echo icrnl
}
reply() { add "{\"role\":\"assistant\",\"stopReason\":\"${2:-stop}\",\"content\":[{\"type\":\"text\",\"text\":\"$1\"}]}"; }
say idle
field
while IFS= read -r m; do
  case "$m" in
    ask) you ask; reply "Which one?"; say blocked; printf 'Pick one:\n> yes\n  no\n'; IFS= read -r a; reply Answered; say idle;;
    slow) stty -icanon -echo min 1 time 0; you slow; say working; dd bs=1 count=1 >/dev/null 2>&1; stty icanon echo; reply "" aborted; say idle;;
    /tree) tree;;
    remind) add '{"role":"user","content":[{"type":"text","text":"[yonder kind=remind id=R-0004 trigger=time due=x]\ndrink water"}]}'; reply "Noted";;
    told) t='<hc from=\"t9 ivy\">all done</hc>'; printf 'e%s|%s|%s\n' "$((n+1))" "$p" "ivy" >> "$u"; add "{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"$t\"}]}"; reply "Thanks ivy";;
    /name\ *) printf '{"type":"session_info","id":"i%s","parentId":"%s","name":"%s"}\n' "$n" "$p" "${m#/name }" >> "$f";;
    *) you "$m"; say working
       add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"c1","name":"bash","arguments":{"command":"echo hi"}}]}'
       add '{"role":"toolResult","toolCallId":"c1","content":[{"type":"text","text":"hi"}]}'
       reply "Done with $m"; say idle;;
  esac
  field
done"#;

#[test]
fn a_pi_main_agent_is_talked_to_as_a_conversation() {
    use herdc_engine::{Engine, Options as Screen};
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    // The agent, in a space of its own, started from another screen.
    let address = runtime.block_on(async {
        let made = session.clone();
        let screen = Engine::start(std::sync::Arc::new(move || {
            let session = made.clone();
            Box::pin(async move { Ok(session.connect().await) })
        }), Screen { size: Some((80, 30)), ..Default::default() });
        let mut watch = screen.watch();
        tokio::time::timeout(SLOW, async {
            while !watch.borrow_and_update().machines.first().is_some_and(|m| m.layout == "ready") {
                watch.changed().await.unwrap();
            }
        }).await.unwrap();
        let made = screen.run("space.new", serde_json::json!({"argv": ["sh", "-c", FAKE_PI]})).await.unwrap();
        let address = made["terminal"].as_str().unwrap().to_owned();
        screen.client().unwrap().call("terminal.label", serde_json::json!({"terminal": address, "labels": {"alma.session": "pi:id:fake"}})).await.unwrap();
        screen.close();
        address
    });

    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(Vec::<(String, String)>::new()));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:Connect").unwrap();
    app.type_text("id:display name", "Studio").unwrap();
    app.type_text("id:computer", "127.0.0.1").unwrap();
    app.type_text("id:user", "me").unwrap();
    app.clear("id:port").unwrap();
    app.type_text("id:port", &served.port.to_string()).unwrap();
    app.type_text("id:password", "open sesame").unwrap();
    let fingerprint = Box::leak(served.fingerprint.clone().into_boxed_str());
    answer(&mut app, "Trust", fingerprint);
    app.press("text:Connect").unwrap();
    app.wait_for_within("label:Settings", SLOW).unwrap();
    app.press("label:Settings").unwrap();
    app.wait_for_within("text:Main agent", SLOW).unwrap();
    app.press("text:Main agent").unwrap();
    pick(&mut app, &address);

    // Its session, read: empty yet. Said to, the words wait, then show
    // as it wrote them down, with the step it took and the time.
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.wait_for_within("label:Send a picture", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Sending…", SLOW).unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    app.wait_until("no longer waiting", SLOW, |s| s.count("text:Sending…") == Ok(0) && s.count("text:Sent") == Ok(0)).unwrap();
    // 2026-11-05T17:59:34Z, in this machine's zone (as the app shows it).
    app.wait_for(&format!("text:{}", local_time(1_793_901_574))).unwrap();
    // Pi's status line over the field: model, thinking, context used.
    app.wait_for_within("text:model-x · high", SLOW).unwrap();
    app.wait_for("text:Context 13%").unwrap();
    // The turn done: its last words, the way there folded; opened, its
    // step, whole, on a page of its own.
    assert_eq!(app.screen().count("label:bash echo hi"), Ok(0), "folded");
    app.press("label:1 step").unwrap();
    app.press("label:bash echo hi").unwrap();
    app.wait_for_within("id:step-input", SLOW).unwrap();
    app.wait_for("text:echo hi").unwrap();
    app.wait_for("text:hi").unwrap();
    app.back().unwrap();

    // Asking in its terminal: the question shows here, and what is
    // written answers it there.
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "ask").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("id:asked", SLOW).unwrap();
    app.wait_for("id:question").unwrap();
    app.press("label:Down").unwrap();
    app.type_text("id:talk", "yes").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Answered", SLOW).unwrap();
    app.wait_until("not asking", SLOW, |s| s.count("id:asked") == Ok(0)).unwrap();

    // Working, it is stopped from here.
    app.type_text("id:talk", "slow").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("id:stop", SLOW).unwrap();
    app.press("id:stop").unwrap();
    app.wait_for_within("text:Stopped", SLOW).unwrap();

    // A picture goes beside it, its path in what is written.
    app.on_pick(|_| vec![nsh_core::picker::PickedFile::new("shot.png", "image/png", nsh_core::ImageData::new(b"\x89PNG".to_vec()))]);
    app.press("id:attach").unwrap();
    app.wait_until("its path written", SLOW, |s| s.input_text("id:talk").ok().flatten().is_some_and(|t| t.ends_with("shot.png"))).unwrap();
    let path = app.screen().input_text("id:talk").unwrap().unwrap().to_owned();
    assert_eq!(std::fs::read(&path).unwrap(), b"\x89PNG");

    // A message of yours, edited: its words in the field, and let go,
    // what was written before back.
    app.long_press("text:hello").unwrap();
    pick(&mut app, "edit");
    app.wait_for_within("id:editing", SLOW).unwrap();
    assert_eq!(app.screen().input_text("id:talk").unwrap(), Some("hello"));
    app.press("id:unedit").unwrap();
    app.wait_until("what was written, back", SLOW, |s| s.input_text("id:talk").ok().flatten() == Some(path.as_str()) && s.count("id:editing") == Ok(0)).unwrap();
    // Sent edited: Pi back to before it, by its keys, then the words, and
    // the conversation goes on from there (what came after it, left).
    app.long_press("text:hello").unwrap();
    pick(&mut app, "edit");
    app.wait_for_within("id:editing", SLOW).unwrap();
    app.clear("id:talk").unwrap();
    app.type_text("id:talk", "hello again").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello again", SLOW).unwrap();
    app.wait_until("the branch left", SLOW, |s| s.count("text:Answered") == Ok(0) && s.count("text:Done with hello") == Ok(0) && s.count("id:editing") == Ok(0)).unwrap();

    // Pi's commands, offered as `/` is written; one chosen into the
    // field, given its words, and what it changed said.
    app.type_text("id:talk", "/").unwrap();
    app.wait_for_within("id:cmd:compact", SLOW).unwrap();
    app.clear("id:talk").unwrap();
    app.type_text("id:talk", "/na").unwrap();
    app.wait_until("only /name", SLOW, |s| s.count("id:cmd:compact") == Ok(0) && s.count("id:cmd:name") == Ok(1)).unwrap();
    app.press("id:cmd:name").unwrap();
    app.wait_until("chosen into the field", SLOW, |s| s.input_text("id:talk").ok().flatten() == Some("/name ") && s.count("id:commands") == Ok(0)).unwrap();
    app.type_text("id:talk", "trip").unwrap();
    app.wait_until("its words after it", SLOW, |s| s.input_text("id:talk").ok().flatten() == Some("/name trip")).unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Named “trip”", SLOW).unwrap();
    assert_eq!(app.screen().count("text:/name trip"), Ok(0), "not a message of yours");

    // Another agent's words, through hc: on the left, from it, not as
    // the person's.
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "told" })).await.unwrap();
    });
    app.wait_for_within("text:Thanks ivy", SLOW).unwrap();
    app.wait_for("id:told").unwrap();
    app.wait_for("text:From ivy").unwrap();
    assert_eq!(app.screen().count("text:<hc from=\"t9 ivy\">all done</hc>"), Ok(0), "not the person's bubble");

    // Asking while the person is elsewhere: a note at the top says so,
    // and a tap on it is its conversation again.
    app.press("label:Agents").unwrap();
    app.wait(Duration::from_millis(800)).unwrap();
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "ask" })).await.unwrap();
    });
    app.wait_for_within("label:Pi needs you, home / 1", SLOW).unwrap();
    app.press("label:Pi needs you, home / 1").unwrap();
    app.wait_for_within("id:asked", SLOW).unwrap();
    app.wait_until("the note gone", SLOW, |s| s.count("label:Pi needs you, home / 1") == Ok(0)).unwrap();
}

/// A computer for the bots page: its login shell finds a fake `yonder`
/// (when `there`; else none at all) that prints `$HOME/fake/ls.json` and
/// `$HOME/fake/status.json`, writes each argv as a line of
/// `$HOME/yonder.argv`, and fails an action while `$HOME/fake/fail` is
/// there. The app opens straight on it, in `language`.
struct Bots {
    app: Headless,
    session: Session,
    _runtime: tokio::runtime::Runtime,
}

const FAKE_YONDER: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/yonder.argv"
case "$1 $2" in
"bot ls") cat "$HOME/fake/ls.json" ;;
"bot status") cat "$HOME/fake/status.json" ;;
"remind ls") cat "$HOME/fake/reminders.json" ;;
*)
  if [ -f "$HOME/fake/fail" ]; then
    echo "bot_invalid: $3 has a broken bot.toml; yonder bot check $3" >&2
    echo "a second line not to show" >&2
    exit 1
  fi
  echo "done" ;;
esac
"#;

const BOTS_LS: &str = r#"[
 {"name":"broken","valid":false,"dir":"/tmp/example/bots/broken","files":{},"problems":[{"level":"error","message":"no bot.toml"}]},
 {"name":"flaky","valid":true,"description":"nightly checks","kind":"persistent","machine":"local","harness":"pi","problems":[]},
 {"name":"idle","valid":true,"description":"waits for work","kind":"persistent","machine":"local","harness":"pi","problems":[]},
 {"name":"old","valid":true,"description":"last week's","kind":"persistent","machine":"homelab","harness":"claude","problems":[]},
 {"name":"ops","valid":true,"description":"homelab ops","kind":"persistent","machine":"local","harness":"pi","problems":[]},
 {"name":"trainer","valid":true,"description":"gpu training","kind":"persistent","machine":"gpu-box","harness":"codex","problems":[]},
 {"name":"warm","valid":true,"description":"coming up","kind":"persistent","machine":"local","harness":"pi","problems":[]}
]"#;

const BOTS_STATUS: &str = r#"[
 {"name":"flaky","state":"failed","paused":false,"address":null,"session":null,"reason":"not ready in 90s","hc_error":null},
 {"name":"idle","state":"stopped","paused":false,"address":null,"session":null,"reason":null,"hc_error":null},
 {"name":"old","state":"gone","paused":false,"address":"t9","session":null,"reason":"its terminal ended","hc_error":null},
 {"name":"ops","state":"ready","paused":false,"address":"t70","session":"s-1","reason":null,"hc_error":null},
 {"name":"trainer","state":"paused","paused":true,"address":null,"session":null,"reason":null,"hc_error":null},
 {"name":"warm","state":"starting","paused":false,"address":"t71","session":null,"reason":null,"hc_error":null}
]"#;

impl Bots {
    /// The bots page (the phone's: Settings, then Bots).
    fn open(there: bool, language: &str) -> Bots {
        let mut b = Bots::start(there, language, false);
        let settings = if language == "Chinese" { "label:设置" } else { "label:Settings" };
        let bots = if language == "Chinese" { "label:Bot" } else { "label:Bots" };
        b.app.wait_for_within(settings, SLOW).unwrap();
        b.app.press(settings).unwrap();
        b.app.wait_for_within(bots, SLOW).unwrap();
        b.app.press(bots).unwrap();
        b
    }

    /// The app open on the test computer, with the fake yonder there (or
    /// none); `mac`: the desktop app on a Mac, its window 1240 by 820.
    fn start(there: bool, language: &str, mac: bool) -> Bots {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let session = Session::new();
        let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
        let fake = session.path("fake");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::write(fake.join("ls.json"), BOTS_LS).unwrap();
        std::fs::write(fake.join("status.json"), BOTS_STATUS).unwrap();
        std::fs::write(fake.join("reminders.json"), "[]").unwrap();
        // The login shell's PATH: the fake's folder, or only the system's
        // (so no `yonder` installed for the person running the tests).
        let path = if there { "$HOME/fake/bin:/usr/bin:/bin" } else { "/usr/bin:/bin" };
        std::fs::write(session.path(".profile"), format!("PATH=\"{path}\"\nexport PATH\n")).unwrap();
        if there {
            std::fs::create_dir_all(fake.join("bin")).unwrap();
            let yonder = fake.join("bin/yonder");
            std::fs::write(&yonder, FAKE_YONDER).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&yonder, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let computer = serde_json::json!({
            "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
            "fingerprint": served.fingerprint, "password": "open sesame",
        });
        let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
        if mac {
            config.environment.os = nsh_core::platform::Os::MacOs;
        }
        config.storage = Some(MemoryStorage::new(vec![
            ("computers".to_owned(), serde_json::json!([computer]).to_string()),
            ("open".to_owned(), format!("me@127.0.0.1:{}", served.port)),
            ("prefs".to_owned(), format!(r#"{{"language":"{language}"}}"#)),
        ]));
        let mut app = Headless::start(config).unwrap();
        if mac {
            app.set_viewport(size(px(1240.0), px(820.0))).unwrap();
        }
        // Nothing on the bots page asks first.
        app.on_dialog(|d| panic!("a dialog on the bots page: {:?} {:?}", d.title, d.message));
        Bots { app, session, _runtime: runtime }
    }

    /// The argv lines the fake was run with, so far.
    fn ran(&self) -> Vec<String> {
        std::fs::read_to_string(self.session.path("yonder.argv")).unwrap_or_default().lines().map(str::to_owned).collect()
    }

    /// Presses `button` on bot `name`'s page and waits for yonder to run
    /// `bot <verb> <name>`, then for the list to be read again.
    fn act(&mut self, name: &str, button: &str, verb: &str) {
        let row = format!("id:bot:{name}");
        self.app.wait_for_within(&row, SLOW).unwrap();
        self.app.press(&row).unwrap();
        let id = format!("id:{button}");
        self.app.wait_for_within(&id, SLOW).unwrap();
        self.app.press(&id).unwrap();
        let wanted = format!("bot {verb} {name}");
        let ran = || std::fs::read_to_string(self.session.path("yonder.argv")).unwrap_or_default();
        self.app
            .wait_until(&format!("yonder {wanted}, then the list again"), SLOW, |_| {
                let all: Vec<String> = ran().lines().map(str::to_owned).collect();
                all.iter().position(|l| *l == wanted).is_some_and(|at| all[at + 1..].iter().any(|l| l == "bot status --json"))
            })
            .unwrap();
        self.app.back().unwrap();
    }
}

#[test]
fn bots_are_listed_with_their_state() {
    let mut b = Bots::open(true, "English");
    b.app.wait_for_within("id:bot:ops", SLOW).unwrap();
    // The two commands, with their arguments whole, before anything else.
    assert_eq!(b.ran()[..2], ["bot ls --json", "bot status --json"]);
    let screen = b.app.screen();
    for state in ["ready", "paused", "stopped", "failed", "gone", "starting", "invalid"] {
        assert_eq!(screen.count(&format!("id:state-{state}")), Ok(1), "one bot {state}: {:?}", screen.texts());
    }
    for shown in ["ops", "homelab ops", "local · pi", "gpu-box · codex", "homelab · claude", "Ready", "Paused", "Not running", "Failed", "Gone", "Starting", "Definition has errors", "no bot.toml"] {
        assert!(screen.shows(shown), "{shown:?} in {:?}", screen.texts());
    }
    // A bot whose definition is wrong: why, and nothing to do to it.
    b.app.press("id:bot:broken").unwrap();
    b.app.wait_for_within("text:Problem", SLOW).unwrap();
    assert!(b.app.shows("no bot.toml"));
    for button in ["start", "stop", "pause", "resume"] {
        assert_eq!(b.app.screen().count(&format!("id:bot-{button}")), Ok(0), "{button} on a broken bot");
    }
    b.app.back().unwrap();
    // One that runs: its terminal, session and the buttons for ready.
    b.app.press("id:bot:ops").unwrap();
    b.app.wait_for_within("id:bot-stop", SLOW).unwrap();
    let screen = b.app.screen();
    for shown in ["t70", "s-1", "homelab ops", "Stop this turn", "Pause"] {
        assert!(screen.shows(shown), "{shown:?} in {:?}", screen.texts());
    }
    assert_eq!(screen.count("id:bot-start"), Ok(0));
    // Its terminal is not one the core has: nothing to show.
    assert_eq!(screen.count("id:bot-terminal"), Ok(0));
    b.app.back().unwrap();
    // A failed one says why, and can be started.
    b.app.press("id:bot:flaky").unwrap();
    b.app.wait_for_within("id:bot-start", SLOW).unwrap();
    assert!(b.app.shows("not ready in 90s"));
}

#[test]
fn bots_start_stop_pause_resume_run_yonder() {
    let mut b = Bots::open(true, "English");
    b.act("ops", "bot-stop", "stop");
    b.act("ops", "bot-pause", "pause");
    b.act("trainer", "bot-resume", "resume");
    b.act("idle", "bot-start", "start");
    b.act("flaky", "bot-start", "start");
    b.act("old", "bot-start", "start");
    // Nothing else was asked of it: only reading and those.
    let asked: Vec<String> = b.ran().into_iter().filter(|l| !l.ends_with("--json")).collect();
    assert_eq!(asked, ["bot stop ops", "bot pause ops", "bot resume trainer", "bot start idle", "bot start flaky", "bot start old"]);
}

#[test]
fn bots_say_what_yonder_said_when_it_fails() {
    let mut b = Bots::open(true, "English");
    std::fs::write(b.session.path("fake/fail"), "").unwrap();
    b.app.wait_for_within("id:bot:idle", SLOW).unwrap();
    b.app.press("id:bot:idle").unwrap();
    b.app.wait_for_within("id:bot-start", SLOW).unwrap();
    b.app.press("id:bot-start").unwrap();
    b.app.wait_for_within("id:bot-error", SLOW).unwrap();
    let screen = b.app.screen();
    // yonder's line, first; not the second, nor the login shell's.
    assert!(screen.shows("bot_invalid: idle has a broken bot.toml; yonder bot check idle"), "{:?}", screen.texts());
    assert!(!screen.texts().iter().any(|t| t.contains("second line") || t.contains("job control")), "{:?}", screen.texts());
    assert!(b.ran().contains(&"bot start idle".to_owned()));
}

#[test]
fn bots_say_when_yonder_is_not_there() {
    let mut b = Bots::open(false, "English");
    b.app.wait_for_within("id:bots-missing", SLOW).unwrap();
    let screen = b.app.screen();
    assert!(screen.shows("There is no yonder on this computer."), "{:?}", screen.texts());
    assert!(screen.texts().iter().any(|t| t.contains("cargo install --path crates/yonder-cli")), "{:?}", screen.texts());
    // Not what went wrong inside.
    assert!(!screen.texts().iter().any(|t| t.contains("127") || t.contains("not found") || t.contains("exec")), "{:?}", screen.texts());
    assert!(b.ran().is_empty());
}

#[test]
fn bots_have_no_reset_or_rm() {
    let mut b = Bots::open(true, "Chinese");
    b.app.wait_for_within("id:bot:ops", SLOW).unwrap();
    for shown in ["就绪", "已暂停", "没在运行", "失败", "已结束", "启动中", "定义有误"] {
        assert!(b.app.shows(shown), "{shown:?} in {:?}", b.app.screen().texts());
    }
    let no_undo = |b: &Bots| {
        let texts = b.app.screen().texts().join("\n");
        let words: Vec<String> = texts.split(|c: char| !c.is_ascii_alphanumeric()).map(str::to_lowercase).collect();
        for word in ["reset", "rm", "remove", "delete"] {
            assert!(!words.iter().any(|w| w == word), "{word:?} in {texts}");
        }
        for word in ["重置", "删除", "移除"] {
            assert!(!texts.contains(word), "{word:?} in {texts}");
        }
        for id in ["id:bot-reset", "id:bot-rm"] {
            assert_eq!(b.app.screen().count(id), Ok(0));
        }
    };
    no_undo(&b);
    for (name, button) in [("ops", "id:bot-stop"), ("trainer", "id:bot-resume"), ("idle", "id:bot-start"), ("warm", "text:t71")] {
        b.app.press(&format!("id:bot:{name}")).unwrap();
        b.app.wait_for_within(button, SLOW).unwrap();
        no_undo(&b);
        b.app.back().unwrap();
        b.app.wait_for_within("id:bot:ops", SLOW).unwrap();
    }
    assert!(b.ran().iter().all(|l| l.ends_with("--json")), "{:?}", b.ran());
}

/// The desktop app on a Mac (in Chinese, chosen: the system's language
/// is that of the Mac running the test, see `i18n`'s own test):
/// straight into "This Mac", no SSH form; no hc yet is said in Chinese;
/// hc there (a fake that runs the test core's own `connect`, an isolated
/// session), it connects; its `hc connect` killed, a new one connects;
/// other computers are added from Settings.
#[test]
fn a_mac_opens_on_itself_without_ssh_and_reconnects() {
    use nsh_core::platform::{Locale, Os};
    use std::os::unix::fs::PermissionsExt;
    let session = Session::new();
    let dir = session.root.join("fake");
    std::fs::create_dir_all(&dir).unwrap();
    let script = |name: &str, body: &str| {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    // A login shell that knows no hc, and none in the places yet.
    let shell = script("shell", "exit 1\n");
    herdc_app::look_for_hc_in_tests(shell, vec![dir.join("hc")]);
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.environment.os = Os::MacOs;
    config.environment.locale = Locale::parse("zh-Hans-CN").unwrap();
    let storage = MemoryStorage::new(vec![("prefs".to_owned(), r#"{"language":"Chinese"}"#.to_owned())]);
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    // A desktop's window, wide enough for the roster beside the middle.
    app.set_viewport(size(px(1240.0), px(820.0))).unwrap();
    let says = |s: &nsh_testing::Screen, words: &str| s.texts().concat().contains(words);
    app.wait_until("no hc, said in Chinese", SLOW, |s| says(s, "这台 Mac 上没有找到 hc")).unwrap();
    assert_eq!(app.screen().count("id:password"), Ok(0), "no SSH form");

    let pids = dir.join("pids");
    let started = || std::fs::read_to_string(&pids).unwrap_or_default().lines().filter_map(|l| l.parse::<i32>().ok()).collect::<Vec<_>>();
    script("hc", &format!("echo $$ >> '{}'\nexec env {} '{}' \"$@\"\n", pids.display(), session.env_line(), session.bin.display()));
    app.wait_until("This Mac connected", SLOW, |s| started().len() == 1 && !says(s, "没有找到 hc") && !says(s, "正在连接")).unwrap();
    // The spaces: the roster's Terminals (the window has no tabs).
    app.press("label:终端工作台").unwrap();
    app.wait_for_within("text:还没有空间", SLOW).unwrap();

    // Its hc connect killed: the line goes, and a new one is started.
    let first = started()[0];
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) } == 0;
    assert!(alive(first));
    unsafe { libc::kill(first, libc::SIGTERM) };
    app.wait_until("a new hc connect, connected", Duration::from_secs(15), |s| started().len() == 2 && !says(s, "正在重连") && !says(s, "正在连接")).unwrap();
    assert!(alive(started()[1]));

    // Settings: no connection to edit; another computer is added over SSH.
    app.press("label:设置").unwrap();
    app.wait_for_within("label:添加电脑", SLOW).unwrap();
    assert_eq!(app.screen().count("label:编辑连接"), Ok(0));
    app.press("label:添加电脑").unwrap();
    app.wait_for_within("id:password", SLOW).unwrap();
    // No SSH key was made or kept for this Mac.
    let keys: Vec<String> = storage.entries().into_keys().collect();
    assert!(keys.iter().all(|k| !k.starts_with("phone.")), "{keys:?}");
}

/// The desktop window (a Mac, in Chinese): the roster lists the main
/// agent (none chosen: the way to choose) and the persistent bots, each
/// with its face for its state and its state and machine in a line,
/// what failed saying why; picked by default, the main agent's page; a
/// bot picked, its details and buttons in the middle. Narrow, the roster
/// is a drawer. A list that cannot be read is said in a gray line, the
/// rows kept.
#[test]
fn desktop_roster_lists_bots_with_their_faces_narrow_in_a_drawer() {
    let mut b = Bots::start(true, "Chinese", true);
    b.app.wait_for_within("id:roster:ops", SLOW).unwrap();
    let screen = b.app.screen();
    let texts = screen.texts();
    for shown in ["Yonder", "总管", "常驻成员 · 6", "主 Agent", "选择 agent", "终端工作台", "设置", "空闲 · 127.0.0.1", "已暂停 · gpu-box", "not ready in 90s · 127.0.0.1", "已结束 · homelab", "启动中 · 127.0.0.1"] {
        assert!(screen.shows(shown), "{shown:?} in {texts:?}");
    }
    for face in ["ops:ready", "trainer:paused", "warm:starting", "flaky:failed", "idle:stopped", "old:gone"] {
        assert_eq!(screen.count(&format!("id:avatar:{face}")), Ok(1), "{face}");
    }
    // A bot with a broken definition is not a member; no one-off at work.
    assert_eq!(screen.count("id:roster:broken"), Ok(0));
    assert!(!screen.shows("进行中"));
    // No phone's words, no tabs, no SSH form.
    assert!(!texts.iter().any(|t| t.to_lowercase().contains("phone") || t.contains("手机")), "{texts:?}");
    for gone in ["label:空间", "id:password"] {
        assert_eq!(screen.count(gone), Ok(0), "{gone}");
    }
    // The main agent's page first; wide, no drawer's button.
    assert_eq!(screen.count("id:choose-lead"), Ok(1));
    assert_eq!(screen.count("id:roster-button"), Ok(0));

    // A bot picked: its conversation tab first (its terminal is not one
    // the core has), its details and buttons under Settings, run there.
    b.app.press("id:roster:ops").unwrap();
    b.app.wait_for_within("text:看不到 ops 的终端", SLOW).unwrap();
    b.app.press("id:tab-settings").unwrap();
    b.app.wait_for_within("id:bot-stop", SLOW).unwrap();
    assert!(b.app.shows("t70"));
    assert_eq!(b.app.screen().count("id:roster"), Ok(1), "the roster stays");
    b.app.press("id:bot-stop").unwrap();
    let argv = b.session.path("yonder.argv");
    b.app.wait_until("yonder bot stop ops", SLOW, |_| std::fs::read_to_string(&argv).unwrap_or_default().lines().any(|l| l == "bot stop ops")).unwrap();

    // Narrow: the roster is a drawer, opened by its button; a pick closes it.
    b.app.set_viewport(size(px(600.0), px(800.0))).unwrap();
    b.app.wait_for_gone("id:roster", SLOW).unwrap();
    b.app.press("id:roster-button").unwrap();
    b.app.wait_for_within("id:roster-drawer", SLOW).unwrap();
    b.app.press("id:roster:trainer").unwrap();
    b.app.wait_for_within("id:bot-paused", SLOW).unwrap();
    assert_eq!(b.app.screen().count("id:roster-drawer"), Ok(0));

    // The list unreadable: why, in a line; the rows stay.
    b.app.set_viewport(size(px(1240.0), px(820.0))).unwrap();
    std::fs::write(b.session.path("fake/ls.json"), "not json").unwrap();
    b.app.wait_for_within("id:roster-note", Duration::from_secs(45)).unwrap();
    assert_eq!(b.app.screen().count("id:roster:ops"), Ok(1));
}

/// A bot in the desktop window's middle: paused, a neutral card and
/// Resume; not running, its face asleep and Start; failed, why in amber.
/// Its terminal running (a real one of the test core, not read as a
/// conversation): the header's terminal button takes it over, Give it
/// back ends that, another pick too. (Beside a conversation needs a Pi
/// the core knows: the pure functions' tests.)
#[test]
fn desktop_bot_page_and_its_terminal_preview_and_takeover() {
    let mut b = Bots::start(true, "Chinese", true);
    let argv = b.session.path("yonder.argv");
    let ran = |verb: &str| std::fs::read_to_string(&argv).unwrap_or_default().lines().any(|l| l == verb);
    b.app.wait_for_within("id:roster:trainer", SLOW).unwrap();
    b.app.press("id:roster:trainer").unwrap();
    b.app.wait_for_within("id:bot-paused", SLOW).unwrap();
    assert!(b.app.shows("trainer 已暂停"), "{:?}", b.app.screen().texts());
    b.app.press("id:bot-resume-main").unwrap();
    b.app.wait_until("yonder bot resume trainer", SLOW, |_| ran("bot resume trainer")).unwrap();

    b.app.press("id:roster:idle").unwrap();
    b.app.wait_for_within("id:bot-start-main", SLOW).unwrap();
    assert!(b.app.shows("idle 没有在运行"), "{:?}", b.app.screen().texts());
    assert_eq!(b.app.screen().count("id:avatar:idle:stopped"), Ok(3), "the roster's face, the header's and the page's");
    b.app.press("id:bot-start-main").unwrap();
    b.app.wait_until("yonder bot start idle", SLOW, |_| ran("bot start idle")).unwrap();

    b.app.press("id:roster:flaky").unwrap();
    b.app.wait_for_within("id:bot-failed", SLOW).unwrap();
    assert!(b.app.shows("上次没起来：not ready in 90s"), "{:?}", b.app.screen().texts());
    assert_eq!(b.app.screen().count("id:header-terminal"), Ok(0), "no terminal to show");

    // ops's terminal is a real one now; read again within 10 s.
    let address = b.session.json(&["run", "--bg", "--json", "--name", "ops", "--keep", "--", "sh"])["address"].as_str().unwrap().to_owned();
    let status = BOTS_STATUS.replace(r#""address":"t70""#, &format!(r#""address":"{address}""#));
    std::fs::write(b.session.path("fake/status.json"), status).unwrap();
    b.app.press("id:roster:ops").unwrap();
    b.app.wait_for_within("id:header-terminal", Duration::from_secs(45)).unwrap();
    assert_eq!(b.app.screen().count("id:bot-empty"), Ok(0), "its terminal, not an empty page");
    // Not a conversation (no harness the core knows): its terminal is
    // the page already, so the button takes it over, not beside it.
    b.app.press("id:header-terminal").unwrap();
    b.app.wait_for_within("id:terminal-takeover", SLOW).unwrap();
    assert_eq!(b.app.screen().count("id:terminal-preview"), Ok(0));
    assert!(b.app.shows("正在接管 ops 的终端：你打的字会直接进它的终端。"), "{:?}", b.app.screen().texts());
    b.app.press("id:terminal-give-back").unwrap();
    b.app.wait_for_gone("id:terminal-takeover", SLOW).unwrap();
    // No room beside: taken over at once.
    b.app.set_viewport(size(px(900.0), px(800.0))).unwrap();
    b.app.wait_for_within("id:header-terminal", SLOW).unwrap();
    b.app.press("id:header-terminal").unwrap();
    b.app.wait_for_within("id:terminal-takeover", SLOW).unwrap();
    // Another picked: the terminal goes.
    b.app.press("id:roster:trainer").unwrap();
    b.app.wait_for_gone("id:terminal-takeover", SLOW).unwrap();
}

/// The desktop conversation (U3): a Pi bot's session as a document, one
/// centered column; what Yonder delivered (an envelope) as an event card,
/// not its `[yonder …]` header; what another agent sent through hc as a
/// card under its name; the agent's own under a head with its name.
/// Asking, it needs the owner in the right column, and is taken over.
#[test]
fn desktop_conversation_shows_deliveries_and_other_agents_as_cards() {
    let mut b = Bots::start(true, "English", true);
    let address = b.session.json(&["run", "--bg", "--json", "--name", "ops", "--keep", "--", "sh", "-c", FAKE_PI])["address"].as_str().unwrap().to_owned();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let core = b.session.connect().await;
        core.call("terminal.label", serde_json::json!({"terminal": address, "labels": {"alma.session": "pi:id:fake"}})).await.unwrap();
    });
    let status = BOTS_STATUS.replace(r#""address":"t70""#, &format!(r#""address":"{address}""#));
    std::fs::write(b.session.path("fake/status.json"), status).unwrap();
    b.app.wait_for_within("id:roster:ops", SLOW).unwrap();
    b.app.press("id:roster:ops").unwrap();
    b.app.wait_for_within("id:talk", Duration::from_secs(45)).unwrap();
    let send = |text: &str| {
        runtime.block_on(async {
            let core = b.session.connect().await;
            core.call("terminal.send", serde_json::json!({ "terminal": address, "text": text })).await.unwrap();
        })
    };
    send("remind");
    b.app.wait_for_within("text:Noted", SLOW).unwrap();
    b.app.wait_for("id:event:remind").unwrap();
    b.app.wait_for("text:drink water").unwrap();
    b.app.wait_for("text:Reminder R-0004 · on time").unwrap();
    assert!(!b.app.screen().texts().iter().any(|t| t.contains("[yonder")), "{:?}", b.app.screen().texts());
    // The reply under a head: its name.
    assert!(b.app.screen().count("id:head").unwrap() >= 1);

    send("told");
    b.app.wait_for_within("text:Thanks ivy", SLOW).unwrap();
    b.app.wait_for("id:told").unwrap();
    b.app.wait_for("text:From ivy").unwrap();
    // ivy is not a member: no button to its page.
    assert_eq!(b.app.screen().count("id:told-open"), Ok(0));
    assert_eq!(b.app.screen().count("text:<hc from=\"t9 ivy\">all done</hc>"), Ok(0));

    // Asking in its terminal (U4): the right column says it needs you,
    // and Take over puts its terminal over the middle at once.
    b.app.press("id:roster:idle").unwrap();
    send("ask");
    b.app.wait_for_within("id:need:ops", Duration::from_secs(45)).unwrap();
    assert!(b.app.shows("ops is waiting for you"), "{:?}", b.app.screen().texts());
    b.app.press("id:need-takeover:ops").unwrap();
    b.app.wait_for_within("id:terminal-takeover", SLOW).unwrap();
    assert_eq!(b.app.screen().count("id:panel"), Ok(0), "taken over: no column");
}

/// Claude Code as far as the conversation sees it (C1): its session
/// written as Claude Code 2.1 writes it (an entry a line chained by
/// `uuid`, each block of an answer its own, its requests to the API
/// between), its status said as `claude-code`.
const FAKE_CLAUDE: &str = r#"f="$HOME/.claude/projects/-fake/fake-c1.jsonl"
mkdir -p "${f%/*}"
: > "$f"
n=0; p=null
say() { printf '\033]7501;state=%s:app=claude-code\033\\' "$1"; }
add() { n=$((n+1)); printf '{"type":"%s","uuid":"u%s","parentUuid":%s,"isSidechain":false,"timestamp":"2026-11-28T10:00:00.000Z","message":%s}\n' "$1" "$n" "$p" "$2" >> "$f"; p="\"u$n\""; }
say idle
while IFS= read -r m; do
  say working
  add user "{\"role\":\"user\",\"content\":\"$m\"}"
  printf '{"type":"api-request","sessionId":"s","id":"r%s"}\n' "$n" >> "$f"
  add assistant '{"role":"assistant","content":[{"type":"thinking","thinking":"hm"}]}'
  add assistant '{"role":"assistant","content":[{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"echo hi","description":"Say hi"}}]}'
  add user '{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu1","content":"hi","is_error":false}]}'
  add assistant "{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"Done with $m\"}]}"
  say idle
done"#;

/// A bot running Claude Code is talked to as a conversation (C1): its
/// session found by its label, read with its tool steps folded.
#[test]
fn desktop_claude_code_bot_is_talked_to_as_a_conversation() {
    let mut b = Bots::start(true, "English", true);
    let address = b.session.json(&["run", "--bg", "--json", "--name", "ops", "--keep", "--", "sh", "-c", FAKE_CLAUDE])["address"].as_str().unwrap().to_owned();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let core = b.session.connect().await;
        core.call("terminal.label", serde_json::json!({"terminal": address, "labels": {"alma.session": "claude:id:fake-c1"}})).await.unwrap();
    });
    let status = BOTS_STATUS.replace(r#""address":"t70""#, &format!(r#""address":"{address}""#));
    std::fs::write(b.session.path("fake/status.json"), status).unwrap();
    b.app.wait_for_within("id:roster:ops", SLOW).unwrap();
    b.app.press("id:roster:ops").unwrap();
    b.app.wait_for_within("id:talk", Duration::from_secs(45)).unwrap();
    runtime.block_on(async {
        let core = b.session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "check the disk" })).await.unwrap();
    });
    b.app.wait_for_within("text:Done with check the disk", SLOW).unwrap();
    b.app.wait_for("text:check the disk").unwrap();
    assert_eq!(b.app.screen().count("text:Can't show it as a conversation"), Ok(0));
    assert!(!b.app.screen().texts().iter().any(|t| t.contains("api-request") || *t == "hm"), "{:?}", b.app.screen().texts());
}

const REMINDERS: &str = r#"[
 {"id":"R-0001","content":"stand up and stretch","state":"active","next_fire_at":"2099-01-01T09:00:00Z","every":"daily@09:00","snooze_until":null,"check_cmd":null,"check_hash":null,"check_once":false,"check_until":null,"last_checked_at":null,"check_failures":0,"check_error":null,"last_fired_at":null,"task_id":null,"created_at":"x","updated_at":"x"},
 {"id":"R-0002","content":"port 8030 back","state":"active","next_fire_at":"2099-01-01T09:05:00Z","every":"5m","snooze_until":null,"check_cmd":"curl -sf http://127.0.0.1:8030/health","check_hash":null,"check_once":false,"check_until":null,"last_checked_at":null,"check_failures":3,"check_error":"exit:7","last_fired_at":null,"task_id":null,"created_at":"x","updated_at":"x"}
]"#;

/// The desktop window's right column (U4): from 1100 pt beside the
/// middle, a bot that didn't start in "needs you" with Retry; the
/// reminders with their checks, snoozed an hour, cancelled after a
/// confirmation in the row (no dialog: `Bots` panics on one); narrower,
/// the header's button opens it over the middle.
#[test]
fn desktop_right_column_needs_you_and_reminders() {
    let mut b = Bots::start(true, "Chinese", true);
    std::fs::write(b.session.path("fake/reminders.json"), REMINDERS).unwrap();
    let argv = b.session.path("yonder.argv");
    let ran = |line: &str| std::fs::read_to_string(&argv).unwrap_or_default().lines().any(|l| l == line);
    b.app.wait_for_within("id:panel", SLOW).unwrap();
    b.app.wait_for_within("id:need:flaky", Duration::from_secs(45)).unwrap();
    assert!(b.app.shows("flaky 没起来"), "{:?}", b.app.screen().texts());
    assert!(b.app.shows("等你处理 · 1"));
    // Paused is the owner's choice, not something that needs them.
    assert_eq!(b.app.screen().count("id:need:trainer"), Ok(0));
    b.app.press("id:need-retry:flaky").unwrap();
    b.app.wait_until("yonder bot start flaky", SLOW, |_| ran("bot start flaky")).unwrap();

    b.app.wait_for_within("id:remind:R-0002", Duration::from_secs(45)).unwrap();
    for shown in ["提醒 · 2", "stand up and stretch", "port 8030 back", "curl -sf http://127.0.0.1:8030/health", "检查失败"] {
        assert!(b.app.shows(shown), "{shown:?} in {:?}", b.app.screen().texts());
    }
    assert!(b.app.screen().texts().iter().any(|t| t.starts_with("每天 09:00 · 下次 ")), "{:?}", b.app.screen().texts());
    assert!(b.app.screen().texts().iter().any(|t| t.starts_with("每 5m · 下次 ")), "{:?}", b.app.screen().texts());
    assert_eq!(b.app.screen().count("id:check:R-0002:Failing"), Ok(1));
    assert_eq!(b.app.screen().count("id:check:R-0001:Fine"), Ok(0), "no check, no dot");

    b.app.press("id:remind-snooze:R-0001").unwrap();
    b.app.wait_until("yonder remind snooze", SLOW, |_| ran("remind snooze R-0001 --by 1h")).unwrap();
    // Cancel asks in its row; Keep leaves it, Cancel it cancels it.
    b.app.press("id:remind-cancel:R-0002").unwrap();
    b.app.wait_for_within("id:remind-asking:R-0002", SLOW).unwrap();
    assert!(b.app.shows("取消这条提醒？"));
    b.app.press("id:remind-keep:R-0002").unwrap();
    b.app.wait_for_gone("id:remind-asking:R-0002", SLOW).unwrap();
    assert!(!ran("remind cancel R-0002"));
    b.app.press("id:remind-cancel:R-0002").unwrap();
    b.app.wait_for_within("id:remind-confirm:R-0002", SLOW).unwrap();
    b.app.press("id:remind-confirm:R-0002").unwrap();
    b.app.wait_until("yonder remind cancel", SLOW, |_| ran("remind cancel R-0002")).unwrap();

    // Narrower than 1100: no column; the header's button opens it over.
    b.app.set_viewport(size(px(1000.0), px(800.0))).unwrap();
    b.app.wait_for_gone("id:panel", SLOW).unwrap();
    b.app.press("id:panel-button").unwrap();
    b.app.wait_for_within("id:panel-over", SLOW).unwrap();
    b.app.wait_for("id:need:flaky").unwrap();
    // A pick closes it.
    b.app.press("id:roster:idle").unwrap();
    b.app.wait_for_gone("id:panel-over", SLOW).unwrap();
}
