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

**Compatibilidade:** adicionar um tipo de evento (ou um evento novo) **não** sobe `PROTOCOL_VERSION`: um cliente que não conhece a notificação a ignora (`ServerMessage::Unknown` em `luna-ipc`). Mudar nome ou campo de um evento existente, ou removê-lo, é incompatível e sobe a versão.


| Evento (`type`) | Campos |
|---|---|
| `session_started` | `cli`, `session_ref` (referência da sessão na CLI, para retomar), `cwd`. **Uma única vez por sessão** (sempre `seq` 1) |
| `session_resumed` | `session_ref`, `cwd`. Acrescentado **no fim do log** quando `session.resume` retoma a mesma conversa na CLI (mesmo `session_id`, mesma aba). Nunca substitui nem repete `session_started` |
| `message_delta` / `message_final` | `id`, `role` (`user`, `assistant`, `reasoning`, `system`), `text`. O `final` substitui o texto acumulado dos `delta` de mesmo `id` |
| `tool_started` / `tool_finished` | `id`, `name`, `input` / `status`, `output` |
| `permission_requested` / `permission_resolved` | `id`, `tool`, `detail`, `options` / `id`, `decision` |
| `question_requested` / `question_resolved` | `id`, `questions`: `[{ header, question, options: [{ label, description }], multi_select }]` / `id`, `outcome` (`answered`, `dismissed`, `cancelled`). Só `AskUserQuestion` do Claude Code; **nunca** gera `permission_requested`. Respondido por `question.respond` (ipc-methods.md). O `question_resolved` não repete as respostas |
| `status` | `state` (`working`, `waiting_permission`, `idle`, `error`), `detail` |
| `turn_finished` | `ok`, `error` |
| `commands_available` | `commands`: `[CommandInfo]`, lista **completa** de comandos invocáveis da sessão. Cada evento substitui o anterior. Ver "Comandos disponíveis" |
| `raw` | `cli`, `payload`: dado original da CLI, só para depuração e testes; a GUI ignora |

Regras:
- Evento desconhecido da CLI vira `raw`, nunca derruba a GUI.
- Falha do adaptador vira `status: error` com mensagem; a sessão pode ser reiniciada pelo ID.
- O daemon persiste no SQLite (`session_event`, database/schema.md) só os eventos finais e a mensagem consolidada (ver "Persistência e `seq`" abaixo); `events.subscribe` com `from` funciona também após reiniciar o daemon e em sessão `inactive`.
- Sessão restaurada que não retomou fica `inactive` (estado da sessão em `session.list`, não evento); a UI oferece reiniciar via `session.resume`. Se a **própria CLI** não consegue retomar a conversa, o daemon cria **automaticamente, sem confirmação**, uma sessão nova ligada à anterior (`previous_session_id`), reaplicando título, modelo, effort e permissão (ipc-methods.md, `session.resume`). CLI ausente, não autenticada ou erro transitório não ativam isso.

### Persistência e `seq`
- **Persistidos** (têm `seq`): `session_started`, `session_resumed`, `message_final`, `tool_started`, `tool_finished`, `permission_requested`, `permission_resolved`, `question_requested`, `question_resolved`, `status`, `turn_finished`, `commands_available`, `context_usage`.
- **Só em memória** (sem `seq`; na notificação `event` o campo `seq` é `null`): `message_delta` e `raw`. São entregues ao vivo, na ordem de chegada, entre os persistidos. Não vão ao banco nem ao replay.
- **Um único contador:** `seq` é o contador do log persistido e só avança quando o daemon grava um evento. Não existe numeração separada para a memória. `first_seq`, `last_seq`, `from` e `events.lagged` referem-se só a ele; o cliente deduplica por `seq` e ignora a ausência dele nos voláteis.
- **Mensagem consolidada:** toda mensagem termina em exatamente um `message_final` (o texto completo) persistido. Se o adaptador não o emitir, o daemon o monta a partir dos `message_delta` ao fim da mensagem (ou do turno) e o grava.
- **Mensagem em andamento ao assinar:** o daemon guarda em memória o texto acumulado da mensagem em curso; `events.subscribe` entrega o replay persistido e, em seguida, um `message_delta` (`seq: null`) com o acumulado, e segue ao vivo. O `message_final` posterior o substitui.
- Queda do daemon no meio de um turno: o log persistido pode terminar sem `turn_finished`; a sessão volta `inactive` e o texto parcial (só em memória) se perde.

### Comandos disponíveis (`commands_available`)
Alimenta o menu «/» da GUI (ui/design.md, P9 e P10). Só a lista é do contrato; a GUI não conhece o formato de nenhuma CLI.

