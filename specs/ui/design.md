# UI (GPUI) — `luna-app`

Especificação aprovada a partir do **Mockup v10** (`PROPOSTA P1–P6` aprovada em 2026-12-01), alinhada ao [DESIGN.md](../../DESIGN.md) e aos tokens em [tokens.md](tokens.md).

## Princípios
- O usuário vê uma GUI minimalista, não um terminal. Sem emulador de terminal no MVP.
- A UI é um cliente do daemon (`luna`); fechar a janela não encerra as sessões.
- Base estrutural inspirada no **Herdr** (`Spaces` na sidebar, uma aba por sessão no cabeçalho com botão `+`) com identidade **Luna Code** (Dark AMOLED + Branco Gelo / Light) e controles do **Orca** (cards de ferramentas/permissão, balões de modelo/effort e alternador de permissão no composer).

## Telas e Componentes do MVP

### 1. Sidebar (`204 px` expandida / `44 px` rail, transição slide `200 ms` ease-out)
- **Topo:** ícone oficial da Lua Crescente (visível também no topo do rail quando recolhida) + `Luna Code`, botão de busca (`Ctrl+K`) e botão de recolher para rail de `44 px` (`Ctrl+B`).
- **Seção `Spaces`:** lista dos workspaces/pastas abertos com botão `+` (abre o seletor nativo de pastas; a pasta escolhida abre o modal **Nova sessão** para escolher a CLI — fluxo aprovado em 2026-12-02, ver P1).
- **Seção `Agents`:** lista das sessões com ícone oficial da CLI, nome do workspace + título automático (gerado pelo 1º prompt; `"Nova conversa"` antes disso), ponto de estado e ações de **Renomear** e **Excluir** no hover.
- **Rodapé:** item **Configurações** (ícone de engrenagem), botão compacto apenas com ícone de medidor (`icons/gauge.svg`) que abre o balão de cotas (5h e semanal + tempo para resetar por CLI) e, logo abaixo, status do `daemon` + caminho completo (`cwd`) da pasta atual.

### 2. Área Principal do Chat
- **Cabeçalho (`44 px`, estilo Herdr):** sem título de conversa nem caminho; exibe as **abas/cards das CLIs** com seus ícones oficiais (com feixe de luz contínuo circulando a borda da aba focada na cor da marca da CLI, acelerando enquanto `Working`) e um botão **`+`** (somente ícone) à direita para abrir um agente na pasta atual.
- **Stream de mensagens (`max-width: 680 px`, virtualizado com `ListState`):**
  - **Empty state:** ícone da Lua Crescente, CLI + workspace atual e atalhos quando não há mensagens.
  - **Usuário / Assistente / Raciocínio / Ferramentas:** usuário em bloco discreto à direita; assistente sem caixa com renderização Markdown completa (títulos, listas, blocos de código, código inline, itálico e negrito destacado em `text-bold-accent` no modo Dark, nunca exibindo asteriscos crus); raciocínio em bloco minimalista recolhido por padrão (`▸ Pensando...` com indicador ativo durante o turno e `▸ Raciocínio` após finalizar, sem preview no cabeçalho, expandindo em texto com borda lateral sutil à esquerda; oculto se vazio); ferramentas consecutivas agrupadas em bloco colapsável único (`N ações concluídas ▸`) com resumo legível por ação ao expandir.
  - **Auto scroll (aprovado pelo usuário em 2026-12-02):** o chat segue o fim enquanto o usuário está no fim, inclusive durante o streaming (deltas que crescem o último item). Se o usuário rolar para cima, a rolagem pausa e nenhum item nem delta novo a puxa; ao voltar ao fim, retoma. Troca de sessão e abertura da conversa vão ao fim. Envio do próprio usuário (composer e **Enviar agora**) vai ao fim, mesmo pausado. A fila disparada pelo sistema, ao fim de um turno, não força a rolagem quando pausado; acompanha o fim quando o chat está seguindo. Sem botão novo.
