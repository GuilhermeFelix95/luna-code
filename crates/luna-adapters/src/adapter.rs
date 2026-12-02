//! Interface comum dos adaptadores e o tipo de erro. O daemon e a UI so falam com isto;
//! os eventos saem por um canal devolvido na criacao de cada adaptador.

use luna_protocol::{
    api::{QuestionAnswer, QuestionRespondOutcome},
    Decision,
};
use std::{fmt, io};

#[derive(Debug)]
pub enum Error {
    /// Nao foi possivel lancar a CLI (nao instalada, sem permissao...).
    Spawn { command: String, source: io::Error },
    /// A CLI esta instalada, mas sem login (`data: { cli, hint }`).
    NotAuthenticated { hint: String },
    Io(io::Error),
    /// A CLI respondeu com erro ou violou o protocolo.
    Protocol(String),
    /// A CLI nao suporta a operacao pedida (ex.: retomar sessao).
    Unsupported(String),
    /// Resposta a uma pergunta fora do formato (quantidade, indice, escolha ou texto). A pergunta segue pendente.
    InvalidAnswer(String),
    /// A CLI recusou retomar o `session_ref` informado (ativa plano B).
    ResumeRejected(String),
    /// Chamada invalida para o estado atual (ex.: prompt antes de `start`).
    State(String),
    Timeout(String),
    /// A conexao com a CLI terminou antes da resposta.
    Closed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Spawn { command, source } => write!(f, "nao consegui lancar `{command}`: {source}"),
            Error::NotAuthenticated { hint } => write!(f, "CLI nao autenticada (login: {hint})"),
            Error::Io(e) => write!(f, "erro de E/S: {e}"),
            Error::Protocol(m)
            | Error::Unsupported(m)
            | Error::InvalidAnswer(m)
            | Error::ResumeRejected(m)
            | Error::State(m)
            | Error::Timeout(m)
            | Error::Closed(m) => {
                f.write_str(m)
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Spawn { source, .. } => Some(source),
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[allow(async_fn_in_trait)]
pub trait Adapter {
    /// Inicia uma sessao nova (faz o handshake da CLI). Devolve a referencia para retomar depois.
    async fn start(&mut self) -> Result<String>;
    /// Retoma uma sessao pela referencia guardada.
    async fn resume(&mut self, session_ref: &str) -> Result<String>;
    async fn prompt(&mut self, text: &str) -> Result<()>;
    async fn respond_permission(&mut self, id: &str, decision: Decision) -> Result<()>;
    /// Resposta a uma pergunta (`AskUserQuestion`). Só o adaptador Claude tem perguntas hoje.
    async fn respond_question(&mut self, _id: &str, _outcome: QuestionRespondOutcome, _answers: &[QuestionAnswer]) -> Result<()> {
        Err(Error::Unsupported("perguntas nao suportadas por este adaptador".into()))
    }
    async fn set_model(&mut self, _model: &str, _effort: Option<&str>) -> Result<()> {
        Err(Error::Unsupported("set_model nao suportado por este adaptador".into()))
    }
    async fn set_permission_mode(&mut self, _mode: &str) -> Result<()> {
        Err(Error::Unsupported("set_permission_mode nao suportado por este adaptador".into()))
    }
    async fn interrupt(&mut self) -> Result<()>;
    async fn close(&mut self);
}
