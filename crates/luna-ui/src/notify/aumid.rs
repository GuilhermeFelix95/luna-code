//! Registro do AUMID da Luna no Windows, feito na inicialização (`specs/reports/spike-notificacoes.md`):
//! - ícones gravados em `%LOCALAPPDATA%\LunaCode\` a partir de bytes embutidos (só se faltam ou mudaram);
//! - registro `HKCU\Software\Classes\AppUserModelId\com.lunacode.app` (`DisplayName`, `IconUri`);
//! - atalho `Luna Code.lnk` no Menu Iniciar com `System.AppUserModel.ID`, criado só se não existir.
//!
//! Roda em thread de fundo. Falha só vai ao log: o app segue sem aviso. Sem `unsafe` aqui.

/// Início da inicialização: dispara o registro em thread de fundo (não bloqueia a UI).
#[cfg(windows)]
pub fn inicia_registro() {
    std::thread::spawn(|| {
        if let Err(e) = windows_impl::garante() {
            eprintln!("notificacao: registro do AUMID falhou: {e}");
        }
    });
}

/// Fora do Windows não há AUMID: nada a registrar.
#[cfg(not(windows))]
pub fn inicia_registro() {}

#[cfg(windows)]
mod windows_impl {
    use std::{
        fs,
        io::Write,
        os::windows::process::CommandExt,
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };
    use winreg::{enums::*, RegKey, RegValue};

    pub const AUMID: &str = "com.lunacode.app";
    pub const NOME_APP: &str = "Luna Code";
    const PNG_NOME: &str = "luna-48.png";
    const ICO_NOME: &str = "luna.ico";
    /// PNG 48x48 extraído de `assets/luna.ico` (entrada 48x48, sem recodificar).
    const PNG_48: &[u8] = include_bytes!("../../assets/luna-48.png");
    /// Ícone do projeto (`assets/luna.ico`): usado no atalho do Menu Iniciar.
    const ICO: &[u8] = include_bytes!("../../assets/luna.ico");
    /// Sem janela de console ao chamar o PowerShell a partir da GUI.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Script do atalho. Os valores chegam por variáveis de ambiente (nada interpolado no código).
    const SCRIPT_ATALHO: &str = r##"
$ErrorActionPreference = 'Stop'
$csharp = @'
using System;
using System.Runtime.InteropServices;

namespace LunaApp {
  [StructLayout(LayoutKind.Sequential, Pack = 4)]
  public struct PropertyKey { public Guid fmtid; public uint pid; }

  [StructLayout(LayoutKind.Explicit)]
  public struct PropVariant {
    [FieldOffset(0)] public ushort vt;
    [FieldOffset(8)] public IntPtr pwszVal;
  }

  [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"),
   InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  public interface IPropertyStore {
    [PreserveSig] int GetCount(out uint cProps);
    [PreserveSig] int GetAt(uint iProp, out PropertyKey pkey);
    [PreserveSig] int GetValue(ref PropertyKey key, out PropVariant pv);
    [PreserveSig] int SetValue(ref PropertyKey key, ref PropVariant pv);
    [PreserveSig] int Commit();
  }

  public static class Shell {
    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    static extern void SHGetPropertyStoreFromParsingName(string pszPath, IntPtr pbc,
        int flags, ref Guid riid, out IPropertyStore ppv);

    // PKEY_AppUserModel_ID = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, pid 5; VT_LPWSTR = 31; GPS_READWRITE = 2.
    public static void DefinirAumid(string caminhoLnk, string aumid) {
      Guid iid = typeof(IPropertyStore).GUID;
      IPropertyStore store;
      SHGetPropertyStoreFromParsingName(caminhoLnk, IntPtr.Zero, 2, ref iid, out store);
      try {
        var key = new PropertyKey { fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), pid = 5 };
        var pv = new PropVariant { vt = 31, pwszVal = Marshal.StringToCoTaskMemUni(aumid) };
        Check(store.SetValue(ref key, ref pv));
        Check(store.Commit());
        Marshal.FreeCoTaskMem(pv.pwszVal);
      } finally {
        Marshal.ReleaseComObject(store);
      }
    }

    static void Check(int hr) { if (hr < 0) Marshal.ThrowExceptionForHR(hr); }
  }
}
'@
Add-Type -TypeDefinition $csharp
$sh = New-Object -ComObject WScript.Shell
$atalho = $sh.CreateShortcut($env:LUNA_LNK)
$atalho.TargetPath = $env:LUNA_ALVO
$atalho.WorkingDirectory = Split-Path -Parent $env:LUNA_ALVO
$atalho.Description = $env:LUNA_NOME
$atalho.IconLocation = "$($env:LUNA_ICONE),0"
$atalho.Save()
[LunaApp.Shell]::DefinirAumid($env:LUNA_LNK, $env:LUNA_AUMID)
"##;

