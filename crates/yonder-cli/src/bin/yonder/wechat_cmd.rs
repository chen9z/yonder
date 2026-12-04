//! `yonder wechat`: a bot its owner talks to on personal WeChat (I1).
//! `link` shows a QR code to scan with WeChat (the page Tencent gives,
//! opened in the browser) and keeps the bot's token in the keychain;
//! the daemon then hears the owner's messages and delivers them to the
//! bot's terminal; the bot answers with `send`.

use std::io::{BufRead, IsTerminal, Read};
use std::time::Instant;

use yonder_core::keychain::{Keychain, wechat_account};
use yonder_core::links::Link;
use yonder_core::wechat::{self, Ilink, Scan};
use yonder_core::{Store, bot, home, store};

use super::{Fail, local, owner, print_json, valid};

fn failed(e: wechat::Error) -> Fail {
    let hint = match &e {
        wechat::Error::Timeout => "it may have arrived: do not send it again",
        wechat::Error::Network(_) => {
            "check the network and try again; a send cut off midway may have arrived"
        }
        wechat::Error::Refused(_) => "try again later; yonder log may say more",
        wechat::Error::Revoked => "link it again: yonder wechat link <bot>",
        wechat::Error::Bad(_) => "try again later",
    };
    let code = match e {
        wechat::Error::Timeout => "uncertain",
        wechat::Error::Network(_) => "wechat_unreachable",
        wechat::Error::Revoked => "revoked",
        wechat::Error::Refused(_) | wechat::Error::Bad(_) => "wechat_refused",
    };
    Fail {
        code,
        msg: e.to_string(),
        hint,
    }
}

fn linked(store: &Store, bot: &str) -> Result<Link, Fail> {
    let link = store.link_of(bot)?.ok_or_else(|| Fail {
        code: "not_linked",
        msg: format!("{bot} is not linked to WeChat"),
        hint: "link it: yonder wechat link <bot>",
    })?;
    if link.state != "linked" {
        let why = link.reason.clone().unwrap_or_default();
        return Err(Fail {
            code: "revoked",
            msg: format!("{bot}'s WeChat link is revoked: {why}"),
            hint: "link it again: yonder wechat link <bot>",
        });
    }
    Ok(link)
}

