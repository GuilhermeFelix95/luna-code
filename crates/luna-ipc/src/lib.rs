//! Transporte local do IPC (specs/api/protocol.md, secao 1).
//!
//! Uma interface unica para o servidor (daemon) e para o cliente (UI e `luna run`), com uma
//! implementacao por plataforma: named pipe no Windows e socket Unix em Linux e macOS.
//!
//! Garantias de seguranca (todas verificadas por testes):
//! - acesso somente ao usuario atual (DACL de uma unica ACE no Windows; diretorio 0700 e socket
//!   0600 no Unix, com conferencia de dono e de credencial do par);
//! - instancia unica: um segundo servidor no mesmo endpoint recebe `AddrInUse`;
//! - sem porta de rede e sem clientes remotos;
//! - o cliente confere que quem esta do outro lado pertence ao mesmo usuario (anti-impostor).
//!
//! Origem do codigo: validado em `spikes/spike/src/ipc.rs` (S7).

use std::io;

pub mod client;
pub mod framing;
pub mod process;

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
use windows as platform;

pub use client::Client;
pub use platform::{Connection, Listener};

/// Endereco do daemon. Um por usuario; o mesmo valor serve ao servidor e aos clientes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint(String);

impl Endpoint {
    /// Endereco padrao do daemon do usuario atual.
    pub fn current_user() -> io::Result<Self> {
        platform::endpoint(None).map(Self)
    }

    /// Endereco com sufixo, para varias instancias (testes, perfis). Use sufixos curtos: o caminho
    /// de um socket Unix tem limite de tamanho.
    pub fn with_suffix(suffix: &str) -> io::Result<Self> {
        if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "sufixo deve ser alfanumerico (aceita - e _)"));
        }
        platform::endpoint(Some(suffix)).map(Self)
    }

    /// Nome do pipe ou caminho do socket (para mensagens e logs).
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Resultado da auditoria de seguranca de um servidor em execucao.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audit {
    /// `true` somente se o endpoint esta acessivel apenas ao usuario atual.
    pub restricted_to_current_user: bool,
    /// Descricao legivel do que foi encontrado (DACL em SDDL, ou dono e modos no Unix).
    pub details: String,
}

/// Conecta ao daemon do `endpoint`. Falha se ninguem estiver ouvindo ou se o servidor nao
/// pertencer ao usuario atual.
pub async fn connect(endpoint: &Endpoint) -> io::Result<Connection> {
    platform::connect(endpoint.as_str()).await
}

/// Erro padrao de "ja existe um daemon neste endpoint".
pub(crate) fn already_running(endpoint: &str) -> io::Error {
    io::Error::new(io::ErrorKind::AddrInUse, format!("ja existe um daemon em {endpoint}"))
}
