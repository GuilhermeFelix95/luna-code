//! Ferramentas para criar fixtures de teste a partir de sessoes gravadas (ver `Recorder`).
//!
//! Uma gravacao contem dados da maquina (caminhos, nome de usuario, skills instaladas...). O
//! sanitizador substitui o que for pessoal e **falha** se restar qualquer termo proibido, para que
//! nada pessoal chegue ao repositorio publico.

use serde_json::{json, Value};

#[derive(Debug, Default, Clone)]
pub struct Rules {
    /// Pares (de, para), aplicados em ordem a todo texto da gravacao.
    pub replace: Vec<(String, String)>,
    /// Termos que nao podem aparecer no resultado (sem diferenciar maiusculas de minusculas).
    pub forbid: Vec<String>,
}

fn replace_in_string(s: &str, rules: &Rules) -> String {
    rules.replace.iter().fold(s.to_string(), |acc, (from, to)| if from.is_empty() { acc } else { acc.replace(from, to) })
}

/// Aplica as substituicoes a todas as strings (valores e chaves de objeto, em qualquer profundidade).
pub fn sanitize_value(v: &mut Value, rules: &Rules) {
    match v {
        Value::String(s) => *s = replace_in_string(s, rules),
        Value::Array(a) => a.iter_mut().for_each(|x| sanitize_value(x, rules)),
        Value::Object(o) => {
            let old = std::mem::take(o);
            for (k, mut val) in old {
                sanitize_value(&mut val, rules);
                o.insert(replace_in_string(&k, rules), val);
            }
        }
        _ => {}
    }
}

/// A lista de comandos vem das skills e plugins instalados na maquina: e pessoal e irrelevante
/// para a traducao. Mantem a estrutura da mensagem, esvaziando a lista.
fn blank_personal_lists(rec: &mut Value) {
    if let Some(list) = rec.pointer_mut("/msg/params/update/availableCommands") {
        *list = json!([]);
    }
}

/// Termos proibidos presentes em `text` (para relatar o que sobrou).
pub fn find_forbidden(text: &str, forbid: &[String]) -> Vec<String> {
    let lower = text.to_lowercase();
    forbid.iter().filter(|w| !w.is_empty() && lower.contains(&w.to_lowercase())).cloned().collect()
}

/// Sanitiza um arquivo JSONL inteiro. `Err` lista as violacoes (nada deve ser gravado nesse caso).
pub fn sanitize_jsonl(input: &str, rules: &Rules) -> Result<String, Vec<String>> {
    let mut out = String::new();
    let mut problems = vec![];
    for (n, line) in input.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
        let mut rec: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => {
                problems.push(format!("linha {}: nao e JSON ({e})", n + 1));
                continue;
            }
        };
        blank_personal_lists(&mut rec);
        sanitize_value(&mut rec, rules);
        let text = rec.to_string();
        for w in find_forbidden(&text, &rules.forbid) {
            problems.push(format!("linha {}: ainda contem o termo proibido {w:?}", n + 1));
        }
        out.push_str(&text);
        out.push('\n');
    }
    if problems.is_empty() { Ok(out) } else { Err(problems) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules {
            replace: vec![(r"C:\Users\ana\proj".into(), "/work/project".into()), ("ana".into(), "user".into())],
            forbid: vec!["ana".into(), r"C:\Users".into()],
        }
    }

    #[test]
    fn substitui_em_valores_chaves_e_profundidade() {
        let mut v = json!({ "cwd": r"C:\Users\ana\proj", "a": [{ "ana": "ola ana" }] });
        sanitize_value(&mut v, &rules());
        assert_eq!(v, json!({ "cwd": "/work/project", "a": [{ "user": "ola user" }] }));
    }

    #[test]
    fn esvazia_a_lista_de_comandos_pessoais_mantendo_a_estrutura() {
        let entrada = r#"{"dir":"in","msg":{"method":"session/update","params":{"update":{"sessionUpdate":"available_commands_update","availableCommands":[{"name":"minha-skill","description":"x"}]}}}}"#;
        let saida = sanitize_jsonl(entrada, &Rules::default()).unwrap();
        let v: Value = serde_json::from_str(saida.trim()).unwrap();
        assert_eq!(v["msg"]["params"]["update"]["availableCommands"], json!([]));
        assert_eq!(v["msg"]["params"]["update"]["sessionUpdate"], "available_commands_update");
    }

    #[test]
    fn falha_se_restar_um_termo_proibido() {
        let entrada = r#"{"dir":"in","msg":{"x":"a pasta D:\\Users\\ana"}}"#;
        let r = Rules { replace: vec![], forbid: vec!["ANA".into()] };
        let erros = sanitize_jsonl(entrada, &r).unwrap_err();
        assert!(erros[0].contains("proibido"), "{erros:?}");
    }

    #[test]
    fn linha_que_nao_e_json_e_um_erro_e_linhas_vazias_sao_ignoradas() {
        assert!(sanitize_jsonl("nao e json\n", &Rules::default()).is_err());
        assert_eq!(sanitize_jsonl("\n\n", &Rules::default()).unwrap(), "");
    }

    #[test]
    fn busca_de_termo_ignora_maiusculas() {
        assert_eq!(find_forbidden("Ola FULANO!", &["fulano".into(), "outro".into()]), vec!["fulano".to_string()]);
    }
}
