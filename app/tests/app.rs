//! The app as a person uses it, headless: adding a computer (a test one:
//! SSH here, an isolated herdr-core behind it, never the user's), then
//! working in it.

use herdc_testkit::computer::{self, Options};
use herdc_testkit::Session;
use nsh_core::prelude::{point, px, size};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::{DialogAnswer, Headless, MemoryStorage, TouchAction, TouchPointer};
use std::time::Duration;

const SLOW: Duration = Duration::from_secs(30);

/// The name of a space in the home folder, among the spaces (its mark says
/// the same, before it).
const HOME_SPACE: &str = "text:~ >> nth=1";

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
/// The connect form filled in for `served`, its host key trusted, and
/// Connect pressed.
fn connect(app: &mut Headless, served: &computer::Computer) {
    app.type_text("id:display name", "Studio").unwrap();
    app.type_text("id:computer", "127.0.0.1").unwrap();
    app.type_text("id:user", "me").unwrap();
    app.clear("id:port").unwrap();
    app.type_text("id:port", &served.port.to_string()).unwrap();
    app.type_text("id:password", "open sesame").unwrap();
    connect_answering(app, "Trust", &served.fingerprint);
}

/// Presses `text:Connect` and answers the dialog that comes once the
/// computer said its key, pressing `button`, checking it says `says`:
/// [`answer`] hears only what a step itself shows, not what a wait does.
fn connect_answering(app: &mut Headless, button: &str, says: &str) {
    let before = app.screen().dialogs().len();
    app.answer_dialogs_myself();
    app.press("text:Connect").unwrap();
    app.wait_until(&format!("a dialog saying {says:?}"), SLOW, |s| s.dialogs().get(before).is_some_and(|d| format!("{:?} {:?} {:?}", d.title, d.message, d.buttons).contains(says))).unwrap();
    app.answer_dialog(DialogAnswer::Press(button.to_owned())).unwrap();
}

/// A new app, nothing kept, connecting to `served`.
fn connected(served: &computer::Computer) -> Headless {
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(Vec::<(String, String)>::new()));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:Connect").unwrap();
    connect(&mut app, served);
    app
}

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
    connect(&mut app, &served);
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
    app.drag("id:terminal", point(px(0.0), px(60.0)), Default::default()).unwrap();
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
    // What it said of the copies, put away: it is over the bar.
    while app.screen().count("label:Not now") != Ok(0) {
        app.press("label:Not now").unwrap();
    }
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
    app.drag("id:terminal", point(px(200.0), px(0.0)), Default::default()).unwrap();
    shows_tab(&mut app, 1);
    app.drag("id:terminal", point(px(-200.0), px(0.0)), Default::default()).unwrap();
    shows_tab(&mut app, 2);

    // Files shows the folder the shell is in (written first: the page
    // looks again only every 10 s).
    std::fs::write(session.path("hello.rs"), "fn main() {\n    println!(\"hello from the phone\");\n}\n").unwrap();
    std::fs::write(session.path("notes.md"), "# Read me\n\nSome *words*, and [the code](./hello.rs#L2).\n").unwrap();
    app.press("label:More").unwrap();
    app.press("label:Files").unwrap();
    app.wait_for_within("text:typed-on-the-phone", SLOW).unwrap();
    // A file opens in its language.
    app.wait_for_within("text:hello.rs", SLOW).unwrap();
    app.press("text:hello.rs").unwrap();
    app.wait_until("the file's text", SLOW, |s| s.texts().concat().contains("hello from the phone")).unwrap();
    app.back().unwrap();
    // Markdown is shown as it reads, its source a press away.
    app.wait_for_within("text:notes.md", SLOW).unwrap();
    app.press("text:notes.md").unwrap();
    app.wait_until("the heading", SLOW, |s| s.texts().iter().any(|t| t.trim() == "Read me")).unwrap();
    assert!(!app.screen().texts().concat().contains("# Read me"), "{:?}", app.screen().texts());
    // A link from its folder opens that file.
    app.press("text:the code").unwrap();
    app.wait_until("the linked file", SLOW, |s| s.texts().concat().contains("hello from the phone")).unwrap();
    app.back().unwrap();
    app.wait_until("the heading again", SLOW, |s| s.texts().iter().any(|t| t.trim() == "Read me")).unwrap();
    app.press("id:file-more").unwrap();
    pick(&mut app, "turn");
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

    // Back home, where it was opened from: the spaces. No agents yet; a
    // space opens again.
    app.press("label:Spaces and agents").unwrap();
    app.wait_for_within(HOME_SPACE, SLOW).unwrap();
    app.press("id:tab-agents").unwrap();
    app.wait_for_within("text:Nobody to talk to yet: bots, and the agents running in Herdr, show up here", SLOW).unwrap();
    // Or any terminal, found by its space's name: a tap shows it.
    app.press("label:Jump to a terminal").unwrap();
    app.type_text("id:search", "~").unwrap();
    let first = hc_terminals(&session)[0]["address"].as_str().unwrap_or_default().to_owned();
    app.wait_for_within(&format!("id:jump-{first}"), SLOW).unwrap();
    app.type_text("id:search", "e nothing-is-called-this").unwrap();
    app.wait_for_within("text:No terminal is called that", SLOW).unwrap();
    app.back().unwrap();
    app.press("label:Spaces").unwrap();
    app.press(HOME_SPACE).unwrap();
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
    app.drag("label:Pane size", point(px(-200.0), px(0.0)), Default::default()).unwrap();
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
    // What home's menu had is in Settings.
    app.press("label:Settings").unwrap();
    app.wait_for_within("text:Appearance", SLOW).unwrap();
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
    // In its settings: leaving goes back to the computers, and stays there.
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
    // What goes wrong inside the app is caught there, and seen only here.
    static WRONG: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        if std::thread::current().name() == Some("nsh-engine") {
            WRONG.lock().unwrap().push(p.to_string());
        }
        before(p);
    }));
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
    app.wait_until("its new name kept", SLOW, |_| saved()[0]["name"] == "Mini").unwrap();
    app.wait_for_within("id:home", SLOW).unwrap();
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

    assert_eq!(*WRONG.lock().unwrap(), Vec::<String>::new());
}

/// Trying, Connect says what it does and takes no press; something that
/// never answers is given up on.
#[test]
fn a_computer_that_never_answers_is_given_up_on() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(Vec::<(String, String)>::new()));
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:Connect").unwrap();
    app.type_text("id:computer", "127.0.0.1").unwrap();
    app.type_text("id:user", "me").unwrap();
    app.clear("id:port").unwrap();
    app.type_text("id:port", &silent.local_addr().unwrap().port().to_string()).unwrap();
    app.type_text("id:password", "nope").unwrap();
    app.press("text:Connect").unwrap();
    app.wait_for("text:Reaching the computer…").unwrap();
    assert!(!app.screen().enabled("text:Reaching the computer…").unwrap());
    app.wait_for_within("text:127.0.0.1 doesn't answer.", SLOW).unwrap();
    assert!(app.screen().enabled("text:Connect").unwrap());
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

    // A wrong password is said so, at once.
    connect_answering(&mut app, "Trust", &served.fingerprint);
    app.wait_for_within("text:Wrong user name or password.", SLOW).unwrap();

    app.clear("id:password").unwrap();
    app.type_text("id:password", "open sesame").unwrap();
    connect_answering(&mut app, "Trust", &served.fingerprint);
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

    // Among the spaces, one's handle drags it below the next.
    app.press("label:New").unwrap();
    pick(&mut app, "terminal");
    shows_tab(&mut app, 2);
    app.press("label:Spaces and agents").unwrap();
    app.press("label:Spaces").unwrap();
    app.long_press(HOME_SPACE).unwrap();
    pick(&mut app, "rename");
    app.wait_for_within("text:Rename space", SLOW).unwrap();
    app.type_text("id:prompt", "first space").unwrap();
    app.press("text:OK").unwrap();
    app.press("label:New space").unwrap();
    app.wait_until("a second space", SLOW, |_| hc_terminals_of(&session, "two") == 3).unwrap();
    app.press("label:Spaces and agents").unwrap();
    app.press("label:Spaces").unwrap();
    let order = |screen: &nsh_testing::Screen| {
        let texts = screen.texts();
        (texts.iter().rposition(|t| *t == "first space"), texts.iter().rposition(|t| *t == "~"))
    };
    app.wait_until("both spaces listed", SLOW, |s| matches!(order(s), (Some(a), Some(b)) if a < b)).unwrap();
    // Handles only show while reordering, from a space's menu.
    assert_eq!(app.screen().count("label:Move first space"), Ok(0));
    app.long_press("text:first space").unwrap();
    pick(&mut app, "reorder");
    app.wait_for("label:Done").unwrap();
    app.drag("label:Move first space", point(px(0.0), px(80.0)), Default::default()).unwrap();
    app.wait_until("the first space below the second", SLOW, |s| matches!(order(s), (Some(a), Some(b)) if a > b)).unwrap();
    app.press("label:Done").unwrap();
    app.wait_for("label:New space").unwrap();

    // Held, a space renames: home and the computer have the new name.
    app.long_press(HOME_SPACE).unwrap();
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
fn an_agent_s_row_held_offers_to_stop_it_and_that_is_asked() {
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
        "agents": [agent], "focused": null,
        "terminals": [{ "address": "t1", "state": "live", "status": "working", "title": "Fix the build", "program": { "key": "codex", "name": "Codex" }, "labels": { "herdr.space": "s1" } }],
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

    assert!(app.screen().dialogs().is_empty());
    answer(&mut app, "Cancel", "Stop this agent?");
    app.long_press("id:talk:t1").unwrap();
    pick(&mut app, "kill");
    app.wait_until("asked to stop it", SLOW, |s| s.dialogs().len() == 1).unwrap();
    app.wait_for("id:talk:t1").unwrap();
}

/// A Pi as far as a phone can tell: it says it is Pi and how it is, and
/// keeps its session in a file as Pi does. A line said to it is a turn
/// (a step, then words); `ask` asks in its terminal until answered; `slow`
/// works until a key comes (Esc, stopping it).
/// Pi as far as the conversation sees it: its session written as it is
/// told things, its status said; `/tree` drawn as Pi draws it (its
/// count, `[user]` on Ctrl+U, `› ` the one chosen, "Summarize branch?",
/// the message back in its field between rules, out on Ctrl+C), going
/// back to before the one chosen; `/name` names the session. `going`
/// works till a file `.done` beside its session is there; `link` writes
/// a file and links to it. What begins with `today` is written with the
/// time it is, the rest all at one.
const FAKE_PI: &str = r#"f="$HOME/.pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl"
u="$f.yours"
mkdir -p "${f%/*}"
printf '{"type":"session","id":"s"}\n' > "$f"
: > "$u"
tell() { [ -n "$OSC7577_TOKEN" ] || return 0; command -v shasum >/dev/null && sum='shasum -a 256' || sum=sha256sum
  b="pid=$$:time=$(date +%s):argv=$(printf pi | base64),$(printf %s --session | base64),$(printf %s "$1" | base64)"
  printf '\033]7577;%s:mac=%s\033\\' "$b" "$(printf '%s:%s' "$b" "$OSC7577_TOKEN" | $sum | cut -d' ' -f1)"; }
id=${f##*_}; tell "${id%.jsonl}"
trap '' INT
n=0; p=""
rule=────────────────
# At work its screen is drawn again: nothing over its field yet.
say() { printf '\033]7501;state=%s:app=pi\033\\' "$1"; [ "$1" != working ] || printf '\033[2J\033[H\n── ⠼ Working ──────\n\n%s\n~/fake\n' "$rule"; }
add() { n=$((n+1)); printf '{"type":"message","id":"e%s","parentId":"%s","timestamp":"%s","message":%s}\n' "$n" "$p" "${ts:-2026-11-05T17:59:34.063Z}" "$1" >> "$f"; p="e$n"; }
you() { printf 'e%s|%s|%s\n' "$((n+1))" "$p" "$1" >> "$u"; add "{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"$1\"}]}"; }
key() { dd bs=1 count=1 2>/dev/null; }
on=fake/model-x; hard=high
field() { printf '%s\n\n%s\n~/fake\n↑1 ↓2 12.5%%/400k (auto)   %s • %s\n' "$rule" "$rule" "$on" "$hard"; }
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
# A choice as Pi's question extension asks it (its terminal takes keys and
# echoes none before it says it asks): a digit chooses, or goes to
# the last line, for words, the arrows anywhere; else they are passed over; Enter takes
# the line it is on.
pick() {
  q=$n
  add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"q'"$n"'","name":"ask_user_question","arguments":{"questions":[{"question":"Which fruit?","header":"Fruit","options":[{"label":"Apple","description":"A red one"},{"label":"Banana","description":"A long one"}],"multiSelect":false}]}}]}'
  stty -icanon -echo -icrnl min 1 time 0; say blocked; at=1; own=""; chosen=""
  while [ -z "$chosen" ]; do
    m1=' '; m2=' '; m3=' '; eval "m$at='❯'"
    printf '\033[2J\033[H Which fruit?\n%s 1. Apple\n     A red one\n%s 2. Banana\n     A long one\n%s 3. %s\n' "$m1" "$m2" "$m3" "${own:-Type something.}"
    k=$(key); [ "$k" != "$(printf '\033')" ] || k=$(key)$(key)
    case "$at$k" in
      ?"[A"|?OA) at=$((at-1));; ?"[B"|?OB) at=$((at+1));;
      "3$(printf '\r')") chosen=$own;; 3*) own="$own$k";;
      "1$(printf '\r')"|[12]1) chosen=Apple;; "2$(printf '\r')"|[12]2) chosen=Banana;; [12]3) at=3;;
    esac
  done
  stty icanon echo icrnl; printf '\033[2J\033[H'
  add "{\"role\":\"toolResult\",\"toolCallId\":\"q$q\",\"content\":[{\"type\":\"text\",\"text\":\"User has answered your questions: \\\"Which fruit?\\\"=\\\"$chosen\\\". You can now continue.\"}]}"; reply "You chose $chosen"; say idle
}
# Two questions as the same extension asks them (2.16.0, 2027-01-01): the
# second takes several, each number a tick; `Submit` leads on, and all is
# sent from a page of its own.
survey() {
  q=$n
  add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"q'"$n"'","name":"ask_user_question","arguments":{"questions":[{"question":"Which fruit?","header":"Fruit","multiSelect":false,"options":[{"label":"Apple","description":"A red one"},{"label":"Banana","description":"A long one"}]},{"question":"Which extras?","header":"Extras","multiSelect":true,"options":[{"label":"Nuts","description":"Crunchy"},{"label":"Honey","description":"Sweet"},{"label":"Cream","description":"Rich"}]}]}}]}'
  stty -icanon -echo -icrnl min 1 time 0; say blocked; tab=1; at=1; own=""; fruit=""; b1=' '; b2=' '; b3=' '
  while [ $tab -lt 4 ]; do
    m1=' '; m2=' '; m3=' '; m4=' '; m5=' '; eval "m$at='❯'"
    case $tab in
      1) printf '\033[2J\033[H Which fruit?\n%s 1. Apple\n     A red one\n%s 2. Banana\n     A long one\n%s 3. Type something.\n' "$m1" "$m2" "$m3";;
      2) printf '\033[2J\033[H Which extras?\n%s 1. [%s] Nuts\n  Crunchy\n%s 2. [%s] Honey\n  Sweet\n%s 3. [%s] Cream\n  Rich\n%s 4. [ ] %s\n%s Submit\n' "$m1" "$b1" "$m2" "$b2" "$m3" "$b3" "$m4" "${own:-Type something.}" "$m5";;
      3) printf '\033[2J\033[H Review your answers\n Ready to submit your answers?\n%s 1. Submit answers\n%s 2. Cancel\n' "$m1" "$m2";;
    esac
    k=$(key); [ "$k" != "$(printf '\033')" ] || k=$(key)$(key)
    case "$tab$at$k" in
      ??"[A"|??OA) at=$((at-1));; ??"[B"|??OB) at=$((at+1));;
      1[12]1) fruit=Apple; tab=2; at=1;; 1[12]2) fruit=Banana; tab=2; at=1;;
      24"$(printf '\r')") ;; 24*) own="$own$k";;
      2[1235][123]) eval "was=\$b$k"; [ "$was" = ' ' ] && was='✔' || was=' '; eval "b$k='$was'";;
      25"$(printf '\r')") tab=3; at=1;;
      31"$(printf '\r')") tab=4;;
    esac
  done
  stty icanon echo icrnl; printf '\033[2J\033[H'; extras=""; [ "$b1" = ' ' ] || extras="Nuts, "; [ "$b2" = ' ' ] || extras="${extras}Honey, "; [ "$b3" = ' ' ] || extras="${extras}Cream, "; [ -n "$own" ] || extras=${extras%, }
  add "{\"role\":\"toolResult\",\"toolCallId\":\"q$q\",\"content\":[{\"type\":\"text\",\"text\":\"User has answered your questions: \\\"Which fruit?\\\"=\\\"$fruit\\\". \\\"Which extras?\\\"=\\\"$extras$own\\\". You can now continue.\"}]}"; reply "Noted it all"; say idle
}
reply() { add "{\"role\":\"assistant\",\"stopReason\":\"${2:-stop}\",\"usage\":{\"totalTokens\":$((50000+n))},\"content\":[{\"type\":\"text\",\"text\":\"$1\"}]}"; }
# What a step printed, on a ground of its own, as Pi draws it.
step() { for l in "$@"; do printf '\033[48;2;37;65;49m%s\033[K\033[0m\n' "$l"; done; }
say idle
printf ' Said before\n'
field
while IFS= read -r m; do
  case "$m" in today*) ts=$(date -u +%Y-%m-%dT%H:%M:%S.)$(printf %03d "$n")Z;; *) ts="";; esac
  case "$m" in
    ask) you ask; reply "Which one?"; say blocked; printf 'Pick one:\n> yes\n  no\n'; IFS= read -r a; reply Answered; say idle;;
    pick) you pick; pick;;
    survey) you survey; survey;;
    allow) you allow; stty -icanon -echo -icrnl min 1 time 0; say blocked; printf 'Allow it?\n> 1. Yes\n  2. No\n'; while [ "$(key)" != "$(printf '\r')" ]; do :; done; stty icanon echo icrnl; reply Allowed; say idle;;
    going) you going; say working; printf '\033[2J\033[H Writing the plan\n\n── ⠼ Working ──────\n\n%s\n~/fake\n' "$rule"; while [ ! -e "$f.done" ]; do sleep 0.1; done; rm "$f.done"; reply Planned; say idle;;
    plan) printf '\033[2J\033[H Planned\n\n\n plan\n\n── ⠼ Working ──────\n\n%s\n~/fake\n' "$rule"; you plan; say working; while [ ! -e "$f.more" ]; do sleep 0.1; done; rm "$f.more"; printf '\033[2J\033[H Planned\n\n\n plan\n\n A second plan\n\n── ⠼ Working ──────\n\n%s\n~/fake\n' "$rule"; while [ ! -e "$f.done" ]; do sleep 0.1; done; rm "$f.done"; reply "Planned again"; say idle;;
    steps) you steps; say working; i=0; while [ $i -lt 40 ]; do i=$((i+1)); reply "Step $i of it" toolUse; done; while [ ! -e "$f.done" ]; do sleep 0.1; done; rm "$f.done"; reply "All steps taken"; say idle;;
    much) you much; say working; i=0; while [ $i -lt 900 ]; do i=$((i+1)); printf '{"type":"custom","id":"x%s-%s","parentId":"%s"}\n' "$n" "$i" "$p"; p="x$n-$i"; done >> "$f"; reply "That was much"; say idle;;
    fails) you fails; say working; add '{"role":"assistant","stopReason":"error","errorMessage":"You hit your usage limit","content":[]}'; say error;;
    slow) stty -icanon -echo min 1 time 0; you slow; say working; dd bs=1 count=1 >/dev/null 2>&1; stty icanon echo; reply "" aborted; say idle;;
    /tree) tree;;
    "/model fake/"*) on="(fake) ${m#/model fake/}"; printf '\033[2J\033[H Model: %s\n' "${m#/model fake/}";;
    "/model "*) printf ' Error: no such model\n';;
    /thinking\ *) hard=${m#/thinking }; printf '\033[2J\033[H Thinking level: %s\n' "$hard";;
    /model) stty -icanon -echo -icrnl min 1 time 0; at=one
      while :; do
        a='  '; b='  '; [ $at = one ] && a='→ ' || b='→ '
        printf '\033[2J\033[H Said before\n%s\nPick a model\n%sfake/one\n%sfake/two\n  (1/2)\n%s\n~/fake\n' "$rule" "$a" "$b" "$rule"
        k=$(dd bs=8 count=1 2>/dev/null)
        case "$k" in "$(printf '\033')") back=""; break;; "$(printf '\r')") back="Now on fake/$at"; break;; *B) at=two;; *A) at=one;; esac
      done
      stty icanon echo icrnl; printf '\033[2J\033[H Said before\n%s\n' "$back";;
    edits) you edits; say working
       add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"d1","name":"edit","arguments":{"path":"/x/src/a.rs","edits":[{"oldText":"one\ntwo","newText":"one\nthree\nfour"}]}},{"type":"toolCall","id":"d2","name":"write","arguments":{"path":"/x/b.md","content":"hello there"}},{"type":"toolCall","id":"d3","name":"edit","arguments":{"path":"/x/c.rs","edits":[{"oldText":"q","newText":"r"}]}}]}'
       add '{"role":"toolResult","toolCallId":"d1","content":[{"type":"text","text":"ok"}]}'; add '{"role":"toolResult","toolCallId":"d2","content":[{"type":"text","text":"ok"}]}'; add '{"role":"toolResult","toolCallId":"d3","isError":true,"content":[{"type":"text","text":"no match"}]}'
       reply "Edited them"; say idle;;
    remind) add '{"role":"user","content":[{"type":"text","text":"[yonder kind=remind id=R-0004 trigger=time due=x]\ndrink water"}]}'; reply "Noted";;
    posts) add '{"role":"user","content":[{"type":"text","text":"[yonder kind=message id=7 at=2026-11-05T17:59:34Z via=wechat from=owner]\nbuy milk\n[yonder kind=remind id=R-0004 trigger=time due=2026-11-05T17:59:34Z]\nread the news\n\nHow to do it, as /tmp/r.md says now:\n\n## Look at the front page"}]}'; reply "Milk and news";;
    came) add '{"role":"user","content":[{"type":"text","text":"[yonder kind=wait id=W-0001 end=came at=2026-11-05T17:59:34Z]\nIt has come: the release is out\nYou were to: tell the owner"}]}'; say idle;;
    link) printf '# Linked here\n' > "$HOME/linked notes.md"; reply "See [the notes](file://$HOME/linked%20notes.md#L1).";;
    note) reply "See [the note](file://$HOME/vault/wiki/linked.md).";;
    names) mkdir -p "$HOME/named"; printf 'one\ntwo\n' > "$HOME/named/plan-of-it.txt"
       add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"n1","name":"write","arguments":{"path":"'"$HOME"'/named/plan-of-it.txt","content":"x"}},{"type":"toolCall","id":"n2","name":"bash","arguments":{"command":"ls"}}]}'
       add '{"role":"toolResult","toolCallId":"n1","content":[{"type":"text","text":"ok"}]}'; add '{"role":"toolResult","toolCallId":"n2","content":[{"type":"text","text":"ok"}]}'
       reply 'Wrote `plan-of-it.txt:2`, not `gone-from-here.md`; drew `~/named/drawn.png`; run `ls -l`.';;
    looks) you looks; say working
       add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"thinking","thinking":"**Weighing it**\n\nThe left one is heavier."},{"type":"toolCall","id":"l1","name":"read","arguments":{"path":"/x/shot.png"}}]}'
       pic=$(base64 < "$HOME/icon.png" | tr -d '\n'); add '{"role":"toolResult","toolCallId":"l1","content":[{"type":"text","text":"Read image file"},{"type":"image","mimeType":"image/png","data":"'"$pic"'"}]}'
       i=0; while [ $i -lt 5 ]; do i=$((i+1)); add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"l2'$i'","name":"bash","arguments":{"command":"step '$i'"}}]}'; [ $i = 5 ] || add '{"role":"toolResult","toolCallId":"l2'$i'","content":[{"type":"text","text":"ok"}]}'; done
       printf '\033[2J\033[H'; step ' Elapsed 21.0s'; printf '\n── ⠼ Working ──────\n\n%s\n~/fake\n' "$rule"
       while [ ! -e "$f.done" ]; do sleep 0.1; done; rm "$f.done"; add '{"role":"toolResult","toolCallId":"l25","content":[{"type":"text","text":"ok"}]}'; reply "It is the left one"; say idle;;
    digs) you digs; say working; reply "Looking for where it starts." toolUse; k=0
       for c in 'cd /home/me/work/yonder; grep -rn started crates | head -20' '. ./env.sh && cargo test -q -p yonder-core shifts'; do k=$((k+1)); add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"g'$k'","name":"bash","arguments":{"command":"'"$c"'"}}]}'; add '{"role":"toolResult","toolCallId":"g'$k'","content":[{"type":"text","text":"ok"}]}'; done
       add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"g3","name":"grep","arguments":{"pattern":"keep_up"}},{"type":"toolCall","id":"g4","name":"read","arguments":{"path":"/home/me/work/yonder/crates/yonder-core/src/daemon.rs"}}]}'
       add '{"role":"toolResult","toolCallId":"g3","content":[{"type":"text","text":"ok"}]}'; add '{"role":"toolResult","toolCallId":"g4","content":[{"type":"text","text":"ok"}]}'
       over() { printf '\033[2J\033[H Looking for where it starts.\n\n'; step ' $ grep -rn started crates' '' ' left over by a tool' ' Took 0.0s'; printf '\n %s\n\n' "$1"; }
       under() { printf '── ⠼ Working ──────\n\n%s\n~/fake\n' "$rule"; }
       till() { i=0; while [ ! -e "$f.$1" ] && [ $i -lt $2 ]; do i=$((i+1)); sleep 0.1; done; rm -f "$f.$1"; }
       over 'Reading how'; under; till more 80
       over 'Reading how it keeps up.'; under; sleep 0.5
       over 'Reading how it keeps up.'; step ' $ sed -n 1,9p daemon.rs' ' and more left over'; under; till wrote 30
       reply "Reading how it keeps up." toolUse; till done 80; reply "It starts in \`daemon.rs\`."; say idle;;
    numbers) you numbers; reply 'Shall `R-0001` go on? Of Q-0001, **J-0001** and W-0009.';;
    told) t='<hc from=\"t9 ivy\">all done</hc>'; printf 'e%s|%s|%s\n' "$((n+1))" "$p" "ivy" >> "$u"; add "{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"$t\"}]}"; reply "Thanks ivy";;
    long) you long; say working; t='It begins `tail_f`'; i=0; while [ $i -lt 60 ]; do i=$((i+1)); t="$t\\n\\nLine $i of it"; done; reply "$t"; say idle;;
    /name\ *) printf '{"type":"session_info","id":"i%s","parentId":"%s","name":"%s"}\n' "$n" "$p" "${m#/name }" >> "$f";;
    *) you "$m"; say working
       add '{"role":"assistant","stopReason":"toolUse","content":[{"type":"toolCall","id":"c1","name":"bash","arguments":{"command":"echo hi"}}]}'
       add '{"role":"toolResult","toolCallId":"c1","content":[{"type":"text","text":"hi"}]}'
       reply "Done with $m"; say idle;;
  esac
  field
