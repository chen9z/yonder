//! A reminder as Yonder on the computer tells of it (`yonder matters
//! --json`), when it goes off in words, and how Yonder is run there.

use crate::i18n::t;
use herdc_engine::Template;
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Reminder {
    pub id: String,
    pub content: String,
    #[serde(default)]
    pub bot: Option<String>,
    #[serde(default)]
    pub every: Option<String>,
    #[serde(default)]
    pub next_fire_at: Option<String>,
    #[serde(default)]
    pub snooze_until: Option<String>,
}

impl Reminder {
    /// When it goes off next, in ms since 1970: snoozed till, else due.
    pub fn due(&self) -> Option<u64> {
        self.snooze_until.as_deref().or(self.next_fire_at.as_deref()).and_then(ms_of)
    }
}

/// How Yonder is run, as a shell line, as any bot's or worker's template
/// runs it (`exec <yonder> bot exec <name>`, `exec <yonder> worker exec
/// <name>`); None: Yonder isn't on the computer.
pub fn yonder_any(templates: &[Template]) -> Option<String> {
    templates.iter().find_map(|t| {
        let line = t.command.trim().strip_prefix("exec ")?;
        let (line, name) = line.rsplit_once(" exec ")?;
        let line = line.strip_suffix(" bot").or_else(|| line.strip_suffix(" worker"))?.trim();
        (!line.is_empty() && name == t.name).then(|| line.to_owned())
    })
}

/// A UTC time as Yonder writes it (`2026-01-05T09:00:00Z`), in ms.
pub(crate) fn ms_of(at: &str) -> Option<u64> {
    let b = at.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[10] != b'T' || !at.ends_with('Z') {
        return None;
    }
    let n = |r: std::ops::Range<usize>| at.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let secs = days_from_civil(y, m, d) * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?;
    u64::try_from(secs).ok().map(|s| s * 1000)
}

/// Days since 1970-01-01 of a date (Howard Hinnant's).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// How long till it goes off.
pub(crate) fn due_said(r: &Reminder) -> Option<String> {
    r.due().map(|at| in_said(at).unwrap_or_else(|| t!("Due").to_owned()))
}

/// How long till `at` (ms); None under a minute, or past.
pub(crate) fn in_said(at: u64) -> Option<String> {
    till(at, crate::chat::now_ms()).map(|secs| t!("in {}", span(&herdc_engine::tools::worktree::ago(secs))))
}

/// How often it goes off, in words: not at what time, which `every` says
/// in the computer's zone.
pub(crate) fn often(every: &str) -> String {
    match every {
        e if e.starts_with("daily@") => t!("Every day").to_owned(),
        e if e.starts_with("weekly:") => t!("Every week").to_owned(),
        e => t!("Every {}", span(e)),
    }
}

/// `1h30m` in words; what isn't one, as it is.
fn span(short: &str) -> String {
    let mut out = String::new();
    let mut rest = short;
    while let Some(at) = rest.find(|c: char| !c.is_ascii_digit()).filter(|at| *at > 0) {
        let (n, unit) = rest.split_at(at);
        let end = unit.find(|c: char| c.is_ascii_digit()).unwrap_or(unit.len());
        out += &match &unit[..end] {
            "m" => t!("{}m", n),
            "h" => t!("{}h", n),
            "d" => t!("{}d", n),
            _ => return short.to_owned(),
        };
        rest = &unit[end..];
    }
    if rest.is_empty() { out } else { short.to_owned() }
}

/// Seconds from `now` till `at` (ms); None under a minute, or past.
fn till(at: u64, now: u64) -> Option<i64> {
    at.checked_sub(now).filter(|ms| *ms >= 60_000).map(|ms| (ms / 1000) as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yonder_is_run_as_a_template_runs_it() {
        let t = |name: &str, command: &str| Template { name: name.into(), description: String::new(), command: command.into() };
        let templates = [
            t("ops", "exec '/tmp/example/bin/yonder' bot exec ops"),
            t("nova", "exec env YONDER_HOME='/tmp/it'\\''s' '/tmp/example/bin/yonder' bot exec nova"),
            t("trainer", "python train.py"),
        ];
        assert_eq!(yonder_any(&templates).as_deref(), Some("'/tmp/example/bin/yonder'"));
        assert_eq!(yonder_any(&[t("scout", "exec '/tmp/example/bin/yonder' worker exec scout")]).as_deref(), Some("'/tmp/example/bin/yonder'"));
        assert_eq!(yonder_any(&[t("pi", "pi")]), None);
    }

    #[test]
    fn times_are_read_as_yonder_writes_them() {
        assert_eq!(ms_of("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(ms_of("2026-01-05T09:00:00Z"), Some(1_767_603_600_000));
        assert_eq!(ms_of("2024-02-29T12:00:00Z"), Some(1_709_208_000_000));
        assert_eq!(ms_of("2026-01-05 09:00"), None);
    }

    #[test]
    fn when_is_how_long_till() {
        assert_eq!(till(9 * 3_600_000, 0), Some(9 * 3600));
        assert_eq!(till(59_000, 0), None);
        assert_eq!(till(0, 30_000), None);
    }
}
