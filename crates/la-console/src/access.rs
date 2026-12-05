//! Point d'accès unique aux fichiers en lecture (phase 1).
//!
//! Toute lecture de contenu passe par [`open`]. Ailleurs, l'ouverture directe
//! d'un fichier est interdite (règle `clippy` `disallowed-methods`).
//!
//! Règles appliquées à chaque ouverture, sur toutes les plateformes :
//!
//! - confinement : le chemin est résolu sous la racine, puis ouvert à travers
//!   la racine ouverte avec `cap-std` ; un chemin modifié entre la
//!   vérification et l'ouverture ne peut pas en sortir (D1.8) ;
//! - seuls les fichiers ordinaires et les dossiers sont ouverts ; un
//!   périphérique, une FIFO ou une socket est refusé, sans liste de noms, et
//!   l'ouverture ne bloque jamais (D1.10, règle 1) ;
//! - après ouverture, le nom réel du fichier est redemandé au système, puis
//!   contrôlé (racine et fichiers sensibles), et on vérifie qu'il désigne bien
//!   le fichier ouvert (D1.10, règle 2) ;
//! - `:` est refusé dans les chemins (D1.10, règle 3, dans `resolve`) ;
//! - un fichier à liens multiples est lisible (D1.6).

use std::path::{Path, PathBuf};

use crate::config::Sensibles;
use crate::platform;
use crate::resolve::Resolver;

#[derive(Debug, thiserror::Error)]
pub enum AccessError {
    /// Refus de sécurité.
    #[error("{0}")]
    Denied(String),
    /// Fichier sensible (chemin relatif réel) : refus de sécurité.
    #[error("sensitive file: {0}")]
    Sensitive(String),
    /// Échec ordinaire (fichier absent, dossier attendu comme fichier...).
    #[error("{0}")]
    Fail(String),
}

/// Fichier ordinaire ouvert en lecture et contrôlé.
#[derive(Debug)]
pub struct OpenedFile {
    pub file: std::fs::File,
    pub len: u64,
}

/// Résultat d'une ouverture contrôlée.
#[derive(Debug)]
pub enum Opened {
    File(OpenedFile),
    /// Dossier contrôlé ; chemin absolu réel, à parcourir.
    Dir(PathBuf),
}

/// Ouvre `input`, relatif à la racine, en appliquant toutes les règles.
pub fn open(
    resolver: &Resolver,
    sensibles: &Sensibles,
    input: &str,
) -> Result<Opened, AccessError> {
    let target = resolver
        .resolve_read(input)
        .map_err(|err| AccessError::Denied(format!("{input}: {err}")))?;
    let root = resolver.root();
    let rel = target
        .strip_prefix(root)
        .map_err(|_| AccessError::Denied(format!("{input}: path outside root")))?
        .to_path_buf();
    let lmeta = std::fs::symlink_metadata(&target)
        .map_err(|err| AccessError::Fail(format!("{input}: {err}")))?;
    check_sensitive(sensibles, &rel, lmeta.is_dir())?;
    let cap_rel: &Path = if rel.as_os_str().is_empty() {
        Path::new(".")
    } else {
        &rel
    };

    if lmeta.is_dir() {
        let dir = resolver
            .root_dir()
            .open_dir(cap_rel)
            .map_err(|err| open_error(input, err))?;
        let handle = dir.into_std_file();
        verify_real_name(resolver, sensibles, &target, &handle, true)?;
        return Ok(Opened::Dir(target));
    }

    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        // Une FIFO ouverte sans ce drapeau bloque jusqu'à l'arrivée d'un
        // écrivain : on ouvre sans bloquer, puis on refuse tout ce qui n'est
        // pas un fichier ordinaire.
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = resolver
        .root_dir()
        .open_with(cap_rel, &options)
        .map_err(|err| open_error(input, err))?
        .into_std();
    let meta = file
        .metadata()
        .map_err(|err| AccessError::Denied(format!("{input}: {err}")))?;
    if meta.is_dir() {
        return Err(AccessError::Fail(format!("{input}: not a regular file")));
    }
    if !meta.is_file() {
        return Err(AccessError::Denied(format!(
            "{input}: special file refused (not a regular file)"
        )));
    }
    verify_real_name(resolver, sensibles, &target, &file, false)?;
    Ok(Opened::File(OpenedFile {
        file,
        len: meta.len(),
    }))
}

/// Ouvre `input` et exige un fichier ordinaire.
pub fn open_file(
    resolver: &Resolver,
    sensibles: &Sensibles,
    input: &str,
) -> Result<OpenedFile, AccessError> {
    match open(resolver, sensibles, input)? {
        Opened::File(file) => Ok(file),
        Opened::Dir(_) => Err(AccessError::Fail(format!("{input}: not a regular file"))),
    }
}

fn check_sensitive(sensibles: &Sensibles, rel: &Path, is_dir: bool) -> Result<(), AccessError> {
    let rel_str = platform::path_to_slash(rel);
    if sensibles.is_sensitive(&rel_str, is_dir) {
        return Err(AccessError::Sensitive(rel_str));
    }
    Ok(())
}

/// Règle 2 : redemande au système le nom réel du chemin ouvert, le contrôle,
/// et vérifie qu'il désigne bien le fichier ouvert.
fn verify_real_name(
    resolver: &Resolver,
    sensibles: &Sensibles,
    target: &Path,
    handle: &std::fs::File,
    is_dir: bool,
) -> Result<(), AccessError> {
    let changed =
        || AccessError::Denied(format!("{}: file changed during access", target.display()));
    let real = platform::canonicalize(target).map_err(|_| changed())?;
    let real_rel = real.strip_prefix(resolver.root()).map_err(|_| {
        AccessError::Denied(format!(
            "{}: symlink resolves outside root",
            target.display()
        ))
    })?;
    check_sensitive(sensibles, real_rel, is_dir)?;
    let opened = handle
        .try_clone()
        .and_then(same_file::Handle::from_file)
        .map_err(|_| changed())?;
    let named = same_file::Handle::from_path(&real).map_err(|_| changed())?;
    if opened != named {
        return Err(changed());
    }
    Ok(())
}

