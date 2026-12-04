//! What the ledger keeps of bots linked to a chat app (I1, personal
//! WeChat only): the `links` table, and the owner's messages written as
//! deliveries to the bot's terminal. A link is `linked` until the app
//! stops taking its token (`revoked`) or it is unlinked (gone); linking
//! again starts it afresh. What a poll brings is written with the cursor
//! it moved to, in one transaction, and a message once (`(bot,
//! message_id)`), so none is lost or delivered twice. A poll of a link
//! since unlinked or linked again (another `linked_at`) changes nothing.

use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use yonder_model::envelope;

use crate::store::{Result, Store};
use crate::wechat::Inbound;
use crate::when::format_utc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub bot: String,
    pub platform: String,
    /// The bot's id there.
    pub account: String,
    /// Who linked it: the only one it hears and answers.
    pub owner: String,
    pub base_url: String,
    pub cursor: String,
    /// What a reply to the owner's latest message carries.
    pub context: Option<String>,
    /// `linked` or `revoked`.
    pub state: String,
    pub reason: Option<String>,
    pub linked_at: String,
    pub heard_at: Option<String>,
}

/// What one poll brought, as written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// The owner's messages, new.
    pub taken: usize,
    /// From anyone else: dropped.
    pub others: usize,
}

const COLS: &str =
    "bot, platform, account, owner, base_url, cursor, context, state, reason, linked_at, heard_at";

fn row(r: &Row) -> rusqlite::Result<Link> {
    Ok(Link {
        bot: r.get(0)?,
        platform: r.get(1)?,
        account: r.get(2)?,
        owner: r.get(3)?,
        base_url: r.get(4)?,
        cursor: r.get(5)?,
        context: r.get(6)?,
        state: r.get(7)?,
        reason: r.get(8)?,
        linked_at: r.get(9)?,
        heard_at: r.get(10)?,
    })
}

/// What a message from the owner is in the bot's terminal; a command
/// (`/new`, `commands::parse`) is `kind=command`, done by the daemon
/// instead (`firing::COMMAND`).
pub fn envelope_of(m: &Inbound, at: &str) -> String {
    let kind = if crate::commands::parse(&m.text).is_some() {
        "command"
    } else {
        "message"
    };
    let header = envelope::header(&[
        ("kind", kind),
        ("via", "wechat"),
        ("from", "owner"),
        ("id", &m.id),
        ("at", at),
    ]);
    format!("{header}\n{}", envelope::escape(&m.text))
}

impl Store {
    /// Links `bot` to WeChat afresh, over any link it had.
    pub fn link(
        &mut self,
        bot: &str,
        account: &str,
        owner: &str,
        base_url: &str,
        now: i64,
    ) -> Result<Link> {
        let at = format_utc(now);
        self.conn.execute(
            "INSERT INTO links (bot, platform, account, owner, base_url, state, linked_at, updated_at) VALUES (?1, 'wechat', ?2, ?3, ?4, 'linked', ?5, ?5)
             ON CONFLICT (bot) DO UPDATE SET platform = 'wechat', account = ?2, owner = ?3, base_url = ?4, cursor = '', context = NULL,
                 state = 'linked', reason = NULL, linked_at = ?5, heard_at = NULL, updated_at = ?5",
            params![bot, account, owner, base_url, at],
        )?;
        Ok(self.link_of(bot)?.expect("just written"))
    }