- `CommandInfo = { name: string, description: string, hint: string | null, source: "cli" | "global" | "project" | "unknown" }`
  - `name`: sem a barra (`review`, não `/review`).
  - `description`: sem o sufixo de origem que a CLI acrescenta à descrição.
  - `hint`: dica de argumentos (ex.: `<arquivo>`); `null` quando a CLI não informa ou vem vazia.
  - `source`: `cli` (embutido ou empacotado na CLI), `global` (do usuário), `project` (da pasta do projeto) ou `unknown` (a CLI não diz).
- Quando é emitido: no início e na retomada da sessão, e de novo quando a CLI avisa que a lista mudou. Persistido: quem assina depois recebe a última lista pelo replay.
- Falha ao listar comandos **não** falha a sessão: nenhum evento é emitido e a sessão segue normalmente.

| Adaptador | Origem da lista | Origem (`source`) |
|---|---|---|
| Claude Code | Resposta ao `control_request` `initialize` (campo `response.response.commands`), enviado no início e na retomada. `argumentHint` vazio vira `hint: null` | Sufixo da descrição: ` (user)` e ` (claude.ai sync)` → `global`; ` (project)` → `project`; sem sufixo → `cli` |
| OpenCode e Antigravity (ACP) | Notificação `session/update` com `sessionUpdate: "available_commands_update"` (`availableCommands[]`; `input.hint` vira `hint`) | `unknown` |
| Codex | `skills/list` (params `cwds: [pasta da sessão]`) após iniciar ou retomar e a cada `skills/changed`. Skills com `enabled: false` ou sem `path` ficam de fora. Não há comandos embutidos. Até a primeira listagem terminar, `/nome` vai como texto | `scope` da skill: `user` → `global`, `repo` → `project`, `system` ou `admin` → `cli` |

**Invocação:** a GUI sempre envia o texto `/nome args` por `session.prompt` (ipc-methods.md). Nenhum formato de CLI atravessa o protocolo.
- Claude Code e ACP: o texto segue como prompt e a própria CLI o interpreta.
- Codex: o adaptador guarda o mapa `nome → path` das skills listadas. Se o `nome` de `/nome args` estiver no mapa, envia ao `turn/start` o item `{"type":"skill","name":…,"path":…}` seguido de um item `text` com `args` (omitido se vazio). Se não estiver, envia o texto como veio. (Formato dos itens **a confirmar com o `codex app-server` ao vivo**.)

## 3. Adaptadores (daemon <-> CLI)
Cada adaptador lança a CLI real, mantém um processo vivo por sessão com entrada em fila, traduz o canal estruturado dela para o contrato e declara suas capacidades.

Capacidades por adaptador (a GUI se ajusta): `interactive_permissions`, `resume`, `interrupt`, `streaming_deltas`. CLIs do MVP: `claude`, `codex`, `opencode`, `antigravity`.

| Adaptador | Canal | Observações |
|---|---|---|
| Claude Code | stream-json do processo `claude` | Em Rust: reimplementar o protocolo ou sidecar Node com o Agent SDK; decidir no spike. Permissões por `--permission-prompt-tool stdio` (`control_request` `can_use_tool` → `control_response`). Com `allow_all`, o adaptador auto-aprova `can_use_tool` sem pedir à GUI, **exceto `AskUserQuestion`**; se o envio da auto-aprovação falhar, o pedido segue à GUI como `permission_requested`. `set_permission_mode` envia `default` à CLI (o modo `allow_all` é local ao adaptador). **`AskUserQuestion` nunca vira `permission_requested`**: o adaptador lê `questions` (`header`, `question`, `options`, `multiSelect`) e emite `question_requested`, guardando o input original em mapa próprio; a resposta vem por `question.respond` e só então sai o `updatedInput.answers` (texto montado pela Luna, ipc-methods.md). Se o `input` não tiver perguntas válidas (ou se dois textos de pergunta forem iguais, já que `answers` é indexado pelo texto), o adaptador responde `deny` sozinho e emite `raw`, sem evento de pergunta. Cancelamento pela CLI (`control_cancel_request`) emite `question_resolved` com `cancelled` |
| Codex | `codex app-server` (JSON-RPC stdio) | Aprovações: `accept`, `acceptForSession`, `decline`, `cancel` (vistas no Orca); protocolo oficial a ler |
| OpenCode | ACP (`opencode acp`), validado no spike | Usa o adaptador ACP genérico. No Windows, resolver o binário real e não o atalho `.cmd` do npm |
| Antigravity (`antigravity`) | ACP v1 (`agy acp`) | Substitui o Gemini CLI. Binário `agy`, argumento `acp`; no Windows, resolver o binário real. Login: `agy acp --login`, feito pela própria CLI (o daemon não guarda credenciais). Validado ao vivo com modelo, effort, permissão e retomada; 4 fixtures reais em `acp/antigravity-1.5.21` (`stream`, `permission-approve`, `permission-deny`, `resume`). Falta fixture real para o sinal de não autenticada (`-32012`) |
| ACP genérico | JSON-RPC por stdio | `initialize`, `session/new`, `session/load`, `session/resume`, `session/prompt`, `session/request_permission`, `session/set_config_option`, `session/list`, `session/close`. Reutilizável para outras CLIs |

