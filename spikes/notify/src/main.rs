//! Spike descartavel de notificacoes (toast, AUMID, som, icone). Nao e o produto.
//!
//! Uso: cargo run -- <toast | toast-nr | som | tudo | registra | atalho | limpa | estado>
//!
//! Sem `unsafe` neste codigo. O `unsafe` existe apenas dentro das crates
//! (tauri-winrt-notification, windows-sys/cpal) e no C# do script PowerShell.

use std::error::Error;
use std::f32::consts::PI;
use std::num::NonZero;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

use rodio::buffer::SamplesBuffer;
use rodio::{DeviceSinkBuilder, Player, Sample};
use tauri_winrt_notification::{Duration as ToastDuration, IconCrop, Toast};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

type Res<T = ()> = Result<T, Box<dyn Error>>;

const AUMID: &str = "com.lunacode.app";
const NOME_APP: &str = "Luna Code";
const TAXA: NonZero<u32> = NonZero::new(44_100).unwrap();
const CANAIS: NonZero<u16> = NonZero::new(1).unwrap();
const CHAVE_AUMID: &str = r"Software\Classes\AppUserModelId";
const CHAVE_SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
/// Icone do projeto (repo), relativo a spikes/notify.
const ICO_REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/luna-ui/assets/luna.ico");

