//! The models a harness may be switched to on this computer, and how hard
//! each can think, for the phone and the Mac to choose from
//! (`docs/adr/0082`): as the harness itself lists them. Seen on pi 1.8.0,
//! codex 0.177.3 and agy 1.6.7, 2027-01-01.

use herdc_transcript::Harness;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};

/// A model to choose.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Model {
    /// What `/model` takes (agy's without its level).
    pub id: String,
    pub name: String,
    /// Whose it is: Pi's provider.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// How large its context is, or what it is for.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// How hard it can think, least first; none: not to be chosen.
    pub levels: Vec<String>,
}

/// How hard Pi lets a model think; the last two only where it says so.
const PI: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The models `h` lists, `home` the user's.
pub fn models(h: Harness, home: &Path) -> Result<Vec<Model>, String> {
    let read = |file: &str| std::fs::read_to_string(home.join(file)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).unwrap_or_default();
    match h {
        Harness::Pi => Ok(pi(&listed(&["pi", "--list-models"])?, &read(".pi/agent/models-store.json"), &read(".pi/agent/models.json")["providers"])),
        Harness::Codex => Ok(codex(&read(".codex/models_cache.json"))),
        Harness::Agy => Ok(agy(&listed(&["agy", "models"])?)),
        Harness::Claude => Err("its models can't be listed".into()),
    }
}

