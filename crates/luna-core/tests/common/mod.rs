//! Apoio dos testes do daemon: uma fabrica de adaptadores roteirizados e utilitarios de cliente.
//! Nenhuma CLI real e necessaria, entao os testes rodam iguais em qualquer maquina e no CI.

#![allow(dead_code)]

use luna_adapters::{AnyAdapter, Error, Script, ScriptedAdapter, Step, Turn};
use luna_core::{AdapterFactory, Core, CoreConfig, FactoryError};
use luna_ipc::{
    client::{Client, Notification, ServerMessage},
    Endpoint, Listener,
};
use luna_protocol::{
    api::EventNotification,
    Event, Role,
};
use std::{
    io,
    path::Path,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};

pub fn unique() -> Endpoint {
    static N: AtomicU32 = AtomicU32::new(0);
    Endpoint::with_suffix(&format!("d{}x{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst))).unwrap()
}

pub fn cwd() -> String {
    std::env::temp_dir().display().to_string()
}

fn delta(text: &str) -> Step {
    Step::Emit(Event::MessageDelta { id: "a1".into(), role: Role::Assistant, text: text.into() })
}

/// Turno 1: texto, uma ferramenta e um pedido de permissao. Turno 2: so uma resposta.
fn standard_script() -> Script {
    Script {
        session_ref: "ses_test".into(),
        turns: vec![
            Turn {
                steps: vec![
                    delta("Vou "),
                    delta("escrever."),
                    Step::Emit(Event::ToolStarted { id: "t1".into(), name: "edit".into(), input: serde_json::json!({}) }),
                    Step::AskPermission {
                        id: "0".into(),
                        tool: "edit".into(),
                        detail: "a.txt".into(),
                        approved: vec![
                            Event::ToolFinished { id: "t1".into(), status: "completed".into(), output: Some("ok".into()) },
                            Event::MessageFinal { id: "a1".into(), role: Role::Assistant, text: "Pronto.".into() },
                        ],
                        denied: vec![Event::ToolFinished { id: "t1".into(), status: "failed".into(), output: None }],
                    },
                ],
            },
            Turn { steps: vec![Step::Emit(Event::MessageFinal { id: "a2".into(), role: Role::Assistant, text: "segundo".into() })] },
        ],
    }
}

/// Um turno que emite muitos eventos grandes de uma vez (para forcar um cliente lento a ficar para tras).
fn flood_script(events: usize, bytes: usize) -> Script {
    let payload = "x".repeat(bytes);
    let steps = (0..events).map(|i| Step::Emit(Event::Raw { cli: "flood".into(), payload: serde_json::json!({ "i": i, "p": payload }) })).collect();
    Script { session_ref: "ses_flood".into(), turns: vec![Turn { steps }] }
}

/// CLIs de teste: `scripted` (padrao), `flood` (muitos eventos), `boom` (nao inicia). Outras: nao suportadas.
pub struct TestFactory;

impl AdapterFactory for TestFactory {
    fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        let cwd = cwd.display().to_string();
        let script = match cli {
            "scripted" => standard_script(),
            "flood" => flood_script(6_000, 2_000),
            "boom" => return Err(FactoryError::Adapter(Error::Protocol("a CLI nao iniciou".into()))),
            other => return Err(FactoryError::Unsupported(format!("CLI nao suportada: {other}"))),
        };
        let (adapter, rx) = ScriptedAdapter::new(cli, &cwd, script);
        Ok((adapter.into(), rx))
    }
}

pub struct Daemon {
    pub endpoint: Endpoint,
    pub task: JoinHandle<io::Result<()>>,
}

pub async fn start_daemon() -> Daemon {
    start_daemon_with(CoreConfig::default()).await
}

pub async fn start_daemon_with(config: CoreConfig) -> Daemon {
    let endpoint = unique();
    let listener = Listener::bind(&endpoint).expect("bind");
    let task = tokio::spawn(luna_core::serve(Core::with_config(TestFactory, config), listener));
    Daemon { endpoint, task }
}

pub async fn connect(d: &Daemon) -> (Client, mpsc::UnboundedReceiver<Notification>) {
    let (c, n) = Client::connect(&d.endpoint).await.expect("connect");
    c.hello("teste", "0.0.1").await.expect("hello");
    (c, n)
}

/// Le notificacoes ate `until` aceitar um evento. Devolve todos os eventos lidos (inclusive o ultimo).
pub async fn events_until(notifs: &mut mpsc::UnboundedReceiver<Notification>, until: impl Fn(&Event) -> bool) -> Vec<EventNotification> {
    let mut out = vec![];
    loop {
        let n = timeout(Duration::from_secs(20), notifs.recv()).await.expect("o evento esperado nao chegou").expect("conexao fechou");
        if let ServerMessage::Event(e) = n.parse() {
            let fim = until(&e.event);
            out.push(e);
            if fim {
                return out;
            }
        }
    }
}

pub fn is_permission_request(e: &Event) -> bool {
    matches!(e, Event::PermissionRequested { .. })
}

pub fn is_turn_finished(e: &Event) -> bool {
    matches!(e, Event::TurnFinished { .. })
}

/// Os `seq` devem ser 1, 2, 3... sem lacunas nem repeticoes (ou a partir de `first`).
pub fn assert_contiguous(events: &[EventNotification], first: u64) {
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.seq, first + i as u64, "lacuna ou repeticao no seq {}: {:?}", first + i as u64, events.iter().map(|e| e.seq).collect::<Vec<_>>());
    }
}
