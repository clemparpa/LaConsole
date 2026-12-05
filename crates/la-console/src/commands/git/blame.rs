//! `git blame` (D6.7, D6.8) : `[-L a,b]… [rév] [--] fichier`.
//!
//! Sans révision, le fichier de l'arbre de travail (lu par l'accès confiné,
//! D6.23) est comparé à `HEAD` : ses lignes nouvelles sont « Not Committed
//! Yet ». `-w` est refusé (D6.21) ; un fichier sensible est refusé (D6.10).
//! Le diff est celui de la console : aucun driver ni filtre du dépôt.

use gix::bstr::{BStr, ByteSlice};

use super::fmt::{short_id, CommitView};
use super::{paths, rev, unsupported, Git};
use crate::commands::ExecError;

fn fail(git: &Git, err: impl std::fmt::Display) -> ExecError {
    ExecError::Fail(format!("git blame: {}", git.repo.scrub(err)))
}

/// Une plage `-L` : bornes à 1, ou relative (`a,+n`, `a,-n`), ou ouverte.
enum Range {
    Lines(u32, Option<u32>),
    Before(u32, u32),
}

fn parse_range(value: &str) -> Result<Range, ExecError> {
    let bad = || {
        ExecError::Fail(format!(
            "git blame: -L '{value}' not accepted (a,b  a,+n  a,-n  a  ,b; no /regex/ or :function)"
        ))
    };
    let num = |s: &str| s.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(bad);
    let (a, b) = value.split_once(',').unwrap_or((value, ""));
    let start = if a.is_empty() { 1 } else { num(a)? };
    Ok(if b.is_empty() {
        if a.is_empty() {
            return Err(bad());
        }
        Range::Lines(start, None)
    } else if let Some(n) = b.strip_prefix('+') {
        Range::Lines(start, Some(start.saturating_add(num(n)? - 1)))
    } else if let Some(n) = b.strip_prefix('-') {
        Range::Before(start, num(n)?)
    } else {
        Range::Lines(start, Some(num(b)?))
    })
}

pub(super) fn run(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let mut ranges = Vec::new();
    let mut operands = Vec::new();
    let mut after_dashes = false;
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx];
        idx += 1;
        if after_dashes {
            operands.push(arg);
            continue;
        }
        match arg {
            "--" => after_dashes = true,
            "-L" => {
                let value = args
                    .get(idx)
                    .ok_or_else(|| ExecError::Fail("git blame: -L needs a value".to_string()))?;
                idx += 1;
                ranges.push(parse_range(value)?);
            }
            "-w" => return Err(ExecError::Fail(
                "git blame: -w not available (whitespace is never ignored by blame here, D6.21)"
                    .to_string(),
            )),
            _ if arg.starts_with("-L") => ranges.push(parse_range(&arg[2..])?),
            _ if arg.starts_with('-') => return Err(unsupported("blame", arg)),
            _ => operands.push(arg),
        }
    }
    let (spec, path) = match operands.as_slice() {
        [path] => (None, *path),
        [spec, path] => (Some(*spec), *path),
        _ => {
            return Err(ExecError::Fail(
                "git blame: expected [<rev>] [--] <file>".to_string(),
            ))
        }
    };
    let rel = paths::normalize_all(&[path.to_string()])?
        .pop()
        .ok_or_else(|| ExecError::Fail("git blame: a file is needed".to_string()))?;
    if git.sensibles.is_sensitive(&rel, false) {
        return Err(ExecError::Denied(format!(
            "git blame: sensitive file: {rel} (content never shown)"
        )));
    }
    let rev_name = spec.unwrap_or("HEAD");
    let commit = rev::resolve_commit(&git.repo, rev_name)?;
    let tree = git
        .repo
        .repo
        .find_commit(commit)
        .and_then(|c| c.tree())
        .map_err(|e| fail(git, e))?;
    let entry = tree
        .lookup_entry_by_path(&rel)
        .map_err(|e| fail(git, e))?
        .filter(|e| e.mode().is_blob() || e.mode().is_link())
        .ok_or_else(|| ExecError::Fail(format!("git blame: no such path '{rel}' in {rev_name}")))?;
    // Contenu blâmé : celui de l'arbre de travail sans révision.
    let contents = match spec {
        Some(_) => {
            let (_, size) = git.header(entry.object_id())?;
            if size > git.budget.max_blob as u64 {
                return Err(too_big(git, &rel));
            }
            git.object(entry.object_id())?.1
        }
        None => crate::commands::read_bounded(git.ctx, &rel)?,
    };
    if contents.contains(&0) {
        return Err(ExecError::Fail(format!("git blame: {rel}: binary file")));
    }
    let total = contents.lines().count() as u32;
    let blame_ranges = to_blame_ranges(&ranges, total, &rel)?;
    git.budget.check("git blame")?;
    let start = match spec {
        Some(_) => gix::blame::Start::Commit(commit),
        None => gix::blame::Start::Contents {
            first_suspect: commit,
            contents: std::borrow::Cow::Borrowed(&contents),
        },
    };
    let outcome = gix::blame::file(
        &git.repo.repo.objects,
        start,
        git.repo.repo.commit_graph_if_enabled().ok().flatten(),
        &mut resource_cache(git)?,
        BStr::new(rel.as_bytes()),
        gix::blame::Options {
            diff_algorithm: gix::diff::blob::Algorithm::Myers,
            ranges: blame_ranges,
            since: None,
            rewrites: Some(Default::default()),
            debug_track_path: false,
        },
    )
    .map_err(|e| fail(git, e))?;
    git.budget.check("git blame")?;
    render(git, &rel, &outcome)
}

