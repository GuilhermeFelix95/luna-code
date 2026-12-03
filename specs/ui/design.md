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
- **Rodapé:** item **Configurações** (ícone de engrenagem), botão compacto apenas com ícone de medidor (`icons/gauge.svg`) que abre o balão de cotas (5h e semanal + tempo para resetar por CLI; ver P14) e, logo abaixo, status do `daemon` + caminho completo (`cwd`) da pasta atual.

### 2. Área Principal do Chat
- **Cabeçalho (`44 px`, estilo Herdr):** sem título de conversa nem caminho; exibe as **abas/cards das CLIs** com seus ícones oficiais (com feixe de luz contínuo circulando a borda da aba focada na cor da marca da CLI, acelerando enquanto `Working`) e um botão **`+`** (somente ícone) à direita para abrir um agente na pasta atual.
- **Stream de mensagens (`max-width: 680 px`, virtualizado com `ListState`):**
  - **Empty state:** ícone da Lua Crescente, CLI + workspace atual e atalhos quando não há mensagens.
  - **Usuário / Assistente / Raciocínio / Ferramentas:** usuário em bloco discreto à direita; assistente sem caixa com renderização Markdown completa (títulos, listas, blocos de código, código inline, itálico e negrito destacado em `text-bold-accent` no modo Dark, nunca exibindo asteriscos crus); raciocínio em bloco minimalista recolhido por padrão (`▸ Pensando...` com indicador ativo durante o turno e `▸ Raciocínio` após finalizar, sem preview no cabeçalho, expandindo em texto com borda lateral sutil à esquerda; oculto se vazio); ferramentas consecutivas agrupadas em bloco colapsável único (`N ações concluídas ▸`) com resumo legível por ação ao expandir.
  - **Auto scroll (aprovado pelo usuário em 2026-12-02):** o chat segue o fim enquanto o usuário está no fim, inclusive durante o streaming (deltas que crescem o último item). Se o usuário rolar para cima, a rolagem pausa e nenhum item nem delta novo a puxa; ao voltar ao fim, retoma. Troca de sessão e abertura da conversa vão ao fim. Envio do próprio usuário (composer e **Enviar agora**) vai ao fim, mesmo pausado. A fila disparada pelo sistema, ao fim de um turno, não força a rolagem quando pausado; acompanha o fim quando o chat está seguindo. Sem botão novo.
- **Dock inferior (`max-width: 680 px`):**
  - **Fila de mensagens** acima do composer quando houver instruções enfileiradas durante um turno ativo (com **Enviar agora** interrompendo o turno atual e **✕** para remover).
  - **Card de permissão** fixo acima do composer quando houver pedido pendente.
  - **Composer** (P8 a P10) com balões ancorados para **Modelo** (lista vinda de `models.list` do daemon, não descoberta pela UI; com scroll e sem opção "Padrão"), **Effort** (`low`, `medium`, `high`), indicador circular da **janela de contexto** (`%`) e o botão **Pedir aprovação / Permitir tudo**.

### 3. Sidebar Direita (`44 px` rail + `220–560 px` painel redimensionável (P12), transição slide `200 ms` ease-out)
- **Rail direito (`44 px`, sempre visível):** ícones para **Arquivos**, **Git** (com badge quando há alterações) e **Terminal**. Clicar em um ícone abre ou alterna o painel direito diretamente naquela seção; clicar novamente no ícone ativo recolhe o painel.
- **Arquivos:** árvore de arquivos da pasta do workspace ativo (ignorando `.git`, `target`, `node_modules`) e expandir/recolher pastas. Clicar em um arquivo abre-o na área central em **split view** ao lado do chat, com edição por linha e salvamento (`Salvar` / `Ctrl+S`).
- **Git / Alterações:** quando o workspace é repositório Git, exibe branch, lista de alterações, diff colorido, stage/unstage e commit rápido (P11); quando não há Git, calcula o diff via snapshot local da sessão.
- **Card resumo de alterações (estilo Orca):** exibido no final do chat **somente quando houver alterações** no workspace e o turno estiver concluído (`N arquivos alterados +X -Y`), com linhas expansíveis por arquivo.
- **Terminal:** terminal interativo real (PTY) no `cwd` do workspace ativo.

### 4. Modais do MVP
- **Configurações (por seções, 2 colunas):** menu lateral à esquerda (`Temas`, `Idiomas`, `Notificações`; P13) e painel à direita exibindo apenas as opções da seção ativa (Dark AMOLED / Light; PT-BR / English).
- **Nova sessão (`+` no cabeçalho):** escolha de CLI no workspace ativo (sem seletor de pasta). CLIs não instaladas ficam desabilitadas com a etiqueta "Não instalada".
- **Fechar workspace:** modal de confirmação exibido somente se houver turno ativo (`turn_active`) ou permissão pendente (`pending_permission`).
- **Busca no histórico (`Ctrl+K`)** e **Renomear sessão**.
- **Persistência:** controlada conforme a seção "Persistência da UI (aprovada)" abaixo.

---

# Regras Aprovadas (P1–P6)

> Aprovado pelo usuário em 2026-12-01 (Mockup v10). **Cores: somente os tokens de `tokens.md`; nenhum token novo.** Vale para P1–P6; os tokens novos de P8–P14 entram em `tokens.md` §4 (Decisões 3). Textos: só os listados em "Textos aprovados".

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
- **Plano B (a CLI não retomou a conversa):** o daemon devolve uma sessão nova (`previous_session_id`) **na mesma aba**. O plano B é **automático, sem pedir confirmação**, e a nova sessão reaplica título, modelo, effort e permissão da sessão substituída; se a CLI recusar o modelo ou effort anterior, a sessão nasce no padrão da CLI e o aviso discreto informa isso. A UI mostra um aviso **discreto** (o texto "Aviso do plano B") e o histórico antigo (leitura via `events.subscribe` da sessão anterior) **acima** da conversa nova, em um bloco **recolhido** por padrão, com a divisória "Conversa anterior" e expansível por clique. O aviso "Sessão inativa" não aparece, pois a aba voltou a estar ativa. Cadeias de mais de uma troca: um único bloco, em ordem cronológica.

## P6. Estado "CLI não autenticada" (`-32012`)
- **Modal "Nova sessão":** a CLI instalada mas sem login continua selecionável (só se descobre ao falhar); o erro de `session.create` mostra, no próprio modal, o aviso de não autenticada com o comando de login em fonte mono (`data.hint`, truncado, selecionável para copiar). Sem botão que execute o login: a Luna só orienta; o usuário loga na própria CLI.
- **Aba cuja CLI perdeu o login** (restauração): aba inativa (P5) com o aviso "CLI não autenticada" no corpo e o comando de login; a ação **Reiniciar** continua disponível (nova tentativa manual depois do login).
- **Seletor de modelo:** se `models.list` der `-32012`, o balão mostra o mesmo aviso em vez de "Modelos indisponíveis".
- Cor: `text-subtle`/`text-muted`; **não** usa `status-error` (não é falha da sessão), como em P4.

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

