//! Layout visual do campo de texto sobre `WrappedLine` do GPUI: linhas visuais, posicao do
//! indice (cursor/selecao) e hit-test. Nao guarda estado de edicao (fica em `text_input.rs`).
//! A logica de linhas (inicio, fim, navegacao) e pura e fica em `text_layout.rs`.

use crate::text_layout::{LINE_HEIGHT, clamp_to_row, row_of};
use gpui::{
    Pixels, Point, SharedString, TextAlign, TextRun, Window, WrapBoundary, WrappedLine, point, px,
};

/// Uma linha logica (entre `\n`), shapeada e possivelmente quebrada em linhas visuais.
pub struct Block {
    /// Offset (bytes) do inicio desta linha logica no texto.
    pub start: usize,
    pub line: WrappedLine,
    /// Indice da primeira linha visual desta linha logica.
    pub row0: usize,
}

/// Texto shapeado e quebrado, pronto para pintar e para hit-test.
pub struct Layout {
    /// Texto do campo (conteudo real, sem placeholder). Usado para validar o layout.
    pub text: SharedString,
    pub blocks: Vec<Block>,
    /// Offset de inicio de cada linha visual, em ordem crescente. Sempre comeca em 0.
    pub row_starts: Vec<usize>,
    /// Bloco ao qual pertence cada linha visual.
    row_block: Vec<usize>,
}

impl Layout {
    /// Shapeia `display` (conteudo ou placeholder) com quebra em `wrap` pixels, se houver.
    pub fn shape(
        window: &mut Window,
        text: SharedString,
        display: SharedString,
        runs: &[TextRun],
        font_size: Pixels,
        wrap: Option<Pixels>,
    ) -> Self {
        let lines = window
            .text_system()
            .shape_text(display, font_size, runs, wrap, None)
            .unwrap_or_default();

        let mut blocks = Vec::with_capacity(lines.len());
        let mut row_starts = Vec::new();
        let mut row_block = Vec::new();
        let mut start = 0;
        for (bi, line) in lines.into_iter().enumerate() {
            let row0 = row_starts.len();
            row_starts.push(start);
            row_block.push(bi);
            for wb in line.wrap_boundaries.iter() {
                row_starts.push(start + boundary_index(&line, *wb));
                row_block.push(bi);
            }
            let next_start = start + line.text.len() + 1;
            blocks.push(Block { start, line, row0 });
            start = next_start;
        }
        if row_starts.is_empty() {
            row_starts.push(0);
        }
        Self {
            text,
            blocks,
            row_starts,
            row_block,
        }
    }

    /// Numero de linhas visuais.
    pub fn rows(&self) -> usize {
        self.row_starts.len()
    }

    /// Posicao (x, y) do indice no conteudo, sem rolagem. `y` e o topo da linha visual.
    pub fn point_for_index(&self, index: usize) -> Point<Pixels> {
        let row = row_of(&self.row_starts, index);
        let y = px(row as f32 * LINE_HEIGHT);
        let Some(block) = self.row_block.get(row).and_then(|&bi| self.blocks.get(bi)) else {
            return point(px(0.), y);
        };
        let local = index - block.start;
        let row_local = self.row_starts[row] - block.start;
        let unwrapped = &block.line.unwrapped_layout;
        let x = unwrapped.x_for_index(local) - unwrapped.x_for_index(row_local);
        point(x, y)
    }

    /// Indice mais proximo de `p` (coordenadas do conteudo, sem rolagem). Fica dentro da linha.
    pub fn index_for_point(&self, p: Point<Pixels>) -> usize {
        let last = self.rows().saturating_sub(1);
        let row = ((f32::from(p.y) / LINE_HEIGHT).floor().max(0.0) as usize).min(last);
        let Some(block) = self.row_block.get(row).and_then(|&bi| self.blocks.get(bi)) else {
            return 0;
        };
        let local_y = px((row - block.row0) as f32 * LINE_HEIGHT + LINE_HEIGHT / 2.0);
        let idx = block
            .line
            .closest_index_for_position(point(p.x, local_y), px(LINE_HEIGHT))
            .unwrap_or_else(|e| e);
        clamp_to_row(&self.row_starts, &self.text, row, block.start + idx)
    }

    /// Pinta todas as linhas logicas; `origin` ja inclui a rolagem.
    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window, cx: &mut gpui::App) {
        for block in &self.blocks {
            let y = origin.y + px(block.row0 as f32 * LINE_HEIGHT);
            let _ = block.line.paint(
                point(origin.x, y),
                px(LINE_HEIGHT),
                TextAlign::default(),
                None,
                window,
                cx,
            );
        }
    }
}

/// Offset (no texto da linha logica) em que a quebra automatica comeca.
fn boundary_index(line: &WrappedLine, wb: WrapBoundary) -> usize {
    line.unwrapped_layout.runs[wb.run_ix].glyphs[wb.glyph_ix].index
}
