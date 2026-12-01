# Relatório do spike (em andamento)

Ambiente: Windows 11, Rust 1.100.1 (MSVC), Codex CLI 0.172.0, Claude Code 2.1.333. Código em `spikes/spike/` (descartável).

## Codex (`codex app-server`)

| Teste | Resultado | Evidência |
|---|---|---|
| Protocolo obtido sem adivinhar | OK | `codex app-server generate-json-schema --out DIR` gera o esquema completo (110 métodos de cliente, 87 notificações, 10 pedidos do servidor). Envelope JSON-RPC **sem** campo `jsonrpc` |
| S4: `initialize`, `thread/start`, `turn/start` | OK | Handshake e criação de sessão funcionam no Windows nativo |
| Contrato do Luna | OK (parcial) | `session_started`, `status`, `message_final` (usuário), `turn_finished`, `raw` aparecem corretamente |
| Erro da CLI vira evento | OK | Limite de uso virou `status: error` + `turn_finished ok:false`, sem derrubar o adaptador |
| S6: retomada pelo ID | OK (handshake) | `thread/resume` devolve o mesmo `session_ref`. Recuperação do contexto da conversa **não verificada** (sem modelo) |
| S8: saída inesperada | OK (unitário) | 7 testes: linha inválida, método desconhecido e item desconhecido viram `Garbage`/`Raw`, sem pânico |
| Streaming de texto, ferramentas, permissões | **NÃO TESTADO** | A conta do Codex atingiu o limite de uso (liberado em 03/12/2026 15:41). O mapeamento está coberto só por testes com payloads sintéticos baseados no esquema |

Achados:
- O Codex grava a sessão em `~/.codex/sessions/AAAA/MM/DD/rollout-*.jsonl` (campo `path` no `thread/started`).
- O `thread/started` traz muito metadado (ids de instalação, nome da máquina). Fixtures gravadas precisam de limpeza antes de ir para o repositório.
- Pedidos de aprovação previstos no esquema: `item/commandExecution/requestApproval` e `item/fileChange/requestApproval` (decisões `accept`, `acceptForSession`, `decline`, `cancel`). Também existem `item/permissions/requestApproval` e `execCommandApproval`, ainda sem tratamento.
- Políticas: `approvalPolicy` = `untrusted` | `on-request` | `never` (ou granular); `sandbox` = `read-only` | `workspace-write` | `danger-full-access`.
- O próprio binário marca `app-server` como `[experimental]`. Risco de mudança de protocolo entre versões.

## Claude Code (`claude` em stream-json) — S5

Protocolo lido nos tipos do pacote `@anthropic-ai/claude-agent-sdk` 0.3.333 (somente leitura; nada copiado). O SDK lança `claude --output-format stream-json --verbose --input-format stream-json` e, para permissões pela aplicação, `--permission-prompt-tool=stdio`. O adaptador em Rust usa as mesmas flags mais `-p` e `--include-partial-messages`, sem Node e sem SDK.

| Teste | Resultado | Evidência |
|---|---|---|
| Sessão viva com entrada contínua | OK | Mensagem `{"type":"user","message":{"role":"user","content":...},"parent_tool_use_id":null}` por stdin; o processo continua vivo após o `result` |
| Streaming | OK | `message_delta` com id `msgId:índice`, o mesmo id do `message_final`; `turn_finished ok:true` |
| Permissão aprovada pela GUI | OK | `control_request can_use_tool` -> `permission_requested` -> `control_response {behavior:"allow", updatedInput}` -> arquivo `hello.txt` criado com o texto correto |
| Permissão negada pela GUI | OK | `{behavior:"deny", message}` -> `tool_finished status:error`; o arquivo **não** foi criado; o Claude explicou a negação |
| S6: retomada pelo ID | OK | `--resume <session_ref>` recuperou o contexto (respondeu `hello.txt` e `oi`) |
| `--session-id` escolhido pelo Luna | OK | O Luna gera o UUID e já conhece o `session_ref` antes da primeira saída |
| Configuração real do usuário | OK | O `CLAUDE.md` global foi aplicado (a resposta terminou com "Próximo passo", como a regra exige): o motor e a config da CLI rodam completos |
| S8: saída inesperada | OK (unitário) | Tipo desconhecido, `message` malformado e `Null` viram `Raw`, sem pânico |

Conclusão do risco "Claude Code em Rust": **resolvido para o caminho feliz**. Reimplementar o protocolo em Rust deu cerca de 300 linhas e dispensa sidecar Node. Falta testar: `approve_session` (regras sugeridas), `interrupt`, `control_cancel_request`, e outros `control_request` que a CLI pode enviar (hooks, elicitation, user dialog).

