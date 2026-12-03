//! Testes de integracao para models.list, session.set_model, session.set_permission_mode,
//! session.rename, workspaces, persistencia SQLite entre reinicios e plano B de retomada.

mod common;

use common::*;
use luna_adapters::{AnyAdapter, Error, Script, ScriptedAdapter, Step, Turn};
use luna_core::{AdapterFactory, BoxFuture, Core, CoreConfig, FactoryError, SessionOptions};
use luna_ipc::{client::CallError, Listener};
use luna_protocol::{
    api::{error_code, HistorySearchParams, ModelInfo, SessionCreateParams, SessionState, WorkspaceUpdateParams},
    Event, Role,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::mpsc;

struct CustomFactory {
    probe_calls: AtomicUsize,
    fail_probe: AtomicBool,
    auth_fail: AtomicBool,
    reject_resume: AtomicBool,
    reject_model_on_start: AtomicBool,
    missing_cli: AtomicBool,
}

impl CustomFactory {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            probe_calls: AtomicUsize::new(0),
            fail_probe: AtomicBool::new(false),
            auth_fail: AtomicBool::new(false),
            reject_resume: AtomicBool::new(false),
            reject_model_on_start: AtomicBool::new(false),
            missing_cli: AtomicBool::new(false),
        })
    }
}

struct WrapperFactory(Arc<CustomFactory>);

impl AdapterFactory for WrapperFactory {
    fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        self.create_with_options(cli, cwd, &SessionOptions::default())
    }

    fn create_with_options(
        &self,
        cli: &str,
        cwd: &Path,
        opts: &SessionOptions,
    ) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        if self.0.missing_cli.load(Ordering::SeqCst) {
            let source = std::io::Error::from(std::io::ErrorKind::NotFound);
            return Err(FactoryError::Adapter(Error::Spawn { command: "agy".into(), source }));
        }
        if self.0.auth_fail.load(Ordering::SeqCst) {
            return Err(FactoryError::Adapter(Error::NotAuthenticated { hint: "agy acp --login".into() }));
        }
        if self.0.reject_model_on_start.load(Ordering::SeqCst) && (opts.model.is_some() || opts.effort.is_some()) {
            return Err(FactoryError::Adapter(Error::Unsupported("modelo antigo nao existe mais".into())));
        }
        let session_ref = if self.0.reject_resume.load(Ordering::SeqCst) { "novo_ref" } else { "ses_persist" };
        let script = Script {
            session_ref: session_ref.into(),
            turns: vec![Turn {
                steps: vec![Step::Emit(Event::MessageFinal {
                    id: "a1".into(),
                    role: Role::Assistant,
                    text: "chave sk-1234567890abcdef1234 salva".into(),
                })],
            }],
        };
        let (a, rx) = ScriptedAdapter::new(cli, &cwd.display().to_string(), script);
        Ok((a.into(), rx))
    }

    fn list_models<'a>(&'a self, cli: &'a str, _cwd: &'a Path) -> BoxFuture<'a, Result<Vec<ModelInfo>, FactoryError>> {
        Box::pin(async move {
            self.0.probe_calls.fetch_add(1, Ordering::SeqCst);
            if self.0.auth_fail.load(Ordering::SeqCst) {
                return Err(FactoryError::Adapter(Error::NotAuthenticated { hint: "agy acp --login".into() }));
            }
            if self.0.fail_probe.load(Ordering::SeqCst) {
                return Err(FactoryError::Adapter(Error::Protocol("falha de sonda".into())));
            }
            match cli {
                "scripted" | "antigravity" => Ok(vec![
                    ModelInfo { id: "m-padrao".into(), name: "Padrao".into(), default: true, efforts: vec!["low".into(), "high".into()] },
                    ModelInfo { id: "m-sem-effort".into(), name: "Sem Effort".into(), default: false, efforts: vec![] },
                ]),
                other => Err(FactoryError::Unsupported(format!("CLI nao suportada: {other}"))),
            }
        })
    }
}

fn start_with_factory(f: Arc<CustomFactory>, db_path: Option<PathBuf>) -> Daemon {
    let endpoint = unique();
    let listener = Listener::bind(&endpoint).expect("bind");
    let cfg = CoreConfig { db_path, ..CoreConfig::default() };
    let task = tokio::spawn(luna_core::serve(Core::with_config(WrapperFactory(f), cfg), listener));
    Daemon { endpoint, task }
}

