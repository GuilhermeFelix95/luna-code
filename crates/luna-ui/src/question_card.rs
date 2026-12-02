//! Seletor de perguntas da Luna: lê `pending_question` (evento tipado `question_requested`).
//! Estado por sessão e sem GPUI: a UI só lê e escreve por aqui.

use luna_protocol::{api::QuestionAnswer, Event, Question};
use std::collections::{HashMap, HashSet};

/// Mesmo formato de `question_requested` (contrato): a UI não tem tipo próprio de pergunta.
pub type QuestionItem = Question;

/// Chave da pergunta no estado: muda com o `id` do `question_requested`.
pub fn chave_da_pergunta(id: &str) -> String {
    format!("q:{id}")
}

/// Eventos que encerram a pergunta corrente da sessão do evento: pergunta nova, resolvida ou fim do turno.
pub fn zera_seletor_de_pergunta(event: &Event) -> bool {
    matches!(event, Event::QuestionRequested { .. } | Event::QuestionResolved { .. } | Event::TurnFinished { .. })
}

/// Estado do seletor de uma pergunta. Opções são guardadas por índice (base 0), que é o que vai para `question.respond`.
#[derive(Default)]
pub struct QuestionState {
    pub source_key: String,
    pub step: usize,
    pub single_answers: HashMap<usize, usize>,
    pub multi_answers: HashMap<usize, HashSet<usize>>,
    pub other_texts: HashMap<usize, String>,
    /// Passos com "Outro..." ativo. Por passo: escolher "Outro" em um passo nao afeta os demais.
    pub other_active: HashSet<usize>,
    /// Envio em curso, aguardando `question_resolved` ou erro do `question.respond`. Bloqueia novo envio.
    pub submitted: bool,
}

impl QuestionState {
    /// Pergunta diferente zera o estado; a mesma mantém passo, respostas e texto.
    pub fn sync_key(&mut self, key: &str) {
        if self.source_key != key {
            *self = Self { source_key: key.to_string(), ..Self::default() };
        }
    }

    pub fn is_other_active(&self, step: usize) -> bool {
        self.other_active.contains(&step)
    }

    /// Guarda o texto de "Outro..." do passo atual.
    pub fn guarda_outro(&mut self, texto: &str) {
        self.other_texts.insert(self.step, texto.to_string());
    }

    /// Texto de "Outro..." guardado para o passo atual (vazio se não há).
    pub fn texto_outro(&self) -> String {
        self.other_texts.get(&self.step).cloned().unwrap_or_default()
    }

    /// Avanca um passo guardando o texto de "Outro" do passo atual. Devolve o texto a exibir no novo passo.
    pub fn next_step(&mut self, current_other: &str) -> String {
        self.guarda_outro(current_other);
        self.step += 1;
        self.texto_outro()
    }

    /// Volta um passo guardando o texto de "Outro" do passo atual. Devolve o texto a exibir no passo anterior.
    pub fn prev_step(&mut self, current_other: &str) -> String {
        self.guarda_outro(current_other);
        self.step = self.step.saturating_sub(1);
        self.texto_outro()
    }

