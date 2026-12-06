//! Approbation du manifeste et du Dockerfile (décisions D2.1 et D2.5).
//!
//! `la-console approve`, lancée par l'humain, enregistre l'empreinte du
//! manifeste et du Dockerfile dans le dossier de configuration de
//! l'utilisateur, hors du repo. La console lit les deux fichiers une seule
//! fois, calcule l'empreinte sur ces octets-là et n'accepte `trusted` que si
//! elle est approuvée.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::manifest::{DOCKERFILE, MANIFEST_FILE, MAX_FILE_BYTES};

/// Variable qui remplace le dossier de configuration (tests, harness).
pub const CONFIG_DIR_ENV: &str = "LA_CONSOLE_CONFIG_DIR";

#[derive(Debug, thiserror::Error)]
pub enum ApprovalError {
    #[error("dossier de configuration introuvable : définissez {CONFIG_DIR_ENV}")]
    NoConfigDir,
    #[error("{0} : fichier trop gros ({MAX_FILE_BYTES} octets max)")]
    TooLarge(String),
    #[error("{0} : {1}")]
    Io(String, std::io::Error),
    #[error("approbation illisible ({0}) : {1}")]
    Corrupt(String, String),
    #[error("contexte de construction : {0}")]
    Context(String),
}

/// Les deux fichiers approuvés, lus une seule fois.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sources {
    pub manifest: Vec<u8>,
    /// Absent tant que `la-console approve` ne l'a pas créé.
    pub dockerfile: Option<Vec<u8>>,
    /// Fichiers du contexte de construction déclaré (D6b.6), chemin relatif
    /// à la racine → empreinte. Vide sans contexte.
    pub context: std::collections::BTreeMap<String, String>,
}

impl Sources {
    /// Lit `trusted.toml` et `.la-console/Dockerfile`. `Ok(None)` s'il n'y a
    /// pas de manifeste.
    pub fn read(root: &Path) -> Result<Option<Self>, ApprovalError> {
        let Some(manifest) = read_bounded(&root.join(MANIFEST_FILE), MANIFEST_FILE)? else {
            return Ok(None);
        };
        let dockerfile = read_bounded(&root.join(DOCKERFILE), DOCKERFILE)?;
        // Un manifeste invalide est refusé plus tard, avec son erreur.
        let declared = std::str::from_utf8(&manifest)
            .ok()
            .and_then(|text| super::manifest::Manifest::parse(text).ok())
            .and_then(|manifest| manifest.container.build_context);
        let context = match declared {
            Some(dir) => context_digests(root, &dir)?,
            None => Default::default(),
        };
        Ok(Some(Self {
            manifest,
            dockerfile,
            context,
        }))
    }

    /// Empreinte sha256 des deux fichiers ; `None` sans Dockerfile.
    pub fn digest(&self) -> Option<String> {
        let dockerfile = self.dockerfile.as_ref()?;
        let mut hasher = Sha256::new();
        for (name, bytes) in [(MANIFEST_FILE, &self.manifest), (DOCKERFILE, dockerfile)] {
            hasher.update(name.as_bytes());
            hasher.update([0]);
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        }
        // Sans contexte, l'empreinte reste celle d'avant D6b.6.
        for (rel, digest) in &self.context {
            for part in ["contexte", rel.as_str(), digest.as_str()] {
                hasher.update(part.as_bytes());
                hasher.update([0]);
            }
        }
        Some(hex(&hasher.finalize()))
    }
}

/// Empreinte de chaque fichier du sous-dossier `dir`. Un lien ou un fichier
/// spécial est refusé : le moteur le copierait tel quel dans l'image.
fn context_digests(
    root: &Path,
    dir: &str,
) -> Result<std::collections::BTreeMap<String, String>, ApprovalError> {
    use super::inputs::Kind;
    let fail = |msg: String| ApprovalError::Context(format!("« {dir} » : {msg}"));
    let top = dir.split('/').fold(root.to_path_buf(), |p, c| p.join(c));
    match std::fs::symlink_metadata(&top) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(fail("pas un dossier".to_string())),
        Err(err) => return Err(fail(err.to_string())),
    }
    let mut files = std::collections::BTreeMap::new();
    for entry in super::plan::walk(&top, &[]) {
        let entry = entry.map_err(|err| fail(err.to_string()))?;
        let kind = entry
            .file_type()
            .ok_or_else(|| fail("type illisible".to_string()))?;
        if kind.is_dir() {
            continue;
        }
        let rel = super::plan::relative(root, entry.path()).map_err(fail)?;
        if !kind.is_file() {
            return Err(fail(format!("{rel} : lien ou fichier spécial refusé")));
        }
        files.insert(rel, Kind::Input);
    }
    super::inputs::stage(root, &files, None).map_err(fail)
}

