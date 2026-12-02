//! Estado puro da UI (sem GPUI), testavel em unidade.

use crate::{models::CliErrorInfo, prefs::Lang};
use luna_protocol::{
    api::{PendingPermission, PendingQuestion, SessionInfo, SessionState, WorkspaceInfo},
    Event, Role, State,
};
use std::collections::HashMap;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanBNotice {
    pub model_fallback: bool,
}

pub struct SessionView {
    pub info: SessionInfo,
    pub items: Vec<ChatItem>,
    pub previous_items: Vec<ChatItem>,
    pub previous_expanded: bool,
    pub plan_b_notice: Option<PlanBNotice>,
    pub resuming: bool,
    pub resume_error: Option<CliErrorInfo>,
    pub context_used: u64,
    pub context_limit: u64,
    pub queued_prompts: Vec<String>,
    pub send_now_pending: Option<String>,
}

impl SessionView {
    pub fn from_info(info: SessionInfo) -> Self {
        Self {
            info,
            items: Vec::new(),
            previous_items: Vec::new(),
            previous_expanded: false,
            plan_b_notice: None,
            resuming: false,
            resume_error: None,
            context_used: 0,
            context_limit: 200_000,
            queued_prompts: Vec::new(),
            send_now_pending: None,
        }
    }

    pub fn enqueue_prompt(&mut self, text: String) {
        self.queued_prompts.push(text);
    }

    pub fn remove_queued(&mut self, idx: usize) -> Option<String> {
        if idx < self.queued_prompts.len() {
            Some(self.queued_prompts.remove(idx))
        } else {
            None
        }
    }

    pub fn take_next_queued(&mut self) -> Option<String> {
        if let Some(p) = self.send_now_pending.take() {
            return Some(p);
        }
        if !self.queued_prompts.is_empty() {
            return Some(self.queued_prompts.remove(0));
        }
        None
    }

    pub fn title_or_default(&self, lang: Lang) -> String {
        match &self.info.title {
            Some(t) if !t.trim().is_empty() => t.clone(),
            _ => match lang {
                Lang::PtBr => "Nova conversa".into(),
                Lang::En => "New conversation".into(),
            },
        }
    }

    pub fn is_allow_all(&self) -> bool {
        self.info.permission_mode == "allow_all"
    }

    pub fn is_inactive(&self) -> bool {
        self.info.state == SessionState::Inactive
    }

