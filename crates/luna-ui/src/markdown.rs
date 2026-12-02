//! Renderizador Markdown para mensagens do chat (`specs/ui/design.md`).
//! Separa o parsing (`parse_blocks`, testavel sem GPUI) da renderizacao GPUI.

use crate::tokens::Palette;
use gpui::{div, prelude::*, px, FontStyle, FontWeight, HighlightStyle, SharedString, StyledText};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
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
    Rule,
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
    let opts = Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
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

fn to_styled_text(data: &StyledTextData, p: Palette) -> StyledText {
    let highlights = data.spans.iter().map(|(range, st)| {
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
    });
    StyledText::new(data.text.clone()).with_highlights(highlights)
}

fn render_block(block: &MdBlock, p: Palette) -> gpui::Div {
    match block {
        MdBlock::Heading { level, content } => {
            let d = div()
                .w_full()
                .pt_1()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_primary)
                .child(to_styled_text(content, p));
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
            .child(to_styled_text(content, p)),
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
            box_div.child(div().text_xs().text_color(p.text_muted).child(code.clone()))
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
                .child(div().flex_1().min_w_0().text_color(p.text_primary).child(to_styled_text(content, p)))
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
            for c in children {
                q = q.child(render_block(c, p));
            }
            q
        }
        MdBlock::Rule => div().w_full().h(px(1.)).my_1().bg(p.border_subtle),
    }
}

pub fn render_markdown(text: &str, p: Palette) -> gpui::Div {
    let blocks = parse_cached(text);
    if blocks.is_empty() {
        return div().text_sm().text_color(p.text_primary).child(text.to_string());
    }
    let mut col = div().w_full().flex().flex_col().gap_2();
    for b in blocks.iter() {
        col = col.child(render_block(b, p));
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
}
