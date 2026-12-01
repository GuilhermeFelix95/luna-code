# Decisões de stack

Status: **validada no Windows**, com pendências do spike (Codex completo e Antigravity). Ver `reports/spike.md` e `reports/spike-report.md`. Se um teste pendente falhar, reabrir a decisão D2 (UI) ou D5 (adaptadores).

## Produto
Luna Code, um ADE (ambiente de desenvolvimento com agentes): app nativo que roda várias CLIs de agentes de código em um só lugar, sem o usuário perder o contexto do projeto. O Luna roda a CLI real, com o motor completo dela, e apenas traduz o que ela emite em uma GUI. Referências de estudo: herdr (daemon, sessões, retomada) e Orca (chat nativo sobre as CLIs).

## Princípio de arquitetura
A GUI só conhece o **contrato de eventos do Luna**. Cada CLI tem um **adaptador** (no daemon) que lança a CLI real e traduz o canal estruturado dela para esse contrato. Se uma CLI mudar o formato, quebra só o adaptador dela; a GUI nunca lê formato de CLI.

## Decisões

| # | Decisão | Escolha | Motivo |
|---|---|---|---|
| D1 | Core | Rust, daemon headless dono dos processos das CLIs e do estado das sessões | Performance, segurança de memória; padrão provado no herdr-core |
| D2 | UI | GPUI (Rust, GPU, sem webview) | Nativa e rápida; pré-1.0, por isso o spike |
| D3 | IPC | JSON-RPC sobre named pipe (Windows) / socket Unix, restrito ao usuário | Sem porta de rede; mesmo transporte do herdr |
| D4 | Executáveis | **Dois** executáveis no mesmo workspace Cargo: `luna` (daemon e `run`, headless) e `luna-app` (UI). Revisado em 01/12/2026; antes era um binário único. Ver `architecture.md` | O GPUI custou 8 min e 4,9 GB de build no spike; o daemon não deve carregar a UI. O daemon é auto-iniciado |
| D5 | Ligação com as CLIs | Contrato próprio de eventos + um adaptador por CLI sobre o canal estruturado dela. ACP é só um dos adaptadores | Modelo do chat nativo do Orca; isola falhas; a GUI não quebra |
| D6 | Execução | Um processo vivo por sessão, com entrada em fila (como o Orca); reinicia pelo ID se cair | Os protocolos (SDK do Claude, app-server do Codex, ACP) são feitos para isso |
| D7 | CLIs do MVP | Claude Code, Codex, Antigravity (`agy`), OpenCode. Revisado em 01/12/2026: Antigravity substitui o Gemini CLI | Escolha do usuário; viabilidade por CLI a validar no spike |
| D8 | Storage | SQLite com FTS | Arquivo único, sem serviço externo |
| D9 | Plataformas | Windows primeiro; arquitetura multiplataforma desde o início | Ambiente atual do usuário |
| D10 | Licença | Open source, Apache-2.0 | Patentes explícitas; alinhada ao herdr e ao GPUI |
| D11 | Fora do escopo agora | Controle do PC e do navegador; terminal real (TUI em PTY) da sessão; hooks nas configs das CLIs; memória compartilhada entre CLIs (fase 2) | Reduzir escopo do MVP |

## Canal estruturado por CLI (adaptadores)

| CLI | Canal previsto | Estado da verificação |
|---|---|---|
| Claude Code | Processo `claude -p` em stream-json nos dois sentidos, com `--permission-prompt-tool stdio` (o que o Agent SDK faz por baixo) | **Validado no spike** (Windows): sessão viva, streaming, permissão aprovada/negada pela GUI e retomada por ID, em Rust puro, sem Node. Ver specs/spike-report.md |
| Codex | `codex app-server` (JSON-RPC por stdio) | Usado pelo Orca; README oficial **não lido** (503). Windows nativo não testado |
| OpenCode | ACP (`opencode acp`), adaptador genérico | **Validado no spike** (Windows): streaming, permissão aprovada/negada pela GUI e retomada por `session/resume`. A API HTTP não é necessária. Cuidado: doc da V2 x binário V1 e config inválida trava o handshake (ver spike-report.md) |
| Antigravity (substitui o Gemini CLI) | ACP v1 (`agy acp`); login por `agy acp --login`, feito pela própria CLI | **Não validada** (CLI não testada). O Gemini CLI saiu do MVP por decisão do usuário |

Cada adaptador declara suas capacidades (ex.: aprova permissão pela GUI sim/não, retoma sessão sim/não). A GUI se ajusta ao que o adaptador suporta.

## Validado no spike (Windows)
- GPUI 0.2.2 (crates.io) no Windows 11 (S1, S1b, S1c): renderiza, aceita mouse e teclado reais (clique, texto com acentos, Backspace, digitação rápida), rola 5.000 mensagens de altura variável e conversa com o daemon. Cadeia completa verificada: clique em Aprovar na janela -> daemon -> OpenCode cria o arquivo; Negar bloqueia.
- O crate `gpui` não traz campo de texto; o exemplo oficial foi adaptado (atalhos Ctrl, evento de envio). `gpui-component` depende de `gpui-pre`, um reempacotamento de terceiros incompatível com o `gpui` oficial.
- Adaptadores Claude Code e OpenCode completos (streaming, permissão aprovada e negada, retomada); Codex só handshake e retomada.
- IPC por named pipe com DACL de uma única ACE (S7) e sessões que sobrevivem ao fechamento da UI.
- Detalhes e evidências em specs/spike-report.md.

## Fatos verificados (fontes lidas nesta sessão)
- Orca, chat nativo: Claude Code via `@anthropic-ai/claude-agent-sdk` (processo com pipes, fila de entrada, sem PTY); Codex via `codex app-server` (JSON-RPC stdio, aprovações `accept`, `acceptForSession`, `decline`, `cancel`); demais agentes via ACP (registro com 19 agentes). Contrato próprio com papéis `user`, `assistant`, `tool`, `reasoning`, `system` e blocos `text`, `tool-call`, `tool-result`.
- Orca, modo terminal: TUI em PTY com hooks HTTP instalados em `~/.claude/settings.json` e OSC 7501.
- herdr: servidor separado mantém os terminais; retoma pelo ID de sessão da CLI (`claude --resume`, `codex resume`, `opencode --session`); transporte JSON por linha em socket Unix ou named pipe no Windows.
- GPUI: Apache-2.0, pré-1.0, usado em produção no Zed.
- Claude Code: `-p --output-format stream-json`, `--permission-prompt-tool`, `--resume`; SDKs oficiais em Python e TypeScript.
- Codex: `codex exec --json` (JSONL) e `codex exec resume <id>`.

## Não verificado (riscos)
- GPUI: build release, redimensionar, DPI alto, IME real (japonês/chinês), copiar e colar, seleção de texto nas mensagens, acessibilidade (leitor de tela) e tempo por quadro. Os testes de interação foram sintéticos e em build debug.
- Codex app-server: protocolo oficial, aprovações e Windows nativo.
- Quais recursos só existem no TUI e ficam indisponíveis no canal estruturado.
- Slint, iced, egui e Qt 6 (alternativas à UI) não foram avaliados.
- Framework de UI do app do herdr.
- Observação: uma afirmação anterior desta sessão, de que o Orca controla Claude e Codex por transcrito e teclas, estava errada e foi corrigida acima.
