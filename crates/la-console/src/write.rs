//! Point d'accès unique aux fichiers en écriture (phase 4).
//!
//! Toute écriture de la console dans le repo passe par ce module, comme
//! toute lecture passe par [`crate::access`]. Règles appliquées à chaque
//! écriture, sur toutes les plateformes :
//!
//! - confinement : le chemin est résolu sous la racine ; le dossier parent
//!   est ouvert à travers la racine ouverte avec `cap-std`, puis on vérifie
//!   que le dossier ouvert est bien celui qui a été contrôlé. Les
//!   opérations suivantes sont relatives à ce dossier ouvert : un chemin
//!   modifié entre-temps ne les détourne pas ;
//! - zones protégées et fichiers sensibles (D4.4) : refus avant toute
//!   écriture ;
//! - écriture atomique (critère de la phase 4) : le contenu est écrit dans
//!   un fichier temporaire du même dossier, puis renommé sur la cible. Un
//!   échec laisse la cible intacte ;
//! - quota (D4.6) : les octets écrits par une requête sont comptés et
//!   bornés ;
//! - un fichier à liens multiples est refusé, comme un fichier spécial ;
//!   un nom finissant par `.` ou une espace est refusé (Windows les retire
//!   en silence, ce qui contournerait le contrôle du nom).

use std::ffi::OsString;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::config::Sensibles;
use crate::platform;
use crate::protected::Protected;
use crate::resolve::Resolver;
use crate::sink::DiskQuota;

#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// Refus de sécurité (chemin, zone protégée, fichier spécial...).
    #[error("{0}")]
    Denied(String),
    /// Quota d'écriture de la requête dépassé.
    #[error("{0}")]
    Limit(String),
    /// Échec ordinaire (dossier absent, cible qui est un dossier...).
    #[error("{0}")]
    Fail(String),
}

/// Ce qui existe à l'emplacement d'une cible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Existing {
    Nothing,
    File,
    Dir,
    /// Lien symbolique, désigné lui-même ([`Writer::entry`] seulement).
    Link,
}

/// Cible d'écriture contrôlée : chemin réel, relatif à la racine.
#[derive(Debug, Clone)]
pub struct Target {
    /// Chemin relatif réel, avec des `/` (messages, contrôles).
    pub rel: String,
    parent: PathBuf,
    name: OsString,
    pub existing: Existing,
}

impl Target {
    /// Dernier composant du chemin.
    pub fn name(&self) -> &std::ffi::OsStr {
        &self.name
    }
}

/// Noms, dans le dossier de `path`, des entrées qui sont `path` lui-même
/// sous un autre nom (`name` est celui demandé). Sur un système insensible
/// à la casse, c'est le vrai nom ; un lien dur en est un aussi. Vide si
/// `path` n'existe pas.
fn same_entry_names(
    path: &Path,
    name: &std::ffi::OsStr,
) -> Result<Vec<std::ffi::OsString>, String> {
    let Some((id, _)) = platform::link_info(path) else {
        return match std::fs::symlink_metadata(path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            _ => Err("identity of an existing entry unreadable".to_string()),
        };
    };
    let dir = path.parent().ok_or("no parent directory")?;
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|err| err.to_string())? {
        let entry = entry.map_err(|err| err.to_string())?;
        let other = entry.file_name();
        if other != name
            && platform::link_info(&entry.path()).is_some_and(|(other_id, _)| other_id == id)
        {
            out.push(other);
        }
    }
    Ok(out)
}

/// Les règles d'écriture d'une requête.
pub struct Writer<'a> {
    pub resolver: &'a Resolver,
    pub sensibles: &'a Sensibles,
    pub protected: &'a Protected,
    pub quota: &'a DiskQuota,
}

