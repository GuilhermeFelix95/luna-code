//! Estado do painel Git da sidebar direita. Leituras e comandos rodam fora do thread de UI (`git_ops`);
//! aqui ficam só o estado, a seleção e a coalescência dos refresh (sem GPUI, testável).

use crate::{
    changes::{FileDiffSummary, WorkspaceSnapshot},
    git_ops::{commit_block_reason, DiffJob, DiffTarget, GitFile, GitSnapshot, CODE_UNTRACKED},
    git_selection::{Confirmacao, Recolhidas, Selecao},
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Leitura do estado a rodar em segundo plano (`run`), entregue depois a `finish_refresh`.
pub struct RefreshJob {
    pub root: PathBuf,
    fallback: Arc<WorkspaceSnapshot>,
}

impl RefreshJob {
    pub fn run(&self) -> Result<GitSnapshot, String> {
        crate::git_ops::read_git_snapshot(&self.root, &self.fallback)
    }
}

/// Por que o Commit está desabilitado (P11), na ordem da spec. `Habilitado` = pode commitar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotivoCommit {
    Habilitado,
    /// Carregando, erro ou operação em curso: desabilitado sem motivo (Decisões 13).
    Silencioso,
    NaoRepo,
    Conflitos,
    SemPreparados,
    SemMensagem,
}

impl MotivoCommit {
    pub fn habilitado(self) -> bool {
        self == MotivoCommit::Habilitado
    }
}

#[derive(Default)]
pub struct GitState {
    pub root: Option<PathBuf>,
    pub is_repo: bool,
    pub branch: String,
    /// Preparados, depois alterações, depois conflitos (ordem da lista).
    pub files: Vec<GitFile>,
    pub summaries: Vec<FileDiffSummary>,
    pub selected: Option<(String, bool)>,
    pub diff_lines: Vec<String>,
    pub feedback: Option<String>,
    pub loading: bool,
    pub error: bool,
    /// Já houve uma leitura desta pasta (sem isso, carregando mostra os esqueletos).
    pub carregado: bool,
    /// Commit, push ou sync em curso: o botão de commit fica desabilitado.
    pub operando: bool,
    pub selecao: Selecao,
    pub recolhidas: Recolhidas,
    pub confirmacao: Confirmacao,
    pending: bool,
    snapshot: Arc<WorkspaceSnapshot>,
}

impl GitState {
    /// Troca a pasta. Devolve `true` quando mudou; quem chama deve pedir um refresh.
    pub fn sync_root(&mut self, root: Option<&Path>) -> bool {
        let next = root.map(Path::to_path_buf);
        if self.root == next {
            return false;
        }
        self.root = next;
        self.selected = None;
        self.diff_lines.clear();
        self.feedback = None;
        self.carregado = false;
        self.selecao.limpa();
        self.confirmacao.cancela();
        // Baseline do snapshot local (fora de repositório). Captura síncrona, como antes.
        let mut snapshot = WorkspaceSnapshot::default();
        snapshot.sync_root(root);
        self.snapshot = Arc::new(snapshot);
        true
    }

    /// Pede uma leitura. `Some` = rodar o job em segundo plano e entregar o resultado a `finish_refresh`.
    /// Com leitura em andamento, marca uma nova (pendente) e devolve `None`: nunca empilha.
    pub fn begin_refresh(&mut self) -> Option<RefreshJob> {
        if self.loading {
            self.pending = true;
            return None;
        }
        let Some(root) = self.root.clone() else {
            self.limpa();
            return None;
        };
        self.loading = true;
        Some(RefreshJob { root, fallback: Arc::clone(&self.snapshot) })
    }

    /// Recebe o resultado de uma leitura. Resultado de pasta antiga é descartado. Devolve novo job se havia pendência.
    pub fn finish_refresh(&mut self, root: &Path, res: Result<GitSnapshot, String>) -> Option<RefreshJob> {
        self.loading = false;
        if self.root.as_deref() == Some(root) {
            self.aplica(res);
        } else {
            // A pasta mudou durante a leitura: este resultado é de outra pasta.
            self.pending = true;
        }
        if std::mem::take(&mut self.pending) { self.begin_refresh() } else { None }
    }

    /// Seleciona um arquivo. `Some` = carregar o diff em segundo plano e entregar a `apply_diff`.
    pub fn select_file(&mut self, path: &str, staged: bool) -> Option<DiffJob> {
        self.selected = Some((path.to_string(), staged));
        self.diff_lines.clear();
        if !self.is_repo {
            // Fora de repositório o diff já vem do snapshot local.
            self.copia_diff_do_resumo();
            return None;
        }
        let root = self.root.clone()?;
        Some(DiffJob { root, path: path.to_string(), target: DiffTarget::Selection { staged } })
    }

