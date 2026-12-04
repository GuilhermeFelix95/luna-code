//! Contrato do Luna: o que a GUI e o `run` enxergam. Nenhum formato de CLI atravessa esta fronteira.
//!
//! Sem E/S e sem runtime assincrono: so tipos e funcoes puras, faceis de testar.
//! Especificacao: `specs/api/protocol.md`.

pub mod api;
pub mod events;
pub mod jsonrpc;
pub mod plugins;

/// Versao do contrato de eventos. Mudancas incompativeis incrementam este numero.
pub const PROTOCOL_VERSION: u32 = 2;

pub use events::{CommandInfo, CommandSource, Decision, Event, Question, QuestionOption, QuestionOutcome, Role, State};
