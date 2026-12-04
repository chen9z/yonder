//! What the owner may type on WeChat as a command (`/new`, `/stop`): which
//! are Yonder's own, which go to the bot's harness and as what, and what
//! its screen showed after, for the answer. Only commands that finish by
//! themselves go to a harness, and only while it is not working; one that
//! opens a menu is closed again (Esc). Pi's were tried on pi 1.7.0, codex's
//! on codex 0.172.0 (2026-11-30): codex's `/new` asks which worktree in a
//! Git repository, so `/clear` is typed instead. agy's (1.5.22, 2026-12-03):
//! its `/clear` starts a new conversation; its `/model <name>` keeps the
//! model as its default too.

/// The program a bot runs, as `hc ls` says (`agent`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Harness {
    Pi,
    Codex,
    Agy,
    Other,
}

impl Harness {
    pub fn name(self) -> &'static str {
        match self {
            Harness::Pi => "pi",
            Harness::Codex => "codex",
            Harness::Agy => "agy",
            Harness::Other => "its harness",
        }
    }

    pub fn of(agent: Option<&str>) -> Harness {
        match agent.map(|a| a.rsplit('/').next().unwrap_or(a)) {
            Some("pi") => Harness::Pi,
            Some("codex") => Harness::Codex,
            Some("agy" | "antigravity") => Harness::Agy,
            _ => Harness::Other,
        }
    }
}

/// A command: `/name args`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// Lower case, without the `/`.
    pub name: String,
    pub args: String,
}

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.args.is_empty() {
            write!(f, "/{}", self.name)
        } else {
            write!(f, "/{} {}", self.name, self.args)
        }
    }
}

/// The longest arguments a command takes.
const MAX_ARGS: usize = 200;

/// `text` as a command: one line, `/` then a word of `a-z`, `0-9` and
/// `-`, then arguments. `/tmp/x` is a word with a `/` in it: a message.
pub fn parse(text: &str) -> Option<Command> {
    let text = text.trim();
    let rest = text.strip_prefix('/')?;
    if text.contains('\n') {
        return None;
    }
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let name = name.to_ascii_lowercase();
    let word = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    word.then(|| Command {
        name,
        args: args.trim().to_owned(),
    })
}

/// What to do with a command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    Help,
    /// Whether it works, where, and its screen's status line.
    Status,
    /// Interrupt its turn.
    Stop,
    /// Type `text` while it is not working; answer `done` if it is said,
    /// else what its screen showed.
    Type {
        text: String,
        done: Option<&'static str>,
    },
    Refuse(String),
}

/// What `c` is for a bot running `h`.
pub fn plan(c: &Command, h: Harness) -> Plan {
    let typed = |text: String| Plan::Type { text, done: None };
    let bare = c.args.is_empty();
    if c.args.len() > MAX_ARGS || c.args.chars().any(char::is_control) {
        return Plan::Refuse(format!(
            "/{}: arguments of at most {MAX_ARGS} characters, on one line",
            c.name
        ));
    }
    match (c.name.as_str(), h) {
        ("help", _) => Plan::Help,
        ("status", _) if bare => Plan::Status,
        ("stop", _) if bare => Plan::Stop,
        ("new", Harness::Pi) if bare => Plan::Type {
            text: "/new".into(),
            done: Some("new session started"),
        },
        ("new" | "clear", Harness::Codex | Harness::Agy) if bare => Plan::Type {
            text: "/clear".into(),
            done: Some("new session started"),
        },
        ("compact", Harness::Pi) => typed(c.to_string()),
        ("compact", Harness::Codex | Harness::Agy) if bare => typed("/compact".into()),
        ("model", Harness::Pi | Harness::Codex | Harness::Agy) | ("thinking", Harness::Pi)
            if !bare =>
        {
            typed(c.to_string())
        }
        ("model", Harness::Pi | Harness::Codex | Harness::Agy) | ("thinking", Harness::Pi) => {
            Plan::Refuse(format!(
                "/{} opens a menu, which WeChat cannot use: say which, as /{} <name>",
                c.name, c.name
            ))
        }
        ("session" | "reload", Harness::Pi) if bare => typed(c.to_string()),
        _ => Plan::Refuse(format!("{c} is not a command here; /help lists them")),
    }
}

