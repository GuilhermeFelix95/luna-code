//! Tokens visuais da UI (`specs/ui/tokens.md`). Suporta Dark AMOLED e Light.

use gpui::{hsla, point, px, rgb, rgba, BoxShadow, Hsla, Pixels};
use luna_protocol::State;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg_base: Hsla,
    pub bg_surface: Hsla,
    pub bg_surface_elevated: Hsla,
    pub bg_code_block: Hsla,
    pub border_subtle: Hsla,
    pub border_hover: Hsla,
    pub text_primary: Hsla,
    pub text_bold_accent: Hsla,
    pub text_primary_fg: Hsla,
    pub text_muted: Hsla,
    pub text_subtle: Hsla,
    pub status_working: Hsla,
    pub status_permission: Hsla,
    pub status_idle: Hsla,
    pub status_error: Hsla,
    pub perm_border: Hsla,
    pub allow_all_bg: Hsla,
    pub allow_all_text: Hsla,
    pub modal_backdrop: Hsla,
    /// Linha selecionada no painel Git (`tokens.md` §4.1).
    pub bg_selection: Hsla,
    /// Borda de ação destrutiva por linha ou botão (`tokens.md` §4.1, 50%).
    pub error_border: Hsla,
}

impl Palette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            bg_base: rgb(0x000000).into(),
            bg_surface: rgb(0x0A0B0E).into(),
            bg_surface_elevated: rgb(0x12141A).into(),
            bg_code_block: rgb(0x040507).into(),
            border_subtle: rgba(0xFFFFFF14).into(),
            border_hover: rgba(0xFFFFFF2E).into(),
            text_primary: rgb(0xEEF3F8).into(),
            text_bold_accent: rgb(0x7DD3FC).into(),
            text_primary_fg: rgb(0x050608).into(),
            text_muted: rgb(0x848E9F).into(),
            text_subtle: rgb(0x505866).into(),
            status_working: rgb(0xEAB308).into(),
            status_permission: rgb(0xF97316).into(),
            status_idle: rgb(0x22C55E).into(),
            status_error: rgb(0xEF4444).into(),
            perm_border: rgba(0xF9731673).into(),
            allow_all_bg: rgba(0xF9731624).into(),
            allow_all_text: rgb(0xFDBA74).into(),
            modal_backdrop: rgba(0x000000BD).into(),
            bg_selection: rgba(0xEEF3F829).into(),
            error_border: rgba(0xEF444480).into(),
        }
    }

    pub fn light() -> Self {
        Self {
            bg_base: rgb(0xF6F8FA).into(),
            bg_surface: rgb(0xFFFFFF).into(),
            bg_surface_elevated: rgb(0xEAEFF4).into(),
            bg_code_block: rgb(0xEEF2F6).into(),
            border_subtle: rgba(0x0F172A1A).into(),
            border_hover: rgba(0x0F172A38).into(),
            text_primary: rgb(0x0F172A).into(),
            text_bold_accent: rgb(0x0F172A).into(),
            text_primary_fg: rgb(0xF8FAFC).into(),
            text_muted: rgb(0x475569).into(),
            text_subtle: rgb(0x64748B).into(),
            status_working: rgb(0xCA8A04).into(),
            status_permission: rgb(0xEA580C).into(),
            status_idle: rgb(0x16A34A).into(),
            status_error: rgb(0xDC2626).into(),
            perm_border: rgba(0xEA580C73).into(),
            allow_all_bg: rgba(0xEA580C1F).into(),
            allow_all_text: rgb(0xC2410C).into(),
            modal_backdrop: rgba(0x0F172A7A).into(),
            // Sem valor Light na spec (Decisões 4): mesma regra do Dark, text-primary Light a 16%.
            bg_selection: rgba(0x0F172A29).into(),
            error_border: rgba(0xDC262680).into(),
        }
    }

    pub fn status_color(&self, state: State) -> Hsla {
        match state {
            State::Working => self.status_working,
            State::WaitingPermission => self.status_permission,
            State::Idle => self.status_idle,
            State::Error => self.status_error,
        }
    }
}

pub const TEXT_PRIMARY: u32 = 0xEEF3F8;
pub const TEXT_SUBTLE: u32 = 0x505866;
pub const SELECTION_BG: u32 = 0xEEF3F828;

pub const SIDEBAR_WIDTH: Pixels = px(204.);
pub const SIDEBAR_RAIL_WIDTH: Pixels = px(44.);
pub const RIGHT_PANEL_DEFAULT_WIDTH: f32 = 320.0;
pub const RIGHT_PANEL_MIN_WIDTH: f32 = 220.0;
pub const RIGHT_PANEL_MAX_WIDTH: f32 = 560.0;
/// Fração da janela que o painel sobreposto (estreita) pode ocupar (`ui/design.md` Decisões 20).
pub const RIGHT_PANEL_OVERLAY_MAX_RATIO: f32 = 0.9;
/// Largura da alça de redimensionar o painel direito (px).
pub const RIGHT_RESIZE_HANDLE_WIDTH: f32 = 5.0;
pub const CHAT_MAX_WIDTH: Pixels = px(680.);
/// Chat nunca abaixo de ~360 px na janela larga (`ui/design.md` P12).
pub const CHAT_MIN_WIDTH: f32 = 360.0;
/// Janela até esta largura (px) é estreita; a partir de 928 px é larga (`ui/design.md` Decisões 2).
pub const NARROW_MAX_WINDOW_WIDTH: f32 = 927.0;
/// Largura mínima da janela (`ui/design.md` Decisões 20).
pub const WINDOW_MIN_WIDTH: f32 = 640.0;

/// Sombra `shadow-popover` (menus: «/» e o do commit). `tokens.md` §4.1.
pub fn sombra_popover() -> BoxShadow {
    BoxShadow { color: hsla(0., 0., 0., 0.6), offset: point(px(0.), px(12.)), blur_radius: px(32.), spread_radius: px(0.) }
}

/// Sombra `shadow-card` (balão de cotas). `tokens.md` §4.1.
pub fn sombra_card() -> BoxShadow {
    BoxShadow { color: hsla(0., 0., 0., 0.6), offset: point(px(0.), px(16.)), blur_radius: px(40.), spread_radius: px(0.) }
}

/// Sombra do painel direito sobreposto (janela estreita): `shadow-card` com deslocamento `-16px 0 40px` (`ui/design.md` P12).
pub fn sombra_painel_direito() -> BoxShadow {
    BoxShadow { color: hsla(0., 0., 0., 0.6), offset: point(px(-16.), px(0.)), blur_radius: px(40.), spread_radius: px(0.) }
}
