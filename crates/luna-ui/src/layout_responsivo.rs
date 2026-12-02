//! Lógica pura do layout responsivo (`specs/ui/design.md` P12). Sem GPUI: testável sem janela.

use crate::tokens::{
    CHAT_MIN_WIDTH, NARROW_MAX_WINDOW_WIDTH, RIGHT_PANEL_MAX_WIDTH, RIGHT_PANEL_MIN_WIDTH,
    RIGHT_PANEL_OVERLAY_MAX_RATIO, SIDEBAR_RAIL_WIDTH, SIDEBAR_WIDTH,
};
use gpui::Window;

/// Maior contagem exibida no badge antes de `99+` (Decisões 22).
pub const BADGE_MAX_COUNT: usize = 99;

/// Largura atual da janela, em px lógicos.
pub fn largura_janela(window: &Window) -> f32 {
    f32::from(window.viewport_size().width)
}

/// Janela estreita: o painel direito abre sobreposto ao chat.
pub fn is_narrow(window_w: f32) -> bool {
    window_w <= NARROW_MAX_WINDOW_WIDTH
}

/// Largura máxima do painel direito: empurrando (larga) ou sobreposto (estreita).
pub fn right_panel_max(window_w: f32, narrow: bool) -> f32 {
    if narrow {
        RIGHT_PANEL_MAX_WIDTH.min(window_w * RIGHT_PANEL_OVERLAY_MAX_RATIO)
    } else {
        // Reserva: sidebar expandida + rail direito + chat mínimo.
        let reserva = f32::from(SIDEBAR_WIDTH) + f32::from(SIDEBAR_RAIL_WIDTH) + CHAT_MIN_WIDTH;
        window_w - reserva
    }
}

/// Limita a largura do painel ao intervalo válido para a janela. Nunca entra em pânico.
pub fn clamp_right_width(w: f32, window_w: f32) -> f32 {
    let max = right_panel_max(window_w, is_narrow(window_w));
    // `min` antes de `max`: se o teto ficar abaixo do mínimo, o mínimo vence (sem `clamp`, que panica).
    w.min(max).max(RIGHT_PANEL_MIN_WIDTH)
}

/// Largura do chat. `panel` só desconta da área quando o painel empurra (janela larga).
/// O render não consome esta função (o chat é flex); ela fixa a regra de 360 px, coberta por teste.
#[cfg_attr(not(test), allow(dead_code))]
pub fn chat_width(window_w: f32, left: f32, panel: f32, narrow: bool) -> f32 {
    let panel_empurrando = if narrow { 0.0 } else { panel };
    (window_w - left - f32::from(SIDEBAR_RAIL_WIDTH) - panel_empurrando).max(0.0)
}

/// Duas primeiras letras do nome do workspace, em maiúsculas (rail estreito).
pub fn rail_initials(name: &str) -> String {
    name.trim()
        .chars()
        .take(2)
        .collect::<String>()
        .to_uppercase()
}

/// Texto do badge de contagem: `None` quando zero; acima de 99, `99+`.
pub fn badge_label(count: usize) -> Option<String> {
    match count {
        0 => None,
        n if n > BADGE_MAX_COUNT => Some(format!("{BADGE_MAX_COUNT}+")),
        n => Some(n.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estreita_ate_927_e_larga_a_partir_de_928() {
        assert!(is_narrow(640.0));
        assert!(is_narrow(927.0));
        assert!(!is_narrow(928.0));
        assert!(!is_narrow(1180.0));
    }

    #[test]
    fn maximo_empurrando_e_janela_menos_608() {
        assert_eq!(right_panel_max(928.0, false), 320.0);
        assert_eq!(right_panel_max(1180.0, false), 572.0);
    }

    #[test]
    fn maximo_sobreposto_e_min_560_ou_90_por_cento() {
        assert_eq!(right_panel_max(640.0, true), 560.0);
        assert_eq!(right_panel_max(800.0, true), 560.0);
        assert!((right_panel_max(600.0, true) - 540.0).abs() < 0.01);
    }

    #[test]
    fn clamp_respeita_minimo_220_e_maximo_da_janela() {
        assert_eq!(clamp_right_width(100.0, 1180.0), 220.0);
        assert_eq!(clamp_right_width(300.0, 1180.0), 300.0);
        assert_eq!(clamp_right_width(800.0, 1180.0), 572.0);
        // Larga: teto 320 em 928 px, mesmo com preferência salva maior.
        assert_eq!(clamp_right_width(500.0, 928.0), 320.0);
        // Estreita: teto 560 em 800 px.
        assert_eq!(clamp_right_width(500.0, 800.0), 500.0);
        assert_eq!(clamp_right_width(560.0, 600.0), 540.0);
    }

    #[test]
    fn clamp_nao_entra_em_panico_em_janela_muito_pequena() {
        // Teto de 180 px fica abaixo do mínimo de 220 px: o mínimo vence.
        assert_eq!(clamp_right_width(300.0, 200.0), 220.0);
    }

    #[test]
    fn chat_empurrando_nunca_fica_abaixo_de_360_no_maximo_do_painel() {
        let mut w = 928.0;
        while w <= 2000.0 {
            let panel = clamp_right_width(RIGHT_PANEL_MAX_WIDTH, w);
            let chat = chat_width(w, 204.0, panel, false);
            assert!(chat >= 359.99, "janela {w}: chat {chat}");
            w += 40.0;
        }
    }

    #[test]
    fn chat_sobreposto_nao_desconta_o_painel() {
        assert_eq!(chat_width(640.0, 44.0, 560.0, true), 552.0);
    }

    #[test]
    fn chat_nunca_e_negativo() {
        assert_eq!(chat_width(100.0, 204.0, 300.0, false), 0.0);
    }

    #[test]
    fn iniciais_sao_duas_letras_maiusculas() {
        assert_eq!(rail_initials("luna"), "LU");
        assert_eq!(rail_initials("a"), "A");
        assert_eq!(rail_initials(""), "");
        assert_eq!(rail_initials("  teste"), "TE");
        assert_eq!(rail_initials("éter"), "ÉT");
    }

    #[test]
    fn badge_zero_nao_aparece_e_acima_de_99_vira_99_mais() {
        assert_eq!(badge_label(0), None);
        assert_eq!(badge_label(1), Some("1".to_string()));
        assert_eq!(badge_label(99), Some("99".to_string()));
        assert_eq!(badge_label(100), Some("99+".to_string()));
        assert_eq!(badge_label(1234), Some("99+".to_string()));
    }
}
