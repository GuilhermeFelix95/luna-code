//! O executavel `luna` de verdade: daemon, status, run e shutdown. Cada teste usa uma instancia propria
//! do daemon (`LUNA_ENDPOINT_SUFFIX`). Nenhuma CLI de agente e necessaria: os cenarios usam os caminhos
//! que nao dependem de uma (daemon, versao, erro de CLI desconhecida, inicio automatico, encerramento).

use std::{
    process::{Child, Command, Output, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};

fn suffix() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    format!("l{}x{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst))
}

fn luna(suffix: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_luna")).args(args).env("LUNA_ENDPOINT_SUFFIX", suffix).output().expect("executar luna")
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Garante que nenhum daemon de teste fique vivo, mesmo se o teste falhar.
struct DaemonGuard {
    suffix: String,
    child: Option<Child>,
}

impl Drop for DaemonGuard {
    fn drop(&mut self) {
        let _ = luna(&self.suffix, &["shutdown"]);
        if let Some(mut c) = self.child.take() {
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(10) {
                if c.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = c.kill();
        }
    }
}

fn wait_until_running(suffix: &str) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(20) {
        if luna(suffix, &["status"]).status.success() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("o daemon nao respondeu em 20 s");
}

#[test]
fn versao_e_uso() {
    let out = Command::new(env!("CARGO_BIN_EXE_luna")).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(text(&out.stdout).starts_with("luna "), "{}", text(&out.stdout));
    assert!(text(&out.stdout).contains("protocolo v1"));
    let sem_args = Command::new(env!("CARGO_BIN_EXE_luna")).output().unwrap();
    assert_eq!(sem_args.status.code(), Some(2), "sem argumentos mostra o uso e sai com 2");
    assert!(text(&sem_args.stderr).contains("luna run"));
}

#[test]
fn status_sem_daemon_explica_o_que_fazer() {
    let out = luna(&suffix(), &["status"]);
    assert!(!out.status.success());
    let err = text(&out.stderr);
    assert!(err.contains("daemon") && err.contains("luna daemon"), "{err}");
}

#[test]
fn daemon_status_run_com_cli_desconhecida_e_shutdown() {
    let s = suffix();
    let child = Command::new(env!("CARGO_BIN_EXE_luna")).arg("daemon").env("LUNA_ENDPOINT_SUFFIX", &s).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let mut guard = DaemonGuard { suffix: s.clone(), child: Some(child) };
    wait_until_running(&s);

    let status = luna(&s, &["status"]);
    let out = text(&status.stdout);
    assert!(out.contains("daemon ") && out.contains("0 sessao"), "{out}");

    // Segundo daemon na mesma instancia e recusado.
    let dup = luna(&s, &["daemon"]);
    assert!(!dup.status.success());
    assert!(text(&dup.stderr).contains("ja existe um daemon"), "{}", text(&dup.stderr));

    // `run` com CLI desconhecida: erro do daemon, claro, e codigo de saida diferente de zero.
    let run = luna(&s, &["run", "--cli", "cli-que-nao-existe", "oi"]);
    assert!(!run.status.success());
    assert!(text(&run.stderr).contains("CLI nao suportada"), "{}", text(&run.stderr));

    // Continuar uma sessao que nao existe.
    let sem_sessao = luna(&s, &["run", "--session", "s99", "oi"]);
    assert!(!sem_sessao.status.success());
    assert!(text(&sem_sessao.stderr).contains("sessao desconhecida: s99"), "{}", text(&sem_sessao.stderr));

    // Opcoes invalidas.
    assert!(text(&luna(&s, &["run", "--cli", "opencode"]).stderr).contains("faltou o prompt"));
    assert!(text(&luna(&s, &["run", "oi"]).stderr).contains("faltou --cli"));
    assert!(text(&luna(&s, &["run", "--cli", "x", "--permission", "talvez", "oi"]).stderr).contains("--permission invalido"));

    let down = luna(&s, &["shutdown"]);
    assert!(down.status.success());
    let mut child = guard.child.take().unwrap();
    let t0 = Instant::now();
    let code = loop {
        if let Some(c) = child.try_wait().unwrap() {
            break c;
        }
        assert!(t0.elapsed() < Duration::from_secs(10), "o daemon nao encerrou apos o shutdown");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(code.success(), "o daemon deve sair com sucesso: {code:?}");
    assert!(!luna(&s, &["status"]).status.success(), "depois do shutdown nao ha mais daemon");
}

/// O daemon sobe sozinho no primeiro `run` (specs/api/protocol.md).
#[test]
fn run_inicia_o_daemon_sozinho() {
    let s = suffix();
    let _guard = DaemonGuard { suffix: s.clone(), child: None };
    assert!(!luna(&s, &["status"]).status.success(), "comeca sem daemon");
    let run = luna(&s, &["run", "--cli", "cli-que-nao-existe", "oi"]);
    assert!(!run.status.success());
    assert!(text(&run.stderr).contains("CLI nao suportada"), "o erro vem do daemon, entao ele subiu: {}", text(&run.stderr));
    let status = luna(&s, &["status"]);
    assert!(status.status.success(), "o daemon ficou rodando em segundo plano: {}", text(&status.stderr));
    assert!(text(&status.stdout).contains("daemon "));
}
