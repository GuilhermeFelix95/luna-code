//! Preferencias visuais do usuario (tema, idioma e rail da sidebar).
//! Titulo, modelo, effort, modo de permissao, ordem e workspace ativo ficam no daemon.

use crate::tokens::{ThemeMode, RIGHT_PANEL_DEFAULT_WIDTH, RIGHT_PANEL_MAX_WIDTH, RIGHT_PANEL_MIN_WIDTH};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    #[default]
    PtBr,
    En,
}

fn default_right_width() -> f32 {
    RIGHT_PANEL_DEFAULT_WIDTH
}

/// Chaves de notificação começam ligadas (P13). Prefs antigas, sem os campos, herdam `true`.
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UserPrefs {
    pub theme: ThemeMode,
    pub lang: Lang,
    pub sidebar_rail: bool,
    #[serde(default = "default_right_width")]
    pub right_width: f32,
    /// Configurações > Notificações > "Toast do Windows" (P13).
    #[serde(default = "default_true")]
    pub notify_toast: bool,
    /// Configurações > Notificações > "Som da Luna" (P13).
    #[serde(default = "default_true")]
    pub notify_sound: bool,
    /// Configurações > Computer Use: desligado por padrão; quando desligado só roda via `/luna-computer`.
    #[serde(default)]
    pub computer_use: bool,
}

impl Default for UserPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            lang: Lang::PtBr,
            sidebar_rail: false,
            right_width: RIGHT_PANEL_DEFAULT_WIDTH,
            notify_toast: true,
            notify_sound: true,
            computer_use: false,
        }
    }
}

impl UserPrefs {
    pub fn load() -> Self {
        let Some(p) = prefs_path() else { return Self::default() };
        let Ok(raw) = fs::read_to_string(p) else { return Self::default() };
        let mut prefs: Self = serde_json::from_str(&raw).unwrap_or_default();
        prefs.right_width = prefs.right_width.clamp(RIGHT_PANEL_MIN_WIDTH, RIGHT_PANEL_MAX_WIDTH);
        prefs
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
    let dir_name = if cfg!(debug_assertions) || std::env::var("LUNA_DEV").ok().as_deref() == Some("1") {
        "luna-code-dev"
    } else {
        "luna-code"
    };
    base.map(|d| d.join(dir_name).join("prefs.json"))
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
        assert!(p.notify_toast && p.notify_sound, "chaves de notificação começam ligadas");
        p.theme = ThemeMode::Light;
        p.lang = Lang::En;
        p.sidebar_rail = true;
        p.notify_toast = false;
        p.notify_sound = false;
        let json = serde_json::to_string(&p).unwrap();
        let back: UserPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
    }

    #[test]
    fn prefs_antigas_sem_notificacoes_ligam_as_duas_chaves() {
        let antigo = r#"{"theme":"dark","lang":"pt_br","sidebar_rail":false,"right_width":320.0}"#;
        let back: UserPrefs = serde_json::from_str(antigo).unwrap();
        assert!(back.notify_toast);
        assert!(back.notify_sound);
    }

    #[test]
    fn notificacoes_gravadas_desligadas_sao_lidas_como_estao() {
        let gravado = r#"{"notify_toast":false,"notify_sound":true}"#;
        let back: UserPrefs = serde_json::from_str(gravado).unwrap();
        assert!(!back.notify_toast);
        assert!(back.notify_sound);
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
