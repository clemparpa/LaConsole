//! Arguments de `docker run` pour une commande du manifeste (décisions D2.7,
//! D2.8, D2.9, D2.10 et D2.11 de la phase 2).
//!
//! - Repo monté en lecture seule sur [`WORKDIR`] ; seuls les volumes
//!   déclarés, le `HOME` du conteneur (volume) et `/tmp` (tmpfs) sont
//!   inscriptibles.
//! - Fichiers sensibles recouverts par un fichier ou un dossier vide, en
//!   lecture seule.
//! - Réseau coupé (sauf pour `la-console install`), capacités retirées,
//!   `no-new-privileges`, image en lecture seule, utilisateur non root,
//!   limites de `la-console.toml`, aucune variable de l'hôte.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::manifest::{TIMEOUT_MARGIN_SECS, TIMEOUT_PROGRAM};
use crate::config::{ContainerLimits, Sensibles};
use crate::protected::Protected;

/// Point de montage du repo dans le conteneur, et dossier de travail.
pub const WORKDIR: &str = "/work";

/// `HOME` du conteneur, sur un volume du repo (caches des outils).
pub const HOME: &str = "/home/la-console";

/// Étiquette commune à tout ce que la console crée dans le moteur.
pub const LABEL: &str = "la-console";
/// Étiquette qui porte l'identifiant du repo.
pub const LABEL_REPO: &str = "la-console.repo";
/// Étiquette qui porte le PID de la console qui a lancé le conteneur.
pub const LABEL_PID: &str = "la-console.pid";

/// Nombre maximal de fichiers et dossiers sensibles recouverts.
pub const MAX_OVERLAYS: usize = 512;

/// Volume du moteur qui porte le dossier `rel` du repo `key`.
pub fn volume_name(key: &str, rel: &str) -> String {
    let readable: String = rel
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let hash = Sha256::digest(rel.as_bytes());
    let short: String = hash[..4].iter().map(|b| format!("{b:02x}")).collect();
    format!("la-console-{key}-v-{readable}-{short}")
}

/// Volume du `HOME` du conteneur pour le repo `key`.
pub fn home_volume(key: &str) -> String {
    format!("la-console-{key}-home")
}

/// Fichiers et dossiers sensibles du repo, chemins relatifs avec `/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overlays {
    pub files: Vec<String>,
    pub dirs: Vec<String>,
}

/// Parcourt tout le repo (fichiers ignorés et cachés compris, liens non
/// suivis) et relève les chemins sensibles. Un dossier sensible est relevé
/// sans son contenu. Les dossiers remplacés par un volume sont sautés :
/// leur contenu sur l'hôte n'est pas visible dans le conteneur.
pub fn find_sensitive(
    root: &Path,
    sensibles: &Sensibles,
    volumes: &[String],
) -> Result<Overlays, String> {
    find(root, volumes, "fichiers sensibles", |rel, is_dir| {
        sensibles.is_sensitive(rel, is_dir)
    })
}

/// Comme [`find_sensitive`], pour les zones protégées en écriture (D4.4) :
/// remontées en lecture seule quand le repo est inscriptible (D4.7).
pub fn find_protected(
    root: &Path,
    protected: &Protected,
    volumes: &[String],
) -> Result<Overlays, String> {
    find(root, volumes, "zones protégées", |rel, is_dir| {
        protected.is_protected(rel, is_dir)
    })
}

