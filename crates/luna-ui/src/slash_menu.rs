//! Menu «/» do composer (P9) e card de comando (P10): lógica sem GPUI.
//! A UI (`slash_menu_view.rs`) só lê e escreve por aqui. O texto do campo fica no composer.

use luna_protocol::{CommandInfo, CommandSource};

/// Grupos do menu, na ordem de exibição (P9). Grupo sem itens não aparece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grupo {
    Cli,
    Global,
    Projeto,
}

/// Uma seção do menu: os índices de `commands` que ela mostra, na ordem da CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Secao {
    pub grupo: Grupo,
    pub itens: Vec<usize>,
}

/// Estado do menu e do card, guardado no app. Não é por sessão: o composer também não é.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EstadoSlash {
    /// Esc fecha o menu; a próxima mudança de texto o reabre.
    pub fechado: bool,
    /// Índice do item ativo, sem limite. Quem lê usa `ativo_em`.
    ativo: usize,
    /// Card de comando escolhido, sem a barra.
    pub card: Option<String>,
}

/// O menu abre quando o texto começa com `/` e ainda não tem espaço (ou quebra de linha).
pub fn menu_aberto(texto: &str) -> bool {
    texto.starts_with('/') && !texto.chars().any(char::is_whitespace)
}

/// Texto depois da barra: é o filtro do menu.
pub fn filtro(texto: &str) -> &str {
    texto.strip_prefix('/').unwrap_or("")
}

/// Grupo de exibição de uma origem. `Unknown` aparece em «Comandos da CLI».
pub fn grupo_da_origem(origem: &CommandSource) -> Grupo {
    match origem {
        CommandSource::Cli | CommandSource::Unknown => Grupo::Cli,
        CommandSource::Global => Grupo::Global,
        CommandSource::Project => Grupo::Projeto,
    }
}

/// Faixa de relevância do comando para o filtro (menor = mais acima). `None` = não casa.
/// Nome igual, nome com prefixo, nome que contém, e só a descrição contém.
fn faixa(c: &CommandInfo, termo: &str) -> Option<u8> {
    if termo.is_empty() {
        return Some(0);
    }
    let nome = c.name.to_lowercase();
    if nome == termo {
        Some(0)
    } else if nome.starts_with(termo) {
        Some(1)
    } else if nome.contains(termo) {
        Some(2)
    } else if c.description.to_lowercase().contains(termo) {
        Some(3)
    } else {
        None
    }
}

/// Seções com os comandos que casam com o filtro (nome ou descrição, sem diferenciar maiúsculas).
/// Dentro de cada grupo, a ordem segue a faixa de relevância e, nela, a ordem original.
pub fn secoes(commands: &[CommandInfo], filtro: &str) -> Vec<Secao> {
    let termo = filtro.to_lowercase();
    [Grupo::Cli, Grupo::Global, Grupo::Projeto]
        .into_iter()
        .filter_map(|grupo| {
            let mut itens: Vec<(u8, usize)> = commands
                .iter()
                .enumerate()
                .filter(|(_, c)| grupo_da_origem(&c.source) == grupo)
                .filter_map(|(i, c)| faixa(c, &termo).map(|f| (f, i)))
                .collect();
            itens.sort_by_key(|&(f, i)| (f, i));
            let itens: Vec<usize> = itens.into_iter().map(|(_, i)| i).collect();
            (!itens.is_empty()).then_some(Secao { grupo, itens })
        })
        .collect()
}

/// Quantidade de itens exibidos somando todas as seções.
pub fn total_de_itens(secoes: &[Secao]) -> usize {
    secoes.iter().map(|s| s.itens.len()).sum()
}

/// Índice em `commands` do item de posição `ativo` na ordem exibida.
pub fn comando_no_indice(secoes: &[Secao], ativo: usize) -> Option<usize> {
    secoes
        .iter()
        .flat_map(|s| s.itens.iter())
        .nth(ativo)
        .copied()
}