    pub fn push_user(&mut self, text: String) {
        let id = format!("local-user-{}", self.items.len());
        if self.info.title.as_deref().is_none_or(|t| t.trim().is_empty()) {
            let auto = auto_title(&text);
            if !auto.is_empty() {
                self.info.title = Some(auto);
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

    pub fn apply_event(&mut self, seq: Option<u64>, ev: Event) {
        if let Some(s) = seq {
            self.info.last_seq = s.max(self.info.last_seq);
        }
        if let Event::ContextUsage { used, limit } = ev {
            self.context_used = used;
            if limit > 0 {
                self.context_limit = limit;
            }
            return;
        }
        let seq_tag = seq.unwrap_or(0);
        apply_event_to_items(&mut self.items, &mut self.info, seq_tag, ev);
    }

    pub fn apply_previous_event(&mut self, seq: Option<u64>, ev: Event) {
        let mut dummy_info = self.info.clone();
        apply_event_to_items(&mut self.previous_items, &mut dummy_info, seq.unwrap_or(0), ev);
    }
}

fn apply_event_to_items(items: &mut Vec<ChatItem>, info: &mut SessionInfo, seq_tag: u64, ev: Event) {
    match ev {
        Event::SessionStarted { session_ref, .. } => {
            info.session_ref = session_ref;
        }
        Event::SessionResumed { .. } => {
            info.state = SessionState::Active;
        }
        Event::MessageDelta { id, role, text } => {
            if role == Role::User {
                return;
            }
            let kind = match role {
                Role::Reasoning => ItemKind::Reasoning,
                Role::System => ItemKind::System,
                _ => ItemKind::Assistant,
            };
            if let Some(existing) = items.iter_mut().rev().find(|m| m.id == id && m.kind == kind) {
                existing.text.push_str(&text);
            } else {
                items.push(ChatItem { id, kind, text, detail: String::new(), expanded: false });
            }
        }
        Event::MessageFinal { id, role, text } => {
            if role == Role::User {
                if info.title.as_deref().is_none_or(|t| t.trim().is_empty()) {
                    let auto = auto_title(&text);
                    if !auto.is_empty() {
                        info.title = Some(auto);
                    }
                }
                if let Some(last) = items.last_mut()
                    && last.kind == ItemKind::User
                    && last.text == text
                    && last.id.starts_with("local-user-")
                {
                    last.id = id;
                } else if !items.iter().any(|m| m.id == id) {
                    items.push(ChatItem {
                        id,
                        kind: ItemKind::User,
                        text,
                        detail: String::new(),
                        expanded: false,
                    });
                }
                return;
            }
            let kind = match role {
                Role::Reasoning => ItemKind::Reasoning,
                Role::System => ItemKind::System,
                _ => ItemKind::Assistant,
            };
            if let Some(existing) = items.iter_mut().rev().find(|m| m.id == id && m.kind == kind) {
                existing.text = text;
            } else {
                items.push(ChatItem { id, kind, text, detail: String::new(), expanded: false });
            }
        }
        Event::ToolStarted { id, name, input } => {
            let detail = compact_json(&input);
            if let Some(existing) = items.iter_mut().rev().find(|m| m.id == id) {
                existing.detail = detail;
            } else {
                items.push(ChatItem {
                    id,
                    kind: ItemKind::Tool { name, status: "running".into() },
                    text: String::new(),
                    detail,
                    expanded: false,
                });
            }
        }
        Event::ToolFinished { id, status, output } => {
            if let Some(existing) = items.iter_mut().rev().find(|m| m.id == id) {
                if let ItemKind::Tool { status: st, .. } = &mut existing.kind {
                    *st = status;
                }
                if let Some(out) = output {
                    existing.text = out;
                }
            } else {
                items.push(ChatItem {
                    id,
                    kind: ItemKind::Tool { name: "tool".into(), status },
                    text: output.unwrap_or_default(),
                    detail: String::new(),
                    expanded: false,
                });
            }
        }
        Event::PermissionRequested { id, tool, detail, .. } => {
            info.pending_permission = Some(PendingPermission { id, tool, detail });
            info.status = Some(State::WaitingPermission);
            info.turn_active = true;
        }
        Event::PermissionResolved { id, .. } => {
            if info.pending_permission.as_ref().is_some_and(|p| p.id == id) {
                info.pending_permission = None;
            }
        }
        Event::Status { state, detail } => {
            info.status = Some(state);
            info.turn_active = matches!(state, State::Working | State::WaitingPermission);
            if state == State::Error
                && let Some(msg) = detail
            {
                items.push(ChatItem {
                    id: format!("err-{seq_tag}-{}", items.len()),
                    kind: ItemKind::System,
                    text: msg,
                    detail: String::new(),
                    expanded: false,
                });
            }
        }
        Event::TurnFinished { ok, error } => {
            info.turn_active = false;
            // Fim de turno encerra qualquer pergunta pendente (inclusive no replay de sessao reaberta).
            info.pending_question = None;
            if !ok
                && let Some(msg) = error
            {
                items.push(ChatItem {
                    id: format!("turn-err-{seq_tag}-{}", items.len()),
                    kind: ItemKind::System,
                    text: format!("Turno falhou: {msg}"),
                    detail: String::new(),
                    expanded: false,
                });
            }
        }
        Event::QuestionRequested { id, questions } => {
            info.pending_question = Some(PendingQuestion { id, questions });
        }
        Event::QuestionResolved { id, .. } => {
            if info.pending_question.as_ref().is_some_and(|q| q.id == id) {
                info.pending_question = None;
            }
        }
        Event::ContextUsage { .. } | Event::Raw { .. } => {}
    }
}

pub struct WorkspaceView {
    pub info: WorkspaceInfo,
    pub session_ids: Vec<String>,
}

#[derive(Default)]
pub struct AppState {
    pub workspaces: Vec<WorkspaceView>,
    pub active_workspace_id: Option<String>,
    pub sessions: HashMap<String, SessionView>,
    pub previous_owner: HashMap<String, String>,
    pub daemon_version: Option<String>,
    pub banner_error: Option<String>,
}

impl AppState {
    pub fn sync_snapshot(
        &mut self,
        mut workspaces: Vec<WorkspaceInfo>,
        active_workspace_id: Option<String>,
        mut sessions: Vec<SessionInfo>,
    ) {
        workspaces.sort_by_key(|w| w.position);
        sessions.sort_by_key(|s| s.position);

        let mut new_sessions = HashMap::new();
        for info in sessions {
            let sid = info.session_id.clone();
            if let Some(mut existing) = self.sessions.remove(&sid) {
                existing.info = info;
                new_sessions.insert(sid, existing);
            } else {
                new_sessions.insert(sid, SessionView::from_info(info));
            }
        }
        self.sessions = new_sessions;

        self.workspaces = workspaces
            .into_iter()
            .map(|w| {
                let wid = w.workspace_id.clone();
                let mut ids: Vec<String> = self
                    .sessions
                    .values()
                    .filter(|s| s.info.workspace_id == wid)
                    .map(|s| (s.info.position, s.info.session_id.clone()))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|(_, id)| id)
                    .collect();
                ids.sort_by_key(|id| self.sessions.get(id).map(|s| s.info.position).unwrap_or(u32::MAX));
                WorkspaceView { info: w, session_ids: ids }
            })
            .collect();

        self.active_workspace_id = active_workspace_id
            .filter(|id| self.workspaces.iter().any(|w| &w.info.workspace_id == id))
            .or_else(|| self.workspaces.first().map(|w| w.info.workspace_id.clone()));
    }

    pub fn upsert_workspace(&mut self, info: WorkspaceInfo) {
        let wid = info.workspace_id.clone();
        if let Some(existing) = self.workspaces.iter_mut().find(|w| w.info.workspace_id == wid) {
            existing.info = info;
        } else {
            self.workspaces.push(WorkspaceView { info, session_ids: Vec::new() });
            self.workspaces.sort_by_key(|w| w.info.position);
        }
        if self.active_workspace_id.is_none() {
            self.active_workspace_id = Some(wid);
        }
    }

    /// Anexa um workspace (aberto ou reaberto) com as sessões que o daemon devolveu para ele.
    pub fn anexa_workspace(&mut self, info: WorkspaceInfo, mut sessions: Vec<SessionInfo>) {
        sessions.sort_by_key(|s| s.position);
        self.upsert_workspace(info);
        for s in sessions {
            self.upsert_session(s);
        }
    }

    /// Modal "Nova sessão" só para pedido do usuário (seletor ou clique) em workspace sem sessões.
    pub fn deve_abrir_modal_nova_sessao(&self, workspace_id: &str, pedido_pelo_usuario: bool) -> bool {
        pedido_pelo_usuario
            && self
                .workspaces
                .iter()
                .find(|w| w.info.workspace_id == workspace_id)
                .is_some_and(|w| w.session_ids.is_empty())
    }

    pub fn upsert_session(&mut self, info: SessionInfo) {
        let sid = info.session_id.clone();
        let wid = info.workspace_id.clone();
        if let Some(existing) = self.sessions.get_mut(&sid) {
            existing.info = info;
        } else {
            self.sessions.insert(sid.clone(), SessionView::from_info(info));
        }
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.info.workspace_id == wid) {
            if !ws.session_ids.contains(&sid) {
                ws.session_ids.push(sid.clone());
            }
            if ws.info.active_session_id.is_none() {
                ws.info.active_session_id = Some(sid);
            }
        }
    }

    pub fn replace_with_plan_b(&mut self, old_session_id: &str, new_info: SessionInfo) {
        let new_sid = new_info.session_id.clone();
        let wid = new_info.workspace_id.clone();
        let mut new_view = SessionView::from_info(new_info.clone());

        if let Some(old) = self.sessions.remove(old_session_id) {
            let mut combined = old.previous_items;
            combined.extend(old.items);
            new_view.previous_items = combined;

            let model_mismatch = old.info.model.is_some() && old.info.model != new_info.model;
            let effort_mismatch = old.info.effort.is_some() && old.info.effort != new_info.effort;
            new_view.plan_b_notice = Some(PlanBNotice { model_fallback: model_mismatch || effort_mismatch });
        } else {
            new_view.plan_b_notice = Some(PlanBNotice { model_fallback: false });
        }

        if let Some(prev_id) = new_info.previous_session_id.clone() {
            self.previous_owner.insert(prev_id, new_sid.clone());
        }

        self.sessions.insert(new_sid.clone(), new_view);
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.info.workspace_id == wid) {
            if let Some(slot) = ws.session_ids.iter_mut().find(|id| id.as_str() == old_session_id) {
                *slot = new_sid.clone();
            } else if !ws.session_ids.contains(&new_sid) {
                ws.session_ids.push(new_sid.clone());
            }
            if ws.info.active_session_id.as_deref() == Some(old_session_id) || ws.info.active_session_id.is_none() {
                ws.info.active_session_id = Some(new_sid);
            }
        }
    }

