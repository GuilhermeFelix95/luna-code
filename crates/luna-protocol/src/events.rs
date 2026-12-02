//! Eventos que o daemon publica para a GUI e para o `run`.
//! O formato serializado (JSON) e parte do contrato: mudar nomes ou campos exige subir `PROTOCOL_VERSION`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
    Reasoning,
    System,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Working,
    WaitingPermission,
    Idle,
    Error,
}

/// Pergunta do `AskUserQuestion` do Claude Code. Um pedido pode ter várias, na ordem.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Question {
    #[serde(default)]
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

/// Desfecho de um pedido de pergunta. `cancelled`: a CLI cancelou o pedido antes da resposta.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QuestionOutcome {
    Answered,
    Dismissed,
    Cancelled,
}

/// De onde a CLI diz que o comando vem. `Unknown`: a CLI não informa.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CommandSource {
    /// Embutido ou empacotado na CLI.
    Cli,
    /// Do usuário, fora do projeto.
    Global,
    /// Da pasta do projeto.
    Project,
    Unknown,
}

/// Comando (ou skill) que a sessão aceita. A GUI o invoca sempre como texto `/name args`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommandInfo {
    /// Sem a barra.
    pub name: String,
    /// Sem o sufixo de origem que a CLI acrescenta.
    #[serde(default)]
    pub description: String,
    /// Dica de argumentos; `None` quando ausente ou vazia.
    #[serde(default)]
    pub hint: Option<String>,
    pub source: CommandSource,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    SessionStarted { cli: String, session_ref: String, cwd: String },
    SessionResumed { session_ref: String, cwd: String },
    MessageDelta { id: String, role: Role, text: String },
    MessageFinal { id: String, role: Role, text: String },
    ToolStarted { id: String, name: String, input: Value },
    ToolFinished { id: String, status: String, output: Option<String> },
    PermissionRequested { id: String, tool: String, detail: String, options: Vec<String> },
    PermissionResolved { id: String, decision: String },
    QuestionRequested { id: String, questions: Vec<Question> },
    QuestionResolved { id: String, outcome: QuestionOutcome },
    Status { state: State, detail: Option<String> },
    TurnFinished { ok: bool, error: Option<String> },
    ContextUsage { used: u64, limit: u64 },
    /// Lista completa de comandos da sessão; cada evento substitui o anterior.
    CommandsAvailable { commands: Vec<CommandInfo> },
    /// Payload original da CLI: so para depuracao e fixtures. A GUI ignora.
    Raw { cli: String, payload: Value },
}

impl Event {
    /// Verdadeiro para eventos persistidos no SQLite (com `seq`).
    /// `MessageDelta` e `Raw` sao volateis (`seq: null`) e ficam apenas em memoria.
    pub fn is_persisted(&self) -> bool {
        !matches!(self, Self::MessageDelta { .. } | Self::Raw { .. })
    }
}

/// Decisao do usuario sobre um pedido de permissao. No fio: `approve`, `approve_session`, `deny`, `cancel`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Decision {
    #[serde(rename = "approve")]
    Approve,
    #[serde(rename = "approve_session")]
    ApproveForSession,
    #[serde(rename = "deny")]
    Deny,
    /// Nega e interrompe o turno.
    #[serde(rename = "cancel")]
    Cancel,
}

