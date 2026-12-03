//! Git da sidebar direita: leitura do estado, comandos (preparar, descartar, commit, push, sync).
//!
//! Tudo aqui é bloqueante (roda `git`): a UI chama estas funções por uma thread de fundo, nunca no
//! thread de UI. Sem GPUI.

use crate::changes::{FileDiffSummary, WorkspaceSnapshot};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};

/// Código de arquivo não rastreado (`??` no porcelain).
pub const CODE_UNTRACKED: &str = "?";
/// Código de arquivo em conflito de merge (um dos pares `UU`, `AA`, `DD`, `AU`, `UA`, `DU`, `UD`).
pub const CODE_CONFLICT: &str = "C";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitFile {
    pub path: String,
    pub code: String,
    pub staged: bool,
}

/// Estado lido do Git (ou, fora de repositório, o diff do snapshot local).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitSnapshot {
    pub is_repo: bool,
    pub branch: String,
    pub staged: Vec<GitFile>,
    pub changes: Vec<GitFile>,
    pub conflicts: Vec<GitFile>,
    pub summaries: Vec<FileDiffSummary>,
}

/// Alvo de um diff carregado sob demanda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffTarget {
    /// Arquivo selecionado na lista (índice se `staged`, árvore de trabalho senão).
    Selection { staged: bool },
    /// Bloco expandido do cartão de alterações do chat.
    Summary { untracked: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffJob {
    pub root: PathBuf,
    pub path: String,
    pub target: DiffTarget,
}

/// Lê o estado do repositório em `root`. Fora de repositório, devolve o diff do snapshot local.
/// Erro só quando o repositório existe e o `git` falha ao ler o estado.
pub fn read_git_snapshot(root: &Path, fallback: &WorkspaceSnapshot) -> Result<GitSnapshot, String> {
    let dentro = run_git(root, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|o| o.trim() == "true");
    if !dentro {
        return Ok(snapshot_sem_git(fallback));
    }
    let branch = branch_atual(root).unwrap_or_else(|_| "HEAD".into());
    let status = run_git(root, &["status", "--porcelain=v1", "-z", "-uall"])?;
    let (staged, changes, conflicts) = parse_status(&status);
    let contagens = contagens_numstat(root);
    let mut vistos = HashSet::new();
    let summaries = staged
        .iter()
        .chain(&changes)
        .chain(&conflicts)
        .filter(|f| vistos.insert(f.path.clone()))
        .map(|f| resumo(root, f, &contagens))
        .collect();
    Ok(GitSnapshot { is_repo: true, branch, staged, changes, conflicts, summaries })
}

fn snapshot_sem_git(fallback: &WorkspaceSnapshot) -> GitSnapshot {
    let summaries = fallback.diff();
    let changes = summaries
        .iter()
        .map(|s| GitFile { path: s.rel_path.clone(), code: s.code.clone(), staged: false })
        .collect();
    GitSnapshot { is_repo: false, branch: String::new(), staged: Vec::new(), changes, conflicts: Vec::new(), summaries }
}

/// Separa a saída de `git status --porcelain=v1 -z` em (preparados, alterações, conflitos).
pub fn parse_status(out: &str) -> (Vec<GitFile>, Vec<GitFile>, Vec<GitFile>) {
    let (mut staged, mut changes, mut conflicts) = (Vec::new(), Vec::new(), Vec::new());
    let mut registros = out.split('\0');
    while let Some(reg) = registros.next() {
        let (Some(x), Some(y)) = (reg.chars().next(), reg.chars().nth(1)) else { continue };
        // Renomeado ou copiado vem seguido do caminho de origem, em registro próprio.
        if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            registros.next();
        }
        let Some(caminho) = reg.get(3..).filter(|c| !c.is_empty()) else { continue };
        if x == '?' && y == '?' {
            changes.push(GitFile { path: caminho.into(), code: CODE_UNTRACKED.into(), staged: false });
        } else if is_conflict(x, y) {
            conflicts.push(GitFile { path: caminho.into(), code: CODE_CONFLICT.into(), staged: false });
        } else {
            if x != ' ' {
                staged.push(GitFile { path: caminho.into(), code: x.to_string(), staged: true });
            }
            if y != ' ' {
                changes.push(GitFile { path: caminho.into(), code: y.to_string(), staged: false });
            }
        }
    }
    (staged, changes, conflicts)
}

