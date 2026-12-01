//! IPC local no Windows: named pipe restrito ao usuario atual (specs/api/protocol.md, secao 1).
//!
//! O DACL padrao de um named pipe da leitura a "Everyone" e ao anonimo. Aqui o pipe e criado com
//! um DACL protegido que concede acesso SOMENTE ao SID do usuario que roda o daemon, recusa
//! clientes remotos e so aceita uma instancia "primeira" (impede que outro processo crie o
//! mesmo nome antes e se passe pelo daemon).

use anyhow::{anyhow, bail, Result};
use std::{ffi::c_void, io, mem::size_of, os::windows::io::RawHandle, ptr::null_mut};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree, HANDLE},
    Security::{
        Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
            ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
        },
        GetTokenInformation, TokenUser, DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

fn wide_to_string(p: *const u16) -> String {
    unsafe {
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

/// SID do usuario dono do processo atual, no formato "S-1-5-21-...".
pub fn current_user_sid() -> Result<String> {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            bail!("OpenProcessToken falhou: {}", io::Error::last_os_error());
        }
        let mut len = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut len);
        let mut buf = vec![0u8; len as usize];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr() as *mut c_void, len, &mut len);
        let err = io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            bail!("GetTokenInformation falhou: {err}");
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s: *mut u16 = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut s) == 0 {
            bail!("ConvertSidToStringSidW falhou: {}", io::Error::last_os_error());
        }
        let out = wide_to_string(s);
        LocalFree(s as *mut c_void);
        Ok(out)
    }
}

/// Descritor de seguranca "so o usuario atual". Mantem a memoria viva enquanto o pipe e criado.
pub struct UserOnlyAcl {
    sd: *mut c_void,
    attrs: SECURITY_ATTRIBUTES,
}

// O descritor e imutavel depois de criado.
unsafe impl Send for UserOnlyAcl {}
unsafe impl Sync for UserOnlyAcl {}

impl UserOnlyAcl {
    pub fn new() -> Result<Self> {
        // D:P = DACL protegido (nao herda); A = permitir; GA = acesso total; so o SID do usuario.
        let sddl = format!("D:P(A;;GA;;;{})", current_user_sid()?);
        let wide: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
        let mut sd: *mut c_void = null_mut();
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(wide.as_ptr(), SDDL_REVISION_1, &mut sd, null_mut()) };
        if ok == 0 {
            bail!("SDDL invalido ({sddl}): {}", io::Error::last_os_error());
        }
        let attrs = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
        Ok(Self { sd, attrs })
    }
}

impl Drop for UserOnlyAcl {
    fn drop(&mut self) {
        unsafe { LocalFree(self.sd) };
    }
}

/// Nome do pipe: um por usuario (o SID entra no nome, entao dois usuarios nao colidem).
pub fn pipe_name() -> Result<String> {
    Ok(format!(r"\\.\pipe\luna-spike-{}", current_user_sid()?))
}

/// Cria uma instancia do servidor. `first` = true exige ser a primeira instancia do nome.
/// `acl` = None usa o DACL padrao do Windows (so para demonstrar a diferenca).
pub fn create_server(name: &str, first: bool, acl: Option<&UserOnlyAcl>) -> io::Result<NamedPipeServer> {
    let mut opts = ServerOptions::new();
    opts.first_pipe_instance(first).reject_remote_clients(true);
    match acl {
        Some(a) => {
            let mut attrs = a.attrs;
            unsafe { opts.create_with_security_attributes_raw(name, &mut attrs as *mut SECURITY_ATTRIBUTES as *mut c_void) }
        }
        None => opts.create(name),
    }
}

/// Le o DACL do objeto (pipe) e devolve em SDDL, para auditar o que o Windows realmente aplicou.
pub fn dacl_sddl(handle: RawHandle) -> Result<String> {
    unsafe {
        let mut sd: *mut c_void = null_mut();
        let rc = GetSecurityInfo(handle as HANDLE, SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), null_mut(), null_mut(), &mut sd);
        if rc != 0 {
            bail!("GetSecurityInfo falhou (codigo {rc})");
        }
        let mut out: *mut u16 = null_mut();
        let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut out, null_mut());
        let err = io::Error::last_os_error();
        LocalFree(sd);
        if ok == 0 {
            return Err(anyhow!("conversao para SDDL falhou: {err}"));
        }
        let s = wide_to_string(out);
        LocalFree(out as *mut c_void);
        Ok(s)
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

    /// O DACL aplicado ao pipe contem exatamente uma ACE, a do usuario atual, e nenhuma de Everyone/anonimo.
    #[tokio::test]
    async fn pipe_so_concede_acesso_ao_usuario_atual() {
        use std::os::windows::io::AsRawHandle;
        let name = format!(r"\\.\pipe\luna-spike-teste-{}", std::process::id());
        let acl = UserOnlyAcl::new().unwrap();
        let server = create_server(&name, true, Some(&acl)).unwrap();
        let sddl = dacl_sddl(server.as_raw_handle()).unwrap();
        let sid = current_user_sid().unwrap();
        assert_eq!(sddl.matches("(A;").count(), 1, "esperava 1 ACE: {sddl}");
        assert!(sddl.contains(&sid), "ACE nao e do usuario atual: {sddl}");
        for proibido in [";WD)", ";AN)", ";BU)", ";AU)", "S-1-1-0", "S-1-5-7"] {
            assert!(!sddl.contains(proibido), "DACL permite {proibido}: {sddl}");
        }
        // Segunda instancia "primeira" do mesmo nome deve ser recusada (anti-impostor).
        assert!(create_server(&name, true, Some(&acl)).is_err());
    }
}
