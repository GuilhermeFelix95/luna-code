//! Renderizador de diff estilo Orca (gutter duplo de linhas + faixa colorida full-width).

use crate::tokens::Palette;
use gpui::{div, prelude::*, px, rgba, SharedString};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Add,
    Del,
    Context,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffRow {
    Hunk(String),
    Line {
        old_ln: Option<usize>,
        new_ln: Option<usize>,
        kind: LineKind,
        text: String,
    },
}

pub fn parse_diff_rows(lines: &[String]) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    let mut old_ln: usize = 1;
    let mut new_ln: usize = 1;

    for raw in lines {
        if raw.starts_with("diff --git")
            || raw.starts_with("index ")
            || raw.starts_with("--- ")
            || raw.starts_with("+++ ")
        {
            continue;
        }
        if raw.starts_with("@@") {
            if let Some((o, n)) = parse_hunk_starts(raw) {
                old_ln = o;
                new_ln = n;
            }
            rows.push(DiffRow::Hunk(raw.clone()));
            continue;
        }
        if let Some(rest) = raw.strip_prefix('+') {
            rows.push(DiffRow::Line {
                old_ln: None,
                new_ln: Some(new_ln),
                kind: LineKind::Add,
                text: rest.to_string(),
            });
            new_ln += 1;
        } else if let Some(rest) = raw.strip_prefix('-') {
            rows.push(DiffRow::Line {
                old_ln: Some(old_ln),
                new_ln: None,
                kind: LineKind::Del,
                text: rest.to_string(),
            });
            old_ln += 1;
        } else {
            let text = raw.strip_prefix(' ').unwrap_or(raw).to_string();
            rows.push(DiffRow::Line {
                old_ln: Some(old_ln),
                new_ln: Some(new_ln),
                kind: LineKind::Context,
                text,
            });
            old_ln += 1;
            new_ln += 1;
        }
    }
    rows
}

fn parse_hunk_starts(header: &str) -> Option<(usize, usize)> {
    let body = header.strip_prefix("@@")?.split("@@").next()?.trim();
    let mut parts = body.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let o = old_part.split(',').next()?.parse::<usize>().ok()?;
    let n = new_part.split(',').next()?.parse::<usize>().ok()?;
    Some((o, n))
}

pub fn render_diff_lines(
    id: impl Into<SharedString>,
    lines: &[String],
    max_h: gpui::Pixels,
    p: Palette,
) -> gpui::Stateful<gpui::Div> {
    let rows = parse_diff_rows(lines);
    let mut box_div = div()
        .id(id.into())
        .w_full()
        .max_h(max_h)
        .overflow_y_scroll()
        .scrollbar_width(px(5.))
        .bg(p.bg_code_block)
        .border_t_1()
        .border_color(p.border_subtle)
        .py_1()
        .flex()
        .flex_col();

    for row in rows.into_iter().take(180) {
        match row {
            DiffRow::Hunk(h) => {
                box_div = box_div.child(
                    div()
                        .w_full()
                        .px_2p5()
                        .py_0p5()
                        .bg(rgba(0x7DD3FC10))
                        .text_xs()
                        .text_color(p.text_bold_accent)
                        .child(h),
                );
            }
            DiffRow::Line {
                old_ln,
                new_ln,
                kind,
                text,
            } => {
                let (bg, fg, sign) = match kind {
                    LineKind::Add => (rgba(0x22C55E1E), p.status_idle, "+"),
                    LineKind::Del => (rgba(0xEF44441E), p.status_error, "-"),
                    LineKind::Context => (rgba(0x00000000), p.text_muted, " "),
                };
                let old_s = old_ln.map(|n| n.to_string()).unwrap_or_default();
                let new_s = new_ln.map(|n| n.to_string()).unwrap_or_default();
                box_div = box_div.child(
                    div()
                        .w_full()
                        .bg(bg)
                        .flex()
                        .items_start()
                        .text_xs()
                        .child(
                            div()
                                .flex_none()
                                .w(px(28.))
                                .pr_1p5()
                                .text_color(p.text_subtle)
                                .flex()
                                .justify_end()
                                .child(old_s),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(28.))
                                .pr_1p5()
                                .border_r_1()
                                .border_color(p.border_subtle)
                                .text_color(p.text_subtle)
                                .flex()
                                .justify_end()
                                .child(new_s),
                        )
                        .child(div().flex_none().w(px(16.)).pl_1().text_color(fg).child(sign))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pr_2()
                                .text_color(fg)
                                .child(if text.is_empty() { " ".to_string() } else { text }),
                        ),
                );
            }
        }
    }

    box_div
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parseia_hunk_e_numera_linhas_antigas_e_novas() {
        let lines = vec![
            "diff --git a/a.rs b/a.rs".into(),
            "@@ -10,2 +10,2 @@ fn main()".into(),
            " let x = 1;".into(),
            "-let y = 2;".into(),
            "+let y = 3;".into(),
        ];
        let rows = parse_diff_rows(&lines);
        assert_eq!(rows.len(), 4);
        assert!(matches!(rows[0], DiffRow::Hunk(_)));
        assert_eq!(
            rows[1],
            DiffRow::Line {
                old_ln: Some(10),
                new_ln: Some(10),
                kind: LineKind::Context,
                text: "let x = 1;".into(),
            }
        );
        assert_eq!(
            rows[2],
            DiffRow::Line {
                old_ln: Some(11),
                new_ln: None,
                kind: LineKind::Del,
                text: "let y = 2;".into(),
            }
        );
        assert_eq!(
            rows[3],
            DiffRow::Line {
                old_ln: None,
                new_ln: Some(11),
                kind: LineKind::Add,
                text: "let y = 3;".into(),
            }
        );
    }
}
