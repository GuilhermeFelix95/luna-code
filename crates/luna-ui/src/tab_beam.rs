//! Feixe de luz animado circulando o perimetro arredondado da aba de CLI focada.

use gpui::{canvas, prelude::*, px, Bounds, Hsla, PathBuilder, Pixels, Point, Rgba};
use std::time::Instant;

/// Cor do feixe de luz pela marca da CLI.
pub fn beam_color(cli: &str) -> Hsla {
    match cli {
        "claude" => gpui::rgb(0xD97757).into(),
        "codex" => gpui::rgb(0x10A37F).into(),
        _ => gpui::rgb(0xCBD5E1).into(),
    }
}

/// Ponto `(x, y)` no perimetro de um retangulo arredondado `[0..w] x [0..h]` com raio `r`
/// para uma fracao `t` em `[0, 1)` no sentido horario.
pub fn perimeter_point(w: f32, h: f32, r: f32, t: f32) -> (f32, f32) {
    let r = r.clamp(0.0, (w.min(h)) * 0.5);
    let top_len = (w - 2.0 * r).max(0.0);
    let side_len = (h - 2.0 * r).max(0.0);
    let arc_len = std::f32::consts::FRAC_PI_2 * r;
    let total = 2.0 * (top_len + side_len) + 4.0 * arc_len;
    if total <= 0.0 {
        return (0.0, 0.0);
    }

    let mut d = t.rem_euclid(1.0) * total;

    if d <= top_len {
        return (r + d, 0.0);
    }
    d -= top_len;

    if d <= arc_len && r > 0.0 {
        let a = -std::f32::consts::FRAC_PI_2 + (d / r);
        return (w - r + r * a.cos(), r + r * a.sin());
    }
    d -= arc_len;

    if d <= side_len {
        return (w, r + d);
    }
    d -= side_len;

    if d <= arc_len && r > 0.0 {
        let a = d / r;
        return (w - r + r * a.cos(), h - r + r * a.sin());
    }
    d -= arc_len;

    if d <= top_len {
        return (w - r - d, h);
    }
    d -= top_len;

    if d <= arc_len && r > 0.0 {
        let a = std::f32::consts::FRAC_PI_2 + (d / r);
        return (r + r * a.cos(), h - r + r * a.sin());
    }
    d -= arc_len;

    if d <= side_len {
        return (0.0, h - r - d);
    }
    d -= side_len;

    if r > 0.0 {
        let a = std::f32::consts::PI + (d / r);
        return (r + r * a.cos(), r + r * a.sin());
    }
    (0.0, 0.0)
}

/// Parâmetros do feixe: espessura do traço e segundos por volta, parado e trabalhando.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamStyle {
    pub thickness: f32,
    pub period_idle: f32,
    pub period_working: f32,
}

/// Feixe da aba focada (P2): valores de antes da PR 12, sem mudança de comportamento.
pub const TAB_BEAM: BeamStyle = BeamStyle { thickness: 1.75, period_idle: 3.6, period_working: 1.5 };

/// Feixe do card de comando no chat (P10, `tokens.md` §4.2): 1,5 px; 6 s parado, 1,6 s trabalhando.
pub const CARD_BEAM: BeamStyle = BeamStyle { thickness: 1.5, period_idle: 6.0, period_working: 1.6 };

/// Segundos por volta para o estado da CLI.
pub fn beam_period(style: BeamStyle, working: bool) -> f32 {
    if working { style.period_working } else { style.period_idle }
}

/// Overlay absoluto que desenha o feixe luminoso circulando a borda da aba focada.
pub fn render_tab_beam(epoch: Instant, cli: &str, working: bool, radius: Pixels) -> gpui::AnyElement {
    render_beam(epoch, beam_color(cli), working, radius, TAB_BEAM)
}

/// Overlay absoluto do feixe sobre um retângulo arredondado de raio `radius`. Não ocupa
/// tamanho nem captura clique: quem chama decide a posição e o tamanho do retângulo.
pub fn render_beam(
    epoch: Instant,
    color: Hsla,
    working: bool,
    radius: Pixels,
    style: BeamStyle,
) -> gpui::AnyElement {
    let base_color: Rgba = color.into();
    let period_secs = beam_period(style, working);
    let head = (epoch.elapsed().as_secs_f32() / period_secs).rem_euclid(1.0);
    let thickness = style.thickness;

    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w < 4.0 || h < 4.0 {
                return;
            }
            let r: f32 = radius.into();
            let segments: usize = 18;
            let tail_span: f32 = 0.28;
            let ox: f32 = bounds.origin.x.into();
            let oy: f32 = bounds.origin.y.into();

            for i in 0..segments {
                let f0 = i as f32 / segments as f32;
                let f1 = (i + 1) as f32 / segments as f32;
                let t0 = head - tail_span * (1.0 - f0);
                let t1 = head - tail_span * (1.0 - f1);
                let (x0, y0) = perimeter_point(w, h, r, t0);
                let (x1, y1) = perimeter_point(w, h, r, t1);

                let mut builder = PathBuilder::stroke(px(thickness));
                builder.move_to(Point::new(px(ox + x0), px(oy + y0)));
                builder.line_to(Point::new(px(ox + x1), px(oy + y1)));
                if let Ok(path) = builder.build() {
                    let alpha = (f1 * f1) * 0.92;
                    let white_mix = if f1 > 0.82 { (f1 - 0.82) / 0.18 * 0.65 } else { 0.0 };
                    let col = Rgba {
                        r: base_color.r + (1.0 - base_color.r) * white_mix,
                        g: base_color.g + (1.0 - base_color.g) * white_mix,
                        b: base_color.b + (1.0 - base_color.b) * white_mix,
                        a: alpha,
                    };
                    window.paint_path(path, col);
                }
            }
            window.request_animation_frame();
        },
    )
    .absolute()
    .inset_0()
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perimetro_percorre_os_quatro_lados_sem_sair_dos_limites() {
        let w = 160.0;
        let h = 30.0;
        let r = 7.0;
        for step in 0..40 {
            let t = step as f32 / 40.0;
            let (x, y) = perimeter_point(w, h, r, t);
            assert!((0.0..=w + 0.01).contains(&x), "x fora dos limites: {x}");
            assert!((0.0..=h + 0.01).contains(&y), "y fora dos limites: {y}");
        }
    }

    #[test]
    fn perimetro_do_cartao_com_raio_10_fica_nos_limites() {
        // Tamanhos típicos de card (largura até ~560 px, altura de 1 a 3 linhas).
        for (w, h) in [(240.0, 34.0), (120.0, 56.0), (40.0, 18.0)] {
            let r = 10.0;
            for step in 0..200 {
                let t = step as f32 / 200.0;
                let (x, y) = perimeter_point(w, h, r, t);
                assert!((0.0..=w + 0.01).contains(&x), "w={w} x fora: {x}");
                assert!((0.0..=h + 0.01).contains(&y), "h={h} y fora: {y}");
            }
        }
    }

    #[test]
    fn aba_mantem_os_valores_atuais() {
        assert_eq!(TAB_BEAM.thickness, 1.75);
        assert_eq!(beam_period(TAB_BEAM, false), 3.6, "aba parada");
        assert_eq!(beam_period(TAB_BEAM, true), 1.5, "aba trabalhando");
    }

    #[test]
    fn cartao_usa_6_e_1_6_segundos_e_1_5_px() {
        assert_eq!(CARD_BEAM.thickness, 1.5);
        assert_eq!(beam_period(CARD_BEAM, false), 6.0, "card parado");
        assert_eq!(beam_period(CARD_BEAM, true), 1.6, "card trabalhando");
    }
}
