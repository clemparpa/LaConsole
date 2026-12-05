//! `git log` (D6.8) : révisions et plages (`a..b`, `a...b`, `^a`), `--all`,
//! `-n`, `--oneline`, `--pretty`, `--format`, `--author`, `--grep`,
//! `--since`, `--until`, `--no-merges`, `--first-parent`, `--reverse`,
//! `-- chemin`. Par défaut 200 commits au plus, `-n` borné (D6.14).

use super::diff::{self, DiffOpts};
use super::fmt::{render, CommitView, Decorations, Format};
use super::repo::Repo;
use super::{paths, rev, unsupported, Git};
use crate::commands::ExecError;

/// Nombre de commits affichés sans `-n` (D6.14).
pub(super) const DEFAULT_MAX_COMMITS: usize = 200;
/// Borne haute de `-n` (D6.14).
pub(super) const MAX_COMMITS: usize = 10_000;

struct Opts {
    max: Option<usize>,
    format: Format,
    authors: Vec<regex::Regex>,
    greps: Vec<regex::Regex>,
    since: Option<i64>,
    until: Option<i64>,
    no_merges: bool,
    first_parent: bool,
    reverse: bool,
    all: bool,
    revs: Vec<String>,
    paths: Vec<String>,
    diff: DiffOpts,
    pickaxe: Option<diff::Pickaxe>,
    follow: bool,
}

pub(super) fn run(git: &Git, args: &[&str]) -> Result<(String, String), ExecError> {
    let (repo, budget) = (&git.repo, &git.budget);
    let opts = parse(repo, args)?;
    let (tips, hidden) = tips_and_hidden(repo, &opts.revs, opts.all, "log")?;
    let refs = if opts.format.wants_refs() {
        Some(Decorations::load(repo)?)
    } else {
        None
    };
    let limit = opts.max.unwrap_or(DEFAULT_MAX_COMMITS);
    let mut walk = repo.repo.rev_walk(tips).with_hidden(hidden).sorting(
        gix::revision::walk::Sorting::ByCommitTime(
            gix::traverse::commit::simple::CommitTimeOrder::NewestFirst,
        ),
    );
    if opts.first_parent {
        walk = walk.first_parent_only();
    }
    let walk = walk
        .all()
        .map_err(|err| ExecError::Fail(format!("git log: {}", repo.scrub(err))))?;

    // `--follow` : chemin suivi, qui change à chaque renommage rencontré.
    let mut followed = opts.paths.first().cloned().filter(|_| opts.follow);
    // Commit retenu, chemins de son diff, et changements déjà filtrés par
    // `-S`/`-G` (seuls affichés, comme dans git).
    let mut selected: Vec<(CommitView, Vec<String>, Option<Vec<diff::FileChange>>)> = Vec::new();
    let mut more = false;
    for info in walk {
        budget.check("git log")?;
        let info = info.map_err(|err| ExecError::Fail(format!("git log: {}", repo.scrub(err))))?;
        let view = CommitView::load(repo, info.id)?;
        let diff_paths = opts.diff.paths.clone();
        // `--follow` : le changement du fichier suivi, renommage compris.
        let mut followed_change = None;
        if let Some(current) = followed.clone() {
            // Avant tout autre filtre : un renommage compte même dans un
            // commit qui ne sera pas affiché.
            if view.parents.len() > 1
                || !paths::touches(repo, &view, std::slice::from_ref(&current))?
            {
                continue;
            }
            let changes = commit_changes(git, &view, &[])?;
            let Some(hit) = changes.iter().find(|fc| fc.path() == current) else {
                continue;
            };
            if let (diff::Status::Renamed(_), Some(old)) = (hit.status, &hit.old) {
                followed = Some(old.path.clone());
            }
            followed_change = Some(vec![hit.clone()]);
        }
        if opts.no_merges && view.parents.len() > 1 {
            continue;
        }
        let ctime = view.committer.time.seconds;
        if opts.since.is_some_and(|s| ctime < s) || opts.until.is_some_and(|u| ctime > u) {
            continue;
        }
        let who = format!("{} <{}>", view.author.name, view.author.email);
        if !opts.authors.is_empty() && !opts.authors.iter().any(|r| r.is_match(&who)) {
            continue;
        }
        if !opts.greps.is_empty() && !opts.greps.iter().any(|r| r.is_match(&view.message)) {
            continue;
        }
        if !opts.follow && !opts.paths.is_empty() && !paths::touches(repo, &view, &opts.paths)? {
            continue;
        }
        let mut matching = followed_change;
        if let Some(pickaxe) = &opts.pickaxe {
            if view.parents.len() > 1 {
                continue;
            }
            let changes = match matching.take() {
                Some(changes) => changes,
                None => commit_changes(git, &view, &diff_paths)?,
            };
            let kept = diff::pickaxe_filter(git, changes, pickaxe)?;
            if kept.is_empty() {
                continue;
            }
            matching = Some(kept);
        }
        if selected.len() == limit {
            more = true;
            break;
        }
        selected.push((view, diff_paths, matching));
    }
    if opts.reverse {
        selected.reverse();
    }
    let mut out = String::new();
    for (idx, (view, diff_paths, matching)) in selected.into_iter().enumerate() {
        render(&mut out, &view, &opts.format, refs.as_ref(), idx == 0);
        if opts.diff.any() && view.parents.len() <= 1 {
            budget.check("git log")?;
            let changes = match matching {
                Some(changes) => changes,
                None => commit_changes(git, &view, &diff_paths)?,
            };
            out.push_str(separator(&opts.format, &opts.diff));
            diff::render(git, &changes, &opts.diff, &mut out)?;
        }
        if out.len() > budget.max_output {
            break;
        }
    }
    let notice = if more && opts.max.is_none() {
        format!(
            "git log: limited to {DEFAULT_MAX_COMMITS} commits (use -n N, at most {MAX_COMMITS})\n"
        )
    } else {
        String::new()
    };
    Ok((out, notice))
}

