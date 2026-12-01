//! Spike S1c: a UI GPUI ligada ao daemon por named pipe. Mostra os eventos reais de uma sessao
//! (OpenCode) e responde pedidos de permissao com cliques. Uso:
//!   connected --pipe \\.\pipe\luna-spike-<SID> --cwd <pasta> [--cli opencode]
//!
//! Ponte: uma thread propria roda o tokio (cliente do pipe); o GPUI recebe os eventos por um
//! `async_channel` (agnostico de runtime) e envia comandos por um canal do tokio.

#[path = "../text_input.rs"]
mod text_input;

use gpui::{
    div, list, prelude::*, px, rgb, size, App, Application, AsyncApp, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    ListAlignment, ListState, SharedString, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowOptions,
};
use serde_json::{json, Value};
use std::{cell::RefCell, rc::Rc, time::Duration};
use text_input::{SubmitEvent, TextInput};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::ClientOptions,
    sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender},
};

macro_rules! event {
    ($($arg:tt)*) => {{ println!("EVENT {}", format!($($arg)*)); }};
}

// ---------------- ponte com o daemon (thread com tokio) ----------------

enum Cmd {
    Prompt(String),
    Respond { id: String, decision: &'static str },
}

enum Ui {
    Info(String),
    Created { session_id: String, session_ref: String },
    Event(Value),
    Error(String),
}

async fn bridge(pipe: String, cli: String, cwd: String, mut cmds: UnboundedReceiver<Cmd>, ui: async_channel::Sender<Ui>) {
    let mut conn = None;
    for _ in 0..50 {
        match ClientOptions::new().open(&pipe) {
            Ok(c) => {
                conn = Some(c);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    let Some(conn) = conn else {
        let _ = ui.send(Ui::Error(format!("nao consegui conectar em {pipe}"))).await;
        return;
    };
    let (rd, mut wr) = tokio::io::split(conn);
    let mut lines = BufReader::new(rd).lines();
    let mut next_id = 1u64;
    let mut sid: Option<String> = None;

    macro_rules! send {
        ($method:expr, $params:expr) => {{
            let id = next_id;
            next_id += 1;
            let mut line = serde_json::to_vec(&json!({ "jsonrpc": "2.0", "id": id, "method": $method, "params": $params })).unwrap();
            line.push(b'\n');
            let _ = wr.write_all(&line).await;
            let _ = wr.flush().await;
        }};
    }

    let _ = ui.send(Ui::Info("conectado ao daemon".into())).await;
    send!("session.create", json!({ "cli": cli, "cwd": cwd }));
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else {
                    let _ = ui.send(Ui::Error("o daemon desconectou".into())).await;
                    break;
                };
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                if v["method"] == "event" {
                    let _ = ui.send(Ui::Event(v["params"]["event"].clone())).await;
                } else if let Some(e) = v.get("error") {
                    let _ = ui.send(Ui::Error(e["message"].as_str().unwrap_or("erro").to_string())).await;
                } else if v["result"]["session_id"].is_string() && v["result"]["session_ref"].is_string() {
                    let s = v["result"]["session_id"].as_str().unwrap().to_string();
                    let r = v["result"]["session_ref"].as_str().unwrap().to_string();
                    sid = Some(s.clone());
                    let _ = ui.send(Ui::Created { session_id: s.clone(), session_ref: r }).await;
                    send!("events.subscribe", json!({ "session_id": s, "from": 0 }));
                }
            }
            cmd = cmds.recv() => {
                let Some(cmd) = cmd else { break };
                let Some(s) = sid.clone() else { continue };
                match cmd {
                    Cmd::Prompt(text) => send!("session.prompt", json!({ "session_id": s, "text": text })),
                    Cmd::Respond { id, decision } => send!("permission.respond", json!({ "session_id": s, "id": id, "decision": decision })),
                }
            }
        }
    }
}

// ---------------- UI ----------------

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    User,
    Assistant,
    Reasoning,
    Tool,
    System,
}

struct Msg {
    id: String,
    kind: Kind,
    text: String,
}

struct Pending {
    id: String,
    tool: String,
    detail: String,
}

struct Chat {
    msgs: Rc<RefCell<Vec<Msg>>>,
    list_state: ListState,
    input: Entity<TextInput>,
    perm: Option<Pending>,
    status: String,
    session: String,
    cmd: UnboundedSender<Cmd>,
    focus: FocusHandle,
}

