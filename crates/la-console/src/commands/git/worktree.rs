//! Index et arbre de travail (D6.23), sans écrire dans `.git` (D6.13).
//!
//! La console compare elle-même l'index à l'arbre de travail : métadonnées
//! d'abord, puis contenu lu par l'accès confiné de la console (règles des
//! fichiers sensibles, bornes de lecture), sans aucun filtre. Le contenu
//! d'un fichier sensible n'est jamais lu : s'il a changé d'après ses
//! métadonnées, il est modifié, contenu inconnu.
//!
//! Pour réutiliser le moteur de diff, l'index et l'arbre de travail sont
//! représentés par des arbres git calculés en mémoire ([`Overlay`]), jamais
//! écrits.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use gix::bstr::ByteSlice;

use super::Git;
use crate::commands::ExecError;

/// Objets calculés en mémoire (arbres de l'index, blobs de l'arbre de
/// travail), consultés avant la base d'objets du dépôt.
#[derive(Default)]
pub(super) struct Overlay {
    objects: RefCell<HashMap<gix::ObjectId, (gix::object::Kind, Vec<u8>)>>,
    /// Identifiants de contenus non lus (sensible, trop gros, illisible).
    unknown: RefCell<HashSet<gix::ObjectId>>,
}

impl Overlay {
    fn insert(&self, kind: gix::object::Kind, data: Vec<u8>) -> Result<gix::ObjectId, ExecError> {
        let id = gix::objs::compute_hash(gix::hash::Kind::Sha1, kind, &data)
            .map_err(|err| ExecError::Fail(format!("git: {err}")))?;
        self.objects.borrow_mut().insert(id, (kind, data));
        Ok(id)
    }

    /// Identifiant d'un contenu inconnu pour `path` (jamais lu).
    fn unknown(&self, path: &str) -> Result<gix::ObjectId, ExecError> {
        let marker = format!("la-console: unread content of {path}");
        let id = gix::objs::compute_hash(
            gix::hash::Kind::Sha1,
            gix::object::Kind::Blob,
            marker.as_bytes(),
        )
        .map_err(|err| ExecError::Fail(format!("git: {err}")))?;
        self.objects
            .borrow_mut()
            .insert(id, (gix::object::Kind::Blob, Vec::new()));
        self.unknown.borrow_mut().insert(id);
        Ok(id)
    }

    pub(super) fn is_unknown(&self, id: &gix::ObjectId) -> bool {
        self.unknown.borrow().contains(id)
    }

    pub(super) fn contains(&self, id: &gix::ObjectId) -> bool {
        self.objects.borrow().contains_key(id)
    }

    pub(super) fn get(&self, id: &gix::oid) -> Option<(gix::object::Kind, Vec<u8>)> {
        self.objects.borrow().get(id).cloned()
    }
}

/// Accès aux objets : la couche en mémoire, puis le dépôt.
pub(super) struct Objects<'g, 'a> {
    pub git: &'g Git<'a>,
}

impl gix::objs::Find for Objects<'_, '_> {
    fn try_find<'b>(
        &self,
        id: &gix::oid,
        buffer: &'b mut Vec<u8>,
    ) -> gix::error::Result<Option<gix::objs::Data<'b>>> {
        if let Some((kind, data)) = self.git.overlay.get(id) {
            buffer.clear();
            buffer.extend_from_slice(&data);
            return Ok(Some(gix::objs::Data {
                kind,
                object_hash: gix::hash::Kind::Sha1,
                data: buffer.as_slice(),
            }));
        }
        self.git.repo.repo.objects.try_find(id, buffer)
    }
}

impl gix::objs::FindHeader for Objects<'_, '_> {
    fn try_header(&self, id: &gix::oid) -> gix::error::Result<Option<gix::objs::Header>> {
        if let Some((kind, data)) = self.git.overlay.get(id) {
            return Ok(Some(gix::objs::Header {
                kind,
                size: data.len() as u64,
            }));
        }
        self.git.repo.repo.objects.try_header(id)
    }
}