/// What `argv` prints, found where the user's shell finds it.
fn listed(argv: &[&str]) -> Result<String, String> {
    let argv = crate::exec::login_exec(argv.to_vec());
    let ran = Command::new(&argv[0]).args(&argv[1..]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if ran.status.success() { Ok(String::from_utf8_lossy(&ran.stdout).into_owned()) } else { Err(String::from_utf8_lossy(&ran.stderr).lines().last().unwrap_or("it lists none").to_owned()) }
}

/// Pi's table (`provider model context max-out thinking images`), each
/// with its levels as its two files say: the person's own over the store.
fn pi(table: &str, store: &Value, own: &Value) -> Vec<Model> {
    let mut levels = HashMap::new();
    for providers in [store, own] {
        for (provider, p) in providers.as_object().into_iter().flatten() {
            for m in p["models"].as_array().into_iter().flatten() {
                if let Some(id) = m["id"].as_str() {
                    levels.insert(format!("{provider}/{id}"), pi_levels(&m["thinkingLevelMap"]));
                }
            }
        }
    }
    let row = |l: &str| {
        let cells: Vec<&str> = l.split_whitespace().collect();
        let [group, name, context, _, thinks, _] = cells[..] else { return None };
        let id = format!("{group}/{name}");
        let levels = if thinks == "yes" { levels.get(&id).cloned().unwrap_or_else(|| pi_levels(&Value::Null)) } else { Vec::new() };
        Some(Model { id, name: name.to_owned(), group: group.to_owned(), about: context.to_owned(), levels })
    };
    table.lines().skip_while(|l| !l.starts_with("provider ")).skip(1).filter_map(row).collect()
}

/// Those of [`PI`] that `map` leaves: null, it has none such.
fn pi_levels(map: &Value) -> Vec<String> {
    PI.iter().enumerate().filter(|(i, l)| if *i < 5 { map.get(**l).is_none_or(|v| !v.is_null()) } else { map.get(**l).is_some_and(|v| !v.is_null()) }).map(|(_, l)| (*l).to_owned()).collect()
}

/// Codex's own cache of what it offers.
fn codex(cache: &Value) -> Vec<Model> {
    let words = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let of = |m: &Value| Model {
        id: words(&m["slug"]),
        name: words(&m["display_name"]),
        about: words(&m["description"]),
        levels: m["supported_reasoning_levels"].as_array().into_iter().flatten().map(|l| words(&l["effort"])).collect(),
        ..Model::default()
    };
    cache["models"].as_array().into_iter().flatten().filter(|m| m["visibility"] == "list").map(of).collect()
}

/// agy's `gemini-4-neon-high` as its model and its level, if it ends in one.
pub(crate) fn agy_level(id: &str) -> Option<(&str, &str)> {
    id.rsplit_once('-').filter(|(_, l)| AGY.contains(l))
}

/// How hard agy lets a model think.
const AGY: [&str; 4] = ["low", "medium", "high", "xhigh"];

/// agy's lines (`gemini-4-neon-high  Gemini Neon (High)`), a model once,
/// its levels together.
fn agy(lines: &str) -> Vec<Model> {
    let mut out: Vec<Model> = Vec::new();
    for (id, name) in lines.lines().filter_map(|l| l.split_once('\t')) {
        let (id, level) = agy_level(id).map_or((id, None), |(id, l)| (id, Some(l)));
        let name = if level.is_some() { name.rsplit_once(" (").map_or(name, |(n, _)| n) } else { name };
        let at = out.iter().position(|m| m.id == id).unwrap_or_else(|| {
            out.push(Model { id: id.to_owned(), name: name.trim().to_owned(), ..Model::default() });
            out.len() - 1
        });
        out[at].levels.extend(level.map(str::to_owned));
        out[at].levels.sort_by_key(|l| AGY.iter().position(|k| k == l));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pi_s_are_its_table_s_with_the_levels_its_files_leave_them() {
        let table = "provider      model        context  max-out  thinking  images\nlocal         deep/flash   262.1K   65.5K    yes       no    \nxai           grok         1M       384K     yes       yes   \nxai           asr          128K     16.4K    no        yes   \n";
        let store = json!({"xai": {"models": [{"id": "grok", "thinkingLevelMap": {"off": "none", "minimal": null, "xhigh": "xhigh", "max": null}}]}, "local": {"models": [{"id": "deep/flash", "thinkingLevelMap": {"max": "max"}}]}});
        let own = json!({"local": {"models": [{"id": "deep/flash"}]}});
        let got = pi(table, &store, &own);
        assert_eq!(got.iter().map(|m| (m.id.as_str(), m.about.as_str(), m.levels.join(" "))).collect::<Vec<_>>(), [
            ("local/deep/flash", "262.1K", "off minimal low medium high".to_owned()),
            ("xai/grok", "1M", "off low medium high xhigh".to_owned()),
            ("xai/asr", "128K", String::new()),
        ]);
        assert_eq!((got[0].group.as_str(), got[0].name.as_str()), ("local", "deep/flash"));
    }

    #[test]
    fn codex_s_are_those_it_shows() {
        let of = |slug: &str, shows: &str| json!({"slug": slug, "display_name": slug.to_uppercase(), "description": "Fast.", "visibility": shows, "supported_reasoning_levels": [{"effort": "low"}, {"effort": "max"}]});
        let got = codex(&json!({"models": [of("gpt-x", "list"), of("gpt-hidden", "hide")]}));
        assert_eq!(got, [Model { id: "gpt-x".into(), name: "GPT-X".into(), about: "Fast.".into(), levels: vec!["low".into(), "max".into()], ..Model::default() }]);
    }

    #[test]
    fn agy_s_levels_are_one_model_s() {
        let got = agy("Fetching available models...\ngemini-4-neon-high\tGemini Neon (High)\ngemini-4-neon-xhigh\tGemini Neon (XHigh)\ngemini-4-neon-low\tGemini Neon (Low)\ngemini-pro-orchestrator\tGemini Pro (Orchestrator)\n");
        assert_eq!(got.iter().map(|m| (m.id.as_str(), m.name.as_str(), m.levels.join(" "))).collect::<Vec<_>>(), [
            ("gemini-4-neon", "Gemini Neon", "low high xhigh".to_owned()),
            ("gemini-pro-orchestrator", "Gemini Pro (Orchestrator)", String::new()),
        ]);
    }
}
