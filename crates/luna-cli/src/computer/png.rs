//! Codificador PNG mínimo sem dependências externas (entrada BGRA top-down -> PNG RGBA).

use std::{fs, path::Path};

/// Grava um buffer BGRA (4 bytes por pixel, top-down) em arquivo PNG.
pub fn write_bgra_png(path: &Path, width: u32, height: u32, bgra: &[u8]) -> Result<(), String> {
    let bytes = encode_bgra_png(width, height, bgra)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("criar pasta do screenshot: {e}"))?;
        prune_old_screenshots(parent, 50);
    }
    fs::write(path, bytes).map_err(|e| format!("gravar screenshot: {e}"))
}

fn prune_old_screenshots(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("png") {
                return None;
            }
            let name = p.file_name()?.to_str()?;
            if !name.starts_with("shot-") {
                return None;
            }
            let mtime = e.metadata().ok()?.modified().ok()?;
            Some((mtime, p))
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, old) in files.into_iter().skip(keep) {
        let _ = fs::remove_file(old);
    }
}

pub fn encode_bgra_png(width: u32, height: u32, bgra: &[u8]) -> Result<Vec<u8>, String> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "dimensao de imagem invalida".to_string())?;
    if bgra.len() < expected || width == 0 || height == 0 {
        return Err("buffer BGRA invalido para PNG".into());
    }

    let row_bytes = width as usize * 4;
    let raw_len = (row_bytes + 1) * height as usize;
    let mut raw = Vec::with_capacity(raw_len);
    for y in 0..height as usize {
        raw.push(0); // filtro None
        let row = &bgra[y * row_bytes..(y + 1) * row_bytes];
        for px in row.as_chunks::<4>().0 {
            // BGRA -> RGBA (alpha forçado 255 se GDI zerar o canal alfa).
            raw.extend_from_slice(&[px[2], px[1], px[0], if px[3] == 0 { 255 } else { px[3] }]);
        }
    }

    let zlib = zlib_stored(&raw);
    let mut out = Vec::with_capacity(8 + 25 + 12 + zlib.len() + 12);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    push_chunk(&mut out, b"IHDR", &ihdr);
    push_chunk(&mut out, b"IDAT", &zlib);
    push_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + (data.len() / 65_535 + 1) * 5 + 6);
    out.extend_from_slice(&[0x78, 0x01]); // CMF/FLG zlib sem compressao
    let chunks: Vec<&[u8]> = if data.is_empty() { vec![&[]] } else { data.chunks(65_535).collect() };
    for (i, chunk) in chunks.iter().enumerate() {
        let is_last = i + 1 == chunks.len();
        out.push(if is_last { 0x01 } else { 0x00 });
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gera_png_valido_com_assinatura_e_chunks() {
        let bgra = vec![
            255, 0, 0, 255, // azul em BGRA
            0, 255, 0, 0,   // verde com alpha 0 -> normalizado para 255
        ];
        let png = encode_bgra_png(2, 1, &bgra).unwrap();
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert_eq!(&png[12..16], b"IHDR");
        assert!(png.windows(4).any(|w| w == b"IDAT"));
        assert!(png.ends_with(b"IEND\xAE\x42\x60\x82"));
    }
}
