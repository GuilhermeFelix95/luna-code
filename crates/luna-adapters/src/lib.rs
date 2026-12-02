//! Adaptadores das CLIs: ACP (`opencode`, `antigravity`), Claude Code (`claude`) e Codex (`codex`).
//!
//! Cada adaptador lanca a CLI real e traduz o canal estruturado dela para `luna_protocol::Event`.
//! Regras de arquitetura:
//! - a traducao e uma maquina de estados pura, sem E/S (`acp::Translator`, `claude::Translator`,
//!   `codex::Translator`), testada sem processo;
//! - a E/S do processo (lancar, ler e escrever linhas) fica separada e fina;
//! - depende somente de `luna-protocol`.
//!
//! Origem do codigo: migrado de `spikes/spike/src/{acp,claude,codex}.rs`.

pub mod acp;
mod adapter;
mod any;
pub mod claude;
pub mod codex;
pub mod fixture;
mod process;
mod question;
mod record;
mod rpc;
mod scripted;

pub use acp::{AcpAdapter, AcpOptions, Translator};
pub use adapter::{Adapter, Error, Result};
pub use any::AnyAdapter;
pub use claude::{ClaudeAdapter, ClaudeOptions};
pub use codex::{CodexAdapter, CodexOptions};
pub use process::resolve_command;
pub use record::Recorder;
pub use scripted::{Script, ScriptedAdapter, Step, Turn};
