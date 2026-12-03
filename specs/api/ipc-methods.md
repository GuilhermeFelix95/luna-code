# IPC: métodos e notificações (v2)

Contrato entre o daemon (`luna`) e os clientes (`luna-app`, `luna run`). O transporte está em
[protocol.md](protocol.md); os eventos, na seção 2 de lá. Os tipos Rust deste contrato estão em
`luna_protocol::api`, e o cliente tipado em `luna_ipc::Client`.

## Convenções
- JSON-RPC 2.0, **uma mensagem por linha**, UTF-8. Tamanho máximo de uma linha: **8 MiB**; acima disso o daemon responde `-32600` e fecha a conexão.
- `params` é sempre um objeto (parâmetros nomeados). Campos desconhecidos são **ignorados** (compatibilidade futura); campo ausente ou de tipo errado gera `-32602` com a mensagem dizendo qual.
- O `id` da requisição (número ou texto) é devolvido igual na resposta.
- Versão do contrato: `PROTOCOL_VERSION = 2`. Mudança incompatível incrementa o número; adicionar um tipo de evento não é incompatível (protocol.md, seção 2). v2: `permission.respond` perde `answers`; novo `question.respond` e `pending_question` em `SessionInfo`; `AskUserQuestion` deixa de ser permissão.
- Nomes de métodos: `área.ação`, em minúsculas. Nomes de eventos e valores de enumeração: `snake_case`.
- As requisições de **uma mesma conexão são atendidas em ordem**; conexões diferentes são independentes. Um cliente que precisa de concorrência abre outra conexão.
- Uma linha que não é JSON recebe `-32700`; JSON que não é uma requisição, `-32601`/`-32600`. Em ambos os casos a conexão continua utilizável (só a linha acima de 8 MiB ou não UTF-8 a encerra).

## Métodos

### `daemon.hello`
Primeira chamada de todo cliente: confere a versão do contrato.
- Params: `{ client_name: string, client_version: string, protocol_version: u32 }`
- Result: `{ protocol_version: u32, daemon_version: string, pid: u32, sessions: u32 }`
- Erro `-32010` se `protocol_version` for diferente da do daemon (igualdade estrita). O daemon pode ser mais velho ou mais novo que a UI, pois é iniciado sozinho.

### `daemon.shutdown`
- Params: `{}` · Result: `{ ok: true }`
- Responde, fecha todas as sessões (matando as CLIs filhas), entrega `session.closed` aos assinantes (até 5 s), fecha as conexões, libera o endpoint e encerra o processo.

### `session.create`
- Params: `{ cli: string, cwd: string, workspace_id?: string, model?: string, effort?: string, permission_mode?: string, worktree?: bool }`. `cli` ∈ `claude`, `codex`, `opencode`, `antigravity` (a lista cresce com os adaptadores; `gemini` foi substituída por `antigravity` e passa a dar `-32002`). `cwd` deve ser um caminho absoluto de uma pasta existente. `worktree: true` cria um worktree Git em `<repo>/.luna/worktrees/<session_id>` (branch `luna/<session_id>`); se `cwd` não for repositório Git, roda normalmente em `cwd` com `worktree_path: null`.
- `workspace_id`: workspace ao qual a sessão pertence; deve estar `open`. Se ausente, o daemon usa o workspace cujo caminho é `cwd`, abrindo-o (como `workspace.open`) se necessário.
- `model`/`effort` (ids de `models.list`): aplicados já na criação (ACP: `session/set_config_option` logo após `session/new`). Ausentes = padrão da CLI. Valor fora das opções que a CLI anuncia dá erro explícito, não é ignorado em silêncio.
- `permission_mode` ∈ `ask` (perguntar na GUI) ou `allow_all` ("Permitir tudo"). **Ausente, o daemon usa o padrão `allow_all` ("Permitir tudo")** (no plano B de `session.resume`, a sessão nova reaplica o modo da sessão substituída). O modo vale **por sessão** e é gravado nela (database/schema.md).
- Result: `{ session_id: string, session_ref: string, cli: string, cwd: string, workspace_id: string, worktree_path: string | null }`
- `session_id` é do daemon (`s1`, `s2`...) e é **persistente**: sobrevive a reinícios do daemon (o contador continua do maior id gravado). `session_ref` é a referência da sessão **na CLI**, guardada para retomar depois.
- Erros: `-32602` (cwd inválido), `-32002` (CLI desconhecida), `-32008` (CLI não instalada), `-32012` (CLI não autenticada), `-32009` (workspace desconhecido ou fechado), `-32003` (a CLI iniciou, mas o handshake ou a operação falhou; `data.stderr` traz as últimas linhas do stderr dela).

