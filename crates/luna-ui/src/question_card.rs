//! Seletor de perguntas unificado da Luna (funciona com `AskUserQuestion` do Claude e perguntas detectadas em qualquer CLI).

use luna_protocol::{api::QuestionAnswer, Event, Question, QuestionOption};
use std::collections::{HashMap, HashSet};

/// Mesmo formato de `question_requested` (contrato): a UI não tem tipo próprio de pergunta.
pub type QuestionItem = Question;

/// Decide se um evento do daemon zera o seletor. Só pergunta nova ou resolvida da sessão selecionada zera;
/// evento de outra sessão não mexe no seletor da sessão ativa.
pub fn zera_seletor_de_pergunta(event: &Event, evento_sid: &str, selecionada: Option<&str>) -> bool {
    matches!(event, Event::QuestionRequested { .. } | Event::QuestionResolved { .. }) && selecionada == Some(evento_sid)
}

/// Estado por passo. Opções são guardadas por índice (base 0), que é o que vai para `question.respond`.
#[derive(Default)]
pub struct QuestionState {
    pub source_key: String,
    pub step: usize,
    pub single_answers: HashMap<usize, usize>,
    pub multi_answers: HashMap<usize, HashSet<usize>>,
    pub other_texts: HashMap<usize, String>,
    /// Passos com "Outro..." ativo. Por passo: escolher "Outro" em um passo nao afeta os demais.
    pub other_active: HashSet<usize>,
    pub dismissed_key: Option<String>,
}

impl QuestionState {
    pub fn sync_key(&mut self, key: &str) {
        if self.source_key != key {
            self.source_key = key.to_string();
            self.step = 0;
            self.single_answers.clear();
            self.multi_answers.clear();
            self.other_texts.clear();
            self.other_active.clear();
        }
    }

    pub fn clear(&mut self) {
        self.source_key.clear();
        self.step = 0;
        self.single_answers.clear();
        self.multi_answers.clear();
        self.other_texts.clear();
        self.other_active.clear();
    }

    pub fn is_other_active(&self, step: usize) -> bool {
        self.other_active.contains(&step)
    }

    /// Avanca um passo guardando o texto de "Outro" do passo atual. Devolve o texto a exibir no novo passo.
    pub fn next_step(&mut self, current_other: &str) -> String {
        self.other_texts.insert(self.step, current_other.to_string());
        self.step += 1;
        self.restored_other()
    }

    /// Volta um passo guardando o texto de "Outro" do passo atual. Devolve o texto a exibir no passo anterior.
    pub fn prev_step(&mut self, current_other: &str) -> String {
        self.other_texts.insert(self.step, current_other.to_string());
        self.step = self.step.saturating_sub(1);
        self.restored_other()
    }

    fn restored_other(&self) -> String {
        self.other_texts.get(&self.step).cloned().unwrap_or_default()
    }

    pub fn toggle_option(&mut self, step: usize, oi: usize, multi: bool) {
        if multi {
            let set = self.multi_answers.entry(step).or_default();
            if !set.remove(&oi) {
                set.insert(oi);
            }
        } else {
            self.other_active.remove(&step);
            self.single_answers.insert(step, oi);
        }
    }

    pub fn select_other(&mut self, step: usize, multi: bool) {
        if multi {
            if !self.other_active.remove(&step) {
                self.other_active.insert(step);
            }
        } else {
            self.other_active.insert(step);
            self.single_answers.remove(&step);
        }
    }

    pub fn is_option_selected(&self, step: usize, oi: usize, multi: bool) -> bool {
        if multi {
            self.multi_answers.get(&step).is_some_and(|s| s.contains(&oi))
        } else {
            !self.is_other_active(step) && self.single_answers.get(&step) == Some(&oi)
        }
    }