/// Lit un fichier de configuration de l'humain, borné. `Ok(None)` s'il
/// n'existe pas.
#[allow(clippy::disallowed_methods)] // fichiers de l'humain, lus par la console, jamais par l'agent
pub(crate) fn read_bounded(path: &Path, name: &str) -> Result<Option<Vec<u8>>, ApprovalError> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(ApprovalError::Io(name.to_string(), err)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| ApprovalError::Io(name.to_string(), err))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ApprovalError::TooLarge(name.to_string()));
    }
    Ok(Some(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Identifiant court d'un repo, tiré de son chemin canonique : il nomme
/// l'approbation, l'image, les volumes et les étiquettes des conteneurs.
pub fn repo_key(root: &Path) -> String {
    let digest = Sha256::digest(root.to_string_lossy().as_bytes());
    hex(&digest)[..16].to_string()
}

/// Étiquette de l'image construite par `la-console approve` pour une
/// empreinte donnée : une autre empreinte désigne une autre image.
pub fn image_tag(key: &str, digest: &str) -> String {
    format!("la-console-{key}:{}", &digest[..16])
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    root: String,
    digest: String,
}

/// Dernière installation réussie : empreinte de chaque lockfile (D3.4 bis).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstallRecord {
    root: String,
    lockfiles: std::collections::BTreeMap<String, String>,
}

/// Empreintes des entrées d'`install` approuvées (D6b.4).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InputsRecord {
    root: String,
    files: std::collections::BTreeMap<String, String>,
}

/// Verrou d'un repo (D6b.3) : une commande `writes = true` a touché une zone,
/// ou sa vérification n'a pas pu conclure. Seul l'humain le lève.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LockRecord {
    root: String,
    reason: String,
}

