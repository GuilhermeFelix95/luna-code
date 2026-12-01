# Luna Code

ADE (ambiente de desenvolvimento com agentes) nativo: roda várias CLIs de agentes de código (Claude Code, Codex, Gemini CLI, OpenCode) em um só lugar, sem o usuário perder o contexto do projeto. O Luna executa a CLI real e traduz o que ela emite em uma interface gráfica.

**Estado:** pré-MVP. A stack foi validada em spikes no Windows; o produto está na fase de estrutura. Resultados em [`specs/reports/spike-report.md`](specs/reports/spike-report.md).

## Stack
Rust. Daemon headless (`luna`) + GUI em GPUI (`luna-app`), conversando por named pipe restrito ao usuário. Licença Apache-2.0.

## Estrutura
```
crates/     luna-protocol, luna-adapters, luna-ipc, luna-core, luna-cli, luna-ui
specs/      especificações e decisões (comece por specs/README.md)
spikes/     protótipos descartáveis (referência)
```
Detalhes e regras de dependência: [`specs/architecture.md`](specs/architecture.md).

## Desenvolvimento
Requisitos no Windows: Rust (via rustup; a versão está em `rust-toolchain.toml`) e as Build Tools do Visual Studio com C++.

```
cargo test --workspace        # testes, inclusive a guarda de arquitetura
cargo run -p luna-cli -- --version
```
