//! Verificação e instalação de atualizações do Luna Code via GitHub Releases.

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

const RELEASES_API_URL: &str = "https://api.github.com/repos/GuilhermeFelix95/luna-code/releases/latest";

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
}
