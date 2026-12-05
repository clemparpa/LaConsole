//! Moteur de diff de la commande `git` : changements entre deux arbres
//! (renommages détectés comme dans git), puis sortie au format de git :
//! patch unifié, `--stat`, `--name-only`, `--name-status`.
//!
//! Fichiers sensibles (D6.10) : le nom est affiché, le contenu jamais — ni
//! lignes, ni comptes, ni identifiant de blob (une empreinte permettrait de
//! deviner un secret court). Un changement est sensible si l'un de ses deux
//! chemins l'est (renommage compris).
//!
//! Aucun programme externe : ni driver de diff, ni `textconv`, ni filtre
//! (D6.8) ; les blobs sont comparés tels qu'ils sont stockés.

use std::ops::Range;

use gix::bstr::ByteSlice;

use super::worktree::Objects;
use super::Git;
use crate::commands::ExecError;

/// Octets examinés pour reconnaître un binaire (comme git).
const BINARY_PROBE_BYTES: usize = 8000;
/// Largeur de la sortie `--stat` hors terminal (comme git).
const STAT_WIDTH: usize = 80;

/// Une version d'un fichier.
#[derive(Debug, Clone)]
pub(super) struct Side {
    pub path: String,
    /// Mode git (`0o100644`, `0o100755`, `0o120000`, `0o160000`).
    pub mode: u32,
    pub id: gix::ObjectId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Added,
    Deleted,
    Modified,
    /// Renommage, avec l'indice de similarité en pourcents.
    Renamed(u8),
}

#[derive(Debug, Clone)]
pub(super) struct FileChange {
    pub status: Status,
    pub old: Option<Side>,
    pub new: Option<Side>,
}

impl FileChange {
    /// Chemin affiché : le nouveau, ou l'ancien pour une suppression.
    pub(super) fn path(&self) -> &str {
        self.new
            .as_ref()
            .or(self.old.as_ref())
            .map(|s| s.path.as_str())
            .unwrap_or("")
    }

    fn sensitive(&self, git: &Git) -> bool {
        [&self.old, &self.new]
            .into_iter()
            .flatten()
            .any(|side| git.sensibles.is_sensitive(&side.path, false))
    }
}

/// Forme de la sortie.
#[derive(Debug, Clone, Default)]
pub(super) struct DiffOpts {
    pub patch: bool,
    pub stat: bool,
    pub name_only: bool,
    pub name_status: bool,
    /// Lignes de contexte (`-U<n>`, 3 par défaut).
    pub context: Option<usize>,
    /// `-w` : ignore les espaces.
    pub ignore_ws: bool,
    /// Chemins normalisés (`-- chemin`) ; vide : tous.
    pub paths: Vec<String>,
}

impl DiffOpts {
    /// Vrai si une sortie de diff est demandée.
    pub(super) fn any(&self) -> bool {
        self.patch || self.stat || self.name_only || self.name_status
    }

    /// Reconnaît une option de diff ; `false` si `arg` n'en est pas une.
    pub(super) fn parse_arg(&mut self, arg: &str) -> Result<bool, ExecError> {
        match arg {
            "-p" | "-u" | "--patch" => self.patch = true,
            "--stat" => self.stat = true,
            "--name-only" => self.name_only = true,
            "--name-status" => self.name_status = true,
            "-w" | "--ignore-all-space" => self.ignore_ws = true,
            _ => {
                let n = arg
                    .strip_prefix("--unified=")
                    .or_else(|| arg.strip_prefix("-U"));
                let Some(n) = n else { return Ok(false) };
                let n: usize = n
                    .parse()
                    .map_err(|_| ExecError::Fail(format!("git: invalid context '{arg}'")))?;
                self.context = Some(n.min(10_000));
                self.patch = true;
            }
        }
        Ok(true)
    }
}

