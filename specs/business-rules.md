# Regras de negócio

## Sessões e contexto
- O daemon mantém as sessões vivas quando a UI fecha.
- Após reiniciar a máquina, os processos não sobrevivem. O ADE restaura workspace e layout e retoma cada sessão pelo ID da própria CLI, via o adaptador (ex.: `--resume`, `codex resume`, `session/load`). Se o ID for inválido, abre uma sessão nova no mesmo diretório.
- O ADE não duplica a conversa da CLI. Guarda a referência da sessão e o histórico estruturado para busca.
- Memória compartilhada entre CLIs diferentes: **fase 2**. No MVP o ADE só lê o `AGENTS.md` do repositório.

## Permissões
- Padrão: perguntar na GUI a cada pedido (evento `permission.requested` do contrato).
- O suporte varia por CLI (capacidade `interactive_permissions` do adaptador). Quando uma CLI não permite aprovar pela GUI, a GUI mostra isso e oferece só os modos pré-definidos dela.
- O usuário pode criar regras "permitir neste projeto" (tabela `permission_rule`).
- Modo "permitir tudo": opt-in por sessão ou projeto, nunca ligado por padrão, com indicador sempre visível na GUI.

## Credenciais
- Cada CLI mantém o próprio login. O ADE nunca armazena chaves nem tokens; só dispara o fluxo de autenticação da CLI.

## Histórico e segredos
- Histórico gravado por padrão no SQLite local.
- Mascaramento de padrões de segredo conhecidos antes de gravar (lista a definir; ex.: chaves de API, tokens).
- O usuário pode desligar o histórico por projeto.

## Isolamento
- Worktree git opt-in por sessão. Sem repositório git, a sessão roda na pasta do projeto.
- Worktrees isolam arquivos, mas não portas nem bancos compartilhados (limite conhecido).
