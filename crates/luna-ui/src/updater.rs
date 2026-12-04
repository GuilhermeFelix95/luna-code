//! Verificação e instalação de atualizações do Luna Code via GitHub Releases.

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

const RELEASES_API_URL: &str = "https://api.github.com/repos/GuilhermeFelix95/luna-code/releases/latest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CliUpdateInfo {
    pub cli: &'static str,
    pub name: &'static str,
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub updating: bool,
    pub message: Option<String>,
}

pub fn extract_semver(raw: &str) -> Option<String> {
    for token in raw.split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')') {
        let trimmed = token.trim().trim_start_matches(['v', 'V']);
        let parts: Vec<&str> = trimmed.split('.').collect();
        if parts.len() >= 2 && parts.iter().take(2).all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
            let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
            if core.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit())) {
                return Some(core.to_string());
            }
        }
    }
    None
}

fn find_cli_binary(name: &str) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("Programs").join("OpenAI").join("Codex").join("bin"));
            dirs.push(local.join("agy").join("bin"));
            dirs.push(local.join("Microsoft").join("WinGet").join("Links"));
        }
        if let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
            dirs.push(roaming.join("npm"));
        }
        if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
            dirs.push(home.join(".local").join("bin"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            dirs.push(home.join(".local").join("bin"));
            dirs.push(home.join(".npm-global").join("bin"));
            dirs.push(home.join(".cargo").join("bin"));
        }
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    let exts: &[&str] = if cfg!(windows) { &["exe", "cmd", "bat"] } else { &[""] };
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

fn read_cli_version(bin_name: &str) -> Option<String> {
    let exe = find_cli_binary(bin_name)?;
    let out = no_window_command(&exe.to_string_lossy()).arg("--version").output().ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    extract_semver(&combined)
}

fn fetch_npm_latest(pkg: &str) -> Option<String> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let url = format!("https://registry.npmjs.org/{pkg}/latest");
    let out = no_window_command(curl)
        .args(["-fsSL", "--max-time", "6", &url])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let json: Value = serde_json::from_slice(&out.stdout).ok()?;
    json["version"].as_str().map(str::to_string)
}

pub fn check_all_clis() -> Vec<CliUpdateInfo> {
    let specs: [(&'static str, &'static str, &'static str, Option<&'static str>); 4] = [
        ("claude", "Claude Code", "claude", Some("@anthropic-ai/claude-code")),
        ("codex", "Codex", "codex", Some("@openai/codex")),
        ("opencode", "OpenCode", "opencode", Some("opencode-ai")),
        ("antigravity", "Antigravity", "agy", None),
    ];
    specs
        .into_iter()
        .map(|(cli, name, bin, npm_pkg)| {
            let installed_version = read_cli_version(bin);
            let latest_version = if installed_version.is_some() {
                npm_pkg.and_then(fetch_npm_latest)
            } else {
                None
            };
            let update_available = match (&installed_version, &latest_version) {
                (Some(cur), Some(lat)) => is_newer_version(cur, lat),
                _ => false,
            };
            CliUpdateInfo {
                cli,
                name,
                installed_version,
                latest_version,
                update_available,
                updating: false,
                message: None,
            }
        })
        .collect()
}

pub fn update_cli(cli: &str) -> Result<Option<String>, String> {
    let ok = match cli {
        "claude" => {
            let direct = find_cli_binary("claude")
                .and_then(|p| no_window_command(&p.to_string_lossy()).arg("update").output().ok())
                .is_some_and(|o| o.status.success());
            direct || run_npm_global_install("@anthropic-ai/claude-code@latest")?
        }
        "codex" => run_npm_global_install("@openai/codex@latest")?,
        "opencode" => run_npm_global_install("opencode-ai@latest")?,
        "antigravity" => find_cli_binary("agy")
            .and_then(|p| no_window_command(&p.to_string_lossy()).arg("update").output().ok())
            .is_some_and(|o| o.status.success()),
        other => return Err(format!("CLI desconhecida: {other}")),
    };
    if !ok {
        return Err(format!("falha ao atualizar {cli}"));
    }
    let bin = if cli == "antigravity" { "agy" } else { cli };
    Ok(read_cli_version(bin))
}

