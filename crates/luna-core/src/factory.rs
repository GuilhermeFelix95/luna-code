//! De onde vem o adaptador de cada CLI. Em producao e a `DefaultFactory`; em testes, uma fabrica
//! propria devolve adaptadores roteirizados (sem CLI instalada).

use luna_adapters::{AcpAdapter, AcpOptions, AnyAdapter, ClaudeAdapter, ClaudeOptions, CodexAdapter, CodexOptions, Error};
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

#[derive(Debug, Clone, Default)]
pub struct SessionOptions {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
}

pub trait AdapterFactory: Send + Sync + 'static {
    /// Cria o adaptador para `cli` em `cwd`. Deve ser chamado dentro de um runtime tokio.
    fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError>;

    /// Cria o adaptador com opcoes de modelo, effort e permissao.
    fn create_with_options(
        &self,
        cli: &str,
        cwd: &Path,
        _opts: &SessionOptions,
    ) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        self.create(cli, cwd)
    }
}

/// CLIs suportadas: `opencode`, `gemini` (ACP), `claude` e `codex`.
pub struct DefaultFactory;

impl AdapterFactory for DefaultFactory {
    fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        self.create_with_options(cli, cwd, &SessionOptions::default())
    }

    fn create_with_options(
        &self,
        cli: &str,
        cwd: &Path,
        opts: &SessionOptions,
    ) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        let allow_all = opts.permission_mode.as_deref() == Some("allow_all");
        match cli {
            "opencode" => AcpAdapter::spawn(AcpOptions::opencode(cwd))
                .map(|(a, rx)| (AnyAdapter::from(a), rx))
                .map_err(FactoryError::Adapter),
            "gemini" => AcpAdapter::spawn(AcpOptions::gemini(cwd))
                .map(|(a, rx)| (AnyAdapter::from(a), rx))
                .map_err(FactoryError::Adapter),
            "claude" => {
                let mut co = ClaudeOptions::new(cwd);
                co.model = opts.model.clone();
                co.effort = opts.effort.clone();
                if allow_all {
                    co.permission_mode = "bypassPermissions".into();
                }
                let (a, rx) = ClaudeAdapter::new(co);
                Ok((AnyAdapter::from(a), rx))
            }
            "codex" => {
                let mut xo = CodexOptions::new(cwd);
                xo.model = opts.model.clone();
                xo.effort = opts.effort.clone();
                if allow_all {
                    xo.approval_policy = "never".into();
                }
                CodexAdapter::spawn(xo).map(|(a, rx)| (AnyAdapter::from(a), rx)).map_err(FactoryError::Adapter)
            }
            other => Err(FactoryError::Unsupported(format!(
                "CLI nao suportada: {other} (suportadas: opencode, gemini, claude, codex)"
            ))),
        }
    }
}
