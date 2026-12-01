//! Reproduz o bug "o modelo escolhido nunca e aplicado no adaptador ACP".
//!
//! Causa observada: `AcpAdapter::start` envia `session/new` e descarta o `configOptions` da resposta;
//! nada gera `session/set_config_option`. O teste usa a resposta REAL de `session/new` do OpenCode
//! (fixture `stream.jsonl`, linha 4) e o tradutor sem E/S; nenhum processo e iniciado.
//!
//! API minima natural exigida (ainda inexistente, por isso o teste falha hoje):
//!   `Translator::model_request(session_new_result: &Value, session_id: &str, wanted: &str)
//!        -> Result<Option<(&'static str, Value)>>`
//! Devolve `(metodo, params)` do JSON-RPC a enviar, ou `None` se o modelo ja e o atual.
//! Modelo pedido fora das `options` deve ser `Err` (nao ignorar em silencio).

use luna_adapters::Translator;
use serde_json::{json, Value};
use std::{fs, path::PathBuf};

/// `result` da resposta a `session/new` gravada (primeira linha `in` com `configOptions`).
fn session_new_result() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp/opencode-1.19.6/stream.jsonl");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()));
    text.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["dir"] == "in" && r["msg"]["result"].get("configOptions").is_some())
        .map(|r| r["msg"]["result"].clone())
        .expect("a fixture deveria ter uma resposta de session/new com configOptions")
}

#[test]
fn modelo_pedido_gera_session_set_config_option() {
    let result = session_new_result();
    let sid = result["sessionId"].as_str().expect("sessionId").to_string();

    // Diagnostico: o que a fixture oferece e o que o adaptador hoje faz com isso.
    let opt = result["configOptions"].as_array().unwrap().iter().find(|o| o["category"] == "model").expect("opcao category=model");
    eprintln!("[diag] configId={} atual={} opcoes={}", opt["id"], opt["currentValue"], opt["options"].as_array().unwrap().len());
    eprintln!("[diag] hoje AcpAdapter::start envia session/new sem modelo e ignora configOptions (acp/mod.rs:143)");

    let wanted = "opencode/deepseek-v4.1-flash-free"; // presente nas options e diferente do atual (big-pickle)
    assert_ne!(opt["currentValue"], wanted, "o teste precisa de um modelo diferente do atual");

    let req = Translator::model_request(&result, &sid, wanted)
        .expect("modelo presente nas options nao deve dar erro")
        .expect("modelo diferente do atual deve gerar uma requisicao session/set_config_option; veio None (modelo ignorado)");

    assert_eq!(req.0, "session/set_config_option", "metodo ACP incorreto");
    assert_eq!(req.1, json!({ "sessionId": sid, "configId": "model", "value": wanted }), "params incorretos");
}

#[test]
fn modelo_ja_atual_nao_gera_requisicao() {
    let result = session_new_result();
    let sid = result["sessionId"].as_str().unwrap().to_string();
    let atual = result["configOptions"][0]["currentValue"].as_str().unwrap().to_string();
    let req = Translator::model_request(&result, &sid, &atual).expect("ok");
    assert!(req.is_none(), "modelo ja ativo nao precisa de chamada: {req:?}");
}

#[test]
fn modelo_fora_das_options_e_erro_explicito() {
    let result = session_new_result();
    let sid = result["sessionId"].as_str().unwrap().to_string();
    let r = Translator::model_request(&result, &sid, "inexistente/modelo");
    assert!(r.is_err(), "modelo desconhecido deve falhar com erro claro, nao ser ignorado: {r:?}");
}

// ---- Antigravity (`agy acp`): modelo em `model`, effort em `thought_level` ----

/// `result` real de `session/new` do `agy acp` 1.5.21. Ignora o bloco legado `models`.
fn agy_session_new_result() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/acp/antigravity-1.5.21/stream.jsonl");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture {}: {e}", path.display()));
    text.lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|r| r["dir"] == "in" && r["msg"]["result"].get("configOptions").is_some())
        .map(|r| r["msg"]["result"].clone())
        .expect("a fixture deveria ter uma resposta de session/new com configOptions")
}

#[test]
fn antigravity_modelo_usa_a_opcao_model() {
    let result = agy_session_new_result();
    let sid = result["sessionId"].as_str().unwrap().to_string();
    let (method, params) = Translator::model_request(&result, &sid, "claude-sonnet-5-5").unwrap().expect("diferente do atual (gemini-4-neon)");
    assert_eq!(method, "session/set_config_option");
    assert_eq!(params, json!({ "sessionId": sid, "configId": "model", "value": "claude-sonnet-5-5" }));
    assert!(Translator::model_request(&result, &sid, "gemini-4-neon").unwrap().is_none(), "ja e o atual");
    // O bloco legado `models.availableModels` nao vale: `gemini-4-neon-high` so existe la.
    assert!(Translator::model_request(&result, &sid, "gemini-4-neon-high").is_err(), "id do bloco legado nao e uma opcao valida");
}

#[test]
fn antigravity_effort_usa_a_opcao_thought_level() {
    let result = agy_session_new_result();
    let sid = result["sessionId"].as_str().unwrap().to_string();
    let (method, params) = Translator::effort_request(&result, &sid, "low").unwrap().expect("diferente do atual (high)");
    assert_eq!(method, "session/set_config_option");
    assert_eq!(params, json!({ "sessionId": sid, "configId": "thought_level", "value": "low" }));
    assert!(Translator::effort_request(&result, &sid, "high").unwrap().is_none(), "ja e o atual");
    assert!(Translator::effort_request(&result, &sid, "ultra").is_err(), "effort fora da lista e erro explicito");
}

#[test]
fn effort_em_cli_sem_thought_level_e_erro_explicito() {
    let result = session_new_result(); // OpenCode: so `model` e `mode`
    let sid = result["sessionId"].as_str().unwrap().to_string();
    assert!(Translator::effort_request(&result, &sid, "low").is_err());
}

#[test]
fn preset_antigravity_usa_agy_acp() {
    let o = luna_adapters::AcpOptions::antigravity("/work/project");
    assert_eq!((o.cli.as_str(), o.command.as_str(), o.args.as_slice()), ("antigravity", "agy", ["acp".to_string()].as_slice()));
    assert_eq!((o.model, o.effort), (None, None));
}

#[test]
fn extrai_models_list_do_antigravity_ignorando_bloco_legado() {
    let result = agy_session_new_result();
    let models = Translator::models_from_session_new(&result).unwrap();
    assert_eq!(models.len(), 8);
    let def = models.iter().find(|m| m.default).expect("deve haver um padrao");
    assert_eq!(def.id, "gemini-4-neon");
    assert_eq!(def.efforts, vec!["low", "medium", "high", "xhigh"]);
    assert!(!models.iter().any(|m| m.id == "gemini-4-neon-high"), "bloco legado models nao deve entrar");
}

#[test]
fn extrai_models_list_do_opencode_sem_effort() {
    let result = session_new_result();
    let models = Translator::models_from_session_new(&result).unwrap();
    assert!(!models.is_empty());
    let def = models.iter().find(|m| m.default).expect("padrao");
    assert_eq!(def.id, "opencode/big-pickle");
    assert!(def.efforts.is_empty(), "opencode nao anuncia thought_level");
}
