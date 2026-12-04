//! Renderizador Markdown para mensagens do chat (`specs/ui/design.md`).
//! Separa o parsing (`parse_blocks`, testavel sem GPUI) da renderizacao GPUI.

use crate::selectable_text::{SelectableText, TextSelection};
use crate::tokens::Palette;
use gpui::{div, prelude::*, px, FontStyle, FontWeight, HighlightStyle, SharedString};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// Numero maximo de textos parseados mantidos em cache (por thread de UI).
/// Ao exceder, o cache e esvaziado: simples e suficiente para o chat.
const PARSE_CACHE_MAX: usize = 256;

/// Chave: o proprio texto (sem risco de colisao). Valor: blocos ja parseados.
type ParseCache = RefCell<HashMap<String, Rc<Vec<MdBlock>>>>;

thread_local! {
    static PARSE_CACHE: ParseCache = RefCell::new(HashMap::new());
}

#[cfg(test)]
thread_local! {
    static PARSE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Devolve os blocos de `text`, reaproveitando o parse anterior quando o texto nao mudou.
fn parse_cached(text: &str) -> Rc<Vec<MdBlock>> {
    if let Some(hit) = PARSE_CACHE.with(|c| c.borrow().get(text).cloned()) {
        return hit;
    }
    #[cfg(test)]
    PARSE_COUNT.with(|c| c.set(c.get() + 1));
    let blocks = Rc::new(parse_blocks(text));
    PARSE_CACHE.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= PARSE_CACHE_MAX {
            map.clear();
        }
        map.insert(text.to_owned(), Rc::clone(&blocks));
    });
    blocks
}

#[cfg(test)]
fn parse_count() -> usize {
    PARSE_COUNT.with(|c| c.get())
}

#[cfg(test)]
fn cache_len() -> usize {
    PARSE_CACHE.with(|c| c.borrow().len())
}

#[cfg(test)]
fn reset_cache() {
    PARSE_CACHE.with(|c| c.borrow_mut().clear());
    PARSE_COUNT.with(|c| c.set(0));
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyledTextData {
    pub text: SharedString,
    pub spans: Vec<(Range<usize>, SpanStyle)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading { level: u8, content: StyledTextData },
    Paragraph(StyledTextData),
    CodeBlock { lang: SharedString, code: SharedString },
    ListItem { ordered_index: Option<u64>, depth: usize, content: StyledTextData },
    BlockQuote(Vec<MdBlock>),
    Table { aligns: Vec<ColAlign>, header: Vec<StyledTextData>, rows: Vec<Vec<StyledTextData>> },
    Rule,
}

/// Alinhamentos, cabeçalho e linhas de uma tabela durante o parse.
type TabelaEmConstrucao = (Vec<ColAlign>, Vec<StyledTextData>, Vec<Vec<StyledTextData>>);

/// Alinhamento de uma coluna de tabela (`:--`, `:-:`, `--:`; sem marcador = esquerda).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColAlign {
    Left,
    Center,
    Right,
}

#[derive(Default)]
struct InlineBuf {
    text: String,
    spans: Vec<(Range<usize>, SpanStyle)>,
}

impl InlineBuf {
    fn push(&mut self, s: &str, style: &SpanStyle) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        let end = self.text.len();
        if style.bold || style.italic || style.strike || style.code || style.link {
            self.spans.push((start..end, style.clone()));
        }
    }

    fn take(&mut self) -> StyledTextData {
        StyledTextData {
            text: SharedString::from(std::mem::take(&mut self.text)),
            spans: std::mem::take(&mut self.spans),
        }
    }

    fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

