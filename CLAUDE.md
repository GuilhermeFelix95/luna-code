# Luna Code (instruções do projeto)

Complementa o `CLAUDE.md` global. Em conflito, vale o que está aqui.

## Antes de implementar
- Leia `specs/README.md` e a spec da área. Não invente fora delas: se a spec for insuficiente ou conflitar, pergunte.
- Estrutura e regras de dependência entre crates: `specs/architecture.md`. O teste `crates/luna-core/tests/architecture.rs` as aplica.

## Comandos
- `cargo test --workspace`: deve passar sem avisos.
- `cargo run -p luna-cli -- --version`.
- `scripts\luna.cmd` (ou `luna` no PATH, se configurado): compila (incremental) e abre o app. `-NoBuild` só abre; `-Force` encerra app/daemon em execução antes (o Windows trava o exe em uso); `-Release` usa o perfil release.
- Spikes (`spikes/`) têm workspace próprio: rode `cargo` dentro de `spikes/spike` ou `spikes/spike-ui`. Não são parte do produto.

## Regras do projeto
- **A interface só é criada a partir de design desenhado e documentado em `specs/ui/` e aprovado pelo usuário.** Nenhuma tela, componente, cor, texto ou fluxo é decidido durante a implementação. Faltou uma decisão de design: pergunte e documente antes de codar. Os spikes de UI não são design aprovado.
- O contrato de eventos (`luna-protocol`) é a única fronteira com a GUI. Nenhum formato de CLI pode vazar para a UI.
- Todo texto vindo da CLI (caminho, comando, título) deve ser truncado ou quebrado e nunca decidir a largura de um controle de ação.
- O daemon nunca guarda credenciais das CLIs. Cada CLI cuida do próprio login.
- `unsafe` só em `luna-ipc` (ACL do Windows), com justificativa em comentário.
- O `gpui` só entra em `luna-ui`.
- Testes de adaptador usam fixtures reais em `crates/luna-adapters/tests/fixtures/`, sem dados pessoais (SID, nome da máquina, caminhos do usuário, IDs de instalação). Nunca guarde uma gravação bruta: passe pelo sanitizador (procedimento em `tests/fixtures/README.md`).
- A tradução de cada CLI é uma máquina de estados sem E/S (como `acp::Translator`); a E/S do processo é fina e separada.

## Windows
- O npm instala atalhos `.cmd`/`.ps1` para CLIs (ex.: `opencode`); `Command::new("opencode")` não os encontra. Resolver o binário real.
- Argumentos JSON passados do PowerShell 5.1 a executáveis perdem as aspas duplas. Em scripts de teste use `chave=valor`.
- Não recompile enquanto um executável do projeto estiver rodando: o Windows trava o arquivo.
- Um processo filho herda os handles herdáveis do pai, mesmo com `Stdio::null()`. Para iniciar o daemon em segundo plano use `luna_ipc::process::spawn_detached`, nunca `Command::spawn` direto.
- Testes que iniciam processos devem ter limite de tempo (um teste que trava custou 10 minutos).

## Licença
Apache-2.0. O campo de texto da UI deriva de código do `gpui` (Zed Industries): manter `NOTICE` e a atribuição no arquivo.