/// Changements d'un commit par rapport à son premier parent (à l'arbre
/// vide pour un commit racine).
fn commit_changes(
    git: &Git,
    view: &CommitView,
    specs: &[String],
) -> Result<Vec<diff::FileChange>, ExecError> {
    let parent = view
        .parents
        .first()
        .map(|p| parent_tree(&git.repo, *p))
        .transpose()?;
    diff::tree_changes(git, parent, Some(view.tree), specs)
}

/// Arbre d'un commit parent.
pub(super) fn parent_tree(repo: &Repo, parent: gix::ObjectId) -> Result<gix::ObjectId, ExecError> {
    repo.repo
        .find_commit(parent)
        .and_then(|c| c.tree_id().map(|id| id.detach()))
        .map_err(|err| ExecError::Fail(format!("git: {}", repo.scrub(err))))
}

/// Ce qui sépare l'en-tête d'un commit de son diff, comme git.
pub(super) fn separator(format: &Format, diff: &DiffOpts) -> &'static str {
    let both = diff.stat && diff.patch && !diff.name_only && !diff.name_status;
    match format {
        Format::Medium if both => "---\n",
        Format::Medium => "\n",
        Format::Oneline | Format::PrettyOneline if both => "---\n",
        Format::Oneline | Format::PrettyOneline => "",
        Format::Template { .. } => "\n",
    }
}

