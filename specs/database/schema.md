# Banco de dados (SQLite)

Um arquivo por usuário, no diretório de dados do app. Quem acessa o banco é só o daemon (`luna-core`); a UI e o `luna run` usam o IPC. Estado: `workspace`, `session`, `session_event`, `message`, `message_fts` e `setting` **implementados** no SQLite (`luna-core::db`).

| Tabela | Campos principais | Uso |
|---|---|---|
| `workspace` | id (`w1`...), path (único, absoluto e normalizado), name, state (`open`/`closed`), position, active_session_id (nulo), history_enabled (padrão `true`), created_at, last_opened_at, closed_at (nulo) | Projeto aberto por pasta. Independe das sessões |
| `session` | id (`s1`...), workspace_id, cli (`claude`/`codex`/`opencode`/`antigravity`), cli_session_id, cwd, worktree_path (nulo), title (nulo), model (nulo), effort (nulo), permission_mode (`ask`/`allow_all`, padrão `allow_all`), previous_session_id (nulo), position, created_at, closed_at (nulo) | Sessão (uma aba) e referência para retomar pela CLI |
| `session_event` | session_id, seq (PK: session_id + seq), type, payload (JSON mascarado), created_at | Só os eventos **finais** do contrato (protocol.md, "Persistência e `seq`"): base do `events.subscribe` após reiniciar o daemon. `message_delta` e `raw` não são gravados |
| `message` | rowid, session_id, message_id, role, content (mascarado), created_at | Histórico estruturado, derivado de `session_event` (`message_final` de `user` e `assistant`) |
| `message_fts` | índice FTS5 sobre `message(content)` | Base do `history.search` |
| `permission_rule` | id, workspace_id, cli, padrão, decisão | Regras salvas por projeto |
| `setting` | chave, valor | Configurações. Chave `active_workspace_id`: workspace ativo (um só) |

## Workspace
- Identidade é a **pasta**: `path` é único após normalização (absoluto, separadores e caixa conforme o sistema de arquivos). `workspace.open` na mesma pasta reutiliza a linha.
- `state = open` até uma ação explícita do usuário (`workspace.close`). Fechar **não apaga** nada: sessões e histórico ficam, e reabrir a pasta traz tudo de volta.
- `position`: ordem entre os abertos na sidebar. `active_session_id`: aba selecionada nele. O projeto ativo é `setting.active_workspace_id`.
- Substitui a coluna `layout (JSON)` do rascunho anterior: layout é só ordem e seleção, agora em colunas.

## Sessão
- `id` é persistente e estável entre reinícios (o contador continua do maior id). `cli_session_id` é a referência da CLI usada por `session.resume`.
- `position`: ordem da aba dentro do workspace.
- `title`: título da aba, do daemon (nulo = "Nova conversa" na UI). Automático a partir do 1º prompt; `session.rename` o substitui.
- `model`/`effort`: últimos valores aplicados por `session.set_model` (ids de `models.list`); nulo = padrão da CLI. São da **sessão**, não preferência global.
- `permission_mode`: modo de permissão da sessão (`ask` ou `allow_all`), gravado no daemon por `session.create`/`session.set_permission_mode`; nunca nulo. A sessão nova começa em `allow_all` (padrão quando `session.create` não traz `permission_mode`; o `+` do cabeçalho usa o mesmo padrão); um valor explícito prevalece. No plano B, reaplica o modo da sessão substituída (`previous_session_id`). Não vai ao `prefs.json`.
- `previous_session_id`: sessão anterior substituída quando a CLI não conseguiu retomar (plano B de `session.resume`). A anterior recebe `closed_at`, mantém `session_event` e é lida apenas pelo histórico. A nova **herda** `title`, `model` e `effort` da sessão substituída e **reaplica** o `permission_mode` dela (se a CLI recusar `model`/`effort`, nasce no padrão da CLI com aviso). Retomada nativa **não** cria linha nova: reaproveita a sessão e acrescenta `session_resumed`.
- `closed_at` é preenchido **só** por `session.close`. Sessão com `closed_at` nulo é restaurada; ao carregar o banco, todas começam `inactive` (o estado `active` existe apenas em memória, enquanto há processo). `workspace.close` não preenche `closed_at`.
- `session.close` mantém as mensagens gravadas (busca no histórico continua achando).

## Eventos de sessão (`session_event`)
- Cada evento **final** emitido para uma sessão (`session_started`, `session_resumed`, `message_final`, `tool_*`, `permission_*`, `question_*`, `status`, `turn_finished`) é gravado com o mesmo `seq` que o assinante recebe, **antes** da entrega. `message_delta` e `raw` ficam só em memória e não têm `seq`; por isso o contador é um só, o do banco: o daemon o incrementa ao gravar e a memória não tem numeração própria. `seq` é por sessão, sem lacunas, e continua após reiniciar o daemon (maior `seq` + 1).
- `message_final` é a mensagem consolidada: o daemon a monta dos deltas se o adaptador não a emitir.
- Mensagem do usuário recusada pela CLI (`-32003`, ver ipc-methods.md, `session.prompt`) continua gravada como `message_final` (role `user`), sem turno correspondente: aparece no histórico e na projeção `message`.
- O `payload` passa pelo mascaramento de segredos antes de gravar (business-rules.md). Se o usuário desligar o histórico do projeto, os eventos dele não são gravados (o replay volta a ser só em memória).
- **Limite e rotação:** 50.000 eventos por sessão. Ao ultrapassar, o daemon apaga os mais antigos (menores `seq`), em lote, até voltar ao limite; `first_seq` de `events.subscribe` passa a ser o menor `seq` restante e `truncated` é `true` para quem pede antes dele. A rotação nunca cria lacuna no meio. Sem rotação por idade na v1.
- Índice: PK `(session_id, seq)`. `session.close` **não** apaga os eventos (o histórico permanece, como as mensagens).
- `message`/`message_fts` são projeção de `session_event` (eventos `message_final` de `user` e `assistant`); a rotação dos eventos não apaga `message`.

## Cache de modelos
Não vai ao banco. A lista de `models.list` fica só em memória no daemon, **por CLI** (o `cwd` não entra na chave), até `refresh`, novo login ou reinício. A sessão de sondagem de `models.list` também não é gravada (nem `session`, nem `session_event`).

## Regras
- O ADE guarda só a referência da sessão da CLI (`cli_session_id`), não a conversa completa da CLI.
- O histórico (`session_event` e `message`) passa pelo mascaramento de segredos antes de gravar (ver business-rules.md).
- Credenciais e tokens das CLIs nunca entram neste banco.
- Gravações de `workspace`, `session` e `session_event` são concluídas antes de o IPC responder (ipc-methods.md, garantias).