pub fn parse_blocks(input: &str) -> Vec<MdBlock> {
    let opts = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_TABLES;
    let parser = Parser::new_ext(input, opts);

    let mut root: Vec<MdBlock> = Vec::new();
    let mut quote_stack: Vec<Vec<MdBlock>> = Vec::new();
    let mut inline = InlineBuf::default();
    let mut style = SpanStyle {
        bold: false,
        italic: false,
        strike: false,
        code: false,
        link: false,
    };

    let mut heading_level: Option<u8> = None;
    let mut in_code_block: Option<(String, String)> = None;
    let mut list_stack: Vec<Option<u64>> = Vec::new();
    let mut in_item = false;
    let mut item_index: Option<u64> = None;
    // Tabela em construção: alinhamentos, cabeçalho, linhas e a linha corrente.
    let mut tabela: Option<TabelaEmConstrucao> = None;
    let mut linha: Vec<StyledTextData> = Vec::new();

    let push_block = |blk: MdBlock, root: &mut Vec<MdBlock>, quotes: &mut [Vec<MdBlock>]| {
        if let Some(q) = quotes.last_mut() {
            q.push(blk);
        } else {
            root.push(blk);
        }
    };

    for ev in parser {
        match ev {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    let lvl = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        _ => 4,
                    };
                    heading_level = Some(lvl);
                }
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => l.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    in_code_block = Some((lang, String::new()));
                }
                Tag::List(start) => list_stack.push(start),
                Tag::Item => {
                    if !inline.is_empty() && in_item {
                        let depth = list_stack.len().saturating_sub(1);
                        push_block(
                            MdBlock::ListItem {
                                ordered_index: item_index,
                                depth,
                                content: inline.take(),
                            },
                            &mut root,
                            &mut quote_stack,
                        );
                    }
                    in_item = true;
                    item_index = list_stack.last_mut().and_then(|opt| {
                        let cur = *opt;
                        if let Some(n) = opt {
                            *n += 1;
                        }
                        cur
                    });
                }
                Tag::Table(aligns) => {
                    let aligns = aligns
                        .iter()
                        .map(|a| match a {
                            Alignment::Center => ColAlign::Center,
                            Alignment::Right => ColAlign::Right,
                            _ => ColAlign::Left,
                        })
                        .collect();
                    tabela = Some((aligns, Vec::new(), Vec::new()));
                    linha.clear();
                }
                Tag::TableHead | Tag::TableRow => linha.clear(),
                Tag::BlockQuote(_) => quote_stack.push(Vec::new()),
                Tag::Strong => style.bold = true,
                Tag::Emphasis => style.italic = true,
                Tag::Strikethrough => style.strike = true,
                Tag::Link { .. } => style.link = true,
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => {
                    let lvl = heading_level.take().unwrap_or(3);
                    if !inline.is_empty() {
                        push_block(
                            MdBlock::Heading {
                                level: lvl,
                                content: inline.take(),
                            },
                            &mut root,
                            &mut quote_stack,
                        );
                    }
                }
                TagEnd::Paragraph => {
                    if !inline.is_empty() {
                        if in_item {
                            let depth = list_stack.len().saturating_sub(1);
                            push_block(
                                MdBlock::ListItem {
                                    ordered_index: item_index.take(),
                                    depth,
                                    content: inline.take(),
                                },
                                &mut root,
                                &mut quote_stack,
                            );
                        } else {
                            push_block(MdBlock::Paragraph(inline.take()), &mut root, &mut quote_stack);
                        }
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, code)) = in_code_block.take() {
                        push_block(
                            MdBlock::CodeBlock {
                                lang: SharedString::from(lang),
                                code: SharedString::from(code.trim_end_matches('\n').to_string()),
                            },
                            &mut root,
                            &mut quote_stack,
                        );
                    }
                }
                TagEnd::Item => {
                    if !inline.is_empty() {
                        let depth = list_stack.len().saturating_sub(1);
                        push_block(
                            MdBlock::ListItem {
                                ordered_index: item_index.take(),
                                depth,
                                content: inline.take(),
                            },
                            &mut root,
                            &mut quote_stack,
                        );
                    }
                    in_item = false;
                    item_index = None;
                }
                TagEnd::List(_) => {
                    list_stack.pop();
                }
                TagEnd::BlockQuote(_) => {
                    if let Some(children) = quote_stack.pop()
                        && !children.is_empty()
                    {
                        push_block(MdBlock::BlockQuote(children), &mut root, &mut quote_stack);
                    }
                }
                TagEnd::TableCell => linha.push(inline.take()),
                TagEnd::TableHead => {
                    if let Some((_, header, _)) = tabela.as_mut() {
                        *header = std::mem::take(&mut linha);
                    }
                }
                TagEnd::TableRow => {
                    if let Some((_, _, rows)) = tabela.as_mut() {
                        rows.push(std::mem::take(&mut linha));
                    }
                }
                TagEnd::Table => {
                    if let Some((aligns, header, rows)) = tabela.take() {
                        push_block(MdBlock::Table { aligns, header, rows }, &mut root, &mut quote_stack);
                    }
                }
                TagEnd::Strong => style.bold = false,
                TagEnd::Emphasis => style.italic = false,
                TagEnd::Strikethrough => style.strike = false,
                TagEnd::Link => style.link = false,
                _ => {}
            },
            Event::Text(t) => {
                if let Some((_, ref mut buf)) = in_code_block {
                    buf.push_str(&t);
                } else {
                    inline.push(&t, &style);
                }
            }
            Event::Code(c) => {
                let mut code_style = style.clone();
                code_style.code = true;
                inline.push(&c, &code_style);
            }
            Event::SoftBreak => {
                if in_code_block.is_none() {
                    inline.push(" ", &style);
                }
            }
            Event::HardBreak => {
                if in_code_block.is_none() {
                    inline.push("\n", &style);
                }
            }
            Event::Rule => push_block(MdBlock::Rule, &mut root, &mut quote_stack),
            Event::TaskListMarker(checked) => {
                let mark = if checked { "[x] " } else { "[ ] " };
                inline.push(mark, &style);
            }
            _ => {}
        }
    }

    if !inline.is_empty() {
        push_block(MdBlock::Paragraph(inline.take()), &mut root, &mut quote_stack);
    }
    if let Some((lang, code)) = in_code_block.take() {
        push_block(
            MdBlock::CodeBlock {
                lang: SharedString::from(lang),
                code: SharedString::from(code),
            },
            &mut root,
            &mut quote_stack,
        );
    }
    root
}

