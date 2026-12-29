//! What an agent names in its words: as code, a file (`app/src/chat.rs:12`)
//! or a page's address; anywhere, what Yonder keeps by its number (`J-0019`);
//! pressed to open (ADR 0067, 0076). And where a file named so is: what the agent used by that name, in its folder, in its
//! repository.

use crate::{Line, Said};

/// Endings of files one reads: `chat.rs` is one, `1.5` and `v0.2` aren't.
const ENDINGS: [&str; 44] = [
    "rs", "md", "py", "ts", "tsx", "js", "jsx", "mjs", "go", "kt", "swift", "java", "c", "h", "cpp", "cs", "rb", "lua", "sql", "sh", "zsh", "toml", "json", "jsonl", "yaml", "yml", "xml", "html", "css", "txt", "log", "csv", "conf", "ini",
    "plist", "service", "lock", "diff", "patch", "pdf", "png", "jpg", "jpeg", "webp",
];

/// A path from `/` starts in one of these: `/model` and `/api/feed` aren't
/// files.
const ROOTS: [&str; 17] = ["Users", "home", "tmp", "private", "var", "etc", "opt", "root", "mnt", "srv", "usr", "data", "media", "Volumes", "Library", "Applications", "run"];

/// Before a first `/`, a site's name.
const SITES: [&str; 8] = [".com", ".org", ".net", ".io", ".dev", ".ai", ".cn", ".app"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Named {
    /// A page, with its `http://`.
    Page(String),
    /// A file or folder as it is written (from `/`, `~/`, or neither), and
    /// the line.
    File(String, Option<u32>),
    /// A job, an ask, a reminder or a wait of Yonder's, by its number.
    Record(String),
}

/// Where `text` has the number of something Yonder keeps: `J-0019`, not one
/// in a path or a longer name.
pub fn records(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    for (at, _) in text.match_indices('-') {
        let digits = text[at + 1..].bytes().take_while(u8::is_ascii_digit).count();
        let Some(start) = at.checked_sub(1).filter(|s| matches!(text.as_bytes()[*s], b'J' | b'Q' | b'R' | b'W')) else { continue };
        let end = at + 1 + digits;
        let mut after = text[end..].chars();
        let more = match after.next() {
            Some('.') => after.next().is_some_and(|c| c.is_ascii_alphanumeric()),
            next => next.is_some_and(|c| c.is_ascii_alphanumeric() || "-_/".contains(c)),
        };
        let within = text[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || "-_/.".contains(c));
        if digits >= 4 && !more && !within {
            out.push(start..end);
        }
    }
    out
}

/// What `code` names, all of it: not a command with a path in it. An
/// address of the computer's own (`localhost`) is none: it is another here.
pub fn named(code: &str) -> Option<Named> {
    let code = code.trim();
    if code.is_empty() || code.len() > 1024 || code.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if records(code).first() == Some(&(0..code.len())) {
        return Some(Named::Record(code.to_owned()));
    }
    if let Some(rest) = code.strip_prefix("http://").or_else(|| code.strip_prefix("https://")) {
        return (!own(host(rest))).then(|| Named::Page(code.to_owned()));
    }
    let at = host(code);
    if let Some((ip, port)) = at.rsplit_once(':')
        && ip.parse::<std::net::Ipv4Addr>().is_ok()
        && port.parse::<u16>().is_ok()
    {
        return (!own(at)).then(|| Named::Page(format!("http://{code}")));
    }
    let (path, line) = lined(code);
    if path.contains(['*', '{', '}', '<', '>', '$', '|', '\\', '"', '\'', '%', '?', '=', ',', ';', '(', ')', '[', ']', ':', '…', '#']) || path.contains("//") {
        return None;
    }
    let file = || Some(Named::File(path.to_owned(), line));
    if let Some(rest) = path.strip_prefix("~/") {
        return if rest.is_empty() { None } else { file() };
    }
    if let Some(rest) = path.strip_prefix('/') {
        let (root, more) = rest.split_once('/')?;
        return if ROOTS.contains(&root) && !more.is_empty() { file() } else { None };
    }
    let (stem, ending) = path.rsplit('/').next()?.rsplit_once('.')?;
    let site = path.split_once('/').is_some_and(|(first, _)| SITES.iter().any(|s| first.ends_with(s)));
    if site || !ENDINGS.contains(&ending) || (stem.is_empty() && !path.contains('/')) { None } else { file() }
}

/// `host[:port]`, before the path.
fn host(rest: &str) -> &str {
    rest.split(['/', '?', '#']).next().unwrap_or_default()
}

fn own(at: &str) -> bool {
    let name = at.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).map_or(at, |(n, _)| n);
    name.is_empty() || name == "localhost" || name == "[::1]" || name == "0.0.0.0" || name.starts_with("127.")
}