done"#;

/// Yonder on the test computer, as a worker's template runs it (the
/// conversation is read and told there, `yonder feed`): the one built
/// beside the app (`cargo build -p yonder-cli`, as check.sh does first).
fn yonder_on(session: &Session) {
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    assert!(bin.exists(), "{} isn't built: cargo build -p yonder-cli", bin.display());
    let templates = session.root.join("config/herdr-core/templates");
    std::fs::create_dir_all(&templates).unwrap();
    std::fs::write(templates.join("scout.md"), format!("---\nname: scout\ndescription: looks\ncommand: exec '{}' worker exec scout\n---\n", bin.display())).unwrap();
    // Its daemon tells nothing on this Mac's own desktop.
    std::fs::create_dir_all(session.path(".yonder")).unwrap();
    std::fs::write(session.path(".yonder/config.toml"), "").unwrap();
}

/// An agent in a space of its own on the test core, started from
/// another screen (as Herdr would) running `script`: its address.
fn agent_in_a_space(runtime: &tokio::runtime::Runtime, session: &std::sync::Arc<Session>, script: &str) -> String {
    use herdc_engine::{Engine, Options as Screen};
    runtime.block_on(async {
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
        let made = screen.run("space.new", serde_json::json!({"argv": ["sh", "-c", script]})).await.unwrap();
        let address = made["terminal"].as_str().unwrap().to_owned();
        screen.close();
        address
    })
}

/// A shell in a new tab of space `space`.
fn tab_in(runtime: &tokio::runtime::Runtime, session: &std::sync::Arc<Session>, space: &str) {
    use herdc_engine::{Engine, Options as Screen, View};
    async fn sees(screen: &Engine, what: &str, is: impl Fn(&View) -> bool) {
        let mut watch = screen.watch();
        tokio::time::timeout(SLOW, async {
            while !is(&watch.borrow_and_update()) {
                watch.changed().await.unwrap();
            }
        }).await.unwrap_or_else(|_| panic!("{what} not in {:?}", screen.watch().borrow().spaces));
    }
    runtime.block_on(async {
        let start = || {
            let made = session.clone();
            Engine::start(std::sync::Arc::new(move || {
                let session = made.clone();
                Box::pin(async move { Ok(session.connect().await) })
            }), Screen { size: Some((80, 30)), ..Default::default() })
        };
        let screen = start();
        sees(&screen, space, |v| v.spaces.iter().any(|s| s.id == space)).await;
        let made = screen.run("tab.new", serde_json::json!({"space": space, "argv": ["sh", "-c", "sleep 600"]})).await.unwrap();
        // Closed before it is kept, the space would go with its other tab,
        // until the terminal left over is found: seen by another, it is kept.
        let other = start();
        let tab = made["tab"].as_str().unwrap();
        sees(&other, tab, |v| v.spaces.iter().any(|s| s.id == space && s.tabs.iter().any(|t| t.id == tab))).await;
        screen.close();
        other.close();
    })
}

/// A Pi agent, tapped in the Agents list, opens as a conversation (S1;
/// a bot is on the home page too, see the test after this one): what was said
/// and done, its step, its question; its terminal a press away.
#[test]
fn a_pi_agent_is_talked_to_as_a_conversation() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);

    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();

    // Its session, read: empty yet. Said to, the words wait, then show
    // as it wrote them down, with the step it took and the time.
    app.wait_for_within("id:conversation", SLOW).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.press("id:add").unwrap();
    app.wait_for_within("id:pick-picture", SLOW).unwrap();
    app.wait_for_within("id:pick-phrases", SLOW).unwrap();
    app.back().unwrap();
    app.wait_until("the sheet gone", SLOW, |s| s.count("id:pick-picture") == Ok(0)).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Sending…", SLOW).unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    app.wait_until("no longer waiting", SLOW, |s| s.count("text:Sending…") == Ok(0) && s.count("text:Sent") == Ok(0)).unwrap();
    // 2026-11-05T17:59:34Z, in this machine's zone (as the app shows it).
    app.wait_for(&format!("text:{}", local_time(1_793_901_574))).unwrap();
    // Over the field: Pi's model and thinking, as its status line says,
    // and the tokens its context holds, as its last answer did (written as
    // its 3rd entry); not how full it is.
    app.wait_for_within("text:model-x · High", SLOW).unwrap();
    app.wait_until("its tokens by its name", SLOW, |s| s.texts().iter().any(|t| t.ends_with(" · 50,003 tokens"))).unwrap();
    assert_eq!(app.screen().count("text:Context 13%"), Ok(0));
    // Its terminal, a press away, and back.
    // The conversation stays under it, not shown, and is not made again.
    let said = app.screen().id("text:Done with hello").unwrap();
    app.press("label:Show the terminal").unwrap();
    app.wait_for_within("id:terminal", SLOW).unwrap();
    assert_eq!(app.screen().count("text:Done with hello"), Ok(0));
    app.press("label:Show the conversation").unwrap();
    assert_eq!(app.screen().id("text:Done with hello"), Ok(said));
    app.wait_until("the conversation again", SLOW, |s| s.count("id:terminal") == Ok(0)).unwrap();
    // The turn done: its last words, the way there folded; opened, its
    // step, whole, there under it.
    assert_eq!(app.screen().count("label:bash echo hi"), Ok(0), "folded");
    app.press("label:ran 1 command").unwrap();
    app.wait_for_within("id:step-input", SLOW).unwrap();
    app.wait_until("what it gave back", SLOW, |s| s.count("id:step-result") == Ok(1) && s.count("text:hi") == Ok(1)).unwrap();
    app.press("label:bash echo hi").unwrap();
    app.wait_until("the step put away", SLOW, |s| s.count("id:step-input") == Ok(0) && s.count("label:bash echo hi") == Ok(1)).unwrap();
    app.press("label:ran 1 command").unwrap();
    app.wait_until("all of it folded", SLOW, |s| s.count("label:bash echo hi") == Ok(0)).unwrap();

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

    // One it offers answers for: they are pressed; words of one's own go
    // where they are written, not to the answer its marker is on.
    for (own, chose) in [(false, "text:You chose Banana"), (true, "text:You chose mango")] {
        app.type_text("id:talk", "pick").unwrap();
        app.press("label:Send").unwrap();
        app.wait_for_within("id:options", SLOW).unwrap();
        app.wait_for("text:Which fruit?").unwrap();
        app.wait_for("text:A long one").unwrap();
        assert_eq!(app.screen().count("id:question"), Ok(0));
        if own {
            app.type_text("id:talk", "mango").unwrap();
            app.press("label:Send").unwrap();
        } else {
            app.press("id:option:2").unwrap();
        }
        app.wait_for_within(chose, SLOW).unwrap();
        app.wait_until("not asking", SLOW, |s| s.count("id:asked") == Ok(0)).unwrap();
    }

    // One that takes no words: Enter, which would say yes, isn't pressed.
    app.type_text("id:talk", "allow").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("id:question", SLOW).unwrap();
    app.type_text("id:talk", "not now").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("back in the field", SLOW, |s| s.input_text("id:talk").ok().flatten() == Some("not now")).unwrap();
    assert_eq!((app.screen().count("id:question"), app.screen().count("text:Allowed")), (Ok(1), Ok(0)));
    app.clear("id:talk").unwrap();
    app.press("label:Enter").unwrap();
    app.wait_for_within("text:Allowed", SLOW).unwrap();
}

/// Its turn going on, stopped, a picture, and a message of yours edited.
#[test]
fn a_pi_agent_works_is_stopped_and_goes_back() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);

    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();

    // Working, what its screen shows of the turn, not written down yet,
    // shows under it; done, its words, and that goes.
    app.type_text("id:talk", "going").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Writing the plan", SLOW).unwrap();
    assert_eq!(app.screen().count("id:going"), Ok(1));
    assert_eq!(app.screen().count("text:Planned"), Ok(0), "not written down yet");
    std::fs::write(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl.done"), "").unwrap();
    app.wait_for_within("text:Planned", SLOW).unwrap();
    app.wait_until("no longer going", SLOW, |s| s.count("id:going") == Ok(0)).unwrap();

    // Nothing written yet: its screen has only the answer before and the
    // message, which show above already.
    app.type_text("id:talk", "plan").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:/Working/", SLOW).unwrap();
    let again = app.wait_until("said twice", Duration::from_secs(4), |s| s.count("id:going") != Ok(0));
    assert!(again.is_err(), "{:?}", app.screen().texts());
    std::fs::write(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl.more"), "").unwrap();
    app.wait_for_within("text:/A second plan/", SLOW).unwrap();
    assert_eq!((app.screen().count("text:/^ ?Planned$/"), app.screen().count("text:/^ ?plan$/")), (Ok(1), Ok(1)));
    std::fs::write(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl.done"), "").unwrap();
    app.wait_for_within("text:Planned again", SLOW).unwrap();

    // Working, it is stopped from here.
    app.type_text("id:talk", "slow").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("id:stop", SLOW).unwrap();
    app.press("id:stop").unwrap();
    app.wait_for_within("text:Stopped", SLOW).unwrap();

    // A picture goes beside it and shows over the field, none of its path
    // among the words; taken out, or sent with them.
    let shot = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/picture.png")).unwrap();
    let picked = shot.clone();
    app.on_pick(move |_| vec![nsh_core::picker::PickedFile::new("shot.png", "image/png", nsh_core::ImageData::new(picked.clone()))]);
    let words = |s: &nsh_testing::Screen| s.input_text("id:talk").ok().flatten().unwrap_or_default().to_owned();
    app.type_text("id:talk", "look").unwrap();
    app.press("id:add").unwrap();
    pick(&mut app, "picture");
    app.wait_for_within("id:attached", SLOW).unwrap();
    assert_eq!(words(app.screen()), "look");
    app.press("id:detach").unwrap();
    app.wait_until("taken out", SLOW, |s| s.count("id:attached") == Ok(0) && words(s) == "look").unwrap();
    app.press("id:add").unwrap();
    pick(&mut app, "picture");
    app.wait_for_within("id:attached", SLOW).unwrap();

    // A message of yours, edited: its words in the field, and let go,
    // what was written before back.
    app.long_press("text:hello").unwrap();
    pick(&mut app, "edit");
    app.wait_for_within("id:editing", SLOW).unwrap();
    assert_eq!(app.screen().input_text("id:talk").unwrap(), Some("hello"));
    // (`/model` would be what it is changed to.)
    let _ = app.press("id:model");
    app.wait(Duration::from_millis(500)).unwrap();
    assert_eq!(app.screen().count("id:editing"), Ok(1));
    app.press("id:unedit").unwrap();
    app.wait_until("what was written, back", SLOW, |s| words(s) == "look" && s.count("id:attached") == Ok(1) && s.count("id:editing") == Ok(0)).unwrap();
    // Sent edited: Pi back to before it, by its keys, then the words, and
    // the conversation goes on from there (what came after it, left).
    app.long_press("text:hello").unwrap();
    pick(&mut app, "edit");
    app.wait_for_within("id:editing", SLOW).unwrap();
    app.clear("id:talk").unwrap();
    app.type_text("id:talk", "hello again").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello again", SLOW).unwrap();
    app.wait_until("the branch left", SLOW, |s| s.count("text:Planned") == Ok(0) && s.count("text:Done with hello") == Ok(0) && s.count("id:editing") == Ok(0)).unwrap();
}

/// Pi's commands, another agent's words, and its question while the
/// person is elsewhere: a note, tapped, is its conversation again.
#[test]
fn a_pi_agent_is_given_commands_and_asks_from_afar() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);

    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();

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
    app.wait_for("text:ivy").unwrap();
    assert_eq!(app.screen().count("id:told-all"), Ok(0));
    app.press("label:From ivy: all done").unwrap();
    app.wait_for_within("id:told-all", SLOW).unwrap();
    assert_eq!(app.screen().count("text:<hc from=\"t9 ivy\">all done</hc>"), Ok(0), "not the person's bubble");

    // Asking while the person is elsewhere: a note at the top says so,
    // and a tap on it is its conversation again.
    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    app.wait(Duration::from_millis(800)).unwrap();
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "ask" })).await.unwrap();
    });
    app.wait_for_within("label:Pi needs you, ~ / 1", SLOW).unwrap();
    app.press("label:Pi needs you, ~ / 1").unwrap();
    app.wait_for_within("id:asked", SLOW).unwrap();
    app.wait_until("the note gone", SLOW, |s| s.count("label:Pi needs you, ~ / 1") == Ok(0)).unwrap();
}

