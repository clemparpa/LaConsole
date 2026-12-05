//! `git branch` et `git tag`, en liste seulement (D6.7, D6.8) : créer,
//! supprimer, renommer ou déplacer une référence est refusé.
//!
//! `branch` : `-a`, `-r`, `-v`, `-vv`, `--show-current`, `--contains [rév]`,
//! `--merged [rév]`, `-l`/`--list [motif…]`. `tag` : `-l`/`--list
//! [motif…]`, `--contains [rév]`.

use super::fmt::{short_id, CommitView};
use super::{rev, status, unsupported, Git};
use crate::commands::ExecError;

fn read_only(sub: &str) -> ExecError {
    ExecError::Denied(format!(
        "git {sub}: only listing is accepted (creating, deleting, renaming or moving a reference is refused)"
    ))
}

/// Options communes de filtrage.
#[derive(Default)]
struct Filter {
    patterns: Vec<globset::GlobMatcher>,
    contains: Option<gix::ObjectId>,
    merged: Option<gix::ObjectId>,
}

impl Filter {
    fn keeps(&self, git: &Git, short: &str, tip: Option<gix::ObjectId>) -> bool {
        if !self.patterns.is_empty() && !self.patterns.iter().any(|p| p.is_match(short)) {
            return false;
        }
        if let Some(rev) = self.contains {
            if !tip.is_some_and(|t| is_ancestor(git, rev, t)) {
                return false;
            }
        }
        if let Some(rev) = self.merged {
            if !tip.is_some_and(|t| is_ancestor(git, t, rev)) {
                return false;
            }
        }
        true
    }
}

/// Vrai si `ancestor` est accessible depuis `tip`.
fn is_ancestor(git: &Git, ancestor: gix::ObjectId, tip: gix::ObjectId) -> bool {
    ancestor == tip
        || git
            .repo
            .repo
            .merge_base(ancestor, tip)
            .ok()
            .flatten()
            .is_some_and(|base| base.detach() == ancestor)
}

fn glob(sub: &str, pattern: &str) -> Result<globset::GlobMatcher, ExecError> {
    globset::Glob::new(pattern)
        .map(|g| g.compile_matcher())
        .map_err(|err| ExecError::Fail(format!("git {sub}: invalid pattern '{pattern}': {err}")))
}

/// Lit `--contains [rév]` / `--merged [rév]` : la révision est facultative
/// (`HEAD`) ; un argument suivant qui n'est pas une révision n'est pas pris.
fn optional_rev(git: &Git, args: &[&str], idx: &mut usize) -> Result<gix::ObjectId, ExecError> {
    if let Some(next) = args.get(*idx) {
        if !next.starts_with('-') {
            if let Ok(id) = rev::resolve_commit(&git.repo, next) {
                *idx += 1;
                return Ok(id);
            }
        }
    }
    rev::resolve_commit(&git.repo, "HEAD")
}

/// Une référence listée.
struct RefEntry {
    /// Nom court (sans l'espace `refs/heads/`…).
    short: String,
    /// Commit désigné.
    tip: Option<gix::ObjectId>,
    /// Cible d'une référence symbolique (nom court).
    symbolic: Option<String>,
}

/// Ligne de `git branch`.
struct Row {
    current: bool,
    name: String,
    tip: Option<gix::ObjectId>,
    symbolic: Option<String>,
    /// Branche locale (pour sa branche amont).
    local: Option<String>,
}

/// Références d'un espace (`refs/heads/`…), triées par nom.
fn list_refs(git: &Git, prefix: &str) -> Result<Vec<RefEntry>, ExecError> {
    let fail =
        |err: &dyn std::fmt::Display| ExecError::Fail(format!("git: {}", git.repo.scrub(err)));
    let platform = git.repo.repo.references().map_err(|e| fail(&e))?;
    let iter = platform.prefixed(prefix).map_err(|e| fail(&e))?;
    let mut out = Vec::new();
    for reference in iter {
        let Ok(mut reference) = reference else {
            continue;
        };
        let full = reference.name().as_bstr().to_string();
        let short = full.strip_prefix(prefix).unwrap_or(&full).to_string();
        let symbolic = match reference.target() {
            gix::refs::TargetRef::Symbolic(name) => Some(name.shorten().to_string()),
            gix::refs::TargetRef::Object(_) => None,
        };
        let tip = reference
            .peel_to_id()
            .ok()
            .and_then(|id| id.object().ok())
            .and_then(|o| o.peel_to_commit().ok())
            .map(|c| c.id);
        out.push(RefEntry {
            short,
            tip,
            symbolic,
        });
    }
    out.sort_by(|a, b| a.short.cmp(&b.short));
    Ok(out)
}