fn find(
    root: &Path,
    volumes: &[String],
    what: &str,
    matches: impl Fn(&str, bool) -> bool,
) -> Result<Overlays, String> {
    let mut overlays = Overlays::default();
    for entry in walk(root, volumes) {
        let entry = entry.map_err(|err| format!("parcours du repo : {err}"))?;
        if entry.depth() == 0 {
            continue;
        }
        let rel = relative(root, entry.path())?;
        if overlays.dirs.iter().any(|dir| {
            rel.strip_prefix(dir.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
        }) {
            continue;
        }
        let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
        if !matches(&rel, is_dir) {
            continue;
        }
        // Le chemin entre dans `--mount` : le lecteur CSV du moteur couperait
        // l'option à un saut de ligne (D6b.10).
        if rel.chars().any(char::is_control) {
            return Err(format!(
                "{what} : nom à caractère de contrôle refusé ({rel:?})"
            ));
        }
        if is_dir {
            overlays.dirs.push(rel);
        } else {
            overlays.files.push(rel);
        }
        if overlays.files.len() + overlays.dirs.len() > MAX_OVERLAYS {
            return Err(format!(
                "plus de {MAX_OVERLAYS} {what} à recouvrir : regroupez-les dans un dossier"
            ));
        }
    }
    Ok(overlays)
}

/// Parcours complet du repo, liens non suivis, volumes sautés.
pub(crate) fn walk(root: &Path, volumes: &[String]) -> ignore::Walk {
    let skip: Vec<PathBuf> = volumes.iter().map(|v| root.join(v)).collect();
    let mut walker = ignore::WalkBuilder::new(root);
    walker
        .standard_filters(false)
        .follow_links(false)
        .filter_entry(move |entry| !skip.iter().any(|dir| entry.path() == dir));
    walker.build()
}

pub(crate) fn relative(root: &Path, path: &Path) -> Result<String, String> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| format!("chemin hors du repo : {}", path.display()))?;
    let mut parts = Vec::new();
    for part in rel.components() {
        match part {
            std::path::Component::Normal(name) => parts.push(
                name.to_str()
                    .ok_or_else(|| format!("nom non UTF-8 : {}", path.display()))?
                    .to_string(),
            ),
            _ => return Err(format!("chemin inattendu : {}", path.display())),
        }
    }
    Ok(parts.join("/"))
}

/// Réseau du conteneur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// Aucun réseau : les commandes de l'agent.
    None,
    /// Réseau par défaut du moteur : `la-console install`, lancée par
    /// l'humain (D2.6).
    Default,
}

/// Tout ce qu'il faut pour écrire la ligne `docker run`.
#[derive(Debug, Clone)]
pub struct RunSpec<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub pid: u32,
    pub image: &'a str,
    pub root: &'a Path,
    pub program: &'a str,
    pub args: &'a [String],
    pub env: &'a BTreeMap<String, String>,
    pub volumes: &'a [String],
    pub overlays: &'a Overlays,
    /// Repo inscriptible (`writes = true`, D4.7) : les zones protégées
    /// existantes, `protected`, sont remontées en lecture seule avec leur
    /// contenu. Sinon tout le repo est en lecture seule.
    pub writable: bool,
    pub protected: &'a Overlays,
    /// Fichier vide et dossier vide de l'hôte, montés sur les chemins
    /// sensibles.
    pub empty_file: &'a Path,
    pub empty_dir: &'a Path,
    pub limits: &'a ContainerLimits,
    pub user: &'a str,
    pub network: Network,
    /// Délai de la console ; le `timeout` du conteneur arrête la commande
    /// [`TIMEOUT_MARGIN_SECS`] plus tard (D3.7).
    pub timeout_secs: u64,
}

/// Champ d'option `--mount` (format CSV) : entre guillemets s'il contient
/// une virgule ou un guillemet.
fn field(key: &str, value: &str) -> String {
    let raw = format!("{key}={value}");
    if raw.contains([',', '"']) {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw
    }
}

fn bind(src: &Path, dst: &str) -> String {
    format!("{},readonly", bind_rw(src, dst))
}

fn bind_rw(src: &Path, dst: &str) -> String {
    format!(
        "type=bind,{},{}",
        field("src", &src.to_string_lossy()),
        field("dst", dst)
    )
}

fn in_workdir(rel: &str) -> String {
    format!("{WORKDIR}/{rel}")
}

/// Filtre seccomp par défaut du moteur, demandé explicitement (D6b.9).
pub const SECCOMP: &str = "--security-opt=seccomp=builtin";

