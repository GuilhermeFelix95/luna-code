//! De onde vem o adaptador de cada CLI. Em producao e a `DefaultFactory`; em testes, uma fabrica
//! propria devolve adaptadores roteirizados (sem CLI instalada).

use luna_adapters::{AcpAdapter, AcpOptions, AnyAdapter, ClaudeAdapter, ClaudeOptions, CodexAdapter, CodexOptions, Error};
use luna_protocol::{api::ModelInfo, Event};
use std::{future::Future, path::Path, pin::Pin};
use tokio::sync::mpsc;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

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
    pub env: Vec<(String, String)>,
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

    /// Consulta os modelos anunciados pela CLI em `cwd`.
    fn list_models<'a>(&'a self, cli: &'a str, _cwd: &'a Path) -> BoxFuture<'a, Result<Vec<ModelInfo>, FactoryError>> {
        Box::pin(async move { Err(FactoryError::Unsupported(format!("CLI nao suportada: {cli}"))) })
    }
}

/// Opcoes do adaptador ACP para as CLIs que o usam, ou `None` se `cli` nao e ACP.
/// O effort so vale na Antigravity (`thought_level`); as outras nao anunciam essa opcao.
fn acp_options(cli: &str, cwd: &Path, opts: &SessionOptions) -> Option<AcpOptions> {
    let (base, effort) = match cli {
        "opencode" => (AcpOptions::opencode(cwd), None),
        "antigravity" => (AcpOptions::antigravity(cwd), opts.effort.clone()),
        _ => return None,
    };
    let mode = opts.permission_mode.clone().unwrap_or_else(|| "allow_all".into());
    Some(AcpOptions { model: opts.model.clone(), effort, permission_mode: Some(mode), env: opts.env.clone(), ..base })
}

/// CLIs suportadas: `opencode`, `antigravity` (ACP), `claude` e `codex`.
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
        // Sem modo explicito, vale o padrao de sessao nova: allow_all (specs/business-rules.md).
        let allow_all = opts.permission_mode.as_deref().unwrap_or("allow_all") == "allow_all";
        if let Some(acp) = acp_options(cli, cwd, opts) {
            return AcpAdapter::spawn(acp).map(|(a, rx)| (AnyAdapter::from(a), rx)).map_err(FactoryError::Adapter);
        }
        match cli {
            "claude" => {
                let mut co = ClaudeOptions::new(cwd);
                co.model = opts.model.clone();
                co.effort = opts.effort.clone();
                co.env = opts.env.clone();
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
                xo.env = opts.env.clone();
                if allow_all {
                    xo.approval_policy = "never".into();
                    xo.sandbox = "danger-full-access".into();
                }
                CodexAdapter::spawn(xo).map(|(a, rx)| (AnyAdapter::from(a), rx)).map_err(FactoryError::Adapter)
            }
            other => Err(FactoryError::Unsupported(format!(
                "CLI nao suportada: {other} (suportadas: opencode, antigravity, claude, codex)"
            ))),
        }
    }

    fn list_models<'a>(&'a self, cli: &'a str, cwd: &'a Path) -> BoxFuture<'a, Result<Vec<ModelInfo>, FactoryError>> {
        Box::pin(async move {
            match cli {
                "opencode" => AcpAdapter::probe_models(AcpOptions::opencode(cwd)).await.map_err(FactoryError::Adapter),
                "antigravity" => AcpAdapter::probe_models(AcpOptions::antigravity(cwd)).await.map_err(FactoryError::Adapter),
                "claude" => ClaudeAdapter::probe_models(&ClaudeOptions::new(cwd)).await.map_err(FactoryError::Adapter),
                "codex" => CodexAdapter::probe_models(CodexOptions::new(cwd)).await.map_err(FactoryError::Adapter),
                other => Err(FactoryError::Unsupported(format!(
                    "CLI nao suportada: {other} (suportadas: opencode, antigravity, claude, codex)"
                ))),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravity_vira_agy_acp_com_modelo_e_effort() {
        let opts = SessionOptions { model: Some("claude-sonnet-5-5".into()), effort: Some("low".into()), ..SessionOptions::default() };
        let o = acp_options("antigravity", Path::new("/p"), &opts).expect("antigravity e ACP");
        assert_eq!((o.cli.as_str(), o.command.as_str(), o.args.as_slice()), ("antigravity", "agy", ["acp".to_string()].as_slice()));
        assert_eq!((o.model.as_deref(), o.effort.as_deref()), (Some("claude-sonnet-5-5"), Some("low")));
    }

    #[test]
    fn effort_nao_vai_para_clis_acp_sem_thought_level() {
        let opts = SessionOptions { effort: Some("low".into()), ..SessionOptions::default() };
        assert_eq!(acp_options("opencode", Path::new("/p"), &opts).unwrap().effort, None);
        assert!(acp_options("claude", Path::new("/p"), &opts).is_none(), "claude nao e ACP");
    }

    #[test]
    fn cli_desconhecida_lista_antigravity_entre_as_suportadas() {
        match DefaultFactory.create("xyz", Path::new("/p")) {
            Err(FactoryError::Unsupported(m)) => assert!(m.contains("antigravity"), "{m}"),
            other => panic!("esperava Unsupported, veio {:?}", other.map(|_| ())),
        }
    }

    #[test]
    fn gemini_nao_e_mais_suportada() {
        match DefaultFactory.create("gemini", Path::new("/p")) {
            Err(FactoryError::Unsupported(m)) => {
                let list = m.split("suportadas:").nth(1).unwrap_or("");
                assert!(!list.contains("gemini"), "{m}");
            }
            other => panic!("esperava Unsupported, veio {:?}", other.map(|_| ())),
        }
    }
}
