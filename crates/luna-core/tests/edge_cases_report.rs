//! Testes de casos de borda para as 5 fases implementadas no Backend / Core.
//! Objetivo: procurar falhas reais em alternancia de historico, FTS5 com pontuacao/rotacao,
//! regras de permissao (deny, escopo por workspace, validacao), worktrees sujos/retomados e
//! notificacoes multi-cliente (opt-in, idempotencia, eventos variados).

mod common;

use common::*;
use luna_adapters::{AnyAdapter, Script, ScriptedAdapter, Step, Turn};
use luna_core::{AdapterFactory, BoxFuture, Core, CoreConfig, FactoryError, SessionOptions};
use luna_ipc::Listener;
use luna_protocol::{
    api::{error_code, HistorySearchParams, ModelInfo, SessionCreateParams, WorkspaceUpdateParams},
    Event, Role, State,
};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::sync::mpsc;

fn temp_dir_named(prefix: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!("luna-edge-{prefix}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[derive(Clone, Default)]
struct EdgeFactory;

impl AdapterFactory for EdgeFactory {
    fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        let cwd_s = cwd.display().to_string();
        let script = match cli {
            "scripted" => Script {
                session_ref: format!("ref_{}", cwd_s),
                turns: vec![
                    Turn {
                        steps: vec![
                            Step::Emit(Event::Status { state: State::Working, detail: None }),
                            Step::AskPermission {
                                id: "p1".into(),
                                tool: "bash".into(),
                                detail: "rm -rf /tmp/x".into(),
                                approved: vec![Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: "executado".into() }],
                                denied: vec![Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: "negado".into() }],
                            },
                        ],
                    },
                    Turn {
                        steps: vec![Step::Emit(Event::MessageFinal {
                            id: "a2".into(),
                            role: Role::Assistant,
                            text: "segundo turno ok".into(),
                        })],
                    },
                ],
            },
            "chat" => Script {
                session_ref: "ref_chat".into(),
                turns: (0..10)
                    .map(|i| Turn {
                        steps: vec![Step::Emit(Event::MessageFinal {
                            id: format!("a{i}"),
                            role: Role::Assistant,
                            text: format!("resposta numero {i} sobre src/main.rs e foo-bar"),
                        })],
                    })
                    .collect(),
            },
            other => return Err(FactoryError::Unsupported(format!("cli desconhecida: {other}"))),
        };
        let (a, rx) = ScriptedAdapter::new(cli, &cwd_s, script);
        Ok((a.into(), rx))
    }

    fn create_with_options(&self, cli: &str, cwd: &Path, _opts: &SessionOptions) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        self.create(cli, cwd)
    }

    fn list_models<'a>(&'a self, _cli: &'a str, _cwd: &'a Path) -> BoxFuture<'a, Result<Vec<ModelInfo>, FactoryError>> {
        Box::pin(async {
            Ok(vec![ModelInfo { id: "m1".into(), name: "Modelo 1".into(), default: true, efforts: vec!["low".into()] }])
        })
    }
}

fn start_daemon_cfg(cfg: CoreConfig) -> Daemon {
    let endpoint = unique();
    let listener = Listener::bind(&endpoint).expect("bind");
    let task = tokio::spawn(luna_core::serve(Core::with_config(EdgeFactory, cfg), listener));
    Daemon { endpoint, task }
}

/// Fase 1: alternar `history_enabled` true -> false -> true na mesma sessao nao pode perder eventos
/// intermediarios nem entregar `seq` fora de ordem no `events.subscribe`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fase1_alternar_history_enabled_true_false_true_nao_perde_eventos() {
    let dir = temp_dir_named("toggle-hist");
    let db_dir = temp_dir_named("toggle-hist-db");
    let db_file = db_dir.join("luna.db");

    let d = start_daemon_cfg(CoreConfig { db_path: Some(db_file), ..CoreConfig::default() });
    let (c, _) = connect(&d).await;
    let ws = c.workspace_open(&dir.display().to_string()).await.unwrap();
    let s = c.session_create("chat", &dir.display().to_string()).await.unwrap();

    // Turno 1 com history_enabled = true (vai para SQLite).
    c.session_prompt(&s.session_id, "msg-1").await.unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;

    // Desliga historico e envia Turno 2 (vai apenas para memory_log).
    c.workspace_update(WorkspaceUpdateParams {
        workspace_id: ws.workspace_id.clone(),
        active: None,
        position: None,
        active_session_id: None,
        session_order: None,
        history_enabled: Some(false),
    })
    .await
    .unwrap();
    c.session_prompt(&s.session_id, "msg-2-mem").await.unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;

    // Religa historico e envia Turno 3 (volta a ir para SQLite com seq maior!).
    c.workspace_update(WorkspaceUpdateParams {
        workspace_id: ws.workspace_id.clone(),
        active: None,
        position: None,
        active_session_id: None,
        session_order: None,
        history_enabled: Some(true),
    })
    .await
    .unwrap();
    c.session_prompt(&s.session_id, "msg-3-db").await.unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;

    let (c2, mut n2) = connect(&d).await;
    let sub = c2.events_subscribe(&s.session_id, 0).await.unwrap();
    let mut seqs = Vec::new();
    let mut texts = Vec::new();
    for _ in 0..sub.replaying {
        if let Some(msg) = tokio::time::timeout(Duration::from_secs(1), n2.recv()).await.ok().flatten()
            && msg.method == "event"
        {
            let seq = msg.params["seq"].as_u64().unwrap();
            seqs.push(seq);
            if msg.params["event"]["type"] == "message_final"
                && let Some(t) = msg.params["event"]["text"].as_str()
            {
                texts.push(t.to_string());
            }
        }
    }
    // Verifica que seqs sao estritamente crescentes e contiguos e que msg-2-mem nao sumiu!
    for w in seqs.windows(2) {
        assert_eq!(w[1], w[0] + 1, "lacuna ou fora de ordem em seqs: {seqs:?}");
    }
    assert!(texts.iter().any(|t| t == "msg-1"), "faltou msg-1: {texts:?}");
    assert!(texts.iter().any(|t| t == "msg-2-mem"), "faltou msg-2-mem (perdida entre SQLite e memoria!): {texts:?}");
    assert!(texts.iter().any(|t| t == "msg-3-db"), "faltou msg-3-db: {texts:?}");

    c.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d.task).await;
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(db_dir));
}