- **Dock inferior (`max-width: 680 px`):**
  - **Fila de mensagens** acima do composer quando houver instruções enfileiradas durante um turno ativo (com **Enviar agora** interrompendo o turno atual e **✕** para remover).
  - **Card de permissão** fixo acima do composer quando houver pedido pendente.
  - **Composer** com balões ancorados para **Modelo** (lista vinda de `models.list` do daemon, não descoberta pela UI; com scroll e sem opção "Padrão"), **Effort** (`low`, `medium`, `high`), indicador circular da **janela de contexto** (`%`) e o botão **Pedir aprovação / Permitir tudo**.

### 3. Sidebar Direita (`44 px` rail + `240–560 px` painel redimensionável, transição slide `200 ms` ease-out)
- **Rail direito (`44 px`, sempre visível):** ícones para **Arquivos**, **Git** (com badge quando há alterações) e **Terminal**. Clicar em um ícone abre ou alterna o painel direito diretamente naquela seção; clicar novamente no ícone ativo recolhe o painel.
- **Arquivos:** árvore de arquivos da pasta do workspace ativo (ignorando `.git`, `target`, `node_modules`) e expandir/recolher pastas. Clicar em um arquivo abre-o na área central em **split view** ao lado do chat, com edição por linha e salvamento (`Salvar` / `Ctrl+S`).
- **Git / Alterações:** quando o workspace é repositório Git, exibe branch, lista de alterações, diff colorido, stage/unstage e commit rápido; quando não há Git, calcula o diff via snapshot local da sessão.
- **Card resumo de alterações (estilo Orca):** exibido no final do chat **somente quando houver alterações** no workspace e o turno estiver concluído (`N arquivos alterados +X -Y`), com linhas expansíveis por arquivo.
- **Terminal:** terminal interativo real (PTY) no `cwd` do workspace ativo.

### 4. Modais do MVP
- **Configurações (por seções, 2 colunas):** menu lateral à esquerda (`Temas`, `Idiomas`) e painel à direita exibindo apenas as opções da seção ativa (Dark AMOLED / Light; PT-BR / English).
- **Nova sessão (`+` no cabeçalho):** escolha de CLI no workspace ativo (sem seletor de pasta). CLIs não instaladas ficam desabilitadas com a etiqueta "Não instalada".
- **Fechar workspace:** modal de confirmação exibido somente se houver turno ativo (`turn_active`) ou permissão pendente (`pending_permission`).
- **Busca no histórico (`Ctrl+K`)** e **Renomear sessão**.
- **Persistência:** controlada conforme a seção "Persistência da UI (aprovada)" abaixo.

---

# Regras Aprovadas (P1–P6)

> Aprovado pelo usuário em 2026-12-01 (Mockup v10). **Cores: somente os tokens de `tokens.md`; nenhum token novo.** Textos: só os listados em "Textos aprovados".

## P1. Sidebar: somente `Spaces`
- Remove a seção `Agents`. A sidebar lista apenas os **workspaces abertos** (`workspace.list`), na ordem gravada (`position`).
- Item de workspace: nome da pasta (`name`, truncado com reticências) e, abaixo ou ao lado, nada de caminho (o `cwd` do ativo continua no rodapé). À direita, ponto de estado com o estado mais urgente entre as sessões dele (`waiting_permission` > `error` > `working` > `idle`; sem sessões ativas: sem ponto). Selecionado usa `bg-surface-elevated`; hover, `bg-surface` (regras de `tokens.md`).
- Botão `+` do cabeçalho de `Spaces`: **abrir pasta** (seletor nativo) = `workspace.open`. Deixa de abrir o modal "Nova sessão" **com seletor de pasta** (texto antigo, substituído).
- **Fluxo "pasta escolhida → Nova sessão" (aprovado pelo usuário em 2026-12-02):**
  - Pasta escolhida no seletor (botão `+` de `Spaces`, `+` do rail, ou "Abrir pasta" do estado sem workspace): após `workspace.open`, o modal **Nova sessão** abre sozinho, só com a escolha de CLI, para o workspace recém-aberto. Só se ele não tiver sessões; pasta já aberta com sessões apenas fica ativa.
  - Clique num projeto já aberto em `Spaces` (ou no rail): se o projeto não tiver sessões, abre o modal **Nova sessão**; se tiver, apenas o seleciona, como hoje.
  - Um seletor por vez: o `+` fica inativo enquanto há seletor aberto ou abertura pendente. Falha de `workspace.open` (ou de listar as sessões dele) libera o `+` e mostra o erro no banner.
  - Cancelar o seletor não abre nada. Restaurar workspaces na inicialização ou retomá-los nunca abre o modal.
  - Clicar numa CLI no modal inicia a sessão (sem mudança).
