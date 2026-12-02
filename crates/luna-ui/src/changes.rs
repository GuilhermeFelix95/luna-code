//! Rastreamento de alteracoes e calculo de diff sem depender de Git (baseline por snapshot).

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

const IGNORED_DIRS: &[&str] = &[".git", "target", "node_modules", ".next", "dist", ".venv"];
const MAX_FILES: usize = 400;
const MAX_FILE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDiffSummary {
    pub name: String,
    pub rel_path: String,
    pub code: String,
    pub added: usize,
    pub removed: usize,
    pub diff_lines: Vec<String>,
}

#[derive(Default)]
pub struct WorkspaceSnapshot {
    pub root: Option<PathBuf>,
    baseline: HashMap<String, Vec<String>>,
}

impl WorkspaceSnapshot {
    pub fn sync_root(&mut self, root: Option<&Path>) {
        let next = root.map(Path::to_path_buf);
        if self.root == next {
            return;
        }
        self.root = next;
        self.baseline.clear();
        if let Some(r) = self.root.clone() {
            self.baseline = capture_files(&r);
        }
    }

    pub fn diff(&self) -> Vec<FileDiffSummary> {
        let Some(root) = self.root.as_ref() else {
            return Vec::new();
        };
        let current = capture_files(root);
        let mut out = Vec::new();

        for (rel, new_lines) in &current {
            match self.baseline.get(rel) {
                Some(old_lines) => {
                    if old_lines != new_lines {
                        let (added, removed, diff_lines) = compute_line_diff(old_lines, new_lines);
                        out.push(FileDiffSummary {
                            name: file_name_of(rel),
                            rel_path: rel.clone(),
                            code: "M".into(),
                            added,
                            removed,
                            diff_lines,
                        });
                    }
                }
                None => {
                    let added = new_lines.len();
                    let diff_lines = new_lines.iter().take(120).map(|l| format!("+{l}")).collect();
                    out.push(FileDiffSummary {
                        name: file_name_of(rel),
                        rel_path: rel.clone(),
                        code: "A".into(),
                        added,
                        removed: 0,
                        diff_lines,
                    });
                }
            }
        }

        for (rel, old_lines) in &self.baseline {
            if !current.contains_key(rel) {
                let removed = old_lines.len();
                let diff_lines = old_lines.iter().take(120).map(|l| format!("-{l}")).collect();
                out.push(FileDiffSummary {
                    name: file_name_of(rel),
                    rel_path: rel.clone(),
                    code: "D".into(),
                    added: 0,
                    removed,
                    diff_lines,
                });
            }
        }

        out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
        out
    }
}

fn file_name_of(rel: &str) -> String {
    Path::new(rel)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.to_string())
}

fn capture_files(root: &Path) -> HashMap<String, Vec<String>> {
    let mut map = HashMap::new();
    if root.is_dir() {
        walk(root, root, &mut map);
    }
    map
}

fn walk(root: &Path, dir: &Path, out: &mut HashMap<String, Vec<String>>) {
    if out.len() >= MAX_FILES {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.filter_map(|e| e.ok()) {
        if out.len() >= MAX_FILES {
            break;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !IGNORED_DIRS.contains(&name.as_str()) {
                walk(root, &path, out);
            }
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() as usize > MAX_FILE_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else { continue };
        if bytes.contains(&0) {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or(name);
        let lines = String::from_utf8_lossy(&bytes).lines().map(str::to_string).collect();
        out.insert(rel, lines);
    }
}

/// Calcula diff simples por linhas usando LCS quando pequeno e fallback linear quando grande.
pub fn compute_line_diff(old: &[String], new: &[String]) -> (usize, usize, Vec<String>) {
    if old.len() * new.len() > 40_000 {
        let mut diff = Vec::new();
        for l in old.iter().take(60) {
            diff.push(format!("-{l}"));
        }
        for l in new.iter().take(60) {
            diff.push(format!("+{l}"));
        }
        return (new.len(), old.len(), diff);
    }

    let n = old.len();
    let m = new.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if old[i] == new[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }

    let mut diff = Vec::new();
    let (mut i, mut j) = (0, 0);
    let (mut added, mut removed) = (0, 0);
    while i < n && j < m {
        if old[i] == new[j] {
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            diff.push(format!("-{}", old[i]));
            removed += 1;
            i += 1;
        } else {
            diff.push(format!("+{}", new[j]));
            added += 1;
            j += 1;
        }
    }
    while i < n {
        diff.push(format!("-{}", old[i]));
        removed += 1;
        i += 1;
    }
    while j < m {
        diff.push(format!("+{}", new[j]));
        added += 1;
        j += 1;
    }
    diff.truncate(160);
    (added, removed, diff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calcula_diff_sem_git_para_modificado_criado_e_removido() {
        let dir = std::env::temp_dir().join(format!("luna-snap-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "um\ndois\n").unwrap();
        fs::write(dir.join("b.txt"), "apagar\n").unwrap();

        let mut snap = WorkspaceSnapshot::default();
        snap.sync_root(Some(&dir));
        assert!(snap.diff().is_empty());

        fs::write(dir.join("a.txt"), "um\ndois editado\ntres\n").unwrap();
        fs::write(dir.join("c.txt"), "novo\n").unwrap();
        fs::remove_file(dir.join("b.txt")).unwrap();

        let diff = snap.diff();
        assert_eq!(diff.len(), 3);
        assert_eq!(diff[0].rel_path, "a.txt");
        assert_eq!((diff[0].code.as_str(), diff[0].added, diff[0].removed), ("M", 2, 1));
        assert_eq!(diff[1].rel_path, "b.txt");
        assert_eq!((diff[1].code.as_str(), diff[1].added, diff[1].removed), ("D", 0, 1));
        assert_eq!(diff[2].rel_path, "c.txt");
        assert_eq!((diff[2].code.as_str(), diff[2].added, diff[2].removed), ("A", 1, 0));

        let _ = fs::remove_dir_all(&dir);
    }
}
