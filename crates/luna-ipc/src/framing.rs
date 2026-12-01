//! Mensagens JSON-RPC delimitadas por `\n`, com tamanho maximo por linha (specs/api/ipc-methods.md).
//! Sem o limite, um cliente (ou um daemon) com defeito poderia fazer o outro alocar memoria sem fim.

use serde_json::Value;
use std::io;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

/// Tamanho maximo de uma linha: 8 MiB.
pub const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

fn too_long(max: usize) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("linha maior que {max} bytes"))
}

fn finish(mut buf: Vec<u8>) -> io::Result<String> {
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    String::from_utf8(buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("linha nao e UTF-8: {e}")))
}

/// Le uma linha (sem o `\n` e sem `\r`). `Ok(None)` no fim da conexao. `InvalidData` se passar de
/// `max` bytes ou nao for UTF-8. Uma ultima linha sem `\n` tambem e devolvida.
pub async fn read_line<R: AsyncBufRead + Unpin>(reader: &mut R, max: usize) -> io::Result<Option<String>> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            return if buf.is_empty() { Ok(None) } else { finish(buf).map(Some) };
        }
        match chunk.iter().position(|b| *b == b'\n') {
            Some(i) => {
                if buf.len() + i > max {
                    return Err(too_long(max));
                }
                buf.extend_from_slice(&chunk[..i]);
                reader.consume(i + 1);
                return finish(buf).map(Some);
            }
            None => {
                let n = chunk.len();
                if buf.len() + n > max {
                    return Err(too_long(max));
                }
                buf.extend_from_slice(chunk);
                reader.consume(n);
            }
        }
    }
}

/// Escreve uma mensagem JSON em uma linha e descarrega o buffer.
pub async fn write_message<W: AsyncWrite + Unpin>(writer: &mut W, msg: &Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn le_varias_linhas_e_o_fim() {
        let mut r: &[u8] = b"um\ndois\r\n\ntres sem fim";
        assert_eq!(read_line(&mut r, 100).await.unwrap(), Some("um".into()));
        assert_eq!(read_line(&mut r, 100).await.unwrap(), Some("dois".into()), "CRLF vira LF");
        assert_eq!(read_line(&mut r, 100).await.unwrap(), Some("".into()), "linha vazia e devolvida");
        assert_eq!(read_line(&mut r, 100).await.unwrap(), Some("tres sem fim".into()), "ultima linha sem \\n");
        assert_eq!(read_line(&mut r, 100).await.unwrap(), None);
    }

    #[tokio::test]
    async fn linha_no_limite_passa_e_acima_do_limite_falha() {
        let mut ok: &[u8] = b"12345\n";
        assert_eq!(read_line(&mut ok, 5).await.unwrap(), Some("12345".into()));
        let mut grande: &[u8] = b"123456\n";
        assert_eq!(read_line(&mut grande, 5).await.unwrap_err().kind(), io::ErrorKind::InvalidData);
        // Sem nenhum \n: tambem nao pode crescer sem fim.
        let mut sem_fim: &[u8] = b"1234567890";
        assert_eq!(read_line(&mut sem_fim, 5).await.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn linha_que_cruza_varios_blocos_e_remontada() {
        // Um BufReader minusculo obriga a leitura em varios pedacos.
        let dados = b"abcdefghij\nklm\n".to_vec();
        let mut r = tokio::io::BufReader::with_capacity(3, &dados[..]);
        assert_eq!(read_line(&mut r, 100).await.unwrap(), Some("abcdefghij".into()));
        assert_eq!(read_line(&mut r, 100).await.unwrap(), Some("klm".into()));
    }

    #[tokio::test]
    async fn utf8_invalido_e_erro() {
        let mut r: &[u8] = b"\xff\xfe\n";
        assert_eq!(read_line(&mut r, 100).await.unwrap_err().kind(), io::ErrorKind::InvalidData);
    }

    #[tokio::test]
    async fn escreve_uma_linha_com_quebra_no_fim() {
        let mut saida = Vec::new();
        write_message(&mut saida, &serde_json::json!({ "a": 1 })).await.unwrap();
        assert_eq!(saida, b"{\"a\":1}\n");
    }
}
