//! Persistencia SQLite do daemon (`specs/database/schema.md`).
//! Unico dono do banco: `luna-core`. Segredos conhecidos sao mascarados antes de gravar `session_event`.

use crate::mask::mask_json;
use luna_protocol::{
    api::{
        HistoryHit, HistorySearchParams, HistorySearchResult, ModelInfo, PermissionRuleInfo, WorkspaceInfo, WorkspaceState,
    },
    Event, Role,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    path::Path,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone)]
pub(crate) struct WorkspaceRow {
    pub id: String,
    pub path: String,
    pub name: String,
    pub state: WorkspaceState,
    pub position: u32,
    pub active_session_id: Option<String>,
    pub history_enabled: bool,
    pub created_at: i64,
    pub last_opened_at: i64,
    pub closed_at: Option<i64>,
}

impl WorkspaceRow {
    pub fn to_info(&self, active_id: Option<&str>) -> WorkspaceInfo {
        WorkspaceInfo {
            workspace_id: self.id.clone(),
            path: self.path.clone(),
            name: self.name.clone(),
            state: self.state,
            position: self.position,
            active: self.state == WorkspaceState::Open && active_id == Some(self.id.as_str()),
            active_session_id: self.active_session_id.clone(),
            history_enabled: self.history_enabled,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct SessionRow {
    pub id: String,
    pub workspace_id: String,
    pub cli: String,
    pub cli_session_id: String,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: String,
    pub previous_session_id: Option<String>,
    pub position: u32,
    pub created_at: i64,
    pub closed_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub(crate) struct StoredEvent {
    pub seq: u64,
    pub event: Event,
}

pub(crate) struct LoadedState {
    pub workspaces: Vec<WorkspaceRow>,
    pub active_workspace_id: Option<String>,
    pub sessions: Vec<SessionRow>,
    pub max_workspace_num: u64,
    pub max_session_num: u64,
    pub max_rule_num: u64,
}

pub(crate) struct Db {
    conn: Mutex<Connection>,
}

pub(crate) fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

fn parse_num_id(prefix: char, id: &str) -> u64 {
    id.strip_prefix(prefix).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0)
}

impl Db {
    pub fn open(path: Option<&Path>) -> Result<Self, String> {
        let mut conn = match path {
            Some(p) => {
                if let Some(parent) = p.parent()
                    && !parent.as_os_str().is_empty()
                {
                    std::fs::create_dir_all(parent).map_err(|e| format!("falha ao criar pasta do banco: {e}"))?;
                }
                let c = Connection::open(p).map_err(|e| format!("falha ao abrir SQLite {}: {e}", p.display()))?;
                c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
                    .map_err(|e| format!("falha ao configurar SQLite: {e}"))?;
                c
            }
            None => Connection::open_in_memory().map_err(|e| format!("falha ao abrir SQLite em memoria: {e}"))?,
        };
        conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            CREATE TABLE IF NOT EXISTS workspace (
                id TEXT PRIMARY KEY,
                path TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                state TEXT NOT NULL,
                position INTEGER NOT NULL,
                active_session_id TEXT,
                history_enabled INTEGER NOT NULL DEFAULT 1,
                created_at INTEGER NOT NULL,
                last_opened_at INTEGER NOT NULL,
                closed_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS session (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL,
                cli TEXT NOT NULL,
                cli_session_id TEXT NOT NULL,
                cwd TEXT NOT NULL,
                worktree_path TEXT,
                title TEXT,
                model TEXT,
                effort TEXT,
                permission_mode TEXT NOT NULL,
                previous_session_id TEXT,
                position INTEGER NOT NULL,
                created_at INTEGER NOT NULL,
                closed_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS session_event (
                session_id TEXT NOT NULL,
                seq INTEGER NOT NULL,
                type TEXT NOT NULL,
                payload TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                PRIMARY KEY (session_id, seq)
            );
            CREATE TABLE IF NOT EXISTS permission_rule (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL,
                cli TEXT NOT NULL,
                pattern TEXT NOT NULL,
                decision TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS setting (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS models_cache (
                cli TEXT PRIMARY KEY,
                models_json TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS message (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                session_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                UNIQUE(session_id, message_id)
            );
            CREATE VIRTUAL TABLE IF NOT EXISTS message_fts USING fts5(
                content,
                content='message',
                content_rowid='id',
                tokenize='unicode61'
            );
            CREATE TRIGGER IF NOT EXISTS message_ai AFTER INSERT ON message BEGIN
                INSERT INTO message_fts(rowid, content) VALUES (new.id, new.content);
            END;
            CREATE TRIGGER IF NOT EXISTS message_ad AFTER DELETE ON message BEGIN
                INSERT INTO message_fts(message_fts, rowid, content) VALUES ('delete', old.id, old.content);
            END;
            ",
        )
        .map_err(|e| format!("falha ao inicializar esquema SQLite: {e}"))?;
        ensure_column(&conn, "workspace", "history_enabled", "INTEGER NOT NULL DEFAULT 1")?;
        backfill_messages(&mut conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn load_state(&self) -> Result<LoadedState, String> {
        let conn = self.lock();
        let mut ws_stmt = conn
            .prepare(
                "SELECT id, path, name, state, position, active_session_id, history_enabled, created_at, last_opened_at, closed_at
                 FROM workspace ORDER BY position ASC, created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let workspaces: Vec<WorkspaceRow> = ws_stmt
            .query_map([], |row| {
                let state_str: String = row.get(3)?;
                let state = if state_str == "closed" { WorkspaceState::Closed } else { WorkspaceState::Open };
                Ok(WorkspaceRow {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    name: row.get(2)?,
                    state,
                    position: row.get::<_, i64>(4)? as u32,
                    active_session_id: row.get(5)?,
                    history_enabled: row.get::<_, i64>(6)? != 0,
                    created_at: row.get(7)?,
                    last_opened_at: row.get(8)?,
                    closed_at: row.get(9)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let active_workspace_id: Option<String> = conn
            .query_row("SELECT value FROM setting WHERE key = 'active_workspace_id'", [], |r| r.get(0))
            .optional()
            .map_err(|e| e.to_string())?;

        let mut sess_stmt = conn
            .prepare(
                "SELECT id, workspace_id, cli, cli_session_id, cwd, worktree_path, title, model, effort,
                        permission_mode, previous_session_id, position, created_at, closed_at
                 FROM session ORDER BY position ASC, created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let all_sessions: Vec<SessionRow> = sess_stmt
            .query_map([], |row| {
                Ok(SessionRow {
                    id: row.get(0)?,
                    workspace_id: row.get(1)?,
                    cli: row.get(2)?,
                    cli_session_id: row.get(3)?,
                    cwd: row.get(4)?,
                    worktree_path: row.get(5)?,
                    title: row.get(6)?,
                    model: row.get(7)?,
                    effort: row.get(8)?,
                    permission_mode: row.get(9)?,
                    previous_session_id: row.get(10)?,
                    position: row.get::<_, i64>(11)? as u32,
                    created_at: row.get(12)?,
                    closed_at: row.get(13)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let max_workspace_num = workspaces.iter().map(|w| parse_num_id('w', &w.id)).max().unwrap_or(0);
        let max_session_num = all_sessions.iter().map(|s| parse_num_id('s', &s.id)).max().unwrap_or(0);
        let mut rule_stmt = conn.prepare("SELECT id FROM permission_rule").map_err(|e| e.to_string())?;
        let max_rule_num = rule_stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .map(|id| parse_num_id('r', &id))
            .max()
            .unwrap_or(0);
        Ok(LoadedState { workspaces, active_workspace_id, sessions: all_sessions, max_workspace_num, max_session_num, max_rule_num })
    }

    pub fn set_active_workspace_id(&self, id: Option<&str>) -> Result<(), String> {
        let conn = self.lock();
        match id {
            Some(wid) => conn
                .execute(
                    "INSERT INTO setting (key, value) VALUES ('active_workspace_id', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![wid],
                )
                .map(|_| ()),
            None => conn.execute("DELETE FROM setting WHERE key = 'active_workspace_id'", []).map(|_| ()),
        }
        .map_err(|e| e.to_string())
    }

    pub fn upsert_workspace(&self, w: &WorkspaceRow) -> Result<(), String> {
        let conn = self.lock();
        let state = match w.state {
            WorkspaceState::Open => "open",
            WorkspaceState::Closed => "closed",
        };
        conn.execute(
            "INSERT INTO workspace (id, path, name, state, position, active_session_id, history_enabled, created_at, last_opened_at, closed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                path = excluded.path,
                name = excluded.name,
                state = excluded.state,
                position = excluded.position,
                active_session_id = excluded.active_session_id,
                history_enabled = excluded.history_enabled,
                last_opened_at = excluded.last_opened_at,
                closed_at = excluded.closed_at",
            params![
                w.id,
                w.path,
                w.name,
                state,
                w.position as i64,
                w.active_session_id,
                i64::from(w.history_enabled),
                w.created_at,
                w.last_opened_at,
                w.closed_at
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn insert_session(&self, s: &SessionRow) -> Result<(), String> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO session (id, workspace_id, cli, cli_session_id, cwd, worktree_path, title, model, effort,
                                  permission_mode, previous_session_id, position, created_at, closed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                s.id,
                s.workspace_id,
                s.cli,
                s.cli_session_id,
                s.cwd,
                s.worktree_path,
                s.title,
                s.model,
                s.effort,
                s.permission_mode,
                s.previous_session_id,
                s.position as i64,
                s.created_at,
                s.closed_at
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_session_ref(&self, id: &str, cli_session_id: &str) -> Result<(), String> {
        let conn = self.lock();
        conn.execute("UPDATE session SET cli_session_id = ?2 WHERE id = ?1", params![id, cli_session_id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_session_title(&self, id: &str, title: Option<&str>) -> Result<(), String> {
        let conn = self.lock();
        conn.execute("UPDATE session SET title = ?2 WHERE id = ?1", params![id, title])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_session_model(&self, id: &str, model: Option<&str>, effort: Option<&str>) -> Result<(), String> {
        let conn = self.lock();
        conn.execute("UPDATE session SET model = ?2, effort = ?3 WHERE id = ?1", params![id, model, effort])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_session_permission_mode(&self, id: &str, mode: &str) -> Result<(), String> {
        let conn = self.lock();
        conn.execute("UPDATE session SET permission_mode = ?2 WHERE id = ?1", params![id, mode])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn update_session_positions(&self, ordered_ids: &[String]) -> Result<(), String> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for (pos, id) in ordered_ids.iter().enumerate() {
            tx.execute("UPDATE session SET position = ?2 WHERE id = ?1", params![id, pos as i64])
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn close_session(&self, id: &str, closed_at: i64) -> Result<(), String> {
        let conn = self.lock();
        conn.execute("UPDATE session SET closed_at = ?2 WHERE id = ?1", params![id, closed_at])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Transacao atomica para o plano B de `session.resume`: fecha a sessao antiga, grava a nova
    /// e atualiza `active_session_id` do workspace se apontava para a antiga.
    pub fn apply_plano_b(&self, old_id: &str, closed_at: i64, new_session: &SessionRow, replace_active_ws: bool) -> Result<(), String> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("UPDATE session SET closed_at = ?2 WHERE id = ?1", params![old_id, closed_at])
            .map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO session (id, workspace_id, cli, cli_session_id, cwd, worktree_path, title, model, effort,
                                  permission_mode, previous_session_id, position, created_at, closed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                new_session.id,
                new_session.workspace_id,
                new_session.cli,
                new_session.cli_session_id,
                new_session.cwd,
                new_session.worktree_path,
                new_session.title,
                new_session.model,
                new_session.effort,
                new_session.permission_mode,
                new_session.previous_session_id,
                new_session.position as i64,
                new_session.created_at,
                new_session.closed_at
            ],
        )
        .map_err(|e| e.to_string())?;
        if replace_active_ws {
            tx.execute(
                "UPDATE workspace SET active_session_id = ?2 WHERE id = ?1",
                params![new_session.workspace_id, new_session.id],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Grava um evento final com mascaramento de segredos e aplica rotacao em `max_log` eventos.
    pub fn append_event(&self, session_id: &str, seq: u64, event: &Event, max_log: usize) -> Result<(), String> {
        let mut val = serde_json::to_value(event).map_err(|e| e.to_string())?;
        mask_json(&mut val);
        let ty = val["type"].as_str().unwrap_or("unknown").to_string();
        let payload = serde_json::to_string(&val).map_err(|e| e.to_string())?;
        let now = now_unix();

        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute(
            "INSERT INTO session_event (session_id, seq, type, payload, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, seq as i64, ty, payload, now],
        )
        .map_err(|e| e.to_string())?;
        if ty == "message_final"
            && let (Some(msg_id), Some(role), Some(text)) =
                (val["id"].as_str(), val["role"].as_str(), val["text"].as_str())
            && matches!(role, "user" | "assistant")
            && !text.is_empty()
        {
            tx.execute(
                "INSERT OR IGNORE INTO message (session_id, message_id, role, content, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![session_id, msg_id, role, text, now],
            )
            .map_err(|e| e.to_string())?;
        }
        let max_log = max_log.max(1) as u64;
        if seq > max_log {
            let cutoff = (seq - max_log) as i64;
            tx.execute("DELETE FROM session_event WHERE session_id = ?1 AND seq <= ?2", params![session_id, cutoff])
                .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn event_bounds(&self, session_id: &str) -> Result<(u64, u64), String> {
        let conn = self.lock();
        let (min_seq, max_seq): (Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT MIN(seq), MAX(seq) FROM session_event WHERE session_id = ?1",
                params![session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        match (min_seq, max_seq) {
            (Some(a), Some(b)) => Ok((a as u64, b as u64)),
            _ => Ok((1, 0)),
        }
    }

    pub fn load_events(&self, session_id: &str, from: u64) -> Result<(Vec<StoredEvent>, u64, u64), String> {
        let conn = self.lock();
        let (min_seq, max_seq): (Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT MIN(seq), MAX(seq) FROM session_event WHERE session_id = ?1",
                params![session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        let (first_seq, last_seq) = match (min_seq, max_seq) {
            (Some(a), Some(b)) => (a as u64, b as u64),
            _ => return Ok((vec![], 1, 0)),
        };
        let mut stmt = conn
            .prepare("SELECT seq, payload FROM session_event WHERE session_id = ?1 AND seq > ?2 ORDER BY seq ASC")
            .map_err(|e| e.to_string())?;
        let events = stmt
            .query_map(params![session_id, from as i64], |r| {
                let seq = r.get::<_, i64>(0)? as u64;
                let payload: String = r.get(1)?;
                Ok((seq, payload))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter_map(|(seq, payload)| serde_json::from_str::<Event>(&payload).ok().map(|event| StoredEvent { seq, event }))
            .collect();
        Ok((events, first_seq, last_seq))
    }

    pub fn load_models_cache(&self) -> Result<std::collections::HashMap<String, (Vec<ModelInfo>, i64)>, String> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare("SELECT cli, models_json, updated_at FROM models_cache")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                let cli: String = r.get(0)?;
                let json: String = r.get(1)?;
                let updated_at: i64 = r.get(2)?;
                Ok((cli, json, updated_at))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut out = std::collections::HashMap::new();
        for (cli, json, updated_at) in rows {
            if let Ok(models) = serde_json::from_str::<Vec<ModelInfo>>(&json)
                && !models.is_empty()
            {
                out.insert(cli, (models, updated_at));
            }
        }
        Ok(out)
    }

    pub fn save_models_cache(&self, cli: &str, models: &[ModelInfo], updated_at: i64) -> Result<(), String> {
        let json = serde_json::to_string(models).map_err(|e| e.to_string())?;
        let conn = self.lock();
        conn.execute(
            "INSERT INTO models_cache (cli, models_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(cli) DO UPDATE SET models_json = excluded.models_json, updated_at = excluded.updated_at",
            params![cli, json, updated_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn search_history(&self, p: &HistorySearchParams) -> Result<HistorySearchResult, String> {
        let fts_query = build_fts_query(&p.query);
        if fts_query.is_empty() {
            return Ok(HistorySearchResult { hits: vec![], total: 0 });
        }
        let limit = p.limit.unwrap_or(20).clamp(1, 100) as i64;
        let offset = p.offset.unwrap_or(0) as i64;
        let conn = self.lock();

        let total: i64 = conn
            .query_row(
                "SELECT COUNT(*)
                 FROM message_fts
                 JOIN message m ON m.id = message_fts.rowid
                 JOIN session s ON s.id = m.session_id
                 WHERE message_fts MATCH ?1
                   AND (?2 IS NULL OR s.workspace_id = ?2)
                   AND (?3 IS NULL OR s.cli = ?3)",
                params![fts_query, p.workspace_id, p.cli],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;

        let mut stmt = conn
            .prepare(
                "SELECT m.session_id, s.workspace_id, s.cli, s.title, m.message_id, m.role,
                        snippet(message_fts, 0, '', '', '...', 12), m.created_at
                 FROM message_fts
                 JOIN message m ON m.id = message_fts.rowid
                 JOIN session s ON s.id = m.session_id
                 WHERE message_fts MATCH ?1
                   AND (?2 IS NULL OR s.workspace_id = ?2)
                   AND (?3 IS NULL OR s.cli = ?3)
                 ORDER BY bm25(message_fts), m.created_at DESC
                 LIMIT ?4 OFFSET ?5",
            )
            .map_err(|e| e.to_string())?;

        let hits = stmt
            .query_map(params![fts_query, p.workspace_id, p.cli, limit, offset], |r| {
                let role_str: String = r.get(5)?;
                let role = if role_str == "user" { Role::User } else { Role::Assistant };
                Ok(HistoryHit {
                    session_id: r.get(0)?,
                    workspace_id: r.get(1)?,
                    cli: r.get(2)?,
                    session_title: r.get(3)?,
                    message_id: r.get(4)?,
                    role,
                    snippet: r.get(6)?,
                    created_at: r.get(7)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        Ok(HistorySearchResult { hits, total: total.max(0) as u64 })
    }

    pub fn list_permission_rules(&self, workspace_id: &str, cli: Option<&str>) -> Result<Vec<PermissionRuleInfo>, String> {
        let conn = self.lock();
        let mut stmt = conn
            .prepare(
                "SELECT id, workspace_id, cli, pattern, decision
                 FROM permission_rule
                 WHERE workspace_id = ?1 AND (?2 IS NULL OR cli = ?2)
                 ORDER BY rowid ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![workspace_id, cli], |r| {
                Ok(PermissionRuleInfo {
                    id: r.get(0)?,
                    workspace_id: r.get(1)?,
                    cli: r.get(2)?,
                    pattern: r.get(3)?,
                    decision: r.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn insert_permission_rule(&self, r: &PermissionRuleInfo) -> Result<(), String> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO permission_rule (id, workspace_id, cli, pattern, decision) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![r.id, r.workspace_id, r.cli, r.pattern, r.decision],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_permission_rule(&self, id: &str) -> Result<bool, String> {
        let conn = self.lock();
        let changed = conn.execute("DELETE FROM permission_rule WHERE id = ?1", params![id]).map_err(|e| e.to_string())?;
        Ok(changed > 0)
    }

    pub fn clear_session_history(&self, session_id: &str, new_ref: &str) -> Result<(), String> {
        let mut conn = self.lock();
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM session_event WHERE session_id = ?1", params![session_id])
            .map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM message WHERE session_id = ?1", params![session_id])
            .map_err(|e| e.to_string())?;
        tx.execute("UPDATE session SET cli_session_id = ?2 WHERE id = ?1", params![session_id, new_ref])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn match_permission_rule(&self, workspace_id: &str, cli: &str, tool: &str, detail: &str) -> Option<String> {
        let rules = self.list_permission_rules(workspace_id, Some(cli)).ok()?;
        rules
            .into_iter()
            .rev()
            .find(|r| rule_matches(&r.pattern, tool, detail))
            .map(|r| r.decision)
    }
}

fn rule_matches(pattern: &str, tool: &str, detail: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some((tool_pat, detail_pat)) = pattern.split_once(':') {
        glob_match(tool_pat, tool) && glob_match(detail_pat, detail)
    } else {
        glob_match(pattern, tool)
    }
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut match_ti) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            match_ti = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn build_fts_query(raw: &str) -> String {
    raw.split_whitespace()
        .map(|tok| format!("\"{}\"", tok.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ")
}

fn backfill_messages(conn: &mut Connection) -> Result<(), String> {
    let has_messages: bool = conn
        .query_row("SELECT EXISTS(SELECT 1 FROM message)", [], |r| r.get(0))
        .map_err(|e| e.to_string())?;
    if has_messages {
        return Ok(());
    }
    let rows: Vec<(String, String, i64)> = {
        let mut stmt = conn
            .prepare("SELECT session_id, payload, created_at FROM session_event WHERE type = 'message_final' ORDER BY seq ASC")
            .map_err(|e| e.to_string())?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    if rows.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    for (session_id, payload, created_at) in rows {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&payload)
            && let (Some(msg_id), Some(role), Some(text)) =
                (val["id"].as_str(), val["role"].as_str(), val["text"].as_str())
            && matches!(role, "user" | "assistant")
            && !text.is_empty()
        {
            tx.execute(
                "INSERT OR IGNORE INTO message (session_id, message_id, role, content, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![session_id, msg_id, role, text, created_at],
            )
            .map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

fn ensure_column(conn: &Connection, table: &str, column: &str, definition: &str) -> Result<(), String> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})")).map_err(|e| e.to_string())?;
    let cols: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    if !cols.iter().any(|c| c == column) {
        conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"), [])
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