## OpenCode 1.19.6 (`opencode acp`) — adaptador ACP genérico

Instalado com `npm install -g opencode-ai` (MIT). Esquema ACP v1 lido no pacote `@agentclientprotocol/sdk` 2.12.0 (só leitura). Modelo gratuito `opencode/big-pickle`, sem custo e sem conta.

| Teste | Resultado | Evidência |
|---|---|---|
| Streaming | OK | `message_delta` ids `a<turno>`; `message_final` montado no fim do turno (o ACP não tem "mensagem final"); `turn_finished` vem da resposta de `session/prompt` |
| Permissão aprovada pela GUI | OK | `session/request_permission` -> `permission_requested` -> opção `allow_once` -> `hello.txt` criado |
| Permissão negada pela GUI | OK | opção `reject_once` -> `tool_finished status:failed`; arquivo **não** criado |
| S6: retomada pelo ID | OK | `session/resume` (anunciado em `sessionCapabilities`) recuperou o contexto: respondeu `hello.txt` e `"oi."` |
| S8: saída inesperada | OK (unitário) | Variante de update desconhecida ou malformada vira `Raw` |

Achados:
- Capacidades anunciadas: `loadSession`, `sessionCapabilities {close, fork, list, resume}`, `mcpCapabilities {http, sse}`, `promptCapabilities {image, embeddedContext}`.
- **Documentação x versão instalada:** a doc de permissões do OpenCode descreve a V2 (`permissions` com `action`/`resource`/`effect`), mas a 1.19.6 é V1 e rejeita a chave com `V2 permissions are not supported by OpenCode V1`. O formato válido é `"permission": {"edit":"ask","bash":"ask"}`. Config inválida **trava o `initialize`** sem resposta (timeout), e o motivo só aparece no stderr. O ADE deve capturar o stderr e exibir o erro.
- No Windows o npm instala atalhos `.cmd`/`.ps1`; `Command::new("opencode")` não os encontra. O spike usa `opencode.cmd`; o produto deve resolver o binário real (`node_modules/opencode-ai/bin/opencode.exe`).
- O OpenCode lê as skills de `~/.claude/skills` (apareceram em `availableCommands`): o ecossistema compartilha configuração entre CLIs.
- O `tool_started` do OpenCode chega com `input` vazio (os dados vêm depois); o ID de permissão é um inteiro pequeno (`0`), então o ADE deve prefixar com o id da sessão.
- Negar uma permissão encerra o turno sem mensagem final do assistente.
- Config de projeto (`opencode.jsonc` no cwd) é respeitada: modelo e permissões.
- **Pedido ao cliente não anunciado (visto na migração, gravação real):** com `clientCapabilities: {}`, o OpenCode ainda envia `fs/write_text_file` ao cliente. O Luna responde "método não encontrado" (-32601) e a ferramenta conclui por outro caminho (o agente escreve direto). Funciona, mas é um comportamento fora do contrato do ACP. Se o Luna quiser mediar escritas de arquivo (ex.: para mostrar o diff antes), terá de implementar `fs/*` e anunciar a capacidade.
- Em `tool_started` o `rawInput` chega vazio (`{}`); os dados da ferramenta só aparecem no pedido de permissão. A UI deve preencher o detalhe a partir de `permission_requested`.

## S7: daemon + cliente por named pipe restrito ao usuário (Windows)

Implementado em `spikes/spike/src/ipc.rs`, `daemon.rs` e `client.rs`. O daemon hospeda sessões de qualquer adaptador; o cliente faz o papel da UI.

| Teste | Resultado | Evidência |
|---|---|---|
| JSON-RPC por named pipe | OK | `ping`, `session.create`, `session.prompt`, `session.list`, `events.subscribe`, `permission.respond`, `session.close`, `daemon.shutdown` funcionando entre dois processos |
| DACL restrito ao usuário | OK | SDDL lido de volta do próprio pipe com `GetSecurityInfo`: `D:P(A;;FA;;;<SID do usuário>)`, **1 ACE**, sem Everyone, anônimo, usuários autenticados ou Administrators. Também verificado em teste automatizado |
| Contraste com o padrão do Windows | OK | Sem restrição, o DACL tem **5 ACEs**: SYSTEM, Administrators, o usuário, **Everyone (`WD`, leitura)** e **anônimo (`AN`, leitura)**. O padrão não serve para o daemon |
| Instância única / anti-impostor | OK | `first_pipe_instance(true)`: um segundo daemon recebe `Acesso negado (os error 5)`. Impede que outro processo crie o nome antes e se passe pelo daemon |
| Clientes remotos | OK (por configuração) | `reject_remote_clients(true)`. Não testado com uma máquina remota |
| Fechar a UI não encerra a sessão | OK | Cliente A criou a sessão no OpenCode e saiu; o daemon manteve a sessão `s1` (73 eventos). Cliente B listou, reanexou, recebeu o histórico (`events.subscribe` com `from`) e continuou a **mesma conversa**: respondeu `4172`, o número pedido no 1º prompt |
| Falha de turno chega à UI | OK | Falha transitória do modelo gratuito apareceu como `turn_finished ok:false` com a mensagem e o stderr da CLI; a sessão continuou utilizável e a repetição funcionou |
| Encerramento limpo | OK | `daemon.shutdown` fecha as CLIs filhas: 0 processos `opencode`/`luna-spike` restantes |

