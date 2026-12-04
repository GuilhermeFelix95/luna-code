//! Terminal interativo real na sidebar direita (PTY nativo via `portable-pty` + parser `vt100`).
//! Suporta ConPTY no Windows / PTY no Unix, cores ANSI, Ctrl+C real, historico (setas),
//! autocompletar (Tab) e redimensionamento dinamico de colunas/linhas.

use crate::tokens::Palette;
use gpui::{rgba, FontWeight, HighlightStyle, Hsla, StyledText};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::{
    io::{Read, Write},
    ops::Range,
    path::{Path, PathBuf},
};

pub enum TerminalEvent {
    Output(Vec<u8>),
    Exited,
}

pub struct TerminalState {
    pub cwd: Option<PathBuf>,
    pub running: bool,
    pub error: Option<String>,
    pub cols: u16,
    pub rows: u16,
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Option<Box<dyn Write + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    parser: vt100::Parser,
}

impl Default for TerminalState {
    fn default() -> Self {
        Self {
            cwd: None,
            running: false,
            error: None,
            cols: 80,
            rows: 24,
            master: None,
            writer: None,
            child: None,
            parser: vt100::Parser::new(24, 80, 1000),
        }
    }
}

impl TerminalState {
    pub fn ensure_started(&mut self, cwd: &Path) -> Option<async_channel::Receiver<TerminalEvent>> {
        if self.running && self.cwd.as_deref() == Some(cwd) {
            return None;
        }
        self.start(cwd)
    }

    pub fn start(&mut self, cwd: &Path) -> Option<async_channel::Receiver<TerminalEvent>> {
        let cmd = if cfg!(windows) {
            let mut c = CommandBuilder::new("powershell.exe");
            c.args(["-NoLogo", "-NoProfile"]);
            c
        } else {
            let sh = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
            CommandBuilder::new(sh)
        };
        self.spawn_pty(cwd, cmd)
    }

    /// Inicia um comando especifico (ex: `[[panes]]` de plugin) no PTY interativo.
    pub fn start_command(
        &mut self,
        cwd: &Path,
        program: &str,
        args: &[String],
        envs: &[(String, String)],
    ) -> Option<async_channel::Receiver<TerminalEvent>> {
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        for (k, v) in envs {
            cmd.env(k, v);
        }
        self.spawn_pty(cwd, cmd)
    }

    fn spawn_pty(
        &mut self,
        cwd: &Path,
        mut cmd: CommandBuilder,
    ) -> Option<async_channel::Receiver<TerminalEvent>> {
        self.stop();
        self.cwd = Some(cwd.to_path_buf());
        self.error = None;
        self.parser = vt100::Parser::new(self.rows, self.cols, 1000);

        let pty_sys = native_pty_system();
        let pair = match pty_sys.openpty(PtySize {
            rows: self.rows,
            cols: self.cols,
            pixel_width: 0,
            pixel_height: 0,
        }) {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(format!("falha ao abrir PTY: {e}"));
                return None;
            }
        };

        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");

