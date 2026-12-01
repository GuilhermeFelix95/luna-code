//! `luna`: daemon e CLI headless. A UI e outro executavel (`luna-app`), para o daemon continuar leve.

fn main() {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--version") | Some("-V") => println!("luna {} (protocolo v{})", env!("CARGO_PKG_VERSION"), luna_protocol::PROTOCOL_VERSION),
        _ => {
            eprintln!("luna {}: ainda sem comandos (daemon e run serao migrados de spikes/spike).", env!("CARGO_PKG_VERSION"));
            eprintln!("uso: luna --version");
            std::process::exit(2);
        }
    }
}
