//! What a worker or a bot runs in, on which model and how hard that is to
//! think, read of its definition and written in it (ADR 0087): each harness
//! has its own words for it, among its `args`.

use serde::{Deserialize, Serialize};
use toml::Spanned;
use yonder_model::BotDef;

use crate::exec;

/// As a person chooses it, of what `yonder models` lists.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Runs {
    pub harness: String,
    /// Without agy's level; empty: the harness's own.
    pub model: String,
    /// Empty: not said.
    pub level: String,
}

const CODEX: &str = "model_reasoning_effort=";

/// `args` without what they say of how hard to think, and that.
fn parted(harness: &str, args: &[String]) -> (Vec<String>, String) {
    let flags: &[&str] = match harness {
        "pi" => &["--thinking"],
        "agy" => &["--effort"],
        "codex" => &["-c", "--config"],
        _ => &[],
    };
    let said = |v: &str| if harness == "codex" { v.strip_prefix(CODEX).map(|l| l.trim_matches(['"', '\'']).to_owned()) } else { Some(v.to_owned()) };
    let (mut rest, mut level, mut at) = (Vec::new(), String::new(), 0);
    while let Some(arg) = args.get(at) {
        let alone = args.get(at + 1).filter(|_| flags.contains(&arg.as_str())).and_then(|v| said(v));
        let joined = flags.iter().find_map(|f| arg.strip_prefix(f)?.strip_prefix('=').and_then(said));
        at += if alone.is_some() { 2 } else { 1 };
        match alone.or(joined) {
            Some(l) => level = l,
            None => rest.push(arg.clone()),
        }
    }
    (rest, level)
}

/// What `def` says.
pub fn of(def: &BotDef) -> Runs {
    let harness = exec::program(&def.harness).to_owned();
    let (_, mut level) = parted(&harness, &def.args);
    let mut model = def.model.clone().unwrap_or_default();
    if harness == "agy"
        && let Some((name, its)) = crate::models::agy_level(&model)
    {
        // (Its args say it over its model's name.)
        level = if level.is_empty() { its.to_owned() } else { level };
        model = name.to_owned();
    }
    Runs { harness, model, level }
}

#[derive(Deserialize)]
struct At {
    harness: Spanned<String>,
    model: Option<Spanned<String>>,
    args: Option<Spanned<Vec<String>>>,
}

fn quoted(s: &str) -> String {
    if s.contains('"') && !s.contains('\'') && !s.contains(char::is_control) { format!("'{s}'") } else { serde_json::Value::from(s).to_string() }
}