impl Chat {
    fn new(cx: &mut Context<Self>, cmd: UnboundedSender<Cmd>, ui_rx: async_channel::Receiver<Ui>) -> Self {
        let input = cx.new(|cx| TextInput::new(cx, "Escreva uma mensagem e aperte Enter"));
        cx.subscribe(&input, |this: &mut Chat, _, ev: &SubmitEvent, cx| {
            this.push(Kind::User, format!("user-{}", this.msgs.borrow().len()), ev.0.clone());
            let _ = this.cmd.send(Cmd::Prompt(ev.0.clone()));
            event!("ui enviou prompt={:?}", ev.0);
            cx.notify();
        })
        .detach();
        // Recebe os eventos da ponte no executor do GPUI.
        cx.spawn(async move |this: WeakEntity<Chat>, cx: &mut AsyncApp| {
            while let Ok(m) = ui_rx.recv().await {
                if this.update(cx, |chat, cx| chat.on_ui(m, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            msgs: Rc::new(RefCell::new(vec![])),
            list_state: ListState::new(0, ListAlignment::Bottom, px(400.)),
            input,
            perm: None,
            status: "conectando…".into(),
            session: "(sem sessão)".into(),
            cmd,
            focus: cx.focus_handle(),
        }
    }

    fn push(&mut self, kind: Kind, id: String, text: String) {
        let n = {
            let mut m = self.msgs.borrow_mut();
            m.push(Msg { id, kind, text });
            m.len()
        };
        self.list_state.splice(n - 1..n - 1, 1);
        self.list_state.scroll_to_reveal_item(n - 1);
    }

    /// Cria a mensagem se o id for novo; senao atualiza (acrescentando ou substituindo o texto).
    fn upsert(&mut self, kind: Kind, id: &str, text: &str, append: bool) {
        let found = self.msgs.borrow().iter().position(|m| m.id == id);
        match found {
            Some(ix) => {
                {
                    let mut m = self.msgs.borrow_mut();
                    if append {
                        m[ix].text.push_str(text);
                    } else {
                        m[ix].text = text.to_string();
                    }
                }
                self.list_state.splice(ix..ix + 1, 1);
            }
            None => self.push(kind, id.to_string(), text.to_string()),
        }
        let last = self.msgs.borrow().len().saturating_sub(1);
        self.list_state.scroll_to_reveal_item(last);
    }

    fn on_ui(&mut self, m: Ui, cx: &mut Context<Self>) {
        match m {
            Ui::Info(s) => self.status = s,
            Ui::Created { session_id, session_ref } => {
                self.session = format!("{session_id} · {session_ref}");
                event!("ui sessao criada id={session_id} ref={session_ref}");
            }
            Ui::Error(e) => {
                event!("ui erro={e}");
                self.status = format!("erro: {e}");
                self.push(Kind::System, format!("err-{}", self.msgs.borrow().len()), format!("Erro: {e}"));
            }
            Ui::Event(v) => self.on_event(&v),
        }
        cx.notify();
    }

    fn on_event(&mut self, v: &Value) {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        match v["type"].as_str().unwrap_or("") {
            "message_delta" => {
                let kind = if v["role"] == "reasoning" { Kind::Reasoning } else { Kind::Assistant };
                self.upsert(kind, &s("id"), &s("text"), true);
            }
            "message_final" if v["role"] != "user" => {
                let kind = if v["role"] == "reasoning" { Kind::Reasoning } else { Kind::Assistant };
                self.upsert(kind, &s("id"), &s("text"), false);
                if kind == Kind::Assistant {
                    event!("ui message_final texto={:?}", s("text"));
                }
            }
            "tool_started" => {
                let id = s("id");
                self.upsert(Kind::Tool, &id, &format!("ferramenta {} (executando)", s("name")), false);
            }
            "tool_finished" => {
                let id = s("id");
                let old = self.msgs.borrow().iter().find(|m| m.id == id).map(|m| m.text.clone()).unwrap_or_default();
                let base = old.trim_end_matches(" (executando)").to_string();
                self.upsert(Kind::Tool, &id, &format!("{base} · {}", s("status")), false);
                event!("ui tool_finished status={}", s("status"));
            }
            "permission_requested" => {
                event!("ui permissao pedida tool={} detail={}", s("tool"), s("detail"));
                self.perm = Some(Pending { id: s("id"), tool: s("tool"), detail: s("detail") });
            }
            "permission_resolved" => {
                event!("ui permissao resolvida decisao={}", s("decision"));
                self.perm = None;
            }
            "status" => self.status = s("state"),
            "turn_finished" => {
                event!("ui turno terminou ok={}", v["ok"]);
                if v["ok"] == false {
                    let e = s("error");
                    self.push(Kind::System, format!("turn-{}", self.msgs.borrow().len()), format!("Turno falhou: {e}"));
                }
            }
            _ => {}
        }
    }
}

impl Focusable for Chat {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn button(id: &'static str, label: &'static str, bg: u32) -> gpui::Stateful<gpui::Div> {
    div().id(id).px_3().py_1().rounded_md().bg(rgb(bg)).text_color(rgb(0x11111b)).text_sm().cursor_pointer().hover(|s| s.opacity(0.8)).child(label)
}

impl Render for Chat {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let msgs = self.msgs.clone();
        let messages = list(self.list_state.clone(), move |ix, _w, _cx| {
            let m = msgs.borrow();
            let msg = &m[ix];
            let (label, bg, fg) = match msg.kind {
                Kind::User => ("Você", 0x45475a, 0xcdd6f4),
                Kind::Assistant => ("Assistente", 0x313244, 0xcdd6f4),
                Kind::Reasoning => ("Raciocínio", 0x232334, 0x9399b2),
                Kind::Tool => ("Ferramenta", 0x2b3a2f, 0xa6e3a1),
                Kind::System => ("Sistema", 0x4a2b33, 0xf38ba8),
            };
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .mb_2()
                .rounded_lg()
                .bg(rgb(bg))
                .child(div().text_color(rgb(0x89b4fa)).text_xs().child(label))
                .child(div().text_color(rgb(fg)).child(SharedString::from(msg.text.clone())))
                .into_any_element()
        })
        .size_full();

        let mut root = div()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x181825))
            .p_4()
            .gap_3()
            .child(div().text_color(rgb(0x9399b2)).text_xs().child(format!("sessão: {} · estado: {}", self.session, self.status)))
            .child(div().flex_1().min_h_0().child(messages));

        if let Some(p) = &self.perm {
            root = root.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(0x3b3b2a))
                    .child(div().text_color(rgb(0xf9e2af)).text_sm().child("PERMISSAO"))
                    // Texto longo (caminhos) trunca com reticencias e nunca empurra os botoes para fora.
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(0xcdd6f4)).text_sm().child(format!("{}: {}", p.tool, p.detail)))
                    .child(button("approve", "Aprovar", 0xa6e3a1).flex_none().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(p) = this.perm.take() {
                            event!("ui clique aprovar id={}", p.id);
                            let _ = this.cmd.send(Cmd::Respond { id: p.id, decision: "approve" });
                        }
                        cx.notify();
                    })))
                    .child(button("deny", "Negar", 0xf38ba8).flex_none().on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(p) = this.perm.take() {
                            event!("ui clique negar id={}", p.id);
                            let _ = this.cmd.send(Cmd::Respond { id: p.id, decision: "deny" });
                        }
                        cx.notify();
                    }))),
            );
        }
        root.child(div().rounded_md().overflow_hidden().child(self.input.clone()))
    }
}

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == name).and_then(|i| a.get(i + 1).cloned())
}

fn main() {
    let pipe = arg("--pipe").expect("faltou --pipe");
    let cwd = arg("--cwd").expect("faltou --cwd");
    let cli = arg("--cli").unwrap_or_else(|| "opencode".into());

    let (cmd_tx, cmd_rx) = unbounded_channel::<Cmd>();
    let (ui_tx, ui_rx) = async_channel::unbounded::<Ui>();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(bridge(pipe, cli, cwd, cmd_rx, ui_tx));
    });

    Application::new().run(move |cx: &mut App| {
        text_input::bind_keys(cx);
        let bounds = Bounds::centered(None, size(px(900.), px(650.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions { title: Some("Luna spike UI conectada".into()), ..Default::default() }),
                    ..Default::default()
                },
                |_, cx| cx.new(|cx| Chat::new(cx, cmd_tx, ui_rx)),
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
