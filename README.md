# Luna Code

ADE (ambiente de desenvolvimento com agentes) nativo em Rust: reúne várias CLIs de agentes de código (**Claude Code**, **Codex**, **OpenCode** e **Antigravity**) em um só lugar, preservando contexto, sessões, terminal, arquivos e Git no mesmo workspace.

O daemon headless (`luna`) gerencia as sessões e conversas via named pipe restrito ao usuário enquanto a interface gráfica (`luna-app`, em GPUI) atua como cliente.

## Recursos principais

- **Multi-CLI no mesmo workspace**: alterne ou abra múltiplas sessões de Claude Code, Codex, OpenCode e Antigravity lado a lado.
- **Transferência de sessão (`Transferir`)**: migre contexto, modelo e esforço para outro agente mantendo a sessão anterior aberta.
- **Painéis integrados**: explorador de arquivos com editor embutido, painel Git (diff, stage/unstage, commit, sync, branches, discard) e terminal integrado (PTY).
- **Luna Computer Use (Windows)**: controle completo de aplicativos, UI Automation, `SendInput`, screenshots e servidor MCP (`luna mcp`). Desativado por padrão — habilite em **Configurações** ou sob demanda com `/luna-computer`. Inclui borda animada *click-through* na tela durante o controle.
- **Produtividade**: botão `Copiar` nas mensagens do chat, busca (`Ctrl+K`), barra lateral (`Ctrl+B`), notificações nativas e temas claro/escuro em PT-BR e EN.

## Instalação (Windows x64)

1. Baixe o instalador `LunaCode-Setup-v0.1.0-x64.exe` (ou o pacote portátil `luna-code-v0.1.0-windows-x64.zip`) na página de **Releases**.
2. Execute o instalador (instalação por usuário, sem necessidade de administrador) e mantenha marcada a opção de adicionar `luna` ao `PATH`.
3. Tenha instalada e autenticada ao menos uma das CLIs suportadas (`claude`, `codex`, `opencode` ou `antigravity`).

## Desenvolvimento e empacotamento local

Requisitos no Windows: Rust (versão em `rust-toolchain.toml`) e Visual Studio Build Tools com C++.

```powershell
# Rodar testes e lints
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Abrir em modo desenvolvimento (daemon + UI)
.\scripts\luna.cmd -Force

# Gerar pacote release (.zip e instalador Inno Setup se ISCC.exe estiver instalado)
.\scripts\package-windows.ps1
```

## Estrutura

```text
crates/     luna-protocol, luna-adapters, luna-ipc, luna-core, luna-cli, luna-ui
scripts/    launchers de dev e empacotamento/instalador Windows
specs/      especificacoes e arquitetura (specs/architecture.md)
```

Licença: [Apache-2.0](LICENSE).
