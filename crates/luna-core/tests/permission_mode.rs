//! Modo de permissao da sessao (specs/business-rules.md, decisao de 2026-12-01): `session.create` sem
//! `permission_mode` chega ao adaptador como `allow_all`; um valor explicito chega como veio.
//! A fabrica abaixo grava as opcoes recebidas e usa a CLI de teste `scripted`. Nenhuma CLI real roda.

mod common;

use common::*;
use luna_adapters::AnyAdapter;
use luna_core::{AdapterFactory, BoxFuture, Core, FactoryError, SessionOptions};
use luna_ipc::Listener;
use luna_protocol::{api::ModelInfo, Event};
use serde_json::json;
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};

const LIMITE: Duration = Duration::from_secs(20);

/// Delega a `TestFactory` e guarda as `SessionOptions` que o daemon entregou ao adaptador.
#[derive(Clone, Default)]
struct Gravadora(Arc<Mutex<Vec<SessionOptions>>>);

impl AdapterFactory for Gravadora {
    fn create(&self, cli: &str, cwd: &Path) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        TestFactory.create(cli, cwd)
    }

    fn create_with_options(
        &self,
        cli: &str,
        cwd: &Path,
        opts: &SessionOptions,
    ) -> Result<(AnyAdapter, mpsc::Receiver<Event>), FactoryError> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(opts.clone());
        TestFactory.create(cli, cwd)
    }

    fn list_models<'a>(&'a self, cli: &'a str, cwd: &'a Path) -> BoxFuture<'a, Result<Vec<ModelInfo>, FactoryError>> {
        TestFactory.list_models(cli, cwd)
    }
}

fn daemon_gravador() -> (Daemon, Gravadora) {
    let endpoint = unique();
    let listener = Listener::bind(&endpoint).expect("bind");
    let gravadora = Gravadora::default();
    let task = tokio::spawn(luna_core::serve(Core::new(gravadora.clone()), listener));
    (Daemon { endpoint, task }, gravadora)
}

fn recebidas(g: &Gravadora) -> Vec<SessionOptions> {
    g.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_create_sem_permission_mode_chega_ao_adaptador_como_allow_all() {
    timeout(LIMITE, async {
        let (d, g) = daemon_gravador();
        let (c, _n) = connect(&d).await;
        c.session_create("scripted", &cwd()).await.expect("session.create sem permission_mode");

        let opts = recebidas(&g);
        assert_eq!(opts.len(), 1, "o adaptador deveria ser criado uma vez");
        assert_eq!(opts[0].permission_mode.as_deref(), Some("allow_all"), "sem permission_mode, a sessao nasce em allow_all: {:?}", opts[0]);
    })
    .await
    .expect("o teste passou do limite de tempo");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn permission_mode_explicito_ask_e_respeitado() {
    timeout(LIMITE, async {
        let (d, g) = daemon_gravador();
        let (c, _n) = connect(&d).await;
        c.call_raw("session.create", json!({ "cli": "scripted", "cwd": cwd(), "permission_mode": "ask" }))
            .await
            .expect("session.create com permission_mode ask");

        let opts = recebidas(&g);
        assert_eq!(opts.len(), 1, "o adaptador deveria ser criado uma vez");
        assert_eq!(opts[0].permission_mode.as_deref(), Some("ask"), "ask explicito tem de ser respeitado: {:?}", opts[0]);
    })
    .await
    .expect("o teste passou do limite de tempo");
}
