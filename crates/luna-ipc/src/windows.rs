//! Windows: named pipe com DACL protegido de uma unica ACE (o SID do usuario atual).
//!
//! O DACL padrao de um named pipe da leitura a "Everyone" e ao anonimo (medido no spike S7:
//! 5 ACEs). Aqui o pipe nasce com `D:P(A;;GA;;;<SID>)`, recusa clientes remotos e so aceita ser a
//! primeira instancia do nome. O cliente confere o dono do pipe antes de usa-lo.
//!
//! `unsafe` fica restrito a este arquivo (API de seguranca do Windows); cada bloco diz por que e seguro.
#![allow(unsafe_code)]

use super::{already_running, Audit, Endpoint};
use std::{
    ffi::c_void,
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, RawHandle},
    pin::Pin,
    ptr::null_mut,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions},
    time::sleep,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, HANDLE},
    Security::{
        Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
        },
        GetTokenInformation, TokenUser, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

/// SID do grupo Administrators: com elevacao (UAC) o dono padrao dos objetos criados vira este grupo.
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";
const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_PIPE_BUSY: i32 = 231;

fn last_error(what: &str) -> io::Error {
    let e = io::Error::last_os_error();
    io::Error::new(e.kind(), format!("{what}: {e}"))
}

/// Le uma string UTF-16 terminada em zero.
fn wide_to_string(p: *const u16) -> String {
    // SAFETY: `p` vem de uma API do Windows que devolve string terminada em zero; so lemos ate o terminador.
    unsafe {
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

/// Converte um SID em texto ("S-1-5-21-...") e libera a string do Windows.
fn sid_to_string(sid: *mut c_void) -> io::Result<String> {
    let mut s: *mut u16 = null_mut();
    // SAFETY: `sid` e um SID valido (vem de GetTokenInformation ou GetSecurityInfo); `s` e liberada com LocalFree.
    unsafe {
        if ConvertSidToStringSidW(sid, &mut s) == 0 {
            return Err(last_error("ConvertSidToStringSidW"));
        }
        let out = wide_to_string(s);
        LocalFree(s as *mut c_void);
        Ok(out)
    }
}

/// SID do usuario dono do processo atual.
fn current_user_sid() -> io::Result<String> {
    // SAFETY: o token e fechado em todos os caminhos; `buf` tem o tamanho que a API pediu.
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(last_error("OpenProcessToken"));
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr() as *mut c_void, len, &mut len);
        let err = last_error("GetTokenInformation");
        CloseHandle(token);
        if ok == 0 {
            return Err(err);
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        sid_to_string(user.User.Sid)
    }
}

/// Dono (SID) de um objeto do kernel, como um pipe.
fn owner_sid_of(handle: RawHandle) -> io::Result<String> {
    // SAFETY: `handle` e valido durante a chamada; o descritor devolvido e liberado com LocalFree.
    unsafe {
        let mut sd: *mut c_void = null_mut();
        let mut owner: *mut c_void = null_mut();
        let rc = GetSecurityInfo(handle as HANDLE, SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, &mut owner, null_mut(), null_mut(), null_mut(), &mut sd);
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        let out = sid_to_string(owner);
        LocalFree(sd);
        out
    }
}

/// DACL de um objeto do kernel em SDDL, para auditar o que o Windows realmente aplicou.
fn dacl_sddl(handle: RawHandle) -> io::Result<String> {
    // SAFETY: `handle` e valido durante a chamada; os dois buffers devolvidos sao liberados com LocalFree.
    unsafe {
        let mut sd: *mut c_void = null_mut();
        let rc = GetSecurityInfo(handle as HANDLE, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), null_mut(), null_mut(), &mut sd);
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        let result = sd_to_sddl(sd);
        LocalFree(sd);
        result
    }
}

/// Converte um descritor de seguranca em SDDL (so o DACL), do jeito do Windows: ele abrevia contas
/// conhecidas (`LA` = Administrator local, `SY` = LocalSystem...).
fn sd_to_sddl(sd: *mut c_void) -> io::Result<String> {
    // SAFETY: `sd` e um descritor valido; a string devolvida e liberada com LocalFree.
    unsafe {
        let mut out: *mut u16 = null_mut();
        let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut out, null_mut());
        let err = last_error("ConvertSecurityDescriptorToStringSecurityDescriptorW");
        if ok == 0 {
            return Err(err);
        }
        let s = wide_to_string(out);
        LocalFree(out as *mut c_void);
        Ok(s)
    }
}

/// Descritor de seguranca "so o usuario atual". Mantem a memoria viva enquanto o pipe e criado.
struct UserOnlyAcl {
    sd: *mut c_void,
    attrs: SECURITY_ATTRIBUTES,
}

