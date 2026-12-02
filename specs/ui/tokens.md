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
- **Largura da sidebar direita:** `44 px` rail + `220–560 px` painel redimensionável (padrão `320 px`; mínimo 220 px, `ui/design.md` Decisões 1; `tokens.rs` ainda usa 240 e será alterado na entrega do painel Git).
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

## 4. Tokens e medidas aprovados em 2026-12-02 (mockup de melhorias)

> Aprovado pelo usuário em 2026-12-02 (mockup interativo, `ui/design.md` P8–P14). App só Dark por ora: sem valores Light (`ui/design.md` Decisões 4). Tokens de cor novos entram nesta seção (Decisões 3).

### 4.1 Cores novas (Dark)

| Token | Dark | Uso |
|---|---|---|
| `bg-selection` | `rgba(238, 243, 248, 0.16)` (= `text-primary` a 16%) | Linha selecionada no painel Git |
| `backdrop` | `rgba(0, 0, 0, 0.74)` | Fundo escurecido do painel direito na janela estreita |
| `perm-bg` | `rgba(249, 115, 22, 0.14)` (= `status-permission` a 14%) | Fundo do balão "Permitir tudo" |
| `perm-border` | `rgba(249, 115, 22, 0.45)` (= `status-permission` a 45%) | Borda do balão "Permitir tudo" |
| `perm-text` | `#FDBA74` | Texto do balão "Permitir tudo" |
| `error-border` | `rgba(239, 68, 68, 0.50)` (botão e ação de linha) | Borda de ação destrutiva (`ui/design.md` Decisões 25) |
| `brand-claude` | `#D97757` | Feixe e marca de Claude Code (mesmo valor do ícone, §2) |
| `brand-codex` | `#10A37F` | Feixe e marca de Codex (mesmo valor do ícone, §2) |
| `brand-opencode` | indefinido (mockup usa `#EEF3F8`, provisório) | Feixe e marca de OpenCode; ver `ui/design.md` Pendências |

Sombras, em 2 níveis (`ui/design.md` Decisões 24; padrão, revisável; os valores do mockup foram mapeados para estes):
- `shadow-popover` (menu «/» e menu do commit): `0 12px 32px rgba(0, 0, 0, 0.6)`.
- `shadow-card` (balão de cotas; painel direito na janela estreita, com deslocamento `-16px 0 40px`): `0 16px 40px rgba(0, 0, 0, 0.6)`.

### 4.2 Medidas

| Área | Medida | Valor |
|---|---|---|
| Janela | Breakpoint estreito | ≤ 927 px; larga ≥ 928 px |
| Janela | Chat mínimo | ~360 px |
| Janela | Largura mínima | 640 px |
| Janela | Rail esquerdo e direito | 44 px |
| Painel direito | Largura | 220–560 px; padrão 320 px. Empurrando: máximo janela − 608 px. Sobreposto: máximo min(560 px, 90% da janela) |
| Animação | Slide | 200 ms ease-out: sidebars, painel direito e gaveta |
| Composer | Caixa | Raio 10 px; padding 10 × 12 px; até 680 px |
| Composer | Campo | 13 px / 20 px; mínimo 1 linha (20 px); máximo 8 linhas (160 px) |
| Composer | Botão Enviar | 28 px, círculo |
| Composer | Pílula (Modelo, Effort, modo) | Altura 24 px; padding 0 × 8 px; 12 px; máximo 160 px |
| Composer | Card no composer | 12 px; padding 2 × 4 × 2 × 8 px; raio 6 px |
| Menu «/» | Altura máxima | 260 px |
| Menu «/» | Item | Padding 6 × 8 px; raio 6 px; 12 px |
| Menu «/» | Etiqueta de origem | 10,5 px |
| Card de comando | Caixa | Raio 10 px; padding 8 × 10 px; texto 12,5 px |
| Feixe de luz | Espessura do contorno | 1,5 px |
| Feixe de luz | Cauda e cabeça | Gradiente 190°→330°; cabeça sólida 330°→360° |
| Feixe de luz | Velocidade | 6 s parado; 1,6 s trabalhando (proposta) |
| Painel Git | Cabeçalho | Mínimo 42 px |
| Painel Git | Cabeçalho de seção | 30 px |
| Painel Git | Linha de arquivo | 28 px; padding 0 × 10 px; espaçamento 6 px |
| Painel Git | Badge de extensão | 20 × 15 px; mono 8,5 px (tamanho em aberto, `ui/design.md` Pendências) |
| Painel Git | Letra de status | Mono 11 px, semibold |
| Painel Git | Ações de linha | 11 px; padding 1 × 6 px; recuo direito 22 px |
| Painel Git | Caixa de commit | 12 / 18 px; mínimo 30 px; máximo 102 px (5 linhas); raio 6 px |
| Painel Git | Botão Commit | Altura 30 px; seta 30 px |
| Painel Git | Barra de lote | Padding 6 × 10 px; 11,5 px |
| Painel Git | Motivo do botão | 11 px; uma linha |
| Rail direito | Badge do Git | Contagem de alterações; `99+` acima de 99 |
| Notificações | Chave | 36 × 20 px; bolinha 14 px |
| Notificações | Menu lateral | 150 px |
| Cotas | Balão | 260 px; padding 12 px; raio 10 px; 52 px acima do fundo |
| Cotas | Barra de uso | 6 px de altura; raio 3 px |