/// Erreur d'ouverture : une tentative de sortie de la racine détectée par
/// `cap-std` (erreur sans code système) est un refus ; le reste est un échec.
fn open_error(input: &str, err: std::io::Error) -> AccessError {
    if err.kind() == std::io::ErrorKind::PermissionDenied && err.raw_os_error().is_none() {
        AccessError::Denied(format!("{input}: path leads outside root"))
    } else {
        AccessError::Fail(format!("{input}: {err}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn setup() -> (tempfile::TempDir, Resolver) {
        let dir = tempfile::tempdir().unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        (dir, resolver)
    }

    fn read(opened: OpenedFile) -> String {
        let mut text = String::new();
        let mut file = opened.file;
        file.read_to_string(&mut text).unwrap();
        text
    }

    #[test]
    fn reads_regular_file() {
        let (dir, r) = setup();
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        let f = open_file(&r, &Sensibles::none(), "a.txt").unwrap();
        assert_eq!(f.len, 1);
        assert_eq!(read(f), "x");
    }

    #[test]
    fn root_and_subdirs_open_as_dirs() {
        let (dir, r) = setup();
        std::fs::create_dir(dir.path().join("d")).unwrap();
        assert!(matches!(
            open(&r, &Sensibles::none(), "."),
            Ok(Opened::Dir(_))
        ));
        assert!(matches!(
            open(&r, &Sensibles::none(), "d"),
            Ok(Opened::Dir(_))
        ));
        assert!(matches!(
            open_file(&r, &Sensibles::none(), "d"),
            Err(AccessError::Fail(_))
        ));
    }

    #[test]
    fn missing_file_is_a_fail() {
        let (_dir, r) = setup();
        assert!(matches!(
            open(&r, &Sensibles::none(), "nope.txt"),
            Err(AccessError::Fail(_))
        ));
    }

    #[test]
    fn sensitive_file_and_sensitive_dir_content_are_denied() {
        let (dir, r) = setup();
        std::fs::write(dir.path().join(".env"), "S=1").unwrap();
        std::fs::create_dir(dir.path().join(".aws")).unwrap();
        std::fs::write(dir.path().join(".aws/credentials"), "k").unwrap();
        let s = Sensibles::new(&[".env", ".aws/"]).unwrap();
        for input in [".env", ".aws/credentials", ".aws"] {
            assert!(
                matches!(open(&r, &s, input), Err(AccessError::Sensitive(_))),
                "{input}"
            );
        }
    }

    #[test]
    fn symlink_to_sensitive_file_is_denied_by_real_name() {
        let (dir, r) = setup();
        std::fs::write(dir.path().join(".env"), "S=1").unwrap();
        if !platform::testutil::symlink_or_skip(&dir.path().join(".env"), &dir.path().join("x")) {
            return;
        }
        let s = Sensibles::new(&[".env"]).unwrap();
        let err = open(&r, &s, "x").unwrap_err();
        assert!(matches!(err, AccessError::Sensitive(rel) if rel == ".env"));
    }

    #[test]
    fn hardlinked_file_is_readable() {
        let (dir, r) = setup();
        std::fs::write(dir.path().join("a.txt"), "x").unwrap();
        std::fs::hard_link(dir.path().join("a.txt"), dir.path().join("b.txt")).unwrap();
        assert_eq!(
            read(open_file(&r, &Sensibles::none(), "b.txt").unwrap()),
            "x"
        );
    }

    #[cfg(unix)]
    #[test]
    fn fifo_is_denied_without_blocking() {
        let (dir, r) = setup();
        let ok = std::process::Command::new("mkfifo")
            .arg(dir.path().join("p"))
            .status()
            .unwrap();
        assert!(ok.success());
        assert!(matches!(
            open(&r, &Sensibles::none(), "p"),
            Err(AccessError::Denied(_))
        ));
    }

    /// D1.8 : un chemin remplacé en boucle par un lien vers l'extérieur
    /// pendant les lectures ne doit jamais donner le contenu extérieur.
    #[cfg(unix)]
    #[test]
    fn swapping_path_for_outside_symlink_never_leaks() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let (dir, r) = setup();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret"), "OUTSIDE").unwrap();
        let root = dir.path().to_path_buf();
        std::fs::write(root.join("f"), "inside").unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let swapper = {
            let stop = stop.clone();
            let root = root.clone();
            let secret = outside.path().join("secret");
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let tmp = root.join("f.tmp");
                    let _ = std::fs::remove_file(&tmp);
                    let _ = std::os::unix::fs::symlink(&secret, &tmp);
                    let _ = std::fs::rename(&tmp, root.join("f"));
                    let _ = std::fs::write(root.join("f.tmp2"), "inside");
                    let _ = std::fs::rename(root.join("f.tmp2"), root.join("f"));
                }
            })
        };
        for _ in 0..2000 {
            if let Ok(opened) = open_file(&r, &Sensibles::none(), "f") {
                assert_ne!(read(opened), "OUTSIDE", "lecture hors de la racine");
            }
        }
        stop.store(true, Ordering::Relaxed);
        swapper.join().unwrap();
    }
}