/// Changements de fichiers entre deux arbres (`None` : arbre vide), avec
/// détection des renommages ; triés par chemin, comme git.
pub(super) fn tree_changes(
    git: &Git,
    old: Option<gix::ObjectId>,
    new: Option<gix::ObjectId>,
    paths: &[String],
) -> Result<Vec<FileChange>, ExecError> {
    let fail =
        |err: &dyn std::fmt::Display| ExecError::Fail(format!("git: {}", git.repo.scrub(err)));
    let tree_data = |id: Option<gix::ObjectId>| -> Result<Vec<u8>, ExecError> {
        match id {
            Some(id) => Ok(git.object(id)?.1),
            None => Ok(Vec::new()),
        }
    };
    let (lhs, rhs) = (tree_data(old)?, tree_data(new)?);
    let mut cache = resource_cache();
    let mut state = gix::diff::tree::State::default();
    let mut out = Vec::new();
    let hash = git.repo.repo.object_hash();
    let objects = Objects { git };
    gix::diff::tree_with_rewrites(
        gix::objs::TreeRefIter::from_bytes(&lhs, hash),
        gix::objs::TreeRefIter::from_bytes(&rhs, hash),
        &mut cache,
        &mut state,
        &objects,
        |change| {
            if let Some(fc) = convert(change) {
                out.push(fc);
            }
            Ok(std::ops::ControlFlow::Continue(()))
        },
        gix::diff::tree_with_rewrites::Options {
            location: Some(gix::diff::tree::recorder::Location::Path),
            rewrites: Some(Default::default()),
        },
    )
    .map_err(|e| fail(&e))?;
    // Comme git, qui limite aux chemins avant de chercher les renommages :
    // un renommage dont un seul côté est dans les chemins devient un ajout
    // ou une suppression.
    let mut kept = Vec::new();
    for fc in out {
        let in_old = fc
            .old
            .as_ref()
            .is_some_and(|s| super::paths::matches(&s.path, paths));
        let in_new = fc
            .new
            .as_ref()
            .is_some_and(|s| super::paths::matches(&s.path, paths));
        match (fc.status, in_old, in_new) {
            (Status::Renamed(_), true, false) => kept.push(FileChange {
                status: Status::Deleted,
                old: fc.old,
                new: None,
            }),
            (Status::Renamed(_), false, true) => kept.push(FileChange {
                status: Status::Added,
                old: None,
                new: fc.new,
            }),
            (_, false, false) => {}
            _ => kept.push(fc),
        }
    }
    kept.sort_by(|a, b| a.path().cmp(b.path()));
    Ok(kept)
}

fn convert(change: gix::diff::tree_with_rewrites::ChangeRef<'_>) -> Option<FileChange> {
    use gix::diff::tree_with_rewrites::ChangeRef;
    let side = |path: &gix::bstr::BStr, mode: gix::objs::tree::EntryMode, id: gix::ObjectId| Side {
        path: path.to_str_lossy().into_owned(),
        mode: u32::from(mode.value()),
        id,
    };
    match change {
        ChangeRef::Addition {
            location,
            entry_mode,
            id,
            ..
        } if !entry_mode.is_tree() => Some(FileChange {
            status: Status::Added,
            old: None,
            new: Some(side(location, entry_mode, id)),
        }),
        ChangeRef::Deletion {
            location,
            entry_mode,
            id,
            ..
        } if !entry_mode.is_tree() => Some(FileChange {
            status: Status::Deleted,
            old: Some(side(location, entry_mode, id)),
            new: None,
        }),
        ChangeRef::Modification {
            location,
            previous_entry_mode,
            previous_id,
            entry_mode,
            id,
        } if !entry_mode.is_tree() && !previous_entry_mode.is_tree() => Some(FileChange {
            status: Status::Modified,
            old: Some(side(location, previous_entry_mode, previous_id)),
            new: Some(side(location, entry_mode, id)),
        }),
        ChangeRef::Rewrite {
            source_location,
            source_entry_mode,
            source_id,
            similarity,
            entry_mode,
            id,
            location,
            copy: false,
            ..
        } if !entry_mode.is_tree() => Some(FileChange {
            status: Status::Renamed(similarity.map(|s| s.percentage()).unwrap_or(100)),
            old: Some(side(source_location, source_entry_mode, source_id)),
            new: Some(side(location, entry_mode, id)),
        }),
        _ => None,
    }
}

