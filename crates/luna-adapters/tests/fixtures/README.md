# Fixtures dos adaptadores

Sessões **reais** gravadas de cada CLI, usadas para reproduzir a tradução sem processo e sem rede
(`tests/acp_replay.rs`). Organização: `<protocolo>/<cli>-<versão>/<cenário>.jsonl`.

Cada cenário tem dois arquivos:
- `<cenário>.jsonl`: as linhas JSON-RPC trocadas com a CLI (`{"dir":"in"|"out","msg":...}`).
- `<cenário>.events.jsonl`: os eventos do Luna esperados (referência **revisada por uma pessoa**).

## Regra de ouro: nada pessoal
Fixtures vão para um repositório público. Nunca guarde uma gravação bruta. Sempre passe pelo
sanitizador, que **falha e não grava nada** se sobrar um termo proibido.

## Como criar uma fixture
1. Rode uma sessão real gravando as linhas (a pasta de trabalho deve ser descartável):
   ```
   cargo run -p luna-adapters --example acp_session -- --cli opencode --cwd <pasta> \
       --prompt "..." --permission approve --record bruto.jsonl
   ```
   Grave o `bruto.jsonl` **fora do repositório** (ele contém seus caminhos e a conversa inteira).
2. Sanitize, com as variantes do caminho: com drive, sem drive e com barras normais.
   ```
   cargo run -p luna-adapters --example sanitize_fixture -- bruto.jsonl <destino>.jsonl \
       --replace "<pasta>=/work/project" --replace "<home>=/home/user" \
       --forbid <seu-usuario> --forbid "C:\Users" --forbid AppData --forbid S-1-5 --forbid gmail
   ```
   O sanitizador também esvazia `availableCommands` (vem das skills e plugins instalados na máquina).
3. Gere a referência e **revise o conteúdo**, não só o diff:
   `UPDATE_GOLDEN=1 cargo test -p luna-adapters --test acp_replay`
4. Rode sem a variável para confirmar: `cargo test -p luna-adapters`.

## Atualizar para uma versão nova da CLI
Grave de novo numa pasta `<cli>-<nova-versão>/`, mantendo a antiga até a nova passar. Se o teste de
reprodução mudar de resultado, entenda por quê antes de regenerar a referência.

## Cenários atuais (`acp/opencode-1.19.6`)
- `stream`: resposta de texto, sem ferramentas.
- `permission-approve`: pedido de permissão aprovado; o arquivo é escrito. Inclui o pedido
  `fs/write_text_file` que o OpenCode faz ao cliente mesmo sem a capacidade anunciada.
- `permission-deny`: pedido negado; a ferramenta falha e o turno termina sem texto do assistente.

## Cenarios atuais (`acp/antigravity-1.5.21`, gravado de `agy acp`)
- `stream`: resposta de texto, sem ferramentas. `session/new` traz `configOptions` com `model`, `thought_level` e `mode` (o bloco legado `models` e ignorado).
- `permission-approve`: pedido de permissao aprovado para `run_command`; o comando executa e o assistente responde.
- `permission-deny`: pedido de permissao negado para `run_command`; a ferramenta falha (`status: failed`).
- `resume`: retomada por `session/resume` com resposta lembrando da mensagem anterior.
