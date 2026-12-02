//! Consulta de cotas (janela de 5 horas e semanal) das CLIs instaladas.

use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// Notas sem janelas que NÃO são falha: a CLI não expõe cota para o caso (por desenho).
/// Qualquer outra nota, ou resultado sem janelas e sem nota, é erro de consulta.
const NOTA_CODEX_SEM_COTA: &str = "O Codex não informou cota para esta conta";
const NOTA_CLI_INDISPONIVEL: &str = "Indisponível na CLI";
const NOTA_SEM_SESSAO: &str = "Sem sessão recente";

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

    let Some(out) = consulta_usage_claude(token) else {
        return unavailable("claude", "Erro ao consultar API");
    };
    if !out.status.success() {
        return unavailable("claude", "Cota indisponível");
    }
    let body = String::from_utf8_lossy(&out.stdout);
    parse_claude_usage(&body, now_unix()).unwrap_or_else(|| unavailable("claude", "Resposta inválida"))
}

/// Argumentos do `curl`. O token não entra aqui: o header de autorização vai pelo stdin (`-H @-`),
/// para não aparecer na lista de processos.
fn curl_args() -> Vec<&'static str> {
    vec!["-sS", "--max-time", "5", "-H", "@-", "-H", "anthropic-beta: oauth-2025-04-20", USAGE_URL]
}

/// Linha de header enviada ao `curl` pelo stdin.
fn cabecalho_auth(token: &str) -> String {
    format!("Authorization: Bearer {token}\n")
}

/// Roda o `curl` com o token no stdin. `None` se o processo não pôde ser iniciado.
fn consulta_usage_claude(token: &str) -> Option<Output> {
    let mut cmd = Command::new("curl");
    cmd.args(curl_args())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut filho = cmd.spawn().ok()?;
    if let Some(mut stdin) = filho.stdin.take() {
        // Se a escrita falhar, o curl sai sem header (401) e cai em "Cota indisponível".
        let _ = stdin.write_all(cabecalho_auth(token).as_bytes());
    }
    filho.wait_with_output().ok()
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
        return unavailable("codex", NOTA_SEM_SESSAO);
    };
    let Ok(content) = fs::read_to_string(latest) else {
        return unavailable("codex", "Erro ao ler sessão");
    };
    quota_codex_de_sessao(&content, now_unix())
}

