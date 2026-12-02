//! Operações do painel Git (P11) sobre o backend de `git_ops`. Tudo roda em segundo plano (`spawn_bg`).
//! Erro vai ao banner de erro do app; sucesso só mostra texto quando a spec define um (commit).

use crate::{
    git_ops::{self, GitFile, CODE_CONFLICT},
    git_selection::{arquivos_do_alvo, caminhos_do_descarte, retorno_descarte, Alvo},
    prefs::Lang,
    LunaApp,
};
use gpui::Context;
use std::path::Path;

/// Ação do botão Commit e do menu (P11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModoCommit {
    Commit,
    Push,
    Sync,
}

/// Com a mensagem commitada e o texto atual: limpa só se ninguém mexeu (compara sem espaços das pontas).
pub fn deve_limpar_mensagem(atual: &str, commitada: &str) -> bool {
    atual.trim() == commitada.trim()
}

/// Traduz os retornos fixos do backend (pt) para inglês. Desconhecido ou pt: devolve o próprio texto.
pub fn traduz_retorno(pt: &str, en: bool) -> String {
    if !en {
        return pt.to_string();
    }
    match pt {
        "Commit criado." => "Commit created.",
        "Commit criado e enviado." => "Commit created and pushed.",
        "Commit criado e sincronizado." => "Commit created and synced.",
        outro => outro,
    }
    .to_string()
}

impl LunaApp {
    /// Roda uma operação do Git em segundo plano (com a trava serial) e relê o estado ao terminar.
    pub(crate) fn git_op(&mut self, cx: &mut Context<Self>, trabalho: impl FnOnce(&Path) -> Result<String, String> + Send + 'static) {
        let Some(root) = self.git_state.root.clone() else { return };
        if !self.git_state.inicia_operacao() {
            return;
        }
        let en = matches!(self.prefs.lang, Lang::En);
        Self::spawn_bg(cx, move || trabalho(&root), move |app, res, cx| {
            app.git_state.termina_operacao();
            match res.and_then(|r| r) {
                Ok(msg) => app.git_state.registra_resultado(Ok(traduz_retorno(&msg, en))),
                Err(e) => {
                    app.git_state.feedback = None;
                    app.mostra_erro_git(e);
                }
            }
            app.refresh_git(cx);
            cx.notify();
        });
    }

    /// Erro do Git vai ao banner de erro do app (P11: "Falhas vão ao banner de erro existente").
    fn mostra_erro_git(&mut self, erro: String) {
        self.state.borrow_mut().banner_error = Some(erro);
    }

    /// Commit, Commit e Push ou Commit e Sync. Só roda se o motivo for "habilitado".
    pub(crate) fn commit_op(&mut self, cx: &mut Context<Self>, modo: ModoCommit) {
        let mensagem = self.git_commit_input.read(cx).text();
        if !self.git_state.motivo_commit(&mensagem).habilitado() {
            return;
        }
        let Some(root) = self.git_state.root.clone() else { return };
        if !self.git_state.inicia_operacao() {
            return;
        }
        self.git_ui.menu_commit = false;
        cx.notify();
        let en = matches!(self.prefs.lang, Lang::En);
        let commitada = mensagem.clone();
        Self::spawn_bg(
            cx,
            move || {
                // Compara o HEAD antes e depois: um commit criado conta mesmo que o push falhe.
                let antes = git_ops::head_commit(&root);
                let res = match modo {
                    ModoCommit::Commit => git_ops::commit(&root, &mensagem),
                    ModoCommit::Push => git_ops::commit_and_push(&root, &mensagem),
                    ModoCommit::Sync => git_ops::commit_and_sync(&root, &mensagem),
                };
                let depois = git_ops::head_commit(&root);
                (res, git_ops::criou_commit(antes.as_deref(), depois.as_deref()))
            },
            move |app, r, cx| {
                app.git_state.termina_operacao();
                match r {
                    Ok((res, criou)) => app.fim_do_commit(res, criou, &commitada, en, cx),
                    Err(e) => app.mostra_erro_git(e),
                }
                app.refresh_git(cx);
                cx.notify();
            },
        );
    }

    /// Fim do commit. A mensagem só é limpa se foi criado o commit e o campo não mudou desde o envio.
    fn fim_do_commit(&mut self, res: Result<String, String>, criou: bool, commitada: &str, en: bool, cx: &mut Context<Self>) {
        if criou {
            let atual = self.git_commit_input.read(cx).text();
            if deve_limpar_mensagem(&atual, commitada) {
                self.git_commit_input.update(cx, |t, cx| t.set_text("", cx));
            }
        }
        match res {
            Ok(msg) => self.git_state.registra_resultado(Ok(traduz_retorno(&msg, en))),
            Err(e) => {
                // Commit feito e push falhou: o retorno é o do commit, o erro vai ao banner.
                let retorno = if criou { traduz_retorno("Commit criado.", en) } else { String::new() };
                self.git_state.registra_resultado(Ok(retorno));
                self.mostra_erro_git(e);
            }
        }
    }