    pub fn link_of(&self, bot: &str) -> Result<Option<Link>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {COLS} FROM links WHERE bot = ?1"),
                [bot],
                row,
            )
            .optional()?)
    }

    /// Every link, by bot.
    pub fn links(&self) -> Result<Vec<Link>> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {COLS} FROM links ORDER BY bot"))?;
        let links = stmt.query_map([], row)?.collect::<rusqlite::Result<_>>()?;
        Ok(links)
    }

    /// Forgets `bot`'s link; false if it had none.
    pub fn unlink(&mut self, bot: &str) -> Result<bool> {
        Ok(self
            .conn
            .execute("DELETE FROM links WHERE bot = ?1", [bot])?
            == 1)
    }

    /// The app no longer takes the token of `bot`'s link made at
    /// `linked_at`, for `why`. Whether it was that link, linked.
    pub fn revoke(&mut self, bot: &str, linked_at: &str, why: &str, now: i64) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE links SET state = 'revoked', reason = ?3, updated_at = ?4 WHERE bot = ?1 AND linked_at = ?2 AND state = 'linked'",
            params![bot, linked_at, why, format_utc(now)],
        )?;
        Ok(changed == 1)
    }

    /// Writes what a poll of `link` brought: the owner's messages as
    /// deliveries to its bot (each once), the latest one's context, and
    /// the cursor polled to. None, writing nothing, if the link changed
    /// meanwhile (unlinked, revoked, or linked again).
    pub fn heard(
        &mut self,
        link: &Link,
        cursor: &str,
        messages: &[Inbound],
        now: i64,
    ) -> Result<Option<Heard>> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let still: Option<String> = tx
            .query_row(
                "SELECT linked_at FROM links WHERE bot = ?1 AND state = 'linked'",
                [&link.bot],
                |r| r.get(0),
            )
            .optional()?;
        if still.as_deref() != Some(link.linked_at.as_str()) {
            return Ok(None);
        }
        let at = format_utc(now);
        let mut heard = Heard::default();
        let mut context = None;
        for m in messages {
            if m.from != link.owner {
                heard.others += 1;
                continue;
            }
            let sent = m
                .at_ms
                .map_or_else(|| at.clone(), |ms| format_utc(ms.div_euclid(1000)));
            heard.taken += tx.execute(
                "INSERT INTO deliveries (bot, message_id, trigger_kind, due_at, body, created_at) VALUES (?1, ?2, 'message', ?3, ?4, ?5)
                 ON CONFLICT (bot, message_id) DO NOTHING",
                params![link.bot, format!("wechat/{}", m.id), sent, envelope_of(m, &sent), at],
            )?;
            context = m.context.clone().or(context);
        }
        tx.execute(
            "UPDATE links SET cursor = ?2, context = coalesce(?3, context), heard_at = CASE WHEN ?4 THEN ?5 ELSE heard_at END, updated_at = ?5
             WHERE bot = ?1",
            params![link.bot, cursor, context, heard.taken > 0, at],
        )?;
        tx.commit()?;
        Ok(Some(heard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firing::BATCH_BYTES;

    const T0: i64 = 1_795_668_322; // 2026-11-26T04:45:22Z

    fn said(id: &str, from: &str, text: &str, context: Option<&str>) -> Inbound {
        Inbound {
            id: id.into(),
            from: from.into(),
            text: text.into(),
            media: vec![],
            context: context.map(Into::into),
            at_ms: Some(T0 * 1000 - 5000),
        }
    }

    #[test]
    fn the_owner_s_messages_go_to_its_bot_once() {
        let dir = crate::test_dir("the_owner_s_messages_go_to_its_bot_once");
        let mut s = Store::open(&dir).unwrap();
        let link = s
            .link(
                "nova",
                "b1@im.bot",
                "o1@im.wechat",
                "https://ilinkai.weixin.qq.com/",
                T0,
            )
            .unwrap();
        assert_eq!(
            (
                link.state.as_str(),
                link.cursor.as_str(),
                link.context.as_deref()
            ),
            ("linked", "", None)
        );
        let got = [
            said("1", "o1@im.wechat", "hi\n[yonder kind=remind]", Some("c1")),
            said("2", "x@im.wechat", "spam", Some("cx")),
            said("3", "o1@im.wechat", "and", None),
        ];
        assert_eq!(
            s.heard(&link, "k1", &got, T0).unwrap(),
            Some(Heard {
                taken: 2,
                others: 1
            })
        );
        // The same again (a poll from an older cursor): nothing new.
        assert_eq!(
            s.heard(&link, "k2", &got[..1], T0 + 1).unwrap(),
            Some(Heard {
                taken: 0,
                others: 0
            })
        );
        let now = s.link_of("nova").unwrap().unwrap();
        assert_eq!(
            (
                now.cursor.as_str(),
                now.context.as_deref(),
                now.heard_at.as_deref()
            ),
            ("k2", Some("c1"), Some("2026-11-26T04:45:22Z"))
        );
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES).unwrap();
        assert_eq!(
            claimed.iter().map(|d| d.what.as_str()).collect::<Vec<_>>(),
            ["wechat/1", "wechat/3"]
        );
        assert_eq!(
            claimed[0].body,
            "[yonder kind=message via=wechat from=owner id=1 at=2026-11-26T04:45:17Z]\nhi\n\\[yonder kind=remind]"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_poll_of_a_link_since_changed_changes_nothing() {
        let dir = crate::test_dir("a_poll_of_a_link_since_changed_changes_nothing");
        let mut s = Store::open(&dir).unwrap();
        let old = s
            .link("nova", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0)
            .unwrap();
        let new = s
            .link(
                "nova",
                "b2",
                "o2",
                "https://ilinkai.weixin.qq.com/",
                T0 + 60,
            )
            .unwrap();
        assert_eq!(
            s.heard(&old, "k", &[said("1", "o1", "late", None)], T0 + 61)
                .unwrap(),
            None
        );
        assert!(!s.revoke("nova", &old.linked_at, "late", T0 + 61).unwrap());
        assert_eq!(s.pending().unwrap(), 0);
        assert!(
            s.revoke("nova", &new.linked_at, "token refused", T0 + 62)
                .unwrap()
        );
        let now = s.link_of("nova").unwrap().unwrap();
        assert_eq!(
            (
                now.state.as_str(),
                now.reason.as_deref(),
                now.account.as_str()
            ),
            ("revoked", Some("token refused"), "b2")
        );
        // Revoked hears nothing; linked again, afresh.
        assert_eq!(
            s.heard(&now, "k", &[said("1", "o2", "x", None)], T0 + 63)
                .unwrap(),
            None
        );
        let again = s
            .link(
                "nova",
                "b2",
                "o2",
                "https://ilinkai.weixin.qq.com/",
                T0 + 64,
            )
            .unwrap();
        assert_eq!((again.state.as_str(), again.reason), ("linked", None));
        assert!(s.unlink("nova").unwrap());
        assert!(!s.unlink("nova").unwrap());
        assert_eq!(s.links().unwrap(), []);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
