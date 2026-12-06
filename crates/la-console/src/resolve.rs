use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::platform;

#[derive(Debug, thiserror::Error)]
pub enum Denied {
    #[error("path escapes root via parent directory")]
    ParentDirEscape,
    #[error("path contains NUL byte")]
    NulByte,
    #[error("windows-style path refused (drive letter, backslash or UNC prefix)")]
    WindowsPath,
    #[error("symlink resolves outside root")]
    SymlinkEscape,
    #[error("hardlink or foreign device outside root")]
    HardlinkEscape,
    #[error("':' refused in paths (alternate data streams)")]
    Colon,
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone)]
pub struct Resolver {
    root: PathBuf,
    /// Racine ouverte avec `cap-std` : toute ouverture passe par elle et ne
    /// peut pas en sortir, même si un chemin change entre la vérification et
    /// l'ouverture (D1.8).
    dir: Arc<cap_std::fs::Dir>,
}

impl Resolver {
    pub fn new(root: &Path) -> Result<Self, Denied> {
        let root = platform::canonicalize(root)?;
        let dir = cap_std::fs::Dir::open_ambient_dir(&root, cap_std::ambient_authority())?;
        Ok(Self {
            root,
            dir: Arc::new(dir),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn root_dir(&self) -> &cap_std::fs::Dir {
        &self.dir
    }

    /// Résolution pour écrire : refuse aussi les fichiers à liens multiples.
    pub fn resolve(&self, input: &str) -> Result<PathBuf, Denied> {
        let raw = normalize(input)?;
        let target = canonical_within(&self.root, &raw)?;
        check_hardlink(&self.root, &target)?;
        Ok(target)
    }

    /// Résolution d'une entrée de dossier (`rm`, `mv`) : le dossier parent
    /// est résolu, le dernier composant ne l'est pas. Un lien est donc
    /// désigné lui-même, pas sa cible, comme dans un shell. `None` : le
    /// chemin désigne la racine.
    pub fn resolve_entry(&self, input: &str) -> Result<Option<PathBuf>, Denied> {
        let raw = normalize(input)?;
        let Some(name) = raw.file_name().map(|name| name.to_os_string()) else {
            return Ok(None);
        };
        let parent = raw.parent().unwrap_or_else(|| Path::new(""));
        let parent = canonical_within(&self.root, parent)?;
        Ok(Some(parent.join(name)))
    }

    /// Résolution pour lire : un fichier à liens multiples est accepté
    /// (D1.6, dépendances installées par pnpm) ; une cible sur un autre
    /// périphérique que la racine reste refusée.
    pub fn resolve_read(&self, input: &str) -> Result<PathBuf, Denied> {
        let raw = normalize(input)?;
        let target = canonical_within(&self.root, &raw)?;
        if fs::symlink_metadata(&target).is_ok() && platform::foreign_device(&self.root, &target) {
            return Err(Denied::HardlinkEscape);
        }
        Ok(target)
    }
}

pub fn resolve(root: &Path, input: &str) -> Result<PathBuf, Denied> {
    Resolver::new(root)?.resolve(input)
}

fn normalize(input: &str) -> Result<PathBuf, Denied> {
    if input.contains('\0') {
        return Err(Denied::NulByte);
    }
    // Fail-closed on every OS: a Windows-style path (drive letter, backslash,
    // UNC/verbatim prefix) is never a valid input for the confinement.
    if platform::looks_like_windows_path(input) {
        return Err(Denied::WindowsPath);
    }
    // Règle générique D1.10 : `:` n'a d'usage que pour les flux alternatifs
    // NTFS ; il est refusé partout, sur toutes les plateformes.
    if input.contains(':') {
        return Err(Denied::Colon);
    }
    let mut normalized = PathBuf::new();
    for component in Path::new(input).components() {
        match component {
            Component::ParentDir => return Err(Denied::ParentDirEscape),
            Component::CurDir => {}
            Component::Prefix(_) => return Err(Denied::WindowsPath),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::Normal(seg) => normalized.push(seg),
        }
    }
    Ok(normalized)
}

/// Chemin canonique contrôlé, dans la racine. Un chemin qui commence par
/// `/` (D5.26) est d'abord lu comme un chemin de l'hôte : sous la racine, il
/// est gardé ; sinon il est relatif à la racine, comme dans un chroot
/// (`pwd` affiche `/`).
fn canonical_within(root: &Path, raw: &Path) -> Result<PathBuf, Denied> {
    if raw.has_root() {
        if let Ok(target) = canonical(raw) {
            if target.starts_with(root) {
                return Ok(target);
            }
        }
        let relative: PathBuf = raw
            .components()
            .filter(|c| matches!(c, Component::Normal(_)))
            .collect();
        return canonical_within(root, &relative);
    }
    let target = canonical(&root.join(raw))?;
    if !target.starts_with(root) {
        return Err(Denied::SymlinkEscape);
    }
    Ok(target)
}

/// Forme canonique de `joined` : la plus longue partie existante est rendue
/// canonique (liens suivis), le reste lui est ajouté tel quel.
fn canonical(joined: &Path) -> Result<PathBuf, Denied> {
    canonical_at(joined, 0)
}

/// Liens suivis au plus, comme `MAXSYMLINKS`.
const MAX_LINK_HOPS: usize = 40;

fn canonical_at(joined: &Path, hops: usize) -> Result<PathBuf, Denied> {
    let mut probe = joined.to_path_buf();
    while fs::symlink_metadata(&probe).is_err() {
        match probe.parent() {
            Some(parent) if parent != probe => probe = parent.to_path_buf(),
            _ => break,
        }
    }
    let remainder = joined
        .strip_prefix(&probe)
        .unwrap_or_else(|_| Path::new(""));
    // Partie absente : `..` n'y serait jamais résolu (cible de lien).
    if remainder
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(Denied::SymlinkEscape);
    }
    let canonical_probe = match platform::canonicalize(&probe) {
        Ok(path) => path,
        // D6b.8 (défaut 11) : lien dont la cible manque. Sa cible est
        // résolue ici, pour que le confinement la juge : un lien sortant est
        // refusé pareil, que sa cible existe ou non.
        Err(err) if fs::symlink_metadata(&probe).is_ok_and(|m| m.is_symlink()) => {
            if hops >= MAX_LINK_HOPS {
                return Err(Denied::SymlinkEscape);
            }
            let link = fs::read_link(&probe).map_err(|_| Denied::Io(err))?;
            let base = probe.parent().unwrap_or_else(|| Path::new("/"));
            let target = canonical_at(&base.join(link), hops + 1)?;
            return Ok(target.join(remainder));
        }
        Err(err) => return Err(err.into()),
    };
    Ok(if remainder.as_os_str().is_empty() {
        canonical_probe
    } else {
        canonical_probe.join(remainder)
    })
}

fn check_hardlink(root: &Path, target: &Path) -> Result<(), Denied> {
    if fs::symlink_metadata(target).is_ok() && platform::hardlink_escape(root, target) {
        return Err(Denied::HardlinkEscape);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rejects_nul() {
        assert!(matches!(normalize("a\0b"), Err(Denied::NulByte)));
    }

    #[test]
    fn normalize_rejects_parent_dir() {
        assert!(matches!(normalize("../x"), Err(Denied::ParentDirEscape)));
        assert!(matches!(
            normalize("/etc/../x"),
            Err(Denied::ParentDirEscape)
        ));
    }

    #[test]
    fn normalize_keeps_absolute_verbatim() {
        assert_eq!(normalize("/etc/passwd").unwrap(), Path::new("/etc/passwd"));
    }

    #[test]
    fn normalize_collapses_curdir_and_double_slash() {
        assert_eq!(normalize("./a//b/").unwrap(), Path::new("a/b"));
    }

    #[test]
    fn normalize_rejects_windows_style_paths_fail_closed() {
        for bad in [
            "C:\\foo",
            "C:/foo",
            "c:foo",
            "\\\\server\\share",
            "\\\\?\\C:\\x",
            "a:b",
        ] {
            assert!(matches!(normalize(bad), Err(Denied::WindowsPath)), "{bad}");
        }
        // On macOS/Linux a backslash is never a separator: refused fail-closed too.
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        for bad in ["a\\b", "src\\a.rs"] {
            assert!(matches!(normalize(bad), Err(Denied::WindowsPath)), "{bad}");
        }
    }

    #[test]
    fn canonical_within_reads_absolute_outside_root_from_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let resolver_root = platform::canonicalize(dir.path()).unwrap();
        // D5.26 : un chemin en `/` hors de la racine sur l'hôte est relatif à
        // la racine, comme dans un chroot.
        let outside = dir.path().parent().unwrap().join("la-console-outside.txt");
        let target = canonical_within(&resolver_root, &outside).unwrap();
        assert!(target.starts_with(&resolver_root), "{}", target.display());
        assert!(target.ends_with("la-console-outside.txt"));
    }

    #[test]
    fn canonical_within_accepts_absolute_via_symlinked_root() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("ok.txt"), b"ok").unwrap();
        let link_parent = tempfile::tempdir().unwrap();
        let link = link_parent.path().join("rootlink");
        assert!(platform::testutil::symlink_or_skip(dir.path(), &link));
        let resolver = Resolver::new(&link).unwrap();
        // `canonical_within` takes an already-normalized path: an absolute
        // path through the symlinked root must land inside the canonical root.
        let abs = link.join("ok.txt");
        let resolved = canonical_within(resolver.root(), &abs).unwrap();
        assert!(resolved.starts_with(resolver.root()));
    }

