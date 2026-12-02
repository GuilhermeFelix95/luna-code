//! Logica pura do campo de texto (sem GPUI): altura, linhas visuais, navegacao, Enter,
//! colagem e rolagem. Testavel sem janela.
//!
//! `row_starts` e a lista, em ordem crescente, dos offsets (em bytes) onde cada linha
//! visual comeca. O primeiro e sempre 0. Uma linha visual pode vir de quebra automatica
//! (inicio depois de espaco) ou de `\n` (inicio logo depois de `\n`).

/// Altura de uma linha visual do campo, em px (P8: sans 13 px, linha de 20 px).
pub const LINE_HEIGHT: f32 = 20.0;

/// Numero de linhas visiveis: clamp de `rows` em 1..=`max_lines` (P8: 1 a 8 linhas).
pub fn visible_rows(rows: usize, max_lines: usize) -> usize {
    rows.clamp(1, max_lines.max(1))
}

/// Altura do campo em px para `rows` linhas visuais, limitada a `max_lines`.
pub fn field_height(rows: usize, max_lines: usize) -> f32 {
    visible_rows(rows, max_lines) as f32 * LINE_HEIGHT
}

/// Indice da linha visual que contem `offset`. Um inicio de quebra automatica pertence a
/// linha de inicio (o cursor logo apos o espaco fica no comeco da proxima linha).
pub fn row_of(row_starts: &[usize], offset: usize) -> usize {
    row_starts.partition_point(|&s| s <= offset).saturating_sub(1)
}

/// Ultimo offset que ainda pertence a linha `row`: antes do `\n` (linha lógica) ou antes
/// dos espacos finais de uma quebra automatica. `text_len` e o tamanho do texto.
pub fn row_end(row_starts: &[usize], text: &str, row: usize) -> usize {
    let start = row_starts[row];
    let Some(&next) = row_starts.get(row + 1) else {
        return text.len();
    };
    let bytes = text.as_bytes();
    if bytes[next - 1] == b'\n' {
        return next - 1;
    }
    let mut end = next;
    while end > start && bytes[end - 1] == b' ' {
        end -= 1;
    }
    end
}

/// Linha visual alvo ao subir ou descer, ou `None` se ja esta na primeira/ultima.
pub fn vertical_target(row_count: usize, current_row: usize, down: bool) -> Option<usize> {
    if down {
        (current_row + 1 < row_count).then_some(current_row + 1)
    } else {
        current_row.checked_sub(1)
    }
}

/// Prende um offset dentro dos limites de `row` (usado ao subir/descer com a coluna atual).
pub fn clamp_to_row(row_starts: &[usize], text: &str, row: usize, offset: usize) -> usize {
    offset.clamp(row_starts[row], row_end(row_starts, text, row))
}

/// Efeito de Enter/Shift+Enter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnterAction {
    /// Envia o texto.
    Submit,
    /// Insere `\n` (so em campo multilinha).
    Newline,
    /// Nao faz nada.
    Nothing,
}

/// Decide o efeito de Enter. Durante composicao de IME nunca envia nem quebra linha.
/// Ctrl+Enter emite o envio no campo de commit: só com texto, sem composição IME.
pub fn atalho_envia(enter_newline: bool, composing: bool, blank: bool) -> bool {
    enter_newline && !composing && !blank
}

pub fn enter_action(shift: bool, composing: bool, multiline: bool) -> EnterAction {
    match (composing, shift, multiline) {
        (true, _, _) => EnterAction::Nothing,
        (false, false, _) => EnterAction::Submit,
        (false, true, true) => EnterAction::Newline,
        (false, true, false) => EnterAction::Nothing,
    }
}

/// Texto a inserir ao colar. Campo de uma linha troca `\n` por espaco; multilinha preserva
/// quebras e normaliza `\r\n` e `\r` (clipboard do Windows) para `\n`.
pub fn paste_text(raw: &str, multiline: bool) -> String {
    if multiline {
        raw.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        raw.replace("\r\n", " ").replace(['\n', '\r'], " ")
    }
}

/// Maior rolagem possivel do conteudo dentro da janela visivel.
pub fn max_scroll(content_h: f32, viewport_h: f32) -> f32 {
    (content_h - viewport_h).max(0.0)
}

/// Rolagem limitada a 0..=max.
pub fn clamp_scroll(offset: f32, content_h: f32, viewport_h: f32) -> f32 {
    offset.clamp(0.0, max_scroll(content_h, viewport_h))
}

/// Rolagem minima que deixa visivel o trecho `cursor_top..cursor_bottom`.
pub fn follow_cursor(
    offset: f32,
    cursor_top: f32,
    cursor_bottom: f32,
    content_h: f32,
    viewport_h: f32,
) -> f32 {
    let mut o = clamp_scroll(offset, content_h, viewport_h);
    if cursor_top < o {
        o = cursor_top;
    } else if cursor_bottom > o + viewport_h {
        o = cursor_bottom - viewport_h;
    }
    clamp_scroll(o, content_h, viewport_h)
}