/// `yonder wechat link <bot>`.
pub fn link(name: &str) -> Result<(), Fail> {
    valid(&bot::find(&home::bots_dir(&store::home_dir()?), name)?)?;
    let mut store = Store::open_default()?;
    let keychain = Keychain::from_env();
    let ilink = Ilink::from_env().map_err(failed)?;
    // Tokens of the bots linked here: a scan by an account linked already says so.
    let local_tokens: Vec<String> = store
        .links()?
        .iter()
        .filter_map(|l| keychain.get(&wechat_account(&l.bot)).ok().flatten())
        .collect();
    let qr = ilink.begin(&local_tokens).map_err(failed)?;
    println!(
        "Scan the QR code with WeChat on your phone, within {} minutes:",
        wechat::QR_LIFETIME.as_secs() / 60
    );
    println!("{}", qr.url);
    // A person at a terminal: the page, which shows the code, in the browser.
    if std::io::stdin().is_terminal() && cfg!(target_os = "macos") {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(&qr.url)
            .status();
    }
    let until = Instant::now() + wechat::QR_LIFETIME;
    let (mut base, mut code, mut scanned) = (ilink.qr_base().to_owned(), None::<String>, false);
    while Instant::now() < until {
        match ilink
            .scan(&base, &qr, code.take().as_deref())
            .map_err(failed)?
        {
            Scan::Waiting => {}
            Scan::Scanned { base: moved } => {
                if !scanned {
                    println!("scanned; confirm on the phone");
                }
                (base, scanned) = (moved, true);
            }
            Scan::NeedsCode => {
                eprint!("the code WeChat shows on the phone: ");
                let mut line = String::new();
                std::io::stdin()
                    .lock()
                    .read_line(&mut line)
                    .map_err(|e| Fail {
                        code: "input",
                        msg: e.to_string(),
                        hint: "type the code",
                    })?;
                code = Some(line.trim().to_owned()).filter(|c| !c.is_empty());
            }
            Scan::CodeBlocked => {
                return Err(Fail {
                    code: "wechat_refused",
                    msg: "WeChat took too many wrong codes".into(),
                    hint: "try again later",
                });
            }
            Scan::Expired => break,
            Scan::Bound if !local_tokens.is_empty() => {
                return Err(Fail {
                    code: "already_linked",
                    msg: "this WeChat account's bot is linked here already".into(),
                    hint: "see yonder wechat ls",
                });
            }
            Scan::Bound => {
                return Err(Fail {
                    code: "already_linked",
                    msg: "this WeChat account's bot is linked elsewhere".into(),
                    hint: "unlink it there first",
                });
            }
            Scan::Confirmed(l) => {
                keychain.set(&wechat_account(name), &l.token)?;
                store.link(
                    name,
                    &l.account,
                    &l.owner,
                    &l.base,
                    yonder_core::when::now(),
                )?;
                println!(
                    "{name} linked to WeChat: only the account that scanned reaches it, and it answers only that one"
                );
                println!("the daemon hears it within a round; write to it from WeChat");
                println!(
                    "if {name} is running, restart it: how to talk with you on WeChat is read at its start"
                );
                return Ok(());
            }
            Scan::Other(status) => {
                return Err(Fail {
                    code: "wechat_refused",
                    msg: format!("WeChat says {status:?}"),
                    hint: "try again",
                });
            }
        }
    }
    Err(Fail {
        code: "expired",
        msg: "the QR code expired before it was confirmed".into(),
        hint: "run yonder wechat link again",
    })
}

