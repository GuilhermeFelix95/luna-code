//! Uma CLI que morre logo ao iniciar deve falhar o handshake na hora, com mensagem clara, e nao
//! depois do timeout de 60 s (como acontecia com o OpenCode e uma config invalida).

use luna_adapters::{AcpAdapter, AcpOptions, Adapter, Error};
use std::time::{Duration, Instant};

fn options_que_sai_na_hora() -> AcpOptions {
    let (command, args): (&str, &[&str]) = if cfg!(windows) { ("cmd", &["/c", "exit", "3"]) } else { ("sh", &["-c", "exit 3"]) };
    AcpOptions {
        cli: "falsa".into(),
        command: command.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        cwd: std::env::temp_dir(),
        record_to: None,
    }
}

#[tokio::test]
async fn cli_que_sai_na_hora_falha_o_start_rapido_e_com_closed() {
    let (mut adapter, _events) = AcpAdapter::spawn(options_que_sai_na_hora()).expect("o processo deve iniciar");
    let t0 = Instant::now();
    let r = tokio::time::timeout(Duration::from_secs(20), adapter.start()).await.expect("start nao pode esperar o timeout de 60s");
    assert!(matches!(r, Err(Error::Closed(_))), "esperava Closed, veio {r:?}");
    assert!(t0.elapsed() < Duration::from_secs(20));
    adapter.close().await;
}

#[tokio::test]
async fn executavel_inexistente_e_erro_de_spawn_com_o_nome() {
    let opts = AcpOptions { command: "programa-que-nao-existe-xyz".into(), ..options_que_sai_na_hora() };
    match AcpAdapter::spawn(opts) {
        Err(Error::Spawn { command, .. }) => assert!(command.contains("programa-que-nao-existe-xyz")),
        Err(e) => panic!("erro inesperado: {e}"),
        Ok(_) => panic!("nao deveria iniciar"),
    }
}
