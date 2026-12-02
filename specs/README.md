# Specs do ADE

Fonte de verdade das decisões. Consulte antes de implementar qualquer feature e não saia do que está definido aqui. Se a spec for insuficiente ou conflitar com a tarefa, pergunte antes de inventar.

## Especificações

| Arquivo | Conteúdo |
|---|---|
| [architecture.md](architecture.md) | Executáveis, crates, regra de dependência e estado da migração dos spikes |
| [00-stack-decisions.md](00-stack-decisions.md) | Stack, decisões (D1 a D11) e riscos em aberto |
| [api/protocol.md](api/protocol.md) | Transporte do IPC, contrato de eventos e adaptadores |
| [api/ipc-methods.md](api/ipc-methods.md) | Métodos, notificações, erros e garantias do IPC (v2) |
| [database/schema.md](database/schema.md) | SQLite: workspace (projeto), sessões, histórico. Workspace e sessão especificados; histórico em rascunho |
| [business-rules.md](business-rules.md) | Permissões, sessões, worktrees, segredos, credenciais |
| [ui/design.md](ui/design.md) | Princípios da GUI, telas do MVP e regras aprendidas. Contém uma **PROPOSTA pendente de aprovação** (Spaces, abas por sessão, modelo/effort, estados novos). P8–P14 (mockup de 2026-12-02) aprovados pelo usuário; pendências no fim do arquivo |

## Relatórios (`reports/`)
Evidências, não especificações. Podem ficar desatualizados em relação ao código.

| Arquivo | Conteúdo |
|---|---|
| [reports/spike.md](reports/spike.md) | Plano e critérios do spike no Windows |
| [reports/spike-report.md](reports/spike-report.md) | Resultados medidos: Claude Code, OpenCode, Codex (parcial), IPC (S7) e GPUI (S1, S1b, S1c) |

## Estado geral
Backend completo para a v1 implementado no workspace: adaptadores (`claude`, `codex`, `opencode`, `antigravity` com 4 fixtures reais `stream`, `permission-approve`, `permission-deny`, `resume`; `gemini` removido do backend), persistência SQLite (`workspace`, `session`, `session_event`, `setting`), `workspace.*`, `models.list`, `session.set_model`, `session.set_permission_mode` (padrão `allow_all`), `session.rename`, `session_resumed` e plano B automático. Na UI (`luna-ui`), as regras P1–P6 de `ui/design.md` foram aprovadas pelo usuário em 2026-12-01, e P8–P14 em 2026-12-02. Detalhes em `reports/spike-report.md`.

## Lacunas conhecidas
- Specs por CLI (comportamento de cada adaptador) ainda não foram separadas de `api/protocol.md`.
- Spec de segurança transversal (IPC, permissões, segredos) ainda dispersa em `api/protocol.md` e `business-rules.md`.
- `database/schema.md`: `session_event` (só eventos finais) está especificado; `message`/`message_fts` e a busca seguem em rascunho.
- `DESIGN.md` (raiz) está desatualizado em relação ao código e a `ui/design.md` (ver "Dúvidas abertas" em `ui/design.md`).