    /// Texto da resposta do passo, usado quando a resposta vai como prompt (pergunta detectada no texto).
    pub fn answer_for_step(&self, q: &QuestionItem, step: usize, current_other: &str) -> Option<String> {
        let custom = current_other.trim();
        if q.multi_select {
            let mut parts: Vec<String> = q
                .options
                .iter()
                .enumerate()
                .filter(|(oi, _)| self.is_option_selected(step, *oi, true))
                .map(|(_, o)| o.label.clone())
                .collect();
            if self.is_other_active(step) && !custom.is_empty() {
                parts.push(custom.to_string());
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join(", "))
            }
        } else if self.is_other_active(step) {
            if custom.is_empty() {
                None
            } else {
                Some(custom.to_string())
            }
        } else {
            self.single_answers.get(&step).and_then(|&oi| q.options.get(oi)).map(|o| o.label.clone())
        }
    }

    /// Uma resposta por pergunta, na ordem: `selected` são índices; "Outro..." ativo com texto vai em `other` (aparado).
    pub fn build_answers(&self, questions: &[QuestionItem], current_other: &str) -> Vec<QuestionAnswer> {
        questions
            .iter()
            .enumerate()
            .map(|(idx, q)| {
                let other = if idx == self.step {
                    current_other
                } else {
                    self.other_texts.get(&idx).map(String::as_str).unwrap_or("")
                };
                let other = (self.is_other_active(idx) && !other.trim().is_empty()).then(|| other.trim().to_string());
                let selected = (0..q.options.len())
                    .filter(|&oi| self.is_option_selected(idx, oi, q.multi_select))
                    .map(|oi| oi as u32)
                    .collect();
                QuestionAnswer { selected, other }
            })
            .collect()
    }
}

/// Detecta perguntas com opcoes numeradas ou por letras no final da resposta de qualquer CLI.
pub fn detect_text_question(text: &str) -> Option<QuestionItem> {
    let mut lines: Vec<&str> = Vec::new();
    let mut in_fence = false;
    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence {
            lines.push(trimmed);
        }
    }

    // Procura de baixo para cima o ultimo bloco de opcoes (2..=6 opcoes) proximo ao fim da mensagem.
    let mut non_empty_after = 0usize;
    let mut opt_end: Option<usize> = None;
    for idx in (0..lines.len()).rev() {
        let l = lines[idx];
        if l.is_empty() {
            continue;
        }
        if parse_option_marker(l).is_some() {
            opt_end = Some(idx);
            break;
        }
        non_empty_after += 1;
        if non_empty_after > 2 {
            return None;
        }
    }
    let end_idx = opt_end?;

    let mut raw_opts: Vec<(usize, String)> = Vec::new();
    let mut idx = end_idx;
    loop {
        let l = lines[idx];
        if l.is_empty() {
            if idx == 0 {
                break;
            }
            idx -= 1;
            continue;
        }
        if let Some((num, body)) = parse_option_marker(l) {
            raw_opts.push((num, body));
            if idx == 0 {
                break;
            }
            idx -= 1;
        } else {
            break;
        }
    }
    raw_opts.reverse();

    if !(2..=6).contains(&raw_opts.len()) {
        return None;
    }
    // Exige sequencia 1, 2, ... (ou A, B, ... normalizados para 1, 2, ...).
    for (pos, (num, _)) in raw_opts.iter().enumerate() {
        if *num != pos + 1 {
            return None;
        }
    }

    // Linha de pergunta antes ou logo depois do bloco de opcoes.
    let before_q = (0..=idx)
        .rev()
        .find(|&i| !lines[i].is_empty() && parse_option_marker(lines[i]).is_none())
        .map(|i| lines[i]);
    let after_q = ((end_idx + 1)..lines.len())
        .find(|&i| !lines[i].is_empty())
        .map(|i| lines[i]);

    let question_line = match (before_q, after_q) {
        (_, Some(a)) if a.contains('?') => a,
        (Some(b), _) if b.contains('?') => b,
        _ => return None,
    };

    let options = raw_opts
        .into_iter()
        .map(|(_, body)| split_label_desc(&body))
        .collect();

    Some(QuestionItem {
        question: clean_md(question_line),
        header: String::new(),
        multi_select: false,
        options,
    })
}

