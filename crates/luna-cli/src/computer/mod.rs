//! Subcomando `luna computer` e servidor MCP `luna mcp`.

pub mod mcp;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod png;
pub mod skill;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod types;
#[cfg(windows)]
pub mod win32;

use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use types::{MouseBtn, ScrollDir};

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
mod win32 {
    use super::types::*;
    use std::path::Path;
    pub fn list_apps() -> Vec<AppInfo> { vec![] }
    pub fn list_windows(_: Option<&str>) -> Vec<WindowInfo> { vec![] }
    pub fn launch_app(_: &str, _: &[String]) -> Result<u32, String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn close_app(_: &str, _: bool) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn resolve_window(_: &str, _: Option<u64>, _: Option<usize>) -> Result<WindowInfo, String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn get_app_state(_: &str, _: Option<u64>, _: Option<usize>, _: Option<&str>, _: Option<usize>, _: bool) -> Result<Snapshot, String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn capture_window_png(_: &WindowInfo, _: Option<&Path>) -> Result<ScreenshotInfo, String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn capture_desktop_png(_: Option<&Path>) -> Result<ScreenshotInfo, String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn click(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: Option<usize>, _: Option<i32>, _: Option<i32>, _: MouseBtn, _: bool, _: &[String], _: bool) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn move_mouse(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: i32, _: i32) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn drag(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: i32, _: i32, _: i32, _: i32) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn scroll(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: Option<i32>, _: Option<i32>, _: ScrollDir, _: i32) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn type_text(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: Option<usize>, _: &str) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn paste_text(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: &str) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn set_value(_: &str, _: Option<u64>, _: Option<usize>, _: usize, _: &str) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn press_key(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: &str) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn hotkey(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: &str) -> Result<(), String> { Err("luna computer suportado apenas no Windows".into()) }
    pub fn wait_for(_: Option<&str>, _: Option<u64>, _: Option<usize>, _: Option<&str>, _: Option<&str>, _: Option<&str>, _: Option<usize>, _: u64) -> Result<Snapshot, String> { Err("luna computer suportado apenas no Windows".into()) }
}