    /// Marca o envio. `false` se já há um envio aguardando resposta (clique duplo).
    pub fn marca_envio(&mut self) -> bool {
        if self.submitted {
            return false;
        }
        self.submitted = true;
        true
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

    /// Resposta do passo, ou `None` se o passo ainda não tem resposta (habilita o avanço).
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

/// Estado do seletor por sessão. Trocar de sessão não perde o que o usuário já escolheu.
#[derive(Default)]
pub struct QuestionStates {
    por_sessao: HashMap<String, QuestionState>,
}

impl QuestionStates {
    /// Estado da sessão para a pergunta `key`. Pergunta diferente zera só o estado dessa sessão.
    pub fn para(&mut self, sid: &str, key: &str) -> &mut QuestionState {
        let st = self.por_sessao.entry(sid.to_string()).or_default();
        st.sync_key(key);
        st
    }

    /// Aplica um evento do daemon: zera só o estado da sessão do evento. Devolve `true` se zerou.
    /// `question_requested` zera só com id novo; `question_resolved` só se for da pergunta atual da sessão.
    pub fn aplica_evento(&mut self, sid: &str, event: &Event) -> bool {
        let zera = match event {
            Event::QuestionRequested { id, .. } => !self.e_pergunta_atual(sid, id),
            Event::QuestionResolved { id, .. } => self.e_pergunta_atual(sid, id),
            _ => zera_seletor_de_pergunta(event),
        };
        if zera {
            self.esquece(sid);
        }
        zera
    }

    fn e_pergunta_atual(&self, sid: &str, id: &str) -> bool {
        self.por_sessao.get(sid).is_some_and(|st| st.source_key == chave_da_pergunta(id))
    }

    /// Descarta o estado de uma sessão (fechada ou zerada).
    pub fn esquece(&mut self, sid: &str) {
        self.por_sessao.remove(sid);
    }

    /// Troca a sessão exibida: guarda o texto vivo de "Outro..." na sessão que sai e devolve o texto da que entra.
    pub fn troca_sessao(&mut self, de: Option<&str>, texto_vivo: &str, para: Option<&str>) -> String {
        if let Some(st) = de.and_then(|sid| self.por_sessao.get_mut(sid)) {
            st.guarda_outro(texto_vivo);
        }
        para.and_then(|sid| self.por_sessao.get(sid)).map(QuestionState::texto_outro).unwrap_or_default()
    }

    /// Marca o envio da pergunta. `false` se já há um envio aguardando resposta.
    pub fn marca_envio(&mut self, sid: &str, key: &str) -> bool {
        self.para(sid, key).marca_envio()
    }

    /// Destrava o envio após erro do `question.respond`, mantendo as respostas para nova tentativa.
    pub fn destrava_envio(&mut self, sid: &str, key: &str) {
        if let Some(st) = self.por_sessao.get_mut(sid).filter(|st| st.source_key == key) {
            st.submitted = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_protocol::{QuestionOption, QuestionOutcome, State};

    fn pedido(id: &str) -> Event {
        Event::QuestionRequested { id: id.into(), questions: vec![] }
    }

    fn resolvido(id: &str) -> Event {
        Event::QuestionResolved { id: id.into(), outcome: QuestionOutcome::Answered }
    }

    fn fim_do_turno() -> Event {
        Event::TurnFinished { ok: true, error: None }
    }

    fn status() -> Event {
        Event::Status { state: State::Idle, detail: None }
    }

    /// Pergunta nova, resolvida ou fim do turno zeram; status comum não.
    #[test]
    fn zera_seletor_so_em_pergunta_nova_resolvida_ou_fim_do_turno() {
        assert!(zera_seletor_de_pergunta(&pedido("q1")));
        assert!(zera_seletor_de_pergunta(&resolvido("q1")));
        assert!(zera_seletor_de_pergunta(&fim_do_turno()));
        assert!(!zera_seletor_de_pergunta(&status()));
    }

    /// Estados de sessões diferentes são independentes.
    #[test]
    fn estados_sao_independentes_por_sessao() {
        let mut st = QuestionStates::default();
        st.para("a", "q:1").toggle_option(0, 1, false);
        assert!(st.para("a", "q:1").is_option_selected(0, 1, false));
        assert!(!st.para("b", "q:1").is_option_selected(0, 1, false));
    }

    /// Trocar de sessão e voltar restaura passo, seleções e texto de "Outro...".
    #[test]
    fn trocar_de_sessao_e_voltar_restaura_passo_selecoes_e_outro() {
        let qs = duas_perguntas();
        let mut st = QuestionStates::default();
        st.para("a", "q:1").toggle_option(0, 0, false);
        st.para("a", "q:1").next_step("");
        st.para("a", "q:1").select_other(1, false);
        // Sai de "a" com o texto do campo; "b" não tem estado, então o campo entra vazio.
        assert_eq!(st.troca_sessao(Some("a"), "rascunho", Some("b")), "");
        // Volta para "a": o texto volta junto com o passo e "Outro..." ativo.
        assert_eq!(st.troca_sessao(Some("b"), "", Some("a")), "rascunho");
        let a = st.para("a", "q:1");
        assert_eq!(a.step, 1);
        assert!(a.is_other_active(1));
        assert_eq!(a.build_answers(&qs, "rascunho"), vec![resposta(&[0], None), resposta(&[], Some("rascunho"))]);
    }

    /// Evento de pergunta resolvida ou fim do turno zera só a sessão do evento; status não zera nada.
    #[test]
    fn evento_zera_so_o_estado_da_sessao_do_evento() {
        let mut st = QuestionStates::default();
        st.para("a", "q:1").toggle_option(0, 0, false);
        st.para("b", "q:1").toggle_option(0, 1, false);
        assert!(st.aplica_evento("a", &resolvido("1")));
        assert!(!st.para("a", "q:1").is_option_selected(0, 0, false), "a zerou");
        assert!(st.para("b", "q:1").is_option_selected(0, 1, false), "b intacta");
        assert!(st.aplica_evento("b", &fim_do_turno()));
        assert!(!st.para("b", "q:1").is_option_selected(0, 1, false));
        assert!(!st.aplica_evento("b", &status()));
    }

    /// Pergunta nova em uma sessão não mexe no estado da outra (evento de outra sessão não zera a ativa).
    #[test]
    fn pergunta_nova_de_outra_sessao_nao_zera_a_ativa() {
        let mut st = QuestionStates::default();
        st.para("ativa", "q:1").toggle_option(0, 0, false);
        assert!(st.aplica_evento("outra", &pedido("2")));
        assert!(st.para("ativa", "q:1").is_option_selected(0, 0, false));
    }

    /// Pergunta com id novo zera o passo e as respostas da sessão (chave diferente).
    #[test]
    fn chave_nova_zera_so_a_sessao_dela() {
        let mut st = QuestionStates::default();
        st.para("a", "q:1").next_step("");
        st.para("b", "q:1").next_step("");
        assert_eq!(st.para("a", "q:2").step, 0);
        assert_eq!(st.para("b", "q:1").step, 1);
    }

    /// Clique duplo: o segundo envio é ignorado enquanto aguarda resposta.
    #[test]
    fn segundo_envio_enquanto_aguarda_e_ignorado() {
        let mut st = QuestionStates::default();
        assert!(st.marca_envio("a", "q:1"));
        assert!(!st.marca_envio("a", "q:1"));
    }

    /// Envio -> erro do `question.respond` -> destrava: respostas mantidas e nova tentativa permitida.
    #[test]
    fn envio_com_erro_destrava_e_mantem_respostas() {
        let qs = duas_perguntas();
        let mut st = QuestionStates::default();
        st.para("a", "q:1").toggle_option(0, 0, false);
        assert!(st.marca_envio("a", "q:1"));
        st.destrava_envio("a", "q:1");
        assert_eq!(st.para("a", "q:1").build_answers(&qs, ""), vec![resposta(&[0], None), resposta(&[], None)]);
        assert!(st.marca_envio("a", "q:1"), "nova tentativa");
    }

    /// Destravar com outra chave (pergunta diferente) não mexe no envio corrente.
    #[test]
    fn destrava_de_outra_pergunta_nao_destrava() {
        let mut st = QuestionStates::default();
        assert!(st.marca_envio("a", "q:1"));
        st.destrava_envio("a", "q:2");
        assert!(!st.marca_envio("a", "q:1"));
    }

    /// Envio -> `question_resolved`: o estado da sessão some e a próxima pergunta envia normalmente.
    #[test]
    fn envio_resolvido_limpa_a_sessao() {
        let mut st = QuestionStates::default();
        st.para("a", "q:1").toggle_option(0, 0, false);
        assert!(st.marca_envio("a", "q:1"));
        assert!(st.aplica_evento("a", &resolvido("1")));
        assert!(!st.para("a", "q:1").is_option_selected(0, 0, false));
        assert!(st.marca_envio("a", "q:1"), "pergunta seguinte envia");
    }

    #[test]
    fn fim_do_turno_com_envio_pendente_libera_a_sessao() {
        let mut st = QuestionStates::default();
        assert!(st.marca_envio("a", "q:1"));
        assert!(st.aplica_evento("a", &fim_do_turno()));
        assert!(st.marca_envio("a", "q:1"));
    }

    /// `question_resolved` atrasado de outra pergunta (q1) não zera a pergunta atual (q2) nem o envio em curso.
    #[test]
    fn resolvido_atrasado_de_outra_pergunta_preserva_envio_e_respostas() {
        let mut st = QuestionStates::default();
        st.para("a", "q:2").toggle_option(0, 0, false);
        assert!(st.marca_envio("a", "q:2"));
        assert!(!st.aplica_evento("a", &resolvido("1")));
        assert!(st.para("a", "q:2").submitted);
        assert!(st.para("a", "q:2").is_option_selected(0, 0, false));
    }

    /// `question_resolved` da pergunta atual (q2) limpa a sessão.
    #[test]
    fn resolvido_da_pergunta_atual_limpa_a_sessao() {
        let mut st = QuestionStates::default();
        st.para("a", "q:2").toggle_option(0, 0, false);
        assert!(st.marca_envio("a", "q:2"));
        assert!(st.aplica_evento("a", &resolvido("2")));
        assert!(!st.para("a", "q:2").submitted);
        assert!(!st.para("a", "q:2").is_option_selected(0, 0, false));
    }

    /// `question_requested` repetido com o mesmo id (replay/reenvio) não apaga seleções nem o envio em curso.
    #[test]
    fn requested_repetido_com_mesmo_id_preserva_selecoes_e_envio() {
        let mut st = QuestionStates::default();
        st.para("a", "q:1").toggle_option(0, 0, false);
        assert!(st.marca_envio("a", "q:1"));
        assert!(!st.aplica_evento("a", &pedido("1")));
        assert!(st.para("a", "q:1").submitted);
        assert!(st.para("a", "q:1").is_option_selected(0, 0, false));
    }

    /// `question_requested` com id novo na mesma sessão zera a seleção anterior.
    #[test]
    fn requested_com_id_novo_zera_a_sessao() {
        let mut st = QuestionStates::default();
        st.para("a", "q:1").toggle_option(0, 0, false);
        assert!(st.aplica_evento("a", &pedido("2")));
        assert!(!st.para("a", "q:2").is_option_selected(0, 0, false));
    }

    /// Plano B descarta o estado da sessão antiga; a troca de texto depois não o recria.
    #[test]
    fn sessao_substituida_nao_recria_estado_orfao() {
        let mut st = QuestionStates::default();
        st.para("old", "q:1").toggle_option(0, 0, false);
        st.esquece("old");
        assert_eq!(st.troca_sessao(Some("old"), "texto vivo", Some("new")), "");
        assert!(!st.por_sessao.contains_key("old"));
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
