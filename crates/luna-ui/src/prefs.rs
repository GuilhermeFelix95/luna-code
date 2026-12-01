//! Preferencias visuais do usuario (tema, idioma e rail da sidebar).
//! Titulo, modelo, effort, modo de permissao, ordem e workspace ativo ficam no daemon.

use crate::tokens::ThemeMode;
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    PtBr,
    En,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct UserPrefs {
    pub theme: ThemeMode,
    pub lang: Lang,
    pub sidebar_rail: bool,
}

impl UserPrefs {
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
        assert_eq!(p.theme, ThemeMode::Dark);
        assert_eq!(p.lang, Lang::PtBr);
        assert!(!p.sidebar_rail);
        p.theme = ThemeMode::Light;
        p.lang = Lang::En;
        p.sidebar_rail = true;
        let json = serde_json::to_string(&p).unwrap();
        let back: UserPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn ignora_campos_legados_de_prefs_antigo() {
        let legacy = r#"{"theme":"light","lang":"en","sidebar_rail":true,"allow_all":true,"effort":"high"}"#;
        let back: UserPrefs = serde_json::from_str(legacy).unwrap();
        assert_eq!(back.theme, ThemeMode::Light);
        assert_eq!(back.lang, Lang::En);
        assert!(back.sidebar_rail);
    }
}