/// `text` (a definition) running as `to` says, all else as it was written.
/// Another harness's args go: they are not this one's.
pub fn with(text: &str, to: &Runs) -> Result<String, String> {
    if !["pi", "codex", "agy"].contains(&to.harness.as_str()) || to.model.is_empty() {
        return Err("give pi, codex or agy, and a model of its".into());
    }
    let at: At = toml::from_str(text).map_err(|e| e.message().to_owned())?;
    let same = exec::program(at.harness.as_ref()) == to.harness;
    let was = at.args.as_ref().map(|a| a.as_ref().clone()).unwrap_or_default();
    let mut args = if same { parted(&to.harness, &was).0 } else { Vec::new() };
    let mut model = to.model.clone();
    match (to.harness.as_str(), to.level.as_str()) {
        (_, "") => {}
        ("pi", l) => args.extend(["--thinking".into(), l.into()]),
        ("codex", l) => args.extend(["-c".into(), format!("{CODEX}\"{l}\"")]),
        (_, l) => model = format!("{model}-{l}"),
    }
    let args = (!args.is_empty()).then(|| format!("[{}]", args.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(", ")));

    // From the last to the first: what is before stays where it was. A new
    // line goes under the harness's, lined up as that is.
    let h = at.harness.span();
    let line = text[..h.start].rfind('\n').map_or(0, |n| n + 1);
    let end = |from: usize| text[from..].find('\n').map_or(text.len(), |n| from + n);
    let under = end(h.end);
    let new = |key: &str, value: &str| {
        let gap = text[line..h.start].strip_prefix("harness").unwrap_or(" = ");
        let wide = if gap.starts_with("  ") { "harness".len() } else { 0 };
        (under..under, format!("\n{key:<wide$}{gap}{value}"))
    };
    let mut edits = Vec::new();
    match (at.args.as_ref().map(Spanned::span), &args) {
        (Some(s), Some(a)) => edits.push((s, a.clone())),
        (Some(s), None) => {
            let from = text[..s.start].rfind('\n').map_or(0, |n| n + 1);
            edits.push((from..(end(s.end) + 1).min(text.len()), String::new()));
        }
        (None, Some(a)) => edits.push(new("args", a)),
        (None, None) => {}
    }
    match at.model.as_ref().map(Spanned::span) {
        Some(s) => edits.push((s, quoted(&model))),
        None => edits.push(new("model", &quoted(&model))),
    }
    if !same {
        edits.push((h, quoted(&to.harness)));
    }
    edits.sort_by_key(|(at, _)| std::cmp::Reverse(at.start));
    let mut out = text.to_owned();
    for (at, words) in edits {
        out.replace_range(at, &words);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::{self, Kind};

    fn runs(harness: &str, model: &str, level: &str) -> Runs {
        Runs { harness: harness.into(), model: model.into(), level: level.into() }
    }

    fn read(text: &str) -> Runs {
        of(&bot::read(Kind::Bot, "nova", text).0.unwrap_or_else(|| panic!("{text}")))
    }

    const PI: &str = "name        = \"nova\"\ndescription = \"leads\"\nharness     = \"pi\"\nmodel       = \"local/a/B-30\"  # here\nargs        = [\"--no-skills\", \"--thinking\", \"low\"]\n# Not a secret.\nvars = { ID = \"nova\" }\nkeep        = true\n";

    #[test]
    fn what_it_runs_on_is_written_and_the_rest_left() {
        assert_eq!(read(PI), runs("pi", "local/a/B-30", "low"));
        let to = runs("pi", "x/c", "high");
        let now = with(PI, &to).unwrap();
        assert_eq!(now, PI.replace("local/a/B-30", "x/c").replace("\"low\"", "\"high\""));
        assert_eq!(read(&now), to);

        // In another: its own words, and none of the one before.
        let to = runs("codex", "gpt-x", "medium");
        let now = with(PI, &to).unwrap();
        assert_eq!(now, PI.replace("\"pi\"", "\"codex\"").replace("local/a/B-30", "gpt-x").replace("[\"--no-skills\", \"--thinking\", \"low\"]", "[\"-c\", 'model_reasoning_effort=\"medium\"']"));
        assert_eq!(read(&now), to);

        // agy's is in the model's name; with nothing left to say, no args.
        let to = runs("agy", "gemini-x", "high");
        let now = with(PI, &to).unwrap();
        assert!(now.contains("model       = \"gemini-x-high\"  # here\n# Not a secret.\n"), "{now}");
        assert_eq!(read(&now), to);
        assert_eq!(read(&now.replace("# Not a secret.", "args = [\"--effort=low\"]")).level, "low");
    }

    #[test]
    fn what_it_did_not_say_goes_under_its_harness() {
        let bare = "name = \"nova\"\ndescription = \"leads\"\nharness     = \"/opt/bin/pi\"\n\n[vars]\nMODEL = \"not it\"\n";
        assert_eq!(read(bare), runs("pi", "", ""));
        let to = runs("pi", "x/c", "high");
        let now = with(bare, &to).unwrap();
        assert!(now.contains("harness     = \"/opt/bin/pi\"\nmodel       = \"x/c\"\nargs        = [\"--thinking\", \"high\"]\n\n[vars]\nMODEL = \"not it\"\n"), "{now}");
        assert_eq!(read(&now), to);
        // One that thinks no harder or less: nothing of it.
        assert_eq!(read(&with(&now, &runs("pi", "x/asr", "")).unwrap()), runs("pi", "x/asr", ""));
        // The last line, without its end; args over several.
        let odd = "name = \"nova\"\ndescription = \"leads\"\nargs = [\n  \"--thinking\", # how hard\n  \"low\",\n]\nharness = \"pi\"";
        assert_eq!(read(&with(odd, &to).unwrap()), to);
        assert_eq!(read(&with(odd, &runs("agy", "g", "low")).unwrap()), runs("agy", "g", "low"));
        assert!(with(PI, &runs("claude", "x", "")).is_err() && with(PI, &runs("pi", "", "")).is_err() && with("name = ", &to).is_err());
    }
}