pub async fn run(args: Vec<String>) -> Result<ExitCode, String> {
    if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return Ok(ExitCode::SUCCESS);
    }
    let json_out = args.iter().any(|a| a == "--json");
    let cmd = args[0].as_str();
    let rest = &args[1..];
    let res = if matches!(cmd, "capabilities" | "install-skill") {
        exec_command(cmd, rest)
    } else {
        exec_with_daemon_fallback(cmd, rest).await
    };
    match res {
        Ok(val) => {
            if json_out {
                println!("{}", json!({ "ok": true, "result": val }));
            } else {
                println!("{}", serde_json::to_string_pretty(&val).unwrap_or_default());
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(err) => {
            if json_out {
                println!("{}", json!({ "ok": false, "error": err }));
            } else {
                eprintln!("luna computer: {err}");
            }
            Ok(ExitCode::FAILURE)
        }
    }
}

/// Tenta executar no daemon `luna` (sessão interativa fora de sandbox); se o daemon não estiver
/// rodando, executa localmente no processo atual.
pub async fn exec_with_daemon_fallback(cmd: &str, args: &[String]) -> Result<Value, String> {
    if !has_flag(args, "--via-skill") && !is_computer_use_enabled() {
        return Err(
            "Computer Use esta desligado nas Configuracoes. Ative em Configuracoes > Computer Use ou chame via /luna-computer."
                .into(),
        );
    }
    if let Ok(ep) = crate::connect::endpoint()
        && let Ok((client, _notifs)) = luna_ipc::Client::connect(&ep).await
    {
        return client.computer_exec(cmd, args.to_vec()).await.map_err(|e| e.to_string());
    }
    exec_command(cmd, args)
}

pub fn exec_command(cmd: &str, args: &[String]) -> Result<Value, String> {
    let app = flag_str(args, "--app");
    let win_id = flag_u64(args, "--window-id")?;
    let win_ix = flag_usize(args, "--window-index")?;
    let no_shot = has_flag(args, "--no-screenshot");
    let via_skill = has_flag(args, "--via-skill");

    if !matches!(cmd, "capabilities" | "install-skill") && !via_skill && !is_computer_use_enabled() {
        return Err(
            "Computer Use esta desligado nas Configuracoes. Ative em Configuracoes > Computer Use ou chame via /luna-computer."
                .into(),
        );
    }

    match cmd {
        "capabilities" => Ok(json!({
            "platform": std::env::consts::OS,
            "provider": "luna-computer-win32",
            "unrestricted": true,
            "supports": {
                "apps": { "list": true, "launch": true, "close": true, "pids": true },
                "windows": { "list": true, "targetById": true, "targetByIndex": true, "focus": true },
                "observation": { "screenshot": true, "desktopScreenshot": true, "uiaTree": true, "elementFrames": true },
                "actions": {
                    "click": true, "moveMouse": true, "drag": true, "scroll": true,
                    "typeText": true, "pasteText": true, "setValue": true, "pressKey": true, "hotkey": true
                },
                "input": { "hybridBackgroundUiaAndForegroundSendInput": true }
            }
        })),
        "install-skill" => {
            let enabled = if has_flag(args, "--enabled") {
                true
            } else if has_flag(args, "--disabled") {
                false
            } else {
                is_computer_use_enabled()
            };
            let paths = skill::install_skill(enabled)?;
            Ok(json!({ "installed": paths, "autoEnabled": enabled }))
        }
        "list-apps" => Ok(json!({ "apps": win32::list_apps() })),
        "list-windows" => Ok(json!({ "windows": win32::list_windows(app.as_deref()) })),
        "launch-app" => {
            let target = first_positional(args).or(app).ok_or_else(|| "informe o aplicativo ou caminho".to_string())?;
            let extra: Vec<String> = flag_str(args, "--args")
                .map(|s| s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect())
                .unwrap_or_default();
            let pid = win32::launch_app(&target, &extra)?;
            Ok(json!({ "launched": target, "pid": pid }))
        }
        "close-app" => {
            let a = app.ok_or_else(|| "faltou --app".to_string())?;
            let force = has_flag(args, "--force");
            win32::close_app(&a, force)?;
            Ok(json!({ "closed": a, "force": force }))
        }
        "get-app-state" => {
            let a = app.ok_or_else(|| "faltou --app".to_string())?;
            let q = flag_str(args, "--query");
            let max_el = flag_usize(args, "--max-elements")?;
            let snap = win32::get_app_state(&a, win_id, win_ix, q.as_deref(), max_el, !no_shot)?;
            Ok(serde_json::to_value(snap).map_err(|e| e.to_string())?)
        }
        "screenshot" => {
            let out_path = flag_str(args, "--out").map(PathBuf::from);
            let shot = if has_flag(args, "--desktop") || app.is_none() {
                win32::capture_desktop_png(out_path.as_deref())?
            } else {
                let win = win32::resolve_window(app.as_deref().unwrap(), win_id, win_ix)?;
                win32::capture_window_png(&win, out_path.as_deref())?
            };
            Ok(serde_json::to_value(shot).map_err(|e| e.to_string())?)
        }
        "click" => {
            let el_ix = flag_usize(args, "--element-index")?;
            let x = flag_i32(args, "--x")?;
            let y = flag_i32(args, "--y")?;
            let btn = match flag_str(args, "--mouse-button").as_deref() {
                Some("right") => MouseBtn::Right,
                Some("middle") => MouseBtn::Middle,
                _ => MouseBtn::Left,
            };
            let double = has_flag(args, "--double");
            let background = has_flag(args, "--background");
            let mods: Vec<String> = flag_str(args, "--modifiers")
                .map(|m| m.split('+').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
                .unwrap_or_default();
            win32::click(app.as_deref(), win_id, win_ix, el_ix, x, y, btn, double, &mods, background)?;
            after_action(app.as_deref(), win_id, win_ix, !no_shot)
        }
        "move-mouse" => {
            let x = flag_i32(args, "--x")?.ok_or_else(|| "faltou --x".to_string())?;
            let y = flag_i32(args, "--y")?.ok_or_else(|| "faltou --y".to_string())?;
            win32::move_mouse(app.as_deref(), win_id, win_ix, x, y)?;
            Ok(json!({ "moved": [x, y] }))
        }
        "drag" => {
            let fx = flag_i32(args, "--from-x")?.ok_or_else(|| "faltou --from-x".to_string())?;
            let fy = flag_i32(args, "--from-y")?.ok_or_else(|| "faltou --from-y".to_string())?;
            let tx = flag_i32(args, "--to-x")?.ok_or_else(|| "faltou --to-x".to_string())?;
            let ty = flag_i32(args, "--to-y")?.ok_or_else(|| "faltou --to-y".to_string())?;
            win32::drag(app.as_deref(), win_id, win_ix, fx, fy, tx, ty)?;
            after_action(app.as_deref(), win_id, win_ix, !no_shot)
        }
        "scroll" => {
            let x = flag_i32(args, "--x")?;
            let y = flag_i32(args, "--y")?;
            let dir = match flag_str(args, "--direction").as_deref() {
                Some("up") => ScrollDir::Up,
                Some("left") => ScrollDir::Left,
                Some("right") => ScrollDir::Right,
                _ => ScrollDir::Down,
            };
            let amount = flag_i32(args, "--amount")?.unwrap_or(3);
            win32::scroll(app.as_deref(), win_id, win_ix, x, y, dir, amount)?;
            after_action(app.as_deref(), win_id, win_ix, !no_shot)
        }
        "type-text" => {
            let text = read_text_arg(args, "--text", "--text-stdin")?;
            let el_ix = flag_usize(args, "--element-index")?;
            if has_flag(args, "--via-paste") {
                win32::paste_text(app.as_deref(), win_id, win_ix, &text)?;
            } else {
                win32::type_text(app.as_deref(), win_id, win_ix, el_ix, &text)?;
            }
            after_action(app.as_deref(), win_id, win_ix, !no_shot)
        }
        "paste-text" => {
            let text = read_text_arg(args, "--text", "--text-stdin")?;
            win32::paste_text(app.as_deref(), win_id, win_ix, &text)?;
            after_action(app.as_deref(), win_id, win_ix, !no_shot)
        }
        "set-value" => {
            let a = app.ok_or_else(|| "faltou --app".to_string())?;
            let el_ix = flag_usize(args, "--element-index")?.ok_or_else(|| "faltou --element-index".to_string())?;
            let val = read_text_arg(args, "--value", "--value-stdin")?;
            win32::set_value(&a, win_id, win_ix, el_ix, &val)?;
            after_action(Some(&a), win_id, win_ix, !no_shot)
        }
        "press-key" => {
            let key = flag_str(args, "--key").ok_or_else(|| "faltou --key".to_string())?;
            win32::press_key(app.as_deref(), win_id, win_ix, &key)?;
            after_action(app.as_deref(), win_id, win_ix, !no_shot)
        }
        "hotkey" => {
            let key = flag_str(args, "--key").ok_or_else(|| "faltou --key".to_string())?;
            win32::hotkey(app.as_deref(), win_id, win_ix, &key)?;
            after_action(app.as_deref(), win_id, win_ix, !no_shot)
        }
        "wait" => {
            let text = flag_str(args, "--text");
            let enabled = flag_str(args, "--enabled");
            let wtitle = flag_str(args, "--window-title");
            let min_el = flag_usize(args, "--min-elements")?;
            if text.is_none() && enabled.is_none() && wtitle.is_none() && min_el.is_none() {
                return Err("informe --text, --enabled, --window-title ou --min-elements".into());
            }
            if app.is_none() && wtitle.is_none() {
                return Err("faltou --app".into());
            }
            let timeout = flag_u64(args, "--timeout")?.unwrap_or(10_000);
            let snap = win32::wait_for(
                app.as_deref(),
                win_id,
                win_ix,
                text.as_deref(),
                enabled.as_deref(),
                wtitle.as_deref(),
                min_el,
                timeout,
            )?;
            Ok(serde_json::to_value(snap).map_err(|e| e.to_string())?)
        }
        "batch" => {
            let raw = read_text_arg(args, "--steps", "--steps-stdin")?;
            let steps: Vec<Value> = serde_json::from_str(&raw).map_err(|e| format!("JSON invalido em --steps: {e}"))?;
            let mut results = Vec::with_capacity(steps.len());
            let total = steps.len();
            for (idx, step) in steps.iter().enumerate() {
                let sub = step["cmd"].as_str().ok_or_else(|| format!("passo {idx} sem campo 'cmd'"))?;
                if sub == "batch" {
                    return Err("batch aninhado nao permitido".into());
                }
                let mut step_args = Vec::new();
                if via_skill {
                    step_args.push("--via-skill".into());
                }
                if let Some(arr) = step.get("args").and_then(Value::as_array) {
                    for a in arr {
                        if let Some(s) = a.as_str() {
                            step_args.push(s.to_string());
                        }
                    }
                } else {
                    step_args.extend(mcp::json_to_cli_args(sub, step));
                }
                // Evita gerar screenshots intermediarios em sequencias multi-passo, a menos que solicitado.
                let is_last = idx + 1 == total;
                let explicit_shot = step.get("screenshot").and_then(Value::as_bool) == Some(true);
                if !is_last && !explicit_shot && !step_args.iter().any(|a| a == "--no-screenshot") {
                    step_args.push("--no-screenshot".into());
                }
                let res = exec_command(sub, &step_args)?;
                results.push(json!({ "step": idx, "cmd": sub, "result": res }));
            }
            Ok(json!({ "results": results }))
        }
        other => Err(format!("subcomando desconhecido: {other}")),
    }
}

fn after_action(app: Option<&str>, win_id: Option<u64>, win_ix: Option<usize>, capture: bool) -> Result<Value, String> {
    if let Some(a) = app {
        let snap = win32::get_app_state(a, win_id, win_ix, None, None, capture)?;
        return Ok(json!({ "acted": true, "snapshot": snap }));
    }
    if capture {
        let shot = win32::capture_desktop_png(None)?;
        return Ok(json!({ "acted": true, "screenshot": shot }));
    }
    Ok(json!({ "acted": true }))
}

fn read_text_arg(args: &[String], flag: &str, stdin_flag: &str) -> Result<String, String> {
    if has_flag(args, stdin_flag) {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map_err(|e| format!("ler stdin: {e}"))?;
        return Ok(s);
    }
    flag_str(args, flag).ok_or_else(|| format!("faltou {flag} ou {stdin_flag}"))
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn flag_str(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}

fn flag_usize(args: &[String], name: &str) -> Result<Option<usize>, String> {
    match flag_str(args, name) {
        Some(v) => v.parse::<usize>().map(Some).map_err(|_| format!("{name} invalido: {v}")),
        None => Ok(None),
    }
}

fn flag_u64(args: &[String], name: &str) -> Result<Option<u64>, String> {
    match flag_str(args, name) {
        Some(v) => v.parse::<u64>().map(Some).map_err(|_| format!("{name} invalido: {v}")),
        None => Ok(None),
    }
}

fn flag_i32(args: &[String], name: &str) -> Result<Option<i32>, String> {
    match flag_str(args, name) {
        Some(v) => v.parse::<i32>().map(Some).map_err(|_| format!("{name} invalido: {v}")),
        None => Ok(None),
    }
}

fn first_positional(args: &[String]) -> Option<String> {
    let mut skip_next = false;
    for a in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if a.starts_with("--") {
            if !matches!(a.as_str(), "--json" | "--no-screenshot" | "--desktop" | "--double" | "--background" | "--force" | "--text-stdin" | "--value-stdin" | "--steps-stdin" | "--via-skill" | "--via-paste" | "--enabled" | "--disabled") {
                skip_next = true;
            }
            continue;
        }
        return Some(a.clone());
    }
    None
}

fn is_computer_use_enabled() -> bool {
    if std::env::var("LUNA_COMPUTER_USE").ok().as_deref() == Some("1") {
        return true;
    }
    let Some(path) = prefs_path() else {
        return false;
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return false;
    };
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v["computer_use"].as_bool())
        .unwrap_or(false)
}

fn prefs_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from);
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    let dir_name = if cfg!(debug_assertions) || std::env::var("LUNA_DEV").ok().as_deref() == Some("1") {
        "luna-code-dev"
    } else {
        "luna-code"
    };
    base.map(|d| d.join(dir_name).join("prefs.json"))
}

fn print_help() {
    println!(
        "luna computer <comando> [opcoes] [--json]\n\n\
         Comandos:\n  capabilities | install-skill | list-apps | list-windows | launch-app | close-app\n  \
         get-app-state | screenshot | click | move-mouse | drag | scroll\n  \
         type-text | paste-text | set-value | press-key | hotkey | wait | batch"
    );
}
