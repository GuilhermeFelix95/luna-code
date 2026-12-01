# IPC: métodos e notificações (v1)

Contrato entre o daemon (`luna`) e os clientes (`luna-app`, `luna run`). O transporte está em
[protocol.md](protocol.md); os eventos, na seção 2 de lá. Os tipos Rust deste contrato estão em
`luna_protocol::api`, e o cliente tipado em `luna_ipc::Client`.

## Convenções
- JSON-RPC 2.0, **uma mensagem por linha**, UTF-8. Tamanho máximo de uma linha: **8 MiB**; acima disso o daemon responde `-32600` e fecha a conexão.
- `params` é sempre um objeto (parâmetros nomeados). Campos desconhecidos são **ignorados** (compatibilidade futura); campo ausente ou de tipo errado gera `-32602` com a mensagem dizendo qual.
- O `id` da requisição (número ou texto) é devolvido igual na resposta.
- Versão do contrato: `PROTOCOL_VERSION = 1`. Mudança incompatível incrementa o número.
- Nomes de métodos: `área.ação`, em minúsculas. Nomes de eventos e valores de enumeração: `snake_case`.
- As requisições de **uma mesma conexão são atendidas em ordem**; conexões diferentes são independentes. Um cliente que precisa de concorrência abre outra conexão.
- Uma linha que não é JSON recebe `-32700`; JSON que não é uma requisição, `-32601`/`-32600`. Em ambos os casos a conexão continua utilizável (só a linha acima de 8 MiB ou não UTF-8 a encerra).

## Métodos

### `daemon.hello`
Primeira chamada de todo cliente: confere a versão do contrato.
- Params: `{ client_name: string, client_version: string, protocol_version: u32 }`
- Result: `{ protocol_version: u32, daemon_version: string, pid: u32, sessions: u32 }`
- Erro `-32010` se `protocol_version` for diferente da do daemon (v1: igualdade estrita). O daemon pode ser mais velho ou mais novo que a UI, pois é iniciado sozinho.

### `daemon.shutdown`
- Params: `{}` · Result: `{ ok: true }`
- Responde, fecha todas as sessões (matando as CLIs filhas), entrega `session.closed` aos assinantes (até 5 s), fecha as conexões, libera o endpoint e encerra o processo.

### `session.create`
- Params: `{ cli: string, cwd: string }`. `cli` ∈ `opencode`, `gemini` (a lista cresce com os adaptadores). `cwd` deve ser um caminho absoluto de uma pasta existente.
- Result: `{ session_id: string, session_ref: string, cli: string, cwd: string }`
- `session_id` é do daemon (`s1`, `s2`...) e vale enquanto ele roda. `session_ref` é a referência da sessão **na CLI**, guardada para retomar depois.
- Erros: `-32602` (cwd inválido), `-32002` (CLI desconhecida), `-32003` (a CLI não iniciou ou o handshake falhou; `data.stderr` traz as últimas linhas do stderr dela).

### `session.resume`
- Params: `{ cli: string, cwd: string, session_ref: string }` · Result: igual a `session.create`.
- **Idempotente:** se já houver uma sessão ativa com o mesmo `cli` e `session_ref`, devolve a existente em vez de criar outra.
- Erros: os de `session.create`, mais `-32003` se a CLI não suportar retomar.

### `session.list`
- Params: `{}`
- Result: `{ sessions: [SessionInfo] }`, em que
  `SessionInfo = { session_id, cli, cwd, session_ref, state, status, last_seq: u64, turn_active: bool, pending_permission: { id, tool, detail } | null }`
  - `state`: `"active"` (única na v1; `"inactive"` fica reservado para sessões restauradas do banco, que exigem `session.resume`).
  - `status`: último `status` emitido: `working`, `waiting_permission`, `idle` ou `error`.

### `session.prompt`
- Params: `{ session_id: string, text: string }` · Result: `{ ok: true }`
- Retorna assim que a CLI aceita o prompt; o andamento vem pelos eventos.
- Erros: `-32001` (sessão desconhecida), `-32005` (já existe um turno em andamento nessa sessão; um prompt por vez).

### `session.interrupt`
- Params: `{ session_id }` · Result: `{ ok: true }` · Erro `-32001`.

### `session.close`
- Params: `{ session_id }` · Result: `{ ok: true }` · Erro `-32001`.
- Encerra a CLI e remove a sessão. Os assinantes recebem a notificação `session.closed`.

### `permission.respond`
- Params: `{ session_id, id: string, decision }`, com `decision` ∈ `approve`, `approve_session`, `deny`, `cancel`. O `id` é o do evento `permission_requested`.
- Result: `{ ok: true }`
- Erros: `-32001`, `-32004` (pedido inexistente ou já respondido), `-32006` (a CLI não ofereceu uma opção compatível com a decisão; o pedido continua pendente).
- Responder duas vezes ao mesmo pedido: a segunda recebe `-32004`.