/// The files a Pi agent links to and names open.
#[test]
fn what_a_pi_agent_names_opens() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);

    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();

    // A file on its computer it links to opens here, in Files.
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "link" })).await.unwrap();
    });
    app.wait_for_within("text:the notes", SLOW).unwrap();
    app.press("text:the notes").unwrap();
    // At the line linked: its source, not the preview.
    app.wait_for_within("text:# Linked here", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();

    // So does one it only names, as code: the one it wrote by that name;
    // none there, that is said. What it did is counted.
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "names" })).await.unwrap();
    });
    app.wait_for_within("text:plan-of-it.txt:2", SLOW).unwrap();
    app.wait_for_within("label:edited 1 file, ran 1 command", SLOW).unwrap();
    app.press("text:gone-from-here.md").unwrap();
    app.wait_for_within("text:No such file on its computer", SLOW).unwrap();
    app.press("text:plan-of-it.txt:2").unwrap();
    app.wait_for_within("text:/two/", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    // A picture is shown, not its bytes.
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/picture.png"), session.path("named/drawn.png")).unwrap();
    app.press("text:~/named/drawn.png").unwrap();
    app.wait_for_within("id:picture", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
}

/// While it works, its last steps show by themselves, the one going on
/// turning, not what a tool prints on its screen; done, all of it is a line,
/// opened on what it thought and the pictures it looked at.
#[test]
fn its_steps_show_as_it_works_and_fold_to_a_line() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/picture.png"), session.path("icon.png")).unwrap();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "looks").unwrap();
    app.press("label:Send").unwrap();

    app.wait_for_within("label:bash step 5", SLOW).unwrap();
    let shown = |s: &nsh_testing::Screen| (1..=5).map(|n| s.count(&format!("label:bash step {n}")).unwrap_or(9)).collect::<Vec<_>>();
    assert_eq!(shown(app.screen()), [0, 1, 1, 1, 1], "the last four");
    app.wait(Duration::from_millis(1500)).unwrap();
    assert!(!app.screen().texts().concat().contains("Elapsed"), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("text:/Working ·|Working…/"), Ok(0), "its steps say so");
    // Pressed, those before them too.
    app.press("label:ran 5 commands, read 1 file").unwrap();
    app.wait_until("all its steps", SLOW, |s| shown(s) == [1; 5] && s.count("label:Thinking Weighing it") == Ok(1)).unwrap();
    app.press("label:bash step 1").unwrap();
    app.wait_for_within("id:step-result", SLOW).unwrap();

    std::fs::write(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl.done"), "").unwrap();
    app.wait_for_within("text:It is the left one", SLOW).unwrap();
    app.wait_until("folded", SLOW, |s| shown(s) == [0; 5] && s.count("label:ran 5 commands, read 1 file") == Ok(1)).unwrap();
    app.press("label:ran 5 commands, read 1 file").unwrap();
    app.wait_for_within("label:Thinking Weighing it", SLOW).unwrap();
    // The one opened as it worked still is.
    assert_eq!(app.screen().count("id:step-result"), Ok(1));
    app.press("label:Thinking Weighing it").unwrap();
    app.wait_until("what it thought", SLOW, |s| s.texts().concat().contains("The left one is heavier.")).unwrap();
    app.press("label:read /x/shot.png").unwrap();
    app.wait_for_within("id:thumb", SLOW).unwrap();
    app.press("id:thumb").unwrap();
    app.wait_for_within("id:picture", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
}

/// Its steps done and its next words not begun, its screen still has what
/// they printed: none of that shows as its words.
#[test]
fn what_it_writes_shows_as_it_does_and_what_a_tool_left_does_not() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "digs").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:daemon.rs", SLOW).unwrap();
    // A command by what it does, a file by its name.
    assert_eq!((app.screen().count("text:grep -rn started crates | head -20"), app.screen().count("text:~/work/yonder/crates/yonder-core/src")), (Ok(1), Ok(1)));
    // Few enough to show by themselves, they are put away by a press all
    // the same, and back by another.
    let step = "text:grep -rn started crates | head -20";
    app.press("label:/ran 2 commands/").unwrap();
    app.wait_until("put away", SLOW, |s| s.count(step) == Ok(0)).unwrap();
    app.press("label:/ran 2 commands/").unwrap();
    app.wait_until("back", SLOW, |s| s.count(step) == Ok(1)).unwrap();
    // What it says after a step, as it says it.
    let next = |to: &str| std::fs::write(session.path(format!(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl.{to}")), "").unwrap();
    app.wait_for_within("text:Reading how", SLOW).unwrap();
    assert_eq!(app.screen().count("id:going"), Ok(1));
    // What is sent meanwhile waits under it.
    app.type_text("id:talk", "later on").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:later on", SLOW).unwrap();
    let top = |s: &nsh_testing::Screen, what: &str| s.layout(what).unwrap().unwrap().bounds.origin.y.0;
    assert!(top(app.screen(), "id:going") < top(app.screen(), "text:later on"));
    next("more");
    app.wait_for_within("text:Reading how it keeps up.", SLOW).unwrap();
    // Its screen gone on to a step, those words not in its session yet:
    // there all the while, once.
    let gone = app.wait_until("gone, or twice", Duration::from_secs(2), |s| s.count("text:Reading how it keeps up.") != Ok(1));
    assert!(gone.is_err(), "{:?}", app.screen().texts());
    next("wrote");
    app.wait_until("in its session", SLOW, |s| s.count("id:going") == Ok(0)).unwrap();
    assert_eq!(app.screen().count("text:Reading how it keeps up."), Ok(1));
    assert!(!app.screen().texts().concat().contains("left over"), "{:?}", app.screen().texts());
    std::fs::write(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl.done"), "").unwrap();
    app.wait_for_within("text:/It starts in/", SLOW).unwrap();
}

/// From one's own message to the one before and after, and how many came
/// while one read further up.
#[test]
fn one_goes_from_one_s_message_to_the_next_and_sees_how_many_came() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    let send = |text: &str| runtime.block_on(async { session.connect().await.call("terminal.send", serde_json::json!({ "terminal": address, "text": text })).await.unwrap() });
    for n in 1..=3 {
        send("long");
        app.wait_until("answered", SLOW, |_| {
            let file = std::fs::read_to_string(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl")).unwrap_or_default();
            file.matches("Line 60 of it").count() == n
        })
        .unwrap();
        app.wait(Duration::from_millis(800)).unwrap();
    }
    let top = |s: &nsh_testing::Screen, what: &str| s.layout(what).ok().flatten().map(|l| l.bounds.origin.y.0);
    let page = top(app.screen(), "id:conversation").unwrap();
    app.scroll("id:conversation", px(-300.0)).unwrap();
    app.wait_for_within("id:jump", SLOW).unwrap();
    app.press("id:yours-before").unwrap();
    // Its own message, a little under the top.
    let at_mine = |s: &nsh_testing::Screen| (0..s.count("text:long").unwrap_or(0)).any(|n| top(s, &format!("text:long >> nth={n}")).is_some_and(|y| (0.0..60.0).contains(&(y - page))));
    app.wait_until("the one before at the top", SLOW, at_mine).unwrap();
    app.press("id:yours-before").unwrap();
    app.wait(Duration::from_millis(600)).unwrap();
    assert!(at_mine(app.screen()), "{:?}", app.screen().texts());
    assert_eq!(app.screen().count("id:fresh"), Ok(0), "nothing new");
    send("hello");
    app.wait_until("two came", SLOW, |s| s.count("id:fresh >> text:2") == Ok(1) || s.count("text:2") == Ok(1) && s.count("label:New messages") == Ok(1)).unwrap();
    app.press("id:jump").unwrap();
    app.wait_until("at the end", SLOW, |s| s.count("id:jump") == Ok(0) && s.count("text:Done with hello") == Ok(1)).unwrap();
}

/// A note, read: what is said of it folded to a line, its headings gone to,
/// another note and a picture it names found, a wide table by itself, words
/// of it quoted in the conversation it was opened from; a file to say more
/// about chosen by `@`.
#[test]
fn a_note_is_read_gone_through_and_quoted() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    for f in ["vault/.obsidian", "vault/wiki", "vault/pics"] {
        std::fs::create_dir_all(session.path(f)).unwrap();
    }
    std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/picture.png"), session.path("vault/pics/drawn.png")).unwrap();
    let filler = "Some words of no note at all.\n\n".repeat(40);
    std::fs::write(session.path("vault/wiki/other.md"), format!("# The other one\n\n{filler}## Far down\n\nIts far words.\n\n{filler}")).unwrap();
    let wide = "a cell with a good many words in it, more than there is room for";
    std::fs::write(session.path("vault/wiki/linked.md"), format!("---\ntype: Note\nstatus: draft\ntags: [a, b]\ndate: 2026-09-15\n---\n\n# Read me\n\nSee [[other|That one]] here, or [[other#Far down|its end]].\n\n![[drawn.png]]\n\n![too](drawn.png)\n\n| one | two | three |\n|---|---|---|\n| [[other\\|Of the table]] | {wide} | {wide} |\n\n## First\n\n{filler}## Second\n\n{filler}### Under it\n\n{filler}## Third\n\nThe last words.\n")).unwrap();

    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    runtime.block_on(async { session.connect().await.call("terminal.send", serde_json::json!({ "terminal": address, "text": "note" })).await.unwrap() });
    app.wait_for_within("text:the note", SLOW).unwrap();
    app.press("text:the note").unwrap();

    app.wait_for_within("label:draft · 2026-09-15 · 2 tags", SLOW).unwrap();
    assert!(!app.screen().texts().concat().contains("type: Note"));
    app.press("id:front").unwrap();
    app.wait_until("all that is said of it", SLOW, |s| s.texts().concat().contains("type: Note")).unwrap();
    app.press("id:front").unwrap();
    app.wait_until("both pictures, not beside it either", SLOW, |s| s.count("id:note-picture") == Ok(2)).unwrap();
    let on_screen = |s: &nsh_testing::Screen, what: &str| s.layout(what).ok().flatten().is_some_and(|l| (0.0..800.0).contains(&l.bounds.origin.y.0));
    app.press("text:its end").unwrap();
    app.wait_until("the other, at its heading", SLOW, |s| on_screen(s, "text:Its far words.")).unwrap();
    app.back().unwrap();
    app.press("text:That one").unwrap();
    app.wait_until("the other note", SLOW, |s| s.texts().iter().any(|t| t.trim() == "The other one")).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:table-whole", SLOW).unwrap();
    app.press("id:table-whole").unwrap();
    app.wait_for_within("id:table-alone", SLOW).unwrap();
    // Its links go where they do in the file.
    app.press("id:table-alone >> text:Of the table").unwrap();
    app.wait_until("the note a cell names", SLOW, |s| s.texts().iter().any(|t| t.trim() == "The other one")).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:table-alone", SLOW).unwrap();
    app.back().unwrap();

    app.wait_for_within("id:contents", SLOW).unwrap();
    app.press("id:contents").unwrap();
    app.wait_for_within("text:Third", SLOW).unwrap();
    pick(&mut app, "3");
    app.wait_until("its last part", SLOW, |s| on_screen(s, "text:The last words.")).unwrap();

    app.set_environment("a mouse", |e| e.os = nsh_core::platform::Os::MacOs).unwrap();
    app.drag("text:The last words.", point(px(-60.0), px(0.0)), Default::default()).unwrap();
    app.wait_for_within("id:quote-file", SLOW).unwrap();
    app.press("id:quote-file").unwrap();
    app.set_environment("a finger again", |e| e.os = nsh_core::platform::Os::Ios).unwrap();
    app.wait_until("quoted in the conversation", SLOW, |s| s.count("id:quoted") == Ok(1) && s.count("id:note") == Ok(0) && s.texts().iter().any(|t| t.starts_with("linked.md: "))).unwrap();

    // `@`, as on the desktop; sent, it is all one message.
    let written = |s: &nsh_testing::Screen| s.input_text("id:talk").ok().flatten().unwrap_or_default().to_owned();
    app.type_text("id:talk", "as in @other").unwrap();
    app.wait_for_within("id:file:vault/wiki/other.md", SLOW).unwrap();
    app.press("id:file:vault/wiki/other.md").unwrap();
    app.wait_until("its path in the field", SLOW, |s| written(s) == "as in vault/wiki/other.md " && s.count("id:quoted") == Ok(1)).unwrap();
}

/// A number of Yonder's in a conversation, as code or not, opens what it
/// is: its sheet over the conversation, where an ask is answered; one no
/// longer kept, that is said. On the desktop too.
#[test]
fn a_number_in_a_conversation_opens_what_it_is() {
    let (mut app, out) = away_from_nova("Off");
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    let yonder = |args: &[&str]| {
        let ran = out.session.command(&bin).env("YONDER_HC", herdc_testkit::core_binary()).args(args).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ran.stderr));
        String::from_utf8_lossy(&ran.stdout).into_owned()
    };
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    yonder(&["remind", "set", "read the news: all of it", "--every", "6h", "--to", "nova"]);
    yonder(&["ask", "set", "Stop gpu-box, idle for so many days, for good?", "--option", "Stop it", "--option", "Keep it", "--to", "nova"]);
    let gone = |s: &nsh_testing::Screen| s.count("id:matter") == Ok(0) && s.count("text:read the news") == Ok(0);
    let look = |app: &mut Headless| {
        app.wait_for_within("text:R-0001", SLOW).unwrap();
        // (Its asks are here once this shows: the reminders are.)
        app.wait_for_within("id:inbox", SLOW).unwrap();
        app.press("text:R-0001").unwrap();
        app.wait_for_within("id:matter >> text:read the news", SLOW).unwrap();
        assert_eq!(app.screen().count("id:conversation"), Ok(1), "over it");
    };
    app.type_text("id:talk", "numbers").unwrap();
    app.press("label:Send").unwrap();
    look(&mut app);
    app.back().unwrap();
    app.wait_until("the conversation", SLOW, gone).unwrap();
    app.press("text:W-0009").unwrap();
    app.wait_for_within("text:No longer kept", SLOW).unwrap();
    app.press("text:Q-0001").unwrap();
    app.wait_for_within("id:answer:Q-0001:2", SLOW).unwrap();
    app.press("id:answer:Q-0001:2").unwrap();
    // Answered, it says so.
    app.wait_for_within("id:matter >> text:You: Keep it", SLOW).unwrap();
    app.back().unwrap();
    app.wait_until("the conversation", SLOW, |s| s.count("id:matter") == Ok(0)).unwrap();
    drop(app);

    yonder(&["ask", "set", "Stop the other, idle for so many days, for good?", "--to", "nova"]);
    let mut app = on_a_mac(&out._served);
    app.wait_for_within("id:bot:nova", SLOW).unwrap();
    app.press("id:bot:nova").unwrap();
    look(&mut app);
    app.back().unwrap();
    app.wait_until("the conversation", SLOW, gone).unwrap();
}

/// A pi whose session isn't named on its terminal is read from the
/// session it told the terminal of (OSC 7577, kept by hc), not from the
/// newest in its folder: another pi's there, written later, isn't shown.
#[test]
fn an_unnamed_pi_is_read_from_the_session_it_told_its_terminal_of() {
    const BEFORE: &str = r#"mkdir -p "$HOME/bot"
cd "$HOME/bot"
d=$(pwd -P | sed 's#^/##; s#[/:]#-#g')
o="$HOME/.pi/agent/sessions/--$d--"
mkdir -p "$o"
printf '%s\n' '{"type":"session","id":"o"}' '{"type":"message","id":"o1","parentId":"","timestamp":"2026-11-01T00:00:00.000Z","message":{"role":"assistant","stopReason":"stop","content":[{"type":"text","text":"From before"}]}}' > "$o/2026-11-01T00-00-00-000Z_old.jsonl"
touch -t 203001010000 "$o/2026-11-01T00-00-00-000Z_old.jsonl"
"#;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let script = format!("{BEFORE}{}", FAKE_PI.replacen("--fake--", "--$d--", 1));
    let address = agent_in_a_space(&runtime, &session, &script);

    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();

    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    assert_eq!(app.screen().count("text:From before"), Ok(0), "another pi's session in its folder");
}

/// The bots: a bot, by its terminal's `yonder.bot` label, is listed on
/// the home page; a tap is the conversation with it, its terminal a press
/// away; ended, its page says so and starts it again as it last ran, in
/// its space. Chosen in Settings, it is listed first; forgotten while not
/// running, it is gone, and the tab with it.
#[test]
fn a_bot_is_talked_to_from_the_home_page_and_started_from_there() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.label", serde_json::json!({ "terminal": address, "labels": { "yonder.bot": "nova" } })).await.unwrap();
    });
    // `hc ls` leaves labels and argv out; `hc get` says them.
    let get = |address: &str| -> serde_json::Value { serde_json::from_slice(&session.hc(&["--json", "get", address]).stdout).unwrap_or_default() };
    let space_of = |address: &str| get(address)["labels"]["herdr.space"].as_str().unwrap_or_default().to_owned();
    let space = space_of(&address);
    assert!(!space.is_empty());
    // Another tab in its space, as a person's has: the space outlives it.
    tab_in(&runtime, &session, &space);
    let running_again = |not: &str| hc_terminals(&session).into_iter().filter_map(|t| t["address"].as_str().map(str::to_owned)).filter(|a| a != not).map(|a| get(&a)).filter(|t| t["state"] != "finished" && t["argv"].to_string().contains("pi/agent/sessions")).collect::<Vec<_>>();

    let mut app = connected(&served);
    // A bot running: a row of its own, not one among the agents too.
    app.wait_for_within("id:bot:nova", Duration::from_secs(45)).unwrap();
    assert_eq!(app.screen().count(&format!("id:talk:{address}")), Ok(0));
    app.press("id:bot:nova").unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    // Its terminal a press away, and back.
    app.press("label:Show the terminal").unwrap();
    app.wait_for_within("id:terminal", SLOW).unwrap();
    app.press("label:Show the conversation").unwrap();
    app.wait_until("the conversation again", SLOW, |s| s.count("id:terminal") == Ok(0)).unwrap();

    // Ended: its page says so; started from it, a new tab in its space runs
    // what it ran, and the page is the conversation again.
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.kill", serde_json::json!({ "terminal": address })).await.unwrap();
    });
    app.wait_for_within("text:nova isn't running", SLOW).unwrap();
    app.press("id:bot-start").unwrap();
    let deadline = std::time::Instant::now() + SLOW;
    while running_again(&address).is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(200));
    }
    let started = running_again(&address);
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0]["labels"]["herdr.space"].as_str(), Some(space.as_str()));
    // It labels itself as it starts (`yonder bot exec`; here, by hand).
    let again = started[0]["address"].as_str().unwrap().to_owned();
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.label", serde_json::json!({ "terminal": again, "labels": { "yonder.bot": "nova" } })).await.unwrap();
    });
    app.wait_for_within("id:talk", SLOW).unwrap();

    // Chosen in Settings, and forgotten there while it does not run.
    app.back().unwrap();
    app.press("label:Settings").unwrap();
    app.wait_for_within("text:Talk to first", SLOW).unwrap();
    app.press("text:Talk to first").unwrap();
    pick(&mut app, "bot:nova");
    app.back().unwrap();
    app.wait_for_within("id:bot:nova", SLOW).unwrap();

    // Ended and forgotten: gone, and the tab with it.
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.kill", serde_json::json!({ "terminal": again })).await.unwrap();
    });
    app.press("id:bot:nova").unwrap();
    app.wait_for_within("text:nova isn't running", SLOW).unwrap();
    app.press("id:bot-forget").unwrap();
    app.wait_until("no longer listed", SLOW, |s| s.count("id:home") == Ok(1) && s.count("id:bot:nova") == Ok(0)).unwrap();
}

/// A bot never run, with its template on the computer (as `yonder bot
/// templates` writes it): listed, and started from the phone in a space
/// of its own; it comes back however often it is forgotten, so it can't be.
#[test]
fn a_bot_with_a_template_is_listed_before_it_ever_ran() {
    let session = Session::new();
    // A stand-in for `yonder`: `bot exec` labels its terminal, and waits.
    let yonder = session.home().join("yonder");
    std::fs::write(&yonder, format!("#!/bin/sh\n[ \"$1\" = matters ] && exit 2\n'{}' label \"$HC_TERMINAL_ID\" \"yonder.bot=$3\"\nexec sleep 100000\n", herdc_testkit::core_binary().display())).unwrap();
    std::fs::set_permissions(&yonder, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let templates = session.root.join("config/herdr-core/templates");
    std::fs::create_dir_all(&templates).unwrap();
    std::fs::write(templates.join("trainer.md"), format!("---\nname: trainer\ndescription: gpu work\ncommand: exec '{}' bot exec trainer\n---\n", yonder.display())).unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let mut app = connected(&served);
    app.wait_for_within("id:bot:trainer", Duration::from_secs(45)).unwrap();
    app.press("id:bot:trainer").unwrap();
    app.wait_for_within("text:trainer isn't running", SLOW).unwrap();
    assert_eq!(app.screen().count("id:bot-forget"), Ok(0));
    app.press("id:bot-start").unwrap();
    app.wait_for_within("id:terminal", SLOW).unwrap();
    let theirs: Vec<_> = hc_terminals(&session).into_iter().filter(|t| t["state"] != "finished" && session.json(&["get", t["address"].as_str().unwrap()])["labels"]["yonder.bot"] == "trainer").collect();
    assert_eq!(theirs.len(), 1, "{theirs:?}");
}

/// Whom one talks to first is the computer's: chosen on one device, it is
/// so on another that never chose, and in what Yonder has there; and an
/// agent goes by one name on both, in its list and over its conversation.
#[test]
fn the_bot_talked_to_first_and_the_names_are_the_same_on_every_device() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    let yonder = |args: &[&str]| {
        let ran = session.command(&bin).env("YONDER_HC", herdc_testkit::core_binary()).current_dir(session.home()).args(args).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ran.stderr));
        String::from_utf8_lossy(&ran.stdout).into_owned()
    };
    for bot in ["nova", "ops"] {
        yonder(&["bot", "new", bot, "--harness", "pi"]);
        std::fs::write(session.root.join(format!("config/herdr-core/templates/{bot}.md")), format!("---\nname: {bot}\ndescription: x\ncommand: exec '{}' bot exec {bot}\n---\n", bin.display())).unwrap();
    }
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, r"printf '\033]0;Fix the build\007\033]7501;state=idle:app=pi\033\\'; exec sleep 100000");
    let lead = || serde_json::from_str::<serde_json::Value>(&yonder(&["matters", "--json"])).unwrap()["lead"].clone();
    assert_eq!(lead(), serde_json::Value::Null);
    let first = |app: &mut Headless, bot: &'static str, after: &'static str| app.wait_until("in order", SLOW, |s| {
        let texts = s.texts();
        let at = |t: &str| texts.iter().position(|x| *x == t);
        at(bot).zip(at(after)).is_some_and(|(a, b)| a < b)
    }).unwrap();

    let mut phone = connected(&served);
    phone.wait_for_within("id:bot:ops", Duration::from_secs(45)).unwrap();
    phone.wait_for_within(&format!("id:talk:{address} >> text:Fix the build"), SLOW).unwrap();
    first(&mut phone, "nova", "ops");
    phone.press("label:Settings").unwrap();
    // Yonder is known to be there once it was read.
    phone.wait_for_within("id:defined:ops", SLOW).unwrap();
    phone.wait_for_within("text:Talk to first", SLOW).unwrap();
    phone.press("text:Talk to first").unwrap();
    pick(&mut phone, "bot:ops");
    phone.wait_until("kept there", SLOW, |_| lead() == "ops").unwrap();
    phone.back().unwrap();
    first(&mut phone, "ops", "nova");

    let mut mac = on_a_mac(&served);
    mac.wait_for_within("id:bar >> text:ops", Duration::from_secs(45)).unwrap();
    first(&mut mac, "ops", "nova");
    mac.press(&format!("id:talk:{address}")).unwrap();
    mac.wait_for_within("id:bar >> text:Fix the build", SLOW).unwrap();
}

/// A bot whose session the app can't read (an agent it doesn't know) is
/// its terminal, written to from the field under it, with nothing to turn
/// it to.
#[test]
fn a_bot_not_read_as_a_conversation_is_its_terminal() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, r"printf '\033]7501;state=idle:app=example-agent\033\\'; exec sleep 100000");
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.label", serde_json::json!({ "terminal": address, "labels": { "yonder.bot": "ops" } })).await.unwrap();
    });
    let mut app = connected(&served);
    app.wait_for_within("id:bot:ops", Duration::from_secs(45)).unwrap();
    app.press("id:bot:ops").unwrap();
    app.wait_for_within("id:terminal", SLOW).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    assert_eq!(app.screen().count("id:turn"), Ok(0));
}

/// Opened again, the app is in the conversation with the bot talked to
/// first; back, the home page lists it first.
#[test]
fn opens_on_the_bot_talked_to_first() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.label", serde_json::json!({ "terminal": address, "labels": { "yonder.bot": "nova" } })).await.unwrap();
    });
    let computer = serde_json::json!({
        "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
        "fingerprint": served.fingerprint, "password": "open sesame",
    });
    let id = format!("me@127.0.0.1:{}", served.port);
    let prefs = serde_json::json!({ "leads": { id.clone(): { "bot": "nova" } } });
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        ("open".to_owned(), id),
        ("prefs".to_owned(), prefs.to_string()),
    ]));
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("id:talk", Duration::from_secs(45)).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:bot:nova", SLOW).unwrap();
}

/// Opened again, the app is in the conversation it was last in, though it
/// was left on the list; that one over, with the bot talked to first.
#[test]
fn opens_again_where_it_was_left() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let nova = agent_in_a_space(&runtime, &session, r"printf '\033]7501;state=idle:app=example-agent\033\\'; exec sleep 100000");
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.label", serde_json::json!({ "terminal": nova, "labels": { "yonder.bot": "nova" } })).await.unwrap();
    });
    let computer = serde_json::json!({
        "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
        "fingerprint": served.fingerprint, "password": "open sesame",
    });
    let id = format!("me@127.0.0.1:{}", served.port);
    let storage = MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        ("open".to_owned(), id.clone()),
        ("prefs".to_owned(), serde_json::json!({ "leads": { id.clone(): { "bot": "nova" } } }).to_string()),
    ]);
    let start = || {
        let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
        config.storage = Some(storage.clone());
        Headless::start(config).unwrap()
    };
    let place = || -> serde_json::Value {
        let prefs = storage.entries().get("prefs").and_then(|p| serde_json::from_str::<serde_json::Value>(p).ok());
        prefs.map(|p| p["places"][&id].clone()).unwrap_or_default()
    };
    let row = format!("id:talk:{address}");

    // Never left: with the bot talked to first. To another, then the list.
    let mut app = start();
    app.wait_for_within("id:bot-title", Duration::from_secs(45)).unwrap();
    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();
    app.wait_until("the place kept", SLOW, |_| place()["pages"] == serde_json::json!([{"talk": address}])).unwrap();
    app.press("id:menu").unwrap();
    app.wait_for_within("id:home", SLOW).unwrap();
    drop(app);

    // Opened again: in it.
    let mut app = start();
    app.wait_for_within("id:conversation", Duration::from_secs(45)).unwrap();
    assert_eq!(app.screen().count("id:bot-title"), Ok(0));
    drop(app);

    // It is over meanwhile: with nova.
    runtime.block_on(async { session.connect().await.call("terminal.kill", serde_json::json!({ "terminal": address })).await.unwrap() });
    let mut app = start();
    app.wait_until("with nova", Duration::from_secs(45), |s| s.count("id:bot-title") == Ok(1) && s.count("id:conversation") == Ok(0) && place()["pages"] == serde_json::json!([{"bot": "nova"}])).unwrap();
}

/// What Yonder typed in is a card, what it is and its title, all of it a
/// tap away; the person's own from elsewhere is theirs still; the list
/// says the same. Home has two tabs, and the way to a terminal and to the
/// settings from both.
#[test]
fn what_yonder_typed_in_is_a_card_and_home_has_two_tabs() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();

    app.type_text("id:talk", "posts").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Milk and news", SLOW).unwrap();
    let time = local_time(1_793_901_574);
    app.wait_for("text:buy milk").unwrap();
    app.wait_for(&format!("text:From WeChat · {time}")).unwrap();
    app.wait_for("label:Scheduled: read the news").unwrap();
    let screen = app.screen();
    assert_eq!((screen.count("id:post"), screen.count("id:post-body")), (Ok(1), Ok(0)));
    assert!(!screen.texts().concat().contains("[yonder"), "{:?}", screen.texts());
    app.press("label:Scheduled: read the news").unwrap();
    app.wait_until("all of it", SLOW, |s| s.count("id:post-body") == Ok(1) && s.texts().iter().any(|t| t.trim() == "Look at the front page")).unwrap();
    app.press("label:Scheduled: read the news").unwrap();
    app.wait_until("folded", SLOW, |s| s.count("id:post-body") == Ok(0)).unwrap();

    app.type_text("id:talk", "came").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("label:It has come: the release is out", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("text:It has come · the release is out", SLOW).unwrap();

    for (tab, other) in [("id:tab-agents", "id:tab-spaces"), ("id:tab-spaces", "id:tab-agents")] {
        app.press(tab).unwrap();
        app.wait_until("the tab", SLOW, |s| s.count("id:home") == Ok(usize::from(tab == "id:tab-agents")) && s.count(other) == Ok(1)).unwrap();
        for (way, there) in [("label:Jump to a terminal", "id:search"), ("label:Settings", "text:Appearance")] {
            app.press(way).unwrap();
            app.wait_for_within(there, SLOW).unwrap();
            app.back().unwrap();
            app.wait_for_within(tab, SLOW).unwrap();
        }
    }
}

/// A command that shows on its screen only is answered in the
/// conversation: what it opened, with its keys, what it says back, and a
/// message closing it first. Opened at the computer, it shows too.
#[test]
fn what_a_command_opens_is_answered_in_the_conversation() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    // The terminal's part is drawn; its words are its label.
    let drawn = |s: &nsh_testing::Screen, w: &str| s.count(&format!("label:/{w}/")).is_ok_and(|n| n > 0);
    let says = |s: &nsh_testing::Screen, w: &str| s.texts().concat().contains(w);

    app.type_text("id:talk", "/model").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("the list", SLOW, |s| s.count("id:panel") == Ok(1) && drawn(s, "→ fake.one") && drawn(s, "fake.two")).unwrap();
    app.wait_for("id:talk").unwrap();
    let screen = app.screen();
    assert!(!drawn(screen, "Said before") && !drawn(screen, "12.5|~.fake"), "only what is open: {:?}", screen.texts());
    assert_eq!(screen.count("text:/model"), Ok(1), "the card's name, not a message");
    app.press("label:Down").unwrap();
    app.wait_until("moved", SLOW, |s| drawn(s, "→ fake.two")).unwrap();
    app.press("label:Enter").unwrap();
    app.wait_until("what it said back", SLOW, |s| s.count("id:panel-said") == Ok(1) && says(s, "Now on fake/two") && !says(s, "Said before")).unwrap();
    app.press("id:panel-close").unwrap();
    app.wait_until("put away", SLOW, |s| s.count("id:panel") == Ok(0)).unwrap();

    // Opened at the computer; let go from here.
    let opened = || runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "/model" })).await.unwrap();
    });
    opened();
    app.wait_until("open there", SLOW, |s| s.count("text:Open in its terminal") == Ok(1) && drawn(s, "→ fake.one")).unwrap();
    app.press("id:panel-close").unwrap();
    app.wait_until("closed", SLOW, |s| s.count("id:panel") == Ok(0)).unwrap();
    // A message closes it first, and gets there.
    opened();
    app.wait_until("open again", SLOW, |s| s.count("id:panel") == Ok(1)).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("answered", SLOW, |s| s.count("text:Done with hello") == Ok(1) && s.count("id:panel") == Ok(0)).unwrap();
}

