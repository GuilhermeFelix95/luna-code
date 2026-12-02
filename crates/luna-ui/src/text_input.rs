//! Campo de texto do spike. Derivado de `examples/input.rs` do crate `gpui` 0.2.2
//! (Zed Industries, Apache-2.0). Mudancas: visibilidade publica, evento de envio (Enter),
//! atalhos com Ctrl no lugar de Cmd (o exemplo original e voltado ao macOS), e modo
//! multilinha opt-in (`new_multiline`, P8) com quebra automatica e rolagem interna.
//! Se isto virar produto, manter o aviso de licenca e a atribuicao.

use crate::text_layout::{
    self, EnterAction, LINE_HEIGHT, clamp_scroll, enter_action, follow_cursor, paste_text,
    row_end, row_of, scroll_x_for_cursor, vertical_target,
};
use crate::text_lines::Layout;
use crate::tokens;
use std::ops::Range;

use gpui::{
    App, AvailableSpace, Bounds, ClipboardItem, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, ScrollWheelEvent, SharedString, Style, TextRun,
    TextStyle, UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px,
    relative, rgb, rgba, size,
};
use unicode_segmentation::*;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Submit,
        InsertNewline,
        SubmitShortcut,
        Tab,
    ]
);

/// Enviado quando o usuario aperta Enter; carrega o texto digitado.
/// No campo multilinha o texto NAO e limpado: quem recebe decide e chama `set_text("")`.
pub struct SubmitEvent(pub String);

/// Enviado quando o campo passa de vazio para com texto, ou o inverso (quem observa consulta `is_blank`).
/// So dispara nas transicoes, para que quem observa nao re-renderize a cada tecla.
pub struct BlankChanged;

/// Enviado a cada edição do texto (inserir, apagar, colar, recortar, `set_text`).
pub struct TextChanged;

/// Tecla de navegação que o dono do campo pediu para tratar (menu «/» aberto; P9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    /// Enter ou Tab: escolhe o item ativo.
    Confirm,
}

pub struct NavEvent(pub NavKey);

impl EventEmitter<SubmitEvent> for TextInput {}
impl EventEmitter<BlankChanged> for TextInput {}
impl EventEmitter<TextChanged> for TextInput {}
impl EventEmitter<NavEvent> for TextInput {}

/// Registra os atalhos do campo (Windows e Linux usam Ctrl).
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("up", Up, Some("TextInput")),
        KeyBinding::new("down", Down, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("shift-up", SelectUp, Some("TextInput")),
        KeyBinding::new("shift-down", SelectDown, Some("TextInput")),
        KeyBinding::new("ctrl-a", SelectAll, Some("TextInput")),
        KeyBinding::new("ctrl-v", Paste, Some("TextInput")),
        KeyBinding::new("ctrl-c", Copy, Some("TextInput")),
        KeyBinding::new("ctrl-x", Cut, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
        KeyBinding::new("enter", Submit, Some("TextInput")),
        KeyBinding::new("shift-enter", InsertNewline, Some("TextInput")),
        KeyBinding::new("ctrl-enter", SubmitShortcut, Some("TextInput")),
        KeyBinding::new("tab", Tab, Some("TextInput")),
    ]);
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// Ultimo layout pintado. So e usado se o texto ainda for o mesmo (`current_layout`).
    layout: Option<Layout>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
    text_color: u32,
    /// `Some(n)`: multilinha de ate `n` linhas visiveis (P8). `None`: uma linha.
    max_lines: Option<usize>,
    /// Campo de commit: Enter quebra linha e Ctrl+Enter envia (`SubmitEvent`). Ver `new_multiline_enter_newline`.
    enter_newline: bool,
    /// Rolagem vertical do conteudo, em px (so passa de zero no multilinha).
    scroll: f32,
    /// Rolagem horizontal do conteudo, em px (so passa de zero no campo de uma linha).
    scroll_x: f32,
    /// Pede que o proximo layout leve o cursor para dentro da janela visivel.
    follow_cursor: bool,
    /// Menu «/» aberto (P9), ligado pelo dono: Up, Down, Enter e Tab viram `NavEvent` em vez de agir.
    menu_aberto: bool,
    /// Card de comando (P10), ligado pelo dono: Enter envia mesmo sem texto.
    envia_vazio: bool,
}

impl TextInput {
    /// Campo de uma linha.
    pub fn new(cx: &mut Context<Self>, placeholder: &str) -> Self {
        Self::build(cx, placeholder, None)
    }

    /// Campo multilinha: quebra automatica, cresce ate `max_lines` linhas e depois rola.
    pub fn new_multiline(cx: &mut Context<Self>, placeholder: &str, max_lines: usize) -> Self {
        Self::build(cx, placeholder, Some(max_lines))
    }

