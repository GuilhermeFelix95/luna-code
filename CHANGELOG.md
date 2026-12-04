# Changelog

Todas as mudanças notáveis deste projeto serão documentadas neste arquivo.

## [0.1.7] - 2026-12-04

### Correções e documentação
- **Seletor de perguntas (`Outro...`)**: pressionar **Enter** no campo de texto livre agora preserva a resposta e avança para a próxima pergunta (ou envia na última), corrigindo o bug em que o texto desaparecia.
- **Detecção do Codex**: adicionados fallbacks via `USERPROFILE` e `.codex/packages/standalone/current/bin` em `resolve_command`.
- **Documentação**: adicionado `CONTRIBUTING.md` com fluxo de PR, checks do CI e regras de arquitetura.

## [0.1.6] - 2026-12-04

### Novos recursos
- **Sistema de Plugins (`luna-plugin.toml`)**: suporte completo a plugins externos em qualquer linguagem no modelo Herdr, com hooks `[[startup]]`, `[[events]]`, `[[actions]]`, `[[panes]]` (no Terminal PTY da Luna) e `[[commands]]` (slash commands `/comando` no chat).
- **API de controle via CLI**: novos comandos `luna plugin ...`, `luna notify`, `luna visual`, `luna terminal open` e `luna workspace list/open` para plugins e scripts controlarem a Luna.
- **Interface**: aba **Configurações → Plugins** para instalar via `owner/repo` do GitHub, URL git ou pasta local, e menu rápido **Plugins** no topo da janela.

## [0.1.5] - 2026-12-04

### Correções e melhorias
- **Detecção do Codex e CLIs no Windows**: busca automática em diretórios padrão (`%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`, `%USERPROFILE%\.local\bin`, `%APPDATA%\npm`, `%LOCALAPPDATA%\agy\bin`) mesmo quando o `PATH` do processo está desatualizado.
- **Atualizador de CLIs**: verificação automática/manual de novas versões e botão **Atualizar** por CLI em **Configurações → Atualizações**.

## [0.1.4] - 2026-12-04

### Novos recursos e melhorias
- **Seleção de texto no chat**: seleção livre por arrasto de mouse, duplo-clique, triplo-clique e `Ctrl+C` em mensagens de usuário, assistente, código, tabelas e sistema.
- **Botão copiar com ícone**: substituído o rótulo de texto por ícone de copiar/check no hover das mensagens.
- **Luna Visuals**: exporta `LUNA_CHAT_SCRATCH_DIR` por sessão, instala a skill `luna-visuals` para as CLIs e renderiza imagens e mockups HTML (`::luna-visual{...}`) inline no chat com botão **Abrir**.

## [0.1.3] - 2026-12-04

### Correções
- **Mensagens duplicadas no Codex**: removido o eco duplicado de `userMessage` no adaptador do Codex e adicionada deduplicação no replay do chat.

## [0.1.2] - 2026-12-04

### Melhorias
- **Modal de Configurações**: tamanho ampliado e sempre fixo (`720×540` px) independente da seção ou sessão.
- **Atualizador integrado**: verificação automática de novas versões na abertura, botão **Verificar atualizações** e botão **Atualizar Luna** em **Configurações → Atualizações**.

## [0.1.1] - 2026-12-04

### Melhorias e correções
- **Ícone do instalador Windows**: `LunaCode-Setup` agora usa o ícone oficial da Luna (`luna.ico`).
- **Isolamento Dev vs Release**: builds de desenvolvimento usam pipe `dev`, banco `luna-dev.db`, preferências `luna-code-dev/prefs.json` e exibem o badge/título `DEV` para rodar lado a lado com a versão instalada.
- **CI multiplataforma**: corrigidos avisos do `clippy` nos stubs não-Windows do `computer use`.

## [0.1.0] - 2026-12-04

### Recursos principais
- **Multi-CLI no mesmo workspace**: suporte nativo a Claude Code, Codex, OpenCode e Antigravity com sessões persistentes e daemon IPC (`luna` + `luna-app`).
- **Transferência entre agentes**: botão fixo `Transferir` para migrar contexto, modelo e esforço para outra CLI mantendo a sessão anterior aberta.
- **Painéis integrados**: explorador de arquivos com editor embutido, painel Git (diff, stage/unstage, commit, sync, branches, discard) e terminal integrado (PTY).
- **Luna Computer Use (Windows)**: controle completo por UI Automation + `SendInput` + screenshots (`luna computer` e servidor MCP `luna mcp`), desativado por padrão (ativável nas Configurações ou sob demanda via `/luna-computer`), com comando `batch`, fallback rápido via `ShellExecuteExW` e borda animada click-through na tela durante o controle.
- **Produtividade na UI**: botão `Copiar` nas mensagens do chat, atalhos de busca (`Ctrl+K`), barra lateral (`Ctrl+B`), notificações nativas com som e temas claro/escuro em PT-BR/EN.