/// Cache de blobs pour la détection des renommages : aucun driver, aucun
/// filtre, aucun attribut lu ; les blobs sont pris tels que stockés.
fn resource_cache() -> gix::diff::blob::Platform {
    use gix::diff::blob::{pipeline, Pipeline, Platform};
    let filter = gix::filter::plumbing::Pipeline::new(
        Default::default(),
        gix::hash::Kind::Sha1,
        Default::default(),
    );
    let pipe = Pipeline::new(
        pipeline::WorktreeRoots::default(),
        filter,
        Vec::new(),
        pipeline::Options {
            large_file_threshold_bytes: 0,
            fs: Default::default(),
        },
    );
    let attrs = gix::worktree::stack::state::Attributes::new(
        Default::default(),
        None,
        gix::worktree::stack::state::attributes::Source::IdMapping,
        Default::default(),
    );
    let stack = gix::worktree::Stack::new(
        "",
        gix::worktree::stack::State::AttributesStack(attrs),
        gix::glob::pattern::Case::Sensitive,
        Vec::new(),
        Vec::new(),
    );
    Platform::new(Default::default(), pipe, pipeline::Mode::ToGit, stack)
}

/// Recherche dans les changements (`log -S`, `log -G`).
pub(super) enum Pickaxe {
    /// `-S<texte>` : le nombre d'occurrences du texte change.
    Count(String),
    /// `-G<regex>` : une ligne ajoutée ou retirée correspond.
    Lines(regex::Regex),
}

/// Changements qui correspondent à la recherche (git n'affiche qu'eux).
/// Les fichiers sensibles, binaires ou trop gros ne sont jamais fouillés :
/// sinon la recherche révélerait leur contenu (D6.10).
pub(super) fn pickaxe_filter(
    git: &Git,
    changes: Vec<FileChange>,
    pickaxe: &Pickaxe,
) -> Result<Vec<FileChange>, ExecError> {
    let mut kept = Vec::new();
    for fc in changes {
        if fc.sensitive(git) {
            continue;
        }
        let (Content::Text(a), Content::Text(b)) =
            (load(git, fc.old.as_ref())?, load(git, fc.new.as_ref())?)
        else {
            continue;
        };
        let hit = match pickaxe {
            Pickaxe::Count(needle) => {
                let count = |data: &[u8]| data.find_iter(needle.as_bytes()).count();
                count(&a) != count(&b)
            }
            Pickaxe::Lines(re) => {
                let ld = LineDiff::new(&a, &b, false);
                let strip = |line: &&[u8]| {
                    line.strip_suffix(b"\n")
                        .unwrap_or(line)
                        .to_str_lossy()
                        .into_owned()
                };
                ld.changes.iter().any(|(old, new)| {
                    ld.old[old.clone()]
                        .iter()
                        .chain(ld.new[new.clone()].iter())
                        .any(|line| re.is_match(&strip(line)))
                })
            }
        };
        if hit {
            kept.push(fc);
        }
    }
    Ok(kept)
}

/// Contenu d'une version de fichier, tel qu'il sera montré.
enum Content {
    Text(Vec<u8>),
    Binary,
    /// Au-delà de la borne de lecture.
    TooLarge,
    /// Fichier de l'arbre de travail dont le contenu n'a pas pu être lu.
    Unknown,
}

fn load(git: &Git, side: Option<&Side>) -> Result<Content, ExecError> {
    let Some(side) = side else {
        return Ok(Content::Text(Vec::new()));
    };
    if side.mode == 0o160000 {
        return Ok(Content::Text(
            format!("Subproject commit {}\n", side.id).into_bytes(),
        ));
    }
    if git.overlay.is_unknown(&side.id) {
        return Ok(Content::Unknown);
    }
    let (_, size) = git.header(side.id)?;
    if size > git.budget.max_blob as u64 {
        return Ok(Content::TooLarge);
    }
    let blob = git.object(side.id)?.1;
    let probe = &blob[..blob.len().min(BINARY_PROBE_BYTES)];
    if probe.contains(&0) {
        return Ok(Content::Binary);
    }
    Ok(Content::Text(blob))
}