fn parse_option_marker(line: &str) -> Option<(usize, String)> {
    let bytes = line.as_bytes();
    if bytes.len() < 3 {
        return None;
    }
    // `1. texto` ou `1) texto`
    if bytes[0].is_ascii_digit() && (bytes[1] == b'.' || bytes[1] == b')') && bytes[2] == b' ' {
        let n = (bytes[0] - b'0') as usize;
        if n >= 1 {
            return Some((n, line[3..].trim().to_string()));
        }
    }
    // `A. texto`, `A) texto`, `a) texto`
    if bytes[0].is_ascii_alphabetic() && (bytes[1] == b'.' || bytes[1] == b')') && bytes[2] == b' ' {
        let upper = bytes[0].to_ascii_uppercase();
        if (b'A'..=b'F').contains(&upper) {
            let n = (upper - b'A' + 1) as usize;
            return Some((n, line[3..].trim().to_string()));
        }
    }
    None
}

fn split_label_desc(body: &str) -> QuestionOption {
    let cleaned = clean_md(body);
    for sep in [" — ", " - ", ": "] {
        if let Some((left, right)) = cleaned.split_once(sep) {
            let l = left.trim();
            let r = right.trim();
            if !l.is_empty() && l.chars().count() <= 60 && !r.is_empty() {
                return QuestionOption {
                    label: l.to_string(),
                    description: r.to_string(),
                };
            }
        }
    }
    QuestionOption {
        label: cleaned,
        description: String::new(),
    }
}

