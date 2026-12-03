//! Gerenciamento de worktrees Git opt-in por sessao (`specs/business-rules.md`).
//! Sem repositorio Git, a sessao roda normalmente na pasta do projeto (`worktree_path = None`).

use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_cmd: &mut Command) {}

fn git(cwd: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(cwd).args(args);
    hide_window(&mut cmd);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Se `cwd` estiver em um repositorio Git, cria `<repo>/.luna/worktrees/<session_id>` na branch
/// `luna/<session_id>` a partir do `HEAD` atual. Se nao for Git (ou falhar), devolve `None`.
pub(crate) fn create_session_worktree(cwd: &Path, session_id: &str) -> Option<String> {
    let top = git(cwd, &["rev-parse", "--show-toplevel"])?;
    if top.is_empty() {
        return None;
    }
    let repo_root = PathBuf::from(&top);
    let base_dir = repo_root.join(".luna").join("worktrees");
    std::fs::create_dir_all(&base_dir).ok()?;
    let target = base_dir.join(session_id);
    let branch = format!("luna/{session_id}");
    let target_str = target.to_string_lossy().into_owned();
    git(&repo_root, &["worktree", "add", "-b", &branch, &target_str, "HEAD"])?;
    let canonical = dunce_or_clean(&target);
    Some(canonical)
}

/// Remove o worktree no fechamento da sessao **apenas** se nao houver alteracoes pendentes.
pub(crate) fn remove_if_clean(worktree_path: &str) {
    let wt = Path::new(worktree_path);
    if !wt.exists() {
        return;
    }
    let Some(status) = git(wt, &["status", "--porcelain"]) else {
        return;
    };
    if !status.is_empty() {
        return;
    }
    let Some(common_dir) = git(wt, &["rev-parse", "--git-common-dir"]) else {
        return;
    };
    let repo_git = if Path::new(&common_dir).is_absolute() {
        PathBuf::from(&common_dir)
    } else {
        wt.join(&common_dir)
    };
    let repo_root = repo_git.parent().unwrap_or(wt);
    let _ = git(repo_root, &["worktree", "remove", worktree_path]);
}

fn dunce_or_clean(path: &Path) -> String {
    let p = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = p.to_string_lossy().into_owned();
    #[cfg(windows)]
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        return stripped.to_string();
    }
    s
}
