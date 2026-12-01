# DESIGN.md · Luna Code

> Se este arquivo e o código discordarem, o código vence até decisão explícita. Registre o conflito em Open questions.

## Product
ADE (Ambiente de Desenvolvimento com Agentes) nativo em desktop (GPUI) para desenvolvedores que rodam múltiplas CLIs de agentes de código (`claude`, `codex`, `opencode`, `gemini`) no mesmo lugar, sem perder o contexto do projeto.
Trabalho principal da tela mais usada: acompanhar sessões por workspace, conversar com o agente e aprovar/negar pedidos de permissão sem perder o foco nem o controle.

## Audience and voice
Desenvolvedores (público técnico), comunicação direta, objetiva e sem ruído.
Idioma da interface: português do Brasil (`pt-BR`). Termos técnicos consolidados (ex.: `worktree`, `shell`, nomes das CLIs) mantidos quando naturais.

## Mood
Palavras: **minimalista, preciso, silencioso**.
Nunca parecer com: uma IDE carregada, um dashboard cheio de bordas/gradientes ou um emulador de terminal bruto.

## Brand
- **Identidade visual:** Dark preto AMOLED puro (`#000000`) como base, superfícies elevadas muito sutis, linhas divisórias finas (hairline) e texto principal em **branco gelo** (`#F4F7FA` / `#EBF2F7`).
- **Cor de acento e semântica:** branco gelo para foco/ação primária; cores semânticas restritas a estado do agente (`working`, `waiting_permission`, `idle`, `error`) e avisos críticos ("permitir tudo").
- **Tipografia:** sans-serif do sistema para UI/mensagens e monoespaçada para código, caminhos e comandos (assumed).
- **Código existente:** `crates/luna-ui` ainda é stub; o protótipo descartável em `spikes/spike-ui` não é design aprovado.

## References
- **herdr** — aproveitar: sidebar minimalista com workspaces recolhíveis e fluxo direto de sessões; evitar: qualquer poluição visual fora do essencial.
- **Orca** — aproveitar: clareza dos cards de ferramentas e pedidos de permissão; evitar: excesso de caixas, bordas pesadas ou aparência carregada de IDE.

## Constraints
- **Plataforma:** Desktop (Windows 11 primeiro; Linux e macOS em seguida), implementado em GPUI (`luna-app`).
- **Tema:** Dark AMOLED apenas no MVP.
- **Ícones:** Um único conjunto minimalista em contorno fino (outline) (assumed).
- **Regras do projeto (`specs/ui/design.md` e `CLAUDE.md`):**
  - Todo texto vindo da CLI (caminho, comando, título) deve ser truncado ou quebrado e nunca ditar a largura de um controle de ação.
  - Card de permissão sempre visível e acionável acima do composer mesmo com o chat rolado (4 ações: Aprovar, Na sessão, Negar, Cancelar).
  - Indicador de modo "permitir tudo" sempre visível no cabeçalho da sessão quando ativo.
  - Mensagens identificadas por `id`: `message_delta` acumula e `message_final` substitui.
  - Nova sessão via `+` na sidebar/workspace (modal compacto com CLI, pasta e worktree); busca no histórico via paleta `Ctrl+K`.

## Decisions log
- 2026-12-01 — Tema Dark preto AMOLED + branco gelo apenas no MVP — identidade minimalista própria, alto contraste e metade dos estados para projetar.
- 2026-12-01 — Sidebar agrupada por workspace (recolhível) com ponto de estado + título + tag discreta da CLI — inspirada no herdr, mantém contexto multi-projeto limpo.
- 2026-12-01 — Assistente sem caixa (texto limpo), usuário em bloco discreto, raciocínio e ferramentas recolhidos por padrão — reduz ruído visual em sessões longas.
- 2026-12-01 — Card de permissão fixo acima do composer e aviso "permitir tudo" no cabeçalho — garante visibilidade mesmo com a lista rolada (lição do spike S1c).
- 2026-12-01 — Nova sessão em modal compacto (`+`) e busca em paleta `Ctrl+K` — evita telas extras ou painéis laterais permanentes.
- 2026-12-01 — Mockup v2 aprovado e documentado em `specs/ui/tokens.md` e `specs/ui/design.md` — card de permissão empilhado, header em duas linhas e linhas de ferramenta sem borda quando recolhidas.
- 2026-12-01 — Mockup v5 aprovado — sidebar recolhível para rail de 44 px (`Ctrl+B`), seletor nativo de pastas no modal, `cwd` abaixo de `daemon` no rodapé, botão `+ Agente` no cabeçalho abrindo na pasta atual, balões ancorados de Modelo (modelos reais, sem "Padrão") e Effort, ícone de permissão no composer e persistência dessas preferências entre sessões do app.
- 2026-12-01 — Mockup v9 aprovado — estrutura Herdr (`Spaces` + `Agents` na sidebar, abas das CLIs com ícones oficiais + botão `+` somente ícone no header, Configurações no rodapé abrindo modal por seções `Temas` Dark AMOLED/Light e `Idiomas` PT-BR/English, nomes automáticos + renomear/excluir e descoberta real dos modelos de cada CLI).

## Open questions
- Família exata de fontes (sans e mono) para o sistema no GPUI (assumed: fonte padrão do sistema / monospace nativa).
- Conjunto de ícones exato (assumed: outline fino único, ex.: Lucide-style via SVG).
- Seleção de texto nas mensagens do chat (GPUI puro não traz seleção nativa; definir escopo/atalho de cópia no MVP).
