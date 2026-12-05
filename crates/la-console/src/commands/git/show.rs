//! `git show` (D6.8) : `[rév…]` (commit avec son diff, tag annoté, arbre),
//! `rév:chemin` (contenu d'un fichier ou liste d'un dossier), `-s`,
//! `--stat`, `--name-only`, `--name-status`, `--format`, `--oneline`,
//! `-- chemin`. `rév:<fichier sensible>` est refusé (D6.10).

use gix::bstr::ByteSlice;

use super::diff::{self, DiffOpts};
use super::fmt::{render, CommitView, Decorations, Format};
use super::{paths, rev, unsupported, Git};
use crate::commands::ExecError;

pub(super) fn run(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let mut diff = DiffOpts::default();
    let mut no_patch = false;
    let mut format = Format::Medium;
    let mut operands = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx];
        idx += 1;
        if arg == "--" {
            diff.paths = paths::normalize_all(
                &args[idx..]
                    .iter()
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>(),
            )?;
            break;
        }
        if diff.parse_arg(arg)? {
            continue;
        }
        match arg {
            "-s" | "--no-patch" => no_patch = true,
            "--oneline" => format = Format::Oneline,
            "--pretty" => format = Format::Medium,
            "--no-color" | "--no-decorate" => {}
            _ if arg.starts_with("--format=") => {
                format = Format::parse(&arg["--format=".len()..], true)?
            }
            _ if arg.starts_with("--pretty=") => {
                format = Format::parse(&arg["--pretty=".len()..], false)?
            }
            _ if arg.starts_with('-') => return Err(unsupported("show", arg)),
            _ => operands.push(arg),
        }
    }
    if no_patch {
        diff = DiffOpts {
            paths: diff.paths,
            ..DiffOpts::default()
        };
    } else if !diff.any() {
        diff.patch = true;
    }
    if operands.is_empty() {
        operands.push("HEAD");
    }
    let refs = if format.wants_refs() {
        Some(Decorations::load(&git.repo)?)
    } else {
        None
    };
    let mut out = String::new();
    for (idx, operand) in operands.iter().enumerate() {
        if let Some((spec, path)) = operand.split_once(':') {
            show_path(git, spec, path, &mut out)?;
        } else {
            show_object(
                git,
                operand,
                &format,
                refs.as_ref(),
                &diff,
                idx == 0,
                &mut out,
            )?;
        }
    }
    Ok(out)
}

fn fail(git: &Git, err: impl std::fmt::Display) -> ExecError {
    ExecError::Fail(format!("git show: {}", git.repo.scrub(err)))
}

fn show_object(
    git: &Git,
    spec: &str,
    format: &Format,
    refs: Option<&Decorations>,
    diff: &DiffOpts,
    first: bool,
    out: &mut String,
) -> Result<(), ExecError> {
    let id = rev::resolve(&git.repo, spec)?;
    let object = git.repo.repo.find_object(id).map_err(|e| fail(git, e))?;
    match object.kind {
        gix::object::Kind::Commit => show_commit(git, id, format, refs, diff, first, out),
        gix::object::Kind::Tag => {
            let tag = object.into_tag();
            let decoded = tag.decode().map_err(|e| fail(git, e))?;
            out.push_str(&format!("tag {}\n", decoded.name.to_str_lossy()));
            if let Some(tagger) = decoded.tagger().ok().flatten() {
                let time = tagger.time().unwrap_or_default();
                out.push_str(&format!(
                    "Tagger: {} <{}>\nDate:   {}\n",
                    tagger.name.trim().to_str_lossy(),
                    tagger.email.trim().to_str_lossy(),
                    time.format(gix::date::time::format::DEFAULT)
                        .unwrap_or_default()
                ));
            }
            out.push('\n');
            out.push_str(decoded.message.to_str_lossy().trim_end());
            out.push_str("\n\n");
            let target = decoded.target();
            let kind = git
                .repo
                .repo
                .find_header(target)
                .map_err(|e| fail(git, e))?
                .kind();
            if kind == gix::object::Kind::Commit {
                show_commit(git, target, format, refs, diff, true, out)?;
            }
            Ok(())
        }
        gix::object::Kind::Tree => {
            out.push_str(&format!("tree {spec}\n\n"));
            list_tree(git, id, out)
        }
        gix::object::Kind::Blob => Err(ExecError::Fail(format!(
            "git show: '{spec}' is a file content; use <rev>:<path>"
        ))),
    }
}

