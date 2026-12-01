//! Adaptadores das CLIs (ACP agora; Claude Code e Codex a migrar).
//!
//! Cada adaptador lanca a CLI real e traduz o canal estruturado dela para `luna_protocol::Event`.
//! Regras de arquitetura:
//! - a traducao e uma maquina de estados pura, sem E/S (`acp::Translator`), testada com sessoes
//!   reais gravadas em `tests/fixtures/`;
//! - a E/S do processo (lancar, ler e escrever linhas) fica separada e fina;
//! - depende somente de `luna-protocol`.
//!
//! Origem do codigo: validado em `spikes/spike/src/acp.rs` (resultados em `specs/reports/spike-report.md`).

pub mod acp;
mod adapter;
mod any;
pub mod fixture;
mod process;
mod record;
mod rpc;
mod scripted;

pub use acp::{AcpAdapter, AcpOptions, Translator};
pub use adapter::{Adapter, Error, Result};
pub use any::AnyAdapter;
pub use scripted::{Script, ScriptedAdapter, Step, Turn};
pub use process::resolve_command;
pub use record::Recorder;
