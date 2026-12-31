//! What the `yonder` programs share: Yonder's home directory (`home`), bot
//! and worker definitions (`bot`) and the form of their memory
//! (`memory`), what a bot's terminal runs and the hc
//! template that starts it (`exec`), the one terminal a bot runs in
//! (`seat`) and a kept agy bot's conversation (`agy`), with values from the
//! keychain (`keychain`), the ledger (`store`, `firing` for what
//! yonderd does to it, and `flight` for the state machines of what is
//! sent out, `matters` for what came of reminders and what bots ask the
//! owner, `waits` for what they wait for, `jobs` for what the owner hands over, `shifts` for the reminders workers
//! do, `edit` for what the owner changes by hand), times and repeat rules (`when`), running a
//! command to its end or its deadline (`check_exec`), hc (`hc`),
//! yonderd's rounds (`daemon`) and its launchd plist (`service`), masking secrets (`redact`), the config file
//! (`config`), what a screen looks at told as it changes (`follow`) and personal WeChat (`wechat`, and `links` for what the
//! ledger keeps of it).

pub mod agy;
pub mod bot;
pub mod check_exec;
pub mod commands;
pub mod config;
pub mod daemon;
pub mod edit;
pub mod exec;
pub mod feed;
pub mod firing;
pub mod flight;
pub mod follow;
pub mod hc;
pub mod history;
pub mod home;
pub mod inbox;
pub mod jobs;
pub mod keychain;
mod kind;
pub mod links;
pub mod listen;
pub mod matters;
pub mod memory;
pub mod models;
pub mod redact;
pub mod replies;
pub mod seat;
pub mod service;
pub mod shifts;
pub mod store;
pub mod waits;
pub mod web;
pub mod wechat;
pub mod when;

pub use store::{NewReminder, Store, StoreError};

/// A fresh, empty directory for one test.
#[cfg(test)]
fn test_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("yonder-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