pub(super) fn branch(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let (mut local, mut remote, mut verbose, mut show_current) = (true, false, 0, false);
    let mut filter = Filter::default();
    let mut listing = false;
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx];
        idx += 1;
        match arg {
            "-a" | "--all" => remote = true,
            "-r" | "--remotes" => {
                remote = true;
                local = false;
            }
            "-v" | "--verbose" => verbose += 1,
            "-vv" => verbose += 2,
            "--show-current" => show_current = true,
            "-l" | "--list" => listing = true,
            "--contains" => filter.contains = Some(optional_rev(git, args, &mut idx)?),
            "--merged" => filter.merged = Some(optional_rev(git, args, &mut idx)?),
            "--no-color" => {}
            "-d" | "-D" | "-m" | "-M" | "-c" | "-C" | "-f" | "--force" | "--delete" | "--move"
            | "--copy" | "-u" | "--set-upstream-to" | "--unset-upstream" | "--edit-description"
            | "-t" | "--track" | "--no-track" => return Err(read_only("branch")),
            _ if arg.starts_with("--set-upstream-to=") || arg.starts_with("--track=") => {
                return Err(read_only("branch"))
            }
            _ if arg.starts_with('-') => return Err(unsupported("branch", arg)),
            _ if listing => filter.patterns.push(glob("branch", arg)?),
            _ => return Err(read_only("branch")),
        }
    }
    let current = git.repo.repo.head_name().ok().flatten();
    if show_current {
        return Ok(current
            .map(|n| format!("{}\n", n.shorten()))
            .unwrap_or_default());
    }
    let current_short = current.as_ref().map(|n| n.shorten().to_string());
    let head = git.repo.repo.head_id().ok().map(|id| id.detach());
    let mut rows: Vec<Row> = Vec::new();
    if current_short.is_none() {
        if let Some(head) = head {
            if filter.patterns.is_empty() && filter.keeps(git, "HEAD", Some(head)) {
                rows.push(Row {
                    current: true,
                    name: format!("(HEAD detached at {})", short_id(&git.repo, head)),
                    tip: Some(head),
                    symbolic: None,
                    local: None,
                });
            }
        }
    }
    if local {
        for entry in list_refs(git, "refs/heads/")? {
            if filter.keeps(git, &entry.short, entry.tip) {
                rows.push(Row {
                    current: current_short.as_deref() == Some(entry.short.as_str()),
                    name: entry.short.clone(),
                    tip: entry.tip,
                    symbolic: None,
                    local: Some(entry.short),
                });
            }
        }
    }
    if remote {
        let shown_prefix = if local { "remotes/" } else { "" };
        for entry in list_refs(git, "refs/remotes/")? {
            if filter.keeps(git, &entry.short, entry.tip) {
                rows.push(Row {
                    current: false,
                    name: format!("{shown_prefix}{}", entry.short),
                    tip: entry.tip,
                    symbolic: entry
                        .symbolic
                        .map(|s| s.strip_prefix("remotes/").unwrap_or(&s).to_string()),
                    local: None,
                });
            }
        }
    }
    let width = rows
        .iter()
        .map(|r| r.name.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for row in rows {
        let Row {
            current,
            name,
            tip,
            symbolic,
            local: local_name,
        } = row;
        out.push_str(if current { "* " } else { "  " });
        if let Some(target) = symbolic {
            if verbose > 0 {
                out.push_str(&format!("{name:<width$} -> {target}\n"));
            } else {
                out.push_str(&format!("{name} -> {target}\n"));
            }
            continue;
        }
        if verbose == 0 {
            out.push_str(&name);
            out.push('\n');
            continue;
        }
        out.push_str(&format!("{name:<width$}"));
        if let Some(tip) = tip {
            let view = CommitView::load(&git.repo, tip)?;
            out.push_str(&format!(" {} ", view.short));
            if let Some(up) = local_name.and_then(|n| status::upstream(git, &n, tip)) {
                let counts = match up.counts {
                    None => Some("gone".to_string()),
                    Some((0, 0)) => None,
                    Some((a, 0)) => Some(format!("ahead {a}")),
                    Some((0, b)) => Some(format!("behind {b}")),
                    Some((a, b)) => Some(format!("ahead {a}, behind {b}")),
                };
                match (verbose > 1, counts) {
                    (true, Some(c)) => out.push_str(&format!("[{}: {c}] ", up.name)),
                    (true, None) => out.push_str(&format!("[{}] ", up.name)),
                    (false, Some(c)) => out.push_str(&format!("[{c}] ")),
                    (false, None) => {}
                }
            }
            out.push_str(&view.subject());
        }
        out.push('\n');
    }
    Ok(out)
}

pub(super) fn tag(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let mut filter = Filter::default();
    let mut listing = false;
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx];
        idx += 1;
        match arg {
            "-l" | "--list" => listing = true,
            "--contains" => filter.contains = Some(optional_rev(git, args, &mut idx)?),
            "--no-color" => {}
            "-a" | "-s" | "-u" | "-d" | "-f" | "-m" | "-F" | "--delete" | "--force"
            | "--annotate" | "--sign" => return Err(read_only("tag")),
            _ if arg.starts_with('-') => return Err(unsupported("tag", arg)),
            _ if listing => filter.patterns.push(glob("tag", arg)?),
            _ => return Err(read_only("tag")),
        }
    }
    let mut out = String::new();
    for entry in list_refs(git, "refs/tags/")? {
        if filter.keeps(git, &entry.short, entry.tip) {
            out.push_str(&entry.short);
            out.push('\n');
        }
    }
    Ok(out)
}