/// Comptes d'une entrée de `--stat`.
enum StatCount {
    Lines {
        added: usize,
        removed: usize,
    },
    /// Binaire : tailles avant et après.
    Binary(u64, u64),
    Hidden(&'static str),
}

/// Écrit la sortie de diff de `changes` selon `opts`.
pub(super) fn render(
    git: &Git,
    changes: &[FileChange],
    opts: &DiffOpts,
    out: &mut String,
) -> Result<(), ExecError> {
    if opts.name_only {
        for fc in changes {
            out.push_str(&quote_path(fc.path()));
            out.push('\n');
        }
        return Ok(());
    }
    if opts.name_status {
        for fc in changes {
            match fc.status {
                Status::Renamed(score) => out.push_str(&format!(
                    "R{score:03}\t{}\t{}\n",
                    quote_path(&fc.old.as_ref().map(|s| s.path.clone()).unwrap_or_default()),
                    quote_path(fc.path())
                )),
                status => {
                    let letter = match status {
                        Status::Added => 'A',
                        Status::Deleted => 'D',
                        _ if is_type_change(fc) => 'T',
                        _ => 'M',
                    };
                    out.push_str(&format!("{letter}\t{}\n", quote_path(fc.path())));
                }
            }
        }
        return Ok(());
    }
    if opts.stat {
        stat(git, changes, opts, out)?;
    }
    if opts.patch {
        if opts.stat && !changes.is_empty() {
            out.push('\n');
        }
        for fc in changes {
            git.budget.check("git")?;
            patch(git, fc, opts, out)?;
            if out.len() > git.budget.max_output {
                break;
            }
        }
    }
    Ok(())
}

fn is_mode_change(fc: &FileChange) -> bool {
    matches!((&fc.old, &fc.new), (Some(o), Some(n)) if o.mode != n.mode)
}

fn is_type_change(fc: &FileChange) -> bool {
    match (&fc.old, &fc.new) {
        (Some(o), Some(n)) => (o.mode & 0o170000) != (n.mode & 0o170000),
        _ => false,
    }
}

fn blob_size(git: &Git, side: Option<&Side>) -> Result<u64, ExecError> {
    match side {
        Some(side) => Ok(git.header(side.id)?.1),
        None => Ok(0),
    }
}

fn line_counts(git: &Git, fc: &FileChange, ignore_ws: bool) -> Result<StatCount, ExecError> {
    if fc.sensitive(git) {
        return Ok(StatCount::Hidden("sensitive"));
    }
    let (old, new) = (load(git, fc.old.as_ref())?, load(git, fc.new.as_ref())?);
    match (old, new) {
        (Content::Text(a), Content::Text(b)) => {
            let ld = LineDiff::new(&a, &b, ignore_ws);
            Ok(StatCount::Lines {
                added: ld.changes.iter().map(|(_, n)| n.len()).sum(),
                removed: ld.changes.iter().map(|(o, _)| o.len()).sum(),
            })
        }
        (Content::TooLarge, _) | (_, Content::TooLarge) => Ok(StatCount::Hidden("too large")),
        (Content::Unknown, _) | (_, Content::Unknown) => Ok(StatCount::Hidden("unread")),
        _ => Ok(StatCount::Binary(
            blob_size(git, fc.old.as_ref())?,
            blob_size(git, fc.new.as_ref())?,
        )),
    }
}

/// `--stat`, avec l'algorithme de largeur de git (80 colonnes).
fn stat(
    git: &Git,
    changes: &[FileChange],
    opts: &DiffOpts,
    out: &mut String,
) -> Result<(), ExecError> {
    let mut rows = Vec::new();
    for fc in changes {
        git.budget.check("git")?;
        rows.push((stat_name(fc), line_counts(git, fc, opts.ignore_ws)?));
    }
    // Aucun changement : git n'écrit rien, pas même le résumé.
    if rows.is_empty() {
        return Ok(());
    }
    let max_len = rows
        .iter()
        .map(|(n, _)| n.chars().count())
        .max()
        .unwrap_or(0);
    let max_change = rows
        .iter()
        .map(|(_, c)| match c {
            StatCount::Lines { added, removed } => added + removed,
            _ => 0,
        })
        .max()
        .unwrap_or(0);
    let has_other = rows
        .iter()
        .any(|(_, c)| !matches!(c, StatCount::Lines { .. }));
    let mut number_width = decimal_width(max_change);
    if has_other && number_width < 3 {
        number_width = 3;
    }
    let width = STAT_WIDTH.max(16 + 6 + number_width);
    let bin_width = rows
        .iter()
        .map(|(_, c)| match c {
            StatCount::Binary(a, b) => format!("Bin {a} -> {b} bytes").len(),
            _ => 0,
        })
        .max()
        .unwrap_or(0);
    let mut graph_width = if max_change + 4 > bin_width {
        max_change
    } else {
        bin_width - 4
    };
    let mut name_width = max_len;
    if name_width + number_width + 6 + graph_width > width {
        let limit = (width * 3 / 8).saturating_sub(number_width + 6);
        if graph_width > limit {
            graph_width = limit.max(6);
        }
        if name_width > width.saturating_sub(number_width + 6 + graph_width) {
            name_width = width.saturating_sub(number_width + 6 + graph_width);
        } else {
            graph_width = width.saturating_sub(number_width + 6 + name_width);
        }
    }
    let (mut files, mut insertions, mut deletions) = (0, 0, 0);
    for (name, count) in &rows {
        files += 1;
        let name = shorten_name(name, name_width);
        let pad = name_width.saturating_sub(name.chars().count());
        out.push_str(&format!(" {name}{} |", " ".repeat(pad)));
        match count {
            StatCount::Lines { added, removed } => {
                insertions += added;
                deletions += removed;
                let total = added + removed;
                let (mut add, mut del) = (*added, *removed);
                if graph_width <= max_change && max_change > 0 {
                    let mut scaled = scale_linear(total, graph_width, max_change);
                    if scaled < 2 && add > 0 && del > 0 {
                        scaled = 2;
                    }
                    if add < del {
                        add = scale_linear(add, graph_width, max_change);
                        del = scaled.saturating_sub(add);
                    } else {
                        del = scale_linear(del, graph_width, max_change);
                        add = scaled.saturating_sub(del);
                    }
                }
                out.push_str(&format!(
                    " {total:>number_width$}{}{}{}\n",
                    if total > 0 { " " } else { "" },
                    "+".repeat(add),
                    "-".repeat(del)
                ));
            }
            StatCount::Binary(a, b) => {
                out.push_str(&format!(" {:>number_width$} {a} -> {b} bytes\n", "Bin"))
            }
            StatCount::Hidden(why) => out.push_str(&format!(" {why}, content omitted\n")),
        }
    }
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            one.to_string()
        } else {
            many.to_string()
        }
    };
    out.push_str(&format!(
        " {files} {}",
        plural(files, "file changed", "files changed")
    ));
    if insertions > 0 || deletions == 0 {
        out.push_str(&format!(
            ", {insertions} {}",
            plural(insertions, "insertion(+)", "insertions(+)")
        ));
    }
    if deletions > 0 || insertions == 0 {
        out.push_str(&format!(
            ", {deletions} {}",
            plural(deletions, "deletion(-)", "deletions(-)")
        ));
    }
    out.push('\n');
    Ok(())
}

