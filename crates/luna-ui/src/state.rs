//! Estado puro da UI (sem GPUI), testavel em unidade.

use luna_protocol::{
    api::{PendingPermission, SessionInfo},
    Event, Role, State,
};
use std::{collections::HashMap, path::Path};

#[derive(Clone, Debug, PartialEq)]
pub enum ItemKind {
    User,
    Assistant,
    Reasoning,
    Tool { name: String, status: String },
    System,
}

#[derive(Clone, Debug)]
pub struct ChatItem {
    pub id: String,
    pub kind: ItemKind,
    pub text: String,
    pub detail: String,
    pub expanded: bool,
}

pub struct SessionView {
    pub info: SessionInfo,
    pub title: String,
    pub custom_title: bool,
    pub items: Vec<ChatItem>,
    pub allow_all: bool,
}

impl SessionView {
    pub fn from_info(info: SessionInfo, saved_title: Option<String>) -> Self {
        let (title, custom_title) = match saved_title {
            Some(t) if !t.trim().is_empty() => (t, true),
            _ => ("Nova conversa".into(), false),
        };
        Self {
            info,
            title,
            custom_title,
            items: Vec::new(),
            allow_all: false,
        }
    }

    pub fn space_name(&self) -> String {
        workspace_name(&self.info.cwd)
    }

    pub fn push_user(&mut self, text: String) {
        let id = format!("local-user-{}", self.items.len());
        if !self.custom_title && self.title == "Nova conversa" {
            let auto = auto_title(&text);
            if !auto.is_empty() {
                self.title = auto;
            }
        }
        self.items.push(ChatItem {
            id,
            kind: ItemKind::User,
            text,
            detail: String::new(),
            expanded: false,
        });
    }

    pub fn apply_event(&mut self, seq: u64, ev: Event) {
        self.info.last_seq = seq.max(self.info.last_seq);
        match ev {
            Event::SessionStarted { session_ref, .. } => {
                self.info.session_ref = session_ref;
            }
            Event::MessageDelta { id, role, text } => {
                if role == Role::User {
                    return;
                }
                if let Some(existing) = self.items.iter_mut().find(|m| m.id == id) {
                    existing.text.push_str(&text);
                } else {
                    let kind = match role {
                        Role::Reasoning => ItemKind::Reasoning,
                        Role::System => ItemKind::System,
                        _ => ItemKind::Assistant,
                    };
                    self.items.push(ChatItem {
                        id,
                        kind,
                        text,
                        detail: String::new(),
                        expanded: false,
                    });
                }
            }
            Event::MessageFinal { id, role, text } => {
                if role == Role::User {
                    if !self.custom_title && self.title == "Nova conversa" {
                        let auto = auto_title(&text);
                        if !auto.is_empty() {
                            self.title = auto;
                        }
                    }
                    return;
                }
                if let Some(existing) = self.items.iter_mut().find(|m| m.id == id) {
                    existing.text = text;
                } else {
                    let kind = match role {
                        Role::Reasoning => ItemKind::Reasoning,
                        Role::System => ItemKind::System,
                        _ => ItemKind::Assistant,
                    };
                    self.items.push(ChatItem {
                        id,
                        kind,
                        text,
                        detail: String::new(),
                        expanded: false,
                    });
                }
            }
            Event::ToolStarted { id, name, input } => {
                let detail = compact_json(&input);
                if let Some(existing) = self.items.iter_mut().find(|m| m.id == id) {
                    existing.detail = detail;
                } else {
                    self.items.push(ChatItem {
                        id,
                        kind: ItemKind::Tool { name, status: "running".into() },
                        text: String::new(),
                        detail,
                        expanded: false,
                    });
                }
            }
            Event::ToolFinished { id, status, output } => {
                if let Some(existing) = self.items.iter_mut().find(|m| m.id == id) {
                    if let ItemKind::Tool { status: st, .. } = &mut existing.kind {
                        *st = status;
                    }
                    if let Some(out) = output {
                        existing.text = out;
                    }
                } else {
                    self.items.push(ChatItem {
                        id,
                        kind: ItemKind::Tool { name: "tool".into(), status },
                        text: output.unwrap_or_default(),
                        detail: String::new(),
                        expanded: false,
                    });
                }
            }
            Event::PermissionRequested { id, tool, detail, .. } => {
                self.info.pending_permission = Some(PendingPermission { id, tool, detail });
                self.info.status = State::WaitingPermission;
            }
            Event::PermissionResolved { id, .. } => {
                if self.info.pending_permission.as_ref().is_some_and(|p| p.id == id) {
                    self.info.pending_permission = None;
                }
            }
            Event::Status { state, detail } => {
                self.info.status = state;
                self.info.turn_active = matches!(state, State::Working | State::WaitingPermission);
                if state == State::Error
                    && let Some(msg) = detail
                {
                    self.items.push(ChatItem {
                        id: format!("err-{seq}"),
                        kind: ItemKind::System,
                        text: msg,
                        detail: String::new(),
                        expanded: false,
                    });
                }
            }
            Event::TurnFinished { ok, error } => {
                self.info.turn_active = false;
                if !ok
                    && let Some(msg) = error
                {
                    self.items.push(ChatItem {
                        id: format!("turn-err-{seq}"),
                        kind: ItemKind::System,
                        text: format!("Turno falhou: {msg}"),
                        detail: String::new(),
                        expanded: false,
                    });
                }
            }
            Event::Raw { .. } => {}
        }
    }
}

