//! Aviso do Windows (toast) com o AUMID da Luna. Só informa: clicar não ativa a janela (v1, P13).
//! Fora do Windows não há aviso: a função não faz nada.

#[cfg(windows)]
pub fn mostra(titulo: &str, linha2: &str) -> Result<(), String> {
    use tauri_winrt_notification::{Duration as DuracaoToast, IconCrop, Toast};

    let base = Toast::new(super::aumid::AUMID)
        .title(titulo)
        .text1(linha2)
        .duration(DuracaoToast::Short)
        .sound(None);
    // Sem `on_activated`: o aviso não tem ação ao clicar.
    let toast = match super::aumid::png_path() {
        Some(png) => base.icon(&png, IconCrop::Square, super::aumid::NOME_APP),
        None => base,
    };
    toast.show().map_err(|e| format!("toast do Windows falhou: {e:?}"))
}

#[cfg(not(windows))]
pub fn mostra(_titulo: &str, _linha2: &str) -> Result<(), String> {
    Ok(())
}
