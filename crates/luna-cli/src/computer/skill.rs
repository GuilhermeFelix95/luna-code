//! Skill do Computer Use da Luna: guia instalado para Claude, Codex, OpenCode e Antigravity.

use std::{fs, path::PathBuf};

pub const SKILL_CONTENT: &str = r#"---
name: luna-computer
description: >-
  Controla qualquer aplicativo, janela ou area da tela no Windows atraves do
  `luna computer` (ou servidor MCP `luna mcp`): lista apps/janelas, le arvore
  de acessibilidade (UIA), captura screenshots, clica por elemento ou coordenada,
  digita texto, envia atalhos, rola, arrasta e aguarda controles.
---

# Luna Computer Use

Use `luna computer <comando> --json` para controlar qualquer janela ou tela no Windows.
Nao ha restricoes de apps: funciona tanto com controles nativos (UI Automation em
segundo plano quando suportado) quanto com coordenadas/teclado globais (`SendInput`)
em janelas GPUI, navegadores, Electron, DirectX ou desktop inteiro.

## Fluxo principal

```text
luna computer capabilities --json
luna computer list-apps --json
luna computer list-windows --app <nome|pid:N> --json
luna computer get-app-state --app <nome|pid:N> --json
luna computer screenshot --desktop --json
```

## Acoes

```text
luna computer launch-app <caminho_ou_nome> [--args a,b] --json
luna computer close-app --app <nome|pid:N> [--force] --json
luna computer click --app <app> --element-index <n> --json
luna computer click [--app <app>] --x <x> --y <y> [--mouse-button left|right|middle] [--double] [--modifiers Ctrl+Shift] --json
luna computer move-mouse [--app <app>] --x <x> --y <y> --json
luna computer drag [--app <app>] --from-x <x1> --from-y <y1> --to-x <x2> --to-y <y2> --json
luna computer scroll [--app <app>] [--x <x> --y <y>] --direction up|down|left|right [--amount 3] --json
luna computer type-text [--app <app>] [--element-index <n>] --text "texto" --json
luna computer paste-text [--app <app>] --text "texto" --json
luna computer set-value --app <app> --element-index <n> --value "texto" --json
luna computer press-key [--app <app>] --key Return --json
luna computer hotkey [--app <app>] --key Ctrl+S --json
luna computer wait --app <app> (--text "Salvo" | --enabled "Continuar" | --window-title "Salvar") [--timeout 10000] --json
```

## Dicas

- Sempre leia `result.treeText` em `get-app-state` para obter os indices atualizados dos elementos.
- Para apps sem arvore UIA (ex.: canvas/GPUI/jogos), use `screenshot` para ler as coordenadas e aja com `--x` e `--y`.
- Prefira `--no-screenshot` quando nao precisar da imagem para acelerar acoes em sequencia.
"#;

pub fn install_skill() -> Result<Vec<String>, String> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| "nao encontrei diretorio HOME/USERPROFILE".to_string())?;

    let targets = [
        home.join(".claude").join("skills").join("luna-computer").join("SKILL.md"),
        home.join(".codex").join("skills").join("luna-computer").join("SKILL.md"),
        home.join(".agents").join("skills").join("luna-computer").join("SKILL.md"),
    ];

    let mut installed = Vec::new();
    for path in targets {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("criar pasta {}: {e}", parent.display()))?;
        }
        fs::write(&path, SKILL_CONTENT).map_err(|e| format!("gravar {}: {e}", path.display()))?;
        installed.push(path.display().to_string());
    }
    Ok(installed)
}
