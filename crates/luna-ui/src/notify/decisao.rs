//! Decisão entre toast e som (P13, Decisões 23) e saídas atrás de trait.
//! Os testes usam um `Saidas` gravador: nunca disparam toast nem tocam som reais.

use crate::prefs::Lang;

/// O que um evento faz, dadas as duas chaves de Configurações > Notificações.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Acao {
    Nada,
    SoSom,
    SoToast,
    ToastESom,
}

/// Com as duas chaves desligadas nada dispara; toast desligado e som ligado = só som (Decisões 23).
pub fn decide(toast_ligado: bool, som_ligado: bool) -> Acao {
    match (toast_ligado, som_ligado) {
        (false, false) => Acao::Nada,
        (false, true) => Acao::SoSom,
        (true, false) => Acao::SoToast,
        (true, true) => Acao::ToastESom,
    }
}

/// Resultado do botão Testar (P13). `None` para "só aviso" (som desligado): a spec não traz
/// texto para essa combinação; ver a pendência em `specs/ui/design.md`.
pub fn resultado_do_teste(acao: Acao, lang: Lang) -> Option<&'static str> {
    Some(match (acao, lang) {
        (Acao::ToastESom, Lang::PtBr) => "Aviso enviado · som tocado",
        (Acao::ToastESom, Lang::En) => "Notification sent · sound played",
        (Acao::SoSom, Lang::PtBr) => "Aviso desligado · som tocado",
        (Acao::SoSom, Lang::En) => "Notification off · sound played",
        (Acao::Nada, Lang::PtBr) => "Nada a testar: as duas chaves estão desligadas.",
        (Acao::Nada, Lang::En) => "Nothing to test: both switches are off.",
        (Acao::SoToast, Lang::PtBr) => "Aviso enviado · som desligado",
        (Acao::SoToast, Lang::En) => "Notification sent · sound off",
    })
}

/// Saídas do aviso. A implementação real fica em `notify.rs`; os testes usam um gravador.
pub trait Saidas {
    fn toast(&self, titulo: &str, linha2: &str);
    fn som(&self);
}

/// Executa a ação: toast antes do som, nada quando `Nada`.
pub fn aplica(acao: Acao, titulo: &str, linha2: &str, saidas: &impl Saidas) {
    match acao {
        Acao::Nada => {}
        Acao::SoSom => saidas.som(),
        Acao::SoToast => saidas.toast(titulo, linha2),
        Acao::ToastESom => {
            saidas.toast(titulo, linha2);
            saidas.som();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Gravador: registra as chamadas em vez de mostrar aviso ou tocar som.
    #[derive(Default)]
    struct Gravador {
        chamadas: RefCell<Vec<String>>,
    }

    impl Saidas for Gravador {
        fn toast(&self, titulo: &str, linha2: &str) {
            self.chamadas.borrow_mut().push(format!("toast:{titulo}|{linha2}"));
        }
        fn som(&self) {
            self.chamadas.borrow_mut().push("som".into());
        }
    }

    #[test]
    fn chaves_desligadas_nao_disparam_nada() {
        assert_eq!(decide(false, false), Acao::Nada);
    }

    #[test]
    fn toast_desligado_e_som_ligado_toca_so_o_som() {
        assert_eq!(decide(false, true), Acao::SoSom);
    }

    #[test]
    fn toast_ligado_com_som_desligado_mostra_so_o_aviso() {
        assert_eq!(decide(true, false), Acao::SoToast);
    }

    #[test]
    fn as_duas_ligadas_mostram_aviso_e_tocam_som() {
        assert_eq!(decide(true, true), Acao::ToastESom);
    }

    #[test]
    fn textos_do_teste_seguem_a_tabela_p13() {
        assert_eq!(resultado_do_teste(Acao::ToastESom, Lang::PtBr), Some("Aviso enviado · som tocado"));
        assert_eq!(resultado_do_teste(Acao::SoToast, Lang::PtBr), Some("Aviso enviado · som desligado"));
        assert_eq!(resultado_do_teste(Acao::SoSom, Lang::PtBr), Some("Aviso desligado · som tocado"));
        assert_eq!(resultado_do_teste(Acao::Nada, Lang::PtBr), Some("Nada a testar: as duas chaves estão desligadas."));
        assert_eq!(resultado_do_teste(Acao::ToastESom, Lang::En), Some("Notification sent · sound played"));
        assert_eq!(resultado_do_teste(Acao::SoSom, Lang::En), Some("Notification off · sound played"));
        assert_eq!(resultado_do_teste(Acao::Nada, Lang::En), Some("Nothing to test: both switches are off."));
        assert_eq!(resultado_do_teste(Acao::SoToast, Lang::En), Some("Notification sent · sound off"));
    }

    #[test]
    fn aplica_nada_nao_chama_saidas() {
        let g = Gravador::default();
        aplica(Acao::Nada, "t", "l", &g);
        assert!(g.chamadas.borrow().is_empty());
    }

    #[test]
    fn aplica_so_som_nao_mostra_aviso() {
        let g = Gravador::default();
        aplica(Acao::SoSom, "t", "l", &g);
        assert_eq!(*g.chamadas.borrow(), vec!["som"]);
    }

    #[test]
    fn aplica_toast_e_som_mostra_antes_de_tocar() {
        let g = Gravador::default();
        aplica(Acao::ToastESom, "Turno concluído", "Claude Code · api", &g);
        assert_eq!(*g.chamadas.borrow(), vec!["toast:Turno concluído|Claude Code · api", "som"]);
    }

    #[test]
    fn aplica_so_toast_nao_toca_som() {
        let g = Gravador::default();
        aplica(Acao::SoToast, "t", "l", &g);
        assert_eq!(*g.chamadas.borrow(), vec!["toast:t|l"]);
    }
}