fn show_commit(
    git: &Git,
    id: gix::ObjectId,
    format: &Format,
    refs: Option<&Decorations>,
    diff: &DiffOpts,
    first: bool,
    out: &mut String,
) -> Result<(), ExecError> {
    let view = CommitView::load(&git.repo, id)?;
    render(out, &view, format, refs, first);
    if diff.any() && view.parents.len() <= 1 {
        let parent = view
            .parents
            .first()
            .map(|p| super::log::parent_tree(&git.repo, *p))
            .transpose()?;
        let changes = diff::tree_changes(git, parent, Some(view.tree), &diff.paths)?;
        out.push_str(super::log::separator(format, diff));
        diff::render(git, &changes, diff, out)?;
    }
    Ok(())
}

/// `rév:chemin` : contenu d'un fichier, ou liste d'un dossier.
fn show_path(git: &Git, spec: &str, path: &str, out: &mut String) -> Result<(), ExecError> {
    if spec.is_empty() && path.starts_with('/') {
        return Err(ExecError::Fail(
            "git show: ':/<text>' (search in commit messages) not supported; use git log --grep=<text>".to_string(),
        ));
    }
    if spec.is_empty() {
        return Err(ExecError::Fail(
            "git show: ':<path>' (index) not supported; use <rev>:<path>".to_string(),
        ));
    }
    let commit = rev::resolve_commit(&git.repo, spec)?;
    let normalized = paths::normalize_all(&[path.to_string()])?;
    let tree_id = git
        .repo
        .repo
        .find_commit(commit)
        .and_then(|c| c.tree_id().map(|id| id.detach()))
        .map_err(|e| fail(git, e))?;
    let Some(rel) = normalized.first() else {
        out.push_str(&format!("tree {spec}:\n\n"));
        return list_tree(git, tree_id, out);
    };
    let tree = git.repo.repo.find_tree(tree_id).map_err(|e| fail(git, e))?;
    let entry = tree
        .lookup_entry_by_path(rel)
        .map_err(|e| fail(git, e))?
        .ok_or_else(|| {
            ExecError::Fail(format!("git show: path '{rel}' does not exist in '{spec}'"))
        })?;
    let mode = entry.mode();
    if git.sensibles.is_sensitive(rel, mode.is_tree()) {
        return Err(ExecError::Denied(format!(
            "git show: sensitive file: {rel} (content never shown)"
        )));
    }
    if mode.is_tree() {
        out.push_str(&format!("tree {spec}:{path}\n\n"));
        return list_tree(git, entry.object_id(), out);
    }
    if mode.is_commit() {
        out.push_str(&format!("Subproject commit {}\n", entry.object_id()));
        return Ok(());
    }
    let id = entry.object_id();
    let size = git
        .repo
        .repo
        .find_header(id)
        .map_err(|e| fail(git, e))?
        .size();
    if size > git.budget.max_blob as u64 {
        return Err(ExecError::Limit(format!(
            "git show: {rel}: file over the read bound ({} bytes)",
            git.budget.max_blob
        )));
    }
    let data = git
        .repo
        .repo
        .find_blob(id)
        .map_err(|e| fail(git, e))?
        .detach()
        .data;
    if data.contains(&0) {
        return Err(ExecError::Fail(format!("git show: {rel}: binary file")));
    }
    out.push_str(&data.to_str_lossy());
    Ok(())
}

/// Liste d'un arbre comme `git show <arbre>` : noms, `/` après un dossier.
fn list_tree(git: &Git, id: gix::ObjectId, out: &mut String) -> Result<(), ExecError> {
    let tree = git.repo.repo.find_tree(id).map_err(|e| fail(git, e))?;
    for entry in tree.iter() {
        let entry = entry.map_err(|e| fail(git, e))?;
        out.push_str(&diff::quote_path(&entry.filename().to_str_lossy()));
        if entry.mode().is_tree() {
            out.push('/');
        }
        out.push('\n');
    }
    Ok(())
}
