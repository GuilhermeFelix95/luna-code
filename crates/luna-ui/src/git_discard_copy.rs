//! Textos do modal de descarte do painel Git (P11, G2.25). Lógica pura, sem GPUI.

use crate::git_ops::{GitFile, CODE_UNTRACKED};
use crate::git_rows::nome_e_pasta;
use crate::git_selection::Alvo;

/// Conteúdo da caixa do modal: contagem de arquivos ou o caminho (quebra, nunca decide largura).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caixa {
    Contagem(String),
    Caminho(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextoDescarte {
    pub titulo: String,
    pub descricao: String,
    pub caixa: Caixa,
    pub confirmar: String,
}

fn plural(n: usize, um: &str, varios: &str) -> String {
    if n == 1 { format!("{n} {um}") } else { format!("{n} {varios}") }
}

/// Monta os textos do modal para o alvo e os arquivos que ele descarta (só Alterações, G2).
pub fn texto_descarte(alvo: &Alvo, arquivos: &[&GitFile], en: bool) -> TextoDescarte {
    let n = arquivos.len();
    let novos = arquivos.iter().filter(|f| f.code == CODE_UNTRACKED).count();
    let so_novos = n > 0 && novos == n;
    let tr = |pt: String, ing: String| if en { ing } else { pt };
    match alvo {
        Alvo::Arquivo { path, .. } => {
            let (nome, _) = nome_e_pasta(path);
            let caixa = Caixa::Caminho(path.clone());
            if so_novos {
                TextoDescarte {
                    titulo: tr(format!("Apagar \"{nome}\"?"), format!("Delete \"{nome}\"?")),
                    descricao: tr(
                        "Apaga permanentemente este arquivo. Não dá para desfazer.".into(),
                        "Permanently deletes this file. This cannot be undone.".into(),
                    ),
                    caixa,
                    confirmar: tr("Apagar".into(), "Delete".into()),
                }
            } else {
                TextoDescarte {
                    titulo: tr(format!("Descartar alterações em \"{nome}\"?"), format!("Discard changes to \"{nome}\"?")),
                    descricao: tr(
                        "Reverte as alterações não preparadas deste arquivo. Não dá para desfazer.".into(),
                        "Reverts the unstaged changes to this file. This cannot be undone.".into(),
                    ),
                    caixa,
                    confirmar: tr("Descartar".into(), "Discard".into()),
                }
            }
        }
        Alvo::Tudo => {
            let contagem = Caixa::Contagem(if en { plural(n, "file", "files") } else { plural(n, "arquivo", "arquivos") });
            if so_novos {
                TextoDescarte {
                    titulo: tr(format!("Apagar {}?", plural(n, "arquivo", "arquivos")), format!("Delete {}?", plural(n, "file", "files"))),
                    descricao: tr(
                        format!("Apaga permanentemente {} não rastreado(s). Não dá para desfazer.", plural(n, "arquivo", "arquivos")),
                        format!("Permanently deletes {} untracked. This cannot be undone.", plural(n, "file", "files")),
                    ),
                    caixa: contagem,
                    confirmar: tr("Apagar".into(), "Delete".into()),
                }
            } else {
                let descricao = if novos > 0 {
                    tr(
                        "Reverte as alterações não preparadas e apaga permanentemente os arquivos não rastreados desta seleção. Não dá para desfazer.".into(),
                        "Reverts the unstaged changes and permanently deletes the untracked files in this selection. This cannot be undone.".into(),
                    )
                } else {
                    tr(
                        "Reverte as alterações não preparadas. Não dá para desfazer.".into(),
                        "Reverts the unstaged changes. This cannot be undone.".into(),
                    )
                };
                TextoDescarte {
                    titulo: tr(format!("Descartar {}?", plural(n, "alteração", "alterações")), format!("Discard {}?", plural(n, "change", "changes"))),
                    descricao,
                    caixa: contagem,
                    confirmar: tr("Descartar tudo".into(), "Discard all".into()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arq(path: &str, code: &str) -> GitFile {
        GitFile { path: path.into(), code: code.into(), staged: false }
    }

    #[test]
    fn tudo_so_com_novos_vira_apagar_com_contagem() {
        let a = [arq("a.txt", "?"), arq("b.txt", "?"), arq("c.txt", "?")];
        let refs: Vec<&GitFile> = a.iter().collect();
        let t = texto_descarte(&Alvo::Tudo, &refs, false);
        assert_eq!(t.titulo, "Apagar 3 arquivos?");
        assert_eq!(t.confirmar, "Apagar");
        assert_eq!(t.caixa, Caixa::Contagem("3 arquivos".into()));
        assert!(t.descricao.contains("não rastreado"));
    }

    #[test]
    fn tudo_misto_vira_descartar_tudo_e_avisa_dos_novos() {
        let a = [arq("a.rs", "M"), arq("b.txt", "?")];
        let refs: Vec<&GitFile> = a.iter().collect();
        let t = texto_descarte(&Alvo::Tudo, &refs, false);
        assert_eq!(t.titulo, "Descartar 2 alterações?");
        assert_eq!(t.confirmar, "Descartar tudo");
        assert!(t.descricao.contains("apaga permanentemente"));
    }

    #[test]
    fn tudo_so_com_rastreados_nao_fala_em_apagar() {
        let a = [arq("a.rs", "M")];
        let refs: Vec<&GitFile> = a.iter().collect();
        let t = texto_descarte(&Alvo::Tudo, &refs, false);
        assert_eq!(t.titulo, "Descartar 1 alteração?");
        assert!(!t.descricao.contains("apaga"));
    }

    #[test]
    fn arquivo_novo_e_arquivo_modificado_usam_o_caminho_e_o_nome() {
        let novo = arq("zz/notas.txt", "?");
        let t = texto_descarte(&Alvo::Arquivo { path: "zz/notas.txt".into(), staged: false }, &[&novo], false);
        assert_eq!(t.titulo, "Apagar \"notas.txt\"?");
        assert_eq!(t.caixa, Caixa::Caminho("zz/notas.txt".into()));
        assert_eq!(t.confirmar, "Apagar");

        let modificado = arq("src/git_row.rs", "M");
        let t = texto_descarte(&Alvo::Arquivo { path: "src/git_row.rs".into(), staged: false }, &[&modificado], false);
        assert_eq!(t.titulo, "Descartar alterações em \"git_row.rs\"?");
        assert_eq!(t.confirmar, "Descartar");
    }

    #[test]
    fn ingles_traduz_titulo_e_botao() {
        let a = [arq("a.txt", "?")];
        let refs: Vec<&GitFile> = a.iter().collect();
        let t = texto_descarte(&Alvo::Tudo, &refs, true);
        assert_eq!(t.titulo, "Delete 1 file?");
        assert_eq!(t.confirmar, "Delete");
    }
}
