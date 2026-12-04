//! Motor de plugins da Luna (`luna-plugin.toml`), inspirado no modelo do Herdr.
//!
//! - Descobre plugins em `~/.luna/plugins/`, `~/.luna/local-plugins/` e caminhos locais vinculados.
//! - Instala plugins por pasta local ou repositorio GitHub (`owner/repo` / URL git), rodando `[[build]]`.
//! - Executa `[[startup]]`, `[[events]]` e `[[actions]]` como processos externos isolados.

use luna_protocol::plugins::{
    PluginEventPayload, PluginInfo, PluginLogEntry, PluginManifest, PluginOutput,
    PluginOutputNotification, PluginPaneLaunch, PluginRunActionResult, PluginTerminalCommand,
    parse_plugin_output,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_LOG_ENTRIES: usize = 200;
const HOOK_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PluginsStateFile {
    #[serde(default)]
    disabled: Vec<String>,
    /// id -> caminho local vinculado (fora de ~/.luna/plugins)
    #[serde(default)]
    linked: BTreeMap<String, String>,
    /// id -> origem original (ex: "owner/repo" ou "local")
    #[serde(default)]
    sources: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
struct LoadedPlugin {
    manifest: PluginManifest,
    dir: PathBuf,
    enabled: bool,
    compatible: bool,
    source: String,
}

/// Gerenciador de plugins thread-safe compartilhado entre `Core` e `luna plugin`.
#[derive(Clone)]
pub struct PluginManager {
    inner: Arc<Mutex<PluginManagerInner>>,
}

struct PluginManagerInner {
    home: PathBuf,
    state: PluginsStateFile,
    plugins: BTreeMap<String, LoadedPlugin>,
    logs: VecDeque<PluginLogEntry>,
}

fn default_luna_home() -> PathBuf {
    if let Some(custom) = std::env::var_os("LUNA_PLUGINS_HOME") {
        let p = PathBuf::from(custom);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".luna")
}

fn current_platform() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn hidden_command(program: &str) -> Command {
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

fn is_compatible_platform(platforms: &[String]) -> bool {
    if platforms.is_empty() {
        return true;
    }
    let cur = current_platform();
    platforms.iter().any(|p| p.eq_ignore_ascii_case(cur))
}

fn read_manifest(dir: &Path) -> Result<PluginManifest, String> {
    let manifest_path = dir.join("luna-plugin.toml");
    let raw = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("nao consegui ler {}: {e}", manifest_path.display()))?;
    let manifest: PluginManifest =
        toml::from_str(&raw).map_err(|e| format!("manifesto invalido em {}: {e}", manifest_path.display()))?;
    if manifest.id.trim().is_empty() {
        return Err(format!("campo `id` vazio em {}", manifest_path.display()));
    }
    if manifest.name.trim().is_empty() {
        return Err(format!("campo `name` vazio em {}", manifest_path.display()));
    }
    Ok(manifest)
}

fn load_state(home: &Path) -> PluginsStateFile {
    let path = home.join("plugins-state.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return PluginsStateFile::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_state(home: &Path, state: &PluginsStateFile) -> Result<(), String> {
    std::fs::create_dir_all(home).map_err(|e| format!("erro criando {}: {e}", home.display()))?;
    let path = home.join("plugins-state.json");
    let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    std::fs::write(path, json).map_err(|e| format!("erro salvando plugins-state.json: {e}"))
}

impl Default for PluginManager {
    fn default() -> Self {
        Self::new(default_luna_home())
    }
}

impl PluginManager {
    /// Cria o gerenciador usando `home` como raiz (ex: `~/.luna`).
    pub fn new(home: PathBuf) -> Self {
        let state = load_state(&home);
        let mgr = Self {
            inner: Arc::new(Mutex::new(PluginManagerInner {
                home,
                state,
                plugins: BTreeMap::new(),
                logs: VecDeque::with_capacity(MAX_LOG_ENTRIES),
            })),
        };
        mgr.reload();
        mgr
    }

    pub fn home(&self) -> PathBuf {
        self.inner.lock().unwrap().home.clone()
    }

    /// Rele todos os manifestos de `~/.luna/plugins/`, `~/.luna/local-plugins/` e caminhos vinculados.
    pub fn reload(&self) -> Vec<PluginInfo> {
        let mut guard = self.inner.lock().unwrap();
        guard.state = load_state(&guard.home);
        guard.plugins.clear();

        let plugins_dir = guard.home.join("plugins");
        let local_dir = guard.home.join("local-plugins");
        let _ = std::fs::create_dir_all(&plugins_dir);
        let _ = std::fs::create_dir_all(&local_dir);

        let mut candidates: Vec<(PathBuf, String)> = Vec::new();
        for (dir, default_src) in [(&plugins_dir, "github/instalado"), (&local_dir, "local")] {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if path.is_dir() && !name.starts_with('.') && path.join("luna-plugin.toml").is_file() {
                        candidates.push((path, default_src.to_string()));
                    }
                }
            }
        }
        for (id, linked_path) in &guard.state.linked {
            let p = PathBuf::from(linked_path);
            if p.is_dir() && p.join("luna-plugin.toml").is_file() {
                let src = guard.state.sources.get(id).cloned().unwrap_or_else(|| "local".to_string());
                candidates.push((p, src));
            }
        }

        for (dir, fallback_src) in candidates {
            if let Ok(manifest) = read_manifest(&dir) {
                let id = manifest.id.clone();
                let enabled = !guard.state.disabled.iter().any(|d| d == &id);
                let compatible = is_compatible_platform(&manifest.platforms);
                let source = guard.state.sources.get(&id).cloned().unwrap_or(fallback_src);
                guard.plugins.insert(
                    id,
                    LoadedPlugin { manifest, dir, enabled, compatible, source },
                );
            }
        }

        Self::list_locked(&guard)
    }

    fn list_locked(guard: &PluginManagerInner) -> Vec<PluginInfo> {
        guard
            .plugins
            .values()
            .map(|p| PluginInfo {
                id: p.manifest.id.clone(),
                name: p.manifest.name.clone(),
                version: p.manifest.version.clone(),
                description: p.manifest.description.clone(),
                author: p.manifest.author.clone(),
                enabled: p.enabled,
                compatible: p.compatible,
                source: p.source.clone(),
                path: clean_display_path(&p.dir),
                actions: p.manifest.actions.clone(),
                panes: p.manifest.panes.clone(),
                commands: p.manifest.commands.clone(),
                events: p.manifest.events.iter().map(|e| e.on.clone()).collect(),
                startup_hooks: p.manifest.startup.len(),
            })
            .collect()
    }

    pub fn list(&self) -> Vec<PluginInfo> {
        let guard = self.inner.lock().unwrap();
        Self::list_locked(&guard)
    }

    pub fn logs(&self, plugin_id: Option<&str>) -> Vec<PluginLogEntry> {
        let guard = self.inner.lock().unwrap();
        guard
            .logs
            .iter()
            .filter(|l| plugin_id.is_none_or(|id| l.plugin_id == id))
            .cloned()
            .collect()
    }

    fn push_log(&self, entry: PluginLogEntry) {
        let mut guard = self.inner.lock().unwrap();
        if guard.logs.len() >= MAX_LOG_ENTRIES {
            guard.logs.pop_front();
        }
        guard.logs.push_back(entry);
    }

    /// Instala um plugin a partir de uma pasta local (vincula sem copiar) ou repositorio GitHub (`owner/repo` / URL git).
    pub fn install(&self, source: &str) -> Result<PluginInfo, String> {
        let trimmed = source.trim();
        if trimmed.is_empty() {
            return Err("origem do plugin vazia".to_string());
        }

        let local_candidate = PathBuf::from(trimmed);
        if local_candidate.exists() {
            if !local_candidate.is_dir() {
                return Err(format!("caminho nao e uma pasta: {}", local_candidate.display()));
            }
            let abs = clean_path(std::fs::canonicalize(&local_candidate).unwrap_or(local_candidate));
            let manifest = read_manifest(&abs)?;
            let id = manifest.id.clone();

            {
                let mut guard = self.inner.lock().unwrap();
                guard.state.disabled.retain(|d| d != &id);
                guard.state.linked.insert(id.clone(), abs.to_string_lossy().to_string());
                guard.state.sources.insert(id.clone(), "local".to_string());
                save_state(&guard.home, &guard.state)?;
            }
            self.reload();
            self.push_log(PluginLogEntry {
                timestamp: now_secs(),
                plugin_id: id.clone(),
                trigger: "install".to_string(),
                success: true,
                summary: format!("Plugin local vinculado: {}", abs.display()),
            });
            return self
                .list()
                .into_iter()
                .find(|p| p.id == id)
                .ok_or_else(|| "plugin nao encontrado apos registro".to_string());
        }

        // Caso contrario, trata como owner/repo ou URL git.
        let git_url = normalize_git_source(trimmed)?;
        let home = self.home();
        let plugins_dir = home.join("plugins");
        std::fs::create_dir_all(&plugins_dir)
            .map_err(|e| format!("erro criando pasta de plugins: {e}"))?;
        let staging = plugins_dir.join(format!(".staging-{}", now_secs()));
        if staging.exists() {
            let _ = std::fs::remove_dir_all(&staging);
        }

        let clone_out = hidden_command("git")
            .args(["clone", "--depth", "1", &git_url, &staging.to_string_lossy()])
            .output()
            .map_err(|e| format!("erro executando git clone: {e}"))?;
        if !clone_out.status.success() {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!(
                "git clone falhou: {}",
                String::from_utf8_lossy(&clone_out.stderr).trim()
            ));
        }

        let manifest = match read_manifest(&staging) {
            Ok(m) => m,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(e);
            }
        };
        let id = manifest.id.clone();
        let dest = plugins_dir.join(&id);
        if dest.exists() {
            let _ = std::fs::remove_dir_all(&dest);
        }
        std::fs::rename(&staging, &dest).map_err(|e| {
            let _ = std::fs::remove_dir_all(&staging);
            format!("erro movendo plugin para {}: {e}", dest.display())
        })?;

        for hook in &manifest.build {
            if let Err(e) = run_raw_command(&dest, &home.join("plugin-data").join(&id), &hook.command, None, &[]) {
                return Err(format!("hook [[build]] falhou: {e}"));
            }
        }

        {
            let mut guard = self.inner.lock().unwrap();
            guard.state.disabled.retain(|d| d != &id);
            guard.state.linked.remove(&id);
            guard.state.sources.insert(id.clone(), trimmed.to_string());
            save_state(&guard.home, &guard.state)?;
        }
        self.reload();
        self.push_log(PluginLogEntry {
            timestamp: now_secs(),
            plugin_id: id.clone(),
            trigger: "install".to_string(),
            success: true,
            summary: format!("Plugin instalado de {trimmed}"),
        });
        self.list()
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| "plugin nao encontrado apos instalacao".to_string())
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<PluginInfo, String> {
        {
            let mut guard = self.inner.lock().unwrap();
            if !guard.plugins.contains_key(id) {
                return Err(format!("plugin nao encontrado: {id}"));
            }
            if enabled {
                guard.state.disabled.retain(|d| d != id);
            } else if !guard.state.disabled.iter().any(|d| d == id) {
                guard.state.disabled.push(id.to_string());
            }
            save_state(&guard.home, &guard.state)?;
        }
        self.reload();
        self.list()
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| format!("plugin nao encontrado: {id}"))
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let (home, dir_to_delete) = {
            let mut guard = self.inner.lock().unwrap();
            let plugin = guard
                .plugins
                .get(id)
                .cloned()
                .ok_or_else(|| format!("plugin nao encontrado: {id}"))?;
            let managed_root = guard.home.join("plugins");
            let local_root = guard.home.join("local-plugins");
            let is_managed = plugin.dir.starts_with(&managed_root) || plugin.dir.starts_with(&local_root);

            guard.state.disabled.retain(|d| d != id);
            guard.state.linked.remove(id);
            guard.state.sources.remove(id);
            save_state(&guard.home, &guard.state)?;
            (guard.home.clone(), if is_managed { Some(plugin.dir) } else { None })
        };

        if let Some(dir) = dir_to_delete {
            let _ = std::fs::remove_dir_all(dir);
        }
        let _ = home;
        self.reload();
        Ok(())
    }

    /// Executa uma `[[actions]]` especifica de um plugin.
    pub fn run_action(
        &self,
        id: &str,
        action_id: &str,
        workspace_path: Option<&str>,
    ) -> Result<PluginRunActionResult, String> {
        self.run_action_with_args(id, action_id, workspace_path, None)
    }

    pub fn run_action_with_args(
        &self,
        id: &str,
        action_id: &str,
        workspace_path: Option<&str>,
        args: Option<&str>,
    ) -> Result<PluginRunActionResult, String> {
        let (plugin, data_dir) = self.get_ready_plugin(id)?;
        let action = plugin
            .manifest
            .actions
            .iter()
            .find(|a| a.id == action_id)
            .ok_or_else(|| format!("acao `{action_id}` nao existe no plugin `{id}`"))?;

        self.exec_direct(
            &plugin,
            &data_dir,
            &action.command,
            PluginEventPayload {
                event: "action".to_string(),
                action_id: Some(action_id.to_string()),
                workspace_path: workspace_path.map(ToString::to_string),
                session_id: None,
                agent: None,
                detail: None,
                args: args.map(ToString::to_string),
            },
            &format!("action:{action_id}"),
        )
    }

    /// Resolve os dados para abrir um `[[panes]]` no Terminal PTY da Luna.
    pub fn resolve_pane_launch(
        &self,
        id: &str,
        pane_id: &str,
        workspace_path: Option<&str>,
        args: Option<&str>,
    ) -> Result<PluginPaneLaunch, String> {
        let (plugin, data_dir) = self.get_ready_plugin(id)?;
        let pane = plugin
            .manifest
            .panes
            .iter()
            .find(|p| p.id == pane_id)
            .ok_or_else(|| format!("pane `{pane_id}` nao existe no plugin `{id}`"))?;
        let (program, cmd_args) = pane
            .command
            .split_first()
            .ok_or_else(|| format!("comando vazio no pane `{pane_id}`"))?;
        let exe = resolve_executable(&plugin.dir, program);
        let payload = PluginEventPayload {
            event: "pane".to_string(),
            action_id: Some(pane_id.to_string()),
            workspace_path: workspace_path.map(ToString::to_string),
            session_id: None,
            agent: None,
            detail: None,
            args: args.map(ToString::to_string),
        };
        let envs = build_env_vars(&plugin.manifest.id, &plugin.dir, &data_dir, &payload);
        let mut final_args = cmd_args.to_vec();
        if let Some(extra) = args
            && !extra.trim().is_empty()
        {
            final_args.push(extra.trim().to_string());
        }
        Ok(PluginPaneLaunch {
            plugin_id: plugin.manifest.id.clone(),
            plugin_name: plugin.manifest.name.clone(),
            pane_id: pane.id.clone(),
            title: pane.title.clone(),
            program: exe,
            args: final_args,
            cwd: clean_display_path(&plugin.dir),
            envs,
        })
    }

    /// Executa um `[[commands]]` (slash command `/nome`).
    pub fn run_slash_command(
        &self,
        id: &str,
        command_name: &str,
        workspace_path: Option<&str>,
        args: Option<&str>,
    ) -> Result<PluginRunActionResult, String> {
        let (plugin, data_dir) = self.get_ready_plugin(id)?;
        let clean_name = command_name.trim().trim_start_matches('/');
        let cmd_def = plugin
            .manifest
            .commands
            .iter()
            .find(|c| c.name.trim_start_matches('/').eq_ignore_ascii_case(clean_name))
            .ok_or_else(|| format!("comando `/{clean_name}` nao existe no plugin `{id}`"))?;

        if let Some(ref pane_id) = cmd_def.pane {
            let launch = self.resolve_pane_launch(id, pane_id, workspace_path, args)?;
            let mut full_cmd = vec![launch.program];
            full_cmd.extend(launch.args);
            let output = PluginOutput {
                open_terminal: Some(PluginTerminalCommand {
                    command: full_cmd,
                    cwd: Some(launch.cwd),
                    title: Some(launch.title),
                }),
                message: Some(format!("Abrindo pane `{pane_id}`")),
                ..PluginOutput::default()
            };
            return Ok(PluginRunActionResult {
                plugin_id: id.to_string(),
                action_id: format!("/{clean_name}"),
                success: true,
                stdout: String::new(),
                stderr: String::new(),
                output: Some(output),
            });
        }
        if let Some(ref action_id) = cmd_def.action {
            return self.run_action_with_args(id, action_id, workspace_path, args);
        }

        self.exec_direct(
            &plugin,
            &data_dir,
            &cmd_def.command,
            PluginEventPayload {
                event: "command".to_string(),
                action_id: Some(format!("/{clean_name}")),
                workspace_path: workspace_path.map(ToString::to_string),
                session_id: None,
                agent: None,
                detail: None,
                args: args.map(ToString::to_string),
            },
            &format!("command:/{clean_name}"),
        )
    }

    fn get_ready_plugin(&self, id: &str) -> Result<(LoadedPlugin, PathBuf), String> {
        let guard = self.inner.lock().unwrap();
        let p = guard
            .plugins
            .get(id)
            .cloned()
            .ok_or_else(|| format!("plugin nao encontrado: {id}"))?;
        if !p.enabled {
            return Err(format!("plugin `{id}` esta desativado"));
        }
        if !p.compatible {
            return Err(format!("plugin `{id}` nao e compativel com {}", current_platform()));
        }
        Ok((p, guard.home.join("plugin-data").join(id)))
    }

    fn exec_direct(
        &self,
        plugin: &LoadedPlugin,
        data_dir: &Path,
        command: &[String],
        payload: PluginEventPayload,
        trigger: &str,
    ) -> Result<PluginRunActionResult, String> {
        let id = plugin.manifest.id.clone();
        let stdin_json = serde_json::to_string(&payload).ok();
        let envs = build_env_vars(&id, &plugin.dir, data_dir, &payload);
        let res = run_raw_command(&plugin.dir, data_dir, command, stdin_json.as_deref(), &envs);
        match res {
            Ok((success, stdout, stderr)) => {
                let output = parse_plugin_output(&stdout);
                let summary = output
                    .as_ref()
                    .and_then(|o| o.log.clone().or_else(|| o.message.clone()))
                    .unwrap_or_else(|| {
                        let t = stdout.trim();
                        if t.is_empty() {
                            format!("{trigger} concluido")
                        } else {
                            t.lines().next().unwrap_or("").to_string()
                        }
                    });
                self.push_log(PluginLogEntry {
                    timestamp: now_secs(),
                    plugin_id: id.clone(),
                    trigger: trigger.to_string(),
                    success,
                    summary,
                });
                Ok(PluginRunActionResult {
                    plugin_id: id,
                    action_id: payload.action_id.unwrap_or_else(|| trigger.to_string()),
                    success,
                    stdout,
                    stderr,
                    output,
                })
            }
            Err(e) => {
                self.push_log(PluginLogEntry {
                    timestamp: now_secs(),
                    plugin_id: id,
                    trigger: trigger.to_string(),
                    success: false,
                    summary: e.clone(),
                });
                Err(e)
            }
        }
    }

    /// Dispara hooks `[[startup]]` de todos os plugins ativos e compativeis.
    pub fn run_startup_hooks(&self) -> Vec<PluginOutputNotification> {
        let targets: Vec<(LoadedPlugin, PathBuf)> = {
            let guard = self.inner.lock().unwrap();
            guard
                .plugins
                .values()
                .filter(|p| p.enabled && p.compatible && !p.manifest.startup.is_empty())
                .map(|p| (p.clone(), guard.home.join("plugin-data").join(&p.manifest.id)))
                .collect()
        };

        let payload = PluginEventPayload {
            event: "app.started".to_string(),
            action_id: None,
            workspace_path: None,
            session_id: None,
            agent: None,
            detail: None,
            args: None,
        };
        let mut notifications = Vec::new();
        for (plugin, data_dir) in targets {
            for hook in &plugin.manifest.startup {
                if let Some(notif) = self.exec_hook(&plugin, &data_dir, &hook.command, &payload, "startup") {
                    notifications.push(notif);
                }
            }
        }
        notifications
    }

    /// Dispara hooks `[[events]]` cujo campo `on` corresponde a `payload.event`.
    pub fn emit_event(&self, payload: &PluginEventPayload) -> Vec<PluginOutputNotification> {
        let targets: Vec<(LoadedPlugin, PathBuf, Vec<Vec<String>>)> = {
            let guard = self.inner.lock().unwrap();
            guard
                .plugins
                .values()
                .filter(|p| p.enabled && p.compatible)
                .filter_map(|p| {
                    let cmds: Vec<Vec<String>> = p
                        .manifest
                        .events
                        .iter()
                        .filter(|e| e.on == payload.event || e.on == "*")
                        .map(|e| e.command.clone())
                        .collect();
                    if cmds.is_empty() {
                        None
                    } else {
                        let data_dir = guard.home.join("plugin-data").join(&p.manifest.id);
                        Some((p.clone(), data_dir, cmds))
                    }
                })
                .collect()
        };

        let mut notifications = Vec::new();
        for (plugin, data_dir, cmds) in targets {
            for cmd in cmds {
                if let Some(notif) = self.exec_hook(&plugin, &data_dir, &cmd, payload, &payload.event) {
                    notifications.push(notif);
                }
            }
        }
        notifications
    }

    fn exec_hook(
        &self,
        plugin: &LoadedPlugin,
        data_dir: &Path,
        command: &[String],
        payload: &PluginEventPayload,
        trigger: &str,
    ) -> Option<PluginOutputNotification> {
        let stdin_json = serde_json::to_string(payload).ok();
        let envs = build_env_vars(&plugin.manifest.id, &plugin.dir, data_dir, payload);
        match run_raw_command(&plugin.dir, data_dir, command, stdin_json.as_deref(), &envs) {
            Ok((success, stdout, stderr)) => {
                let output = parse_plugin_output(&stdout);
                let summary = output
                    .as_ref()
                    .and_then(|o| o.log.clone().or_else(|| o.message.clone()))
                    .unwrap_or_else(|| {
                        let first = stdout.trim().lines().next().unwrap_or("");
                        if !first.is_empty() {
                            first.to_string()
                        } else if !stderr.trim().is_empty() {
                            stderr.trim().lines().next().unwrap_or("").to_string()
                        } else if success {
                            "ok".to_string()
                        } else {
                            "falhou".to_string()
                        }
                    });
                self.push_log(PluginLogEntry {
                    timestamp: now_secs(),
                    plugin_id: plugin.manifest.id.clone(),
                    trigger: trigger.to_string(),
                    success,
                    summary,
                });
                output.map(|out| PluginOutputNotification {
                    plugin_id: plugin.manifest.id.clone(),
                    plugin_name: plugin.manifest.name.clone(),
                    trigger: trigger.to_string(),
                    output: out,
                })
            }
            Err(e) => {
                self.push_log(PluginLogEntry {
                    timestamp: now_secs(),
                    plugin_id: plugin.manifest.id.clone(),
                    trigger: trigger.to_string(),
                    success: false,
                    summary: e,
                });
                None
            }
        }
    }
}