- Fechar workspace: ação no hover do item, rótulo "Fechar", **sempre explícita**. Pede confirmação **somente** se alguma sessão do workspace tem turno ativo (`turn_active`) ou permissão pendente (`pending_permission`); caso contrário fecha direto. Não existe fechamento automático.
- Rail de `44 px`: um ícone por workspace (inicial do nome) com o mesmo ponto de estado.
- Rodapé inalterado (Configurações, status do `daemon`, `cwd` do workspace ativo).
- Renomear/Excluir sessão saem da sidebar e passam para a aba (P2).
- Última pasta: não é persistida. O seletor nativo de `workspace.open` abre na pasta **pai do workspace ativo** (derivada de `workspace.list`); sem workspace ativo, no padrão do sistema.

## P2. Cabeçalho: uma aba por sessão do projeto ativo
- Cabeçalho (`44 px`) mostra **uma aba por sessão** do workspace ativo, na ordem gravada (`position`), cada uma = **uma CLI + uma conversa**. Várias abas da mesma CLI são permitidas.
- Aba: ícone oficial da CLI, título (`SessionInfo.title`, do daemon: automático pelo 1º prompt; `null` = "Nova conversa"; truncado, nunca empurra os controles) e ponto de estado. Selecionada: `bg-surface-elevated`. Hover revela **Renomear** (`session.rename`) e **Fechar** (fechar = `session.close`; a conversa sai das abas, o histórico fica).
- `+` (somente ícone), à direita da última aba: **nova sessão no workspace ativo**. Abre o modal "Nova sessão" **sem seletor de pasta** (a pasta é a do workspace): só a escolha da CLI. Sem workspace aberto, o `+` fica desabilitado.
- Muitas abas: rolagem horizontal da faixa de abas; o `+` fica fixo à direita.
- Reordenar abas por arrastar e a aba selecionada são gravados com `workspace.update` (`session_order`, `active_session_id`).

```
+--------------+----------------------------------------------------------+
| [L] Luna Code| [cc] Corrigir login *| [ox] Nova conversa o| [oc] API  [+]|   <- 44 px
| [Q]       [<]|----------------------------------------------------------|
| Spaces    [+]|                                                          |
|  api-gw   o  |              (stream de mensagens, 680 px)               |
| >luna-code * |                                                          |
|  docs        |                                                          |
|              |  +----------------------------------------------------+  |
|              |  | composer   [Modelo v] [Effort v]   [Pedir aprov.]  |  |
|              |  +----------------------------------------------------+  |
| Config.      |                                                          |
| daemon * C:\proj\luna-code                                              |
+--------------+----------------------------------------------------------+
 * = ponto de estado (cor do token de estado)   > = workspace ativo
 [cc]/[ox]/[oc] = ícone oficial da CLI da aba
```

## P3. Seletor de modelo e effort
- O balão **Modelo** lista o resultado de `models.list` da CLI da aba. Mostra o `name` (truncado com reticências, largura máxima fixa, nunca decide a largura do controle); ao escolher, **guarda e envia o `id`** (`session.set_model`).
- Sem opção "Padrão" inventada; o modelo `default: true` ganha uma marca discreta "padrão" ao lado do nome (texto em `text-subtle`; só a marca, sem mudar a ordem nem a seleção).
- O balão **Effort** aparece **somente se o modelo escolhido tem `efforts` não vazio**, com exatamente os níveis dele (não mais `low/medium/high` fixos). Modelo sem níveis: o balão não é exibido.
- Trocar para um modelo cujo `efforts` não contém o effort atual: o effort volta ao padrão do modelo novo (nenhum nível enviado; o daemon descarta o effort gravado, ipc-methods.md `session.set_model`). Sem "nível mais próximo".
- Enquanto a consulta roda: balão com texto de carregando. Se falhar (`-32011`): balão desabilitado com texto de indisponível e ação de tentar de novo (`models.list` com `refresh`). Sem lista de reserva.
- Troca bloqueada durante um turno em andamento (o daemon recusa com `-32005`).
- **Modo de permissão** ("Pedir aprovação" / "Permitir tudo", alternador do composer): é **da sessão**, lido de `SessionInfo.permission_mode` e gravado por `session.set_permission_mode` no daemon. A sessão nova nasce no padrão `allow_all` ("Permitir tudo"); no plano B, reaplica o modo da sessão substituída. O indicador de "Permitir tudo" é sempre visível, e o alternador do composer é o caminho para voltar a "Pedir aprovação" por sessão. A UI não guarda o modo.

