# Banco de dados (SQLite)

Um arquivo por usuário, no diretório de dados do app. Rascunho do modelo; refinar antes da implementação.

| Tabela | Campos principais | Uso |
|---|---|---|
| `workspace` | id, caminho da pasta, nome, layout (JSON), criado_em | Workspace por projeto |
| `session` | id, workspace_id, cli (claude/codex/gemini/opencode), cli_session_id, cwd, worktree_path (nulo), estado, criado_em | Sessão e referência para retomar pela CLI |
| `message` | id, session_id, papel, conteúdo mascarado, criado_em | Histórico estruturado |
| `message_fts` | índice FTS5 sobre `message` | Busca entre CLIs |
| `permission_rule` | id, workspace_id, cli, padrão, decisão | Regras salvas por projeto |
| `setting` | chave, valor | Configurações (ex.: histórico ligado por projeto) |

Regras:
- O ADE guarda só a referência da sessão da CLI (`cli_session_id`), não a conversa completa da CLI.
- O histórico (`message`) passa pelo mascaramento de segredos antes de gravar (ver business-rules.md).
- Credenciais e tokens das CLIs nunca entram neste banco.