    pub fn rename_session(&mut self, session_id: &str, new_title: String) -> Option<String> {
        let trimmed = new_title.trim().to_string();
        if trimmed.is_empty() {
            return None;
        }
        let s = self.sessions.get_mut(session_id)?;
        s.info.title = Some(trimmed.clone());
        Some(trimmed)
    }

    pub fn remove_session(&mut self, session_id: &str) {
        self.sessions.remove(session_id);
        for ws in &mut self.workspaces {
            ws.session_ids.retain(|id| id != session_id);
            if ws.info.active_session_id.as_deref() == Some(session_id) {
                ws.info.active_session_id = ws.session_ids.first().cloned();
            }
        }
    }

    pub fn remove_workspace(&mut self, workspace_id: &str) {
        if let Some(pos) = self.workspaces.iter().position(|w| w.info.workspace_id == workspace_id) {
            let removed = self.workspaces.remove(pos);
            for sid in removed.session_ids {
                self.sessions.remove(&sid);
            }
        }
        if self.active_workspace_id.as_deref() == Some(workspace_id) {
            self.active_workspace_id = self.workspaces.first().map(|w| w.info.workspace_id.clone());
        }
    }

    pub fn active_workspace(&self) -> Option<&WorkspaceView> {
        self.active_workspace_id
            .as_deref()
            .and_then(|id| self.workspaces.iter().find(|w| w.info.workspace_id == id))
    }