## P4. Estado "CLI não instalada" (`-32008`)
- **Modal "Nova sessão":** a CLI não instalada aparece **desabilitada**, com a etiqueta "Não instalada" em `text-subtle`. Não há botão de instalar (o ADE nunca instala).
- **Aba cuja CLI sumiu** (restauração): aba em estado inativo (P5) com o texto de "CLI não instalada" no corpo, mostrando o nome do programa (`data.program`) em fonte mono, truncado. Sem ação de reiniciar enquanto o erro persistir; a ação volta a funcionar quando a CLI existir (nova tentativa manual).
- Cor: `text-subtle`/`text-muted`; **não** usa `status-error`, pois não é falha da sessão.

## P5. Sessão inativa e restauração
- Ao abrir o app: workspaces abertos aparecem todos; o último ativo é selecionado; as sessões do ativo mostram "Retomando..." até o `session.resume` responder. Sessões dos **outros** workspaces ficam `inactive` (histórico legível) e só são retomadas quando o usuário abre/seleciona o workspace; ao selecioná-lo, mostram "Retomando..." do mesmo modo.
- Sessão `inactive` (falha ao retomar, ou workspace reaberto): aba com ícone e título em `text-muted`, ponto de estado em `text-subtle` (sem cor de estado), e, no corpo, o histórico gravado (somente leitura) acima de um aviso com a ação **Reiniciar** (`session.resume`). O composer fica desabilitado.
- Falha de retomada mostra a mensagem do daemon truncada, em `text-subtle`.
- **Retomada nativa:** mesma aba, mesmo histórico, sem divisória; o log ganha `session_resumed` (a UI não precisa exibi-lo).
- **Plano B (a CLI não retomou a conversa):** o daemon devolve uma sessão nova (`previous_session_id`) **na mesma aba**. O plano B é **automático, sem pedir confirmação**, e a nova sessão reaplica título, modelo, effort e permissão da sessão substituída; se a CLI recusar o modelo ou effort anterior, a sessão nasce no padrão da CLI e o aviso discreto informa isso. A UI mostra um aviso **discreto** (o texto "Aviso do plano B") e o histórico antigo (leitura via `events.subscribe` da sessão anterior) **acima** da conversa nova, em um bloco **recolhido** por padrão, com a divisória "Conversa anterior" e expansível por clique. O aviso "Sessão inativa" não aparece, pois a aba voltou a estar ativa. Cadeias de mais de uma troca: um único bloco, em ordem cronológica. **Pendente de aprovação**, como toda esta proposta.

## P6. Estado "CLI não autenticada" (`-32012`)
- **Modal "Nova sessão":** a CLI instalada mas sem login continua selecionável (só se descobre ao falhar); o erro de `session.create` mostra, no próprio modal, o aviso de não autenticada com o comando de login em fonte mono (`data.hint`, truncado, selecionável para copiar). Sem botão que execute o login: a Luna só orienta; o usuário loga na própria CLI.
- **Aba cuja CLI perdeu o login** (restauração): aba inativa (P5) com o aviso "CLI não autenticada" no corpo e o comando de login; a ação **Reiniciar** continua disponível (nova tentativa manual depois do login).
- **Seletor de modelo:** se `models.list` der `-32012`, o balão mostra o mesmo aviso em vez de "Modelos indisponíveis".
- Cor: `text-subtle`/`text-muted`; **não** usa `status-error` (não é falha da sessão), como em P4.
- **Pendente de aprovação**, como toda esta proposta.

