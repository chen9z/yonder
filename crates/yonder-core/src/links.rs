//! What the ledger keeps of bots linked to a chat app (I1: personal
//! WeChat, Feishu): the `links` table, a link per bot and app, and the
//! owner's messages written as deliveries to the bot's terminal. A link
//! is `linked` until the app stops taking its token (`revoked`) or it is
//! unlinked (gone); linking again starts it afresh. What a poll brings
//! is written with the cursor it moved to, in one transaction, and a
//! message once (`(bot, message_id)`, the id `<platform>/<its id>`), so
//! none is lost or delivered twice. A poll of a link since unlinked or
//! linked again (another `linked_at`) changes nothing.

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
    /// What a reply to the owner's latest message carries; on Feishu,
    /// its chat.
    pub context: Option<String>,
    /// How a mention of the bot in a group is known (Feishu): its ids
    /// and name, a line each.
    pub me: Option<String>,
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

const COLS: &str = "bot, platform, account, owner, base_url, cursor, context, me, state, reason, linked_at, heard_at";

fn row(r: &Row) -> rusqlite::Result<Link> {
    Ok(Link {
        bot: r.get(0)?,
        platform: r.get(1)?,
        account: r.get(2)?,
        owner: r.get(3)?,
        base_url: r.get(4)?,
        cursor: r.get(5)?,
        context: r.get(6)?,
        me: r.get(7)?,
        state: r.get(8)?,
        reason: r.get(9)?,
        linked_at: r.get(10)?,
        heard_at: r.get(11)?,
    })
}

/// What a message from the owner is in the bot's terminal: its id (how
/// its answer is found, `replies`) and when it was said; which app it
/// came by is the ledger's, not the bot's to know. A command (`/new`,
/// `commands::parse`) is `kind=command`, done by the daemon instead
/// (`firing::COMMAND`). One said in a group says which.
pub fn envelope_of(m: &Inbound, at: &str) -> String {
    let kind = if crate::commands::parse(&m.text).is_some() { "command" } else { "message" };
    let mut fields = vec![("kind", kind), ("id", &m.id), ("at", at)];
    if let Some(group) = &m.group {
        fields.push(("group", group));
    }
    let header = envelope::header(&fields);
    format!("{header}\n{}", envelope::escape(&m.text))
}

impl Store {
    /// Links `bot` to `platform` afresh, over any link it had there.
    #[allow(clippy::too_many_arguments)]
    pub fn link(&mut self, bot: &str, platform: &str, account: &str, owner: &str, base_url: &str, me: Option<&str>, now: i64) -> Result<Link> {
        let at = format_utc(now);
        self.conn.execute(
            "INSERT INTO links (bot, platform, account, owner, base_url, me, state, linked_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'linked', ?7, ?7)
             ON CONFLICT (bot, platform) DO UPDATE SET account = ?3, owner = ?4, base_url = ?5, cursor = '', context = NULL, me = ?6,
                 state = 'linked', reason = NULL, linked_at = ?7, heard_at = NULL, updated_at = ?7",
            params![bot, platform, account, owner, base_url, me, at],
        )?;
        Ok(self.link_of(bot, platform)?.expect("just written"))
    }

    /// The group chat the owner's message `message_id` (`<platform>/<its
    /// id>`) to `bot` was said in, as its envelope says; None for one said
    /// in private, or not here.
    pub fn group_of(&self, bot: &str, message_id: &str) -> Result<Option<String>> {
        let body: Option<String> = self.conn.query_row("SELECT body FROM deliveries WHERE bot = ?1 AND message_id = ?2", [bot, message_id], |r| r.get(0)).optional()?;
        Ok(body.and_then(|b| envelope::open(&b)?.get("group").map(str::to_owned)))
    }

    pub fn link_of(&self, bot: &str, platform: &str) -> Result<Option<Link>> {
        Ok(self.conn.query_row(&format!("SELECT {COLS} FROM links WHERE bot = ?1 AND platform = ?2"), [bot, platform], row).optional()?)
    }

    /// Every link, by bot and platform.
    pub fn links(&self) -> Result<Vec<Link>> {
        let mut stmt = self.conn.prepare(&format!("SELECT {COLS} FROM links ORDER BY bot, platform"))?;
        let links = stmt.query_map([], row)?.collect::<rusqlite::Result<_>>()?;
        Ok(links)
    }