fn to_highlights(data: &StyledTextData, p: Palette) -> Vec<(Range<usize>, HighlightStyle)> {
    data.spans
        .iter()
        .map(|(range, st)| {
            let mut hs = HighlightStyle::default();
            if st.bold {
                hs.font_weight = Some(FontWeight::SEMIBOLD);
                hs.color = Some(p.text_bold_accent);
            }
            if st.italic {
                hs.font_style = Some(FontStyle::Italic);
                if !st.bold {
                    hs.color = Some(p.text_muted);
                }
            }
            if st.code {
                hs.background_color = Some(p.bg_surface_elevated);
                if !st.bold {
                    hs.color = Some(p.text_primary);
                }
            }
            if st.link && !st.bold {
                hs.color = Some(p.text_bold_accent);
            }
            (range.clone(), hs)
        })
        .collect()
}

fn sel_styled(
    id: String,
    data: &StyledTextData,
    p: Palette,
    sel: &Rc<RefCell<TextSelection>>,
) -> SelectableText {
    SelectableText::new(id, data.text.clone(), to_highlights(data, p), Rc::clone(sel), p.bg_selection)
}

fn render_block(
    id_prefix: &str,
    block: &MdBlock,
    p: Palette,
    max_width: f32,
    sel: &Rc<RefCell<TextSelection>>,
) -> gpui::Div {
    match block {
        MdBlock::Heading { level, content } => {
            let d = div()
                .w_full()
                .pt_1()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(sel_styled(format!("{id_prefix}-h"), content, p, sel));
            match level {
                1 => d.text_base(),
                2 => d.text_sm(),
                _ => d.text_sm(),
            }
        }
        MdBlock::Paragraph(content) => div()
            .w_full()
            .text_sm()
            .text_color(p.text_primary)
            .child(sel_styled(format!("{id_prefix}-p"), content, p, sel)),
        MdBlock::CodeBlock { lang, code } => {
            let mut box_div = div()
                .w_full()
                .rounded(px(7.))
                .bg(p.bg_code_block)
                .border_1()
                .border_color(p.border_subtle)
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .gap_1();
            if !lang.is_empty() {
                box_div = box_div.child(div().text_xs().text_color(p.text_subtle).child(lang.clone()));
            }
            box_div.child(
                div().text_xs().text_color(p.text_muted).child(SelectableText::new(
                    format!("{id_prefix}-code"),
                    code.clone(),
                    vec![],
                    Rc::clone(sel),
                    p.bg_selection,
                )),
            )
        }
        MdBlock::ListItem {
            ordered_index,
            depth,
            content,
        } => {
            let bullet = match ordered_index {
                Some(n) => format!("{n}."),
                None => "•".to_string(),
            };
            div()
                .w_full()
                .pl(px((*depth as f32) * 14.))
                .flex()
                .items_start()
                .gap_2()
                .text_sm()
                .child(div().flex_none().text_color(p.text_subtle).child(bullet))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(p.text_primary)
                        .child(sel_styled(format!("{id_prefix}-li"), content, p, sel)),
                )
        }
        MdBlock::BlockQuote(children) => {
            let mut q = div()
                .w_full()
                .pl_3()
                .border_l_2()
                .border_color(p.border_hover)
                .flex()
                .flex_col()
                .gap_1();
            for (ci, c) in children.iter().enumerate() {
                q = q.child(render_block(&format!("{id_prefix}-q{ci}"), c, p, max_width, sel));
            }
            q
        }
        MdBlock::Table { aligns, header, rows } => render_tabela(id_prefix, aligns, header, rows, p, max_width, sel),
        MdBlock::Rule => div().w_full().h(px(1.)).my_1().bg(p.border_subtle),
    }
}