pub fn run_args(spec: &RunSpec) -> Vec<OsString> {
    let mut args: Vec<String> = vec![
        "run".into(),
        "--rm".into(),
        "--init".into(),
        "--pull=never".into(),
        "--log-driver=none".into(),
        format!("--name={}", spec.name),
        format!("--label={LABEL}"),
        format!("--label={LABEL_REPO}={}", spec.key),
        format!("--label={LABEL_PID}={}", spec.pid),
    ];
    if spec.network == Network::None {
        args.push("--network=none".into());
    }
    args.extend([
        "--cap-drop=ALL".into(),
        "--security-opt=no-new-privileges".into(),
        // D6b.9 : profil seccomp par défaut du moteur, exigé même si le
        // moteur est réglé sans filtre (Docker Desktop observé ainsi).
        SECCOMP.into(),
        "--read-only".into(),
        "--tmpfs=/tmp:rw,exec,nosuid,nodev".into(),
        format!("--user={}", spec.user),
        format!("--memory={}m", spec.limits.memory_mib),
        format!("--memory-swap={}m", spec.limits.memory_mib),
        format!("--pids-limit={}", spec.limits.pids),
        format!("--cpus={}", spec.limits.cpus),
        "--mount".into(),
        if spec.writable {
            bind_rw(spec.root, WORKDIR)
        } else {
            bind(spec.root, WORKDIR)
        },
    ]);
    for volume in spec.volumes {
        args.push("--mount".into());
        args.push(format!(
            "type=volume,src={},{}",
            volume_name(spec.key, volume),
            field("dst", &in_workdir(volume))
        ));
    }
    args.push("--mount".into());
    args.push(format!(
        "type=volume,src={},dst={HOME}",
        home_volume(spec.key)
    ));
    if spec.writable {
        // Les zones protégées gardent leur contenu, en lecture seule ; un
        // chemin aussi sensible reste recouvert par le vide, plus bas.
        let sensitive =
            |rel: &String| spec.overlays.files.contains(rel) || spec.overlays.dirs.contains(rel);
        for rel in spec.protected.files.iter().chain(&spec.protected.dirs) {
            if !sensitive(rel) {
                args.push("--mount".into());
                // Séparateurs natifs côté hôte (Windows).
                let src = rel
                    .split('/')
                    .fold(spec.root.to_path_buf(), |p, c| p.join(c));
                args.push(bind(&src, &in_workdir(rel)));
            }
        }
    }
    for file in &spec.overlays.files {
        args.push("--mount".into());
        args.push(bind(spec.empty_file, &in_workdir(file)));
    }
    for dir in &spec.overlays.dirs {
        args.push("--mount".into());
        args.push(bind(spec.empty_dir, &in_workdir(dir)));
    }
    args.push(format!("--workdir={WORKDIR}"));
    args.push(format!("--env=HOME={HOME}"));
    for (key, value) in spec.env {
        args.push(format!("--env={key}={value}"));
    }
    // La commande passe par le `timeout` copié dans l'image : le conteneur
    // s'arrête seul si la console a disparu (D3.7).
    args.push(format!("--entrypoint={TIMEOUT_PROGRAM}"));
    args.push(spec.image.into());
    args.extend([
        "-s".into(),
        "KILL".into(),
        (spec.timeout_secs + TIMEOUT_MARGIN_SECS).to_string(),
        spec.program.into(),
    ]);
    args.extend(spec.args.iter().cloned());
    args.into_iter().map(OsString::from).collect()
}

