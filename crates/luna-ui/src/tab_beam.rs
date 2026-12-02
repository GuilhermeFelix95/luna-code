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

/// Overlay absoluto que desenha o feixe luminoso circulando a borda da aba focada.
pub fn render_tab_beam(epoch: Instant, cli: &str, working: bool, radius: Pixels) -> gpui::AnyElement {
    let base_color: Rgba = beam_color(cli).into();
    let period_secs = if working { 1.5_f32 } else { 3.6_f32 };
    let head = (epoch.elapsed().as_secs_f32() / period_secs).rem_euclid(1.0);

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

                let mut builder = PathBuilder::stroke(px(1.75));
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
}