impl Writer<'_> {
    /// Contrôle `input` comme cible d'écriture, sans rien écrire. Un lien
    /// est suivi : on écrit sa cible, comme un shell.
    pub fn target(&self, input: &str) -> Result<Target, WriteError> {
        let denied = |why: &dyn std::fmt::Display| WriteError::Denied(format!("{input}: {why}"));
        let path = self.resolver.resolve(input).map_err(|err| denied(&err))?;
        self.check(input, path)
    }

    /// Contrôle `input` comme entrée de dossier à supprimer ou déplacer :
    /// un lien est désigné lui-même, pas sa cible, comme un shell.
    pub fn entry(&self, input: &str) -> Result<Target, WriteError> {
        let denied = |why: &dyn std::fmt::Display| WriteError::Denied(format!("{input}: {why}"));
        let path = self
            .resolver
            .resolve_entry(input)
            .map_err(|err| denied(&err))?
            .ok_or_else(|| denied(&"the root itself cannot be written"))?;
        self.check(input, path)
    }

    /// Règles communes à [`Self::target`] et [`Self::entry`] ; `path` est
    /// absolu, sous la racine.
    fn check(&self, input: &str, path: PathBuf) -> Result<Target, WriteError> {
        let denied = |why: &dyn std::fmt::Display| WriteError::Denied(format!("{input}: {why}"));
        let rel = path
            .strip_prefix(self.resolver.root())
            .map_err(|_| denied(&"path outside root"))?
            .to_path_buf();
        let (Some(name), Some(parent)) = (rel.file_name(), rel.parent()) else {
            return Err(denied(&"the root itself cannot be written"));
        };
        for component in rel.components() {
            if let Component::Normal(part) = component {
                let part = part.to_string_lossy();
                if part.ends_with('.') || part.ends_with(' ') {
                    return Err(denied(&"name ending with '.' or ' ' refused"));
                }
                // D6b.2 : un sosie ou un caractère invisible pourrait désigner
                // une zone pour le système de fichiers sans en avoir l'air.
                if let Some(c) = crate::names::deceptive(&part) {
                    return Err(denied(&format!(
                        "deceptive character U+{:04X} in a name refused",
                        u32::from(c)
                    )));
                }
            }
        }
        let rel_str = platform::path_to_slash(&rel);
        self.check_zone(&rel_str)?;
        // D6b.2 : les formes que le système de fichiers confond avec ce nom
        // (casse, normalisation), et les vrais noms sur le disque d'une
        // entrée existante.
        for form in crate::names::variants(&rel_str) {
            self.check_zone(&form)?;
        }
        for alias in same_entry_names(&path, name).map_err(|err| denied(&err))? {
            let alias = platform::path_to_slash(&parent.join(alias));
            self.check_zone(&alias)?;
        }
        let existing = match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => Existing::File,
            Ok(meta) if meta.is_dir() => Existing::Dir,
            Ok(meta) if meta.is_symlink() => Existing::Link,
            Ok(_) => return Err(denied(&"special file refused (not a regular file)")),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Existing::Nothing,
            Err(err) => return Err(WriteError::Fail(format!("{input}: {err}"))),
        };
        Ok(Target {
            rel: rel_str,
            parent: parent.to_path_buf(),
            name: name.to_os_string(),
            existing,
        })
    }

    /// Refuse un chemin sensible ou protégé. Un chemin absent peut devenir
    /// un fichier ou un dossier : les deux formes de motif sont contrôlées.
    fn check_zone(&self, rel: &str) -> Result<(), WriteError> {
        if self.sensibles.is_sensitive(rel, false) || self.sensibles.is_sensitive(rel, true) {
            return Err(WriteError::Denied(format!("sensitive file: {rel}")));
        }
        if self.protected.is_protected(rel, false) || self.protected.is_protected(rel, true) {
            return Err(WriteError::Denied(format!("protected path: {rel}")));
        }
        Ok(())
    }

    /// Cible `name` dans le dossier `dir` (déjà contrôlé) : `mv a d/`.
    pub fn child(&self, dir: &Target, name: &std::ffi::OsStr) -> Result<Target, WriteError> {
        let rel = Path::new(&dir.rel).join(name);
        self.entry(&platform::path_to_slash(&rel))
    }

    /// Contrôle tout ce que contient le dossier `src`, sous son nom actuel
    /// et sous le nom `dst` qu'il prendra : rien de sensible ni de protégé
    /// ne doit être déplacé. Au plus `max` entrées parcourues.
    pub fn check_tree(&self, src: &Target, dst: &Target, max: usize) -> Result<(), WriteError> {
        let root = self.resolver.root();
        let mut stack = vec![PathBuf::new()];
        let mut seen = 0usize;
        while let Some(sub) = stack.pop() {
            let dir = root.join(&src.rel).join(&sub);
            let entries = std::fs::read_dir(&dir).map_err(|err| self.fail(src, &err))?;
            for entry in entries {
                let entry = entry.map_err(|err| self.fail(src, &err))?;
                seen += 1;
                if seen > max {
                    return Err(WriteError::Limit(format!(
                        "{}: too many entries to move ({max} max)",
                        src.rel
                    )));
                }
                let child = sub.join(entry.file_name());
                for base in [&src.rel, &dst.rel] {
                    let rel = platform::path_to_slash(&Path::new(base).join(&child));
                    self.check_zone(&rel)?;
                }
                let kind = entry.file_type().map_err(|err| self.fail(src, &err))?;
                if kind.is_dir() {
                    stack.push(child);
                }
            }
        }
        Ok(())
    }

    /// Crée le dossier `target`.
    pub fn create_dir(&self, target: &Target) -> Result<(), WriteError> {
        let dir = self.open_parent(target)?;
        dir.create_dir(&target.name)
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::AlreadyExists => self.fail(target, &"already exists"),
                _ => self.fail(target, &err),
            })
    }

    /// Supprime l'entrée `target` : fichier, lien, ou dossier vide.
    pub fn remove(&self, target: &Target) -> Result<(), WriteError> {
        let dir = self.open_parent(target)?;
        let meta = dir
            .symlink_metadata(&target.name)
            .map_err(|err| self.fail(target, &err))?;
        if meta.is_dir() {
            dir.remove_dir(&target.name).map_err(|err| {
                if dir
                    .read_dir(&target.name)
                    .map(|mut entries| entries.next().is_some())
                    .unwrap_or(false)
                {
                    self.fail(target, &"directory not empty (rm -r is not available)")
                } else {
                    self.fail(target, &err)
                }
            })
        } else {
            dir.remove_file(&target.name)
                .map_err(|err| self.fail(target, &err))
        }
    }

    /// Renomme l'entrée `src` en `dst`, atomiquement ; un fichier `dst`
    /// existant est remplacé.
    pub fn rename(&self, src: &Target, dst: &Target) -> Result<(), WriteError> {
        let from = self.open_parent(src)?;
        let to = self.open_parent(dst)?;
        from.rename(&src.name, &to, &dst.name)
            .map_err(|err| self.fail(src, &err))
    }

    /// Remplace (ou crée) le fichier `target` par `content`, atomiquement.
    pub fn replace(&self, target: &Target, content: &[u8]) -> Result<(), WriteError> {
        self.consume(content.len())?;
        self.commit(target, |tmp| tmp.write_all(content))
    }

    /// Ajoute `content` à la fin du fichier `target` (créé s'il manque),
    /// atomiquement : copie de l'existant, ajout, puis renommage.
    pub fn append(&self, target: &Target, content: &[u8]) -> Result<(), WriteError> {
        self.consume(content.len())?;
        let dir = self.open_parent(target)?;
        // Relu au moment d'écrire : le fichier a pu être créé depuis le
        // contrôle (par un `tee` de la même ligne, par exemple).
        let existing = self.open_existing(&dir, target)?;
        // `move` : le fichier existant est fermé dès la copie faite, avant le
        // renommage (Windows refuse de remplacer un fichier encore ouvert).
        self.commit_in(&dir, target, move |tmp| {
            if let Some(mut file) = existing {
                std::io::copy(&mut file, tmp)?;
            }
            tmp.write_all(content)
        })
    }

    /// Ouvre en lecture le fichier existant de la cible, sans suivre de
    /// lien (Unix) ni bloquer, et exige un fichier ordinaire. `None` : pas
    /// de fichier.
    fn open_existing(
        &self,
        dir: &cap_std::fs::Dir,
        target: &Target,
    ) -> Result<Option<cap_std::fs::File>, WriteError> {
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = match dir.open_with(&target.name, &options) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(self.fail(target, &err)),
        };
        let meta = file.metadata().map_err(|err| self.fail(target, &err))?;
        if !meta.is_file() {
            return Err(WriteError::Denied(format!(
                "{}: special file refused (not a regular file)",
                target.rel
            )));
        }
        Ok(Some(file))
    }

    fn consume(&self, len: usize) -> Result<(), WriteError> {
        self.quota.try_consume(len as u64).map_err(|max| {
            WriteError::Limit(format!("write quota exceeded: {max} bytes max per request"))
        })
    }

    fn fail(&self, target: &Target, err: &dyn std::fmt::Display) -> WriteError {
        WriteError::Fail(format!("{}: {err}", target.rel))
    }

    /// Ouvre le dossier parent de `target` par la racine `cap-std`, puis
    /// vérifie qu'il s'agit bien du dossier contrôlé.
    pub(crate) fn open_parent(&self, target: &Target) -> Result<cap_std::fs::Dir, WriteError> {
        let cap_rel: &Path = if target.parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &target.parent
        };
        let dir = self
            .resolver
            .root_dir()
            .open_dir(cap_rel)
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => {
                    self.fail(target, &"parent directory does not exist")
                }
                std::io::ErrorKind::PermissionDenied if err.raw_os_error().is_none() => {
                    WriteError::Denied(format!("{}: path leads outside root", target.rel))
                }
                _ => self.fail(target, &err),
            })?;
        let expected = self.resolver.root().join(&target.parent);
        let changed =
            || WriteError::Denied(format!("{}: directory changed during access", target.rel));
        let real = platform::canonicalize(&expected).map_err(|_| changed())?;
        if real != expected {
            return Err(changed());
        }
        let opened = dir
            .try_clone()
            .map(|dir| dir.into_std_file())
            .and_then(same_file::Handle::from_file)
            .map_err(|_| changed())?;
        let named = same_file::Handle::from_path(&real).map_err(|_| changed())?;
        if opened != named {
            return Err(changed());
        }
        Ok(dir)
    }

    fn commit(
        &self,
        target: &Target,
        fill: impl FnOnce(&mut cap_std::fs::File) -> std::io::Result<()>,
    ) -> Result<(), WriteError> {
        let dir = self.open_parent(target)?;
        self.commit_in(&dir, target, fill)
    }

    /// Écrit un fichier temporaire dans `dir`, puis le renomme sur la cible.
    fn commit_in(
        &self,
        dir: &cap_std::fs::Dir,
        target: &Target,
        fill: impl FnOnce(&mut cap_std::fs::File) -> std::io::Result<()>,
    ) -> Result<(), WriteError> {
        // La cible a pu changer depuis le contrôle : on la relit dans le
        // dossier ouvert, sans suivre de lien.
        let permissions = match dir.symlink_metadata(&target.name) {
            Ok(meta) if meta.is_file() => Some(meta.permissions()),
            Ok(meta) if meta.is_dir() => {
                return Err(self.fail(target, &"is a directory"));
            }
            Ok(_) => {
                return Err(WriteError::Denied(format!(
                    "{}: special file refused (not a regular file)",
                    target.rel
                )))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(self.fail(target, &err)),
        };
        let tmp_name = temp_name();
        let mut options = cap_std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        let mut tmp = dir
            .open_with(&tmp_name, &options)
            .map_err(|err| self.fail(target, &err))?;
        let written = fill(&mut tmp)
            .and_then(|()| match permissions {
                Some(perm) => tmp.set_permissions(perm),
                None => Ok(()),
            })
            .and_then(|()| tmp.sync_all());
        drop(tmp);
        let done = written.and_then(|()| dir.rename(&tmp_name, dir, &target.name));
        if let Err(err) = done {
            let _ = dir.remove_file(&tmp_name);
            return Err(self.fail(target, &err));
        }
        Ok(())
    }
}