/// Under a turn, the files it changed and by how much, without what
/// failed; pressed, the lines.
#[test]
fn what_a_turn_changed_is_under_it() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    assert_eq!(app.screen().count("id:edited"), Ok(0));
    app.type_text("id:talk", "edits").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("id:edited", SLOW).unwrap();
    for said in ["2 files", "+3", "−1"] {
        assert!(app.screen().count(&format!("text:{said}")).is_ok_and(|n| n > 0), "{said}: {:?}", app.screen().texts());
    }
    app.press("id:edited").unwrap();
    app.wait_until("its lines", SLOW, |s| s.texts().contains(&"/x/src/a.rs")).unwrap();
    let all = app.screen().texts().concat();
    assert!(!all.contains("/x/c.rs"), "it failed");
    assert!(all.contains("- two") && all.contains("+ three\n+ four") && all.contains("  one") && all.contains("+ hello there"), "{all}");
    app.back().unwrap();
    app.wait_for_within("id:edited", SLOW).unwrap();
}

/// A reply quoted: its time and first sentence a line before what is
/// written, once however often pressed. Phrases: what is written saved
/// from the sheet, a message of yours saved by holding it, one chosen
/// into the field (not sent), one put away; kept on the phone.
#[test]
fn a_reply_is_quoted_and_phrases_go_into_what_is_written() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let nova = agent_in_a_space(&runtime, &session, FAKE_PI);
    runtime.block_on(async { session.connect().await.call("terminal.label", serde_json::json!({ "terminal": nova, "labels": { "yonder.bot": "nova" } })).await.unwrap() });
    let id = format!("me@127.0.0.1:{}", served.port);
    let storage = MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([{ "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me", "fingerprint": served.fingerprint, "password": "open sesame" }]).to_string()),
        ("open".to_owned(), id.clone()),
        ("prefs".to_owned(), serde_json::json!({ "leads": { id: { "bot": "nova" } } }).to_string()),
    ]);
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(storage.clone());
    let mut app = Headless::start(config).unwrap();
    let written = |s: &nsh_testing::Screen| s.input_text("id:talk").ok().flatten().unwrap_or_default().to_owned();
    let kept = || storage.entries().get("phrases").and_then(|p| serde_json::from_str::<Vec<String>>(p).ok()).unwrap_or_default();

    app.wait_for_within("id:conversation", Duration::from_secs(45)).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();

    // Quoted: before what is written, once.
    app.type_text("id:talk", "why").unwrap();
    app.press("id:quote-reply").unwrap();
    // It shows over the field, the words as they were.
    let over = |s: &nsh_testing::Screen| s.count("id:quoted").unwrap_or(9);
    app.wait_until("the reply quoted", SLOW, |s| over(s) == 1 && written(s) == "why").unwrap();
    app.press("id:quote-reply").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    app.wait_until("quoted once", SLOW, |s| over(s) == 1 && written(s) == "why").unwrap();
    // What is kept, and sent, is the line the agent reads.
    // (Nothing drawn as it is kept: waited for by the clock.)
    app.wait(Duration::from_millis(1500)).unwrap();
    assert!(storage.entries().get("drafts").is_some_and(|d| d.contains("Re [") && d.contains("Done with hello")), "{:?}", storage.entries().get("drafts"));
    app.press("id:unquote").unwrap();
    app.wait_until("quoted no more", SLOW, |s| over(s) == 0 && written(s) == "why").unwrap();

    // Some of it selected: that, instead.
    app.clear("id:talk").unwrap();
    // (With a mouse: the tests' finger selects nothing.)
    app.set_environment("a mouse", |e| e.os = nsh_core::platform::Os::MacOs).unwrap();
    let part = |s: &nsh_testing::Screen| over(s) == 1 && s.texts().iter().any(|t| t.len() > 3 && *t != "Done with hello" && "Done with hello".contains(*t));
    // By the press over the field, there while something is selected; by
    // the reply's own too.
    assert_eq!(app.screen().count("id:quote-part"), Ok(0));
    for press in ["id:quote-part", "id:quote-reply"] {
        app.clear("id:talk").unwrap();
        app.drag("text:Done with hello", point(px(-100.0), px(0.0)), Default::default()).unwrap();
        app.wait_for_within("id:quote-part", SLOW).unwrap();
        app.press(press).unwrap();
        app.wait_until("what was selected quoted", SLOW, part).unwrap();
        app.wait_until("nothing left to quote", SLOW, |s| s.count("id:quote-part") == Ok(0)).unwrap();
        app.press("id:unquote").unwrap();
    }
    // Another turn's press quotes that turn.
    app.clear("id:talk").unwrap();
    app.type_text("id:talk", "more").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("another turn", SLOW, |s| s.count("text:Done with more") == Ok(1) && s.count("id:quote-reply") == Ok(2)).unwrap();
    app.drag("text:Done with hello", point(px(-100.0), px(0.0)), Default::default()).unwrap();
    app.wait_for_within("id:quote-part", SLOW).unwrap();
    app.press("id:quote-reply >> nth=1").unwrap();
    app.wait_until("its own words quoted", SLOW, |s| over(s) == 1 && s.count("id:quoted >> text:Done with more") == Ok(1)).unwrap();
    app.press("id:unquote").unwrap();
    app.set_environment("a finger again", |e| e.os = nsh_core::platform::Os::Ios).unwrap();

    // Saved from the field; chosen into an empty one, not sent.
    app.clear("id:talk").unwrap();
    app.type_text("id:talk", "run the tests").unwrap();
    app.press("id:add").unwrap();
    pick(&mut app, "phrases");
    pick(&mut app, "save");
    app.wait_until("the phrase kept", SLOW, |_| kept() == ["run the tests"]).unwrap();
    app.clear("id:talk").unwrap();
    app.press("id:add").unwrap();
    pick(&mut app, "phrases");
    pick(&mut app, "0");
    app.wait_until("the phrase in the field", SLOW, |s| written(s) == "run the tests").unwrap();
    // Not sent: sending empties the field.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(written(app.screen()), "run the tests", "not sent");

    // A message of yours, held: saved too, after it.
    // (The words selected are over the field too.)
    app.long_press("text:hello >> nth=0").unwrap();
    pick(&mut app, "phrase");
    app.wait_until("both kept", SLOW, |_| kept() == ["run the tests", "hello"]).unwrap();

    // Put away: the other stays.
    app.press("id:add").unwrap();
    pick(&mut app, "phrases");
    pick(&mut app, "remove");
    pick(&mut app, "0");
    app.wait_until("one put away", SLOW, |_| kept() == ["hello"]).unwrap();
}

/// A long answer is read from its start: the message sent stays at the
/// top, the rest a press away. Left there for another page, it is opened
/// there again; at its end, at its end; a note of it pressed, at its end.
#[test]
fn a_long_answer_is_read_from_its_start_and_opened_where_it_was_left() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    // How far down the page `what` is.
    let top = |s: &nsh_testing::Screen, what: &str| s.layout(what).unwrap().unwrap_or_else(|| panic!("no {what}")).bounds.origin.y.0;
    for words in ["hello", "one", "two", "three"] {
        app.type_text("id:talk", words).unwrap();
        app.press("label:Send").unwrap();
        app.wait_for_within(&format!("text:Done with {words}"), SLOW).unwrap();
    }
    assert_eq!(app.screen().count("id:jump"), Ok(0), "at the end");
    app.type_text("id:talk", "long").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("the answer from its start", SLOW, |s| s.count("text:Line 60 of it") == Ok(1) && s.count("id:jump") == Ok(1) && (0.0..100.0).contains(&top(s, "text:long"))).unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    assert!((0.0..100.0).contains(&top(app.screen(), "text:long")), "and it stays there");

    // Read on, and left: opened again there.
    app.scroll("text:Line 5 of it", px(400.0)).unwrap();
    let read = top(app.screen(), "text:Line 20 of it");
    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    app.press(&row).unwrap();
    app.wait_until("where it was left", SLOW, |s| s.count("text:Line 20 of it") == Ok(1) && (top(s, "text:Line 20 of it") - read).abs() < 2.0).unwrap();
    assert_eq!(app.screen().count("label:New messages"), Ok(0), "nothing new");

    // It asks, and its note is pressed: the question, not where it was left.
    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    app.wait(Duration::from_millis(800)).unwrap();
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "ask" })).await.unwrap();
    });
    app.wait_for_within("label:Pi needs you, ~ / 1", SLOW).unwrap();
    app.press("label:Pi needs you, ~ / 1").unwrap();
    app.wait_for_within("id:asked", SLOW).unwrap();
    app.wait_until("at the question", SLOW, |s| s.count("id:jump") == Ok(0)).unwrap();
    // Left at the end: opened at the end.
    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:asked", SLOW).unwrap();
    app.wait_until("at the end again", SLOW, |s| s.count("id:jump") == Ok(0)).unwrap();

    // Its words made larger in Settings, the code in them too.
    let sizes = |s: &nsh_testing::Screen| ["text:Line 20 of it", "text:long", "text:tail_f"].map(|t| s.span_style(t).unwrap().font_size.0);
    assert_eq!(sizes(app.screen()), [15.0, 15.0, 13.0]);
    app.back().unwrap();
    app.press("label:Settings").unwrap();
    app.wait_for_within("text:100%", SLOW).unwrap();
    app.press("label:Larger conversation text").unwrap();
    app.press("label:Larger conversation text").unwrap();
    app.wait_for_within("text:120%", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:asked", SLOW).unwrap();
    app.wait_until("larger", SLOW, |s| s.count("text:Line 20 of it") == Ok(1)).unwrap();
    assert_eq!(sizes(app.screen()), [18.0, 18.0, 15.5]);

    // Two fingers closing on it, from 200 points apart to 100: smaller,
    // no further than the least; one finger changes nothing.
    let line = "text:Line 20 of it";
    let at = |y: f32| point(px(20.0), px(y));
    let finger = |id: u32, ys: &[f32]| {
        let mut does = vec![TouchAction::Down { target: line.into(), position: Some(at(ys[0])) }];
        does.extend(ys[1..].iter().flat_map(|y| [TouchAction::Move { position: at(*y) }, TouchAction::Pause { duration: Some(Duration::from_millis(100)) }]));
        does.push(TouchAction::Up);
        TouchPointer::new(id, does)
    };
    app.touch(&[finger(1, &[0.0, 40.0, 80.0])]).unwrap();
    assert_eq!(sizes(app.screen()), [18.0, 18.0, 15.5]);
    app.touch(&[finger(1, &[-100.0, -75.0, -50.0]), finger(2, &[100.0, 75.0, 50.0])]).unwrap();
    app.wait_until("smaller", SLOW, |s| sizes(s) == [12.0, 12.0, 10.5]).unwrap();
}

/// What was read stays where it was, on the page or left and opened
/// again: a step of a turn since done (its steps folded away), and words
/// so far back that what the computer tells of a new turn begins after
/// them.
#[test]
fn what_is_read_stays_as_its_turn_ends_and_much_is_said_after_it() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    let send = |text: &str| runtime.block_on(async { session.connect().await.call("terminal.send", serde_json::json!({ "terminal": address, "text": text })).await.unwrap() });
    let is = |status: &str| hc_terminals(&session).iter().any(|t| t["address"] == address.as_str() && t["status"] == status);
    let finish = |app: &mut Headless| {
        std::fs::write(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl.done"), "").unwrap();
        app.wait_until("it is done", SLOW, |_| !is("working")).unwrap();
    };
    let at = |s: &nsh_testing::Screen, what: &str| s.layout(what).ok().flatten().map(|l| l.bounds.origin.y.0);
    let stays = |app: &mut Headless, what: &str, was: f32, when: &str| {
        let there = |s: &nsh_testing::Screen| s.count(what) == Ok(1) && at(s, what).is_some_and(|y| (y - was).abs() < 2.0);
        if app.wait_until(when, Duration::from_secs(10), there).is_err() {
            panic!("{when}: {what} was at {was}, now {:?}", at(app.screen(), what));
        }
        app.wait(Duration::from_millis(1500)).unwrap();
        assert!(there(app.screen()), "{when}, a while later: {what} was at {was}, now {:?}", at(app.screen(), what));
    };

    // A step of a turn, left while it goes on; opened once it is done.
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    send("steps");
    app.wait_for_within("text:Step 40 of it", SLOW).unwrap();
    app.wait(Duration::from_millis(800)).unwrap();
    let step = "text:Step 20 of it";
    // (No further, as below.)
    app.scroll(step, px(-600.0)).unwrap();
    app.wait_for_within("id:jump", SLOW).unwrap();
    let was = at(app.screen(), step).unwrap();
    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    finish(&mut app);
    app.press(&row).unwrap();
    stays(&mut app, step, was, "opened again, its turn done");
    app.wait_for_within("text:All steps taken", SLOW).unwrap();
    // Its steps are put away by a tap all the same, and stay so.
    app.press("label:/40 messages/").unwrap();
    app.wait_until("put away", SLOW, |s| s.count(step) == Ok(0)).unwrap();
    assert!(app.wait_until("back", Duration::from_secs(3), |s| s.count(step) != Ok(0)).is_err());
    // Opened at the end, what was pressed stays under the finger.
    let line = "label:/40 messages/";
    let was = at(app.screen(), line).unwrap();
    app.press(line).unwrap();
    app.wait_until("opened", SLOW, |s| s.count("text:Step 1 of it") == Ok(1)).unwrap();
    app.wait(Duration::from_millis(600)).unwrap();
    assert!(at(app.screen(), line).is_some_and(|y| (y - was).abs() < 2.0), "was at {was}, now {:?}", at(app.screen(), line));
    app.press(line).unwrap();
    app.wait_until("put away again", SLOW, |s| s.count(step) == Ok(0)).unwrap();

    // The same, looked at as it ends.
    app.wait_until("at the end", SLOW, |s| s.count("id:jump") == Ok(0)).unwrap();
    send("steps");
    app.wait_until("its steps", SLOW, |s| s.count("text:Step 40 of it") == Ok(1)).unwrap();
    app.wait(Duration::from_millis(800)).unwrap();
    assert_eq!(app.screen().count("id:jump"), Ok(0), "still at the end");
    // (No further: over its steps, the fold's own line comes in on screen.)
    app.scroll(step, px(-500.0)).unwrap();
    app.wait_for_within("id:jump", SLOW).unwrap();
    let was = at(app.screen(), step).unwrap();
    finish(&mut app);
    stays(&mut app, step, was, "looked at as its turn ends");

    // Much said after it, looked at, then left and opened again.
    send("much");
    app.wait_for_within("text:That was much", SLOW).unwrap();
    stays(&mut app, step, was, "looked at as much is said");
    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    send("much");
    app.wait_until("it is done", SLOW, |_| std::fs::read_to_string(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl")).unwrap().matches("That was much").count() == 2 && !is("working")).unwrap();
    app.press(&row).unwrap();
    stays(&mut app, step, was, "opened again after much was said");
}

/// On a slow line a turn costs what it said, not the whole conversation
/// again.
#[test]
fn a_turn_in_a_long_conversation_brings_only_what_is_new() {
    use std::sync::atomic::Ordering::SeqCst;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let between = runtime.block_on(between(served.port));
    let mut app = connected(&computer::Computer { port: between.port, fingerprint: served.fingerprint.clone() });
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    let send = |text: &str| runtime.block_on(async { session.connect().await.call("terminal.send", serde_json::json!({ "terminal": address, "text": text })).await.unwrap() });
    // Much was said before, and not to be squeezed small on the way.
    let file = session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl");
    let (mut said, mut n) = (String::new(), 88_172_645_463_325_252u64);
    for i in 0..60 {
        let words: String = (0..250).map(|_| { n ^= n << 13; n ^= n >> 7; n ^= n << 17; format!("{n:016x}") }).collect();
        let parent = if i == 0 { "null".to_owned() } else { format!("\"o{}\"", i - 1) };
        said += &format!("{{\"type\":\"message\",\"id\":\"o{i}\",\"parentId\":{parent},\"message\":{{\"role\":\"assistant\",\"stopReason\":\"stop\",\"content\":[{{\"type\":\"text\",\"text\":\"{words}\"}}]}}}}\n");
    }
    send("hello");
    let first = r#""id":"e1","parentId":"""#;
    let now = || std::fs::read_to_string(&file).unwrap_or_default();
    app.wait_until("its first words", SLOW, |_| now().contains("Done with hello")).unwrap();
    assert!(now().contains(first));
    std::fs::write(&file, said + &now().replace(first, r#""id":"e1","parentId":"o59""#)).unwrap();
    // Much waits for the person too.
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    let yonder = |args: &[&str]| assert!(session.command(&bin).env("YONDER_HC", herdc_testkit::core_binary()).args(args).status().unwrap().success(), "{args:?}");
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    for i in 0..30 {
        let why: String = (0..200).map(|_| { n ^= n << 13; n ^= n >> 7; n ^= n << 17; format!("{n:016x}") }).collect();
        yonder(&["ask", "set", &format!("Question {i}?"), "--why", &why, "--to", "nova"]);
    }
    app.press(&row).unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    app.wait_until("read whole", SLOW, |_| between.heard.load(SeqCst) > 100_000).unwrap();
    app.wait(Duration::from_millis(1500)).unwrap();
    let before = between.heard.load(SeqCst);
    let turn = || hc_terminals(&session).iter().find(|t| t["address"] == address.as_str()).and_then(|t| t["turn"].as_u64()).unwrap_or(0);
    let was = turn();
    send("edits");
    app.wait_for_within("text:Edited them", SLOW).unwrap();
    app.wait_until("a turn", SLOW, |_| turn() > was).unwrap();
    app.wait(Duration::from_millis(2500)).unwrap();
    let took = between.heard.load(SeqCst) - before;
    assert!(took < 60_000, "{took} bytes for one turn");
    assert_eq!(app.screen().count("id:behind"), Ok(0));

    // Its line cut, all of that is here still: only what is new comes.
    let before = between.heard.load(SeqCst);
    between.cut.send_replace(());
    send("again");
    app.wait_for_within("text:Done with again", SLOW).unwrap();
    app.wait(Duration::from_millis(1500)).unwrap();
    let took = between.heard.load(SeqCst) - before;
    assert!(took < 40_000, "{took} bytes for a line made again");

    // Out of sight it isn't followed; back, what came is there.
    app.set_environment("away", |e| e.lifecycle = nsh_core::platform::Lifecycle::Background).unwrap();
    app.wait(Duration::from_secs(1)).unwrap();
    send("unseen");
    app.wait_until("it is said", SLOW, |_| now().contains("Done with unseen")).unwrap();
    app.wait(Duration::from_secs(2)).unwrap();
    assert_eq!(app.screen().count("text:Done with unseen"), Ok(0));
    app.set_environment("back", |e| e.lifecycle = nsh_core::platform::Lifecycle::Active).unwrap();
    app.wait_for_within("text:Done with unseen", SLOW).unwrap();
}

/// The computer not answering, that is said, and what shows stays.
#[test]
fn a_computer_that_stops_answering_is_said_over_what_shows() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let between = runtime.block_on(between(served.port));
    let mut app = connected(&computer::Computer { port: between.port, fingerprint: served.fingerprint.clone() });
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    runtime.block_on(async { session.connect().await.call("terminal.send", serde_json::json!({ "terminal": address, "text": "hello" })).await.unwrap() });
    app.press(&row).unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    between.mute.store(true, std::sync::atomic::Ordering::SeqCst);
    app.wait_for_within("text:Getting the newest…", Duration::from_secs(30)).unwrap();
    app.wait_for("text:Done with hello").unwrap();
}

/// A phone makes a long conversation's rows only near the screen: one far
/// down is come back to all the same.
#[test]
fn a_long_conversation_opens_where_it_was_left_on_a_phone() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    let send = |text: &str| runtime.block_on(async { session.connect().await.call("terminal.send", serde_json::json!({ "terminal": address, "text": text })).await.unwrap() });
    let file = session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl");
    let said = |what: &str| std::fs::read_to_string(&file).unwrap_or_default().matches(what).count();
    let idle = || hc_terminals(&session).iter().any(|t| t["address"] == address.as_str() && t["status"] == "idle");
    let at = |s: &nsh_testing::Screen, what: &str| s.layout(what).ok().flatten().map(|l| l.bounds.origin.y.0);

    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    // (The first 32 rows are made wherever they are.)
    for n in 1..=10 {
        send("long");
        app.wait_until("long said", SLOW, |_| said("Line 60 of it") == n && idle()).unwrap();
    }
    send("steps");
    let step = "text:Step 36 of it";
    app.wait_for_within("text:Step 40 of it", SLOW).unwrap();
    app.wait(Duration::from_millis(800)).unwrap();
    app.scroll(step, px(-300.0)).unwrap();
    app.wait_for_within("id:jump", SLOW).unwrap();
    std::fs::write(file.with_extension("jsonl.done"), "").unwrap();
    app.wait_until("steps taken", SLOW, |_| said("All steps taken") == 1 && idle()).unwrap();
    send("long");
    app.wait_until("long said again", SLOW, |_| said("Line 60 of it") == 11 && idle()).unwrap();
    app.wait(Duration::from_millis(1500)).unwrap();
    let was = at(app.screen(), step).expect("still read");
    for again in ["once", "twice"] {
        app.back().unwrap();
        app.wait_for_within(&row, SLOW).unwrap();
        // (As on a phone; the driver makes them all.)
        app.engine().control().set_content_culling(true);
        app.press(&row).unwrap();
        let there = |s: &nsh_testing::Screen| at(s, step).is_some_and(|y| (y - was).abs() < 2.0);
        let came = app.wait_until("there", Duration::from_secs(10), there).is_ok();
        app.wait(Duration::from_millis(1500)).unwrap();
        assert!(came && there(app.screen()), "opened again {again}: was at {was}, came {came}, now {:?}: {:?}", at(app.screen(), step), app.screen().texts());
    }
}

/// The app talking to nova, a bot, on a phone that shows notifications,
/// with Notes set to `notify`.
struct Away {
    runtime: tokio::runtime::Runtime,
    session: std::sync::Arc<Session>,
    _served: computer::Computer,
    nova: String,
    id: String,
    storage: std::sync::Arc<MemoryStorage>,
}

fn away_from_nova(notify: &str) -> (Headless, Away) {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let nova = agent_in_a_space(&runtime, &session, FAKE_PI);
    let id = format!("me@127.0.0.1:{}", served.port);
    let storage = MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([{ "name": "Studio", "host": "127.0.0.1", "port": served.port, "user": "me", "fingerprint": served.fingerprint, "password": "open sesame" }]).to_string()),
        ("open".to_owned(), id.clone()),
        ("prefs".to_owned(), serde_json::json!({ "leads": { id.clone(): { "bot": "nova" } }, "bots": { format!("{id}\0trainer"): { "bot": "trainer", "command": ["pi"] } }, "notify": notify }).to_string()),
    ]);
    let out = Away { runtime, session, _served: served, nova, id, storage: storage.clone() };
    out.core("terminal.label", serde_json::json!({ "terminal": out.nova, "labels": { "yonder.bot": "nova" } }));
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(storage);
    let mut app = Headless::start(config).unwrap();
    app.set_environment("a phone that tells", |e| e.notifications = true).unwrap();
    app.wait_for_within("id:conversation", Duration::from_secs(45)).unwrap();
    (app, out)
}

impl Away {
    fn core(&self, method: &str, params: serde_json::Value) {
        self.runtime.block_on(async { self.session.connect().await.call(method, params).await.unwrap() });
    }

    /// Nova's status is `is`, as its core says.
    fn status(&self, is: &str) -> bool {
        hc_terminals(&self.session).iter().any(|t| t["address"] == self.nova.as_str() && t["status"] == is)
    }