// SAFETY: o descritor e criado uma vez e nunca mais modificado.
unsafe impl Send for UserOnlyAcl {}
unsafe impl Sync for UserOnlyAcl {}

impl UserOnlyAcl {
    fn new() -> io::Result<Self> {
        // D:P = DACL protegido (nao herda); A = permitir; GA = acesso total; so o SID do usuario.
        let sddl = format!("D:P(A;;GA;;;{})", current_user_sid()?);
        let wide: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut sd: *mut c_void = null_mut();
        // SAFETY: `wide` termina em zero; `sd` e liberado no Drop.
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) };
        if ok == 0 {
            return Err(last_error(&format!("SDDL invalido ({sddl})")));
        }
        let attrs = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
        Ok(Self { sd, attrs })
    }

    /// O DACL que pedimos, escrito pelo Windows (referencia para a auditoria).
    fn sddl(&self) -> io::Result<String> {
        sd_to_sddl(self.sd)
    }
}

impl Drop for UserOnlyAcl {
    fn drop(&mut self) {
        // SAFETY: `sd` foi alocado pelo Windows em `new` e e liberado uma unica vez.
        unsafe { LocalFree(self.sd) };
    }
}

/// Nome do pipe: um por usuario (o SID entra no nome, entao dois usuarios nao colidem).
pub fn endpoint(suffix: Option<&str>) -> io::Result<String> {
    let sid = current_user_sid()?;
    Ok(match suffix {
        None => format!(r"\\.\pipe\luna-{sid}"),
        Some(s) => format!(r"\\.\pipe\luna-{sid}-{s}"),
    })
}

fn create_server(name: &str, first: bool, acl: &UserOnlyAcl) -> io::Result<NamedPipeServer> {
    let mut attrs = acl.attrs;
    let mut opts = ServerOptions::new();
    opts.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: `attrs` aponta para um descritor valido (mantido vivo por `acl`) durante a chamada.
    unsafe { opts.create_with_security_attributes_raw(name, &mut attrs as *mut SECURITY_ATTRIBUTES as *mut c_void) }
}

pub struct Listener {
    name: String,
    acl: UserOnlyAcl,
    next: NamedPipeServer,
}

impl Listener {
    /// Cria o servidor como primeira instancia do endpoint. Deve ser chamado dentro de um runtime tokio.
    pub fn bind(endpoint: &Endpoint) -> io::Result<Self> {
        let acl = UserOnlyAcl::new()?;
        let next = create_server(endpoint.as_str(), true, &acl).map_err(|e| {
            if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) { already_running(endpoint.as_str()) } else { e }
        })?;
        Ok(Self { name: endpoint.as_str().to_string(), acl, next })
    }

    /// Espera o proximo cliente. A instancia seguinte e criada antes de devolver a atual, para
    /// nunca haver uma janela em que o pipe nao existe (o cliente receberia "pipe ocupado").
    pub async fn accept(&mut self) -> io::Result<Connection> {
        self.next.connect().await?;
        let next = create_server(&self.name, false, &self.acl)?;
        Ok(Connection(Inner::Server(std::mem::replace(&mut self.next, next))))
    }

    /// Le de volta o DACL aplicado pelo Windows ao pipe.
    pub fn audit(&self) -> io::Result<Audit> {
        let aplicado = dacl_sddl(self.next.as_raw_handle())?;
        let esperado = self.acl.sddl()?;
        let (restricted, aces) = dacl_restricted_to(&aplicado, &esperado);
        Ok(Audit { restricted_to_current_user: restricted, details: format!("DACL aplicado {aplicado}; esperado {esperado}; {aces} ACE(s)") })
    }
}

/// O trustee (quem recebe o acesso) de cada ACE de um DACL em SDDL. Uma ACE e
/// `(tipo;flags;direitos;guid;guid-herdado;trustee[;condicao])`.
fn trustees(sddl: &str) -> Vec<&str> {
    sddl.split('(').skip(1).filter_map(|ace| ace.split(')').next()?.split(';').nth(5)).collect()
}

/// Diz se o DACL aplicado concede acesso somente a quem o DACL esperado concede (o usuario atual).
/// Compara os trustees, ja que o Windows abrevia contas conhecidas e o texto do SID pode nao aparecer.
/// Devolve tambem o numero de ACEs do DACL aplicado.
fn dacl_restricted_to(aplicado: &str, esperado: &str) -> (bool, usize) {
    let (a, e) = (trustees(aplicado), trustees(esperado));
    (a.len() == 1 && e.len() == 1 && a[0] == e[0], a.len())
}

pub async fn connect(name: &str) -> io::Result<Connection> {
    let mut last = None;
    for _ in 0..40 {
        match ClientOptions::new().open(name) {
            Ok(client) => {
                verify_owner(client.as_raw_handle())?;
                return Ok(Connection(Inner::Client(client)));
            }
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                last = Some(e);
                sleep(Duration::from_millis(50)).await;
            }
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "pipe ocupado")))
}