/// `a.rs:12`, `a.rs:12:5`, `a.rs:12-20`, `a.rs#L12`: the path, and 12.
fn lined(code: &str) -> (&str, Option<u32>) {
    let number = |s: &str| {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let rest = &s[end..];
        let more = |sign: char| rest.strip_prefix(sign).is_some_and(|r| !r.is_empty() && r.trim_start_matches('L').chars().all(|c| c.is_ascii_digit()));
        s[..end].parse::<u32>().ok().filter(|n| *n > 0 && (rest.is_empty() || more(':') || more('-')))
    };
    if let Some((path, at)) = code.split_once("#L") {
        return number(at).map_or((code, None), |n| (path, Some(n)));
    }
    match code.split_once(':') {
        Some((path, at)) if number(at).is_some() => (path, number(at)),
        _ => (code, None),
    }
}

/// Where a link in an agent's words goes: what code names ([`named`]), a
/// file as Markdown links to it, or a page; None for a part of itself.
pub fn leads(url: &str) -> Option<Named> {
    if let Some(is) = named(url) {
        return Some(is);
    }
    if let Some((path, line)) = linked(url, None) {
        return Some(Named::File(path, line));
    }
    if !url.starts_with("file://") && (has_scheme(url) || url.starts_with("//")) {
        return Some(Named::Page(url.to_owned()));
    }
    let path = unescaped(url.split('#').next().unwrap_or_default())?;
    (!path.is_empty() && !url.starts_with("file://")).then_some(Named::File(path, None))
}

/// What `words` name, each as it is written there: the code that is a file
/// or a page, the files linked to, and Yonder's numbers.
pub fn names(words: &str) -> std::collections::BTreeMap<String, Named> {
    let mut out = std::collections::BTreeMap::new();
    for line in words.lines() {
        for (_, text) in line.split('`').enumerate().filter(|(n, _)| n % 2 == 0) {
            out.extend(records(text).into_iter().map(|at| (text[at.clone()].to_owned(), Named::Record(text[at].to_owned()))));
        }
        for code in line.split('`').skip(1).step_by(2) {
            out.extend(named(code).map(|is| (code.to_owned(), is)));
        }
        for url in line.split("](").skip(1).filter_map(|l| l.split_once(')')).map(|(url, _)| url) {
            out.extend(leads(url).filter(|is| matches!(is, Named::File(..))).map(|is| (url.to_owned(), is)));
        }
    }
    out
}

/// A link to a file's path and line (`#L12`, `#L12-L20`: 12): `file://`,
/// a path from `/` as codex writes them, or one from `base` (the folder
/// of the file the link is in); None for another link.
pub fn linked(url: &str, base: Option<&str>) -> Option<(String, Option<u32>)> {
    let (rest, base) = match url.strip_prefix("file://") {
        Some(rest) => (rest.strip_prefix("localhost").unwrap_or(rest), None),
        None if url.starts_with("//") || url.starts_with('#') || has_scheme(url) => return None,
        None => (url, base),
    };
    let (path, at) = rest.split_once('#').unwrap_or((rest, ""));
    let line = at.strip_prefix('L').and_then(|l| l.split('-').next()?.parse().ok()).filter(|n| *n > 0);
    let path = unescaped(path)?;
    let path = match base {
        Some(base) if !path.starts_with('/') => format!("{base}/{path}"),
        _ => path,
    };
    path.starts_with('/').then(|| (tidied(&path), line))
}

/// `https:`, `mailto:`: a URL's scheme first.
fn has_scheme(url: &str) -> bool {
    url.split_once(':').is_some_and(|(s, _)| s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)))
}

