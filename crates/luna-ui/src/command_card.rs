//! Card de comando no chat (P10, parte Chat): reconhece a mensagem do usuário que é um comando.
//! Lógica sem GPUI; o desenho fica em `command_card_view.rs`.

use luna_protocol::CommandInfo;

/// Se `text` é um comando conhecido, devolve `(nome_com_barra, argumentos)`.
///
/// Só vira card o texto que começa com `/` (espaços à esquerda são ignorados) e cujo nome,
/// sem a barra, existe em `known` (comparação exata). Argumentos: o resto do texto sem espaços
/// nas pontas; quebras de linha internas são preservadas.
pub fn parse_command_message<'a>(
    text: &'a str,
    known: &[CommandInfo],
) -> Option<(&'a str, &'a str)> {
    let t = text.trim_start();
    let sem_barra = t.strip_prefix('/')?;
    let fim = sem_barra.find(char::is_whitespace).unwrap_or(sem_barra.len());
    let nome = &sem_barra[..fim];
    if nome.is_empty() || !known.iter().any(|c| c.name == nome) {
        return None;
    }
    // A barra tem 1 byte: `fim + 1` é fronteira de caractere.
    Some((&t[..fim + 1], sem_barra[fim..].trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use luna_protocol::CommandSource;

    fn cmd(nome: &str) -> CommandInfo {
        CommandInfo {
            name: nome.into(),
            description: String::new(),
            hint: None,
            source: CommandSource::Cli,
        }
    }

    fn conhecidos() -> Vec<CommandInfo> {
        vec![cmd("review"), cmd("clear")]
    }

    #[test]
    fn comando_conhecido_com_argumentos() {
        assert_eq!(
            parse_command_message("/review src/main.rs", &conhecidos()),
            Some(("/review", "src/main.rs"))
        );
    }

    #[test]
    fn comando_sem_argumentos_tem_args_vazio() {
        assert_eq!(parse_command_message("/clear", &conhecidos()), Some(("/clear", "")));
        assert_eq!(parse_command_message("/clear   ", &conhecidos()), Some(("/clear", "")));
    }

    #[test]
    fn nome_desconhecido_continua_texto_comum() {
        assert_eq!(parse_command_message("/rev", &conhecidos()), None);
        assert_eq!(parse_command_message("/desconhecido x", &conhecidos()), None);
        assert_eq!(parse_command_message("/review", &[]), None, "lista vazia nunca vira card");
    }

    #[test]
    fn texto_sem_barra_no_inicio_nao_e_comando() {
        assert_eq!(parse_command_message("review", &conhecidos()), None);
        assert_eq!(parse_command_message("oi /review", &conhecidos()), None);
    }

    #[test]
    fn espacos_a_esquerda_sao_ignorados() {
        assert_eq!(
            parse_command_message("  /review x", &conhecidos()),
            Some(("/review", "x"))
        );
    }

    #[test]
    fn comparacao_do_nome_e_exata() {
        assert_eq!(parse_command_message("/Review", &conhecidos()), None);
    }

    #[test]
    fn barra_sozinha_ou_seguida_de_espaco_nao_e_comando() {
        assert_eq!(parse_command_message("/", &conhecidos()), None);
        assert_eq!(parse_command_message("/ review", &conhecidos()), None);
    }

    #[test]
    fn quebras_de_linha_nos_argumentos_sao_preservadas() {
        assert_eq!(
            parse_command_message("/review a\n  b\nc  ", &conhecidos()),
            Some(("/review", "a\n  b\nc"))
        );
    }

    #[test]
    fn quebra_logo_apos_o_nome_separa_o_nome_dos_argumentos() {
        assert_eq!(
            parse_command_message("/review\nsrc", &conhecidos()),
            Some(("/review", "src"))
        );
    }

    #[test]
    fn caminho_com_barra_nao_e_nome_de_comando() {
        assert_eq!(parse_command_message("/review/x", &conhecidos()), None);
    }
}