/// `true` para os pares de status de conflito de merge.
pub fn is_conflict(x: char, y: char) -> bool {
    matches!((x, y), ('D', 'D') | ('A', 'U') | ('U', 'D') | ('U', 'A') | ('D', 'U') | ('A', 'A') | ('U', 'U'))
}

/// Caminhos relativos ao repositório, sem `..`, sem raiz e sem componente vazio.
pub fn validate_rel_paths(paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("Nenhum arquivo selecionado.".into());
    }
    for p in paths {
        let caminho = Path::new(p);
        let seguro = !p.trim().is_empty()
            && !caminho.has_root()
            && !caminho.is_absolute()
            && caminho.components().all(|c| matches!(c, Component::Normal(_)));
        if !seguro {
            return Err(format!("Caminho fora do repositório: {p}"));
        }
    }
    Ok(())
}

pub fn stage(root: &Path, paths: &[String]) -> Result<String, String> {
    com_caminhos(root, &["add", "--"], paths).map(|_| String::new())
}

pub fn unstage(root: &Path, paths: &[String]) -> Result<String, String> {
    com_caminhos(root, &["restore", "--staged", "--"], paths).map(|_| String::new())
}


/// Descarta alterações de arquivos rastreados (origem: índice). Arquivo não rastreado dá erro.
/// Usa o índice como origem para não desfazer o que já está preparado.
pub fn discard_tracked(root: &Path, paths: &[String]) -> Result<String, String> {
    com_caminhos(root, &["restore", "--worktree", "--"], paths).map(|_| "Alterações descartadas.".into())
}

/// Apaga arquivos não rastreados. `git clean` nunca toca em arquivos rastreados.
pub fn discard_untracked(root: &Path, paths: &[String]) -> Result<String, String> {
    com_caminhos(root, &["clean", "-f", "--"], paths).map(|_| "Arquivos não rastreados apagados.".into())
}

pub fn commit(root: &Path, msg: &str) -> Result<String, String> {
    let msg = msg.trim();
    if msg.is_empty() {
        return Err("Escreva a mensagem do commit".into());
    }
    run_git(root, &["commit", "-m", msg]).map(|_| "Commit criado.".into())
}

/// Commit e `git push`. Sem upstream, erro com a orientação (nada cria upstream). O commit local fica.
pub fn commit_and_push(root: &Path, msg: &str) -> Result<String, String> {
    commit(root, msg)?;
    garante_upstream(root)?;
    run_git(root, push_args()).map_err(|e| format!("Falha no push: {e}"))?;
    Ok("Commit criado e enviado.".into())
}

/// Commit, `git pull --ff-only` e `git push`. Falha em qualquer etapa após o commit mantém o commit local.
pub fn commit_and_sync(root: &Path, msg: &str) -> Result<String, String> {
    commit(root, msg)?;
    garante_upstream(root)?;
    run_git(root, pull_args()).map_err(|e| format!("Falha na sincronização: {e}"))?;
    run_git(root, push_args()).map_err(|e| format!("Falha na sincronização: {e}"))?;
    Ok("Commit criado e sincronizado.".into())
}

/// Lista as branches locais (`refs/heads`) ordenadas por nome.
pub fn list_branches(root: &Path) -> Result<Vec<String>, String> {
    let out = run_git(root, &["for-each-ref", "--sort=refname", "--format=%(refname:short)", "refs/heads"])?;
    Ok(out.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
}

/// Troca para uma branch local existente.
pub fn checkout_branch(root: &Path, branch: &str) -> Result<String, String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("Nome da branch vazio".into());
    }
    run_git(root, &["checkout", branch]).map(|_| format!("Branch: {branch}"))
}