## Textos aprovados
| Onde | pt-BR | English |
|---|---|---|
| Etiqueta da CLI no modal | Não instalada | Not installed |
| Corpo da aba, CLI ausente | CLI não instalada | CLI not installed |
| Complemento (com `data.program`) | Programa não encontrado: {programa} | Program not found: {program} |
| Corpo da aba, CLI sem login | CLI não autenticada | CLI not signed in |
| Complemento (com `data.hint`) | Faça login na própria CLI: {comando} | Sign in using the CLI itself: {command} |
| Retomando sessão | Retomando... | Resuming... |
| Título do aviso de sessão inativa | Sessão inativa | Inactive session |
| Texto do aviso | Não foi possível retomar esta sessão. | Could not resume this session. |
| Ação | Reiniciar | Restart |
| Modelos carregando | Carregando modelos... | Loading models... |
| Modelos indisponíveis | Modelos indisponíveis | Models unavailable |
| Ação em modelos indisponíveis | Tentar de novo | Try again |
| Fechar workspace (hover) | Fechar | Close |
| Confirmar fechar workspace (título) | Fechar workspace? | Close workspace? |
| Confirmar fechar workspace (corpo) | Há um turno em andamento ou uma permissão pendente neste workspace. | There is an active turn or pending permission in this workspace. |
| Marca do modelo padrão (`default: true`) | padrão | default |
| Fechar aba (hover) | Fechar | Close |
| Botão `+` de `Spaces` (tooltip) | Abrir pasta | Open folder |
| Botão `+` do cabeçalho (tooltip) | Nova sessão | New session |
| Sem workspace aberto (empty state) | Abra uma pasta para começar | Open a folder to start |
| Divisória do histórico recolhido (plano B) | Conversa anterior | Previous conversation |
| Aviso do plano B (dentro do bloco recolhido) | A CLI não retomou esta conversa. Esta é uma nova sessão. | The CLI could not resume this conversation. This is a new session. |
| Aviso do plano B se modelo/effort voltar ao padrão | O modelo ou effort anterior não pôde ser reaplicado; sessão criada no padrão da CLI. | The previous model or effort could not be reapplied; session created with CLI default. |

## Persistência da UI (aprovada)
Decidido nos dados (a tela depende de aprovação):
- **No daemon, por sessão:** título (`title`), `model`, `effort` e `permission_mode`, além da ordem das abas, da aba ativa e do workspace ativo. A UI lê de `SessionInfo` e escreve por `session.rename`, `session.set_model`, `session.set_permission_mode` e `workspace.update`.
- **`prefs.json`** (só do usuário, por máquina): tema, idioma, rail da sidebar e preferências visuais. Nada de títulos, modelo, effort, modo de permissão, última pasta nem modelo preferido por CLI: sessão nova usa o padrão da CLI.
- **Última pasta:** não é persistida; o seletor de pasta abre na pasta pai do workspace ativo (P1).

