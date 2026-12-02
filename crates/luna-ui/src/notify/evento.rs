//! Eventos que notificam (P13), textos do aviso e linha 2. Lógica pura: sem E/S, testada em qualquer SO.

use crate::prefs::Lang;
use luna_protocol::{Event, State};

/// Eventos da sessão que disparam aviso (`specs/ui/design.md` P13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotifyEvent {
    PerguntaPendente,
    PermissaoPendente,
    TurnoConcluido,
    ErroNaSessao,
}

/// Ordem das opções do grupo "Evento do teste" (P13).
pub const EVENTOS: [NotifyEvent; 4] = [
    NotifyEvent::PerguntaPendente,
    NotifyEvent::PermissaoPendente,
    NotifyEvent::TurnoConcluido,
    NotifyEvent::ErroNaSessao,
];

/// Máximo de caracteres do nome da pasta na linha 2 (incluindo as reticências).
/// Padrão, revisável: a spec pede corte "por tamanho máximo" sem fixar o número.
pub const PASTA_MAX_CHARS: usize = 32;

/// Texto do evento: é a linha 1 do aviso e o rótulo da opção (P13).
pub fn titulo(evento: NotifyEvent, lang: Lang) -> &'static str {
    match (evento, lang) {
        (NotifyEvent::PerguntaPendente, Lang::PtBr) => "Pergunta pendente",
        (NotifyEvent::PerguntaPendente, Lang::En) => "Pending question",
        (NotifyEvent::PermissaoPendente, Lang::PtBr) => "Permissão pendente",
        (NotifyEvent::PermissaoPendente, Lang::En) => "Pending permission",
        (NotifyEvent::TurnoConcluido, Lang::PtBr) => "Turno concluído",
        (NotifyEvent::TurnoConcluido, Lang::En) => "Turn finished",
        (NotifyEvent::ErroNaSessao, Lang::PtBr) => "Erro na sessão",
        (NotifyEvent::ErroNaSessao, Lang::En) => "Session error",
    }
}

/// Linha 2 do aviso: `{CLI} · {pasta}`, com só o nome da pasta final, truncado com reticências.
pub fn linha2(cli: &str, cwd: &str) -> String {
    let pasta = truncar(nome_da_pasta(cwd), PASTA_MAX_CHARS);
    if pasta.is_empty() {
        cli.to_string()
    } else {
        format!("{cli} · {pasta}")
    }
}

/// Último componente não vazio do caminho (aceita `\` e `/`).
fn nome_da_pasta(cwd: &str) -> &str {
    cwd.rsplit(['\\', '/']).find(|s| !s.is_empty()).unwrap_or("")
}

/// Corta por caracteres (UTF-8 seguro) quando passa de `max`; o total fica em `max`.
fn truncar(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let corte: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{corte}…")
}

/// Mapeia um evento do daemon para o evento que notifica, se houver.
pub fn evento_de(ev: &Event) -> Option<NotifyEvent> {
    match ev {
        Event::QuestionRequested { .. } => Some(NotifyEvent::PerguntaPendente),
        Event::PermissionRequested { .. } => Some(NotifyEvent::PermissaoPendente),
        Event::TurnFinished { .. } => Some(NotifyEvent::TurnoConcluido),
        Event::Status { state: State::Error, .. } => Some(NotifyEvent::ErroNaSessao),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titulos_em_pt_e_en_seguem_a_tabela_p13() {
        assert_eq!(titulo(NotifyEvent::PerguntaPendente, Lang::PtBr), "Pergunta pendente");
        assert_eq!(titulo(NotifyEvent::PermissaoPendente, Lang::PtBr), "Permissão pendente");
        assert_eq!(titulo(NotifyEvent::TurnoConcluido, Lang::PtBr), "Turno concluído");
        assert_eq!(titulo(NotifyEvent::ErroNaSessao, Lang::PtBr), "Erro na sessão");
        assert_eq!(titulo(NotifyEvent::PerguntaPendente, Lang::En), "Pending question");
        assert_eq!(titulo(NotifyEvent::PermissaoPendente, Lang::En), "Pending permission");
        assert_eq!(titulo(NotifyEvent::TurnoConcluido, Lang::En), "Turn finished");
        assert_eq!(titulo(NotifyEvent::ErroNaSessao, Lang::En), "Session error");
    }

    #[test]
    fn linha2_mostra_cli_e_so_o_nome_da_pasta() {
        assert_eq!(linha2("Claude Code", r"C:\Users\ana\proj\luna-code"), "Claude Code · luna-code");
        assert_eq!(linha2("Codex", "/home/ana/api-gw/"), "Codex · api-gw");
        assert_eq!(linha2("Codex", r"C:\"), "Codex · C:");
    }

    #[test]
    fn linha2_trunca_a_pasta_com_reticencias_sem_quebrar_utf8() {
        let longa = "ç".repeat(PASTA_MAX_CHARS + 5);
        let texto = linha2("OpenCode", &format!(r"C:\x\{longa}"));
        let pasta = texto.strip_prefix("OpenCode · ").unwrap();
        assert_eq!(pasta.chars().count(), PASTA_MAX_CHARS);
        assert!(pasta.ends_with('…'));
        // Exatamente no limite: sem reticências.
        let exata = "a".repeat(PASTA_MAX_CHARS);
        assert_eq!(linha2("X", &format!(r"C:\{exata}")), format!("X · {exata}"));
    }

    #[test]
    fn linha2_sem_pasta_mostra_so_a_cli() {
        assert_eq!(linha2("Claude Code", ""), "Claude Code");
    }

    #[test]
    fn eventos_do_daemon_mapeiam_para_os_quatro_que_notificam() {
        let pergunta = Event::QuestionRequested { id: "q".into(), questions: vec![] };
        assert_eq!(evento_de(&pergunta), Some(NotifyEvent::PerguntaPendente));
        let permissao = Event::PermissionRequested { id: "0".into(), tool: "edit".into(), detail: "a".into(), options: vec![] };
        assert_eq!(evento_de(&permissao), Some(NotifyEvent::PermissaoPendente));
        assert_eq!(evento_de(&Event::TurnFinished { ok: true, error: None }), Some(NotifyEvent::TurnoConcluido));
        assert_eq!(evento_de(&Event::Status { state: State::Error, detail: Some("caiu".into()) }), Some(NotifyEvent::ErroNaSessao));
    }

    #[test]
    fn eventos_comuns_nao_notificam() {
        assert_eq!(evento_de(&Event::Status { state: State::Working, detail: None }), None);
        assert_eq!(evento_de(&Event::Status { state: State::WaitingPermission, detail: None }), None);
        assert_eq!(evento_de(&Event::MessageFinal { id: "m".into(), role: luna_protocol::Role::Assistant, text: "oi".into() }), None);
        assert_eq!(evento_de(&Event::SessionResumed { session_ref: "r".into(), cwd: "c".into() }), None);
    }
}