fn temp_dir_named(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("luna-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn models_list_cache_por_cli_refresh_e_erros() {
    let f = CustomFactory::new();
    let d = start_with_factory(f.clone(), None);
    let (c, _n) = connect(&d).await;

    // Falha nao entra em cache.
    f.fail_probe.store(true, Ordering::SeqCst);
    let err = c.models_list("antigravity", None, false).await.unwrap_err();
    assert_eq!(err.code(), Some(error_code::MODELS_UNAVAILABLE));

    // Sem autenticacao -> -32012 com hint.
    f.fail_probe.store(false, Ordering::SeqCst);
    f.auth_fail.store(true, Ordering::SeqCst);
    let err = c.models_list("antigravity", None, false).await.unwrap_err();
    assert_eq!(err.code(), Some(error_code::CLI_NOT_AUTHENTICATED));
    assert!(matches!(err, CallError::Rpc(e) if e.data["hint"] == "agy acp --login"));

    // Sucesso sem cwd (usa pasta temporaria neutra) e sem repetir sonda em cwd diferente.
    f.auth_fail.store(false, Ordering::SeqCst);
    let calls_before = f.probe_calls.load(Ordering::SeqCst);
    let m1 = c.models_list("antigravity", None, false).await.unwrap();
    assert_eq!(m1.len(), 2);
    assert_eq!(f.probe_calls.load(Ordering::SeqCst), calls_before + 1);

    let dir = temp_dir_named("models-cwd");
    let m2 = c.models_list("antigravity", Some(&dir.display().to_string()), false).await.unwrap();
    assert_eq!(m1, m2);
    assert_eq!(f.probe_calls.load(Ordering::SeqCst), calls_before + 1, "cache e por CLI, sem cwd");

    // refresh ignora o cache.
    c.models_list("antigravity", None, true).await.unwrap();
    assert_eq!(f.probe_calls.load(Ordering::SeqCst), calls_before + 2);

    // CLI desconhecida -> -32002.
    assert_eq!(c.models_list("gemini", None, false).await.unwrap_err().code(), Some(error_code::CLI_UNSUPPORTED));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_set_model_permissao_rename_e_auto_titulo() {
    let f = CustomFactory::new();
    let d = start_with_factory(f, None);
    let (c, mut n) = connect(&d).await;
    let dir = temp_dir_named("sess-opts");
    let s = c.session_create("scripted", &dir.display().to_string()).await.unwrap();

    // Padrao de sessao nova e allow_all.
    let info = c.session_list().await.unwrap().remove(0);
    assert_eq!(info.permission_mode, "allow_all");
    assert_eq!(info.title, None);

    // Modelo/effort invalidos -> -32602.
    assert_eq!(c.session_set_model(&s.session_id, "nao-existe", None).await.unwrap_err().code(), Some(error_code::INVALID_PARAMS));
    assert_eq!(c.session_set_model(&s.session_id, "m-sem-effort", Some("low")).await.unwrap_err().code(), Some(error_code::INVALID_PARAMS));

    // Aplica modelo com effort; depois troca para modelo sem effort e confirma descarte.
    c.session_set_model(&s.session_id, "m-padrao", Some("high")).await.unwrap();
    let info = c.session_list().await.unwrap().remove(0);
    assert_eq!((info.model.as_deref(), info.effort.as_deref()), (Some("m-padrao"), Some("high")));

    c.session_set_model(&s.session_id, "m-sem-effort", None).await.unwrap();
    let info = c.session_list().await.unwrap().remove(0);
    assert_eq!((info.model.as_deref(), info.effort.as_deref()), (Some("m-sem-effort"), None));

    // Troca permission_mode.
    c.session_set_permission_mode(&s.session_id, "ask").await.unwrap();
    assert_eq!(c.session_list().await.unwrap()[0].permission_mode, "ask");
    assert_eq!(c.session_set_permission_mode(&s.session_id, "invalido").await.unwrap_err().code(), Some(error_code::INVALID_PARAMS));

    // Auto-titulo pelo 1o prompt (espacos colapsados, truncado em 60 chars).
    c.events_subscribe(&s.session_id, 0).await.unwrap();
    let long_prompt = "   Corrigir    bug    muito    longo    que    passa    de    sessenta    caracteres   aqui   ";
    c.session_prompt(&s.session_id, long_prompt).await.unwrap();
    events_until(&mut n, is_turn_finished).await;
    let info = c.session_list().await.unwrap().remove(0);
    let title = info.title.unwrap();
    assert_eq!(title.chars().count(), 60);
    assert!(!title.contains("  "));

    // session.rename substitui o auto-titulo; titulo vazio -> -32602.
    assert_eq!(c.session_rename(&s.session_id, "   ").await.unwrap_err().code(), Some(error_code::INVALID_PARAMS));
    c.session_rename(&s.session_id, "  Meu Titulo  ").await.unwrap();
    assert_eq!(c.session_list().await.unwrap()[0].title.as_deref(), Some("Meu Titulo"));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workspaces_abertura_ordem_e_fechamento() {
    let d = start_daemon().await;
    let (c, _n) = connect(&d).await;
    let dir1 = temp_dir_named("ws1");
    let dir2 = temp_dir_named("ws2");

    let w1 = c.workspace_open(&dir1.display().to_string()).await.unwrap();
    let w1_again = c.workspace_open(&dir1.display().to_string()).await.unwrap();
    assert_eq!(w1.workspace_id, w1_again.workspace_id, "workspace.open e idempotente por pasta");

    let w2 = c.workspace_open(&dir2.display().to_string()).await.unwrap();
    assert!(w2.active);

    let s1 = c
        .session_create_with(SessionCreateParams {
            cli: "scripted".into(),
            cwd: dir1.display().to_string(),
            workspace_id: Some(w1.workspace_id.clone()),
            model: None,
            effort: None,
            permission_mode: None,
            worktree: false,
        })
        .await
        .unwrap();
    let s2 = c
        .session_create_with(SessionCreateParams {
            cli: "scripted".into(),
            cwd: dir1.display().to_string(),
            workspace_id: Some(w1.workspace_id.clone()),
            model: None,
            effort: None,
            permission_mode: None,
            worktree: false,
        })
        .await
        .unwrap();

    // Reordena abas e limpa active_session_id com null explicito.
    let updated = c
        .workspace_update(WorkspaceUpdateParams {
            workspace_id: w1.workspace_id.clone(),
            active: Some(true),
            position: Some(1),
            active_session_id: Some(Some(s2.session_id.clone())),
            session_order: Some(vec![s2.session_id.clone(), s1.session_id.clone()]),
            history_enabled: None,
        })
        .await
        .unwrap();
    assert_eq!(updated.active_session_id.as_deref(), Some(s2.session_id.as_str()));
    let sessions = c.session_list_in(Some(&w1.workspace_id)).await.unwrap();
    assert_eq!((sessions[0].session_id.as_str(), sessions[1].session_id.as_str()), (s2.session_id.as_str(), s1.session_id.as_str()));

    let cleared = c
        .workspace_update(WorkspaceUpdateParams {
            workspace_id: w1.workspace_id.clone(),
            active: None,
            position: None,
            active_session_id: Some(None),
            session_order: None,
            history_enabled: None,
        })
        .await
        .unwrap();
    assert_eq!(cleared.active_session_id, None);

    // Fechar w1 desativa sessoes dele e move ativo para w2.
    c.workspace_close(&w1.workspace_id).await.unwrap();
    let list = c.workspace_list(false).await.unwrap();
    assert_eq!(list.workspaces.len(), 1);
    assert_eq!(list.active_workspace_id.as_deref(), Some(w2.workspace_id.as_str()));
    assert_eq!(c.session_list_in(Some(&w1.workspace_id)).await.unwrap()[0].state, SessionState::Inactive);

    // Reabrir w1 traz sessoes de volta.
    let reopened = c.workspace_open(&dir1.display().to_string()).await.unwrap();
    assert_eq!(reopened.workspace_id, w1.workspace_id);
    assert_eq!(c.session_list_in(Some(&w1.workspace_id)).await.unwrap().len(), 2);

    let _ = (std::fs::remove_dir_all(dir1), std::fs::remove_dir_all(dir2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn persistencia_sqlite_reinicio_retomada_nativa_e_plano_b() {
    let dir = temp_dir_named("persist-ws");
    let db_dir = temp_dir_named("persist-db");
    let db_file = db_dir.join("daemon.db");

    // 1. Primeiro daemon: cria sessao, configura modelo/effort/permissao, roda turno com segredo, encerra.
    let f1 = CustomFactory::new();
    let d1 = start_with_factory(f1, Some(db_file.clone()));
    let (c1, mut n1) = connect(&d1).await;
    let s1 = c1
        .session_create_with(SessionCreateParams {
            cli: "scripted".into(),
            cwd: dir.display().to_string(),
            workspace_id: None,
            model: Some("m-padrao".into()),
            effort: Some("high".into()),
            permission_mode: Some("ask".into()),
            worktree: false,
        })
        .await
        .unwrap();
    c1.events_subscribe(&s1.session_id, 0).await.unwrap();
    c1.session_prompt(&s1.session_id, "Salvar segredo").await.unwrap();
    events_until(&mut n1, is_turn_finished).await;
    c1.session_rename(&s1.session_id, "Sessao Importante").await.unwrap();
    c1.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d1.task).await;

    // 2. Segundo daemon no mesmo SQLite: sessao volta `inactive`, segredo mascarado, retomada nativa acrescenta `session_resumed`.
    let f2 = CustomFactory::new();
    let d2 = start_with_factory(f2.clone(), Some(db_file.clone()));
    let (c2, mut n2) = connect(&d2).await;
    let list = c2.session_list().await.unwrap();
    assert_eq!(list.len(), 1);
    let info = &list[0];
    assert_eq!(info.session_id, s1.session_id);
    assert_eq!(info.state, SessionState::Inactive);
    assert_eq!(info.status, None);
    assert_eq!(info.title.as_deref(), Some("Sessao Importante"));
    assert_eq!((info.model.as_deref(), info.effort.as_deref()), (Some("m-padrao"), Some("high")));
    assert_eq!(info.permission_mode, "ask");

    // Replay da sessao inactive traz segredo mascarado.
    let sub = c2.events_subscribe(&s1.session_id, 0).await.unwrap();
    assert!(sub.replaying >= 3);
    let mut texts = vec![];
    for _ in 0..sub.replaying {
        if let luna_ipc::client::ServerMessage::Event(e) = n2.recv().await.unwrap().parse()
            && let Event::MessageFinal { text, .. } = e.event
        {
            texts.push(text);
        }
    }
    assert!(texts.iter().any(|t| t.contains("sk-[REDACTED]") && !t.contains("sk-1234567890abcdef1234")), "{texts:?}");

    // Falha transitoria / CLI ausente NAO ativa plano B.
    f2.missing_cli.store(true, Ordering::SeqCst);
    assert_eq!(c2.session_resume("scripted", &dir.display().to_string(), &s1.session_ref).await.unwrap_err().code(), Some(error_code::CLI_NOT_INSTALLED));
    assert_eq!(c2.session_list().await.unwrap()[0].state, SessionState::Inactive);
    f2.missing_cli.store(false, Ordering::SeqCst);

    // Retomada nativa: mesmo session_id, acrescenta session_resumed.
    let res = c2.session_resume("scripted", &dir.display().to_string(), &s1.session_ref).await.unwrap();
    assert_eq!(res.session_id, s1.session_id);
    assert_eq!(res.previous_session_id, None);
    let resumed_evs = events_until(&mut n2, |e| matches!(e, Event::SessionResumed { .. })).await;
    assert_eq!(resumed_evs.len(), 1);
    c2.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d2.task).await;

    // 3. Terceiro daemon: CLI rejeita resume e rejeita modelo antigo -> Plano B automatico com fallback de modelo/effort!
    let f3 = CustomFactory::new();
    f3.reject_resume.store(true, Ordering::SeqCst);
    f3.reject_model_on_start.store(true, Ordering::SeqCst);
    let d3 = start_with_factory(f3, Some(db_file));
    let (c3, mut n3) = connect(&d3).await;
    let res_b = c3.session_resume("scripted", &dir.display().to_string(), &s1.session_ref).await.unwrap();
    assert_ne!(res_b.session_id, s1.session_id);
    assert_eq!(res_b.previous_session_id.as_deref(), Some(s1.session_id.as_str()));

    let active_list = c3.session_list().await.unwrap();
    assert_eq!(active_list.len(), 1);
    let new_info = &active_list[0];
    assert_eq!(new_info.session_id, res_b.session_id);
    assert_eq!(new_info.title.as_deref(), Some("Sessao Importante"));
    assert_eq!(new_info.permission_mode, "ask");
    assert_eq!((new_info.model.as_deref(), new_info.effort.as_deref()), (None, None), "fallback para padrao da CLI");
    assert_eq!(new_info.previous_session_id.as_deref(), Some(s1.session_id.as_str()));

    // A sessao substituida continua legivel por events.subscribe.
    let old_sub = c3.events_subscribe(&s1.session_id, 0).await.unwrap();
    assert!(old_sub.replaying >= 4);
    let _ = n3.recv().await;
    c3.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d3.task).await;
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(db_dir));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn models_cache_persiste_no_sqlite_entre_reinicios() {
    let db_dir = temp_dir_named("models-cache-db");
    let db_file = db_dir.join("luna.db");

    // 1. Primeiro daemon: sonda uma vez e persiste no SQLite.
    let f1 = CustomFactory::new();
    let d1 = start_with_factory(f1.clone(), Some(db_file.clone()));
    let (c1, _) = connect(&d1).await;
    let r1 = c1.models_list("scripted", None, false).await.unwrap();
    assert_eq!(r1.len(), 2);
    assert_eq!(f1.probe_calls.load(Ordering::SeqCst), 1);
    c1.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d1.task).await;

    // 2. Segundo daemon com mesmo banco: responde do cache sem sondar novamente.
    let f2 = CustomFactory::new();
    let d2 = start_with_factory(f2.clone(), Some(db_file));
    let (c2, _) = connect(&d2).await;
    let r2 = c2.models_list("scripted", None, false).await.unwrap();
    assert_eq!(r2.len(), 2);
    assert_eq!(f2.probe_calls.load(Ordering::SeqCst), 0);
    c2.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d2.task).await;
    let _ = std::fs::remove_dir_all(db_dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workspace_history_disabled_usa_apenas_memoria() {
    let dir = temp_dir_named("hist-disabled");
    let db_dir = temp_dir_named("hist-disabled-db");
    let db_file = db_dir.join("luna.db");

    let d1 = start_with_factory(CustomFactory::new(), Some(db_file.clone()));
    let (c1, _) = connect(&d1).await;
    let ws = c1.workspace_open(&dir.display().to_string()).await.unwrap();
    assert!(ws.history_enabled);

    // Desliga o historico do projeto antes de criar sessao e enviar prompt.
    let updated = c1
        .workspace_update(WorkspaceUpdateParams {
            workspace_id: ws.workspace_id.clone(),
            active: None,
            position: None,
            active_session_id: None,
            session_order: None,
            history_enabled: Some(false),
        })
        .await
        .unwrap();
    assert!(!updated.history_enabled);

    let s1 = c1.session_create("scripted", &dir.display().to_string()).await.unwrap();
    c1.session_prompt(&s1.session_id, "segredo local").await.unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;

    // Enquanto vivo, o replay em memoria entrega os eventos normalmente.
    let sub1 = c1.events_subscribe(&s1.session_id, 0).await.unwrap();
    assert!(sub1.replaying >= 2, "esperava eventos no replay em memoria");
    c1.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d1.task).await;

    // Ao reiniciar o daemon, nada foi gravado no SQLite.
    let d2 = start_with_factory(CustomFactory::new(), Some(db_file));
    let (c2, _) = connect(&d2).await;
    let ws2 = c2.workspace_list(false).await.unwrap().workspaces.remove(0);
    assert!(!ws2.history_enabled);
    let sub2 = c2.events_subscribe(&s1.session_id, 0).await.unwrap();
    assert_eq!(sub2.replaying, 0);
    c2.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d2.task).await;
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(db_dir));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn history_search_fts5_e_mascaramento() {
    let dir1 = temp_dir_named("hist-search-1");
    let dir2 = temp_dir_named("hist-search-2");
    let db_dir = temp_dir_named("hist-search-db");
    let db_file = db_dir.join("luna.db");

    let d1 = start_with_factory(CustomFactory::new(), Some(db_file.clone()));
    let (c1, _) = connect(&d1).await;
    let w1 = c1.workspace_open(&dir1.display().to_string()).await.unwrap();
    let w2 = c1.workspace_open(&dir2.display().to_string()).await.unwrap();

    let s1 = c1.session_create("scripted", &dir1.display().to_string()).await.unwrap();
    let s2 = c1.session_create("scripted", &dir2.display().to_string()).await.unwrap();
    c1.session_rename(&s1.session_id, "Refatorar autenticacao").await.unwrap();

    // Segredo conhecido deve ser mascarado antes de entrar em `message` / `message_fts`.
    c1.session_prompt(&s1.session_id, "validar token sk-ant-api03-secret1234567890abcd").await.unwrap();
    c1.session_prompt(&s2.session_id, "ajustar layout sidebar").await.unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;

    // Query vazia gera -32602.
    let empty_err = c1
        .history_search(HistorySearchParams { query: "   ".into(), workspace_id: None, cli: None, limit: None, offset: None })
        .await
        .unwrap_err();
    assert!(matches!(empty_err, CallError::Rpc(ref e) if e.code == error_code::INVALID_PARAMS));

    // Busca por palavra do prompt no w1.
    let res = c1
        .history_search(HistorySearchParams {
            query: "validar token".into(),
            workspace_id: Some(w1.workspace_id.clone()),
            cli: None,
            limit: None,
            offset: None,
        })
        .await
        .unwrap();
    assert_eq!(res.total, 1);
    assert_eq!(res.hits[0].session_id, s1.session_id);
    assert_eq!(res.hits[0].session_title.as_deref(), Some("Refatorar autenticacao"));
    assert!(!res.hits[0].snippet.contains("secret1234567890abcd"));

    // Segredo bruto nao e encontrado.
    let secret_res = c1
        .history_search(HistorySearchParams {
            query: "secret1234567890abcd".into(),
            workspace_id: None,
            cli: None,
            limit: None,
            offset: None,
        })
        .await
        .unwrap();
    assert_eq!(secret_res.total, 0);

    // Fechar w2 nao apaga seu historico de busca.
    c1.workspace_close(&w2.workspace_id).await.unwrap();
    let w2_res = c1
        .history_search(HistorySearchParams { query: "sidebar".into(), workspace_id: None, cli: None, limit: None, offset: None })
        .await
        .unwrap();
    assert_eq!(w2_res.total, 1);
    assert_eq!(w2_res.hits[0].workspace_id, w2.workspace_id);

    c1.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d1.task).await;
    let _ = (std::fs::remove_dir_all(dir1), std::fs::remove_dir_all(dir2), std::fs::remove_dir_all(db_dir));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_worktree_git_e_fallback() {
    let non_git = temp_dir_named("wt-non-git");
    let git_dir = temp_dir_named("wt-git-repo");

    // Inicializa repositorio Git com um commit para permitir `git worktree add`.
    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git").arg("-C").arg(&git_dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?} falhou: {}", String::from_utf8_lossy(&out.stderr));
    };
    run_git(&["init"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["config", "user.name", "Test"]);
    std::fs::write(git_dir.join("README.md"), "hi\n").unwrap();
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "init"]);

    let d = start_with_factory(CustomFactory::new(), None);
    let (c, _) = connect(&d).await;

    // Sem Git: fallback silencioso para `cwd`, `worktree_path = None`.
    let s_no_git = c
        .session_create_with(SessionCreateParams {
            cli: "scripted".into(),
            cwd: non_git.display().to_string(),
            workspace_id: None,
            model: None,
            effort: None,
            permission_mode: None,
            worktree: true,
        })
        .await
        .unwrap();
    assert_eq!(s_no_git.worktree_path, None);

    // Com Git: cria worktree em `.luna/worktrees/<session_id>` e remove ao fechar se limpo.
    let s_git = c
        .session_create_with(SessionCreateParams {
            cli: "scripted".into(),
            cwd: git_dir.display().to_string(),
            workspace_id: None,
            model: None,
            effort: None,
            permission_mode: None,
            worktree: true,
        })
        .await
        .unwrap();
    let wt = s_git.worktree_path.as_ref().expect("esperava worktree_path criado");
    assert!(Path::new(wt).is_dir());

    c.session_close(&s_git.session_id).await.unwrap();
    assert!(!Path::new(wt).exists(), "worktree limpo deveria ser removido no session.close");

    c.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d.task).await;
    let _ = (std::fs::remove_dir_all(non_git), std::fs::remove_dir_all(git_dir));
}