    /// Nova, sent `going`, finishes.
    fn finish(&self, app: &mut Headless) {
        app.wait_until("it works", SLOW, |_| self.status("working")).unwrap();
        std::fs::write(self.session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl.done"), "").unwrap();
        app.wait_until("it is done", SLOW, |_| !self.status("working")).unwrap();
    }
}

/// The notifications shown so far.
fn told(s: &nsh_testing::Screen) -> Vec<nsh_core::notifications::Notification> {
    use nsh_core::{notifications::NotificationCommand, Command};
    s.commands().iter().filter_map(|(_, c)| if let Command::Notification(NotificationCommand::Show { notification, .. }) = c { Some(notification.clone()) } else { None }).collect()
}

/// Stands between the app and a computer: its lines can be cut, as a phone
/// does an app's put away, and new ones kept waiting.
struct Between {
    port: u16,
    cut: tokio::sync::watch::Sender<()>,
    held: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// What the computer says is lost, what is said to it is not.
    mute: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// The lines there are now pass nothing more and don't end, as when a
    /// phone changes networks; new ones do.
    gone: tokio::sync::watch::Sender<()>,
    /// When each line was asked for.
    asked: std::sync::Arc<std::sync::Mutex<Vec<std::time::Instant>>>,
    /// How many bytes the computer said.
    heard: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

async fn between(to: u16) -> Between {
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let made = Between { port, cut: tokio::sync::watch::Sender::new(()), gone: tokio::sync::watch::Sender::new(()), held: Default::default(), mute: Default::default(), asked: Default::default(), heard: Default::default() };
    let (cut, gone, held, mute, asked, heard) = (made.cut.clone(), made.gone.clone(), made.held.clone(), made.mute.clone(), made.asked.clone(), made.heard.clone());
    tokio::spawn(async move {
        while let Ok((near, _)) = socket.accept().await {
            asked.lock().unwrap().push(std::time::Instant::now());
            let (mut cut, mut gone, held, mute, heard) = (cut.subscribe(), gone.subscribe(), held.clone(), mute.clone(), heard.clone());
            tokio::spawn(async move {
                while held.load(std::sync::atomic::Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let far = tokio::net::TcpStream::connect(("127.0.0.1", to)).await.unwrap();
                let ((mut hears, mut says), (mut from, mut into)) = (near.into_split(), far.into_split());
                let back = async {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut some = vec![0; 65536];
                    while let Ok(n @ 1..) = from.read(&mut some).await {
                        heard.fetch_add(n, std::sync::atomic::Ordering::SeqCst);
                        if !mute.load(std::sync::atomic::Ordering::SeqCst) && says.write_all(&some[..n]).await.is_err() {
                            break;
                        }
                    }
                };
                tokio::select! {
                    _ = tokio::io::copy(&mut hears, &mut into) => {}
                    _ = back => {}
                    _ = cut.changed() => {}
                    _ = gone.changed() => std::future::pending().await,
                }
            });
        }
    });
    made
}

/// The line gone and not saying so (another network), what an agent said
/// meanwhile shows soon after the app is back in front, or, looked at all
/// the while, once a read brings nothing: not as the line's keepalives
/// fail, over a minute later.
#[test]
fn what_came_over_a_line_that_died_in_silence_shows_soon() {
    use nsh_core::platform::Lifecycle;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let between = runtime.block_on(between(served.port));
    let mut app = connected(&computer::Computer { port: between.port, fingerprint: served.fingerprint.clone() });
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    let send = |text: &str| runtime.block_on(async { session.connect().await.call("terminal.send", serde_json::json!({ "terminal": address, "text": text })).await.unwrap() });
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    send("hello");
    app.wait_for_within("text:Done with hello", SLOW).unwrap();

    // (On the list, where no read is watched for being slow.)
    app.back().unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    app.set_environment("away", |e| e.lifecycle = Lifecycle::Background).unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    between.gone.send_replace(());
    send("one");
    app.wait(Duration::from_secs(1)).unwrap();
    app.set_environment("back", |e| e.lifecycle = Lifecycle::Active).unwrap();
    app.wait_for_within("text:Done with one", Duration::from_secs(20)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();
    app.wait_for_within("text:Done with one", Duration::from_secs(5)).unwrap();

    app.wait(Duration::from_secs(2)).unwrap();
    between.gone.send_replace(());
    send("two");
    app.wait_for_within("text:Done with two", Duration::from_secs(28)).unwrap();
}

/// Its lines cut in the middle of turn after turn, a conversation shows
/// each word once and in order; and with nothing said, next to nothing
/// crosses the line.
#[test]
fn a_line_cut_again_and_again_loses_and_doubles_nothing() {
    use std::sync::atomic::Ordering::SeqCst;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let between = runtime.block_on(between(served.port));
    let mut app = connected(&computer::Computer { port: between.port, fingerprint: served.fingerprint.clone() });
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    let send = |text: &str| runtime.block_on(async { session.connect().await.call("terminal.send", serde_json::json!({ "terminal": address, "text": text })).await.unwrap() });
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    let words = ["apple", "brick", "cloud", "drum", "eagle", "flint"];
    for (i, word) in words.iter().enumerate() {
        send(word);
        app.wait(Duration::from_millis(90 * i as u64)).unwrap();
        between.cut.send_replace(());
        app.wait_for_within(&format!("text:Done with {word}"), SLOW).unwrap();
    }
    app.wait(Duration::from_secs(2)).unwrap();
    let texts = app.screen().texts();
    let shown: Vec<&str> = texts.iter().map(|t| t.trim()).filter(|t| words.iter().any(|w| t == w || t.strip_prefix("Done with ") == Some(w))).collect();
    let all: Vec<String> = words.iter().flat_map(|w| [w.to_string(), format!("Done with {w}")]).collect();
    assert_eq!(shown, all);

    let before = between.heard.load(SeqCst);
    app.wait(Duration::from_secs(10)).unwrap();
    let took = between.heard.load(SeqCst) - before;
    // (Machines and templates send no events: the engine asks every 5 s.)
    assert!(took < 6000, "{took} bytes in 10 s though nothing was said");
}

/// A Yonder there from before it could tell (`yonder follow`): what to do
/// is said, not nothing.
#[test]
fn a_yonder_too_old_is_said() {
    use std::os::unix::fs::PermissionsExt;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let old = session.root.join("yonder");
    std::fs::write(&old, "#!/bin/sh\necho \"error: unrecognized subcommand 'follow'\" >&2\nexit 2\n").unwrap();
    std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(session.root.join("config/herdr-core/templates/scout.md"), format!("---\nname: scout\ndescription: looks\ncommand: exec '{}' worker exec scout\n---\n", old.display())).unwrap();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("text:/too old for this app/", SLOW).unwrap();
}

/// A line lost and back in a moment (the app put away a while) moves
/// nothing on the page, and is dialed at once; one that stays down is said.
#[test]
fn a_line_back_in_a_moment_is_not_said() {
    use std::sync::atomic::Ordering::SeqCst;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    agent_in_a_space(&runtime, &session, FAKE_PI);
    let between = runtime.block_on(between(served.port));
    let mut app = connected(&computer::Computer { port: between.port, fingerprint: served.fingerprint.clone() });
    app.wait_for_within("id:talk:t1", Duration::from_secs(45)).unwrap();
    let down = |s: &nsh_testing::Screen| s.count("id:link-banner") == Ok(1);
    // The line has stood a while.
    let _ = app.wait_until("nothing", Duration::from_secs(6), |_| false);

    let (before, at) = (between.asked.lock().unwrap().len(), std::time::Instant::now());
    between.cut.send_replace(());
    // Not waited on the app: nothing on its page changes.
    while between.asked.lock().unwrap().len() == before && at.elapsed() < SLOW {
        std::thread::sleep(Duration::from_millis(10));
    }
    let took = *between.asked.lock().unwrap().get(before).expect("dialed again") - at;
    assert!(took < Duration::from_millis(400), "{took:?}");
    assert!(app.wait_until("said", Duration::from_secs(4), down).is_err(), "said, though back in a moment");
    // It works again: what changes there shows.
    let other = agent_in_a_space(&runtime, &session, FAKE_PI);
    app.wait_for_within(&format!("id:talk:{other}"), SLOW).unwrap();

    between.held.store(true, SeqCst);
    between.cut.send_replace(());
    app.wait_until("said once it stays down", Duration::from_secs(10), down).unwrap();
    between.held.store(false, SeqCst);
    // Back as it is said: it stays long enough to be read.
    app.wait_until("back, said", SLOW, |s| s.count("text:Connected again.") == Ok(1)).unwrap();
    app.wait_until("no longer said", SLOW, |s| !down(s)).unwrap();
}

/// Out of sight, the phone tells the answer to what was written from it,
/// and an agent that waits; not a turn nobody here asked for (Notes:
/// Important only), and nothing in front. Pressed, the agent's page opens;
/// in front again, they go.
#[test]
fn out_of_sight_the_phone_tells_an_answer_and_a_question() {
    use nsh_core::notifications::{NotificationCommand as N, NotificationEvent};
    use nsh_core::platform::Lifecycle;
    use nsh_core::{Command, EventKind, EventPayload, PayloadValue, ROOT_ID};
    let (mut app, out) = away_from_nova("Important");

    // Written from the phone, answered once it is out of sight.
    app.type_text("id:talk", "going").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("it works", SLOW, |_| out.status("working")).unwrap();
    app.set_environment("away", |e| e.lifecycle = Lifecycle::Background).unwrap();
    out.finish(&mut app);
    app.wait_until("the answer told", SLOW, |s| told(s).len() == 1).unwrap();
    let first = told(app.screen()).remove(0);
    assert_eq!((first.title.as_str(), first.body.as_str()), ("nova finished", "Studio"));
    assert!(first.id.starts_with(&out.id) && first.id.ends_with(&out.nova), "{first:?}");

    // A turn another screen asked for: not told. One that waits: told, in
    // the same one's place.
    out.core("terminal.send", serde_json::json!({ "terminal": out.nova, "text": "going" }));
    out.finish(&mut app);
    let _ = app.wait_until("nothing", Duration::from_secs(2), |s| told(s).len() > 1);
    assert_eq!(told(app.screen()).len(), 1, "{:?}", told(app.screen()));
    out.core("terminal.send", serde_json::json!({ "terminal": out.nova, "text": "ask" }));
    app.wait_until("the question told", SLOW, |s| told(s).len() == 2).unwrap();
    let second = told(app.screen()).remove(1);
    assert_eq!((second.title.as_str(), &second.id), ("nova needs you", &first.id));

    // In front, they go; pressed, its page.
    app.set_environment("back", |e| e.lifecycle = Lifecycle::Active).unwrap();
    app.wait_until("they go", SLOW, |s| s.sent(&Command::Notification(N::CloseAll))).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:bot:nova", SLOW).unwrap();
    assert_eq!(app.screen().count("id:talk"), Ok(0));
    app.press("id:tab-spaces").unwrap();
    app.wait_until("the spaces", SLOW, |s| s.count("id:home") == Ok(0)).unwrap();
    app.engine().control().dispatch_event(ROOT_ID, EventKind::Notification, EventPayload::Map(vec![(NotificationEvent::PRESSED, PayloadValue::Str(second.id.as_str().into()))]));
    app.wait_for_within("id:conversation", SLOW).unwrap();
    // Its way back is to the agents, whichever tab was left.
    app.press("id:menu").unwrap();
    app.wait_for_within("id:bot:nova", SLOW).unwrap();
}

/// Yonder's command line on the computer of `out`, as nova, and with what
/// it printed.
fn as_nova(out: &Away) -> impl Fn(&[&str]) -> String {
    let (session, bin) = (out.session.clone(), std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder"));
    move |args| {
        let ran = session.command(&bin).env("YONDER_HC", herdc_testkit::core_binary()).env("YONDER_BOT", "nova").current_dir(session.home()).args(args).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ran.stderr));
        String::from_utf8_lossy(&ran.stdout).into_owned()
    }
}

/// Presses the phone's own notification `id`.
fn press_told(app: &mut Headless, id: &str) {
    use nsh_core::notifications::NotificationEvent;
    use nsh_core::{EventKind, EventPayload, PayloadValue, ROOT_ID};
    app.engine().control().dispatch_event(ROOT_ID, EventKind::Notification, EventPayload::Map(vec![(NotificationEvent::PRESSED, PayloadValue::Str(id.into()))]));
}

/// What a bot asks is told out of sight, and answered from there or over
/// the field of any conversation, once: the answer reaches the bot.
#[test]
fn what_a_bot_asks_is_told_and_answered_over_the_field() {
    use nsh_core::platform::Lifecycle;
    let (mut app, out) = away_from_nova("Important");
    let yonder = as_nova(&out);
    let asks = || serde_json::from_str::<serde_json::Value>(&yonder(&["matters", "--json"])).unwrap()["asks"].clone();
    let of = |id: &str| asks().as_array().unwrap().iter().find(|a| a["id"] == id).unwrap().clone();
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    assert_eq!(app.screen().count("id:inbox"), Ok(0));

    // Out of sight: told; pressed, it is there to be answered, over
    // whatever page shows.
    app.set_environment("away", |e| e.lifecycle = Lifecycle::Background).unwrap();
    yonder(&["ask", "set", "Stop gpu-box?", "--why", "idle for 9 days", "--option", "Stop it", "--option", "Keep it"]);
    app.wait_until("the ask told", SLOW, |s| told(s).len() == 1).unwrap();
    let ask = told(app.screen()).remove(0);
    assert_eq!((ask.title.as_str(), ask.body.as_str()), ("nova needs you", "Stop gpu-box?"));
    app.set_environment("back", |e| e.lifecycle = Lifecycle::Active).unwrap();
    press_told(&mut app, &ask.id);
    app.wait_for_within("id:ask:Q-0001 >> text:idle for 9 days", SLOW).unwrap();
    // The one it would pick stands out.
    app.wait_for_within("id:answer:Q-0001:1 >> text:Suggested", SLOW).unwrap();
    app.press("id:answer:Q-0001:2").unwrap();
    app.wait_for_within("id:matter >> text:/Waits till it is free/", SLOW).unwrap();
    assert_eq!((&of("Q-0001")["answer"], &of("Q-0001")["sent"]), (&"Keep it".into(), &"pending".into()));
    // Nova is seen to move before the ledger says it was told: hc is slow
    // to say it went.
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    let slow = out.session.path("slow-hc");
    std::fs::write(&slow, format!("#!/bin/sh\n'{}' \"$@\"; went=$?\n[ \"$1\" != send ] || sleep 4\nexit $went\n", herdc_testkit::core_binary().display())).unwrap();
    std::fs::set_permissions(&slow, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let mut daemon = out.session.command(&bin).env("YONDER_HC", &slow).args(["daemon", "--once"]).spawn().unwrap();
    app.wait_for_within("id:matter >> text:/Told to it/", SLOW).unwrap();
    assert!(daemon.wait().unwrap().success());
    assert_eq!(of("Q-0001")["sent"], "sent");
    app.back().unwrap();
    app.wait_until("the conversation", SLOW, |s| s.count("id:matter") == Ok(0)).unwrap();

    // Short, with two answers: decided over the field; just come, a tap
    // meant for something else decides nothing.
    yonder(&["ask", "set", "Stop the other?", "--why", "idle for 8 days", "--option", "Stop it", "--option", "Keep it"]);
    app.wait_for_within("id:inbox >> text:idle for 8 days", SLOW).unwrap();
    app.wait(Duration::from_millis(900)).unwrap();
    app.press("id:quick:Q-0002:2").unwrap();
    app.wait_until("answered", SLOW, |s| s.count("id:inbox") == Ok(0)).unwrap();
    assert_eq!(of("Q-0002")["answer"], "Keep it");

    // More to them: opened, and decided on their cards, in the person's own
    // words too, or not at all. At home as well, and its bot's row says so.
    for q in ["Which name?", "Anything else?"] {
        yonder(&["ask", "set", q]);
    }
    app.wait_for_within("id:inbox >> text:Needs your word 2", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:asks:nova", SLOW).unwrap();
    app.wait_until("the notes gone", SLOW, |s| s.count("text:/ more$/") == Ok(0) && s.count("label:Not now") == Ok(0)).unwrap();
    app.press("id:inbox").unwrap();
    app.wait_for_within("id:ask:Q-0003", SLOW).unwrap();
    // Left half written, it is there again, for that ask only; and once
    // sent it is let go.
    let words = "-n it's $HOME\nand more";
    let prompt = |app: &mut Headless, id: &str| {
        app.press(&format!("id:own-words:{id}")).unwrap();
        app.wait_for_within("id:prompt", SLOW).unwrap();
        app.screen().input_text("id:prompt").ok().flatten().unwrap_or_default().to_owned()
    };
    // (Writing, the sheet is out of the way.)
    let cancel = |app: &mut Headless| {
        app.press("text:Cancel").unwrap();
        app.wait_until("the dialog gone", SLOW, |s| s.count("id:prompt") == Ok(0)).unwrap();
        app.press("id:inbox").unwrap();
        app.wait_for_within("id:ask:Q-0003", SLOW).unwrap();
    };
    assert_eq!(prompt(&mut app, "Q-0003"), "");
    app.type_text("id:prompt", words).unwrap();
    cancel(&mut app);
    assert_eq!(prompt(&mut app, "Q-0004"), "");
    cancel(&mut app);
    assert_eq!(prompt(&mut app, "Q-0003"), words);
    let kept = || out.storage.entries().get("drafts").is_some_and(|d| d.contains("ask:Q-0003"));
    assert!(kept());
    app.press("text:Send").unwrap();
    app.wait_until("sent, its draft let go", SLOW, |_| !kept()).unwrap();
    app.wait_until("one left", SLOW, |s| s.count("id:inbox >> text:Anything else?") == Ok(1)).unwrap();
    app.press("id:inbox").unwrap();
    app.wait_for_within("id:put-away:Q-0004", SLOW).unwrap();
    app.press("id:put-away:Q-0004").unwrap();
    app.wait_until("nothing left", SLOW, |s| s.count("id:inbox") == Ok(0) && s.count("id:inbox-sheet") == Ok(0)).unwrap();
    assert_eq!((&of("Q-0003")["answer"], &of("Q-0004")["state"]), (&words.into(), &"dismissed".into()));

    // Nova stopped at a choice: a press from home, its conversation.
    out.core("terminal.send", serde_json::json!({ "terminal": out.nova, "text": "ask" }));
    app.wait_for_within("id:inbox >> text:nova waits for you to choose", SLOW).unwrap();
    if app.screen().count("label:Not now") != Ok(0) {
        app.press("label:Not now").unwrap();
    }
    app.press("id:inbox").unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();
    assert_eq!(app.screen().count("id:inbox"), Ok(0), "its conversation shows it");
}

/// What a bot said last, and what came of its reminder, are told out of
/// sight with what they say, and are over the field and the list till they
/// were seen: on screen in its conversation, or in the sheet; then nowhere.
#[test]
fn what_is_new_is_told_and_shown_till_it_was_seen() {
    use nsh_core::platform::Lifecycle;
    let (mut app, out) = away_from_nova("Important");
    let yonder = as_nova(&out);
    let news = || serde_json::from_str::<serde_json::Value>(&yonder(&["matters", "--json"])).unwrap()["news"].as_array().unwrap().len();
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    yonder(&["remind", "set", "read the news: pick three", "--every", "6h"]);
    yonder(&["daemon", "--once"]);
    // A turn of the person's, ended, and heard.
    let turn = |app: &mut Headless, words: &str| {
        let ended = || hc_terminals(&out.session).iter().find(|t| t["address"] == out.nova.as_str()).and_then(|t| t["turn"].as_u64()).unwrap_or(0);
        let before = ended();
        out.core("terminal.send", serde_json::json!({ "terminal": out.nova, "text": words }));
        app.wait_until("its turn over", SLOW, |_| ended() > before && !out.status("working")).unwrap();
        yonder(&["daemon", "--once"]);
    };

    // Looked at, it is seen as it comes.
    app.wait_for_within("id:conversation", SLOW).unwrap();
    turn(&mut app, "today one");
    app.wait_for_within("text:Done with today one", SLOW).unwrap();
    app.wait_until("seen", SLOW, |_| news() == 0).unwrap();

    // Away: told once, with what it says; seen elsewhere, no longer.
    app.set_environment("away", |e| e.lifecycle = Lifecycle::Background).unwrap();
    turn(&mut app, "today two");
    app.wait_until("told", SLOW, |s| told(s).len() == 1).unwrap();
    let it = told(app.screen()).remove(0);
    assert_eq!((it.title.as_str(), it.body.as_str()), ("nova", "Done with today two"));
    assert_eq!(news(), 1);
    app.set_environment("back", |e| e.lifecycle = Lifecycle::Active).unwrap();
    app.wait_until("seen", SLOW, |_| news() == 0).unwrap();

    // At home: over the list, with what came of a reminder; all of it in
    // the sheet, and seen once that is closed.
    app.back().unwrap();
    app.wait_for_within("id:bot:nova", SLOW).unwrap();
    turn(&mut app, "today three");
    app.wait_for_within("id:inbox >> text:nova: Done with today three", SLOW).unwrap();
    assert_eq!(app.screen().count("id:bot:trainer"), Ok(0), "seen running before, deleted there since");
    yonder(&["remind", "now", "R-0001"]);
    for _ in 0..40 {
        yonder(&["daemon", "--once"]);
        if serde_json::from_str::<serde_json::Value>(&yonder(&["matters", "--json"])).unwrap()["runs"][0]["state"] == "open" {
            break;
        }
        app.wait(Duration::from_millis(500)).unwrap();
    }
    yonder(&["remind", "done", "R-0001", "three **stories**, one big"]);
    app.wait_for_within("id:inbox >> text:News 2", SLOW).unwrap();
    app.wait_for_within("id:inbox >> text:nova · read the news: three stories, one big", SLOW).unwrap();
    app.press("id:inbox").unwrap();
    app.wait_for_within("id:inbox-sheet >> text:nova · read the news", SLOW).unwrap();
    assert_eq!(app.screen().count("id:inbox-sheet >> id:see:nova"), Ok(2));
    assert_eq!(news(), 2, "not before it was read");
    app.back().unwrap();
    app.wait_until("gone", SLOW, |s| s.count("id:inbox") == Ok(0)).unwrap();
    app.wait_until("seen", SLOW, |_| news() == 0).unwrap();

    // What came of it each time stays with the reminder, in Settings.
    app.press("label:Settings").unwrap();
    app.wait_for_within("id:task:R-0001 >> text:/three stories, one big$/", SLOW).unwrap();
    app.press("id:task:R-0001").unwrap();
    app.wait_for_within("id:matter >> text:Has a result", SLOW).unwrap();
}

/// An error is no question: said as what it is, once, with why; what is
/// written goes to it as ever.
#[test]
fn one_stopped_at_an_error_does_not_ask() {
    let (mut app, out) = away_from_nova("Important");
    let yonder = as_nova(&out);
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    yonder(&["daemon", "--once"]);
    app.type_text("id:talk", "fails").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("at an error", SLOW, |_| out.status("error")).unwrap();
    app.wait_for_within("text:/You hit your usage limit/", SLOW).unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    assert_eq!(app.screen().count("id:asked"), Ok(0));

    yonder(&["daemon", "--once"]);
    yonder(&["daemon", "--once", "--now", "2099-01-01T00:00:00Z"]);
    app.back().unwrap();
    app.wait_for_within("id:bot:nova >> text:Stopped at an error", SLOW).unwrap();
    app.wait_for_within("id:inbox >> text:nova stopped at an error", SLOW).unwrap();
    assert_eq!(app.screen().count("id:inbox >> text:Needs your word"), Ok(1), "one thing, not two");

    app.press("id:bot:nova").unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();
    app.type_text("id:talk", "carry on").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with carry on", SLOW).unwrap();
}

/// What could not be done is run again where it says so; a press on what
/// is new is its conversation.
#[test]
fn what_failed_is_run_again_where_it_says_so() {
    let (mut app, out) = away_from_nova("Important");
    let yonder = as_nova(&out);
    let matters = || serde_json::from_str::<serde_json::Value>(&yonder(&["matters", "--json"])).unwrap();
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    yonder(&["remind", "set", "read the news: pick three", "--every", "6h"]);
    app.back().unwrap();
    app.wait_for_within("id:bot:nova", SLOW).unwrap();
    let fails = |app: &mut Headless, runs: usize| {
        for _ in 0..40 {
            yonder(&["daemon", "--once"]);
            let m = matters();
            if m["runs"].as_array().unwrap().len() == runs && m["runs"][0]["state"] == "open" {
                break;
            }
            app.wait(Duration::from_millis(500)).unwrap();
        }
        yonder(&["remind", "done", "R-0001", "no credits left", "--failed"]);
        app.wait_for_within("id:inbox >> text:/no credits left/", SLOW).unwrap();
        app.press("id:inbox").unwrap();
        app.wait_for_within("id:inbox-sheet >> text:/no credits left/", SLOW).unwrap();
    };
    yonder(&["remind", "now", "R-0001"]);
    fails(&mut app, 1);
    app.press("id:again:R-0001").unwrap();
    app.wait_until("gone off again", SLOW, |s| s.count("id:inbox") == Ok(0) && matters()["runs"].as_array().unwrap().len() == 2).unwrap();
    fails(&mut app, 2);
    app.press("id:inbox-sheet >> text:/no credits left/").unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();
}

/// What goes off by itself, and what a bot waits for, are in Settings.
#[test]
fn what_a_bot_waits_for_is_in_settings() {
    let (mut app, out) = away_from_nova("Important");
    let yonder = as_nova(&out);
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    let came = out.session.path("came");
    yonder(&["wait", "set", "PR 412 merged", "--when", &format!("test -e '{}'", came.display()), "--then", "ship it", "--every", "1h30m", "--for", "3d"]);
    app.back().unwrap();
    app.press("label:Settings").unwrap();
    app.wait_for_within("id:wait:W-0001", SLOW).unwrap();
    app.wait_for_within("text:Every 1h30m", SLOW).unwrap();
    app.wait_for_within("text:Stops in 3d", SLOW).unwrap();
    app.press("id:wait:W-0001").unwrap();
    app.wait_for_within("text:Once it comes: ship it", SLOW).unwrap();
    app.back().unwrap();
    app.wait_until("the sheet gone", SLOW, |s| s.count("id:matter") == Ok(0)).unwrap();
    yonder(&["wait", "cancel", "W-0001"]);
    app.wait_until("no longer waited for", SLOW, |s| s.count("id:wait:W-0001") == Ok(0)).unwrap();
}

/// From what a bot asks to its conversation, at its newest words; what is
/// written in it is for that bot, whichever was shown before.
#[test]
fn from_what_a_bot_asks_to_its_conversation_and_back() {
    let (mut app, out) = away_from_nova("Important");
    let ops = agent_in_a_space(&out.runtime, &out.session, r"printf '\033]7501;state=idle:app=example-agent\033\\'; exec sleep 100000");
    out.core("terminal.label", serde_json::json!({ "terminal": ops, "labels": { "yonder.bot": "ops" } }));
    let yonder = as_nova(&out);
    for (bot, asks) in [("nova", "Stop gpu-box?"), ("ops", "Which disk?")] {
        yonder(&["bot", "new", bot, "--harness", "pi"]);
        yonder(&["ask", "set", asks, "--to", bot]);
    }
    let written = |s: &nsh_testing::Screen| s.input_text("id:talk").ok().flatten().unwrap_or_default().to_owned();

    // Its conversation left far from its end.
    app.type_text("id:talk", "long").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("the answer from its start", SLOW, |s| s.count("text:Line 60 of it") == Ok(1) && s.count("id:jump") == Ok(1)).unwrap();
    app.back().unwrap();
    // (What was just asked is told over the page's top for a moment.)
    app.wait_until("home", SLOW, |s| s.count("id:home") == Ok(1) && s.count("label:Not now") == Ok(0)).unwrap();
    app.press("id:inbox").unwrap();
    app.wait_for_within("id:ask:Q-0001", SLOW).unwrap();
    app.press("id:see:nova").unwrap();
    app.wait_until("at its newest words", SLOW, |s| s.count("id:conversation") == Ok(1) && s.count("text:Line 60 of it") == Ok(1) && s.count("id:jump") == Ok(0) && s.count("id:inbox-sheet") == Ok(0)).unwrap();

    // To ops's from nova's: its field is its own, and nova's is nova's
    // again back at it.
    app.type_text("id:talk", "for nova").unwrap();
    app.press("id:inbox").unwrap();
    app.wait_for_within("id:ask:Q-0002", SLOW).unwrap();
    app.press("id:see:ops").unwrap();
    app.wait_until("ops's field, empty", SLOW, |s| s.count("id:terminal") == Ok(1) && s.count("id:talk") == Ok(1) && written(s).is_empty()).unwrap();
    app.type_text("id:talk", "for ops").unwrap();
    app.back().unwrap();
    app.wait_until("nova's words", SLOW, |s| s.count("id:conversation") == Ok(1) && written(s) == "for nova").unwrap();
    app.press("id:bot-switch").unwrap();
    pick(&mut app, "bot:ops");
    app.wait_until("ops's words", SLOW, |s| written(s) == "for ops").unwrap();
}

/// What came for a bot and has waited an hour is told of, and gone once it
/// takes it.
#[test]
fn what_waits_an_hour_for_a_bot_is_told_of() {
    let (mut app, out) = away_from_nova("Important");
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    let run = |args: &[&str]| {
        let ran = out.session.command(&bin).env("YONDER_HC", herdc_testkit::core_binary()).env("YONDER_BOT", "nova").current_dir(out.session.home()).args(args).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ran.stderr));
    };
    let ledger = |sql: &str| assert!(std::process::Command::new("sqlite3").arg(out.session.path(".yonder/ledger.db")).arg(sql).status().unwrap().success());
    run(&["bot", "new", "nova", "--harness", "pi"]);
    run(&["bot", "new", "ops", "--harness", "pi"]);
    run(&["remind", "set", "look at the disk", "--in", "1m", "--to", "ops"]);
    run(&["daemon", "--once", "--now", "2099-01-01T00:00:00Z"]);
    app.back().unwrap();
    app.wait_for_within("id:bot:nova", SLOW).unwrap();
    assert_eq!(app.screen().count("id:inbox"), Ok(0));
    ledger("UPDATE deliveries SET created_at = '2026-01-05T08:20:00Z' WHERE bot = 'ops'");
    app.wait_for_within("id:inbox >> text:Messages for ops are held up", SLOW).unwrap();
    ledger("UPDATE deliveries SET state = 'sent' WHERE bot = 'ops'");
    app.wait_until("it is over", SLOW, |s| s.count("id:inbox") == Ok(0)).unwrap();
}

/// A scheduled task, a worker and a bot, changed on the phone: saved on the
/// computer, a wrong time or definition not, and what a bot changed
/// meanwhile not written over unasked. What isn't saved is still there
/// when one comes back.
#[test]
fn a_scheduled_task_and_a_worker_are_changed_by_hand() {
    let (mut app, out) = away_from_nova("Important");
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    let yonder = |args: &[&str]| {
        let ran = out.session.command(&bin).env("YONDER_HC", herdc_testkit::core_binary()).args(args).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ran.stderr));
        String::from_utf8_lossy(&ran.stdout).into_owned()
    };
    let read = |id: &str| serde_json::from_str::<serde_json::Value>(&yonder(&["edit", id])).unwrap();
    let write = |app: &mut Headless, field: &str, words: &str| {
        app.clear(field).unwrap();
        app.type_text(field, words).unwrap();
    };
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    yonder(&["worker", "new", "scout", "--harness", "pi"]);
    let made = read("scout");
    let mut to = made.clone();
    to["toml"] = "name = \"scout\"\ndescription = \"looks\"\nharness = \"pi\"\n".into();
    yonder(&["edit", "scout", &to.to_string()]);
    yonder(&["remind", "set", "the releases", "--every", "1d", "--to", "nova"]);
    out.core("terminal.send", serde_json::json!({ "terminal": out.nova, "text": "going" }));
    out.finish(&mut app);
    app.back().unwrap();
    app.press("label:Settings").unwrap();
    app.wait_for_within("id:task:R-0001", SLOW).unwrap();
    app.press("id:task:R-0001").unwrap();
    app.wait_for_within("id:task-change", SLOW).unwrap();
    app.press("id:task-change").unwrap();
    app.wait_until("its words", SLOW, |s| s.input_text("id:content") == Ok(Some("the releases"))).unwrap();
    assert_eq!(app.screen().count("id:change-save"), Ok(0));

