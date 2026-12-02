# Spike: notificações (toast, AUMID, som)

Spike descartável em `spikes/notify/` (workspace próprio). Não altera `crates/`. Ambiente: Windows 11 Pro 10.0.26300, rustc/cargo 1.100.1 (toolchain do repo), 2026-12-02.

Status: **compila e roda**. Evidência de que o Windows aceitou os avisos: sim. Evidência de que o **nome e a exibição na tela** aparecem corretamente: **não confirmada**, depende de você (ver "Não confirmado").

## Versões (Cargo.lock do spike)

| Crate | Versão | Uso |
|---|---|---|
| tauri-winrt-notification | 0.8.1 | toast WinRT (candidata) |
| notify-rust | 4.19.0 | toast (no Windows usa tauri-winrt-notification 0.8.1 por baixo) |
| winreg | 0.56.0 | registro HKCU (opção a) |
| rodio | 0.23.0 (`default-features = false`, `playback`) | som |
| cpal | 0.18.2 | saída de áudio (WASAPI), via rodio |
| windows | 0.62.2 | dependência de cpal e tauri-winrt |

Fontes: `cargo info` no crates.io (versões do índice); docs.rs e código-fonte baixado em `~/.cargo/registry` (APIs verificadas no código, pois as páginas do docs.rs vieram incompletas).

## 1. Qual toast exibe o aviso

- **notify-rust 4.19.0 não tem backend próprio no Windows.** O `Cargo.toml` dele tem `[target.'cfg(target_os="windows")'] winrt-notification = tauri-winrt-notification`, e `src/windows.rs` monta o `Toast` por cima. Ou seja, é a mesma base, com uma camada a mais.
- **notify-rust usa `appname` como AUMID** (com fallback para o AUMID do PowerShell, `windows.rs:79`) e **sempre registra `on_activated`** (`windows.rs:27`). Não é clique que aparece, mas é um handler que a spec não quer.
- **Recomendo `tauri-winrt-notification` direto.** Árvore menor (20 crates contra 22), AUMID explícito em `Toast::new(AUMID)`, e `sound(None)` gera `<audio silent="true"/>` (verificado no código e no teste `create_template_xml_simple`).
- **Layout:** `title` é a linha 1 (evento), `text1` é a linha 2 (`{CLI} · {pasta}`). "Luna Code" aparece como nome do app, vindo do AUMID, e não no corpo. O briefing pedia `title` = "Luna Code", mas a spec P13 pede o evento na linha 1. Segui a spec.
- **Sem clique:** o spike não registra `on_activated`; `show()` sem handler.
- **Sem `unsafe` no nosso código:** `grep unsafe src/` só acha um comentário. O `unsafe` fica dentro das crates (windows 0.62 e tauri-winrt-notification).

## 2. AUMID: registro (a) ou atalho (b)

Comandos e saídas:

```
--- registra (1a vez)
HKCU\Software\Classes\AppUserModelId\com.lunacode.app\DisplayName = "Luna Code"
--- registra (2a vez, idempotencia)
HKCU\Software\Classes\AppUserModelId\com.lunacode.app\DisplayName = "Luna Code"   (exit 0)
--- atalho (1a vez): atalho gravado ... / AUMID gravado: com.lunacode.app   (1,7 s)
--- atalho (2a vez): mesma saída, exit 0
--- Get-StartApps: Luna Code | com.lunacode.app
```

