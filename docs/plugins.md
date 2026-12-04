# Plugins da Luna Code

Qualquer usuário pode criar um plugin para a Luna em **qualquer linguagem** (Python, Node.js, Go, Rust, PowerShell, Bash) usando um arquivo `luna-plugin.toml` na raiz do projeto, no mesmo estilo do Herdr.

Os plugins rodam localmente na máquina do usuário como processos externos isolados, sem risco de travar ou derrubar a interface da Luna.

---

## Estrutura mínima de um plugin

```text
meu-plugin/
├── luna-plugin.toml
└── plugin.py          # ou binário, script Node, etc.
```

### Exemplo de `luna-plugin.toml`

```toml
id = "meu-plugin"
name = "Meu Plugin"
version = "0.1.0"
description = "Notifica e registra eventos das sessões da Luna"
author = "Seu Nome"
platforms = ["windows", "macos", "linux"]

# Opcional: executado uma vez ao instalar via GitHub/git
# [[build]]
# command = ["npm", "install", "--omit=dev"]

# Executado quando o daemon da Luna inicia
[[startup]]
command = ["python", "plugin.py", "startup"]

# Executado nos eventos do ciclo de vida
[[events]]
on = "session.turn_completed"
command = ["python", "plugin.py", "turn-done"]

# Botões manuais no menu Plugins e em `luna plugin run`
[[actions]]
id = "ping"
title = "Testar plugin"
description = "Dispara um toast de teste na Luna"
command = ["python", "plugin.py", "ping"]

# Painéis interativos abertos dentro do Terminal PTY da Luna (`luna plugin pane` ou menu Plugins)
[[panes]]
id = "meu-terminal"
title = "Terminal do Plugin"
description = "Abre um processo interativo no painel Terminal da Luna"
command = ["python", "plugin.py", "interactive"]

# Comandos de barra `/nome` direto no chat da Luna
[[commands]]
name = "meucomando"
description = "Dispara o plugin pelo chat (pode apontar para `command`, `pane` ou `action`)"
action = "ping"
```

---

## API da Luna para Plugins (`luna` CLI)

Qualquer plugin (ou script em execução no terminal) recebe `LUNA_ENV=1` e `LUNA_ENDPOINT_SUFFIX` e pode controlar a Luna diretamente:

```bash
luna notify "Título" "Mensagem" --level info
luna visual html "Relatório" ./relatorio.html
luna terminal open python meu_script.py --title "Meu Terminal"
luna workspace list --json
luna workspace open C:/meu/projeto
luna plugin pane meu-plugin meu-terminal
```

---

## Eventos suportados (`[[events]]`)

| Evento (`on`) | Quando dispara |
|---|---|
| `app.started` | Ao iniciar o daemon da Luna (`[[startup]]`) |
| `workspace.opened` | Quando uma pasta/projeto é aberto |
| `session.started` | Quando uma nova sessão de agente é iniciada |
| `session.turn_completed` | Quando o agente conclui um turno de resposta |
| `session.permission_requested` | Quando o agente pede permissão para uma ação |
| `session.error` | Quando ocorre um erro na sessão |
| `*` | Recebe todos os eventos acima |

---

## Entrada (Contexto passado ao plugin)

Sempre que um hook ou ação é executado, a Luna define:

### Variáveis de ambiente
- `LUNA_EVENT`: nome do evento (ex: `session.turn_completed` ou `action`)
- `LUNA_PLUGIN_ID`: `id` do plugin
- `LUNA_PLUGIN_DIR`: pasta raiz do plugin
- `LUNA_PLUGIN_DATA_DIR`: pasta persistente exclusiva para dados do plugin (`~/.luna/plugin-data/<id>`)
- `LUNA_WORKSPACE_PATH`: caminho do workspace (quando disponível)
- `LUNA_SESSION_ID`: ID da sessão (quando disponível)
- `LUNA_AGENT`: CLI do agente (`claude`, `codex`, `opencode`, `antigravity`)

### `stdin` (JSON)
```json
{
  "event": "session.turn_completed",
  "workspace_path": "C:/meu/projeto",
  "session_id": "s1",
  "agent": "codex"
}
```

---

## Saída (`stdout` JSON opcional)

Se o plugin imprimir um objeto JSON no `stdout`, a Luna interpreta automaticamente:

```json
{
  "toast": {
    "title": "Turno concluído",
    "body": "O agente finalizou a tarefa.",
    "level": "info"
  },
  "log": "Turno registrado com sucesso"
}
```

Campos opcionais aceitos:
- `toast`: `{ "title": "...", "body": "...", "level": "info|warning|error" }` — exibe banner na interface (e toast do sistema se habilitado).
- `visual`: `{ "title": "...", "kind": "html|markdown", "content": "..." }` — abre o visual gerado.
- `log` / `message`: texto resumido salvo na aba **Logs recentes**.

Se o plugin imprimir texto comum (não JSON), ele é salvo normalmente nos logs do plugin.

---

## Como instalar e gerenciar

### Pela interface da Luna
1. Abra **Configurações** -> **Plugins**.
2. Clique em **Pasta...** para vincular uma pasta local com `luna-plugin.toml`, **ou** digite `owner/repo` do GitHub / URL git e clique em **Instalar**.
3. Use os botões do card para **Ativar/Desativar**, **Remover** ou executar qualquer `[[actions]]`.

### Pela CLI (`luna`)
```bash
luna plugin install ./examples/hello-plugin
luna plugin install usuario/meu-plugin-luna
luna plugin list
luna plugin run hello-plugin ping
luna plugin disable hello-plugin
luna plugin enable hello-plugin
luna plugin logs
luna plugin remove hello-plugin
```