pub struct WorkspaceGroup {
    pub cwd: String,
    pub name: String,
    pub session_ids: Vec<String>,
}

#[derive(Default)]
pub struct AppState {
    pub sessions: HashMap<String, SessionView>,
    pub order: Vec<String>,
    pub workspaces: Vec<WorkspaceGroup>,
    pub selected_session: Option<String>,
    pub daemon_version: Option<String>,
    pub banner_error: Option<String>,
}

impl AppState {
    pub fn upsert_session(&mut self, info: SessionInfo, saved_title: Option<String>) {
        let sid = info.session_id.clone();
        let cwd = info.cwd.clone();
        if let Some(existing) = self.sessions.get_mut(&sid) {
            existing.info = info;
        } else {
            self.sessions.insert(sid.clone(), SessionView::from_info(info, saved_title));
            self.order.push(sid.clone());
        }
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.cwd == cwd) {
            if !ws.session_ids.contains(&sid) {
                ws.session_ids.push(sid.clone());
            }
        } else {
            self.workspaces.push(WorkspaceGroup {
                name: workspace_name(&cwd),
                cwd,
                session_ids: vec![sid.clone()],
            });
        }
        if self.selected_session.is_none() {
            self.selected_session = Some(sid);
        }
    }

    pub fn rename_session(&mut self, session_id: &str, new_title: String) -> Option<String> {
        let trimmed = new_title.trim().to_string();
        if trimmed.is_empty() {
            return None;
        }
        let s = self.sessions.get_mut(session_id)?;
        s.title = trimmed;
        s.custom_title = true;
        Some(s.info.session_ref.clone())
    }

    pub fn remove_session(&mut self, session_id: &str) {
        self.sessions.remove(session_id);
        self.order.retain(|id| id != session_id);
        for ws in &mut self.workspaces {
            ws.session_ids.retain(|id| id != session_id);
        }
        self.workspaces.retain(|ws| !ws.session_ids.is_empty());
        if self.selected_session.as_deref() == Some(session_id) {
            self.selected_session = self.order.first().cloned();
        }
    }

    pub fn selected(&self) -> Option<&SessionView> {
        self.selected_session.as_deref().and_then(|id| self.sessions.get(id))
    }

    pub fn selected_mut(&mut self) -> Option<&mut SessionView> {
        let id = self.selected_session.clone()?;
        self.sessions.get_mut(&id)
    }

    /// Sessoes na pasta atual (para as abas do cabecalho estilo Herdr).
    pub fn sessions_in_active_space(&self) -> Vec<&SessionView> {
        let Some(active_cwd) = self.selected().map(|s| s.info.cwd.as_str()) else {
            return Vec::new();
        };
        self.order
            .iter()
            .filter_map(|id| self.sessions.get(id))
            .filter(|s| s.info.cwd == active_cwd)
            .collect()
    }

    pub fn search_hits(&self, query: &str) -> Vec<(&SessionView, String)> {
        let q = query.trim().to_lowercase();
        let mut out = Vec::new();
        for id in &self.order {
            let Some(s) = self.sessions.get(id) else { continue };
            if q.is_empty() || s.title.to_lowercase().contains(&q) || s.info.cli.to_lowercase().contains(&q) {
                out.push((s, s.title.clone()));
            } else if let Some(hit) = s.items.iter().find(|m| m.text.to_lowercase().contains(&q)) {
                let snippet: String = hit.text.chars().take(48).collect();
                out.push((s, format!("{} · {}", s.title, snippet)));
            }
        }
        out
    }
}

