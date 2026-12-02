//! Consulta de cotas (janela de 5 horas e semanal) das CLIs instaladas.

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq)]
pub struct QuotaWindow {
    pub pct: f32,
    pub resets_in: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CliQuota {
    pub cli: &'static str,
    pub five_hour: Option<QuotaWindow>,
    pub weekly: Option<QuotaWindow>,
    pub note: Option<String>,
}

pub fn fetch_all_quotas() -> Vec<CliQuota> {
    vec![
        fetch_claude_quota(),
        fetch_codex_quota(),
        CliQuota {
            cli: "opencode",
            five_hour: None,
            weekly: None,
            note: Some("Indisponível na CLI".into()),
        },
        CliQuota {
            cli: "antigravity",
            five_hour: None,
            weekly: None,
            note: Some("Indisponível na CLI".into()),
        },
    ]
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

fn fetch_claude_quota() -> CliQuota {
    let Some(home) = home_dir() else {
        return unavailable("claude", "Sem pasta home");
    };
    let cred_path = home.join(".claude").join(".credentials.json");
    let Ok(raw) = fs::read_to_string(cred_path) else {
        return unavailable("claude", "Faça login no Claude");
    };
    let Ok(creds) = serde_json::from_str::<Value>(&raw) else {
        return unavailable("claude", "Credenciais inválidas");
    };
    let Some(token) = creds["claudeAiOauth"]["accessToken"].as_str().filter(|s| !s.is_empty()) else {
        return unavailable("claude", "Sem token OAuth");
    };

    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "--max-time",
        "5",
        "-H",
        &format!("Authorization: Bearer {token}"),
        "-H",
        "anthropic-beta: oauth-2025-04-20",
        "https://api.anthropic.com/api/oauth/usage",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else {
        return unavailable("claude", "Erro ao consultar API");
    };
    if !out.status.success() {
        return unavailable("claude", "Cota indisponível");
    }
    let body = String::from_utf8_lossy(&out.stdout);
    parse_claude_usage(&body, now_unix()).unwrap_or_else(|| unavailable("claude", "Resposta inválida"))
}

pub fn parse_claude_usage(json_str: &str, now_secs: i64) -> Option<CliQuota> {
    let v: Value = serde_json::from_str(json_str).ok()?;
    let fh = parse_claude_window(&v["five_hour"], now_secs);
    let wk = parse_claude_window(&v["seven_day"], now_secs);
    if fh.is_none() && wk.is_none() {
        return None;
    }
    Some(CliQuota {
        cli: "claude",
        five_hour: fh,
        weekly: wk,
        note: None,
    })
}

fn parse_claude_window(w: &Value, now_secs: i64) -> Option<QuotaWindow> {
    let pct = w["utilization"].as_f64()? as f32;
    let resets_in = w["resets_at"]
        .as_str()
        .and_then(parse_iso_unix)
        .map(|ts| format_duration(ts.saturating_sub(now_secs)))
        .unwrap_or_else(|| "—".into());
    Some(QuotaWindow {
        pct: pct.clamp(0.0, 100.0),
        resets_in,
    })
}

fn fetch_codex_quota() -> CliQuota {
    let Some(home) = home_dir() else {
        return unavailable("codex", "Sem pasta home");
    };
    let sessions_dir = home.join(".codex").join("sessions");
    let Some(latest) = newest_jsonl(&sessions_dir) else {
        return unavailable("codex", "Sem sessão recente");
    };
    let Ok(content) = fs::read_to_string(latest) else {
        return unavailable("codex", "Erro ao ler sessão");
    };
    parse_codex_session_limits(&content, now_unix()).unwrap_or_else(|| unavailable("codex", "Sem dados de cota"))
}

pub fn parse_codex_session_limits(jsonl: &str, now_secs: i64) -> Option<CliQuota> {
    for line in jsonl.lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let rl = &v["payload"]["rate_limits"];
        if rl.is_object() {
            let fh = parse_codex_window(&rl["primary"], now_secs);
            let wk = parse_codex_window(&rl["secondary"], now_secs);
            if fh.is_some() || wk.is_some() {
                return Some(CliQuota {
                    cli: "codex",
                    five_hour: fh,
                    weekly: wk,
                    note: None,
                });
            }
        }
    }
    None
}

fn parse_codex_window(w: &Value, now_secs: i64) -> Option<QuotaWindow> {
    let pct = w["used_percent"].as_f64()? as f32;
    let resets_in = w["resets_at"]
        .as_i64()
        .map(|ts| format_duration(ts.saturating_sub(now_secs)))
        .unwrap_or_else(|| "—".into());
    Some(QuotaWindow {
        pct: pct.clamp(0.0, 100.0),
        resets_in,
    })
}

fn newest_jsonl(dir: &Path) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(d) else { continue };
        for entry in rd.filter_map(|e| e.ok()) {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().and_then(|e| e.to_str()) == Some("jsonl")
                && let Ok(meta) = entry.metadata()
                && let Ok(mtime) = meta.modified()
                && best.as_ref().is_none_or(|(b, _)| mtime > *b)
            {
                best = Some((mtime, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn unavailable(cli: &'static str, msg: &str) -> CliQuota {
    CliQuota {
        cli,
        five_hour: None,
        weekly: None,
        note: Some(msg.to_string()),
    }
}

/// Formata segundos restantes como "3d 8h" ou "2h 14m".
pub fn format_duration(secs: i64) -> String {
    if secs <= 0 {
        return "agora".into();
    }
    let mins = secs / 60;
    let hours = mins / 60;
    let days = hours / 24;
    if days > 0 {
        format!("{days}d {}h", hours % 24)
    } else if hours > 0 {
        format!("{hours}h {}m", mins % 60)
    } else {
        format!("{}m", mins.max(1))
    }
}

/// Converte timestamp ISO-8601 UTC simples ("2026-12-02T05:00:00Z") em epoch seconds.
fn parse_iso_unix(iso: &str) -> Option<i64> {
    let date_time = iso.split('.').next()?.trim_end_matches('Z').split('+').next()?;
    let (d, t) = date_time.split_once('T')?;
    let mut dp = d.split('-');
    let y: i64 = dp.next()?.parse().ok()?;
    let m: i64 = dp.next()?.parse().ok()?;
    let day: i64 = dp.next()?.parse().ok()?;
    let mut tp = t.split(':');
    let hh: i64 = tp.next()?.parse().ok()?;
    let mm: i64 = tp.next()?.parse().ok()?;
    let ss: i64 = tp.next()?.parse().ok()?;

    // Algoritmo civil -> dias desde 1970-01-01 (Howard Hinnant).
    let y_adj = y - i64::from(m <= 2);
    let era = y_adj.div_euclid(400);
    let yoe = y_adj.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3_600 + mm * 60 + ss)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parseia_cota_claude_e_formata_reset() {
        let now = parse_iso_unix("2026-12-02T02:00:00Z").unwrap();
        let json = r#"{
            "five_hour": { "utilization": 34.0, "resets_at": "2026-12-02T04:14:00Z" },
            "seven_day": { "utilization": 62.5, "resets_at": "2026-12-05T10:00:00Z" }
        }"#;
        let q = parse_claude_usage(json, now).unwrap();
        assert_eq!(q.five_hour.as_ref().unwrap().resets_in, "2h 14m");
        assert_eq!(q.weekly.as_ref().unwrap().resets_in, "3d 8h");
    }

    #[test]
    fn parseia_cota_codex_de_jsonl() {
        let now = 1_700_000_000;
        let jsonl = r#"{"payload":{"rate_limits":{"primary":{"used_percent":12,"resets_at":1700010800},"secondary":{"used_percent":25,"resets_at":1700345600}}}}"#;
        let q = parse_codex_session_limits(jsonl, now).unwrap();
        assert_eq!(q.five_hour.as_ref().unwrap().pct, 12.0);
        assert_eq!(q.five_hour.as_ref().unwrap().resets_in, "3h 0m");
        assert_eq!(q.weekly.as_ref().unwrap().resets_in, "4d 0h");
    }
}