/// A file to send: its name and what it holds; empty, over
/// `MAX_FILE`, not a file or not readable is refused before anything goes.
fn read_file(path: &std::path::Path) -> Result<(String, Vec<u8>), Fail> {
    let bad = |msg: String| Fail {
        code: "bad_file",
        msg,
        hint: "give a file of at most 100 MB",
    };
    let meta = std::fs::metadata(path).map_err(|e| bad(format!("{}: {e}", path.display())))?;
    if !meta.is_file() {
        return Err(bad(format!("{} is not a file", path.display())));
    }
    if meta.len() == 0 || meta.len() > wechat::MAX_FILE {
        return Err(bad(format!("{} is {} bytes", path.display(), meta.len())));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    Ok((
        name,
        std::fs::read(path).map_err(|e| bad(format!("{}: {e}", path.display())))?,
    ))
}

/// `yonder wechat send [--to <bot>] [TEXT] [--file PATH]...`: TEXT, or
/// stdin when there is neither it nor a file; then each file.
pub fn send(
    text: Option<String>,
    files: Vec<std::path::PathBuf>,
    to: Option<String>,
) -> Result<(), Fail> {
    let bot = owner(to)?;
    let text = match text {
        Some(t) if t != "-" => t,
        None if !files.is_empty() => String::new(),
        _ => {
            let mut t = String::new();
            std::io::stdin().read_to_string(&mut t).map_err(|e| Fail {
                code: "input",
                msg: e.to_string(),
                hint: "give the text as an argument",
            })?;
            t
        }
    };
    let parts = wechat::parts(&text);
    let files = files
        .iter()
        .map(|f| read_file(f))
        .collect::<Result<Vec<_>, _>>()?;
    if parts.is_empty() && files.is_empty() {
        return Err(Fail {
            code: "empty",
            msg: "nothing to send".into(),
            hint: "give it some text",
        });
    }
    let mut store = Store::open_default()?;
    let link = linked(&store, &bot)?;
    let token = Keychain::from_env()
        .get(&wechat_account(&bot))?
        .ok_or_else(|| Fail {
            code: "not_linked",
            msg: format!("{bot}'s WeChat token is not in the keychain"),
            hint: "link it again: yonder wechat link <bot>",
        })?;
    let ilink = Ilink::from_env().map_err(failed)?;
    let total = parts.len() + files.len();
    let mut went = 0;
    let fail =
        |e: wechat::Error, store: &mut Store, went: usize, uploading: bool| -> Result<(), Fail> {
            if e == wechat::Error::Revoked {
                store.revoke(
                    &bot,
                    &link.linked_at,
                    "WeChat no longer takes its token: link it again",
                    yonder_core::when::now(),
                )?;
            }
            // An upload is not a message yet: one cut off never arrived.
            let mut fail = match e {
                wechat::Error::Timeout if uploading => failed(wechat::Error::Network(
                    "WeChat did not take the upload in time".into(),
                )),
                e => failed(e),
            };
            if went > 0 {
                fail.msg = format!("{} (after {went} of {total} parts went)", fail.msg);
            }
            Err(fail)
        };
    for part in &parts {
        if let Err(e) = ilink.send(
            &link.base_url,
            &token,
            &link.owner,
            part,
            link.context.as_deref(),
        ) {
            return fail(e, &mut store, went, false);
        }
        went += 1;
    }
    for (name, bytes) in &files {
        let item = match ilink.upload(
            &link.base_url,
            &token,
            &link.owner,
            bytes,
            name,
            wechat::is_picture(name),
        ) {
            Ok(item) => item,
            Err(e) => return fail(e, &mut store, went, true),
        };
        if let Err(e) = ilink.send_item(
            &link.base_url,
            &token,
            &link.owner,
            item,
            link.context.as_deref(),
        ) {
            return fail(e, &mut store, went, false);
        }
        went += 1;
    }
    let files = match files.len() {
        0 => String::new(),
        1 => "1 file".into(),
        n => format!("{n} files"),
    };
    match (parts.len(), files.as_str()) {
        (1, "") => println!("sent to {bot}'s owner on WeChat"),
        (n, "") => println!("sent to {bot}'s owner on WeChat, in {n} parts"),
        (0, files) => println!("sent to {bot}'s owner on WeChat: {files}"),
        (_, files) => println!("sent to {bot}'s owner on WeChat: text and {files}"),
    }
    Ok(())
}

/// `yonder wechat ls [--json]`.
pub fn ls(json: bool) -> Result<(), Fail> {
    let links = Store::open_default()?.links()?;
    if json {
        let shown: Vec<serde_json::Value> = links
            .iter()
            .map(|l| serde_json::json!({ "bot": l.bot, "platform": l.platform, "state": l.state, "reason": l.reason, "linked_at": l.linked_at, "heard_at": l.heard_at }))
            .collect();
        print_json(&shown);
    } else if links.is_empty() {
        println!("no bots linked to WeChat");
    }
    for l in links.iter().filter(|_| !json) {
        let heard = l.heard_at.as_deref().map_or("never".into(), local);
        match l.state.as_str() {
            "linked" => println!(
                "{}  linked since {}  owner last wrote {heard}",
                l.bot,
                local(&l.linked_at)
            ),
            _ => println!(
                "{}  {}: {}",
                l.bot,
                l.state,
                l.reason.as_deref().unwrap_or_default()
            ),
        }
    }
    Ok(())
}

/// `yonder wechat unlink <bot>`.
pub fn unlink(name: &str) -> Result<(), Fail> {
    let mut store = Store::open_default()?;
    if !store.unlink(name)? {
        return Err(Fail {
            code: "not_linked",
            msg: format!("{name} is not linked to WeChat"),
            hint: "see yonder wechat ls",
        });
    }
    Keychain::from_env().delete(&wechat_account(name))?;
    println!("{name} unlinked from WeChat; the daemon stops listening within a round");
    Ok(())
}