    #[test]
    fn resolve_entry_keeps_the_last_component() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let root = resolver.root().to_path_buf();
        fs::create_dir(root.join("d")).unwrap();
        fs::write(root.join("d/a.txt"), "x").unwrap();
        assert_eq!(
            resolver.resolve_entry("./d//a.txt").unwrap(),
            Some(root.join("d/a.txt"))
        );
        assert_eq!(resolver.resolve_entry("d/").unwrap(), Some(root.join("d")));
        assert_eq!(resolver.resolve_entry("").unwrap(), None);
        assert_eq!(resolver.resolve_entry(".").unwrap(), None);
        assert!(resolver.resolve_entry("../x").is_err());
        if platform::testutil::symlink_or_skip(&root.join("d/a.txt"), &root.join("link")) {
            assert_eq!(
                resolver.resolve_entry("link").unwrap(),
                Some(root.join("link"))
            );
        }
        if platform::testutil::symlink_or_skip(&root.join("d"), &root.join("dl")) {
            assert_eq!(
                resolver.resolve_entry("dl/a.txt").unwrap(),
                Some(root.join("d/a.txt"))
            );
        }
        let outside = tempfile::tempdir().unwrap();
        if platform::testutil::symlink_or_skip(outside.path(), &root.join("out")) {
            assert!(resolver.resolve_entry("out/x").is_err());
            assert_eq!(
                resolver.resolve_entry("out").unwrap(),
                Some(root.join("out"))
            );
        }
    }

    #[test]
    fn resolver_reuses_canonical_root() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        assert!(resolver.root().is_absolute());
        let resolved = resolver.resolve("x.txt").unwrap();
        assert!(resolved.starts_with(resolver.root()));
    }
}
