//! Spike S1b: interacao no GPUI. Valida campo de texto, clique, selecao e uma lista virtualizada
//! de 5.000 mensagens com alturas diferentes. Cada acao do usuario imprime uma linha `EVENT ...`
//! no stdout, para o teste automatizado conferir sem depender so de captura de tela.

mod text_input;

use gpui::{
    div, list, prelude::*, px, rgb, size, App, Application, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, ListAlignment,
    ListState, SharedString, TitlebarOptions, Window, WindowBounds, WindowOptions,
};
use std::{cell::RefCell, rc::Rc};
use text_input::{SubmitEvent, TextInput};

struct Msg {
    from_user: bool,
    text: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Perm {
    Pending,
    Approved,
    Denied,
}

struct Session {
    title: &'static str,
    cli: &'static str,
    state: &'static str,
    color: u32,
}

struct Chat {
    sessions: Vec<Session>,
    selected: usize,
    messages: Rc<RefCell<Vec<Msg>>>,
    list_state: ListState,
    input: Entity<TextInput>,
    perm: Perm,
    focus: FocusHandle,
}

macro_rules! event {
    ($($arg:tt)*) => {{ println!("EVENT {}", format!($($arg)*)); }};
}

fn generate(n: usize) -> Vec<Msg> {
    (0..n)
        .map(|i| {
            let frase = "texto de exemplo para medir quebra de linha e altura variável ";
            Msg { from_user: i % 3 == 0, text: format!("#{i}: {}", frase.repeat(1 + i % 7)) }
        })
        .collect()
}

impl Chat {
    fn new(cx: &mut Context<Self>) -> Self {
        let messages = Rc::new(RefCell::new(generate(5000)));
        let list_state = ListState::new(messages.borrow().len(), ListAlignment::Bottom, px(400.));
        let input = cx.new(|cx| TextInput::new(cx, "Escreva uma mensagem e aperte Enter"));
        cx.subscribe(&input, |this: &mut Chat, _, ev: &SubmitEvent, cx| {
            let n = {
                let mut m = this.messages.borrow_mut();
                m.push(Msg { from_user: true, text: ev.0.clone() });
                m.len()
            };
            this.list_state.splice(n - 1..n - 1, 1);
            this.list_state.scroll_to_reveal_item(n - 1);
            event!("submit texto={:?} total={}", ev.0, n);
            cx.notify();
        })
        .detach();
        Self {
            sessions: vec![
                Session { title: "Refatorar parser", cli: "claude", state: "trabalhando", color: 0xf9e2af },
                Session { title: "Corrigir testes", cli: "codex", state: "pedindo permissão", color: 0xfab387 },
                Session { title: "Docs da API", cli: "opencode", state: "ocioso", color: 0xa6e3a1 },
                Session { title: "Revisar PR", cli: "gemini", state: "erro", color: 0xf38ba8 },
            ],
            selected: 0,
            messages,
            list_state,
            input,
            perm: Perm::Pending,
            focus: cx.focus_handle(),
        }
    }
}

impl Focusable for Chat {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn button(id: &'static str, label: &'static str, bg: u32) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .bg(rgb(bg))
        .text_color(rgb(0x11111b))
        .text_sm()
        .cursor_pointer()
        .hover(|s| s.opacity(0.8))
        .child(label)
}

impl Render for Chat {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.messages.borrow().len();

        let sidebar = div()
            .flex()
            .flex_col()
            .w(px(260.))
            .h_full()
            .bg(rgb(0x1e1e2e))
            .p_3()
            .gap_2()
            .child(div().text_color(rgb(0x9399b2)).text_sm().child("SESSOES"))
            .children(self.sessions.iter().enumerate().map(|(i, s)| {
                let selected = i == self.selected;
                div()
                    .id(("sess", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(if selected { 0x585b70 } else { 0x313244 }))
                    .hover(|st| st.bg(rgb(0x45475a)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected = i;
                        event!("select sessao={}", this.sessions[i].title);
                        cx.notify();
                    }))
                    .child(div().size(px(10.)).rounded_full().bg(rgb(s.color)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_color(rgb(0xcdd6f4)).text_sm().child(s.title))
                            .child(div().text_color(rgb(0x7f849c)).text_xs().child(format!("{} · {}", s.cli, s.state))),
                    )
            }));

        let msgs = self.messages.clone();
        let messages = list(self.list_state.clone(), move |ix, _w, _cx| {
            let m = msgs.borrow();
            let msg = &m[ix];
            let (label, bg) = if msg.from_user { ("Você", 0x45475a) } else { ("Assistente", 0x313244) };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .mb_2()
                .rounded_lg()
                .bg(rgb(bg))
                .child(div().text_color(rgb(0x89b4fa)).text_xs().child(label))
                .child(div().text_color(rgb(0xcdd6f4)).child(SharedString::from(msg.text.clone())))
                .into_any_element()
        })
        .size_full();

        let perm_text: SharedString = match self.perm {
            Perm::Pending => "aguardando".into(),
            Perm::Approved => "APROVADO".into(),
            Perm::Denied => "NEGADO".into(),
        };
        let permission = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .p_3()
            .rounded_lg()
            .bg(rgb(0x3b3b2a))
            .child(div().text_color(rgb(0xf9e2af)).text_sm().child("PERMISSAO"))
            .child(div().text_color(rgb(0xcdd6f4)).text_sm().child("Write: C:\\projeto\\hello.txt"))
            .child(button("approve", "Aprovar", 0xa6e3a1).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.perm = Perm::Approved;
                event!("permissao decisao=approve");
                cx.notify();
            })))
            .child(button("deny", "Negar", 0xf38ba8).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.perm = Perm::Denied;
                event!("permissao decisao=deny");
                cx.notify();
            })))
            .child(div().text_color(rgb(0xcdd6f4)).text_sm().child(perm_text));

        let chat = div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .bg(rgb(0x181825))
            .p_4()
            .gap_3()
            .child(div().text_color(rgb(0x9399b2)).text_xs().child(format!("{} mensagens · sessão: {}", total, self.sessions[self.selected].title)))
            .child(div().flex_1().min_h_0().child(messages))
            .child(permission)
            .child(div().rounded_md().overflow_hidden().child(self.input.clone()));

        div().flex().flex_row().size_full().child(sidebar).child(chat)
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        text_input::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(1000.), px(700.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions { title: Some("Luna spike UI".into()), ..Default::default() }),
                    ..Default::default()
                },
                |_, cx| cx.new(Chat::new),
            )
            .unwrap();
        window
            .update(cx, |view, window, cx| {
                window.focus(&view.input.focus_handle(cx));
                cx.activate(true);
            })
            .unwrap();
        event!("pronto");
    });
}
