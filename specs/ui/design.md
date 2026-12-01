# UI (GPUI)

Princípios:
- O usuário vê uma GUI, não um terminal. Sem emulador de terminal no MVP.
- A UI é um cliente do daemon; fechar a janela não encerra as sessões.
- Inspiração: sidebar de workspaces e sessões (herdr) e chat com cards de ferramentas e permissões (Orca).

Telas do MVP (a detalhar com o skill de design antes de implementar):
- Sidebar: workspaces, sessões e estado de cada agente (trabalhando, bloqueado, pedindo permissão, ocioso).
- Chat da sessão: mensagens, linhas de ferramentas com saída expansível, checklists, composer.
- Card de permissão: aprovar uma vez, regra para o projeto, negar.
- Indicador do modo "permitir tudo", sempre visível quando ativo.
- Busca no histórico entre CLIs.
- Criação de sessão: escolher CLI, pasta e se usa worktree.

Fora do MVP: terminal real da sessão, controle de PC e navegador.

Regras aprendidas no spike (specs/spike-report.md, S1c):
- Todo texto vindo da CLI (caminho, comando, título) deve ser truncado ou quebrado e nunca decidir a largura de um controle de ação. O card de permissão com um caminho longo empurrou Aprovar e Negar para fora da janela.
- Mensagens são identificadas por `id`: `message_delta` acumula e `message_final` substitui o texto.
- O pedido de permissão bloqueia a CLI: o card deve ser sempre visível e acionável, mesmo com a lista rolada.
- O GPUI puro não tem campo de texto nem seleção de texto nas mensagens: são itens de trabalho a planejar.
