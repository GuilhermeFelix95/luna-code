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

fn extra_cli_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Some(local) = env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("AppData").join("Local")))
        {
            dirs.push(local.join("Programs").join("OpenAI").join("Codex").join("bin"));
            dirs.push(local.join("agy").join("bin"));
            dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
            dirs.push(local.join("Programs").join("nodejs"));
        }
        if let Some(roaming) = env::var_os("APPDATA")
            .map(PathBuf::from)
            .or_else(|| env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("AppData").join("Roaming")))
        {
            dirs.push(roaming.join("npm"));
        }
        if let Some(home) = env::var_os("USERPROFILE").map(PathBuf::from) {
            dirs.push(home.join(".codex").join("packages").join("standalone").join("current").join("bin"));
            dirs.push(home.join(".local").join("bin"));
            dirs.push(home.join(".cargo").join("bin"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".local").join("bin"));
            dirs.push(home.join(".npm-global").join("bin"));
            dirs.push(home.join(".cargo").join("bin"));
        }
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    dirs
}

/// Caminho do executavel de `name`. Nome com separador de caminho e usado como esta; se nao for
/// encontrado no PATH, procura em pastas conhecidas de CLIs e, por fim, devolve o proprio nome.
pub fn resolve_command(name: &str) -> PathBuf {
    if Path::new(name).components().count() > 1 {
        return unwrap_npm_cmd_exe(PathBuf::from(name));
    }
    let mut dirs: Vec<PathBuf> = env::var_os("PATH").map(|p| env::split_paths(&p).collect()).unwrap_or_default();
    for extra in extra_cli_dirs() {
        if !dirs.iter().any(|d| d == &extra) {
            dirs.push(extra);
        }
    }
    let exts: &[&str] = if cfg!(windows) { &["exe", "cmd", "bat"] } else { &[""] };
    resolve_in(name, &dirs, exts)
        .map(unwrap_npm_cmd_exe)
        .unwrap_or_else(|| PathBuf::from(name))
}

/// No Windows, atalhos `.cmd` gerados pelo npm frequentemente apenas redirecionam para um `.exe`
/// nativo via `%dp0%\...`. Resolver o `.exe` direto evita o spawn extra de `cmd.exe /c`.
fn unwrap_npm_cmd_exe(path: PathBuf) -> PathBuf {
    let is_cmd = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if !is_cmd {
        return path;
    }
    let Some(dir) = path.parent() else { return path };
    let Ok(meta) = std::fs::metadata(&path) else { return path };
    if meta.len() > 8192 {
        return path;
    }
    let Ok(body) = std::fs::read_to_string(&path) else { return path };
    for token in body.split('"') {
        let trimmed = token.trim();
        let Some(rest) = trimmed.strip_prefix("%dp0%").or_else(|| trimmed.strip_prefix("%~dp0")) else {
            continue;
        };
        let rel = rest.trim_start_matches(['\\', '/']);
        if rel.to_ascii_lowercase().ends_with(".exe") {
            let candidate = dir.join(rel.replace('\\', std::path::MAIN_SEPARATOR_STR));
            if candidate.is_file() {
                return candidate;
            }
        }
    }
    path
}

/// Cria `tokio::process::Command` sem abrir janela de console no Windows (quando o daemon roda
/// sem console via `spawn_detached`, filhos criados sem `CREATE_NO_WINDOW` abrem uma janela preta).
pub(crate) fn command(program: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    let mut dirs: Vec<PathBuf> = env::var_os("PATH").map(|p| env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(parent) = program.parent().filter(|p| !p.as_os_str().is_empty())
        && !dirs.iter().any(|d| d == parent)
    {
        dirs.insert(0, parent.to_path_buf());
    }
    for extra in extra_cli_dirs() {
        if extra.is_dir() && !dirs.iter().any(|d| d == &extra) {
            dirs.push(extra);
        }
    }
    if let Ok(joined) = env::join_paths(dirs) {
        cmd.env("PATH", joined);
    }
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

    #[test]
    fn desempacota_exe_nativo_de_atalho_cmd_do_npm() {
        let d = tmp("unwrap");
        let bin_dir = d.join("node_modules").join("opencode-ai").join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let exe = bin_dir.join("opencode.exe");
        fs::write(&exe, "").unwrap();
        let cmd = d.join("opencode.cmd");
        fs::write(&cmd, "@ECHO off\r\n\"%dp0%\\node_modules\\opencode-ai\\bin\\opencode.exe\" %*\r\n").unwrap();
        assert_eq!(unwrap_npm_cmd_exe(cmd), exe);
        let _ = fs::remove_dir_all(d);
    }
}