/// Cria e ativa uma nova branch a partir do HEAD atual.
pub fn create_branch(root: &Path, branch: &str) -> Result<String, String> {
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("Informe o nome da nova branch".into());
    }
    if branch.chars().any(char::is_whitespace) {
        return Err("Nome da branch não pode conter espaços".into());
    }
    run_git(root, &["checkout", "-b", branch]).map(|_| format!("Branch criada: {branch}"))
}

/// Argumentos do push. Nunca contém força (`--force`, `-f`, `--force-with-lease`, refspec com `+`).
pub fn push_args() -> &'static [&'static str] {
    &["push"]
}

/// Argumentos do pull da sincronização: só fast-forward.
pub fn pull_args() -> &'static [&'static str] {
    &["pull", "--ff-only"]
}

/// Motivo que desabilita o Commit, pela ordem: conflitos, nenhum preparado, sem mensagem.
pub fn commit_block_reason(conflicts: usize, staged: usize, message: &str) -> Option<&'static str> {
    if conflicts > 0 {
        Some("Resolva os conflitos antes de commitar")
    } else if staged == 0 {
        Some("Prepare ao menos um arquivo")
    } else if message.trim().is_empty() {
        Some("Escreva a mensagem do commit")
    } else {
        None
    }
}

/// `selected` são chaves `(caminho, preparado)` de `files`. Devolve (preparar, despreparar).
pub fn batch_counts(selected: &[(String, bool)], files: &[GitFile]) -> (usize, usize) {
    let (mut preparar, mut despreparar) = (0, 0);
    for (path, staged) in selected {
        let Some(f) = files.iter().find(|f| &f.path == path && f.staged == *staged) else { continue };
        if f.staged {
            despreparar += 1;
        } else if f.code != CODE_CONFLICT {
            preparar += 1;
        }
    }
    (preparar, despreparar)
}

/// Um commit foi criado quando o HEAD passou a existir ou mudou (comparado antes e depois da operação).
pub fn criou_commit(antes: Option<&str>, depois: Option<&str>) -> bool {
    depois.is_some() && antes != depois
}

/// SHA do HEAD, ou `None` sem commit. Comparando antes e depois da operação, sabe-se se um commit
/// foi criado mesmo quando o push que veio em seguida falhou.
pub fn head_commit(root: &Path) -> Option<String> {
    run_git(root, &["rev-parse", "--verify", "-q", "HEAD"]).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Caminhos por comando: evita estourar o limite da linha de comando do Windows.
const LOTE_CAMINHOS: usize = 200;

/// Roda `comando` em lotes de caminhos e para no primeiro erro.
pub fn por_lotes(paths: &[String], comando: impl Fn(&[String]) -> Result<String, String>) -> Result<(), String> {
    paths.chunks(LOTE_CAMINHOS).try_for_each(|lote| comando(lote).map(|_| ()))
}

impl DiffJob {
    /// Lê o diff desta seleção ou bloco (bloqueante).
    pub fn run(&self) -> Vec<String> {
        // Caminho fora do repositório (`..`, absoluto) nunca é lido.
        if validate_rel_paths(std::slice::from_ref(&self.path)).is_err() {
            return Vec::new();
        }
        match self.target {
            DiffTarget::Selection { staged } => {
                let out = if staged {
                    run_git(&self.root, &["diff", "--cached", "--", &self.path])
                } else {
                    run_git(&self.root, &["diff", "--", &self.path])
                }
                .unwrap_or_default();
                if !out.trim().is_empty() {
                    return out.lines().take(200).map(str::to_string).collect();
                }
                match fs::read_to_string(self.root.join(&self.path)) {
                    Ok(c) => c.lines().take(120).map(|l| format!("+{l}")).collect(),
                    Err(_) => vec!["(sem diff textual)".into()],
                }
            }
            DiffTarget::Summary { untracked: true } => match fs::read_to_string(self.root.join(&self.path)) {
                Ok(c) => c.lines().take(120).map(|l| format!("+{l}")).collect(),
                Err(_) => Vec::new(),
            },
            DiffTarget::Summary { untracked: false } => {
                let out = run_git(&self.root, &["diff", "HEAD", "--", &self.path])
                    .or_else(|_| run_git(&self.root, &["diff", "--", &self.path]))
                    .unwrap_or_default();
                out.lines().take(120).map(str::to_string).collect()
            }
        }
    }
}

fn branch_atual(root: &Path) -> Result<String, String> {
    let branch = run_git(root, &["branch", "--show-current"])?;
    let branch = branch.trim();
    if branch.is_empty() {
        return Err("HEAD destacado: não há branch para enviar.".into());
    }
    Ok(branch.to_string())
}

/// Confirma que a branch atual tem upstream. Nunca cria um.
fn garante_upstream(root: &Path) -> Result<(), String> {
    let branch = branch_atual(root)?;
    if run_git(root, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]).is_err() {
        return Err(format!("Esta branch não tem upstream. Rode `git push -u origin {branch}` no terminal."));
    }
    Ok(())
}

