# UI (GPUI) — `luna-app`

Especificação aprovada a partir do **Mockup v9**, alinhada ao [DESIGN.md](../../DESIGN.md) e aos tokens em [tokens.md](tokens.md).

## Princípios
- O usuário vê uma GUI minimalista, não um terminal. Sem emulador de terminal no MVP.
- A UI é um cliente do daemon (`luna`); fechar a janela não encerra as sessões.
- Base estrutural inspirada no **Herdr** (`Spaces` + `Agents` na sidebar, abas de CLI com botão `+` no cabeçalho) com identidade **Luna Code** (Dark AMOLED + Branco Gelo / Light) e controles do **Orca** (cards de ferramentas/permissão, balões de modelo/effort e alternador de permissão no composer).

## Telas e Componentes do MVP

### 1. Sidebar (`244 px` expandida / `44 px` rail)
- **Topo:** ícone oficial da Lua Crescente + `Luna Code`, botão de busca (`Ctrl+K`) e botão de recolher para rail de `44 px` (`Ctrl+B`).
- **Seção `Spaces`:** lista dos workspaces/pastas abertos com botão `+` (abre o modal **Nova sessão** com seletor nativo de pastas).
- **Seção `Agents`:** lista das sessões com ícone oficial da CLI, nome do workspace + título automático (gerado pelo 1º prompt; `"Nova conversa"` antes disso), ponto de estado e ações de **Renomear** e **Excluir** no hover.
- **Rodapé:** item **Configurações** (ícone de engrenagem) e, logo abaixo, status do `daemon` + caminho completo (`cwd`) da pasta atual.

### 2. Área Principal do Chat
- **Cabeçalho (`44 px`, estilo Herdr):** sem título de conversa nem caminho; exibe apenas as **abas/cards das CLIs** com seus ícones oficiais e um botão **`+`** (somente ícone) à direita para abrir um agente na pasta atual.
- **Stream de mensagens (`max-width: 680 px`, virtualizado com `ListState`):**
  - **Empty state:** ícone da Lua Crescente, CLI + workspace atual e atalhos quando não há mensagens.
  - **Usuário / Assistente / Raciocínio / Ferramentas:** usuário em bloco discreto à direita; assistente sem caixa; raciocínio e ferramentas recolhidos por padrão e expansíveis por clique.
- **Dock inferior (`max-width: 680 px`):**
  - **Card de permissão** fixo acima do composer quando houver pedido pendente.
  - **Composer** com balões ancorados para **Modelo** (lista descoberta dinamicamente de cada CLI instalada, com scroll e sem opção "Padrão") e **Effort** (`low`, `medium`, `high`), além do botão **Pedir aprovação / Permitir tudo**.

### 3. Modais do MVP
- **Configurações (por seções, 2 colunas):** menu lateral à esquerda (`Temas`, `Idiomas`) e painel à direita exibindo apenas as opções da seção ativa (Dark AMOLED / Light; PT-BR / English).
- **Nova sessão (`+`):** escolha de CLI + botão **Escolher pasta...** (explorador nativo de pastas via `prompt_for_paths`).
- **Busca no histórico (`Ctrl+K`)** e **Renomear sessão**.
- **Persistência:** modelos por CLI, effort, modo de permissão, tema, idioma, rail da sidebar, última pasta e títulos renomeados são persistidos em `prefs.json`.
