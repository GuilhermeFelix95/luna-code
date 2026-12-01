# Protocolo

## 1. IPC daemon <-> clientes (UI, `run`)
- Transporte: named pipe no Windows, socket Unix em Linux e macOS. Sem porta de rede.
- Acesso: só o mesmo usuário (ACL no named pipe, permissão 0600 no socket).
- Windows (validado no spike S7): nome `\\.\pipe\luna-<SID do usuário>`; DACL protegido `D:P(A;;GA;;;<SID>)` (uma única ACE); `first_pipe_instance(true)` para impedir impostor; `reject_remote_clients(true)`. O DACL padrão do Windows concede leitura a Everyone e ao anônimo e **não** deve ser usado.
- Unix (implementado em `luna-ipc`; execução pendente de CI): socket em `$XDG_RUNTIME_DIR/luna-<uid>/luna.sock` ou `<tmp>/luna-<uid>/luna.sock`; diretório 0700 do usuário (sem link simbólico) e socket 0600; o servidor descarta conexões cuja credencial do par não seja do usuário; o cliente confere o dono do socket e do servidor. Socket obsoleto de uma queda é recuperado; socket com alguém ouvindo gera `AddrInUse`. Caminho limitado a 100 bytes (`sun_path`).
- Anti-impostor no Windows: o cliente confere que o dono do pipe é o usuário atual (ou o grupo Administrators, se o daemon rodar elevado) antes de usá-lo.
- Reanexar: `events.subscribe` com `from=<seq>` reenvia o histórico e segue ao vivo, sem perder nem duplicar eventos.
- Formato: JSON-RPC 2.0, uma mensagem por linha. Esquema publicado em OpenRPC (a definir).
- O daemon sobe sozinho no primeiro uso (`luna run`); instância única por usuário. O início em segundo plano **não pode herdar a entrada, a saída e o erro do processo pai**: no Windows um filho herda todos os handles herdáveis, e quem captura a saída de `luna run` (um script, um pipe, a UI) ficaria bloqueado até o daemon terminar. Isso foi reproduzido por teste e corrigido em `luna_ipc::process::spawn_detached`.

Métodos, notificações, erros e garantias de ordem: [ipc-methods.md](ipc-methods.md).

## 2. Contrato de eventos do Luna (o que a GUI enxerga)
A GUI e o `run` só leem estes eventos. Nenhum formato de CLI atravessa esta fronteira. O contrato é versionado (`PROTOCOL_VERSION`). Os nomes abaixo são os do fio (campo `type`, em `snake_case`); o formato é fixado por testes em `luna-protocol`.

| Evento (`type`) | Campos |
|---|---|
| `session_started` | `cli`, `session_ref` (referência da sessão na CLI, para retomar), `cwd` |
| `message_delta` / `message_final` | `id`, `role` (`user`, `assistant`, `reasoning`, `system`), `text`. O `final` substitui o texto acumulado dos `delta` de mesmo `id` |
| `tool_started` / `tool_finished` | `id`, `name`, `input` / `status`, `output` |
| `permission_requested` / `permission_resolved` | `id`, `tool`, `detail`, `options` / `id`, `decision` |
| `status` | `state` (`working`, `waiting_permission`, `idle`, `error`), `detail` |
| `turn_finished` | `ok`, `error` |
| `raw` | `cli`, `payload`: dado original da CLI, só para depuração e testes; a GUI ignora |

Regras:
- Evento desconhecido da CLI vira `raw`, nunca derruba a GUI.
- Falha do adaptador vira `status: error` com mensagem; a sessão pode ser reiniciada pelo ID.

## 3. Adaptadores (daemon <-> CLI)
Cada adaptador lança a CLI real, mantém um processo vivo por sessão com entrada em fila, traduz o canal estruturado dela para o contrato e declara suas capacidades.

Capacidades por adaptador (a GUI se ajusta): `interactive_permissions`, `resume`, `interrupt`, `streaming_deltas`.

| Adaptador | Canal | Observações |
|---|---|---|
| Claude Code | stream-json do processo `claude` | Em Rust: reimplementar o protocolo ou sidecar Node com o Agent SDK; decidir no spike. Permissões por `--permission-prompt-tool` (MCP) a validar |
| Codex | `codex app-server` (JSON-RPC stdio) | Aprovações: `accept`, `acceptForSession`, `decline`, `cancel` (vistas no Orca); protocolo oficial a ler |
| OpenCode | ACP (`opencode acp`), validado no spike | Usa o adaptador ACP genérico. No Windows, resolver o binário real e não o atalho `.cmd` do npm |
| Gemini CLI | ACP (`gemini --acp`) ou stream-json | Em headless, ações que pedem aprovação são negadas; permissão interativa só via ACP |
| ACP genérico | JSON-RPC por stdio | `initialize`, `session/new`, `session/load`, `session/resume`, `session/prompt`, `session/request_permission`, `session/list`, `session/close`. Reutilizável para outras CLIs |

## 4. Testes dos adaptadores
Cada adaptador tem testes com saídas reais gravadas por versão da CLI (fixtures). Uma mudança de formato aparece como teste falhando, não como erro para o usuário.
