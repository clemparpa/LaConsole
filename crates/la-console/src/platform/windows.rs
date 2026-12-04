//! Windows-native implementations (docs/securite.md, « Plateformes »); any
//! uncertainty is fail-closed.
//!
//! Note on file identity: `std::os::windows::fs::MetadataExt::
//! {volume_serial_number, file_index}` is nightly-only and `same-file` 1.x
//! only exposes `dev()`/`ino()` on unix, so the id is read from the path via
//! `winapi-util` (`GetFileInformationByHandle`: volume serial + file index +
//! link count); `file_id(&Metadata)` returns `None` on Windows.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{hardlink_escape_ids, FileId};

/// `dunce::canonicalize`: like `fs::canonicalize` but without the verbatim
/// `\\?\` prefix, so path comparisons stay byte-comparable with user input.
pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

pub fn file_id(_meta: &fs::Metadata) -> Option<FileId> {
    None
}

/// `(FileId, link count)` read from the path via `GetFileInformationByHandle`.
fn file_info(path: &Path) -> Option<(FileId, u64)> {
    let handle = winapi_util::Handle::from_path_any(path).ok()?;
    let info = winapi_util::file::information(&handle).ok()?;
    Some((
        FileId {
            dev: info.volume_serial_number(),
            ino: info.file_index(),
        },
        info.number_of_links(),
    ))
}

/// Identité et nombre de liens de `path` (`GetFileInformationByHandle`).
/// Un lien symbolique est suivi : c'est sa cible qui est décrite.
pub fn link_info(path: &Path) -> Option<(FileId, u64)> {
    file_info(path)
}

pub fn file_id_of_path(path: &Path) -> Option<FileId> {
    file_info(path).map(|(id, _)| id)
}

/// Refuses when the target lives on another volume than the root, or when
/// its link count is above 1 (hardlink, visible on Windows too via
/// `nNumberOfLinks`). Any uncertainty (handle unavailable) is fail-closed:
/// escape. Residual: on ReFS the 64-bit file index is not guaranteed unique
/// (same caveat as same-file), documented in docs/securite.md.
pub fn hardlink_escape(root: &Path, target: &Path) -> bool {
    match (file_info(root), file_info(target)) {
        (Some((root_id, _)), Some((target_id, nlink))) => {
            hardlink_escape_ids(&root_id, &target_id) || nlink > 1
        }
        _ => true,
    }
}

/// Lecture (D1.6) : refuse seulement une cible sur un autre volume que la
/// racine ; un fichier à liens multiples reste lisible. Incertitude : refus.
pub fn foreign_device(root: &Path, target: &Path) -> bool {
    match (file_info(root), file_info(target)) {
        (Some((root_id, _)), Some((target_id, _))) => hardlink_escape_ids(&root_id, &target_id),
        _ => true,
    }
}

#[doc(hidden)]
pub mod testutil {
    use std::path::Path;

    pub fn symlink(original: &Path, link: &Path) -> std::io::Result<()> {
        if std::fs::metadata(original)
            .map(|meta| meta.is_dir())
            .unwrap_or(false)
        {
            std::os::windows::fs::symlink_dir(original, link)
        } else {
            std::os::windows::fs::symlink_file(original, link)
        }
    }
}
