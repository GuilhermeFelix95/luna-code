//! Preferencias persistidas do usuario (tema, idioma, modelo, effort, permissao, rail, titulos).

use crate::{models::fallback_models, tokens::ThemeMode};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    PtBr,
    En,
}

pub const EFFORTS: [&str; 3] = ["low", "medium", "high"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UserPrefs {
    pub theme: ThemeMode,
    pub lang: Lang,
    pub models: HashMap<String, String>,
    pub effort: String,
    pub allow_all: bool,
    pub sidebar_rail: bool,
    pub last_cwd: Option<String>,
    /// Titulos personalizados de sessao (chave = `session_ref`).
    pub session_titles: HashMap<String, String>,
}

impl Default for UserPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            lang: Lang::PtBr,
            models: HashMap::new(),
            effort: "medium".into(),
            allow_all: false,
            sidebar_rail: false,
            last_cwd: None,
            session_titles: HashMap::new(),
        }
    }
}

impl UserPrefs {
    pub fn model_for(&self, cli: &str, available: &[String]) -> String {
        if let Some(saved) = self.models.get(cli)
            && (available.is_empty() || available.iter().any(|m| m == saved))
        {
            return saved.clone();
        }
        available
            .first()
            .cloned()
            .unwrap_or_else(|| fallback_models(cli)[0].clone())
    }

    pub fn set_model_for(&mut self, cli: &str, model: String) {
        self.models.insert(cli.to_string(), model);
    }

    pub fn load() -> Self {
        let Some(p) = prefs_path() else { return Self::default() };
        let Ok(raw) = fs::read_to_string(p) else { return Self::default() };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = prefs_path() else { return };
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(p, json);
        }
    }
}

fn prefs_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    base.map(|d| d.join("luna-code").join("prefs.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferencias_fazem_ida_e_volta_e_mantem_padroes() {
        let mut p = UserPrefs::default();
        assert_eq!(p.effort, "medium");
        assert_eq!(p.theme, ThemeMode::Dark);
        assert_eq!(p.lang, Lang::PtBr);
        assert!(!p.allow_all);
        p.set_model_for("claude", "opus".into());
        p.allow_all = true;
        p.effort = "high".into();
        p.theme = ThemeMode::Light;
        p.lang = Lang::En;
        let json = serde_json::to_string(&p).unwrap();
        let back: UserPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
    }
}