/// Nom unique d'un fichier temporaire, dans le dossier de la cible.
fn temp_name() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!(
        ".la-console-{}-{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Sensibles;

    struct Fixture {
        dir: tempfile::TempDir,
        resolver: Resolver,
        sensibles: Sensibles,
        protected: Protected,
        quota: DiskQuota,
    }

    impl Fixture {
        fn new() -> Self {
            Self::with_quota(1024)
        }

        fn with_quota(max: u64) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let resolver = Resolver::new(dir.path()).unwrap();
            let sensibles = Sensibles::new(&[".env"]).unwrap();
            let protected = Protected::new(&["/docs/".to_string()], &[]).unwrap();
            Self {
                dir,
                resolver,
                sensibles,
                protected,
                quota: DiskQuota::new(max),
            }
        }

        fn writer(&self) -> Writer<'_> {
            Writer {
                resolver: &self.resolver,
                sensibles: &self.sensibles,
                protected: &self.protected,
                quota: &self.quota,
            }
        }

        fn path(&self, rel: &str) -> PathBuf {
            self.dir.path().join(rel)
        }

        fn replace(&self, rel: &str, content: &str) -> Result<(), WriteError> {
            let w = self.writer();
            w.replace(&w.target(rel)?, content.as_bytes())
        }

        fn append(&self, rel: &str, content: &str) -> Result<(), WriteError> {
            let w = self.writer();
            w.append(&w.target(rel)?, content.as_bytes())
        }

        fn read(&self, rel: &str) -> String {
            std::fs::read_to_string(self.path(rel)).unwrap()
        }

        /// Aucun fichier temporaire laissé dans `rel` (dossier).
        fn no_temp_left(&self, rel: &str) {
            for entry in std::fs::read_dir(self.path(rel)).unwrap() {
                let name = entry.unwrap().file_name();
                assert!(
                    !name.to_string_lossy().starts_with(".la-console-"),
                    "temporaire laissé : {name:?}"
                );
            }
        }
    }

    #[test]
    fn creates_replaces_and_appends() {
        let f = Fixture::new();
        f.replace("a.txt", "one\n").unwrap();
        assert_eq!(f.read("a.txt"), "one\n");
        f.replace("a.txt", "two\n").unwrap();
        assert_eq!(f.read("a.txt"), "two\n");
        f.append("a.txt", "three\n").unwrap();
        assert_eq!(f.read("a.txt"), "two\nthree\n");
        f.append("b.txt", "new\n").unwrap();
        assert_eq!(f.read("b.txt"), "new\n");
        std::fs::create_dir(f.path("d")).unwrap();
        f.replace("d/c.txt", "c").unwrap();
        assert_eq!(f.read("d/c.txt"), "c");
        f.no_temp_left(".");
        f.no_temp_left("d");
    }

    #[test]
    fn target_reports_what_exists() {
        let f = Fixture::new();
        std::fs::write(f.path("a.txt"), "x").unwrap();
        std::fs::create_dir(f.path("d")).unwrap();
        let w = f.writer();
        assert_eq!(w.target("a.txt").unwrap().existing, Existing::File);
        assert_eq!(w.target("d").unwrap().existing, Existing::Dir);
        assert_eq!(w.target("./d/").unwrap().rel, "d");
        assert_eq!(w.target("n.txt").unwrap().existing, Existing::Nothing);
    }

    #[test]
    fn protected_zones_are_refused_before_writing() {
        let f = Fixture::new();
        std::fs::create_dir_all(f.path(".git")).unwrap();
        std::fs::create_dir_all(f.path("docs")).unwrap();
        std::fs::write(f.path("trusted.toml"), "orig").unwrap();
        for rel in [
            ".git/config",
            ".git/hooks/pre-commit",
            ".GIT/HEAD",
            "trusted.toml",
            "la-console.toml",
            ".la-console",
            ".la-console/Dockerfile",
            "docs/a.md",
            "docs",
        ] {
            let err = f.writer().target(rel).unwrap_err();
            assert!(
                matches!(&err, WriteError::Denied(m) if m.contains("protected")),
                "{rel} : {err:?}"
            );
        }
        for rel in [".env", "app/.env", ".ENV"] {
            let err = f.writer().target(rel).unwrap_err();
            assert!(
                matches!(&err, WriteError::Denied(m) if m.contains("sensitive")),
                "{rel} : {err:?}"
            );
        }
        assert_eq!(f.read("trusted.toml"), "orig");
        assert_eq!(f.quota.used(), 0);
    }

    #[test]
    fn escapes_and_odd_names_are_refused() {
        let f = Fixture::new();
        for rel in ["../x", ".", "", "a.", "a ", "d./x"] {
            assert!(
                matches!(f.writer().target(rel), Err(WriteError::Denied(_))),
                "{rel}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_checked_by_their_real_target() {
        let f = Fixture::new();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(f.path(".git")).unwrap();
        std::fs::write(f.path(".git/config"), "orig").unwrap();
        std::os::unix::fs::symlink(f.path(".git/config"), f.path("cfg")).unwrap();
        std::os::unix::fs::symlink(f.path(".git"), f.path("g")).unwrap();
        std::os::unix::fs::symlink(outside.path(), f.path("out")).unwrap();
        assert!(f.replace("cfg", "x").is_err());
        assert!(f.replace("g/hooks", "x").is_err());
        assert!(f.replace("out/x", "x").is_err());
        assert_eq!(f.read(".git/config"), "orig");
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
        // Un lien vers un fichier ordinaire du repo : on écrit la cible réelle.
        std::fs::write(f.path("real.txt"), "old").unwrap();
        std::os::unix::fs::symlink(f.path("real.txt"), f.path("link.txt")).unwrap();
        f.replace("link.txt", "new").unwrap();
        assert_eq!(f.read("real.txt"), "new");
        assert!(f.path("link.txt").symlink_metadata().unwrap().is_symlink());
    }

    #[test]
    fn hardlinked_files_are_refused() {
        let f = Fixture::new();
        std::fs::write(f.path("a.txt"), "x").unwrap();
        std::fs::hard_link(f.path("a.txt"), f.path("b.txt")).unwrap();
        assert!(matches!(
            f.replace("b.txt", "y"),
            Err(WriteError::Denied(_))
        ));
        assert_eq!(f.read("a.txt"), "x");
    }

    #[cfg(unix)]
    #[test]
    fn special_files_are_refused() {
        let f = Fixture::new();
        let ok = std::process::Command::new("mkfifo")
            .arg(f.path("p"))
            .status()
            .unwrap();
        assert!(ok.success());
        assert!(matches!(f.replace("p", "x"), Err(WriteError::Denied(_))));
    }

    #[test]
    fn failures_leave_the_target_intact() {
        let f = Fixture::new();
        std::fs::create_dir(f.path("d")).unwrap();
        assert!(matches!(f.replace("d", "x"), Err(WriteError::Fail(_))));
        assert!(matches!(
            f.replace("missing/a.txt", "x"),
            Err(WriteError::Fail(_))
        ));
        f.no_temp_left(".");
        f.no_temp_left("d");
    }

    #[test]
    fn quota_is_shared_and_checked_before_writing() {
        let f = Fixture::with_quota(5);
        std::fs::write(f.path("a.txt"), "orig").unwrap();
        f.replace("b.txt", "abc").unwrap();
        let err = f.replace("a.txt", "def").unwrap_err();
        assert!(matches!(err, WriteError::Limit(_)), "{err:?}");
        assert_eq!(f.read("a.txt"), "orig");
        f.append("b.txt", "de").unwrap();
        assert_eq!(f.read("b.txt"), "abcde");
        assert!(matches!(f.append("b.txt", "f"), Err(WriteError::Limit(_))));
    }

    #[cfg(unix)]
    #[test]
    fn permissions_are_kept() {
        use std::os::unix::fs::PermissionsExt;
        let f = Fixture::new();
        std::fs::write(f.path("run.sh"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(f.path("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        f.replace("run.sh", "#!/bin/sh\necho\n").unwrap();
        f.append("run.sh", "exit 0\n").unwrap();
        let mode = f.path("run.sh").metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}