fn clean_md(s: &str) -> String {
    s.replace("**", "").replace('`', "").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_protocol::QuestionOutcome;

    /// Evento de pergunta de outra sessao nao zera o seletor da sessao ativa.
    #[test]
    fn evento_de_pergunta_de_outra_sessao_nao_zera_o_seletor() {
        let pedido = Event::QuestionRequested { id: "q1".into(), questions: vec![] };
        let resolvido = Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Answered };
        assert!(!zera_seletor_de_pergunta(&pedido, "outra", Some("ativa")));
        assert!(!zera_seletor_de_pergunta(&resolvido, "outra", Some("ativa")));
        assert!(!zera_seletor_de_pergunta(&pedido, "ativa", None), "sem sessao selecionada nao ha seletor");
    }

    /// Pergunta nova ou resolvida da sessao selecionada zera o seletor; outros eventos nao.
    #[test]
    fn evento_de_pergunta_da_sessao_ativa_zera_o_seletor() {
        let pedido = Event::QuestionRequested { id: "q1".into(), questions: vec![] };
        let resolvido = Event::QuestionResolved { id: "q1".into(), outcome: QuestionOutcome::Answered };
        assert!(zera_seletor_de_pergunta(&pedido, "ativa", Some("ativa")));
        assert!(zera_seletor_de_pergunta(&resolvido, "ativa", Some("ativa")));
        let fim = Event::TurnFinished { ok: true, error: None };
        assert!(!zera_seletor_de_pergunta(&fim, "ativa", Some("ativa")));
    }

    #[test]
    fn detects_numbered_question_from_any_cli() {
        let text = "Antes de continuar, qual abordagem voce prefere?\n\n1. **SQLite local** — mais rapido para desktop\n2. **PostgreSQL** — melhor para multiusuario\n";
        let q = detect_text_question(text).expect("should detect question");
        assert_eq!(q.question, "Antes de continuar, qual abordagem voce prefere?");
        assert_eq!(q.options.len(), 2);
        assert_eq!(q.options[0].label, "SQLite local");
        assert_eq!(q.options[0].description, "mais rapido para desktop");
    }

    #[test]
    fn ignores_numbered_list_without_question_mark() {
        let text = "Alteracoes concluidas:\n1. Atualizei Cargo.toml\n2. Rodei os testes\n";
        assert!(detect_text_question(text).is_none());
    }

    fn item(q: &str, multi: bool, labels: &[&str]) -> QuestionItem {
        QuestionItem {
            question: q.into(),
            header: String::new(),
            multi_select: multi,
            options: labels.iter().map(|l| QuestionOption { label: (*l).into(), description: String::new() }).collect(),
        }
    }

    fn resposta(selected: &[u32], other: Option<&str>) -> QuestionAnswer {
        QuestionAnswer { selected: selected.to_vec(), other: other.map(String::from) }
    }

    /// Selecao unica = um indice; multipla = indices em ordem; sem "Outro", `other` ausente.
    #[test]
    fn build_answers_selecao_unica_e_multipla_usa_indices() {
        let qs = vec![item("Q1?", false, &["A", "B"]), item("Q2?", true, &["X", "Y", "Z"])];
        let mut st = QuestionState::default();
        st.toggle_option(0, 1, false);
        st.step = 1;
        st.toggle_option(1, 2, true);
        st.toggle_option(1, 0, true);
        assert_eq!(st.build_answers(&qs, ""), vec![resposta(&[1], None), resposta(&[0, 2], None)]);
    }

    /// Q1 = "A", Proxima, "Outro..." com texto na Q2, Enviar: Q1 mantem a escolha e Q2 vai em `other`.
    #[test]
    fn outro_no_ultimo_passo_preserva_respostas_anteriores() {
        let qs = duas_perguntas();
        let mut st = QuestionState::default();
        st.toggle_option(0, 0, false);
        st.next_step("");
        st.select_other(1, false);
        assert_eq!(st.build_answers(&qs, "texto"), vec![resposta(&[0], None), resposta(&[], Some("texto"))]);
    }

    /// "Outro..." com texto na Q1, Proxima, opcao na Q2: a Q1 leva o texto em `other`, a Q2 o indice.
    #[test]
    fn outro_no_primeiro_passo_sobrevive_ao_proxima() {
        let qs = duas_perguntas();
        let mut st = QuestionState::default();
        st.select_other(0, false);
        let restored = st.next_step("minha resposta");
        assert_eq!(restored, "");
        st.toggle_option(1, 0, false);
        assert_eq!(st.build_answers(&qs, ""), vec![resposta(&[], Some("minha resposta")), resposta(&[0], None)]);
    }

    /// Multipla com "Outro..." aparado: indices marcados + texto em `other`.
    #[test]
    fn multipla_com_outro_envia_indices_e_texto_aparado() {
        let qs = vec![item("Q1?", true, &["X", "Y"])];
        let mut st = QuestionState::default();
        st.toggle_option(0, 1, true);
        st.select_other(0, true);
        assert_eq!(st.build_answers(&qs, "  livre  "), vec![resposta(&[1], Some("livre"))]);
    }

    /// "Outro..." ativo sem texto nao gera `other` (a validacao do daemon recusaria string vazia).
    #[test]
    fn outro_ativo_sem_texto_nao_gera_other() {
        let qs = vec![item("Q1?", false, &["A"])];
        let mut st = QuestionState::default();
        st.select_other(0, false);
        assert_eq!(st.build_answers(&qs, "   "), vec![resposta(&[], None)]);
        assert!(st.answer_for_step(&qs[0], 0, "   ").is_none());
    }

    fn duas_perguntas() -> Vec<QuestionItem> {
        vec![item("Q1?", false, &["A"]), item("Q2?", false, &["X"])]
    }

    /// Voltar para um passo com "Outro..." ativo restaura o estado ativo e o texto.
    #[test]
    fn voltar_restaura_outro_ativo_do_passo() {
        let qs = duas_perguntas();
        let mut st = QuestionState::default();
        st.select_other(0, false);
        st.next_step("minha resposta");
        let restored = st.prev_step("");
        assert_eq!(restored, "minha resposta");
        assert!(st.is_other_active(0));
        assert!(!st.is_option_selected(0, 0, false));
        assert_eq!(st.answer_for_step(&qs[0], 0, &restored).as_deref(), Some("minha resposta"));
    }

    /// Escolher uma opcao no passo desativa "Outro..." apenas nesse passo.
    #[test]
    fn opcao_desativa_outro_so_no_proprio_passo() {
        let mut st = QuestionState::default();
        st.select_other(0, false);
        st.select_other(1, false);
        st.toggle_option(1, 0, false);
        assert!(st.is_other_active(0));
        assert!(!st.is_other_active(1));
    }
}
