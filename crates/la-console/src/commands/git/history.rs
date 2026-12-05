//! `git rev-list --count`, `git merge-base` et `git describe` (D6.7).
//!
//! `rev-list` : `--count` obligatoire, révisions et plages comme `log`,
//! `--all`, `--no-merges`, `--first-parent`, `-- chemin`. `merge-base` :
//! deux révisions. `describe` : `--tags`, `--always`, `--long`,
//! `--abbrev=0`, `--first-parent`, `--exact-match`, `[rév…]`.

use super::fmt::CommitView;
use super::{log, paths, rev, unsupported, Git};
use crate::commands::ExecError;

pub(super) fn rev_list(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let repo = &git.repo;
    let (mut count, mut all, mut no_merges, mut first_parent) = (false, false, false, false);
    let mut revs = Vec::new();
    let mut raw_paths = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx];
        idx += 1;
        match arg {
            "--" => {
                raw_paths.extend(args[idx..].iter().map(|p| p.to_string()));
                break;
            }
            "--count" => count = true,
            "--all" => all = true,
            "--no-merges" => no_merges = true,
            "--first-parent" => first_parent = true,
            _ if arg.starts_with('-') => return Err(unsupported("rev-list", arg)),
            _ if log::is_revision_or_range(repo, arg) => revs.push(arg.to_string()),
            _ if paths::exists_in_worktree(repo, arg) => raw_paths.push(arg.to_string()),
            _ => {
                return Err(ExecError::Fail(format!(
                    "git rev-list: unknown revision or path '{arg}'"
                )))
            }
        }
    }
    if !count {
        return Err(ExecError::Fail(
            "git rev-list: only the --count form is accepted (use git log to list commits)"
                .to_string(),
        ));
    }
    if revs.is_empty() && !all {
        return Err(ExecError::Fail(
            "git rev-list: a revision is needed (e.g. HEAD)".to_string(),
        ));
    }
    let specs = paths::normalize_all(&raw_paths)?;
    let (tips, hidden) = log::tips_and_hidden(repo, &revs, all, "rev-list")?;
    let mut walk = repo.repo.rev_walk(tips).with_hidden(hidden);
    if first_parent {
        walk = walk.first_parent_only();
    }
    let walk = walk
        .all()
        .map_err(|err| ExecError::Fail(format!("git rev-list: {}", repo.scrub(err))))?;
    let mut total = 0usize;
    for info in walk {
        git.budget.check("git rev-list")?;
        let info =
            info.map_err(|err| ExecError::Fail(format!("git rev-list: {}", repo.scrub(err))))?;
        let merge = info.parent_ids.len() > 1;
        if no_merges && merge {
            continue;
        }
        if !specs.is_empty() && !paths::touches(repo, &CommitView::load(repo, info.id)?, &specs)? {
            continue;
        }
        total += 1;
    }
    Ok(format!("{total}\n"))
}

pub(super) fn merge_base(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    if let Some(opt) = args.iter().find(|a| a.starts_with('-')) {
        return Err(unsupported("merge-base", opt));
    }
    let [a, b] = args else {
        return Err(ExecError::Fail(
            "git merge-base: exactly two revisions are needed".to_string(),
        ));
    };
    let a = rev::resolve_commit(&git.repo, a)?;
    let b = rev::resolve_commit(&git.repo, b)?;
    match git.repo.repo.merge_base(a, b) {
        Ok(Some(base)) => Ok(format!("{}\n", base.detach())),
        Ok(None) => Err(ExecError::Fail(
            "git merge-base: no common ancestor".to_string(),
        )),
        Err(err) => Err(ExecError::Fail(format!(
            "git merge-base: {}",
            git.repo.scrub(err)
        ))),
    }
}

pub(super) fn describe(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    use gix::commit::describe::SelectRef;
    let repo = &git.repo;
    let mut select = SelectRef::AnnotatedTags;
    let (mut always, mut long, mut name_only, mut first_parent, mut exact) =
        (false, false, false, false, false);
    let mut operands = Vec::new();
    for &arg in args {
        match arg {
            "--tags" => select = SelectRef::AllTags,
            "--always" => always = true,
            "--long" => long = true,
            "--abbrev=0" => name_only = true,
            "--first-parent" => first_parent = true,
            "--exact-match" => exact = true,
            _ if arg.starts_with('-') => return Err(unsupported("describe", arg)),
            _ => operands.push(arg),
        }
    }
    if operands.is_empty() {
        operands.push("HEAD");
    }
    let mut out = String::new();
    for spec in operands {
        git.budget.check("git describe")?;
        let id = rev::resolve_commit(repo, spec)?;
        let commit = repo
            .repo
            .find_commit(id)
            .map_err(|err| ExecError::Fail(format!("git describe: {}", repo.scrub(err))))?;
        let resolution = commit
            .describe()
            .names(select)
            .traverse_first_parent(first_parent)
            .try_resolve()
            .map_err(|err| ExecError::Fail(format!("git describe: {}", repo.scrub(err))))?;
        let format = resolution
            .map(|r| r.format())
            .transpose()
            .map_err(|err| ExecError::Fail(format!("git describe: {}", repo.scrub(err))))?;
        let line = match format {
            Some(mut f) if f.name.is_some() => {
                if exact && !f.is_exact_match() {
                    return Err(ExecError::Fail(format!(
                        "git describe: no tag exactly matches '{id}'"
                    )));
                }
                if name_only {
                    f.name.map(|n| n.to_string()).unwrap_or_default()
                } else {
                    f.long(long);
                    f.to_string()
                }
            }
            _ if always && !exact => super::fmt::short_id(repo, id),
            _ => {
                return Err(ExecError::Fail(format!(
                    "git describe: no tag can describe '{id}' (try --tags or --always)"
                )))
            }
        };
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}
