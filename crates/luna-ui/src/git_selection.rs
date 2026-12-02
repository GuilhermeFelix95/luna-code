//! Estado de interação do painel Git (P11), sem GPUI: seleção múltipla (Ctrl+clique), seções
//! recolhidas e a confirmação de descarte de um alvo por vez.

use crate::{
    git_ops::{GitFile, CODE_UNTRACKED},
    git_rows::{secao_de, Secao},
};
use std::collections::HashSet;

/// Linha selecionada: `(caminho, preparado)`. O mesmo arquivo pode aparecer nas duas seções.
pub type Chave = (String, bool);

#[derive(Default, Debug)]
pub struct Selecao(HashSet<Chave>);

impl Selecao {
    /// Ctrl+clique: adiciona ou remove a linha.
    pub fn alterna(&mut self, path: &str, staged: bool) {
        let chave = (path.to_string(), staged);
        if !self.0.remove(&chave) {
            self.0.insert(chave);
        }
    }

    pub fn contem(&self, path: &str, staged: bool) -> bool {
        self.0.contains(&(path.to_string(), staged))
    }

    pub fn limpa(&mut self) {
        self.0.clear();
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Chaves no formato de `git_ops::batch_counts`.
    pub fn chaves(&self) -> Vec<Chave> {
        self.0.iter().cloned().collect()
    }

    /// Remove as linhas que sumiram da lista (arquivo preparado, descartado ou resolvido).
    pub fn poda(&mut self, files: &[GitFile]) {
        self.0.retain(|(p, s)| files.iter().any(|f| f.path == *p && f.staged == *s));
    }
}

/// Seções recolhidas. Todas começam abertas.
#[derive(Default, Debug)]
pub struct Recolhidas(HashSet<Secao>);

impl Recolhidas {
    pub fn alterna(&mut self, secao: Secao) {
        if !self.0.remove(&secao) {
            self.0.insert(secao);
        }
    }

    pub fn esta(&self, secao: Secao) -> bool {
        self.0.contains(&secao)
    }
}

/// O que um descarte afeta: um arquivo (linha) ou a seção Alterações inteira (`Descartar tudo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Alvo {
    Arquivo { path: String, staged: bool },
    Tudo,
}

/// Confirmação pendente de descarte. Só um alvo por vez: o primeiro clique arma, o segundo executa.
#[derive(Default, Debug)]
pub struct Confirmacao(Option<Alvo>);

impl Confirmacao {
    /// Clique num botão de descarte. `true` = segundo clique no mesmo alvo: executar agora.
    /// Outro alvo troca a confirmação armada.
    pub fn clique(&mut self, alvo: Alvo) -> bool {
        if self.0.as_ref() == Some(&alvo) {
            self.0 = None;
            true
        } else {
            self.0 = Some(alvo);
            false
        }
    }

    /// Cancela a confirmação (ex.: ação de Preparar).
    pub fn cancela(&mut self) {
        self.0 = None;
    }

    pub fn alvo(&self) -> Option<&Alvo> {
        self.0.as_ref()
    }

    pub fn esta_em(&self, alvo: &Alvo) -> bool {
        self.0.as_ref() == Some(alvo)
    }

    /// Sair do hover do próprio alvo cancela a confirmação; outro alvo não é afetado.
    pub fn cancela_se_em(&mut self, alvo: &Alvo) {
        if self.esta_em(alvo) {
            self.0 = None;
        }
    }
}

/// Arquivos que o alvo descarta. Só Alterações: nunca Preparadas nem Conflitos.
pub fn arquivos_do_alvo<'a>(files: &'a [GitFile], alvo: &Alvo) -> Vec<&'a GitFile> {
    files
        .iter()
        .filter(|f| secao_de(f) == Secao::Alteracoes)
        .filter(|f| match alvo {
            Alvo::Tudo => true,
            Alvo::Arquivo { path, staged } => f.path == *path && f.staged == *staged,
        })
        .collect()
}

