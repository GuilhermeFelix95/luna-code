//! Seletor de perguntas unificado da Luna (funciona com `AskUserQuestion` do Claude e perguntas detectadas em qualquer CLI).

use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionItem {
    pub question: String,
    pub header: String,
    pub multi_select: bool,
    pub options: Vec<QuestionOption>,
}

#[derive(Default)]
pub struct QuestionState {
    pub source_key: String,
    pub step: usize,
    pub single_answers: HashMap<usize, String>,
    pub multi_answers: HashMap<usize, HashSet<String>>,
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

    pub fn toggle_option(&mut self, step: usize, label: &str, multi: bool) {
        if multi {
            let set = self.multi_answers.entry(step).or_default();
            if !set.remove(label) {
                set.insert(label.to_string());
            }
        } else {
            self.other_active.remove(&step);
            self.single_answers.insert(step, label.to_string());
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

    pub fn is_option_selected(&self, step: usize, label: &str, multi: bool) -> bool {
        if multi {
            self.multi_answers.get(&step).is_some_and(|s| s.contains(label))
        } else {
            !self.is_other_active(step) && self.single_answers.get(&step).is_some_and(|s| s == label)
        }
    }

    pub fn answer_for_step(&self, q: &QuestionItem, step: usize, current_other: &str) -> Option<String> {
        let custom = current_other.trim();
        if q.multi_select {
            let mut parts: Vec<String> = q
                .options
                .iter()
                .filter(|o| self.multi_answers.get(&step).is_some_and(|s| s.contains(&o.label)))
                .map(|o| o.label.clone())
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
            self.single_answers.get(&step).cloned()
        }
    }

    pub fn build_claude_answers(&self, questions: &[QuestionItem], current_other: &str) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        for (idx, q) in questions.iter().enumerate() {
            let other = if idx == self.step {
                current_other
            } else {
                self.other_texts.get(&idx).map(String::as_str).unwrap_or("")
            };
            if let Some(ans) = self.answer_for_step(q, idx, other) {
                map.insert(q.question.clone(), serde_json::Value::String(ans));
            }
        }
        serde_json::Value::Object(map)
    }
}

/// Faz parse do JSON de `AskUserQuestion` enviado pelo Claude Code (`detail` do `PermissionRequested`).
pub fn parse_ask_user_questions(detail: &str) -> Option<Vec<QuestionItem>> {
    let val: serde_json::Value = serde_json::from_str(detail).ok()?;
    let arr = val.get("questions")?.as_array()?;
    let mut items = Vec::with_capacity(arr.len());
    for q in arr {
        let question = q.get("question")?.as_str()?.trim().to_string();
        if question.is_empty() {
            continue;
        }
        let header = q.get("header").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let multi_select = q.get("multiSelect").and_then(|v| v.as_bool()).unwrap_or(false);
        let opts_arr = q.get("options")?.as_array()?;
        let mut options = Vec::with_capacity(opts_arr.len());
        for o in opts_arr {
            let label = o.get("label").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if label.is_empty() {
                continue;
            }
            let description = o.get("description").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            options.push(QuestionOption { label, description });
        }
        if !options.is_empty() {
            items.push(QuestionItem {
                question,
                header,
                multi_select,
                options,
            });
        }
    }
    if items.is_empty() { None } else { Some(items) }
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

    #[test]
    fn parses_claude_ask_user_question_json() {
        let raw = r#"{
            "questions": [
                {
                    "question": "Para qual objetivo melhorar a pagina?",
                    "header": "Objetivo",
                    "multiSelect": false,
                    "options": [
                        {"label": "Tutores de pets", "description": "Foco em agendamento online"},
                        {"label": "Veterinarios B2B", "description": "Foco em gestao de clinicas"}
                    ]
                }
            ]
        }"#;
        let items = parse_ask_user_questions(raw).expect("should parse questions");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].header, "Objetivo");
        assert!(!items[0].multi_select);
        assert_eq!(items[0].options.len(), 2);
        assert_eq!(items[0].options[0].label, "Tutores de pets");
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

    #[test]
    fn builds_claude_answers_map_for_single_and_multi() {
        let qs = vec![
            QuestionItem {
                question: "Q1?".into(),
                header: "H1".into(),
                multi_select: false,
                options: vec![QuestionOption { label: "A".into(), description: "".into() }],
            },
            QuestionItem {
                question: "Q2?".into(),
                header: "H2".into(),
                multi_select: true,
                options: vec![
                    QuestionOption { label: "X".into(), description: "".into() },
                    QuestionOption { label: "Y".into(), description: "".into() },
                ],
            },
        ];
        let mut st = QuestionState::default();
        st.toggle_option(0, "A", false);
        st.step = 1;
        st.toggle_option(1, "X", true);
        st.toggle_option(1, "Y", true);
        let ans = st.build_claude_answers(&qs, "");
        assert_eq!(ans["Q1?"], "A");
        assert_eq!(ans["Q2?"], "X, Y");
    }

    fn duas_perguntas() -> Vec<QuestionItem> {
        let item = |q: &str, label: &str| QuestionItem {
            question: q.into(),
            header: String::new(),
            multi_select: false,
            options: vec![QuestionOption { label: label.into(), description: String::new() }],
        };
        vec![item("Q1?", "A"), item("Q2?", "X")]
    }

    /// Q1 = "A", Proxima, "Outro..." com texto na Q2, Enviar: as duas respostas chegam.
    #[test]
    fn outro_no_ultimo_passo_preserva_respostas_anteriores() {
        let qs = duas_perguntas();
        let mut st = QuestionState::default();
        st.toggle_option(0, "A", false);
        st.next_step("");
        st.select_other(1, false);
        let ans = st.build_claude_answers(&qs, "texto");
        assert_eq!(ans["Q1?"], "A");
        assert_eq!(ans["Q2?"], "texto");
    }

    /// "Outro..." com texto na Q1, Proxima, opcao na Q2: a Q1 mantem o texto digitado.
    #[test]
    fn outro_no_primeiro_passo_sobrevive_ao_proxima() {
        let qs = duas_perguntas();
        let mut st = QuestionState::default();
        st.select_other(0, false);
        let restored = st.next_step("minha resposta");
        assert_eq!(restored, "");
        st.toggle_option(1, "X", false);
        let ans = st.build_claude_answers(&qs, "");
        assert_eq!(ans["Q1?"], "minha resposta");
        assert_eq!(ans["Q2?"], "X");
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
        assert!(!st.is_option_selected(0, "A", false));
        assert_eq!(st.answer_for_step(&qs[0], 0, &restored).as_deref(), Some("minha resposta"));
    }

    /// Escolher uma opcao no passo desativa "Outro..." apenas nesse passo.
    #[test]
    fn opcao_desativa_outro_so_no_proprio_passo() {
        let mut st = QuestionState::default();
        st.select_other(0, false);
        st.select_other(1, false);
        st.toggle_option(1, "X", false);
        assert!(st.is_other_active(0));
        assert!(!st.is_other_active(1));
    }
}
