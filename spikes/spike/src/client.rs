//! Cliente do daemon (faz o papel da UI nos testes do S7).
//!
//!   luna-spike client acl
//!   luna-spike client call <metodo> ['<json de parametros>']
//!   luna-spike client watch <session_id> [--from SEQ] [--turns N] [--timeout SEG] [--raw] [--deltas]

use crate::ipc;
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::{os::windows::io::AsRawHandle, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines, ReadHalf, WriteHalf},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient},
    time::{sleep, timeout},
};

struct Conn {
    rd: Lines<BufReader<ReadHalf<NamedPipeClient>>>,
    wr: WriteHalf<NamedPipeClient>,
    next: i64,
}

async fn open() -> Result<(NamedPipeClient, String)> {
    let name = ipc::pipe_name()?;
    for _ in 0..20 {
        match ClientOptions::new().open(&name) {
            Ok(c) => return Ok((c, name)),
            // ERROR_PIPE_BUSY (231): todas as instancias ocupadas; tenta de novo.
            Err(e) if e.raw_os_error() == Some(231) => sleep(Duration::from_millis(50)).await,
            Err(e) => bail!("nao consegui conectar em {name}: {e} (o daemon esta rodando?)"),
        }
    }
    bail!("pipe ocupado: {name}")
}

async fn connect() -> Result<Conn> {
    let (c, _) = open().await?;
    let (rd, wr) = tokio::io::split(c);
    Ok(Conn { rd: BufReader::new(rd).lines(), wr, next: 1 })
}

impl Conn {
    async fn send(&mut self, v: &Value) -> Result<()> {
        let mut line = serde_json::to_vec(v)?;
        line.push(b'\n');
        self.wr.write_all(&line).await?;
        self.wr.flush().await?;
        Ok(())
    }

    /// Chama um metodo e espera a resposta. Eventos que chegarem no meio vao para `on_event`.
    async fn call(&mut self, method: &str, params: Value, mut on_event: impl FnMut(&Value)) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await?;
        loop {
            let line = self.rd.next_line().await?.ok_or_else(|| anyhow!("daemon fechou a conexao"))?;
            let v: Value = serde_json::from_str(&line)?;
            if v["id"] == json!(id) {
                return match v.get("error") {
                    Some(e) => bail!("{}", e["message"].as_str().unwrap_or("erro")),
                    None => Ok(v["result"].clone()),
                };
            }
            if v["method"] == "event" {
                on_event(&v["params"]);
            }
        }
    }
}

fn short(s: String) -> String {
    if s.chars().count() > 300 {
        format!("{}…", s.chars().take(300).collect::<String>())
    } else {
        s
    }
}

pub async fn run(mut args: Vec<String>) -> Result<()> {
    if args.is_empty() {
        bail!("uso: client <acl|call|watch> ...");
    }
    let cmd = args.remove(0);
    match cmd.as_str() {
        "acl" => acl().await,
        "call" => {
            if args.is_empty() {
                bail!("uso: client call <metodo> ['<json>']");
            }
            let method = args.remove(0);
            // Parametros: `chave=valor ...` (o PowerShell 5.1 remove as aspas de JSON passado a executaveis)
            // ou um unico argumento JSON.
            let params: Value = if args.len() == 1 && args[0].trim_start().starts_with('{') {
                serde_json::from_str(&args[0]).map_err(|e| anyhow!("json de parametros invalido: {e}"))?
            } else {
                let mut m = serde_json::Map::new();
                for a in &args {
                    let (k, v) = a.split_once('=').ok_or_else(|| anyhow!("parametro `{a}` deve ser chave=valor"))?;
                    m.insert(k.to_string(), Value::String(v.to_string()));
                }
                Value::Object(m)
            };
            let mut c = connect().await?;
            let r = c.call(&method, params, |_| {}).await?;
            println!("{}", serde_json::to_string_pretty(&r)?);
            Ok(())
        }
        "watch" => watch(args).await,
        o => bail!("subcomando desconhecido: {o}"),
    }
}

/// Audita o DACL que o Windows aplicou ao pipe do daemon.
async fn acl() -> Result<()> {
    let (c, name) = open().await?;
    let sddl = ipc::dacl_sddl(c.as_raw_handle())?;
    let sid = ipc::current_user_sid()?;
    let aces = sddl.matches("(A;").count() + sddl.matches("(D;").count();
    println!("pipe : {name}\nDACL : {sddl}\nSID  : {sid} (usuario atual)\nACEs : {aces}");
    let aberto = [";WD)", ";AN)", ";BU)", ";AU)", "S-1-1-0", "S-1-5-7"].iter().any(|p| sddl.contains(p));
    if aces == 1 && sddl.contains(&sid) && !aberto {
        println!("VEREDITO: restrito ao usuario atual (nenhuma ACE de Everyone, anonimo ou grupos amplos)");
        Ok(())
    } else {
        bail!("VEREDITO: o pipe NAO esta restrito ao usuario atual")
    }
}

async fn watch(mut args: Vec<String>) -> Result<()> {
    if args.is_empty() {
        bail!("uso: client watch <session_id> [--from SEQ] [--turns N] [--timeout SEG] [--raw] [--deltas]");
    }
    let session_id = args.remove(0);
    let (mut from, mut turns, mut secs, mut raw, mut deltas) = (0u64, 1u32, 120u64, false, false);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--from" => from = it.next().ok_or_else(|| anyhow!("--from precisa de valor"))?.parse()?,
            "--turns" => turns = it.next().ok_or_else(|| anyhow!("--turns precisa de valor"))?.parse()?,
            "--timeout" => secs = it.next().ok_or_else(|| anyhow!("--timeout precisa de valor"))?.parse()?,
            "--raw" => raw = true,
            "--deltas" => deltas = true,
            o => bail!("opcao desconhecida: {o}"),
        }
    }
    let mut c = connect().await?;
    let sub = c.call("events.subscribe", json!({ "session_id": session_id, "from": from }), |_| {}).await?;
    eprintln!("assinado: {} evento(s) do historico serao reenviados", sub["replaying"]);
    let mut seen = 0u32;
    // Imprime o evento (se nao filtrado) e diz se ele encerra um turno.
    let handle = |p: &Value| -> bool {
        let ev = &p["event"];
        let kind = ev["type"].as_str().unwrap_or("");
        if (kind == "raw" && !raw) || (kind == "message_delta" && !deltas) {
            return false;
        }
        println!("[{}] {}", p["seq"], short(ev.to_string()));
        kind == "turn_finished"
    };
    let res = timeout(Duration::from_secs(secs), async {
        loop {
            let line = c.rd.next_line().await?.ok_or_else(|| anyhow!("daemon fechou a conexao"))?;
            let v: Value = serde_json::from_str(&line)?;
            if v["method"] == "event" && handle(&v["params"]) {
                seen += 1;
                if seen >= turns {
                    return Ok::<(), anyhow::Error>(());
                }
            }
        }
    })
    .await;
    match res {
        Ok(r) => r,
        Err(_) => bail!("timeout de {secs}s esperando {turns} turno(s) terminar"),
    }
}
