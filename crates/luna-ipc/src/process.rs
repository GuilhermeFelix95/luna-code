//! Inicio de um processo em segundo plano, para o inicio automatico do daemon.
//!
//! Armadilha que isto evita (reproduzida por `luna-cli/tests/cli.rs`): no Windows, um filho herda
//! **todos** os handles herdaveis do pai, mesmo com `Stdio::null()`. Se o pai tem a saida capturada
//! (`luna run ... | jq`, um script, a UI), o daemon passa a segurar o canal e quem le a saida fica
//! bloqueado ate o daemon terminar. Aqui os handles padrao do pai deixam de ser herdaveis so durante
//! o `spawn`. No Unix os descritores sao `CLOEXEC` por padrao, entao basta desligar o terminal.

use std::{io, process::Command, process::Stdio};

/// Inicia `cmd` desligado do terminal e sem herdar a entrada, a saida e o erro deste processo.
pub fn spawn_detached(cmd: &mut Command) -> io::Result<()> {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    imp::spawn(cmd)
}

#[cfg(unix)]
mod imp {
    use std::{io, os::unix::process::CommandExt, process::Command};

    pub fn spawn(cmd: &mut Command) -> io::Result<()> {
        // Novo grupo de processos: nao recebe o Ctrl-C do terminal que o iniciou.
        cmd.process_group(0).spawn().map(|_| ())
    }
}

#[cfg(windows)]
mod imp {
    #![allow(unsafe_code)]

    use std::{io, os::windows::process::CommandExt, process::Command};
    use windows_sys::Win32::{
        Foundation::{GetHandleInformation, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE},
        System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
    };

    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    /// Tira a heranca dos handles padrao deste processo enquanto viver e a restaura ao ser solto.
    struct StdHandlesNotInherited(Vec<HANDLE>);

    impl StdHandlesNotInherited {
        fn new() -> Self {
            let mut changed = vec![];
            for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                // SAFETY: `GetStdHandle` so le o estado do processo; o handle devolvido e consultado e
                // alterado apenas se for valido, e a alteracao e desfeita no `Drop`.
                unsafe {
                    let h = GetStdHandle(which);
                    if h.is_null() || h == INVALID_HANDLE_VALUE {
                        continue;
                    }
                    let mut flags = 0u32;
                    if GetHandleInformation(h, &mut flags) != 0 && flags & HANDLE_FLAG_INHERIT != 0 && SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) != 0 {
                        changed.push(h);
                    }
                }
            }
            Self(changed)
        }
    }

    impl Drop for StdHandlesNotInherited {
        fn drop(&mut self) {
            for h in &self.0 {
                // SAFETY: restaura o que `new` alterou, nos mesmos handles (ainda abertos: sao os do processo).
                unsafe { SetHandleInformation(*h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
            }
        }
    }

    pub fn spawn(cmd: &mut Command) -> io::Result<()> {
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW);
        let _guard = StdHandlesNotInherited::new();
        cmd.spawn().map(|_| ())
    }
}
