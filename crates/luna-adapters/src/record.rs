//! Gravador opt-in das linhas JSON-RPC trocadas com a CLI, para criar fixtures de teste.
//!
//! Formato: um objeto JSON por linha, `{"dir":"in"|"out","msg":<mensagem>}`; linha que nao e JSON
//! vira `{"dir":"in","garbage":"..."}`. **Atencao:** a gravacao contem os prompts e as respostas
//! da sessao. Antes de guardar como fixture, passe pelo sanitizador (`examples/sanitize_fixture.rs`).

use serde_json::{json, Value};
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
    sync::Mutex,
};

pub struct Recorder {
    file: Mutex<File>,
}

impl Recorder {
    pub fn create(path: &Path) -> io::Result<Self> {
        Ok(Self { file: Mutex::new(File::create(path)?) })
    }

    /// Linha recebida da CLI, exatamente como chegou.
    pub fn record_in(&self, line: &str) {
        let rec = match serde_json::from_str::<Value>(line) {
            Ok(msg) => json!({ "dir": "in", "msg": msg }),
            Err(_) => json!({ "dir": "in", "garbage": line }),
        };
        self.write(&rec);
    }

    /// Mensagem enviada a CLI.
    pub fn record_out(&self, msg: &Value) {
        self.write(&json!({ "dir": "out", "msg": msg }));
    }

    fn write(&self, rec: &Value) {
        let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
        // Gravar e auxiliar: uma falha de disco nao deve derrubar a sessao.
        let _ = writeln!(f, "{rec}").and_then(|()| f.flush());
    }
}
