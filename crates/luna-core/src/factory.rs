//! De onde vem o adaptador de cada CLI. Em producao e a `DefaultFactory`; em testes, uma fabrica
//! propria devolve adaptadores roteirizados (sem CLI instalada).

use luna_adapters::{AcpAdapter, AcpOptions, AnyAdapter, Error};
use luna_protocol::Event;
use std::path::Path;
use tokio::sync::mpsc;

#[derive(Debug)]
pub enum FactoryError {
    /// Nome de CLI desconhecido.
    Unsupported(String),
    /// A CLI e conhecida, mas nao iniciou.
    Adapter(Error),
}

pub trait AdapterFactory: Send + Sync + 'static {
    /// Cria o adaptador para `cli` em `cwd`. Deve ser chamado dentro de um runtime tokio.
    fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError>;
}

/// CLIs suportadas hoje: `opencode` e `gemini` (ACP). Claude Code e Codex entram quando migrados.
pub struct DefaultFactory;

impl AdapterFactory for DefaultFactory {
    fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        let opts = match cli {
            "opencode" => AcpOptions::opencode(cwd),
            "gemini" => AcpOptions::gemini(cwd),
            other => return Err(FactoryError::Unsupported(format!("CLI nao suportada: {other} (suportadas: opencode, gemini)"))),
        };
        AcpAdapter::spawn(opts).map(|(a, rx)| (AnyAdapter::from(a), rx)).map_err(FactoryError::Adapter)
    }
}
