//! Card de comando no chat (P10, parte Chat): bolha do usuário com o card e o feixe de luz.
//! A regra de reconhecimento está em `command_card`; aqui ficam o desenho e a ligação com a sessão.

use crate::text_clip::UmaLinha;
use crate::{
    command_card::parse_command_message,
    git_view::FONTE_MONO,
    state::{ChatItem, ItemKind, SessionView},
    tokens::Palette,
};
use gpui::{div, prelude::*, px, relative, Div};
use luna_protocol::CommandInfo;
use std::time::Instant;

/// Mensagem do usuário que é comando conhecido.
pub struct CardChat {
    /// Nome com a barra, como o usuário enviou (`/review`).
    pub nome: String,
    pub args: String,
}

/// Card de `item` na sessão ao vivo: sem feixe (o feixe fica no chip pequeno do composer).
pub fn card_do_chat(item: &ChatItem, sv: &SessionView, _epoch: Instant) -> Option<CardChat> {
    cartao(item, &sv.commands)
}

/// Card de `item` no histórico (conversa anterior): sem feixe.
pub fn card_do_historico(item: &ChatItem, known: &[CommandInfo]) -> Option<CardChat> {
    cartao(item, known)
}

fn cartao(item: &ChatItem, known: &[CommandInfo]) -> Option<CardChat> {
    if item.kind != ItemKind::User {
        return None;
    }
    let (nome, args) = parse_command_message(&item.text, known)?;
    Some(CardChat { nome: nome.to_string(), args: args.to_string() })
}

/// Linha do chat com a bolha do usuário: até 82% da coluna, alinhada à direita (P10).
/// O feixe é um overlay absoluto sobre o card; não define tamanho nem captura clique.
pub fn render_bolha_comando(card: &CardChat, p: Palette) -> Div {
    let mut corpo = div()
        .relative()
        .min_w_0()
        .px_2p5()
        .py_2()
        .rounded(px(10.))
        .bg(p.bg_surface)
        .text_size(px(12.5))
        .child(
            div()
                .min_w_0()
                .uma_linha()
                .font_family(FONTE_MONO)
                .text_color(p.text_primary)
                .child(card.nome.clone()),
        );
    if !card.args.is_empty() {
        // Quebra de linha do gpui: entre palavras e, sem ponto de quebra, por caractere.
        corpo = corpo.child(div().mt_0p5().text_color(p.text_muted).child(card.args.clone()));
    }
    div().flex().justify_end().child(
        div()
            .min_w_0()
            .max_w(relative(0.82))
            .px_3()
            .py_2()
            .rounded(px(10.))
            .bg(p.bg_surface_elevated)
            .child(corpo),
    )
}