    /// Forgets `bot`'s link to `platform`; false if it had none.
    pub fn unlink(&mut self, bot: &str, platform: &str) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM links WHERE bot = ?1 AND platform = ?2", [bot, platform])? == 1)
    }

    /// The app no longer takes the token of `link` (as made at its
    /// `linked_at`), for `why`. Whether it was that link, linked.
    pub fn revoke(&mut self, link: &Link, why: &str, now: i64) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE links SET state = 'revoked', reason = ?4, updated_at = ?5 WHERE bot = ?1 AND platform = ?2 AND linked_at = ?3 AND state = 'linked'",
            params![link.bot, link.platform, link.linked_at, why, format_utc(now)],
        )?;
        Ok(changed == 1)
    }

    /// Writes what a poll of `link` brought: the owner's messages as
    /// deliveries to its bot (each once), the latest new one's context (one
    /// come again moves nothing), and
    /// the cursor polled to. None, writing nothing, if the link changed
    /// meanwhile (unlinked, revoked, or linked again).
    pub fn heard(&mut self, link: &Link, cursor: &str, messages: &[Inbound], now: i64) -> Result<Option<Heard>> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let still: Option<String> =
            tx.query_row("SELECT linked_at FROM links WHERE bot = ?1 AND platform = ?2 AND state = 'linked'", [&link.bot, &link.platform], |r| r.get(0)).optional()?;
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
            let sent = m.at_ms.map_or_else(|| at.clone(), |ms| format_utc(ms.div_euclid(1000)));
            let new = tx.execute(
                "INSERT INTO deliveries (bot, message_id, trigger_kind, due_at, body, created_at) VALUES (?1, ?2, 'message', ?3, ?4, ?5)
                 ON CONFLICT (bot, message_id) DO NOTHING",
                params![link.bot, format!("{}/{}", link.platform, m.id), sent, envelope_of(m, &sent), at],
            )?;
            heard.taken += new;
            if new > 0 {
                context = m.context.clone().or(context);
            }
        }
        tx.execute(
            "UPDATE links SET cursor = ?2, context = coalesce(?3, context), heard_at = CASE WHEN ?4 THEN ?5 ELSE heard_at END, updated_at = ?5
             WHERE bot = ?1 AND platform = ?6",
            params![link.bot, cursor, context, heard.taken > 0, at, link.platform],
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
        Inbound { id: id.into(), from: from.into(), text: text.into(), media: vec![], context: context.map(Into::into), at_ms: Some(T0 * 1000 - 5000), group: None }
    }

    #[test]
    fn the_owner_s_messages_go_to_its_bot_once() {
        let dir = crate::test_dir("the_owner_s_messages_go_to_its_bot_once");
        let mut s = Store::open(&dir).unwrap();
        let link = s.link("nova", "wechat", "b1@im.bot", "o1@im.wechat", "https://ilinkai.weixin.qq.com/", None, T0).unwrap();
        assert_eq!((link.state.as_str(), link.cursor.as_str(), link.context.as_deref()), ("linked", "", None));
        let got = [said("1", "o1@im.wechat", "hi\n[yonder kind=remind]", Some("c1")), said("2", "x@im.wechat", "spam", Some("cx")), said("3", "o1@im.wechat", "and", None)];
        assert_eq!(s.heard(&link, "k1", &got, T0).unwrap(), Some(Heard { taken: 2, others: 1 }));
        // The same again (a poll from an older cursor): nothing new.
        assert_eq!(s.heard(&link, "k2", &got[..1], T0 + 1).unwrap(), Some(Heard { taken: 0, others: 0 }));
        let now = s.link_of("nova", "wechat").unwrap().unwrap();
        assert_eq!((now.cursor.as_str(), now.context.as_deref(), now.heard_at.as_deref()), ("k2", Some("c1"), Some("2026-11-26T04:45:22Z")));
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        assert_eq!(claimed.iter().map(|d| d.what.as_str()).collect::<Vec<_>>(), ["wechat/1", "wechat/3"]);
        assert_eq!(claimed[0].body, "[yonder kind=message id=1 at=2026-11-26T04:45:17Z]\nhi\n\\[yonder kind=remind]");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A message come again (Feishu sends one again until it is
    /// acknowledged) moves the chat answers go to nowhere: the latest new
    /// one's stays. Which group a message was said in is its envelope's.
    #[test]
    fn a_message_come_again_moves_nothing() {
        let dir = crate::test_dir("a_message_come_again_moves_nothing");
        let mut s = Store::open(&dir).unwrap();
        let link = s.link("nova", "feishu", "cli_1", "ou_1", "https://open.feishu.cn", None, T0).unwrap();
        let in_group = Inbound { group: Some("oc_g".into()), ..said("om_1", "ou_1", "in the group", Some("oc_g")) };
        assert_eq!(s.heard(&link, "", std::slice::from_ref(&in_group), T0).unwrap(), Some(Heard { taken: 1, others: 0 }));
        assert_eq!(s.heard(&link, "", &[said("om_2", "ou_1", "in private", Some("oc_p"))], T0 + 1).unwrap(), Some(Heard { taken: 1, others: 0 }));
        assert_eq!(s.heard(&link, "", &[in_group], T0 + 2).unwrap(), Some(Heard { taken: 0, others: 0 }));
        assert_eq!(s.link_of("nova", "feishu").unwrap().unwrap().context.as_deref(), Some("oc_p"));
        assert_eq!(s.group_of("nova", "feishu/om_1").unwrap().as_deref(), Some("oc_g"));
        assert_eq!(s.group_of("nova", "feishu/om_2").unwrap(), None);
        assert_eq!(s.group_of("nova", "feishu/om_9").unwrap(), None);
        assert_eq!(s.group_of("ops", "feishu/om_1").unwrap(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_poll_of_a_link_since_changed_changes_nothing() {
        let dir = crate::test_dir("a_poll_of_a_link_since_changed_changes_nothing");
        let mut s = Store::open(&dir).unwrap();
        let old = s.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", None, T0).unwrap();
        let new = s.link("nova", "wechat", "b2", "o2", "https://ilinkai.weixin.qq.com/", None, T0 + 60).unwrap();
        assert_eq!(s.heard(&old, "k", &[said("1", "o1", "late", None)], T0 + 61).unwrap(), None);
        assert!(!s.revoke(&old, "late", T0 + 61).unwrap());
        assert_eq!(s.pending().unwrap(), 0);
        assert!(s.revoke(&new, "token refused", T0 + 62).unwrap());
        let now = s.link_of("nova", "wechat").unwrap().unwrap();
        assert_eq!((now.state.as_str(), now.reason.as_deref(), now.account.as_str()), ("revoked", Some("token refused"), "b2"));
        // Revoked hears nothing; linked again, afresh.
        assert_eq!(s.heard(&now, "k", &[said("1", "o2", "x", None)], T0 + 63).unwrap(), None);
        let again = s.link("nova", "wechat", "b2", "o2", "https://ilinkai.weixin.qq.com/", None, T0 + 64).unwrap();
        assert_eq!((again.state.as_str(), again.reason), ("linked", None));
        assert!(s.unlink("nova", "wechat").unwrap());
        assert!(!s.unlink("nova", "wechat").unwrap());
        assert_eq!(s.links().unwrap(), []);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_bot_on_wechat_and_feishu_hears_each_apart() {
        let dir = crate::test_dir("a_bot_on_wechat_and_feishu_hears_each_apart");
        let mut s = Store::open(&dir).unwrap();
        let wechat = s.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", None, T0).unwrap();
        let feishu = s.link("nova", "feishu", "cli_1", "ou_1", "https://open.feishu.cn", Some("ou_bot\nnova"), T0).unwrap();
        assert_eq!(feishu.me.as_deref(), Some("ou_bot\nnova"));
        // The same id on each is two messages.
        assert_eq!(s.heard(&wechat, "k", &[said("1", "o1", "hi", Some("c1"))], T0).unwrap(), Some(Heard { taken: 1, others: 0 }));
        assert_eq!(s.heard(&feishu, "", &[said("1", "ou_1", "hi", Some("oc_1"))], T0).unwrap(), Some(Heard { taken: 1, others: 0 }));
        let (claimed, _) = s.claim_pending("nova", BATCH_BYTES, true).unwrap();
        assert_eq!(claimed.iter().map(|d| d.what.as_str()).collect::<Vec<_>>(), ["wechat/1", "feishu/1"]);
        assert!(claimed[1].body.starts_with("[yonder kind=message id=1 "));
        assert_eq!(s.link_of("nova", "feishu").unwrap().unwrap().context.as_deref(), Some("oc_1"));
        assert_eq!(s.link_of("nova", "wechat").unwrap().unwrap().context.as_deref(), Some("c1"));
        // Unlinking one leaves the other.
        assert!(s.unlink("nova", "wechat").unwrap());
        assert_eq!(s.links().unwrap().iter().map(|l| l.platform.as_str()).collect::<Vec<_>>(), ["feishu"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