CLI não instalada: se o programa não existir (`NotFound` ao lançar), o daemon responde o erro tipado `cli_not_installed` (`-32008`, ipc-methods.md), **implementado** e coberto por teste de daemon. Nunca instala a CLI.

CLI instalada mas **não autenticada**: erro tipado `cli_not_authenticated` (`-32012`), distinto de `cli_not_installed`. O adaptador a detecta (sinal de autenticação exigida da CLI; formato exato por CLI **a confirmar** com fixture real) e o erro leva `data.hint` com o comando de login da própria CLI (Antigravity: `agy acp --login`). O daemon não executa o login, não guarda credenciais e não tenta de novo sozinho.

### Modelos (`models.list` e `session.set_model`)
Cada adaptador é a **única fonte** da lista; não há lista fixa de reserva, e a UI não descobre modelos por conta própria. Falha na consulta vira erro (`-32011`), nunca lista inventada.

| Adaptador | Origem da lista | Troca de modelo |
|---|---|---|
| OpenCode (ACP) | `configOptions` com `category: "model"` na resposta de `session/new` | `session/set_config_option` |
| Antigravity (ACP, `agy`) | `configOptions` de `id: "model"` na resposta de `session/new` (confirmado na fixture `antigravity-1.5.21`). O bloco legado `models` (ids com o nível embutido) é **ignorado** | `session/set_config_option` com `configId: "model"` (`Translator::model_request`, implementado e usado no `start`) |
| Codex | `model/list` do `codex app-server`, descartando os modelos `hidden`. Não ler `models_cache.json` | pelo app-server (mecanismo a especificar na spec do adaptador) |
| Claude Code | Aliases oficiais **fixos**: `default`, `best`, `sonnet`, `opus`, `haiku`, `sonnet[1m]`, `opus[1m]` (**a verificar** contra a documentação/versão atual do `claude`) | flag/controle do `claude` (a especificar) |

- `effort` é por modelo: `efforts[]` vem do adaptador; vazio = modelo sem effort. Origem por adaptador:

| Adaptador | Origem de `efforts[]` |
|---|---|
| Antigravity (ACP) | `configOptions` de `id: "thought_level"` (`category: "thought_level"`), valores `low`, `medium`, `high`, `xhigh` (os que a CLI anunciar). Aplicado por `session/set_config_option` com `configId: "thought_level"` (`Translator::effort_request`, implementado e usado no `start`) |
| OpenCode (ACP) | `configOptions` com `category: "thought_level"`, se anunciado; sem ele, vazio (a confirmar com fixture) |
| Codex | `supportedReasoningEfforts` de cada modelo em `model/list` |
| Claude Code | **a verificar** (aliases fixos; níveis por alias não confirmados) |

- **Modos do Antigravity** (`configOptions` de modo): `default`, `accept-edits`, `auto`, `plan`. Não fazem parte de `models.list`; o mapeamento para o `permission_mode` da Luna (`ask`/`allow_all`) e o mecanismo de `session.set_permission_mode` por CLI estão em aberto.
- **Modelo ignorado no ACP (corrigido):** o adaptador descartava o `configOptions` de `session/new` e nunca enviava o modelo escolhido. Agora o `start` envia `session/set_config_option` para `model` e `thought_level` quando pedidos; valor fora das `options` é erro explícito.
- `thought_level` é uma opção da sessão, não de um modelo: o adaptador repete a mesma lista de `efforts` em cada modelo.
- Consulta sob demanda, limite de ~10 s; cache de sucesso no daemon **só por CLI** (o `cwd` da sondagem não faz parte da chave), até `refresh`, novo login ou reinício.

## 4. Testes dos adaptadores
Cada adaptador tem testes com saídas reais gravadas por versão da CLI (fixtures). Existentes hoje: OpenCode 1.19.6 (3 cenários) e Antigravity 1.5.21 (4 cenários: `stream`, `permission-approve`, `permission-deny`, `resume`), em `luna-adapters/tests/fixtures/acp/`. Claude Code e Codex ainda só têm payloads sintéticos. Uma mudança de formato aparece como teste falhando, não como erro para o usuário.