    /// Caminhos de arquivos da lista que o botão em lote age (preparar: não preparados sem conflito).
    fn selecionados(&self, preparado: bool) -> Vec<String> {
        self.git_state
            .files
            .iter()
            .filter(|f| f.staged == preparado && f.code != CODE_CONFLICT)
            .filter(|f| self.git_state.selecao.contem(&f.path, f.staged))
            .map(|f| f.path.clone())
            .collect()
    }

    /// `Preparar (N)` da barra de lote.
    pub(crate) fn lote_preparar(&mut self, cx: &mut Context<Self>) {
        if !self.git_state.pode_alterar_arquivos() {
            return;
        }
        let caminhos = self.selecionados(false);
        self.git_state.limpa_selecao();
        self.git_op(cx, move |root| git_ops::por_lotes(&caminhos, |l| git_ops::stage(root, l)).map(|_| String::new()));
    }

    /// `Despreparar (N)` da barra de lote.
    pub(crate) fn lote_despreparar(&mut self, cx: &mut Context<Self>) {
        if !self.git_state.pode_alterar_arquivos() {
            return;
        }
        let caminhos = self.selecionados(true);
        self.git_state.limpa_selecao();
        self.git_op(cx, move |root| git_ops::por_lotes(&caminhos, |l| git_ops::unstage(root, l)).map(|_| String::new()));
    }

    /// `Preparar`, de um arquivo (linha) ou da seção Alterações (`Preparar todos`). Só os caminhos recebidos:
    /// nunca `git add -A`, para não pegar arquivo criado depois da lista exibida nem resolver conflito.
    pub(crate) fn prepara_caminhos(&mut self, caminhos: Vec<String>, cx: &mut Context<Self>) {
        if !self.git_state.pode_alterar_arquivos() {
            return;
        }
        self.git_state.confirmacao.cancela();
        self.git_op(cx, move |root| git_ops::por_lotes(&caminhos, |l| git_ops::stage(root, l)).map(|_| String::new()));
    }

    /// `Despreparar`, de um arquivo ou de todos da seção Preparadas.
    pub(crate) fn despreparar_caminhos(&mut self, caminhos: Vec<String>, cx: &mut Context<Self>) {
        if !self.git_state.pode_alterar_arquivos() {
            return;
        }
        self.git_op(cx, move |root| git_ops::por_lotes(&caminhos, |l| git_ops::unstage(root, l)).map(|_| String::new()));
    }

    /// Executa o descarte de um alvo (já confirmado com o segundo clique).
    pub(crate) fn descarta_alvo(&mut self, alvo: &Alvo, cx: &mut Context<Self>) {
        if !self.git_state.pode_alterar_arquivos() {
            return;
        }
        let arquivos: Vec<GitFile> = arquivos_do_alvo(&self.git_state.files, alvo).into_iter().cloned().collect();
        let refs: Vec<&GitFile> = arquivos.iter().collect();
        let (rastreados, nao_rastreados) = caminhos_do_descarte(&refs);
        // Retorno da última ação (rodapé), com os textos do G1 e as traduções da tabela de P11.
        let en = matches!(self.prefs.lang, Lang::En);
        let retorno = retorno_descarte(!rastreados.is_empty(), !nao_rastreados.is_empty(), en);
        self.git_op(cx, move |root| {
            git_ops::por_lotes(&rastreados, |l| git_ops::discard_tracked(root, l))?;
            git_ops::por_lotes(&nao_rastreados, |l| git_ops::discard_untracked(root, l))?;
            Ok(retorno)
        });
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mensagem_so_e_limpa_se_nao_foi_editada_depois_do_commit() {
        assert!(deve_limpar_mensagem("feat: x\n", "feat: x"), "mesma mensagem, espacos das pontas ignorados");
        assert!(!deve_limpar_mensagem("feat: x e mais", "feat: x"), "usuario digitou durante o commit");
        assert!(!deve_limpar_mensagem("", "feat: x"));
    }

    #[test]
    fn retornos_do_commit_seguem_o_idioma() {
        assert_eq!(traduz_retorno("Commit criado.", false), "Commit criado.");
        assert_eq!(traduz_retorno("Commit criado.", true), "Commit created.");
        assert_eq!(traduz_retorno("Commit criado e enviado.", true), "Commit created and pushed.");
        assert_eq!(traduz_retorno("Commit criado e sincronizado.", true), "Commit created and synced.");
        assert_eq!(traduz_retorno("Falha no push: x", true), "Falha no push: x", "erro nao e traduzido aqui");
    }
}
