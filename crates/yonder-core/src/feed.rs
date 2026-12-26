//! `yonder feed`: an agent's session told as its conversation, here on
//! the computer, for a screen (the phone, the web page) to show
//! (`herdc_transcript::feed`). The session file is on this computer's
//! disk, or on another machine and read through hc (`hc exec` finds it,
//! `hc file read` reads it); nothing is installed there.

use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use herdc_transcript::feed::{Asked, Out, Source};

use crate::check_exec::capture;
use crate::hc::HcBots;

const FIND_TIMEOUT: Duration = Duration::from_secs(15);

/// Read here, or through hc on the machine of `machine/t7`.
pub fn answer(hc: &HcBots, stop: &AtomicBool, asked: &Asked) -> Vec<Out> {
    match asked.terminal.split_once('/') {
        Some((on, _)) => herdc_transcript::feed::answer(&mut There { hc, on: on.to_owned() }, asked),
        None => herdc_transcript::feed::answer(&mut Here { hc, stop, read: None }, asked),
    }
}

/// What `sh -c <script> sh <args>` printed where `terminal` is.
pub fn sh(hc: &HcBots, stop: &AtomicBool, terminal: &str, script: &str, args: &[String]) -> Result<String, String> {
    match terminal.split_once('/') {
        Some((on, _)) => There { hc, on: on.to_owned() }.sh(script, args),
        None => Here { hc, stop, read: None }.sh(script, args),
    }
}

struct Here<'a> {
    hc: &'a HcBots,
    stop: &'a AtomicBool,
    /// The file as last read: counted, then read from, once.
    read: Option<(String, Vec<u8>)>,
}

impl Here<'_> {
    fn bytes(&mut self, path: &str) -> Result<&[u8], String> {
        if self.read.as_ref().is_none_or(|(p, _)| p != path) {
            self.read = Some((path.to_owned(), std::fs::read(path).map_err(|e| format!("{path}: {e}"))?));
        }
        Ok(self.read.as_ref().map(|(_, b)| b.as_slice()).unwrap_or_default())
    }
}

impl Source for Here<'_> {
    fn sh(&mut self, script: &str, args: &[String]) -> Result<String, String> {
        let mut command = Command::new("sh");
        command.args(["-c", script, "sh"]).args(args);
        let (status, out) = capture(command, FIND_TIMEOUT, 1 << 16, self.stop, false).map_err(|e| format!("finding the session: {e}"))?;
        if !status.success() {
            return Err(format!("finding the session: {status}"));
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    fn reported(&mut self, terminal: &str, pid: u32) -> Result<Option<Vec<Vec<String>>>, String> {
        self.hc.reported(terminal, pid).map_err(|e| e.to_string())
    }

    fn lines(&mut self, path: &str) -> Result<usize, String> {
        self.bytes(path).map(count)
    }

    fn read(&mut self, path: &str, offset: usize) -> Result<(String, usize), String> {
        let text = String::from_utf8_lossy(self.bytes(path)?);
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        Ok((lines.get(offset.saturating_sub(1)..).unwrap_or_default().concat(), lines.len()))
    }
}

/// Lines as hc counts them: the last one even without its newline.
fn count(bytes: &[u8]) -> usize {
    let newlines = bytes.iter().filter(|b| **b == b'\n').count();
    newlines + usize::from(bytes.last().is_some_and(|b| *b != b'\n'))
}

struct There<'a> {
    hc: &'a HcBots,
    on: String,
}

impl Source for There<'_> {
    fn sh(&mut self, script: &str, args: &[String]) -> Result<String, String> {
        let mut argv = vec!["sh", "-c", script, "sh"];
        argv.extend(args.iter().map(String::as_str));
        self.hc.exec(Some(&self.on), &argv).map_err(|e| e.to_string())
    }

    fn reported(&mut self, terminal: &str, pid: u32) -> Result<Option<Vec<Vec<String>>>, String> {
        self.hc.reported(terminal, pid).map_err(|e| e.to_string())
    }

    fn lines(&mut self, path: &str) -> Result<usize, String> {
        self.hc.file_read(&self.on, path, 1, Some(0)).map(|(_, lines)| lines).map_err(|e| e.to_string())
    }

    fn read(&mut self, path: &str, offset: usize) -> Result<(String, usize), String> {
        self.hc.file_read(&self.on, path, offset, None).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_counted_as_hc_counts_them() {
        assert_eq!(count(b""), 0);
        assert_eq!(count(b"a\nb\n"), 2);
        assert_eq!(count(b"a\nb"), 2);
    }
}
