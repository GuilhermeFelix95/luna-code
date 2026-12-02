//! Editor de arquivo em split view ao lado do chat (leitura, edicao por linha e salvamento).

use crate::text_clip::UmaLinha;
use crate::{icons::icon, syntax, tokens::Palette, LunaApp};
use gpui::{div, prelude::*, px, Context, Focusable, Window};
use std::{fs, path::{Path, PathBuf}};

const MAX_EDIT_BYTES: usize = 256 * 1024;

#[derive(Default)]
pub struct FileEditorState {
    pub path: Option<PathBuf>,
    pub lines: Vec<String>,
    pub editing_line: Option<usize>,
    pub dirty: bool,
    pub binary_or_error: Option<String>,
    pub saved_notice: Option<String>,
}

impl FileEditorState {
    pub fn is_open(&self) -> bool {
        self.path.is_some()
    }

    pub fn open(&mut self, path: &Path) {
        self.path = Some(path.to_path_buf());
        self.editing_line = None;
        self.dirty = false;
        self.saved_notice = None;
        self.binary_or_error = None;
        self.lines.clear();

        let Ok(bytes) = fs::read(path) else {
            self.binary_or_error = Some("Nao foi possivel ler o arquivo.".into());
            return;
        };
        if bytes.len() > MAX_EDIT_BYTES {
            self.binary_or_error = Some(format!("Arquivo grande demais para edicao ({} bytes).", bytes.len()));
            return;
        }
        if bytes.contains(&0) {
            self.binary_or_error = Some(format!("Arquivo binario ({} bytes).", bytes.len()));
            return;
        }
        let text = String::from_utf8_lossy(&bytes);
        self.lines = text.lines().map(str::to_string).collect();
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
    }

    pub fn close(&mut self) {
        self.path = None;
        self.lines.clear();
        self.editing_line = None;
        self.dirty = false;
        self.binary_or_error = None;
        self.saved_notice = None;
    }

    pub fn commit_line(&mut self, idx: usize, text: String) {
        if let Some(slot) = self.lines.get_mut(idx)
            && *slot != text
        {
            *slot = text;
            self.dirty = true;
            self.saved_notice = None;
        }
    }

    pub fn insert_line_after(&mut self, idx: usize) -> usize {
        let pos = (idx + 1).min(self.lines.len());
        self.lines.insert(pos, String::new());
        self.dirty = true;
        self.saved_notice = None;
        pos
    }

    pub fn save(&mut self) -> Result<(), String> {
        let Some(path) = self.path.as_ref() else {
            return Ok(());
        };
        if self.binary_or_error.is_some() {
            return Ok(());
        }
        let mut content = self.lines.join("\n");
        content.push('\n');
        fs::write(path, content).map_err(|e| format!("falha ao salvar: {e}"))?;
        self.dirty = false;
        self.saved_notice = Some("Salvo".into());
        Ok(())
    }
}

impl LunaApp {
    pub(crate) fn open_file_split(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.file_editor.open(path);
        cx.notify();
    }

    pub(crate) fn save_open_file(&mut self, cx: &mut Context<Self>) {
        if let Some(idx) = self.file_editor.editing_line {
            let txt = self.editor_line_input.read(cx).text();
            self.file_editor.commit_line(idx, txt);
        }
        if let Err(e) = self.file_editor.save() {
            self.file_editor.saved_notice = Some(e);
        } else {
            self.refresh_git(cx);
        }
        cx.notify();
    }

    pub(crate) fn submit_editor_line(&mut self, text: String, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let Some(idx) = self.file_editor.editing_line else {
            return;
        };
        self.file_editor.commit_line(idx, text);
        let next = self.file_editor.insert_line_after(idx);
        self.file_editor.editing_line = Some(next);
        self.editor_line_input.update(cx, |inp, cx| inp.set_text("", cx));
        if let Some(w) = window {
            let h = self.editor_line_input.read(cx).focus_handle(cx);
            w.focus(&h);
        }
        cx.notify();
    }

