//! O nucleo do daemon: workspaces, sessoes, modelos, permissoes e historico no SQLite.
//! Cada metodo do IPC (specs/api/ipc-methods.md) tem uma funcao aqui; o servidor so traduz JSON-RPC.

use crate::{
    db::{now_unix, Db, SessionRow, WorkspaceRow},
    error::RpcFailure,
    factory::{AdapterFactory, FactoryError, SessionOptions},
    plugins::PluginManager,
    session::{Session, Snapshot},
};
use luna_protocol::plugins::{
    PluginControlEmitParams, PluginEventPayload, PluginIdParams, PluginInfo, PluginInstallParams,
    PluginLogEntry, PluginLogsParams, PluginOpenPaneParams, PluginOutputNotification,
    PluginPaneLaunch, PluginRunActionParams, PluginRunActionResult, PluginRunCommandParams,
    PluginSetEnabledParams,
};
use luna_adapters::{Adapter, Error as AdapterError};
use luna_protocol::{
    api::{
        error_code, ComputerExecParams, ComputerExecResult, HelloParams, HelloResult, HistorySearchParams, HistorySearchResult, ModelInfo, ModelsListParams,
        ModelsListResult, PermissionRespondParams, PermissionRuleCreateParams, PermissionRuleDeleteParams,
        PermissionRuleInfo, PermissionRuleListParams, PermissionRuleListResult, PermissionRuleResult, QuestionRespondParams,
        SessionCleared, SessionCreateParams, SessionCreated, SessionInfo, SessionListParams, SessionListResult, SessionPromptParams,
        SessionRenameParams, SessionResumeParams, SessionResumed, SessionSetModelParams, SessionSetPermissionModeParams,
        SessionTransferParams, SubscribeParams, WorkspaceCloseParams, WorkspaceInfo, WorkspaceListParams, WorkspaceListResult,
        WorkspaceOpenParams,
        WorkspaceResult, WorkspaceState, WorkspaceUpdateParams,
    },
    Decision, Event, Role, PROTOCOL_VERSION,
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::{broadcast, mpsc, Notify};

#[derive(Debug, Clone)]
pub(crate) enum StateChange {
    Workspace { kind: &'static str, workspace_id: String },
    Session { kind: &'static str, session_id: String, workspace_id: String },
    ComputerControl { active: bool },
    PluginOutput(Box<PluginOutputNotification>),
}

const MODELS_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const MODELS_CACHE_TTL_SECS: i64 = 6 * 3600;

#[derive(Debug, Clone)]
pub struct CoreConfig {
    /// Eventos guardados por sessao (os mais antigos sao descartados). Padrao: 50.000.
    pub max_log_events: usize,
    /// Capacidade do canal ao vivo de cada sessao. Quem consumir mais devagar perde eventos e recebe `events.lagged`.
    pub broadcast_capacity: usize,
    /// Caminho do banco SQLite. `None` usa `:memory:` (padrao em testes isolados).
    pub db_path: Option<PathBuf>,
    /// Diretorio raiz dos plugins (`None` usa `~/.luna` ou `LUNA_PLUGINS_HOME`).
    pub plugins_home: Option<PathBuf>,
}

impl Default for CoreConfig {
    fn default() -> Self {
        Self { max_log_events: 50_000, broadcast_capacity: 4096, db_path: None, plugins_home: None }
    }
}

struct WorkspaceStore {
    by_id: HashMap<String, WorkspaceRow>,
    active_id: Option<String>,
}

pub type ComputerHandler = Arc<dyn Fn(&str, &[String]) -> Result<serde_json::Value, String> + Send + Sync>;

pub struct Core {
    factory: Arc<dyn AdapterFactory>,
    config: CoreConfig,
    db: Arc<Db>,
    workspaces: Mutex<WorkspaceStore>,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    models_cache: Mutex<HashMap<String, (Vec<ModelInfo>, i64)>>,
    models_refreshing: Mutex<HashSet<String>>,
    computer_handler: Mutex<Option<ComputerHandler>>,
    computer_active_count: Arc<std::sync::atomic::AtomicUsize>,
    computer_idle_seq: Arc<AtomicU64>,
    computer_overlay_on: Arc<std::sync::atomic::AtomicBool>,
    plugins: PluginManager,
    next_ws_id: AtomicU64,
    next_session_id: AtomicU64,
    next_rule_id: AtomicU64,
    state_tx: broadcast::Sender<StateChange>,
    shutdown: Notify,
}

fn session_scratch_env(session_id: &str) -> Vec<(String, String)> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(std::env::temp_dir)
    };
    let dir = base.join("luna").join("visuals").join(session_id);
    let _ = std::fs::create_dir_all(&dir);
    vec![("LUNA_CHAT_SCRATCH_DIR".into(), dir.to_string_lossy().into_owned())]
}

/// Erro de `question.respond` mapeado ao codigo do protocolo (specs/api/ipc-methods.md).
fn erro_de_pergunta(e: AdapterError) -> RpcFailure {
    match e {
        AdapterError::State(m) => RpcFailure::new(error_code::PERMISSION_NOT_FOUND, m),
        AdapterError::InvalidAnswer(m) => RpcFailure::invalid_params(m),
        AdapterError::Unsupported(m) => RpcFailure::new(error_code::DECISION_NOT_SUPPORTED, m),
        other => RpcFailure::adapter_failed(other.to_string(), vec![]),
    }
}

/// Erro de adaptador mapeado ao codigo do protocolo (`-32008`, `-32012` ou `-32003`).
fn adapter_failure(cli: &str, e: &AdapterError, stderr: Vec<String>) -> RpcFailure {
    match e {
        AdapterError::Spawn { command, source } if source.kind() == std::io::ErrorKind::NotFound => RpcFailure::cli_not_installed(cli, command),
        AdapterError::NotAuthenticated { hint } => RpcFailure::cli_not_authenticated(cli, hint),
        _ => RpcFailure::adapter_failed(e.to_string(), stderr),
    }
}

fn models_failure(cli: &str, e: &FactoryError, stderr: Vec<String>) -> RpcFailure {
    match e {
        FactoryError::Unsupported(m) => RpcFailure::new(error_code::CLI_UNSUPPORTED, m),
        FactoryError::Adapter(AdapterError::Spawn { command, source }) if source.kind() == std::io::ErrorKind::NotFound => {
            RpcFailure::cli_not_installed(cli, command)
        }
        FactoryError::Adapter(AdapterError::NotAuthenticated { hint }) => RpcFailure::cli_not_authenticated(cli, hint),
        FactoryError::Adapter(other) => RpcFailure::models_unavailable("failed", other.to_string(), stderr),
    }
}

/// Ultimas linhas do stderr da CLI, vistas nos eventos ja enfileirados.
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

/// Normaliza uma pasta existente (absoluta, sem prefixo `\\?\` no Windows).
fn normalize_dir(raw: &str) -> Result<(String, String), RpcFailure> {
    let p = Path::new(raw);
    if !p.is_absolute() {
        return Err(RpcFailure::invalid_params(format!("caminho deve ser absoluto: {raw}")));
    }
    if !p.is_dir() {
        return Err(RpcFailure::invalid_params(format!("pasta nao existe: {raw}")));
    }
    let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = canon.to_string_lossy();
    let clean = if cfg!(windows) { s.strip_prefix(r"\\?\").unwrap_or(&s).to_string() } else { s.into_owned() };
    let name = Path::new(&clean)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(&clean)
        .to_string();
    Ok((clean, name))
}

fn path_eq(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}

fn auto_title(prompt: &str) -> String {
    let collapsed = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(60).collect()
}

fn validate_permission_mode(mode: &str) -> Result<(), RpcFailure> {
    match mode {
        "ask" | "allow_all" => Ok(()),
        other => Err(RpcFailure::invalid_params(format!("permission_mode invalido: {other} (esperado: ask ou allow_all)"))),
    }
}

/// Pasta temporaria neutra para sondar `models.list` quando `cwd` nao foi informado; removida no drop.
struct TempProbeDir(PathBuf);

impl TempProbeDir {
    fn create() -> std::io::Result<Self> {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!("luna-probe-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for TempProbeDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Core {
    pub fn new(factory: impl AdapterFactory) -> Arc<Self> {
        Self::with_config(factory, CoreConfig::default())
    }

    pub fn with_config(factory: impl AdapterFactory, config: CoreConfig) -> Arc<Self> {
        let db = Arc::new(Db::open(config.db_path.as_deref()).expect("falha ao inicializar SQLite do daemon"));
        let loaded = db.load_state().expect("falha ao carregar estado do SQLite");

        let mut ws_map = HashMap::new();
        for w in loaded.workspaces {
            ws_map.insert(w.id.clone(), w);
        }
        let mut active_id = loaded.active_workspace_id;
        if active_id.as_ref().is_some_and(|id| !matches!(ws_map.get(id), Some(w) if w.state == WorkspaceState::Open)) {
            active_id = None;
        }

        // Carrega sessoes nao encerradas + antecessoras referenciadas por `previous_session_id` (leitura historica).
        let open_rows: Vec<&SessionRow> = loaded.sessions.iter().filter(|s| s.closed_at.is_none()).collect();
        let mut needed: HashSet<String> = open_rows.iter().map(|s| s.id.clone()).collect();
        let by_id: HashMap<&str, &SessionRow> = loaded.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
        let mut stack: Vec<String> = open_rows.iter().filter_map(|s| s.previous_session_id.clone()).collect();
        while let Some(prev) = stack.pop() {
            if needed.insert(prev.clone())
                && let Some(row) = by_id.get(prev.as_str())
                && let Some(next_prev) = &row.previous_session_id
            {
                stack.push(next_prev.clone());
            }
        }

        let mut sessions_map = HashMap::new();
        for row in loaded.sessions {
            if !needed.contains(&row.id) {
                continue;
            }
            let (_, last_seq) = db.event_bounds(&row.id).unwrap_or((1, 0));
            let history_enabled = ws_map.get(&row.workspace_id).is_none_or(|w| w.history_enabled);
            let sess = Session::from_stored(row.clone(), last_seq, db.clone(), config.max_log_events, config.broadcast_capacity, history_enabled);
            sessions_map.insert(row.id, sess);
        }

        let cached_models = db.load_models_cache().unwrap_or_default();

        let (state_tx, _) = broadcast::channel(256);
        let plugins = match config.plugins_home.clone() {
            Some(home) => PluginManager::new(home),
            None => PluginManager::default(),
        };
        let core = Arc::new(Self {
            factory: Arc::new(factory),
            config,
            db,
            workspaces: Mutex::new(WorkspaceStore { by_id: ws_map, active_id }),
            sessions: Mutex::new(sessions_map),
            models_cache: Mutex::new(cached_models),
            models_refreshing: Mutex::default(),
            computer_handler: Mutex::new(None),
            computer_active_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            computer_idle_seq: Arc::new(AtomicU64::new(0)),
            computer_overlay_on: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            plugins: plugins.clone(),
            next_ws_id: AtomicU64::new(loaded.max_workspace_num + 1),
            next_session_id: AtomicU64::new(loaded.max_session_num + 1),
            next_rule_id: AtomicU64::new(loaded.max_rule_num + 1),
            state_tx: state_tx.clone(),
            shutdown: Notify::new(),
        });
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn_blocking(move || {
                for notif in plugins.run_startup_hooks() {
                    let _ = state_tx.send(StateChange::PluginOutput(Box::new(notif)));
                }
            });
        }
        core
    }

    fn workspaces(&self) -> std::sync::MutexGuard<'_, WorkspaceStore> {
        self.workspaces.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Session>>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get_open_session(&self, id: &str) -> Result<Arc<Session>, RpcFailure> {
        let s = self.sessions().get(id).cloned().ok_or_else(|| RpcFailure::session_not_found(id))?;
        if s.is_closed() {
            return Err(RpcFailure::session_not_found(id));
        }
        Ok(s)
    }

    fn get_active_session(&self, id: &str) -> Result<Arc<Session>, RpcFailure> {
        let s = self.get_open_session(id)?;
        if !s.is_active() {
            return Err(RpcFailure::session_not_found(id));
        }
        Ok(s)
    }

    pub fn hello(&self, p: HelloParams) -> Result<HelloResult, RpcFailure> {
        if p.protocol_version != PROTOCOL_VERSION {
            return Err(RpcFailure::new(
                error_code::PROTOCOL_MISMATCH,
                format!("versao do contrato incompativel: o cliente usa {}, o daemon usa {PROTOCOL_VERSION}", p.protocol_version),
            ));
        }
        let open_count = self.sessions().values().filter(|s| !s.is_closed()).count() as u32;
        Ok(HelloResult {
            protocol_version: PROTOCOL_VERSION,
            daemon_version: env!("CARGO_PKG_VERSION").into(),
            pid: std::process::id(),
            sessions: open_count,
        })
    }

    // ---------- Workspaces ----------

    fn open_workspace_internal(&self, raw_path: &str) -> Result<WorkspaceInfo, RpcFailure> {
        let (path, name) = normalize_dir(raw_path)?;
        let now = now_unix();
        let mut ws = self.workspaces();
        let existing_id = ws.by_id.values().find(|w| path_eq(&w.path, &path)).map(|w| w.id.clone());
        let (id, newly_opened) = match existing_id {
            Some(id) => {
                let next_pos = ws.by_id.values().filter(|w| w.state == WorkspaceState::Open && w.id != id).count() as u32;
                let row = ws.by_id.get_mut(&id).unwrap();
                let reopened = row.state == WorkspaceState::Closed;
                if reopened {
                    row.state = WorkspaceState::Open;
                    row.closed_at = None;
                    row.position = next_pos;
                }
                row.last_opened_at = now;
                let snap = row.clone();
                self.db.upsert_workspace(&snap).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
                (id, reopened)
            }
            None => {
                let id = format!("w{}", self.next_ws_id.fetch_add(1, Ordering::SeqCst));
                let pos = ws.by_id.values().filter(|w| w.state == WorkspaceState::Open).count() as u32;
                let row = WorkspaceRow {
                    id: id.clone(),
                    path,
                    name,
                    state: WorkspaceState::Open,
                    position: pos,
                    active_session_id: None,
                    history_enabled: true,
                    created_at: now,
                    last_opened_at: now,
                    closed_at: None,
                };
                self.db.upsert_workspace(&row).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
                ws.by_id.insert(id.clone(), row);
                (id, true)
            }
        };
        let active_changed = ws.active_id.as_deref() != Some(id.as_str());
        ws.active_id = Some(id.clone());
        self.db.set_active_workspace_id(Some(&id)).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        let info = ws.by_id[&id].to_info(ws.active_id.as_deref());
        drop(ws);
        if newly_opened {
            self.emit_workspace("opened", &id);
        } else if active_changed {
            self.emit_workspace("updated", &id);
        }
        Ok(info)
    }

    pub fn open_workspace(&self, p: WorkspaceOpenParams) -> Result<WorkspaceResult, RpcFailure> {
        let ws = self.open_workspace_internal(&p.path)?;
        self.emit_plugin_event(PluginEventPayload {
            event: "workspace.opened".to_string(),
            action_id: None,
            workspace_path: Some(ws.path.clone()),
            session_id: None,
            agent: None,
            detail: Some(ws.workspace_id.clone()),
            args: None,
        });
        Ok(WorkspaceResult { workspace: ws })
    }

    pub fn search_history(&self, p: HistorySearchParams) -> Result<HistorySearchResult, RpcFailure> {
        if p.query.trim().is_empty() {
            return Err(RpcFailure::invalid_params("query nao pode ser vazia"));
        }
        self.db.search_history(&p).map_err(|e| RpcFailure::adapter_failed(e, vec![]))
    }

    pub fn list_workspaces(&self, p: WorkspaceListParams) -> WorkspaceListResult {
        let ws = self.workspaces();
        let active = ws.active_id.as_deref();
        let mut open: Vec<&WorkspaceRow> = ws.by_id.values().filter(|w| w.state == WorkspaceState::Open).collect();
        open.sort_by_key(|w| (w.position, w.created_at));
        let mut out: Vec<WorkspaceInfo> = open.into_iter().map(|w| w.to_info(active)).collect();
        if p.include_closed {
            let mut closed: Vec<&WorkspaceRow> = ws.by_id.values().filter(|w| w.state == WorkspaceState::Closed).collect();
            closed.sort_by_key(|a| std::cmp::Reverse(a.last_opened_at));
            out.extend(closed.into_iter().map(|w| w.to_info(active)));
        }
        WorkspaceListResult { workspaces: out, active_workspace_id: ws.active_id.clone() }
    }

    pub fn update_workspace(&self, p: WorkspaceUpdateParams) -> Result<WorkspaceResult, RpcFailure> {
        if p.active.is_none()
            && p.position.is_none()
            && p.active_session_id.is_none()
            && p.session_order.is_none()
            && p.history_enabled.is_none()
        {
            return Err(RpcFailure::invalid_params("workspace.update exige ao menos um campo alem de workspace_id"));
        }
        if p.active == Some(false) {
            return Err(RpcFailure::invalid_params("active deve ser true (ou omitido)"));
        }

        // Valida sessoes referenciadas antes de mutar o estado.
        if let Some(Some(ref sid)) = p.active_session_id {
            let s = self.get_open_session(sid)?;
            if s.workspace_id() != p.workspace_id {
                return Err(RpcFailure::session_not_found(sid));
            }
        }
        if let Some(ref order) = p.session_order {
            let sessions = self.sessions();
            let ws_sessions: HashSet<String> = sessions
                .values()
                .filter(|s| !s.is_closed() && s.workspace_id() == p.workspace_id)
                .map(|s| s.id.clone())
                .collect();
            let mut seen = HashSet::new();
            for sid in order {
                let Some(s) = sessions.get(sid) else {
                    return Err(RpcFailure::session_not_found(sid));
                };
                if s.is_closed() || s.workspace_id() != p.workspace_id {
                    return Err(RpcFailure::session_not_found(sid));
                }
                if !seen.insert(sid.clone()) {
                    return Err(RpcFailure::invalid_params(format!("session_order contem duplicata: {sid}")));
                }
            }
            if seen.len() != ws_sessions.len() {
                return Err(RpcFailure::invalid_params("session_order deve listar todas as sessoes abertas do workspace"));
            }
            for (pos, sid) in order.iter().enumerate() {
                if let Some(s) = sessions.get(sid) {
                    s.set_position(pos as u32);
                }
            }
            self.db.update_session_positions(order).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        }

        let mut ws = self.workspaces();
        let Some(current) = ws.by_id.get(&p.workspace_id) else {
            return Err(RpcFailure::workspace_not_found(&p.workspace_id));
        };
        if current.state == WorkspaceState::Closed {
            return Err(RpcFailure::workspace_not_found(&p.workspace_id));
        }

        if let Some(new_pos) = p.position {
            let mut open_ids: Vec<(u32, i64, String)> = ws
                .by_id
                .values()
                .filter(|w| w.state == WorkspaceState::Open && w.id != p.workspace_id)
                .map(|w| (w.position, w.created_at, w.id.clone()))
                .collect();
            open_ids.sort();
            let mut ordered: Vec<String> = open_ids.into_iter().map(|(_, _, id)| id).collect();
            let target = (new_pos as usize).min(ordered.len());
            ordered.insert(target, p.workspace_id.clone());
            for (idx, id) in ordered.into_iter().enumerate() {
                if let Some(row) = ws.by_id.get_mut(&id) {
                    row.position = idx as u32;
                    let _ = self.db.upsert_workspace(row);
                }
            }
        }

        if let Some(sel) = p.active_session_id
            && let Some(row) = ws.by_id.get_mut(&p.workspace_id)
        {
            row.active_session_id = sel;
        }
        if let Some(enabled) = p.history_enabled {
            if let Some(row) = ws.by_id.get_mut(&p.workspace_id) {
                row.history_enabled = enabled;
            }
            for s in self.sessions().values() {
                if s.workspace_id() == p.workspace_id {
                    s.set_history_enabled(enabled);
                }
            }
        }
        if p.active == Some(true) {
            ws.active_id = Some(p.workspace_id.clone());
            self.db.set_active_workspace_id(Some(&p.workspace_id)).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        }

        let snap = ws.by_id.get(&p.workspace_id).unwrap().clone();
        self.db.upsert_workspace(&snap).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        let info = snap.to_info(ws.active_id.as_deref());
        drop(ws);
        self.emit_workspace("updated", &p.workspace_id);
        Ok(WorkspaceResult { workspace: info })
    }

    pub async fn close_workspace(&self, p: WorkspaceCloseParams) -> Result<(), RpcFailure> {
        let now = now_unix();
        let to_deactivate: Vec<Arc<Session>> = {
            let mut ws = self.workspaces();
            let Some(row) = ws.by_id.get(&p.workspace_id) else {
                return Err(RpcFailure::workspace_not_found(&p.workspace_id));
            };
            if row.state == WorkspaceState::Closed {
                return Err(RpcFailure::workspace_not_found(&p.workspace_id));
            }
            let closed_pos = row.position;
            let row_mut = ws.by_id.get_mut(&p.workspace_id).unwrap();
            row_mut.state = WorkspaceState::Closed;
            row_mut.closed_at = Some(now);
            let snap = row_mut.clone();
            self.db.upsert_workspace(&snap).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;

            // Reordena abertos restantes e escolhe o proximo workspace ativo se este era o ativo.
            let mut remaining: Vec<WorkspaceRow> =
                ws.by_id.values().filter(|w| w.state == WorkspaceState::Open).cloned().collect();
            remaining.sort_by_key(|w| (w.position, w.created_at));
            for (idx, mut w) in remaining.iter().cloned().enumerate() {
                w.position = idx as u32;
                let _ = self.db.upsert_workspace(&w);
                ws.by_id.insert(w.id.clone(), w);
            }
            if ws.active_id.as_deref() == Some(&p.workspace_id) {
                let next_active = if remaining.is_empty() {
                    None
                } else {
                    let prev_idx = (closed_pos as usize).saturating_sub(1).min(remaining.len() - 1);
                    Some(remaining[prev_idx].id.clone())
                };
                ws.active_id = next_active.clone();
                let _ = self.db.set_active_workspace_id(next_active.as_deref());
            }

            self.sessions()
                .values()
                .filter(|s| !s.is_closed() && s.workspace_id() == p.workspace_id && s.is_active())
                .cloned()
                .collect()
        };

        for s in to_deactivate {
            s.deactivate().await;
        }
        self.emit_workspace("closed", &p.workspace_id);
        Ok(())
    }

    // ---------- Modelos ----------

    pub async fn list_models(&self, p: ModelsListParams) -> Result<ModelsListResult, RpcFailure> {
        if let Some(ref cwd) = p.cwd {
            let _ = normalize_dir(cwd)?;
        }
        if !p.refresh
            && let Some((cached, _)) = self.models_cache.lock().unwrap_or_else(|e| e.into_inner()).get(&p.cli).cloned()
        {
            return Ok(ModelsListResult { models: cached });
        }
        let models = self.probe_and_store_models(&p.cli, p.cwd.as_deref()).await?;
        Ok(ModelsListResult { models })
    }

    pub(crate) fn is_models_cache_stale(&self, cli: &str, max_age_secs: i64) -> bool {
        let now = now_unix();
        let cache = self.models_cache.lock().unwrap_or_else(|e| e.into_inner());
        match cache.get(cli) {
            Some((_, updated_at)) => now.saturating_sub(*updated_at) >= max_age_secs,
            None => false,
        }
    }

    pub(crate) async fn refresh_models_silent(&self, cli: String) {
        {
            let mut refreshing = self.models_refreshing.lock().unwrap_or_else(|e| e.into_inner());
            if !refreshing.insert(cli.clone()) {
                return;
            }
        }
        let _ = self.probe_and_store_models(&cli, None).await;
        self.models_refreshing.lock().unwrap_or_else(|e| e.into_inner()).remove(&cli);
    }

    async fn probe_and_store_models(&self, cli: &str, cwd: Option<&str>) -> Result<Vec<ModelInfo>, RpcFailure> {
        let _temp_guard;
        let probe_path = match cwd {
            Some(c) => PathBuf::from(c),
            None => {
                let t = TempProbeDir::create().map_err(|e| RpcFailure::models_unavailable("failed", e.to_string(), vec![]))?;
                let path = t.0.clone();
                _temp_guard = t;
                path
            }
        };
        let probed = tokio::time::timeout(MODELS_TIMEOUT, self.factory.list_models(cli, &probe_path)).await;
        let models = match probed {
            Ok(Ok(m)) => m,
            Ok(Err(e)) => return Err(models_failure(cli, &e, vec![])),
            Err(_) => {
                return Err(RpcFailure::models_unavailable(
                    "timeout",
                    format!("consulta de modelos de `{cli}` excedeu {}s", MODELS_TIMEOUT.as_secs()),
                    vec![],
                ))
            }
        };
        let now = now_unix();
        self.models_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(cli.to_string(), (models.clone(), now));
        let _ = self.db.save_models_cache(cli, &models, now);
        Ok(models)
    }

    // ---------- Sessoes ----------

    fn workspace_history_enabled(&self, workspace_id: &str) -> bool {
        self.workspaces().by_id.get(workspace_id).is_none_or(|w| w.history_enabled)
    }

    fn resolve_workspace_for_session(&self, cwd: &str, workspace_id: Option<&str>) -> Result<String, RpcFailure> {
        if let Some(wid) = workspace_id {
            let ws = self.workspaces();
            let Some(row) = ws.by_id.get(wid) else {
                return Err(RpcFailure::workspace_not_found(wid));
            };
            if row.state == WorkspaceState::Closed {
                return Err(RpcFailure::workspace_not_found(wid));
            }
            return Ok(wid.to_string());
        }
        Ok(self.open_workspace_internal(cwd)?.workspace_id)
    }

    fn next_position_in_workspace(&self, workspace_id: &str) -> u32 {
        self.sessions()
            .values()
            .filter(|s| !s.is_closed() && s.workspace_id() == workspace_id)
            .map(|s| s.position() + 1)
            .max()
            .unwrap_or(0)
    }

    async fn spawn_and_start(&self, cli: &str, cwd: &str, opts: &SessionOptions) -> Result<(luna_adapters::AnyAdapter, mpsc::Receiver<Event>, String), RpcFailure> {
        let path = Path::new(cwd);
        let (mut adapter, mut rx) = self.factory.create_with_options(cli, path, opts).map_err(|e| match e {
            FactoryError::Unsupported(m) => RpcFailure::new(error_code::CLI_UNSUPPORTED, m),
            FactoryError::Adapter(e) => adapter_failure(cli, &e, vec![]),
        })?;
        match adapter.start().await {
            Ok(session_ref) => Ok((adapter, rx, session_ref)),
            Err(e) => {
                let stderr = stderr_tail(&mut rx);
                adapter.close().await;
                Err(adapter_failure(cli, &e, stderr))
            }
        }
    }

    fn attach_pump(&self, session: Arc<Session>, mut rx: mpsc::Receiver<Event>, skip_session_started: bool) {
        let db = self.db.clone();
        let plugins = self.plugins.clone();
        let state_tx = self.state_tx.clone();
        let mut early = vec![];
        while let Ok(ev) = rx.try_recv() {
            early.push(ev);
        }
        if !skip_session_started {
            let split = early.iter().position(|e| matches!(e, Event::SessionStarted { .. }));
            let started_event = match split {
                Some(i) => early.remove(i),
                None => Event::SessionStarted {
                    cli: session.cli.clone(),
                    session_ref: session.session_ref(),
                    cwd: session.cwd.clone(),
                },
            };
            session.push(started_event);
        } else {
            early.retain(|e| !matches!(e, Event::SessionStarted { .. }));
            session.push(Event::SessionResumed { session_ref: session.session_ref(), cwd: session.cwd.clone() });
        }
        for ev in early {
            session.push(ev);
        }

        let epoch = session.generation();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                if session.generation() != epoch {
                    break;
                }
                if let Event::PermissionRequested { ref id, ref tool, ref detail, .. } = ev
                    && session.permission_mode() == "ask"
                    && let Some(decision_str) = db.match_permission_rule(&session.workspace_id(), &session.cli, tool, detail)
                {
                    let decision = if decision_str == "deny" { Decision::Deny } else { Decision::Approve };
                    let ok = {
                        let mut g = session.adapter().await;
                        match g.as_mut() {
                            Some(a) => a.respond_permission(id, decision).await.is_ok(),
                            None => false,
                        }
                    };
                    if ok {
                        continue;
                    }
                }
                let plugin_payload = match &ev {
                    Event::TurnFinished { .. } => Some(PluginEventPayload {
                        event: "session.turn_completed".to_string(),
                        action_id: None,
                        workspace_path: Some(session.cwd.clone()),
                        session_id: Some(session.id.clone()),
                        agent: Some(session.cli.clone()),
                        detail: None,
                        args: None,
                    }),
                    Event::PermissionRequested { tool, detail, .. } => Some(PluginEventPayload {
                        event: "session.permission_requested".to_string(),
                        action_id: None,
                        workspace_path: Some(session.cwd.clone()),
                        session_id: Some(session.id.clone()),
                        agent: Some(session.cli.clone()),
                        detail: Some(format!("{tool}: {detail}")),
                        args: None,
                    }),
                    _ => None,
                };
                session.push(ev);
                if let Some(payload) = plugin_payload {
                    let plugins_ref = plugins.clone();
                    let tx_ref = state_tx.clone();
                    tokio::task::spawn_blocking(move || {
                        for notif in plugins_ref.emit_event(&payload) {
                            let _ = tx_ref.send(StateChange::PluginOutput(Box::new(notif)));
                        }
                    });
                }
            }
        });
    }

    pub async fn create_session(&self, p: SessionCreateParams) -> Result<SessionCreated, RpcFailure> {
        let (cwd, _) = normalize_dir(&p.cwd)?;
        let permission_mode = match p.permission_mode {
            Some(m) => {
                validate_permission_mode(&m)?;
                m
            }
            None => "allow_all".to_string(),
        };
        let workspace_id = self.resolve_workspace_for_session(&cwd, p.workspace_id.as_deref())?;
        let id = format!("s{}", self.next_session_id.fetch_add(1, Ordering::SeqCst));
        let worktree_path = if p.worktree {
            crate::worktree::create_session_worktree(Path::new(&cwd), &id)
        } else {
            None
        };
        let effective_cwd = worktree_path.as_deref().unwrap_or(&cwd);
        let opts = SessionOptions {
            model: p.model.clone(),
            effort: p.effort.clone(),
            permission_mode: Some(permission_mode.clone()),
            env: session_scratch_env(&id),
        };
        let (adapter, rx, session_ref) = match self.spawn_and_start(&p.cli, effective_cwd, &opts).await {
            Ok(v) => v,
            Err(e) => {
                if let Some(ref wt) = worktree_path {
                    crate::worktree::remove_if_clean(wt);
                }
                return Err(e);
            }
        };

        let position = self.next_position_in_workspace(&workspace_id);
        let row = SessionRow {
            id: id.clone(),
            workspace_id: workspace_id.clone(),
            cli: p.cli,
            cli_session_id: session_ref.clone(),
            cwd: cwd.clone(),
            worktree_path,
            title: None,
            model: p.model,
            effort: p.effort,
            permission_mode,
            previous_session_id: None,
            position,
            created_at: now_unix(),
            closed_at: None,
        };
        self.db.insert_session(&row).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        let history_enabled = self.workspace_history_enabled(&workspace_id);
        let session = Session::new_active(row, adapter, self.db.clone(), self.config.max_log_events, self.config.broadcast_capacity, history_enabled);
        self.attach_pump(session.clone(), rx, false);
        self.emit_plugin_event(PluginEventPayload {
            event: "session.resumed".to_string(),
            action_id: None,
            workspace_path: Some(session.cwd.clone()),
            session_id: Some(id.clone()),
            agent: Some(session.cli.clone()),
            detail: None,
            args: None,
        });
        self.sessions().insert(id.clone(), session.clone());
        {
            let mut ws = self.workspaces();
            if let Some(w) = ws.by_id.get_mut(&workspace_id)
                && w.active_session_id.is_none()
            {
                w.active_session_id = Some(id);
                let _ = self.db.upsert_workspace(w);
            }
        }
        self.emit_session("created", &session.id, &workspace_id);
        Ok(created(&session))
    }

    /// Retoma uma sessao (`active` -> idempotente; `inactive` -> `session/resume` ou plano B automatico).
    pub async fn resume_session(&self, p: SessionResumeParams) -> Result<SessionResumed, RpcFailure> {
        let (cwd, _) = normalize_dir(&p.cwd)?;
        let existing = self
            .sessions()
            .values()
            .find(|s| !s.is_closed() && s.cli == p.cli && s.session_ref() == p.session_ref)
            .cloned();

        if let Some(s) = existing {
            if s.is_active() {
                return Ok(resumed(&s, None));
            }
            // Sessao `inactive`: tenta retomar na CLI mantendo `session_id`, workspace e posicao.
            let opts = SessionOptions {
                model: s.model(),
                effort: s.effort(),
                permission_mode: Some(s.permission_mode()),
                env: session_scratch_env(&s.id),
            };
            let effective_cwd = s.worktree_path.as_deref().filter(|wt| Path::new(wt).is_dir()).unwrap_or(&cwd);
            let path = Path::new(effective_cwd);
            let (mut adapter, mut rx) = match self.factory.create_with_options(&p.cli, path, &opts) {
                Ok(pair) => pair,
                Err(FactoryError::Unsupported(m)) => return Err(RpcFailure::new(error_code::CLI_UNSUPPORTED, m)),
                Err(FactoryError::Adapter(AdapterError::Unsupported(_) | AdapterError::ResumeRejected(_))) => {
                    return self.plano_b_replace(&s, &p.cli, &cwd).await;
                }
                Err(FactoryError::Adapter(e)) => return Err(adapter_failure(&p.cli, &e, vec![])),
            };
            match adapter.resume(&p.session_ref).await {
                Ok(new_ref) => {
                    self.db.update_session_ref(&s.id, &new_ref).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
                    s.activate(adapter, new_ref).await;
                    self.attach_pump(s.clone(), rx, true);
                    self.emit_session("resumed", &s.id, &s.workspace_id());
                    return Ok(resumed(&s, None));
                }
                Err(AdapterError::Unsupported(_) | AdapterError::ResumeRejected(_)) => {
                    adapter.close().await;
                    // Plano B automatico: cria sessao nova ligada a anterior, reaplicando titulo, modelo, effort e permissao.
                    return self.plano_b_replace(&s, &p.cli, &cwd).await;
                }
                Err(e) => {
                    let stderr = stderr_tail(&mut rx);
                    adapter.close().await;
                    return Err(adapter_failure(&p.cli, &e, stderr));
                }
            }
        }

        // Sem sessao previa conhecida no banco (chamada direta com session_ref externo).
        let workspace_id = self.resolve_workspace_for_session(&cwd, None)?;
        let opts = SessionOptions {
            model: None,
            effort: None,
            permission_mode: Some("allow_all".into()),
            env: session_scratch_env(&p.session_ref),
        };
        let path = Path::new(&cwd);
        let (mut adapter, mut rx) = self.factory.create_with_options(&p.cli, path, &opts).map_err(|e| match e {
            FactoryError::Unsupported(m) => RpcFailure::new(error_code::CLI_UNSUPPORTED, m),
            FactoryError::Adapter(e) => adapter_failure(&p.cli, &e, vec![]),
        })?;
        let session_ref = match adapter.resume(&p.session_ref).await {
            Ok(r) => r,
            Err(e) => {
                let stderr = stderr_tail(&mut rx);
                adapter.close().await;
                return Err(adapter_failure(&p.cli, &e, stderr));
            }
        };
        let id = format!("s{}", self.next_session_id.fetch_add(1, Ordering::SeqCst));
        let position = self.next_position_in_workspace(&workspace_id);
        let row = SessionRow {
            id: id.clone(),
            workspace_id: workspace_id.clone(),
            cli: p.cli,
            cli_session_id: session_ref,
            cwd,
            worktree_path: None,
            title: None,
            model: None,
            effort: None,
            permission_mode: "allow_all".into(),
            previous_session_id: None,
            position,
            created_at: now_unix(),
            closed_at: None,
        };
        self.db.insert_session(&row).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        let history_enabled = self.workspace_history_enabled(&workspace_id);
        let session = Session::new_active(row, adapter, self.db.clone(), self.config.max_log_events, self.config.broadcast_capacity, history_enabled);
        self.attach_pump(session.clone(), rx, false);
        self.emit_plugin_event(PluginEventPayload {
            event: "session.resumed".to_string(),
            action_id: None,
            workspace_path: Some(session.cwd.clone()),
            session_id: Some(id.clone()),
            agent: Some(session.cli.clone()),
            detail: None,
            args: None,
        });
        self.sessions().insert(id, session.clone());
        self.emit_session("resumed", &session.id, &workspace_id);
        Ok(resumed(&session, None))
    }

    async fn plano_b_replace(&self, old: &Arc<Session>, cli: &str, cwd: &str) -> Result<SessionResumed, RpcFailure> {
        self.replace_session_with(old, cli, cwd, old.model(), old.effort(), true)
            .await
    }

    async fn replace_session_with(
        &self,
        old: &Arc<Session>,
        cli: &str,
        cwd: &str,
        wanted_model: Option<String>,
        wanted_effort: Option<String>,
        allow_model_fallback: bool,
    ) -> Result<SessionResumed, RpcFailure> {
        let perm = old.permission_mode();
        let opts = SessionOptions {
            model: wanted_model.clone(),
            effort: wanted_effort.clone(),
            permission_mode: Some(perm.clone()),
            env: session_scratch_env(&old.id),
        };

        let effective_cwd = old.worktree_path.as_deref().filter(|wt| Path::new(wt).is_dir()).unwrap_or(cwd);
        let (adapter, rx, session_ref, applied_model, applied_effort) = match self.spawn_and_start(cli, effective_cwd, &opts).await {
            Ok((a, rx, r)) => (a, rx, r, wanted_model, wanted_effort),
            Err(err)
                if allow_model_fallback
                    && (wanted_model.is_some() || wanted_effort.is_some())
                    && err.code == error_code::ADAPTER_FAILED =>
            {
                // CLI recusou modelo/effort anterior: nasce no padrao da CLI sem falhar o plano B.
                let fallback = SessionOptions {
                    model: None,
                    effort: None,
                    permission_mode: Some(perm.clone()),
                    env: session_scratch_env(&old.id),
                };
                let (a, rx, r) = self.spawn_and_start(cli, effective_cwd, &fallback).await?;
                (a, rx, r, None, None)
            }
            Err(err) => return Err(err),
        };

        let new_id = format!("s{}", self.next_session_id.fetch_add(1, Ordering::SeqCst));
        let ws_id = old.workspace_id();
        let now = now_unix();
        let row = SessionRow {
            id: new_id.clone(),
            workspace_id: ws_id.clone(),
            cli: cli.to_string(),
            cli_session_id: session_ref,
            cwd: cwd.to_string(),
            worktree_path: old.worktree_path.clone(),
            title: old.title(),
            model: applied_model,
            effort: applied_effort,
            permission_mode: perm,
            previous_session_id: Some(old.id.clone()),
            position: old.position(),
            created_at: now,
            closed_at: None,
        };
        let replace_active = {
            let mut ws = self.workspaces();
            if let Some(w) = ws.by_id.get_mut(&ws_id)
                && w.active_session_id.as_deref() == Some(&old.id)
            {
                w.active_session_id = Some(new_id.clone());
                true
            } else {
                false
            }
        };
        self.db.apply_plano_b(&old.id, now, &row, replace_active).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        old.mark_closed();
        let history_enabled = self.workspace_history_enabled(&ws_id);
        let new_session = Session::new_active(row, adapter, self.db.clone(), self.config.max_log_events, self.config.broadcast_capacity, history_enabled);
        self.attach_pump(new_session.clone(), rx, false);
        self.sessions().insert(new_id, new_session.clone());
        self.emit_session("resumed", &new_session.id, &ws_id);
        Ok(resumed(&new_session, Some(old.id.clone())))
    }

    pub fn list_sessions(&self, p: SessionListParams) -> SessionListResult {
        let mut sessions: Vec<SessionInfo> = self
            .sessions()
            .values()
            .filter(|s| !s.is_closed())
            .filter(|s| p.workspace_id.as_ref().is_none_or(|wid| wid == &s.workspace_id()))
            .map(|s| s.info())
            .collect();
        sessions.sort_by_key(|i| (i.position, i.session_id.trim_start_matches('s').parse::<u64>().unwrap_or(u64::MAX)));
        SessionListResult { sessions }
    }

    pub async fn prompt(&self, p: SessionPromptParams) -> Result<(), RpcFailure> {
        if p.text.trim().is_empty() {
            return Err(RpcFailure::invalid_params("text nao pode ser vazio"));
        }
        let s = self.get_active_session(&p.session_id)?;
        if !s.begin_turn() {
            return Err(RpcFailure::new(error_code::TURN_IN_PROGRESS, format!("a sessao {} ja tem um turno em andamento", p.session_id)));
        }
        if s.title().is_none() {
            let t = auto_title(&p.text);
            if !t.is_empty() {
                let _ = self.db.update_session_title(&s.id, Some(&t));
                s.set_title(Some(t));
            }
        }
        let result = {
            let mut g = s.adapter().await;
            match g.as_mut() {
                Some(a) => {
                    // Grava a mensagem antes de chamar o adaptador: ele pode emitir eventos do turno (gravados pelo pump
                    // em outra tarefa) enquanto `prompt` ainda aguarda E/S, e o log nao pode ter a resposta antes da pergunta.
                    s.push(Event::MessageFinal {
                        id: format!("user-{}", s.info().last_seq + 1),
                        role: Role::User,
                        text: p.text.clone(),
                    });
                    a.prompt(&p.text).await
                }
                None => {
                    s.abort_turn();
                    return Err(RpcFailure::session_not_found(&p.session_id));
                }
            }
        };
        if let Err(e) = result {
            s.abort_turn();
            return Err(RpcFailure::adapter_failed(e.to_string(), vec![]));
        }
        Ok(())
    }

    pub async fn interrupt(&self, session_id: &str) -> Result<(), RpcFailure> {
        let s = self.get_active_session(session_id)?;
        let mut g = s.adapter().await;
        let a = g.as_mut().ok_or_else(|| RpcFailure::session_not_found(session_id))?;
        a.interrupt().await.map_err(|e| RpcFailure::adapter_failed(e.to_string(), vec![]))
    }

    pub async fn set_model(&self, p: SessionSetModelParams) -> Result<(), RpcFailure> {
        let s = self.get_active_session(&p.session_id)?;
        if s.is_turn_active() {
            return Err(RpcFailure::new(error_code::TURN_IN_PROGRESS, format!("a sessao {} tem um turno em andamento", p.session_id)));
        }
        let models = self.list_models(ModelsListParams { cli: s.cli.clone(), cwd: Some(s.cwd.clone()), refresh: false }).await?.models;
        let Some(model_info) = models.iter().find(|m| m.id == p.model) else {
            return Err(RpcFailure::invalid_params(format!("modelo '{}' nao esta na lista de {}", p.model, s.cli)));
        };
        if let Some(ref eff) = p.effort
            && !model_info.efforts.iter().any(|e| e == eff)
        {
            return Err(RpcFailure::invalid_params(format!("effort '{eff}' nao suportado pelo modelo '{}'", p.model)));
        }
        {
            let mut g = s.adapter().await;
            let a = g.as_mut().ok_or_else(|| RpcFailure::session_not_found(&p.session_id))?;
            a.set_model(&p.model, p.effort.as_deref())
                .await
                .map_err(|e| RpcFailure::adapter_failed(e.to_string(), vec![]))?;
        }
        self.db
            .update_session_model(&s.id, Some(&p.model), p.effort.as_deref())
            .map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        s.set_model_effort(Some(p.model), p.effort);
        self.emit_session("updated", &s.id, &s.workspace_id());
        Ok(())
    }

    pub async fn set_permission_mode(&self, p: SessionSetPermissionModeParams) -> Result<(), RpcFailure> {
        validate_permission_mode(&p.mode)?;
        let s = self.get_open_session(&p.session_id)?;
        if s.is_turn_active() {
            return Err(RpcFailure::new(error_code::TURN_IN_PROGRESS, format!("a sessao {} tem um turno em andamento", p.session_id)));
        }
        self.db
            .update_session_permission_mode(&s.id, &p.mode)
            .map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        s.set_permission_mode(p.mode.clone());
        if s.is_active() {
            let mut g = s.adapter().await;
            if let Some(a) = g.as_mut() {
                a.set_permission_mode(&p.mode)
                    .await
                    .map_err(|e| RpcFailure::adapter_failed(e.to_string(), vec![]))?;
            }
        }
        self.emit_session("updated", &s.id, &s.workspace_id());
        Ok(())
    }

    pub fn rename_session(&self, p: SessionRenameParams) -> Result<(), RpcFailure> {
        let trimmed = p.title.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 200 {
            return Err(RpcFailure::invalid_params("title deve ter entre 1 e 200 caracteres"));
        }
        let s = self.get_open_session(&p.session_id)?;
        self.db
            .update_session_title(&s.id, Some(trimmed))
            .map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        s.set_title(Some(trimmed.to_string()));
        self.emit_session("updated", &s.id, &s.workspace_id());
        Ok(())
    }

    pub async fn close_session(&self, session_id: &str) -> Result<(), RpcFailure> {
        let s = self.get_open_session(session_id)?;
        let ws_id = s.workspace_id();
        self.db.close_session(session_id, now_unix()).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        s.mark_closed();
        s.deactivate().await;
        if let Some(ref wt) = s.worktree_path {
            crate::worktree::remove_if_clean(wt);
        }
        {
            let mut ws = self.workspaces();
            if let Some(w) = ws.by_id.get_mut(&ws_id)
                && w.active_session_id.as_deref() == Some(session_id)
            {
                w.active_session_id = None;
                let _ = self.db.upsert_workspace(w);
            }
        }
        // Mantem em memoria somente se alguma sessao aberta a referencia via `previous_session_id`.
        let referenced = self
            .sessions()
            .values()
            .any(|other| !other.is_closed() && other.previous_session_id().as_deref() == Some(session_id));
        if !referenced {
            self.sessions().remove(session_id);
        }
        self.emit_session("closed", session_id, &ws_id);
        Ok(())
    }

    pub async fn clear_session(&self, session_id: &str) -> Result<SessionCleared, RpcFailure> {
        let s = self.get_active_session(session_id)?;
        if s.is_turn_active() {
            return Err(RpcFailure::new(
                error_code::TURN_IN_PROGRESS,
                format!("a sessao {session_id} tem um turno em andamento"),
            ));
        }
        let opts = SessionOptions {
            model: s.model(),
            effort: s.effort(),
            permission_mode: Some(s.permission_mode()),
            env: session_scratch_env(&s.id),
        };
        let effective_cwd = s
            .worktree_path
            .as_deref()
            .filter(|wt| Path::new(wt).is_dir())
            .unwrap_or(&s.cwd);
        let (adapter, rx, new_ref) = self.spawn_and_start(&s.cli, effective_cwd, &opts).await?;
        self.db
            .clear_session_history(session_id, &new_ref)
            .map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        s.reset_cleared(adapter, new_ref.clone()).await;
        self.attach_pump(s.clone(), rx, false);
        self.emit_session("cleared", &s.id, &s.workspace_id());
        Ok(SessionCleared { session_ref: new_ref })
    }

    pub async fn transfer_session(&self, p: SessionTransferParams) -> Result<SessionResumed, RpcFailure> {
        let old = self.get_open_session(&p.session_id)?;
        if old.is_closed() {
            return Err(RpcFailure::session_not_found(&p.session_id));
        }
        if old.is_turn_active() {
            return Err(RpcFailure::new(
                error_code::TURN_IN_PROGRESS,
                format!("a sessao {} tem um turno em andamento", p.session_id),
            ));
        }
        let snap = old.subscribe(0);
        let effective_cwd = old
            .worktree_path
            .as_deref()
            .filter(|wt| Path::new(wt).is_dir())
            .unwrap_or(&old.cwd)
            .to_string();
        let handoff = build_handoff_prompt(
            &old.cli,
            &p.cli,
            &effective_cwd,
            old.title().as_deref(),
            &snap.replay,
            p.note.as_deref(),
        );
        let new_id = format!("s{}", self.next_session_id.fetch_add(1, Ordering::SeqCst));
        let opts = SessionOptions {
            model: p.model.clone(),
            effort: p.effort.clone(),
            permission_mode: Some(old.permission_mode()),
            env: session_scratch_env(&new_id),
        };
        let (adapter, rx, session_ref) = self.spawn_and_start(&p.cli, &effective_cwd, &opts).await?;
        let ws_id = old.workspace_id();
        let position = self.next_position_in_workspace(&ws_id);
        let row = SessionRow {
            id: new_id.clone(),
            workspace_id: ws_id.clone(),
            cli: p.cli.clone(),
            cli_session_id: session_ref,
            cwd: old.cwd.clone(),
            worktree_path: old.worktree_path.clone(),
            title: old.title(),
            model: p.model,
            effort: p.effort,
            permission_mode: old.permission_mode(),
            previous_session_id: Some(old.id.clone()),
            position,
            created_at: now_unix(),
            closed_at: None,
        };
        self.db.insert_session(&row).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        let history_enabled = self.workspace_history_enabled(&ws_id);
        let new_session = Session::new_active(
            row,
            adapter,
            self.db.clone(),
            self.config.max_log_events,
            self.config.broadcast_capacity,
            history_enabled,
        );
        self.attach_pump(new_session.clone(), rx, false);
        self.sessions().insert(new_id.clone(), new_session.clone());
        {
            let mut ws = self.workspaces();
            if let Some(w) = ws.by_id.get_mut(&ws_id) {
                w.active_session_id = Some(new_id.clone());
                let _ = self.db.upsert_workspace(w);
            }
        }
        self.emit_session("created", &new_session.id, &ws_id);
        self.prompt(SessionPromptParams {
            session_id: new_id,
            text: handoff,
        })
        .await?;
        Ok(resumed(&new_session, Some(old.id.clone())))
    }

    pub fn set_computer_handler(&self, handler: ComputerHandler) {
        *self.computer_handler.lock().unwrap_or_else(|e| e.into_inner()) = Some(handler);
    }

    pub async fn exec_computer(&self, p: ComputerExecParams) -> Result<ComputerExecResult, RpcFailure> {
        let handler = self
            .computer_handler
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or_else(|| RpcFailure::adapter_failed("computer use nao registrado no daemon", vec![]))?;
        let track_overlay = !matches!(p.cmd.as_str(), "capabilities" | "install-skill");
        if track_overlay {
            self.computer_idle_seq.fetch_add(1, Ordering::SeqCst);
            self.computer_active_count.fetch_add(1, Ordering::SeqCst);
            if !self.computer_overlay_on.swap(true, Ordering::SeqCst) {
                let _ = self.state_tx.send(StateChange::ComputerControl { active: true });
            }
        }
        let outcome = tokio::task::spawn_blocking(move || handler(&p.cmd, &p.args)).await;
        if track_overlay {
            let prev = self.computer_active_count.fetch_sub(1, Ordering::SeqCst);
            if prev == 1 {
                let seq = self.computer_idle_seq.load(Ordering::SeqCst);
                let active_count = self.computer_active_count.clone();
                let idle_seq = self.computer_idle_seq.clone();
                let overlay_on = self.computer_overlay_on.clone();
                let state_tx = self.state_tx.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    if active_count.load(Ordering::SeqCst) == 0
                        && idle_seq.load(Ordering::SeqCst) == seq
                        && overlay_on.swap(false, Ordering::SeqCst)
                    {
                        let _ = state_tx.send(StateChange::ComputerControl { active: false });
                    }
                });
            }
        }
        let res = outcome
            .map_err(|e| RpcFailure::adapter_failed(format!("falha na tarefa computer: {e}"), vec![]))?
            .map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        Ok(ComputerExecResult { result: res })
    }

    pub fn list_permission_rules(&self, p: PermissionRuleListParams) -> Result<PermissionRuleListResult, RpcFailure> {
        if !self.workspaces().by_id.contains_key(&p.workspace_id) {
            return Err(RpcFailure::workspace_not_found(&p.workspace_id));
        }
        let rules = self
            .db
            .list_permission_rules(&p.workspace_id, p.cli.as_deref())
            .map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        Ok(PermissionRuleListResult { rules })
    }

    pub fn create_permission_rule(&self, p: PermissionRuleCreateParams) -> Result<PermissionRuleResult, RpcFailure> {
        if !self.workspaces().by_id.contains_key(&p.workspace_id) {
            return Err(RpcFailure::workspace_not_found(&p.workspace_id));
        }
        if p.cli.trim().is_empty() {
            return Err(RpcFailure::invalid_params("cli nao pode ser vazia"));
        }
        let pattern = p.pattern.trim().to_string();
        if pattern.is_empty() {
            return Err(RpcFailure::invalid_params("pattern nao pode ser vazio"));
        }
        if !matches!(p.decision.as_str(), "approve" | "deny") {
            return Err(RpcFailure::invalid_params("decision deve ser 'approve' ou 'deny'"));
        }
        let rule = PermissionRuleInfo {
            id: format!("r{}", self.next_rule_id.fetch_add(1, Ordering::SeqCst)),
            workspace_id: p.workspace_id,
            cli: p.cli,
            pattern,
            decision: p.decision,
        };
        self.db.insert_permission_rule(&rule).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        Ok(PermissionRuleResult { rule })
    }

    pub fn delete_permission_rule(&self, p: PermissionRuleDeleteParams) -> Result<(), RpcFailure> {
        let removed = self.db.delete_permission_rule(&p.id).map_err(|e| RpcFailure::adapter_failed(e, vec![]))?;
        if !removed {
            return Err(RpcFailure::new(error_code::PERMISSION_NOT_FOUND, format!("regra desconhecida: {}", p.id)));
        }
        Ok(())
    }

    pub async fn respond_permission(&self, p: PermissionRespondParams) -> Result<(), RpcFailure> {
        let s = self.get_active_session(&p.session_id)?;
        let mut g = s.adapter().await;
        let a = g.as_mut().ok_or_else(|| RpcFailure::session_not_found(&p.session_id))?;
        a.respond_permission(&p.id, p.decision).await.map_err(|e| match e {
            AdapterError::State(m) => RpcFailure::new(error_code::PERMISSION_NOT_FOUND, m),
            AdapterError::Unsupported(m) => RpcFailure::new(error_code::DECISION_NOT_SUPPORTED, m),
            other => RpcFailure::adapter_failed(other.to_string(), vec![]),
        })
    }

    /// `question.respond`. Pergunta inexistente ou já respondida vira `-32004`; resposta inválida, `-32602`
    /// (a pergunta segue pendente).
    pub async fn respond_question(&self, p: QuestionRespondParams) -> Result<(), RpcFailure> {
        let s = self.get_active_session(&p.session_id)?;
        let mut g = s.adapter().await;
        let a = g.as_mut().ok_or_else(|| RpcFailure::session_not_found(&p.session_id))?;
        a.respond_question(&p.id, p.outcome, &p.answers).await.map_err(erro_de_pergunta)
    }

    pub(crate) fn subscribe(&self, p: &SubscribeParams) -> Result<Snapshot, RpcFailure> {
        let sessions = self.sessions();
        let s = sessions.get(&p.session_id).cloned().ok_or_else(|| RpcFailure::session_not_found(&p.session_id))?;
        if s.is_closed() {
            // Sessao fechada explicitamente e inacessivel, exceto se substituida pelo plano B de uma sessao aberta.
            let referenced = sessions
                .values()
                .any(|other| !other.is_closed() && Self::in_chain(&sessions, other, &p.session_id));
            if !referenced {
                return Err(RpcFailure::session_not_found(&p.session_id));
            }
        }
        Ok(s.subscribe(p.from))
    }

    fn in_chain(sessions: &HashMap<String, Arc<Session>>, start: &Arc<Session>, target: &str) -> bool {
        let mut cur = start.previous_session_id();
        let mut hops = 0;
        while let Some(prev) = cur {
            if prev == target {
                return true;
            }
            hops += 1;
            if hops > sessions.len() {
                break;
            }
            cur = sessions.get(&prev).and_then(|s| s.previous_session_id());
        }
        false
    }

    /// Pede o encerramento do daemon (o servidor para de aceitar conexoes e fecha as sessoes).
    pub(crate) fn subscribe_state(&self) -> broadcast::Receiver<StateChange> {
        self.state_tx.subscribe()
    }

    fn emit_workspace(&self, kind: &'static str, workspace_id: &str) {
        let _ = self.state_tx.send(StateChange::Workspace { kind, workspace_id: workspace_id.to_string() });
    }

    fn emit_session(&self, kind: &'static str, session_id: &str, workspace_id: &str) {
        let _ = self.state_tx.send(StateChange::Session {
            kind,
            session_id: session_id.to_string(),
            workspace_id: workspace_id.to_string(),
        });
    }

    fn emit_plugin_event(&self, payload: PluginEventPayload) {
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            let plugins = self.plugins.clone();
            let state_tx = self.state_tx.clone();
            rt.spawn_blocking(move || {
                for notif in plugins.emit_event(&payload) {
                    let _ = state_tx.send(StateChange::PluginOutput(Box::new(notif)));
                }
            });
        }
    }

    pub fn list_plugins(&self) -> Vec<PluginInfo> {
        self.plugins.list()
    }

    pub fn reload_plugins(&self) -> Vec<PluginInfo> {
        self.plugins.reload()
    }

    pub async fn install_plugin(&self, p: PluginInstallParams) -> Result<PluginInfo, RpcFailure> {
        let plugins = self.plugins.clone();
        tokio::task::spawn_blocking(move || plugins.install(&p.source))
            .await
            .map_err(|e| RpcFailure::adapter_failed(format!("falha na tarefa de plugin: {e}"), vec![]))?
            .map_err(RpcFailure::invalid_params)
    }

    pub fn remove_plugin(&self, p: PluginIdParams) -> Result<(), RpcFailure> {
        self.plugins.remove(&p.id).map_err(RpcFailure::invalid_params)
    }

    pub fn set_plugin_enabled(&self, p: PluginSetEnabledParams) -> Result<PluginInfo, RpcFailure> {
        self.plugins.set_enabled(&p.id, p.enabled).map_err(RpcFailure::invalid_params)
    }

    pub async fn run_plugin_action(&self, p: PluginRunActionParams) -> Result<PluginRunActionResult, RpcFailure> {
        let plugins = self.plugins.clone();
        let state_tx = self.state_tx.clone();
        let res = tokio::task::spawn_blocking(move || {
            let result = plugins.run_action_with_args(
                &p.id,
                &p.action_id,
                p.workspace_path.as_deref(),
                p.args.as_deref(),
            )?;
            if let Some(ref output) = result.output {
                let plugin_name = plugins
                    .list()
                    .into_iter()
                    .find(|info| info.id == result.plugin_id)
                    .map(|info| info.name)
                    .unwrap_or_else(|| result.plugin_id.clone());
                let _ = state_tx.send(StateChange::PluginOutput(Box::new(PluginOutputNotification {
                    plugin_id: result.plugin_id.clone(),
                    plugin_name,
                    trigger: format!("action:{}", result.action_id),
                    output: output.clone(),
                })));
            }
            Ok::<_, String>(result)
        })
        .await
        .map_err(|e| RpcFailure::adapter_failed(format!("falha na tarefa de plugin: {e}"), vec![]))?
        .map_err(RpcFailure::invalid_params)?;
        Ok(res)
    }

    pub fn open_plugin_pane(&self, p: PluginOpenPaneParams) -> Result<PluginPaneLaunch, RpcFailure> {
        self.plugins
            .resolve_pane_launch(&p.id, &p.pane_id, p.workspace_path.as_deref(), p.args.as_deref())
            .map_err(RpcFailure::invalid_params)
    }

    pub async fn run_plugin_command(&self, p: PluginRunCommandParams) -> Result<PluginRunActionResult, RpcFailure> {
        let plugins = self.plugins.clone();
        let state_tx = self.state_tx.clone();
        let res = tokio::task::spawn_blocking(move || {
            let result = plugins.run_slash_command(
                &p.id,
                &p.command_name,
                p.workspace_path.as_deref(),
                p.args.as_deref(),
            )?;
            if let Some(ref output) = result.output {
                let plugin_name = plugins
                    .list()
                    .into_iter()
                    .find(|info| info.id == result.plugin_id)
                    .map(|info| info.name)
                    .unwrap_or_else(|| result.plugin_id.clone());
                let _ = state_tx.send(StateChange::PluginOutput(Box::new(PluginOutputNotification {
                    plugin_id: result.plugin_id.clone(),
                    plugin_name,
                    trigger: format!("command:{}", result.action_id),
                    output: output.clone(),
                })));
            }
            Ok::<_, String>(result)
        })
        .await
        .map_err(|e| RpcFailure::adapter_failed(format!("falha na tarefa de plugin: {e}"), vec![]))?
        .map_err(RpcFailure::invalid_params)?;
        Ok(res)
    }

    pub fn emit_plugin_control(&self, p: PluginControlEmitParams) {
        let _ = self.state_tx.send(StateChange::PluginOutput(Box::new(PluginOutputNotification {
            plugin_id: p.plugin_id,
            plugin_name: p.plugin_name,
            trigger: p.trigger,
            output: p.output,
        })));
    }

    pub fn list_plugin_logs(&self, p: PluginLogsParams) -> Vec<PluginLogEntry> {
        self.plugins.logs(p.id.as_deref())
    }

    pub fn request_shutdown(&self) {
        self.shutdown.notify_one();
    }

    pub(crate) async fn wait_shutdown(&self) {
        self.shutdown.notified().await;
    }

    /// Encerra todas as sessoes ativas (mata as CLIs filhas) sem marcar `closed_at`, e avisa os assinantes.
    pub async fn close_all(&self) {
        let all: Vec<_> = self.sessions().values().filter(|s| s.is_active()).cloned().collect();
        for s in all {
            s.deactivate().await;
        }
    }
}

