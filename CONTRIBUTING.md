# Contribuindo com a Luna Code

Obrigado pelo interesse em contribuir com a **Luna Code**! Este guia reúne as regras de desenvolvimento, arquitetura e abertura de Pull Requests do projeto.

---

## 1. Fluxo de contribuição (Git & PRs)

A branch `main` é **protegida**: ninguém pode fazer push direto ou force-push nela. Todo código entra via Pull Request:

1. Faça um **fork** do repositório ou crie uma branch a partir da `main` atualizada:
   ```bash
   git checkout main
   git pull origin main
   git checkout -b feat/minha-melhoria
   ```
2. Faça commits claros e objetivos (ex.: `feat(ui): ...`, `fix(adapters): ...`, `docs: ...`).
3. Abra um **Pull Request** contra `main`.
4. Para o PR ser aceito, todos os checks obrigatórios do CI precisam passar nos 3 sistemas operacionais:
   - `test (windows-latest)`
   - `test (ubuntu-latest)`
   - `test (macos-latest)`
5. Todas as conversas/comentários de revisão no PR devem ser resolvidos antes do merge.

---

## 2. Ambiente e execução local

### Pré-requisitos
- **Rust** (toolchain configurada em `Cargo.toml`, edition `2024`)
- **Git**

### Rodando em modo desenvolvimento
No Windows:
```powershell
.\scripts\luna.cmd
```
Ou diretamente via Cargo:
```bash
cargo run -p luna-cli -- --version
cargo run -p luna-ui
```

---

## 3. Verificações obrigatórias antes do PR

Antes de abrir ou atualizar seu Pull Request, execute localmente:

```bash
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

O CI trata qualquer aviso do `clippy` como erro (`-D warnings`).

---

## 4. Regras de arquitetura

A separação entre os crates do workspace é verificada automaticamente pelo teste `crates/luna-core/tests/architecture.rs`:

- `luna-protocol`: apenas tipos e contratos (JSON-RPC, eventos, manifesto de plugins). **Sem E/S e sem runtime.**
- `luna-adapters`: adaptadores das CLIs (`claude`, `codex`, `opencode`, `antigravity`). Depende apenas de `luna-protocol`.
- `luna-ipc`: transporte JSON-RPC (Named Pipe no Windows / Unix Socket). Depende apenas de `luna-protocol`.
- `luna-core`: daemon headless (sessões, SQLite, permissões, motor de plugins).
- `luna-cli`: executável `luna` (daemon + CLI headless).
- `luna-ui`: interface desktop GPUI (`luna-app`). Comunica-se com o daemon apenas via `luna-ipc` + `luna-protocol` (não pode depender de `luna-core`).

---

## 5. Criando Plugins

Qualquer pessoa pode criar plugins externos em qualquer linguagem sem precisar recompilar a Luna. Consulte o guia completo em [`docs/plugins.md`](docs/plugins.md) e o exemplo em [`examples/hello-plugin/`](examples/hello-plugin/).
