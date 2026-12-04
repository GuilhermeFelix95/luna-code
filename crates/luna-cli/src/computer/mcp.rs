//! Servidor MCP stdio (JSON-RPC 2.0) expondo as ferramentas do `luna computer`.

use super::{exec_command, is_computer_use_enabled};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

pub async fn run() -> Result<ExitCode, String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let mut ipc_client: Option<luna_ipc::Client> = None;

    for line in stdin.lock().lines() {
        let line = line.map_err(|e| format!("ler stdin MCP: {e}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let id = req.get("id").cloned();
        let method = req["method"].as_str().unwrap_or("");

        let resp = match method {
            "initialize" => Some(json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "luna-computer", "version": env!("CARGO_PKG_VERSION") }
            })),
            "notifications/initialized" => None,
            "tools/list" => Some(json!({ "tools": tool_defs() })),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("");
                let args = &req["params"]["arguments"];
                Some(call_tool(&mut ipc_client, name, args).await)
            }
            _ => Some(json!({})),
        };

        if let (Some(req_id), Some(result)) = (id, resp) {
            let msg = json!({ "jsonrpc": "2.0", "id": req_id, "result": result });
            writeln!(out, "{msg}").map_err(|e| format!("escrever stdout MCP: {e}"))?;
            out.flush().map_err(|e| format!("flush stdout MCP: {e}"))?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

async fn call_tool(ipc_client: &mut Option<luna_ipc::Client>, name: &str, args: &Value) -> Value {
    let sub = name.strip_prefix("computer_").unwrap_or(name).replace('_', "-");
    let mut cli_args = json_to_cli_args(&sub, args);
    if !cli_args.iter().any(|a| a == "--via-skill") {
        cli_args.push("--via-skill".into());
    }
    let res = exec_with_cached_daemon(ipc_client, &sub, &cli_args).await;
    match res {
        Ok(val) => json!({
            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap_or_default() }]
        }),
        Err(err) => json!({
            "isError": true,
            "content": [{ "type": "text", "text": err }]
        }),
    }
}

async fn exec_with_cached_daemon(
    ipc_client: &mut Option<luna_ipc::Client>,
    cmd: &str,
    args: &[String],
) -> Result<Value, String> {
    if !args.iter().any(|a| a == "--via-skill") && !is_computer_use_enabled() {
        return Err(
            "Computer Use esta desligado nas Configuracoes. Ative em Configuracoes > Computer Use ou chame via /luna-computer."
                .into(),
        );
    }
    if ipc_client.is_none()
        && let Ok(ep) = crate::connect::endpoint()
        && let Ok((client, _notifs)) = luna_ipc::Client::connect(&ep).await
    {
        *ipc_client = Some(client);
    }
    if let Some(client) = ipc_client.as_ref() {
        match client.computer_exec(cmd, args.to_vec()).await {
            Ok(val) => return Ok(val),
            Err(luna_ipc::client::CallError::Rpc(e)) => return Err(e.message),
            Err(_) => {
                *ipc_client = None;
                if let Ok(ep) = crate::connect::endpoint()
                    && let Ok((client, _notifs)) = luna_ipc::Client::connect(&ep).await
                {
                    let res = client.computer_exec(cmd, args.to_vec()).await.map_err(|e| e.to_string());
                    *ipc_client = Some(client);
                    return res;
                }
            }
        }
    }
    exec_command(cmd, args)
}

pub(crate) fn json_to_cli_args(sub: &str, v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(obj) = v.as_object() else { return out };
    if sub == "launch-app"
        && let Some(target) = obj.get("target").and_then(Value::as_str)
    {
        out.push(target.to_string());
    }
    for (k, val) in obj {
        if sub == "launch-app" && k == "target" {
            continue;
        }
        let flag = format!("--{}", k.replace('_', "-"));
        match val {
            Value::Bool(true) => out.push(flag),
            Value::Bool(false) | Value::Null => {}
            Value::String(s) => {
                out.push(flag);
                out.push(s.clone());
            }
            Value::Number(n) => {
                out.push(flag);
                out.push(n.to_string());
            }
            Value::Array(arr) => {
                let joined = arr.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(",");
                if !joined.is_empty() {
                    out.push(flag);
                    out.push(joined);
                }
            }
            Value::Object(_) => {}
        }
    }
    out
}