fn decimal_width(n: usize) -> usize {
    n.to_string().len()
}

fn scale_linear(it: usize, width: usize, max_change: usize) -> usize {
    if it == 0 || max_change == 0 {
        return 0;
    }
    1 + (it * (width.saturating_sub(1)) / max_change)
}

/// Nom affiché par `--stat` : `ancien => nouveau`, avec préfixe et suffixe
/// communs mis en facteur (`src/{a.rs => b.rs}`), comme git.
fn stat_name(fc: &FileChange) -> String {
    let new = quote_path(fc.path());
    let Status::Renamed(_) = fc.status else {
        return new;
    };
    let old = quote_path(&fc.old.as_ref().map(|s| s.path.clone()).unwrap_or_default());
    let (a, b) = (old.as_bytes(), new.as_bytes());
    // Préfixe commun jusqu'au dernier `/` inclus.
    let mut pfx = 0;
    for i in 0..a.len().min(b.len()) {
        if a[i] != b[i] {
            break;
        }
        if a[i] == b'/' {
            pfx = i + 1;
        }
    }
    // Suffixe commun depuis un `/`, sans chevaucher le préfixe.
    let mut sfx = 0;
    let (mut i, mut j) = (a.len(), b.len());
    while i > pfx && j > pfx {
        if a[i - 1] != b[j - 1] {
            break;
        }
        if a[i - 1] == b'/' {
            sfx = a.len() - (i - 1);
        }
        i -= 1;
        j -= 1;
    }
    if pfx == 0 && sfx == 0 {
        return format!("{old} => {new}");
    }
    format!(
        "{}{{{} => {}}}{}",
        &old[..pfx],
        &old[pfx..old.len() - sfx],
        &new[pfx..new.len() - sfx],
        &old[old.len() - sfx..]
    )
}

