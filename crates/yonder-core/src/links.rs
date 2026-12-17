//! What the ledger keeps of bots linked to a chat app (I1: personal
//! WeChat): the `links` table, a link per bot and app, and the
//! owner's messages written as deliveries to the bot's terminal. A link
//! is `linked` until the app stops taking its token (`revoked`) or it is
//! unlinked (gone); linking again starts it afresh. What a poll brings
//! is written with the cursor it moved to, in one transaction, and a
//! message once (`(bot, message_id)`, the id `<platform>/<its id>`), so
//! none is lost or delivered twice. A poll of a link since unlinked or
//! linked again (another `linked_at`) changes nothing.
//!
//! What the app would not take until the owner writes again is `held`
//! (ADR 0044): once they do, each in turn `sending`, then `sent` or
//! `failed`, or `held` again, what did not go of it, if refused again;
//! `expired` after `HELD_LIMIT`, and not taken past it. One `sending`
//! when its listener stopped is `failed`: it may have gone.

use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};
use yonder_model::envelope;

use crate::flight::{Edge, HELD, Kind};
use crate::redact::redact;
use crate::store::{Result, Store};
use crate::wechat::Inbound;
use crate::when::format_utc;

const TAKE: Edge = HELD.edge("held", "sending", Kind::Take);
const EXPIRED: Edge = HELD.edge("held", "expired", Kind::Timeout);
const SENT: Edge = HELD.edge("sending", "sent", Kind::Went);
const REFUSED: Edge = HELD.edge("sending", "held", Kind::Refused);
const FAILED: Edge = HELD.edge("sending", "failed", Kind::Unsure);
const CUT_OFF: Edge = HELD.edge("sending", "failed", Kind::Restart);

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

const COLS: &str = "bot, platform, account, owner, base_url, cursor, context, state, reason, linked_at, heard_at";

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

/// What a message from the owner is in the bot's terminal: its id (how
/// its answer is found, `replies`) and when it was said; which app it
/// came by is the ledger's, not the bot's to know. A command (`/new`,
/// `commands::parse`) is `kind=command`, done by the daemon instead
/// (`firing::COMMAND`).
pub fn envelope_of(m: &Inbound, at: &str) -> String {
    let kind = if crate::commands::parse(&m.text).is_some() { "command" } else { "message" };
    let header = envelope::header(&[("kind", kind), ("id", &m.id), ("at", at)]);
    format!("{header}\n{}", envelope::escape(&m.text))
}