fn normalize_git_source(source: &str) -> Result<String, String> {
    if source.starts_with("https://")
        || source.starts_with("http://")
        || source.starts_with("git@")
        || source.starts_with("ssh://")
        || source.starts_with("file://")
    {
        return Ok(source.to_string());
    }
    let parts: Vec<&str> = source.split('/').collect();
    if parts.len() == 2 && !parts[0].is_empty() && !parts[1].is_empty() && !source.contains(' ') {
        return Ok(format!("https://github.com/{}/{}.git", parts[0], parts[1]));
    }
    Err(format!("origem invalida `{source}`: informe uma pasta local, `owner/repo` ou URL git"))
}

fn build_env_vars(
    plugin_id: &str,
    plugin_dir: &Path,
    data_dir: &Path,
    payload: &PluginEventPayload,
) -> Vec<(String, String)> {
    let mut envs = vec![
        ("LUNA_ENV".to_string(), "1".to_string()),
        ("LUNA_EVENT".to_string(), payload.event.clone()),
        ("LUNA_PLUGIN_ID".to_string(), plugin_id.to_string()),
        ("LUNA_PLUGIN_DIR".to_string(), clean_display_path(plugin_dir)),
        ("LUNA_PLUGIN_DATA_DIR".to_string(), clean_display_path(data_dir)),
    ];
    if let Ok(suffix) = std::env::var("LUNA_ENDPOINT_SUFFIX")
        && !suffix.is_empty()
    {
        envs.push(("LUNA_ENDPOINT_SUFFIX".to_string(), suffix));
    } else if cfg!(debug_assertions) || std::env::var("LUNA_DEV").ok().as_deref() == Some("1") {
        envs.push(("LUNA_ENDPOINT_SUFFIX".to_string(), "dev".to_string()));
    }
    if let Some(ws) = &payload.workspace_path {
        envs.push(("LUNA_WORKSPACE_PATH".to_string(), ws.clone()));
    }
    if let Some(sid) = &payload.session_id {
        envs.push(("LUNA_SESSION_ID".to_string(), sid.clone()));
    }
    if let Some(agent) = &payload.agent {
        envs.push(("LUNA_AGENT".to_string(), agent.clone()));
    }
    if let Some(args) = &payload.args {
        envs.push(("LUNA_ARGS".to_string(), args.clone()));
    }
    envs
}