/// Raccourcit un nom trop long par la gauche (`.../fin/du/chemin`).
fn shorten_name(name: &str, width: usize) -> String {
    let len = name.chars().count();
    if len <= width {
        return name.to_string();
    }
    let keep = width.saturating_sub(3);
    let tail: String = name.chars().skip(len - keep).collect();
    let tail = match tail.find('/') {
        Some(pos) => tail[pos..].to_string(),
        None => tail,
    };
    format!("...{tail}")
}

/// Patch d'un fichier, au format de git.
fn patch(git: &Git, fc: &FileChange, opts: &DiffOpts, out: &mut String) -> Result<(), ExecError> {
    // `-w` : un fichier dont seules les espaces changent disparaît, comme
    // dans git.
    if opts.ignore_ws && fc.status == Status::Modified && !is_mode_change(fc) && !fc.sensitive(git)
    {
        if let (Content::Text(a), Content::Text(b)) =
            (load(git, fc.old.as_ref())?, load(git, fc.new.as_ref())?)
        {
            if LineDiff::new(&a, &b, true).changes.is_empty() {
                return Ok(());
            }
        }
    }
    let old_path = fc
        .old
        .as_ref()
        .map(|s| s.path.as_str())
        .unwrap_or(fc.path());
    let new_path = fc
        .new
        .as_ref()
        .map(|s| s.path.as_str())
        .unwrap_or(fc.path());
    out.push_str(&format!(
        "diff --git {} {}\n",
        quote_path(&format!("a/{old_path}")),
        quote_path(&format!("b/{new_path}"))
    ));
    let sensitive = fc.sensitive(git);
    let short = |side: &Option<Side>| match side {
        Some(s) => git.short(s.id),
        None => "0000000".to_string(),
    };
    let mut index_mode = None;
    match (fc.status, &fc.old, &fc.new) {
        (Status::Added, _, Some(n)) => out.push_str(&format!("new file mode {:o}\n", n.mode)),
        (Status::Deleted, Some(o), _) => out.push_str(&format!("deleted file mode {:o}\n", o.mode)),
        (status, Some(o), Some(n)) => {
            if o.mode != n.mode {
                out.push_str(&format!("old mode {:o}\nnew mode {:o}\n", o.mode, n.mode));
            } else {
                index_mode = Some(n.mode);
            }
            if let Status::Renamed(score) = status {
                out.push_str(&format!(
                    "similarity index {score}%\nrename from {}\nrename to {}\n",
                    quote_path(old_path),
                    quote_path(new_path)
                ));
            }
        }
        _ => {}
    }
    let same_content = matches!((&fc.old, &fc.new), (Some(o), Some(n)) if o.id == n.id);
    if sensitive {
        out.push_str("(sensitive file: content omitted)\n");
        return Ok(());
    }
    if same_content {
        return Ok(());
    }
    out.push_str(&format!("index {}..{}", short(&fc.old), short(&fc.new)));
    if let Some(mode) = index_mode {
        out.push_str(&format!(" {mode:o}"));
    }
    out.push('\n');
    let (a_name, b_name) = (
        if fc.old.is_some() {
            quote_path(&format!("a/{old_path}"))
        } else {
            "/dev/null".to_string()
        },
        if fc.new.is_some() {
            quote_path(&format!("b/{new_path}"))
        } else {
            "/dev/null".to_string()
        },
    );
    let (old, new) = (load(git, fc.old.as_ref())?, load(git, fc.new.as_ref())?);
    let (a, b) = match (old, new) {
        (Content::Text(a), Content::Text(b)) => (a, b),
        (Content::TooLarge, _) | (_, Content::TooLarge) => {
            out.push_str(&format!(
                "(content omitted: file over {} bytes)\n",
                git.budget.max_blob
            ));
            return Ok(());
        }
        (Content::Unknown, _) | (_, Content::Unknown) => {
            out.push_str("(content omitted: working tree file not read)\n");
            return Ok(());
        }
        _ => {
            out.push_str(&format!("Binary files {a_name} and {b_name} differ\n"));
            return Ok(());
        }
    };
    let ld = LineDiff::new(&a, &b, opts.ignore_ws);
    if ld.changes.is_empty() {
        return Ok(());
    }
    out.push_str(&format!("--- {a_name}\n+++ {b_name}\n"));
    ld.unified(opts.context.unwrap_or(3), out);
    Ok(())
}

