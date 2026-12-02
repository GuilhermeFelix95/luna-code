//! Validacao das respostas de `AskUserQuestion` (sem E/S). Regra unica, usada pelo adaptador Claude e pelo
//! roteirizado: so depois de validar a resposta inteira ela e montada e enviada a CLI.
//! Especificacao: `specs/api/ipc-methods.md`, `question.respond`.

use crate::{Error, Result};
use luna_protocol::{
    api::{QuestionAnswer, QuestionRespondOutcome},
    Question,
};

/// Valida a resposta inteira. `Answered` devolve o texto de cada pergunta, na ordem; `Dismissed` exige
/// `answers` vazio e devolve lista vazia. Qualquer falha vira `Error::InvalidAnswer`: nada e montado nem enviado.
pub fn validate(questions: &[Question], outcome: QuestionRespondOutcome, answers: &[QuestionAnswer]) -> Result<Vec<String>> {
    match outcome {
        QuestionRespondOutcome::Dismissed if answers.is_empty() => Ok(Vec::new()),
        QuestionRespondOutcome::Dismissed => Err(invalid("recusa nao leva respostas")),
        QuestionRespondOutcome::Answered if answers.len() != questions.len() => {
            Err(invalid(format!("esperadas {} respostas, recebidas {}", questions.len(), answers.len())))
        }
        QuestionRespondOutcome::Answered => questions
            .iter()
            .zip(answers)
            .enumerate()
            .map(|(i, (q, a))| answer_text(q, a).map_err(|m| invalid(format!("pergunta {}: {m}", i + 1))))
            .collect(),
    }
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::InvalidAnswer(msg.into())
}

/// Texto de uma resposta: escolhas na ordem das opções, "Outro" aparado no fim, unidos por ", ".
/// Selecao unica aceita uma escolha so (uma opcao ou "Outro").
fn answer_text(q: &Question, a: &QuestionAnswer) -> std::result::Result<String, String> {
    let mut marcada = vec![false; q.options.len()];
    for &idx in &a.selected {
        let slot = marcada.get_mut(idx as usize).ok_or_else(|| format!("indice {idx} fora das opcoes"))?;
        if *slot {
            return Err(format!("indice {idx} repetido"));
        }
        *slot = true;
    }
    let outro = match a.other.as_deref() {
        Some(t) if t.trim().is_empty() => return Err("texto de Outro vazio".into()),
        Some(t) => Some(t.trim()),
        None => None,
    };
    let escolhas = a.selected.len() + usize::from(outro.is_some());
    if escolhas == 0 {
        return Err("sem resposta".into());
    }
    if !q.multi_select && escolhas > 1 {
        return Err("selecao unica aceita so uma escolha".into());
    }
    let mut partes: Vec<&str> = q.options.iter().zip(&marcada).filter(|(_, m)| **m).map(|(o, _)| o.label.as_str()).collect();
    partes.extend(outro);
    Ok(partes.join(", "))
}

#[cfg(test)]
mod tests {
    use crate::{question::validate, Error};
    use luna_protocol::{
        api::{QuestionAnswer, QuestionRespondOutcome},
        Question, QuestionOption,
    };

    use QuestionRespondOutcome::{Answered, Dismissed};

    fn opt(label: &str) -> QuestionOption {
        QuestionOption { label: label.into(), description: String::new() }
    }

    fn pergunta(multi_select: bool) -> Question {
        Question { header: String::new(), question: "Q?".into(), options: vec![opt("A"), opt("B"), opt("C")], multi_select }
    }

    fn resp(selected: &[u32], other: Option<&str>) -> QuestionAnswer {
        QuestionAnswer { selected: selected.to_vec(), other: other.map(str::to_string) }
    }

    #[test]
    fn selecao_unica_devolve_o_rotulo() {
        assert_eq!(validate(&[pergunta(false)], Answered, &[resp(&[1], None)]).unwrap(), vec!["B"]);
    }

    #[test]
    fn selecao_unica_com_outro_usa_o_texto_aparado() {
        assert_eq!(validate(&[pergunta(false)], Answered, &[resp(&[], Some("  texto  "))]).unwrap(), vec!["texto"]);
    }

    /// Múltipla escolha: rótulos na ordem das opções (não na ordem dos índices), "Outro" no fim.
    #[test]
    fn multipla_une_na_ordem_das_opcoes_com_outro_no_fim() {
        assert_eq!(validate(&[pergunta(true)], Answered, &[resp(&[2, 0], Some(" X "))]).unwrap(), vec!["A, C, X"]);
        assert_eq!(validate(&[pergunta(true)], Answered, &[resp(&[1], None)]).unwrap(), vec!["B"]);
    }

    /// Nenhum rótulo é cortado nem reescrito pela Luna.
    #[test]
    fn rotulo_com_pontuacao_chega_inteiro() {
        let q = Question { header: String::new(), question: "Q?".into(), options: vec![opt("Sim (recomendado), mesmo assim")], multi_select: false };
        assert_eq!(validate(&[q], Answered, &[resp(&[0], None)]).unwrap(), vec!["Sim (recomendado), mesmo assim"]);
    }

    #[test]
    fn quantidade_de_respostas_deve_bater_com_as_perguntas() {
        let r = validate(&[pergunta(false), pergunta(false)], Answered, &[resp(&[0], None)]);
        assert!(matches!(r, Err(Error::InvalidAnswer(_))), "{r:?}");
    }

    #[test]
    fn indice_fora_das_opcoes_e_invalido() {
        assert!(matches!(validate(&[pergunta(true)], Answered, &[resp(&[3], None)]), Err(Error::InvalidAnswer(_))));
    }

    #[test]
    fn indice_repetido_e_invalido() {
        assert!(matches!(validate(&[pergunta(true)], Answered, &[resp(&[0, 0], None)]), Err(Error::InvalidAnswer(_))));
    }

    /// Seleção única aceita uma escolha: ou uma opção, ou "Outro", nunca as duas.
    #[test]
    fn selecao_unica_aceita_so_uma_escolha() {
        assert!(matches!(validate(&[pergunta(false)], Answered, &[resp(&[0], Some("x"))]), Err(Error::InvalidAnswer(_))));
        assert!(matches!(validate(&[pergunta(false)], Answered, &[resp(&[0, 1], None)]), Err(Error::InvalidAnswer(_))));
    }

    #[test]
    fn resposta_sem_nenhuma_escolha_e_invalida() {
        assert!(matches!(validate(&[pergunta(true)], Answered, &[resp(&[], None)]), Err(Error::InvalidAnswer(_))));
        assert!(matches!(validate(&[pergunta(false)], Answered, &[resp(&[], Some("   "))]), Err(Error::InvalidAnswer(_))));
    }

    /// "Outro" presente porém vazio conta como erro, mesmo ao lado de uma opção.
    #[test]
    fn outro_vazio_ou_so_com_espacos_e_invalido() {
        assert!(matches!(validate(&[pergunta(true)], Answered, &[resp(&[0], Some("   "))]), Err(Error::InvalidAnswer(_))));
        assert!(matches!(validate(&[pergunta(false)], Answered, &[resp(&[0], Some(""))]), Err(Error::InvalidAnswer(_))));
    }

    /// Recusa não leva respostas; com respostas é erro e a pergunta continua pendente.
    #[test]
    fn recusa_nao_leva_respostas() {
        assert_eq!(validate(&[pergunta(false)], Dismissed, &[]).unwrap(), Vec::<String>::new());
        assert!(matches!(validate(&[pergunta(false)], Dismissed, &[resp(&[0], None)]), Err(Error::InvalidAnswer(_))));
    }
}