/// Retorno da última ação de descarte (rodapé, P11 + decisão do dono). Usa os textos já existentes do G1.
pub fn retorno_descarte(rastreados: bool, nao_rastreados: bool, en: bool) -> String {
    [(rastreados, "Alterações descartadas.", "Changes discarded."), (nao_rastreados, "Arquivos não rastreados apagados.", "Untracked files deleted.")]
        .into_iter()
        .filter(|(feito, _, _)| *feito)
        .map(|(_, pt, ingles)| if en { ingles } else { pt })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Separa o que um descarte apaga: (rastreados, não rastreados). Não rastreado só some com confirmação (Decisões 16).
pub fn caminhos_do_descarte(arquivos: &[&GitFile]) -> (Vec<String>, Vec<String>) {
    let mut rastreados = Vec::new();
    let mut nao_rastreados = Vec::new();
    for f in arquivos {
        if f.code == CODE_UNTRACKED {
            nao_rastreados.push(f.path.clone());
        } else {
            rastreados.push(f.path.clone());
        }
    }
    (rastreados, nao_rastreados)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_ops::CODE_CONFLICT;

    #[test]
    fn retorno_do_descarte_segue_o_que_foi_apagado() {
        assert_eq!(retorno_descarte(true, false, false), "Alterações descartadas.");
        assert_eq!(retorno_descarte(false, true, false), "Arquivos não rastreados apagados.");
        assert_eq!(retorno_descarte(true, true, false), "Alterações descartadas. Arquivos não rastreados apagados.");
        assert_eq!(retorno_descarte(false, false, false), "");
        assert_eq!(retorno_descarte(true, true, true), "Changes discarded. Untracked files deleted.");
    }

    #[test]
    fn caminhos_do_descarte_separa_rastreados_de_nao_rastreados() {
        let a = arq("a.rs", "M", false);
        let n = arq("n.txt", CODE_UNTRACKED, false);
        let (rastreados, nao) = caminhos_do_descarte(&[&a, &n]);
        assert_eq!(rastreados, vec!["a.rs".to_string()]);
        assert_eq!(nao, vec!["n.txt".to_string()]);
    }

    fn arq(path: &str, code: &str, staged: bool) -> GitFile {
        GitFile { path: path.into(), code: code.into(), staged }
    }

    #[test]
    fn ctrl_clique_alterna_a_linha() {
        let mut s = Selecao::default();
        s.alterna("a.rs", false);
        assert!(s.contem("a.rs", false));
        s.alterna("a.rs", false);
        assert!(s.is_empty());
    }

    #[test]
    fn mesmo_arquivo_preparado_e_nao_preparado_sao_linhas_distintas() {
        let mut s = Selecao::default();
        s.alterna("a.rs", true);
        assert!(s.contem("a.rs", true));
        assert!(!s.contem("a.rs", false));
    }

    #[test]
    fn poda_remove_linhas_que_sumiram() {
        let mut s = Selecao::default();
        s.alterna("a.rs", false);
        s.alterna("b.rs", false);
        s.poda(&[arq("a.rs", "M", false)]);
        assert_eq!(s.len(), 1);
        assert!(s.contem("a.rs", false));
    }

    #[test]
    fn limpa_esvazia_a_selecao() {
        let mut s = Selecao::default();
        s.alterna("a.rs", false);
        s.limpa();
        assert!(s.is_empty());
    }

    #[test]
    fn secao_recolhe_e_expande() {
        let mut r = Recolhidas::default();
        assert!(!r.esta(Secao::Alteracoes));
        r.alterna(Secao::Alteracoes);
        assert!(r.esta(Secao::Alteracoes));
        r.alterna(Secao::Alteracoes);
        assert!(!r.esta(Secao::Alteracoes));
    }

    #[test]
    fn confirmacao_exige_dois_cliques_no_mesmo_alvo() {
        let mut c = Confirmacao::default();
        let a = Alvo::Arquivo { path: "a.rs".into(), staged: false };
        assert!(!c.clique(a.clone()), "primeiro clique só arma");
        assert!(c.clique(a.clone()), "segundo clique executa");
        assert!(c.alvo().is_none());
    }

    #[test]
    fn so_um_alvo_fica_em_confirmacao_por_vez() {
        let mut c = Confirmacao::default();
        let a = Alvo::Arquivo { path: "a.rs".into(), staged: false };
        c.clique(a.clone());
        assert!(!c.clique(Alvo::Tudo), "outro alvo arma de novo, não executa");
        assert!(c.esta_em(&Alvo::Tudo));
        assert!(!c.esta_em(&a), "o alvo anterior perde a confirmação");
    }

    #[test]
    fn cancela_soltam_a_confirmacao() {
        let mut c = Confirmacao::default();
        c.clique(Alvo::Tudo);
        c.cancela();
        assert!(c.alvo().is_none());
    }

    #[test]
    fn saida_do_hover_so_cancela_o_proprio_alvo() {
        // Confirmação armada some ao sair da linha/seção dela; outro alvo não é afetado.
        let mut c = Confirmacao::default();
        let a = Alvo::Arquivo { path: "a.rs".into(), staged: false };
        c.clique(a.clone());
        c.cancela_se_em(&Alvo::Tudo);
        assert!(c.esta_em(&a), "saiu de outra seção: continua armada");
        c.cancela_se_em(&a);
        assert!(c.alvo().is_none());
    }

    #[test]
    fn descarte_tudo_so_pega_alteracoes() {
        let files = vec![arq("p.rs", "M", true), arq("a.rs", "M", false), arq("n.txt", CODE_UNTRACKED, false), arq("c.rs", CODE_CONFLICT, false)];
        let alvo = arquivos_do_alvo(&files, &Alvo::Tudo);
        let caminhos: Vec<&str> = alvo.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(caminhos, vec!["a.rs", "n.txt"]);
    }

    #[test]
    fn descarte_de_um_arquivo_respeita_o_preparo() {
        let files = vec![arq("a.rs", "M", true), arq("a.rs", "M", false)];
        let alvo = arquivos_do_alvo(&files, &Alvo::Arquivo { path: "a.rs".into(), staged: false });
        assert_eq!(alvo.len(), 1);
        assert!(!alvo[0].staged);
    }
}
