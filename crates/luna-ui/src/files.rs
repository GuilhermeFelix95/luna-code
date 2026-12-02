//! Gerenciador de arquivos do workspace para a sidebar direita.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

const IGNORED_DIRS: &[&str] = &[".git", "target", "node_modules", ".next", "dist", ".venv"];
const MAX_PREVIEW_BYTES: usize = 64 * 1024;
const MAX_ENTRIES: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub depth: usize,
    pub expanded: bool,
}

#[derive(Default)]
pub struct FilesState {
    pub root: Option<PathBuf>,
    pub expanded: HashSet<PathBuf>,
    pub entries: Vec<FileEntry>,
    pub selected: Option<PathBuf>,
    pub preview: Option<String>,
    pub error: Option<String>,
}

impl FilesState {
    pub fn sync_root(&mut self, root: Option<&Path>) {
        let next = root.map(Path::to_path_buf);
        if self.root == next {
            return;
        }
        self.root = next;
        self.expanded.clear();
        self.selected = None;
        self.preview = None;
        self.error = None;
        self.refresh();
    }

    pub fn refresh(&mut self) {
        self.entries.clear();
        self.error = None;
        let Some(root) = self.root.clone() else {
            return;
        };
        if !root.is_dir() {
            self.error = Some("Pasta nao encontrada".into());
            return;
        }
        collect_dir(&root, 0, &self.expanded, &mut self.entries);
        if let Some(sel) = self.selected.clone() {
            if sel.is_file() {
                self.preview = Some(read_preview(&sel));
            } else {
                self.selected = None;
                self.preview = None;
            }
        }
    }

    pub fn toggle_dir(&mut self, path: &Path) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_path_buf());
        }
        self.refresh();
    }

    pub fn select_file(&mut self, path: &Path) {
        self.selected = Some(path.to_path_buf());
        self.preview = Some(read_preview(path));
    }
}

fn collect_dir(dir: &Path, depth: usize, expanded: &HashSet<PathBuf>, out: &mut Vec<FileEntry>) {
    if out.len() >= MAX_ENTRIES {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut items: Vec<(String, PathBuf, bool)> = rd
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let is_dir = path.is_dir();
            if is_dir && IGNORED_DIRS.contains(&name.as_str()) {
                return None;
            }
            Some((name, path, is_dir))
        })
        .collect();

    items.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));

    for (name, path, is_dir) in items {
        if out.len() >= MAX_ENTRIES {
            break;
        }
        let is_exp = is_dir && expanded.contains(&path);
        out.push(FileEntry {
            name,
            path: path.clone(),
            is_dir,
            depth,
            expanded: is_exp,
        });
        if is_exp {
            collect_dir(&path, depth + 1, expanded, out);
        }
    }
}

fn read_preview(path: &Path) -> String {
    let Ok(bytes) = fs::read(path) else {
        return "Nao foi possivel ler o arquivo.".into();
    };
    let slice = if bytes.len() > MAX_PREVIEW_BYTES {
        &bytes[..MAX_PREVIEW_BYTES]
    } else {
        &bytes
    };
    if slice.contains(&0) {
        return format!("Arquivo binario ({} bytes)", bytes.len());
    }
    let mut text = String::from_utf8_lossy(slice).into_owned();
    if bytes.len() > MAX_PREVIEW_BYTES {
        text.push_str("\n\n... (truncado)");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lista_pastas_primeiro_ignora_target_e_expande() {
        let base = std::env::temp_dir().join(format!("luna-files-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("src")).unwrap();
        fs::create_dir_all(base.join("target")).unwrap();
        fs::write(base.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        fs::write(base.join("src/main.rs"), "fn main() {}\n").unwrap();

        let mut st = FilesState::default();
        st.sync_root(Some(&base));
        assert_eq!(st.entries.len(), 2);
        assert_eq!(st.entries[0].name, "src");
        assert!(st.entries[0].is_dir);
        assert_eq!(st.entries[1].name, "Cargo.toml");

        st.toggle_dir(&base.join("src"));
        assert_eq!(st.entries.len(), 3);
        assert_eq!(st.entries[1].name, "main.rs");
        assert_eq!(st.entries[1].depth, 1);

        st.select_file(&base.join("src/main.rs"));
        assert!(st.preview.as_deref().unwrap_or("").contains("fn main()"));
        let _ = fs::remove_dir_all(&base);
    }
}