/// The commands for a bot running `h`.
pub fn help(bot: &str, h: Harness) -> String {
    let mut lines = vec![
        format!("Commands for {bot} (anything else is a message to it):"),
        "/stop  stop what it is doing".into(),
        "/status  whether it works, its model and context".into(),
    ];
    match h {
        Harness::Pi => lines.extend([
            "/new  a new session".into(),
            "/compact [how]  compact its context".into(),
            "/model <name>  another model, for this session".into(),
            "/thinking <level>  off, minimal, low, medium, high, xhigh".into(),
            "/session  this session's numbers".into(),
            "/reload  read its skills, prompts and context files again".into(),
        ]),
        Harness::Codex => lines.extend([
            "/new  a new session".into(),
            "/compact  compact its context".into(),
            "/model <name> [--reasoning=high]  another model, for this session (low reasoning unless said)".into(),
        ]),
        Harness::Agy => lines.extend([
            "/new  a new session".into(),
            "/compact  compact its context".into(),
            "/model <name>  another model, kept as agy's default".into(),
        ]),
        Harness::Other => lines.push("(its program takes no other commands from here)".into()),
    }
    lines.join("\n")
}

/// Whether `line` is the edge of pi's input field: `────`, or
/// `── ⠼ Working ──` while it works.
fn rule(line: &str) -> bool {
    line.trim_start().starts_with('─')
}

/// `screen` split where its input field starts: what is above, and the
/// field with what is below it (pi: from the second last rule; codex:
/// from its last `›` line; else the last three lines).
fn split(screen: &str) -> (Vec<&str>, Vec<&str>) {
    let lines: Vec<&str> = screen.lines().collect();
    let rules: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| rule(l))
        .map(|(i, _)| i)
        .collect();
    let at = match rules.as_slice() {
        [.., top, _] => *top,
        _ => match lines.iter().rposition(|l| l.trim_start().starts_with('›')) {
            Some(at) => at,
            None => lines.len().saturating_sub(3),
        },
    };
    (lines[..at].to_vec(), lines[at..].to_vec())
}

/// Whether `screen` shows a menu waiting for a choice: pi's "Enter to
/// select · … · Escape/Ctrl+C to cancel", codex's "enter select · esc back".
pub fn menu(screen: &str) -> bool {
    let tail: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
    tail.iter().rev().take(6).any(|l| {
        let l = l.to_lowercase();
        l.contains("esc") && (l.contains("select") || l.contains("confirm"))
    })
}

/// The most a command's answer says of its screen.
const MAX_SAID: usize = 1500;

/// What `now` shows above the input field that `before` did not (each line
/// as often as it is new), the typed command itself left out.
pub fn said(before: &str, now: &str, typed: &str) -> Vec<String> {
    let mut old: Vec<String> = split(before)
        .0
        .iter()
        .map(|l| l.trim().to_owned())
        .collect();
    let mut new = Vec::new();
    for line in split(now).0 {
        let line = line.trim();
        if line.is_empty() || line == typed || rule(line) {
            continue;
        }
        match old.iter().position(|o| o == line) {
            Some(i) => {
                old.remove(i);
            }
            None => new.push(line.to_owned()),
        }
    }
    // The last of it, if long.
    let mut size = 0;
    let keep = new.iter().rev().take_while(|l| {
        size += l.len() + 1;
        size <= MAX_SAID
    });
    let mut kept: Vec<String> = keep.cloned().collect();
    kept.reverse();
    kept
}

/// The answer to command `c` (typed as `typed`) from what its screen
/// showed after: `done` (unless it said an error, `■` or `Error`), else
/// what it said, else that it was done; `going` when it had not finished.
pub fn answer(c: &Command, said: &[String], done: Option<&str>, going: bool) -> String {
    let error = said
        .iter()
        .any(|l| l.starts_with('■') || l.starts_with("Error"));
    let mut text = match (done, said.is_empty()) {
        (Some(done), _) if !error => format!("{c}: {done}"),
        (_, true) => format!("{c}: done"),
        (_, false) => format!("{c}:\n{}", said.join("\n")),
    };
    if going {
        text.push_str("\n(still going; /status says more)");
    }
    text
}

