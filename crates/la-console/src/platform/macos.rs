//! macOS implementations of the platform primitives — the targeted platform
//! (decision 2026-11-24). Linux runs the same code (kept in the CI matrix);
//! behavior is identical to the v1 unix-only code. The `std::os::unix::*`
//! APIs stay: this is unix code, the module is just named after the target.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{hardlink_escape_ids, FileId};

pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    fs::canonicalize(path)
}

pub fn file_id(meta: &fs::Metadata) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    Some(FileId {
        dev: meta.dev(),
        ino: meta.ino(),
    })
}

/// Identité et nombre de liens de `path`, sans suivre un lien symbolique.
pub fn link_info(path: &Path) -> Option<(FileId, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::symlink_metadata(path).ok()?;
    Some((file_id(&meta)?, meta.nlink()))
}

pub fn file_id_of_path(path: &Path) -> Option<FileId> {
    fs::metadata(path).ok().and_then(|meta| file_id(&meta))
}

/// A hardlink escapes the root when the target lives on another device, or
/// when it is a file with a link count above 1 (visible on macOS/Linux). Any
/// uncertainty (unreadable metadata, no file id) is fail-closed: escape.
pub fn hardlink_escape(root: &Path, target: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(root_meta), Ok(target_meta)) = (fs::metadata(root), fs::symlink_metadata(target))
    else {
        return true;
    };
    match (file_id(&root_meta), file_id(&target_meta)) {
        (Some(root_id), Some(target_id)) => {
            hardlink_escape_ids(&root_id, &target_id)
                || (target_meta.is_file() && target_meta.nlink() > 1)
        }
        _ => true,
    }
}

/// Lecture (D1.6) : refuse seulement une cible sur un autre périphérique que
/// la racine ; un fichier à liens multiples (pnpm) reste lisible.
/// Incertitude : refus.
pub fn foreign_device(root: &Path, target: &Path) -> bool {
    let (Ok(root_meta), Ok(target_meta)) = (fs::metadata(root), fs::symlink_metadata(target))
    else {
        return true;
    };
    match (file_id(&root_meta), file_id(&target_meta)) {
        (Some(root_id), Some(target_id)) => hardlink_escape_ids(&root_id, &target_id),
        _ => true,
    }
}

#[doc(hidden)]
pub mod testutil {
    use std::path::Path;

    pub fn symlink(original: &Path, link: &Path) -> std::io::Result<()> {
        std::os::unix::fs::symlink(original, link)
    }
}