/// Dossier des approbations, hors de tout repo.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// `$LA_CONSOLE_CONFIG_DIR` s'il est défini, sinon le dossier de
    /// configuration du système suivi de `la-console`.
    pub fn locate() -> Result<Self, ApprovalError> {
        if let Some(dir) = std::env::var_os(CONFIG_DIR_ENV).filter(|dir| !dir.is_empty()) {
            return Ok(Self::at(dir));
        }
        system_config_dir()
            .map(|dir| Self::at(dir.join("la-console")))
            .ok_or(ApprovalError::NoConfigDir)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, kind: &str, root: &Path) -> PathBuf {
        self.dir.join(kind).join(format!("{}.toml", repo_key(root)))
    }

    /// Lit un enregistrement du repo `root` : `Ok(None)` s'il n'existe pas,
    /// erreur s'il est illisible ou s'il appartient à un autre repo.
    fn read<T: serde::de::DeserializeOwned>(
        &self,
        kind: &str,
        root: &Path,
        root_of: impl Fn(&T) -> &str,
    ) -> Result<Option<T>, ApprovalError> {
        let path = self.path(kind, root);
        let shown = path.display().to_string();
        let Some(bytes) = read_bounded(&path, &shown)? else {
            return Ok(None);
        };
        let text = String::from_utf8(bytes)
            .map_err(|err| ApprovalError::Corrupt(shown.clone(), err.to_string()))?;
        let record: T = toml::from_str(&text)
            .map_err(|err| ApprovalError::Corrupt(shown.clone(), err.to_string()))?;
        if root_of(&record) != root.to_string_lossy() {
            return Err(ApprovalError::Corrupt(
                shown,
                format!("enregistrée pour un autre repo ({})", root_of(&record)),
            ));
        }
        Ok(Some(record))
    }

    /// Écrit un enregistrement d'un coup (fichier temporaire renommé).
    #[allow(clippy::disallowed_methods)] // écrit par les commandes de l'humain, jamais par l'agent
    fn write<T: Serialize>(
        &self,
        kind: &str,
        root: &Path,
        record: &T,
    ) -> Result<PathBuf, ApprovalError> {
        let path = self.path(kind, root);
        let shown = path.display().to_string();
        let io = |err| ApprovalError::Io(shown.clone(), err);
        let dir = path.parent().expect("chemin dans un sous-dossier");
        std::fs::create_dir_all(dir).map_err(io)?;
        let text = toml::to_string(record).expect("enregistrement sérialisable");
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(io)?;
        tmp.write_all(text.as_bytes()).map_err(io)?;
        tmp.persist(&path).map_err(|err| io(err.error))?;
        Ok(path)
    }

    /// Empreinte approuvée pour ce repo, s'il y en a une.
    pub fn approved(&self, root: &Path) -> Result<Option<String>, ApprovalError> {
        Ok(self
            .read("approvals", root, |r: &Record| &r.root)?
            .map(|r| r.digest))
    }

    /// Enregistre l'empreinte approuvée (remplace la précédente).
    pub fn record(&self, root: &Path, digest: &str) -> Result<PathBuf, ApprovalError> {
        let record = Record {
            root: root.to_string_lossy().into_owned(),
            digest: digest.to_string(),
        };
        self.write("approvals", root, &record)
    }

    /// Empreintes des entrées d'`install` approuvées, s'il y en a.
    pub fn approved_inputs(
        &self,
        root: &Path,
    ) -> Result<Option<std::collections::BTreeMap<String, String>>, ApprovalError> {
        Ok(self
            .read("inputs", root, |r: &InputsRecord| &r.root)?
            .map(|r| r.files))
    }

    /// Enregistre les empreintes des entrées d'`install` approuvées.
    pub fn record_inputs(
        &self,
        root: &Path,
        files: &std::collections::BTreeMap<String, String>,
    ) -> Result<PathBuf, ApprovalError> {
        let record = InputsRecord {
            root: root.to_string_lossy().into_owned(),
            files: files.clone(),
        };
        self.write("inputs", root, &record)
    }

    /// Pose le verrou du repo (D6b.3), ou remplace sa raison.
    pub fn lock(&self, root: &Path, reason: &str) -> Result<PathBuf, ApprovalError> {
        let record = LockRecord {
            root: root.to_string_lossy().into_owned(),
            reason: reason.to_string(),
        };
        self.write("locks", root, &record)
    }

    /// Raison du verrou du repo, s'il y en a un. Un verrou illisible ou
    /// corrompu compte comme posé (refus au doute) : la raison le dit.
    pub fn locked(&self, root: &Path) -> Option<String> {
        match self.read("locks", root, |r: &LockRecord| &r.root) {
            Ok(record) => record.map(|r| r.reason),
            Err(err) => Some(format!("verrou illisible : {err}")),
        }
    }

    /// Lève le verrou du repo. Sans effet s'il n'y en a pas.
    #[allow(clippy::disallowed_methods)] // commande de l'humain, jamais de l'agent
    pub fn unlock(&self, root: &Path) -> Result<(), ApprovalError> {
        let path = self.path("locks", root);
        match std::fs::remove_file(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                Err(ApprovalError::Io(path.display().to_string(), err))
            }
            _ => Ok(()),
        }
    }

    /// Empreintes des lockfiles à la dernière installation réussie.
    pub fn installed(
        &self,
        root: &Path,
    ) -> Result<Option<std::collections::BTreeMap<String, String>>, ApprovalError> {
        Ok(self
            .read("installs", root, |r: &InstallRecord| &r.root)?
            .map(|r| r.lockfiles))
    }

    /// Enregistre les empreintes des lockfiles après une installation
    /// réussie (remplace les précédentes).
    pub fn record_install(
        &self,
        root: &Path,
        lockfiles: &std::collections::BTreeMap<String, String>,
    ) -> Result<PathBuf, ApprovalError> {
        let record = InstallRecord {
            root: root.to_string_lossy().into_owned(),
            lockfiles: lockfiles.clone(),
        };
        self.write("installs", root, &record)
    }
}