fn parse(repo: &Repo, args: &[&str]) -> Result<Opts, ExecError> {
    let mut opts = Opts {
        max: None,
        format: Format::Medium,
        authors: Vec::new(),
        greps: Vec::new(),
        since: None,
        until: None,
        no_merges: false,
        first_parent: false,
        reverse: false,
        all: false,
        revs: Vec::new(),
        paths: Vec::new(),
        diff: DiffOpts::default(),
        pickaxe: None,
        follow: false,
    };
    let mut idx = 0;
    let mut operands = Vec::new();
    while idx < args.len() {
        let arg = args[idx];
        idx += 1;
        // Valeur d'une option : `--opt=valeur` ou `--opt valeur`.
        let mut value = |name: &str| -> Result<Option<String>, ExecError> {
            if let Some(v) = arg.strip_prefix(&format!("{name}=")) {
                return Ok(Some(v.to_string()));
            }
            if arg == name {
                let v = args
                    .get(idx)
                    .ok_or_else(|| ExecError::Fail(format!("git log: {name} needs a value")))?;
                idx += 1;
                return Ok(Some(v.to_string()));
            }
            Ok(None)
        };
        if arg == "--" {
            opts.paths.extend(args[idx..].iter().map(|p| p.to_string()));
            break;
        }
        if opts.diff.parse_arg(arg)? {
            continue;
        }
        if let Some(n) = value("-n")?.or(value("--max-count")?) {
            opts.max = Some(parse_count(&n)?);
        } else if let Some(n) = arg.strip_prefix("-n").filter(|n| !n.is_empty()) {
            opts.max = Some(parse_count(n)?);
        } else if let Some(n) = arg
            .strip_prefix('-')
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            opts.max = Some(parse_count(n)?);
        } else if let Some(v) = value("-S")? {
            opts.pickaxe = Some(pickaxe_count(&v)?);
        } else if let Some(v) = arg.strip_prefix("-S").filter(|v| !v.is_empty()) {
            opts.pickaxe = Some(pickaxe_count(v)?);
        } else if let Some(v) = value("-G")? {
            opts.pickaxe = Some(diff::Pickaxe::Lines(regex(&v)?));
        } else if let Some(v) = arg.strip_prefix("-G").filter(|v| !v.is_empty()) {
            opts.pickaxe = Some(diff::Pickaxe::Lines(regex(v)?));
        } else if let Some(v) = value("--author")? {
            opts.authors.push(regex(&v)?);
        } else if let Some(v) = value("--grep")? {
            opts.greps.push(regex(&v)?);
        } else if let Some(v) = value("--since")?.or(value("--after")?) {
            opts.since = Some(date(&v)?);
        } else if let Some(v) = value("--until")?.or(value("--before")?) {
            opts.until = Some(date(&v)?);
        } else if let Some(v) = arg.strip_prefix("--format=") {
            opts.format = Format::parse(v, true)?;
        } else if let Some(v) = arg.strip_prefix("--pretty=") {
            opts.format = Format::parse(v, false)?;
        } else {
            match arg {
                "--pretty" => opts.format = Format::Medium,
                "--oneline" => opts.format = Format::Oneline,
                "--no-merges" => opts.no_merges = true,
                "--first-parent" => opts.first_parent = true,
                "--reverse" => opts.reverse = true,
                "--all" => opts.all = true,
                "--follow" => opts.follow = true,
                "--no-color" | "--no-decorate" => {}
                _ if arg.starts_with('-') && !arg.starts_with("^") => {
                    return Err(unsupported("log", arg))
                }
                _ => operands.push(arg),
            }
        }
    }
    // Sans `--`, un opérande qui n'est pas une révision mais un chemin
    // existant est un chemin, comme dans git.
    for operand in operands {
        if is_revision_or_range(repo, operand) {
            opts.revs.push(operand.to_string());
        } else if paths::exists_in_worktree(repo, operand) {
            opts.paths.push(operand.to_string());
        } else {
            for part in range_parts(operand) {
                rev::resolve(repo, part)?;
            }
            return Err(ExecError::Fail(format!(
                "git log: unknown revision or path '{operand}'"
            )));
        }
    }
    opts.paths = paths::normalize_all(&opts.paths)?;
    opts.diff.paths = opts.paths.clone();
    if opts.follow && opts.paths.len() != 1 {
        return Err(ExecError::Fail(
            "git log: --follow needs exactly one path".to_string(),
        ));
    }
    Ok(opts)
}

fn pickaxe_count(text: &str) -> Result<diff::Pickaxe, ExecError> {
    if text.is_empty() {
        return Err(ExecError::Fail(
            "git log: -S needs a non-empty text".to_string(),
        ));
    }
    Ok(diff::Pickaxe::Count(text.to_string()))
}

