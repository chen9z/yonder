//! `yonder feed`: an agent's session told as its conversation, here on
//! the computer, for a screen (the phone, the web page) to show
//! (`herdc_transcript::feed`). The session file is on this computer's
//! disk, or on another machine and read through hc (`hc exec` finds it,
//! `hc file read` reads it); nothing is installed there. Which session
//! it is, is asked of the terminal's processes and of hc
//! (`herdc_transcript::locate`).

use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use herdc_transcript::feed::Source;

use crate::check_exec::capture;
use crate::hc::HcBots;

/// Finding a session: its agent's processes and the files they hold
/// (`ps`, `lsof`), its file by its id.
const FIND_TIMEOUT: Duration = Duration::from_secs(15);

/// Sessions on this computer's disk.
pub struct Here<'a> {
    pub hc: &'a HcBots,
    pub stop: &'a AtomicBool,
    /// The file as last read: counted, then read from, once.
    pub read: Option<(String, Vec<u8>)>,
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

    fn pid(&mut self, terminal: &str) -> Result<u32, String> {
        pid(self.hc, terminal)
    }

    fn reported(&mut self, terminal: &str, pid: u32) -> Result<Option<Vec<Vec<String>>>, String> {
        self.hc.reported(terminal, pid)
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

/// Terminal `terminal`'s process, on the machine it is on (`hc get`).
fn pid(hc: &HcBots, terminal: &str) -> Result<u32, String> {
    if terminal.is_empty() {
        return Err("no terminal given (a screen from before it was asked for)".into());
    }
    let r = hc.record(terminal).map_err(|e| e.to_string())?;
    r["pid"].as_u64().and_then(|p| u32::try_from(p).ok()).ok_or_else(|| format!("{terminal} has no process"))
}

/// Lines as hc counts them: the last one even without its newline.
fn count(bytes: &[u8]) -> usize {
    let newlines = bytes.iter().filter(|b| **b == b'\n').count();
    newlines + usize::from(bytes.last().is_some_and(|b| *b != b'\n'))
}

/// Sessions on machine `on`, through hc.
pub struct There<'a> {
    pub hc: &'a HcBots,
    pub on: String,
}

impl Source for There<'_> {
    fn sh(&mut self, script: &str, args: &[String]) -> Result<String, String> {
        let mut argv = vec!["sh", "-c", script, "sh"];
        argv.extend(args.iter().map(String::as_str));
        self.hc.exec_on(&self.on, &argv).map_err(|e| e.to_string())
    }

    fn pid(&mut self, terminal: &str) -> Result<u32, String> {
        pid(self.hc, terminal)
    }

    fn reported(&mut self, terminal: &str, pid: u32) -> Result<Option<Vec<Vec<String>>>, String> {
        self.hc.reported(terminal, pid)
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