    /// Multilinha em que Enter quebra linha e Ctrl+Enter emite `SubmitEvent` (mensagem de commit, P11).
    pub fn new_multiline_enter_newline(cx: &mut Context<Self>, placeholder: &str, max_lines: usize) -> Self {
        let mut t = Self::build(cx, placeholder, Some(max_lines));
        t.enter_newline = true;
        t
    }

    fn build(cx: &mut Context<Self>, placeholder: &str, max_lines: Option<usize>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.to_string().into(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            layout: None,
            last_bounds: None,
            is_selecting: false,
            text_color: tokens::TEXT_PRIMARY,
            max_lines,
            scroll: 0.0,
            scroll_x: 0.0,
            follow_cursor: false,
            enter_newline: false,
            menu_aberto: false,
            envia_vazio: false,
        }
    }

    /// Liga ou desliga o modo do menu «/»: enquanto ligado, as teclas de navegação saem como `NavEvent`.
    pub fn set_menu_aberto(&mut self, aberto: bool) {
        self.menu_aberto = aberto;
    }

    /// Liga ou desliga o envio sem texto (card de comando, P10).
    pub fn set_envia_vazio(&mut self, on: bool) {
        self.envia_vazio = on;
    }

    pub fn set_text_color(&mut self, color: u32, cx: &mut Context<Self>) {
        if self.text_color != color {
            self.text_color = color;
            cx.notify();
        }
    }

    pub fn text(&self) -> String {
        self.content.to_string()
    }

    /// Verdadeiro se nao ha texto util (so espacos conta como vazio).
    pub fn is_blank(&self) -> bool {
        self.content.trim().is_empty()
    }

    pub fn set_text(&mut self, value: &str, cx: &mut Context<Self>) {
        let was_blank = self.is_blank();
        self.content = value.to_string().into();
        let len = self.content.len();
        self.selected_range = len..len;
        self.marked_range = None;
        self.follow_cursor = true;
        self.finish_edit(was_blank, cx);
    }

    /// Notifica a mudanca; emite `BlankChanged` so se o campo mudou de vazio para cheio ou vice-versa.
    fn finish_edit(&mut self, was_blank: bool, cx: &mut Context<Self>) {
        cx.emit(TextChanged);
        if self.is_blank() != was_blank {
            cx.emit(BlankChanged);
        }
        cx.notify();
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.enter_newline {
            self.insert_newline(&InsertNewline, window, cx);
            return;
        }
        let multiline = self.max_lines.is_some();
        let composing = self.marked_range.is_some();
        if self.menu_aberto && !composing {
            cx.emit(NavEvent(NavKey::Confirm));
            return;
        }
        if enter_action(false, composing, multiline) != EnterAction::Submit
            || (self.is_blank() && !self.envia_vazio)
        {
            return;
        }
        let was_blank = self.is_blank();
        let text = self.content.to_string();
        if !multiline {
            self.reset();
        }
        cx.emit(SubmitEvent(text));
        self.finish_edit(was_blank, cx);
    }

    fn submit_shortcut(&mut self, _: &SubmitShortcut, _: &mut Window, cx: &mut Context<Self>) {
        if !text_layout::atalho_envia(self.enter_newline, self.marked_range.is_some(), self.is_blank()) {
            return;
        }
        cx.emit(SubmitEvent(self.content.to_string()));
    }

    fn insert_newline(&mut self, _: &InsertNewline, window: &mut Window, cx: &mut Context<Self>) {
        let composing = self.marked_range.is_some();
        if enter_action(true, composing, self.max_lines.is_some()) == EnterAction::Newline {
            self.replace_text_in_range(None, "\n", window, cx);
        }
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu_aberto {
            cx.emit(NavEvent(NavKey::Up));
            return;
        }
        self.move_vertical(false, false, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu_aberto {
            cx.emit(NavEvent(NavKey::Down));
            return;
        }
        self.move_vertical(true, false, cx);
    }

    /// Tab escolhe o item do menu aberto; fora do menu, segue o caminho normal da tecla.
    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu_aberto {
            cx.emit(NavEvent(NavKey::Confirm));
        } else {
            cx.propagate();
        }
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(false, true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_vertical(true, true, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx)
    }

    /// Inicio da linha visual do cursor (no campo de uma linha, o inicio do texto).
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.row_edge(false);
        self.move_to(target, cx);
    }

