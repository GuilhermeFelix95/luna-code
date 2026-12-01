//! O nucleo do daemon: sessoes, permissoes e historico. Cada metodo do IPC (specs/api/ipc-methods.md)
//! tem uma funcao aqui; o servidor so traduz JSON-RPC para estas chamadas.

use crate::{
    error::RpcFailure,
    factory::{AdapterFactory, FactoryError, SessionOptions},
    session::{Session, Snapshot},
};
use luna_adapters::{Adapter, Error as AdapterError};
use luna_protocol::{
    api::{
        error_code, HelloParams, HelloResult, PermissionRespondParams, SessionCreateParams, SessionCreated, SessionListResult,
        SessionPromptParams, SessionResumeParams, SubscribeParams,
    },
    Event, PROTOCOL_VERSION,
};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::{mpsc, Notify};

#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// Eventos guardados por sessao (os mais antigos sao descartados). Padrao: 50.000.
    pub max_log_events: usize,
    /// Capacidade do canal ao vivo de cada sessao. Quem consumir mais devagar perde eventos e recebe `events.lagged`.
    pub broadcast_capacity: usize,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self { max_log_events: 50_000, broadcast_capacity: 4096 }
    }
}

pub struct Core {
    factory: Arc<dyn AdapterFactory>,
    config: CoreConfig,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    next_id: AtomicU64,
    shutdown: Notify,
}

/// Ultimas linhas do stderr da CLI, vistas nos eventos ja enfileirados (ajuda a explicar uma falha de inicio).
fn stderr_tail(rx: &mut mpsc::Receiver<Event>) -> Vec<String> {
    let mut lines = vec![];
    while let Ok(ev) = rx.try_recv() {
        if let Event::Raw { payload, .. } = ev
            && let Some(l) = payload["stderr"].as_str()
        {
            lines.push(l.to_string());
        }
    }
    let skip = lines.len().saturating_sub(20);
    lines.split_off(skip)
}

impl Core {
    pub fn new(factory: impl AdapterFactory) -> Arc<Self> {
        Self::with_config(factory, CoreConfig::default())
    }

    pub fn with_config(factory: impl AdapterFactory, config: CoreConfig) -> Arc<Self> {
        Arc::new(Self { factory: Arc::new(factory), config, sessions: Mutex::default(), next_id: AtomicU64::new(1), shutdown: Notify::new() })
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Session>>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, id: &str) -> Result<Arc<Session>, RpcFailure> {
        self.sessions().get(id).cloned().ok_or_else(|| RpcFailure::session_not_found(id))
    }

    pub fn hello(&self, p: HelloParams) -> Result<HelloResult, RpcFailure> {
        if p.protocol_version != PROTOCOL_VERSION {
            return Err(RpcFailure::new(
                error_code::PROTOCOL_MISMATCH,
                format!("versao do contrato incompativel: o cliente usa {}, o daemon usa {PROTOCOL_VERSION}", p.protocol_version),
            ));
        }
        Ok(HelloResult {
            protocol_version: PROTOCOL_VERSION,
            daemon_version: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            sessions: self.sessions().len() as u32,
        })
    }

    pub async fn create_session(&self, p: SessionCreateParams) -> Result<SessionCreated, RpcFailure> {
        let opts = SessionOptions {
            model: p.model,
            effort: p.effort,
            permission_mode: p.permission_mode,
        };
        let s = self.open(&p.cli, &p.cwd, None, opts).await?;
        Ok(created(&s))
    }

    /// Idempotente: se ja ha uma sessao ativa com a mesma CLI e `session_ref`, devolve a existente.
    pub async fn resume_session(&self, p: SessionResumeParams) -> Result<SessionCreated, RpcFailure> {
        let existing = self.sessions().values().find(|s| s.cli == p.cli && s.session_ref == p.session_ref).cloned();
        if let Some(s) = existing {
            return Ok(created(&s));
        }
        let s = self.open(&p.cli, &p.cwd, Some(&p.session_ref), SessionOptions::default()).await?;
        Ok(created(&s))
    }

