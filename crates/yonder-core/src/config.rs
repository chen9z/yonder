//! `config.toml` in Yonder's home (`~/.yonder`): where hc is, how often
//! the daemon goes round, its launchd label, whether it notifies on this
//! computer, where the web page listens. A missing file, or a missing section or key, means the
//! default; sections and keys it does not know (some left from before
//! S1) are ignored.

use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub notify: Notify,
    pub hc: Hc,
    pub daemon: Daemon,
    pub service: Service,
    pub web: Web,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Web {
    /// Where the daemon serves the web page (`100.x.y.z:4200`, on the
    /// tailnet: `web::listen`); empty: nowhere.
    pub listen: String,
    /// The bot at the top of every list of bots, and talked to first, on
    /// every device (ADR 0074); empty: none; None: never chosen here.
    pub lead: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Notify {
    /// A notification on this computer too (macOS only).
    pub local: bool,
}

impl Default for Notify {
    fn default() -> Notify {
        Notify { local: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Hc {
    /// The hc program; empty: `hc` from PATH. `YONDER_HC` wins over both.
    pub bin: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Daemon {
    /// Seconds between yonderd's rounds.
    pub tick_secs: u64,
}

impl Default for Daemon {
    fn default() -> Daemon {
        Daemon { tick_secs: 15 }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
pub struct Service {
    /// The launchd label yonderd runs under.
    pub label: String,
}

impl Default for Service {
    fn default() -> Service {
        Service { label: "dev.yonder.daemon".into() }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading {0}: {1}")]
    Read(PathBuf, std::io::Error),
    #[error("parsing {0}: {1}")]
    Parse(PathBuf, toml::de::Error),
    #[error("{0}: {1}")]
    Invalid(PathBuf, &'static str),
}

impl Config {
    /// `config.toml` in Yonder's home, if there is a home.
    pub fn default_path() -> Option<PathBuf> {
        crate::home::dir().ok().map(|home| crate::home::config_path(&home))
    }

    /// The config at `default_path`, or the defaults.
    pub fn load_default() -> Result<Config, ConfigError> {
        Config::default_path().map_or(Ok(Config::default()), |p| Config::load(&p))
    }

    /// The config at `path`, or the defaults if there is no file there.
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(ConfigError::Read(path.into(), e)),
        };
        let config: Config =
            toml::from_str(&text).map_err(|e| ConfigError::Parse(path.into(), e))?;
        if !(1..=3600).contains(&config.daemon.tick_secs) {
            return Err(ConfigError::Invalid(path.into(), "daemon.tick_secs must be 1 to 3600"));
        }
        Ok(config)
    }
}

/// `text` (a config) with `bot` as `[web] lead`; the rest as written.
pub fn with_lead(text: &str, bot: &str) -> String {
    let is = |line: &str, key: &str| line.trim_start().strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with('='));
    let said = format!("lead = {}", serde_json::Value::from(bot));
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    match lines.iter().position(|l| l.split('#').next().unwrap_or_default().trim() == "[web]") {
        Some(web) => {
            let end = lines[web + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |n| web + 1 + n);
            match (web + 1..end).find(|i| is(&lines[*i], "lead")) {
                Some(at) => lines[at] = said,
                None => lines.insert(web + 1, said),
            }
        }
        None => lines.extend(["[web]".into(), said]),
    }
    lines.join("\n") + "\n"
}

/// `path` with a leading `~/` put in `home`.
pub fn expand_home(path: &str, home: &Path) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if path == "~" => home.into(),
        None => path.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../config.example.toml");

    fn write_temp(name: &str, text: &str) -> PathBuf {
        let dir = crate::test_dir(name);
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn parses_example_config() {
        let path = write_temp("parses_example_config", EXAMPLE);
        let c = Config::load(&path).unwrap();
        assert_eq!(c.hc.bin, "/tmp/example/bin/hc");
        assert_eq!(c.daemon.tick_secs, 30);
        assert!(!c.notify.local);
        assert_eq!(c.service.label, "dev.yonder.daemon");
        assert_eq!((c.web.listen.as_str(), c.web.lead.as_deref()), ("127.0.0.1:4200", Some("nova")));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_lead_is_changed_and_the_rest_stays() {
        let lead = |text: &str| toml::from_str::<Config>(text).unwrap().web.lead;
        let now = with_lead(EXAMPLE, "ops");
        assert_eq!(lead(&now).as_deref(), Some("ops"));
        assert_eq!(now.lines().filter(|l| !EXAMPLE.contains(*l)).collect::<Vec<_>>(), ["lead = \"ops\""]);
        assert_eq!(lead(&with_lead(&now, "")).as_deref(), Some(""), "none, and chosen so");
        for text in ["", "[web]\nlisten = \"x\"\n[hc]\nbin = \"lead\"\n", "[hc]\nlead = 1\n", "[web] # the page\n"] {
            assert_eq!(lead(text), None);
            assert_eq!(lead(&with_lead(text, "nova")).as_deref(), Some("nova"), "{text}");
        }
    }

    #[test]
    fn missing_config_uses_defaults() {
        let dir = crate::test_dir("missing_config_uses_defaults");
        let c = Config::load(&dir.join("config.toml")).unwrap();
        assert_eq!(c, Config::default());
        assert!(c.hc.bin.is_empty());
        assert_eq!(c.daemon.tick_secs, 15);
        assert!(c.notify.local);
        assert_eq!(c.service.label, "dev.yonder.daemon");
        // So does an empty file.
        let path = write_temp("missing_config_uses_defaults_empty", "");
        assert_eq!(Config::load(&path).unwrap(), Config::default());
        // Sections and keys from before: ignored, the rest still read.
        let old = "[lead]\nlabel = \"yonder.role=lead\"\n[bot]\nstart_timeout_secs = 0\n[state_file]\nenabled = true\n\
                   [[workers]]\nname = \"ops\"\n[[workers]]\nname = \"ops\"\n[notify]\nlocal = false\n[notify.ntfy]\nenabled = true\n\
                   [backup]\nlocal_keep_days = 14\n[privacy]\ndefault_redacted = true\n[daemon]\ntick_secs = 20\n";
        let path2 = write_temp("missing_config_uses_defaults_part", old);
        let c = Config::load(&path2).unwrap();
        assert_eq!((c.notify.local, c.daemon.tick_secs), (false, 20));
        for p in [&dir, &path, &path2] {
            let _ = std::fs::remove_dir_all(if p.is_dir() { p } else { p.parent().unwrap() });
        }
    }

    #[test]
    fn rejects_bad_config() {
        let path = write_temp("rejects_bad_config", "[daemon]\ntick_secs = \"x\"\n");
        assert!(matches!(Config::load(&path), Err(ConfigError::Parse(..))));
        std::fs::write(&path, "[daemon]\ntick_secs = 0\n").unwrap();
        assert!(matches!(Config::load(&path), Err(ConfigError::Invalid(..))));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn expands_home() {
        let home = Path::new("/tmp/example");
        assert_eq!(expand_home("~/bots/ops", home), Path::new("/tmp/example/bots/ops"));
        assert_eq!(expand_home("~", home), home);
        assert_eq!(expand_home("/srv/x", home), Path::new("/srv/x"));
    }
}