/// Diff ligne à ligne de deux contenus.
pub(super) struct LineDiff<'a> {
    pub old: Vec<&'a [u8]>,
    pub new: Vec<&'a [u8]>,
    /// Plages changées (anciennes lignes, nouvelles lignes), dans l'ordre.
    pub changes: Vec<(Range<usize>, Range<usize>)>,
}

impl<'a> LineDiff<'a> {
    pub(super) fn new(old: &'a [u8], new: &'a [u8], ignore_ws: bool) -> LineDiff<'a> {
        use gix::diff::blob::{Algorithm, Diff, InternedInput, Interner};
        let split =
            |data: &'a [u8]| -> Vec<&'a [u8]> { data.split_inclusive(|&b| b == b'\n').collect() };
        let (old_lines, new_lines) = (split(old), split(new));
        let key = |line: &&[u8]| -> Vec<u8> {
            if ignore_ws {
                line.iter()
                    .copied()
                    .filter(|b| !b.is_ascii_whitespace())
                    .collect()
            } else {
                line.to_vec()
            }
        };
        let mut input: InternedInput<Vec<u8>> = InternedInput {
            before: Vec::new(),
            after: Vec::new(),
            interner: Interner::new(old_lines.len() + new_lines.len()),
        };
        input.update_before(old_lines.iter().map(key));
        input.update_after(new_lines.iter().map(key));
        let mut diff = Diff::compute(Algorithm::Myers, &input);
        diff.postprocess_lines(&input);
        let changes = diff
            .hunks()
            .map(|h| {
                (
                    h.before.start as usize..h.before.end as usize,
                    h.after.start as usize..h.after.end as usize,
                )
            })
            .collect();
        LineDiff {
            old: old_lines,
            new: new_lines,
            changes,
        }
    }

    /// Hunks unifiés avec `ctx` lignes de contexte, au format de git.
    pub(super) fn unified(&self, ctx: usize, out: &mut String) {
        let mut idx = 0;
        while idx < self.changes.len() {
            // Regroupe les changements séparés par 2*ctx lignes au plus.
            let mut end = idx;
            while end + 1 < self.changes.len()
                && self.changes[end + 1].0.start - self.changes[end].0.end <= 2 * ctx
            {
                end += 1;
            }
            let (first, last) = (&self.changes[idx], &self.changes[end]);
            let old_from = first.0.start.saturating_sub(ctx);
            let old_to = (last.0.end + ctx).min(self.old.len());
            let new_from = first.1.start - (first.0.start - old_from);
            let new_to = (last.1.end + (old_to - last.0.end)).min(self.new.len());
            let range = |from: usize, to: usize| {
                let len = to - from;
                let start = if len == 0 { from } else { from + 1 };
                if len == 1 {
                    format!("{start}")
                } else {
                    format!("{start},{len}")
                }
            };
            out.push_str(&format!(
                "@@ -{} +{} @@",
                range(old_from, old_to),
                range(new_from, new_to)
            ));
            if let Some(func) = self.funcname(old_from) {
                out.push(' ');
                out.push_str(&func);
            }
            out.push('\n');
            let mut pos = old_from;
            for change in &self.changes[idx..=end] {
                for line in &self.old[pos..change.0.start] {
                    emit(out, ' ', line);
                }
                for line in &self.old[change.0.clone()] {
                    emit(out, '-', line);
                }
                for line in &self.new[change.1.clone()] {
                    emit(out, '+', line);
                }
                pos = change.0.end;
            }
            for line in &self.old[pos..old_to] {
                emit(out, ' ', line);
            }
            idx = end + 1;
        }
    }

    /// Ligne de « fonction » du hunk (règle par défaut de git) : la
    /// première ligne, en remontant avant le hunk, qui commence par une
    /// lettre, `_` ou `$` ; 80 octets au plus, espaces de fin retirés.
    fn funcname(&self, before: usize) -> Option<String> {
        self.old[..before].iter().rev().find_map(|line| {
            let first = *line.first()?;
            if !(first.is_ascii_alphabetic() || first == b'_' || first == b'$') {
                return None;
            }
            let cut = &line[..line.len().min(80)];
            let trimmed = cut.trim_end_with(|c| c.is_whitespace());
            Some(trimmed.to_str_lossy().into_owned())
        })
    }
}

