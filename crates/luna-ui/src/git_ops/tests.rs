use super::*;
use std::{
    fs,
    panic::{self, AssertUnwindSafe},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

/// Limite de tempo de cada teste que inicia `git` (um teste travado não pode prender a suíte).
const LIMITE: Duration = Duration::from_secs(60);
static CONTADOR: AtomicUsize = AtomicUsize::new(0);

fn proximo_nome(nome: &str) -> String {
    format!("luna-git-{nome}-{}-{}", std::process::id(), CONTADOR.fetch_add(1, Ordering::SeqCst))
}

fn git_disponivel() -> bool {
    Command::new("git").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// Pula o teste com mensagem clara quando `git` não está instalado.
macro_rules! exige_git {
    () => {
        if !git_disponivel() {
            eprintln!("teste pulado: `git` não encontrado no PATH");
            return;
        }
    };
}

/// Executa `f` numa thread e falha se passar de `LIMITE`. Propaga o pânico de `f`.
fn com_limite(nome: &str, f: impl FnOnce() + Send + 'static) {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let r = panic::catch_unwind(AssertUnwindSafe(f));
        let _ = tx.send(r);
    });
    match rx.recv_timeout(LIMITE) {
        Ok(Ok(())) => {}
        Ok(Err(p)) => panic::resume_unwind(p),
        Err(_) => panic!("{nome}: passou do limite de {LIMITE:?}"),
    }
}

fn rodar_git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").args(args).current_dir(dir).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Diretório temporário removido ao sair de escopo.
struct Pasta(PathBuf);