fn auto_title(text: &str) -> String {
    let first_line = text.lines().next().unwrap_or("").trim();
    let mut s: String = first_line.chars().take(38).collect();
    if first_line.chars().count() > 38 {
        s.push_str("...");
    }
    s
}

fn workspace_name(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(cwd)
        .to_string()
}

fn compact_json(v: &serde_json::Value) -> String {
    if v.is_null() {
        return String::new();
    }
    if let Some(cmd) = v.get("command").and_then(|x| x.as_str()) {
        return cmd.to_string();
    }
    if let Some(path) = v.get("file_path").or_else(|| v.get("path")).and_then(|x| x.as_str()) {
        return path.to_string();
    }
    let raw = v.to_string();
    if raw == "{}" { String::new() } else { raw }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_protocol::api::SessionState;

    fn sample_info(id: &str) -> SessionInfo {
        SessionInfo {
            session_id: id.into(),
            cli: "claude".into(),
            cwd: "C:/work/luna".into(),
            session_ref: "ref1".into(),
            state: SessionState::Active,
            status: State::Idle,
            last_seq: 0,
            turn_active: false,
            pending_permission: None,
        }
    }

    #[test]
    fn delta_acumula_e_final_substitui_por_id() {
        let mut s = SessionView::from_info(sample_info("s1"), None);
        s.apply_event(1, Event::MessageDelta { id: "m1".into(), role: Role::Assistant, text: "ola ".into() });
        s.apply_event(2, Event::MessageDelta { id: "m1".into(), role: Role::Assistant, text: "mundo".into() });
        assert_eq!(s.items[0].text, "ola mundo");
        s.apply_event(3, Event::MessageFinal { id: "m1".into(), role: Role::Assistant, text: "ola mundo!".into() });
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].text, "ola mundo!");
    }

    #[test]
    fn nome_automatico_e_renomear_funcionam() {
        let mut s = SessionView::from_info(sample_info("s1"), None);
        assert_eq!(s.title, "Nova conversa");
        s.push_user("Criar API de pagamentos".into());
        assert_eq!(s.title, "Criar API de pagamentos");

        let mut st = AppState::default();
        st.upsert_session(sample_info("s1"), None);
        st.rename_session("s1", "Pagamentos v2".into());
        assert_eq!(st.sessions["s1"].title, "Pagamentos v2");
    }

    #[test]
    fn permissao_bloqueia_e_resolve_por_id() {
        let mut s = SessionView::from_info(sample_info("s1"), None);
        s.apply_event(
            1,
            Event::PermissionRequested {
                id: "p1".into(),
                tool: "Bash".into(),
                detail: "ls".into(),
                options: vec!["approve".into()],
            },
        );
        assert_eq!(s.info.status, State::WaitingPermission);
        assert!(s.info.pending_permission.is_some());
        s.apply_event(2, Event::PermissionResolved { id: "p1".into(), decision: "approve".into() });
        assert!(s.info.pending_permission.is_none());
    }
}