fn com_caminhos(root: &Path, base: &[&str], paths: &[String]) -> Result<String, String> {
    validate_rel_paths(paths)?;
    let mut args: Vec<&str> = base.to_vec();
    args.extend(paths.iter().map(String::as_str));
    run_git(root, &args)
}

/// Contagens (+, -) por caminho: soma do que está preparado e do que não está.
fn contagens_numstat(root: &Path) -> HashMap<String, (usize, usize)> {
    let mut mapa: HashMap<String, (usize, usize)> = HashMap::new();
    let consultas: [&[&str]; 2] = [&["diff", "--numstat", "-z", "--no-renames"], &["diff", "--cached", "--numstat", "-z", "--no-renames"]];
    for args in consultas {
        let Ok(out) = run_git(root, args) else { continue };
        for registro in out.split('\0') {
            if let [a, r, caminho] = registro.splitn(3, '\t').collect::<Vec<_>>()[..] {
                let e = mapa.entry(caminho.to_string()).or_insert((0, 0));
                e.0 += a.parse::<usize>().unwrap_or(0);
                e.1 += r.parse::<usize>().unwrap_or(0);
            }
        }
    }
    mapa
}

fn resumo(root: &Path, f: &GitFile, contagens: &HashMap<String, (usize, usize)>) -> FileDiffSummary {
    let (mut added, removed) = contagens.get(&f.path).copied().unwrap_or((0, 0));
    if f.code == CODE_UNTRACKED
        && let Ok(c) = fs::read_to_string(root.join(&f.path))
    {
        added = c.lines().count();
    }
    let name = Path::new(&f.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| f.path.clone());
    FileDiffSummary { name, rel_path: f.path.clone(), code: f.code.clone(), added, removed, diff_lines: Vec::new() }
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    // Nada pode ficar esperando senha no terminal: sem console, o git falha em vez de travar.
    // Caminhos sao literais: `f[1].txt` nao pode casar `f1.txt` (glob) num descarte.
    cmd.args(args).current_dir(cwd).env("GIT_TERMINAL_PROMPT", "0").env("GIT_LITERAL_PATHSPECS", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|e| format!("falha ao rodar git: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    // `git commit` com nada preparado escreve o motivo na saída padrão.
    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
    let msg = if err.is_empty() { String::from_utf8_lossy(&out.stdout).trim().to_string() } else { err };
    Err(if msg.is_empty() { "erro no git".into() } else { msg })
}

#[cfg(test)]
mod tests;