/// Largura mínima/máxima de uma coluna de tabela e padding horizontal da célula (`ui/design.md` P15).
const COL_MIN: f32 = 72.;
const COL_MAX: f32 = 320.;
const CEL_PAD_X: f32 = 10.;
/// Largura média estimada de um caractere a 12,5 px (o gpui não tem layout de tabela).
const CHAR_W: f32 = 7.;

/// Largura de cada coluna pelo conteúdo (maior célula da coluna), entre `COL_MIN` e `COL_MAX`.
pub fn larguras_colunas(header: &[StyledTextData], rows: &[Vec<StyledTextData>]) -> Vec<f32> {
    let n = rows.iter().map(Vec::len).chain([header.len()]).max().unwrap_or(0);
    (0..n)
        .map(|c| {
            let maior = std::iter::once(header)
                .chain(rows.iter().map(Vec::as_slice))
                .filter_map(|l| l.get(c))
                .map(|d| d.text.lines().map(|l| l.chars().count()).max().unwrap_or(0))
                .max()
                .unwrap_or(0);
            (maior as f32 * CHAR_W + 2. * CEL_PAD_X).clamp(COL_MIN, COL_MAX)
        })
        .collect()
}

/// Largura da tabela: soma das colunas (bordas internas de 1 px entram no padding da célula).
pub fn largura_total(larguras: &[f32]) -> f32 {
    larguras.iter().sum()
}

/// Decisão responsiva de P15: vira cards verticais quando a largura natural ultrapassa a largura disponível.
pub fn tabela_usa_cards_verticais(larguras: &[f32], max_width: f32) -> bool {
    !larguras.is_empty() && largura_total(larguras) > max_width
}