impl Store {
    /// Links `bot` to `platform` afresh, over any link it had there.
    pub fn link(&mut self, bot: &str, platform: &str, account: &str, owner: &str, base_url: &str, now: i64) -> Result<Link> {
        let at = format_utc(now);
        self.conn.execute(
            "INSERT INTO links (bot, platform, account, owner, base_url, state, linked_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, 'linked', ?6, ?6)
             ON CONFLICT (bot, platform) DO UPDATE SET account = ?3, owner = ?4, base_url = ?5, cursor = '', context = NULL,
                 state = 'linked', reason = NULL, linked_at = ?6, heard_at = NULL, updated_at = ?6",
            params![bot, platform, account, owner, base_url, at],
        )?;
        Ok(self.link_of(bot, platform)?.expect("just written"))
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

    /// Holds `text` for `bot`'s owner on `platform`, which would not take
    /// it until they write again: `held`.
    pub fn hold(&mut self, bot: &str, platform: &str, text: &str, now: i64) -> Result<i64> {
        let at = format_utc(now);
        self.conn.execute(
            "INSERT INTO held (bot, platform, text, state, held_at, updated_at) VALUES (?1, ?2, ?3, ?5, ?4, ?4)",
            params![bot, platform, redact(text), at, HELD.start],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// The newest message held for `bot`'s owner on `platform` (0: none):
    /// as far as one release goes.
    pub fn held_last(&self, bot: &str, platform: &str) -> Result<i64> {
        Ok(self.conn.query_row("SELECT coalesce(max(id), 0) FROM held WHERE bot = ?1 AND platform = ?2 AND state = ?3", [bot, platform, TAKE.from], |r| r.get(0))?)
    }

    /// The oldest message held for the owner of `link`, still linked, after
    /// id `after` up to `last`, now `sending`: they wrote again. None held
    /// longer than `HELD_LIMIT` is taken, expired yet or not.
    pub fn take_held(&mut self, link: &Link, after: i64, last: i64, now: i64) -> Result<Option<Held>> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let held = tx
            .query_row(
                "SELECT h.id, h.text, CAST(strftime('%s', h.held_at) AS INTEGER) FROM held h JOIN links l ON l.bot = h.bot AND l.platform = h.platform
                 WHERE h.bot = ?1 AND h.platform = ?2 AND h.state = ?7 AND h.id > ?3 AND h.id <= ?4 AND h.held_at >= ?5
                     AND l.state = 'linked' AND l.linked_at = ?6
                 ORDER BY h.id LIMIT 1",
                params![link.bot, link.platform, after, last, held_since(now), link.linked_at, TAKE.from],
                |r| Ok(Held { id: r.get(0)?, text: r.get(1)?, held_at: r.get(2)? }),
            )
            .optional()?;
        if let Some(h) = &held {
            tx.execute("UPDATE held SET state = ?4, updated_at = ?2 WHERE id = ?1 AND state = ?3", params![h.id, format_utc(now), TAKE.from, TAKE.to])?;
        }
        tx.commit()?;
        Ok(held)
    }

    /// Held message `id`, being sent, `sent`, or `failed` with `error`.
    /// Whether it was being sent.
    pub fn settle_held(&mut self, id: i64, error: Option<&str>, now: i64) -> Result<bool> {
        let edge = if error.is_none() { SENT } else { FAILED };
        let n = self.conn.execute(
            "UPDATE held SET state = ?5, error = ?2, updated_at = ?3 WHERE id = ?1 AND state = ?4",
            params![id, error, format_utc(now), edge.from, edge.to],
        )?;
        Ok(n == 1)
    }

    /// Held message `id`, being sent, refused again: `held` from now, only
    /// `rest`, what did not go. Whether it was being sent.
    pub fn held_again(&mut self, id: i64, rest: &str, now: i64) -> Result<bool> {
        let at = format_utc(now);
        let n = self.conn.execute(
            "UPDATE held SET state = ?5, text = ?2, held_at = ?3, updated_at = ?3 WHERE id = ?1 AND state = ?4",
            params![id, redact(rest), at, REFUSED.from, REFUSED.to],
        )?;
        Ok(n == 1)
    }

    /// `bot`'s held messages being sent when its listener stopped: `failed`,
    /// for they may have gone. How many.
    pub fn held_cut_off(&mut self, bot: &str, now: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE held SET state = ?4, error = 'cut off while it was sent; it may have arrived', updated_at = ?2 WHERE bot = ?1 AND state = ?3",
            params![bot, format_utc(now), CUT_OFF.from, CUT_OFF.to],
        )?)
    }