/// Fase 2: FTS5 com pontuacao especial (`src/main.rs`, `foo-bar`, aspas) e preservacao apos rotacao de `session_event`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fase2_fts5_pontuacao_e_rotacao_preserva_mensagens() {
    let dir = temp_dir_named("fts-rot");
    let db_dir = temp_dir_named("fts-rot-db");
    let db_file = db_dir.join("luna.db");

    // max_log_events = 4 para forcar rotacao de `session_event` rapidamente.
    let d = start_daemon_cfg(CoreConfig { max_log_events: 4, db_path: Some(db_file), ..CoreConfig::default() });
    let (c, _) = connect(&d).await;
    let s = c.session_create("chat", &dir.display().to_string()).await.unwrap();

    for i in 0..5 {
        c.session_prompt(&s.session_id, &format!("pergunta {i} sobre foo-bar")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
    }

    // `session_event` rotacionou (truncated = true), mas `message` preservou todas as mensagens!
    let sub = c.events_subscribe(&s.session_id, 0).await.unwrap();
    assert!(sub.truncated, "esperava rotacao de session_event com max_log_events=4");

    let hit_punct = c
        .history_search(HistorySearchParams {
            query: "src/main.rs foo-bar \"resposta\"".into(),
            workspace_id: None,
            cli: Some("chat".into()),
            limit: Some(3),
            offset: Some(0),
        })
        .await
        .unwrap();
    assert_eq!(hit_punct.total, 5, "todas as 5 respostas devem continuar indexadas apos rotacao");
    assert_eq!(hit_punct.hits.len(), 3, "limit=3 respeitado");

    c.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d.task).await;
    let _ = (std::fs::remove_dir_all(dir), std::fs::remove_dir_all(db_dir));
}

/// Fase 3: regra `deny`, isolamento entre workspaces e validacoes de erro.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fase3_permission_rule_deny_escopo_workspace_e_validacao() {
    let dir1 = temp_dir_named("perm-w1");
    let dir2 = temp_dir_named("perm-w2");

    let d = start_daemon_cfg(CoreConfig::default());
    let (c, mut n) = connect(&d).await;
    let w1 = c.workspace_open(&dir1.display().to_string()).await.unwrap();
    let _w2 = c.workspace_open(&dir2.display().to_string()).await.unwrap();

    // Validacoes de erro.
    assert!(c.permission_rule_create(&w1.workspace_id, "scripted", "   ", "approve").await.is_err());
    assert!(c.permission_rule_create(&w1.workspace_id, "scripted", "bash:*", "invalido").await.is_err());
    assert!(c.permission_rule_create("w999", "scripted", "bash:*", "approve").await.is_err());

    // Regra `deny` apenas em w1.
    let r = c.permission_rule_create(&w1.workspace_id, "scripted", "bash:rm *", "deny").await.unwrap();

    // Sessao em w1 em `ask` deve negar automaticamente e emitir "negado".
    let s1 = c
        .session_create_with(SessionCreateParams {
            cli: "scripted".into(),
            cwd: dir1.display().to_string(),
            workspace_id: Some(w1.workspace_id.clone()),
            model: None,
            effort: None,
            permission_mode: Some("ask".into()),
            worktree: false,
        })
        .await
        .unwrap();
    c.events_subscribe(&s1.session_id, 0).await.unwrap();
    c.session_prompt(&s1.session_id, "executar").await.unwrap();

    let mut s1_text = String::new();
    let mut s1_perm_req = false;
    while let Some(msg) = tokio::time::timeout(Duration::from_secs(2), n.recv()).await.ok().flatten() {
        if msg.method == "event" && msg.params["session_id"] == s1.session_id {
            if msg.params["event"]["type"] == "permission_requested" {
                s1_perm_req = true;
            }
            if msg.params["event"]["type"] == "message_final" && msg.params["event"]["role"] == "assistant" {
                s1_text = msg.params["event"]["text"].as_str().unwrap_or("").to_string();
            }
            if msg.params["event"]["type"] == "turn_finished" {
                break;
            }
        }
    }
    assert!(!s1_perm_req);
    assert_eq!(s1_text, "negado");

    // Sessao em w2 em `ask` NAO herda a regra de w1: deve pedir permissao normalmente.
    let s2 = c
        .session_create_with(SessionCreateParams {
            cli: "scripted".into(),
            cwd: dir2.display().to_string(),
            workspace_id: None,
            model: None,
            effort: None,
            permission_mode: Some("ask".into()),
            worktree: false,
        })
        .await
        .unwrap();
    c.events_subscribe(&s2.session_id, 0).await.unwrap();
    c.session_prompt(&s2.session_id, "executar").await.unwrap();

    let mut s2_perm_req = false;
    while let Some(msg) = tokio::time::timeout(Duration::from_secs(2), n.recv()).await.ok().flatten() {
        if msg.method == "event"
            && msg.params["session_id"] == s2.session_id
            && msg.params["event"]["type"] == "permission_requested"
        {
            s2_perm_req = true;
            break;
        }
    }
    assert!(s2_perm_req, "regra de w1 nao deve afetar w2");

    // Deletar duas vezes deve retornar erro (-32004).
    c.permission_rule_delete(&r.id).await.unwrap();
    let del2 = c.permission_rule_delete(&r.id).await.unwrap_err();
    assert!(matches!(del2, luna_ipc::client::CallError::Rpc(ref e) if e.code == error_code::PERMISSION_NOT_FOUND));

    c.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d.task).await;
    let _ = (std::fs::remove_dir_all(dir1), std::fs::remove_dir_all(dir2));
}

