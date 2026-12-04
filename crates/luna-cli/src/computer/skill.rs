//! Skill do Computer Use da Luna: guia instalado para Claude, Codex, OpenCode e Antigravity.

use std::{fs, path::PathBuf};

pub fn skill_markdown(auto_enabled: bool) -> String {
    let frontmatter = if auto_enabled {
        "---\nname: luna-computer\ndescription: >-\n  Controla qualquer aplicativo, janela ou area da tela no Windows atraves do\n  `luna computer` (ou servidor MCP `luna mcp`): lista apps/janelas, le arvore\n  de acessibilidade (UIA), captura screenshots, clica por elemento ou coordenada,\n  digita texto, envia atalhos, rola, arrasta e aguarda controles.\n---\n"
    } else {
        "---\nname: luna-computer\ndescription: >-\n  Controla qualquer aplicativo, janela ou area da tela no Windows atraves do\n  `luna computer` (ou servidor MCP `luna mcp`): lista apps/janelas, le arvore\n  de acessibilidade (UIA), captura screenshots, clica por elemento ou coordenada,\n  digita texto, envia atalhos, rola, arrasta e aguarda controles.\ndisable-model-invocation: true\n---\n"
    };

    format!(
        r#"{frontmatter}
# Luna Computer Use

Use `luna computer <comando> --via-skill --json` para controlar qualquer janela ou tela no Windows.
Nao ha restricoes de apps: funciona tanto com controles nativos (UI Automation em
segundo plano quando suportado) quanto com coordenadas/teclado globais (`SendInput`)
em janelas GPUI, navegadores, Electron, DirectX ou desktop inteiro.

## Fluxo principal

```text
luna computer capabilities --via-skill --json
luna computer list-apps --via-skill --json
luna computer list-windows --app <nome|pid:N> --via-skill --json
luna computer get-app-state --app <nome|pid:N> --via-skill --json
luna computer screenshot --desktop --via-skill --json
```

## Acoes

```text
luna computer launch-app <caminho_ou_nome> [--args a,b] --via-skill --json
luna computer close-app --app <nome|pid:N> [--force] --via-skill --json
luna computer click --app <app> --element-index <n> --via-skill --json
luna computer click [--app <app>] --x <x> --y <y> [--mouse-button left|right|middle] [--double] [--modifiers Ctrl+Shift] --via-skill --json
luna computer move-mouse [--app <app>] --x <x> --y <y> --via-skill --json
luna computer drag [--app <app>] --from-x <x1> --from-y <y1> --to-x <x2> --to-y <y2> --via-skill --json
luna computer scroll [--app <app>] [--x <x> --y <y>] --direction up|down|left|right [--amount 3] --via-skill --json
luna computer type-text [--app <app>] [--element-index <n>] --text "texto" --via-skill --json
luna computer paste-text [--app <app>] --text "texto" --via-skill --json
luna computer set-value --app <app> --element-index <n> --value "texto" --via-skill --json
luna computer press-key [--app <app>] --key Return --via-skill --json
luna computer hotkey [--app <app>] --key Ctrl+S --via-skill --json
luna computer wait [--app <app>] (--text "Salvo" | --enabled "Continuar" | --window-title "Salvar") [--min-elements 15] [--timeout 10000] --via-skill --json
luna computer batch --steps-stdin --via-skill --json < steps.json
```

## Dicas

- Sempre leia `result.treeText` em `get-app-state` para obter os indices atualizados dos elementos.
- Para apps sem arvore UIA (ex.: canvas/GPUI/jogos), use `screenshot` para ler as coordenadas e aja com `--x` e `--y`.
- Prefira `batch --steps-stdin` (via pipe/stdin no PowerShell para evitar erros de aspas em JSON) ao encadear cliques, digitação e leitura final.
- Prefira `--no-screenshot` quando nao precisar da imagem para acelerar acoes em sequencia.
"#
    )
}

pub fn install_skill(auto_enabled: bool) -> Result<Vec<String>, String> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| "nao encontrei diretorio HOME/USERPROFILE".to_string())?;

    let targets = [
        home.join(".claude").join("skills").join("luna-computer").join("SKILL.md"),
        home.join(".codex").join("skills").join("luna-computer").join("SKILL.md"),
        home.join(".agents").join("skills").join("luna-computer").join("SKILL.md"),
    ];

    let content = skill_markdown(auto_enabled);
    let mut installed = Vec::new();
    for path in targets {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("criar pasta {}: {e}", parent.display()))?;
        }
        fs::write(&path, &content).map_err(|e| format!("gravar {}: {e}", path.display()))?;
        installed.push(path.display().to_string());
    }
    Ok(installed)
}