    pub fn selected_session_id(&self) -> Option<&str> {
        let ws = self.active_workspace()?;
        ws.info
            .active_session_id
            .as_deref()
            .filter(|id| self.sessions.contains_key(*id))
            .or_else(|| ws.session_ids.first().map(String::as_str))
    }

    pub fn selected(&self) -> Option<&SessionView> {
        self.selected_session_id().and_then(|id| self.sessions.get(id))
    }

    pub fn selected_mut(&mut self) -> Option<&mut SessionView> {
        let id = self.selected_session_id()?.to_string();
        self.sessions.get_mut(&id)
    }

    pub fn sessions_in_active_workspace(&self) -> Vec<&SessionView> {
        let Some(ws) = self.active_workspace() else {
            return Vec::new();
        };
        ws.session_ids
            .iter()
            .filter_map(|id| self.sessions.get(id))
            .collect()
    }

    pub fn workspace_urgent_state(&self, workspace_id: &str) -> Option<State> {
        let ws = self.workspaces.iter().find(|w| w.info.workspace_id == workspace_id)?;
        let mut best: Option<State> = None;
        for sid in &ws.session_ids {
            let Some(s) = self.sessions.get(sid) else { continue };
            if s.info.state != SessionState::Active {
                continue;
            }
            let st = s.info.status.unwrap_or(State::Idle);
            best = Some(match best {
                None => st,
                Some(cur) => {
                    if state_priority(st) > state_priority(cur) {
                        st
                    } else {
                        cur
                    }
                }
            });
        }
        best
    }

    pub fn workspace_has_pending_work(&self, workspace_id: &str) -> bool {
        let Some(ws) = self.workspaces.iter().find(|w| w.info.workspace_id == workspace_id) else {
            return false;
        };
        ws.session_ids.iter().any(|sid| {
            self.sessions
                .get(sid)
                .is_some_and(|s| s.info.turn_active || s.info.pending_permission.is_some() || s.info.pending_question.is_some())
        })
    }