        let child = match pair.slave.spawn_command(cmd) {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(format!("falha ao iniciar shell: {e}"));
                return None;
            }
        };
        drop(pair.slave);

        let reader = match pair.master.try_clone_reader() {
            Ok(r) => r,
            Err(e) => {
                self.error = Some(format!("falha ao ler PTY: {e}"));
                return None;
            }
        };
        let writer = match pair.master.take_writer() {
            Ok(w) => w,
            Err(e) => {
                self.error = Some(format!("falha ao escrever no PTY: {e}"));
                return None;
            }
        };

        self.master = Some(pair.master);
        self.writer = Some(writer);
        self.child = Some(child);
        self.running = true;

        let (tx, rx) = async_channel::unbounded();
        spawn_pty_reader(reader, tx);
        Some(rx)
    }

    pub fn stop(&mut self) {
        self.writer = None;
        self.master = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.running = false;
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.max(16);
        let rows = rows.max(4);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.parser.set_size(rows, cols);
        if let Some(m) = self.master.as_ref() {
            let _ = m.resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            });
        }
    }

    pub fn process_bytes(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        // ConPTY / PSReadLine no Windows envia `\x1b[6n` (DSR) na subida e aguarda a posicao do cursor.
        if bytes.windows(4).any(|w| w == b"\x1b[6n") {
            let (r, c) = self.parser.screen().cursor_position();
            let reply = format!("\x1b[{};{}R", r + 1, c + 1);
            self.send_bytes(reply.as_bytes());
        }
    }

    pub fn send_bytes(&mut self, bytes: &[u8]) {
        let Some(w) = self.writer.as_mut() else { return };
        if w.write_all(bytes).is_err() || w.flush().is_err() {
            self.running = false;
        }
    }

    pub fn send_ctrl_c(&mut self) {
        self.send_bytes(b"\x03");
    }

    pub fn clear(&mut self) {
        self.parser = vt100::Parser::new(self.rows, self.cols, 1000);
        if self.running {
            self.send_bytes(b"\r");
        }
    }

    #[cfg(test)]
    pub fn screen_text(&self) -> String {
        self.parser.screen().contents()
    }

    /// Converte as linhas visiveis da tela VT em `StyledText` com cores ANSI e cursor.
    pub fn render_lines(&self, p: Palette) -> Vec<StyledText> {
        let screen = self.parser.screen();
        let (cur_row, cur_col) = screen.cursor_position();
        let show_cursor = self.running && !screen.hide_cursor();

        type LineSpans = (String, Vec<(Range<usize>, HighlightStyle)>);
        let mut last_non_empty = 0usize;
        let mut lines_data: Vec<LineSpans> = Vec::with_capacity(self.rows as usize);

        for r in 0..self.rows {
            let mut text = String::new();
            let mut spans: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
            let mut row_has_content = false;

            let mut c = 0u16;
            while c < self.cols {
                let is_cursor = show_cursor && r == cur_row && c == cur_col;
                let cell = screen.cell(r, c);
                let (ch, fg, bg, bold, italic, underline, wide_cont) = match cell {
                    Some(cell) if cell.is_wide_continuation() => (String::new(), vt100::Color::Default, vt100::Color::Default, false, false, false, true),
                    Some(cell) => {
                        let s = if cell.has_contents() { cell.contents().to_string() } else { " ".to_string() };
                        if cell.has_contents() {
                            row_has_content = true;
                        }
                        (s, cell.fgcolor(), cell.bgcolor(), cell.bold(), cell.italic(), cell.underline(), false)
                    }
                    None => (" ".to_string(), vt100::Color::Default, vt100::Color::Default, false, false, false, false),
                };
                if wide_cont {
                    c += 1;
                    continue;
                }
                let start = text.len();
                text.push_str(&ch);
                let end = text.len();

                let mut style = HighlightStyle::default();
                let mut has_style = false;
                if is_cursor {
                    row_has_content = true;
                    style.background_color = Some(p.text_primary);
                    style.color = Some(p.text_primary_fg);
                    has_style = true;
                } else {
                    if let Some(col) = map_vt_color(fg) {
                        style.color = Some(col);
                        has_style = true;
                    }
                    if let Some(col) = map_vt_color(bg) {
                        style.background_color = Some(col);
                        has_style = true;
                    }
                }
                if bold {
                    style.font_weight = Some(FontWeight::SEMIBOLD);
                    has_style = true;
                }
                if italic {
                    style.font_style = Some(gpui::FontStyle::Italic);
                    has_style = true;
                }
                if underline {
                    style.underline = Some(gpui::UnderlineStyle {
                        thickness: gpui::px(1.),
                        color: None,
                        wavy: false,
                    });
                    has_style = true;
                }
                if has_style {
                    spans.push((start..end, style));
                }
                c += 1;
            }

            if row_has_content || (show_cursor && r == cur_row) {
                last_non_empty = r as usize + 1;
            }
            lines_data.push((text, spans));
        }

        let visible = last_non_empty.max(1);
        lines_data
            .into_iter()
            .take(visible)
            .map(|(text, spans)| {
                let trimmed = text.trim_end_matches(' ');
                let kept_len = if show_cursor {
                    // Mantem ate pelo menos a coluna do cursor.
                    text.len().min(trimmed.len().max(cur_col as usize + 1))
                } else {
                    trimmed.len()
                };
                let slice_text = if kept_len == 0 { " ".to_string() } else { text[..kept_len].to_string() };
                let filtered: Vec<(Range<usize>, HighlightStyle)> = spans
                    .into_iter()
                    .filter_map(|(r, s)| {
                        let end = r.end.min(slice_text.len());
                        (r.start < end).then_some((r.start..end, s))
                    })
                    .collect();
                StyledText::new(slice_text).with_highlights(filtered)
            })
            .collect()
    }
}

