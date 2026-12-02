# Tokens e Fundações da UI (`luna-app`)

Fundações aprovadas no Mockup v9 (Dark AMOLED e Light), seguindo `DESIGN.md`. Nenhuma cor hexadecimal solta deve ser usada diretamente nos componentes de `luna-ui`: sempre referenciar os papéis de `Palette` em `tokens.rs`.

## 1. Cores (Dark AMOLED e Light)

| Papel (token) | Dark AMOLED | Light | Uso |
|---|---|---|---|
| `bg-base` | `#000000` | `#F6F8FA` | Fundo principal da janela, sidebar e área do chat |
| `bg-surface` | `#0A0B0E` | `#FFFFFF` | Composer, card de permissão, modais, linhas recolhidas |
| `bg-surface-elevated` | `#12141A` | `#EAEFF4` | Sessão/aba selecionada, bloco do usuário, popovers |
| `bg-code-block` | `#040507` | `#EEF2F6` | Corpo expandido de saída de ferramenta / raciocínio |
| `border-subtle` | `rgba(255, 255, 255, 0.08)` | `rgba(15, 23, 42, 0.10)` | Divisórias estruturais (1 px) |
| `border-hover` | `rgba(255, 255, 255, 0.18)` | `rgba(15, 23, 42, 0.22)` | Hover em controles com borda, modais |
| `text-primary` | `#EEF3F8` | `#0F172A` | Títulos, texto do assistente, item selecionado, ação primária |
| `text-bold-accent` | `#7DD3FC` | `#0F172A` | Palavras em negrito no Markdown do chat |
| `text-primary-fg` | `#050608` | `#F8FAFC` | Texto/ícone sobre botão primário |
| `text-muted` | `#848E9F` | `#475569` | Rótulos secundários, itens não selecionados |
| `text-subtle` | `#505866` | `#64748B` | Placeholders, `cwd`, tags discretas |
| `status-working` | `#EAB308` | `#CA8A04` | Agente trabalhando (`working`) |
| `status-permission` | `#F97316` | `#EA580C` | Aguardando permissão e aviso "Permitir tudo" |
| `status-idle` | `#22C55E` | `#16A34A` | Sessão ociosa (`idle`), daemon conectado |
| `status-error` | `#EF4444` | `#DC2626` | Erro e ação destrutiva |

## 2. Tipografia, Dimensões e Ícones

- **Sans-serif:** fonte padrão do sistema (`13 px` corpo, `13.5 px` assistente, `12 px` itens compactos, `11 px` metadados).
- **Monoespaçada:** fonte mono do sistema (`11.5–12 px`) para `cwd`, modelos, comandos e saída de ferramentas.
- **Largura da sidebar esquerda:** `204 px` expandida / `44 px` em modo rail.
- **Largura da sidebar direita:** `44 px` rail + `240–560 px` painel redimensionável (padrão `320 px`).
- **Largura máxima da coluna do chat e dock:** `680 px`, centralizada.
- **Ícones oficiais das CLIs (embutidos em `icons.rs`):**
  - Claude Code: starburst oficial (`#D97757`, `@lobehub/icons`).
  - Codex: nó oficial da OpenAI (`#10A37F`, Simple Icons `openai`).
  - OpenCode: marca oficial `anomalyco/opencode` (`fill-rule="evenodd"`).
  - Gemini: estrela de 4 pontas oficial (`#4E8CFF`, Simple Icons `googlegemini`). **Obsoleto**: a CLI `gemini` foi substituída por `antigravity`.
  - Antigravity: marcador neutro (`A` em `bg-surface-elevated` com `text-primary`, aprovado no Mockup v10; não usar o ícone do Gemini).

## 3. Regras de Interação

- **Com borda:** hover fortalece a borda para `border-hover`; não muda o fundo de forma pesada.
- **Sem borda:** hover usa `bg-surface`; selecionado usa `bg-surface-elevated` sem alterar `font-weight`.
- **Truncamento:** todo texto vindo da CLI (`cwd`, título, comando/detalhe de permissão) usa `min-width: 0` + reticências e **nunca** empurra controles de ação (`flex-shrink: 0`).