fn created(s: &Session) -> SessionCreated {
    SessionCreated {
        session_id: s.id.clone(),
        session_ref: s.session_ref(),
        cli: s.cli.clone(),
        cwd: s.cwd.clone(),
        workspace_id: s.workspace_id(),
        worktree_path: s.worktree_path.clone(),
    }
}

fn build_handoff_prompt(
    from_cli: &str,
    to_cli: &str,
    cwd: &str,
    title: Option<&str>,
    replay: &[crate::session::Logged],
    note: Option<&str>,
) -> String {
    const MAX_HISTORY_CHARS: usize = 10_000;
    let mut lines: Vec<String> = Vec::new();
    for entry in replay {
        match &entry.event {
            Event::MessageFinal { role: Role::User, text, .. } if !text.trim().is_empty() => {
                lines.push(format!("Usuário: {}", text.trim()));
            }
            Event::MessageFinal { role: Role::Assistant, text, .. } if !text.trim().is_empty() => {
                lines.push(format!("Assistente: {}", text.trim()));
            }
            Event::ToolStarted { name, .. } => {
                lines.push(format!("[Ferramenta usada: {name}]"));
            }
            _ => {}
        }
    }

    // Mantém as mensagens mais recentes dentro do limite de caracteres.
    let mut kept_rev: Vec<String> = Vec::new();
    let mut used = 0usize;
    for line in lines.into_iter().rev() {
        let len = line.len() + 1;
        if used + len > MAX_HISTORY_CHARS && !kept_rev.is_empty() {
            break;
        }
        used += len;
        kept_rev.push(line);
    }
    kept_rev.reverse();

    let titulo = title.map(str::trim).filter(|t| !t.is_empty()).unwrap_or("sem título");
    let instrucao = note
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("Continue o trabalho a partir do contexto acima.");
    let resumo = if kept_rev.is_empty() {
        "(sem mensagens anteriores registradas)".to_string()
    } else {
        kept_rev.join("\n\n")
    };

    format!(
        "[Handoff de conversa anterior ({from_cli} -> {to_cli})]\nDiretório: {cwd}\nTítulo: {titulo}\n\nResumo recente da conversa:\n{resumo}\n\nInstrução do usuário: {instrucao}"
    )
}

