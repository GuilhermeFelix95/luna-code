//! Modelo puro das linhas do painel Git (P11): seções, nome/pasta/extensão, letra de status e a
//! lista achatada que a lista virtualizada consome. Sem GPUI.

use crate::{
    git_ops::{GitFile, CODE_CONFLICT, CODE_UNTRACKED},
    git_selection::Recolhidas,
};

/// Seções do painel, na ordem da tela. Conflitos só aparece quando há conflito.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Secao {
    Preparadas,
    Alteracoes,
    Conflitos,
}

impl Secao {
    pub const ORDEM: [Secao; 3] = [Secao::Preparadas, Secao::Alteracoes, Secao::Conflitos];
}

/// Seção de um arquivo: preparado vai a Preparadas; conflito a Conflitos; o resto a Alterações.
pub fn secao_de(f: &GitFile) -> Secao {
    if f.staged {
        Secao::Preparadas
    } else if f.code == CODE_CONFLICT {
        Secao::Conflitos
    } else {
        Secao::Alteracoes
    }
}

/// Uma linha da lista virtualizada.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fila {
    Cabecalho { secao: Secao, total: usize },
    /// Índice em `GitState::files`.
    Arquivo(usize),
}

/// Monta a lista achatada: cabeçalhos e linhas das seções abertas.
pub fn filas(files: &[GitFile], recolhidas: &Recolhidas) -> Vec<Fila> {
    let mut out = Vec::with_capacity(files.len() + Secao::ORDEM.len());
    for secao in Secao::ORDEM {
        let indices: Vec<usize> = (0..files.len()).filter(|&i| secao_de(&files[i]) == secao).collect();
        if secao == Secao::Conflitos && indices.is_empty() {
            continue;
        }
        out.push(Fila::Cabecalho { secao, total: indices.len() });
        if recolhidas.esta(secao) {
            continue;
        }
        for i in indices {
            out.push(Fila::Arquivo(i));
        }
    }
    out
}

/// Caminhos exibidos numa seção, na ordem da lista atual. Preparar todos usa só estes (G2).
pub fn caminhos_da_secao(files: &[GitFile], secao: Secao) -> Vec<String> {
    files.iter().filter(|f| secao_de(f) == secao).map(|f| f.path.clone()).collect()
}

/// Índice dentro da lista nova: mantém o item do topo, ou o último se a lista encolheu.
pub fn ix_clampado(ix: usize, total: usize) -> usize {
    ix.min(total.saturating_sub(1))
}

/// Separa o caminho em (nome, pasta). A pasta não tem barra final e fica vazia na raiz.
pub fn nome_e_pasta(caminho: &str) -> (&str, &str) {
    match caminho.rfind(['/', '\\']) {
        Some(i) => (&caminho[i + 1..], &caminho[..i]),
        None => (caminho, ""),
    }
}

/// Badge de tipo: os dois primeiros caracteres da extensão em maiúsculas; `··` sem extensão.
/// Arquivo que começa com ponto (`.gitignore`) não tem extensão.
pub fn badge_extensao(nome: &str) -> String {
    match nome.rsplit_once('.') {
        Some((base, ext)) if !base.is_empty() && !ext.is_empty() => ext.chars().take(2).flat_map(char::to_uppercase).collect(),
        _ => "··".to_string(),
    }
}

/// Letra mostrada na linha. O Git usa `?` para não rastreado; o painel mostra `U` (P11).
pub fn letra_status(code: &str) -> &str {
    if code == CODE_UNTRACKED { "U" } else { code }
}

