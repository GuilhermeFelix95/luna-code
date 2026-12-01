//! Testes de integracao do transporte. Valem para Windows, Linux e macOS: o mesmo contrato nas tres.

use luna_ipc::{connect, Endpoint, Listener};
use std::{
    io::ErrorKind,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::timeout,
};

/// Endpoint exclusivo por teste (sufixo curto: o caminho de um socket Unix tem limite de tamanho).
fn unique() -> Endpoint {
    static N: AtomicU32 = AtomicU32::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    Endpoint::with_suffix(&format!("t{}x{n}", std::process::id())).expect("endpoint de teste")
}

/// Servidor de eco: para cada linha `ping-N` responde `pong-N`.
async fn serve(mut listener: Listener) {
    loop {
        let Ok(conn) = listener.accept().await else { return };
        tokio::spawn(async move {
            let (rd, mut wr) = tokio::io::split(conn);
            let mut lines = BufReader::new(rd).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let resp = line.replacen("ping", "pong", 1);
                if wr.write_all(format!("{resp}\n").as_bytes()).await.is_err() {
                    break;
                }
            }
        });
    }
}

#[tokio::test]
async fn varios_clientes_simultaneos_conversam_com_o_servidor() {
    let ep = unique();
    let listener = Listener::bind(&ep).expect("bind");
    tokio::spawn(serve(listener));

    let mut tarefas = vec![];
    for i in 0..5 {
        let ep = ep.clone();
        tarefas.push(tokio::spawn(async move {
            let conn = connect(&ep).await.expect("connect");
            let (rd, mut wr) = tokio::io::split(conn);
            wr.write_all(format!("ping-{i}\n").as_bytes()).await.unwrap();
            let mut lines = BufReader::new(rd).lines();
            let resp = timeout(Duration::from_secs(10), lines.next_line()).await.expect("timeout").unwrap().unwrap();
            assert_eq!(resp, format!("pong-{i}"));
        }));
    }
    for t in tarefas {
        t.await.unwrap();
    }
}

#[tokio::test]
async fn cliente_pode_reconectar_depois_de_desconectar() {
    let ep = unique();
    tokio::spawn(serve(Listener::bind(&ep).expect("bind")));
    for i in 0..3 {
        let conn = connect(&ep).await.expect("connect");
        let (rd, mut wr) = tokio::io::split(conn);
        wr.write_all(format!("ping-{i}\n").as_bytes()).await.unwrap();
        let resp = BufReader::new(rd).lines().next_line().await.unwrap().unwrap();
        assert_eq!(resp, format!("pong-{i}"));
    }
}

#[tokio::test]
async fn segundo_servidor_no_mesmo_endpoint_e_recusado() {
    let ep = unique();
    let _primeiro = Listener::bind(&ep).expect("bind");
    let err = Listener::bind(&ep).err().expect("o segundo bind deveria falhar");
    assert_eq!(err.kind(), ErrorKind::AddrInUse, "erro inesperado: {err}");
}

/// Mesmo apos um cliente conectar, o servidor continua unico e continua aceitando.
#[tokio::test]
async fn instancia_unica_vale_com_clientes_conectados() {
    let ep = unique();
    let listener = Listener::bind(&ep).expect("bind");
    tokio::spawn(serve(listener));
    let _c = connect(&ep).await.expect("connect");
    let err = Listener::bind(&ep).err().expect("o segundo bind deveria falhar");
    assert_eq!(err.kind(), ErrorKind::AddrInUse, "erro inesperado: {err}");
}

#[tokio::test]
async fn endpoint_so_e_acessivel_ao_usuario_atual() {
    let listener = Listener::bind(&unique()).expect("bind");
    let audit = listener.audit().expect("audit");
    assert!(audit.restricted_to_current_user, "endpoint nao restrito: {}", audit.details);
}

#[tokio::test]
async fn conectar_sem_servidor_falha_sem_travar() {
    let r = timeout(Duration::from_secs(10), connect(&unique())).await.expect("connect nao deveria travar");
    assert!(r.is_err(), "nao deveria conectar sem servidor");
}

#[test]
fn sufixo_invalido_e_rejeitado() {
    for ruim in ["", "a/b", "..", "a b", "x\\y"] {
        let e = Endpoint::with_suffix(ruim).err().unwrap_or_else(|| panic!("sufixo {ruim:?} deveria ser rejeitado"));
        assert_eq!(e.kind(), ErrorKind::InvalidInput);
    }
    assert!(Endpoint::with_suffix("abc-1_2").is_ok());
}

#[test]
fn endpoint_do_usuario_e_estavel() {
    assert_eq!(Endpoint::current_user().unwrap(), Endpoint::current_user().unwrap());
}

/// Unix: um socket que sobrou de uma queda (sem ninguem ouvindo) e recuperado no proximo `bind`.
#[cfg(unix)]
#[tokio::test]
async fn socket_obsoleto_e_recuperado() {
    use std::os::unix::fs::DirBuilderExt;
    let ep = unique();
    let path = std::path::Path::new(ep.as_str());
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(path.parent().unwrap()).unwrap();
    // Cria um socket e o larga sem remover o arquivo: simula o daemon que morreu.
    drop(std::os::unix::net::UnixListener::bind(path).unwrap());
    assert!(path.exists(), "o arquivo do socket deveria ter sobrado");
    let _novo = Listener::bind(&ep).expect("deveria recuperar o socket obsoleto");
}

/// Unix: o arquivo do socket some quando o servidor e encerrado.
#[cfg(unix)]
#[tokio::test]
async fn socket_e_removido_ao_encerrar() {
    let ep = unique();
    let l = Listener::bind(&ep).unwrap();
    assert!(std::path::Path::new(ep.as_str()).exists());
    drop(l);
    assert!(!std::path::Path::new(ep.as_str()).exists());
}