### `events.subscribe`
- Params: `{ session_id: string, from?: u64 }` (`from` padrão 0: tudo o que o daemon guarda).
- Result: `{ replaying: u64, first_seq: u64, last_seq: u64, truncated: bool }`
- A resposta **sempre chega antes** da primeira notificação `event`. Depois dela o daemon envia a notificação `event` para cada evento com `seq > from` (o histórico) e segue ao vivo, **sem lacunas e sem duplicatas**.
- `truncated: true` quando `from + 1 < first_seq`: o histórico antigo já foi descartado (limite de 50.000 eventos por sessão na v1, até existir o SQLite); o cliente recebe a partir de `first_seq`.
- Erros: `-32001`, `-32007` (esta conexão já assina essa sessão).
- Assinatura vale para a conexão e termina quando ela fecha, na `events.unsubscribe` ou na `events.lagged`.

### `events.unsubscribe`
- Params: `{ session_id }` · Result: `{ ok: true }` (também quando não havia assinatura).

## Notificações (daemon → cliente, sem `id`)

| Método | Params | Quando |
|---|---|---|
| `event` | `{ session_id, seq: u64, event }` | Cada evento do contrato (protocol.md, seção 2) |
| `session.closed` | `{ session_id }` | A sessão foi encerrada (`session.close`, `daemon.shutdown` ou queda da CLI) |
| `events.lagged` | `{ session_id, last_seq }` | O cliente consumiu devagar demais e perdeu eventos. A assinatura termina; o cliente reassina com `from = último seq recebido` |

## Garantias de ordem e consistência
- Os eventos de uma sessão têm `seq` crescente **sem lacunas**, a partir de 1. O `seq` 1 é sempre `session_started`.
- Um assinante recebe os eventos na ordem do `seq`. Reanexar com `from` entrega exatamente o que faltou.
- Um turno começa com `status: working` e termina com `turn_finished` seguido de `status: idle`. Há no máximo um turno por vez por sessão.
- Todo `permission_requested` é seguido de um `permission_resolved` (resposta do usuário) ou do fim do turno.
- Se a CLI morrer, o evento `status: error` é emitido, a sessão continua listada e pode ser fechada.

## Erros

| Código | Nome | Significado |
|---|---|---|
| -32700 | parse error | A linha não é JSON |
| -32600 | invalid request | Não é uma requisição JSON-RPC válida, ou a linha excede 8 MiB |
| -32601 | method not found | Método desconhecido |
| -32602 | invalid params | Parâmetro ausente, de tipo errado ou com valor inválido |
| -32001 | session_not_found | `session_id` desconhecido |
| -32002 | cli_unsupported | Nome de CLI desconhecido |
| -32003 | adapter_failed | A CLI não iniciou, o handshake falhou ou a operação falhou nela |
| -32004 | permission_not_found | Pedido de permissão inexistente ou já respondido |
| -32005 | turn_in_progress | Já existe um turno em andamento |
| -32006 | decision_not_supported | A CLI não oferece opção compatível com a decisão |
| -32007 | already_subscribed | A conexão já assina essa sessão |
| -32010 | protocol_mismatch | Versão do contrato incompatível |

Formato: `{ "jsonrpc": "2.0", "id": 3, "error": { "code": -32001, "message": "sessão desconhecida: s9", "data": null } }`.

## Exemplo

```
→ {"jsonrpc":"2.0","id":1,"method":"daemon.hello","params":{"client_name":"luna-app","client_version":"0.0.1","protocol_version":1}}
← {"jsonrpc":"2.0","id":1,"result":{"protocol_version":1,"daemon_version":"0.0.1","pid":4242,"sessions":0}}
→ {"jsonrpc":"2.0","id":2,"method":"session.create","params":{"cli":"opencode","cwd":"C:\\proj"}}
← {"jsonrpc":"2.0","id":2,"result":{"session_id":"s1","session_ref":"ses_abc","cli":"opencode","cwd":"C:\\proj"}}
→ {"jsonrpc":"2.0","id":3,"method":"events.subscribe","params":{"session_id":"s1"}}
← {"jsonrpc":"2.0","id":3,"result":{"replaying":1,"first_seq":1,"last_seq":1,"truncated":false}}
← {"jsonrpc":"2.0","method":"event","params":{"session_id":"s1","seq":1,"event":{"type":"session_started","cli":"opencode","session_ref":"ses_abc","cwd":"C:\\proj"}}}
→ {"jsonrpc":"2.0","id":4,"method":"session.prompt","params":{"session_id":"s1","text":"oi"}}
← {"jsonrpc":"2.0","id":4,"result":{"ok":true}}
← {"jsonrpc":"2.0","method":"event","params":{"session_id":"s1","seq":2,"event":{"type":"status","state":"working","detail":null}}}
```

## Fora da v1
`workspace.open`, `workspace.list` e `history.search` dependem do SQLite (workspace por projeto e histórico pesquisável) e serão especificados com o banco. Sessões `inactive` também.