/// Dossier de configuration de l'utilisateur, comme les autres CLI :
/// `$XDG_CONFIG_HOME` ou `~/.config` (Linux), `~/Library/Application Support`
/// (macOS), `%APPDATA%` (Windows).
fn system_config_dir() -> Option<PathBuf> {
    let non_empty = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(windows) {
        return non_empty("APPDATA").map(PathBuf::from);
    }
    let home = non_empty("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home.map(|home| home.join("Library").join("Application Support"));
    }
    non_empty("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| home.map(|home| home.join(".config")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sources(manifest: &[u8], dockerfile: Option<&[u8]>) -> Sources {
        Sources {
            manifest: manifest.to_vec(),
            dockerfile: dockerfile.map(<[u8]>::to_vec),
            context: Default::default(),
        }
    }

    #[test]
    fn digest_covers_both_files_and_their_boundary() {
        let base = sources(b"m", Some(b"FROM a")).digest().unwrap();
        assert_eq!(base.len(), 64);
        assert_eq!(base, sources(b"m", Some(b"FROM a")).digest().unwrap());
        assert_ne!(base, sources(b"m2", Some(b"FROM a")).digest().unwrap());
        assert_ne!(base, sources(b"m", Some(b"FROM b")).digest().unwrap());
        assert_ne!(
            sources(b"ab", Some(b"c")).digest(),
            sources(b"a", Some(b"bc")).digest()
        );
        assert_eq!(sources(b"m", None).digest(), None);
    }

    #[test]
    fn read_sources_reads_both_files_once() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Sources::read(dir.path()).unwrap(), None);
        std::fs::write(dir.path().join(MANIFEST_FILE), "m").unwrap();
        assert_eq!(
            Sources::read(dir.path()).unwrap(),
            Some(sources(b"m", None))
        );
        std::fs::create_dir(dir.path().join(".la-console")).unwrap();
        std::fs::write(dir.path().join(DOCKERFILE), "FROM a\n").unwrap();
        assert_eq!(
            Sources::read(dir.path()).unwrap(),
            Some(sources(b"m", Some(b"FROM a\n")))
        );
    }

    /// D6b.6 : le contexte déclaré entre dans l'empreinte ; un lien y est
    /// refusé.
    #[test]
    fn declared_build_context_is_part_of_the_digest() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let manifest = "version = 2\n[commands.t]\ndescription = \"t\"\nprogram = \"true\"\n\
            timeout_secs = 5\n[container]\nimage = \"alpine:3.20\"\nbuild_context = \"docker\"\n";
        std::fs::write(root.join(MANIFEST_FILE), manifest).unwrap();
        std::fs::create_dir_all(root.join(".la-console")).unwrap();
        std::fs::write(root.join(DOCKERFILE), "FROM a\n").unwrap();
        assert!(matches!(
            Sources::read(root),
            Err(ApprovalError::Context(_))
        ));
        std::fs::create_dir_all(root.join("docker/sub")).unwrap();
        std::fs::write(root.join("docker/sub/tool.sh"), "v1").unwrap();
        std::fs::write(root.join("docker/.dockerignore"), "*.tmp").unwrap();
        let first = Sources::read(root).unwrap().unwrap();
        let keys: Vec<&String> = first.context.keys().collect();
        assert_eq!(keys, ["docker/.dockerignore", "docker/sub/tool.sh"]);
        let digest = first.digest().unwrap();
        assert_ne!(
            digest,
            sources(manifest.as_bytes(), Some(b"FROM a\n"))
                .digest()
                .unwrap()
        );
        std::fs::write(root.join("docker/.dockerignore"), "").unwrap();
        assert_ne!(
            Sources::read(root).unwrap().unwrap().digest().unwrap(),
            digest
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", root.join("docker/link")).unwrap();
            assert!(matches!(
                Sources::read(root),
                Err(ApprovalError::Context(_))
            ));
        }
    }

    #[test]
    fn oversized_manifest_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let big = vec![b'#'; MAX_FILE_BYTES as usize + 1];
        std::fs::write(dir.path().join(MANIFEST_FILE), big).unwrap();
        assert!(matches!(
            Sources::read(dir.path()),
            Err(ApprovalError::TooLarge(_))
        ));
    }

    #[test]
    fn record_then_approved_round_trips_per_repo() {
        let config = tempfile::tempdir().unwrap();
        let store = Store::at(config.path());
        let repo_a = Path::new("/repos/a");
        let repo_b = Path::new("/repos/b");
        assert_eq!(store.approved(repo_a).unwrap(), None);
        let path = store.record(repo_a, "d1").unwrap();
        assert!(path.starts_with(config.path()));
        assert_eq!(store.approved(repo_a).unwrap().as_deref(), Some("d1"));
        assert_eq!(store.approved(repo_b).unwrap(), None);
        store.record(repo_a, "d2").unwrap();
        assert_eq!(store.approved(repo_a).unwrap().as_deref(), Some("d2"));
    }

    #[test]
    fn corrupt_or_foreign_record_is_an_error() {
        let config = tempfile::tempdir().unwrap();
        let store = Store::at(config.path());
        let repo = Path::new("/repos/a");
        store.record(repo, "d").unwrap();
        let path = store.path("approvals", repo);
        std::fs::write(&path, "root = \"/repos/other\"\ndigest = \"d\"\n").unwrap();
        assert!(matches!(
            store.approved(repo),
            Err(ApprovalError::Corrupt(..))
        ));
        std::fs::write(&path, "garbage").unwrap();
        assert!(matches!(
            store.approved(repo),
            Err(ApprovalError::Corrupt(..))
        ));
    }

    #[test]
    fn install_record_round_trips_apart_from_the_approval() {
        let config = tempfile::tempdir().unwrap();
        let store = Store::at(config.path());
        let repo = Path::new("/repos/a");
        assert_eq!(store.installed(repo).unwrap(), None);
        let lockfiles = std::collections::BTreeMap::from([
            ("pnpm-lock.yaml".to_string(), "abc".to_string()),
            ("sub/Cargo.lock".to_string(), "absent".to_string()),
        ]);
        store.record_install(repo, &lockfiles).unwrap();
        assert_eq!(store.installed(repo).unwrap(), Some(lockfiles));
        assert_eq!(store.approved(repo).unwrap(), None);
        assert_eq!(store.installed(Path::new("/repos/b")).unwrap(), None);
        std::fs::write(store.path("installs", repo), "root = \"/x\"\n[lockfiles]\n").unwrap();
        assert!(matches!(
            store.installed(repo),
            Err(ApprovalError::Corrupt(..))
        ));
    }

    #[test]
    fn lock_round_trips_and_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        let (a, b) = (Path::new("/repo/a"), Path::new("/repo/b"));
        assert_eq!(store.locked(a), None);
        store.lock(a, "première").unwrap();
        store.lock(a, "seconde").unwrap();
        assert_eq!(store.locked(a).as_deref(), Some("seconde"));
        assert_eq!(store.locked(b), None, "un verrou par repo");
        store.unlock(a).unwrap();
        store.unlock(a).unwrap();
        assert_eq!(store.locked(a), None);
        // Corrompu : verrouillé quand même.
        std::fs::write(store.path("locks", a), "pas du toml = = =").unwrap();
        let reason = store.locked(a).unwrap();
        assert!(reason.contains("verrou illisible"), "{reason}");
    }

    #[test]
    fn keys_and_tags_are_stable_and_valid_for_the_engine() {
        let key = repo_key(Path::new("/repos/a"));
        assert_eq!(key, repo_key(Path::new("/repos/a")));
        assert_ne!(key, repo_key(Path::new("/repos/b")));
        assert_eq!(key.len(), 16);
        let tag = image_tag(&key, &"f".repeat(64));
        assert_eq!(tag, format!("la-console-{key}:{}", "f".repeat(16)));
        assert!(tag
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-:".contains(c)));
    }

    #[test]
    fn system_config_dir_is_absolute_when_found() {
        if let Some(dir) = system_config_dir() {
            assert!(dir.is_absolute(), "{}", dir.display());
        }
    }
}
