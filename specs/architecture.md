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
| `luna-adapters` | Um adaptador por CLI (Claude, Codex, ACP). Tradução pura separada da E/S do processo | `luna-protocol` |
| `luna-ipc` | Transporte local (named pipe no Windows, socket Unix, restritos ao usuário), leitura de linhas com limite de tamanho, **cliente JSON-RPC tipado** (usado pela UI e pelo `luna run`) e início de processo em segundo plano. Único lugar com `unsafe` esperado | `luna-protocol` |
| `luna-core` | Daemon: sessões, permissões, histórico de eventos (em memória; SQLite pendente) e servidor do IPC | `luna-protocol`, `luna-adapters`, `luna-ipc` |
| `luna-cli` | Binário `luna` | `luna-protocol`, `luna-core`, `luna-ipc` |
| `luna-ui` | Binário `luna-app` (GPUI) | `luna-protocol`, `luna-ipc` |

Regras (verificadas por `crates/luna-core/tests/architecture.rs`):
1. Nenhum crate depende de `luna-ui` nem de `luna-cli`.
2. Somente `luna-ui` pode depender do `gpui`.
3. `luna-protocol` não depende de nenhum crate do produto.

## Outras pastas
- `specs/`: especificações (`api/`, `database/`, `ui/`, `business-rules.md`, `architecture.md`, decisões) e `reports/` com relatórios de spikes.
- `spikes/`: protótipos descartáveis (`spike`, `spike-ui`), fora do workspace. Servem de referência; o código do produto é migrado deles com testes.
- `crates/luna-adapters/tests/fixtures/`: sessões reais gravadas de cada CLI, por versão, **sem dados pessoais** (sanitizador que falha se sobrar algo), reproduzidas pelos testes sem processo. Procedimento em `tests/fixtures/README.md`.

## Estado da migração

| Origem (spikes) | Destino | Estado |
|---|---|---|
| `spikes/spike/src/events.rs` | `luna-protocol::events` | migrado, com testes do formato |
| `spikes/spike/src/rpc.rs` (`classify`, `id_key`) | `luna-protocol::jsonrpc` | migrado |
| `spikes/spike/src/rpc.rs` (`Rpc`, cliente) | `luna-adapters::rpc` | migrado (interno) |
| `spikes/spike/src/acp.rs` | `luna-adapters::acp` (OpenCode e Gemini) | migrado. Tradutor sem E/S (`Translator`) separado da E/S; 3 sessões reais do OpenCode 1.19.6 reproduzidas em teste; validado ao vivo no Windows. **Gemini não testado** (CLI não instalada) |
| `spikes/spike/src/{claude,codex}.rs` | `luna-adapters::{claude, codex}` | migrado. Tradutores sem E/S (`Translator`) separados da E/S e integrados em `AnyAdapter` e `DefaultFactory`. Testes unitarios com payloads sinteticos; falta gravar fixtures reais de sessoes ao vivo |
| `spikes/spike/src/ipc.rs` | `luna-ipc` | migrado. Windows: 9 testes passando. Unix (socket): implementado e compila para Linux e macOS (`cargo check` e `clippy`), **execução ainda não verificada** (precisa do CI em Linux e macOS) |
| `spikes/spike/src/{daemon,client}.rs` | `luna-core`, `luna-cli`, `luna-ipc::client` | migrado e **validado ao vivo** (Windows) com o OpenCode: `luna run` cria a sessão, outro `luna run --session` a continua e lembra do contexto, permissão aprovada e negada. Comandos: `daemon`, `status`, `shutdown`, `run`. Falta: persistência em SQLite, `workspace.*` e `history.search` |
| `spikes/spike-ui/src/{main,bin/connected}.rs`, `text_input.rs` | `luna-ui` | pendente (manter NOTICE) |
