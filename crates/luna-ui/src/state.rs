//! Estado puro da UI (sem GPUI), testavel em unidade.

use crate::{models::CliErrorInfo, prefs::Lang};
use luna_protocol::{
    api::{PendingPermission, PendingQuestion, SessionInfo, SessionState, WorkspaceInfo},
    CommandInfo, Event, Role, State,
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
    /// Último `commands_available` da sessão (lista completa), usado pelo menu «/» (P9).
    pub commands: Vec<CommandInfo>,
    /// Já chegou pelo menos um `commands_available` nesta sessão (distingue "Carregando" de "Vazio").
    pub commands_recebidos: bool,
    /// Fila FIFO de `AskUserQuestion` paralelas para não perder perguntas simultâneas.
    pub pending_questions: std::collections::VecDeque<PendingQuestion>,
}

impl SessionView {
    pub fn from_info(info: SessionInfo) -> Self {
        let mut pending_questions = std::collections::VecDeque::new();
        if let Some(pq) = &info.pending_question {
            pending_questions.push_back(pq.clone());
        }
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
            commands: Vec::new(),
            commands_recebidos: false,
            pending_questions,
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
        self.title_or_default_ref(lang).to_string()
    }

    /// Mesmo texto de `title_or_default`, sem copiar (usado a cada frame pela busca).
    pub fn title_or_default_ref(&self, lang: Lang) -> &str {
        match &self.info.title {
            Some(t) if !t.trim().is_empty() => t,
            _ => match lang {
                Lang::PtBr => "Nova conversa",
                Lang::En => "New conversation",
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
        if let Event::CommandsAvailable { commands } = ev {
            self.commands = commands;
            self.commands_recebidos = true;
            return;
        }
        if let Event::QuestionRequested { id, questions } = &ev {
            if !self.pending_questions.iter().any(|q| q.id == *id) {
                self.pending_questions.push_back(PendingQuestion {
                    id: id.clone(),
                    questions: questions.clone(),
                });
            }
            self.info.pending_question = self.pending_questions.front().cloned();
            let seq_tag = seq.unwrap_or(0);
            apply_event_to_items(&mut self.items, &mut self.info, seq_tag, ev);
            return;
        }
        if let Event::QuestionResolved { id, .. } = &ev {
            self.pending_questions.retain(|q| q.id != *id);
            self.info.pending_question = self.pending_questions.front().cloned();
            let seq_tag = seq.unwrap_or(0);
            apply_event_to_items(&mut self.items, &mut self.info, seq_tag, ev);
            return;
        }
        if matches!(ev, Event::TurnFinished { .. })
            || matches!(ev, Event::Status { state: State::Error, .. })
        {
            self.pending_questions.clear();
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
                {
                    if last.id.starts_with("local-user-") {
                        last.id = id;
                    }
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
            if info.pending_question.is_none() {
                info.pending_question = Some(PendingQuestion { id, questions });
            }
        }
        Event::QuestionResolved { id, .. } => {
            if info.pending_question.as_ref().is_some_and(|q| q.id == id) {
                info.pending_question = None;
            }
        }
        Event::ContextUsage { .. } | Event::CommandsAvailable { .. } | Event::Raw { .. } => {}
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

    pub fn clear_session(&mut self, session_id: &str, session_ref: &str) {
        if let Some(s) = self.sessions.get_mut(session_id) {
            s.info.session_ref = session_ref.to_string();
            s.info.turn_active = false;
            s.info.status = Some(State::Idle);
            s.info.pending_permission = None;
            s.info.pending_question = None;
            s.info.last_seq = 0;
            s.items.clear();
            s.previous_items.clear();
            s.plan_b_notice = None;
            s.context_used = 0;
            s.queued_prompts.clear();
            s.send_now_pending = None;
            s.pending_questions.clear();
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

    /// Sessões que casam com `query` (título, CLI ou texto de item), na ordem dos workspaces.
    /// Para em `limit` resultados: a busca não percorre o restante depois disso.
    pub fn search_hits(&self, query: &str, lang: Lang, limit: usize) -> Vec<(&SessionView, String)> {
        let q = query.trim().to_lowercase();
        self.workspaces
            .iter()
            .flat_map(|ws| ws.session_ids.iter().map(move |id| (ws, id)))
            .filter_map(|(ws, id)| {
                let s = self.sessions.get(id)?;
                let title = s.title_or_default_ref(lang);
                if contains_ci(title, &q) || contains_ci(&s.info.cli, &q) {
                    return Some((s, format!("{} · {}", ws.info.name, title)));
                }
                let hit = s.items.iter().find(|m| contains_ci(&m.text, &q))?;
                let snippet: String = hit.text.chars().take(48).collect();
                Some((s, format!("{title} · {snippet}")))
            })
            .take(limit)
            .collect()
    }
}

/// Quantidade de resultados que o Ctrl+K mostra.
pub const LIMITE_BUSCA: usize = 12;

/// Resultado da busca já reduzido a dados próprios (não guarda referência aos itens).
#[derive(Clone, Debug, PartialEq)]
pub struct HitBusca {
    pub session_id: String,
    pub workspace_id: String,
    pub cli: String,
    pub label: String,
}

/// Resultado da busca guardado entre frames. Recalcula quando a consulta ou o idioma mudam,
/// quando alguma sessão do resultado sumiu, ou após `invalida` (o chamador a chama em todo `BridgeMsg`).
#[derive(Default)]
pub struct CacheBusca {
    entrada: Option<(String, Lang, Vec<HitBusca>)>,
}

impl CacheBusca {
    pub fn invalida(&mut self) {
        self.entrada = None;
    }

    pub fn hits(&mut self, st: &AppState, query: &str, lang: Lang) -> &[HitBusca] {
        let valida = self.entrada.as_ref().is_some_and(|(q, l, hits)| {
            q == query && *l == lang && hits.iter().all(|h| st.sessions.contains_key(&h.session_id))
        });
        if !valida {
            let hits = st
                .search_hits(query, lang, LIMITE_BUSCA)
                .into_iter()
                .map(|(s, label)| HitBusca {
                    session_id: s.info.session_id.clone(),
                    workspace_id: s.info.workspace_id.clone(),
                    cli: s.info.cli.clone(),
                    label,
                })
                .collect();
            self.entrada = Some((query.to_string(), lang, hits));
        }
        match &self.entrada {
            Some((_, _, hits)) => hits.as_slice(),
            None => &[],
        }
    }
}

/// Equivale a `haystack.to_lowercase().contains(needle)` sem alocar a versao minuscula do texto.
/// `str::to_lowercase` converte char a char, exceto o `Σ` final de palavra: com `Σ` cai no caminho exato.
fn contains_ci(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    let agulha = needle.as_bytes();
    if haystack.is_ascii() {
        // Minusculas ASCII mantem o byte; a agulha e comparada como esta (sem assumir caixa).
        return haystack.as_bytes().windows(agulha.len()).any(|w| {
            w.iter().zip(agulha).all(|(h, n)| h.to_ascii_lowercase() == *n)
        });
    }
    if haystack.contains('Σ') {
        return haystack.to_lowercase().contains(needle);
    }
    let minusculas = haystack.chars().flat_map(char::to_lowercase);
    let mut inicios = minusculas.clone();
    loop {
        let mut h = inicios.clone();
        if needle.chars().all(|c| h.next() == Some(c)) {
            return true;
        }
        if inicios.next().is_none() {
            return false;
        }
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
            history_enabled: true,
        }
    }

    fn sample_info(id: &str) -> SessionInfo {
        SessionInfo {
            session_id: id.into(),
            workspace_id: "w1".into(),
            cli: "claude".into(),
            cwd: "C:/work/luna".into(),
            worktree_path: None,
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

    #[test]
    fn contains_ci_casos_basicos() {
        assert!(contains_ci("Olá Mundo", "mundo"));
        assert!(contains_ci("ABC", "abc"));
        assert!(contains_ci("ABC", "bc"));
        assert!(!contains_ci("ABC", "BC"), "agulha e comparada como veio (o chamador minusculiza)");
        assert!(!contains_ci("abc", "abd"));
        assert!(!contains_ci("ab", "abc"), "needle maior que haystack");
        assert!(contains_ci("qualquer", ""), "needle vazio sempre casa");
        assert!(contains_ci("", ""));
        assert!(!contains_ci("", "a"));
    }

    #[test]
    fn contains_ci_acentos_pt_br() {
        assert!(contains_ci("Ação de graças", "ação"));
        assert!(contains_ci("AÇÃO", "ação"));
        assert!(contains_ci("ação", "ação"));
        assert!(!contains_ci("acao", "ação"), "acento nao e letra simples");
    }

    #[test]
    fn contains_ci_igual_a_to_lowercase_contains() {
        // Alfabeto com caixa alta/baixa, acentos, Σ (final de palavra), İ (vira 2 chars), ß e combinante.
        let alfabeto = ['a', 'A', 'ç', 'Ç', 'İ', 'ß', 'Σ', 'σ', 'ς', ' ', '\u{307}'];
        let mut todas = vec![String::new()];
        let mut nivel = vec![String::new()];
        for _ in 0..3 {
            nivel = nivel.iter().flat_map(|s| alfabeto.iter().map(move |c| format!("{s}{c}"))).collect();
            todas.extend(nivel.iter().cloned());
        }
        let agulhas: Vec<String> = todas.iter().filter(|s| s.chars().count() <= 2).cloned().collect();
        for h in &todas {
            for n in &agulhas {
                let esperado = h.to_lowercase().contains(n.as_str());
                assert_eq!(contains_ci(h, n), esperado, "haystack={h:?} needle={n:?}");
            }
        }
    }

    fn estado_com_sessoes(n: u32) -> AppState {
        let infos = (0..n)
            .map(|i| {
                let mut s = sample_info(&format!("s{i}"));
                s.position = i;
                s
            })
            .collect();
        let mut st = AppState::default();
        st.sync_snapshot(vec![sample_ws("w1", "C:/work/luna", None)], Some("w1".into()), infos);
        st
    }

    #[test]
    fn search_hits_respeita_limite_ordem_e_snippet_de_48_chars() {
        let mut st = estado_com_sessoes(5);
        for i in 0..5 {
            let sid = format!("s{i}");
            st.rename_session(&sid, format!("Sessao {i}"));
            st.sessions.get_mut(&sid).expect("sessao existe").push_user(format!("{} palavra", "a".repeat(60)));
        }

        let hits = st.search_hits(" PALAVRA ", Lang::PtBr, 3);
        let ids: Vec<&str> = hits.iter().map(|(s, _)| s.info.session_id.as_str()).collect();
        assert_eq!(ids, ["s0", "s1", "s2"], "limite corta na ordem do workspace");
        assert_eq!(hits[0].1, format!("Sessao 0 · {}", "a".repeat(48)), "snippet tem 48 chars");
        assert_eq!(st.search_hits(" PALAVRA ", Lang::PtBr, 99).len(), 5);
        assert_eq!(st.search_hits("", Lang::PtBr, 2).len(), 2, "consulta vazia lista ate o limite");
    }

    #[test]
    fn search_hits_casa_titulo_com_nome_do_workspace() {
        let mut st = estado_com_sessoes(2);
        st.rename_session("s1", "Sessao 1".into());
        let hits = st.search_hits("sessao 1", Lang::PtBr, 12);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1, "luna · Sessao 1");
    }

    #[test]
    fn cache_busca_refaz_so_quando_consulta_sessao_ou_invalidacao_mudam() {
        let mut st = estado_com_sessoes(2);
        st.rename_session("s0", "Pagamentos".into());
        st.rename_session("s1", "Pagamentos v2".into());
        let mut cache = CacheBusca::default();
        assert_eq!(cache.hits(&st, "pagamentos", Lang::PtBr).len(), 2);

        st.remove_session("s1");
        let hits = cache.hits(&st, "pagamentos", Lang::PtBr);
        assert_eq!(hits.len(), 1, "sessao removida sai do cache sem invalidacao");
        assert_eq!(hits[0].session_id, "s0");

        assert_eq!(cache.hits(&st, "nada", Lang::PtBr).len(), 0, "outra consulta recalcula");

        st.sync_snapshot(
            vec![sample_ws("w1", "C:/work/luna", None)],
            Some("w1".into()),
            vec![sample_info("s0"), sample_info("s3")],
        );
        // `sync_snapshot` troca o `info` das sessões existentes: o título volta a ser preenchido aqui.
        st.rename_session("s0", "Pagamentos".into());
        st.rename_session("s3", "Pagamentos v3".into());
        cache.invalida();
        assert_eq!(cache.hits(&st, "pagamentos", Lang::PtBr).len(), 2, "invalidacao explicita refaz");
    }

    #[test]
    fn cache_busca_considera_idioma_do_titulo_padrao() {
        let st = estado_com_sessoes(1);
        let mut cache = CacheBusca::default();
        assert_eq!(cache.hits(&st, "nova", Lang::PtBr).len(), 1);
        assert_eq!(cache.hits(&st, "nova", Lang::En).len(), 0);
    }

    /// `commands_available` guarda a ultima lista (substitui a anterior) e nao vai ao chat.
    #[test]
    fn ultima_lista_de_comandos_substitui_a_anterior_e_nao_vai_ao_chat() {
        use luna_protocol::CommandSource;
        let cmd = |n: &str| CommandInfo { name: n.into(), description: String::new(), hint: None, source: CommandSource::Cli };
        let mut s = SessionView::from_info(sample_info("s1"));
        assert!(s.commands.is_empty());
        s.apply_event(Some(1), Event::CommandsAvailable { commands: vec![cmd("a"), cmd("b")] });
        s.apply_event(Some(2), Event::CommandsAvailable { commands: vec![cmd("c")] });
        assert_eq!(s.commands, vec![cmd("c")]);
        assert!(s.items.is_empty());
    }

    /// Lista vazia ainda é uma lista: o menu «/» mostra "Nenhum comando", não "Carregando".
    #[test]
    fn lista_vazia_conta_como_recebida() {
        let mut s = SessionView::from_info(sample_info("s1"));
        assert!(!s.commands_recebidos);
        s.apply_event(Some(1), Event::CommandsAvailable { commands: vec![] });
        assert!(s.commands_recebidos);
        assert!(s.commands.is_empty());
    }
}
