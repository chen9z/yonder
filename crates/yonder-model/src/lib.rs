//! The ledger's records as every Yonder program sees them: reminders
//! and bot definitions, and the words their states are stored and shown
//! as. Times are UTC, `YYYY-MM-DDTHH:MM:SSZ`, so they sort as text.

use serde::{Deserialize, Serialize};

pub mod envelope;

/// An enum stored as a snake_case word: `as_str` gives it, `parse` takes it back.
macro_rules! words {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $v:ident = $s:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vm])* $v),+ }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$v),+];

            pub fn as_str(self) -> &'static str {
                match self { $($name::$v => $s),+ }
            }

            pub fn parse(s: &str) -> Option<$name> {
                match s { $($s => Some($name::$v),)+ _ => None }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.pad(self.as_str())
            }
        }
    };
}

words! {
    /// `fired`: a one-off reminder that went off, or a `check_once` one
    /// whose output changed. `expired`: a check past its `check_until`.
    ReminderState { Active = "active", Fired = "fired", Cancelled = "cancelled", Expired = "expired" }
}

/// A bot as its `bot.toml` defines it, in `<home>/bots/<name>/`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BotDef {
    /// The same as its directory's name: `^[a-z][a-z0-9-]{0,31}$`.
    pub name: String,
    /// What it does, in one line.
    pub description: String,
    /// Where it works; without one, where its terminal starts.
    pub cwd: Option<String>,
    /// The program it runs in: `codex`, `pi`, `claude` or another.
    pub harness: String,
    pub model: Option<String>,
    pub args: Vec<String>,
    /// Names of the environment variables it gets; their values are never here.
    pub env: Vec<String>,
    /// Environment variables it gets that are not secrets, with their values.
    #[serde(default)]
    pub vars: std::collections::BTreeMap<String, String>,
    /// Started again by yonderd whenever it has no live terminal.
    #[serde(default)]
    pub keep: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reminder {
    /// `R-0001`.
    pub id: String,
    pub content: String,
    pub state: ReminderState,
    pub next_fire_at: String,
    /// None: once. Else `5m`, `2h`, `1d`, `daily@09:00` or `weekly:1@09:00`.
    pub every: Option<String>,
    /// Not before this, even if `next_fire_at` has passed.
    pub snooze_until: Option<String>,
    /// A shell command; the reminder is about its output changing.
    pub check_cmd: Option<String>,
    /// SHA-256 hex of the command's trimmed output, never the output.
    pub check_hash: Option<String>,
    /// Ends after the first change.
    pub check_once: bool,
    /// The check stops after this; None: never.
    pub check_until: Option<String>,
    pub last_checked_at: Option<String>,
    /// Failures in a row; the third is told once.
    pub check_failures: u32,
    /// Why the last check failed: `exit:N`, `timeout` and so on.
    pub check_error: Option<String>,
    pub last_fired_at: Option<String>,
    /// The bot it is delivered to: who set it, or `--to`. None only for
    /// one older than ledger version 8, which is told on this computer
    /// and delivered to nobody.
    #[serde(default)]
    pub bot: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Its file in `reminders/` of Yonder's home (`R-0006.md`), saying how
    /// to do it: read at each firing and delivered with it. None: none.
    #[serde(default)]
    pub how: Option<String>,
}

impl Reminder {
    /// When it goes off: `next_fire_at`, or the end of its snooze if later.
    pub fn due_at(&self) -> &str {
        match &self.snooze_until {
            Some(s) if s.as_str() > self.next_fire_at.as_str() => s,
            _ => &self.next_fire_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_round_trip() {
        for s in ReminderState::ALL {
            assert_eq!(ReminderState::parse(s.as_str()), Some(*s));
            let json = serde_json::to_string(s).unwrap();
            assert_eq!(json, format!("\"{s}\""));
        }
        assert_eq!(ReminderState::parse("closed"), None);
    }

    #[test]
    fn snooze_moves_due_at() {
        let mut r = Reminder {
            id: "R-0001".into(),
            content: "check gpu-box".into(),
            state: ReminderState::Active,
            next_fire_at: "2026-01-02T09:00:00Z".into(),
            every: None,
            snooze_until: None,
            check_cmd: None,
            check_hash: None,
            check_once: false,
            check_until: None,
            last_checked_at: None,
            check_failures: 0,
            check_error: None,
            last_fired_at: None,
            bot: Some("nova".into()),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            how: None,
        };
        assert_eq!(r.due_at(), "2026-01-02T09:00:00Z");
        r.snooze_until = Some("2026-01-02T10:00:00Z".into());
        assert_eq!(r.due_at(), "2026-01-02T10:00:00Z");
        r.snooze_until = Some("2026-01-02T08:00:00Z".into());
        assert_eq!(r.due_at(), "2026-01-02T09:00:00Z");
    }
}