- **(b) é o caminho documentado.** A página oficial diz: *"Without a valid shortcut installed in the Start screen or in All Programs, you cannot raise a toast notification from a desktop app."* (learn.microsoft.com/en-us/windows/win32/shell/enable-desktop-toast-with-appusermodelid). A página de AppUserModelIDs manda aplicar `System.AppUserModel.ID` ao atalho.
- **(a) não está documentado pela Microsoft** nas páginas lidas. Há relato de issue no WindowsAppSDK (#6821) em que `Register()` e `Show()` têm sucesso e nada aparece.
- **Evidência de aceitação pelo sistema:** o banco de notificações do Windows (`%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db-wal`) guardou registros com `com.lunacode.app`, handler `NonImmersivePackage` e o horário dos envios. Isso prova que o Windows aceitou o aviso, **não** que ele foi exibido. Os envios sem atalho (linha de base e opção a) entram aqui também; pela doc, eles não deveriam aparecer.
- **Idempotência:** o atalho é sobrescrito pelo `Save()` e o AUMID é regravado; o registro usa `create_subkey` (abre se existir) e `set_value`. Testado duas vezes em cada.
- **Nome (esperado, não verificado):** com (b), o nome deve vir do nome do `.lnk` ("Luna Code.lnk"); com (a), do `DisplayName`. Só a confirmação visual decide.

**Recomendação:** (b) obrigatório, criado na 1ª execução (já exigido pela P13). (a) é desnecessário; só adote se o teste visual mostrar que o nome não sai do atalho.

## 3. Som (rodio)

- Compila sem libs de sistema extras: rodio `playback` puxa cpal, que usa a crate `windows` (WASAPI). Build limpo OK.
- API 0.23 (verificada em `rodio-0.23.0/src/stream.rs`): `DeviceSinkBuilder::open_default_sink() -> Result<MixerDeviceSink, DeviceSinkError>`, `sink.log_on_drop(false)`, `Player::connect_new(sink.mixer())`, `SamplesBuffer::new(channels, rate, samples)`.
- **Thread:** a abertura roda na thread chamadora (medido). O cpal cria thread própria para o render WASAPI (`cpal-0.18.2/src/host/wasapi/stream.rs`, linhas 360 e 432).
- **Latência medida** (3 execuções: `som`, `som`, `tudo`): dispositivo aberto em 24,99 a 31,89 ms; som completo (abrir + 350 ms) em 335 a 343 ms. Latência até o primeiro sample não medida separadamente.
- **Sem dispositivo:** `open_default_sink` tenta os outros dispositivos e retorna `Err(DeviceSinkError::NoDevice)` (código lido, `stream.rs`). Nosso código usa `?`, sem `unwrap`, então não há pânico. **Não testado de fato** (exigiria desligar o áudio do PC).
- **Som gerado em código:** tons de 880 Hz (0 a 0,20 s) e 1320 Hz (0,15 a 0,35 s), ataque de 10 ms e queda linear, pico ≤ 0,3.
- Dispositivos de áudio presentes: 2 x High Definition Audio e 2 x USB Audio, todos "OK".

## 4. Custo

- Crates únicas na árvore normal (inclui a própria crate): tauri-winrt-notification 20; notify-rust 22; winreg 4; rodio (playback) 25; spike completo 33.
- Build limpo (`cargo build --timings`, alvo novo): **28,1 s** de relógio; 44 unidades; soma de tempos 63,6 s (paralelo). Maiores: `windows` 0.62.2 (14,9 s, compartilhada com cpal), num-traits 4,3 s, thiserror 4,3 s, windows-sys 3,2 s, winreg 2,1 s, rodio 1,6 s.
- rodio com as features padrão puxa symphonia e decodificadores; por isso `default-features = false`.

## 5. Foco e Não perturbe

- **Estado lido:** `NOC_GLOBAL_SETTING_TOASTS_ENABLED` está ausente (padrão: avisos ligados). O estado de Focus/Não perturbe fica em um blob de "quiet hours" que **não decodifiquei**. Não confirmado.
- **Doc oficial** (learn.microsoft.com, "Notifications design basics"): no Windows 11, Focus Sessions "allow users to suppress extraneous notifications"; a notificação suprimida vai direto para a Central, sem alerta. A API `FocusSessionManager` permite detectar a sessão.
- **Janela da Luna em foco:** não testado automaticamente. A P13 diz que notifica mesmo com a janela em foco; a app não precisa checar Focus para isso.

**Recomendação:** a app dispara o toast sempre que o evento ocorre e a chave estiver ligada (P13). Focus é tratado pelo Windows. Pendência: com Focus ligado, o toast vai silencioso para a Central, mas **o som da Luna tocaria**. Isso conflita com o espírito da Decisão 23; precisa de decisão sua.

## Recomendação final

- **luna-ui:** `tauri-winrt-notification = "0.8"` (com `cfg(windows)`) e `rodio = { version = "0.23", default-features = false, features = ["playback"] }`. Sem `notify-rust` e sem `winreg`.
- **Registro do AUMID:** o atalho `.lnk` é o caminho. Criar o atalho com a crate `windows` exige `unsafe`, que o CLAUDE.md do projeto só permite em `luna-ipc`. Por isso, o caminho do spike (PowerShell + `Add-Type`, ~1,7 s, idempotente, uma vez por execução) fica como opção sem `unsafe`. Se o tempo incomodar, mova a criação para `luna-ipc` com justificativa em comentário.

Código de referência:

```rust
// toast (linha 1 = evento; linha 2 = {CLI} · {pasta}; sem som do Windows)
Toast::new("com.lunacode.app")
    .title("Turno concluído")
    .text1("Claude · luna-code")
    .sound(None)
    .show()?;

// som (tratar Err sem pânico; o toast não depende do som)
let mut sink = DeviceSinkBuilder::open_default_sink()?;
sink.log_on_drop(false);
let player = Player::connect_new(sink.mixer());
player.append(SamplesBuffer::new(CANAIS, TAXA, amostras()));
player.sleep_until_end();
```

## Ícone do toast (rodada 2)

**Sintoma:** o toast apareceu, mas sem o ícone da Luna.

**Causa (confirmada no código da rodada 1):** nenhuma fonte de ícone estava configurada. `registra()` gravava só `DisplayName`; o atalho não tinha `IconLocation`; `toast()` não chamava `.icon()`. Sem as três fontes, o aviso sai sem ícone.

**O que a doc oficial diz** (learn.microsoft.com, "App notification content"):
- **Topo do aviso (atribuição):** "Starting with Windows 11, your app's name and icon are displayed in this area... The attribution area is configured by the shell and can't be overridden in the toast XML payload." Ou seja, o ícone do topo vem do shell, pelo AUMID (registro e atalho), e não do XML.
- **appLogoOverride (corpo):** "Image dimensions are 48x48 pixels at 100% scaling." Fontes aceitas: "ms-appx, ms-appdata, and http are supported" (ToastGenericAppLogo). A doc **não lista caminho de arquivo local (`file:///`)** nem **formato de arquivo** (ICO, PNG, JPG) para essa imagem. Não achei formato em nenhuma das páginas lidas.
- **IconUri e IconBackgroundColor do registro:** não encontrei na doc oficial. Só há relatos comunitários (issues e PRs no GitHub). `IconBackgroundColor` não é exigido pela doc; não foi configurado.

**Fontes configuradas nesta rodada:**

| Fonte | Valor | Efeito esperado |
|---|---|---|
| `HKCU\Software\Classes\AppUserModelId\com.lunacode.app\IconUri` (REG_EXPAND_SZ) | `C:\Users\guilh\AppData\Local\LunaCode\luna-48.png` | ícone no topo do aviso (atribuição) |
| `HKCU\...\com.lunacode.app\DisplayName` (REG_SZ) | `Luna Code` | nome no topo do aviso |
| Atalho `Luna Code.lnk`, `IconLocation` | `C:\Users\guilh\AppData\Local\LunaCode\luna.ico,0` | ícone do atalho (Menu Iniciar) |
| `appLogoOverride` do toast (`.icon(png, IconCrop::Square, "Luna Code")`) | `...\LunaCode\luna-48.png` (tauri gera `file:///...`) | imagem 48x48 ao lado do texto |

**Arquivos:** `luna.ico` é cópia byte a byte de `crates/luna-ui/assets/luna.ico` (verificado com `cmp`). `luna-48.png` é a entrada PNG de 48x48 extraída do próprio `.ico`, sem recodificar (cabeçalho IHDR: 48x48).

**Verificado sem toast:** `reg query` mostra `IconUri` como `REG_EXPAND_SZ`; `WScript.Shell` lê o `IconLocation` do atalho; `Get-StartApps` lista `Luna Code` com `com.lunacode.app`.

**Execução:** `cargo run -- tudo` (aviso 5 do spike), exit 0. A tela não foi vista: o ícone **não está confirmado**.

**Riscos (não confirmados):**
- O `file:///` do appLogoOverride não está na doc, que lista só `ms-appx`, `ms-appdata` e `http`. Se o ícone do corpo faltar e o do topo aparecer, esse é o suspeito.
- Um relato comunitário diz que a resolução do ícone pode ficar em cache por AUMID até o próximo logon. Não verificado. Se nada aparecer, saia e entre na conta antes de concluir que falhou.

**Recomendação para o app (`luna-ui`):**
- **Caminho estável por usuário:** `%LOCALAPPDATA%\LunaCode\`, resolvido em runtime e gravado no registro como caminho absoluto (sem variável de ambiente no valor).
- **Bytes embutidos:** `include_bytes!` do PNG 48x48 e do `.ico` no binário. Na inicialização, grava os dois na pasta estável se faltar ou estiver diferente. Não depende do caminho do repo.
- **Formatos:** PNG 48x48 para `IconUri` e `appLogoOverride` (a doc não cita ICO para essas duas fontes). `.ico` só no `IconLocation` do atalho, que é o formato nativo do shell.
- **Idempotente:** regravar `DisplayName`, `IconUri` e `IconLocation` a cada inicialização. Não gravar `IconBackgroundColor`.

## Não confirmado (depende de você)

Foram enviados 5 avisos "Turno concluído / Claude · luna-code": (1) sem registro, (2) só registro (a), (3) só atalho (b), (4) `tudo` antigo, sem ícone, e (5) o `tudo` final, com as fontes de ícone da seção anterior. O spike não vê a tela nem ouve o som.

Roteiro de confirmação:

1. **Avisos 1 a 5:** abra a Central de Notificações (Win + N). Para cada aviso, diga se apareceu como banner e qual nome aparece no topo ("Luna Code", "Windows PowerShell", outro ou nenhum). Se não apareceu como banner mas está na Central, diga também. **Aviso 5:** diga se o ícone da Luna aparece (a) no topo, ao lado do nome do app, e (b) no corpo, quadrado de 48 px à esquerda. Diga qual falta, se algum.
2. **Som:** confirme que tocou um som curto de dois tons em `som` e em `tudo` (~0,35 s), e que não tocou um segundo som do Windows.
3. **Foco:** deixe o terminal em primeiro plano e rode `cargo run -- toast`. Diga se o banner aparece. Em seguida, em Configurações > Sistema > Notificações, diga se Focus/Não perturbe está ativo.

Depois de confirmar, limpe: `cargo run -- limpa` (remove a chave HKCU, o atalho "Luna Code.lnk" do Menu Iniciar, que aponta para o exe do spike, e a pasta `%LOCALAPPDATA%\LunaCode\`).

## Próximo passo

Após o roteiro, defina (a) só o atalho, como recomendado; (b) se o som deve tocar com Focus ligado; (c) se o texto da linha 1 segue a spec (evento) ou o briefing ("Luna Code"). Com isso, abro a fatia de notificações em `luna-ui` com a spec P13 como referência.

## Confirmação visual (2026-12-02)

O usuário confirmou na máquina com a combinação final: registro `IconUri` (PNG 48x48) + `DisplayName`, atalho no Menu Iniciar com `IconLocation` (.ico) e `appLogoOverride` (`.icon(png, Square, "Luna Code")`). O ícone da Luna apareceu no topo do aviso (atribuição) e no quadrado de 48 px do corpo. O toast e o som foram vistos e ouvidos. Decisão do usuário: com Focus/Não perturbe ligado o som da Luna toca mesmo assim (as chaves do app mandam; o Windows só controla o banner).