/// Anti-impostor: o pipe precisa pertencer ao usuario atual (ou ao grupo Administrators, caso o
/// daemon rode elevado). Sem isto, um processo que crie o mesmo nome antes do daemon receberia o cliente.
fn verify_owner(handle: RawHandle) -> io::Result<()> {
    let owner = owner_sid_of(handle)?;
    if owner == current_user_sid()? || owner == ADMINISTRATORS_SID {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("o pipe pertence a outro usuario ({owner})")))
    }
}

/// Uma conexao aceita (servidor) ou aberta (cliente), com a mesma interface de leitura e escrita.
pub struct Connection(Inner);

enum Inner {
    Server(NamedPipeServer),
    Client(NamedPipeClient),
}

impl AsyncRead for Connection {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match &mut self.get_mut().0 {
            Inner::Server(s) => Pin::new(s).poll_read(cx, buf),
            Inner::Client(c) => Pin::new(c).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Connection {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        match &mut self.get_mut().0 {
            Inner::Server(s) => Pin::new(s).poll_write(cx, buf),
            Inner::Client(c) => Pin::new(c).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.get_mut().0 {
            Inner::Server(s) => Pin::new(s).poll_flush(cx),
            Inner::Client(c) => Pin::new(c).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match &mut self.get_mut().0 {
            Inner::Server(s) => Pin::new(s).poll_shutdown(cx),
            Inner::Client(c) => Pin::new(c).poll_shutdown(cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sid_do_usuario_tem_formato_valido() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-5-"), "SID inesperado: {sid}");
    }

    /// SID sintetico (formato de um usuario local); nao e de nenhuma maquina real.
    const USUARIO: &str = "S-1-5-21-1111111111-2222222222-3333333333-1001";

    /// O DACL aplicado vem com FA (o Windows traduz o GA que pedimos); o esperado, com GA.
    #[test]
    fn dacl_de_uma_ace_do_usuario_e_restrito() {
        let esperado = format!("D:P(A;;GA;;;{USUARIO})");
        assert_eq!(dacl_restricted_to(&format!("D:P(A;;FA;;;{USUARIO})"), &esperado), (true, 1));
    }

    /// Regressao do CI (GitHub Actions, windows-latest): o usuario era o Administrator embutido
    /// (RID 500) e o Windows escreveu `LA` no lugar do SID. A auditoria marcava, errado, como nao restrito.
    #[test]
    fn dacl_com_alias_do_windows_e_restrito_quando_o_esperado_tem_o_mesmo_alias() {
        assert_eq!(dacl_restricted_to("D:P(A;;FA;;;LA)", "D:P(A;;GA;;;LA)"), (true, 1));
        assert_eq!(dacl_restricted_to("D:P(A;;FA;;;SY)", "D:P(A;;GA;;;SY)"), (true, 1));
    }

    #[test]
    fn dacl_padrao_do_windows_nao_e_restrito() {
        let padrao = format!("D:(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;{USUARIO})(A;;FR;;;WD)(A;;FR;;;AN)");
        assert_eq!(dacl_restricted_to(&padrao, &format!("D:P(A;;GA;;;{USUARIO})")), (false, 5));
    }

    #[test]
    fn dacl_de_outra_conta_nao_e_restrito() {
        let esperado = format!("D:P(A;;GA;;;{USUARIO})");
        assert!(!dacl_restricted_to("D:P(A;;FA;;;S-1-5-21-1-2-3-1002)", &esperado).0);
        // Um alias de outra conta nao pode passar por "o usuario atual".
        assert!(!dacl_restricted_to("D:P(A;;FA;;;LA)", &esperado).0);
        assert!(!dacl_restricted_to(&format!("D:P(A;;FA;;;{USUARIO})"), "D:P(A;;GA;;;LA)").0);
    }

    #[test]
    fn dacl_para_todos_ou_anonimo_nao_e_restrito() {
        let esperado = format!("D:P(A;;GA;;;{USUARIO})");
        for aberto in ["D:P(A;;FA;;;WD)", "D:P(A;;FA;;;AN)", "D:P(A;;FA;;;BU)", "D:P(A;;FA;;;AU)"] {
            assert!(!dacl_restricted_to(aberto, &esperado).0, "{aberto}");
        }
    }

    #[test]
    fn extrai_o_trustee_de_cada_ace() {
        assert_eq!(trustees("D:P(A;;FA;;;LA)"), vec!["LA"]);
        assert_eq!(trustees("D:(A;;FA;;;SY)(A;;FR;;;WD)"), vec!["SY", "WD"]);
        assert!(trustees("D:").is_empty());
        assert!(trustees("lixo (sem;campos)").is_empty());
    }
}