impl Decision {
    /// Nome usado no protocolo (`permission.respond`).
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Approve => "approve",
            Decision::ApproveForSession => "approve_session",
            Decision::Deny => "deny",
            Decision::Cancel => "cancel",
        }
    }

    /// Inverso de [`Decision::as_str`].
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "approve" => Decision::Approve,
            "approve_session" => Decision::ApproveForSession,
            "deny" => Decision::Deny,
            "cancel" => Decision::Cancel,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Fixa o formato no fio: a GUI e o daemon dependem destes nomes.
    #[test]
    fn formato_serializado_do_contrato() {
        let e = Event::MessageDelta { id: "a1".into(), role: Role::Assistant, text: "oi".into() };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "type": "message_delta", "id": "a1", "role": "assistant", "text": "oi" }));

        let e = Event::Status { state: State::WaitingPermission, detail: None };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "type": "status", "state": "waiting_permission", "detail": null }));

        let e = Event::PermissionRequested { id: "0".into(), tool: "edit".into(), detail: "a.txt".into(), options: vec!["approve".into(), "deny".into()] };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({ "type": "permission_requested", "id": "0", "tool": "edit", "detail": "a.txt", "options": ["approve", "deny"] })
        );

        let e = Event::TurnFinished { ok: false, error: Some("x".into()) };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "type": "turn_finished", "ok": false, "error": "x" }));
    }

    /// O que o daemon serializa, a UI precisa conseguir ler de volta, para todos os eventos.
    #[test]
    fn todo_evento_faz_ida_e_volta_pelo_json() {
        let eventos = vec![
            Event::SessionStarted { cli: "opencode".into(), session_ref: "ses_1".into(), cwd: "C:\\p".into() },
            Event::SessionResumed { session_ref: "ses_1".into(), cwd: "C:\\p".into() },
            Event::MessageDelta { id: "a1".into(), role: Role::Assistant, text: "oi".into() },
            Event::MessageFinal { id: "t1".into(), role: Role::Reasoning, text: "hm".into() },
            Event::ToolStarted { id: "c1".into(), name: "edit".into(), input: json!({ "p": 1 }) },
            Event::ToolFinished { id: "c1".into(), status: "completed".into(), output: Some("ok".into()) },
            Event::ToolFinished { id: "c2".into(), status: "failed".into(), output: None },
            Event::PermissionRequested { id: "0".into(), tool: "edit".into(), detail: "a".into(), options: vec!["approve".into()] },
            Event::PermissionResolved { id: "0".into(), decision: "deny".into() },
            Event::Status { state: State::WaitingPermission, detail: None },
            Event::Status { state: State::Error, detail: Some("caiu".into()) },
            Event::TurnFinished { ok: true, error: None },
            Event::QuestionRequested {
                id: "q1".into(),
                questions: vec![Question {
                    header: String::new(),
                    question: "Qual?".into(),
                    options: vec![QuestionOption { label: "A".into(), description: String::new() }],
                    multi_select: true,
                }],
            },
            Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Dismissed },
            Event::Raw { cli: "x".into(), payload: json!({ "a": [1, 2] }) },
            Event::CommandsAvailable {
                commands: vec![CommandInfo { name: "review".into(), description: "d".into(), hint: None, source: CommandSource::Global }],
            },
        ];
        for e in eventos {
            let volta: Event = serde_json::from_value(serde_json::to_value(&e).unwrap()).unwrap();
            assert_eq!(volta, e);
        }
    }

    #[test]
    fn evento_desconhecido_ou_malformado_e_erro_e_nao_panico() {
        assert!(serde_json::from_value::<Event>(json!({ "type": "evento_novo" })).is_err());
        assert!(serde_json::from_value::<Event>(json!({ "type": "status" })).is_err());
        assert!(serde_json::from_value::<Event>(json!(42)).is_err());
    }

    #[test]
    fn decisao_ida_e_volta() {
        for d in [Decision::Approve, Decision::ApproveForSession, Decision::Deny, Decision::Cancel] {
            assert_eq!(Decision::parse(d.as_str()), Some(d));
            // O nome no fio (serde) e o de `as_str` precisam ser o mesmo.
            assert_eq!(serde_json::to_value(d).unwrap(), json!(d.as_str()));
            assert_eq!(serde_json::from_value::<Decision>(json!(d.as_str())).unwrap(), d);
        }
        assert_eq!(Decision::parse("talvez"), None);
        assert_eq!(Decision::parse(""), None);
    }

    #[test]
    fn apenas_eventos_finais_sao_persistidos() {
        assert!(Event::SessionStarted { cli: "x".into(), session_ref: "r".into(), cwd: "/p".into() }.is_persisted());
        assert!(Event::SessionResumed { session_ref: "r".into(), cwd: "/p".into() }.is_persisted());
        assert!(Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: "ok".into() }.is_persisted());
        assert!(Event::TurnFinished { ok: true, error: None }.is_persisted());
        assert!(!Event::MessageDelta { id: "a1".into(), role: Role::Assistant, text: "o".into() }.is_persisted());
        assert!(!Event::Raw { cli: "x".into(), payload: json!({}) }.is_persisted());
    }

    /// Perguntas (`AskUserQuestion`): formato no fio fixado (protocol.md, seção 2).
    #[test]
    fn formato_das_perguntas_no_fio() {
        let e = Event::QuestionRequested {
            id: "q1".into(),
            questions: vec![Question {
                header: "Cor".into(),
                question: "Qual cor?".into(),
                options: vec![QuestionOption { label: "Azul".into(), description: "do céu".into() }],
                multi_select: false,
            }],
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({
                "type": "question_requested",
                "id": "q1",
                "questions": [{ "header": "Cor", "question": "Qual cor?", "options": [{ "label": "Azul", "description": "do céu" }], "multi_select": false }]
            })
        );
        let e = Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Cancelled };
        assert_eq!(serde_json::to_value(&e).unwrap(), json!({ "type": "question_resolved", "id": "q1", "outcome": "cancelled" }));
    }

    /// `header` e `description` são opcionais na leitura (padrão vazio).
    #[test]
    fn question_sem_header_nem_description_usa_padrao() {
        let q: Question = serde_json::from_value(json!({ "question": "Q?", "options": [{ "label": "A" }], "multi_select": true })).unwrap();
        assert_eq!(q.header, "");
        assert_eq!(q.options[0].description, "");
        assert!(q.multi_select);
    }

    #[test]
    fn question_outcome_nomes_no_fio() {
        for (o, nome) in [(QuestionOutcome::Answered, "answered"), (QuestionOutcome::Dismissed, "dismissed"), (QuestionOutcome::Cancelled, "cancelled")] {
            assert_eq!(serde_json::to_value(o).unwrap(), json!(nome));
        }
    }

    /// Eventos de pergunta são persistidos (entram no replay).
    #[test]
    fn eventos_de_pergunta_sao_persistidos() {
        assert!(Event::QuestionRequested { id: "q1".into(), questions: vec![] }.is_persisted());
        assert!(Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Answered }.is_persisted());
    }

    /// Lista de comandos (menu «/»): formato no fio fixado (protocol.md, seção 2, "Comandos disponíveis").
    #[test]
    fn formato_da_lista_de_comandos_no_fio() {
        let e = Event::CommandsAvailable {
            commands: vec![
                CommandInfo { name: "review".into(), description: "Revisa".into(), hint: Some("<arq>".into()), source: CommandSource::Project },
                CommandInfo { name: "clear".into(), description: "Limpa".into(), hint: None, source: CommandSource::Cli },
            ],
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({
                "type": "commands_available",
                "commands": [
                    { "name": "review", "description": "Revisa", "hint": "<arq>", "source": "project" },
                    { "name": "clear", "description": "Limpa", "hint": null, "source": "cli" }
                ]
            })
        );
    }

    #[test]
    fn origem_do_comando_nomes_no_fio() {
        for (origem, nome) in [
            (CommandSource::Cli, "cli"),
            (CommandSource::Global, "global"),
            (CommandSource::Project, "project"),
            (CommandSource::Unknown, "unknown"),
        ] {
            assert_eq!(serde_json::to_value(origem).unwrap(), json!(nome));
            assert_eq!(serde_json::from_value::<CommandSource>(json!(nome)).unwrap(), origem);
        }
    }

    /// `hint` ausente na leitura vira `None`; `description` ausente vira vazio.
    #[test]
    fn comando_sem_hint_nem_descricao_le_com_padrao() {
        let c: CommandInfo = serde_json::from_value(json!({ "name": "x", "source": "unknown" })).unwrap();
        assert_eq!(c, CommandInfo { name: "x".into(), description: String::new(), hint: None, source: CommandSource::Unknown });
    }

    /// A lista é persistida (entra no replay para quem assina depois).
    #[test]
    fn lista_de_comandos_e_persistida() {
        assert!(Event::CommandsAvailable { commands: vec![] }.is_persisted());
    }
}