/// `path` (from `/`) without `.`, `..` and empty steps; a folder's `/` at
/// the end kept.
pub fn tidied(path: &str) -> String {
    let mut steps = Vec::new();
    for step in path.split('/') {
        match step {
            "" | "." => {}
            ".." => {
                steps.pop();
            }
            step => steps.push(step),
        }
    }
    let end = if path.ends_with('/') && !steps.is_empty() { "/" } else { "" };
    format!("/{}{end}", steps.join("/"))
}

/// `%XX` as the byte it stands for; None when that isn't UTF-8.
fn unescaped(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' { u8::from_str_radix(std::str::from_utf8(&[bytes.next()?, bytes.next()?]).ok()?, 16).ok()? } else { b });
    }
    String::from_utf8(out).ok()
}

/// The files from `/` its tools read or wrote in `lines` that are named so,
/// the last one first.
pub fn used(lines: &[Line], path: &str) -> Vec<String> {
    let end = format!("/{path}");
    let mut out: Vec<String> = Vec::new();
    if path.starts_with(['/', '~']) {
        return out;
    }
    for l in lines.iter().rev() {
        let Said::Tools(calls) = &l.said else { continue };
        for c in calls.iter().rev() {
            let file = matches!(c.name.as_str(), "read" | "write" | "edit" | "multiedit" | "patch");
            if file && c.said.starts_with('/') && c.said.ends_with(&end) && !out.contains(&c.said) && out.len() < 8 {
                out.push(c.said.clone());
            }
        }
    }
    out
}

