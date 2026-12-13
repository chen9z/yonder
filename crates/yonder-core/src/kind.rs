//! Whether a definition is a bot's or a worker's (`bot` reads both).

use std::path::{Path, PathBuf};

/// What a definition is: a bot (kept up, talked to, in one terminal at a
/// time, its memory its own) or a worker (started for one job, as many at
/// once as asked, its memory only read). The two are alike on disk, in
/// their own folders, and on their terminals, each by its own label.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Bot,
    Worker,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Bot, Kind::Worker];

    /// `bot`, `worker`: as the commands say it.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Bot => "bot",
            Kind::Worker => "worker",
        }
    }

    /// Its definition file: `bot.toml`, `worker.toml`.
    pub fn file(self) -> &'static str {
        match self {
            Kind::Bot => "bot.toml",
            Kind::Worker => "worker.toml",
        }
    }

    /// The key of the label on its terminals: `yonder.bot`, `yonder.worker`.
    pub fn label_key(self) -> &'static str {
        match self {
            Kind::Bot => "yonder.bot",
            Kind::Worker => "yonder.worker",
        }
    }

    /// The label on its terminals: `yonder.bot=<name>`,
    /// `yonder.worker=<name>`.
    pub fn label(self, name: &str) -> String {
        format!("{}={name}", self.label_key())
    }

    /// The variable its harness gets its name in: `YONDER_BOT`, `YONDER_WORKER`.
    pub fn env(self) -> &'static str {
        match self {
            Kind::Bot => "YONDER_BOT",
            Kind::Worker => "YONDER_WORKER",
        }
    }

    pub fn other(self) -> Kind {
        match self {
            Kind::Bot => Kind::Worker,
            Kind::Worker => Kind::Bot,
        }
    }

    /// Where they are defined in `home`: `bots/`, `workers/`.
    pub fn root(self, home: &Path) -> PathBuf {
        match self {
            Kind::Bot => crate::home::bots_dir(home),
            Kind::Worker => crate::home::workers_dir(home),
        }
    }

    /// The files its directory may hold, in the order they are shown.
    pub fn files(self) -> [&'static str; 3] {
        [self.file(), "SOUL.md", "memory/MEMORY.md"]
    }
}