    // A time that is none is said so before it is saved; a good one, when
    // it goes off next.
    write(&mut app, "id:when", "soon");
    app.wait_for_within("text:/^Not a time to come/", SLOW).unwrap();
    app.press("id:change-save").unwrap();
    app.wait_for_within("id:change-says >> text:/^Not saved: Not a time/", SLOW).unwrap();
    write(&mut app, "id:when", "daily@21:30");
    app.wait_for_within("text:/^Next .* 21:30, by the computer/", SLOW).unwrap();
    write(&mut app, "id:content", "it's the new releases");
    // Left and come back to: still there.
    app.back().unwrap();
    app.wait_until("the list", SLOW, |s| s.count("id:when") == Ok(0)).unwrap();
    app.press("id:task:R-0001").unwrap();
    app.wait_for_within("id:task-change", SLOW).unwrap();
    app.press("id:task-change").unwrap();
    app.wait_for_within("id:change-undo", SLOW).unwrap();
    assert_eq!(app.screen().input_text("id:content"), Ok(Some("it's the new releases")));
    assert_eq!(read("R-0001")["content"], "the releases");

    // A bot changes how it is done: told, and only what was changed here
    // goes over it.
    let mut theirs = read("R-0001");
    theirs["how"] = "look at six".into();
    yonder(&["edit", "R-0001", &theirs.to_string()]);
    app.press("id:change-save").unwrap();
    app.wait_for_within("id:change-mine", SLOW).unwrap();
    assert_eq!(read("R-0001")["content"], "the releases");
    app.press("id:change-mine").unwrap();
    app.wait_for_within("id:change-says >> text:/^Saved/", SLOW).unwrap();
    let now = read("R-0001");
    assert_eq!((&now["content"], &now["when"], &now["how"]), (&"it's the new releases".into(), &"daily@21:30".into(), &"look at six".into()));
    app.wait_until("nothing to save", SLOW, |s| s.count("id:change-save") == Ok(0)).unwrap();

    // Gone off now, its time stays.
    app.back().unwrap();
    app.wait_for_within("id:task:R-0001 >> text:it's the new releases", SLOW).unwrap();
    app.press("id:task:R-0001").unwrap();
    app.wait_for_within("id:task-now", SLOW).unwrap();
    app.press("id:task-now").unwrap();
    app.wait_for_within("text:Begun", SLOW).unwrap();
    app.wait_until("it went off", SLOW, |_| serde_json::from_str::<serde_json::Value>(&yonder(&["matters", "--json"])).unwrap()["runs"][0]["reminder"] == "R-0001").unwrap();
    assert_eq!(read("R-0001")["next"], now["next"]);

    app.wait_until("the note gone", SLOW, |s| s.count("text:Begun") == Ok(0)).unwrap();

    // Called off, it is out of the way of those that go on.
    yonder(&["remind", "set", "the weather", "--every", "1d", "--to", "nova"]);
    yonder(&["remind", "cancel", "R-0001"]);
    out.core("terminal.send", serde_json::json!({ "terminal": out.nova, "text": "going" }));
    out.finish(&mut app);
    app.wait_for_within("id:task:R-0002", SLOW).unwrap();
    app.wait_until("folded away", SLOW, |s| s.count("id:task:R-0001") == Ok(0) && s.count("id:stopped") == Ok(1)).unwrap();
    app.press("id:stopped").unwrap();
    app.wait_for_within("id:task:R-0001", SLOW).unwrap();

    // The worker: broken, not saved; mended, it is, on its row
    // too.
    app.wait_for_within("id:defined:scout >> text:looks · pi", SLOW).unwrap();
    app.press("id:defined:scout").unwrap();
    app.wait_until("its definition", SLOW, |s| s.input_text("id:toml").is_ok_and(|t| t.is_some_and(|t| t.contains("looks")))).unwrap();
    write(&mut app, "id:toml", "name = \"scout\ndescription");
    app.press("id:change-save").unwrap();
    app.wait_for_within("id:change-says >> text:/^Not saved: worker.toml line /", SLOW).unwrap();
    assert_eq!(read("scout")["toml"], to["toml"]);
    // With the keyboard up, the text written in has the page; with only
    // its bar left, the other can be turned to.
    app.set_environment("the keyboard", |e| e.keyboard_height = px(300.0)).unwrap();
    app.wait_until("one text", SLOW, |s| s.count("id:toml") == Ok(1) && s.count("id:soul") == Ok(0)).unwrap();
    app.set_environment("its bar", |e| e.keyboard_height = px(48.0)).unwrap();
    app.wait_for_within("id:soul", SLOW).unwrap();
    write(&mut app, "id:toml", "name = \"scout\"\ndescription = \"looks closely\"\nharness = \"pi\"\n");
    write(&mut app, "id:soul", "It's yours to look.\n");
    app.press("id:change-save").unwrap();
    app.wait_for_within("id:change-says >> text:/^Saved/", SLOW).unwrap();
    assert_eq!(read("scout")["soul"], "It's yours to look.\n");
    app.back().unwrap();
    app.wait_for_within("id:defined:scout >> text:looks closely · pi", SLOW).unwrap();

    // A bot, too: it is so once started again, not while it works.
    let harness = out.session.path("pi");
    std::fs::write(&harness, format!("#!/bin/sh\n: > \"{}\"\n{FAKE_PI}", out.session.path("again").display())).unwrap();
    std::process::Command::new("chmod").arg("+x").arg(&harness).status().unwrap();
    app.press("id:defined:nova").unwrap();
    app.wait_until("its definition", SLOW, |s| s.input_text("id:toml").is_ok_and(|t| t.is_some_and(|t| t.contains("nova")))).unwrap();
    write(&mut app, "id:toml", &format!("name = \"nova\"\ndescription = \"leads\"\nharness = \"{}\"\n", harness.display()));
    app.press("id:change-save").unwrap();
    app.wait_for_within("id:change-says >> text:/^Saved. Restart it/", SLOW).unwrap();
    assert!(!out.session.path("again").exists());
    // Where the test's hc looks for what the save wrote for it.
    let templates = out.session.home().parent().unwrap().join("config/herdr-core/templates");
    std::fs::create_dir_all(&templates).unwrap();
    std::fs::copy(out.session.home().join(".config/herdr-core/templates/nova.md"), templates.join("nova.md")).unwrap();
    answer(&mut app, "Restart it", "It begins a new conversation");
    app.press("id:change-restart").unwrap();
    app.wait_for_within("id:change-says >> text:/^It is up again/", SLOW).unwrap();
    assert!(out.session.path("again").exists());
}

/// What a worker or a bot runs in and on is chosen, not written: saved at
/// once in its definition, the rest of which stays as it is, and what is
/// being written of it. A bot's page leads there.
#[test]
fn what_a_worker_or_a_bot_runs_on_is_chosen() {
    let (mut app, out) = away_from_nova("Important");
    lists_models(&out.session);
    std::fs::create_dir_all(out.session.path(".codex")).unwrap();
    std::fs::write(out.session.path(".codex/models_cache.json"), r#"{"models":[{"slug":"gpt-x","display_name":"GPT-X","visibility":"list","supported_reasoning_levels":[{"effort":"low"},{"effort":"high"}]}]}"#).unwrap();
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    let yonder = |args: &[&str]| {
        let ran = out.session.command(&bin).env("YONDER_HC", herdc_testkit::core_binary()).args(args).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ran.stderr));
        String::from_utf8_lossy(&ran.stdout).into_owned()
    };
    let read = |id: &str| serde_json::from_str::<serde_json::Value>(&yonder(&["edit", id])).unwrap();
    yonder(&["bot", "new", "nova", "--harness", "pi"]);
    yonder(&["worker", "new", "scout", "--harness", "pi"]);
    let mut to = read("scout");
    let toml = "name = \"scout\"\ndescription = \"looks\"\nharness = \"pi\" # the small one\nargs = [\"--no-skills\"]\n";
    to["toml"] = toml.into();
    yonder(&["edit", "scout", &to.to_string()]);
    out.core("terminal.send", serde_json::json!({ "terminal": out.nova, "text": "going" }));
    out.finish(&mut app);
    app.back().unwrap();
    app.press("label:Settings").unwrap();
    app.wait_for_within("id:defined:scout", SLOW).unwrap();
    app.press("id:defined:scout").unwrap();
    app.wait_for_within("id:change-runs >> text:Pi", SLOW).unwrap();
    app.clear("id:soul").unwrap();
    app.type_text("id:soul", "Look twice.").unwrap();

    // How hard it is to think isn't said there: asked, not made up.
    app.press("id:change-runs").unwrap();
    app.wait_for_within("id:model:fake/model-y", SLOW).unwrap();
    app.press("id:model:fake/model-y").unwrap();
    app.wait_for_within("id:level:low", SLOW).unwrap();
    assert!(read("scout")["toml"] == toml);
    app.press("id:level:low").unwrap();
    app.wait_for_within("id:change-runs >> text:Pi · model-y · Low", SLOW).unwrap();
    app.wait_for_within("id:change-says >> text:/^Saved/", SLOW).unwrap();
    let now = read("scout");
    assert_eq!(now["toml"], toml.replace("one\n", "one\nmodel = \"fake/model-y\"\n").replace("skills\"", "skills\", \"--thinking\", \"low\""));
    // What is being written waits, to be saved by itself.
    assert_ne!(now["soul"], "Look twice.");
    assert_eq!(app.screen().input_text("id:soul"), Ok(Some("Look twice.")));
    app.press("id:change-save").unwrap();
    app.wait_until("its words too", SLOW, |_| read("scout")["soul"] == "Look twice.").unwrap();

    // In another program, its models: nothing is so till one is pressed.
    app.press("id:change-runs").unwrap();
    app.wait_for_within("id:program:codex", SLOW).unwrap();
    app.press("id:program:codex").unwrap();
    app.wait_for_within("id:model:gpt-x", SLOW).unwrap();
    assert_eq!(read("scout")["runs"]["harness"], "pi");
    app.press("id:model:gpt-x").unwrap();
    app.wait_for_within("id:level:high", SLOW).unwrap();
    app.press("id:level:high").unwrap();
    app.wait_for_within("id:change-runs >> text:Codex · gpt-x · High", SLOW).unwrap();
    assert_eq!(read("scout")["runs"], serde_json::json!({"harness": "codex", "model": "gpt-x", "level": "high"}));
    // Written by hand, it is that which says so.
    app.type_text("id:toml", "# more").unwrap();
    app.press("id:change-runs").unwrap_err();
    app.back().unwrap();
    app.wait_for_within("id:defined:scout >> text:looks · codex · gpt-x", SLOW).unwrap();

    app.back().unwrap();
    app.press("id:bot:nova").unwrap();
    app.wait_for_within("id:bot-switch", SLOW).unwrap();
    app.press("id:bot-switch").unwrap();
    pick(&mut app, "change");
    app.wait_for_within("id:change:nova >> id:change-runs", SLOW).unwrap();
}

/// Notes set to Off, nothing is told; to All, a turn nobody here asked for
/// too, and an answer once.
#[test]
fn with_notes_off_out_of_sight_the_phone_tells_nothing() {
    out_of_sight_with("Off", [0, 0]);
}

#[test]
fn with_notes_all_out_of_sight_the_phone_tells_every_turn() {
    out_of_sight_with("All", [1, 2]);
}

fn out_of_sight_with(notify: &str, counts: [usize; 2]) {
    use nsh_core::platform::Lifecycle;
    let (mut app, out) = away_from_nova(notify);
    app.type_text("id:talk", "going").unwrap();
    app.press("label:Send").unwrap();
    // Seen working in the app too: its engine says it is done, besides.
    app.wait_for_within("id:stop", SLOW).unwrap();
    app.set_environment("away", |e| e.lifecycle = Lifecycle::Background).unwrap();
    for (at, count) in counts.into_iter().enumerate() {
        if at > 0 {
            // Past the time the engine's word is of the answer told.
            std::thread::sleep(Duration::from_secs(6));
            out.core("terminal.send", serde_json::json!({ "terminal": out.nova, "text": "going" }));
            // The app has to see this one working.
            app.wait_until("it works", SLOW, |_| out.status("working")).unwrap();
            let _ = app.wait_until("nothing", Duration::from_secs(2), |_| false);
        }
        out.finish(&mut app);
        let _ = app.wait_until("nothing more", Duration::from_secs(3), |s| told(s).len() > count);
        assert_eq!(told(app.screen()).len(), count, "{notify}, turn {at}: {:?}", told(app.screen()));
    }
}