/// Entrée suivie de l'index (étape 0).
#[derive(Debug, Clone)]
pub(super) struct Tracked {
    pub path: String,
    pub mode: u32,
    pub id: gix::ObjectId,
    stat: gix::index::entry::Stat,
}

/// Index lu (jamais rafraîchi ni réécrit).
pub(super) struct Index {
    pub entries: Vec<Tracked>,
    /// Chemins en conflit (étapes 1 à 3), triés.
    pub unmerged: Vec<String>,
    /// Étapes présentes pour chaque chemin en conflit (bits 1, 2, 4 pour
    /// les étapes 1, 2, 3).
    pub unmerged_stages: Vec<u8>,
    /// Date de l'index (secondes) : une entrée aussi récente est vérifiée
    /// par son contenu (« racy git »).
    timestamp_secs: u32,
}

pub(super) fn read_index(git: &Git) -> Result<Index, ExecError> {
    let repo = &git.repo.repo;
    if !repo.index_path().exists() {
        return Ok(Index {
            entries: Vec::new(),
            unmerged: Vec::new(),
            unmerged_stages: Vec::new(),
            timestamp_secs: 0,
        });
    }
    let file = repo.open_index().map_err(|err| {
        ExecError::Fail(format!(
            "git: cannot read the index: {}",
            git.repo.scrub(err)
        ))
    })?;
    let mut entries = Vec::new();
    let mut unmerged = Vec::new();
    let mut unmerged_stages: Vec<u8> = Vec::new();
    for entry in file.entries() {
        let path = entry.path(&file).to_str_lossy().into_owned();
        if !safe_path(&path) {
            continue;
        }
        let stage = entry.stage_raw();
        if stage != 0 {
            if unmerged.last() != Some(&path) {
                unmerged.push(path);
                unmerged_stages.push(0);
            }
            if let Some(mask) = unmerged_stages.last_mut() {
                *mask |= 1 << (stage.min(3) - 1);
            }
            continue;
        }
        let mode = match entry.mode {
            gix::index::entry::Mode::FILE_EXECUTABLE => 0o100755,
            gix::index::entry::Mode::SYMLINK => 0o120000,
            gix::index::entry::Mode::COMMIT => 0o160000,
            gix::index::entry::Mode::DIR => continue,
            _ => 0o100644,
        };
        entries.push(Tracked {
            path,
            mode,
            id: entry.id,
            stat: entry.stat,
        });
    }
    let timestamp_secs = std::fs::metadata(repo.index_path())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as u32)
        .unwrap_or(u32::MAX);
    Ok(Index {
        entries,
        unmerged,
        unmerged_stages,
        timestamp_secs,
    })
}

/// Un chemin d'index utilisable : relatif, sans `..`.
fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != "..")
}

/// État d'un fichier suivi dans l'arbre de travail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WtState {
    Unchanged,
    /// Modifié : nouveau mode et identifiant du contenu (inconnu si non lu).
    Modified {
        mode: u32,
        id: gix::ObjectId,
    },
    Deleted,
}

