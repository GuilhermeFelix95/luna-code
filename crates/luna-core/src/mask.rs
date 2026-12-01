//! Mascaramento de padroes conhecidos de segredos antes de gravar eventos no SQLite
//! (specs/business-rules.md, specs/database/schema.md).

use serde_json::Value;

const REDACTED: &str = "[REDACTED]";

/// Substitui padroes conhecidos de chaves/tokens em todas as strings de um JSON.
pub(crate) fn mask_json(v: &mut Value) {
    match v {
        Value::String(s) => {
            if contains_secret(s) {
                *s = mask_str(s);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                mask_json(item);
            }
        }
        Value::Object(map) => {
            for val in map.values_mut() {
                mask_json(val);
            }
        }
        _ => {}
    }
}

fn contains_secret(s: &str) -> bool {
    const PREFIXES: &[&str] = &["sk-ant-", "sk-proj-", "sk-", "ghp_", "gho_", "ghu_", "ghs_", "AIza", "AKIA", "xoxb-", "xoxp-"];
    PREFIXES.iter().any(|p| s.contains(p)) || s.contains("Bearer ")
}

fn mask_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        if let Some(pos) = find_next_secret(rest) {
            out.push_str(&rest[..pos.start]);
            out.push_str(pos.prefix);
            out.push_str(REDACTED);
            rest = &rest[pos.end..];
        } else {
            out.push_str(rest);
            break;
        }
    }
    out
}

struct Hit<'a> {
    start: usize,
    end: usize,
    prefix: &'a str,
}

fn find_next_secret(s: &str) -> Option<Hit<'_>> {
    const PREFIXES: &[(&str, usize)] = &[
        ("Bearer ", 16),
        ("sk-ant-", 16),
        ("sk-proj-", 16),
        ("sk-", 16),
        ("ghp_", 16),
        ("gho_", 16),
        ("ghu_", 16),
        ("ghs_", 16),
        ("AIza", 20),
        ("AKIA", 12),
        ("xoxb-", 12),
        ("xoxp-", 12),
    ];
    let mut best: Option<Hit<'_>> = None;
    for &(prefix, min_tail) in PREFIXES {
        let mut search_from = 0;
        while let Some(rel) = s[search_from..].find(prefix) {
            let start = search_from + rel;
            let tail_start = start + prefix.len();
            let tail_len = s[tail_start..]
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                .count();
            if tail_len >= min_tail {
                let end = tail_start + tail_len;
                let replace = best.as_ref().is_none_or(|b| start < b.start || (start == b.start && prefix.len() > b.prefix.len()));
                if replace {
                    best = Some(Hit { start, end, prefix });
                }
                break;
            }
            search_from = tail_start;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mascara_chaves_e_tokens_em_json_aninhado() {
        let mut v = json!({
            "type": "message_final",
            "text": "token sk-1234567890abcdef1234 e Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9",
            "nested": ["ghp_abcdefghijklmnopqrstuvwxyz1234", "texto normal"]
        });
        mask_json(&mut v);
        assert_eq!(v["text"], "token sk-[REDACTED] e Bearer [REDACTED]");
        assert_eq!(v["nested"][0], "ghp_[REDACTED]");
        assert_eq!(v["nested"][1], "texto normal");
    }

    #[test]
    fn nao_altera_strings_curtas_ou_normais() {
        let mut v = json!({ "text": "sk-curto e /work/project/src/main.rs" });
        let orig = v.clone();
        mask_json(&mut v);
        assert_eq!(v, orig);
    }
}
