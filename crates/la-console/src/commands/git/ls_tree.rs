//! `git ls-tree [-r] [--name-only] <rév> [--] [chemin…]` (D6.8). L'identifiant
//! du blob d'un fichier sensible n'est pas affiché (D6.10) : `(sensitive)`
//! à sa place.

use gix::bstr::ByteSlice;

use super::diff::quote_path;
use super::{rev, unsupported, Git};
use crate::commands::ExecError;

struct Opts {
    recursive: bool,
    name_only: bool,
    specs: Vec<String>,
}

pub(super) fn run(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let mut opts = Opts {
        recursive: false,
        name_only: false,
        specs: Vec::new(),
    };
    let mut revision = None;
    let mut opts_done = false;
    for &arg in args {
        if !opts_done && arg.starts_with('-') {
            match arg {
                "--" => opts_done = true,
                "-r" => opts.recursive = true,
                "--name-only" | "--name-status" => opts.name_only = true,
                "--no-color" => {}
                _ => return Err(unsupported("ls-tree", arg)),
            }
        } else if revision.is_none() && !opts_done {
            revision = Some(arg);
        } else {
            // Chemins relatifs à la racine ; le `/` final est gardé (il
            // demande le contenu du dossier).
            let trimmed = arg.trim_start_matches("./").trim_start_matches('/');
            if trimmed.split('/').any(|c| c == "..") {
                return Err(ExecError::Denied(format!(
                    "git ls-tree: path '{arg}' leaves the root"
                )));
            }
            opts.specs.push(trimmed.to_string());
        }
    }
    let revision =
        revision.ok_or_else(|| ExecError::Fail("git ls-tree: missing revision".to_string()))?;
    let id = rev::resolve(&git.repo, revision)?;
    let tree = git
        .repo
        .repo
        .find_object(id)
        .ok()
        .and_then(|o| o.peel_to_tree().ok())
        .ok_or_else(|| ExecError::Fail(format!("git ls-tree: '{revision}' is not a tree")))?;
    let mut out = String::new();
    walk(git, tree.id, "", &opts, &mut out)?;
    Ok(out)
}

/// Vrai si `path` est affiché ; `descend` : s'il faut entrer dans ce dossier.
fn selection(path: &str, is_tree: bool, opts: &Opts) -> (bool, bool) {
    if opts.specs.is_empty() {
        return (!(opts.recursive && is_tree), opts.recursive && is_tree);
    }
    let mut show = false;
    let mut descend = false;
    for spec in &opts.specs {
        let dir_spec = spec.strip_suffix('/');
        let base = dir_spec.unwrap_or(spec);
        if path == base {
            if is_tree && (dir_spec.is_some() || opts.recursive) {
                descend = true;
            } else {
                show = true;
            }
        } else if base.starts_with(&format!("{path}/")) && is_tree {
            descend = true;
        } else if let Some(rest) = path.strip_prefix(&format!("{base}/")) {
            if opts.recursive {
                if is_tree {
                    descend = true;
                } else {
                    show = true;
                }
            } else if !rest.contains('/') && dir_spec.is_some() {
                show = true;
            }
        }
    }
    (show, descend)
}

fn walk(
    git: &Git,
    tree_id: gix::ObjectId,
    prefix: &str,
    opts: &Opts,
    out: &mut String,
) -> Result<(), ExecError> {
    git.budget.check("git ls-tree")?;
    let tree = git
        .repo
        .repo
        .find_tree(tree_id)
        .map_err(|e| ExecError::Fail(format!("git ls-tree: {}", git.repo.scrub(e))))?;
    for entry in tree.iter() {
        let entry =
            entry.map_err(|e| ExecError::Fail(format!("git ls-tree: {}", git.repo.scrub(e))))?;
        let name = entry.filename().to_str_lossy();
        let path = if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        };
        let mode = entry.mode();
        let (show, descend) = selection(&path, mode.is_tree(), opts);
        if show {
            if opts.name_only {
                out.push_str(&quote_path(&path));
            } else {
                let kind = if mode.is_tree() {
                    "tree"
                } else if mode.is_commit() {
                    "commit"
                } else {
                    "blob"
                };
                let id = if git.sensibles.is_sensitive(&path, mode.is_tree()) && !mode.is_tree() {
                    "(sensitive)".to_string()
                } else {
                    entry.object_id().to_string()
                };
                out.push_str(&format!(
                    "{:06o} {kind} {id}\t{}",
                    mode.value(),
                    quote_path(&path)
                ));
            }
            out.push('\n');
        }
        if descend {
            walk(git, entry.object_id(), &path, opts, out)?;
        }
    }
    Ok(())
}
