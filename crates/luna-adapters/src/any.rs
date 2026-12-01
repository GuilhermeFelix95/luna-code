//! Um tipo concreto que reune os adaptadores. O daemon trabalha com ele: `async fn` em trait nao e
//! compativel com objetos (`dyn`), e um enum evita alocacao e deixa o compilador provar `Send`.

use crate::{AcpAdapter, Adapter, Result, ScriptedAdapter};
use luna_protocol::Decision;

pub enum AnyAdapter {
    /// Em `Box`: o adaptador ACP e bem maior que os outros (496 bytes contra 136).
    Acp(Box<AcpAdapter>),
    /// Para testes e demonstracoes (nao lanca CLI).
    Scripted(ScriptedAdapter),
}

impl From<AcpAdapter> for AnyAdapter {
    fn from(a: AcpAdapter) -> Self {
        AnyAdapter::Acp(Box::new(a))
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
            Self::Scripted(a) => a.start().await,
        }
    }

    async fn resume(&mut self, session_ref: &str) -> Result<String> {
        match self {
            Self::Acp(a) => a.resume(session_ref).await,
            Self::Scripted(a) => a.resume(session_ref).await,
        }
    }

    async fn prompt(&mut self, text: &str) -> Result<()> {
        match self {
            Self::Acp(a) => a.prompt(text).await,
            Self::Scripted(a) => a.prompt(text).await,
        }
    }

    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()> {
        match self {
            Self::Acp(a) => a.respond_permission(id, decision).await,
            Self::Scripted(a) => a.respond_permission(id, decision).await,
        }
    }

    async fn interrupt(&mut self) -> Result<()> {
        match self {
            Self::Acp(a) => a.interrupt().await,
            Self::Scripted(a) => a.interrupt().await,
        }
    }

    async fn close(&mut self) {
        match self {
            Self::Acp(a) => a.close().await,
            Self::Scripted(a) => a.close().await,
        }
    }
}