/// Linha do item ativo na lista renderizada, contando os cabeçalhos de seção (para rolar até ele).
pub fn linha_do_ativo(secoes: &[Secao], ativo: usize) -> Option<usize> {
    let mut linha = 0;
    let mut restante = ativo;
    for secao in secoes {
        linha += 1; // cabeçalho da seção
        if restante < secao.itens.len() {
            return Some(linha + restante);
        }
        restante -= secao.itens.len();
        linha += secao.itens.len();
    }
    None
}

/// Comandos exclusivos de TUI sem efeito no modo headless (filtrados do menu `/`).
const TUI_ONLY_COMMANDS: &[&str] = &["theme", "vim", "terminal-setup", "statusline", "config"];

/// Indica se o comando deve aparecer no menu `/` da GUI.
pub fn comando_suportado(c: &CommandInfo) -> bool {
    if !matches!(c.source, CommandSource::Cli | CommandSource::Unknown) {
        return true;
    }
    let nome = c.name.trim_start_matches('/').to_ascii_lowercase();
    !TUI_ONLY_COMMANDS.contains(&nome.as_str())
}

/// Lista visível no menu `/`: filtra comandos só-TUI e garante `clear` em todas as CLIs.
pub fn comandos_visiveis(commands: &[CommandInfo]) -> Vec<CommandInfo> {
    let mut out: Vec<CommandInfo> = commands.iter().filter(|c| comando_suportado(c)).cloned().collect();
    if !out.iter().any(|c| c.name.trim_start_matches('/').eq_ignore_ascii_case("clear")) {
        out.insert(
            0,
            CommandInfo {
                name: "clear".into(),
                description: "Limpa a conversa e reinicia o contexto".into(),
                hint: None,
                source: CommandSource::Cli,
            },
        );
    }
    out
}

/// Ações locais interceptadas antes de enviar o prompt para a CLI (padrão Orca).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcaoLocal {
    Clear,
    CloseTab,
    OpenModelPicker,
    SetModel(String),
}

pub fn resolver_acao_local(texto: &str) -> Option<AcaoLocal> {
    let t = texto.trim();
    let rest = t.strip_prefix('/')?;
    let mut parts = rest.splitn(2, char::is_whitespace);
    let cmd = parts.next()?.to_ascii_lowercase();
    let arg = parts.next().unwrap_or("").trim();
    match cmd.as_str() {
        "clear" | "new" => Some(AcaoLocal::Clear),
        "exit" | "quit" => Some(AcaoLocal::CloseTab),
        "model" if arg.is_empty() => Some(AcaoLocal::OpenModelPicker),
        "model" => Some(AcaoLocal::SetModel(arg.to_string())),
        _ => None,
    }
}

/// Texto enviado à sessão: `/nome` com os argumentos depois. Sem card, é o texto normal.
pub fn monta_prompt(card: Option<&str>, args: &str) -> String {
    match card {
        None => args.to_string(),
        Some(nome) if args.trim().is_empty() => format!("/{nome}"),
        Some(nome) => format!("/{nome} {}", args.trim()),
    }
}

/// Enviar fica habilitado com texto ou com card (P8, P10).
pub fn pode_enviar(card: Option<&str>, texto: &str) -> bool {
    card.is_some() || !texto.trim().is_empty()
}

impl EstadoSlash {
    /// Índice do item ativo, limitado ao total atual (o filtro pode ter encolhido a lista).
    pub fn ativo_em(&self, total: usize) -> usize {
        self.ativo.min(total.saturating_sub(1))
    }

    /// Move o ativo um passo (`-1` ou `1`) sem dar a volta.
    pub fn move_ativo(&mut self, passo: isize, total: usize) {
        let ultimo = total.saturating_sub(1) as isize;
        let novo = (self.ativo_em(total) as isize + passo).clamp(0, ultimo);
        self.ativo = novo as usize;
    }

    /// Texto mudou: reabre o menu se o Esc o tinha fechado.
    pub fn ao_mudar_texto(&mut self) {
        self.fechado = false;
    }