    /// Jobs de diff a rodar após um refresh: a seleção atual e os blocos expandidos do chat.
    pub fn diff_jobs_apos_refresh(&self, expandidos: &HashSet<String>) -> Vec<DiffJob> {
        if !self.is_repo {
            return Vec::new();
        }
        let Some(root) = self.root.clone() else { return Vec::new() };
        let mut jobs = Vec::new();
        if let Some((path, staged)) = &self.selected {
            jobs.push(DiffJob { root: root.clone(), path: path.clone(), target: DiffTarget::Selection { staged: *staged } });
        }
        jobs.extend(
            self.summaries
                .iter()
                .filter(|s| expandidos.contains(&s.rel_path))
                .map(|s| DiffJob { root: root.clone(), path: s.rel_path.clone(), target: DiffTarget::Summary { untracked: s.code == CODE_UNTRACKED } }),
        );
        jobs
    }

    /// Job do diff de um bloco do cartão de alterações (ao expandir).
    pub fn summary_job(&self, path: &str) -> Option<DiffJob> {
        if !self.is_repo {
            return None;
        }
        let root = self.root.clone()?;
        let resumo = self.summaries.iter().find(|s| s.rel_path == path)?;
        Some(DiffJob { root, path: path.to_string(), target: DiffTarget::Summary { untracked: resumo.code == CODE_UNTRACKED } })
    }

    /// Aplica um diff carregado; ignora se a seleção ou a pasta mudaram enquanto lia.
    pub fn apply_diff(&mut self, job: &DiffJob, lines: Vec<String>) {
        if self.root.as_deref() != Some(job.root.as_path()) {
            return;
        }
        match job.target {
            DiffTarget::Selection { staged } => {
                if self.selected.as_ref().is_some_and(|(p, s)| *p == job.path && *s == staged) {
                    self.diff_lines = lines;
                }
            }
            DiffTarget::Summary { .. } => {
                if let Some(resumo) = self.summaries.iter_mut().find(|s| s.rel_path == job.path) {
                    resumo.diff_lines = lines;
                }
            }
        }
    }

    /// Mensagem do retorno de uma operação (vazio = sem banner).
    pub fn registra_resultado(&mut self, res: Result<String, String>) {
        self.feedback = match res {
            Ok(msg) if msg.is_empty() => None,
            Ok(msg) => Some(msg),
            Err(e) => Some(e),
        };
    }

    /// Trava serial das operações de índice (commit, preparar, despreparar, descartar). `false` = já há uma
    /// em curso: a chamada é recusada e não enfileira.
    pub fn inicia_operacao(&mut self) -> bool {
        if self.operando {
            return false;
        }
        self.operando = true;
        true
    }

    /// Libera a trava. Chamado sempre ao fim da operação, mesmo em erro.
    pub fn termina_operacao(&mut self) {
        self.operando = false;
    }

    /// Mudar a seleção cancela a confirmação de descarte armada (G2).
    pub fn alterna_selecao(&mut self, path: &str, staged: bool) {
        self.selecao.alterna(path, staged);
        self.confirmacao.cancela();
    }

    pub fn limpa_selecao(&mut self) {
        self.selecao.limpa();
        self.confirmacao.cancela();
    }

    /// Preparar, despreparar e descartar ficam bloqueados enquanto commit/push/sync roda (evita corrida no index.lock).
    pub fn pode_alterar_arquivos(&self) -> bool {
        !self.operando
    }

    /// Motivo que desabilita o Commit, pela ordem da spec (P11 e Decisões 13 e 14).
    /// Só a primeira leitura (sem dados) desabilita sem motivo: recarga com dados não pisca o botão.
    pub fn motivo_commit(&self, mensagem: &str) -> MotivoCommit {
        if !self.carregado || self.error || self.operando {
            return MotivoCommit::Silencioso;
        }
        if !self.is_repo {
            return MotivoCommit::NaoRepo;
        }
        let conflitos = self.files.iter().filter(|f| f.code == crate::git_ops::CODE_CONFLICT).count();
        let preparados = self.files.iter().filter(|f| f.staged).count();
        match commit_block_reason(conflitos, preparados, mensagem) {
            None => MotivoCommit::Habilitado,
            Some(_) if conflitos > 0 => MotivoCommit::Conflitos,
            Some(_) if preparados == 0 => MotivoCommit::SemPreparados,
            Some(_) => MotivoCommit::SemMensagem,
        }
    }

