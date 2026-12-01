//! Resolucao do executavel da CLI.
//!
//! No Windows o npm instala atalhos `.cmd` (e `.ps1`); `Command::new("opencode")` nao os encontra
//! porque so procura `opencode.exe`. Aqui procuramos no PATH, preferindo `.exe` e depois `.cmd`.

use std::{
    env,
    path::{Path, PathBuf},
};

/// Procura `name` nos diretorios dados, tentando cada extensao em ordem.
fn resolve_in(name: &str, dirs: &[PathBuf], exts: &[&str]) -> Option<PathBuf> {
    for dir in dirs {
        for ext in exts {
            let file = if ext.is_empty() { name.to_string() } else { format!("{name}.{ext}") };
            let candidate = dir.join(file);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Caminho do executavel de `name`. Nome com separador de caminho e usado como esta; se nao for
/// encontrado no PATH, devolve o proprio nome (o erro de "nao encontrado" vem ao lancar).
pub fn resolve_command(name: &str) -> PathBuf {
    if Path::new(name).components().count() > 1 {
        return PathBuf::from(name);
    }
    let dirs: Vec<PathBuf> = env::var_os("PATH").map(|p| env::split_paths(&p).collect()).unwrap_or_default();
    let exts: &[&str] = if cfg!(windows) { &["exe", "cmd", "bat"] } else { &[""] };
    resolve_in(name, &dirs, exts).unwrap_or_else(|| PathBuf::from(name))
}

/// Cria `tokio::process::Command` sem abrir janela de console no Windows (quando o daemon roda
/// sem console via `spawn_detached`, filhos criados sem `CREATE_NO_WINDOW` abrem uma janela preta).
pub(crate) fn command(program: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = &mut cmd;
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(tag: &str) -> PathBuf {
        let d = env::temp_dir().join(format!("luna-resolve-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn prefere_exe_a_cmd() {
        let d = tmp("pref");
        fs::write(d.join("tool.cmd"), "").unwrap();
        fs::write(d.join("tool.exe"), "").unwrap();
        assert_eq!(resolve_in("tool", std::slice::from_ref(&d), &["exe", "cmd", "bat"]), Some(d.join("tool.exe")));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn encontra_o_atalho_cmd_do_npm_quando_nao_ha_exe() {
        let d = tmp("cmd");
        fs::write(d.join("opencode.cmd"), "").unwrap();
        fs::write(d.join("opencode"), "").unwrap(); // script sh do npm: nao serve no Windows
        assert_eq!(resolve_in("opencode", std::slice::from_ref(&d), &["exe", "cmd", "bat"]), Some(d.join("opencode.cmd")));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn respeita_a_ordem_dos_diretorios_do_path() {
        let (a, b) = (tmp("a"), tmp("b"));
        fs::write(b.join("x"), "").unwrap();
        fs::write(a.join("x"), "").unwrap();
        assert_eq!(resolve_in("x", &[a.clone(), b.clone()], &[""]), Some(a.join("x")));
        let _ = (fs::remove_dir_all(a), fs::remove_dir_all(b));
    }

    #[test]
    fn nao_encontrado_devolve_none_e_nome_com_caminho_e_mantido() {
        assert_eq!(resolve_in("nao-existe", &[env::temp_dir()], &[""]), None);
        let com_caminho = if cfg!(windows) { r"C:\bin\tool.exe" } else { "/bin/tool" };
        assert_eq!(resolve_command(com_caminho), PathBuf::from(com_caminho));
        assert_eq!(resolve_command("programa-que-nao-existe-xyz"), PathBuf::from("programa-que-nao-existe-xyz"));
    }
}