/// Compare une entrée de l'index à l'arbre de travail.
pub(super) fn worktree_state(
    git: &Git,
    index: &Index,
    entry: &Tracked,
) -> Result<WtState, ExecError> {
    if entry.mode == 0o160000 {
        return Ok(WtState::Unchanged);
    }
    let full = git.repo.root().join(&entry.path);
    let meta = match gix::index::fs::Metadata::from_path_no_follow(&full) {
        Ok(meta) => meta,
        Err(_) => return Ok(WtState::Deleted),
    };
    if meta.is_dir() {
        return Ok(WtState::Deleted);
    }
    let fs_mode = if meta.is_symlink() {
        0o120000
    } else if cfg!(unix) {
        if meta.is_executable() {
            0o100755
        } else {
            0o100644
        }
    } else if entry.mode == 0o120000 {
        0o100644
    } else {
        // Sans bit exécutable fiable (Windows), le mode de l'index est gardé.
        entry.mode
    };
    let stat = gix::index::entry::Stat::from_fs(&meta).ok();
    let options = gix::index::entry::stat::Options {
        trust_ctime: false,
        check_stat: false,
        use_nsec: false,
        use_stdev: false,
    };
    let stat_same = stat.is_some_and(|s| entry.stat.matches(&s, options));
    let racy = entry.stat.mtime.secs >= index.timestamp_secs;
    if stat_same && !racy && fs_mode == entry.mode {
        return Ok(WtState::Unchanged);
    }
    let sensitive = git.sensibles.is_sensitive(&entry.path, false);
    let id = if fs_mode == 0o120000 {
        let target = std::fs::read_link(&full)
            .map_err(|err| ExecError::Fail(format!("git: {}: {}", entry.path, err.kind())))?;
        let target = crate::platform::path_to_slash(&target);
        git.overlay
            .insert(gix::object::Kind::Blob, target.into_bytes())?
    } else if sensitive {
        if stat_same && fs_mode == entry.mode {
            // Récent mais identique en métadonnées : supposé inchangé, le
            // contenu d'un fichier sensible n'étant jamais lu.
            return Ok(WtState::Unchanged);
        }
        git.overlay.unknown(&entry.path)?
    } else {
        match crate::commands::read_bounded(git.ctx, &entry.path) {
            Ok(data) => git.overlay.insert(gix::object::Kind::Blob, data)?,
            Err(_) => git.overlay.unknown(&entry.path)?,
        }
    };
    if id == entry.id && fs_mode == entry.mode {
        return Ok(WtState::Unchanged);
    }
    Ok(WtState::Modified { mode: fs_mode, id })
}

/// Arbre (en mémoire) de l'index, ou de l'arbre de travail si `worktree` :
/// les fichiers suivis tels qu'ils sont sur disque (les non suivis n'y sont
/// pas, comme dans `git diff`).
pub(super) fn tree_of_index(
    git: &Git,
    index: &Index,
    worktree: bool,
) -> Result<gix::ObjectId, ExecError> {
    let mut files = Vec::new();
    for entry in &index.entries {
        git.budget.check("git")?;
        let (mode, id) = if worktree {
            match worktree_state(git, index, entry)? {
                WtState::Unchanged => (entry.mode, entry.id),
                WtState::Modified { mode, id } => (mode, id),
                WtState::Deleted => continue,
            }
        } else {
            (entry.mode, entry.id)
        };
        files.push((entry.path.as_str(), mode, id));
    }
    build_tree(git, &files)
}

enum Node {
    File(u32, gix::ObjectId),
    Dir(BTreeMap<String, Node>),
}

fn build_tree(git: &Git, files: &[(&str, u32, gix::ObjectId)]) -> Result<gix::ObjectId, ExecError> {
    let mut root: BTreeMap<String, Node> = BTreeMap::new();
    for (path, mode, id) in files {
        let mut parts: Vec<&str> = path.split('/').collect();
        let name = parts.pop().unwrap_or_default();
        let mut dir = &mut root;
        for part in parts {
            let node = dir
                .entry(part.to_string())
                .or_insert_with(|| Node::Dir(BTreeMap::new()));
            if let Node::File(..) = node {
                *node = Node::Dir(BTreeMap::new());
            }
            let Node::Dir(children) = node else {
                unreachable!()
            };
            dir = children;
        }
        dir.insert(name.to_string(), Node::File(*mode, *id));
    }
    write_dir(git, &root)
}

fn write_dir(git: &Git, dir: &BTreeMap<String, Node>) -> Result<gix::ObjectId, ExecError> {
    use gix::objs::WriteTo;
    let mut tree = gix::objs::Tree::empty();
    for (name, node) in dir {
        let (mode, oid) = match node {
            Node::File(mode, id) => (entry_mode(*mode), *id),
            Node::Dir(children) => (
                gix::objs::tree::EntryKind::Tree.into(),
                write_dir(git, children)?,
            ),
        };
        tree.entries.push(gix::objs::tree::Entry {
            mode,
            filename: name.as_str().into(),
            oid,
        });
    }
    tree.entries.sort();
    let mut data = Vec::new();
    tree.write_to(&mut data)
        .map_err(|err| ExecError::Fail(format!("git: {err}")))?;
    git.overlay.insert(gix::object::Kind::Tree, data)
}

