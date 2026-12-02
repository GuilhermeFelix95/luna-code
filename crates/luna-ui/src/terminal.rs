//! Terminal interativo persistente na sidebar direita (stdio pipes com sessao continua).

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
};

const MAX_LINES: usize = 800;

#[derive(Default)]
pub struct TerminalState {
    pub cwd: Option<PathBuf>,
    pub output: String,
    pub running: bool,
    pub error: Option<String>,
    stdin: Option<ChildStdin>,
    child: Option<Child>,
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
        self.output = format!("{} >\n", cwd.display());

        let mut cmd = if cfg!(windows) {
            let mut c = Command::new("powershell.exe");
            c.args(["-NoLogo", "-NoProfile", "-NoExit", "-Command", "-"]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                c.creation_flags(CREATE_NO_WINDOW);
            }
            c
        } else {
            let sh = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
            Command::new(sh)
        };

        cmd.current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(format!("falha ao iniciar shell: {e}"));
                return None;
            }
        };

        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        self.stdin = stdin;
        self.child = Some(child);
        self.running = true;

        let (tx, rx) = async_channel::unbounded();

        if let Some(out) = stdout {
            spawn_pipe_reader(out, tx.clone(), true);
        }
        if let Some(err) = stderr {
            spawn_pipe_reader(err, tx, false);
        }

        Some(rx)
    }

    pub fn stop(&mut self) {
        self.stdin = None;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.running = false;
    }

    pub fn send_line(&mut self, line: &str) {
        self.append_output(&format!("> {line}\n"));
        let Some(w) = self.stdin.as_mut() else { return };
        if w.write_all(line.as_bytes()).is_err() || w.write_all(b"\n").is_err() || w.flush().is_err() {
            self.running = false;
        }
    }

    pub fn interrupt_restart(&mut self, cwd: &Path) -> Option<async_channel::Receiver<TerminalEvent>> {
        self.append_output("\n^C\n");
        self.start(cwd)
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

impl Drop for TerminalState {
    fn drop(&mut self) {
        self.stop();
    }
}

fn spawn_pipe_reader<R: Read + Send + 'static>(
    mut reader: R,
    tx: async_channel::Sender<TerminalEvent>,
    notify_exit: bool,
) {
    std::thread::Builder::new()
        .name("luna-term-reader".into())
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
            if notify_exit {
                let _ = tx.send_blocking(TerminalEvent::Exited);
            }
        })
        .ok();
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
            '\r' => {}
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

    #[test]
    fn shell_inicia_e_responde_comando() {
        let mut term = TerminalState::default();
        let cwd = std::env::temp_dir();
        let rx = term.start(&cwd).expect("shell deve iniciar");
        term.send_line("echo LUNA_TERM_OK");
        // O PowerShell nao emite nada antes do primeiro comando, e a linha fica no stdin ate ele subir. O prazo e so
        // o limite para falhar: o teste retorna assim que o marcador chega (~1 s sem carga). Medido em Windows com
        // 32 shells em paralelo e 6 processos de CPU: a subida levou de 11 s a 21 s, e 8 s falhava em 74 de 96
        // execucoes (saida vazia), sem perder o comando.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut collected = String::new();
        while std::time::Instant::now() < deadline {
            match rx.try_recv() {
                Ok(TerminalEvent::Output(chunk)) => {
                    collected.push_str(&strip_ansi(&chunk));
                    if collected.contains("LUNA_TERM_OK") {
                        break;
                    }
                }
                Ok(TerminalEvent::Exited) => break,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(40)),
            }
        }
        term.stop();
        assert!(collected.contains("LUNA_TERM_OK"), "saida recebida: {collected:?}");
    }
}
