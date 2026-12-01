//! Descoberta dos modelos atuais instalados em cada CLI (sem listas obsoletas fixas).

use std::{collections::HashMap, fs, path::PathBuf, process::Command};

pub fn fallback_models(cli: &str) -> Vec<String> {
    match cli {
        "claude" => vec!["sonnet", "opus", "haiku", "sonnet[1m]", "opus[1m]"]
            .into_iter()
            .map(String::from)
            .collect(),
        "codex" => vec!["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.1-terra", "gpt-6-luna"]
            .into_iter()
            .map(String::from)
            .collect(),
        "opencode" => vec!["opencode/beam-free", "opencode/deepseek-v4.1-flash-free"]
            .into_iter()
            .map(String::from)
            .collect(),
        "gemini" => vec!["gemini-2.5-pro", "gemini-2.5-flash"]
            .into_iter()
            .map(String::from)
            .collect(),
        _ => vec!["sonnet".into()],
    }
}

/// Descobre os modelos reais de cada CLI instalada (executado na thread de fundo).
pub fn discover_all() -> HashMap<String, Vec<String>> {
    let mut map = HashMap::new();
    map.insert("claude".into(), fallback_models("claude"));
    map.insert("codex".into(), discover_codex().unwrap_or_else(|| fallback_models("codex")));
    map.insert("opencode".into(), discover_opencode().unwrap_or_else(|| fallback_models("opencode")));
    map.insert("gemini".into(), fallback_models("gemini"));
    map
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

fn discover_codex() -> Option<Vec<String>> {
    let path = home_dir()?.join(".codex").join("models_cache.json");
    let raw = fs::read_to_string(path).ok()?;
    parse_codex_cache(&raw)
}

pub fn parse_codex_cache(raw: &str) -> Option<Vec<String>> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let arr = v.get("models")?.as_array()?;
    let slugs: Vec<String> = arr
        .iter()
        .filter_map(|m| m.get("slug").and_then(|s| s.as_str()).map(String::from))
        .collect();
    (!slugs.is_empty()).then_some(slugs)
}

fn discover_opencode() -> Option<Vec<String>> {
    let program = resolve_opencode();
    let mut cmd = Command::new(program);
    cmd.arg("models");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let models: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.contains('/'))
        .map(String::from)
        .collect();
    (!models.is_empty()).then_some(models)
}

fn resolve_opencode() -> PathBuf {
    if let Some(paths) = std::env::var_os("PATH") {
        let exts: &[&str] = if cfg!(windows) { &["exe", "cmd", "bat"] } else { &[""] };
        for dir in std::env::split_paths(&paths) {
            for ext in exts {
                let name = if ext.is_empty() { "opencode".into() } else { format!("opencode.{ext}") };
                let cand = dir.join(name);
                if cand.is_file() {
                    return cand;
                }
            }
        }
    }
    PathBuf::from("opencode")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrai_slugs_do_cache_do_codex() {
        let raw = r#"{"models":[{"slug":"gpt-6.2-sol"},{"slug":"gpt-6.2-astra"}]}"#;
        assert_eq!(parse_codex_cache(raw), Some(vec!["gpt-6.2-sol".into(), "gpt-6.2-astra".into()]));
    }
}