    /// Held messages held longer than `HELD_LIMIT`: `expired`. Their bots,
    /// one for each.
    pub fn expire_held(&mut self, now: i64) -> Result<Vec<String>> {
        let before = held_since(now);
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let bots: Vec<String> = {
            let mut stmt = tx.prepare("SELECT bot FROM held WHERE state = ?2 AND held_at < ?1 ORDER BY id")?;
            stmt.query_map([&before, EXPIRED.from], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        tx.execute("UPDATE held SET state = ?4, updated_at = ?2 WHERE state = ?3 AND held_at < ?1", params![before, format_utc(now), EXPIRED.from, EXPIRED.to])?;
        tx.commit()?;
        Ok(bots)
    }
}

/// A message held for the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub id: i64,
    pub text: String,
    /// When it was refused, in seconds since 1970.
    pub held_at: i64,
}

/// How long a message is held for the owner to write again: past it,
/// `expired`. By then a day's news has a newer one.
pub const HELD_LIMIT: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// The oldest `held_at` still within `HELD_LIMIT` at `now`.
fn held_since(now: i64) -> String {
    format_utc(now - HELD_LIMIT.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firing::BATCH_BYTES;

    const T0: i64 = 1_795_668_322; // 2026-11-26T04:45:22Z

    fn said(id: &str, from: &str, text: &str, context: Option<&str>) -> Inbound {
        Inbound { id: id.into(), from: from.into(), text: text.into(), media: vec![], context: context.map(Into::into), at_ms: Some(T0 * 1000 - 5000) }
    }

    #[test]
    fn the_owner_s_messages_go_to_its_bot_once() {
        let dir = crate::test_dir("the_owner_s_messages_go_to_its_bot_once");
        let mut s = Store::open(&dir).unwrap();
        let link = s.link("nova", "wechat", "b1@im.bot", "o1@im.wechat", "https://ilinkai.weixin.qq.com/", T0).unwrap();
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

    #[test]
    fn a_poll_of_a_link_since_changed_changes_nothing() {
        let dir = crate::test_dir("a_poll_of_a_link_since_changed_changes_nothing");
        let mut s = Store::open(&dir).unwrap();
        let old = s.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let new = s.link("nova", "wechat", "b2", "o2", "https://ilinkai.weixin.qq.com/", T0 + 60).unwrap();
        assert_eq!(s.heard(&old, "k", &[said("1", "o1", "late", None)], T0 + 61).unwrap(), None);
        assert!(!s.revoke(&old, "late", T0 + 61).unwrap());
        assert_eq!(s.pending().unwrap(), 0);
        assert!(s.revoke(&new, "token refused", T0 + 62).unwrap());
        let now = s.link_of("nova", "wechat").unwrap().unwrap();
        assert_eq!((now.state.as_str(), now.reason.as_deref(), now.account.as_str()), ("revoked", Some("token refused"), "b2"));
        // Revoked hears nothing; linked again, afresh.
        assert_eq!(s.heard(&now, "k", &[said("1", "o2", "x", None)], T0 + 63).unwrap(), None);
        let again = s.link("nova", "wechat", "b2", "o2", "https://ilinkai.weixin.qq.com/", T0 + 64).unwrap();
        assert_eq!((again.state.as_str(), again.reason), ("linked", None));
        assert!(s.unlink("nova", "wechat").unwrap());
        assert!(!s.unlink("nova", "wechat").unwrap());
        assert_eq!(s.links().unwrap(), []);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn held(s: &Store, id: i64) -> (String, String, String) {
        s.conn.query_row("SELECT state, text, held_at FROM held WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
    }

    /// Held: taken one by one once the owner writes, then sent, failed or
    /// held again, only what did not go, from then; past a day, expired.
    #[test]
    fn what_is_held_goes_once_or_expires() {
        let dir = crate::test_dir("what_is_held_goes_once_or_expires");
        let mut s = Store::open(&dir).unwrap();
        let link = s.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let a = s.hold("nova", "wechat", "morning news, sk-1234567890abcdefghijklmno", T0).unwrap();
        let b = s.hold("nova", "wechat", "first part\nsecond part", T0 + 1).unwrap();
        s.hold("ops", "wechat", "not nova's", T0).unwrap();
        let last = s.held_last("nova", "wechat").unwrap();
        assert_eq!(last, b);
        let taken = s.take_held(&link, 0, last, T0 + 60).unwrap().unwrap();
        assert_eq!((taken.id, taken.text.as_str(), taken.held_at), (a, "morning news, [REDACTED]", T0));
        assert_eq!(held(&s, b).0, "held");
        assert!(s.settle_held(a, None, T0 + 62).unwrap());
        assert!(!s.settle_held(a, Some("late"), T0 + 63).unwrap());
        assert!(!s.held_again(a, "late", T0 + 63).unwrap());
        assert_eq!(held(&s, a).0, "sent");
        // Refused again after its first part went: the rest held, from then,
        // and not taken again by this release.
        assert_eq!(s.take_held(&link, a, last, T0 + 64).unwrap().unwrap().id, b);
        assert!(s.held_again(b, "second part sk-abcdefghijklmnopqrstu", T0 + 65).unwrap());
        assert_eq!(held(&s, b), ("held".into(), "second part [REDACTED]".into(), format_utc(T0 + 65)));
        assert_eq!(s.take_held(&link, b, last, T0 + 66).unwrap(), None);
        assert_eq!(s.take_held(&link, 0, s.held_last("nova", "wechat").unwrap(), T0 + 67).unwrap().unwrap().id, b);
        assert!(s.settle_held(b, Some("WeChat refused (-5)"), T0 + 68).unwrap());
        assert_eq!(held(&s, b).0, "failed");
        assert_eq!(s.held_last("nova", "wechat").unwrap(), 0);
        let day = HELD_LIMIT.as_secs() as i64;
        assert!(s.expire_held(T0 + day).unwrap().is_empty());
        assert_eq!(s.expire_held(T0 + day + 1).unwrap(), ["ops"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A listener stopped while it sent one of several held: that one
    /// failed (it may have gone), the others still held, taken next time.
    #[test]
    fn one_cut_off_while_sent_fails_alone() {
        let dir = crate::test_dir("one_cut_off_while_sent_fails_alone");
        let mut s = Store::open(&dir).unwrap();
        let link = s.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let ids: Vec<i64> = (0..3).map(|n| s.hold("nova", "wechat", &format!("news {n}"), T0 + n).unwrap()).collect();
        let last = s.held_last("nova", "wechat").unwrap();
        assert_eq!(s.take_held(&link, 0, last, T0 + 60).unwrap().unwrap().id, ids[0]);
        assert_eq!(s.held_cut_off("nova", T0 + 61).unwrap(), 1);
        assert_eq!(ids.iter().map(|&id| held(&s, id).0).collect::<Vec<_>>(), ["failed", "held", "held"]);
        let last = s.held_last("nova", "wechat").unwrap();
        let next = s.take_held(&link, 0, last, T0 + 62).unwrap().unwrap();
        assert_eq!(next.id, ids[1]);
        assert!(s.settle_held(next.id, None, T0 + 63).unwrap());
        assert_eq!(s.take_held(&link, next.id, last, T0 + 64).unwrap().unwrap().id, ids[2]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Held a day exactly, it is still taken; a second longer, not, expired
    /// yet or not; nor for a link since revoked or linked again.
    #[test]
    fn what_is_held_is_taken_within_a_day_for_its_link() {
        let dir = crate::test_dir("what_is_held_is_taken_within_a_day_for_its_link");
        let mut s = Store::open(&dir).unwrap();
        let day = HELD_LIMIT.as_secs() as i64;
        let link = s.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0).unwrap();
        let a = s.hold("nova", "wechat", "a day", T0).unwrap();
        assert_eq!(s.take_held(&link, 0, a, T0 + day).unwrap().map(|h| h.id), Some(a));
        let b = s.hold("nova", "wechat", "a day and a second", T0).unwrap();
        assert_eq!(s.take_held(&link, 0, b, T0 + day + 1).unwrap(), None);
        assert_eq!(held(&s, b).0, "held");
        assert_eq!(s.expire_held(T0 + day + 1).unwrap(), ["nova"]);
        assert_eq!(held(&s, b).0, "expired");
        let c = s.hold("nova", "wechat", "for the old link", T0 + 10).unwrap();
        let again = s.link("nova", "wechat", "b1", "o1", "https://ilinkai.weixin.qq.com/", T0 + 20).unwrap();
        assert_eq!(s.take_held(&link, 0, c, T0 + 30).unwrap(), None);
        assert!(s.revoke(&again, "token refused", T0 + 40).unwrap());
        assert_eq!(s.take_held(&again, 0, c, T0 + 50).unwrap(), None);
        assert_eq!(held(&s, c).0, "held");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
