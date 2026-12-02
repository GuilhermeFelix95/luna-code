# Arquitetura do repositório

Fonte de verdade da estrutura de código. Qualquer mudança aqui exige atualizar este arquivo.

## Executáveis (decisão D4, revisada)
Dois executáveis, no mesmo workspace:
- `luna` (crate `luna-cli`): daemon e comandos headless (`daemon`, `run`). Leve, sem UI.
- `luna-app` (crate `luna-ui`): a GUI. É só mais um cliente do daemon.

Motivo: o GPUI custou 8 min e 4,9 GB de build no spike. O daemon não deve carregar a UI.

## Crates (`crates/`)

| Crate | Responsabilidade | Pode depender de |
|---|---|---|
| `luna-protocol` | Contrato de eventos e JSON-RPC. Sem E/S, sem runtime | (nenhum crate do produto) |
| `luna-adapters` | Um adaptador por CLI (Claude, Codex, ACP para OpenCode e Antigravity). Tradução pura separada da E/S do processo. Fonte da lista de modelos de cada CLI | `luna-protocol` |
| `luna-ipc` | Transporte local (named pipe no Windows, socket Unix, restritos ao usuário), leitura de linhas com limite de tamanho, **cliente JSON-RPC tipado** (usado pela UI e pelo `luna run`) e início de processo em segundo plano. Único lugar com `unsafe` esperado | `luna-protocol` |
| `luna-core` | Daemon: sessões, permissões, workspaces, cache de modelos, histórico de eventos (em memória hoje; só os finais persistidos em `session_event` com o SQLite; `message_delta` e `raw` ficam em memória) e servidor do IPC. Único dono do SQLite (database/schema.md; pendente) | `luna-protocol`, `luna-adapters`, `luna-ipc` |
| `luna-cli` | Binário `luna` | `luna-protocol`, `luna-core`, `luna-ipc` |
| `luna-ui` | Binário `luna-app` (GPUI) e notificações do Windows (P13: toast, registro do AUMID e som). Dependências de terceiros só de notificação, só no Windows: `tauri-winrt-notification`, `winreg`, `rodio` (`[target.'cfg(windows)'.dependencies]`; fora do Windows o módulo `notify` compila como no-op) | `luna-protocol`, `luna-ipc` |

Regras (verificadas por `crates/luna-core/tests/architecture.rs`):
1. Nenhum crate depende de `luna-ui` nem de `luna-cli`.
2. Somente `luna-ui` pode depender do `gpui`.
3. `luna-protocol` não depende de nenhum crate do produto.
4. `tauri-winrt-notification`, `winreg` e `rodio` só entram em `luna-ui`, e só com `cfg(windows)`.

## Outras pastas
- `specs/`: especificações (`api/`, `database/`, `ui/`, `business-rules.md`, `architecture.md`, decisões) e `reports/` com relatórios de spikes.
- `spikes/`: protótipos descartáveis (`spike`, `spike-ui`), fora do workspace. Servem de referência; o código do produto já foi migrado deles (tabela abaixo).
- `crates/luna-adapters/tests/fixtures/`: sessões reais gravadas de cada CLI, por versão, **sem dados pessoais** (sanitizador que falha se sobrar algo), reproduzidas pelos testes sem processo. Procedimento em `tests/fixtures/README.md`.

## Estado da migração

| Origem (spikes) | Destino | Estado |
|---|---|---|
| `spikes/spike/src/events.rs` | `luna-protocol::events` | migrado, com testes do formato |
| `spikes/spike/src/rpc.rs` (`classify`, `id_key`) | `luna-protocol::jsonrpc` | migrado |
| `spikes/spike/src/rpc.rs` (`Rpc`, cliente) | `luna-adapters::rpc` | migrado (interno) |
| `spikes/spike/src/acp.rs` | `luna-adapters::acp` (OpenCode e Antigravity) | migrado. Tradutor sem E/S (`Translator`) separado da E/S; 3 sessões reais do OpenCode 1.19.6 e 4 sessões reais do Antigravity 1.5.21 (`stream`, `permission-approve`, `permission-deny`, `resume`) reproduzidas em teste; validado ao vivo no Windows com modelo/effort/permissão/retomada. `AcpOptions::gemini` removido do backend (`gemini` devolve `-32002`). Falta apenas fixture do sinal `-32012` (não autenticada) |
| `spikes/spike/src/{claude,codex}.rs` | `luna-adapters::{claude, codex}` | migrado. Tradutores sem E/S (`Translator`) separados da E/S e integrados em `AnyAdapter` e `DefaultFactory`. `models.list` (Codex `model/list`, Claude aliases fixos), `set_model` e `set_permission_mode` implementados. Testes unitarios com payloads sinteticos; falta gravar fixtures reais de sessoes ao vivo |
| `spikes/spike/src/ipc.rs` | `luna-ipc` | migrado. Windows: 12 testes unitários + 11 integração passando. Unix (socket): implementado e compila para Linux e macOS (`cargo check` e `clippy`), **execução ainda não verificada** (precisa do CI em Linux e macOS) |
| `spikes/spike/src/{daemon,client}.rs` | `luna-core`, `luna-cli`, `luna-ipc::client` | migrado e validado com SQLite (`workspace.*`, `session_event` só eventos finais + mascaramento de segredos + rotação, `models.list` com cache por CLI, `session.set_model`, `session.set_permission_mode` com padrão `allow_all`, `session.rename` + auto-título, `session_resumed`, plano B automático com fallback de modelo/effort, `-32008`, `-32009`, `-32011`, `-32012`). Falta `history.search` (fora da v1) |
| `spikes/spike-ui/src/{main,bin/connected}.rs`, `text_input.rs` | `luna-ui` | **migrado** (GUI v9 em `crates/luna-ui`: `main.rs`, `bridge.rs`, `state.rs`, `tokens.rs`, `icons.rs`, `text_input.rs`). `NOTICE` presente; o cabeçalho de `text_input.rs` ainda diz "do spike" (atualizar o texto, mantendo a atribuição à Zed Industries). Falta: adequar ao design pendente de aprovação em `ui/design.md` |

## Pendências (especificado, não implementado)
Itens decididos nas specs que o código ainda não reflete:

| Item | Onde | Spec |
|---|---|---|
| UI: remover `gemini` (ícone e lista), remover descoberta própria de modelos (`luna-ui/src/models.rs`), passar a usar `models.list` | `luna-ui` | ipc-methods.md, ui/design.md; depende de aprovação do design |
| UI: sidebar só com Spaces e abas por sessão (PROPOSTA P1–P6) | `luna-ui` | ui/design.md; **não implementar antes da aprovação** |
| UI: títulos de sessão, modelo, effort e permissão deixam de ir ao `prefs.json` (passam a vir de `SessionInfo`); sem "última pasta" persistida | `luna-ui::prefs` | ui/design.md ("Persistência da UI"); depende de aprovação do design |
| Fixtures reais: gravar sessões ao vivo de Claude Code e Codex, mais sinal `-32012` em fixture real | `luna-adapters/tests/fixtures/` | protocol.md |