    pub fn garante() -> Result<(), String> {
        let pasta = pasta_icones().ok_or("LOCALAPPDATA ausente")?;
        fs::create_dir_all(&pasta).map_err(|e| format!("pasta de ícones: {e}"))?;
        let ico = pasta.join(ICO_NOME);
        let png = pasta.join(PNG_NOME);
        grava_se_diferente(&ico, ICO)?;
        grava_se_diferente(&png, PNG_48)?;
        grava_registro(&png)?;
        garante_atalho(&ico)
    }

    /// `%LOCALAPPDATA%\LunaCode\`: pasta estável por usuário (não depende do caminho do repo).
    pub fn pasta_icones() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("LunaCode"))
    }

    pub fn png_path() -> Option<PathBuf> {
        pasta_icones().map(|p| p.join(PNG_NOME))
    }

    fn atalho_path() -> Option<PathBuf> {
        std::env::var_os("APPDATA").map(|p| {
            PathBuf::from(p)
                .join(r"Microsoft\Windows\Start Menu\Programs")
                .join(format!("{NOME_APP}.lnk"))
        })
    }

    fn grava_se_diferente(caminho: &Path, bytes: &[u8]) -> Result<(), String> {
        if fs::read(caminho).is_ok_and(|atual| atual == bytes) {
            return Ok(());
        }
        fs::write(caminho, bytes).map_err(|e| format!("gravar {}: {e}", caminho.display()))
    }

    /// UTF-16LE terminado em NUL, formato de REG_SZ / REG_EXPAND_SZ.
    fn utf16_nul(s: &str) -> Vec<u8> {
        s.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect()
    }

    /// Idempotente: `create_subkey` abre a chave se existir e os valores são regravados.
    fn grava_registro(png: &Path) -> Result<(), String> {
        let caminho = format!(r"Software\Classes\AppUserModelId\{AUMID}");
        let (chave, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(&caminho)
            .map_err(|e| format!("registro {caminho}: {e}"))?;
        chave.set_value("DisplayName", &NOME_APP).map_err(|e| format!("DisplayName: {e}"))?;
        let icone = RegValue {
            bytes: utf16_nul(&png.to_string_lossy()).into(),
            vtype: REG_EXPAND_SZ,
        };
        chave.set_raw_value("IconUri", &icone).map_err(|e| format!("IconUri: {e}"))
    }

    /// Cria o atalho só se ele não existe (primeira execução). Chamada ao PowerShell, sem janela.
    fn garante_atalho(ico: &Path) -> Result<(), String> {
        let lnk = atalho_path().ok_or("APPDATA ausente")?;
        if lnk.exists() {
            return Ok(());
        }
        let alvo = std::env::current_exe().map_err(|e| format!("exe atual: {e}"))?;
        let mut filho = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", "-"])
            .env("LUNA_ALVO", &alvo)
            .env("LUNA_AUMID", AUMID)
            .env("LUNA_NOME", NOME_APP)
            .env("LUNA_ICONE", ico)
            .env("LUNA_LNK", &lnk)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("powershell: {e}"))?;
        if let Some(mut entrada) = filho.stdin.take() {
            entrada.write_all(SCRIPT_ATALHO.as_bytes()).map_err(|e| format!("script: {e}"))?;
        }
        let saida = filho.wait_with_output().map_err(|e| format!("powershell: {e}"))?;
        if saida.status.success() {
            Ok(())
        } else {
            Err(format!("atalho falhou ({}): {}", saida.status, String::from_utf8_lossy(&saida.stderr).trim()))
        }
    }
}

#[cfg(windows)]
pub use windows_impl::{png_path, AUMID, NOME_APP};
