//! Adaptadores das CLIs (Claude Code, Codex, ACP: OpenCode e Gemini).
//!
//! Cada adaptador lanca a CLI real e traduz o canal estruturado dela para `luna_protocol::Event`.
//! Regra: a traducao (funcoes puras, testadas com fixtures em `tests/fixtures/`) fica separada
//! da E/S do processo. Depende somente de `luna-protocol`.
//!
//! Origem do codigo: validado em `spikes/spike/src/{claude,codex,acp}.rs`
//! (resultados em `specs/reports/spike-report.md`). A migracao e por adaptador, com testes.
