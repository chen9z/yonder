//! Where the pictures and files a bot's owner sends on WeChat are kept:
//! `files/<bot>/<YYYY-MM-DD>/` in Yonder's home (folders 0700, files
//! 0600), named by the message (`<id>-<n>.<ext>`, a file's own name
//! after it), the day it came, UTC. The message tells the bot where each
//! is (`line`), so it opens it with its own tools. A day's folder is
//! removed after `KEEP_DAYS` (`tidy`).

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::wechat::Media;
use crate::when::format_utc;

/// How many days a day's pictures and files are kept.
pub const KEEP_DAYS: i64 = 30;

/// `bot`'s folder for what comes on the day of `now`.
pub fn day(home: &Path, bot: &str, now: i64) -> PathBuf {
    home.join("files").join(bot).join(&format_utc(now)[..10])
}

/// The name of message `id`'s `n`th picture or file (from 1), `bytes`.
pub fn name(m: &Media, id: &str, n: usize, bytes: &[u8]) -> String {
    let id: String = id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(40)
        .collect();
    match m.name.as_deref().map(clean).filter(|s| !s.is_empty()) {
        Some(own) if !m.picture => format!("{id}-{n}-{own}"),
        _ => format!(
            "{id}-{n}.{}",
            if m.picture { picture_ext(bytes) } else { "bin" }
        ),
    }
}

/// A sender's file name safe as one: no folders, no control characters,
/// not hidden, at most 100 characters.
fn clean(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let kept: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != ':')
        .collect();
    kept.trim()
        .trim_start_matches('.')
        .chars()
        .take(100)
        .collect()
}

/// What kind of picture `bytes` is, by its first bytes; `jpg` if not
/// known (WeChat's are JPEG mostly).
fn picture_ext(bytes: &[u8]) -> &'static str {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => "webp",
        [b'B', b'M', ..] => "bmp",
        _ => "jpg",
    }
}

/// Writes `bytes` at `path` whole (another name first, then moved), its
/// folders made: only the owner of the files can read them.
pub fn save(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("no folder"))?;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let part = path.with_extension(format!(
        "{}.part",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    let _ = std::fs::remove_file(&part);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    drop(out);
    std::fs::rename(&part, path)
}

/// A size as people say it.
pub fn size(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} bytes"),
        b if b < 1024 * 1024 => format!("{} KB", b.div_ceil(1024)),
        b => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
    }
}

/// The line the bot reads for `m`: where it was kept (`Ok`, its size),
/// or why not (`Err`).
pub fn line(m: &Media, kept: Result<(&Path, u64), &str>) -> String {
    let what = match (&m.name, m.picture) {
        (_, true) => "picture".to_string(),
        (Some(name), false) => format!("file {name:?}"),
        (None, false) => "file".to_string(),
    };
    match kept {
        Ok((path, n)) => format!("[{what}, {}: {}]", size(n), path.display()),
        Err(why) => format!("[{what}, not fetched: {why}]"),
    }
}

/// Removes `bot`'s days older than `KEEP_DAYS` before `now`; how many.
pub fn tidy(home: &Path, bot: &str, now: i64) -> std::io::Result<usize> {
    let cut = format_utc(now - KEEP_DAYS * 86_400)[..10].to_owned();
    let dir = home.join("files").join(bot);
    let entries = match std::fs::read_dir(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        entries => entries?,
    };
    let mut gone = 0;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let a_day = name.len() == 10
            && name.bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            });
        if a_day && name < cut && e.file_type().is_ok_and(|t| t.is_dir()) {
            std::fs::remove_dir_all(e.path())?;
            gone += 1;
        }
    }
    Ok(gone)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_795_668_322; // 2026-11-26

    fn media(picture: bool, name: Option<&str>) -> Media {
        crate::wechat::test_media(picture, name)
    }

    #[test]
    fn names_say_the_message_and_keep_a_file_s_own() {
        assert_eq!(
            name(&media(true, None), "7533", 1, b"\x89PNG\r\n"),
            "7533-1.png"
        );
        assert_eq!(
            name(&media(true, None), "7533", 2, b"\xff\xd8\xff"),
            "7533-2.jpg"
        );
        assert_eq!(
            name(&media(false, Some("报告 v2.pdf")), "7533", 1, b""),
            "7533-1-报告 v2.pdf"
        );
        // Not a way out of its folder, nor hidden.
        assert_eq!(
            name(&media(false, Some("../../.ssh/id_rsa")), "7533", 1, b""),
            "7533-1-id_rsa"
        );
        assert_eq!(name(&media(false, Some("..")), "../x", 1, b""), "x-1.bin");
        assert_eq!(name(&media(false, Some("a\nb:c")), "1", 1, b""), "1-1-abc");
    }

    #[test]
    fn what_the_bot_reads() {
        let at = Path::new("/tmp/example/files/nova/2026-11-30/1-1.jpg");
        assert_eq!(
            line(&media(true, None), Ok((at, 2048))),
            "[picture, 2 KB: /tmp/example/files/nova/2026-11-30/1-1.jpg]"
        );
        assert_eq!(
            line(&media(false, Some("a.pdf")), Err("over 100 MB")),
            "[file \"a.pdf\", not fetched: over 100 MB]"
        );
        assert_eq!(size(10), "10 bytes");
        assert_eq!(size(3 * 1024 * 1024 + 1), "3.0 MB");
    }

    /// Saved whole, owner-only; days past `KEEP_DAYS` removed, the rest
    /// and anything not a day left.
    #[test]
    fn kept_owner_only_and_for_a_while() {
        use std::os::unix::fs::PermissionsExt;
        let home = crate::test_dir("inbox");
        let at = day(&home, "nova", T0).join("1-1.jpg");
        assert!(at.ends_with("files/nova/2026-11-26/1-1.jpg"));
        save(&at, b"pic").unwrap();
        save(&at, b"pic2").unwrap();
        assert_eq!(std::fs::read(&at).unwrap(), b"pic2");
        assert_eq!(
            std::fs::metadata(&at).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(at.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        assert_eq!(std::fs::read_dir(at.parent().unwrap()).unwrap().count(), 1);
        let old = day(&home, "nova", T0 - 31 * 86_400);
        save(&old.join("2-1.jpg"), b"old").unwrap();
        save(
            &day(&home, "nova", T0 - 29 * 86_400).join("3-1.jpg"),
            b"recent",
        )
        .unwrap();
        std::fs::create_dir_all(home.join("files/nova/notes")).unwrap();
        assert_eq!(tidy(&home, "nova", T0).unwrap(), 1);
        assert!(!old.exists() && at.exists() && home.join("files/nova/notes").exists());
        assert_eq!(tidy(&home, "ops", T0).unwrap(), 0);
        std::fs::remove_dir_all(home).unwrap();
    }
}
