//! `yonder feed`: an agent's session told as its conversation, here on
//! the computer, for a screen (the phone, the web page) to show
//! (`herdc_transcript::feed`). The session file is on this computer's
//! disk, or on another machine and read through hc (`hc exec` finds it,
//! `hc file read` reads it); nothing is installed there.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use herdc_transcript::feed::{Asked, Out, Source};

use crate::check_exec::capture;
use crate::hc::HcBots;

const FIND_TIMEOUT: Duration = Duration::from_secs(15);

/// Read here, or through hc on the machine of `machine/t7`.
pub fn answer(hc: &HcBots, stop: &AtomicBool, asked: &Asked) -> Vec<Out> {
    answer_from(hc, stop, &mut Files::default(), asked)
}

/// [`answer`], reading of `files` only what they have grown by since.
pub fn answer_from(hc: &HcBots, stop: &AtomicBool, files: &mut Files, asked: &Asked) -> Vec<Out> {
    match asked.terminal.split_once('/') {
        Some((on, _)) => herdc_transcript::feed::answer(&mut There { hc, on: on.to_owned() }, asked),
        None => herdc_transcript::feed::answer(&mut Here { hc, stop, files }, asked),
    }
}

/// The last lines of a conversation on this computer, as they are.
pub fn lines(hc: &HcBots, stop: &AtomicBool, asked: &Asked) -> Result<Vec<herdc_transcript::Line>, String> {
    herdc_transcript::feed::lines(&mut Here { hc, stop, files: &mut Files::default() }, asked)
}

/// What `sh -c <script> sh <args>` printed where `terminal` is.
pub fn sh(hc: &HcBots, stop: &AtomicBool, terminal: &str, script: &str, args: &[String]) -> Result<String, String> {
    match terminal.split_once('/') {
        Some((on, _)) => There { hc, on: on.to_owned() }.sh(script, args),
        None => Here { hc, stop, files: &mut Files::default() }.sh(script, args),
    }
}

/// The session files read so far: where the lines of each start, so a
/// long one (142 MB, once) isn't read whole again for a line more.
#[derive(Default)]
pub struct Files(HashMap<String, Lines>);

#[derive(Default)]
struct Lines {
    /// Where each line starts, the last one without its newline too.
    starts: Vec<u64>,
    /// How much of it was read, and whether that ends with a newline.
    len: u64,
    whole: bool,
    ino: u64,
    /// The last bytes read: others there now, and it was written anew.
    end: Vec<u8>,
}

impl Lines {
    fn update(&mut self, path: &str) -> std::io::Result<File> {
        let mut file = File::open(path)?;
        let is = file.metadata()?;
        let (mut end, before) = (vec![0; self.end.len()], self.len - self.end.len() as u64);
        let same = is.ino() == self.ino && is.len() >= self.len && file.read_exact_at(&mut end, before).is_ok() && end == self.end;
        if !same {
            *self = Lines { ino: is.ino(), whole: true, ..Lines::default() };
        }
        if is.len() == self.len {
            return Ok(file);
        }
        file.seek(SeekFrom::Start(self.len))?;
        let mut more = BufReader::with_capacity(1 << 16, (&file).take(is.len() - self.len));
        loop {
            let n = more.skip_until(b'\n')? as u64;
            if n == 0 {
                break;
            }
            if self.whole {
                self.starts.push(self.len);
            }
            (self.whole, self.len) = (true, self.len + n);
        }
        let last = self.len.min(64);
        self.end = vec![0; last as usize];
        file.read_exact_at(&mut self.end, self.len - last)?;
        self.whole = self.end.last() == Some(&b'\n');
        Ok(file)
    }

    /// From line `offset` (from 1) to where it was read to.
    fn from(&self, file: &File, offset: usize) -> std::io::Result<Vec<u8>> {
        let start = self.starts.get(offset.saturating_sub(1)).copied().unwrap_or(self.len);
        let mut text = vec![0; (self.len - start) as usize];
        file.read_exact_at(&mut text, start)?;
        Ok(text)
    }
}

struct Here<'a> {
    hc: &'a HcBots,
    stop: &'a AtomicBool,
    files: &'a mut Files,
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

    /// As hc counts them: the last one even without its newline.
    fn lines(&mut self, path: &str) -> Result<usize, String> {
        let lines = self.files.0.entry(path.to_owned()).or_default();
        lines.update(path).map_err(|e| format!("{path}: {e}"))?;
        Ok(lines.starts.len())
    }

    fn read(&mut self, path: &str, offset: usize) -> Result<(String, usize), String> {
        let lines = self.files.0.entry(path.to_owned()).or_default();
        let text = lines.update(path).and_then(|file| lines.from(&file, offset)).map_err(|e| format!("{path}: {e}"))?;
        Ok((String::from_utf8_lossy(&text).into_owned(), lines.starts.len()))
    }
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
    fn a_file_is_read_on_from_where_it_was_and_one_written_anew_whole() {
        let dir = crate::test_dir("feed-files");
        let path = dir.join("s.jsonl");
        let p = path.to_str().unwrap();
        let hc = HcBots { bin: "hc".into(), stop: &NEVER };
        let mut files = Files::default();
        let mut here = Here { hc: &hc, stop: &NEVER, files: &mut files };
        let mut says = |text: &str, offset: usize| {
            std::fs::write(&path, text).unwrap();
            (here.lines(p).unwrap(), here.read(p, offset).unwrap().0)
        };
        assert_eq!(says("", 1), (0, String::new()));
        assert_eq!(says("a\nb", 2), (2, "b".into()));
        assert_eq!(says("a\nbc\n", 2), (2, "bc\n".into()));
        assert_eq!(says("a\nbc\nd\n\ne", 3), (5, "d\n\ne".into()));
        // Shorter, or as long and other words: another file by its name.
        assert_eq!(says("x\ny\n", 1), (2, "x\ny\n".into()));
        assert_eq!(says("x\nyyyy\nz\n", 1), (3, "x\nyyyy\nz\n".into()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    static NEVER: AtomicBool = AtomicBool::new(false);
}