## Decisões registradas (eram dúvidas; valem junto com a PROPOSTA)
- **Modo de permissão:** por sessão, no daemon (`permission_mode` em `session` e `SessionInfo`; `session.create` já aceita); `allow_all` ("Permitir tudo") passa a ser o padrão de toda sessão nova (`session.create` sem `permission_mode`; decisão do usuário, 2026-12-01, que reverte a regra "nunca ligado por padrão" de business-rules.md, com o risco registrado lá). No plano B, a sessão nova reaplica o modo da sessão substituída. `prefs.json` não o guarda mais.
- **Plano B:** automático, sem confirmação (decisão do usuário, 2026-12-01; "sessão anterior" = a sessão substituída); reaplica título, modelo, effort e permissão da sessão substituída. Se a CLI recusar o `model`/`effort` anterior, a nova sessão nasce no padrão da CLI com aviso discreto (sem falhar o plano B). Referência: o Orca faz fallback automático sem confirmação e reaproveita os argumentos de lançamento originais (https://orca.dev/docs/agents/hibernation). CLI ausente, não autenticada ou erro transitório não ativam o plano B.
- **Trocar para modelo sem o effort atual:** volta ao padrão do modelo novo.
- **Fechar workspace:** confirma só com turno ativo ou permissão pendente.
- **Modelo `default`:** ganha a marca "padrão" no seletor.
- Os itens de UI acima continuam parte da PROPOSTA e dependem de aprovação.

## Dúvidas abertas
- Plano B: como cada adaptador distingue "CLI não retoma/`session_ref` inválido" de falha transitória (a verificar com fixtures reais; até lá, só o caso de CLI sem capacidade `resume` é seguro).
- Mecanismo de `session.set_permission_mode` por CLI: no Claude Code, a CLI roda sempre em `default` e `allow_all` é local ao adaptador (auto-aprova `can_use_tool`, exceto `AskUserQuestion`); ACP/Codex a especificar; mapeamento dos modos do Antigravity em aberto.

## P7. Seletor de perguntas unificado da Luna
- O seletor de perguntas pertence à **Luna** (exibido acima do composer no dock) e só aparece para **pergunta estruturada** (evento tipado `question_requested`, lido de `pending_question` da sessão ativa):
  - **Claude Code (`AskUserQuestion`):** mesmo quando `Permitir tudo` (`allow_all`) está ativo, ferramentas de sistema/arquivo/shell são auto-aprovadas no adaptador sem pedir permissão, mas `AskUserQuestion` **sempre** chega ao usuário com opções estruturadas (seleção única ou múltipla, paginação entre perguntas e opção `Outro...`). Não é permissão: chega como `question_requested` e é respondido por `question.respond` (ipc-methods.md).
  - **Outras CLIs (Codex, OpenCode, Antigravity):** sem pergunta estruturada no protocolo, seguem com o chat normal. Nenhuma detecção de pergunta por texto: o card não aparece para opções escritas na resposta.
- O usuário pode clicar em **Ignorar** a qualquer momento para dispensar o seletor (ou negar a solicitação estruturada) e responder livremente no chat.

### P7 — detalhamento do card (aprovada pelo usuário em 2026-12-01, aprovar-o-existente)
Documenta o card como está em `crates/luna-ui/src/question_card.rs` e `render_question_card` (`main.rs`). Aprovação do que já existe: nenhuma decisão nova de design.

**Componentes** (card no dock, acima do composer; fundo `bg_surface`, borda `perm_border`, raio 10 px, padding 12 px):
- Cabeçalho: badge (`header` da pergunta; sem `header`, "Pergunta"), contador `n / total` só com mais de uma pergunta, e **Ignorar** à direita.
- Texto da pergunta (13 px, medium).
- Lista de opções: marcador (`○`/`●` seleção única; `☐`/`☑` múltipla), rótulo (12,5 px, medium) e descrição opcional (11 px, muted).
- **Outro...** como última opção, com o mesmo marcador. Ativa, mostra o campo de texto abaixo (placeholder `Escreva sua resposta...`).
- Rodapé: **Voltar** à esquerda (só a partir do 2º passo); à direita **Próxima** ou, no último passo, **Enviar resposta**.

**Limites de texto e altura** (aprovado pelo usuário em 2026-12-02, pacote Confortável). Truncamento só na UI: o protocolo e o adaptador enviam o texto inteiro, e a resposta é por índice.
- Badge: largura máxima 180 px, 1 linha, com reticências. Nunca decide a largura do cabeçalho.
- Texto da pergunta: até 6 linhas, corte limpo (sem reticências; o `line_clamp` do gpui 0.2.2 não as desenha).
- Rótulo da opção: até 2 linhas. Descrição da opção: até 3 linhas.
- Lista de opções (incluindo **Outro...** e o campo de texto): altura máxima 320 px, com rolagem vertical.
- Cabeçalho (badge, contador, **Ignorar**) e rodapé (**Voltar**, **Próxima** / **Enviar resposta**) fixos, fora da área de rolagem. Os botões não encolhem nem mudam de largura por causa do texto.

**Estados:**
- Botão de avanço desabilitado (fundo `bg_surface_elevated`, texto `text_subtle`, sem cursor de clique) enquanto o passo não tem resposta.
- Seleção única: escolher uma opção substitui a do passo; escolher **Outro...** remove a opção e ativa o campo.
- Múltipla escolha: opções e **Outro...** alternam. Resposta = rótulos unidos por `, `, com o texto de Outro no fim.
- Outro ativo com texto vazio não conta como resposta.
- Estado por passo: respostas, opções marcadas, **Outro...** ativo e seu texto são mantidos ao avançar e voltar. Escolher uma opção num passo não desativa **Outro...** dos outros passos.
- **Estado por sessão:** cada sessão tem o seu seletor. Trocar de sessão e voltar restaura passo, respostas, **Outro...** ativo e o texto digitado. O campo de texto é único e é recarregado na troca de sessão.
- O estado zera **só na sessão do evento**, quando chega `question_requested` (pergunta nova), `question_resolved` ou `turn_finished`. Evento de outra sessão não mexe no seletor da sessão exibida. Sessão fechada tem o estado descartado.
- **Envio:** **Ignorar** e **Enviar resposta** não limpam o estado ao clicar. Enquanto o envio aguarda, novos cliques são ignorados. O estado sai com `question_resolved` ou `turn_finished`. Se `question.respond` falhar, o envio destrava e as respostas são mantidas para nova tentativa; o erro aparece no banner de erro existente.

**Fluxo:**
- **`AskUserQuestion` (`pending_question` da sessão ativa, vindo de `question_requested`):** **Ignorar** envia `question.respond` com `dismissed`. **Enviar resposta** envia `answered` com `answers` (uma entrada por pergunta, `selected` por índice; ver ipc-methods.md).
- **`AskUserQuestion` sem perguntas legíveis** (inclui dois textos de pergunta iguais): não há card nem linha de permissão. O adaptador Claude nega sozinho (`deny`) e emite `raw`. Decisão do usuário em 2026-12-02, PR B1: opção **Negar sozinho + aviso**. Essa opção substituiu a de 2026-12-02 que previa a linha de permissão só com **Negar**.

**Textos usados no código:**

| Onde | pt-BR | en |
|---|---|---|
| Badge padrão | Pergunta | Question |
| Cabeçalho | Ignorar | Skip |
| Opção de texto livre | Outro... | Other... |
| Placeholder do campo Outro | Escreva sua resposta... | (fixo, não traduzido) |
| Rodapé, passo anterior | Voltar | Back |
| Rodapé, passo intermediário | Próxima | Next |
| Rodapé, último passo | Enviar resposta | Submit answer |
| Linha de permissão genérica (com **Permitir**; não aparece para `AskUserQuestion`, ver acima) | Negar | Deny |

**Decisão (usuário, 2026-12-02):** texto de várias linhas (pergunta, rótulo e descrição) usa corte limpo, sem reticências; só o badge (1 linha) as tem.

**Pendências conhecidas (fora desta revisão):** verificação visual dos limites na GUI. O card usa `question_requested`/`question.respond` (E7).

**Débitos documentados (fora desta revisão, sem correção):**
- P7.1: o fim do turno não limpa `questions` nem `perms` do tradutor Claude (`TurnFinished`). O estado do card zera no `turn_finished` (ver acima), mas a pergunta pendente do tradutor pode continuar e reabrir o card com seletor vazio.
- P7.2: replay de histórico gravado antes da v2 pode conter `permission_requested` de `AskUserQuestion`, exibido como linha de permissão.
- P7.4: o reset por chave no render não limpa o campo "Outro..." se `pending_question` mudar sem passar por evento. A limpeza do campo só ocorre em `aplica_evento`.
- P7.5: cliques em opções e em "Outro..." ainda alteram as seleções durante `submitted`. Só o botão de envio é bloqueado.
- P7.6: `submitted` não tem sinal visual, e **Ignorar** também fica bloqueado durante o envio. Risco baixo: só trava se `question_resolved` nunca chegar (libera no `turn_finished`).
- P7.7: ordem de `QuestionRespondFailed`/`banner_error`, `sync_question_input` e descarte no `SessionClosed` só são verificáveis na GUI.
- Auto scroll (A1): `sincroniza_itens` só acrescenta linhas. A lista encolhe apenas com reset (troca de sessão); hoje nenhum fluxo remove itens sem reset.

**Resolvido:**
- P7.3: o estado do card (respostas por passo) é preservado quando o envio falha. Resolvido: envio marcado até `question_resolved`/`turn_finished`; erro de `question.respond` destrava e mantém as respostas (ver "Envio" acima). Sem novo texto de UI.
- Detecção de pergunta por texto (antiga "Origem B"): removida por decisão do usuário. Só `pending_question` abre o card.