/// What is written to each bot is its own: another's page, then back,
/// and it is there again. It and the conversation outlive the app: out of
/// sight, then started again with the computer not answering (as on a
/// train), the bot talked to shows what was said and what was written.
#[test]
fn what_is_written_to_each_bot_and_its_conversation_outlive_the_app() {
    let kept = std::env::temp_dir().join(format!("yonder-conversations-kept-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&kept);
    herdc_app::keep_conversations_for_tests(kept.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let nova = agent_in_a_space(&runtime, &session, FAKE_PI);
    let ops = agent_in_a_space(&runtime, &session, r"printf '\033]7501;state=idle:app=example-agent\033\\'; exec sleep 100000");
    runtime.block_on(async {
        let core = session.connect().await;
        for (address, bot) in [(&nova, "nova"), (&ops, "ops")] {
            core.call("terminal.label", serde_json::json!({ "terminal": address, "labels": { "yonder.bot": bot } })).await.unwrap();
        }
    });
    let computer = serde_json::json!({
        "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
        "fingerprint": served.fingerprint, "password": "open sesame",
    });
    let id = format!("me@127.0.0.1:{}", served.port);
    let storage = MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        ("open".to_owned(), id.clone()),
        ("prefs".to_owned(), serde_json::json!({ "leads": { id.clone(): { "bot": "nova" } } }).to_string()),
    ]);
    let start = || {
        let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
        config.storage = Some(storage.clone());
        Headless::start(config).unwrap()
    };
    let written = |s: &nsh_testing::Screen| s.input_text("id:talk").ok().flatten().unwrap_or_default().to_owned();

    let mut app = start();
    app.wait_for_within("id:conversation", Duration::from_secs(45)).unwrap();
    app.type_text("id:talk", "edits").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Edited them", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    // Its reply copied whole, a press under it.
    app.press("id:copy-reply >> nth=1").unwrap();
    app.wait_until("the reply copied", SLOW, |s| s.clipboard() == Some("Done with hello")).unwrap();
    app.type_text("id:talk", "half a thought for nova").unwrap();
    // What it said of the copy, put away: it is over the title.
    app.press("label:Not now").unwrap();
    // Another bot, chosen from the title: its page instead of nova's (back
    // is the home page). Its field has none of it; written to, its own.
    app.press("id:bot-switch").unwrap();
    pick(&mut app, "bot:ops");
    app.wait_for_within("id:terminal", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:bot:ops", SLOW).unwrap();
    app.press("id:bot:ops").unwrap();
    app.wait_for_within("id:terminal", SLOW).unwrap();
    app.wait_until("ops's field empty", SLOW, |s| s.count("id:talk") == Ok(1) && written(s).is_empty()).unwrap();
    app.type_text("id:talk", "for ops").unwrap();
    app.back().unwrap();
    app.press("id:bot:nova").unwrap();
    app.wait_until("nova's words back", SLOW, |s| written(s) == "half a thought for nova").unwrap();
    // The title pulled aside: the next bot; a little, nothing.
    app.drag("id:bot-title", point(px(-20.0), px(0.0)), Default::default()).unwrap();
    app.wait(Duration::from_millis(300)).unwrap();
    assert_eq!(written(app.screen()), "half a thought for nova");
    assert_eq!(app.screen().count("id:pick-bot:ops"), Ok(0), "no press either");
    app.drag("id:bot-title", point(px(-70.0), px(0.0)), Default::default()).unwrap();
    app.wait_until("ops's words", SLOW, |s| written(s) == "for ops").unwrap();
    app.drag("id:bot-title", point(px(70.0), px(0.0)), Default::default()).unwrap();
    app.wait_until("nova's again", SLOW, |s| written(s) == "half a thought for nova").unwrap();
    app.wait_until("both kept", SLOW, |_| storage.entries().get("drafts").is_some_and(|d| d.contains("half a thought for nova") && d.contains("for ops"))).unwrap();

    // Out of sight, the conversation is kept on the phone; then the app
    // stops, and the computer with it.
    app.set_environment("background", |e| e.lifecycle = nsh_core::platform::Lifecycle::Background).unwrap();
    let file_says = |words: &str| std::fs::read_dir(&kept).into_iter().flatten().flatten().any(|f| std::fs::read_to_string(f.path()).is_ok_and(|t| t.contains(words)));
    app.wait_until("the conversation kept", SLOW, |_| file_says("Done with hello") && storage.entries().contains_key(&format!("seen.{id}"))).unwrap();
    drop(app);
    runtime.shutdown_background();

    let mut app = start();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    assert_eq!(written(app.screen()), "half a thought for nova");
    // What it changed opens, though nothing came from the computer yet.
    app.press("id:edited").unwrap();
    app.wait_until("its page", SLOW, |s| s.texts() == ["What it changed this turn", "Not connected"]).unwrap();
    let _ = std::fs::remove_dir_all(&kept);
}

/// Written while the computer can't be reached, messages wait in the
/// conversation, outlive the app, and go once it can: each once, in order.
/// One going as the app stopped may have got there: it isn't sent again.
#[test]
fn what_is_written_with_the_line_down_goes_once_it_is_back_each_once() {
    use std::sync::atomic::Ordering::SeqCst;
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let between = runtime.block_on(between(served.port));
    let nova = agent_in_a_space(&runtime, &session, FAKE_PI);
    runtime.block_on(async {
        session.connect().await.call("terminal.label", serde_json::json!({ "terminal": nova, "labels": { "yonder.bot": "nova" } })).await.unwrap();
    });
    let id = format!("me@127.0.0.1:{}", between.port);
    let entries = vec![
        ("computers".to_owned(), serde_json::json!([{ "name": "Studio", "host": "127.0.0.1", "port": between.port, "user": "me", "fingerprint": served.fingerprint, "password": "open sesame" }]).to_string()),
        ("open".to_owned(), id.clone()),
        ("prefs".to_owned(), serde_json::json!({ "leads": { id.clone(): { "bot": "nova" } } }).to_string()),
    ];
    let start = |storage: &std::sync::Arc<MemoryStorage>| {
        let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
        config.storage = Some(storage.clone());
        Headless::start(config).unwrap()
    };
    let written = |s: &nsh_testing::Screen| s.input_text("id:talk").ok().flatten().unwrap_or_default().to_owned();
    let say = |app: &mut Headless, words: &str| {
        app.type_text("id:talk", words).unwrap();
        app.press("label:Send").unwrap();
    };
    // How often nova was told `words`, as its session has it.
    let told = |words: &str| std::fs::read_to_string(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl")).unwrap().lines().filter(|l| l.contains("\"user\"") && l.contains(&format!("\"{words}\""))).count();
    let later = |n: usize| move |s: &nsh_testing::Screen| s.count("id:later") == Ok(n);

    let storage = MemoryStorage::new(entries);
    let mut app = start(&storage);
    app.wait_for_within("id:conversation", Duration::from_secs(45)).unwrap();
    say(&mut app, "hello");
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    assert_eq!(told("hello"), 1);

    // Out of sight a moment, what it shows is kept.
    app.set_environment("background", |e| e.lifecycle = nsh_core::platform::Lifecycle::Background).unwrap();
    app.wait_until("what it showed kept", SLOW, |_| storage.entries().contains_key(&format!("seen.{id}"))).unwrap();
    app.set_environment("in front", |e| e.lifecycle = nsh_core::platform::Lifecycle::Active).unwrap();

    between.held.store(true, SeqCst);
    between.cut.send_replace(());
    let _ = app.wait_until("nothing", Duration::from_secs(1), |_| false);
    for (n, words) in ["first", "second", "third"].into_iter().enumerate() {
        say(&mut app, words);
        app.wait_until("it waits", SLOW, later(n + 1)).unwrap();
        assert_eq!(written(app.screen()), "");
    }
    assert_eq!(app.screen().count("text:Goes once connected"), Ok(3));
    // One taken back is in the field again, and doesn't go.
    app.press("id:take-back >> nth=2").unwrap();
    app.wait_until("taken back", SLOW, |s| written(s) == "third" && later(2)(s)).unwrap();

    // The app stops and starts, the line still down; then it is back.
    app.set_environment("background", |e| e.lifecycle = nsh_core::platform::Lifecycle::Background).unwrap();
    app.wait_until("what is written kept", SLOW, |_| storage.entries().get("drafts").is_some_and(|d| d.contains("third"))).unwrap();
    drop(app);
    assert!(storage.entries()["later"].contains("second"));
    let mut app = start(&storage);
    app.wait_until("still waiting", SLOW, later(2)).unwrap();
    assert_eq!((told("first"), told("second")), (0, 0));
    between.held.store(false, SeqCst);
    app.wait_for_within("text:Done with second", Duration::from_secs(45)).unwrap();
    app.wait_until("none waits", SLOW, later(0)).unwrap();
    let _ = app.wait_until("nothing", Duration::from_secs(3), |_| false);
    assert_eq!((told("first"), told("second"), told("third")), (1, 1, 0));
    let session_file = std::fs::read_to_string(session.path(".pi/agent/sessions/--fake--/2026-11-05T17-59-33-091Z_fake.jsonl")).unwrap();
    assert!(session_file.find("Done with first").unwrap() < session_file.find("Done with second").unwrap());
    assert_eq!(storage.entries()["later"], "[]");
    drop(app);

    // Stopped as one went: it is said, and stays until taken back.
    let mut entries = storage.entries();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    entries.insert("later".into(), serde_json::json!([{ "n": 7, "who": format!("{id}\0bot:nova"), "name": "nova", "text": "maybe", "at": now, "went": now, "state": "going" }]).to_string());
    entries.remove("drafts");
    let mut app = start(&MemoryStorage::new(entries));
    app.wait_for_within("text:Done with second", Duration::from_secs(45)).unwrap();
    app.wait_until("held", SLOW, later(1)).unwrap();
    // One written after it goes: it holds nothing up.
    say(&mut app, "fourth");
    app.wait_for_within("text:Done with fourth", SLOW).unwrap();
    assert_eq!((told("maybe"), told("fourth")), (0, 1));
    app.press("id:take-back").unwrap();
    app.wait_until("in the field", SLOW, |s| written(s) == "maybe" && later(0)(s)).unwrap();
    app.clear("id:talk").unwrap();

    // The line gone after it got there, before the core's word of it: it
    // waits as one that may have, isn't sent again, and goes as it shows.
    between.held.store(true, SeqCst);
    between.mute.store(true, SeqCst);
    say(&mut app, "today, fifth");
    app.wait_until("it got there", SLOW, |_| told("today, fifth") == 1).unwrap();
    between.cut.send_replace(());
    app.wait_until("not sure", SLOW, |s| later(1)(s) && s.count("text:It may have got there: no word of it came back.") == Ok(1)).unwrap();
    between.mute.store(false, SeqCst);
    between.held.store(false, SeqCst);
    app.wait_for_within("text:Done with today, fifth", Duration::from_secs(45)).unwrap();
    app.wait_until("sure", SLOW, later(0)).unwrap();
    let _ = app.wait_until("nothing", Duration::from_secs(3), |_| false);
    assert_eq!(told("today, fifth"), 1);

    // It asks something: an answer doesn't wait for the line.
    say(&mut app, "ask");
    app.wait_for_within("id:question", SLOW).unwrap();
    app.wait_until("the core took it", SLOW, |s| s.count("text:Sending…") == Ok(0)).unwrap();
    between.held.store(true, SeqCst);
    between.cut.send_replace(());
    let _ = app.wait_until("nothing", Duration::from_secs(1), |_| false);
    say(&mut app, "yes");
    app.wait_for_within("text:It asks something: answer it once connected.", SLOW).unwrap();
    app.wait_until("back in the field", SLOW, |s| written(s) == "yes").unwrap();
    assert_eq!(app.screen().count("id:later"), Ok(0));
}

/// The home page says what each bot said last and when, the one that
/// spoke last first; what came while its conversation wasn't on screen is
/// unread until it is. It is kept: the app started again with the
/// computer not answering still shows it.
#[test]
fn the_list_shows_what_each_bot_said_last_newest_first_and_what_is_unread() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let nova = agent_in_a_space(&runtime, &session, FAKE_PI);
    let ops = agent_in_a_space(&runtime, &session, FAKE_CODEX);
    // No bot: a row too, with what it said last.
    let other = agent_in_a_space(&runtime, &session, &FAKE_PI.replacen("--fake--", "--other--", 1).replacen("_fake.jsonl", "_other.jsonl", 1));
    runtime.block_on(async {
        let core = session.connect().await;
        for (address, bot) in [(&nova, "nova"), (&ops, "ops")] {
            core.call("terminal.label", serde_json::json!({ "terminal": address, "labels": { "yonder.bot": bot } })).await.unwrap();
        }
    });
    let computer = serde_json::json!({
        "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
        "fingerprint": served.fingerprint, "password": "open sesame",
    });
    let id = format!("me@127.0.0.1:{}", served.port);
    let storage = MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        ("open".to_owned(), id.clone()),
    ]);
    let start = || {
        let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
        config.storage = Some(storage.clone());
        Headless::start(config).unwrap()
    };
    // Which of the two shows first on the list.
    let first = |s: &nsh_testing::Screen| -> Option<String> {
        s.texts().into_iter().find(|t| *t == "Done with hello" || *t == "Done with check").map(str::to_owned)
    };

    let mut app = start();
    app.wait_for_within("id:bot:ops", Duration::from_secs(45)).unwrap();
    // Talked to on its page: what it said is on the list, seen.
    app.press("id:bot:nova").unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:bot:nova >> text:Done with hello", SLOW).unwrap();
    assert_eq!(app.screen().count("id:unread:nova"), Ok(0));

    // ops says something while only the list is on screen: unread, and
    // first (its answer came later).
    runtime.block_on(async {
        session.connect().await.call("terminal.send", serde_json::json!({ "terminal": ops, "text": "check" })).await.unwrap();
    });
    app.wait_for_within("id:bot:ops >> text:Done with check", SLOW).unwrap();
    app.wait_for_within("id:unread:ops", SLOW).unwrap();
    app.wait_until("ops first", SLOW, |s| first(s).as_deref() == Some("Done with check")).unwrap();
    runtime.block_on(async {
        session.connect().await.call("terminal.send", serde_json::json!({ "terminal": other, "text": "more" })).await.unwrap();
    });
    app.wait_for_within(&format!("id:talk:{other} >> text:Done with more"), SLOW).unwrap();
    // Each has a face of its own; held, another is chosen, and kept.
    let faces = || {
        let prefs: serde_json::Value = serde_json::from_str(&storage.entries()["prefs"]).unwrap();
        ["nova", "ops"].map(|b| prefs["faces"].as_object().unwrap().iter().find(|(k, _)| k.ends_with(&format!("\0{b}"))).unwrap().1.clone())
    };
    let [nova_s, ops_s] = faces();
    assert!(nova_s["shape"] != ops_s["shape"] && nova_s["color"] != ops_s["color"], "{nova_s} {ops_s}");
    app.long_press("id:bot:ops").unwrap();
    app.wait_for_within("id:face", SLOW).unwrap();
    app.press("id:face-shape:6").unwrap();
    app.press("id:face-color:5").unwrap();
    app.wait_until("the face kept", SLOW, |_| faces() == [nova_s.clone(), serde_json::json!({ "shape": 6, "color": 5 })]).unwrap();
    app.back().unwrap();
    app.wait_until("chosen", SLOW, |s| s.count("id:face") == Ok(0)).unwrap();
    assert_eq!(app.screen().count("id:unread:ops"), Ok(1), "its page not opened");
    // Its conversation seen: read.
    app.press("id:bot:ops").unwrap();
    app.wait_for_within("text:Done with check", SLOW).unwrap();
    app.back().unwrap();
    app.wait_until("ops read", SLOW, |s| s.count("id:bot:ops") == Ok(1) && s.count("id:unread:ops") == Ok(0)).unwrap();

    // Started again, the computer gone: the list as it was.
    app.set_environment("background", |e| e.lifecycle = nsh_core::platform::Lifecycle::Background).unwrap();
    app.wait_until("kept", SLOW, |_| storage.entries().get("bot-lasts").is_some_and(|l| l.contains("Done with check") && l.contains("Done with hello"))).unwrap();
    assert!(!storage.entries()["bot-lasts"].contains("Done with more"), "only the bots' are kept");
    drop(app);
    runtime.shutdown_background();
    let mut app = start();
    app.wait_for_within("id:bot-title", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:bot:ops >> text:Done with check", SLOW).unwrap();
    app.wait_for_within("id:bot:nova >> text:Done with hello", SLOW).unwrap();
    assert_eq!(first(app.screen()).as_deref(), Some("Done with check"));
    assert_eq!(app.screen().count("id:unread:ops"), Ok(0));

    // nova chosen to talk to first: at the top, though ops spoke last.
    drop(app);
    let mut kept = storage.entries();
    let mut prefs: serde_json::Value = serde_json::from_str(&kept["prefs"]).unwrap();
    prefs["leads"] = serde_json::json!({ id: { "bot": "nova" } });
    kept.insert("prefs".to_owned(), prefs.to_string());
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(kept));
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("id:bot-title", SLOW).unwrap();
    app.back().unwrap();
    app.wait_for_within("id:bot:ops >> text:Done with check", SLOW).unwrap();
    app.wait_for_within("id:bot:nova >> text:Done with hello", SLOW).unwrap();
    assert_eq!(first(app.screen()).as_deref(), Some("Done with hello"));
}

/// codex as far as the conversation sees it: a process named codex, no
/// session file until it is sent a message (codex 0.172), then a rollout
/// begun in its cwd, held open as codex holds it.
const FAKE_CODEX: &str = r#"b="$HOME/.fake-bin"; mkdir -p "$b"; ln -sf /bin/sh "$b/codex"
cat > "$b/codex.sh" <<'END'
d="$HOME/.codex/sessions/$(date +%Y/%m/%d)"; f="$d/rollout-2026-12-06T00-00-00-0c0d-e1.jsonl"
say() { printf '\033]7501;state=%s:app=codex\033\\' "$1"; }
item() { printf '{"timestamp":"2026-12-06T00:00:00.000Z","type":"response_item","payload":{"type":"message","role":"%s","content":[{"type":"%s","text":"%s"}]}}\n' "$1" "$2" "$3" >> "$f"; }
say idle
while IFS= read -r m; do
  case "$m" in /model)
    printf '\n\n\n\n  Select Model\n\n› 1. model-z\n  2. model-y\n\n  enter select · esc back\n'; stty -icanon -echo min 1 time 0; dd bs=8 count=1 >/dev/null 2>&1; stty icanon echo
    printf '\033[2J\033[H› Ask Codex to do anything\n\n  model-z\n  ? for shortcuts\n'; continue;; esac
  say working
  [ -f "$f" ] || { mkdir -p "$d"; printf '{"type":"session_meta","payload":{"id":"0c0d-e1","cwd":"%s"}}\n' "$(pwd -P)" > "$f"; exec 3>>"$f"; }
  printf '{"type":"turn_context","payload":{"model":"model-z"}}\n' >> "$f"
  item user input_text "$m"
  item assistant output_text "Done with $m"
  printf '{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":131419},"model_context_window":258400}}}\n' >> "$f"
  say idle
done
END
exec "$b/codex" "$b/codex.sh""#;

/// A codex just started has written no session yet: nothing said, not a
/// failure; sent a message, its conversation shows.
#[test]
fn a_codex_just_started_has_nothing_said_until_it_is_sent_a_message() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_CODEX);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("text:Nothing said yet", SLOW).unwrap();
    // Its commands work before that too.
    app.type_text("id:talk", "/model").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("its list", SLOW, |s| s.count("label:/^ *Select Model(?s:.*)model-y(?s:.*)esc back/") == Ok(1)).unwrap();
    app.press("id:panel-close").unwrap();
    app.wait_for_within("text:Nothing said yet", SLOW).unwrap();
    app.type_text("id:talk", "check the disk").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with check the disk", SLOW).unwrap();
    // Over the field its model; the tokens its context holds, by its name
    // alone.
    app.wait_until("its model and tokens", SLOW, |s| s.count("text:model-z") == Ok(1) && s.texts().iter().any(|t| t.ends_with("131,419 tokens"))).unwrap();
    assert_eq!(app.screen().count("text:131K"), Ok(0));
    // Long since, it is told from near its end; what was before, asked for.
    let filler = "{\"type\":\"turn_context\",\"payload\":{\"model\":\"model-z\"}}\n".repeat(1700);
    let made = std::process::Command::new("find").arg(session.path(".codex/sessions")).args(["-name", "*.jsonl"]).output().unwrap();
    let file = String::from_utf8(made.stdout).unwrap();
    std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(file.trim()).unwrap(), filler.as_bytes()).unwrap();
    app.type_text("id:talk", "and the rest").unwrap();
    app.press("label:Send").unwrap();
    app.wait_until("told from near its end", SLOW, |s| s.count("text:Done with and the rest") == Ok(1) && s.count("text:Done with check the disk") == Ok(0)).unwrap();
    for _ in 0..3 {
        if app.screen().count("label:Show earlier messages") == Ok(1) {
            app.press("label:Show earlier messages").unwrap();
            app.wait(Duration::from_millis(1500)).unwrap();
        }
    }
    app.wait_for_within("text:Done with check the disk", SLOW).unwrap();
    assert_eq!(app.screen().count("text:Done with and the rest"), Ok(1));
    app.wait_for("text:model-z").unwrap();
}

/// Asking something before its conversation can be read: that shows, and
/// what is written answers it, or is given back.
#[test]
fn an_agent_not_read_yet_that_asks_shows_what_it_asks() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, r"printf '\033]7501;state=blocked:app=codex\033\\Trust this folder?\n> 1. Yes\n  2. No\n'; stty -echo; exec sleep 100000");
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:question", SLOW).unwrap();
    app.type_text("id:talk", "no").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Not answered", SLOW).unwrap();
    app.wait_until("back in the field", SLOW, |s| s.input_text("id:talk").ok().flatten() == Some("no")).unwrap();
    assert_eq!(app.screen().count("id:later"), Ok(0));
}

/// Claude Code as far as the conversation sees it (C1): its session
/// written as Claude Code 2.1 writes it (an entry a line chained by
/// `uuid`, each block of an answer its own, its requests to the API
/// between), its status said as `claude-code`; a process named claude
/// naming its session in `sessions/<pid>.json`.
const FAKE_CLAUDE: &str = r#"b="$HOME/.fake-bin"; mkdir -p "$b"; ln -sf /bin/sh "$b/claude"
cat > "$b/claude.sh" <<'END'
mkdir -p "$HOME/.claude/sessions"; printf '{"pid":%s,"sessionId":"fake-c1"}' $$ > "$HOME/.claude/sessions/$$.json"
f="$HOME/.claude/projects/-fake/fake-c1.jsonl"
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
done
END
exec "$b/claude" "$b/claude.sh""#;

/// A Claude Code agent is talked to as a conversation (C1): its session
/// found by the file its process names, read with its tool steps folded.
#[test]
fn a_claude_code_agent_is_talked_to_as_a_conversation() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_CLAUDE);
    let computer = serde_json::json!({
        "name": "127.0.0.1", "host": "127.0.0.1", "port": served.port, "user": "me",
        "fingerprint": served.fingerprint, "password": "open sesame",
    });
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([computer]).to_string()),
        ("open".to_owned(), format!("me@127.0.0.1:{}", served.port)),
    ]));
    let mut app = Headless::start(config).unwrap();
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "check the disk" })).await.unwrap();
    });
    app.wait_for_within("text:Done with check the disk", SLOW).unwrap();
    app.wait_for("text:check the disk").unwrap();
    assert_eq!(app.screen().count("text:Can't show it as a conversation"), Ok(0));
    assert!(!app.screen().texts().iter().any(|t| t.contains("api-request") || *t == "hm"), "{:?}", app.screen().texts());
    // Only Pi goes back to before a message: not offered here.
    app.long_press("text:check the disk").unwrap();
    app.wait_for_within("id:pick-copy", SLOW).unwrap();
    assert_eq!(app.screen().count("id:pick-edit"), Ok(0));
}

/// [`connected`], in a Mac's window.
fn on_a_mac(served: &computer::Computer) -> Headless {
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(Vec::<(String, String)>::new()));
    config.environment.os = nsh_core::platform::Os::MacOs;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("text:Connect").unwrap();
    connect(&mut app, served);
    app.wait_for_within("id:home", SLOW).unwrap();
    app
}

/// An agent in no space (started by hand, or a bot nobody placed) is talked
/// to as any other: left, one is in it again; what it asks can be answered.
#[test]
fn an_agent_in_no_space_asks_and_is_answered() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = Session::new();
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = session.json(&["run", "--bg", "--no-parent", "--", "sh", "-c", FAKE_PI])["address"].as_str().unwrap().to_owned();
    let id = format!("me@127.0.0.1:{}", served.port);
    let mut config = EngineConfig::new(Root::of::<herdc_app::App>());
    config.storage = Some(MemoryStorage::new(vec![
        ("computers".to_owned(), serde_json::json!([{ "name": "Studio", "host": "127.0.0.1", "port": served.port, "user": "me", "fingerprint": served.fingerprint, "password": "open sesame" }]).to_string()),
        ("open".to_owned(), id.clone()),
        ("prefs".to_owned(), serde_json::json!({ "places": { id: { "pages": [{ "talk": address }] } } }).to_string()),
    ]));
    let mut app = Headless::start(config).unwrap();
    app.wait_for_within("id:conversation", Duration::from_secs(45)).unwrap();
    app.wait_until("the computer read", SLOW, |s| s.count("id:talk") == Ok(1)).unwrap();
    app.type_text("id:talk", "pick").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("id:options", SLOW).unwrap();
    app.press("id:option:2").unwrap();
    app.wait_for_within("text:You chose Banana", SLOW).unwrap();
}

/// Several questions at once (ADR 0082): each is answered on the card, one
/// of them with several and words of one's own, and all go together; what
/// was chosen is there again after a look elsewhere, and what was answered
/// stays in sight.
#[test]
fn what_an_agent_asks_at_once_is_answered_at_once() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "survey").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("id:question:2 >> text:Which extras?", SLOW).unwrap();
    app.wait_for("id:question:1 >> text:Fruit").unwrap();
    // What sends them is where the field was, in sight however tall they
    // are; there is no other place to write.
    app.set_viewport(size(px(390.0), px(420.0))).unwrap();
    app.wait_until("no field", SLOW, |s| s.count("id:talk") == Ok(0) && s.count("text:2 left") == Ok(1)).unwrap();
    let send = app.screen().layout("id:questions-send").unwrap().unwrap();
    assert!(!send.clipped && send.bounds.origin.y.0 > 300.0 && send.bounds.origin.y.0 + send.bounds.size.height.0 <= 420.0, "{send:?}");
    app.set_viewport(size(px(390.0), px(844.0))).unwrap();
    app.press("id:option:2").unwrap();
    app.press("id:option:2:1").unwrap();
    app.press("id:option:2:3").unwrap();
    app.type_text("id:own:2", "salt").unwrap();

    app.back().unwrap();
    app.wait_for_within(&row, SLOW).unwrap();
    app.press(&row).unwrap();
    app.wait_until("what was written, still", SLOW, |s| s.input_text("id:own:2").ok().flatten() == Some("salt")).unwrap();
    app.press("id:questions-send").unwrap();
    app.wait_for_within("text:Noted it all", SLOW).unwrap();
    app.wait_for_within("id:answered >> text:Banana", SLOW).unwrap();
    app.wait_for("id:answered >> text:Nuts, Cream, salt").unwrap();
    assert_eq!(app.screen().count("id:options"), Ok(0));
    app.wait_until("the field again", SLOW, |s| s.count("id:talk") == Ok(1)).unwrap();
}

/// The `pi` a login shell of the test computer finds: it lists its models,
/// slowly the first time as Pi does.
fn lists_models(session: &Session) {
    lists(session, "printf 'provider  model    context  max-out  thinking  images\\nfake      model-x  400K     32K      yes       yes\\nfake      model-y  1M       32K      yes       no\\nfake      small    8K       2K       no        no\\n'");
}

