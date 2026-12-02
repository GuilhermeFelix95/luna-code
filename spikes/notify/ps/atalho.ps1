param(
  [Parameter(Mandatory)] [string] $Alvo,
  [Parameter(Mandatory)] [string] $Aumid,
  [Parameter(Mandatory)] [string] $Nome,
  [Parameter(Mandatory)] [string] $Icone
)
# Spike: cria atalho .lnk no Menu Iniciar com System.AppUserModel.ID.
# Usa COM (WScript.Shell) e a API do Shell via C#; nenhum unsafe no codigo Rust.
$ErrorActionPreference = 'Stop'

$csharp = @'
using System;
using System.Runtime.InteropServices;

namespace LunaSpike {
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

$pasta = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
$lnk = Join-Path $pasta ("$Nome.lnk")
$sh = New-Object -ComObject WScript.Shell
$atalho = $sh.CreateShortcut($lnk)
$atalho.TargetPath = $Alvo
$atalho.WorkingDirectory = Split-Path -Parent $Alvo
$atalho.Description = $Nome
$atalho.IconLocation = "$Icone,0"
$atalho.Save()
[LunaSpike.Shell]::DefinirAumid($lnk, $Aumid)
Write-Output "atalho gravado: $lnk"
Write-Output "AUMID gravado: $Aumid"
Write-Output "IconLocation: $($atalho.IconLocation)"