impl Drop for Pasta {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Repositório de trabalho temporário, na branch `main`, com identidade local e sem hooks.
struct Repo {
    pasta: Pasta,
}

impl Repo {
    fn novo(nome: &str) -> Repo {
        let dir = std::env::temp_dir().join(proximo_nome(nome));
        fs::create_dir_all(&dir).expect("criar diretório temporário");
        let repo = Repo { pasta: Pasta(dir) };
        repo.git(&["init", "-q"]);
        repo.git(&["symbolic-ref", "HEAD", "refs/heads/main"]);
        repo.git(&["config", "user.name", "Teste Luna"]);
        repo.git(&["config", "user.email", "teste@luna.invalid"]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        // Independe da config global (no Windows, autocrlf converte LF em CRLF no checkout).
        repo.git(&["config", "core.autocrlf", "false"]);
        repo.git(&["config", "core.hooksPath", "sem-hooks"]);
        repo
    }

    /// Repositório com um commit inicial de `a.txt` (3 linhas).
    fn com_commit_inicial(nome: &str) -> Repo {
        let repo = Repo::novo(nome);
        repo.escreve("a.txt", "um\ndois\ntres\n");
        repo.git(&["add", "a.txt"]);
        repo.git(&["commit", "-q", "-m", "inicial"]);
        repo
    }

    fn dir(&self) -> &Path {
        &self.pasta.0
    }

    fn escreve(&self, rel: &str, conteudo: &str) {
        fs::write(self.dir().join(rel), conteudo).expect("escrever arquivo de teste");
    }

    fn git(&self, args: &[&str]) -> String {
        rodar_git(self.dir(), args).unwrap_or_else(|e| panic!("git {args:?} falhou: {e}"))
    }
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn arquivo(path: &str, code: &str, staged: bool) -> GitFile {
    GitFile { path: path.into(), code: code.into(), staged }
}

fn caminhos(v: &[GitFile]) -> Vec<(&str, &str)> {
    v.iter().map(|f| (f.path.as_str(), f.code.as_str())).collect()
}

// ---------- funções puras ----------

#[test]
fn parse_status_separa_preparados_alteracoes_e_conflitos() {
    // Formato `-z`: "XY caminho\0", e renomeações trazem a origem em registro próprio.
    let raw = "M  a.rs\0 M b.rs\0MM c.rs\0?? novo.txt\0UU conf.rs\0R  novo.rs\0antigo.rs\0";
    let (staged, changes, conflicts) = parse_status(raw);
    assert_eq!(caminhos(&staged), vec![("a.rs", "M"), ("c.rs", "M"), ("novo.rs", "R")]);
    assert_eq!(caminhos(&changes), vec![("b.rs", "M"), ("c.rs", "M"), ("novo.txt", "?")]);
    assert_eq!(caminhos(&conflicts), vec![("conf.rs", "C")]);
    assert!(staged.iter().all(|f| f.staged));
    assert!(changes.iter().all(|f| !f.staged));
    assert!(conflicts.iter().all(|f| !f.staged));
}

#[test]
fn parse_status_aceita_caminho_com_espaco_e_acento() {
    let (staged, changes, _) = parse_status("M  pasta/meu arquivo é.txt\0?? ação.md\0");
    assert_eq!(staged[0].path, "pasta/meu arquivo é.txt");
    assert_eq!(changes[0].path, "ação.md");
}

#[test]
fn is_conflict_reconhece_exatamente_os_sete_pares() {
    let esperados = ["UU", "AA", "DD", "AU", "UA", "DU", "UD"];
    for x in " MADRCU?!".chars() {
        for y in " MADRCU?!".chars() {
            let par: String = [x, y].iter().collect();
            assert_eq!(is_conflict(x, y), esperados.contains(&par.as_str()), "par {par:?}");
        }
    }
}

#[test]
fn validate_rel_paths_rejeita_caminho_fora_do_repo() {
    let casos: [&[&str]; 8] = [&[], &[""], &[".."], &["../x"], &["a/../b"], &["."], &["/abs/x"], &["a.txt", "../b"]];
    for ruim in casos {
        assert!(validate_rel_paths(&s(ruim)).is_err(), "deveria rejeitar {ruim:?}");
    }
    assert!(validate_rel_paths(&s(&["src/a.rs", "a b/c é.txt"])).is_ok());
}

#[test]
fn commit_block_reason_segue_a_ordem_da_spec() {
    assert_eq!(commit_block_reason(1, 0, ""), Some("Resolva os conflitos antes de commitar"));
    assert_eq!(commit_block_reason(0, 0, ""), Some("Prepare ao menos um arquivo"));
    assert_eq!(commit_block_reason(0, 1, "   "), Some("Escreva a mensagem do commit"));
    assert_eq!(commit_block_reason(0, 1, "feat: algo"), None);
}

#[test]
fn batch_counts_prepara_so_nao_preparados_sem_conflito() {
    let files = vec![
        arquivo("a.rs", "M", false),
        arquivo("b.rs", "M", true),
        arquivo("c.rs", "C", false),
        arquivo("d.txt", "?", false),
    ];
    let sel = vec![
        ("a.rs".to_string(), false),
        ("b.rs".to_string(), true),
        ("c.rs".to_string(), false),
        ("d.txt".to_string(), false),
        ("fora.rs".to_string(), false),
    ];
    assert_eq!(batch_counts(&sel, &files), (2, 1));
}

#[test]
fn push_e_pull_nunca_usam_forca() {
    let args: Vec<&str> = push_args().iter().chain(pull_args()).copied().collect();
    for a in &args {
        assert!(!a.contains("force"), "argumento proibido: {a}");
        assert!(*a != "-f" && !a.starts_with('+') && *a != "--mirror" && *a != "--delete", "argumento proibido: {a}");
    }
    assert!(push_args().contains(&"push"));
    assert!(pull_args().contains(&"--ff-only"));
}

// ---------- leitura do estado (Git real) ----------

#[test]
fn snapshot_le_branch_e_status_de_repositorio_real() {
    exige_git!();
    com_limite("snapshot", || {
        let repo = Repo::com_commit_inicial("snap");
        repo.escreve("a.txt", "um\nDOIS\ntres\nquatro\n"); // M não preparado (+2 -1)
        repo.escreve("novo.txt", "x\ny\n"); // ?? (não rastreado)
        repo.escreve("prep.txt", "p\n");
        repo.git(&["add", "prep.txt"]); // A preparado (+1)
        let snap = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("ler snapshot");
        assert!(snap.is_repo);
        assert_eq!(snap.branch, "main");
        assert_eq!(caminhos(&snap.staged), vec![("prep.txt", "A")]);
        assert_eq!(caminhos(&snap.changes), vec![("a.txt", "M"), ("novo.txt", "?")]);
        assert!(snap.conflicts.is_empty());
        let a = snap.summaries.iter().find(|s| s.rel_path == "a.txt").expect("resumo de a.txt");
        assert_eq!((a.added, a.removed), (2, 1));
        let novo = snap.summaries.iter().find(|s| s.rel_path == "novo.txt").expect("resumo de novo.txt");
        assert_eq!(novo.added, 2, "não rastreado conta as linhas do arquivo");
        let prep = snap.summaries.iter().find(|s| s.rel_path == "prep.txt").expect("resumo de prep.txt");
        assert_eq!((prep.added, prep.removed), (1, 0));
        assert!(snap.summaries.iter().all(|s| s.diff_lines.is_empty()), "diff não entra no snapshot");
    });
}

#[test]
fn snapshot_mostra_arquivo_removido_como_d() {
    exige_git!();
    com_limite("snapshot-d", || {
        let repo = Repo::com_commit_inicial("snap-d");
        fs::remove_file(repo.dir().join("a.txt")).expect("apagar");
        let snap = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("ler snapshot");
        assert_eq!(caminhos(&snap.changes), vec![("a.txt", "D")]);
        assert_eq!(snap.summaries[0].removed, 3);
    });
}

#[test]
fn snapshot_detecta_conflito_de_merge_real() {
    exige_git!();
    com_limite("conflito", || {
        let repo = Repo::com_commit_inicial("conflito");
        repo.git(&["checkout", "-q", "-b", "outra"]);
        repo.escreve("a.txt", "outra versão\n");
        repo.git(&["commit", "-q", "-am", "outra"]);
        repo.git(&["checkout", "-q", "main"]);
        repo.escreve("a.txt", "main versão\n");
        repo.git(&["commit", "-q", "-am", "main"]);
        assert!(rodar_git(repo.dir(), &["merge", "outra"]).is_err(), "o merge deveria conflitar");
        let snap = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("ler snapshot");
        assert_eq!(caminhos(&snap.conflicts), vec![("a.txt", CODE_CONFLICT)]);
        assert!(snap.staged.is_empty());
        assert!(snap.changes.is_empty(), "conflito não entra em alterações");
    });
}

#[test]
fn snapshot_fora_de_repositorio_usa_o_snapshot_local() {
    com_limite("fallback", || {
        let pasta = Pasta(std::env::temp_dir().join(proximo_nome("sem-git")));
        fs::create_dir_all(&pasta.0).expect("criar pasta");
        fs::write(pasta.0.join("x.txt"), "antes\n").expect("escrever");
        let mut fallback = WorkspaceSnapshot::default();
        fallback.sync_root(Some(&pasta.0));
        fs::write(pasta.0.join("x.txt"), "depois\n").expect("alterar");
        let snap = read_git_snapshot(&pasta.0, &fallback).expect("fallback não erra");
        assert!(!snap.is_repo);
        assert!(snap.staged.is_empty());
        assert_eq!(caminhos(&snap.changes), vec![("x.txt", "M")]);
        assert_eq!(snap.summaries.len(), 1);
    });
}

#[test]
fn diff_sob_demanda_le_so_o_alvo() {
    exige_git!();
    com_limite("diff", || {
        let repo = Repo::com_commit_inicial("diff");
        repo.escreve("a.txt", "um\nNOVA\ndois\ntres\n");
        let job = DiffJob { root: repo.dir().to_path_buf(), path: "a.txt".into(), target: DiffTarget::Selection { staged: false } };
        let linhas = job.run();
        assert!(linhas.iter().any(|l| l == "+NOVA"), "diff: {linhas:?}");
        let resumo = DiffJob { root: repo.dir().to_path_buf(), path: "a.txt".into(), target: DiffTarget::Summary { untracked: false } };
        assert!(resumo.run().iter().any(|l| l == "+NOVA"));
    });
}

// ---------- preparar / despreparar / descartar ----------

#[test]
fn stage_e_unstage_movem_o_arquivo_entre_listas() {
    exige_git!();
    com_limite("stage", || {
        let repo = Repo::com_commit_inicial("stage");
        repo.escreve("a.txt", "mudou\n");
        stage(repo.dir(), &s(&["a.txt"])).expect("preparar");
        let snap = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("ler");
        assert_eq!(caminhos(&snap.staged), vec![("a.txt", "M")]);
        assert!(snap.changes.is_empty());
        unstage(repo.dir(), &s(&["a.txt"])).expect("despreparar");
        let snap = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("ler");
        assert!(snap.staged.is_empty());
        assert_eq!(caminhos(&snap.changes), vec![("a.txt", "M")]);
    });
}

#[test]
fn preparar_so_os_caminhos_listados_ignora_arquivo_criado_depois() {
    // Preparar todos (G2) prepara só os caminhos exibidos: nada de git add -A.
    exige_git!();
    com_limite("stage-lista", || {
        let repo = Repo::com_commit_inicial("stage-lista");
        repo.escreve("listado.txt", "x\n");
        let lista = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("ler");
        repo.escreve("criado-depois.txt", "y\n");
        stage(repo.dir(), &s(&["listado.txt"])).expect("preparar a lista");
        let snap = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("ler");
        assert_eq!(caminhos(&snap.staged), vec![("listado.txt", "A")]);
        assert_eq!(caminhos(&snap.changes), vec![("criado-depois.txt", "?")]);
        assert_eq!(lista.changes.len(), 1);
        assert!(stage(repo.dir(), &s(&["../fora.txt"])).is_err());
    });
}

#[test]
fn diff_recusa_caminho_fora_do_repositorio() {
    let job = DiffJob {
        root: std::env::temp_dir(),
        path: "../segredo.txt".into(),
        target: DiffTarget::Selection { staged: false },
    };
    assert!(job.run().is_empty(), "caminho fora do repositorio nao e lido");
}

#[test]
fn criou_commit_compara_head_antes_e_depois() {
    assert!(criou_commit(None, Some("abc")), "primeiro commit do repositorio");
    assert!(criou_commit(Some("abc"), Some("def")), "HEAD avancou");
    assert!(!criou_commit(Some("abc"), Some("abc")), "HEAD parado: nenhum commit");
    assert!(!criou_commit(None, None), "sem commit antes nem depois");
}

#[test]
fn discard_tracked_restaura_e_recusa_nao_rastreado() {
    exige_git!();
    com_limite("discard-tracked", || {
        let repo = Repo::com_commit_inicial("discard-tracked");
        repo.escreve("a.txt", "lixo\n");
        discard_tracked(repo.dir(), &s(&["a.txt"])).expect("descartar rastreado");
        assert_eq!(fs::read_to_string(repo.dir().join("a.txt")).unwrap(), "um\ndois\ntres\n");

        repo.escreve("novo.txt", "fica\n");
        assert!(discard_tracked(repo.dir(), &s(&["novo.txt"])).is_err(), "não rastreado não entra no descarte rastreado");
        assert!(repo.dir().join("novo.txt").exists());
    });
}

#[test]
fn discard_tracked_preserva_o_que_esta_preparado() {
    exige_git!();
    com_limite("discard-staged", || {
        let repo = Repo::com_commit_inicial("discard-staged");
        repo.escreve("a.txt", "preparado\n");
        repo.git(&["add", "a.txt"]);
        repo.escreve("a.txt", "não preparado\n");
        discard_tracked(repo.dir(), &s(&["a.txt"])).expect("descartar alteração não preparada");
        assert_eq!(fs::read_to_string(repo.dir().join("a.txt")).unwrap(), "preparado\n");
        let snap = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("ler");
        assert_eq!(caminhos(&snap.staged), vec![("a.txt", "M")]);
    });
}

#[test]
fn discard_untracked_apaga_so_nao_rastreado() {
    exige_git!();
    com_limite("discard-untracked", || {
        let repo = Repo::com_commit_inicial("discard-untracked");
        repo.escreve("lixo.txt", "apagar\n");
        repo.escreve("a.txt", "mudou\n");
        discard_untracked(repo.dir(), &s(&["lixo.txt", "a.txt"])).expect("apagar não rastreado");
        assert!(!repo.dir().join("lixo.txt").exists());
        assert!(repo.dir().join("a.txt").exists(), "rastreado nunca é apagado aqui");
    });
}

#[test]
fn descarte_trata_caminho_como_literal_sem_glob() {
    exige_git!();
    com_limite("literal", || {
        let repo = Repo::com_commit_inicial("literal");
        repo.escreve("f[1].txt", "alvo
");
        repo.escreve("f1.txt", "nao apagar
");
        discard_untracked(repo.dir(), &s(&["f[1].txt"])).expect("apagar literal");
        assert!(!repo.dir().join("f[1].txt").exists());
        assert!(repo.dir().join("f1.txt").exists(), "glob apagou outro arquivo");
    });
}

#[test]
fn caminho_fora_do_repositorio_nao_toca_nada() {
    exige_git!();
    com_limite("fora", || {
        let repo = Repo::com_commit_inicial("fora");
        let nome = format!("{}.txt", proximo_nome("fora-do-repo"));
        let fora = repo.dir().parent().expect("pai do repo").join(&nome);
        fs::write(&fora, "não apagar\n").expect("criar arquivo externo");
        let _limpa = Pasta(fora.clone());
        let rel = format!("../{nome}");
        assert!(discard_untracked(repo.dir(), &s(&[&rel])).is_err());
        assert!(discard_tracked(repo.dir(), &s(&[&rel])).is_err());
        assert!(fora.exists(), "arquivo fora do repo foi tocado");
    });
}

// ---------- commit, push e sync ----------

#[test]
fn commit_cria_commit_e_recusa_mensagem_vazia() {
    exige_git!();
    com_limite("commit", || {
        let repo = Repo::com_commit_inicial("commit");
        repo.escreve("a.txt", "novo\n");
        stage(repo.dir(), &s(&["a.txt"])).expect("preparar");
        assert_eq!(commit(repo.dir(), "  ").unwrap_err(), "Escreva a mensagem do commit");
        assert_eq!(commit(repo.dir(), "segundo commit").expect("commit"), "Commit criado.");
        assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "2");
    });
}

#[test]
fn commit_sem_nada_preparado_falha_com_mensagem_do_git() {
    exige_git!();
    com_limite("commit-vazio", || {
        let repo = Repo::com_commit_inicial("commit-vazio");
        let err = commit(repo.dir(), "nada").unwrap_err();
        assert!(!err.is_empty(), "o banner precisa de uma mensagem");
        assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "1");
    });
}

/// Repositório com remoto bare local já configurado como upstream de `main`.
fn com_remoto(nome: &str) -> (Repo, Pasta) {
    let bare = Pasta(std::env::temp_dir().join(proximo_nome(&format!("{nome}-remoto"))));
    rodar_git(&std::env::temp_dir(), &["init", "-q", "--bare", bare.0.to_str().unwrap()]).expect("criar remoto bare");
    let repo = Repo::com_commit_inicial(nome);
    repo.git(&["remote", "add", "origin", bare.0.to_str().unwrap()]);
    repo.git(&["push", "-q", "-u", "origin", "main"]);
    (repo, bare)
}

#[test]
fn commit_and_push_sem_upstream_erra_e_mantem_o_commit_local() {
    exige_git!();
    com_limite("sem-upstream", || {
        let repo = Repo::com_commit_inicial("sem-upstream");
        repo.escreve("a.txt", "novo\n");
        stage(repo.dir(), &s(&["a.txt"])).expect("preparar");
        let err = commit_and_push(repo.dir(), "segundo").unwrap_err();
        assert_eq!(err, "Esta branch não tem upstream. Rode `git push -u origin main` no terminal.");
        assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "2", "o commit local deve permanecer");
        assert!(rodar_git(repo.dir(), &["config", "--get", "branch.main.remote"]).is_err(), "nada cria upstream");
    });
}

#[test]
fn commit_and_push_com_remoto_envia_o_commit() {
    exige_git!();
    com_limite("push", || {
        let (repo, bare) = com_remoto("push");
        repo.escreve("a.txt", "envio\n");
        stage(repo.dir(), &s(&["a.txt"])).expect("preparar");
        assert_eq!(commit_and_push(repo.dir(), "envia").expect("push"), "Commit criado e enviado.");
        assert_eq!(rodar_git(&bare.0, &["rev-list", "--count", "main"]).unwrap().trim(), "2");
    });
}

#[test]
fn commit_and_push_com_falha_no_push_mantem_o_commit_local() {
    exige_git!();
    com_limite("push-falha", || {
        let (repo, bare) = com_remoto("push-falha");
        fs::remove_dir_all(&bare.0).expect("sumir com o remoto");
        repo.escreve("a.txt", "local\n");
        stage(repo.dir(), &s(&["a.txt"])).expect("preparar");
        let err = commit_and_push(repo.dir(), "local").unwrap_err();
        assert!(err.starts_with("Falha no push: "), "erro: {err}");
        assert_eq!(repo.git(&["rev-list", "--count", "HEAD"]).trim(), "2", "commit local mantido");
    });
}

#[test]
fn commit_and_sync_com_remoto_sincroniza() {
    exige_git!();
    com_limite("sync", || {
        let (repo, bare) = com_remoto("sync");
        repo.escreve("a.txt", "sync\n");
        stage(repo.dir(), &s(&["a.txt"])).expect("preparar");
        assert_eq!(commit_and_sync(repo.dir(), "sincroniza").expect("sync"), "Commit criado e sincronizado.");
        assert_eq!(rodar_git(&bare.0, &["rev-list", "--count", "main"]).unwrap().trim(), "2");
    });
}

#[test]
fn por_lotes_divide_em_blocos_e_para_no_primeiro_erro() {
    let caminhos: Vec<String> = (0..450).map(|i| format!("f{i}.txt")).collect();
    let chamadas = std::cell::RefCell::new(Vec::new());
    por_lotes(&caminhos, |lote| {
        chamadas.borrow_mut().push(lote.len());
        Ok(String::new())
    })
    .expect("todos os lotes");
    assert_eq!(*chamadas.borrow(), vec![200, 200, 50]);

    let tentativas = std::cell::Cell::new(0);
    let erro = por_lotes(&caminhos, |_| {
        tentativas.set(tentativas.get() + 1);
        Err("falhou".into())
    });
    assert_eq!(erro, Err("falhou".to_string()));
    assert_eq!(tentativas.get(), 1, "não segue para o próximo lote depois do erro");
}

#[test]
fn branches_lista_cria_e_troca_em_fluxo_completo_de_dev() {
    exige_git!();
    com_limite("branches-fluxo", || {
        let repo = Repo::com_commit_inicial("branches-fluxo");
        assert_eq!(list_branches(repo.dir()).expect("listar inicial"), vec!["main"]);

        assert!(create_branch(repo.dir(), "   ").is_err(), "nome vazio deve falhar");
        assert!(create_branch(repo.dir(), "feat com espaco").is_err(), "espaço deve falhar");

        assert_eq!(
            create_branch(repo.dir(), "feat/nova-api").expect("criar branch"),
            "Branch criada: feat/nova-api"
        );
        let snap1 = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("snapshot");
        assert_eq!(snap1.branch, "feat/nova-api");
        assert_eq!(list_branches(repo.dir()).expect("listar"), vec!["feat/nova-api", "main"]);

        // Simula trabalho na branch nova: editar, preparar, despreparar, preparar e commitar.
        repo.escreve("api.txt", "endpoint\n");
        stage(repo.dir(), &s(&["api.txt"])).expect("stage");
        unstage(repo.dir(), &s(&["api.txt"])).expect("unstage");
        stage(repo.dir(), &s(&["api.txt"])).expect("stage novamente");
        assert_eq!(commit(repo.dir(), "feat: endpoint").expect("commit"), "Commit criado.");

        // Volta manualmente para `main` e verifica que o working tree reflete `main`.
        assert_eq!(checkout_branch(repo.dir(), "main").expect("checkout main"), "Branch: main");
        let snap2 = read_git_snapshot(repo.dir(), &WorkspaceSnapshot::default()).expect("snapshot main");
        assert_eq!(snap2.branch, "main");
        assert!(!repo.dir().join("api.txt").exists());
    });
}
