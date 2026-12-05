//! `git ls-files` (D6.8) : fichiers de l'index ; `-m` (modifiés ou
//! supprimés dans l'arbre de travail), `-o` (non suivis),
//! `--exclude-standard` (avec `-o` : `.gitignore` et `.git/info/exclude`
//! respectés), `[--] chemin…`.

use super::diff::quote_path;
use super::worktree::{self, WtState};
use super::{paths, unsupported, Git};
use crate::commands::ExecError;

pub(super) fn run(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let (mut modified, mut others, mut exclude_standard, mut cached) = (false, false, false, false);
    let mut raw_paths = Vec::new();
    let mut opts_done = false;
    for &arg in args {
        if opts_done || !arg.starts_with('-') {
            raw_paths.push(arg.to_string());
            continue;
        }
        match arg {
            "--" => opts_done = true,
            "-m" | "--modified" => modified = true,
            "-o" | "--others" => others = true,
            "-c" | "--cached" => cached = true,
            "--exclude-standard" => exclude_standard = true,
            "--no-color" => {}
            _ => return Err(unsupported("ls-files", arg)),
        }
    }
    let specs = paths::normalize_all(&raw_paths)?;
    let index = worktree::read_index(git)?;
    let mut out = String::new();
    let mut push = |path: &str| {
        if paths::matches(path, &specs) {
            out.push_str(&quote_path(path));
            out.push('\n');
        }
    };
    // Comme git : les non suivis d'abord, puis les fichiers de l'index.
    if others {
        for path in worktree::untracked(git, &index, exclude_standard)? {
            push(&path);
        }
    }
    if cached || !(modified || others) {
        let mut all: Vec<&str> = index
            .entries
            .iter()
            .map(|e| e.path.as_str())
            .chain(index.unmerged.iter().map(String::as_str))
            .collect();
        all.sort_unstable();
        all.dedup();
        for path in all {
            push(path);
        }
    }
    if modified {
        for entry in &index.entries {
            git.budget.check("git ls-files")?;
            if paths::matches(&entry.path, &specs)
                && worktree::worktree_state(git, &index, entry)? != WtState::Unchanged
            {
                push(&entry.path);
            }
        }
    }
    Ok(out)
}
