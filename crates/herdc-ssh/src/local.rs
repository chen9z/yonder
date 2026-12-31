//! herdr-core on this computer, without SSH: `hc connect` as a child
//! process, its stdout and stdin the pipe, as `ssh <machine> hc connect`
//! is without the ssh. No key, host key or password is involved.
//!
//! The child ends with the line: when the client is gone its stdin
//! closes, and `hc connect` leaves on that (hc 0.1.22, as tried); one
//! that stays is killed a moment later. If this process dies, the system
//! closes the pipe all the same.

use crate::Error;
use herdc_wire::Client;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWrite};
use tokio::sync::oneshot;

/// What the login shell runs to find hc: always these words, nothing put in.
const FIND: &str = "command -v hc";
/// How long the login shell may take to say where hc is.
const SHELL_WITHIN: Duration = Duration::from_secs(10);
/// How long `hc connect` may take to leave on its own once the line is gone.
const LEAVE_WITHIN: Duration = Duration::from_secs(2);

/// Where hc usually is, after the login shell's PATH: `~/.local/bin/hc`
/// (`home`), then Homebrew's on Apple silicon and on Intel.
pub fn usual_places(home: Option<&Path>) -> Vec<PathBuf> {
    let mut places: Vec<PathBuf> = home.filter(|h| h.is_absolute()).map(|h| h.join(".local/bin/hc")).into_iter().collect();
    places.extend(["/opt/homebrew/bin/hc", "/usr/local/bin/hc"].map(PathBuf::from));
    places
}

/// The person's shell: `$SHELL`, else zsh (macOS's own), else sh.
pub fn login_shell(shell: Option<&std::ffi::OsStr>) -> PathBuf {
    match shell.map(PathBuf::from).filter(|s| s.is_absolute()) {
        Some(shell) => shell,
        None if Path::new("/bin/zsh").exists() => "/bin/zsh".into(),
        None => "/bin/sh".into(),
    }
}

/// Whether `path` is a file this user may run.
pub fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Where hc is: what `shell -lic 'command -v hc'` says (an app started
/// from the Finder has a short PATH; the login shell has the person's),
/// else the first of `places` there. None: hc is not on this computer.
pub async fn find_hc(shell: &Path, places: &[PathBuf]) -> Option<PathBuf> {
    if let Some(found) = ask_shell(shell).await {
        return Some(found);
    }
    places.iter().find(|p| runnable(p)).cloned()
}

/// The last line the login shell printed that is a runnable absolute path
/// (its startup files may print other things first).
async fn ask_shell(shell: &Path) -> Option<PathBuf> {
    let mut command = tokio::process::Command::new(shell);
    command.args(["-lic", FIND]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let out = tokio::time::timeout(SHELL_WITHIN, command.output()).await.ok()?.ok()?;
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    said.lines().rev().map(str::trim).map(PathBuf::from).find(|p| p.is_absolute() && runnable(p))
}

/// Starts `hc connect` (`hc`, an absolute path; its argument only in argv)
/// and says hello on its stdio. The child lives as long as the line.
pub async fn connect(hc: &Path) -> Result<Client, Error> {
    let mut child = tokio::process::Command::new(hc)
        .arg("connect")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| Error::Start(hc.display().to_string(), e))?;
    let (stdin, stdout, stderr) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let (said, read) = words(stderr);
    let (gone, line_gone) = oneshot::channel();
    match Client::handshake(stdout, Closing { inner: stdin, _gone: gone }).await {
        Ok(client) => {
            tokio::spawn(leaves(child, line_gone));
            Ok(client)
        }
        Err(error) => {
            // Its exit and last words, before explaining; then it goes.
            let _ = tokio::time::timeout(LEAVE_WITHIN, child.wait()).await;
            let _ = child.kill().await;
            // (Not for good: what it started may hold its stderr still.)
            let _ = tokio::time::timeout(LEAVE_WITHIN, read).await;
            let stderr = String::from_utf8_lossy(&said.lock().unwrap()).trim().to_owned();
            Err(Error::Core { error, stderr })
        }
    }
}

/// Runs `line` with `sh`, as [`crate::Session::exec`] does on another
/// computer; it goes once its stdin is let go of.
pub fn run(line: &str) -> Result<crate::Exec, Error> {
    let mut child = tokio::process::Command::new("sh")
        .args(["-c", line])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| Error::Start("sh".into(), e))?;
    let (stdin, stdout, stderr) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let (gone, line_gone) = oneshot::channel();
    let (code, exit) = tokio::sync::watch::channel(None);
    tokio::spawn(async move {
        let _ = code.send(leaves(child, line_gone).await);
    });
    Ok(crate::Exec { stdout: Box::new(stdout), stdin: Box::new(Closing { inner: stdin, _gone: gone }), stderr: words(stderr).0, exit })
}

/// What it says on stderr: the first 64 KiB kept to explain a failure,
/// the rest read and dropped (a full pipe would stop it); and when all of
/// it was read.
fn words(mut stderr: tokio::process::ChildStderr) -> (Arc<Mutex<Vec<u8>>>, tokio::task::JoinHandle<()>) {
    let said = Arc::new(Mutex::new(Vec::new()));
    let errors = said.clone();
    let read = tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        while let Ok(n @ 1..) = stderr.read(&mut buf).await {
            let mut e = errors.lock().unwrap();
            let room = 65536usize.saturating_sub(e.len());
            e.extend_from_slice(&buf[..n.min(room)]);
        }
    });
    (said, read)
}