    pub fn search_hits(&self, query: &str, lang: Lang) -> Vec<(&SessionView, String)> {
        let q = query.trim().to_lowercase();
        let mut out = Vec::new();
        for ws in &self.workspaces {
            for id in &ws.session_ids {
                let Some(s) = self.sessions.get(id) else { continue };
                let title = s.title_or_default(lang);
                if q.is_empty() || title.to_lowercase().contains(&q) || s.info.cli.to_lowercase().contains(&q) {
                    out.push((s, format!("{} · {}", ws.info.name, title)));
                } else if let Some(hit) = s.items.iter().find(|m| m.text.to_lowercase().contains(&q)) {
                    let snippet: String = hit.text.chars().take(48).collect();
                    out.push((s, format!("{title} · {snippet}")));
                }
            }
        }
        out
    }
}

/// Pedido de abertura de pasta feito pelo usuário: um seletor e um `workspace.open` por vez.
#[derive(Default)]
pub struct AberturaPasta {
    seletor_aberto: bool,
    aguardando: bool,
}

impl AberturaPasta {
    /// Abre o seletor. `false` se já há seletor aberto ou abertura pendente.
    pub fn abrir_seletor(&mut self) -> bool {
        if self.seletor_aberto || self.aguardando {
            return false;
        }
        self.seletor_aberto = true;
        true
    }

    /// O seletor fechou. `escolhida`: o usuário escolheu uma pasta (segue para `workspace.open`).
    pub fn seletor_fechou(&mut self, escolhida: bool) {
        self.seletor_aberto = false;
        self.aguardando = escolhida;
    }

    /// `workspace.open` concluiu. `true` se havia pedido do usuário pendente (consome o pedido).
    pub fn concluir(&mut self) -> bool {
        std::mem::take(&mut self.aguardando)
    }

    /// `workspace.open` falhou: libera o próximo pedido.
    pub fn falhou(&mut self) {
        self.aguardando = false;
    }
}

fn state_priority(s: State) -> u8 {
    match s {
        State::WaitingPermission => 4,
        State::Error => 3,
        State::Working => 2,
        State::Idle => 1,
    }
}