fn render_tabela_vertical(
    id_prefix: &str,
    header: &[StyledTextData],
    rows: &[Vec<StyledTextData>],
    ncols: usize,
    p: Palette,
    sel: &Rc<RefCell<TextSelection>>,
) -> gpui::Div {
    let mut box_div = div()
        .w_full()
        .min_w_0()
        .rounded(px(8.))
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.bg_surface)
        .flex()
        .flex_col();
    for (i, r) in rows.iter().enumerate() {
        let mut card = div().w_full().min_w_0().px(px(12.)).py(px(10.)).flex().flex_col().gap(px(6.));
        if i + 1 < rows.len() {
            card = card.border_b_1().border_color(p.border_subtle);
        }
        // 1ª coluna em destaque como título do registro.
        let titulo = match r.first() {
            Some(d) if !d.text.is_empty() => div()
                .w_full()
                .min_w_0()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(sel_styled(format!("{id_prefix}-tv{i}-0"), d, p, sel)),
            _ => div().w_full().min_w_0().text_size(px(13.)).text_color(p.text_subtle).child("—"),
        };
        card = card.child(titulo);
        for c in 1..ncols {
            let mut field = div().w_full().min_w_0().flex().flex_col().gap(px(2.));
            if let Some(h) = header.get(c)
                && !h.text.is_empty()
            {
                field = field.child(div().w_full().min_w_0().text_size(px(11.5)).text_color(p.text_muted).child(h.text.clone()));
            }
            let val = match r.get(c) {
                Some(d) if !d.text.is_empty() => div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(12.5))
                    .text_color(p.text_primary)
                    .child(sel_styled(format!("{id_prefix}-tv{i}-{c}"), d, p, sel)),
                _ => div().w_full().min_w_0().text_size(px(12.5)).text_color(p.text_subtle).child("—"),
            };
            card = card.child(field.child(val));
        }
        box_div = box_div.child(card);
    }
    box_div
}

fn render_tabela(
    id_prefix: &str,
    aligns: &[ColAlign],
    header: &[StyledTextData],
    rows: &[Vec<StyledTextData>],
    p: Palette,
    max_width: f32,
    sel: &Rc<RefCell<TextSelection>>,
) -> gpui::Div {
    let larguras = larguras_colunas(header, rows);
    if tabela_usa_cards_verticais(&larguras, max_width) && !rows.is_empty() {
        return render_tabela_vertical(id_prefix, header, rows, larguras.len(), p, sel);
    }
    let celula = |cell_id: String, d: Option<&StyledTextData>, c: usize, cabecalho: bool, ultima_linha: bool| {
        let mut el = div()
            .w(px(larguras[c]))
            .flex_none()
            .px(px(CEL_PAD_X))
            .py(px(6.))
            .text_size(px(12.5))
            .text_color(p.text_primary)
            .border_color(p.border_subtle);
        el = match aligns.get(c).copied().unwrap_or(ColAlign::Left) {
            ColAlign::Left => el,
            ColAlign::Center => el.text_center(),
            ColAlign::Right => el.text_right(),
        };
        if c > 0 {
            el = el.border_l_1();
        }
        if !ultima_linha {
            el = el.border_b_1();
        }
        if cabecalho {
            el = el.font_weight(FontWeight::SEMIBOLD).bg(p.bg_surface_elevated).whitespace_nowrap();
        }
        match d {
            Some(d) if !d.text.is_empty() => el.child(sel_styled(cell_id, d, p, sel)),
            _ => el,
        }
    };
    let linha = |row_tag: &str, cells: &[StyledTextData], cabecalho: bool, ultima: bool| {
        let mut l = div().flex().flex_none();
        for c in 0..larguras.len() {
            l = l.child(celula(format!("{id_prefix}-{row_tag}-{c}"), cells.get(c), c, cabecalho, ultima));
        }
        l
    };
    // Largura explícita: o gpui calcula a área rolável pelos filhos diretos da caixa; sem isso o corpo
    // encolhe junto com a caixa e só as células transbordam (nada para rolar).
    let mut corpo = div()
        .w(px(largura_total(&larguras)))
        .flex()
        .flex_col()
        .flex_none()
        .child(linha("th", header, true, rows.is_empty()));
    for (i, r) in rows.iter().enumerate() {
        corpo = corpo.child(linha(&format!("td{i}"), r, false, i + 1 == rows.len()));
    }
    // O id vem do conteúdo: o gpui guarda o estado de rolagem por id.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(&(header.iter().map(|d| d.text.as_ref()).collect::<Vec<_>>(), rows.len()), &mut h);
    let id = ("md-tabela", std::hash::Hasher::finish(&h) as usize);
    // Linha flex: a caixa fica com a largura do conteúdo (não estica) e encolhe até a coluna do chat.
    div().w_full().flex().child(
        div()
            .id(id)
            .min_w_0()
            .max_w_full()
            .overflow_x_scroll()
            .scrollbar_width(px(5.))
            .pb(px(5.))
            .rounded(px(8.))
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.bg_surface)
            .child(corpo),
    )
}