/// `sh -c FIND sh <the agent's folder> <path> <used>...`: where the file is
/// (a folder ends in `/`), or `many <n>` when its repository has several
/// named so, or nothing.
pub const FIND: &str = r#"cwd=$1 p=$2; shift 2
at() {
  if [ -d "$1" ]; then printf '%s/\n' "${1%/}"; exit 0; fi
  if [ -e "$1" ]; then printf '%s\n' "$1"; exit 0; fi
}
case $p in
"~/"*) at "$HOME/${p#"~/"}"; exit 0 ;;
/*) at "$p"; exit 0 ;;
esac
for f do at "$f"; done
at "${cwd%/}/$p"
cd "$cwd" 2>/dev/null || exit 0
root=$(git rev-parse --show-toplevel 2>/dev/null) || exit 0
at "$root/$p"
all=$(git -C "$root" -c core.quotePath=false ls-files -co --exclude-standard | P="/$p" awk '{ s = "/" $0; n = length(s) - length(ENVIRON["P"]); if (n >= 0 && substr(s, n + 1) == ENVIRON["P"]) print }')
[ -n "$all" ] || exit 0
n=$(printf '%s\n' "$all" | wc -l | tr -d ' ')
[ "$n" = 1 ] && at "$root/$all"
echo "many $n"
"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// From `/`; a folder ends in `/`.
    At(String),
    Many(usize),
    Nowhere,
}

/// What [`FIND`] printed.
pub fn found(out: &str) -> Found {
    match out.lines().next().map(str::trim_end) {
        Some(at) if at.starts_with('/') => Found::At(at.to_owned()),
        Some(many) => many.strip_prefix("many ").and_then(|n| n.parse().ok()).map_or(Found::Nowhere, Found::Many),
        None => Found::Nowhere,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Call;

    #[test]
    fn code_that_is_a_file_or_a_page_is_one_and_no_other() {
        let file = |p: &str, l: Option<u32>| Some(Named::File(p.into(), l));
        for (code, is) in [
            ("app/src/chat.rs", file("app/src/chat.rs", None)),
            ("chat.rs:12", file("chat.rs", Some(12))),
            ("chat.rs:12:5", file("chat.rs", Some(12))),
            ("chat.rs:12-20", file("chat.rs", Some(12))),
            ("chat.rs#L12-L20", file("chat.rs", Some(12))),
            ("AGENTS.md", file("AGENTS.md", None)),
            ("./scripts/check.sh", file("./scripts/check.sh", None)),
            ("~/.yonder/config.toml", file("~/.yonder/config.toml", None)),
            ("~/.yonder/work", file("~/.yonder/work", None)),
            ("/tmp/example/out", file("/tmp/example/out", None)),
            ("docs/说明.md", file("docs/说明.md", None)),
            ("http://10.0.0.5:8788/a?b=1", Some(Named::Page("http://10.0.0.5:8788/a?b=1".into()))),
            ("https://example.com", Some(Named::Page("https://example.com".into()))),
            ("10.0.0.5:8788/a", Some(Named::Page("http://10.0.0.5:8788/a".into()))),
        ] {
            assert_eq!(named(code), is, "{code}");
        }
        for code in [
            "", "~/", "/model", "/api/feed", "/tmp", "cat /tmp/a.md", "app/src/*.rs", "v0.10.1", "1.5", "check.sh --all", "Job.whole", "nsh_core::storage", "github.com/a/b.md", "org/Model-3.8-27B", "http://localhost:3000", "127.0.0.1:4200", "0.0.0.0:80",
            "a.rs:x", "key=a.toml", ".md", "origin/master", "$HOME/a.md", "10.0.0.5:99999", "/etc//x",
        ] {
            assert_eq!(named(code), None, "{code}");
        }
    }

    #[test]
    fn a_number_of_yonders_is_one_wherever_it_is_written() {
        let all = |text: &str| records(text).into_iter().map(|at| text[at].to_owned()).collect::<Vec<_>>();
        assert_eq!(all("取消 R-0021 就行（J-0019）。Q-0006, W-0003."), ["R-0021", "J-0019", "Q-0006", "W-0003"]);
        assert_eq!(all("提醒R-0021要留着，J-12345"), ["R-0021", "J-12345"]);
        for none in ["reminders/R-0021.md", "R-0021.md", "R-0021/x", "R-0021-old", "XR-0021", "a-R-0021", "R-002", "A-0021", "r-0021", "R-0021b", "R-", "-0021"] {
            assert_eq!(all(none), Vec::<String>::new(), "{none}");
        }
        assert_eq!(named("J-0019"), Some(Named::Record("J-0019".into())));
        assert_eq!(named("yonder remind now R-0021"), None, "a command");
        let said = names("Gave `J-0019`, see R-0021; `cat R-0004` [it](file:///tmp/R-0005.md)");
        assert_eq!(said.keys().collect::<Vec<_>>(), ["J-0019", "R-0021", "file:///tmp/R-0005.md"]);
    }

    #[test]
    fn a_file_link_is_its_path_and_line() {
        let linked = |url| linked(url, None);
        assert_eq!(linked("file:///work/nova/my%20notes.md"), Some(("/work/nova/my notes.md".to_owned(), None)));
        assert_eq!(linked("file://localhost/work/a.rs#L832-L836"), Some(("/work/a.rs".to_owned(), Some(832))));
        assert_eq!(linked("file:///work/a.rs#top"), Some(("/work/a.rs".to_owned(), None)));
        assert_eq!(linked("/work/nova/a.md#L3"), Some(("/work/nova/a.md".to_owned(), Some(3))), "codex's");
        assert_eq!(linked("https://example.com/a.md"), None);
        assert_eq!(linked("//example.com/a.md"), None, "a host's, without a scheme");
        assert_eq!(linked("docs/adr/"), None, "not from the root");
        assert_eq!(linked("file://gpu-box/work/a.rs"), None, "another host's");
        assert_eq!(linked("file:///work/%ff"), None, "not UTF-8");
        assert_eq!(linked("file:///work/%4"), None, "cut short");
    }

    #[test]
    fn a_link_in_a_file_is_from_its_folder() {
        let linked = |url| linked(url, Some("/work/nova/docs"));
        assert_eq!(linked("adr/0001.md#L2"), Some(("/work/nova/docs/adr/0001.md".to_owned(), Some(2))));
        assert_eq!(linked("../README.md"), Some(("/work/nova/README.md".to_owned(), None)));
        assert_eq!(linked("./adr/"), Some(("/work/nova/docs/adr/".to_owned(), None)));
        assert_eq!(linked("../../../../x"), Some(("/x".to_owned(), None)));
        assert_eq!(linked("/etc/hosts"), Some(("/etc/hosts".to_owned(), None)));
        assert_eq!(linked("file://gpu-box/a.md"), None);
        assert_eq!(linked("mailto:ops@example.com"), None);
        assert_eq!(linked("#usage"), None);
        assert_eq!(super::linked("adr/0001.md", None), None, "nothing to be from");
    }

    #[test]
    fn a_link_leads_to_a_file_or_a_page_and_words_say_which_they_name() {
        let file = |p: &str, l: Option<u32>| Named::File(p.into(), l);
        assert_eq!(leads("file:///tmp/my%20notes.md#L3"), Some(file("/tmp/my notes.md", Some(3))));
        assert_eq!(leads("docs/a%20b"), Some(file("docs/a b", None)));
        assert_eq!(leads("src/a.rs:12"), Some(file("src/a.rs", Some(12))));
        assert_eq!(leads("https://example.com/a"), Some(Named::Page("https://example.com/a".into())));
        assert_eq!(leads("mailto:ops@example.com"), Some(Named::Page("mailto:ops@example.com".into())));
        assert_eq!((leads("#usage"), leads(""), leads("file://gpu-box/a.md")), (None, None, None));
        let said = names("In `src/a.rs:12` and `ls`, [notes](file:///tmp/n.md), [site](https://example.com).\nAt `10.0.0.5:80`");
        assert_eq!(said.into_iter().collect::<Vec<_>>(), [
            ("10.0.0.5:80".to_owned(), Named::Page("http://10.0.0.5:80".into())),
            ("file:///tmp/n.md".to_owned(), file("/tmp/n.md", None)),
            ("src/a.rs:12".to_owned(), file("src/a.rs", Some(12))),
        ]);
    }

    #[test]
    fn a_file_is_where_it_was_used_or_in_the_folder_or_the_repository() {
        let dir = std::env::temp_dir().join(format!("named-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (path, text) in [("repo/app/src/chat.rs", ""), ("repo/app/a/mod.rs", ""), ("repo/app/b/mod.rs", ""), ("repo/README.md", ""), ("else/chat.rs", "")] {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let dir = dir.canonicalize().unwrap();
        let repo = dir.join("repo");
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&repo).status().unwrap().success());
        let find = |cwd: &str, path: &str, used: &[String]| {
            let out = std::process::Command::new("sh").args(["-c", FIND, "sh", cwd, path]).args(used).env("HOME", &dir).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            found(&String::from_utf8(out.stdout).unwrap())
        };
        let at = |p: &str| Found::At(format!("{}/{p}", dir.display()));
        let app = repo.join("app").display().to_string();
        assert_eq!(find(&app, "src/chat.rs", &[]), at("repo/app/src/chat.rs"));
        assert_eq!(find(&app, "README.md", &[]), at("repo/README.md"), "from the repository's top");
        assert_eq!(find(&app, "chat.rs", &[]), at("repo/app/src/chat.rs"), "the only one in it");
        assert_eq!(find(&app, "mod.rs", &[]), Found::Many(2));
        assert_eq!(find(&app, "hat.rs", &[]), Found::Nowhere, "a whole name");
        assert_eq!(find("/", "chat.rs", &[]), Found::Nowhere);
        assert_eq!(find("/no/such", "~/else", &[]), at("else/"));
        assert_eq!(find("/", &format!("{}/else/chat.rs", dir.display()), &[]), at("else/chat.rs"));
        // The one it had in hand comes first; one gone since doesn't.
        let call = |name: &str, said: String| Call { name: name.into(), said, ..Call::default() };
        let line = |c: Call| Line { id: String::new(), said: Said::Tools(vec![c]), at: 0 };
        let here = |p: &str| format!("{}/{p}", dir.display());
        let lines = [line(call("read", here("else/chat.rs"))), line(call("edit", here("gone/chat.rs"))), line(call("bash", here("no/chat.rs"))), line(call("read", here("else/hat.rs")))];
        let had = used(&lines, "chat.rs");
        assert_eq!(had, [here("gone/chat.rs"), here("else/chat.rs")]);
        assert_eq!(find(&app, "chat.rs", &had), at("else/chat.rs"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