fn run_npm_global_install(pkg_spec: &str) -> Result<bool, String> {
    let npm = find_cli_binary("npm").unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "npm.cmd" } else { "npm" }));
    let out = no_window_command(&npm.to_string_lossy())
        .args(["install", "-g", pkg_spec])
        .output()
        .map_err(|e| format!("falha ao executar npm: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("npm install -g {pkg_spec} falhou")
        } else {
            err
        });
    }
    Ok(true)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag: String,
    pub html_url: String,
    pub installer_url: Option<String>,
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateStatus {
    Idle,
    Checking,
    UpToDate { latest: String },
    Available(ReleaseInfo),
    Downloading { version: String },
    Error(String),
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Compara versões semânticas `MAJOR.MINOR.PATCH` (aceita prefixo `v` e sufixos `-...`).
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let parse = |raw: &str| -> Option<(u64, u64, u64)> {
        let clean = raw.trim().trim_start_matches(['v', 'V']);
        let core = clean.split(['-', '+']).next().unwrap_or(clean);
        let mut parts = core.split('.');
        let maj = parts.next()?.parse::<u64>().ok()?;
        let min = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        let pat = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        Some((maj, min, pat))
    };
    match (parse(current), parse(candidate)) {
        (Some(c), Some(n)) => n > c,
        _ => false,
    }
}

fn no_window_command(program: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = Command::new(program);
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        Command::new(program)
    }
}

pub fn check_latest_release() -> Result<ReleaseInfo, String> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let out = no_window_command(curl)
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "-H",
            "User-Agent: LunaCode",
            "-H",
            "Accept: application/vnd.github+json",
            RELEASES_API_URL,
        ])
        .output()
        .map_err(|e| format!("falha ao consultar atualizacoes: {e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("erro HTTP ao verificar atualizacoes (status {})", out.status)
        } else {
            err
        });
    }

    let json: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("resposta invalida do GitHub: {e}"))?;
    let tag = json["tag_name"]
        .as_str()
        .ok_or_else(|| "release sem tag_name".to_string())?
        .to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    let html_url = json["html_url"]
        .as_str()
        .unwrap_or("https://github.com/GuilhermeFelix95/luna-code/releases")
        .to_string();
    let notes = json["body"].as_str().unwrap_or("").trim().to_string();

    let installer_url = json["assets"].as_array().and_then(|assets| {
        assets.iter().find_map(|asset| {
            let name = asset["name"].as_str()?;
            let dl = asset["browser_download_url"].as_str()?;
            if name.ends_with(".exe") && name.contains("Setup") {
                Some(dl.to_string())
            } else {
                None
            }
        })
    });

    Ok(ReleaseInfo {
        version,
        tag,
        html_url,
        installer_url,
        notes,
    })
}

pub fn download_and_launch_update(info: &ReleaseInfo) -> Result<(), String> {
    let Some(url) = info.installer_url.as_deref() else {
        open_url(&info.html_url)?;
        return Ok(());
    };

    let dest: PathBuf = std::env::temp_dir().join(format!("LunaCode-Setup-v{}-x64.exe", info.version));
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let out = no_window_command(curl)
        .args(["-fsSL", "-L", "--max-time", "120", "-o"])
        .arg(&dest)
        .arg(url)
        .output()
        .map_err(|e| format!("falha ao baixar instalador: {e}"))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { "falha ao baixar instalador".into() } else { err });
    }

    // Encerra o daemon da mesma instancia antes de abrir o instalador para liberar `luna.exe`.
    if let Ok(cur) = std::env::current_exe()
        && let Some(dir) = cur.parent()
    {
        let cli = dir.join(if cfg!(windows) { "luna.exe" } else { "luna" });
        if cli.is_file() {
            let _ = no_window_command(&cli.to_string_lossy()).arg("shutdown").output();
        }
    }

    Command::new(&dest)
        .spawn()
        .map_err(|e| format!("falha ao iniciar instalador: {e}"))?;
    Ok(())
}

fn open_url(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        no_window_command("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map_err(|e| format!("falha ao abrir navegador: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn().map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn().map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compara_versoes_semanticas() {
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.1", "0.2.0"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(!is_newer_version("0.1.1", "v0.1.1"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
    }

    #[test]
    fn extrai_semver_de_saidas_das_clis() {
        assert_eq!(extract_semver("codex-cli 0.174.0"), Some("0.174.0".into()));
        assert_eq!(extract_semver("2.1.336 (Claude Code)"), Some("2.1.336".into()));
        assert_eq!(extract_semver("1.19.6\n"), Some("1.19.6".into()));
    }
}