/// The same, listing them as `how` prints them.
fn lists(session: &Session, how: &str) {
    let bin = session.home().join("fake-bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(session.home().join(".profile"), format!("PATH='{}':$PATH\n", bin.display())).unwrap();
    std::fs::write(bin.join("pi"), format!("#!/bin/sh\n[ \"$1\" = --list-models ] || exit 1\n{how}\n")).unwrap();
    std::fs::set_permissions(bin.join("pi"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

/// Another model and how hard it thinks, chosen in one go (ADR 0082): the
/// one it is on is marked, what is typed narrows the list, and once one
/// switches, its line says the new one.
#[test]
fn another_model_is_chosen_with_how_hard_it_thinks() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    lists_models(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("label:/Model model-x/", SLOW).unwrap();
    app.press("id:model").unwrap();
    app.wait_for_within("id:model:fake/model-y", SLOW).unwrap();
    // A few: nothing to look for among them.
    assert_eq!(app.screen().count("id:model-field"), Ok(0));
    app.press("id:model:fake/model-y").unwrap();
    app.wait_until("put away at once", SLOW, |s| s.count("id:models") == Ok(0)).unwrap();
    // (Shown by the field, while that is written in.)
    app.wait(Duration::from_millis(600)).unwrap();
    app.type_text("id:talk", "s").unwrap();
    app.wait_for_within("label:/Model model-y · High/", SLOW).unwrap();
    // As hard as it is to think, the same.
    app.wait(Duration::from_millis(1500)).unwrap();
    app.press("id:model").unwrap();
    app.wait_for_within("id:level:low", SLOW).unwrap();
    app.press("id:level:low").unwrap();
    app.wait_until("the sheet gone", SLOW, |s| s.count("id:models") == Ok(0)).unwrap();
    app.wait(Duration::from_millis(600)).unwrap();
    app.type_text("id:talk", "so").unwrap();
    app.wait_for_within("label:/Model model-y · Low/", SLOW).unwrap();

    app.clear("id:talk").unwrap();
    app.wait(Duration::from_millis(1500)).unwrap();

    // Something opened there meanwhile would take the command: it is
    // closed first.
    runtime.block_on(async {
        let core = session.connect().await;
        core.call("terminal.send", serde_json::json!({ "terminal": address, "text": "/model" })).await.unwrap();
    });
    let _ = app.wait_until("open there", Duration::from_secs(2), |_| false);
    app.press("id:model").unwrap();
    app.wait_for_within("id:model:fake/small", SLOW).unwrap();
    app.press("id:model:fake/small").unwrap();
    app.wait_until("put away again", SLOW, |s| s.count("id:models") == Ok(0)).unwrap();
    app.wait(Duration::from_millis(600)).unwrap();
    app.type_text("id:talk", "s").unwrap();
    app.wait_for_within("label:/Model small/", SLOW).unwrap();
    // One that doesn't think has nothing to choose of that.
    app.wait(Duration::from_millis(1500)).unwrap();
    app.press("id:model").unwrap();
    app.wait_for_within("id:model:fake/small", SLOW).unwrap();
    app.wait(Duration::from_millis(1500)).unwrap();
    assert_eq!(app.screen().count("id:levels"), Ok(0));
}

/// Its terminal doesn't say how hard it thinks now: a model chosen asks
/// that, and nothing is made up.
#[test]
fn a_model_chosen_asks_how_hard_it_thinks_where_that_is_unknown() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    lists_models(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, &FAKE_PI.replace("on=fake/model-x;", "on=else/unlisted;"));
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    app.type_text("id:talk", "s").unwrap();
    app.wait_for_within("id:model", SLOW).unwrap();
    app.press("id:model").unwrap();
    app.wait_for_within("id:model:fake/model-y", SLOW).unwrap();
    app.press("id:model:fake/model-y").unwrap();
    app.wait_for_within("id:level:low", SLOW).unwrap();
    assert_eq!(app.screen().count("id:models"), Ok(1));
    app.press("id:level:low").unwrap();
    app.wait_until("put away", SLOW, |s| s.count("id:models") == Ok(0)).unwrap();
    app.wait(Duration::from_millis(600)).unwrap();
    app.type_text("id:talk", "so").unwrap();
    app.wait_for_within("label:/Model model-y · Low/", SLOW).unwrap();
}

/// Put away before its harness has said its models, they are there the
/// next time.
#[test]
fn models_asked_for_are_kept_though_the_list_was_put_away() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    lists(&session, "sleep 2; printf 'provider  model    context  max-out  thinking  images\\nfake      model-x  400K     32K      yes       yes\\nfake      model-y  1M       32K      yes       no\\n'; : > \"$HOME/listed\"");
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = connected(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    app.type_text("id:talk", "s").unwrap();
    app.wait_for_within("id:model", SLOW).unwrap();
    app.press("id:model").unwrap();
    app.wait_for_within("id:models", SLOW).unwrap();
    app.wait(Duration::from_millis(500)).unwrap();
    app.back().unwrap();
    app.wait_until("put away", SLOW, |s| s.count("id:models") == Ok(0)).unwrap();
    let listed = session.home().join("listed");
    app.wait_until("its models said", SLOW, |_| listed.exists()).unwrap();
    app.wait(Duration::from_millis(1000)).unwrap();
    lists(&session, "exit 1");
    app.type_text("id:talk", "so").unwrap();
    app.wait_for_within("id:model", SLOW).unwrap();
    app.press("id:model").unwrap();
    app.wait_for_within("id:model:fake/model-y", SLOW).unwrap();
}

/// On a Mac the arrows go through the models, each in sight as it is come
/// to in a low window too, and Return takes it.
#[test]
fn the_arrows_choose_a_model_in_sight() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    lists(&session, "printf 'provider  model    context  max-out  thinking  images\\nfake      model-x  400K     32K      yes       yes\\n'; for n in 01 02 03 04 05 06 07 08 09 10 11 12 13 14 15 16; do printf 'fake      m%s  1M       32K      yes       no\\n' $n; done");
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = on_a_mac(&served);
    app.set_viewport(size(px(900.0), px(460.0))).unwrap();
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:talk", SLOW).unwrap();
    app.type_text("id:talk", "hello").unwrap();
    app.press("label:Send").unwrap();
    app.wait_for_within("text:Done with hello", SLOW).unwrap();
    app.wait_for_within("id:model", SLOW).unwrap();
    app.press("id:model").unwrap();
    app.wait_for_within("id:model:fake/m16", SLOW).unwrap();
    app.wait_for_within("id:levels", SLOW).unwrap();
    // The one it is on first, then the others.
    let sight = |s: &nsh_testing::Screen, id: &str| {
        let at = |what: &str| s.layout(what).unwrap().unwrap().bounds;
        let (row, field, levels) = (at(&format!("id:model:fake/{id}")), at("id:model-field"), at("id:levels"));
        row.origin.y.0 >= field.origin.y.0 + field.size.height.0 && row.origin.y.0 + row.size.height.0 <= levels.origin.y.0
    };
    for _ in 0..9 {
        app.press_key("down").unwrap();
    }
    app.wait_until("m08 in sight", SLOW, |s| sight(s, "m08")).unwrap();
    for _ in 0..8 {
        app.press_key("up").unwrap();
    }
    app.wait_until("the first again", SLOW, |s| sight(s, "model-x")).unwrap();
    app.press_key("up").unwrap();
    app.wait_until("around, the last", SLOW, |s| sight(s, "m16")).unwrap();
    app.press_key("enter").unwrap();
    app.wait_until("put away", SLOW, |s| s.count("id:models") == Ok(0)).unwrap();
    app.wait_for_within("label:/Model m16 · High/", SLOW).unwrap();

    // What ⌘K opens stays in the window too: one lower than there is, for
    // the few there are to list here.
    app.set_viewport(size(px(900.0), px(300.0))).unwrap();
    app.press_key("mod+k").unwrap();
    app.wait_for_within("id:palette", SLOW).unwrap();
    app.press_key("up").unwrap();
    app.wait_until("whole", SLOW, |s| s.layout("id:palette").unwrap().is_some_and(|l| l.bounds.origin.y.0 + l.bounds.size.height.0 <= 300.0)).unwrap();
}

/// A press on one of the app's notifications brings its window back, closed
/// or behind others.
#[test]
fn on_a_mac_a_notification_pressed_brings_the_window() {
    use nsh_core::{desktop::{DesktopCommand, WindowRequest}, Command};
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = Session::new();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let mut app = on_a_mac(&served);
    let asked = |s: &nsh_testing::Screen, what: WindowRequest| s.commands().iter().any(|(_, c)| matches!(c, Command::Desktop(d) if matches!(&**d, DesktopCommand::Request(r) if *r == what)));
    assert!(!asked(app.screen(), WindowRequest::Focus));
    press_told(&mut app, "x matter:news-1:nova");
    app.wait_until("its window", SLOW, |s| asked(s, WindowRequest::Show) && asked(s, WindowRequest::Focus)).unwrap();
}

/// What is beside a conversation, and whether its terminal shows, is its
/// own: there again when it is turned back to, and not by another.
#[test]
fn on_a_mac_each_conversation_keeps_what_is_beside_it() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let one = agent_in_a_space(&runtime, &session, FAKE_PI);
    let two = agent_in_a_space(&runtime, &session, r"printf '\033]7501;state=idle:app=codex\033\\'; exec sleep 100000");
    let mut app = on_a_mac(&served);
    let (one, two) = (format!("id:talk:{one}"), format!("id:talk:{two}"));
    app.wait_for_within(&one, Duration::from_secs(45)).unwrap();
    app.wait_for_within(&two, SLOW).unwrap();
    let turn = |app: &mut Headless, to: &str, name: &str, beside: usize| {
        app.press(to).unwrap();
        app.wait_until(&format!("{name} with {beside} beside"), SLOW, |s| s.count("id:beside") == Ok(beside)).unwrap();
    };
    turn(&mut app, &one, "one", 0);
    app.wait_for_within("id:conversation", SLOW).unwrap();
    app.press_key("mod+shift+e").unwrap();
    app.wait_for_within("id:beside", SLOW).unwrap();
    turn(&mut app, &two, "two", 0);
    turn(&mut app, &one, "one", 1);
    // Put away, it stays so; the settings aren't of a conversation.
    app.press("id:beside-close").unwrap();
    turn(&mut app, &two, "two", 0);
    turn(&mut app, &one, "one", 0);
    app.press_key("mod+shift+e").unwrap();
    app.wait_for_within("id:beside", SLOW).unwrap();
    app.press_key("mod+,").unwrap();
    app.wait_for_within("id:set-up", SLOW).unwrap();
    app.press_key("mod+2").unwrap();
    app.wait_until("the settings gone", SLOW, |s| s.count("id:set-up") == Ok(0)).unwrap();
    turn(&mut app, &one, "one", 0);

    let terminal = |app: &mut Headless, to: &str, shows: usize| {
        app.press(to).unwrap();
        app.wait(Duration::from_millis(300)).unwrap();
        app.wait_until(&format!("{to}: {shows} terminal"), SLOW, |s| s.count("id:terminal") == Ok(shows)).unwrap();
    };
    app.press_key("mod+j").unwrap();
    terminal(&mut app, &one, 1);
    terminal(&mut app, &two, 0);
    terminal(&mut app, &one, 1);
    app.press_key("mod+j").unwrap();
    terminal(&mut app, &one, 0);

    // Found, counted from the top, the newest first.
    for words in ["first", "second"] {
        app.type_text("id:talk", words).unwrap();
        app.submit("id:talk").unwrap();
        app.wait_for_within(&format!("text:Done with {words}"), SLOW).unwrap();
    }
    app.press_key("mod+f").unwrap();
    app.wait_for_within("id:find-field", SLOW).unwrap();
    app.type_text("id:find-field", "Done with").unwrap();
    app.wait_until("2/2", SLOW, |s| s.texts().contains(&"2/2")).unwrap();
    app.press("label:The one before").unwrap();
    app.wait_until("1/2", SLOW, |s| s.texts().contains(&"1/2")).unwrap();
}

/// Kept by macOS from telling anything, the app says so where one chooses
/// what it tells, and leads to where that is changed.
#[test]
fn on_a_mac_the_system_s_refusal_is_said_in_settings() {
    use nsh_core::notifications::{NotificationCommand as N, NotificationEvent as E};
    use nsh_core::{Command, EventKind, EventPayload, PayloadValue, ROOT_ID};
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = Session::new();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let mut app = on_a_mac(&served);
    app.set_environment("a computer that tells", |e| e.notifications = true).unwrap();
    app.press("id:settings").unwrap();
    let asked = |s: &nsh_testing::Screen| s.commands().iter().rev().find_map(|(_, c)| if let Command::Notification(N::Permission { id, ask: false }) = c { Some(*id) } else { None });
    app.wait_until("the system is asked", SLOW, |s| asked(s).is_some()).unwrap();
    let id = asked(app.screen()).unwrap();
    app.wait_for("text:Important only").unwrap();
    app.engine().control().dispatch_event(ROOT_ID, EventKind::Notification, EventPayload::Map(vec![(E::ID, PayloadValue::Number(id.into())), (E::PERMISSION, PayloadValue::Str("denied".into()))]));
    app.wait_for_within("text:Turned off in the system's settings", SLOW).unwrap();
    app.press("text:Turned off in the system's settings").unwrap();
    app.wait_until("macOS's own page", SLOW, |s| s.commands().iter().any(|(_, c)| matches!(c, Command::OpenUrl { url, .. } if url.contains("Notifications-Settings") && url.ends_with("dev.yonder.mac")))).unwrap();
}

/// What waits for one's word (ADR 0085) shows on a Mac by its bot's name,
/// and over the field.
#[test]
fn on_a_mac_what_waits_for_one_s_word_shows() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let bin = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/debug/yonder");
    for args in [&["bot", "new", "nova", "--harness", "pi"][..], &["ask", "set", "Stop gpu-box?", "--option", "Stop it", "--option", "Keep it", "--to", "nova"]] {
        let ran = session.command(&bin).env("YONDER_HC", herdc_testkit::core_binary()).args(args).output().unwrap();
        assert!(ran.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ran.stderr));
    }
    std::fs::write(session.root.join("config/herdr-core/templates/nova.md"), format!("---\nname: nova\ndescription: the main one\ncommand: exec '{}' bot exec nova\n---\n", bin.display())).unwrap();
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let address = agent_in_a_space(&runtime, &session, FAKE_PI);
    let mut app = on_a_mac(&served);
    let row = format!("id:talk:{address}");
    app.wait_for_within(&row, Duration::from_secs(45)).unwrap();
    app.press(&row).unwrap();
    app.wait_for_within("id:asks:nova", SLOW).unwrap();
    app.wait_for_within("id:inbox >> text:Stop gpu-box?", SLOW).unwrap();

    // What to tell when something goes wrong says what it runs on.
    app.press_key("mod+,").unwrap();
    app.wait_for_within("id:set-up", SLOW).unwrap();
    app.wait_for_within("label:Copy diagnostics", SLOW).unwrap();
    app.press("label:Copy diagnostics").unwrap();
    let told = app.screen().clipboard().map(str::to_owned).unwrap_or_default();
    assert!(told.contains("\nmacOS ") && !told.contains("Android"), "{told}");
}

/// On a Mac (ADR 0073): whom one talks to stays on the left; each
/// conversation keeps what is written to it; Return sends, but not while a
/// file is meant, and a question's answers are chosen by their numbers;
/// what is looked at is beside, one Escape a page.
#[test]
fn on_a_mac_one_talks_in_the_middle_and_looks_beside() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let session = std::sync::Arc::new(Session::new());
    yonder_on(&session);
    let served = runtime.block_on(computer::serve(&session, Options::default())).unwrap();
    let one = agent_in_a_space(&runtime, &session, FAKE_PI);
    let two = agent_in_a_space(&runtime, &session, r"printf '\033]7501;state=idle:app=codex\033\\'; exec sleep 100000");
    let mut app = on_a_mac(&served);
    let (one, two) = (format!("id:talk:{one}"), format!("id:talk:{two}"));
    app.wait_for_within(&one, Duration::from_secs(45)).unwrap();
    app.wait_for_within(&two, SLOW).unwrap();
    app.press(&one).unwrap();
    let written = |s: &nsh_testing::Screen| s.input_text("id:talk").ok().flatten().unwrap_or_default().to_owned();

    app.wait_for_within("id:conversation", SLOW).unwrap();
    app.type_text("id:talk", "names").unwrap();
    app.submit("id:talk").unwrap();
    app.wait_until("answered", SLOW, |s| s.texts().concat().contains("Wrote ")).unwrap();

    // Return while a picture is on its way sends nothing: both go together.
    let mut shot = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/picture.png")).unwrap();
    shot.resize(6 << 20, 0);
    app.on_pick(move |_| vec![nsh_core::picker::PickedFile::new("shot.png", "image/png", nsh_core::ImageData::new(shot.clone()))]);
    app.type_text("id:talk", "see this").unwrap();
    app.press("id:add").unwrap();
    app.choose_menu_item("Send a picture").unwrap();
    app.submit("id:talk").unwrap();
    app.wait_for_within("id:attached", SLOW).unwrap();
    assert_eq!(written(app.screen()), "see this");
    app.press("id:detach").unwrap();
    app.wait_until("taken out", SLOW, |s| s.count("id:attached") == Ok(0)).unwrap();
    app.clear("id:talk").unwrap();

    // Return as the files are still being read, then on the one found.
    app.type_text("id:talk", "look at @plan-of").unwrap();
    app.submit("id:talk").unwrap();
    app.wait_until("the file, or its name put in", SLOW, |s| s.count("id:file:named/plan-of-it.txt") == Ok(1) || written(s).contains("plan-of-it.txt")).unwrap();
    if app.screen().count("id:file:named/plan-of-it.txt") == Ok(1) {
        app.submit("id:talk").unwrap();
    }
    app.wait_until("its path in the field", SLOW, |s| written(s) == "look at named/plan-of-it.txt ").unwrap();
    assert!(!app.screen().texts().concat().contains("Done with look"), "not sent");

    // Another's field is its own.
    app.press(&two).unwrap();
    app.wait_until("the other's field", SLOW, |s| written(s).is_empty()).unwrap();
    app.press(&one).unwrap();
    app.wait_until("what was written here", SLOW, |s| written(s) == "look at named/plan-of-it.txt ").unwrap();
    app.submit("id:talk").unwrap();
    app.wait_until("sent", SLOW, |s| s.texts().concat().contains("Done with look at named/plan-of-it.txt")).unwrap();

    // Asked, a number answers.
    app.type_text("id:talk", "pick").unwrap();
    app.submit("id:talk").unwrap();
    app.wait_for_within("id:options", SLOW).unwrap();
    // Not one typed into what looks for something.
    for (opens, field) in [("mod+f", "id:find-field"), ("mod+k", "id:palette-field")] {
        app.press_key(opens).unwrap();
        app.wait_for_within(field, SLOW).unwrap();
        app.press_key("2").unwrap();
        let answered = app.wait_until("answered", Duration::from_secs(2), |s| s.count("id:options") == Ok(0));
        assert!(answered.is_err(), "by a number typed into {field}");
        app.press_key("escape").unwrap();
        app.wait_until("closed", SLOW, |s| s.count(field) == Ok(0)).unwrap();
    }
    app.press_key("2").unwrap();
    app.wait_for_within("text:You chose Banana", SLOW).unwrap();

    // The files a turn changed, on one line; pressed, beside.
    app.type_text("id:talk", "edits").unwrap();
    app.submit("id:talk").unwrap();
    app.wait_for_within("label:Changed 2 files", SLOW).unwrap();
    assert_eq!(app.screen().count("text:b.md"), Ok(0), "one line");
    // (Read as it is written, the third has not failed yet.)
    app.wait_until("the one that failed isn't counted", SLOW, |s| s.texts().concat().contains("edited 2 files")).unwrap();
    app.press("label:Changed 2 files").unwrap();
    app.wait_for_within("id:beside >> text:What it changed this turn", SLOW).unwrap();
    app.wait_for("id:conversation").unwrap();
    // No room for the left column too: it gives way, and comes back over
    // the conversation: what is beside, being read, stays.
    app.set_viewport(size(px(760.0), px(600.0))).unwrap();
    app.wait_until("the left column gone", SLOW, |s| s.count("id:home") == Ok(0) && s.count("id:beside") == Ok(1)).unwrap();
    app.press("label:Left column").unwrap();
    app.wait_until("the left column back", SLOW, |s| s.count("id:home") == Ok(1) && s.count("id:beside") == Ok(1)).unwrap();
    app.press_key("escape").unwrap();
    app.wait_until("put away alone", SLOW, |s| s.count("id:home") == Ok(0) && s.count("id:beside") == Ok(1)).unwrap();
    app.set_viewport(size(px(1240.0), px(820.0))).unwrap();
    app.press_key("mod+,").unwrap();
    // The settings are the whole window, a kind at a time.
    app.wait_for_within("id:set-up >> text:Appearance", SLOW).unwrap();
    assert_eq!(app.screen().count("id:beside"), Ok(0));
    assert_eq!(app.screen().count("id:conversation"), Ok(0));
    app.press("id:set:Terminal").unwrap();
    app.wait_until("the terminal's", SLOW, |s| s.count("text:Font size") == Ok(1) && s.count("text:Appearance") == Ok(0)).unwrap();
    assert_eq!(app.screen().count("text:Key bar"), Ok(0), "a phone's");
    app.press_key("escape").unwrap();
    app.wait_until("away", SLOW, |s| s.count("id:set-up") == Ok(0)).unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();
    // To the one talked to, by its key: away with them too.
    app.press_key("mod+,").unwrap();
    app.wait_for_within("id:set-up", SLOW).unwrap();
    app.press("id:set-back").unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();

    // Found by name, and gone to.
    app.press_key("mod+k").unwrap();
    app.wait_for_within("id:palette-field", SLOW).unwrap();
    app.type_text("id:palette-field", "nothing like it").unwrap();
    app.wait_for("text:Nothing is called that").unwrap();
    app.press_key("escape").unwrap();
    app.wait_until("closed", SLOW, |s| s.count("id:palette") == Ok(0)).unwrap();

    // Another note pressed, and at once another talked to: not beside them.
    std::fs::create_dir_all(session.path("vault/.obsidian")).unwrap();
    std::fs::create_dir_all(session.path("vault/wiki")).unwrap();
    std::fs::write(session.path("vault/wiki/linked.md"), "# Read me\n\n[the long one](long.txt), [[other|the other]]\n").unwrap();
    std::fs::write(session.path("vault/wiki/other.md"), "# The other one\n").unwrap();
    std::fs::write(session.path("vault/wiki/long.txt"), "some words of it\n".repeat(30_000)).unwrap();
    app.press(&one).unwrap();
    app.type_text("id:talk", "note").unwrap();
    app.submit("id:talk").unwrap();
    app.wait_for_within("text:the note", SLOW).unwrap();
    app.press("text:the note").unwrap();
    app.wait_for_within("text:the other", SLOW).unwrap();
    app.press("text:the other").unwrap();
    app.press(&two).unwrap();
    app.wait(Duration::from_secs(2)).unwrap();
    assert_eq!(app.screen().count("id:beside"), Ok(0), "{:?}", app.screen().texts());
    // Stayed with, it is there.
    app.press(&one).unwrap();
    app.wait_for_within("text:the note", SLOW).unwrap();
    app.press("text:the note").unwrap();
    app.wait_for_within("text:the other", SLOW).unwrap();
    app.press("text:the other").unwrap();
    app.wait_until("the other note", SLOW, |s| s.texts().iter().any(|t| t.trim() == "The other one")).unwrap();
    app.press_key("escape").unwrap();

    // A file too long to show whole says that only what shows is copied.
    app.wait_for_within("text:the long one", SLOW).unwrap();
    app.press("id:file-more").unwrap();
    app.choose_menu_item("Copy all of it").unwrap();
    app.press("text:the long one").unwrap();
    app.wait_until("the long one", SLOW, |s| s.texts().concat().contains("some words of it")).unwrap();
    app.press("id:file-more").unwrap();
    app.choose_menu_item("Copy what is shown").unwrap();

    // Closed, the window is only hidden.
    app.press_window_close("main").unwrap();
    assert!(!app.quit());
    app.reopen().unwrap();
    app.wait_for_within("id:conversation", SLOW).unwrap();
}
