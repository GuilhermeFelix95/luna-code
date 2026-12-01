//! Nucleo do daemon: dono dos processos das CLIs e do estado das sessoes.
//!
//! Responsabilidades: ciclo de vida das sessoes, historico de eventos (reanexar com `from`),
//! regras de permissao, persistencia em SQLite e o servidor JSON-RPC do IPC.
//! Nao conhece a UI e nao pode depender dela nem do GPUI.
//!
//! Origem do codigo: validado em `spikes/spike/src/daemon.rs` (S7).