fn too_big(git: &Git, rel: &str) -> ExecError {
    ExecError::Limit(format!(
        "git blame: {rel}: file over the read bound ({} bytes)",
        git.budget.max_blob
    ))
}

fn to_blame_ranges(
    ranges: &[Range],
    total: u32,
    rel: &str,
) -> Result<gix::blame::BlameRanges, ExecError> {
    if ranges.is_empty() {
        return Ok(gix::blame::BlameRanges::default());
    }
    let mut out = Vec::new();
    for range in ranges {
        let (a, b) = match *range {
            Range::Lines(a, b) => (a, b.unwrap_or(total)),
            Range::Before(a, n) => (a.saturating_sub(n - 1).max(1), a),
        };
        if a > total {
            return Err(ExecError::Fail(format!(
                "git blame: file {rel} has only {total} lines"
            )));
        }
        let (a, b) = if b < a { (b.max(1), a) } else { (a, b) };
        out.push(a..=b.min(total));
    }
    gix::blame::BlameRanges::from_one_based_inclusive_ranges(out)
        .map_err(|e| ExecError::Fail(format!("git blame: {e}")))
}

/// Cache de diff sans driver, sans filtre et sans programme externe : seuls
/// des blobs du dépôt y passent.
fn resource_cache(git: &Git) -> Result<gix::diff::blob::Platform, ExecError> {
    let repo = &git.repo.repo;
    let index = repo
        .index_or_load_from_head_or_empty()
        .map_err(|e| fail(git, e))?;
    let attributes = repo
        .attributes_only(
            &index,
            gix::worktree::stack::state::attributes::Source::IdMapping,
        )
        .map_err(|e| fail(git, e))?;
    Ok(gix::diff::blob::Platform::new(
        gix::diff::blob::platform::Options {
            algorithm: Some(gix::diff::blob::Algorithm::Myers),
            skip_internal_diff_if_external_is_configured: false,
        },
        gix::diff::blob::Pipeline::new(
            Default::default(),
            gix::filter::plumbing::Pipeline::new(
                Default::default(),
                repo.object_hash(),
                Default::default(),
            ),
            Vec::new(),
            Default::default(),
        ),
        gix::diff::blob::pipeline::Mode::ToGit,
        (*attributes).clone(),
    ))
}

/// Sortie au format par défaut de `git blame`.
fn render(git: &Git, rel: &str, outcome: &gix::blame::Outcome) -> Result<String, ExecError> {
    struct Line {
        id: gix::ObjectId,
        boundary: bool,
        file: String,
        author: String,
        date: String,
        number: usize,
        text: String,
    }
    let lines: Vec<&[u8]> = outcome.blob.lines_with_terminator().collect();
    let mut views: std::collections::HashMap<gix::ObjectId, (CommitView, String)> =
        Default::default();
    let mut rows = Vec::new();
    // Largeur des identifiants, comme git : la plus longue abréviation
    // unique (7 au moins), plus une colonne si une ligne porte `^`.
    let mut abbrev = 7;
    for entry in &outcome.entries {
        let id = entry.commit_id;
        let (boundary, author, date) = if id.is_null() {
            let now = gix::date::Time::now_local_or_utc();
            (
                false,
                "Not Committed Yet".to_string(),
                now.format_or_unix(gix::date::time::format::ISO8601),
            )
        } else {
            let (view, short) = match views.entry(id) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert((CommitView::load(&git.repo, id)?, short_id(&git.repo, id)))
                }
            };
            abbrev = abbrev.max(short.len());
            (
                view.parents.is_empty(),
                view.author.name.clone(),
                view.author.date(gix::date::time::format::ISO8601),
            )
        };
        let file = entry
            .source_file_name
            .as_ref()
            .map(|n| n.to_str_lossy().into_owned())
            .unwrap_or_else(|| rel.to_string());
        for number in entry.range_in_blamed_file() {
            let text = lines
                .get(number)
                .map(|l| l.to_str_lossy().into_owned())
                .unwrap_or_default();
            rows.push(Line {
                id,
                boundary,
                file: file.clone(),
                author: author.clone(),
                date: date.clone(),
                number: number + 1,
                text,
            });
        }
    }
    let show_file = rows.iter().any(|r| r.file != rel);
    let file_width = rows
        .iter()
        .map(|r| r.file.chars().count())
        .max()
        .unwrap_or(0);
    let author_width = rows
        .iter()
        .map(|r| r.author.chars().count())
        .max()
        .unwrap_or(0);
    let number_width = rows
        .iter()
        .map(|r| r.number.to_string().len())
        .max()
        .unwrap_or(1);
    let mut out = String::new();
    let hexsz = git.repo.repo.object_hash().len_in_hex();
    let width = if rows.iter().any(|r| r.boundary) {
        (abbrev + 1).min(hexsz)
    } else {
        abbrev
    };
    for row in rows {
        git.budget.check("git blame")?;
        if row.boundary {
            out.push('^');
            out.push_str(&row.id.to_hex_with_len(width - 1).to_string());
        } else {
            out.push_str(&row.id.to_hex_with_len(width).to_string());
        }
        if show_file {
            out.push_str(&format!(" {:<file_width$}", row.file));
        }
        out.push_str(&format!(
            " ({:<author_width$} {} {:>number_width$}) ",
            row.author, row.date, row.number
        ));
        out.push_str(&row.text);
        if !row.text.ends_with('\n') {
            out.push('\n');
        }
        if out.len() > git.budget.max_output {
            break;
        }
    }
    Ok(out)
}