fn auto_title(text: &str) -> String {
    let single: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut s: String = single.chars().take(60).collect();
    if single.chars().count() > 60 {
        s.push_str("...");
    }
    s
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
    use luna_protocol::{api::WorkspaceState, Question, QuestionOption, QuestionOutcome};

    fn sample_ws(id: &str, path: &str, active_sid: Option<&str>) -> WorkspaceInfo {
        WorkspaceInfo {
            workspace_id: id.into(),
            path: path.into(),
            name: "luna".into(),
            state: WorkspaceState::Open,
            position: 0,
            active: true,
            active_session_id: active_sid.map(String::from),
        }
    }

    fn sample_info(id: &str) -> SessionInfo {
        SessionInfo {
            session_id: id.into(),
            workspace_id: "w1".into(),
            cli: "claude".into(),
            cwd: "C:/work/luna".into(),
            session_ref: "ref1".into(),
            state: SessionState::Active,
            status: Some(State::Idle),
            position: 0,
            title: None,
            model: Some("sonnet".into()),
            effort: None,
            permission_mode: "allow_all".into(),
            previous_session_id: None,
            last_seq: 0,
            turn_active: false,
            pending_permission: None,
            pending_question: None,
        }
    }

    #[test]
    fn delta_acumula_e_final_substitui_por_id() {
        let mut s = SessionView::from_info(sample_info("s1"));
        s.apply_event(None, Event::MessageDelta { id: "m1".into(), role: Role::Assistant, text: "ola ".into() });
        s.apply_event(None, Event::MessageDelta { id: "m1".into(), role: Role::Assistant, text: "mundo".into() });
        assert_eq!(s.items[0].text, "ola mundo");
        s.apply_event(Some(3), Event::MessageFinal { id: "m1".into(), role: Role::Assistant, text: "ola mundo!".into() });
        assert_eq!(s.items.len(), 1);
        assert_eq!(s.items[0].text, "ola mundo!");
        assert_eq!(s.info.last_seq, 3);
    }

    #[test]
    fn nome_automatico_e_renomear_funcionam() {
        let mut s = SessionView::from_info(sample_info("s1"));
        assert_eq!(s.title_or_default(Lang::PtBr), "Nova conversa");
        s.push_user("Criar API de pagamentos".into());
        assert_eq!(s.title_or_default(Lang::PtBr), "Criar API de pagamentos");

        let mut st = AppState::default();
        st.sync_snapshot(vec![sample_ws("w1", "C:/work/luna", Some("s1"))], Some("w1".into()), vec![sample_info("s1")]);
        st.rename_session("s1", "Pagamentos v2".into());
        assert_eq!(st.sessions["s1"].title_or_default(Lang::PtBr), "Pagamentos v2");
    }

    #[test]
    fn prioridade_de_estado_do_workspace_segue_p1() {
        let mut s1 = sample_info("s1");
        s1.status = Some(State::Idle);
        let mut s2 = sample_info("s2");
        s2.position = 1;
        s2.status = Some(State::Working);
        let mut s3 = sample_info("s3");
        s3.position = 2;
        s3.status = Some(State::WaitingPermission);

        let mut st = AppState::default();
        st.sync_snapshot(
            vec![sample_ws("w1", "C:/work/luna", Some("s1"))],
            Some("w1".into()),
            vec![s1, s2, s3],
        );
        assert_eq!(st.workspace_urgent_state("w1"), Some(State::WaitingPermission));
    }

    #[test]
    fn plano_b_herda_historico_anterior_e_detecta_fallback_de_modelo() {
        let mut st = AppState::default();
        st.sync_snapshot(vec![sample_ws("w1", "C:/work/luna", Some("s1"))], Some("w1".into()), vec![sample_info("s1")]);
        st.sessions.get_mut("s1").unwrap().push_user("oi".into());

        let mut s2 = sample_info("s2");
        s2.model = Some("haiku".into());
        s2.previous_session_id = Some("s1".into());
        st.replace_with_plan_b("s1", s2);

        let cur = st.sessions.get("s2").unwrap();
        assert_eq!(cur.previous_items.len(), 1);
        assert_eq!(cur.plan_b_notice, Some(PlanBNotice { model_fallback: true }));
    }

    #[test]
    fn fila_de_mensagens_respeita_ordem_e_prioridade_de_enviar_agora() {
        let mut sv = SessionView::from_info(sample_info("s1"));
        sv.enqueue_prompt("primeiro".into());
        sv.enqueue_prompt("segundo".into());
        sv.send_now_pending = sv.remove_queued(1);
        assert_eq!(sv.take_next_queued().as_deref(), Some("segundo"));
        assert_eq!(sv.take_next_queued().as_deref(), Some("primeiro"));
        assert_eq!(sv.take_next_queued(), None);
    }

    fn pergunta(texto: &str) -> Question {
        Question {
            header: String::new(),
            question: texto.into(),
            options: vec![QuestionOption { label: "A".into(), description: String::new() }],
            multi_select: false,
        }
    }

    #[test]
    fn question_requested_define_pending_question_e_resolved_so_limpa_o_mesmo_id() {
        let mut s = SessionView::from_info(sample_info("s1"));
        s.apply_event(Some(1), Event::QuestionRequested { id: "q1".into(), questions: vec![pergunta("Qual?")] });
        let pq = s.info.pending_question.as_ref().expect("pergunta pendente");
        assert_eq!(pq.id, "q1");
        assert_eq!(pq.questions[0].question, "Qual?");

        s.apply_event(Some(2), Event::QuestionResolved { id: "outra".into(), outcome: QuestionOutcome::Answered });
        assert!(s.info.pending_question.is_some());

        s.apply_event(Some(3), Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Dismissed });
        assert!(s.info.pending_question.is_none());
    }

    /// Replay de sessao reaberta: pergunta sem `question_resolved` seguida de fim de turno nao fica pendente.
    #[test]
    fn fim_de_turno_limpa_pergunta_pendente_no_replay() {
        let mut s = SessionView::from_info(sample_info("s1"));
        s.apply_event(Some(1), Event::QuestionRequested { id: "q1".into(), questions: vec![pergunta("Qual?")] });
        s.apply_event(Some(2), Event::TurnFinished { ok: false, error: Some("cancelado".into()) });
        assert!(s.info.pending_question.is_none());
        assert!(!s.info.turn_active);
    }

    #[test]
    fn pergunta_pendente_conta_como_trabalho_no_workspace() {
        let mut st = AppState::default();
        st.sync_snapshot(vec![sample_ws("w1", "C:/work/luna", Some("s1"))], Some("w1".into()), vec![sample_info("s1")]);
        assert!(!st.workspace_has_pending_work("w1"));

        st.sessions
            .get_mut("s1")
            .unwrap()
            .apply_event(None, Event::QuestionRequested { id: "q1".into(), questions: vec![pergunta("Qual?")] });
        assert!(st.workspace_has_pending_work("w1"));
    }

    #[test]
    fn pasta_reaberta_com_sessoes_nao_abre_modal() {
        let mut st = AppState::default();
        st.anexa_workspace(sample_ws("w1", "C:/work/luna", None), vec![sample_info("s1"), sample_info("s2")]);
        assert_eq!(st.workspaces[0].session_ids.len(), 2);
        assert!(!st.deve_abrir_modal_nova_sessao("w1", true));
    }

    #[test]
    fn pasta_reaberta_sem_sessoes_abre_modal_so_se_pedida() {
        let mut st = AppState::default();
        st.anexa_workspace(sample_ws("w1", "C:/work/luna", None), vec![]);
        assert!(st.deve_abrir_modal_nova_sessao("w1", true));
        assert!(!st.deve_abrir_modal_nova_sessao("w1", false));
    }

    #[test]
    fn clique_em_projeto_com_sessoes_do_startup_nao_abre_modal() {
        let mut st = AppState::default();
        st.sync_snapshot(vec![sample_ws("w1", "C:/work/luna", None)], Some("w1".into()), vec![sample_info("s1")]);
        assert!(!st.deve_abrir_modal_nova_sessao("w1", true));
    }

    #[test]
    fn restauracao_no_startup_nao_abre_modal() {
        let mut st = AppState::default();
        st.sync_snapshot(vec![sample_ws("w1", "C:/work/luna", None)], Some("w1".into()), vec![]);
        assert!(!st.deve_abrir_modal_nova_sessao("w1", false));
    }

    #[test]
    fn um_seletor_por_vez_e_cancelar_nao_pede_abertura() {
        let mut a = AberturaPasta::default();
        assert!(a.abrir_seletor());
        assert!(!a.abrir_seletor(), "segundo clique não abre outro seletor");
        a.seletor_fechou(false);
        assert!(!a.concluir(), "cancelar não gera abertura");
        assert!(a.abrir_seletor(), "depois de cancelar, o seletor volta a abrir");
    }

    #[test]
    fn pasta_escolhida_bloqueia_novo_seletor_ate_a_abertura_concluir() {
        let mut a = AberturaPasta::default();
        assert!(a.abrir_seletor());
        a.seletor_fechou(true);
        assert!(!a.abrir_seletor(), "dois pedidos não correm juntos");
        assert!(a.concluir(), "a abertura veio de pedido do usuário");
        assert!(!a.concluir(), "o pedido é consumido uma vez");
        assert!(a.abrir_seletor());
    }

    #[test]
    fn falha_na_abertura_libera_e_nao_deixa_pedido_ligado() {
        let mut a = AberturaPasta::default();
        assert!(a.abrir_seletor());
        a.seletor_fechou(true);
        a.falhou();
        assert!(a.abrir_seletor());
        a.seletor_fechou(false);
        assert!(!a.concluir(), "falha não deixa a próxima abertura pedir modal");
    }

    #[test]
    fn erro_de_turno_mais_envio_da_fila_acrescenta_so_as_linhas_novas() {
        use crate::chat_scroll::plano_de_insercao;
        let mut s = SessionView::from_info(sample_info("s1"));
        s.push_user("primeiro".into());
        s.enqueue_prompt("segundo".into());
        let linhas_na_lista = s.items.len();
        s.apply_event(Some(3), Event::TurnFinished { ok: false, error: Some("falhou".into()) });
        let proximo = s.take_next_queued().expect("fila tem uma mensagem");
        s.push_user(proximo);
        let faixa = plano_de_insercao(linhas_na_lista, s.items.len()).expect("ha itens novos");
        assert_eq!(faixa, linhas_na_lista..linhas_na_lista + 2);
        let ids: std::collections::HashSet<_> = s.items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(ids.len(), s.items.len(), "ids de linha duplicados");
    }
}