Achados:
- Nome do pipe: `\\.\pipe\luna-spike-<SID>`. O SID do usuário no nome evita colisão entre usuários na mesma máquina.
- O ACL só foi verificado lendo o descritor. **Não testei o acesso negado a outro usuário** (não há uma segunda conta nesta máquina). A garantia vem do DACL com uma única ACE.
- O PowerShell 5.1 remove aspas duplas de argumentos JSON passados a executáveis; o cliente de teste usa `chave=valor`. Relevante para qualquer CLI auxiliar do produto no Windows.
- IDs de evento: o daemon numera `seq` por sessão. O histórico em memória é ilimitado no spike; o produto precisa de limite e persistência em SQLite.
- Compilar com o daemon rodando falha no Windows (executável travado): o produto precisa de atualização por substituição segura.

## S1: janela GPUI no Windows 11

Código em `spikes/spike-ui/` (crate separado). Dependência: `gpui = "0.2.2"` do crates.io (Apache-2.0, publicado em 30/10/2026), sem git e sem fork.

| Teste | Resultado | Evidência |
|---|---|---|
| Compila no Windows | OK | `cargo build` terminou sem erro em 8m11s na primeira vez (centenas de crates). **Não precisou** das bibliotecas Spectre do MSVC nem de instalar nada além das Build Tools com C++ já presentes |
| Abre e responde | OK | Janela visível em 4,4s após o início (build debug, primeira execução); `Responding = True`; sem travar |
| Renderiza texto e listas | OK | Captura de tela confirma: barra lateral com 4 sessões e pontos de estado coloridos, 2 mensagens de chat, card de permissão com botões Aprovar e Negar, cantos arredondados, **acentos e cedilha corretos** |
| Consumo | OK | 71 MB de memória e 0,47s de CPU acumulada em 6s de vida (inclui a partida); executável debug de 24 MB |

Limites do teste S1 (janela estática):
- O download das dependências teve falhas transitórias de rede, resolvidas pelas novas tentativas do cargo.
- A versão 0.2.2 do crates.io está defasada em relação ao Zed `main` (informação de blog, não confirmada).

### S1b: interação (mouse e teclado reais via SendInput, build debug)

Código em `spikes/spike-ui/` (`main.rs` e `text_input.rs`). Cada ação do usuário escreve uma linha `EVENT ...` no stdout, conferida pelo script de teste e por capturas de tela.

| Teste | Resultado | Evidência |
|---|---|---|
| Clique em item da lista (sessão) | OK | `EVENT select sessao=Docs da API`; item destacado na captura |
| Clique em botões (Aprovar e Negar) | OK | `EVENT permissao decisao=approve` e `decisao=deny`; o card passa a mostrar `NEGADO` |
| Campo de texto, Enter e acentos | OK | Digitado `olá, ação! teste 1` por Unicode; o app recebeu exatamente esse texto e a mensagem apareceu na lista |
| Backspace | OK | `abcdef` + 3x Backspace enviou `abc` |
| Digitação rápida | OK | 150 caracteres a ~5 ms: 150 recebidos, texto idêntico |
| Lista virtualizada com 5.000 mensagens de alturas variáveis | OK | `ListState` + `list()` do gpui; alinhada ao fim; mensagem nova entra e rola até ela |
| Rolagem longa | OK | 1.500 notches da roda sobre 5.000 itens: janela respondendo o tempo todo; CPU ~21% de um núcleo durante a rolagem contínua; memória estável em ~50 MB; CPU em repouso ~0,4% |
| Carga inicial | OK | Janela em ~4 s no build debug; 49 MB ao abrir com 5.000 mensagens |