## Decisões registradas (eram dúvidas; valem junto com P1–P6)
- **Modo de permissão:** por sessão, no daemon (`permission_mode` em `session` e `SessionInfo`; `session.create` já aceita); `allow_all` ("Permitir tudo") passa a ser o padrão de toda sessão nova (`session.create` sem `permission_mode`; decisão do usuário, 2026-12-01, que reverte a regra "nunca ligado por padrão" de business-rules.md, com o risco registrado lá). No plano B, a sessão nova reaplica o modo da sessão substituída. `prefs.json` não o guarda mais.
- **Plano B:** automático, sem confirmação (decisão do usuário, 2026-12-01; "sessão anterior" = a sessão substituída); reaplica título, modelo, effort e permissão da sessão substituída. Se a CLI recusar o `model`/`effort` anterior, a nova sessão nasce no padrão da CLI com aviso discreto (sem falhar o plano B). Referência: o Orca faz fallback automático sem confirmação e reaproveita os argumentos de lançamento originais (https://orca.dev/docs/agents/hibernation). CLI ausente, não autenticada ou erro transitório não ativam o plano B.
- **Trocar para modelo sem o effort atual:** volta ao padrão do modelo novo.
- **Fechar workspace:** confirma só com turno ativo ou permissão pendente.
- **Modelo `default`:** ganha a marca "padrão" no seletor.
- Itens aprovados junto com P1–P6 em 2026-12-01.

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

## P8. Composer

> Aprovado pelo usuário em 2026-12-02 (mockup interativo, seção A). Cores e medidas em `tokens.md` §4. Balões Modelo, Effort e modo de permissão seguem P3.

**Componentes** (caixa do composer no dock, até 680 px de largura):
- Caixa: fundo `bg-surface`, borda `border-subtle` de 1 px, raio 10 px, padding 10 px vertical e 12 px horizontal. Com foco: borda `text-primary` e anel de 1 px `border-hover`.
- Campo multilinha: sans 13 px, linha de 20 px, placeholder em `text-subtle`, sem borda.
- Linha de controles, sempre abaixo do campo: Modelo e Effort (P3), indicador de contexto (anel circular de P3; Decisões 6), modo de permissão (P3) e **Enviar** (círculo de 28 px com seta).
- Cards de comando (P10) acima do campo, dentro da caixa.

**Comportamento:**
- Enter envia. Shift+Enter quebra linha. Enter durante composição de IME não envia.
- Altura: de 1 linha (20 px) até 8 linhas (160 px). Acima disso, o campo rola por dentro. A altura acompanha o conteúdo.
- **Enviar** fica desabilitado (fundo `bg-elev`, ícone `text-subtle`) sem texto e sem card. Com card e sem texto, envia. Enter com o botão desabilitado não faz nada.
- Enviar limpa o texto e envia texto e card (P10). Após o envio, o card sai do composer e aparece no chat (Decisões 11).
- O botão Enviar fica na linha de controles e nunca se sobrepõe ao texto.

**Estados:** vazio (placeholder), digitando, 1 linha, 8 linhas (limite), mais de 8 linhas (rolagem interna), com card, enviar desabilitado.

**Textos:**

| Onde | pt-BR | English (proposta) |
|---|---|---|
| Placeholder (existente) | Enviar instrucao... (Enter envia) | Send instruction... (Enter sends) |
| Botão Enviar (ícone, tooltip, aria) | Enviar | Send |
| Ajuda de teclado † | Enter envia · Shift+Enter quebra linha | Enter sends · Shift+Enter adds a line |
| Tooltip do indicador de contexto † | Janela de contexto | Context window |
| Aria do campo † | Instrução para a CLI | Instruction for the CLI |

> Desvios de implementação (2026-12-02): o anel de foco da caixa (acima, "Componentes") ainda não foi implementado. O botão **Interromper** (durante o turno) fica na linha do campo, à direita; P8 não o especifica.

## P9. Menu «/»

> Aprovado pelo usuário em 2026-12-02 (mockup interativo, seção B). A escolha de um item cria card (P10), não insere texto.

**Abertura e filtro:**
- Abre quando o texto do campo começa com `/` e ainda não tem espaço. Filtra por nome e por descrição, sem diferenciar maiúsculas. Com filtro, dentro de cada grupo a ordem é: nome igual ao filtro, nome que começa com o filtro, nome que contém o filtro, e só a descrição contém; em cada faixa vale a ordem original. Sem filtro, ordem original. *(decisão do usuário)*
- Abre acima do composer, com a largura do composer, altura máxima de 260 px e rolagem interna. Raio 10 px, fundo `bg-elev`, borda `border-hover`, sombra.
- Fecha com Esc (volta a abrir quando o texto mudar), ao escolher um item ou quando o texto ganha espaço.

**Grupos** (nesta ordem; grupo sem itens não aparece): `Comandos da CLI`, `Skills globais`, `Skills do projeto`. Skills aparecem com `/` e são invocadas por `/nome`, como os comandos da CLI (Decisões 12).

**Item:** nome (mono 12 px, até 42% da largura), descrição (12 px, `text-muted`, uma linha, com reticências) e etiqueta de origem (`CLI`, `Global`, `Projeto`; 10,5 px, `text-subtle`, borda `border-subtle`).

**Teclado e mouse:** ↑ e ↓ navegam sem dar a volta. Enter ou Tab escolhem o item ativo. Esc fecha. Clique escolhe. Item ativo: fundo `bg-surface` com contorno de 1 px `border-hover`.

**Estados:**
- Carregando: spinner (10 px) e texto.
- Vazio: sem itens, ou nenhum resultado para o filtro.
- Normal: grupos com itens.
- Muitos itens: a lista rola dentro do limite de altura. Não há limite de quantidade definido (ver Pendências).

**Textos:**

| Onde | pt-BR | English (proposta) |
|---|---|---|
| Grupo | Comandos da CLI | CLI commands |
| Grupo | Skills globais | Global skills |
| Grupo | Skills do projeto | Project skills |
| Etiqueta de origem | CLI · Global · Projeto | CLI · Global · Project |
| Carregando | Carregando comandos... | Loading commands... |
| Vazio | Nenhum comando encontrado | No commands found |
| Ajuda de teclado | ↑ ↓ navegar · Enter escolher · Esc fechar | ↑ ↓ navigate · Enter choose · Esc close |
| Aria da lista † | Comandos disponíveis | Available commands |

## P10. Card de comando

> Aprovado pelo usuário em 2026-12-02 (mockup interativo, seção C).

**Composer:**
- Escolher um item no menu (P9) cria um card acima do campo: nome do comando (mono, truncado) e botão X de 20 px. O texto `/...` digitado para abrir o menu é substituído pelo card (Decisões 10).
- Um card por composer. Escolher outro substitui o atual (comportamento do mockup).
- O usuário digita os argumentos no campo, depois do card.
- Com card e sem texto, Enviar fica habilitado (P8).

**Chat:**
- O card vai para o chat dentro de uma bolha do usuário (`bg-elev`, raio 10 px, até 82% da coluna, alinhada à direita).
- Card: fundo `bg-surface`, raio 10 px, padding 8 px × 10 px, texto de 12,5 px. Linha 1: nome do comando (mono, `text-primary`). Linha 2: argumentos (`text-muted`, quebra em qualquer ponto). Sem argumentos, não há linha 2.

**Feixe de luz** (mesma animação da aba focada, P2):
- Contorno de 1,5 px na cor da marca da CLI, dando a volta na borda. Cauda em gradiente de 190° a 330° e cabeça sólida de 330° a 360°.
- Cores: Claude Code `brand-claude` (`#D97757`); Codex `brand-codex` (`#10A37F`); OpenCode indefinida (ver Pendências).
- Velocidade (proposta do mockup, sem número aprovado): 6 s por volta com a CLI parada; 1,6 s com a CLI trabalhando.
- Muda ao vivo quando o estado da CLI muda, inclusive nos cards que já estão no chat.
- Movimento reduzido: o mockup desliga o feixe (`prefers-reduced-motion`). No app, não definido (ver Pendências).

**Estados:** CLI parada, CLI trabalhando, com argumentos, sem argumentos, card no composer, card no chat.

**Textos:**

| Onde | pt-BR | English (proposta) |
|---|---|---|
| Aria do X do card | Remover comando {nome} | Remove command {name} |

**Decisões de implementação do menu «/» e do card no composer (PR 11; padrão, revisável):**
- O menu só abre com sessão selecionada e composer habilitado; "sem espaço" inclui quebra de linha.
- O nome aparece com barra (`/review`) no menu e no card. O card é único por composer (não por sessão).
- Enter com o menu aberto e nada a escolher não faz nada. Botão Enviar e Ctrl+Enter com o menu aberto enviam o texto literal (ex.: `/rev`), sem card.
- Tab escolhe o item com o menu aberto; com o menu fechado mantém o comportamento anterior.
- Estilos sem valor na spec: cabeçalho de grupo 11 px `text-subtle`; ajuda de teclado 11 px `text-subtle`; etiqueta de origem com raio 4 px; card no composer com fundo `bg-elev` e raio 6 px; contorno inativo do item transparente.
- Spinner de "Carregando comandos...": anel estático de 10 px (o app não tem animação de spinner).
- O aria do X ("Remover comando {nome}") não existe no gpui 0.2.2: vira tooltip com o mesmo texto. `hint` do comando não é exibido.
- Nesta etapa o texto enviado é `/nome argumentos`. A bolha no chat virou card na PR 12 (ver abaixo).
- Não validado na GUI: posição e rolagem do menu, truncamento, foco após clique, Tab, estados Carregando e Vazio.

**Decisões de implementação do card no chat (PR 12; padrão, revisável):**
- **Reconhecimento:** a mensagem do usuário vira card quando, sem espaços à esquerda, começa com `/nome` e `nome` (sem a barra, comparação exata) está em `commands_available` da sessão. Argumentos: o resto do texto sem espaços nas pontas; quebras internas são preservadas. Texto que não casa (ex.: `/rev`, ou nome fora da lista) segue como bolha de texto comum. Regra em `command_card.rs`, testada.
- **Histórico (conversa anterior):** card estático, sem feixe. Reconhece os comandos da lista da sessão atual.
- **Feixe do card:** mesmo traçado da aba (`tab_beam.rs`), com espessura de 1,5 px e 6 s por volta parado / 1,6 s trabalhando (`tokens.md` §4.2). A aba mantém 1,75 px, 3,6 s e 1,5 s, sem mudança. Cor pela CLI da sessão (`beam_color`). Muda com `turn_active` da sessão, inclusive nos cards já no chat.
- **Medidas sem valor na spec:** bolha com o mesmo padding do texto do usuário (12 × 8 px); card com 10 × 8 px; 2 px entre a linha do nome e a dos argumentos. Bolha até 82% da coluna só para comandos; mensagens de texto continuam com 560 px.
- **Texto longo:** o nome é truncado com reticências; os argumentos quebram por palavra e, sem ponto de quebra, por caractere. Nenhum dos dois estoura a bolha.
- **Cor do OpenCode:** usa a cor de fallback atual de `beam_color` (`#CBD5E1`), não `brand-opencode`. Pendência (ver Pendências).
- **Movimento reduzido:** não implementado; o feixe gira sempre, como a aba. Pendência.
- **Custo:** cada card visível no chat pede quadro de animação continuamente, como a aba. Não medido com vários cards.
- **Não validado na GUI:** aparência real do feixe, quebra dos argumentos, truncamento do nome e atualização ao vivo ao mudar `turn_active`.

## P11. Painel Git

> Aprovado pelo usuário em 2026-12-02 (mockup interativo, seção D). Referência de comportamento e estrutura: Orca (licença MIT). Nenhum texto, ícone ou código do Orca foi copiado. Largura: 320 px padrão, 220 px mínimo (P12).

**Estrutura:**
- Cabeçalho (mínimo 42 px): nome da branch (mono 12 px, truncado) · contador de arquivos (pílula de 11 px, `text-muted`; mostra `…` durante o carregamento) · botão **Atualizar** (ícone, 24 px).
- Barra de lote: aparece só com seleção (fundo `bg-elev`, 11,5 px), logo abaixo do cabeçalho.
- Corpo com rolagem: seções recolhíveis.
- Rodapé de commit fixo, fora da rolagem.

**Seções** (cabeçalho de 30 px: seta ▸/▾ de 10 px, título 12 px semibold, contador em peso normal e `text-muted`, ações à direita). Clique, Enter ou Espaço recolhe ou expande. Ordem: Preparadas, Alterações, Conflitos (só aparece se houver conflito).
- **Preparadas:** ação `Despreparar todos`.
- **Alterações:** ações `Preparar todos` e `Descartar tudo` (ícone de lixeira; abre o modal de confirmação, G2.25). Afeta só os arquivos desta seção (Decisões 16).
- **Conflitos:** sem ações por arquivo.

**Linha de arquivo** (28 px; hover em `bg-surface`, `tokens.md` §3):
- Seleção: checkbox de 13 px que aparece no hover, e fica sempre visível enquanto há seleção. Ctrl (⌘ no macOS) + clique alterna a seleção da linha.
- Ícone de tipo: badge de 20 × 15 px com a extensão (2 caracteres em maiúsculas; `··` sem extensão), mono 8,5 px (tamanho em aberto, ver Pendências).
- Nome (12 px, medium, `text-primary`) e pasta (11 px, `text-subtle`). O nome tem prioridade; a pasta trunca primeiro. Tooltip com o caminho completo.
- Letra de status (mono 11 px, semibold), na cor do status: M `status-working`, A `status-idle`, D `status-error`, R `text-muted`, U `text-subtle`, C `status-permission`. Tooltips em Textos.
- Ações por arquivo: camada sobreposta à direita (recuo de 22 px da borda, gradiente de transparente a `bg-elev`), que aparece no hover ou foco e não ocupa largura. Botões de 11 px, fundo `bg-surface`, borda `border-hover`, raio 6 px.
  - Preparado: `Despreparar`.
  - Não preparado: `Preparar` e `Descartar`.
  - Conflito: nenhuma ação.
- **Descartar** (por arquivo) e **Descartar tudo** abrem o **modal de confirmação** (G2.25). Só um alvo (arquivo ou Descartar tudo) fica em confirmação por vez. `Preparar` cancela a confirmação.
- Arquivo não rastreado (`U`) só é apagado depois de o modal dizer que o arquivo será apagado permanentemente (G2.25).

**Seleção múltipla e barra de lote:**
- Linha selecionada: fundo `bg-selection` (token novo, `tokens.md` §4).
- Barra: `N selecionados` · `Preparar (N)` (só arquivos não preparados e sem conflito) · `Despreparar (N)` (só preparados) · `Limpar`.
- Botão com contagem zero fica desabilitado. Após executar, a seleção é limpa.

**Rodapé de commit (fixo):**
- Caixa de mensagem: fundo `bg-code-block`, 12 px / 18 px, altura mínima de 30 px, máxima de 102 px (5 linhas), depois rola. Enter quebra linha. Ctrl+Enter (⌘+Enter) executa **Commit**.
- Botão dividido: **Commit** (ação principal, 30 px de altura) e uma seta de 30 px que abre o menu `Commit`, `Commit e Push`, `Commit e Sync`. O texto do botão não muda de largura.
- Motivo do botão desabilitado, pelo primeiro que se aplica:
  1. `Resolva os conflitos antes de commitar` (há conflitos).
  2. `Prepare ao menos um arquivo` (nenhum arquivo preparado).
  3. `Escreva a mensagem do commit`.
- O motivo aparece numa linha de 11 px (`text-subtle`), com reticências, e também como tooltip do botão. Com o botão habilitado, a linha mostra o retorno da última ação (ex.: `Commit criado.`).
- O menu abre acima da linha de commit, com a largura do rodapé menos 20 px, fundo `bg-elev`, borda `border-hover` e raio 8 px.
- Nenhum botão da lista se sobrepõe à caixa de mensagem.

**Estados:**
- Carregando: três barras de esqueleto (`bg-elev`) e `Carregando alterações...`; contador `…`; Commit desabilitado sem motivo.
- Sem alterações: `Nenhuma alteração`; Commit desabilitado com o motivo de arquivo preparado.
- Pasta sem Git: `Esta pasta não é um repositório Git.` sem ação; Commit desabilitado com o mesmo texto.
- Erro: `Não foi possível ler o Git desta pasta.` e `Tentar de novo`; Commit desabilitado sem motivo.
- Muitos arquivos: lista virtualizada (`ListState`, como o chat), sem limite de quantidade; contador no cabeçalho (Decisões 17).

**Fluxo:** abrir o painel carrega o estado do Git. Preparar, despreparar ou descartar atualiza a lista e o contador. **Commit** remove os arquivos preparados da lista, limpa a mensagem e mostra o retorno. **Commit e Push** faz o commit e depois `git push`, sem `--force`. **Commit e Sync** faz o commit e depois `git pull --ff-only` e `git push`. Sem upstream, nada cria upstream: o erro orienta o usuário. Falha em qualquer etapa vai ao banner de erro existente e mantém o commit local (a mensagem é limpa). Se o commit falhar, nada é enviado. Durante a execução, o botão fica desabilitado (Decisões 18).

**Textos:**

| Onde | pt-BR | English (proposta) |
|---|---|---|
| Atualizar (ícone, tooltip) | Atualizar | Refresh |
| Seção | Preparadas | Staged |
| Seção | Alterações | Changes |
| Seção | Conflitos | Conflicts |
| Ação da seção | Preparar todos | Stage all |
| Ação da seção | Despreparar todos | Unstage all |
| Ação da seção (ícone, tooltip) | Descartar tudo | Discard all |
| Confirmação de descarte | Modal (G2.25) | Modal (G2.25) |
| Ação de arquivo | Preparar | Stage |
| Ação de arquivo | Despreparar | Unstage |
| Ação de arquivo | Descartar | Discard |
| Barra de lote | {N} selecionados | {N} selected |
| Barra de lote | Preparar ({N}) | Stage ({N}) |
| Barra de lote | Despreparar ({N}) | Unstage ({N}) |
| Barra de lote | Limpar | Clear |
| Placeholder do commit | Mensagem do commit | Commit message |
| Botão de commit | Commit | Commit |
| Menu do commit | Commit e Push | Commit and Push |
| Menu do commit | Commit e Sync | Commit and Sync |
| Motivo (conflitos) | Resolva os conflitos antes de commitar | Resolve conflicts before committing |
| Motivo (sem preparados) | Prepare ao menos um arquivo † | Stage at least one file |
| Motivo (sem mensagem) | Escreva a mensagem do commit | Write the commit message |
| Retorno da ação (existente) | Commit criado. | Commit created. |
| Retorno (Commit e Push, padrão) | Commit criado e enviado. | Commit created and pushed. |
| Retorno (Commit e Sync, padrão) | Commit criado e sincronizado. | Commit created and synced. |
| Erro (sem upstream, padrão) | Esta branch não tem upstream. Rode `git push -u origin {branch}` no terminal. | This branch has no upstream. Run `git push -u origin {branch}` in the terminal. |
| Erro (falha de push, padrão) | Falha no push: {mensagem} | Push failed: {message} |
| Erro (falha de sync, padrão) | Falha na sincronização: {mensagem} | Sync failed: {message} |
| Confirmação com não rastreados (padrão) | Texto do modal (G2.25) | Modal text (G2.25) |
| Carregando | Carregando alterações... | Loading changes... |
| Vazio | Nenhuma alteração | No changes |
| Pasta sem Git | Esta pasta não é um repositório Git. | This folder is not a Git repository. |
| Erro | Não foi possível ler o Git desta pasta. | Could not read Git for this folder. |
| Erro (ação) | Tentar de novo | Try again |
| Tooltip M | Modificado | Modified |
| Tooltip A | Adicionado | Added |
| Tooltip D | Excluído | Deleted |
| Tooltip R | Renomeado | Renamed |
| Tooltip U | Não rastreado | Untracked |
| Tooltip C | Conflito | Conflict |
| Aria do checkbox † | Selecionar {nome} | Select {name} |
| Aria do menu do commit † | Mais opções de commit | More commit options |

## P12. Janela estreita e painel direito

> Aprovado pelo usuário em 2026-12-02 (mockup interativo, seção E). O mockup usa 900 px como corte; a decisão é 928 px (Decisões 2).

**Medidas:**
- Breakpoint: largura da janela **≤ 927 px** = estreita; **≥ 928 px** = larga.
- Sidebar esquerda: 204 px (larga) ou rail de 44 px (estreita). Rail direito de 44 px sempre visível.
- Painel direito: 220 a 560 px, padrão 320 px (mínimo 220 px, Decisões 1).
- Largura mínima da janela: 640 px (Decisões 20).
- Chat: nunca abaixo de ~360 px. O corte de 928 px é 204 + 44 + 320 + 360: a largura em que o painel padrão ainda deixa 360 px de chat. Derivação confirmada (Decisões 2 e 20).

**Janela larga (≥ 928 px):** o painel empurra o chat. Fica entre o chat e o rail direito. Largura máxima: janela − 608 px (Decisões 20).

**Janela estreita (≤ 927 px):**
- A sidebar vira rail de 44 px: sem rótulos; cada workspace vira a inicial de 2 letras (30 × 30 px, raio 8 px); Configurações e Cotas ficam só com ícone. O ponto de estado de P1 fica no rail (Decisões 7).
- O painel abre por cima do chat, à esquerda do rail direito. Um fundo escurecido (`backdrop`) cobre a janela, exceto o rail. O painel tem sombra à esquerda (`shadow-card`, `tokens.md` §4.1). Largura máxima: min(560 px, 90% da janela) (Decisões 20).
- Fecha com: clique no fundo escurecido, Esc, ou novo clique no ícone ativo do rail. Clicar em outro ícone do rail troca a seção.

**Painel (larga e estreita):** cabeçalho de 44 px com o nome da seção (`Arquivos`, `Git`, `Terminal`). O conteúdo rola abaixo do cabeçalho. Ícone Git do rail mostra badge com a contagem de alterações (`99+` acima de 99; Decisões 22). Abre e fecha com slide de 200 ms ease-out (Decisões 21).

**Estados:** painel fechado; aberto na janela larga; aberto na janela estreita; janela estreita com painel fechado.

**Textos:**

| Onde | pt-BR | English (proposta) |
|---|---|---|
| Aria do fundo escurecido † | Fechar painel | Close panel |
| Aria do rail direito † | Painel direito | Right panel |

**Decisões de implementação da P12 (G3; padrão, revisável):**
- Altura mínima da janela: sem mínimo (só a largura mínima de 640 px).
- Iniciais do rail: as 2 primeiras letras do nome do workspace.
- Badge de contagem do rail: pílula de 15 px, 11 px, fundo `text-primary` e texto invertido, deslocada para fora do canto superior direito do ícone.
- Sombra do painel sobreposto: deslocamento `-16px 0 40px` (P12 prevalece sobre o §4.1 de `tokens.md`).
- O fundo escurecido cobre a janela inteira exceto o rail direito (escurece também a sidebar esquerda).
- Ctrl+B e o botão de expandir na janela estreita só alteram a preferência; o efeito aparece quando a janela alarga.
- Esc fecha o painel só na janela estreita.
- O fundo escurecido aparece e some sem fade (a spec só define o slide do painel).
- Não validado na GUI: sobreposição e clique no fundo, sombra, badge, iniciais longas, Esc com foco em campo, slide ao cruzar 928 px, janela de 640 px.

## P13. Notificações

> Aprovado pelo usuário em 2026-12-02 (mockup interativo, seção F).

**Configurações:** terceiro item do menu lateral, depois de `Temas` e `Idiomas`: `Notificações`. O layout é o de duas colunas já definido (menu à esquerda, conteúdo à direita). Abaixo de 560 px de largura, o mockup troca o menu por uma faixa horizontal; regra do app não definida (ver Pendências).

**Chaves** (ambas começam **ligadas**; tamanho 36 × 20 px):
- `Toast do Windows`: avisa também com a janela da Luna em foco.
- `Som da Luna`: toca um som curto junto do aviso. O som é embutido no app, não é o som do sistema.
- Ligada: trilho `text-primary`, bolinha `text-primary-fg` à direita. Desligada: trilho `bg-elev` com borda `border-hover`, bolinha `text-subtle` à esquerda.

**Eventos que notificam:** pergunta pendente (`question_requested`), permissão pendente, turno concluído, erro na sessão.

**Regras:**
- Notifica mesmo com a janela da Luna em foco.
- O toast só informa. Clicar no aviso não ativa a janela (v1).
- Conteúdo do aviso: linha de título com o nome do evento; linha 2 com `{CLI} · {pasta}`, a pasta truncada com reticências; nome do app `Luna Code`.
- Som sem aviso: com `Toast do Windows` desligada e `Som da Luna` ligada, o evento real toca só o som, como o botão Testar (Decisões 23).
- Com as duas chaves desligadas, nenhum evento dispara.
- Na 1ª execução, o app cria um atalho no Menu Iniciar com o AppUserModelID da Luna (decisão do usuário).

**Botão Testar:** dispara o evento escolhido no grupo de opções, respeitando as chaves atuais, e mostra o resultado ao lado do botão. A pré-visualização do mockup é só ilustrativa: o aviso real é do Windows, com cores nativas (não são tokens da Luna).

**Estados:** chaves ligadas; chaves desligadas; teste com aviso; teste só com som; teste sem nada ligado.

**Textos:**

| Onde | pt-BR | English (proposta) |
|---|---|---|
| Item do menu | Notificações | Notifications |
| Chave | Toast do Windows | Windows toast |
| Descrição da chave | Avisa também com a janela em foco. | Also notifies when the window is focused. |
| Chave | Som da Luna | Luna sound |
| Descrição da chave † | Toca um som curto junto do aviso. | Plays a short sound with the notification. |
| Botão | Testar | Test |
| Grupo de eventos † | Evento do teste | Test event |
| Evento | Pergunta pendente | Pending question |
| Evento | Permissão pendente | Pending permission |
| Evento | Turno concluído | Turn finished |
| Evento | Erro na sessão | Session error |
| Título do aviso | Luna Code | Luna Code |
| Linha 2 do aviso | {CLI} · {pasta} | {CLI} · {folder} |
| Resultado do teste † | Aviso enviado · som tocado | Notification sent · sound played |
| Resultado do teste † | Aviso desligado · som tocado | Notification off · sound played |
| Resultado do teste † | Nada a testar: as duas chaves estão desligadas. | Nothing to test: both switches are off. |
| Legenda da pré-visualização † | Pré-visualização do aviso do sistema. As cores seguem o Windows. | System notification preview. Colors follow Windows. |

### Decisões de implementação das notificações (PR 14)

> Decisões de implementação de P13, registradas em 2026-12-02. Todas *(padrão, revisável)*: o dono do projeto pode mudar qualquer uma.

- **N1. Replay x ao vivo:** ao assinar uma sessão, o daemon reenvia o histórico persistido (`events.subscribe` com `from = 0`). A UI registra o `last_seq` de cada sessão no snapshot em que a conhece (`session.list`, `workspace.open`, criação, retomada e plano B). Só evento com `seq` maior que esse limite avisa. Sessão sem snapshot registrado não avisa. Evento volátil (`seq` nulo) não é evento de aviso.
  - Limitações: (a) evento que ocorre entre o `session.list` e o fim da assinatura pode avisar; (b) eventos recuperados após `events.lagged` contam como ao vivo e podem avisar (caso raro; a coalescência limita o efeito).
- **N2. Coalescência:** no máximo um aviso por sessão e evento a cada 1 s. O Testar não passa pela coalescência.
- **N3. Linha 2:** `{CLI} · {pasta}`; a pasta é o último componente do `cwd`, com no máximo 32 caracteres contando as reticências. No Testar sem sessão selecionada, a linha 2 fica vazia.
- **N4. Linha 1:** é o nome do evento. "Luna Code" aparece como nome do app no topo do aviso, vindo do AUMID (confirmado no spike, `specs/reports/spike-notificacoes.md`).
- **N5. Botão Testar:** dispara o evento escolhido (na abertura, "Pergunta pendente", a primeira opção), respeita as chaves e mostra o resultado ao lado, com o botão no estilo fantasma (`btn_ghost`). Trocar de chave ou de evento limpa o resultado anterior.
- **N6. Ordem das opções:** a da tabela P13 (Pergunta pendente, Permissão pendente, Turno concluído, Erro na sessão). O rótulo de cada opção é o nome do evento.
- **N7. Chaves:** trilho ligado em `text-primary`, bolinha em `text-primary-fg` à direita; desligado, trilho em `bg-surface-elevated` com borda `border-hover` e bolinha em `text-subtle` à esquerda. O `bg-elev` de P13 não existe em `tokens.md`; foi mapeado para `bg-surface-elevated`. Padding interno de 2 px. Clicar em qualquer parte da linha alterna a chave.
- **N8. Grupo de evento:** mesmo estilo das opções de Idiomas (borda `border-subtle`; selecionada, fundo `bg-surface-elevated`, borda `text-primary` e ✓). Rótulo "Evento do teste" em `text-muted`.
- **N9. Menu lateral:** 150 px para o menu inteiro de Configurações (antes 164 px), conforme `tokens.md` §4.2. O item `Notificações` fica sem ícone: não há ícone de sino em `icons/`, e nenhum foi criado (pendência N-P2).
- **N10. Registro do AUMID:** na inicialização, em thread de fundo: grava `luna.ico` e `luna-48.png` em `%LOCALAPPDATA%\LunaCode\` se faltam ou mudaram; regrava o registro `HKCU\Software\Classes\AppUserModelId\com.lunacode.app` (`DisplayName`, `IconUri`); cria o atalho `Luna Code.lnk` no Menu Iniciar só se ele não existe. Se o atalho for criado na primeira execução, um aviso disparado nos primeiros segundos pode sair antes do registro (não verificado). O atalho aponta para o executável que o criou; se o executável mudar de pasta, o atalho não é reescrito.
- **N11. Ícones:** `crates/luna-ui/assets/luna-48.png` é a entrada 48×48 de `assets/luna.ico`, copiada sem recodificar. Procedimento: ler o ICONDIR (`idCount` em 4..5); achar a entrada com largura e altura 48 (byte 0 e 1 do ICONDIRENTRY; `0` vale 256); copiar `bytesInRes` bytes a partir de `imageOffset`; conferir a assinatura PNG e o IHDR (48 × 48). Os bytes entram no binário por `include_bytes!`.
- **N12. Som:** dois tons de 880 Hz (0–0,20 s) e 1320 Hz (0,15–0,35 s), 350 ms, pico 0,3, ataque de 10 ms e queda linear, gerados em código (`spikes/notify`). Toca em thread própria; erro de dispositivo só vai ao log. Com Focus/Não perturbe ligado, o som toca mesmo assim (decisão do usuário, spike).
- **N13. PowerShell do atalho:** script embutido, valores por variável de ambiente (nada interpolado no código), sem janela de console (`CREATE_NO_WINDOW`).
- **N14. Clique:** o aviso não ativa a janela (v1, P13).

**Pendências desta entrega (P13):**

1. **N-P1 (resolvida, padrão revisável):** com toast ligado e som desligado, o resultado do Testar é `Aviso enviado · som desligado` (English: `Notification sent · sound off`).
2. **N-P2 Ícone do item `Notificações`:** falta decidir se o item leva um ícone (e qual).
3. **N-P3 Legenda da pré-visualização (†):** não implementada, porque a pré-visualização do mockup também não é (instrução do PR).
4. **N-P4 Verificação na GUI:** a seção de Configurações (chaves, grupo, Testar, 150 px, resultado) não foi vista rodando. Toast, som e ícone do topo foram confirmados no spike, não no app.
5. **N-P4 (resolvida pelo teste de GUI de 2026-12-02):** a altura fixa de 340 px cortava o botão Testar. O modal de Configurações usa 470 px na seção Notificações (340 px nas demais), limitado a 90% da janela, e o corpo rola quando não couber. "Configuracoes" do rodapé da sidebar ganhou o acento (Decisões 15).
5. **N-P5 Linha 2 sem sessão:** o Testar sem sessão selecionada manda a linha 2 vazia (N3). Falta confirmar.

## P14. Balão de cotas

> Aprovado pelo usuário em 2026-12-02 (mockup interativo, seção G).

**Entrada:** botão medidor (ícone de 24 px) no rodapé da sidebar (P1), só com ícone também na sidebar larga (Decisões 8). Clique abre e fecha o balão; clique fora e Esc fecham; Esc devolve o foco ao botão (Decisões 19).

**Dados:**
- Pré-carga ao abrir o app e atualização a cada ~5 min, com cache.
- O balão abre na hora com o último valor. A atualização é silenciosa: sem tela de carregamento. Durante a atualização, só o ponto do rodapé pulsa (ciclo de 1 s, cor `status-idle`).
- Rodapé: `atualizado há {N} min` (`atualizado agora` abaixo de 1 min) e botão `Atualizar`.

**Balão:** largura de 260 px (máximo: largura da sidebar menos 16 px), fundo `bg-elev`, borda `border-hover`, raio 10 px, padding 12 px, sombra. Fica 52 px acima do fundo da janela, alinhado 8 px à esquerda.
- Cabeçalho: `Cotas` (13 px, semibold) e a idade do dado (11,5 px, `text-muted`).
- Uma seção por CLI, nesta ordem: Claude Code, Codex, OpenCode, Antigravity. Nome em 12 px, semibold.
- Claude Code: duas barras, `Janela de 5 h` e `Semanal`. Percentual à direita (11,5 px, `text-muted`), barra de 6 px (preenchimento `text-primary`, trilho `bg-base` com borda `border-subtle`) e `Reseta em {tempo}` (11 px, `text-subtle`).
- Codex sem janela de cota: `O Codex não informou cota para esta conta`.
- OpenCode e Antigravity: `Indisponível na CLI`.

**Estados:** com dados; Codex sem cota; CLI indisponível; atualizando (ponto pulsando); sem dados ainda (valores em `—`, `text-subtle`); falha de atualização (mantém o último valor e mostra `falha ao atualizar`, discreto).

**Textos:**

| Onde | pt-BR | English (proposta) |
|---|---|---|
| Título e tooltip do medidor | Cotas | Usage |
| Janela | Janela de 5 h | 5 h window |
| Janela | Semanal | Weekly |
| Tempo para resetar | Reseta em {tempo} | Resets in {time} |
| Idade do dado | atualizado há {N} min | updated {N} min ago |
| Idade do dado (menos de 1 min) † | atualizado agora | updated just now |
| Ação | Atualizar | Refresh |
| Sem dado ainda | — | — |
| Falha de atualização | falha ao atualizar | update failed |
| Codex sem cota | O Codex não informou cota para esta conta | Codex did not report a quota for this account |
| CLI sem cota | Indisponível na CLI | Unavailable in the CLI |
| Status do daemon † | daemon conectado | daemon connected |

**Desvios da implementação (2026-12-02, pendentes de decisão do usuário):**
- A idade do dado aparece só no rodapé (pedido na implementação), não também no cabeçalho.
- Largura de 260 px no balão: o máximo "largura da sidebar menos 16 px" não foi aplicado (a sidebar larga tem 204 px); o balão fica sobre o conteúdo.
- Esc devolvendo o foco ao botão do medidor não foi implementado (os demais popovers também não devolvem o foco).
- Ponto de atualização fixo, sem pulso (o código não tem animação equivalente ainda).
- Codex com arquivo de sessão sem `rate_limits`: nota `O Codex não informou cota para esta conta`. "Sem sessão recente" também é tratada como "sem cota por desenho" (não conta como falha).

## Decisões (2026-12-02)

> Resolvem os itens 1–27 da lista de pendências, com a numeração mantida. *(padrão, revisável)* = escolha do assistente que o usuário ainda não confirmou. Textos com † valem como redigidos (padrão, revisável).

- **1. Largura mínima do painel direito:** 220 px. `tokens.rs` muda na entrega do painel Git. *(padrão, revisável)*
- **2. Corte de largura:** 928 px (estreita ≤ 927; larga ≥ 928). O 900 px do mockup não vale. *(padrão, revisável)*
- **3. Tokens novos de cor:** entram em `tokens.md` §4. "Nenhum token novo" vale só para P1–P6. *(padrão, revisável)*
- **4. Tema:** o app é só Dark por ora; sem valores Light. *(padrão, revisável)*
- **5. Hover e ativo:** hover de linha usa `bg-surface` (`tokens.md` §3); item ativo do menu «/» usa `bg-surface` com contorno `border-hover`. *(padrão, revisável)*
- **6. Indicador de contexto:** anel circular de P3; o mockup mostra só o `%`. *(padrão, revisável)*
- **7. Rail estreito:** mantém o ponto de estado de P1. *(padrão, revisável)*
- **8. Cotas:** só ícone na sidebar, larga e estreita (P1, P14). *(padrão, revisável)*
- **9. Menu «/»:** escolher um item cria card (P10); o mockup B não vale. *(padrão, revisável)*
- **10. Texto digitado ao escolher:** o `/...` digitado é substituído pelo card; os argumentos são digitados depois. *(padrão, revisável)*
- **11. Após enviar:** o card sai do composer e aparece no chat. *(padrão, revisável)*
- **12. Skills:** aparecem com `/` e são invocadas por `/nome`, como os comandos da CLI. *(padrão, revisável)*
- **13. Commit:** desabilitado em carregando e em erro, sem motivo. *(padrão, revisável)*
- **14. Motivo de conflito:** "Resolva os conflitos antes de commitar". *(padrão, revisável)*
- **15. Acentos:** textos com acento, como nas specs. *(padrão, revisável)*
- **16. Descartar:** "Descartar tudo" afeta só a seção Alterações. Todo descarte (por arquivo e em lote) pede confirmação num modal (G2.25), que deixa claro quando arquivos não rastreados serão apagados. *(decisão do usuário; modal em 2026-12-02)*
- **17. Muitos arquivos:** lista virtualizada (`ListState`, como o chat), sem limite de quantidade, contador no cabeçalho. *(padrão, revisável)*
- **18. Push e Sync:** "Commit e Push" = commit + `git push`, sem `--force`. "Commit e Sync" = commit + `git pull --ff-only` + `git push`. Sem upstream, o erro orienta o usuário e nada cria upstream. Falha em qualquer etapa: banner de erro existente, commit local mantido, nunca force. Textos de retorno e erro na tabela de P11. *(decisão do usuário; textos, padrão revisável)*
- **19. Cotas:** sem dado, `—` em `text-subtle`; falha de atualização mantém o último valor e mostra "falha ao atualizar"; menos de 1 min: "atualizado agora"; o balão fecha com clique fora e Esc. *(padrão, revisável)*
- **20. Limites do painel:** empurrando, máximo = janela − 608 px; sobreposto (janela estreita), máximo = min(560 px, 90% da janela); largura mínima da janela 640 px. *(padrão, revisável)*
- **21. Animação:** slide de 200 ms ease-out também na gaveta da janela estreita. *(padrão, revisável)*
- **22. Badge do Git:** contagem de alterações; `99+` acima de 99. *(padrão, revisável)*
- **23. Som sem aviso:** só com "Toast do Windows" desligada e "Som da Luna" ligada; vale para eventos reais, como o Testar. *(padrão, revisável)*
- **24. Sombras:** 2 níveis, `shadow-popover` (menus) e `shadow-card` (balão de cotas e painel na janela estreita); valores em `tokens.md` §4.1. *(padrão, revisável)*
- **25. Borda destrutiva:** `0,50` em todos os casos. *(padrão, revisável)*
- **26. Coluna English:** segue como proposta, não aprovada; marcada "(proposta)" nas tabelas de P8–P14.
- **27. `specs/README.md`:** "Estado geral" corrigido: P1–P6 aprovados em 2026-12-01.
- **Extra (fora dos itens 1–27):** removidos os trechos "pendente de aprovação" de P5, P6 e "Decisões registradas", que contradiziam a aprovação de P1–P6 em 2026-12-01. *(padrão, revisável)*
- **Notas do mockup, sem decisão nova:** o painel Git ocupa a altura disponível da janela *(padrão, revisável)*; toast e cores do aviso são do Windows (P13); controles do protótipo e dados de exemplo não são textos do app.

### Decisões do painel Git (G2)

> Decisões de implementação do painel Git (P11), registradas em 2026-12-02. Todas *(padrão, revisável)*: o dono do projeto pode mudar qualquer uma.

- **G2.1 Fora de repositório:** a mensagem `Esta pasta não é um repositório Git.` aparece só no rodapé (P11); o corpo fica vazio. Isso deixa de mostrar a lista do snapshot local que §3 descreve para o painel. *(padrão, revisável)*
- **G2.2 Retornos:** descarte ("Alterações descartadas.", "Arquivos não rastreados apagados.") e commit ("Commit criado.", "Commit criado e enviado.", "Commit criado e sincronizado.") aparecem na linha de retorno do rodapé como última ação. O backend fala pt; a UI traduz pelo idioma do app. English *(proposta)*: "Changes discarded.", "Untracked files deleted.", "Commit created.", "Commit created and pushed.", "Commit created and synced.". A linha de retorno só aparece com o Commit habilitado (P11); com o motivo desabilitado, o motivo ocupa a linha. *(padrão, revisável)*
- **G2.3 Menu do commit:** fecha com clique fora e com Esc, pelo mesmo padrão do balão de cotas (Decisões 19). *(padrão, revisável)*
- **G2.4 Clique simples com seleção ativa:** mantém a seleção múltipla e abre o diff. Ctrl+clique só alterna a seleção. *(padrão, revisável)*
- **G2.5 Foco de teclado nas ações de linha:** fica como pendência (ver abaixo). Hoje as ações de linha aparecem só no hover. Enter e Espaço funcionam nos cabeçalhos de seção. *(padrão, revisável)*
- **G2.6 Badge de extensão:** 11 px (mínimo de `tokens.md` §2). A Pendência 4 propõe 8,5 px e segue em aberto. *(padrão, revisável)*
- **G2.7 Caixa de commit:** usa o campo multilinha com 13 / 20 px (métrica do `TextInput`), não 12 / 18 px. Mínimo 30 px e máximo 5 linhas (≈102 px). *(padrão, revisável)*
- **G2.8 Seções fixas:** Preparadas e Alterações aparecem sempre, mesmo vazias. Conflitos só aparece com conflito (P11). *(padrão, revisável)*
- **G2.9 Commit e recarga:** o botão Commit só fica desabilitado sem motivo na primeira leitura (sem dados), em erro e durante a operação. Recarga silenciosa com dados não desabilita o botão, para não piscar. Ao fim de um commit criado, o campo só é limpo se o texto ainda for o que foi commitado (comparação sem espaços nas pontas); se o usuário digitou durante o commit, o texto é preservado. Decisões 13 ajustada neste ponto. *(padrão, revisável)*
- **G2.10 Trava serial:** commit, push, sync, preparar, despreparar e descartar usam uma trava única. Enquanto uma roda, as outras são recusadas e não entram em fila; a trava é liberada ao fim, inclusive em erro. Os controles de Preparar, Despreparar e Descartar (linha, seção e lote) ficam com estilo inativo. Evita corrida no `index.lock`. *(padrão, revisável)*

Outras escolhas de implementação, sem texto na spec:

- **G2.11 Erros:** qualquer falha de operação do Git vai ao banner de erro existente (`banner_error`). Em commit com push falhando, o commit fica feito, a mensagem é limpa, a linha mostra "Commit criado." e o erro vai ao banner. *(padrão, revisável)*
- **G2.12 Preparar todos (Alterações):** prepara só os caminhos da seção Alterações exibida na lista atual. Nunca usa `git add -A`: arquivo criado depois da lista não entra no índice, e conflito não é marcado como resolvido. *(padrão, revisável)*
- **G2.13 Cabeçalho da aba Git:** o cabeçalho genérico do painel direito não aparece na aba Git; o cabeçalho de P11 o substitui. *(padrão, revisável)*
- **G2.14 Menu do commit:** abre empurrando o conteúdo para cima, dentro do rodapé, e não flutua sobre a lista. *(padrão, revisável)*
- **G2.15 Estilos sem spec:** tooltip com tokens de popover (`bg-surface-elevated`, `border-hover`, 11 px); checkbox marcado com fundo `text-primary`; botões da barra de lote com o estilo das ações de linha; badge com `bg-surface-elevated` e texto `text-muted`; aviso de confirmação em `status-error`, numa linha própria; fonte mono "Consolas". *(padrão, revisável)*
- **G2.16 Camada das ações de linha:** gradiente de transparente a `bg-elev` (texto da spec), mesmo com o hover em `bg-surface`. *(padrão, revisável)*
- **G2.17 Tokens Light:** `bg-selection` e `error-border` derivados da regra do Dark, pois a spec não tem valores Light (Decisões 4). *(padrão, revisável)*
- **G2.18 Confirmação pendente:** o modal de descarte cancela (sem apagar nada) com Cancelar, Esc, clique no fundo escurecido, seleção alterada (Ctrl+clique, checkbox ou Limpar), troca da aba do painel e qualquer atualização do Git (inclui a atualização ao voltar o foco, G2.24). Sair com o ponteiro não cancela. *(padrão, revisável)*
- **G2.19 Checkbox com seleção:** enquanto houver seleção ativa, o checkbox aparece em todas as linhas, não só no hover. *(padrão, revisável)*
- **G2.20 Largura de 220 px:** o título da seção trunca; as ações da seção não encolhem; a barra de lote quebra linha e o rótulo trunca; os botões de linha têm no máximo 140 px. A confirmação de descarte não ocupa o cabeçalho (é o modal, G2.25), então a largura do painel não a afeta. Texto da CLI ou do Git nunca decide a largura de um controle de ação (`tokens.md` §3). *(padrão, revisável)*
- **G2.21 Rolagem ao atualizar:** ao atualizar a lista, o painel mantém o item do topo; se a lista encolheu, volta ao último item. *(padrão, revisável)*
- **G2.22 Cabeçalho de seção desabilitado:** botões de ação desabilitados não recolhem a seção. *(padrão, revisável)*
- **G2.23 Caminho fora do repositório:** o diff recusa caminho fora do repositório (`..` ou absoluto), pela mesma validação do backend de preparar e descartar. *(padrão, revisável)*
- **G2.24 Atualização ao voltar o foco:** com o painel Git aberto, a lista atualiza sozinha quando a janela do app volta a ficar ativa (mesma leitura do botão Atualizar: coalescida, em segundo plano, preserva a rolagem — G2.21). Painel fechado ou outra aba da sidebar direita: não lê o Git. Não há atualização periódica nem observação de arquivos. *(decisão do usuário)*
- **G2.25 Modal de descarte:** *(aprovado pelo usuário em 2026-12-02, mockup "Descartar Luna Git", artifact `6cL8Xft5fgZJu4bovzYmKq`; inspirado no diálogo de descarte do Orca)* Substitui o "Confirmar descarte" inline, que não cabia no painel estreito. Modal centralizado: largura 380 px (máx. 100% da janela menos 32 px), fundo `bg-surface`, borda `border-hover`, raio 12, padding 16, fundo da janela escurecido (`modal_backdrop`). Título 14 px semibold; descrição 12 px `text-muted`; caixa em `bg-surface-elevated` com a contagem ("3 arquivos") ou o caminho em mono 11,5 px (quebra em várias linhas). Botões à direita: `Cancelar` e o destrutivo (texto `status-error`, borda `error-border`). **Textos:** só arquivos novos → título `Apagar N arquivo(s)?` / `Apagar "nome"?`, botão `Apagar`; Descartar tudo misto → `Descartar N alterações?`, botão `Descartar tudo`, e a descrição avisa que os não rastreados serão apagados; arquivo modificado → `Descartar alterações em "nome"?`, botão `Descartar`; só rastreados em lote → descrição sem falar em apagar. Todos terminam com "Não dá para desfazer." **Teclado:** Enter confirma, Esc cancela. Idiomas: pt-BR e English (proposta).

**Pendências do painel Git (G2):**

1. **Foco de teclado nas ações de linha** (G2.5): mostrar a camada de ações no foco, além do hover.
2. **Badge de extensão 8,5 px** (Pendência 4): confirmar entre 8,5 px e 11 px (G2.6).
3. **Estilos de tooltip, checkbox e botões de lote** (G2.15): confirmar em design próprio.
4. **Badge de contagem do rail** (`99+`, `tokens.md` §4.2): entregue na G3 (P12).
5. **Validação na GUI:** rolagem preservada, hover que cancela a confirmação, layout em 220 px, Ctrl+Enter e Esc no menu. Os testes automáticos cobrem só a lógica pura (ver G2.18 a G2.23).

## P15. Tabela Markdown no chat

> Aprovada pelo usuário em 2026-12-02 (mockup "Tabela Markdown Luna", artifact `Dg4ZbkBCbnQCSkRebRtc6t`). Aplica-se ao texto do assistente (P3). Só tema Dark.

**Problema:** sem suporte a tabelas, as linhas viram um parágrafo corrido com `|` cru.

**Componente:** bloco de tabela dentro da coluna do chat (680 px). Tabela GFM: cabeçalho + linhas de dados.
- **Modo responsivo (cards verticais):** quando a largura natural da tabela ultrapassa a largura disponível da coluna do chat (até 680 px, ou menor em janela estreita), a tabela é renderizada em **layout vertical** dentro de um container único (`bg-surface`, borda `border-subtle` de 1 px, raio 8 px). Cada linha vira um registro empilhado separado por divisória fina (`border-subtle`), com a **1ª coluna em destaque** (`semibold`, `text-primary`) e os demais campos empilhados (`Rótulo` em `text-muted` 11,5 px + `Valor` em `text-primary` 12,5 px, com quebra em várias linhas inclusive para caminhos longos).
- **Caixa (quando cabe na coluna):** fundo `bg-surface`, borda `border-subtle` de 1 px, raio 8 px. Se ainda houver transbordo horizontal, rola na horizontal com barra de rolagem visível embaixo (`scrollbar_width` 5 px); a página nunca rola na horizontal.
- **Cabeçalho:** fundo `bg-surface-elevated`, 12,5 px semibold, `text-primary`, sem quebra de linha, divisória inferior de 1 px `border-subtle`.
- **Células:** 12,5 px, `text-primary`, padding 6 px vertical e 10 px horizontal, alinhadas ao topo. Divisórias de 1 px `border-subtle` entre linhas e entre colunas (sem borda após a última linha). Sem zebra e sem hover.
- **Largura das colunas:** pelo conteúdo, mínimo 72 px e máximo 320 px por coluna. Texto maior que o máximo quebra em várias linhas (é conteúdo do assistente, não controle de ação). A tabela tem a largura natural das colunas; se for menor que a coluna do chat, não estica.
- **Alinhamento:** segue o Markdown (`:--` esquerda, `:-:` centro, `--:` direita); sem marcador, esquerda. O cabeçalho usa o alinhamento da coluna.
- **Conteúdo da célula:** negrito (`text-bold-accent`), itálico, tachado e código inline seguem as regras do Markdown do chat. Célula vazia fica vazia. Sem link clicável nem imagem nesta versão.
- **Estados:** tabela só com cabeçalho mostra só o cabeçalho. Não existe tabela sem cabeçalho em GFM.

**Fora do escopo:** ordenar, redimensionar colunas, copiar tabela, `<br>` dentro de célula.

## Pendências (mockup de 2026-12-02)

> Itens em aberto. O restante foi resolvido em **Decisões (2026-12-02)**.

1. **Feixe de luz no GPUI:** técnica a definir. O mockup usa CSS (`conic-gradient`, máscara, `@property` e animação), que o GPUI não tem. As velocidades de 6 s e 1,6 s são propostas, sem aprovação. Movimento reduzido no app não definido (P10).
2. **Ícones das CLIs:** o mockup usa letras (C, X, O) em quadrados coloridos; os ícones oficiais estão em `tokens.md` §2 (`icons.rs`). Confirmar a aplicação na UI.
3. **Cor do OpenCode:** indefinida. O mockup usa `#EEF3F8` como provisório; `tokens.md` §4.1 (`brand-opencode`) depende disto.
4. **Ícone de arquivo no Git:** o badge de extensão de 8,5 px fica abaixo do mínimo de 11 px (`tokens.md` §2). Proposta: 11 px ou mais. Confirmar.

Fora dos itens 1–27, mas referenciados no texto:

5. **Configurações abaixo de 560 px (P13):** o mockup troca o menu lateral por uma faixa horizontal; regra do app não definida.
6. **Menu «/» com muitos itens (P9):** não há limite de quantidade definido.

## Decisões de melhorias (2026-12-03)

> Aprovadas pelo usuário em 2026-12-02/03 via entrevista `/grill-me`.

1. **Seletor de perguntas (`AskUserQuestion`):** em perguntas de escolha única (`multi_select: false`), clicar em uma opção normal (exceto `Outro...`) seleciona e avança imediatamente para o próximo passo (ou envia direto se for a última pergunta). Mantém `Voltar` nos passos 2+ e mantém `Próxima`/`Confirmar` para múltipla escolha e `Outro...`.
2. **Feixe de luz do card de comando (P10):** o feixe brilhante animado passa para o **chip pequeno** do comando no composer (quando selecionado via menu `/`), e a bolha grande no chat fica limpa (sem feixe).
3. **Botão Interromper no composer:** vira um botão apenas de ícone (`■` em `status-error`, mesmo tamanho compacto do botão Enviar), posicionado na linha inferior ao lado do botão Enviar (`[Permitir tudo] [■] [→]`), visível apenas quando há turno ativo, com tooltip `"Interromper"` / `"Stop"`.
4. **Terminal real (painel direito):** substitui `Stdio::piped()` por PTY real (`portable-pty`: ConPTY no Windows, PTY no Unix) com parser VT (`vt100`), digitação direta na tela do terminal (sem caixa de input separada), cores ANSI, `Ctrl+C` real, histórico `↑`/`↓`, `Tab`, programas interativos e redimensionamento automático de colunas/linhas.
5. **Comandos `/` das CLIs (padrão Orca):**
   - `/clear` e `/new` aparecem no menu `/` de todas as CLIs e chamam `session.clear` (limpam o chat da aba e reiniciam o processo da CLI preservando título, modelo, effort e permissão).
   - `/exit` e `/quit` fecham a aba (`session.close`).
   - `/model` abre o seletor de modelo (ou aplica o modelo informado como argumento).
   - `/compact` é enviado pelo canal nativo de cada CLI (`thread/compact/start` no Codex; prompt `/compact` no Claude e ACP).
   - Comandos exclusivos de TUI sem efeito no modo headless (`theme`, `vim`, `terminal-setup`, `statusline`, `config`) são filtrados do menu `/`.
6. **Balão de contexto (P3 / composer):** clicar no anel de contexto abre um popover compacto ancorado acima dele (fecha ao clicar fora ou `Esc`), exibindo `"Contexto"` / `"Context"`, barra de progresso e `{usado} / {limite} · {pct}%` (ou `"Sem dados ainda"` / `"No data yet"`). O cálculo usa a ocupação real da última chamada (`message.usage` no Claude, `thread/tokenUsage/updated` no Codex, `usage` no ACP), evitando soma cumulativa do turno.