fn emit(out: &mut String, prefix: char, line: &[u8]) {
    out.push(prefix);
    let text = line.to_str_lossy();
    out.push_str(&text);
    if !text.ends_with('\n') {
        out.push_str("\n\\ No newline at end of file\n");
    }
}

/// Chemin cité comme git (`core.quotePath`) : entre guillemets, avec
/// échappements, s'il contient un caractère de contrôle, `"`, `\` ou un
/// octet non ASCII.
pub(super) fn quote_path(path: &str) -> String {
    let needs = path
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b == b'"' || b == b'\\' || b >= 0x80);
    if !needs {
        return path.to_string();
    }
    let mut out = String::from("\"");
    for b in path.bytes() {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            0x07 => out.push_str("\\a"),
            0x08 => out.push_str("\\b"),
            0x0b => out.push_str("\\v"),
            0x0c => out.push_str("\\f"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unified(a: &str, b: &str, ctx: usize) -> String {
        let mut out = String::new();
        LineDiff::new(a.as_bytes(), b.as_bytes(), false).unified(ctx, &mut out);
        out
    }

    #[test]
    fn unified_hunks_like_git() {
        assert_eq!(unified("a\n", "a\nb\n", 3), "@@ -1 +1,2 @@\n a\n+b\n");
        assert_eq!(unified("", "x\n", 3), "@@ -0,0 +1 @@\n+x\n");
        assert_eq!(unified("x\n", "", 3), "@@ -1 +0,0 @@\n-x\n");
        assert_eq!(
            unified("a\nb", "a\nc", 3),
            "@@ -1,2 +1,2 @@\n a\n-b\n\\ No newline at end of file\n+c\n\\ No newline at end of file\n"
        );
        let old: String = (1..=20).map(|i| format!("l{i}\n")).collect();
        let new = old.replace("l2\n", "L2\n").replace("l19\n", "L19\n");
        assert_eq!(
            unified(&old, &new, 3),
            "@@ -1,5 +1,5 @@\n l1\n-l2\n+L2\n l3\n l4\n l5\n@@ -16,5 +16,5 @@ l15\n l16\n l17\n l18\n-l19\n+L19\n l20\n"
        );
    }

    #[test]
    fn ignore_whitespace() {
        let ld = LineDiff::new(b"a b\nc\n", b"a  b\nc\n", true);
        assert!(ld.changes.is_empty());
    }

    #[test]
    fn quoting_like_git() {
        assert_eq!(quote_path("src/a.rs"), "src/a.rs");
        assert_eq!(quote_path("café.txt"), "\"caf\\303\\251.txt\"");
        assert_eq!(quote_path("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_path("tab\there"), "\"tab\\there\"");
    }

    #[test]
    fn stat_rename_names() {
        let side = |p: &str| Side {
            path: p.to_string(),
            mode: 0o100644,
            id: gix::ObjectId::null(gix::hash::Kind::Sha1),
        };
        let fc = |a: &str, b: &str| FileChange {
            status: Status::Renamed(100),
            old: Some(side(a)),
            new: Some(side(b)),
        };
        assert_eq!(stat_name(&fc("src/a.rs", "src/b.rs")), "src/{a.rs => b.rs}");
        assert_eq!(stat_name(&fc("a.rs", "b.rs")), "a.rs => b.rs");
        assert_eq!(stat_name(&fc("a/x/f", "b/x/f")), "{a => b}/x/f");
        assert_eq!(shorten_name("very/long/path/name.rs", 12), ".../name.rs");
    }
}
