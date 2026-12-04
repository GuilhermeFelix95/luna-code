//! Contrato de plugins da Luna (`luna-plugin.toml`), eventos e saida JSON.
//! Sem E/S: apenas estruturas compartilhadas entre daemon, CLI e UI.

use serde::{Deserialize, Serialize};

/// Manifesto `luna-plugin.toml` na raiz de um plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub build: Vec<PluginCommandHook>,
    #[serde(default)]
    pub startup: Vec<PluginCommandHook>,
    #[serde(default)]
    pub events: Vec<PluginEventHook>,
    #[serde(default)]
    pub actions: Vec<PluginActionDef>,
    #[serde(default)]
    pub panes: Vec<PluginPaneDef>,
    #[serde(default)]
    pub commands: Vec<PluginSlashCommandDef>,
}

/// Comando executado por um hook (`[[startup]]` ou `[[build]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCommandHook {
    pub command: Vec<String>,
}

/// Hook ligado a um evento do ciclo de vida da Luna (`[[events]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEventHook {
    pub on: String,
    pub command: Vec<String>,
}

/// Acao manual declarada pelo plugin (`[[actions]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginActionDef {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub command: Vec<String>,
}

/// Painel interativo no Terminal da Luna (`[[panes]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPaneDef {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub command: Vec<String>,
}

/// Comando de barra registrado no chat (`[[commands]]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSlashCommandDef {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub pane: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
}

/// Resumo de um plugin instalado para exibicao na UI e na CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub enabled: bool,
    pub compatible: bool,
    pub source: String,
    pub path: String,
    pub actions: Vec<PluginActionDef>,
    #[serde(default)]
    pub panes: Vec<PluginPaneDef>,
    #[serde(default)]
    pub commands: Vec<PluginSlashCommandDef>,
    pub events: Vec<String>,
    pub startup_hooks: usize,
}

/// Payload JSON enviado no `stdin` ao executar um hook ou acao do plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEventPayload {
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
}

/// Toast/notificacao retornada no `stdout` JSON de um plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginToast {
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// `"info"`, `"warning"` ou `"error"`.
    #[serde(default = "default_toast_level")]
    pub level: String,
}

fn default_toast_level() -> String {
    "info".to_string()
}

/// Visual retornado no `stdout` JSON de um plugin (HTML ou Markdown).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginVisual {
    pub title: String,
    /// `"html"` ou `"markdown"`.
    #[serde(default = "default_visual_kind")]
    pub kind: String,
    pub content: String,
}

fn default_visual_kind() -> String {
    "html".to_string()
}

/// Pedido para abrir um comando no Terminal integrado da Luna.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginTerminalCommand {
    pub command: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

/// Contrato JSON opcional retornado pelo plugin no `stdout`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOutput {
    #[serde(default)]
    pub toast: Option<PluginToast>,
    #[serde(default)]
    pub visual: Option<PluginVisual>,
    #[serde(default)]
    pub open_terminal: Option<PluginTerminalCommand>,
    #[serde(default)]
    pub badge: Option<String>,
    #[serde(default)]
    pub log: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

/// Registro de execucao recente de um plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLogEntry {
    pub timestamp: u64,
    pub plugin_id: String,
    pub trigger: String,
    pub success: bool,
    pub summary: String,
}

/// Notificacao emitida pelo daemon para a UI quando um plugin produz saida.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOutputNotification {
    pub plugin_id: String,
    pub plugin_name: String,
    pub trigger: String,
    pub output: PluginOutput,
}

/// Parametros de `plugin.install`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInstallParams {
    pub source: String,
}

/// Parametros de `plugin.remove` e `plugin.reload`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginIdParams {
    pub id: String,
}

/// Parametros de `plugin.set_enabled`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginSetEnabledParams {
    pub id: String,
    pub enabled: bool,
}

/// Parametros de `plugin.run_action`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRunActionParams {
    pub id: String,
    pub action_id: String,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub args: Option<String>,
}

/// Parametros de `plugin.open_pane`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOpenPaneParams {
    pub id: String,
    pub pane_id: String,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub args: Option<String>,
}

/// Especificacao resolvida para abrir um `[[panes]]` no Terminal PTY da UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginPaneLaunch {
    pub plugin_id: String,
    pub plugin_name: String,
    pub pane_id: String,
    pub title: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub envs: Vec<(String, String)>,
}

/// Parametros de `plugin.run_command` (slash command).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRunCommandParams {
    pub id: String,
    pub command_name: String,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub args: Option<String>,
}

/// Parametros de `plugin.control_emit` (usado por `luna notify`, `luna visual`, `luna terminal`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginControlEmitParams {
    #[serde(default = "default_control_plugin_id")]
    pub plugin_id: String,
    #[serde(default = "default_control_plugin_name")]
    pub plugin_name: String,
    #[serde(default = "default_control_trigger")]
    pub trigger: String,
    pub output: PluginOutput,
}

fn default_control_plugin_id() -> String {
    "luna-cli".to_string()
}

fn default_control_plugin_name() -> String {
    "Luna CLI".to_string()
}

fn default_control_trigger() -> String {
    "cli".to_string()
}

/// Parametros de `plugin.logs`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginLogsParams {
    #[serde(default)]
    pub id: Option<String>,
}

/// Resultado de `plugin.run_action`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRunActionResult {
    pub plugin_id: String,
    pub action_id: String,
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    pub output: Option<PluginOutput>,
}

/// Tenta interpretar o `stdout` de um plugin como `PluginOutput` JSON.
/// Se nao for um objeto JSON valido do contrato, retorna `None`.
pub fn parse_plugin_output(stdout: &str) -> Option<PluginOutput> {
    let trimmed = stdout.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let parsed: PluginOutput = serde_json::from_str(trimmed).ok()?;
    if parsed.toast.is_none()
        && parsed.visual.is_none()
        && parsed.open_terminal.is_none()
        && parsed.badge.is_none()
        && parsed.log.is_none()
        && parsed.message.is_none()
    {
        return None;
    }
    Some(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpreta_saida_json_de_toast_e_visual() {
        let raw = r#"{"toast":{"title":"Ok","body":"Feito","level":"warning"},"log":"registrado"}"#;
        let out = parse_plugin_output(raw).expect("deve interpretar JSON valido");
        let toast = out.toast.expect("deve conter toast");
        assert_eq!(toast.title, "Ok");
        assert_eq!(toast.body, "Feito");
        assert_eq!(toast.level, "warning");
        assert_eq!(out.log.as_deref(), Some("registrado"));

        let vis_raw = r#"{"visual":{"title":"Relatorio","content":"<h1>Oi</h1>"}}"#;
        let vis_out = parse_plugin_output(vis_raw).expect("deve interpretar visual");
        let vis = vis_out.visual.expect("deve conter visual");
        assert_eq!(vis.kind, "html");
        assert_eq!(vis.content, "<h1>Oi</h1>");
    }

    #[test]
    fn ignora_texto_comum_ou_json_vazio() {
        assert!(parse_plugin_output("apenas um log normal").is_none());
        assert!(parse_plugin_output("{}").is_none());
        assert!(parse_plugin_output("{invalido").is_none());
    }
}

