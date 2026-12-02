# Regras de negócio

## Workspaces (projetos)
- Um workspace é uma **pasta aberta**, independente das sessões. É persistido no daemon (database/schema.md) e permanece aberto até o usuário fechá-lo de forma explícita (`workspace.close`). Nada fecha um workspace sozinho: nem fechar a UI, nem encerrar todas as sessões, nem reiniciar a máquina.
- Fechar um workspace encerra as CLIs dele, mas **preserva o histórico**. Reabrir a mesma pasta devolve o mesmo workspace com suas sessões (como `inactive`, retomáveis).
- O daemon guarda, por workspace, a ordem das abas e a aba selecionada; e, globalmente, o workspace ativo.

## Sessões e contexto
- O daemon mantém as sessões vivas quando a UI fecha.
- Cada sessão pertence a um workspace e corresponde a **uma aba** (CLI + conversa). `session.close` fecha a aba e a sessão deixa de ser restaurada; o histórico gravado permanece.
- Após reiniciar a máquina ou o daemon, os processos não sobrevivem. Ao iniciar, o ADE restaura **todos** os workspaces abertos e ativa o último que estava ativo. O daemon carrega as sessões como `inactive` e **não retoma sozinho**: o cliente chama `session.resume` (pelo ID da própria CLI; via adaptador: `--resume`, `codex resume`, `session/load`...) **só das sessões do workspace ativo**. As sessões dos demais workspaces ficam `inactive` (histórico legível) e são retomadas apenas quando o usuário abre ou seleciona o workspace. Isso evita subir dezenas de processos de CLI na inicialização.
- `session.resume` tenta **retomar a conversa na própria CLI** pelo `session_ref` (mesmo contexto, mesma aba, mesmo `session_id`) e registra `session_resumed` no fim do log; `session_started` ocorre uma vez por sessão.
- Se a CLI **não consegue retomar** (sem suporte ou `session_ref` rejeitado), o daemon cria, **automaticamente e sem pedir confirmação**, uma **sessão nova ligada à anterior** (`previous_session_id`), na mesma aba, **reaplicando título, modelo, effort e permissão da sessão substituída**; se a CLI recusar o modelo ou effort anterior, a sessão nasce no padrão da CLI com aviso discreto (sem falhar o plano B); a conversa antiga vira histórico somente leitura. A UI avisa de forma discreta e recolhe o histórico antigo. Referência: o Orca faz fallback automático sem confirmação e reaproveita os argumentos de lançamento originais (https://orca.dev/docs/agents/hibernation). Outras falhas (CLI ausente, sem login, erro transitório) **não** criam sessão: ela fica `inactive` com a opção de reiniciar (nova tentativa de `session.resume`).
- Título da sessão, modelo, effort e modo de permissão pertencem à **sessão** e ficam no daemon; a UI não os guarda. Sessão nova (`session.create` sem `permission_mode`) começa em `allow_all` ("Permitir tudo"); no plano B, reaplica o modo da sessão substituída.
- Trocar para um modelo que não suporta o effort atual **descarta o effort** (volta ao padrão do modelo novo).
- O ADE não duplica a conversa da CLI. Guarda a referência da sessão e o histórico estruturado para busca.
- O daemon **persiste os eventos finais de cada sessão** no SQLite (`session_event`, `seq` por sessão, limite de 50.000 com rotação dos mais antigos): mensagem consolidada (`message_final`), ferramentas, permissões, perguntas (`question_requested`/`question_resolved`), `status`, `turn_finished` e os eventos de início e retomada. `message_delta` e `raw` ficam só em memória. É o que permite `events.subscribe` com replay após reiniciar o daemon, exibir o histórico de sessão `inactive` e, no futuro, `history.search`. Mascaramento de segredos antes de gravar.
- Memória compartilhada entre CLIs diferentes: **fase 2**. No MVP o ADE só lê o `AGENTS.md` do repositório.

## CLIs e modelos
- CLIs do MVP: Claude Code (`claude`), Codex (`codex`), OpenCode (`opencode`) e Antigravity (`antigravity`, binário `agy`). A CLI `gemini` foi substituída pela Antigravity.
- **CLI não instalada**: erro tipado `cli_not_installed` no protocolo, mostrado como estado próprio na UI. O ADE **nunca instala** CLIs.
- **CLI não autenticada**: erro tipado `cli_not_authenticated` (`-32012`), distinto de `cli_not_installed`. A Luna apenas **orienta** o usuário a fazer login na própria CLI (ex.: `agy acp --login`); o daemon não dispara login e não guarda credenciais.
- A lista de modelos de cada CLI vem **só do adaptador** (`models.list`); a UI não descobre modelos, e não existe lista de reserva. `models.list` aceita `cwd` opcional; sem ele, o daemon sonda a CLI numa pasta temporária neutra e descarta a sessão logo. Se a consulta falhar, a UI mostra indisponível. O modelo escolhido vai ao daemon por `session.set_model` e é guardado na sessão.
- Effort depende do modelo: só existe se o modelo declara níveis (`efforts` não vazio). Origem dos níveis: ACP `thought_level` (Antigravity), `supportedReasoningEfforts` (Codex), a verificar (Claude).
- Consulta de modelos é sob demanda, com limite de ~10 s, e o sucesso fica em cache no daemon, só por CLI (sem `cwd`), até `refresh`, novo login ou reinício.

## Permissões
- Padrão de sessão nova: `allow_all` ("Permitir tudo"). Quando o usuário escolhe `ask` ("Pedir aprovação"), a GUI pergunta a cada pedido (evento `permission_requested` do contrato).
- O suporte varia por CLI (capacidade `interactive_permissions` do adaptador). Quando uma CLI não permite aprovar pela GUI, a GUI mostra isso e oferece só os modos pré-definidos dela.
- O usuário pode criar regras "permitir neste projeto" (tabela `permission_rule`).
- **Decisão do usuário (2026-12-01):** `allow_all` passa a ser o padrão de toda sessão nova, inclusive a criada pelo `+` do cabeçalho e a do plano B. Isso **reverte** a regra anterior, que dizia que o modo "permitir tudo" nunca fica ligado por padrão (só por opt-in, por sessão ou projeto).
- **Risco aceito:** com `allow_all`, as ferramentas da CLI (edição de arquivos, comandos) são aprovadas automaticamente, sem pedido na GUI; uma ação indesejada não é barrada antes de executar. Salvaguardas: o indicador de "Permitir tudo" fica sempre visível, e o usuário pode voltar a `ask` ("Pedir aprovação") por sessão. Esse controle é proposta de UI pendente de aprovação (ui/design.md, PROPOSTA P3).
- Modo "permitir tudo" (`permission_mode = allow_all`): **por sessão**, guardado no daemon. É o padrão de toda sessão nova (`session.create` sem `permission_mode`); no plano B de `session.resume`, a sessão nova reaplica o modo da sessão substituída (inclusive se estava em `ask`). O indicador na GUI é sempre visível. O mapeamento por CLI está em aberto (protocol.md).

## Credenciais
- Cada CLI mantém o próprio login (Antigravity: `agy acp --login`, feito pela própria CLI). O ADE nunca armazena chaves nem tokens, e o daemon não guarda credenciais.

## Histórico e segredos
- Histórico gravado por padrão no SQLite local.
- Mascaramento de padrões de segredo conhecidos antes de gravar eventos e mensagens (lista a definir; ex.: chaves de API, tokens).
- O usuário pode desligar o histórico por projeto.

## Isolamento
- Worktree git opt-in por sessão. Sem repositório git, a sessão roda na pasta do projeto.
- Worktrees isolam arquivos, mas não portas nem bancos compartilhados (limite conhecido).