/// Tooltip da letra de status (pt, en). `None` para códigos fora de P11.
pub fn tooltip_status(letra: &str) -> Option<(&'static str, &'static str)> {
    match letra {
        "M" => Some(("Modificado", "Modified")),
        "A" => Some(("Adicionado", "Added")),
        "D" => Some(("Excluído", "Deleted")),
        "R" => Some(("Renomeado", "Renamed")),
        "U" => Some(("Não rastreado", "Untracked")),
        "C" => Some(("Conflito", "Conflict")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_ops::CODE_CONFLICT;

    fn arq(path: &str, code: &str, staged: bool) -> GitFile {
        GitFile { path: path.into(), code: code.into(), staged }
    }

    #[test]
    fn caminhos_da_secao_alteracoes_nao_traz_conflito() {
        // Preparar todos (G2): só os caminhos exibidos em Alterações; conflito fica de fora.
        let files = vec![arq("p.rs", "M", true), arq("a.rs", "M", false), arq("c.rs", CODE_CONFLICT, false)];
        assert_eq!(caminhos_da_secao(&files, Secao::Alteracoes), vec!["a.rs".to_string()]);
        assert_eq!(caminhos_da_secao(&files, Secao::Conflitos), vec!["c.rs".to_string()]);
    }

    #[test]
    fn ix_clampado_fica_dentro_da_lista_nova() {
        assert_eq!(ix_clampado(0, 0), 0);
        assert_eq!(ix_clampado(7, 10), 7, "dentro: mantem");
        assert_eq!(ix_clampado(12, 10), 9, "acima do fim: ultimo item");
        assert_eq!(ix_clampado(3, 1), 0);
    }

    #[test]
    fn nome_e_pasta_separa_no_ultimo_separador() {
        assert_eq!(nome_e_pasta("src/ui/git.rs"), ("git.rs", "src/ui"));
        assert_eq!(nome_e_pasta("src\\ui\\git.rs"), ("git.rs", "src\\ui"));
        assert_eq!(nome_e_pasta("README.md"), ("README.md", ""));
        assert_eq!(nome_e_pasta("a/b"), ("b", "a"));
    }

    #[test]
    fn badge_usa_dois_caracteres_em_maiusculas() {
        assert_eq!(badge_extensao("main.rs"), "RS");
        assert_eq!(badge_extensao("lib.TSX"), "TS");
        assert_eq!(badge_extensao("archive.tar.gz"), "GZ");
        assert_eq!(badge_extensao("notas.é"), "É");
    }

    #[test]
    fn badge_sem_extensao_e_dois_pontos_medios() {
        assert_eq!(badge_extensao("Makefile"), "··");
        assert_eq!(badge_extensao(".gitignore"), "··");
        assert_eq!(badge_extensao("trailing."), "··");
    }

    #[test]
    fn letra_mapeia_nao_rastreado_para_u() {
        assert_eq!(letra_status("?"), "U");
        assert_eq!(letra_status("M"), "M");
        assert_eq!(letra_status("C"), "C");
    }

    #[test]
    fn tooltip_segue_os_textos_da_spec() {
        assert_eq!(tooltip_status("U"), Some(("Não rastreado", "Untracked")));
        assert_eq!(tooltip_status("C"), Some(("Conflito", "Conflict")));
        assert_eq!(tooltip_status("T"), None);
    }

    #[test]
    fn secao_de_classifica_por_preparo_e_conflito() {
        assert_eq!(secao_de(&arq("a", "M", true)), Secao::Preparadas);
        assert_eq!(secao_de(&arq("b", "?", false)), Secao::Alteracoes);
        assert_eq!(secao_de(&arq("c", CODE_CONFLICT, false)), Secao::Conflitos);
    }

    #[test]
    fn filas_omite_conflitos_quando_nao_ha() {
        let files = vec![arq("p", "M", true), arq("a", "M", false)];
        let f = filas(&files, &Recolhidas::default());
        assert_eq!(
            f,
            vec![
                Fila::Cabecalho { secao: Secao::Preparadas, total: 1 },
                Fila::Arquivo(0),
                Fila::Cabecalho { secao: Secao::Alteracoes, total: 1 },
                Fila::Arquivo(1),
            ]
        );
    }

    #[test]
    fn filas_mostra_conflitos_por_ultimo_e_seção_vazia_com_contagem_zero() {
        let files = vec![arq("c", CODE_CONFLICT, false)];
        let f = filas(&files, &Recolhidas::default());
        assert_eq!(f[0], Fila::Cabecalho { secao: Secao::Preparadas, total: 0 });
        assert_eq!(f[1], Fila::Cabecalho { secao: Secao::Alteracoes, total: 0 });
        assert_eq!(f[2], Fila::Cabecalho { secao: Secao::Conflitos, total: 1 });
        assert_eq!(f[3], Fila::Arquivo(0));
    }

    #[test]
    fn filas_seção_recolhida_esconde_linhas_e_mantem_cabecalho() {
        let files = vec![arq("a", "M", false)];
        let mut r = Recolhidas::default();
        r.alterna(Secao::Alteracoes);
        let f = filas(&files, &r);
        // Preparadas (vazia, sem linhas) e Alterações (recolhida): só os dois cabeçalhos.
        assert_eq!(f.len(), 2);
        assert_eq!(f[1], Fila::Cabecalho { secao: Secao::Alteracoes, total: 1 });
    }
}
