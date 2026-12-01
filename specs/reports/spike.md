# Spike no Windows

Objetivo: validar os riscos que condicionam a stack antes de investir no MVP. Descartável: o código do spike não vira produto.

## Critérios

| # | Teste | Passa se |
|---|---|---|
| S1 | Janela GPUI no Windows 11 | Abre uma janela, renderiza texto e uma lista, sem travar, compilando com a versão de GPUI escolhida (git ou crates.io) |
| S2 | Adaptador OpenCode | Rust sobe o OpenCode (API HTTP ou `opencode acp`), cria sessão, envia prompt e recebe eventos traduzidos para o contrato do Luna |
| S3 | Permissão pela GUI no OpenCode | Um pedido de permissão chega como `permission.requested` e a resposta é aplicada pela CLI |
| S4 | Adaptador Codex | Rust sobe `codex app-server`, faz `initialize`, inicia turno, recebe eventos e responde uma aprovação. Registrar o protocolo e se roda no Windows nativo |
| S5 | Adaptador Claude Code | Rust consegue uma sessão viva com entrada contínua e permissões respondidas pela GUI. Comparar: protocolo reimplementado em Rust vs sidecar Node com o Agent SDK; registrar esforço e dependências |
| S6 | Retomada | Matar o processo de uma CLI e retomar pelo ID da sessão recupera o contexto |
| S7 | IPC | Daemon e cliente trocam JSON-RPC por named pipe com ACL restrita ao usuário |
| S8 | Isolamento de falha | Corromper a saída de um adaptador (formato inesperado) vira `status: error`/`raw` e a GUI continua funcionando |
| S9 | Gemini CLI | Confirmar se continua no MVP (migração de contas gratuitas) e qual canal usar (ACP ou stream-json) |

## Se falhar
- S1: reabrir D2 (avaliar Slint, Qt 6, iced) com fontes verificadas.
- S4 ou S5: a CLI sai do MVP ou usa outra abordagem (a decidir com o usuário).
- S8: revisar o contrato antes de continuar.

## Entrega
Relatório curto em specs/spike-report.md com resultado de cada teste, versões usadas e logs relevantes. Após o spike, atualizar 00-stack-decisions.md e remover a condição.