    async fn open(&self, cli: &str, cwd: &str, resume: Option<&str>, opts: SessionOptions) -> Result<Arc<Session>, RpcFailure> {
        let path = Path::new(cwd);
        if !path.is_absolute() {
            return Err(RpcFailure::invalid_params(format!("cwd deve ser um caminho absoluto: {cwd}")));
        }
        if !path.is_dir() {
            return Err(RpcFailure::invalid_params(format!("cwd nao e uma pasta existente: {cwd}")));
        }
        let (mut adapter, mut rx) = self.factory.create_with_options(cli, path, &opts).map_err(|e| match e {
            FactoryError::Unsupported(m) => RpcFailure::new(error_code::CLI_UNSUPPORTED, m),
            FactoryError::Adapter(e) => RpcFailure::adapter_failed(e.to_string(), vec![]),
        })?;
        let started = match resume {
            Some(r) => adapter.resume(r).await,
            None => adapter.start().await,
        };
        let session_ref = match started {
            Ok(r) => r,
            Err(e) => {
                let stderr = stderr_tail(&mut rx);
                adapter.close().await;
                return Err(RpcFailure::adapter_failed(e.to_string(), stderr));
            }
        };

        let id = format!("s{}", self.next_id.fetch_add(1, Ordering::SeqCst));
        let session = Session::new(id.clone(), cli.to_string(), cwd.to_string(), session_ref.clone(), adapter, self.config.max_log_events, self.config.broadcast_capacity);

        // Eventos que a CLI ja emitiu durante o inicio: `session_started` vai primeiro (garantia do contrato: seq 1).
        let mut early = vec![];
        while let Ok(ev) = rx.try_recv() {
            early.push(ev);
        }
        let split = early.iter().position(|e| matches!(e, Event::SessionStarted { .. }));
        let started_event = match split {
            Some(i) => early.remove(i),
            None => Event::SessionStarted { cli: cli.to_string(), session_ref, cwd: cwd.to_string() },
        };
        session.push(started_event);
        for ev in early {
            session.push(ev);
        }

        let pump = session.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                pump.push(ev);
            }
        });
        self.sessions().insert(id, session.clone());
        Ok(session)
    }

    pub fn list_sessions(&self) -> SessionListResult {
        let mut sessions: Vec<_> = self.sessions().values().map(|s| s.info()).collect();
        // Ordem estavel: pelo numero do id (s2 antes de s10).
        sessions.sort_by_key(|i| i.session_id.trim_start_matches('s').parse::<u64>().unwrap_or(u64::MAX));
        SessionListResult { sessions }
    }

    pub async fn prompt(&self, p: SessionPromptParams) -> Result<(), RpcFailure> {
        if p.text.trim().is_empty() {
            return Err(RpcFailure::invalid_params("text nao pode ser vazio"));
        }
        let s = self.get(&p.session_id)?;
        if !s.begin_turn() {
            return Err(RpcFailure::new(error_code::TURN_IN_PROGRESS, format!("a sessao {} ja tem um turno em andamento", p.session_id)));
        }
        let result = s.adapter.lock().await.prompt(&p.text).await;
        if let Err(e) = result {
            s.abort_turn();
            return Err(RpcFailure::adapter_failed(e.to_string(), vec![]));
        }
        Ok(())
    }

    pub async fn interrupt(&self, session_id: &str) -> Result<(), RpcFailure> {
        let s = self.get(session_id)?;
        let r = s.adapter.lock().await.interrupt().await;
        r.map_err(|e| RpcFailure::adapter_failed(e.to_string(), vec![]))
    }

    pub async fn close_session(&self, session_id: &str) -> Result<(), RpcFailure> {
        let s = self.sessions().remove(session_id).ok_or_else(|| RpcFailure::session_not_found(session_id))?;
        s.adapter.lock().await.close().await;
        s.announce_closed();
        Ok(())
    }

    pub async fn respond_permission(&self, p: PermissionRespondParams) -> Result<(), RpcFailure> {
        let s = self.get(&p.session_id)?;
        let r = s.adapter.lock().await.respond_permission(&p.id, p.decision).await;
        r.map_err(|e| match e {
            AdapterError::State(m) => RpcFailure::new(error_code::PERMISSION_NOT_FOUND, m),
            AdapterError::Unsupported(m) => RpcFailure::new(error_code::DECISION_NOT_SUPPORTED, m),
            other => RpcFailure::adapter_failed(other.to_string(), vec![]),
        })
    }

    pub(crate) fn subscribe(&self, p: &SubscribeParams) -> Result<Snapshot, RpcFailure> {
        Ok(self.get(&p.session_id)?.subscribe(p.from))
    }

    /// Pede o encerramento do daemon (o servidor para de aceitar conexoes e fecha as sessoes).
    pub fn request_shutdown(&self) {
        self.shutdown.notify_one();
    }

    pub(crate) async fn wait_shutdown(&self) {
        self.shutdown.notified().await;
    }

    /// Encerra todas as sessoes (mata as CLIs filhas) e avisa os assinantes.
    pub async fn close_all(&self) {
        let all: Vec<_> = self.sessions().drain().map(|(_, s)| s).collect();
        for s in all {
            s.adapter.lock().await.close().await;
            s.announce_closed();
        }
    }
}

fn created(s: &Session) -> SessionCreated {
    SessionCreated { session_id: s.id.clone(), session_ref: s.session_ref.clone(), cli: s.cli.clone(), cwd: s.cwd.clone() }
}
