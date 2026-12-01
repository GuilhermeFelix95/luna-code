//! Transporte local do IPC (specs/api/protocol.md, secao 1).
//!
//! Uma interface unica para o servidor (daemon) e o cliente (UI e `luna run`), com uma
//! implementacao por plataforma: named pipe no Windows e socket Unix em Linux e macOS.
//! Seguranca: acesso somente ao usuario atual, instancia unica, sem porta de rede.
//! E o unico crate onde `unsafe` e esperado (ACL do Windows).
//!
//! Origem do codigo: validado em `spikes/spike/src/ipc.rs` (S7). Falta o socket Unix.