    pub(crate) fn render_split_editor(&self, p: Palette, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let path = self.file_editor.path.as_ref()?;
        let fname = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mode = self.prefs.theme;
        let rel = self
            .files_state
            .root
            .as_ref()
            .and_then(|r| path.strip_prefix(r).ok())
            .map(|r| r.display().to_string())
            .unwrap_or_else(|| path.display().to_string());

        let header = div()
            .flex_none()
            .h(px(44.))
            .px_3()
            .bg(p.bg_surface)
            .border_b_1()
            .border_color(p.border_subtle)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .child(div().text_xs().text_color(p.text_primary).child(fname))
                    .when(self.file_editor.dirty, |d| {
                        d.child(div().size(px(6.)).rounded_full().bg(p.status_working))
                    })
                    .child(div().min_w_0().uma_linha().text_xs().text_color(p.text_subtle).child(rel)),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when_some(self.file_editor.saved_notice.clone(), |d, note| {
                        d.child(div().text_xs().text_color(p.status_idle).child(note))
                    })
                    .when(self.file_editor.binary_or_error.is_none(), |d| {
                        d.child(
                            div()
                                .id("editor-save-btn")
                                .px_2p5()
                                .py_1()
                                .rounded(px(6.))
                                .bg(if self.file_editor.dirty { p.text_primary } else { p.bg_surface_elevated })
                                .text_color(if self.file_editor.dirty { p.text_primary_fg } else { p.text_muted })
                                .text_xs()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_open_file(cx);
                                }))
                                .child("Salvar"),
                        )
                    })
                    .child(
                        div()
                            .id("editor-close-btn")
                            .size(px(24.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.bg_surface_elevated))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.file_editor.close();
                                cx.notify();
                            }))
                            .child(icon("icons/close.svg", px(13.), p.text_muted)),
                    ),
            );

        let body = if let Some(msg) = &self.file_editor.binary_or_error {
            div().flex_1().p_4().text_xs().text_color(p.text_muted).child(msg.clone()).into_any_element()
        } else {
            let mut list_col = div()
                .id("split-editor-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .scrollbar_width(px(5.))
                .p_3()
                .flex()
                .flex_col()
                .gap_0p5();

            for (idx, line) in self.file_editor.lines.iter().enumerate() {
                let is_editing = self.file_editor.editing_line == Some(idx);
                let line_text = line.clone();
                let line_num = format!("{:>4}", idx + 1);
                let row = div()
                    .id(("editor-line", idx))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_1p5()
                    .py_0p5()
                    .rounded(px(4.))
                    .when(is_editing, |d| d.bg(p.bg_surface_elevated))
                    .when(!is_editing, |d| d.cursor_text().hover(move |s| s.bg(p.bg_surface)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(prev) = this.file_editor.editing_line
                            && prev != idx
                        {
                            let prev_txt = this.editor_line_input.read(cx).text();
                            this.file_editor.commit_line(prev, prev_txt);
                        }
                        this.file_editor.editing_line = Some(idx);
                        this.editor_line_input.update(cx, |inp, cx| inp.set_text(&line_text, cx));
                        let h = this.editor_line_input.read(cx).focus_handle(cx);
                        window.focus(&h);
                        cx.notify();
                    }))
                    .child(div().flex_none().w(px(34.)).text_xs().text_color(p.text_subtle).child(line_num))
                    .child(if is_editing {
                        div().flex_1().min_w_0().child(self.editor_line_input.clone())
                    } else {
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(p.text_primary)
                            .child(syntax::highlight_line(line, &ext, mode))
                    });
                list_col = list_col.child(row);
            }
            list_col.into_any_element()
        };

        Some(
            div()
                .flex_1()
                .min_w(px(280.))
                .h_full()
                .bg(p.bg_code_block)
                .border_l_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .child(header)
                .child(body),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abre_edita_e_salva_arquivo_no_disco() {
        let path = std::env::temp_dir().join(format!("luna-editor-test-{}.txt", std::process::id()));
        fs::write(&path, "linha 1\nlinha 2\n").unwrap();

        let mut ed = FileEditorState::default();
        ed.open(&path);
        assert!(ed.is_open());
        assert_eq!(ed.lines, vec!["linha 1", "linha 2"]);

        ed.commit_line(1, "linha 2 editada".into());
        assert!(ed.dirty);
        ed.save().unwrap();
        assert!(!ed.dirty);

        let saved = fs::read_to_string(&path).unwrap();
        assert_eq!(saved, "linha 1\nlinha 2 editada\n");
        let _ = fs::remove_file(&path);
    }
}