Achados:
- **Campo de texto:** o crate `gpui` não traz um componente pronto. O exemplo oficial `input.rs` (746 linhas, com suporte a IME, seleção e área de transferência) foi adaptado: visibilidade pública, evento de envio com Enter e **atalhos com Ctrl** (o exemplo usa Cmd, que é do macOS, e não funcionaria no Windows). Manter a atribuição Apache-2.0 se virar produto.
- **Ecossistema fragmentado:** o `gpui-component` 0.12.0 (Apache-2.0, atualizado em 30/11/2026) **não depende do `gpui` oficial**, e sim de `gpui-pre` (=0.3.15), um reempacotamento de terceiros. Não é compatível com os tipos do `gpui` 0.2.2. Usar a biblioteca de componentes significaria adotar uma cadeia de forks, não avaliada aqui.
- O exemplo exige Rust edição 2024 (let chains).

Limites do teste S1b (não verificado):
- Build **debug**: números de release não foram medidos.
- A rolagem foi sintética (~32 notches/s por limitação do injetor), não equivale a uma roda de alta resolução nem a um trackpad. Não há medição de tempo por quadro.
- Não testados: redimensionar a janela, DPI diferente de 100%, seleção de texto com mouse, copiar e colar, IME de verdade (japonês/chinês), foco com Tab, acessibilidade (leitores de tela).
- Seleção de texto das mensagens do chat (para copiar) não existe no GPUI puro e não foi implementada.

### S1c: UI GPUI ligada ao daemon (ponta a ponta, tudo real)

Binário `spikes/spike-ui/src/bin/connected.rs`. Cadeia testada: **janela GPUI -> named pipe (DACL do usuário) -> daemon -> OpenCode -> arquivo em disco**.

| Teste | Resultado | Evidência |
|---|---|---|
| Ponte GPUI x tokio | OK | Uma thread própria roda o tokio (cliente do pipe); o GPUI recebe os eventos por `async_channel` (agnóstico de runtime) dentro de `cx.spawn`, e envia comandos por canal do tokio. Sem travar a UI |
| Sessão criada pela UI | OK | `EVENT ui sessao criada id=s2 ref=ses_...` |
| Prompt digitado na UI | OK | Texto com acento digitado por SendInput chegou ao OpenCode e apareceu na lista |
| Streaming na lista | OK | Raciocínio e ferramenta aparecem como mensagens separadas, atualizadas por id (`message_delta` acumula, `message_final` substitui) |
| **Aprovar com clique real** | OK | O arquivo **não existia** antes do clique; ~3,5 s depois do clique em Aprovar a CLI criou `ui-teste.txt` com o texto `ola`; a UI mostrou `edit · completed`, a mensagem final e o estado `idle` |
| **Negar com clique real** | OK | `negado-ui.txt` **não** foi criado; ferramenta `failed`; turno terminou normalmente |
| Encerramento | OK | Nenhum processo restante (UI, daemon, opencode) |

Defeito encontrado e corrigido no teste: o primeiro card de permissão, com um caminho longo, **empurrou os botões Aprovar e Negar para fora da janela**, inacessíveis. Corrigido com `truncate()` no texto, `flex_1().min_w_0()` e `flex_none()` nos botões. Recomendação para o produto: todo texto vindo da CLI (caminhos, comandos, nomes) deve ser truncado ou quebrado, nunca ditar a largura de um controle de ação. Esse tipo de defeito só apareceu porque a captura de tela foi conferida.

Observações:
- O ID de permissão do OpenCode é um contador por processo (`0`, `2`...). O daemon deve prefixá-lo com o id da sessão.
- A UI deste spike sempre cria uma sessão nova ao abrir; reanexar a uma existente já está provado no S7 (`events.subscribe` com `from`), mas não ligado à UI.
- Limites: build debug; um só cliente de UI; OpenCode apenas (Claude/Codex pelo mesmo daemon funcionam no backend, mas não foram exercitados pela UI); sem teste com várias sessões simultâneas visíveis.

## Pendente
- Codex: streaming, ferramentas e permissões, quando o limite de uso liberar (03/12/2026 15:41).
- Gemini CLI: não instalado; o adaptador ACP genérico já aceita `gemini --acp`.
- Claude: `approve_session`, `interrupt`, `control_cancel_request`, outros control_request.
- S1: build release, redimensionar, DPI alto, IME real, copiar e colar, seleção de texto nas mensagens, acessibilidade.
- S7: teste de acesso negado com outra conta de usuário; limite e persistência do histórico.
- Fixtures gravadas (hoje os testes unitários usam payloads sintéticos). Saídas reais estão em arquivos temporários e têm dados da máquina; limpar antes de guardar no repositório.