fn resumed(s: &Session, previous_session_id: Option<String>) -> SessionResumed {
    SessionResumed {
        session_id: s.id.clone(),
        session_ref: s.session_ref(),
        cli: s.cli.clone(),
        cwd: s.cwd.clone(),
        workspace_id: s.workspace_id(),
        worktree_path: s.worktree_path.clone(),
        previous_session_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_adapters::{AnyAdapter, Script, ScriptedAdapter, Step, Turn};
    use luna_protocol::State;

    /// Fabrica de um unico turno roteirizado (o adaptador emite por outra tarefa, como uma CLI real).
    struct Roteiro(Script);

    impl AdapterFactory for Roteiro {
        fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
            let (a, rx) = ScriptedAdapter::new(cli, &cwd.display().to_string(), self.0.clone());
            Ok((a.into(), rx))
        }
    }

    /// Regressao: a mensagem do usuario e o primeiro evento gravado depois de `session_started`, mesmo quando o
    /// adaptador emite eventos antes de `prompt` voltar. Antes, a mensagem era gravada depois da chamada ao adaptador
    /// e podia ficar depois de `status: working` e do resto do turno no log (o replay de reanexar mostrava essa ordem).
    #[tokio::test]
    async fn mensagem_do_usuario_e_gravada_antes_dos_eventos_do_turno() {
        let turno = Turn {
            steps: vec![
                Step::Emit(Event::Status { state: State::Working, detail: None }),
                Step::Emit(Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: "oi".into() }),
            ],
        };
        let script = Script { session_ref: "ses_ordem".into(), turns: vec![turno] };
        let core = Core::with_config(Roteiro(script), CoreConfig::default());
        let cwd = std::env::temp_dir().display().to_string();
        let params = SessionCreateParams { cli: "scripted".into(), cwd, workspace_id: None, model: None, effort: None, permission_mode: None, worktree: false };
        let sid = core.create_session(params).await.unwrap().session_id;
        core.prompt(SessionPromptParams { session_id: sid.clone(), text: "pergunta".into() }).await.unwrap();

        // O turno termina sem ceder o controle ao teste: espera o `turn_finished` ser gravado.
        let mut log = vec![];
        for _ in 0..1000 {
            log = core.subscribe(&SubscribeParams { session_id: sid.clone(), from: 0 }).unwrap().replay.into_iter().map(|l| l.event).collect();
            if log.iter().any(|e| matches!(e, Event::TurnFinished { .. })) {
                break;
            }
            tokio::task::yield_now().await;
        }
        let ordem: Vec<String> = log.iter().map(|e| format!("{e:?}")).collect();
        assert!(matches!(log.first(), Some(Event::SessionStarted { .. })), "seq 1 = session_started: {ordem:?}");
        assert!(
            matches!(log.get(1), Some(Event::MessageFinal { role: Role::User, text, .. }) if text == "pergunta"),
            "seq 2 deve ser a mensagem do usuario: {ordem:?}"
        );
    }

    /// `commands_available` e persistido como os demais eventos de sessao: entra no log e, portanto, no
    /// replay de quem assina depois (a GUI reconstroi a lista a partir dele).
    #[tokio::test]
    async fn lista_de_comandos_entra_no_log_e_no_replay() {
        use luna_protocol::{CommandInfo, CommandSource};
        let commands = vec![CommandInfo { name: "review".into(), description: "Revisa".into(), hint: None, source: CommandSource::Project }];
        let turno = Turn { steps: vec![Step::Emit(Event::CommandsAvailable { commands: commands.clone() })] };
        let script = Script { session_ref: "ses_comandos".into(), turns: vec![turno] };
        let core = Core::with_config(Roteiro(script), CoreConfig::default());
        let params = SessionCreateParams {
            cli: "scripted".into(),
            cwd: std::env::temp_dir().display().to_string(),
            workspace_id: None,
            model: None,
            effort: None,
            permission_mode: None,
            worktree: false,
        };
        let sid = core.create_session(params).await.unwrap().session_id;
        core.prompt(SessionPromptParams { session_id: sid.clone(), text: "oi".into() }).await.unwrap();

        let mut log = vec![];
        for _ in 0..1000 {
            log = core.subscribe(&SubscribeParams { session_id: sid.clone(), from: 0 }).unwrap().replay.into_iter().map(|l| l.event).collect();
            if log.iter().any(|e| matches!(e, Event::TurnFinished { .. })) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(log.contains(&Event::CommandsAvailable { commands }), "a lista deve estar no replay: {log:?}");
    }

    /// Prompt recusado pela CLI (aqui: nenhum turno roteirizado, o adaptador devolve erro). Fixa o que
    /// specs/api/ipc-methods.md documenta: a mensagem fica no log, sem `working` nem `turn_finished` para ela, e o turno
    /// e desfeito, entao a sessao nao fica presa em `turn_active`.
    #[tokio::test]
    async fn prompt_recusado_fica_no_log_sem_turno() {
        let script = Script { session_ref: "ses_recusa".into(), turns: vec![] };
        let core = Core::with_config(Roteiro(script), CoreConfig::default());
        let params = SessionCreateParams {
            cli: "scripted".into(),
            cwd: std::env::temp_dir().display().to_string(),
            workspace_id: None,
            model: None,
            effort: None,
            permission_mode: None,
            worktree: false,
        };
        let sid = core.create_session(params).await.unwrap().session_id;

        let err = core.prompt(SessionPromptParams { session_id: sid.clone(), text: "pergunta recusada".into() }).await.unwrap_err();
        assert_eq!(err.code, error_code::ADAPTER_FAILED, "{err:?}");

        let log: Vec<Event> = core.subscribe(&SubscribeParams { session_id: sid.clone(), from: 0 }).unwrap().replay.into_iter().map(|l| l.event).collect();
        assert!(
            log.iter().any(|e| matches!(e, Event::MessageFinal { role: Role::User, text, .. } if text == "pergunta recusada")),
            "a mensagem recusada fica no log: {log:?}"
        );
        assert!(
            !log.iter().any(|e| matches!(e, Event::Status { state: State::Working, .. } | Event::TurnFinished { .. })),
            "nenhum working/turn_finished para a mensagem recusada: {log:?}"
        );
        let info = core.list_sessions(SessionListParams { workspace_id: None }).sessions.remove(0);
        assert!(!info.turn_active, "turn_active volta a false");

        // Nao fica preso: um novo prompt chega ao adaptador (e e recusado por ele), nao cai em TURN_IN_PROGRESS.
        let err = core.prompt(SessionPromptParams { session_id: sid, text: "outra".into() }).await.unwrap_err();
        assert_eq!(err.code, error_code::ADAPTER_FAILED, "{err:?}");
    }

    /// `question.respond`: cada erro do adaptador vira o codigo de specs/api/ipc-methods.md.
    #[test]
    fn question_respond_mapeia_erros_do_adaptador() {
        assert_eq!(erro_de_pergunta(AdapterError::State("x".into())).code, error_code::PERMISSION_NOT_FOUND);
        assert_eq!(erro_de_pergunta(AdapterError::InvalidAnswer("x".into())).code, error_code::INVALID_PARAMS);
        assert_eq!(erro_de_pergunta(AdapterError::Unsupported("x".into())).code, error_code::DECISION_NOT_SUPPORTED);
        assert_eq!(erro_de_pergunta(AdapterError::Protocol("x".into())).code, error_code::ADAPTER_FAILED);
    }
}
