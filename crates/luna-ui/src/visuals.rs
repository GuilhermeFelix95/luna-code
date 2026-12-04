//! Luna Visuals: skill `luna-visuals`, parser de `::luna-visual{...}` e imagens Markdown,
//! e renderização inline no chat (imagens nativas + preview PNG de HTML via Edge/Chrome headless).

use crate::icons::icon;
use crate::tokens::Palette;
use gpui::{div, img, prelude::*, px, AsyncApp, Context, WeakEntity};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisualRef {
    pub file: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewState {
    Loading,
    Ready(PathBuf),
    Failed,
}

#[derive(Default)]
pub struct VisualPreviewCache {
    pub states: HashMap<PathBuf, PreviewState>,
}

pub fn session_scratch_dir(session_id: &str) -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(std::env::temp_dir)
    };
    base.join("luna").join("visuals").join(session_id)
}

/// Instala a skill `luna-visuals` para Claude, Codex e Antigravity em segundo plano.
pub fn install_skill_async() {
    std::thread::spawn(|| {
        let Some(home) = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
        else {
            return;
        };
        let content = skill_markdown();
        for dir in [
            home.join(".claude").join("skills").join("luna-visuals"),
            home.join(".codex").join("skills").join("luna-visuals"),
            home.join(".agents").join("skills").join("luna-visuals"),
        ] {
            if std::fs::create_dir_all(&dir).is_ok() {
                let _ = std::fs::write(dir.join("SKILL.md"), content);
            }
        }
    });
}

fn skill_markdown() -> &'static str {
    r#"---
name: luna-visuals
description: >-
  Mostra graficos, diagramas, tabelas, relatorios ou mockups visuais inline no chat da Luna
  como pagina HTML ou imagem. Use sempre que um visual ou mockup ajudar o usuario.
  Disponivel quando `LUNA_CHAT_SCRATCH_DIR` estiver definida.
---

# Luna Visuals (Inline no Chat)

A Luna pode exibir paginas HTML e imagens diretamente dentro da sua resposta no chat.

## Como criar

- Salve o arquivo na pasta indicada pela variavel `LUNA_CHAT_SCRATCH_DIR` (`$env:LUNA_CHAT_SCRATCH_DIR` no PowerShell).
- Crie um arquivo HTML completo e autocontido (CSS/JS/SVG inline, sem depender de requests externos) ou uma imagem PNG/SVG/JPG/WebP.
- Prefira fundo escuro/neutro legivel e evite `100vh` (ajuste o layout ao conteudo).

## Como exibir no chat

Depois de gravar o arquivo, inclua esta linha fora de blocos de codigo na sua resposta:

::luna-visual{file="mockup.html" title="Titulo do Mockup"}

Voce tambem pode usar imagens Markdown (`![Descricao](caminho/da/imagem.png)`).
"#
}

/// Remove diretivas `::luna-visual{...}` fora de blocos de código para não poluir o texto.
pub fn strip_visual_directives(markdown_text: &str) -> String {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in markdown_text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            out.push(line);
            continue;
        }
        if !in_fence && trimmed.starts_with("::luna-visual{") && trimmed.ends_with('}') {
            continue;
        }
        out.push(line);
    }
    out.join("\n")
}

/// Extrai diretivas `::luna-visual{...}` e imagens Markdown `![alt](caminho)` fora de code blocks.
pub fn extract_visuals(markdown_text: &str) -> Vec<VisualRef> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for raw_line in markdown_text.lines() {
        let line = raw_line.trim();
        if line.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        if let Some(rest) = line.strip_prefix("::luna-visual{")
            && let Some(inner) = rest.strip_suffix('}')
            && let Some(file) = parse_attr(inner, "file")
        {
            let title = parse_attr(inner, "title").unwrap_or_else(|| file.clone());
            out.push(VisualRef { file, title });
            continue;
        }
        // Imagens Markdown `![alt](path)` na linha.
        let mut rest = line;
        while let Some(start) = rest.find("![") {
            let after_bang = &rest[start + 2..];
            let Some(close_alt) = after_bang.find("](") else { break };
            let alt = after_bang[..close_alt].trim().to_string();
            let after_paren = &after_bang[close_alt + 2..];
            let Some(close_url) = after_paren.find(')') else { break };
            let url = after_paren[..close_url].trim().trim_matches('"').to_string();
            if !url.is_empty() && !url.starts_with("http://") && !url.starts_with("https://") {
                let title = if alt.is_empty() { url.clone() } else { alt };
                out.push(VisualRef { file: url, title });
            }
            rest = &after_paren[close_url + 1..];
        }
    }
    out
}

fn parse_attr(attrs: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let idx = attrs.find(&needle)?;
    let rest = &attrs[idx + needle.len()..];
    let end = rest.find('"')?;
    let val = rest[..end].trim();
    (!val.is_empty()).then(|| val.to_string())
}

pub fn resolve_visual_path(file: &str, session_id: Option<&str>, cwd: Option<&str>) -> Option<PathBuf> {
    let clean = file.strip_prefix("file:///").unwrap_or(file);
    let p = PathBuf::from(clean);
    if p.is_absolute() && p.is_file() {
        return Some(p);
    }
    if let Some(sid) = session_id {
        let candidate = session_scratch_dir(sid).join(&p);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(base) = cwd {
        let candidate = Path::new(base).join(&p);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn is_image_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg"
    )
}

fn is_html_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm")
}