### `session.resume`
- Params: `{ cli: string, cwd: string, session_ref: string }` · Result: `{ session_id, session_ref, cli, cwd, workspace_id, worktree_path: string | null, previous_session_id: string | null }` (`previous_session_id` é `null` quando a conversa foi retomada; ver plano B abaixo).
- **Idempotente:** se já houver uma sessão ativa com o mesmo `cli` e `session_ref`, devolve a existente em vez de criar outra.
- Se existir uma sessão `inactive` gravada com o mesmo `cli` e `session_ref`, ela é **reativada com o mesmo `session_id`**, `workspace_id` e posição (não nasce outra). É assim que o cliente restaura as sessões depois de reiniciar o daemon (business-rules.md).
- **Retomada nativa:** o daemon pede à CLI que retome pelo `session_ref` (mesmo contexto, mesma aba, mesmo `session_id`) e, se conseguir, acrescenta `session_resumed` ao fim do log da sessão. `session_started` não se repete.
- **Plano B (a CLI não consegue retomar a conversa), automático:** o daemon não pede confirmação ao cliente nem ao usuário. Referência: o Orca faz o mesmo (fallback automático para sessão nova, sem confirmação, reaproveitando os argumentos de lançamento originais; https://orca.dev/docs/agents/hibernation). Acontece só quando a CLI não suporta retomar ou rejeita o `session_ref` (a distinção por CLI está **a verificar** com fixture real). O daemon então cria uma **sessão nova ligada à anterior**: novo `session_id` e novo `session_ref`, mesmo workspace, `cli` e `cwd`, **na mesma posição da aba** (substitui o `session_id` antigo em `session_order` e em `active_session_id`), **reaplicando da sessão substituída** `title`, `model`, `effort` e `permission_mode` (se a CLI recusar o `model` ou `effort` anterior, a sessão nasce com `model`/`effort` no padrão da CLI, sem falhar o plano B). `previous_session_id` guarda o id da sessão antiga, que recebe `closed_at` (sai de `session.list`), mas **mantém o histórico**, legível por `events.subscribe` enquanto uma sessão não encerrada a referenciar. O result traz `previous_session_id` preenchido.
- **Outras falhas** (CLI ausente `-32008`, sem login `-32012`, handshake ou erro transitório `-32003`): **nunca ativam o plano B**; a sessão **continua `inactive`** e o erro é devolvido. Chamar `session.resume` de novo é a opção "reiniciar" da UI.
- **Quem chama e quando:** o daemon nunca retoma sozinho. Na inicialização o cliente chama `session.resume` das sessões `inactive` do **workspace ativo**; as dos demais workspaces só quando o usuário os abre ou seleciona (`workspace.open` ou troca de workspace ativo). Ver business-rules.md.
- Erros: os de `session.create`, mais `-32003` se a CLI não suportar retomar.

### `session.list`
- Params: `{ workspace_id?: string }` (filtra; ausente = todas as sessões não encerradas por `session.close`)
- Result: `{ sessions: [SessionInfo] }`, em que
  `SessionInfo = { session_id, workspace_id, cli, cwd, worktree_path: string | null, session_ref, state, status, position: u32, title: string | null, model: string | null, effort: string | null, permission_mode: "ask" | "allow_all", previous_session_id: string | null, last_seq: u64, turn_active: bool, pending_permission: { id, tool, detail } | null, pending_question: { id, questions: [Question] } | null }`
  - `pending_permission` / `pending_question`: pedido de permissão ou pergunta `AskUserQuestion` aguardando resposta (`null` = nenhum). `questions` tem o formato de `question_requested` (protocol.md, seção 2). Limpo por `question_resolved`, `permission_resolved`, fim de turno, `status` `error` (só `pending_question`), `session.close` e `workspace.close`.
  - `state`: `"active"` (CLI viva) ou `"inactive"` (gravada no banco, sem processo: após reiniciar o daemon, após `workspace.close` ou após falha de `session.resume`). Sessão `inactive` só aceita `session.resume`, `session.close`, `events.subscribe` (histórico gravado) e `session.list`; as demais operações dão `-32001`.
  - `status`: último `status` emitido: `working`, `waiting_permission`, `idle` ou `error`. Em sessão `inactive`, `null`.
  - `position`: ordem da aba no workspace (0 = primeira). `model`/`effort`: últimos valores aplicados por `session.set_model` (ids de `models.list`); `null` = padrão da CLI. `permission_mode`: modo de permissão da sessão (ver `session.set_permission_mode`); nunca `null`.
  - `title`: título da aba, **do daemon**. `null` = ainda sem título (a UI mostra "Nova conversa"). Na primeira `session.prompt` de uma sessão sem título, o daemon o define a partir do prompt (espaços colapsados, truncado em 60 caracteres); `session.rename` o substitui e passa a valer sobre o automático.
  - `previous_session_id`: sessão anterior substituída pelo plano B de `session.resume`; `null` na maioria.

### `session.prompt`
- Params: `{ session_id: string, text: string }` · Result: `{ ok: true }`
- Retorna assim que a CLI aceita o prompt; o andamento vem pelos eventos.
- A mensagem do usuário é gravada no log (`message_final`, `role: user`) **antes** de a CLI receber o prompt. Se a CLI recusar (`-32003`), a mensagem **permanece** no log e no histórico, sem `status: working` nem `turn_finished` para ela; `turn_active` volta a `false` e a sessão aceita outro prompt. O título automático, se a sessão ainda não tinha, também fica. Reenviar o mesmo texto gera outra mensagem.
- Erros: `-32001` (sessão desconhecida), `-32005` (já existe um turno em andamento nessa sessão; um prompt por vez), `-32003` (a CLI recusou ou falhou; a mensagem fica no log, ver acima).

### `session.interrupt`
- Params: `{ session_id }` · Result: `{ ok: true }` · Erro `-32001`.

### `session.set_model`
- Params: `{ session_id: string, model: string, effort?: string }` · Result: `{ ok: true }`
- `model` deve ser um `id` de `models.list` para a CLI da sessão; `effort`, se enviado, deve estar em `efforts` desse modelo (modelo sem `efforts` não aceita `effort`). Sem `effort`, nenhum nível é enviado e vale o padrão da CLI.
- Vale para o **próximo turno**; com turno em andamento, `-32005`. O adaptador aplica pelo canal da CLI (ACP: `session/set_config_option`) e o daemon grava `model` e `effort` na sessão.
- **Troca para modelo que não suporta o effort atual** (o `effort` gravado não está em `efforts` do modelo novo, ou o modelo novo não tem `efforts`): o daemon **descarta o effort** (`effort = null`, padrão do modelo novo; nenhum nível é enviado). Só vale um effort enviado explicitamente na mesma chamada. Decidido; não há "nível mais próximo".
- Erros: `-32001`, `-32602` (modelo ou effort fora da lista da CLI), `-32005`, `-32003` (a CLI recusou ou falhou).

### `session.set_permission_mode`
- Params: `{ session_id: string, mode: string }`, com `mode` ∈ `ask`, `allow_all` · Result: `{ ok: true }`
- Grava `permission_mode` na sessão antes de responder e o adaptador aplica pelo canal da CLI. No Claude Code, a CLI roda sempre em `default` e `allow_all` é local ao adaptador (ver protocol.md). **Mecanismo de ACP/Codex a especificar.** Com turno em andamento, `-32005`. Vale também em sessão `inactive` (só grava; vale ao retomar). Erros: `-32001`, `-32602`, `-32005`, `-32003`.

### `session.rename`
- Params: `{ session_id: string, title: string }` · Result: `{ ok: true }`
- `title` não vazio após remover espaços das pontas, até 200 caracteres (`-32602` caso contrário). Grava `session.title` antes de responder. Vale também em sessão `inactive`. Erro `-32001`.

### `session.close`
- Params: `{ session_id }` · Result: `{ ok: true }` · Erro `-32001`.
- Encerra a CLI e **encerra a sessão**: ela sai de `session.list` e não é mais restaurada, mas o histórico gravado permanece (business-rules.md). Se a sessão usava worktree e ele estiver limpo (sem alterações pendentes), o daemon o remove; caso contrário, preserva. Os assinantes recebem a notificação `session.closed`.

### `session.clear`
- Params: `{ session_id }` · Result: `{ session_ref: string }`.
- Limpa o histórico persistido (`session_event` e `message`) e o buffer em memória da sessão, encerra o processo atual da CLI e inicia um novo processo da mesma CLI na **mesma aba** (`session_id`, `workspace_id`, `title`, `model`, `effort`, `permission_mode` e `worktree_path` preservados), atualizando `cli_session_id` (`session_ref`). Emite `session.changed` (`kind: "cleared"`).
- Erros: `-32001` (sessão desconhecida/inativa), `-32005` (turno em andamento), `-32003` (falha ao reiniciar CLI).

### `permission.respond`
- Params: `{ session_id, id: string, decision }`, com `decision` ∈ `approve`, `approve_session`, `deny`, `cancel`. O `id` é o do evento `permission_requested`.
- `AskUserQuestion` **não** passa por aqui: chega como `question_requested` e é respondido por `question.respond`. Um `id` de pergunta recebe `-32004`, e a decisão nunca vira `allow` para ela.
- Result: `{ ok: true }`
- Erros: `-32001`, `-32004` (pedido inexistente ou já respondido), `-32006` (a CLI não ofereceu uma opção compatível com a decisão; o pedido continua pendente).
- Responder duas vezes ao mesmo pedido: a segunda recebe `-32004`.

### `question.respond`
- Params: `{ session_id, id: string, outcome, answers?: [QuestionAnswer] }`, com `outcome` ∈ `answered`, `dismissed` e `QuestionAnswer = { selected: [u32], other?: string | null }`. O `id` é o do evento `question_requested`.
- `outcome: "answered"`: uma entrada em `answers` **por pergunta, na mesma ordem** de `questions`. `selected` são **índices** (base 0) em `options` da pergunta. `other` é o texto de "Outro...", ou ausente/`null`.
- **Validação antes de qualquer envio à CLI** (falha = `-32602` e a pergunta **segue pendente**):
  - quantidade de `answers` diferente do número de perguntas;
  - índice fora de `options`, ou repetido em `selected`;
  - pergunta de seleção única (`multi_select: false`): no máximo **uma** escolha entre a opção e `other`;
  - resposta sem nenhuma escolha (`selected` vazio e `other` ausente);
  - `other` presente mas vazio ou só com espaços.
- **Texto enviado à CLI** (fixado pela Luna; igual ao que o seletor sempre montou): seleção única = rótulo da opção ou o texto de "Outro..." aparado. Múltipla escolha = rótulos escolhidos, na ordem das opções, unidos por `, `, com o texto de "Outro..." aparado no fim. Cada pergunta vira `answers[texto da pergunta]` no `updatedInput` de `AskUserQuestion`. Nenhum rótulo é cortado.
- `outcome: "dismissed"`: `answers` ausente ou vazio (`-32602` caso contrário). A CLI recebe recusa e o turno segue.
- Result: `{ ok: true }`
- Erros: `-32001`; `-32004` (pergunta inexistente ou já respondida; também para um `id` de `permission_requested`); `-32602` (resposta inválida, ver acima); `-32006` (o adaptador da sessão não suporta perguntas; nada muda); `-32003` (a CLI recusou ou falhou ao receber a resposta).
- **Falha `-32003`:** o adaptador Claude já descartou o `id` antes de enviar, então a pergunta **não pode mais ser respondida**: uma nova chamada com o mesmo `id` recebe `-32004`. O daemon não reabre a pergunta. `pending_question` segue preenchido em `session.list` até a sessão entrar em `status` `error` ou o turno terminar (`turn_finished`), quando é limpo.
- Responder duas vezes à mesma pergunta: a segunda recebe `-32004`.
- **`luna run` (CLI headless):** responde `dismissed` a todo `question_requested`, em qualquer `--permission` (`approve`, `deny`, `ask`), e segue o turno. Não aborta o run. As demais permissões seguem a política (`ask` pergunta no terminal).

### `permission_rule.list`
- Params: `{ workspace_id: string, cli?: string }` · Result: `{ rules: [PermissionRuleInfo] }`, em que `PermissionRuleInfo = { id: string, workspace_id: string, cli: string, pattern: string, decision: "approve" | "deny" }`.
- Erro `-32009` se o workspace não existir.

### `permission_rule.create`
- Params: `{ workspace_id: string, cli: string, pattern: string, decision: "approve" | "deny" }` (`pattern` não vazio após aparar espaços).
- Result: `{ rule: PermissionRuleInfo }`.
- O `pattern` aceita nome exato de ferramenta (ex.: `edit`), curingas `*`/`?` (ex.: `mcp__*`) ou `ferramenta:detalhe` (ex.: `bash:git status*`). Quando uma sessão em `ask` recebe `permission_requested` compatível, o daemon aplica a decisão automaticamente sem emitir pedido pendente.
- Erros: `-32009` (workspace desconhecido), `-32002` (CLI desconhecida), `-32602` (parâmetros inválidos).

### `permission_rule.delete`
- Params: `{ id: string }` · Result: `{ ok: true }`. Erro `-32004` se a regra não existir.

### `events.subscribe`
- Params: `{ session_id: string, from?: u64 }` (`from` padrão 0: tudo o que o daemon guarda **no banco**, inclusive de sessão `inactive` e depois de reiniciar o daemon). `seq`, `from`, `first_seq` e `last_seq` referem-se ao log **persistido** (protocol.md, "Persistência e `seq`"). Aceita também a sessão substituída pelo plano B de `session.resume` (somente leitura).
- Result: `{ replaying: u64, first_seq: u64, last_seq: u64, truncated: bool }`
- A resposta **sempre chega antes** da primeira notificação `event`. Depois dela o daemon envia a notificação `event` para cada evento persistido com `seq > from` (o histórico) e segue ao vivo, **sem lacunas e sem duplicatas** nos persistidos. Os voláteis (`message_delta`, `raw`) chegam ao vivo com `seq: null`; se há mensagem em andamento, o acumulado dela vem como um `message_delta` logo após o histórico.
- `truncated: true` quando `from + 1 < first_seq`: o histórico antigo já foi descartado pela rotação (limite de 50.000 eventos por sessão; database/schema.md); o cliente recebe a partir de `first_seq`.
- Erros: `-32001`, `-32007` (esta conexão já assina essa sessão).
- Assinatura vale para a conexão e termina quando ela fecha, na `events.unsubscribe` ou na `events.lagged`. Depois de `events.lagged`, reassinar na mesma conexão é aceito de imediato, sem `-32007`.

### `events.unsubscribe`
- Params: `{ session_id }` · Result: `{ ok: true }` (também quando não havia assinatura).

### `state.subscribe`
- Params: `{}` · Result: `{ ok: true }`.
- Inscreve a conexão atual para receber notificações globais `workspace.changed` e `session.changed` (sincronização multi-cliente).

### `models.list`
- Params: `{ cli: string, cwd?: string, refresh?: bool }` (`refresh: true` ignora o cache do daemon e consulta a CLI de novo). O cache é **só por CLI**: `cwd` não entra na chave (uma lista em cache vale para qualquer `cwd`). `cwd`, se enviado, é um caminho absoluto de uma pasta existente (`-32602` caso contrário) e é a pasta da sessão de sondagem. **Sem `cwd`**, o daemon usa uma **pasta temporária neutra** (criada por ele, fora de qualquer workspace e removida depois).
- A consulta abre uma **sessão de sondagem** na CLI (ACP: `session/new`), lê as opções e a **descarta logo** (`session/close` ou encerra o processo). Ela não recebe `session_id`, não aparece em `session.list`, não grava no banco nem gera eventos, e não vira workspace.
- Result: `{ models: [ModelInfo] }`, em que `ModelInfo = { id: string, name: string, default: bool, efforts: [string] }`.
  - `id`: identificador que a CLI aceita; é o que `session.set_model` recebe e o que a UI guarda. `name`: rótulo para exibir, vindo do adaptador (a UI trunca). No máximo um modelo com `default: true`. `efforts`: níveis aceitos por **esse** modelo, em ordem crescente; **vazio = o modelo não tem effort**.
- A **fonte** de cada CLI é o adaptador (protocol.md, seção 3). A UI nunca descobre modelos sozinha e o daemon não inventa lista de reserva: se a consulta falhar, o resultado é erro, não uma lista fixa.
- Consulta sob demanda, com limite de ~10 s. O **sucesso** fica em cache no daemon, **só por CLI**, até `refresh: true`, novo login ou reinício do daemon; falha não é guardada.
- Erros: `-32002`, `-32008` (CLI não instalada), `-32012` (CLI não autenticada), `-32011` (consulta falhou ou estourou o limite; `data.reason` = `timeout` ou `failed`, e `data.stderr` quando houver).

### `workspace.open`
- Params: `{ path: string }` (caminho absoluto de uma pasta existente) · Result: `{ workspace: WorkspaceInfo }`
- `WorkspaceInfo = { workspace_id: string, path: string, name: string, state: "open" | "closed", position: u32, active: bool, active_session_id: string | null, history_enabled: bool }`. `workspace_id` é persistente (`w1`, `w2`...); `name` é o nome da pasta.
- **Idempotente por pasta** (caminho comparado normalizado): se já houver workspace para a pasta, devolve-o; se estava `closed`, reabre-o com o histórico e as sessões que tinha (como `inactive`), no fim da ordem. Abrir também **torna o workspace ativo**.
- Erros: `-32602` (caminho inválido ou não é pasta).

### `workspace.list`
- Params: `{ include_closed?: bool }` (padrão `false`) · Result: `{ workspaces: [WorkspaceInfo], active_workspace_id: string | null }`. Abertos por `position`; depois, se pedidos, os fechados por último uso.

### `workspace.update`
- Params: `{ workspace_id, active?: true, position?: u32, active_session_id?: string | null, session_order?: [string], history_enabled?: bool }`, com ao menos um campo além de `workspace_id`.
- Grava a organização que a UI restaura: `active: true` torna este o workspace ativo (o anterior deixa de ser); `position` reordena entre os abertos; `active_session_id` é a aba selecionada nele (sessão dele ou `null`); `session_order` é a lista completa dos `session_id` das abas, em ordem (exatamente as sessões não encerradas do workspace); `history_enabled` liga ou desliga a gravação de novos eventos no SQLite para as sessões do projeto (não apaga eventos já gravados; quando desligado, o replay fica apenas em memória).
- Result: `{ workspace: WorkspaceInfo }` · Erros: `-32009`, `-32001` (sessão desconhecida em `active_session_id` ou `session_order`), `-32602`.

### `workspace.close`
- Params: `{ workspace_id }` · Result: `{ ok: true }` · Erro `-32009`.
- Ação **explícita** do usuário e o único jeito de um workspace deixar de estar aberto. Encerra as CLIs das sessões ativas dele (cada assinante recebe `session.closed`; as sessões ficam `inactive` no banco), marca `state: "closed"` e **preserva o histórico**. Se era o ativo, passa a ser o aberto anterior na ordem (ou `null`).

### `history.search`
- Params: `{ query: string, workspace_id?: string, cli?: string, limit?: u32, offset?: u32 }`. `query` não vazio após aparar espaços (`-32602` caso contrário). `limit` padrão `20` (máximo `100`).
- Result: `{ hits: [HistoryHit], total: u64 }`, em que `HistoryHit = { session_id, workspace_id, cli, session_title: string | null, message_id, role, snippet: string, created_at: i64 }`.
- Busca via FTS5 sobre `message` (`message_final` de `user` e `assistant`, já mascaradas), em workspaces abertos ou fechados (filtrável por `workspace_id` e `cli`). A rotação de `session_event` não apaga `message`.

## Notificações (daemon → cliente, sem `id`)

| Método | Params | Quando |
|---|---|---|
| `event` | `{ session_id, seq: u64 or null, event }` | Cada evento do contrato (protocol.md, seção 2). `seq` é `null` nos eventos só em memória (`message_delta`, `raw`) |
| `session.closed` | `{ session_id }` | A CLI da sessão foi encerrada (`session.close`, `workspace.close` ou `daemon.shutdown`). Após `workspace.close` e `daemon.shutdown` a sessão continua gravada como `inactive` |
| `events.lagged` | `{ session_id, last_seq }` | O cliente consumiu devagar demais e perdeu eventos. A assinatura termina; o cliente reassina com `from = último seq recebido` |
| `workspace.changed` | `{ kind, workspace_id }` | Workspace aberto (`opened`), atualizado (`updated`) ou fechado (`closed`), para sincronizar outros clientes conectados após `daemon.hello` |
| `session.changed` | `{ kind, session_id, workspace_id }` | Sessão criada (`created`), retomada (`resumed`), atualizada (`updated`: modelo, permissão, título) ou encerrada (`closed`), para sincronizar outros clientes após `daemon.hello` |

## Garantias de ordem e consistência
- Os eventos **persistidos** de uma sessão têm `seq` crescente **sem lacunas**, a partir de 1. O `seq` 1 é sempre `session_started` (uma vez por sessão; a retomada acrescenta `session_resumed` no fim do log). O `seq` **continua após reiniciar o daemon** (próximo = maior `seq` gravado + 1). A rotação só remove eventos do início, então a sequência restante é contígua. `message_delta` e `raw` não têm `seq` (`null`).
- Um assinante recebe os eventos na ordem do `seq` (os voláteis, na ordem de chegada entre os persistidos). Reanexar com `from` entrega exatamente o que faltou **dos persistidos**; o texto parcial de uma mensagem em andamento é reenviado como um único `message_delta`.
- Um turno começa com `status: working` e termina com `turn_finished` seguido de `status: idle`. Há no máximo um turno por vez por sessão.
- Todo `permission_requested` é seguido de um `permission_resolved` (resposta do usuário) ou do fim do turno.
- Todo `question_requested` é seguido de um `question_resolved` (`answered`, `dismissed` ou `cancelled`, este último quando a CLI cancela) ou do fim do turno.
- Se a CLI morrer, o evento `status: error` é emitido, a sessão continua listada e pode ser fechada.
- Todo evento **persistido** é gravado no banco (tabela `session_event`) **antes** de ser entregue aos assinantes: o que o assinante viu com `seq` existe no banco. `message_delta` e `raw` nunca são gravados.
- `workspace.*`, `session.create|resume|set_model|rename|close` gravam no banco **antes** de responder: o que o cliente leu em `workspace.list` e `session.list` é o que será restaurado após reiniciar o daemon.

## Erros

| Código | Nome | Significado |
|---|---|---|
| -32700 | parse error | A linha não é JSON |
| -32600 | invalid request | Não é uma requisição JSON-RPC válida, ou a linha excede 8 MiB |
| -32601 | method not found | Método desconhecido |
| -32602 | invalid params | Parâmetro ausente, de tipo errado ou com valor inválido |
| -32001 | session_not_found | `session_id` desconhecido |
| -32002 | cli_unsupported | Nome de CLI desconhecido |
| -32003 | adapter_failed | A CLI iniciou, mas o handshake ou a operação falhou nela (CLI ausente é `-32008`) |
| -32004 | permission_not_found | Pedido de permissão inexistente ou já respondido |
| -32005 | turn_in_progress | Já existe um turno em andamento |
| -32006 | decision_not_supported | A CLI não oferece opção compatível com a decisão |
| -32007 | already_subscribed | A conexão já assina essa sessão |
| -32008 | cli_not_installed | O programa da CLI não foi encontrado. `data: { cli, program }`. O daemon não instala nada |
| -32009 | workspace_not_found | `workspace_id` desconhecido (ou fechado, onde a operação exige aberto) |
| -32010 | protocol_mismatch | Versão do contrato incompatível |
| -32011 | models_unavailable | `models.list` falhou ou estourou o limite (`data.reason`: `timeout` ou `failed`) |
| -32012 | cli_not_authenticated | A CLI está instalada, mas sem login. `data: { cli, hint }`, com `hint` = comando de login da própria CLI (ex.: `agy acp --login`). Distinto de `-32008` e de `-32003`. O daemon **não dispara login** nem guarda credenciais; só informa |

Formato: `{ "jsonrpc": "2.0", "id": 3, "error": { "code": -32001, "message": "sessão desconhecida: s9", "data": null } }`.

## Exemplo

```
→ {"jsonrpc":"2.0","id":1,"method":"daemon.hello","params":{"client_name":"luna-app","client_version":"0.0.1","protocol_version":2}}
← {"jsonrpc":"2.0","id":1,"result":{"protocol_version":2,"daemon_version":"0.0.1","pid":4242,"sessions":0}}
→ {"jsonrpc":"2.0","id":2,"method":"session.create","params":{"cli":"opencode","cwd":"C:\\proj"}}
← {"jsonrpc":"2.0","id":2,"result":{"session_id":"s1","session_ref":"ses_abc","cli":"opencode","cwd":"C:\\proj","workspace_id":"w1"}}
→ {"jsonrpc":"2.0","id":3,"method":"events.subscribe","params":{"session_id":"s1"}}
← {"jsonrpc":"2.0","id":3,"result":{"replaying":1,"first_seq":1,"last_seq":1,"truncated":false}}
← {"jsonrpc":"2.0","method":"event","params":{"session_id":"s1","seq":1,"event":{"type":"session_started","cli":"opencode","session_ref":"ses_abc","cwd":"C:\\proj"}}}
→ {"jsonrpc":"2.0","id":4,"method":"session.prompt","params":{"session_id":"s1","text":"oi"}}
← {"jsonrpc":"2.0","id":4,"result":{"ok":true}}
← {"jsonrpc":"2.0","method":"event","params":{"session_id":"s1","seq":2,"event":{"type":"status","state":"working","detail":null}}}
```

## Fora da v1
- Regras avançadas de UI para edição de `permission_rule` e UI de busca global (contratos de IPC já disponíveis no daemon).

## Revisão pendente de implementação
**Implementado no backend e no protocolo** (`luna-protocol`, `luna-adapters`, `luna-ipc`, `luna-core`, `luna-cli`): remoção de `gemini` (dá `-32002`), preset `antigravity` (`agy acp`), erros `-32008`, `-32009`, `-32011` e `-32012`, `models.list` (com `cwd` opcional, sondagem descartada e cache só por CLI), `session.set_model` (com descarte de effort não suportado), `session.set_permission_mode` (padrão `allow_all`), `session.rename` + auto-título, `workspace.*`, persistência SQLite (`workspace`, `session`, `session_event` só eventos finais + mascaramento + rotação, `setting`), eventos voláteis com `seq: null`, `session_resumed` e plano B automático em `session.resume` (com fallback para modelo/effort padrão).

**Pendente apenas na UI** (`luna-ui`, aguardando aprovação do design P1–P6 em `ui/design.md`): remoção do `gemini` na lista/ícone da UI, migração da descoberta de modelos para `models.list` e novo layout de Spaces/abas/sessões inativas.
