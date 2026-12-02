//! Terminal interativo real (PTY) na sidebar direita usando `portable-pty`.

use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

const MAX_LINES: usize = 800;

#[derive(Default)]
pub struct TerminalState {
    pub cwd: Option<PathBuf>,
    pub output: String,
    pub running: bool,
    pub error: Option<String>,
    writer: Option<Box<dyn Write + Send>>,
    _master: Option<Box<dyn MasterPty + Send>>,
}

impl TerminalState {
    pub fn ensure_started(&mut self, cwd: &Path) -> Option<async_channel::Receiver<TerminalEvent>> {
        if self.running && self.cwd.as_deref() == Some(cwd) {
            return None;
        }
        self.start(cwd)
    }

    pub fn start(&mut self, cwd: &Path) -> Option<async_channel::Receiver<TerminalEvent>> {
        self.stop();
        self.cwd = Some(cwd.to_path_buf());
        self.error = None;

        let pty_system = native_pty_system();
        let pair = match pty_system.openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        }) {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(format!("falha ao abrir PTY: {e}"));
                return None;
            }
        };

        let shell = if cfg!(windows) {
            "powershell.exe".to_string()
        } else {
            std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
        };
        let mut cmd = CommandBuilder::new(&shell);
        if cfg!(windows) {
            cmd.arg("-NoLogo");
        }
        cmd.cwd(cwd);

        let mut child = match pair.slave.spawn_command(cmd) {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(format!("falha ao iniciar shell: {e}"));
                return None;
            }
        };
        drop(pair.slave);

        let mut reader = match pair.master.try_clone_reader() {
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

        self.writer = Some(writer);
        self._master = Some(pair.master);
        self.running = true;

        let (tx, rx) = async_channel::unbounded();
        std::thread::Builder::new()
            .name("luna-pty-reader".into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let chunk = String::from_utf8_lossy(&buf[..n]).into_owned();
                            if tx.send_blocking(TerminalEvent::Output(chunk)).is_err() {
                                break;
                            }
                        }
                    }
                }
                let _ = child.wait();
                let _ = tx.send_blocking(TerminalEvent::Exited);
            })
            .ok();

        Some(rx)
    }

    pub fn stop(&mut self) {
        self.writer = None;
        self._master = None;
        self.running = false;
    }

    pub fn send_line(&mut self, line: &str) {
        let Some(w) = self.writer.as_mut() else { return };
        let eol = if cfg!(windows) { "\r\n" } else { "\n" };
        let _ = w.write_all(line.as_bytes());
        let _ = w.write_all(eol.as_bytes());
        let _ = w.flush();
    }

    pub fn send_ctrl_c(&mut self) {
        if let Some(w) = self.writer.as_mut() {
            let _ = w.write_all(&[0x03]);
            let _ = w.flush();
        }
    }

    pub fn clear(&mut self) {
        self.output.clear();
    }

    pub fn append_output(&mut self, raw: &str) {
        let clean = strip_ansi(raw);
        if clean.is_empty() {
            return;
        }
        self.output.push_str(&clean);
        let line_count = self.output.lines().count();
        if line_count > MAX_LINES {
            let skip = line_count - MAX_LINES;
            let trimmed: Vec<&str> = self.output.lines().skip(skip).collect();
            self.output = trimmed.join("\n");
            if clean.ends_with('\n') {
                self.output.push('\n');
            }
        }
    }
}

pub enum TerminalEvent {
    Output(String),
    Exited,
}

/// Remove sequencias de escape ANSI/VT e `\r` isolados para exibicao limpa no painel.
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            },
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    // Ignora carriage return solitario usado por spinners/prompts.
                }
            }
            '\x00'..='\x08' | '\x0b'..='\x0c' | '\x0e'..='\x1a' | '\x1c'..='\x1f' => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limpa_sequencias_ansi_csi_e_osc() {
        let raw = "\x1b]0;PowerShell\x07\x1b[32mPS C:\\app>\x1b[0m cargo test\r\nok\r\n";
        assert_eq!(strip_ansi(raw), "PS C:\\app> cargo test\nok\n");
    }
}