/// Waits for `child` to leave, by itself or a moment after its line is
/// gone, when it is killed; its exit code.
async fn leaves(mut child: tokio::process::Child, line_gone: oneshot::Receiver<()>) -> Option<u32> {
    let status = tokio::select! {
        status = child.wait() => status.ok(),
        _ = line_gone => match tokio::time::timeout(LEAVE_WITHIN, child.wait()).await {
            Ok(status) => status.ok(),
            Err(_) => {
                let _ = child.kill().await;
                None
            }
        },
    };
    status?.code().map(|c| c as u32)
}

/// The child's stdin, saying when it is dropped (the client is gone).
struct Closing<W> {
    inner: W,
    _gone: oneshot::Sender<()>,
}

impl<W: AsyncWrite + Unpin> AsyncWrite for Closing<W> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("herdc-local-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn script(path: &Path, body: &str) {
        std::fs::write(path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A stand-in for hc: `connect` writes its pid to `<dir>/pids`, answers
    /// the hello as a core does, then reads until its stdin closes.
    fn fake_hc(dir: &Path) -> PathBuf {
        let hc = dir.join("hc");
        let reply = r#"{"jsonrpc":"2.0","id":0,"result":{"framed":true,"core":{"name":"homelab"}}}"#;
        script(&hc, &format!("[ \"$1\" = connect ] || exit 2\necho $$ >> '{}'\nhead -n 1 > /dev/null\necho '{reply}'\nexec cat > /dev/null\n", dir.join("pids").display()));
        hc
    }

    fn pids(dir: &Path) -> Vec<i32> {
        std::fs::read_to_string(dir.join("pids")).unwrap_or_default().lines().filter_map(|l| l.parse().ok()).collect()
    }

    fn alive(pid: i32) -> bool {
        std::process::Command::new("kill").args(["-0", &pid.to_string()]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    async fn until(what: &str, ok: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    #[tokio::test]
    async fn hc_found_by_the_login_shell_says_hello_and_ends_with_the_line() {
        let dir = dir("found");
        let hc = fake_hc(&dir);
        // The login shell prints its own words first, then where hc is.
        let shell = dir.join("shell");
        script(&shell, &format!("[ \"$1 $2\" = '-lic command -v hc' ] || exit 3\necho 'welcome back'\necho '{}'\n", hc.display()));
        let found = find_hc(&shell, &[]).await;
        assert_eq!(found.as_deref(), Some(hc.as_path()));
        let client = connect(&hc).await.unwrap();
        assert_eq!(client.hello()["core"]["name"], "homelab");
        let pid = pids(&dir)[0];
        assert!(alive(pid));
        // The line dropped: its stdin closes, and it goes.
        drop(client);
        until("hc connect to end with the line", || !alive(pid)).await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn hc_not_in_the_shell_is_looked_for_in_the_usual_places_or_is_not_there() {
        let dir = dir("places");
        let shell = dir.join("shell");
        script(&shell, "echo 'not here'\nexit 1\n");
        let (missing, hc) = (dir.join("missing/hc"), fake_hc(&dir));
        std::fs::write(dir.join("not-runnable"), "x").unwrap();
        assert_eq!(find_hc(&shell, &[missing.clone(), dir.join("not-runnable"), hc.clone()]).await, Some(hc));
        assert_eq!(find_hc(&shell, &[missing, dir.join("not-runnable")]).await, None);
        // A shell that isn't there: the places all the same.
        assert_eq!(find_hc(&dir.join("no-shell"), &[]).await, None);
        let places = usual_places(Some(Path::new("/tmp/example")));
        assert_eq!(places, ["/tmp/example/.local/bin/hc", "/opt/homebrew/bin/hc", "/usr/local/bin/hc"].map(PathBuf::from));
        assert_eq!(usual_places(Some(Path::new("relative"))).len(), 2);
        assert_eq!(login_shell(Some("/bin/sh".as_ref())), PathBuf::from("/bin/sh"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn an_hc_that_ends_loses_the_line_and_one_that_is_no_core_is_said() {
        let dir = dir("ends");
        let hc = fake_hc(&dir);
        let client = connect(&hc).await.unwrap();
        let pid = pids(&dir)[0];
        std::process::Command::new("kill").arg(pid.to_string()).status().unwrap();
        tokio::time::timeout(Duration::from_secs(10), client.closed()).await.expect("the line is lost when hc connect ends");
        assert!(client.is_closed());
        // Started again, a new one.
        let again = connect(&hc).await.unwrap();
        assert!(!again.is_closed());
        assert_eq!(pids(&dir).len(), 2);
        // Not a core: what it said on stderr explains.
        let wrong = dir.join("wrong");
        script(&wrong, "echo 'no such command' >&2\nexit 1\n");
        match connect(&wrong).await {
            Err(Error::Core { stderr, .. }) => assert_eq!(stderr, "no such command"),
            other => panic!("{:?}", other.map(|_| ())),
        }
        assert!(matches!(connect(&dir.join("absent")).await, Err(Error::Start(..))));
        drop(again);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
