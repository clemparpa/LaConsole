//! `git diff` (D6.8) : sans révision (index → arbre de travail),
//! `--staged`/`--cached [rév]` (révision, `HEAD` par défaut → index), `rév`
//! (révision → arbre de travail), `rév1 rév2`, `rév1..rév2`, `rév1...rév2`
//! (depuis la base commune), avec `--stat`, `--name-only`, `--name-status`,
//! `-U<n>`, `-w`, `-- chemin`.

use super::diff::{self, DiffOpts};
use super::{paths, rev, unsupported, worktree, Git};
use crate::commands::ExecError;

pub(super) fn run(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let mut opts = DiffOpts::default();
    let mut staged = false;
    let mut operands = Vec::new();
    let mut raw_paths: Vec<String> = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx];
        idx += 1;
        if arg == "--" {
            raw_paths.extend(args[idx..].iter().map(|p| p.to_string()));
            break;
        }
        if opts.parse_arg(arg)? {
            continue;
        }
        match arg {
            "--staged" | "--cached" => staged = true,
            "--no-color" => {}
            _ if arg.starts_with('-') => return Err(unsupported("diff", arg)),
            _ => operands.push(arg),
        }
    }
    // Sans `--`, un opérande qui n'est pas une révision mais un chemin
    // existant est un chemin.
    let mut revs = Vec::new();
    for operand in operands {
        if is_tree_spec(git, operand) {
            revs.push(operand);
        } else if paths::exists_in_worktree(&git.repo, operand) {
            raw_paths.push(operand.to_string());
        } else {
            return Err(ExecError::Fail(format!(
                "git diff: unknown revision or path '{operand}'"
            )));
        }
    }
    opts.paths = paths::normalize_all(&raw_paths)?;
    if !opts.any() {
        opts.patch = true;
    }
    let (old, new) = match (staged, revs.as_slice()) {
        (false, [range]) if range.contains("..") => {
            (Some(range_trees(git, range)?.0), range_trees(git, range)?.1)
        }
        (false, [a, b]) => (Some(tree_of(git, a)?), tree_of(git, b)?),
        // Index → arbre de travail.
        (false, []) => {
            let index = worktree::read_index(git)?;
            (
                Some(worktree::tree_of_index(git, &index, false)?),
                worktree::tree_of_index(git, &index, true)?,
            )
        }
        // Révision → arbre de travail.
        (false, [rev]) => {
            let index = worktree::read_index(git)?;
            (
                Some(tree_of(git, rev)?),
                worktree::tree_of_index(git, &index, true)?,
            )
        }
        // Révision (HEAD par défaut) → index.
        (true, [] | [_]) => {
            let index = worktree::read_index(git)?;
            let old = match revs.first() {
                Some(rev) => Some(tree_of(git, rev)?),
                None => tree_of(git, "HEAD").ok(),
            };
            (old, worktree::tree_of_index(git, &index, false)?)
        }
        _ => {
            return Err(ExecError::Fail(
                "git diff: at most two revisions (one with --staged)".to_string(),
            ))
        }
    };
    let changes = diff::tree_changes(git, old, Some(new), &opts.paths)?;
    let mut out = String::new();
    diff::render(git, &changes, &opts, &mut out)?;
    Ok(out)
}

fn is_tree_spec(git: &Git, spec: &str) -> bool {
    match spec.split_once("...").or_else(|| spec.split_once("..")) {
        Some((a, b)) => [a, b]
            .iter()
            .all(|s| s.is_empty() || tree_of(git, s).is_ok()),
        None => tree_of(git, spec).is_ok(),
    }
}

/// Arbres d'une plage : `a..b` compare a à b ; `a...b` compare la base
/// commune de a et b à b. Un côté vide vaut `HEAD`.
fn range_trees(git: &Git, range: &str) -> Result<(gix::ObjectId, gix::ObjectId), ExecError> {
    let side = |s: &str| {
        if s.is_empty() {
            "HEAD".to_string()
        } else {
            s.to_string()
        }
    };
    if let Some((a, b)) = range.split_once("...") {
        let (a, b) = (side(a), side(b));
        let ca = rev::resolve_commit(&git.repo, &a)?;
        let cb = rev::resolve_commit(&git.repo, &b)?;
        let base = git
            .repo
            .repo
            .merge_base(ca, cb)
            .ok()
            .flatten()
            .ok_or_else(|| ExecError::Fail(format!("git diff: no merge base for '{range}'")))?;
        return Ok((tree_of(git, &base.to_string())?, tree_of(git, &b)?));
    }
    let (a, b) = range.split_once("..").unwrap_or((range, ""));
    Ok((tree_of(git, &side(a))?, tree_of(git, &side(b))?))
}

/// Arbre désigné par une révision (commit ou arbre).
fn tree_of(git: &Git, spec: &str) -> Result<gix::ObjectId, ExecError> {
    let id = rev::resolve(&git.repo, spec)?;
    git.repo
        .repo
        .find_object(id)
        .ok()
        .and_then(|obj| obj.peel_to_tree().ok())
        .map(|tree| tree.id)
        .ok_or_else(|| ExecError::Fail(format!("git diff: '{spec}' is not a commit or tree")))
}