    /// Esc: fecha até o texto mudar.
    pub fn fecha(&mut self) {
        self.fechado = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(nome: &str, descricao: &str, origem: CommandSource) -> CommandInfo {
        CommandInfo {
            name: nome.into(),
            description: descricao.into(),
            hint: None,
            source: origem,
        }
    }

    fn lista() -> Vec<CommandInfo> {
        vec![
            cmd("clear", "Limpa a conversa", CommandSource::Cli),
            cmd("review", "Revisa o codigo", CommandSource::Project),
            cmd("deploy", "Publica a versao", CommandSource::Global),
            cmd("model", "Troca o modelo", CommandSource::Unknown),
            cmd("Compact", "Resume o contexto", CommandSource::Cli),
        ]
    }

    #[test]
    fn menu_abre_so_com_barra_e_sem_espaco() {
        assert!(menu_aberto("/"));
        assert!(menu_aberto("/rev"));
        assert!(!menu_aberto(""));
        assert!(!menu_aberto("rev"));
        assert!(!menu_aberto(" /rev"));
        assert!(!menu_aberto("/rev x"));
        assert!(!menu_aberto("/rev\nx"));
    }

    #[test]
    fn filtro_e_o_texto_depois_da_barra() {
        assert_eq!(filtro("/"), "");
        assert_eq!(filtro("/rev"), "rev");
        assert_eq!(filtro("texto"), "");
    }

    #[test]
    fn grupos_seguem_a_ordem_da_spec_e_unknown_vai_para_cli() {
        let cmds = lista();
        let grupos: Vec<Grupo> = secoes(&cmds, "").iter().map(|s| s.grupo).collect();
        assert_eq!(grupos, vec![Grupo::Cli, Grupo::Global, Grupo::Projeto]);
        let cli = &secoes(&cmds, "")[0];
        assert_eq!(
            cli.itens,
            vec![0, 3, 4],
            "CLI e Unknown juntos, na ordem da lista"
        );
    }

    #[test]
    fn grupo_vazio_nao_aparece() {
        let cmds = vec![cmd("review", "Revisa", CommandSource::Project)];
        let s = secoes(&cmds, "");
        assert_eq!(
            s,
            vec![Secao {
                grupo: Grupo::Projeto,
                itens: vec![0]
            }]
        );
    }

    #[test]
    fn filtro_casa_nome_ou_descricao_sem_diferenciar_maiusculas() {
        let cmds = lista();
        assert_eq!(
            total_de_itens(&secoes(&cmds, "COMP")),
            1,
            "nome em maiúsculas"
        );
        assert_eq!(
            total_de_itens(&secoes(&cmds, "versao")),
            1,
            "casa na descrição"
        );
        assert_eq!(total_de_itens(&secoes(&cmds, "zzz")), 0);
        assert!(secoes(&cmds, "zzz").is_empty());
    }

    #[test]
    fn comando_no_indice_percorre_a_ordem_exibida() {
        let cmds = lista();
        let s = secoes(&cmds, "");
        assert_eq!(total_de_itens(&s), 5);
        let ordem: Vec<usize> = (0..5).filter_map(|i| comando_no_indice(&s, i)).collect();
        assert_eq!(ordem, vec![0, 3, 4, 2, 1], "CLI, Global, Projeto");
        assert_eq!(comando_no_indice(&s, 5), None);
    }

    #[test]
    fn navegacao_nao_da_a_volta() {
        let mut e = EstadoSlash::default();
        e.move_ativo(-1, 3);
        assert_eq!(e.ativo_em(3), 0, "no topo, para em 0");
        e.move_ativo(1, 3);
        e.move_ativo(1, 3);
        e.move_ativo(1, 3);
        assert_eq!(e.ativo_em(3), 2, "no fim, para no último");
    }

    #[test]
    fn navegacao_sem_itens_fica_em_zero() {
        let mut e = EstadoSlash::default();
        e.move_ativo(1, 0);
        assert_eq!(e.ativo_em(0), 0);
    }

    #[test]
    fn ativo_fica_limitado_quando_o_filtro_encolhe_a_lista() {
        let mut e = EstadoSlash::default();
        e.move_ativo(1, 5);
        e.move_ativo(1, 5);
        e.move_ativo(1, 5);
        assert_eq!(e.ativo_em(5), 3);
        assert_eq!(e.ativo_em(2), 1, "com 2 itens, o ativo vai ao último");
    }

    #[test]
    fn linha_do_ativo_conta_os_cabecalhos() {
        let cmds = lista();
        let s = secoes(&cmds, "");
        assert_eq!(
            linha_do_ativo(&s, 0),
            Some(1),
            "linha 0 é o cabeçalho de CLI"
        );
        assert_eq!(linha_do_ativo(&s, 2), Some(3));
        assert_eq!(
            linha_do_ativo(&s, 3),
            Some(5),
            "após o cabeçalho de Skills globais"
        );
        assert_eq!(
            linha_do_ativo(&s, 4),
            Some(7),
            "após o cabeçalho de Skills do projeto"
        );
        assert_eq!(linha_do_ativo(&s, 5), None);
    }

    #[test]
    fn monta_prompt_sem_card_e_texto_normal() {
        assert_eq!(monta_prompt(None, "oi tudo"), "oi tudo");
    }

    #[test]
    fn monta_prompt_com_card_junta_nome_e_argumentos() {
        assert_eq!(monta_prompt(Some("review"), ""), "/review");
        assert_eq!(monta_prompt(Some("review"), "   "), "/review");
        assert_eq!(
            monta_prompt(Some("review"), "  src/main.rs  "),
            "/review src/main.rs"
        );
    }

    #[test]
    fn enviar_habilita_com_texto_ou_com_card() {
        assert!(!pode_enviar(None, ""));
        assert!(!pode_enviar(None, "   "));
        assert!(pode_enviar(None, "x"));
        assert!(pode_enviar(Some("review"), ""));
    }

    #[test]
    fn esc_fecha_e_mudar_texto_reabre() {
        let mut e = EstadoSlash::default();
        e.fecha();
        assert!(e.fechado);
        e.ao_mudar_texto();
        assert!(!e.fechado);
    }

    #[test]
    fn filtro_ordena_nome_exato_prefixo_contem_e_so_descricao() {
        let l = vec![
            cmd("doctor", "Mostra o context da instalacao", CommandSource::Cli),
            cmd("my-context", "Outro", CommandSource::Cli),
            cmd("context-x", "Prefixo", CommandSource::Cli),
            cmd("Context", "Exato", CommandSource::Cli),
            cmd("clear", "Limpa o context", CommandSource::Cli),
        ];
        let s = secoes(&l, "context");
        let nomes: Vec<&str> = s[0].itens.iter().map(|&i| l[i].name.as_str()).collect();
        assert_eq!(nomes, ["Context", "context-x", "my-context", "doctor", "clear"]);
    }

    #[test]
    fn sem_filtro_mantem_a_ordem_original() {
        let l = lista();
        let s = secoes(&l, "");
        let cli: Vec<&str> = s[0].itens.iter().map(|&i| l[i].name.as_str()).collect();
        assert_eq!(cli, ["clear", "model", "Compact"]);
    }

    #[test]
    fn filtra_comandos_tui_e_garante_clear() {
        let bruto = vec![
            cmd("theme", "Tema", CommandSource::Cli),
            cmd("vim", "Modo vim", CommandSource::Cli),
            cmd("review", "Revisa", CommandSource::Project),
        ];
        let vis = comandos_visiveis(&bruto);
        let nomes: Vec<&str> = vis.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(nomes, ["clear", "review"]);
    }

    #[test]
    fn resolve_acoes_locais_de_comandos() {
        assert_eq!(resolver_acao_local("/clear"), Some(AcaoLocal::Clear));
        assert_eq!(resolver_acao_local("/new "), Some(AcaoLocal::Clear));
        assert_eq!(resolver_acao_local("/exit"), Some(AcaoLocal::CloseTab));
        assert_eq!(resolver_acao_local("/quit"), Some(AcaoLocal::CloseTab));
        assert_eq!(resolver_acao_local("/model"), Some(AcaoLocal::OpenModelPicker));
        assert_eq!(resolver_acao_local("/model haiku"), Some(AcaoLocal::SetModel("haiku".into())));
        assert_eq!(resolver_acao_local("/review src/"), None);
        assert_eq!(resolver_acao_local("/compact foco"), None);
    }
}
