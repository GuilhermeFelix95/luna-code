//! Guarda de arquitetura: a regra de dependencia entre crates (specs/architecture.md) e verificada
//! lendo o `cargo metadata` do workspace. Se alguem quebrar a regra, este teste falha.

use serde_json::Value;
use std::{collections::BTreeMap, process::Command};

fn metadata() -> Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("nao consegui rodar cargo metadata");
    assert!(out.status.success(), "cargo metadata falhou: {}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).expect("metadata invalido")
}

/// crate -> dependencias de produto (`luna-*`) e terceiros que importam para a regra.
fn workspace() -> BTreeMap<String, Vec<String>> {
    let v = metadata();
    v["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let deps = p["dependencies"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap().to_string()).collect();
            (p["name"].as_str().unwrap().to_string(), deps)
        })
        .collect()
}

fn luna_deps(deps: &[String]) -> Vec<&str> {
    deps.iter().map(String::as_str).filter(|d| d.starts_with("luna-")).collect()
}

#[test]
fn os_seis_crates_do_produto_existem() {
    let ws = workspace();
    for c in ["luna-protocol", "luna-adapters", "luna-ipc", "luna-core", "luna-cli", "luna-ui"] {
        assert!(ws.contains_key(c), "crate ausente do workspace: {c}");
    }
}

#[test]
fn regra_de_dependencia_entre_crates() {
    let ws = workspace();
    // crate -> unicos crates `luna-*` que ele pode usar.
    let permitido: [(&str, &[&str]); 6] = [
        ("luna-protocol", &[]),
        ("luna-adapters", &["luna-protocol"]),
        ("luna-ipc", &["luna-protocol"]),
        ("luna-core", &["luna-protocol", "luna-adapters", "luna-ipc"]),
        ("luna-cli", &["luna-protocol", "luna-core", "luna-ipc"]),
        ("luna-ui", &["luna-protocol", "luna-ipc"]),
    ];
    for (nome, ok) in permitido {
        let usa = luna_deps(&ws[nome]);
        for d in usa {
            assert!(ok.contains(&d), "{nome} nao pode depender de {d} (permitido: {ok:?})");
        }
    }
}

/// Notificações do Windows (toast, registro e som) só entram em `luna-ui`, e só para `cfg(windows)`
/// (specs/architecture.md). Fora do Windows o módulo compila como no-op.
#[test]
fn dependencias_de_notificacao_so_na_ui_e_so_no_windows() {
    const NOTIFICACAO: [&str; 3] = ["tauri-winrt-notification", "winreg", "rodio"];
    let v = metadata();
    for p in v["packages"].as_array().unwrap() {
        let nome = p["name"].as_str().unwrap();
        for d in p["dependencies"].as_array().unwrap() {
            let dep = d["name"].as_str().unwrap();
            if !NOTIFICACAO.contains(&dep) {
                continue;
            }
            assert_eq!(nome, "luna-ui", "{dep} nao pode estar em {nome} (so luna-ui)");
            assert_eq!(d["target"].as_str(), Some("cfg(windows)"), "{dep} em luna-ui precisa ser cfg(windows)");
        }
    }
}

/// O daemon e a CLI precisam continuar headless: so `luna-ui` pode depender do `gpui`.
#[test]
fn somente_a_ui_depende_do_gpui() {
    for (nome, deps) in workspace() {
        if nome == "luna-ui" {
            continue;
        }
        assert!(!deps.iter().any(|d| d == "gpui" || d.starts_with("gpui-")), "{nome} depende do GPUI; somente luna-ui pode");
    }
}