/// Cota do Codex a partir do conteúdo do arquivo de sessão (já lido). Sem `rate_limits` preenchidos
/// o arquivo existe mas não traz cota: nota própria, que não é falha.
fn quota_codex_de_sessao(conteudo: &str, now_secs: i64) -> CliQuota {
    parse_codex_session_limits(conteudo, now_secs).unwrap_or_else(|| unavailable("codex", NOTA_CODEX_SEM_COTA))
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

impl CliQuota {
    fn tem_janelas(&self) -> bool {
        self.five_hour.is_some() || self.weekly.is_some()
    }

    /// Erro de consulta: sem janelas e com nota que não é "sem cota por desenho".
    fn e_erro(&self) -> bool {
        !self.tem_janelas() && !self.note.as_deref().is_some_and(nota_sem_cota_por_desenho)
    }
}

fn nota_sem_cota_por_desenho(nota: &str) -> bool {
    matches!(nota, NOTA_CODEX_SEM_COTA | NOTA_CLI_INDISPONIVEL | NOTA_SEM_SESSAO)
}

/// Combina o resultado novo com o anterior. Se uma CLI que tinha janelas veio com erro, mantém
/// as janelas antigas e devolve `falha = true`. Notas "sem cota por desenho" não contam como falha.
pub fn merge_quotas(old: &[CliQuota], new: Vec<CliQuota>) -> (Vec<CliQuota>, bool) {
    let mut falha = false;
    let merged = new
        .into_iter()
        .map(|q| {
            if !q.e_erro() {
                return q;
            }
            match old.iter().find(|o| o.cli == q.cli && o.tem_janelas()) {
                Some(antigo) => {
                    falha = true;
                    antigo.clone()
                }
                None => q,
            }
        })
        .collect();
    (merged, falha)
}

/// Idade do dado no rodapé do balão de cotas (`ui/design.md` P14).
pub fn age_label(elapsed_secs: u64) -> String {
    match elapsed_secs / 60 {
        0 => "atualizado agora".into(),
        m => format!("atualizado há {m} min"),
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

    fn com_janelas(cli: &'static str, pct: f32) -> CliQuota {
        CliQuota {
            cli,
            five_hour: Some(QuotaWindow {
                pct,
                resets_in: "2h 0m".into(),
            }),
            weekly: None,
            note: None,
        }
    }

    fn com_nota(cli: &'static str, nota: &str) -> CliQuota {
        CliQuota {
            cli,
            five_hour: None,
            weekly: None,
            note: Some(nota.into()),
        }
    }

    #[test]
    fn merge_mantem_ultimo_valor_em_erro_e_marca_falha() {
        let antigo = vec![com_janelas("claude", 34.0)];
        let (merged, falha) = merge_quotas(&antigo, vec![com_nota("claude", "Erro ao consultar API")]);
        assert!(falha);
        assert_eq!(merged[0].five_hour.as_ref().unwrap().pct, 34.0);
        assert_eq!(merged[0].note, None);
    }

    #[test]
    fn merge_atualiza_em_sucesso_sem_marcar_falha() {
        let antigo = vec![com_janelas("claude", 34.0)];
        let (merged, falha) = merge_quotas(&antigo, vec![com_janelas("claude", 50.0)]);
        assert!(!falha);
        assert_eq!(merged[0].five_hour.as_ref().unwrap().pct, 50.0);
    }

    #[test]
    fn merge_erro_sem_valor_antigo_mostra_nota_sem_falha() {
        let (merged, falha) = merge_quotas(&[], vec![com_nota("claude", "Faça login no Claude")]);
        assert!(!falha);
        assert_eq!(merged[0].note.as_deref(), Some("Faça login no Claude"));
    }

    #[test]
    fn merge_sem_cota_por_desenho_nao_e_falha() {
        let antigo = vec![com_janelas("codex", 12.0), com_janelas("claude", 34.0)];
        let novo = vec![
            com_nota("codex", "O Codex não informou cota para esta conta"),
            com_nota("claude", "Indisponível na CLI"),
        ];
        let (merged, falha) = merge_quotas(&antigo, novo);
        assert!(!falha);
        assert!(merged[0].five_hour.is_none());
        assert_eq!(merged[0].note.as_deref(), Some("O Codex não informou cota para esta conta"));
        assert_eq!(merged[1].note.as_deref(), Some("Indisponível na CLI"));
    }

    #[test]
    fn merge_opencode_e_antigravity_indisponiveis_nao_sao_falha() {
        let novo = vec![com_nota("opencode", "Indisponível na CLI"), com_nota("antigravity", "Indisponível na CLI")];
        let (_, falha) = merge_quotas(&[], novo);
        assert!(!falha);
    }

    #[test]
    fn age_label_formata_idade() {
        assert_eq!(age_label(0), "atualizado agora");
        assert_eq!(age_label(59), "atualizado agora");
        assert_eq!(age_label(60), "atualizado há 1 min");
        assert_eq!(age_label(300), "atualizado há 5 min");
    }

    #[test]
    fn codex_com_arquivo_sem_rate_limits_informa_nota_propria() {
        let jsonl = r#"{"payload":{"rate_limits":{"primary":null,"secondary":null}}}"#;
        let q = quota_codex_de_sessao(jsonl, 1_700_000_000);
        assert_eq!(q.note.as_deref(), Some("O Codex não informou cota para esta conta"));
        assert!(q.five_hour.is_none());
        assert!(q.weekly.is_none());
    }

    #[test]
    fn token_do_claude_nao_aparece_nos_args_do_curl() {
        let token = "tok-teste-123";
        let args = curl_args();
        assert!(args.iter().all(|a| !a.contains(token) && !a.contains("Bearer")));
        assert!(args.windows(2).any(|w| w == ["-H", "@-"]));
        assert_eq!(cabecalho_auth(token), "Authorization: Bearer tok-teste-123\n");
    }
}