impl Drop for TerminalState {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_pty_reader(mut reader: Box<dyn Read + Send>, tx: async_channel::Sender<TerminalEvent>) {
    std::thread::Builder::new()
        .name("luna-pty-reader".into())
        .spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send_blocking(TerminalEvent::Output(buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = tx.send_blocking(TerminalEvent::Exited);
        })
        .ok();
}

fn map_vt_color(c: vt100::Color) -> Option<Hsla> {
    match c {
        vt100::Color::Default => None,
        vt100::Color::Idx(i) => Some(ansi_idx_color(i)),
        vt100::Color::Rgb(r, g, b) => {
            let hex = ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | 0xFF;
            Some(rgba(hex).into())
        }
    }
}

fn ansi_idx_color(i: u8) -> Hsla {
    let hex = match i {
        0 => 0x1E222AFF,
        1 => 0xEF4444FF,
        2 => 0x22C55EFF,
        3 => 0xEAB308FF,
        4 => 0x3B82F6FF,
        5 => 0xA855F7FF,
        6 => 0x06B6D4FF,
        7 => 0xD4D4D8FF,
        8 => 0x52525BFF,
        9 => 0xF87171FF,
        10 => 0x4ADE80FF,
        11 => 0xFACC15FF,
        12 => 0x60A5FAFF,
        13 => 0xC084FCFF,
        14 => 0x22D3EEFF,
        15 => 0xF4F4F5FF,
        16..=231 => {
            let idx = i - 16;
            let r = (idx / 36) * 51;
            let g = ((idx % 36) / 6) * 51;
            let b = (idx % 6) * 51;
            ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | 0xFF
        }
        232..=255 => {
            let v = (i - 232) * 10 + 8;
            ((v as u32) << 24) | ((v as u32) << 16) | ((v as u32) << 8) | 0xFF
        }
    };
    rgba(hex).into()
}

/// Converte um evento de teclado do GPUI em bytes para o PTY.
pub fn key_to_pty_bytes(ev: &gpui::KeyDownEvent) -> Option<Vec<u8>> {
    let ks = &ev.keystroke;
    let m = &ks.modifiers;
    let key = ks.key.as_str();

    if m.control && !m.alt && !m.platform {
        if key.len() == 1 {
            let b = key.as_bytes()[0].to_ascii_lowercase();
            if b.is_ascii_lowercase() {
                return Some(vec![b - b'a' + 1]);
            }
        }
        if key == "space" {
            return Some(vec![0]);
        }
    }

    let seq: &[u8] = match key {
        "enter" | "return" => b"\r",
        "backspace" => b"\x7f",
        "tab" => b"\t",
        "escape" => b"\x1b",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "home" => b"\x1b[H",
        "end" => b"\x1b[F",
        "delete" => b"\x1b[3~",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        _ => {
            if let Some(ref ch) = ks.key_char
                && !m.control
                && !m.platform
                && !ch.is_empty()
            {
                return Some(ch.as_bytes().to_vec());
            }
            if !m.control && !m.alt && !m.platform && key.len() == 1 {
                return Some(key.as_bytes().to_vec());
            }
            return None;
        }
    };
    Some(seq.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_pty_inicia_e_responde_comando() {
        let mut term = TerminalState::default();
        let cwd = std::env::temp_dir();
        let rx = term.start(&cwd).expect("shell PTY deve iniciar");
        // Envia apenas quando o shell emitir o primeiro prompt (ou apos curto atraso).
        let mut sent = false;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while std::time::Instant::now() < deadline {
            match rx.try_recv() {
                Ok(TerminalEvent::Output(bytes)) => {
                    term.process_bytes(&bytes);
                    if !sent {
                        term.send_bytes(b"echo LUNA_PTY_OK\r");
                        sent = true;
                    }
                    if term.screen_text().contains("LUNA_PTY_OK") {
                        break;
                    }
                }
                Ok(TerminalEvent::Exited) => {
                    eprintln!("PTY EXITED EARLY!");
                    break;
                }
                Err(_) => {
                    if !sent {
                        std::thread::sleep(std::time::Duration::from_millis(200));
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(40));
                    }
                }
            }
        }
        let text = term.screen_text();
        term.stop();
        assert!(text.contains("LUNA_PTY_OK"), "saida recebida: {text:?}");
    }
}