/// Fase 4: worktree com alteracoes nao commitadas NAO deve ser apagado no `session.close`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fase4_worktree_sujo_preservado_no_session_close() {
    let git_dir = temp_dir_named("wt-dirty");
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

    let d = start_daemon_cfg(CoreConfig::default());
    let (c, _) = connect(&d).await;
    let s = c
        .session_create_with(SessionCreateParams {
            cli: "chat".into(),
            cwd: git_dir.display().to_string(),
            workspace_id: None,
            model: None,
            effort: None,
            permission_mode: None,
            worktree: true,
        })
        .await
        .unwrap();
    let wt = PathBuf::from(s.worktree_path.as_ref().unwrap());
    // Cria arquivo nao rastreado no worktree.
    std::fs::write(wt.join("dirty.txt"), "alteracao").unwrap();

    c.session_close(&s.session_id).await.unwrap();
    assert!(wt.exists() && wt.join("dirty.txt").exists(), "worktree sujo nao deve ser apagado");

    c.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d.task).await;
    let _ = std::fs::remove_dir_all(git_dir);
}

/// Fase 5: `state.subscribe` e idempotente e cliente sem opt-in nao recebe `workspace.changed`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fase5_state_subscribe_opt_in_e_idempotente() {
    let dir = temp_dir_named("state-sub");
    let d = start_daemon_cfg(CoreConfig::default());
    let (c_mut, _) = connect(&d).await;
    let (c_no_opt, mut n_no_opt) = connect(&d).await;
    let (c_opt, mut n_opt) = connect(&d).await;

    // Chama state_subscribe duas vezes para verificar idempotencia.
    c_opt.state_subscribe().await.unwrap();
    c_opt.state_subscribe().await.unwrap();

    let ws = c_mut.workspace_open(&dir.display().to_string()).await.unwrap();
    let s = c_mut.session_create("chat", &dir.display().to_string()).await.unwrap();
    c_mut.session_set_model(&s.session_id, "m1", Some("low")).await.unwrap();
    c_mut.session_set_permission_mode(&s.session_id, "ask").await.unwrap();

    // Cliente sem opt-in nao recebe nenhuma notificacao global.
    assert!(tokio::time::timeout(Duration::from_millis(120), n_no_opt.recv()).await.is_err());

    // Cliente com opt-in recebe exatamente 1 `workspace.changed` ("opened") e 3 `session.changed` (1 created + 2 updated).
    let mut ws_opened = 0;
    let mut sess_created = 0;
    let mut sess_updated = 0;
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(200), n_opt.recv()).await {
        match (msg.method.as_str(), msg.params["kind"].as_str()) {
            ("workspace.changed", Some("opened")) if msg.params["workspace_id"] == ws.workspace_id => ws_opened += 1,
            ("session.changed", Some("created")) if msg.params["session_id"] == s.session_id => sess_created += 1,
            ("session.changed", Some("updated")) if msg.params["session_id"] == s.session_id => sess_updated += 1,
            _ => {}
        }
    }
    assert_eq!(ws_opened, 1, "state_subscribe repetido nao deve duplicar notificacoes");
    assert_eq!(sess_created, 1);
    assert_eq!(sess_updated, 2);

    drop(c_no_opt);
    drop(c_opt);
    c_mut.shutdown().await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), d.task).await;
    let _ = std::fs::remove_dir_all(dir);
}
