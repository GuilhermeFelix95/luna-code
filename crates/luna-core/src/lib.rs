//! Nucleo do daemon: dono dos processos das CLIs e do estado das sessoes.
//!
//! - [`Core`]: sessoes, permissoes e historico de eventos (reanexar com `from`). Sem E/S de rede.
//! - [`serve`]: servidor JSON-RPC sobre o `luna-ipc` (specs/api/ipc-methods.md).
//! - [`AdapterFactory`]: de onde vem o adaptador de cada CLI (trocavel em testes).
//!
//! Nao conhece a UI e nao pode depender dela nem do GPUI.
//! Origem do codigo: validado em `spikes/spike/src/daemon.rs` (S7).

mod core;
mod db;
mod error;
mod factory;
mod mask;
pub mod plugins;
mod server;
mod session;
mod worktree;

pub use crate::core::{Core, CoreConfig};
pub use error::RpcFailure;
pub use factory::{AdapterFactory, BoxFuture, DefaultFactory, FactoryError, SessionOptions};
pub use server::serve;