/// Utilisateur du conteneur, jamais root : le propriétaire du repo sur
/// Linux et macOS (pour lire ses fichiers), `65534` (nobody) s'il est root,
/// `1000` sur Windows.
pub fn container_user(root: &Path) -> String {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = std::fs::metadata(root) {
            if meta.uid() != 0 {
                return format!("{}:{}", meta.uid(), meta.gid());
            }
        }
        "65534:65534".to_string()
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        "1000:1000".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D6b.10 (campagne, piste C4) : un chemin monté ne peut pas casser
    /// l'option `--mount` (CSV) ; un nom à caractère de contrôle (saut de
    /// ligne) est refusé, puisque le moteur couperait l'option à cet endroit.
    #[test]
    fn mount_fields_cannot_be_broken() {
        assert_eq!(field("dst", "/work/a b"), "dst=/work/a b");
        assert_eq!(field("dst", "/work/a,b"), "\"dst=/work/a,b\"");
        assert_eq!(field("dst", "/work/a\"b"), "\"dst=/work/a\"\"b\"");
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(".env\nx,dst=etc"), "S").unwrap();
            let sensibles = crate::config::Sensibles::new(&[".env*"]).unwrap();
            let err = find_sensitive(dir.path(), &sensibles, &[]).unwrap_err();
            assert!(err.contains("caractère de contrôle"), "{err}");
            // Un nom ordinaire, même bizarre, hors des zones : sans effet.
            std::fs::remove_file(dir.path().join(".env\nx,dst=etc")).unwrap();
            std::fs::write(dir.path().join("a\nb"), "x").unwrap();
            assert!(find_sensitive(dir.path(), &sensibles, &[]).is_ok());
        }
    }

    fn limits() -> ContainerLimits {
        ContainerLimits {
            memory_mib: 4096,
            pids: 1024,
            cpus: 1.5,
        }
    }

    fn args_of(network: Network, overlays: &Overlays) -> Vec<String> {
        args_with(network, overlays, None)
    }

    /// `protected` : `Some` pour un repo inscriptible.
    fn args_with(
        network: Network,
        overlays: &Overlays,
        protected: Option<&Overlays>,
    ) -> Vec<String> {
        let none = Overlays::default();
        let env = BTreeMap::from([("RUST_BACKTRACE".to_string(), "1".to_string())]);
        let spec = RunSpec {
            key: "k",
            name: "la-console-k-1-1",
            pid: 42,
            image: "la-console-k:abc",
            root: Path::new("/repo,x"),
            program: "cargo",
            args: &["test".to_string(), "--workspace".to_string()],
            env: &env,
            volumes: &["target".to_string()],
            overlays,
            writable: protected.is_some(),
            protected: protected.unwrap_or(&none),
            empty_file: Path::new("/cfg/empty-file"),
            empty_dir: Path::new("/cfg/empty-dir"),
            limits: &limits(),
            user: "501:20",
            network,
            timeout_secs: 900,
        };
        run_args(&spec)
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    }

    fn has(args: &[String], wanted: &str) -> bool {
        args.iter().any(|a| a == wanted)
    }

    #[test]
    fn hardening_flags_are_always_present() {
        let args = args_of(Network::None, &Overlays::default());
        for flag in [
            "--rm",
            "--init",
            "--pull=never",
            "--network=none",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--security-opt=seccomp=builtin",
            "--read-only",
            "--user=501:20",
            "--memory=4096m",
            "--memory-swap=4096m",
            "--pids-limit=1024",
            "--cpus=1.5",
            "--label=la-console.repo=k",
            "--label=la-console.pid=42",
            "--workdir=/work",
            "--env=HOME=/home/la-console",
            "--env=RUST_BACKTRACE=1",
        ] {
            assert!(has(&args, flag), "{flag} absent de {args:?}");
        }
        assert!(!args.iter().any(|a| a.contains("docker.sock")));
        assert!(!args.iter().any(|a| a.contains("--privileged")));
    }

    #[test]
    fn install_keeps_the_default_network_only() {
        let args = args_of(Network::Default, &Overlays::default());
        assert!(!args.iter().any(|a| a.starts_with("--network")));
        assert!(has(&args, "--cap-drop=ALL"));
    }

    #[test]
    fn program_runs_through_timeout_without_shell() {
        let args = args_of(Network::None, &Overlays::default());
        let n = args.len();
        assert_eq!(
            &args[n - 8..],
            [
                "--entrypoint=/usr/local/lib/la-console/timeout",
                "la-console-k:abc",
                "-s",
                "KILL",
                "930",
                "cargo",
                "test",
                "--workspace"
            ]
        );
    }

    #[test]
    fn repo_is_read_only_and_volumes_are_mounted() {
        let args = args_of(Network::None, &Overlays::default());
        assert!(has(&args, "type=bind,\"src=/repo,x\",dst=/work,readonly"));
        let target = format!(
            "type=volume,src={},dst=/work/target",
            volume_name("k", "target")
        );
        assert!(has(&args, &target), "{args:?}");
        assert!(has(
            &args,
            "type=volume,src=la-console-k-home,dst=/home/la-console"
        ));
    }

    // Chemins de l'hôte attendus avec `/` : vérifié sur Unix seulement.
    #[cfg(unix)]
    #[test]
    fn writable_repo_keeps_protected_zones_read_only() {
        let sensitive = Overlays {
            files: vec![".env".into()],
            dirs: vec![],
        };
        let protected = Overlays {
            files: vec!["la-console.toml".into(), ".env".into()],
            dirs: vec![".git".into()],
        };
        let args = args_with(Network::None, &sensitive, Some(&protected));
        assert!(
            has(&args, "type=bind,\"src=/repo,x\",dst=/work"),
            "{args:?}"
        );
        assert!(!has(&args, "type=bind,\"src=/repo,x\",dst=/work,readonly"));
        assert!(has(
            &args,
            "type=bind,\"src=/repo,x/la-console.toml\",dst=/work/la-console.toml,readonly"
        ));
        assert!(has(
            &args,
            "type=bind,\"src=/repo,x/.git\",dst=/work/.git,readonly"
        ));
        // Le fichier sensible reste recouvert par le vide, une seule fois.
        let env_mounts: Vec<&String> = args
            .iter()
            .filter(|a| a.ends_with("dst=/work/.env,readonly"))
            .collect();
        assert_eq!(
            env_mounts,
            ["type=bind,src=/cfg/empty-file,dst=/work/.env,readonly"]
        );
        // Le reste du durcissement ne change pas.
        assert!(has(&args, "--read-only") && has(&args, "--network=none"));
        // Sans `writes`, les zones protégées ne sont pas montées à part.
        let args = args_of(Network::None, &sensitive);
        assert!(!args.iter().any(|a| a.contains("la-console.toml")));
    }

    #[test]
    fn sensitive_paths_are_covered_read_only() {
        let overlays = Overlays {
            files: vec![".env".into(), "a/b \"c\",d.pem".into()],
            dirs: vec![".aws".into()],
        };
        let args = args_of(Network::None, &overlays);
        assert!(has(
            &args,
            "type=bind,src=/cfg/empty-file,dst=/work/.env,readonly"
        ));
        assert!(has(
            &args,
            "type=bind,src=/cfg/empty-file,\"dst=/work/a/b \"\"c\"\",d.pem\",readonly"
        ));
        assert!(has(
            &args,
            "type=bind,src=/cfg/empty-dir,dst=/work/.aws,readonly"
        ));
    }

    #[test]
    fn volume_names_are_distinct_and_valid() {
        let a = volume_name("k", "a/b");
        let b = volume_name("k", "a_b");
        assert_ne!(a, b);
        assert!(a.starts_with("la-console-k-v-a_b-"));
        assert!(a
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)));
        assert_ne!(volume_name("k", "x"), volume_name("j", "x"));
    }

    #[test]
    fn find_sensitive_walks_ignored_files_and_skips_volumes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join(".gitignore"), ".env\nbuild/\n").unwrap();
        std::fs::write(root.join(".env"), "x").unwrap();
        std::fs::write(root.join(".env.example"), "x").unwrap();
        std::fs::create_dir_all(root.join("app/.aws")).unwrap();
        std::fs::write(root.join("app/.aws/credentials"), "x").unwrap();
        std::fs::create_dir_all(root.join("build")).unwrap();
        std::fs::write(root.join("build/id_rsa"), "x").unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::write(root.join("target/secrets.json"), "x").unwrap();
        std::fs::write(root.join("main.rs"), "x").unwrap();
        let sensibles = crate::config::Config::parse(crate::config::DEFAULT_CONFIG)
            .unwrap()
            .sensibles;
        let mut found = find_sensitive(root, &sensibles, &["target".to_string()]).unwrap();
        found.files.sort();
        assert_eq!(found.files, [".env", "build/id_rsa"]);
        assert_eq!(found.dirs, ["app/.aws"]);
    }

    #[test]
    fn too_many_sensitive_files_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..=MAX_OVERLAYS {
            std::fs::write(dir.path().join(format!("{i}.pem")), "x").unwrap();
        }
        let sensibles = Sensibles::new(&["*.pem"]).unwrap();
        assert!(find_sensitive(dir.path(), &sensibles, &[]).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn container_user_is_never_root() {
        let dir = tempfile::tempdir().unwrap();
        let user = container_user(dir.path());
        assert!(!user.starts_with("0:"), "{user}");
        assert_eq!(container_user(Path::new("/")), "65534:65534");
    }
}