    fn aplica(&mut self, res: Result<GitSnapshot, String>) {
        self.carregado = true;
        // Refresh cancela a confirmação de descarte armada (G2).
        self.confirmacao.cancela();
        match res {
            Ok(snap) => {
                self.error = false;
                self.is_repo = snap.is_repo;
                self.branch = snap.branch;
                self.files = snap.staged.into_iter().chain(snap.changes).chain(snap.conflicts).collect();
                self.summaries = snap.summaries;
                self.selecao.poda(&self.files);
                let sumiu = self.selected.as_ref().is_some_and(|(p, s)| !self.files.iter().any(|f| f.path == *p && f.staged == *s));
                if sumiu {
                    self.selected = None;
                    self.diff_lines.clear();
                } else if !self.is_repo {
                    self.copia_diff_do_resumo();
                }
            }
            Err(e) => {
                eprintln!("git: falha ao ler o estado: {e}");
                self.error = true;
                self.limpa_listas();
            }
        }
    }

    fn copia_diff_do_resumo(&mut self) {
        let Some((path, _)) = &self.selected else { return };
        if let Some(found) = self.summaries.iter().find(|s| s.rel_path == *path) {
            self.diff_lines = found.diff_lines.clone();
        }
    }

    fn limpa(&mut self) {
        self.is_repo = false;
        self.error = false;
        self.limpa_listas();
    }

    fn limpa_listas(&mut self) {
        self.branch.clear();
        self.files.clear();
        self.summaries.clear();
        self.diff_lines.clear();
        self.selecao.limpa();
        self.confirmacao.cancela();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_ops::CODE_CONFLICT;
    use crate::git_selection::Alvo;

    fn pasta() -> PathBuf {
        std::env::temp_dir().join("luna-git-panel-inexistente")
    }

    fn arquivo(path: &str, code: &str, staged: bool) -> GitFile {
        GitFile { path: path.into(), code: code.into(), staged }
    }

    fn snap(staged: Vec<GitFile>, changes: Vec<GitFile>, conflicts: Vec<GitFile>) -> GitSnapshot {
        GitSnapshot { is_repo: true, branch: "main".into(), staged, changes, conflicts, summaries: Vec::new() }
    }

    fn com_repo() -> GitState {
        let mut g = GitState::default();
        g.sync_root(Some(&pasta()));
        g
    }

    #[test]
    fn sync_root_reporta_so_quando_muda() {
        let mut g = GitState::default();
        assert!(g.sync_root(Some(&pasta())));
        assert!(!g.sync_root(Some(&pasta())));
        assert!(g.sync_root(None));
    }

    #[test]
    fn begin_sem_pasta_nao_pede_leitura_e_nao_fica_carregando() {
        let mut g = GitState::default();
        assert!(g.begin_refresh().is_none());
        assert!(!g.loading);
    }

    #[test]
    fn refresh_coalesce_no_maximo_uma_pendente() {
        let mut g = com_repo();
        let job = g.begin_refresh().expect("primeira leitura");
        assert!(g.loading);
        assert!(g.begin_refresh().is_none(), "com leitura em andamento não empilha");
        assert!(g.begin_refresh().is_none());
        let proximo = g.finish_refresh(&job.root, Ok(snap(vec![], vec![], vec![])));
        assert!(proximo.is_some(), "a pendência vira UMA nova leitura");
        assert!(g.loading);
        assert!(g.finish_refresh(&job.root, Ok(snap(vec![], vec![], vec![]))).is_none());
        assert!(!g.loading);
    }

    #[test]
    fn resultado_de_pasta_antiga_e_descartado() {
        let mut g = com_repo();
        let antiga = g.begin_refresh().expect("leitura");
        let nova = std::env::temp_dir().join("luna-git-panel-outra");
        assert!(g.sync_root(Some(&nova)));
        let proximo = g.finish_refresh(&antiga.root, Ok(snap(vec![arquivo("x.rs", "M", true)], vec![], vec![])));
        assert!(g.files.is_empty(), "lista de outra pasta não pode aparecer");
        let job = proximo.expect("a pasta nova precisa de leitura");
        assert_eq!(job.root, nova);
    }

    #[test]
    fn erro_de_leitura_marca_erro_e_libera_a_proxima() {
        let mut g = com_repo();
        let job = g.begin_refresh().expect("leitura");
        assert!(g.finish_refresh(&job.root, Err("falha".into())).is_none());
        assert!(g.error);
        assert!(!g.loading);
        assert!(g.files.is_empty());
        assert!(g.begin_refresh().is_some(), "depois do erro uma nova leitura roda");
    }

    #[test]
    fn resultado_ok_limpa_o_erro_e_ordena_preparados_alteracoes_conflitos() {
        let mut g = com_repo();
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Err("falha".into()));
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(
            &job.root,
            Ok(snap(
                vec![arquivo("p.rs", "M", true)],
                vec![arquivo("a.rs", "M", false), arquivo("n.txt", CODE_UNTRACKED, false)],
                vec![arquivo("c.rs", CODE_CONFLICT, false)],
            )),
        );
        assert!(!g.error);
        let caminhos: Vec<&str> = g.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(caminhos, vec!["p.rs", "a.rs", "n.txt", "c.rs"]);
    }

