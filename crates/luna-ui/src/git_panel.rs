//! Painel Git da sidebar direita: branch, status, diff colorido, stage e commit.

use crate::changes::{FileDiffSummary, WorkspaceSnapshot};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitFile {
    pub path: String,
    pub code: String,
    pub staged: bool,
}

#[derive(Default)]
pub struct GitState {
    pub root: Option<PathBuf>,
    pub is_repo: bool,
    pub branch: String,
    pub files: Vec<GitFile>,
    pub summaries: Vec<FileDiffSummary>,
    pub selected: Option<(String, bool)>,
    pub diff_lines: Vec<String>,
    pub feedback: Option<String>,
    snapshot: WorkspaceSnapshot,
}

impl GitState {
    pub fn sync_root(&mut self, root: Option<&Path>) {
        let next = root.map(Path::to_path_buf);
        if self.root == next {
            return;
        }
        self.root = next;
        self.selected = None;
        self.diff_lines.clear();
        self.feedback = None;
        self.snapshot.sync_root(root);
        self.refresh();
    }

    pub fn refresh(&mut self) {
        let Some(root) = self.root.clone() else {
            self.is_repo = false;
            self.branch.clear();
            self.files.clear();
            self.summaries.clear();
            self.diff_lines.clear();
            return;
        };
        let Ok(top) = run_git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]) else {
            self.is_repo = false;
            self.branch.clear();
            self.summaries = self.snapshot.diff();
            self.files = self
                .summaries
                .iter()
                .map(|s| GitFile {
                    path: s.rel_path.clone(),
                    code: s.code.clone(),
                    staged: false,
                })
                .collect();
            if let Some((path, _)) = self.selected.clone() {
                if let Some(found) = self.summaries.iter().find(|s| s.rel_path == path) {
                    self.diff_lines = found.diff_lines.clone();
                } else {
                    self.selected = None;
                    self.diff_lines.clear();
                }
            }
            return;
        };
        self.is_repo = true;
        self.branch = top.trim().to_string();
        self.files = run_git(&root, &["status", "--porcelain=v1", "-uall"])
            .map(|out| parse_porcelain(&out))
            .unwrap_or_default();
        self.summaries = self.build_git_summaries(&root);

        if let Some((path, staged)) = self.selected.clone() {
            if self.files.iter().any(|f| f.path == path && f.staged == staged) {
                self.load_diff(&root, &path, staged);
            } else {
                self.selected = None;
                self.diff_lines.clear();
            }
        }
    }

    fn build_git_summaries(&self, root: &Path) -> Vec<FileDiffSummary> {
        let mut counts: std::collections::HashMap<String, (usize, usize)> = std::collections::HashMap::new();
        for args in [&["diff", "--numstat"][..], &["diff", "--cached", "--numstat"][..]] {
            if let Ok(out) = run_git(root, args) {
                for line in out.lines() {
                    let parts: Vec<&str> = line.split('\t').collect();
                    if parts.len() == 3 {
                        let a = parts[0].parse::<usize>().unwrap_or(0);
                        let r = parts[1].parse::<usize>().unwrap_or(0);
                        let entry = counts.entry(parts[2].to_string()).or_insert((0, 0));
                        entry.0 += a;
                        entry.1 += r;
                    }
                }
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for f in &self.files {
            if !seen.insert(f.path.clone()) {
                continue;
            }
            let (mut added, removed) = counts.get(&f.path).copied().unwrap_or((0, 0));
            let diff_lines = if f.code == "?" {
                let full = root.join(&f.path);
                if let Ok(c) = std::fs::read_to_string(&full) {
                    let ls: Vec<String> = c.lines().take(120).map(|l| format!("+{l}")).collect();
                    added = c.lines().count();
                    ls
                } else {
                    Vec::new()
                }
            } else {
                let raw = run_git(root, &["diff", "HEAD", "--", &f.path])
                    .or_else(|_| run_git(root, &["diff", "--", &f.path]))
                    .unwrap_or_default();
                raw.lines().take(120).map(str::to_string).collect()
            };
            let name = Path::new(&f.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.path.clone());
            out.push(FileDiffSummary {
                name,
                rel_path: f.path.clone(),
                code: f.code.clone(),
                added,
                removed,
                diff_lines,
            });
        }
        out
    }

    pub fn select_file(&mut self, path: &str, staged: bool) {
        self.selected = Some((path.to_string(), staged));
        if !self.is_repo {
            if let Some(found) = self.summaries.iter().find(|s| s.rel_path == path) {
                self.diff_lines = found.diff_lines.clone();
            }
            return;
        }
        if let Some(root) = self.root.clone() {
            self.load_diff(&root, path, staged);
        }
    }

    pub fn toggle_stage(&mut self, path: &str, currently_staged: bool) {
        let Some(root) = self.root.clone() else { return };
        let res = if currently_staged {
            run_git(&root, &["restore", "--staged", "--", path])
        } else {
            run_git(&root, &["add", "--", path])
        };
        if let Err(e) = res {
            self.feedback = Some(e);
        } else {
            self.feedback = None;
        }
        self.refresh();
    }

    pub fn stage_all(&mut self) {
        let Some(root) = self.root.clone() else { return };
        if let Err(e) = run_git(&root, &["add", "-A"]) {
            self.feedback = Some(e);
        } else {
            self.feedback = None;
        }
        self.refresh();
    }

    pub fn commit(&mut self, raw_msg: &str) -> bool {
        let msg = raw_msg.trim();
        if msg.is_empty() {
            self.feedback = Some("Digite uma mensagem de commit.".into());
            return false;
        }
        let Some(root) = self.root.clone() else { return false };
        match run_git(&root, &["commit", "-m", msg]) {
            Ok(_) => {
                self.feedback = Some("Commit criado.".into());
                self.refresh();
                true
            }
            Err(e) => {
                self.feedback = Some(e);
                false
            }
        }
    }

    fn load_diff(&mut self, root: &Path, path: &str, staged: bool) {
        let args: &[&str] = if staged {
            &["diff", "--cached", "--", path]
        } else {
            &["diff", "--", path]
        };
        let out = run_git(root, args).unwrap_or_default();
        if !out.trim().is_empty() {
            self.diff_lines = out.lines().take(200).map(str::to_string).collect();
            return;
        }
        let full = root.join(path);
        if let Ok(content) = std::fs::read_to_string(&full) {
            self.diff_lines = content.lines().take(120).map(|l| format!("+{l}")).collect();
        } else {
            self.diff_lines = vec!["(sem diff textual)".into()];
        }
    }
}

pub fn parse_porcelain(out: &str) -> Vec<GitFile> {
    let mut files = Vec::new();
    for line in out.lines() {
        if line.len() < 4 {
            continue;
        }
        let x = line.chars().next().unwrap_or(' ');
        let y = line.chars().nth(1).unwrap_or(' ');
        let raw_path = line[3..].trim();
        let path = raw_path.split(" -> ").last().unwrap_or(raw_path).to_string();

        if x == '?' && y == '?' {
            files.push(GitFile {
                path,
                code: "?".into(),
                staged: false,
            });
            continue;
        }
        if x != ' ' {
            files.push(GitFile {
                path: path.clone(),
                code: x.to_string(),
                staged: true,
            });
        }
        if y != ' ' {
            files.push(GitFile {
                path,
                code: y.to_string(),
                staged: false,
            });
        }
    }
    files
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output().map_err(|e| format!("falha ao rodar git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() { "erro no git".into() } else { err })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpreta_porcelain_staged_unstaged_e_untracked() {
        let raw = "M  src/main.rs\n M src/lib.rs\nMM src/both.rs\n?? novo.txt\n";
        let files = parse_porcelain(raw);
        assert_eq!(files.len(), 5);
        assert_eq!(files[0], GitFile { path: "src/main.rs".into(), code: "M".into(), staged: true });
        assert_eq!(files[1], GitFile { path: "src/lib.rs".into(), code: "M".into(), staged: false });
        assert_eq!(files[2], GitFile { path: "src/both.rs".into(), code: "M".into(), staged: true });
        assert_eq!(files[3], GitFile { path: "src/both.rs".into(), code: "M".into(), staged: false });
        assert_eq!(files[4], GitFile { path: "novo.txt".into(), code: "?".into(), staged: false });
    }
}
