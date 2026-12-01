//! Sanitiza uma gravacao para virar fixture. Falha (e nao grava) se restar qualquer termo proibido.
//!
//!   cargo run -p luna-adapters --example sanitize_fixture -- entrada.jsonl saida.jsonl \
//!       --replace "C:\Users\fulano\proj=/work/project" --replace "fulano=user" --forbid fulano --forbid "C:\Users"

use luna_adapters::fixture::{sanitize_jsonl, Rules};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (input, output) = match (args.first(), args.get(1)) {
        (Some(i), Some(o)) if !i.starts_with("--") && !o.starts_with("--") => (i.clone(), o.clone()),
        _ => return Err("uso: sanitize_fixture <entrada.jsonl> <saida.jsonl> [--replace DE=PARA]... [--forbid TERMO]...".into()),
    };
    let mut rules = Rules::default();
    let mut it = args.iter().skip(2);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--replace" => {
                let v = it.next().ok_or("--replace precisa de DE=PARA")?;
                // Divide no ULTIMO '=' do lado esquerdo? Caminhos nao tem '='; usa o primeiro.
                let (from, to) = v.split_once('=').ok_or("--replace precisa de DE=PARA")?;
                rules.replace.push((from.to_string(), to.to_string()));
            }
            "--forbid" => rules.forbid.push(it.next().ok_or("--forbid precisa de um termo")?.clone()),
            other => return Err(format!("opcao desconhecida: {other}").into()),
        }
    }
    let text = std::fs::read_to_string(&input)?;
    match sanitize_jsonl(&text, &rules) {
        Ok(clean) => {
            std::fs::write(&output, clean)?;
            println!("ok: {} linhas gravadas em {output}", text.lines().filter(|l| !l.trim().is_empty()).count());
            Ok(())
        }
        Err(problems) => {
            for p in &problems {
                eprintln!("{p}");
            }
            Err(format!("{} problema(s); nada foi gravado", problems.len()).into())
        }
    }
}