fn preview_png_path(html_path: &Path) -> PathBuf {
    let dir = html_path.parent().unwrap_or_else(|| Path::new(".")).join(".previews");
    let stem = html_path.file_stem().and_then(|s| s.to_str()).unwrap_or("visual");
    dir.join(format!("{stem}.png"))
}

fn find_headless_browser() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        for candidate in [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ] {
            let p = PathBuf::from(candidate);
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        for candidate in ["google-chrome", "chromium", "microsoft-edge"] {
            if Command::new("which").arg(candidate).output().is_ok_and(|o| o.status.success()) {
                return Some(PathBuf::from(candidate));
            }
        }
        None
    }
}

fn render_html_to_png(html_path: &Path, out_png: &Path) -> bool {
    if let Some(parent) = out_png.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Some(browser) = find_headless_browser() else {
        return false;
    };
    let file_url = format!("file:///{}", html_path.to_string_lossy().replace('\\', "/"));
    let mut cmd = Command::new(browser);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--no-sandbox",
        "--hide-scrollbars",
        "--window-size=920,580",
        &format!("--screenshot={}", out_png.display()),
        &file_url,
    ])
    .output()
    .is_ok_and(|o| o.status.success() && out_png.is_file())
}

pub fn open_in_browser(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("cmd")
            .creation_flags(0x0800_0000)
            .args(["/C", "start", "", &path.to_string_lossy()])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
}

pub fn render_visuals_block(
    msg_idx: usize,
    text: &str,
    session_id: Option<&str>,
    cwd: Option<&str>,
    cache: &mut VisualPreviewCache,
    p: Palette,
    cx: &mut Context<crate::LunaApp>,
) -> Option<gpui::Div> {
    let refs = extract_visuals(text);
    if refs.is_empty() {
        return None;
    }

    let mut stack = div().w_full().flex().flex_col().gap_2();
    for (vi, vis) in refs.into_iter().enumerate() {
        let Some(resolved) = resolve_visual_path(&vis.file, session_id, cwd) else {
            continue;
        };

        let open_path = resolved.clone();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface_elevated)
            .child(div().text_xs().text_color(p.text_primary).child(vis.title.clone()))
            .child(
                div()
                    .id(("open-visual", msg_idx * 32 + vi))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .rounded(px(5.))
                    .text_xs()
                    .text_color(p.text_muted)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.bg_surface).text_color(p.text_primary))
                    .on_click(move |_, _, _| open_in_browser(&open_path))
                    .child(icon("icons/external.svg", px(12.), p.text_muted))
                    .child("Abrir"),
            );

        let body = if is_image_ext(&resolved) {
            div()
                .w_full()
                .p_2()
                .bg(p.bg_code_block)
                .child(img(resolved).w_full().max_h(px(460.)).object_fit(gpui::ObjectFit::Contain))
        } else if is_html_ext(&resolved) {
            let state = cache.states.get(&resolved).cloned();
            match state {
                Some(PreviewState::Ready(png_path)) if png_path.is_file() => div()
                    .w_full()
                    .p_2()
                    .bg(p.bg_code_block)
                    .child(img(png_path).w_full().max_h(px(460.)).object_fit(gpui::ObjectFit::Contain)),
                Some(PreviewState::Loading) => div()
                    .p_4()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("Renderizando preview do mockup HTML..."),
                Some(PreviewState::Failed) => div()
                    .p_4()
                    .text_xs()
                    .text_color(p.text_muted)
                    .child("Preview indisponível — clique em Abrir para visualizar no navegador."),
                _ => {
                    cache.states.insert(resolved.clone(), PreviewState::Loading);
                    let html_bg = resolved.clone();
                    let out_png = preview_png_path(&resolved);
                    cx.spawn(async move |this: WeakEntity<crate::LunaApp>, cx: &mut AsyncApp| {
                        let html_for_task = html_bg.clone();
                        let png_for_task = out_png.clone();
                        let ok = cx
                            .background_executor()
                            .spawn(async move { render_html_to_png(&html_for_task, &png_for_task) })
                            .await;
                        let _ = this.update(cx, |app, cx| {
                            app.visual_cache.borrow_mut().states.insert(
                                html_bg,
                                if ok {
                                    PreviewState::Ready(out_png)
                                } else {
                                    PreviewState::Failed
                                },
                            );
                            cx.notify();
                        });
                    })
                    .detach();
                    div()
                        .p_4()
                        .text_xs()
                        .text_color(p.text_muted)
                        .child("Renderizando preview do mockup HTML...")
                }
            }
        } else {
            continue;
        };

        let card = div()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(header)
            .child(body);
        stack = stack.child(card);
    }
    Some(stack)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extrai_diretiva_e_imagem_markdown() {
        let md = "Veja o mockup:\n::luna-visual{file=\"dash.html\" title=\"Dashboard\"}\nE a imagem:\n![Tela](shot.png)\n```\n::luna-visual{file=\"ignored.html\"}\n```";
        let v = extract_visuals(md);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], VisualRef { file: "dash.html".into(), title: "Dashboard".into() });
        assert_eq!(v[1], VisualRef { file: "shot.png".into(), title: "Tela".into() });
    }
}