fn clean_display_path(p: &Path) -> String {
    let s = p.to_string_lossy().to_string();
    #[cfg(windows)]
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        return stripped.to_string();
    }
    s
}

fn clean_path(p: PathBuf) -> PathBuf {
    PathBuf::from(clean_display_path(&p))
}

fn resolve_executable(plugin_dir: &Path, program: &str) -> String {
    let p = Path::new(program);
    if p.is_relative() && (program.contains('/') || program.contains('\\')) {
        let joined = plugin_dir.join(p);
        if joined.exists() {
            return joined.to_string_lossy().to_string();
        }
        #[cfg(windows)]
        {
            let with_exe = plugin_dir.join(format!("{program}.exe"));
            if with_exe.exists() {
                return with_exe.to_string_lossy().to_string();
            }
        }
    }
    program.to_string()
}

fn run_raw_command(
    plugin_dir: &Path,
    data_dir: &Path,
    command: &[String],
    stdin_data: Option<&str>,
    envs: &[(String, String)],
) -> Result<(bool, String, String), String> {
    let (program, args) = command
        .split_first()
        .ok_or_else(|| "comando vazio no manifesto do plugin".to_string())?;
    let _ = std::fs::create_dir_all(data_dir);

    let exe = resolve_executable(plugin_dir, program);
    let mut cmd = hidden_command(&exe);
    cmd.args(args)
        .current_dir(plugin_dir)
        .stdin(if stdin_data.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }

    let mut child = cmd.spawn().map_err(|e| format!("erro ao iniciar `{exe}`: {e}"))?;
    if let Some(input) = stdin_data
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(input.as_bytes());
    }

    let deadline = std::time::Instant::now() + HOOK_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let out = child.wait_with_output().map_err(|e| format!("erro lendo saida: {e}"))?;
                return Ok((
                    out.status.success(),
                    String::from_utf8_lossy(&out.stdout).to_string(),
                    String::from_utf8_lossy(&out.stderr).to_string(),
                ));
            }
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("tempo limite excedido ({}s)", HOOK_TIMEOUT.as_secs()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("erro aguardando processo: {e}")),
        }
    }
}
