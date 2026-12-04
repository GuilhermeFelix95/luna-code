//! Uma CLI que morre logo ao iniciar deve falhar o handshake na hora, com mensagem clara, e nao
//! depois do timeout de 60 s (como acontecia com o OpenCode e uma config invalida).

use luna_adapters::{AcpAdapter, AcpOptions, Adapter, Error};
#[cfg(unix)]
use luna_protocol::{Event, State};
use std::time::{Duration, Instant};

/// Serializa "spawn + start" entre os testes deste arquivo (o guard fica ate o fim de cada teste).
/// Motivo: um `fork` concorrente de outro teste herda por instantes as pontas do pipe de stdin, e
/// o CLOEXEC so as fecha no `exec`. Enquanto essa copia existir, a escrita nao recebe EPIPE e o
/// `start` espera uma resposta que nunca vem (o teste de EPIPE estourava o timeout de 20 s no CI).
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn options_que_sai_na_hora() -> AcpOptions {
    let (command, args): (&str, &[&str]) = if cfg!(windows) { ("cmd", &["/c", "exit", "3"]) } else { ("sh", &["-c", "exit 3"]) };
    AcpOptions {
        cli: "falsa".into(),
        command: command.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        cwd: std::env::temp_dir(),
        record_to: None,
        model: None,
        effort: None,
        permission_mode: None,
        env: Vec::new(),
    }
}

#[tokio::test]
async fn cli_que_sai_na_hora_falha_o_start_rapido_e_com_closed() {
    let _serial = SERIAL.lock().await;
    let (mut adapter, _events) = AcpAdapter::spawn(options_que_sai_na_hora()).expect("o processo deve iniciar");
    let t0 = Instant::now();
    let r = tokio::time::timeout(Duration::from_secs(20), adapter.start()).await.expect("start nao pode esperar o timeout de 60s");
    assert!(matches!(r, Err(Error::Closed(_))), "esperava Closed, veio {r:?}");
    assert!(t0.elapsed() < Duration::from_secs(20));
    adapter.close().await;
}

#[tokio::test]
async fn executavel_inexistente_e_erro_de_spawn_com_o_nome() {
    let _serial = SERIAL.lock().await;
    let opts = AcpOptions { command: "programa-que-nao-existe-xyz".into(), ..options_que_sai_na_hora() };
    match AcpAdapter::spawn(opts) {
        Err(Error::Spawn { command, source }) => {
            assert!(command.contains("programa-que-nao-existe-xyz"));
            // O daemon distingue "CLI nao instalada" (-32008) por este `kind`.
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        Err(e) => panic!("erro inesperado: {e}"),
        Ok(_) => panic!("nao deveria iniciar"),
    }
}

#[cfg(unix)]
/// Espera o evento de status de erro (o leitor de stdout detectou o fim da CLI).
async fn espera_status_de_erro(events: &mut tokio::sync::mpsc::Receiver<Event>) {
    let visto = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(ev) = events.recv().await {
            if matches!(ev, Event::Status { state: State::Error, .. }) {
                return true;
            }
        }
        false
    })
    .await;
    assert!(matches!(visto, Ok(true)), "o leitor nao sinalizou o fim da CLI: {visto:?}");
}

#[cfg(unix)]
/// Repro deterministico: a CLI fecha o stdin e continua viva. A escrita do `initialize` recebe
/// EPIPE (BrokenPipe) com o processo ainda no ar, a mesma falha que a corrida produz quando a CLI
/// sai logo antes da escrita. Deve virar `Closed`, nao `Io`.
#[tokio::test]
async fn escrita_recusada_pela_cli_falha_o_start_com_closed() {
    let _serial = SERIAL.lock().await;
    let opts = AcpOptions { command: "sh".into(), args: vec!["-c".into(), "exec 0<&-; echo pronto; exec sleep 30".into()], ..options_que_sai_na_hora() };
    let (mut adapter, mut events) = AcpAdapter::spawn(opts).expect("o processo deve iniciar");
    // "pronto" so sai depois que o stdin foi fechado; sem isso a escrita poderia ser aceita.
    let pronto = tokio::time::timeout(Duration::from_secs(20), async {
        while let Some(ev) = events.recv().await {
            if let Event::Raw { payload, .. } = &ev
                && payload["garbage"] == "pronto"
            {
                return true;
            }
        }
        false
    })
    .await;
    assert!(matches!(pronto, Ok(true)), "a CLI de teste nao sinalizou 'pronto': {pronto:?}");
    let r = tokio::time::timeout(Duration::from_secs(20), adapter.start()).await.expect("start nao pode esperar o timeout de 60s");
    assert!(matches!(r, Err(Error::Closed(_))), "esperava Closed, veio {r:?}");
    adapter.close().await;
}

#[cfg(unix)]
/// Repro deterministico da segunda corrida: a CLI fecha o stdout (o leitor ve EOF e esvazia os
/// pendentes) mas o stdin continua aberto. Um `request` feito depois disso nunca recebe resposta
/// e so falharia no timeout de 60 s. Deve falhar na hora com `Closed`.
#[tokio::test]
async fn request_depois_do_fim_da_cli_falha_na_hora_com_closed() {
    let _serial = SERIAL.lock().await;
    let opts = AcpOptions { command: "sh".into(), args: vec!["-c".into(), "exec >&-; exec sleep 30".into()], ..options_que_sai_na_hora() };
    let (mut adapter, mut events) = AcpAdapter::spawn(opts).expect("o processo deve iniciar");
    espera_status_de_erro(&mut events).await;
    let t0 = Instant::now();
    let r = tokio::time::timeout(Duration::from_secs(20), adapter.start()).await.expect("start nao pode esperar o timeout de 60s");
    assert!(matches!(r, Err(Error::Closed(_))), "esperava Closed, veio {r:?} apos {:?}", t0.elapsed());
    adapter.close().await;
}
