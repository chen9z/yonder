//! `yonder feishu`: a bot its owner talks to on Feishu (I1). `link`
//! shows a QR code to scan with Feishu, which makes a PersonalAgent app
//! for the bot, and keeps the app's secret in the keychain; the daemon
//! then holds its long connection and delivers the owner's messages (a
//! private chat's, a group's that @-mention it) to the bot's terminal.

use std::io::Read;
use std::time::Instant;

use qrcode::QrCode;
use qrcode::render::unicode::Dense1x2;
use yonder_core::feishu::{self, Feishu, Scan};
use yonder_core::keychain::{Keychain, feishu_account};
use yonder_core::links::Link;
use yonder_core::{Store, store};

use super::{Fail, a_bot, local, not_a_worker, owner, print_json};

fn failed(e: feishu::Error) -> Fail {
    let (code, hint) = match &e {
        feishu::Error::Timeout => ("uncertain", "it may have arrived: do not send it again"),
        feishu::Error::Network(_) => ("feishu_unreachable", "check the network and try again"),
        feishu::Error::Refused(_) | feishu::Error::Bad(_) => ("feishu_refused", "try again later; if it goes on, link it again: yonder feishu link <bot>"),
    };
    Fail { code, msg: e.to_string(), hint }
}

fn linked(store: &Store, bot: &str) -> Result<Link, Fail> {
    let link = store.link_of(bot, "feishu")?.ok_or_else(|| Fail { code: "not_linked", msg: format!("{bot} is not linked to Feishu"), hint: "link it: yonder feishu link <bot>" })?;
    if link.state != "linked" {
        let why = link.reason.clone().unwrap_or_default();
        return Err(Fail { code: "revoked", msg: format!("{bot}'s Feishu link is revoked: {why}"), hint: "link it again: yonder feishu link <bot>" });
    }
    Ok(link)
}

/// `yonder feishu link <bot>`.
pub fn link(name: &str) -> Result<(), Fail> {
    a_bot(&store::home_dir()?, name)?;
    let mut store = Store::open_default()?;
    let feishu = Feishu::from_env().map_err(failed)?;
    let mut qr = feishu.begin(name).map_err(failed)?;
    println!("Scan the QR code with Feishu on your phone, within {} minutes, and confirm making the app:", qr.lifetime.as_secs() / 60);
    if let Ok(code) = QrCode::new(qr.url.as_bytes()) {
        println!("{}", code.render::<Dense1x2>().quiet_zone(true).build());
    }
    println!("{}", qr.url);
    let until = Instant::now() + qr.lifetime;
    while Instant::now() < until {
        std::thread::sleep(qr.every);
        match feishu.scan(&qr).map_err(failed)? {
            Scan::Waiting => {}
            Scan::SlowDown => qr.every += std::time::Duration::from_secs(5),
            Scan::Denied => return Err(Fail { code: "feishu_refused", msg: "making the app was declined on the phone".into(), hint: "run yonder feishu link again" }),
            Scan::Expired => break,
            Scan::Lark => return Err(Fail { code: "feishu_refused", msg: "scanned with Lark, Feishu's international app, which Yonder does not reach".into(), hint: "scan with Feishu" }),
            Scan::Other(said) => return Err(Fail { code: "feishu_refused", msg: format!("Feishu says {said:?}"), hint: "try again" }),
            Scan::Confirmed(app) => {
                let me = feishu.token(&app.id, &app.secret).and_then(|t| feishu.me(&t));
                if let Err(e) = &me {
                    eprintln!("warning: who {name} is in a group is not known ({e}); it hears only private chats until linked again");
                }
                Keychain::from_env().set(&feishu_account(name), &app.secret)?;
                store.link(name, "feishu", &app.id, &app.owner, feishu.open_base(), me.ok().as_deref(), yonder_core::when::now())?;
                println!("{name} linked to Feishu (app {}): only the account that scanned reaches it, and it answers only that one", app.id);
                println!("write to it in Feishu, or add it to a group and @-mention it there");
                println!("the daemon connects within a round; if nothing comes, the app may need its events sent over the long connection (im.message.receive_v1) in Feishu's developer console");
                println!("if {name} is running, restart it: how to talk with you on Feishu is read at its start");
                return Ok(());
            }
        }
    }
    Err(Fail { code: "expired", msg: "the QR code expired before it was confirmed".into(), hint: "run yonder feishu link again" })
}

/// `yonder feishu send [--to <bot>] [TEXT]`: TEXT, or stdin; in the
/// owner's private chat with the bot, never a group (the chat they wrote
/// in last may be one, and what a bot says unasked may be private).
pub fn send(text: Option<String>, to: Option<String>) -> Result<(), Fail> {
    not_a_worker()?;
    let bot = owner(to)?;
    let text = match text {
        Some(t) if t != "-" => t,
        _ => {
            let mut t = String::new();
            std::io::stdin().read_to_string(&mut t).map_err(|e| Fail { code: "input", msg: e.to_string(), hint: "give the text as an argument" })?;
            t
        }
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(Fail { code: "empty", msg: "nothing to send".into(), hint: "give it some text" });
    }
    let store = Store::open_default()?;
    let link = linked(&store, &bot)?;
    let secret = Keychain::from_env().get(&feishu_account(&bot))?.ok_or_else(|| Fail {
        code: "not_linked",
        msg: format!("{bot}'s Feishu secret is not in the keychain"),
        hint: "link it again: yonder feishu link <bot>",
    })?;
    let feishu = Feishu::from_env().map_err(failed)?;
    let token = feishu.token(&link.account, &secret).map_err(failed)?;
    feishu.send(&token, &link.owner, text).map_err(failed)?;
    println!("sent to {bot}'s owner on Feishu");
    Ok(())
}

/// `yonder feishu ls [--json]`.
pub fn ls(json: bool) -> Result<(), Fail> {
    let links: Vec<Link> = Store::open_default()?.links()?.into_iter().filter(|l| l.platform == "feishu").collect();
    if json {
        let shown: Vec<serde_json::Value> = links
            .iter()
            .map(|l| serde_json::json!({ "bot": l.bot, "platform": l.platform, "app": l.account, "state": l.state, "reason": l.reason, "linked_at": l.linked_at, "heard_at": l.heard_at, "in_groups": l.me.is_some() }))
            .collect();
        print_json(&shown);
        return Ok(());
    }
    if links.is_empty() {
        println!("no bots linked to Feishu");
    }
    for l in &links {
        let heard = l.heard_at.as_deref().map_or("never".into(), local);
        let groups = if l.me.is_some() { "" } else { "  (private chats only: link it again to hear it in groups)" };
        match l.state.as_str() {
            "linked" => println!("{}  linked since {}  owner last wrote {heard}{groups}", l.bot, local(&l.linked_at)),
            _ => println!("{}  {}: {}", l.bot, l.state, l.reason.as_deref().unwrap_or_default()),
        }
    }
    Ok(())
}

/// `yonder feishu unlink <bot>`.
pub fn unlink(name: &str) -> Result<(), Fail> {
    let mut store = Store::open_default()?;
    if !store.unlink(name, "feishu")? {
        return Err(Fail { code: "not_linked", msg: format!("{name} is not linked to Feishu"), hint: "see yonder feishu ls" });
    }
    Keychain::from_env().delete(&feishu_account(name))?;
    println!("{name} unlinked from Feishu; the daemon stops listening within a round. Its app stays in Feishu: remove it there if you like");
    Ok(())
}
