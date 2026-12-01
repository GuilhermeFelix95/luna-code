//! Linux e macOS: socket Unix dentro de um diretorio privado do usuario.
//!
//! Camadas de protecao (todas conferidas, nao so assumidas):
//! 1. o diretorio do socket e `<base>/luna-<uid>` com modo 0700, dono = usuario e sem ser link simbolico;
//! 2. o socket tem modo 0600;
//! 3. o servidor recusa conexoes cuja credencial do par (SO_PEERCRED / LOCAL_PEERCRED) nao seja do usuario;
//! 4. o cliente confere que o socket e do usuario e que o servidor tambem e (anti-impostor).
//!
//! `unsafe` apenas para `geteuid`.
#![allow(unsafe_code)]

use super::{already_running, Audit, Endpoint};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    pin::Pin,
    task::{Context, Poll},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{UnixListener, UnixStream},
};

/// `sun_path` tem 104 bytes no macOS e 108 no Linux; ficamos abaixo dos dois.
const MAX_SOCKET_PATH: usize = 100;

fn euid() -> u32 {
    // SAFETY: `geteuid` nao tem pre-condicoes e nunca falha.
    unsafe { libc::geteuid() }
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.into())
}

fn denied(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, msg.into())
}

/// Caminho do socket: `$XDG_RUNTIME_DIR/luna-<uid>/luna.sock` ou, sem ele, `<tmp>/luna-<uid>/luna.sock`.
pub fn endpoint(suffix: Option<&str>) -> io::Result<String> {
    let base = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => std::env::temp_dir(),
    };
    let file = match suffix {
        None => "luna.sock".to_string(),
        Some(s) => format!("luna-{s}.sock"),
    };
    let path = base.join(format!("luna-{}", euid())).join(file);
    let s = path.to_str().ok_or_else(|| invalid("o caminho do socket nao e UTF-8"))?.to_string();
    if s.len() > MAX_SOCKET_PATH {
        return Err(invalid(format!("caminho do socket longo demais ({} > {MAX_SOCKET_PATH}): {s}", s.len())));
    }
    Ok(s)
}

/// O diretorio existe, e comum (nao link simbolico), e do usuario e so o dono tem acesso.
fn check_private_dir(dir: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(dir)?;
    if m.file_type().is_symlink() || !m.is_dir() {
        return Err(denied(format!("{} nao e um diretorio comum", dir.display())));
    }
    if m.uid() != euid() {
        return Err(denied(format!("{} pertence a outro usuario (uid {})", dir.display(), m.uid())));
    }
    if m.mode() & 0o077 != 0 {
        return Err(denied(format!("{} tem permissoes alem do dono (modo {:o})", dir.display(), m.mode() & 0o777)));
    }
    Ok(())
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = dir.parent() {
                fs::create_dir_all(parent)?;
            }
            match fs::DirBuilder::new().mode(0o700).create(dir) {
                Ok(()) => {}
                // Outro processo criou entre a checagem e a criacao: a conferencia abaixo decide.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(e) => return Err(e),
    }
    check_private_dir(dir)
}

pub struct Listener {
    listener: UnixListener,
    path: PathBuf,
}

impl Listener {
    /// Cria o servidor. Deve ser chamado dentro de um runtime tokio.
    pub fn bind(endpoint: &Endpoint) -> io::Result<Self> {
        let path = PathBuf::from(endpoint.as_str());
        let dir = path.parent().ok_or_else(|| invalid("endpoint sem diretorio"))?;
        ensure_private_dir(dir)?;

        match fs::symlink_metadata(&path) {
            Ok(m) => {
                if !m.file_type().is_socket() {
                    return Err(denied(format!("{} existe e nao e um socket", path.display())));
                }
                // Alguem ouvindo = ja ha um daemon. Recusando a conexao = socket obsoleto de uma queda: limpar.
                match std::os::unix::net::UnixStream::connect(&path) {
                    Ok(_) => return Err(already_running(endpoint.as_str())),
                    Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound) => fs::remove_file(&path)?,
                    Err(e) => return Err(e),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }

        let listener = UnixListener::bind(&path)?;
        // O diretorio 0700 ja impede o acesso de outros durante este intervalo; o 0600 e a segunda camada.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        Ok(Self { listener, path })
    }

    /// Espera o proximo cliente do mesmo usuario. Conexoes de outro uid sao descartadas.
    pub async fn accept(&mut self) -> io::Result<Connection> {
        loop {
            let (stream, _) = self.listener.accept().await?;
            match stream.peer_cred() {
                Ok(cred) if cred.uid() == euid() => return Ok(Connection(stream)),
                _ => continue,
            }
        }
    }

    pub fn audit(&self) -> io::Result<Audit> {
        let dir = self.path.parent().ok_or_else(|| invalid("endpoint sem diretorio"))?;
        let d = fs::symlink_metadata(dir)?;
        let s = fs::symlink_metadata(&self.path)?;
        let me = euid();
        let restricted = d.is_dir()
            && !d.file_type().is_symlink()
            && d.uid() == me
            && d.mode() & 0o077 == 0
            && s.file_type().is_socket()
            && s.uid() == me
            && s.mode() & 0o077 == 0;
        Ok(Audit {
            restricted_to_current_user: restricted,
            details: format!(
                "diretorio modo {:o} dono {}; socket modo {:o} dono {}; usuario {me}",
                d.mode() & 0o777,
                d.uid(),
                s.mode() & 0o777,
                s.uid()
            ),
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub async fn connect(path: &str) -> io::Result<Connection> {
    let path = Path::new(path);
    check_private_dir(path.parent().ok_or_else(|| invalid("endpoint sem diretorio"))?)?;
    let m = fs::symlink_metadata(path)?;
    if !m.file_type().is_socket() || m.uid() != euid() {
        return Err(denied(format!("{} nao e um socket do usuario atual", path.display())));
    }
    let stream = UnixStream::connect(path).await?;
    if stream.peer_cred()?.uid() != euid() {
        return Err(denied("o servidor pertence a outro usuario"));
    }
    Ok(Connection(stream))
}

/// Uma conexao aceita ou aberta, com a mesma interface de leitura e escrita nas duas plataformas.
pub struct Connection(UnixStream);

impl AsyncRead for Connection {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_read(cx, buf)
    }
}

impl AsyncWrite for Connection {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().0).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().0).poll_shutdown(cx)
    }
}