/// What `/status` says: `state` from hc, and the status line below the
/// input field on `screen`, spaces squeezed.
pub fn status(
    bot: &str,
    address: &str,
    agent: Option<&str>,
    state: Option<&str>,
    screen: &str,
    waiting: usize,
) -> String {
    let mut text = format!(
        "{bot}: {} in {address} ({})",
        state.unwrap_or("running"),
        agent.unwrap_or("?")
    );
    let (_, below) = split(screen);
    for line in below
        .iter()
        .skip(1)
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
    {
        if !line.is_empty() && !rule(&line) && !line.contains("for shortcuts") {
            text.push('\n');
            text.push_str(&line);
        }
    }
    if waiting > 0 {
        text.push_str(&format!("\n{waiting} waiting to be delivered"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(text: &str) -> Command {
        parse(text).unwrap()
    }

    #[test]
    fn commands_are_a_slash_and_a_word() {
        assert_eq!(
            parse(" /New "),
            Some(Command {
                name: "new".into(),
                args: String::new()
            })
        );
        assert_eq!(
            parse("/model  gpt-6.2-sol --reasoning=high"),
            Some(Command {
                name: "model".into(),
                args: "gpt-6.2-sol --reasoning=high".into()
            })
        );
        for not in [
            "new",
            "/",
            "/tmp/x 看看",
            "/new\nand more",
            "看 /new",
            "/新",
        ] {
            assert_eq!(parse(not), None, "{not}");
        }
        assert_eq!(
            c("/compact keep the plan").to_string(),
            "/compact keep the plan"
        );
    }

    #[test]
    fn each_harness_takes_what_finishes_by_itself() {
        let typed = |t: &str| Plan::Type {
            text: t.into(),
            done: None,
        };
        let new = |t: &str| Plan::Type {
            text: t.into(),
            done: Some("new session started"),
        };
        assert_eq!(plan(&c("/new"), Harness::Pi), new("/new"));
        // codex's /new asks which worktree in a Git repository.
        assert_eq!(plan(&c("/new"), Harness::Codex), new("/clear"));
        assert_eq!(plan(&c("/clear"), Harness::Codex), new("/clear"));
        assert_eq!(
            plan(&c("/compact keep the plan"), Harness::Pi),
            typed("/compact keep the plan")
        );
        assert_eq!(plan(&c("/compact"), Harness::Codex), typed("/compact"));
        assert_eq!(
            plan(&c("/model gpt-6.2-sol"), Harness::Codex),
            typed("/model gpt-6.2-sol")
        );
        assert_eq!(
            plan(&c("/thinking low"), Harness::Pi),
            typed("/thinking low")
        );
        assert_eq!(plan(&c("/session"), Harness::Pi), typed("/session"));
        assert_eq!(plan(&c("/new"), Harness::Agy), new("/clear"));
        assert_eq!(plan(&c("/compact"), Harness::Agy), typed("/compact"));
        assert_eq!(
            plan(&c("/model flash"), Harness::Agy),
            typed("/model flash")
        );
        for own in ["/stop", "/status", "/help"] {
            for h in [Harness::Pi, Harness::Codex, Harness::Agy, Harness::Other] {
                assert!(
                    matches!(plan(&c(own), h), Plan::Stop | Plan::Status | Plan::Help),
                    "{own} {h:?}"
                );
            }
        }
        // A menu, something else's, or nothing known.
        for (text, h) in [
            ("/model", Harness::Pi),
            ("/thinking", Harness::Pi),
            ("/resume", Harness::Pi),
            ("/thinking low", Harness::Codex),
            ("/new", Harness::Other),
            ("/compact", Harness::Other),
            ("/new now", Harness::Pi),
            ("/quit", Harness::Pi),
            ("/compact keep it", Harness::Agy),
            ("/model", Harness::Agy),
        ] {
            assert!(matches!(plan(&c(text), h), Plan::Refuse(_)), "{text} {h:?}");
        }
        assert!(matches!(
            plan(&c(&format!("/model {}", "x".repeat(201))), Harness::Pi),
            Plan::Refuse(_)
        ));
        assert!(
            help("nova", Harness::Codex).contains("/model <name>")
                && !help("nova", Harness::Codex).contains("/thinking")
        );
        assert_eq!(
            (
                Harness::of(Some("pi")),
                Harness::of(Some("/opt/bin/codex")),
                Harness::of(Some("claude")),
                Harness::of(None)
            ),
            (Harness::Pi, Harness::Codex, Harness::Other, Harness::Other)
        );
        assert_eq!(Harness::of(Some("antigravity")), Harness::Agy);
    }

    /// Pi's screens around `/thinking low`, `/model` and its status line,
    /// as hc read showed them (2026-11-30), cut down.
    const PI_BEFORE: &str = " Status: Inactive\n\n────────────\n\n────────────\n/tmp/example\n0.0%/400k (auto)        (magpie) remote/claude-opus-5-5 • high\n";
    const PI_AFTER: &str = " Status: Inactive\n Thinking level: low\n────────────\n\n────────────\n/tmp/example\n0.0%/400k (auto)        (magpie) remote/claude-opus-5-5 • low\n";
    const PI_MENU: &str = " Status: Inactive\n> nonexistent-xyz\n  No matching models\n  Enter to select · Ctrl+S to set as default · Escape/Ctrl+C to cancel\n────────────\n/tmp/example\n0.0%/400k (auto)\n";
    /// codex's, around `/model x` (an error) and `/compact` going on.
    const CODEX_BEFORE: &str = "  Credits:  32149 credits\n\n› Ask Codex to do anything\n\n  GPT-6.2-Sol high · /tmp/example\n  ← for agents · ? for shortcuts\n";
    const CODEX_AFTER: &str = "  Credits:  32149 credits\n■ Model 'x' is unavailable. Use /model to see available models.\n\n› Ask Codex to do anything\n\n  GPT-6.2-Sol high · /tmp/example\n  ← for agents · ? for shortcuts\n";
    const CODEX_MENU: &str = "  Select Model and Effort\n› 1. GPT-6.2-Sol (current)  Fast\n  2. GPT-6.2-Astra\n↓\n  enter select · esc back\n";

    #[test]
    fn answers_are_what_the_screen_shows_new() {
        assert_eq!(
            said(PI_BEFORE, PI_AFTER, "/thinking low"),
            ["Thinking level: low"]
        );
        assert_eq!(
            said(CODEX_BEFORE, CODEX_AFTER, "/model x"),
            ["■ Model 'x' is unavailable. Use /model to see available models."]
        );
        assert!(said(PI_BEFORE, PI_BEFORE, "/new").is_empty());
        // A line shown again is new again; the command itself is not.
        assert_eq!(
            said("a\n────\n\n────\n", "a\n/x\na\nb\n────\n\n────\n", "/x"),
            ["a", "b"]
        );
        let long: String =
            (0..400).map(|i| format!("line {i}\n")).collect::<String>() + "────\n\n────\n";
        let kept = said("", &long, "/session");
        assert!(
            kept.iter().map(|l| l.len() + 1).sum::<usize>() <= MAX_SAID
                && kept.last().map(String::as_str) == Some("line 399")
        );
        assert!(menu(PI_MENU) && menu(CODEX_MENU) && !menu(PI_AFTER) && !menu(CODEX_AFTER));
        assert!(!menu(
            "Compacting context (1s • esc to interrupt)\n› Ask Codex"
        ));
        let new = c("/new");
        assert_eq!(
            answer(
                &new,
                &["✓ New session started".into()],
                Some("new session started"),
                false
            ),
            "/new: new session started"
        );
        assert_eq!(
            answer(
                &new,
                &["■ '/clear' is disabled while a task is in progress.".into()],
                Some("x"),
                false
            ),
            "/new:\n■ '/clear' is disabled while a task is in progress."
        );
        assert_eq!(
            answer(
                &c("/thinking low"),
                &["Thinking level: low".into()],
                None,
                false
            ),
            "/thinking low:\nThinking level: low"
        );
        assert_eq!(
            answer(&c("/compact"), &[], None, true),
            "/compact: done\n(still going; /status says more)"
        );
        assert_eq!(
            status("nova", "t8", Some("pi"), Some("idle"), PI_AFTER, 0),
            "nova: idle in t8 (pi)\n/tmp/example\n0.0%/400k (auto) (magpie) remote/claude-opus-5-5 • low"
        );
        assert_eq!(
            status(
                "nova",
                "t9",
                Some("codex"),
                Some("working"),
                CODEX_BEFORE,
                2
            ),
            "nova: working in t9 (codex)\nGPT-6.2-Sol high · /tmp/example\n2 waiting to be delivered"
        );
    }
}