fn tool_defs() -> Vec<Value> {
    let tools = [
        ("computer_capabilities", "Show Luna computer-use capabilities", json!({"type":"object","properties":{}})),
        ("computer_list_apps", "List visible desktop apps and windows", json!({"type":"object","properties":{}})),
        ("computer_list_windows", "List windows optionally filtered by app", json!({"type":"object","properties":{"app":{"type":"string"}}})),
        ("computer_launch_app", "Launch an application by name or path", json!({"type":"object","required":["target"],"properties":{"target":{"type":"string"},"args":{"type":"string"}}})),
        ("computer_close_app", "Close or terminate an application", json!({"type":"object","required":["app"],"properties":{"app":{"type":"string"},"force":{"type":"boolean"}}})),
        ("computer_get_app_state", "Capture UIA accessibility tree and screenshot of an app", json!({"type":"object","required":["app"],"properties":{"app":{"type":"string"},"window_id":{"type":"integer"},"query":{"type":"string"},"max_elements":{"type":"integer"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_screenshot", "Capture PNG screenshot of a window or full desktop", json!({"type":"object","properties":{"app":{"type":"string"},"desktop":{"type":"boolean"},"out":{"type":"string"}}})),
        ("computer_click", "Click by UIA element_index or screen/window coordinates x,y", json!({"type":"object","properties":{"app":{"type":"string"},"element_index":{"type":"integer"},"x":{"type":"integer"},"y":{"type":"integer"},"mouse_button":{"type":"string"},"double":{"type":"boolean"},"modifiers":{"type":"string"},"background":{"type":"boolean"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_move_mouse", "Move mouse cursor to coordinates", json!({"type":"object","required":["x","y"],"properties":{"app":{"type":"string"},"x":{"type":"integer"},"y":{"type":"integer"}}})),
        ("computer_drag", "Drag mouse from (from_x, from_y) to (to_x, to_y)", json!({"type":"object","required":["from_x","from_y","to_x","to_y"],"properties":{"app":{"type":"string"},"from_x":{"type":"integer"},"from_y":{"type":"integer"},"to_x":{"type":"integer"},"to_y":{"type":"integer"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_scroll", "Scroll up, down, left, or right", json!({"type":"object","required":["direction"],"properties":{"app":{"type":"string"},"x":{"type":"integer"},"y":{"type":"integer"},"direction":{"type":"string"},"amount":{"type":"integer"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_type_text", "Type unicode text at focus or element_index", json!({"type":"object","required":["text"],"properties":{"app":{"type":"string"},"element_index":{"type":"integer"},"text":{"type":"string"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_paste_text", "Paste text via clipboard and Ctrl+V", json!({"type":"object","required":["text"],"properties":{"app":{"type":"string"},"text":{"type":"string"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_set_value", "Set value of an editable UIA element", json!({"type":"object","required":["app","element_index","value"],"properties":{"app":{"type":"string"},"element_index":{"type":"integer"},"value":{"type":"string"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_press_key", "Press a single key (Return, Escape, Tab, F1..F12, etc.)", json!({"type":"object","required":["key"],"properties":{"app":{"type":"string"},"key":{"type":"string"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_hotkey", "Press a hotkey combination (e.g. Ctrl+C, Alt+Tab)", json!({"type":"object","required":["key"],"properties":{"app":{"type":"string"},"key":{"type":"string"},"no_screenshot":{"type":"boolean"}}})),
        ("computer_wait", "Wait for text, enabled control, or window title", json!({"type":"object","required":["app"],"properties":{"app":{"type":"string"},"text":{"type":"string"},"enabled":{"type":"string"},"window_title":{"type":"string"},"timeout":{"type":"integer"}}})),
    ];
    tools
        .into_iter()
        .map(|(name, description, input_schema)| json!({ "name": name, "description": description, "inputSchema": input_schema }))
        .collect()
}