#[allow(dead_code)]
pub fn render_markdown(text: &str, p: Palette, max_width: f32) -> gpui::Div {
    render_markdown_selectable("md", text, p, max_width, Rc::new(RefCell::new(TextSelection::default())))
}

pub fn render_markdown_selectable(
    id_prefix: &str,
    text: &str,
    p: Palette,
    max_width: f32,
    sel: Rc<RefCell<TextSelection>>,
) -> gpui::Div {
    let blocks = parse_cached(text);
    if blocks.is_empty() {
        return div().text_sm().text_color(p.text_primary).child(SelectableText::new(
            format!("{id_prefix}-raw"),
            text.to_string(),
            vec![],
            sel,
            p.bg_selection,
        ));
    }
    let mut col = div().w_full().flex().flex_col().gap_2();
    for (bi, b) in blocks.iter().enumerate() {
        col = col.child(render_block(&format!("{id_prefix}-b{bi}"), b, p, max_width, &sel));
    }
    col
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remove_asteriscos_e_marca_negrito_e_italico() {
        let blocks = parse_blocks("Texto **em negrito** e *italico*.");
        assert_eq!(blocks.len(), 1);
        let MdBlock::Paragraph(data) = &blocks[0] else {
            panic!("esperava paragrafo");
        };
        assert_eq!(data.text, "Texto em negrito e italico.");
        assert!(!data.text.contains('*'));
        assert_eq!(data.spans.len(), 2);
        assert_eq!(&data.text[data.spans[0].0.clone()], "em negrito");
        assert!(data.spans[0].1.bold);
        assert_eq!(&data.text[data.spans[1].0.clone()], "italico");
        assert!(data.spans[1].1.italic);
    }

    #[test]
    fn interpreta_listas_titulos_e_bloco_de_codigo() {
        let md = "# Titulo\n\n- **item 1**\n- item 2\n\n```rust\nfn main() {}\n```";
        let blocks = parse_blocks(md);
        assert!(matches!(blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(matches!(blocks[1], MdBlock::ListItem { ordered_index: None, .. }));
        assert!(matches!(blocks[2], MdBlock::ListItem { ordered_index: None, .. }));
        assert!(matches!(&blocks[3], MdBlock::CodeBlock { lang, code } if lang == "rust" && code == "fn main() {}"));
    }

    const EXEMPLOS: [&str; 4] = [
        "Texto **em negrito** e *italico*.",
        "# Titulo\n\n- **item 1**\n- item 2\n\n```rust\nfn main() {}\n```",
        "> citacao\n>\n> - item\n\n---\n\n1. primeiro\n2. segundo",
        "",
    ];

    #[test]
    fn cache_devolve_o_mesmo_resultado_que_parse_blocks() {
        reset_cache();
        for md in EXEMPLOS {
            assert_eq!(*parse_cached(md), parse_blocks(md), "texto: {md:?}");
        }
    }

    #[test]
    fn cache_hit_nao_reparseia() {
        reset_cache();
        let md = "Texto **cacheado**";
        let primeira = parse_cached(md);
        let segunda = parse_cached(md);
        assert_eq!(parse_count(), 1, "a segunda chamada deve vir do cache");
        assert!(Rc::ptr_eq(&primeira, &segunda));
    }

    #[test]
    fn texto_diferente_gera_resultado_diferente() {
        reset_cache();
        let a = parse_cached("primeiro texto");
        let b = parse_cached("segundo texto");
        assert_eq!(parse_count(), 2);
        assert_ne!(*a, *b);
        assert_eq!(*b, parse_blocks("segundo texto"));
    }

    #[test]
    fn cache_respeita_o_limite_de_entradas() {
        reset_cache();
        for i in 0..=PARSE_CACHE_MAX {
            parse_cached(&format!("mensagem {i}"));
        }
        assert!(cache_len() <= PARSE_CACHE_MAX, "cache com {} entradas", cache_len());
        assert_eq!(*parse_cached("mensagem 0"), parse_blocks("mensagem 0"));
    }

    fn cel(blocks: &[MdBlock]) -> (&Vec<ColAlign>, &Vec<StyledTextData>, &Vec<Vec<StyledTextData>>) {
        match &blocks[0] {
            MdBlock::Table { aligns, header, rows } => (aligns, header, rows),
            outro => panic!("esperava tabela, veio {outro:?}"),
        }
    }

    #[test]
    fn tabela_gfm_vira_bloco_com_cabecalho_linhas_e_alinhamento() {
        let md = "| Nome | Qtd | Obs |
|:--|--:|:-:|
| **a** | 1 | `x` |
| b | 22 | |
";
        let blocks = parse_blocks(md);
        assert_eq!(blocks.len(), 1);
        let (aligns, header, rows) = cel(&blocks);
        assert_eq!(aligns, &vec![ColAlign::Left, ColAlign::Right, ColAlign::Center]);
        let nomes: Vec<&str> = header.iter().map(|d| d.text.as_ref()).collect();
        assert_eq!(nomes, ["Nome", "Qtd", "Obs"]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0].text.as_ref(), "a");
        assert!(rows[0][0].spans[0].1.bold, "negrito dentro da célula");
        assert!(rows[0][2].spans[0].1.code, "código inline dentro da célula");
        assert_eq!(rows[1][2].text.as_ref(), "", "célula vazia fica vazia");
    }

    #[test]
    fn tabela_so_com_cabecalho_nao_tem_linhas_e_texto_ao_redor_continua() {
        let blocks = parse_blocks("Antes

| A | B |
|---|---|

Depois");
        assert_eq!(blocks.len(), 3);
        assert!(matches!(blocks[0], MdBlock::Paragraph(_)));
        let (_, header, rows) = cel(&blocks[1..]);
        assert_eq!(header.len(), 2);
        assert!(rows.is_empty());
        assert!(matches!(blocks[2], MdBlock::Paragraph(_)));
    }

    #[test]
    fn larguras_seguem_o_conteudo_entre_minimo_e_maximo() {
        let md = "| a | descricao media | x |
|---|---|---|
| b | y | "
            .to_string()
            + &"z".repeat(100)
            + " |
";
        let blocks = parse_blocks(&md);
        let (_, header, rows) = cel(&blocks);
        let w = larguras_colunas(header, rows);
        assert_eq!(w.len(), 3);
        assert_eq!(w[0], COL_MIN, "coluna curta usa o mínimo");
        assert!(w[1] > COL_MIN && w[1] < COL_MAX, "coluna média pelo conteúdo: {}", w[1]);
        assert_eq!(w[2], COL_MAX, "coluna longa usa o máximo");
    }

    #[test]
    fn render_tabela_nao_entra_em_panico_com_linha_curta() {
        let blocks = parse_blocks("| A | B | C |
|---|---|---|
| 1 |
");
        let _ = render_markdown("| A | B | C |
|---|---|---|
| 1 |
", crate::tokens::Palette::dark(), 680.);
        assert!(matches!(blocks[0], MdBlock::Table { .. }));
    }

    #[test]
    fn largura_total_soma_as_colunas_para_haver_area_rolavel() {
        let blocks = parse_blocks(&format!("| a | b | c |
|---|---|---|
| {} | {} | {} |
", "x".repeat(60), "y".repeat(60), "z".repeat(60)));
        let (_, header, rows) = cel(&blocks);
        let w = larguras_colunas(header, rows);
        assert_eq!(largura_total(&w), w[0] + w[1] + w[2]);
        assert!(largura_total(&w) > 680., "tabela larga passa da coluna do chat: {}", largura_total(&w));
        assert!(tabela_usa_cards_verticais(&w, 680.));
        assert!(!tabela_usa_cards_verticais(&[100., 120.], 680.));
        assert!(tabela_usa_cards_verticais(&[100., 220.], 300.));
        let _ = render_markdown(
            "| Nome | Caminho |\n|---|---|\n| Alfa | C:\\Users\\exemplo\\Documents\\alfa\\dados.xlsx |\n",
            crate::tokens::Palette::dark(),
            260.,
        );
    }
}