fn entry_mode(mode: u32) -> gix::objs::tree::EntryMode {
    use gix::objs::tree::EntryKind;
    match mode {
        0o100755 => EntryKind::BlobExecutable.into(),
        0o120000 => EntryKind::Link.into(),
        0o160000 => EntryKind::Commit.into(),
        _ => EntryKind::Blob.into(),
    }
}

/// Fichiers non suivis (chemins relatifs, triés). `exclude_standard` :
/// `.gitignore`, `.git/info/exclude` respectés (jamais la configuration
/// globale).
pub(super) fn untracked(
    git: &Git,
    index: &Index,
    exclude_standard: bool,
) -> Result<Vec<String>, ExecError> {
    let tracked: HashSet<&str> = index
        .entries
        .iter()
        .map(|e| e.path.as_str())
        .chain(index.unmerged.iter().map(String::as_str))
        .collect();
    let root = git.repo.root().to_path_buf();
    let mut walker = ignore::WalkBuilder::new(&root);
    walker
        .follow_links(false)
        .parents(false)
        .require_git(false)
        .hidden(false)
        .ignore(false)
        .git_global(false)
        .git_ignore(exclude_standard)
        .git_exclude(exclude_standard)
        .filter_entry(|e| e.file_name() != ".git")
        .sort_by_file_name(|a, b| a.cmp(b));
    let mut out = Vec::new();
    let mut seen = 0usize;
    for entry in walker.build() {
        git.budget.check("git")?;
        let Ok(entry) = entry else { continue };
        if entry.file_type().is_some_and(|t| t.is_dir()) {
            continue;
        }
        seen += 1;
        if seen > git.ctx.limits.max_ls_entries {
            return Err(ExecError::Limit(format!(
                "git: more than {} files in the working tree",
                git.ctx.limits.max_ls_entries
            )));
        }
        let Ok(rel) = entry.path().strip_prefix(&root) else {
            continue;
        };
        let rel = crate::platform::path_to_slash(rel);
        if !tracked.contains(rel.as_str()) {
            // D6b.8 : le contenu d'un dossier sensible ne se liste pas ; le
            // dossier seul apparaît, comme `git status` le regroupe.
            match git.ctx.sensibles.sensitive_parent(&rel) {
                Some(dir) => out.push(format!("{dir}/")),
                None => out.push(rel),
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Regroupe les non suivis comme `git status` : un dossier qui ne contient
/// aucun fichier suivi s'affiche `dossier/`.
pub(super) fn collapse_untracked(index: &Index, files: &[String]) -> Vec<String> {
    let mut tracked_dirs: HashSet<&str> = HashSet::new();
    for entry in &index.entries {
        let mut path = entry.path.as_str();
        while let Some((dir, _)) = path.rsplit_once('/') {
            tracked_dirs.insert(dir);
            path = dir;
        }
    }
    let mut out: Vec<String> = Vec::new();
    for file in files {
        let mut shown = file.clone();
        let mut prefix_end = 0;
        while let Some(pos) = file[prefix_end..].find('/') {
            let dir = &file[..prefix_end + pos];
            if !tracked_dirs.contains(dir) {
                shown = format!("{dir}/");
                break;
            }
            prefix_end += pos + 1;
        }
        if out.last() != Some(&shown) {
            out.push(shown);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_paths_must_stay_inside() {
        assert!(safe_path("a/b.txt"));
        for bad in ["", "/a", "a/../b", "../a", "a//b", "./a"] {
            assert!(!safe_path(bad), "{bad}");
        }
    }
}
