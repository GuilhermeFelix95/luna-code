//! Texto selecionável por arrasto de mouse, duplo-clique e `Ctrl+C` para o chat em GPUI.

use gpui::{
    fill, px, App, Bounds, CursorStyle, Element, ElementId, GlobalElementId, HighlightStyle, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, SharedString, StyledText, Window,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

/// Estado compartilhado de seleção de texto entre todas as bolhas/blocos do chat.
#[derive(Default)]
pub struct TextSelection {
    pub active_id: Option<String>,
    pub anchor: usize,
    pub head: usize,
    pub dragging: bool,
    pub selected_text: String,
}

impl TextSelection {
    pub fn range_for(&self, id: &str) -> Option<Range<usize>> {
        if self.active_id.as_deref() == Some(id) && self.anchor != self.head {
            let s = self.anchor.min(self.head);
            let e = self.anchor.max(self.head);
            Some(s..e)
        } else {
            None
        }
    }
}

/// Retorna o intervalo de bytes da palavra ao redor de `byte_idx`.
pub fn word_range(text: &str, byte_idx: usize) -> Range<usize> {
    if text.is_empty() {
        return 0..0;
    }
    let idx = clamp_char_boundary(text, byte_idx);
    let mut start = idx;
    for (pos, ch) in text[..idx].char_indices().rev() {
        if !is_word_char(ch) {
            break;
        }
        start = pos;
    }
    let mut end = idx;
    for (off, ch) in text[idx..].char_indices() {
        if !is_word_char(ch) {
            break;
        }
        end = idx + off + ch.len_utf8();
    }
    if start == end && idx < text.len() {
        let ch_len = text[idx..].chars().next().map_or(0, char::len_utf8);
        return idx..(idx + ch_len);
    }
    start..end
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

fn clamp_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub struct SelectableText {
    id: String,
    text: SharedString,
    inner: StyledText,
    selection: Rc<RefCell<TextSelection>>,
    selection_bg: Hsla,
}

impl SelectableText {
    pub fn new(
        id: impl Into<String>,
        text: impl Into<SharedString>,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
        selection: Rc<RefCell<TextSelection>>,
        selection_bg: Hsla,
    ) -> Self {
        let shared: SharedString = text.into();
        let inner = if highlights.is_empty() {
            StyledText::new(shared.clone())
        } else {
            StyledText::new(shared.clone()).with_highlights(highlights)
        };
        Self {
            id: id.into(),
            text: shared,
            inner,
            selection,
            selection_bg,
        }
    }
}

impl IntoElement for SelectableText {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SelectableText {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(SharedString::from(self.id.clone())))
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (layout_id, _) = self.inner.request_layout(None, None, window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner.prepaint(None, None, bounds, &mut (), window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.set_cursor_style(CursorStyle::IBeam, hitbox);

        let layout = self.inner.layout().clone();
        if let Some(range) = self.selection.borrow().range_for(&self.id) {
            let s = clamp_char_boundary(self.text.as_ref(), range.start);
            let e = clamp_char_boundary(self.text.as_ref(), range.end);
            if let (Some(p0), Some(p1)) = (layout.position_for_index(s), layout.position_for_index(e)) {
                let lh = layout.line_height().max(px(16.));
                let bg = self.selection_bg;
                if (f32::from(p0.y) - f32::from(p1.y)).abs() < 2.0 {
                    let w = (p1.x - p0.x).max(px(2.));
                    window.paint_quad(fill(Bounds::new(p0, gpui::size(w, lh)), bg));
                } else {
                    let first_w = (bounds.right() - p0.x).max(px(4.));
                    window.paint_quad(fill(Bounds::new(p0, gpui::size(first_w, lh)), bg));
                    let mid_top = p0.y + lh;
                    if p1.y > mid_top + px(1.) {
                        window.paint_quad(fill(
                            Bounds::new(Point::new(bounds.left(), mid_top), gpui::size(bounds.size.width, p1.y - mid_top)),
                            bg,
                        ));
                    }
                    let last_w = (p1.x - bounds.left()).max(px(2.));
                    window.paint_quad(fill(
                        Bounds::new(Point::new(bounds.left(), p1.y), gpui::size(last_w, lh)),
                        bg,
                    ));
                }
            }
        }

        self.inner.paint(None, None, bounds, &mut (), &mut (), window, cx);

        let id_down = self.id.clone();
        let text_down = self.text.clone();
        let sel_down = Rc::clone(&self.selection);
        let layout_down = layout.clone();
        let hitbox_down = hitbox.clone();
        window.on_mouse_event(move |ev: &MouseDownEvent, phase, window, _| {
            if phase != gpui::DispatchPhase::Bubble || ev.button != MouseButton::Left {
                return;
            }
            if !hitbox_down.is_hovered(window) {
                return;
            }
            let raw_idx = match layout_down.index_for_position(ev.position) {
                Ok(i) | Err(i) => i,
            };
            let idx = clamp_char_boundary(text_down.as_ref(), raw_idx);
            let mut st = sel_down.borrow_mut();
            st.active_id = Some(id_down.clone());
            if ev.click_count >= 3 {
                st.anchor = 0;
                st.head = text_down.len();
                st.dragging = false;
                st.selected_text = text_down.to_string();
            } else if ev.click_count == 2 {
                let wr = word_range(text_down.as_ref(), idx);
                st.anchor = wr.start;
                st.head = wr.end;
                st.dragging = false;
                st.selected_text = text_down.as_ref()[wr].to_string();
            } else {
                st.anchor = idx;
                st.head = idx;
                st.dragging = true;
                st.selected_text.clear();
            }
            window.refresh();
        });

        let id_move = self.id.clone();
        let text_move = self.text.clone();
        let sel_move = Rc::clone(&self.selection);
        let layout_move = layout;
        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, _| {
            if phase != gpui::DispatchPhase::Bubble {
                return;
            }
            let mut st = sel_move.borrow_mut();
            if !st.dragging || st.active_id.as_deref() != Some(id_move.as_str()) {
                return;
            }
            let raw_idx = match layout_move.index_for_position(ev.position) {
                Ok(i) | Err(i) => i,
            };
            let idx = clamp_char_boundary(text_move.as_ref(), raw_idx);
            if st.head != idx {
                st.head = idx;
                let s = st.anchor.min(st.head);
                let e = st.anchor.max(st.head);
                st.selected_text = text_move.as_ref()[s..e].to_string();
                window.refresh();
            }
        });

        let id_up = self.id.clone();
        let sel_up = Rc::clone(&self.selection);
        window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, _| {
            if phase != gpui::DispatchPhase::Bubble || ev.button != MouseButton::Left {
                return;
            }
            let mut st = sel_up.borrow_mut();
            if st.dragging && st.active_id.as_deref() == Some(id_up.as_str()) {
                st.dragging = false;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplo_clique_seleciona_palavra_inteira() {
        let s = "ola mundo_teste agora";
        assert_eq!(&s[word_range(s, 6)], "mundo_teste");
        assert_eq!(&s[word_range(s, 1)], "ola");
    }
}
