//! Um tipo concreto que reune os adaptadores. O daemon trabalha com ele: `async fn` em trait nao e
//! compativel com objetos (`dyn`), e um enum evita alocacao e deixa o compilador provar `Send`.

use crate::{AcpAdapter, Adapter, ClaudeAdapter, CodexAdapter, Result, ScriptedAdapter};
use luna_protocol::Decision;

pub enum AnyAdapter {
    /// Em `Box`: o adaptador ACP e bem maior que os outros (496 bytes contra 136).
    Acp(Box<AcpAdapter>),
    Claude(Box<ClaudeAdapter>),
    Codex(Box<CodexAdapter>),
    /// Para testes e demonstracoes (nao lanca CLI).
    Scripted(ScriptedAdapter),
}

impl From<AcpAdapter> for AnyAdapter {
    fn from(a: AcpAdapter) -> Self {
        AnyAdapter::Acp(Box::new(a))
    }
}

impl From<ClaudeAdapter> for AnyAdapter {
    fn from(a: ClaudeAdapter) -> Self {
        AnyAdapter::Claude(Box::new(a))
    }
}

impl From<CodexAdapter> for AnyAdapter {
    fn from(a: CodexAdapter) -> Self {
        AnyAdapter::Codex(Box::new(a))
    }
}

impl From<ScriptedAdapter> for AnyAdapter {
    fn from(a: ScriptedAdapter) -> Self {
        AnyAdapter::Scripted(a)
    }
}

impl Adapter for AnyAdapter {
    async fn start(&mut self) -> Result<String> {
        match self {
            Self::Acp(a) => a.start().await,
            Self::Claude(a) => a.start().await,
            Self::Codex(a) => a.start().await,
            Self::Scripted(a) => a.start().await,
        }
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        match self {
            Self::Acp(a) => a.resume(session_ref).await,
            Self::Claude(a) => a.resume(session_ref).await,
            Self::Codex(a) => a.resume(session_ref).await,
            Self::Scripted(a) => a.resume(session_ref).await,
        }
    }

    async fn prompt(&mut self, text: &str) -> Result<()> {
        match self {
            Self::Acp(a) => a.prompt(text).await,
            Self::Claude(a) => a.prompt(text).await,
            Self::Codex(a) => a.prompt(text).await,
            Self::Scripted(a) => a.prompt(text).await,
        }
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        match self {
            Self::Acp(a) => a.respond_permission(id, decision).await,
            Self::Claude(a) => a.respond_permission(id, decision).await,
            Self::Codex(a) => a.respond_permission(id, decision).await,
            Self::Scripted(a) => a.respond_permission(id, decision).await,
        }
    }

    async fn respond_permission_with_answers(
        &mut self,
        id: &str,
        decision: Decision,
        answers: Option<serde_json::Value>,
    ) -> Result<()> {
        match self {
            Self::Acp(a) => a.respond_permission_with_answers(id, decision, answers).await,
            Self::Claude(a) => a.respond_permission_with_answers(id, decision, answers).await,
            Self::Codex(a) => a.respond_permission_with_answers(id, decision, answers).await,
            Self::Scripted(a) => a.respond_permission_with_answers(id, decision, answers).await,
        }
    }

    async fn set_model(&mut self, model: &str, effort: Option<&str>) -> Result<()> {
        match self {
            Self::Acp(a) => a.set_model(model, effort).await,
            Self::Claude(a) => a.set_model(model, effort).await,
            Self::Codex(a) => a.set_model(model, effort).await,
            Self::Scripted(a) => a.set_model(model, effort).await,
        }
    }

    async fn set_permission_mode(&mut self, mode: &str) -> Result<()> {
        match self {
            Self::Acp(a) => a.set_permission_mode(mode).await,
            Self::Claude(a) => a.set_permission_mode(mode).await,
            Self::Codex(a) => a.set_permission_mode(mode).await,
            Self::Scripted(a) => a.set_permission_mode(mode).await,
        }
    }

    async fn interrupt(&mut self) -> Result<()> {
        match self {
            Self::Acp(a) => a.interrupt().await,
            Self::Claude(a) => a.interrupt().await,
            Self::Codex(a) => a.interrupt().await,
            Self::Scripted(a) => a.interrupt().await,
        }
    }

    async fn close(&mut self) {
        match self {
            Self::Acp(a) => a.close().await,
            Self::Claude(a) => a.close().await,
            Self::Codex(a) => a.close().await,
            Self::Scripted(a) => a.close().await,
        }
    }
}