/// Largura do caret (cursor piscante) em px. Entra na conta da rolagem para o cursor no fim do texto caber.
pub const CARET_WIDTH: f32 = 2.0;

/// Rolagem horizontal do campo de uma linha que deixa o cursor visivel na janela de `viewport_w`.
/// `cursor_x` e `content_w` sao a posicao do cursor e a largura do texto, sem rolagem.
/// Fica em 0..=(conteudo - janela + caret): nunca negativa nem alem do fim do texto.
pub fn scroll_x_for_cursor(cursor_x: f32, current: f32, viewport_w: f32, content_w: f32) -> f32 {
    if viewport_w <= 0.0 {
        return 0.0;
    }
    let max = (content_w + CARET_WIDTH - viewport_w).max(0.0);
    let mut x = current.clamp(0.0, max);
    if cursor_x < x {
        x = cursor_x;
    } else if cursor_x + CARET_WIDTH > x + viewport_w {
        x = cursor_x + CARET_WIDTH - viewport_w;
    }
    x.clamp(0.0, max)
}

/// Converte um intervalo em unidades UTF-16 (IME) para bytes de `text`, sempre em limite de caractere.
pub fn utf16_range_to_bytes(text: &str, start: usize, end: usize) -> std::ops::Range<usize> {
    let to_bytes = |target: usize| {
        let (mut bytes, mut units) = (0, 0);
        for ch in text.chars() {
            if units >= target {
                break;
            }
            units += ch.len_utf16();
            bytes += ch.len_utf8();
        }
        bytes
    };
    to_bytes(start)..to_bytes(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atalho_de_envio_do_commit_so_vale_no_campo_de_commit() {
        // Ctrl+Enter emite o envio só no campo de commit (enter_newline), sem composição IME e com texto.
        assert!(atalho_envia(true, false, false));
        assert!(!atalho_envia(false, false, false), "composer: Ctrl+Enter nao envia");
        assert!(!atalho_envia(true, true, false), "composicao IME em andamento");
        assert!(!atalho_envia(true, false, true), "campo vazio");
    }

    #[test]
    fn altura_cresce_de_1_a_8_linhas() {
        assert_eq!(field_height(0, 8), 20.0);
        assert_eq!(field_height(1, 8), 20.0);
        assert_eq!(field_height(5, 8), 100.0);
        assert_eq!(field_height(8, 8), 160.0);
    }

    #[test]
    fn altura_nao_passa_do_limite() {
        assert_eq!(visible_rows(9, 8), 8);
        assert_eq!(field_height(50, 8), 160.0);
    }

    #[test]
    fn linha_de_inicio_pertence_a_propria_linha() {
        // "ab\ncd": linhas em 0 e 3
        let rows = [0, 3];
        assert_eq!(row_of(&rows, 0), 0);
        assert_eq!(row_of(&rows, 2), 0);
        assert_eq!(row_of(&rows, 3), 1);
        assert_eq!(row_of(&rows, 5), 1);
    }

    #[test]
    fn fim_de_linha_logica_exclui_o_newline() {
        let text = "ab\ncd";
        assert_eq!(row_end(&[0, 3], text, 0), 2);
        assert_eq!(row_end(&[0, 3], text, 1), 5);
    }

    #[test]
    fn fim_de_quebra_automatica_exclui_espacos_finais() {
        // "aaa bbb": quebra antes de "bbb" (offset 4), espaco fica na linha 0
        let text = "aaa bbb";
        let rows = [0, 4];
        assert_eq!(row_end(&rows, text, 0), 3);
        assert_eq!(row_end(&rows, text, 1), 7);
    }

    #[test]
    fn subir_e_descer_respeitam_bordas() {
        assert_eq!(vertical_target(3, 0, false), None);
        assert_eq!(vertical_target(3, 1, false), Some(0));
        assert_eq!(vertical_target(3, 1, true), Some(2));
        assert_eq!(vertical_target(3, 2, true), None);
    }

    #[test]
    fn coluna_e_presa_a_linha_de_destino() {
        let text = "ab\ncdef";
        let rows = [0, 3];
        // linha 0 termina em 2: offset 5 (dentro da linha 1) cai para 2
        assert_eq!(clamp_to_row(&rows, text, 0, 5), 2);
        assert_eq!(clamp_to_row(&rows, text, 1, 0), 3);
        assert_eq!(clamp_to_row(&rows, text, 1, 4), 4);
    }

    #[test]
    fn enter_envia_shift_enter_quebra() {
        assert_eq!(enter_action(false, false, true), EnterAction::Submit);
        assert_eq!(enter_action(false, false, false), EnterAction::Submit);
        assert_eq!(enter_action(true, false, true), EnterAction::Newline);
        assert_eq!(enter_action(true, false, false), EnterAction::Nothing);
    }

    #[test]
    fn enter_durante_ime_nao_faz_nada() {
        assert_eq!(enter_action(false, true, true), EnterAction::Nothing);
        assert_eq!(enter_action(true, true, true), EnterAction::Nothing);
    }

    #[test]
    fn colagem_preserva_quebras_no_multilinha() {
        assert_eq!(paste_text("a\nb", true), "a\nb");
        assert_eq!(paste_text("a\r\nb\rc", true), "a\nb\nc");
    }

    #[test]
    fn colagem_no_campo_de_uma_linha_troca_quebra_por_espaco() {
        assert_eq!(paste_text("a\nb", false), "a b");
    }

    #[test]
    fn rolagem_fica_entre_zero_e_o_maximo() {
        assert_eq!(max_scroll(100.0, 160.0), 0.0);
        assert_eq!(max_scroll(200.0, 160.0), 40.0);
        assert_eq!(clamp_scroll(-5.0, 200.0, 160.0), 0.0);
        assert_eq!(clamp_scroll(90.0, 200.0, 160.0), 40.0);
    }

    #[test]
    fn cursor_abaixo_da_janela_rola_para_mostrar() {
        // cursor na linha 9 (y 180..200), janela 160, conteudo 200
        assert_eq!(follow_cursor(0.0, 180.0, 200.0, 200.0, 160.0), 40.0);
    }

    #[test]
    fn cursor_acima_da_janela_rola_para_cima() {
        assert_eq!(follow_cursor(40.0, 0.0, 20.0, 200.0, 160.0), 0.0);
    }

    #[test]
    fn cursor_visivel_nao_muda_a_rolagem() {
        assert_eq!(follow_cursor(20.0, 40.0, 60.0, 200.0, 160.0), 20.0);
    }

    #[test]
    fn conteudo_que_cabe_zera_a_rolagem() {
        assert_eq!(follow_cursor(30.0, 0.0, 20.0, 100.0, 160.0), 0.0);
    }

    #[test]
    fn selecao_do_ime_fica_em_limite_de_caractere() {
        // Composição "か" (1 unidade UTF-16) com cursor ao fim: 1..1 relativo ao texto novo.
        let r = utf16_range_to_bytes("か", 1, 1);
        assert_eq!(r, 3..3);
        let r = utf16_range_to_bytes("a😀b", 1, 3);
        assert_eq!(r, 1..5);
        assert_eq!(utf16_range_to_bytes("", 5, 9), 0..0);
    }

    #[test]
    fn colar_crlf_em_uma_linha_vira_um_espaco() {
        assert_eq!(paste_text("a\r\nb\rc\nd", false), "a b c d");
    }

    #[test]
    fn rolagem_horizontal_acompanha_cursor_a_direita() {
        // cursor em x=300, janela de 100 px a partir de 0, texto de 400 px
        let esperado = 300.0 + CARET_WIDTH - 100.0;
        assert_eq!(scroll_x_for_cursor(300.0, 0.0, 100.0, 400.0), esperado);
    }

    #[test]
    fn rolagem_horizontal_volta_com_cursor_a_esquerda() {
        assert_eq!(scroll_x_for_cursor(50.0, 200.0, 100.0, 400.0), 50.0);
    }

    #[test]
    fn rolagem_horizontal_nao_muda_com_cursor_visivel() {
        assert_eq!(scroll_x_for_cursor(50.0, 10.0, 100.0, 400.0), 10.0);
    }

    #[test]
    fn rolagem_horizontal_zera_quando_o_texto_cabe() {
        assert_eq!(scroll_x_for_cursor(30.0, 0.0, 100.0, 50.0), 0.0);
        assert_eq!(scroll_x_for_cursor(30.0, 20.0, 100.0, 50.0), 0.0);
    }

    #[test]
    fn rolagem_horizontal_nunca_negativa_nem_alem_do_fim() {
        assert_eq!(scroll_x_for_cursor(0.0, 0.0, 100.0, 400.0), 0.0);
        // cursor no fim do texto (x = 400): rola so o necessario para o caret caber
        let esperado = 400.0 + CARET_WIDTH - 100.0;
        assert_eq!(scroll_x_for_cursor(400.0, 0.0, 100.0, 400.0), esperado);
        assert_eq!(scroll_x_for_cursor(400.0, 900.0, 100.0, 400.0), esperado);
    }

    #[test]
    fn rolagem_horizontal_com_janela_invalida_fica_zero() {
        assert_eq!(scroll_x_for_cursor(300.0, 0.0, 0.0, 400.0), 0.0);
    }
}