fn main() -> ExitCode {
    let cmd = std::env::args().nth(1).unwrap_or_default();
    let r = match cmd.as_str() {
        "toast" => toast(),
        "toast-nr" => toast_nr(),
        "som" => som(),
        "tudo" => registra().and_then(|_| toast()).and_then(|_| som()),
        "registra" => registra(),
        "atalho" => atalho(),
        "limpa" => limpa(),
        "estado" => estado(),
        _ => {
            eprintln!("uso: toast | toast-nr | som | tudo | registra | atalho | limpa | estado");
            return ExitCode::from(2);
        }
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("erro: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Toast so informativo: sem `on_activated`, sem som do Windows (o som e do app).
/// Icone: appLogoOverride (imagem 48x48 ao lado do texto), caminho absoluto em PNG.
fn toast() -> Res {
    let (_, png) = instala_icone()?;
    let pasta = truncar("luna-code", 32);
    let t0 = Instant::now();
    Toast::new(AUMID)
        .title("Turno concluído")
        .text1(&format!("Claude · {pasta}"))
        .icon(&png, IconCrop::Square, NOME_APP)
        .duration(ToastDuration::Short)
        .sound(None)
        .show()
        .map_err(|e| format!("Toast::show falhou: {e:?}"))?;
    println!(
        "toast enviado em {:?} (AUMID {AUMID}; icone {}; linha 2: Claude · {pasta})",
        t0.elapsed(),
        png.display()
    );
    Ok(())
}

/// Mesmo conteudo via notify-rust. No Windows ele usa tauri-winrt-notification por baixo
/// e registra um handler de ativacao sempre (ver notify-rust/src/windows.rs).
fn toast_nr() -> Res {
    notify_rust::Notification::new()
        .appname(AUMID)
        .summary("Turno concluído")
        .body(&format!("Claude · {}", truncar("luna-code", 32)))
        .show()?;
    println!("notify-rust: toast enviado (appname {AUMID})");
    Ok(())
}

/// Corta com reticencias quando passa de `max` caracteres.
fn truncar(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let corte: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{corte}…")
}

/// Abre o dispositivo de saida padrao, toca o som e espera terminar.
fn som() -> Res {
    let t0 = Instant::now();
    let mut sink = DeviceSinkBuilder::open_default_sink()?;
    sink.log_on_drop(false);
    let abriu = t0.elapsed();
    let player = Player::connect_new(sink.mixer());
    player.append(SamplesBuffer::new(CANAIS, TAXA, amostras()));
    player.sleep_until_end();
    println!("dispositivo aberto em {abriu:?}; som completo em {:?}", t0.elapsed());
    Ok(())
}

/// Dois tons senoidais curtos (880 Hz e 1320 Hz), ~350 ms, pico 0,3. Gerado em codigo.
fn amostras() -> Vec<Sample> {
    let n = (TAXA.get() as f32 * 0.35) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / TAXA.get() as f32;
            let a = envelope(t, 0.0, 0.20) * (2.0 * PI * 880.0 * t).sin();
            let b = envelope(t, 0.15, 0.35) * (2.0 * PI * 1320.0 * t).sin();
            0.3 * (a + b) / 2.0
        })
        .collect()
}

/// Ataque de 10 ms e queda linear ate o fim do tom.
fn envelope(t: f32, inicio: f32, fim: f32) -> f32 {
    if t < inicio || t >= fim {
        return 0.0;
    }
    let u = t - inicio;
    let ataque = (u / 0.010).min(1.0);
    let queda = ((fim - t) / (fim - inicio)).clamp(0.0, 1.0);
    ataque * queda
}

/// Pasta estavel por usuario onde ficam os arquivos de icone.
fn pasta_icone() -> Res<PathBuf> {
    Ok(PathBuf::from(std::env::var("LOCALAPPDATA")?).join("LunaCode"))
}

/// Copia o .ico do repo para a pasta estavel e extrai a entrada PNG de 48x48.
/// Retorna (ico, png). Idempotente.
fn instala_icone() -> Res<(PathBuf, PathBuf)> {
    let dir = pasta_icone()?;
    std::fs::create_dir_all(&dir)?;
    let bytes = std::fs::read(ICO_REPO)?;
    let ico = dir.join("luna.ico");
    std::fs::write(&ico, &bytes)?;
    let png = dir.join("luna-48.png");
    std::fs::write(&png, png_do_ico(&bytes, 48)?)?;
    Ok((ico, png))
}

/// Le o diretorio ICONDIR/ICONDIRENTRY e devolve os bytes da entrada PNG de `tamanho` px.
/// Sem recodificar: a entrada do .ico ja e um PNG completo.
fn png_do_ico(ico: &[u8], tamanho: usize) -> Res<Vec<u8>> {
    let n = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    for i in 0..n {
        let o = 6 + 16 * i;
        let w = if ico[o] == 0 { 256 } else { ico[o] as usize };
        if w != tamanho {
            continue;
        }
        let tam = u32::from_le_bytes(ico[o + 8..o + 12].try_into()?) as usize;
        let off = u32::from_le_bytes(ico[o + 12..o + 16].try_into()?) as usize;
        let dados = ico.get(off..off + tam).ok_or("entrada do .ico fora dos limites")?;
        if !dados.starts_with(&[0x89, b'P', b'N', b'G']) {
            return Err(format!("entrada {tamanho}x{tamanho} do .ico nao e PNG").into());
        }
        return Ok(dados.to_vec());
    }
    Err(format!(".ico sem entrada {tamanho}x{tamanho}").into())
}

/// UTF-16LE terminado em NUL, formato de REG_SZ / REG_EXPAND_SZ.
fn utf16_nul(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect()
}

/// Opcao (a): valores em HKCU\Software\Classes\AppUserModelId\<AUMID>. Idempotente.
/// DisplayName (nome) e IconUri (caminho absoluto do PNG, REG_EXPAND_SZ).
fn registra() -> Res {
    let (_, png) = instala_icone()?;
    let caminho = format!(r"{CHAVE_AUMID}\{AUMID}");
    let (chave, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&caminho)?;
    chave.set_value("DisplayName", &NOME_APP)?;
    let icone = RegValue {
        bytes: utf16_nul(&png.to_string_lossy()).into(),
        vtype: REG_EXPAND_SZ,
    };
    chave.set_raw_value("IconUri", &icone)?;
    let nome: String = chave.get_value("DisplayName")?;
    let uri: String = chave.get_value("IconUri")?;
    println!("HKCU\\{caminho}\\DisplayName = {nome:?}");
    println!("HKCU\\{caminho}\\IconUri = {uri:?}");
    Ok(())
}

/// Opcao (b): atalho .lnk no Menu Iniciar com System.AppUserModel.ID e IconLocation (PowerShell + COM/Shell).
fn atalho() -> Res {
    let (ico, _) = instala_icone()?;
    let alvo = std::env::current_exe()?;
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ps").join("atalho.ps1");
    let saida = Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .arg("-Alvo")
        .arg(&alvo)
        .arg("-Aumid")
        .arg(AUMID)
        .arg("-Nome")
        .arg(NOME_APP)
        .arg("-Icone")
        .arg(&ico)
        .output()?;
    print!("{}", String::from_utf8_lossy(&saida.stdout));
    if !saida.status.success() {
        let erro = String::from_utf8_lossy(&saida.stderr);
        return Err(format!("powershell saiu com {}: {erro}", saida.status).into());
    }
    Ok(())
}

fn lnk_path() -> Res<PathBuf> {
    let appdata = std::env::var("APPDATA")?;
    Ok(PathBuf::from(appdata)
        .join(r"Microsoft\Windows\Start Menu\Programs")
        .join(format!("{NOME_APP}.lnk")))
}

/// Remove a chave (a), o atalho (b) e a pasta de icone, para testar cada opcao isolada.
fn limpa() -> Res {
    // NotFound e esperado quando a chave nao existe; o resto e ignorado de proposito no spike.
    let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(format!(r"{CHAVE_AUMID}\{AUMID}"));
    let lnk = lnk_path()?;
    if lnk.exists() {
        std::fs::remove_file(&lnk)?;
    }
    let dir = pasta_icone()?;
    if Path::new(&dir).exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    println!(
        "limpo: chave HKCU AppUserModelId\\{AUMID}, {} e {}",
        lnk.display(),
        dir.display()
    );
    Ok(())
}

/// Le o estado de notificacoes do Windows (somente leitura).
fn estado() -> Res {
    let base = RegKey::predef(HKEY_CURRENT_USER).open_subkey(CHAVE_SETTINGS)?;
    let global: Result<u32, _> = base.get_value("NOC_GLOBAL_SETTING_TOASTS_ENABLED");
    println!("NOC_GLOBAL_SETTING_TOASTS_ENABLED = {global:?}");
    match base.open_subkey(AUMID) {
        Ok(k) => {
            println!("Settings\\{AUMID} (criada pelo Windows apos o 1o toast aceito):");
            for (nome, valor) in k.enum_values().flatten() {
                println!("  {nome} = {valor:?}");
            }
        }
        Err(e) => println!("Settings\\{AUMID}: ausente ({e})"),
    }
    let lnk = lnk_path()?;
    println!("atalho do Menu Iniciar existe: {} ({})", lnk.exists(), lnk.display());
    Ok(())
}
