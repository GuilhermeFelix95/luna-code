//! Interface comum dos adaptadores. A GUI e o daemon so falam com isto;
//! os eventos saem pelo canal devolvido na criacao de cada adaptador.

use crate::events::Decision;
use anyhow::Result;

#[allow(async_fn_in_trait)]
pub trait Adapter {
    /// Inicia uma sessao nova (faz o handshake da CLI). Devolve a referencia para retomar depois.
    async fn start(&mut self) -> Result<String>;
    /// Retoma uma sessao pela referencia guardada.
    async fn resume(&mut self, session_ref: &str) -> Result<String>;
    async fn prompt(&mut self, text: &str) -> Result<()>;
    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()>;
    async fn interrupt(&mut self) -> Result<()>;
    async fn close(&mut self);
}