    #[test]
    fn selecao_some_quando_o_arquivo_some() {
        let mut g = com_repo();
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Ok(snap(vec![], vec![arquivo("a.rs", "M", false)], vec![])));
        g.select_file("a.rs", false);
        g.apply_diff(&DiffJob { root: pasta(), path: "a.rs".into(), target: DiffTarget::Selection { staged: false } }, vec!["+x".into()]);
        assert_eq!(g.diff_lines, vec!["+x".to_string()]);
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Ok(snap(vec![], vec![], vec![])));
        assert!(g.selected.is_none());
        assert!(g.diff_lines.is_empty());
    }

    #[test]
    fn select_em_repo_pede_diff_e_so_aplica_na_mesma_selecao() {
        let mut g = com_repo();
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Ok(snap(vec![arquivo("a.rs", "M", true)], vec![arquivo("a.rs", "M", false)], vec![])));
        let pedido = g.select_file("a.rs", true).expect("diff sob demanda");
        assert_eq!(pedido.target, DiffTarget::Selection { staged: true });
        // Seleção trocada antes da leitura terminar: o resultado antigo é ignorado.
        g.select_file("a.rs", false);
        g.apply_diff(&pedido, vec!["+antigo".into()]);
        assert!(g.diff_lines.is_empty());
        let atual = g.select_file("a.rs", false).expect("diff sob demanda");
        g.apply_diff(&atual, vec!["+novo".into()]);
        assert_eq!(g.diff_lines, vec!["+novo".to_string()]);
    }

    #[test]
    fn diff_jobs_apos_refresh_traz_selecao_e_blocos_expandidos() {
        let mut g = com_repo();
        let job = g.begin_refresh().expect("leitura");
        let resumo = |p: &str| FileDiffSummary { name: p.into(), rel_path: p.into(), code: "M".into(), added: 1, removed: 0, diff_lines: vec![] };
        let mut s = snap(vec![], vec![arquivo("a.rs", "M", false), arquivo("b.rs", "M", false)], vec![]);
        s.summaries = vec![resumo("a.rs"), resumo("b.rs")];
        g.finish_refresh(&job.root, Ok(s));
        g.select_file("a.rs", false);
        let expandidos: HashSet<String> = ["b.rs".to_string()].into_iter().collect();
        let jobs = g.diff_jobs_apos_refresh(&expandidos);
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].target, DiffTarget::Selection { staged: false });
        assert_eq!(jobs[1].path, "b.rs");
        assert_eq!(jobs[1].target, DiffTarget::Summary { untracked: false });
    }

    #[test]
    fn registra_resultado_mostra_erro_e_sucesso_sem_banner_vazio() {
        let mut g = GitState::default();
        g.registra_resultado(Ok("Commit criado.".into()));
        assert_eq!(g.feedback.as_deref(), Some("Commit criado."));
        g.registra_resultado(Ok(String::new()));
        assert!(g.feedback.is_none());
        g.registra_resultado(Err("falhou".into()));
        assert_eq!(g.feedback.as_deref(), Some("falhou"));
    }

    fn com_arquivos(staged: Vec<GitFile>, changes: Vec<GitFile>, conflicts: Vec<GitFile>) -> GitState {
        let mut g = com_repo();
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Ok(snap(staged, changes, conflicts)));
        g
    }

    #[test]
    fn motivo_commit_segue_a_ordem_da_spec() {
        let g = com_arquivos(vec![], vec![], vec![arquivo("c.rs", CODE_CONFLICT, false)]);
        assert_eq!(g.motivo_commit(""), MotivoCommit::Conflitos, "conflito vem antes de tudo");
        let g = com_arquivos(vec![], vec![arquivo("a.rs", "M", false)], vec![]);
        assert_eq!(g.motivo_commit("msg"), MotivoCommit::SemPreparados);
        let g = com_arquivos(vec![arquivo("a.rs", "M", true)], vec![], vec![]);
        assert_eq!(g.motivo_commit("  "), MotivoCommit::SemMensagem);
        assert_eq!(g.motivo_commit("feat: x"), MotivoCommit::Habilitado);
        assert!(g.motivo_commit("feat: x").habilitado());
    }

    #[test]
    fn recarga_silenciosa_com_dados_nao_desabilita_o_commit() {
        // Decisão do dono (G2): só a primeira leitura (sem dados) desabilita; recarga não pisca o botão.
        let mut g = com_arquivos(vec![arquivo("a.rs", "M", true)], vec![], vec![]);
        g.loading = true;
        assert_eq!(g.motivo_commit("msg"), MotivoCommit::Habilitado);
    }

    #[test]
    fn primeira_leitura_erro_e_operacao_desabilitam_sem_motivo() {
        let mut g = com_repo();
        g.loading = true;
        assert_eq!(g.motivo_commit("msg"), MotivoCommit::Silencioso, "carregando sem dados");
        let mut g = com_arquivos(vec![arquivo("a.rs", "M", true)], vec![], vec![]);
        g.operando = true;
        assert_eq!(g.motivo_commit("msg"), MotivoCommit::Silencioso, "commit em curso");
        g.operando = false;
        g.error = true;
        assert_eq!(g.motivo_commit("msg"), MotivoCommit::Silencioso, "erro");
    }

    #[test]
    fn operacao_em_curso_bloqueia_preparar_despreparar_e_descartar() {
        // Decisão do dono (G2): enquanto commit/push/sync roda, nenhuma ação de arquivo.
        let mut g = com_arquivos(vec![arquivo("a.rs", "M", true)], vec![], vec![]);
        assert!(g.pode_alterar_arquivos());
        g.operando = true;
        assert!(!g.pode_alterar_arquivos());
    }

    #[test]
    fn motivo_commit_fora_de_repositorio_mostra_o_motivo_proprio() {
        let mut g = com_repo();
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Ok(GitSnapshot { is_repo: false, ..Default::default() }));
        assert_eq!(g.motivo_commit("msg"), MotivoCommit::NaoRepo);
    }

    #[test]
    fn selecao_some_quando_a_linha_some_no_refresh() {
        let mut g = com_arquivos(vec![], vec![arquivo("a.rs", "M", false), arquivo("b.rs", "M", false)], vec![]);
        g.selecao.alterna("a.rs", false);
        g.selecao.alterna("b.rs", false);
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Ok(snap(vec![], vec![arquivo("b.rs", "M", false)], vec![])));
        assert_eq!(g.selecao.len(), 1);
        assert!(g.selecao.contem("b.rs", false));
    }

    #[test]
    fn trava_serial_recusa_segunda_operacao_e_libera_no_fim() {
        let mut g = com_arquivos(vec![arquivo("a.rs", "M", true)], vec![], vec![]);
        assert!(g.inicia_operacao());
        assert!(!g.inicia_operacao(), "clique durante operacao e recusado, nao enfileira");
        assert!(!g.pode_alterar_arquivos());
        g.termina_operacao();
        assert!(g.pode_alterar_arquivos(), "liberada ao terminar");
        assert!(g.inicia_operacao());
    }

    #[test]
    fn alterar_selecao_cancela_a_confirmacao_armada() {
        let mut g = com_arquivos(vec![], vec![arquivo("a.rs", "M", false), arquivo("b.rs", "M", false)], vec![]);
        g.confirmacao.clique(Alvo::Tudo);
        g.alterna_selecao("a.rs", false);
        assert!(g.confirmacao.alvo().is_none(), "mudou a selecao: confirmacao cancelada");
        g.confirmacao.clique(Alvo::Tudo);
        g.limpa_selecao();
        assert!(g.confirmacao.alvo().is_none());
    }

    #[test]
    fn refresh_cancela_a_confirmacao_armada() {
        let mut g = com_arquivos(vec![], vec![arquivo("a.rs", "M", false)], vec![]);
        g.confirmacao.clique(Alvo::Tudo);
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Ok(snap(vec![], vec![arquivo("a.rs", "M", false)], vec![])));
        assert!(g.confirmacao.alvo().is_none());
    }

    #[test]
    fn primeira_leitura_marca_carregado_e_trocar_pasta_zera() {
        let mut g = com_repo();
        assert!(!g.carregado);
        let job = g.begin_refresh().expect("leitura");
        g.finish_refresh(&job.root, Ok(snap(vec![], vec![], vec![])));
        assert!(g.carregado);
        g.sync_root(Some(&std::env::temp_dir().join("luna-git-outra")));
        assert!(!g.carregado, "pasta nova volta a carregar");
    }
}