    /// Fim da linha visual do cursor (no campo de uma linha, o fim do texto).
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        let target = self.row_edge(true);
        self.move_to(target, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    /// Rolagem com a roda: so no multilinha que passa da altura maxima.
    fn on_scroll_wheel(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.max_lines.is_none() {
            return;
        }
        let (Some(bounds), Some(layout)) = (self.last_bounds.as_ref(), self.current_layout())
        else {
            return;
        };
        let dy = f32::from(event.delta.pixel_delta(px(LINE_HEIGHT)).y);
        let content_h = layout.rows() as f32 * LINE_HEIGHT;
        let viewport_h = f32::from(bounds.size.height);
        if content_h <= viewport_h {
            return;
        }
        cx.stop_propagation();
        let next = clamp_scroll(self.scroll - dy, content_h, viewport_h);
        if next != self.scroll {
            self.scroll = next;
            self.follow_cursor = false;
            cx.notify();
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = paste_text(&text, self.max_lines.is_some());
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.follow_cursor = true;
        cx.notify()
    }

    /// Sobe ou desce uma linha visual mantendo a coluna (x) do cursor.
    fn move_vertical(&mut self, down: bool, select: bool, cx: &mut Context<Self>) {
        let target = {
            let Some(layout) = self.current_layout() else {
                return;
            };
            let cursor = self.cursor_offset();
            let row = row_of(&layout.row_starts, cursor);
            match vertical_target(layout.rows(), row, down) {
                Some(next_row) => {
                    let x = layout.point_for_index(cursor).x;
                    let y = px(next_row as f32 * LINE_HEIGHT + LINE_HEIGHT / 2.0);
                    layout.index_for_point(point(x, y))
                }
                None if down => self.content.len(),
                None => 0,
            }
        };
        if select {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    /// Layout do ultimo paint, somente se ainda corresponde ao texto atual.
    fn current_layout(&self) -> Option<&Layout> {
        self.layout.as_ref().filter(|l| l.text == self.content)
    }

    /// Inicio (`end == false`) ou fim (`true`) da linha visual do cursor.
    fn row_edge(&self, end: bool) -> usize {
        let Some(layout) = self.current_layout() else {
            return if end { self.content.len() } else { 0 };
        };
        let row = row_of(&layout.row_starts, self.cursor_offset());
        if end {
            row_end(&layout.row_starts, &self.content, row)
        } else {
            layout.row_starts[row]
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }

        let (Some(bounds), Some(layout)) = (self.last_bounds.as_ref(), self.current_layout())
        else {
            return 0;
        };
        if self.max_lines.is_none() {
            if position.y < bounds.top() {
                return 0;
            }
            if position.y > bounds.bottom() {
                return self.content.len();
            }
        }
        let local = point(
            position.x - bounds.left() + px(self.scroll_x),
            position.y - bounds.top() + px(self.scroll),
        );
        layout.index_for_point(local)
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.follow_cursor = true;
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn reset(&mut self) {
        self.content = "".into();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.layout = None;
        self.last_bounds = None;
        self.is_selecting = false;
        self.scroll = 0.0;
        self.scroll_x = 0.0;
        self.follow_cursor = false;
    }

    /// Texto a pintar e suas cores: o conteudo, ou o placeholder (em `text-subtle`) se vazio.
    fn display_and_runs(&self, style: &TextStyle) -> (SharedString, Vec<TextRun>) {
        let (display_text, text_color) = if self.content.is_empty() {
            (self.placeholder.clone(), rgb(tokens::TEXT_SUBTLE).into())
        } else {
            (self.content.clone(), style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = if let Some(marked_range) = self.marked_range.as_ref() {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };
        (display_text, runs)
    }

    /// Shapeia o texto atual com quebra em `wrap` (so se houver conteudo; o placeholder fica numa linha).
    fn shape(&self, window: &mut Window, wrap: Option<Pixels>) -> Layout {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let (display, runs) = self.display_and_runs(&style);
        let wrap = if self.content.is_empty() { None } else { wrap };
        Layout::shape(window, self.content.clone(), display, &runs, font_size, wrap)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_blank = self.is_blank();
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.marked_range.take();
        self.follow_cursor = true;
        self.finish_edit(was_blank, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_blank = self.is_blank();
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|r| crate::text_layout::utf16_range_to_bytes(new_text, r.start, r.end))
            .map(|new_range| new_range.start + range.start..new_range.end + range.start)
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.follow_cursor = true;
        self.finish_edit(was_blank, cx);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.current_layout()?;
        let range = self.range_from_utf16(&range_utf16);
        let start = layout.point_for_index(range.start);
        let end = layout.point_for_index(range.end);
        let top = bounds.top() + start.y - px(self.scroll);
        let left = bounds.left() + start.x - px(self.scroll_x);
        let width = if end.y == start.y { end.x - start.x } else { px(0.) };
        Some(Bounds::new(
            point(left, top),
            size(width, px(LINE_HEIGHT)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&position)?;
        let layout = self.current_layout()?;
        let utf8_index = layout.index_for_point(point(
            line_point.x + px(self.scroll_x),
            line_point.y + px(self.scroll),
        ));
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
    max_lines: Option<usize>,
}

struct PrepaintState {
    layout: Option<Layout>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    scroll: f32,
    scroll_x: f32,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let Some(max_lines) = self.max_lines else {
            style.size.height = window.line_height().into();
            return (window.request_layout(style, [], cx), ());
        };
        // Altura medida com a largura real: 1 a `max_lines` linhas visuais.
        let input = self.input.clone();
        let id = window.request_measured_layout(style, move |known, available, window, cx| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let rows = input.read(cx).shape(window, width).rows();
            size(
                width.unwrap_or(px(0.)),
                px(text_layout::field_height(rows, max_lines)),
            )
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let wrap = self.max_lines.map(|_| bounds.size.width);
        let layout = input.shape(window, wrap);

        let viewport_h = f32::from(bounds.size.height);
        let content_h = layout.rows() as f32 * LINE_HEIGHT;
        let scroll = if input.follow_cursor {
            let top = f32::from(layout.point_for_index(input.cursor_offset()).y);
            follow_cursor(input.scroll, top, top + LINE_HEIGHT, content_h, viewport_h)
        } else {
            clamp_scroll(input.scroll, content_h, viewport_h)
        };

        // Uma linha: rola na horizontal para o cursor caber. Multilinha quebra o texto, sem rolagem horizontal.
        let scroll_x = if self.max_lines.is_some() {
            0.0
        } else {
            let cursor_x = f32::from(layout.point_for_index(input.cursor_offset()).x);
            let content_w = f32::from(layout.point_for_index(input.content.len()).x);
            let viewport_w = f32::from(bounds.size.width);
            scroll_x_for_cursor(cursor_x, input.scroll_x, viewport_w, content_w)
        };

        let origin_x = bounds.left() - px(scroll_x);
        let origin_y = bounds.top() - px(scroll);
        let selection = input.selected_range.clone();
        let mut selections = Vec::new();
        if selection.is_empty() {
            let p = layout.point_for_index(input.cursor_offset());
            let cursor = fill(
                Bounds::new(
                    point(origin_x + p.x, origin_y + p.y),
                    size(px(text_layout::CARET_WIDTH), px(LINE_HEIGHT)),
                ),
                rgb(tokens::TEXT_PRIMARY),
            );
            return PrepaintState {
                layout: Some(layout),
                cursor: Some(cursor),
                selections,
                scroll,
                scroll_x,
            };
        }

        // Selecao: um retangulo por linha visual coberta pelo intervalo.
        for row in 0..layout.rows() {
            let row_start = layout.row_starts[row];
            let row_stop = row_end(&layout.row_starts, &input.content, row);
            let a = selection.start.max(row_start);
            let b = selection.end.min(row_stop);
            if a < b {
                let xa = layout.point_for_index(a).x;
                let xb = layout.point_for_index(b).x;
                let top = origin_y + px(row as f32 * LINE_HEIGHT);
                selections.push(fill(
                    Bounds::from_corners(
                        point(origin_x + xa, top),
                        point(origin_x + xb, top + px(LINE_HEIGHT)),
                    ),
                    rgba(tokens::SELECTION_BG),
                ));
            }
        }
        PrepaintState {
            layout: Some(layout),
            cursor: None,
            selections,
            scroll,
            scroll_x,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        for selection in prepaint.selections.drain(..) {
            window.paint_quad(selection)
        }
        let Some(layout) = prepaint.layout.take() else {
            return;
        };
        let origin = point(
            bounds.left() - px(prepaint.scroll_x),
            bounds.top() - px(prepaint.scroll),
        );
        layout.paint(origin, window, cx);

        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }

        let scroll = prepaint.scroll;
        let scroll_x = prepaint.scroll_x;
        self.input.update(cx, |input, _cx| {
            input.layout = Some(layout);
            input.last_bounds = Some(bounds);
            input.scroll = scroll;
            input.scroll_x = scroll_x;
            input.follow_cursor = false;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let element = TextElement {
            input: cx.entity(),
            max_lines: self.max_lines,
        };
        // Uma linha: altura fixa de 24 px com 2 px de respiro. Multilinha: altura medida. Ambas cortadas na janela.
        let field = match self.max_lines {
            Some(_) => div().w_full().overflow_hidden().child(element),
            None => div()
                .h(px(24.))
                .w_full()
                .py(px(2.))
                .overflow_hidden()
                .child(element),
        };
        div()
            .flex()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::submit_shortcut))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::insert_newline))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll_wheel))
            .text_color(rgb(self.text_color))
            .line_height(px(LINE_HEIGHT))
            .text_size(px(13.))
            .child(field)
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
