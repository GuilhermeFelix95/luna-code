//! Tipos e helpers compartilhados do `luna computer`.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub pid: u32,
    pub title: String,
    pub window_id: u64,
    pub is_minimized: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub id: u64,
    pub index: usize,
    pub pid: u32,
    pub app: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_minimized: bool,
    pub is_foreground: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElementRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone)]
pub struct ElementNode {
    pub index: usize,
    pub depth: usize,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub enabled: bool,
    pub rect: Option<ElementRect>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotInfo {
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub window: WindowInfo,
    pub tree_text: String,
    pub element_count: usize,
    pub truncated: bool,
    pub disabled_element_indexes: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<ScreenshotInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseBtn {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDir {
    Up,
    Down,
    Left,
    Right,
}

pub fn format_tree_text(
    win: &WindowInfo,
    nodes: &[ElementNode],
    query: Option<&str>,
    max_elements: Option<usize>,
) -> (String, Vec<usize>) {
    let q = query.map(|s| s.to_lowercase());
    let limit = max_elements.unwrap_or(usize::MAX);
    let mut lines = vec![format!(
        "App={} (pid {})\nWindow: \"{}\", id={}, bounds=({}, {}, {}x{}).",
        win.app, win.pid, win.title, win.id, win.x, win.y, win.width, win.height
    )];
    let mut disabled = Vec::new();
    let mut shown = 0usize;

    for n in nodes {
        if !n.enabled {
            disabled.push(n.index);
        }
        let mut line = format!("{}{} {}", "\t".repeat(n.depth), n.index, n.role);
        if !n.name.is_empty() {
            line.push(' ');
            line.push_str(&n.name);
        }
        if let Some(v) = &n.value
            && !v.is_empty()
        {
            line.push_str(&format!(", Value: {v}"));
        }
        if !n.enabled {
            line.push_str(" [disabled]");
        }
        if let Some(r) = &n.rect {
            line.push_str(&format!(" @({},{},{}x{})", r.x, r.y, r.width, r.height));
        }
        if let Some(ref needle) = q
            && !line.to_lowercase().contains(needle)
        {
            continue;
        }
        if shown >= limit {
            break;
        }
        lines.push(line);
        shown += 1;
    }
    (lines.join("\n"), disabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formata_arvore_e_filtra_por_query() {
        let win = WindowInfo {
            id: 1,
            index: 0,
            pid: 42,
            app: "notepad".into(),
            title: "Sem titulo".into(),
            x: 0,
            y: 0,
            width: 800,
            height: 600,
            is_minimized: false,
            is_foreground: true,
        };
        let nodes = vec![
            ElementNode { index: 0, depth: 0, role: "window".into(), name: "Sem titulo".into(), value: None, enabled: true, rect: None },
            ElementNode { index: 1, depth: 1, role: "button".into(), name: "Salvar".into(), value: None, enabled: false, rect: None },
        ];
        let (txt, disabled) = format_tree_text(&win, &nodes, Some("salvar"), None);
        assert_eq!(disabled, vec![1]);
        assert!(txt.contains("1 button Salvar [disabled]"));
        assert!(!txt.contains("0 window"));
    }
}
