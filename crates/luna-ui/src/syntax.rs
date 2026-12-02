//! Syntax highlighting leve por tokens e badges de extensao estilo IDE.

use crate::tokens::ThemeMode;
use gpui::{rgb, rgba, HighlightStyle, Hsla, StyledText};
use std::ops::Range;

const KEYWORDS: &[&str] = &[
    "fn", "pub", "let", "mut", "const", "static", "struct", "enum", "impl", "trait", "type", "where",
    "use", "mod", "crate", "self", "Self", "super", "if", "else", "match", "for", "while", "loop",
    "in", "break", "continue", "return", "async", "await", "move", "ref", "as", "true", "false",
    "Some", "None", "Ok", "Err", "function", "import", "export", "from", "default", "class", "def",
    "elif", "pass", "with", "try", "except", "finally", "var", "interface", "extends",
];

#[derive(Clone, Copy)]
pub struct SyntaxPalette {
    pub keyword: Hsla,
    pub string: Hsla,
    pub comment: Hsla,
    pub number: Hsla,
    pub type_name: Hsla,
}

impl SyntaxPalette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                keyword: rgb(0xC084FC).into(),
                string: rgb(0x86EFAC).into(),
                comment: rgb(0x64748B).into(),
                number: rgb(0xFDA4AF).into(),
                type_name: rgb(0x7DD3FC).into(),
            },
            ThemeMode::Light => Self {
                keyword: rgb(0x7E22CE).into(),
                string: rgb(0x15803D).into(),
                comment: rgb(0x64748B).into(),
                number: rgb(0xBE123C).into(),
                type_name: rgb(0x0369A1).into(),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Keyword,
    String,
    Comment,
    Number,
    Type,
}

pub fn tokenize_line(line: &str, ext: &str) -> Vec<(Range<usize>, TokenKind)> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let hash_comment = matches!(ext, "py" | "toml" | "sh" | "yaml" | "yml" | "ps1");

    while i < len {
        let b = bytes[i];

        // Comentario // ou #
        if (b == b'/' && i + 1 < len && bytes[i + 1] == b'/') || (hash_comment && b == b'#') {
            out.push((i..len, TokenKind::Comment));
            break;
        }

        // Strings "..." ou '...'
        if b == b'"' || b == b'\'' {
            let quote = b;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push((start..i, TokenKind::String));
            continue;
        }

        // Numeros
        if b.is_ascii_digit() && (i == 0 || !is_ident_char(bytes[i - 1])) {
            let start = i;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.') {
                i += 1;
            }
            out.push((start..i, TokenKind::Number));
            continue;
        }

        // Identificadores e keywords
        if is_ident_start(b) {
            let start = i;
            while i < len && is_ident_char(bytes[i]) {
                i += 1;
            }
            let word = &line[start..i];
            if KEYWORDS.contains(&word) {
                out.push((start..i, TokenKind::Keyword));
            } else if word.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                out.push((start..i, TokenKind::Type));
            }
            continue;
        }

        // Avanca ate o proximo char UTF-8 valido
        let ch_len = line[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        i += ch_len;
    }

    out
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub fn highlight_line(line: &str, ext: &str, mode: ThemeMode) -> StyledText {
    let sp = SyntaxPalette::for_mode(mode);
    let display = if line.is_empty() { " " } else { line };
    let tokens = tokenize_line(display, ext);
    let highlights = tokens.into_iter().map(|(range, kind)| {
        let color = match kind {
            TokenKind::Keyword => sp.keyword,
            TokenKind::String => sp.string,
            TokenKind::Comment => sp.comment,
            TokenKind::Number => sp.number,
            TokenKind::Type => sp.type_name,
        };
        (
            range,
            HighlightStyle {
                color: Some(color),
                ..Default::default()
            },
        )
    });
    StyledText::new(display.to_string()).with_highlights(highlights)
}

/// Badge compacto colorido por extensao para a arvore de arquivos.
pub fn file_badge(name: &str) -> (&'static str, Hsla, Hsla) {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "rs" => ("RS", rgb(0xFB923C).into(), rgba(0xFB923C22).into()),
        "ts" | "tsx" => ("TS", rgb(0x38BDF8).into(), rgba(0x38BDF822).into()),
        "js" | "jsx" => ("JS", rgb(0xFACC15).into(), rgba(0xFACC1522).into()),
        "json" => ("{}", rgb(0xFDE047).into(), rgba(0xFDE04722).into()),
        "toml" | "yaml" | "yml" => ("CFG", rgb(0xF59E0B).into(), rgba(0xF59E0B22).into()),
        "md" => ("MD", rgb(0xA78BFA).into(), rgba(0xA78BFA22).into()),
        "py" => ("PY", rgb(0x4ADE80).into(), rgba(0x4ADE8022).into()),
        "css" | "scss" => ("CSS", rgb(0x60A5FA).into(), rgba(0x60A5FA22).into()),
        "html" => ("HTM", rgb(0xF87171).into(), rgba(0xF8717122).into()),
        _ => ("·", rgb(0x848E9F).into(), rgba(0x848E9F18).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokeniza_keywords_tipos_strings_numeros_e_comentarios() {
        let line = "let x: String = \"ok\"; // 42";
        let tokens = tokenize_line(line, "rs");
        assert!(tokens.iter().any(|(r, k)| *k == TokenKind::Keyword && &line[r.clone()] == "let"));
        assert!(tokens.iter().any(|(r, k)| *k == TokenKind::Type && &line[r.clone()] == "String"));
        assert!(tokens.iter().any(|(r, k)| *k == TokenKind::String && &line[r.clone()] == "\"ok\""));
        assert!(tokens.iter().any(|(r, k)| *k == TokenKind::Comment && &line[r.clone()] == "// 42"));
    }
}