fn parse_count(n: &str) -> Result<usize, ExecError> {
    let n: usize = n
        .parse()
        .map_err(|_| ExecError::Fail(format!("git log: invalid count '{n}'")))?;
    if n > MAX_COMMITS {
        return Err(ExecError::Limit(format!(
            "git log: -n {n} is over the limit ({MAX_COMMITS})"
        )));
    }
    Ok(n)
}

fn regex(pattern: &str) -> Result<regex::Regex, ExecError> {
    regex::RegexBuilder::new(pattern)
        .size_limit(1 << 20)
        .build()
        .map_err(|err| ExecError::Fail(format!("git log: invalid pattern '{pattern}': {err}")))
}

fn date(value: &str) -> Result<i64, ExecError> {
    let now = gix::date::ZonedDateTime::now();
    gix::date::parse(value, Some(now))
        .map(|t| t.seconds)
        .map_err(|_| ExecError::Fail(format!("git log: invalid date '{value}'")))
}

/// Côtés d'une plage (`a..b`, `a...b`) ou la révision seule ; un côté vide
/// vaut `HEAD`.
pub(super) fn range_parts(spec: &str) -> Vec<&str> {
    fn side(s: &str) -> &str {
        if s.is_empty() {
            "HEAD"
        } else {
            s
        }
    }
    let spec = spec.strip_prefix('^').unwrap_or(spec);
    if let Some((a, b)) = spec.split_once("...") {
        vec![side(a), side(b)]
    } else if let Some((a, b)) = spec.split_once("..") {
        vec![side(a), side(b)]
    } else {
        vec![spec]
    }
}

pub(super) fn is_revision_or_range(repo: &Repo, spec: &str) -> bool {
    range_parts(spec)
        .iter()
        .all(|part| rev::resolve_commit(repo, part).is_ok())
}

/// Commits de départ et commits cachés d'une liste de révisions et de
/// plages (`a..b`, `a...b`, `^a`), plus toutes les références avec `--all`.
pub(super) fn tips_and_hidden(
    repo: &Repo,
    revs: &[String],
    all: bool,
    sub: &str,
) -> Result<(Vec<gix::ObjectId>, Vec<gix::ObjectId>), ExecError> {
    let mut tips = Vec::new();
    let mut hidden = Vec::new();
    for spec in revs {
        let parts = range_parts(spec);
        if let Some(neg) = spec.strip_prefix('^') {
            hidden.push(rev::resolve_commit(repo, neg)?);
        } else if spec.contains("...") {
            let (a, b) = (
                rev::resolve_commit(repo, parts[0])?,
                rev::resolve_commit(repo, parts[1])?,
            );
            tips.extend([a, b]);
            if let Ok(Some(base)) = repo.repo.merge_base(a, b) {
                hidden.push(base.detach());
            }
        } else if spec.contains("..") {
            hidden.push(rev::resolve_commit(repo, parts[0])?);
            tips.push(rev::resolve_commit(repo, parts[1])?);
        } else {
            tips.push(rev::resolve_commit(repo, spec)?);
        }
    }
    if all {
        tips.extend(all_ref_commits(repo)?);
    }
    if tips.is_empty() && !all {
        let head = repo.repo.head_id().map_err(|_| {
            ExecError::Fail(format!("git {sub}: the current branch has no commits yet"))
        })?;
        tips.push(head.detach());
    }
    Ok((tips, hidden))
}

/// Commits désignés par toutes les références et `HEAD` (`--all`).
fn all_ref_commits(repo: &Repo) -> Result<Vec<gix::ObjectId>, ExecError> {
    let fail =
        |err: &dyn std::fmt::Display| ExecError::Fail(format!("git log: {}", repo.scrub(err)));
    let mut out = Vec::new();
    let platform = repo.repo.references().map_err(|e| fail(&e))?;
    for reference in platform.all().map_err(|e| fail(&e))? {
        let Ok(mut reference) = reference else {
            continue;
        };
        let Ok(id) = reference.peel_to_id() else {
            continue;
        };
        if let Ok(commit) = id.object().and_then(|o| o.peel_to_commit()) {
            out.push(commit.id);
        }
    }
    if let Ok(head) = repo.repo.head_id() {
        out.push(head.detach());
    }
    Ok(out)
}
