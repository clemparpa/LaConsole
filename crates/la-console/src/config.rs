//! Configuration d'un dépôt : le fichier `la-console.toml` à sa racine
//! (décisions D1.1, D1.2, D1.3, D1.12 et D1.13 de la phase 1).
//!
//! - Le fichier est obligatoire : sans lui, la console ne démarre pas.
//! - Sa liste de fichiers sensibles est la liste réelle de la console : rien
//!   n'est codé en dur en plus.
//! - `la-console init` écrit le fichier de base ([`DEFAULT_CONFIG`]).

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::Deserialize;

/// Nom du fichier de configuration, à la racine du dépôt.
pub const CONFIG_FILE: &str = "la-console.toml";

/// Contenu écrit par `la-console init`.
pub const DEFAULT_CONFIG: &str = include_str!("la-console.default.toml");

/// Taille maximale du fichier de configuration.
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(
        "{CONFIG_FILE} introuvable dans {0} : la console ne démarre pas sans lui. \
         Générez-le avec `la-console init --root {0}`, puis relisez-le."
    )]
    Missing(String),
    #[error("{CONFIG_FILE} existe déjà dans {0} : rien n'a été écrit")]
    AlreadyExists(String),
    #[error("{CONFIG_FILE} : fichier trop gros ({MAX_CONFIG_BYTES} octets max)")]
    TooLarge,
    #[error("{CONFIG_FILE} : {0}")]
    Invalid(String),
    #[error("{CONFIG_FILE} : {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    sensitive_files: RawSensitiveFiles,
    #[serde(default)]
    secret_masking: RawSecretMasking,
    #[serde(default)]
    container_limits: Option<ContainerLimits>,
    #[serde(default)]
    protected_files: RawProtectedFiles,
    #[serde(default)]
    write_limits: WriteLimits,
    #[serde(default)]
    http: RawHttp,
}

/// `[http]` (D5.6) : ports de l'hôte que `http` peut joindre sur
/// `localhost`. Sans ports, `http` est indisponible.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHttp {
    #[serde(default)]
    ports: Vec<u16>,
}

/// Nombre maximal de ports déclarés dans `[http]`.
pub const MAX_HTTP_PORTS: usize = 64;

impl RawHttp {
    fn check(&self) -> Result<(), ConfigError> {
        let bad = |what: &str| Err(ConfigError::Invalid(format!("[http] : {what}")));
        if self.ports.len() > MAX_HTTP_PORTS {
            return bad(&format!("au plus {MAX_HTTP_PORTS} ports"));
        }
        if self.ports.contains(&0) {
            return bad("le port 0 n'est pas un port joignable");
        }
        Ok(())
    }
}

/// Quota d'écriture d'une requête (décision D4.6 de la phase 4).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteLimits {
    /// Octets écrits par une requête, tous fichiers confondus, en Mio.
    pub max_mib_per_request: u64,
}

impl Default for WriteLimits {
    fn default() -> Self {
        Self {
            max_mib_per_request: 16,
        }
    }
}

impl WriteLimits {
    /// Plafond accepté pour `max_mib_per_request`.
    pub const MAX_MIB: u64 = 1024;

    pub fn max_bytes_per_request(&self) -> u64 {
        self.max_mib_per_request * 1024 * 1024
    }

    fn check(&self) -> Result<(), ConfigError> {
        if !(1..=Self::MAX_MIB).contains(&self.max_mib_per_request) {
            return Err(ConfigError::Invalid(format!(
                "[write_limits] : `max_mib_per_request` doit valoir entre 1 et {}",
                Self::MAX_MIB
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProtectedFiles {
    #[serde(default)]
    patterns: Vec<String>,
}

/// Limites de chaque conteneur lancé par `trusted` (décision D2.10 de la
/// phase 2). Écrites par `la-console init`, modifiables.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContainerLimits {
    /// Mémoire, swap compris, en Mio.
    pub memory_mib: u64,
    /// Nombre maximal de processus et de fils d'exécution.
    pub pids: u64,
    /// Nombre de CPU (décimal accepté).
    #[serde(deserialize_with = "number")]
    pub cpus: f64,
}

fn number<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Number {
        Int(i64),
        Float(f64),
    }
    Ok(match Number::deserialize(deserializer)? {
        Number::Int(n) => n as f64,
        Number::Float(x) => x,
    })
}

impl ContainerLimits {
    fn check(&self) -> Result<(), ConfigError> {
        let bad = |what: &str| Err(ConfigError::Invalid(format!("[container_limits] : {what}")));
        if self.memory_mib < 64 {
            return bad("`memory_mib` doit valoir au moins 64");
        }
        if self.pids < 16 {
            return bad("`pids` doit valoir au moins 16");
        }
        if !(self.cpus.is_finite() && self.cpus >= 0.01) {
            return bad("`cpus` doit valoir au moins 0.01");
        }
        Ok(())
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSecretMasking {
    #[serde(default)]
    formats: std::collections::BTreeMap<String, RawSecretFormat>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSecretFormat {
    pattern: String,
    #[serde(default = "enabled_by_default")]
    enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSensitiveFiles {
    patterns: Vec<String>,
}

/// Configuration chargée et validée.
#[derive(Debug, Clone)]
pub struct Config {
    pub sensibles: Sensibles,
    /// Formats de secrets masqués dans les sorties (D1.9).
    pub secret_formats: crate::mask::SecretFormats,
    /// Limites des conteneurs de `trusted` (D2.10) ; absentes d'un fichier
    /// écrit avant la phase 2.
    pub container_limits: Option<ContainerLimits>,
    /// Zones protégées en écriture ajoutées par l'humain (D4.4), en plus de
    /// [`crate::protected::ALWAYS_PROTECTED`].
    pub protected_patterns: Vec<String>,
    /// Quota d'écriture d'une requête (D4.6).
    pub write_limits: WriteLimits,
    /// Ports joignables par `http` (D5.6), triés, sans doublon.
    pub http_ports: Vec<u16>,
}

impl Config {
    /// Analyse le contenu d'un `la-console.toml`. Échoue sur toute clé
    /// inconnue ou tout motif invalide.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let raw: RawConfig =
            toml::from_str(text).map_err(|err| ConfigError::Invalid(err.to_string()))?;
        let patterns: Vec<&str> = raw
            .sensitive_files
            .patterns
            .iter()
            .map(String::as_str)
            .collect();
        let formats = raw
            .secret_masking
            .formats
            .iter()
            .filter(|(_, format)| format.enabled)
            .map(|(name, format)| (name.as_str(), format.pattern.as_str()));
        if let Some(limits) = &raw.container_limits {
            limits.check()?;
        }
        raw.write_limits.check()?;
        raw.http.check()?;
        let mut http_ports = raw.http.ports;
        http_ports.sort_unstable();
        http_ports.dedup();
        let protected_patterns = raw.protected_files.patterns;
        crate::protected::Protected::new(&protected_patterns, &[])?;
        Ok(Self {
            container_limits: raw.container_limits.clone(),
            protected_patterns,
            write_limits: raw.write_limits,
            http_ports,
            sensibles: Sensibles::new(&patterns)?.with_dot_git(),
            secret_formats: crate::mask::SecretFormats::new(formats)
                .map_err(ConfigError::Invalid)?,
        })
    }

    /// Charge `la-console.toml` à la racine `root`.
    #[allow(clippy::disallowed_methods)] // lu par la console au démarrage, jamais par l'agent
    pub fn load(root: &Path) -> Result<Self, ConfigError> {
        let path = root.join(CONFIG_FILE);
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(ConfigError::Missing(root.display().to_string()));
            }
            Err(err) => return Err(err.into()),
        };
        let mut text = String::new();
        file.take(MAX_CONFIG_BYTES + 1)
            .read_to_string(&mut text)
            .map_err(|err| ConfigError::Invalid(err.to_string()))?;
        if text.len() as u64 > MAX_CONFIG_BYTES {
            return Err(ConfigError::TooLarge);
        }
        Self::parse(&text)
    }
}

/// Écrit le `la-console.toml` de base dans `root`. Ne remplace jamais un
/// fichier existant.
#[allow(clippy::disallowed_methods)] // écrit par `la-console init`, jamais par l'agent
pub fn init(root: &Path) -> Result<PathBuf, ConfigError> {
    let path = root.join(CONFIG_FILE);
    let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(ConfigError::AlreadyExists(root.display().to_string()));
        }
        Err(err) => return Err(err.into()),
    };
    file.write_all(DEFAULT_CONFIG.as_bytes())?;
    Ok(path)
}

/// Liste des fichiers sensibles : motifs au format `.gitignore`, comparés
/// sans tenir compte de la casse (D1.2).
#[derive(Debug, Clone)]
pub struct Sensibles {
    matcher: Gitignore,
    /// `.git` toujours sensible (D6.25), quels que soient les motifs.
    dot_git: bool,
}

impl Default for Sensibles {
    fn default() -> Self {
        Self::none()
    }
}

impl Sensibles {
    /// Aucun fichier sensible.
    pub fn none() -> Self {
        Self {
            matcher: Gitignore::empty(),
            dot_git: false,
        }
    }

    pub fn new(patterns: &[&str]) -> Result<Self, ConfigError> {
        let mut builder = GitignoreBuilder::new("");
        builder
            .case_insensitive(true)
            .map_err(|err| ConfigError::Invalid(err.to_string()))?;
        for pattern in patterns {
            builder.add_line(None, pattern).map_err(|err| {
                ConfigError::Invalid(format!("motif invalide « {pattern} » : {err}"))
            })?;
            // La comparaison n'ignore que la casse ASCII : la forme pliée du
            // motif couvre `Å`/`å`, `É`/`é`… (D6b.2).
            let folded = crate::names::folded(pattern);
            if folded != **pattern {
                builder.add_line(None, &folded).map_err(|err| {
                    ConfigError::Invalid(format!("motif invalide « {pattern} » : {err}"))
                })?;
            }
        }
        let matcher = builder
            .build()
            .map_err(|err| ConfigError::Invalid(err.to_string()))?;
        Ok(Self {
            matcher,
            dot_git: false,
        })
    }

    /// Dossier sensible le plus haut qui contient `rel` (sans `rel`
    /// lui-même), s'il y en a un : son contenu, noms compris, ne se liste pas
    /// (D6b.8).
    pub fn sensitive_parent<'a>(&self, rel: &'a str) -> Option<&'a str> {
        let rel = rel.trim_start_matches('/');
        rel.match_indices('/')
            .map(|(at, _)| &rel[..at])
            .find(|dir| self.is_sensitive(dir, true))
    }

    /// Rend `.git` (dossier ou fichier, à toute profondeur, casse ignorée)
    /// toujours sensible, quels que soient les motifs, `!` compris (D6.25) :
    /// seule la commande `git` intégrée lit le dépôt, avec ses propres
    /// règles (D6.12).
    pub fn with_dot_git(mut self) -> Self {
        self.dot_git = true;
        self
    }

    /// Vrai si le chemin `rel`, relatif à la racine et écrit avec des `/`,
    /// est sensible, lui-même ou par l'un de ses dossiers parents.
    pub fn is_sensitive(&self, rel: &str, is_dir: bool) -> bool {
        let rel = rel.trim_start_matches('/');
        if rel.is_empty() {
            return false;
        }
        if self.dot_git && rel.split('/').any(|part| part.eq_ignore_ascii_case(".git")) {
            return true;
        }
        self.matcher
            .matched_path_or_any_parents(Path::new(rel), is_dir)
            .is_ignore()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_sensibles() -> Sensibles {
        Config::parse(DEFAULT_CONFIG).unwrap().sensibles
    }

    #[test]
    fn sensitive_parent_is_the_topmost_sensitive_dir() {
        let s = Sensibles::new(&[".aws/", "/secrets/"]).unwrap();
        assert_eq!(s.sensitive_parent(".aws/credentials"), Some(".aws"));
        assert_eq!(s.sensitive_parent("a/.aws/x/y"), Some("a/.aws"));
        assert_eq!(s.sensitive_parent("secrets/a/b"), Some("secrets"));
        assert_eq!(s.sensitive_parent(".aws"), None);
        assert_eq!(s.sensitive_parent("src/a.rs"), None);
    }

    #[test]
    fn dot_git_is_always_sensitive() {
        for config in [
            DEFAULT_CONFIG,
            "[sensitive_files]\npatterns = []\n",
            "[sensitive_files]\npatterns = [\"!.git\", \"!/.git/config\"]\n",
        ] {
            let s = Config::parse(config).unwrap().sensibles;
            for path in [
                ".git",
                ".git/config",
                ".GIT/logs/HEAD",
                "sub/.git",
                "sub/.git/config",
            ] {
                assert!(s.is_sensitive(path, path.ends_with(".git")), "{path}");
            }
            assert!(!s.is_sensitive(".gitignore", false));
            assert!(!s.is_sensitive(".github/workflows/ci.yml", false));
        }
    }

    #[test]
    fn default_config_is_valid() {
        Config::parse(DEFAULT_CONFIG).unwrap();
    }

    #[test]
    fn protected_patterns_are_optional_and_checked() {
        let base = "[sensitive_files]\npatterns = []\n";
        assert!(Config::parse(base).unwrap().protected_patterns.is_empty());
        assert!(Config::parse(DEFAULT_CONFIG)
            .unwrap()
            .protected_patterns
            .is_empty());
        let with = format!("{base}[protected_files]\npatterns = [\"/docs/\"]\n");
        assert_eq!(Config::parse(&with).unwrap().protected_patterns, ["/docs/"]);
        let bad = format!("{base}[protected_files]\npatterns = [\"a[z-a]\"]\n");
        assert!(Config::parse(&bad).is_err());
        let unknown = format!("{base}[protected_files]\nzones = []\n");
        assert!(Config::parse(&unknown).is_err());
    }

    #[test]
    fn write_limits_default_and_bounds() {
        let base = "[sensitive_files]\npatterns = []\n";
        let quota =
            |text: &str| Config::parse(text).map(|c| c.write_limits.max_bytes_per_request());
        assert_eq!(quota(base).unwrap(), 16 * 1024 * 1024);
        assert_eq!(quota(DEFAULT_CONFIG).unwrap(), 16 * 1024 * 1024);
        let with = |n: &str| format!("{base}[write_limits]\nmax_mib_per_request = {n}\n");
        assert_eq!(quota(&with("2")).unwrap(), 2 * 1024 * 1024);
        assert_eq!(quota(&with("1024")).unwrap(), 1024 * 1024 * 1024);
        for bad in ["0", "1025", "-1", "1.5"] {
            assert!(quota(&with(bad)).is_err(), "{bad}");
        }
        assert!(quota(&format!("{base}[write_limits]\nother = 1\n")).is_err());
    }

    /// D5.6 : `[http] ports`, facultatif ; vide par défaut.
    #[test]
    fn http_ports_default_and_bounds() {
        let base = "[sensitive_files]\npatterns = []\n";
        let ports = |text: &str| Config::parse(text).map(|c| c.http_ports);
        assert_eq!(ports(base).unwrap(), Vec::<u16>::new());
        assert_eq!(ports(DEFAULT_CONFIG).unwrap(), Vec::<u16>::new());
        let with = |list: &str| format!("{base}[http]\nports = {list}\n");
        assert_eq!(ports(&with("[8080, 3000, 3000]")).unwrap(), [3000, 8080]);
        for bad in ["[0]", "[65536]", "[-1]", "[\"80\"]", "3000"] {
            assert!(ports(&with(bad)).is_err(), "{bad}");
        }
        let many: Vec<String> = (1..=65).map(|p| p.to_string()).collect();
        assert!(ports(&with(&format!("[{}]", many.join(", ")))).is_err());
        assert!(ports(&format!("{base}[http]\nhosts = []\n")).is_err());
    }

    #[test]
    fn default_list_covers_decided_files() {
        let s = default_sensibles();
        for rel in [
            ".env",
            ".env.local",
            "app/.env.production",
            "certs/server.pem",
            "tls.key",
            "store.p12",
            "store.pfx",
            "id_rsa",
            "keys/id_ed25519.pub",
            "id_ecdsa",
            ".npmrc",
            "front/.npmrc",
            ".yarnrc.yml",
            ".pypirc",
            ".netrc",
            ".git-credentials",
            ".aws/credentials",
            "infra/.aws/config",
            ".azure/profile",
            ".gcloud/creds.json",
            ".kube/config",
            "home/.kube/config",
            ".docker/config.json",
            "terraform.tfstate",
            "prod.tfvars",
            "secrets.json",
            "config/secrets.yml",
            "credentials.json",
        ] {
            assert!(s.is_sensitive(rel, false), "{rel} devrait être sensible");
        }
        for rel in [".aws", ".azure", ".gcloud"] {
            assert!(s.is_sensitive(rel, true), "{rel}/ devrait être sensible");
        }
    }

    #[test]
    fn env_templates_stay_readable() {
        let s = default_sensibles();
        for rel in [
            ".env.example",
            ".env.sample",
            ".env.template",
            "a/.env.example",
        ] {
            assert!(!s.is_sensitive(rel, false), "{rel} devrait rester lisible");
        }
    }

    #[test]
    fn ordinary_files_stay_readable() {
        let s = default_sensibles();
        for rel in [
            "src/main.rs",
            "README.md",
            "Cargo.toml",
            "la-console.toml",
            "environment.ts",
            "docs/secrets-management.md",
            "kube/config",
            "docker/config.json",
        ] {
            assert!(!s.is_sensitive(rel, false), "{rel} devrait rester lisible");
        }
    }

    #[test]
    fn matching_ignores_case() {
        let s = default_sensibles();
        for rel in [
            ".ENV",
            ".Env.Local",
            "ID_RSA",
            "Secrets.JSON",
            ".AWS/credentials",
        ] {
            assert!(s.is_sensitive(rel, false), "{rel} devrait être sensible");
        }
        assert!(!s.is_sensitive(".ENV.EXAMPLE", false));
    }

    /// D6b.2 : la casse non ASCII est ignorée comme la casse ASCII, sur
    /// tous les systèmes (le comparateur seul ne plie que l'ASCII).
    #[test]
    fn non_ascii_case_is_ignored() {
        let s = Sensibles::new(&["/\u{C5}.txt", "/\u{C9}T\u{C9}/"]).unwrap();
        for rel in [
            "\u{C5}.txt",
            "\u{E5}.txt",
            "\u{C9}T\u{C9}/a",
            "\u{E9}t\u{E9}/a",
        ] {
            assert!(s.is_sensitive(rel, false), "{rel}");
        }
    }

    #[test]
    fn list_is_fully_configurable() {
        let s = Sensibles::new(&["*.secret", "!keep.secret"]).unwrap();
        assert!(s.is_sensitive("a.secret", false));
        assert!(!s.is_sensitive("keep.secret", false));
        assert!(!s.is_sensitive(".env", false), "aucune liste cachée");
        assert!(!Sensibles::none().is_sensitive(".env", false));
    }

    #[test]
    fn unknown_keys_and_bad_patterns_are_refused() {
        assert!(Config::parse("[sensitive_files]\npatterns = []\nother = 1\n").is_err());
        assert!(Config::parse("[sensitive_files]\npatterns = []\n[x]\n").is_err());
        assert!(Config::parse("").is_err());
        assert!(Config::parse("[sensitive_files]\npatterns = [\"a[z-a]\"]\n").is_err());
    }

    #[test]
    fn load_requires_the_file() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            Config::load(dir.path()),
            Err(ConfigError::Missing(_))
        ));
        let msg = Config::load(dir.path()).unwrap_err().to_string();
        assert!(msg.contains("la-console init"), "{msg}");
    }

    #[test]
    fn init_writes_default_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = init(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), DEFAULT_CONFIG);
        Config::load(dir.path()).unwrap();
        std::fs::write(dir.path().join(CONFIG_FILE), "modifié").unwrap();
        assert!(matches!(
            init(dir.path()),
            Err(ConfigError::AlreadyExists(_))
        ));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap(),
            "modifié"
        );
    }

    #[test]
    fn default_formats_mask_decided_tokens_only() {
        let f = Config::parse(DEFAULT_CONFIG).unwrap().secret_formats;
        // Faux jetons construits à l'exécution (dépôt public).
        let cases = [
            (format!("{}{}", "ghp_", "a".repeat(36)), "github-token"),
            (format!("{}{}", "gho_", "b".repeat(36)), "github-token"),
            (format!("{}{}", "ghs_", "c".repeat(36)), "github-token"),
            (
                format!("{}{}", "github_pat_", "d".repeat(40)),
                "github-token",
            ),
            (format!("{}{}", "AKIA", "Q".repeat(16)), "aws-access-key"),
            (format!("{}{}", "xoxb-", "1".repeat(20)), "slack-token"),
            (format!("{}{}", "xoxp-", "2".repeat(20)), "slack-token"),
            (
                format!("{}{}", "sk_live_", "e".repeat(24)),
                "stripe-live-key",
            ),
            (format!("{}{}", "sk-ant-", "f".repeat(40)), "anthropic-key"),
            (format!("{}{}", "sk-proj-", "g".repeat(40)), "openai-key"),
            (format!("{}{}", "AIza", "h".repeat(35)), "google-api-key"),
            (format!("{}{}", "npm_", "i".repeat(36)), "npm-token"),
            (
                format!(
                    "-----BEGIN {k}-----\nabc\n-----END {k}-----",
                    k = "PRIVATE KEY"
                ),
                "private-key",
            ),
        ];
        for (secret, name) in cases {
            let text = format!("x {secret} y");
            assert_eq!(
                f.mask(&text),
                format!("x [secret masqué : {name}] y"),
                "{secret}"
            );
        }
        for clean in [
            "ghp_court",
            "sk_test_abcdefghijklmnop",
            "AKIA-not-a-key",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln",
            "fn main() { println!(\"hello\"); }",
        ] {
            assert_eq!(f.mask(clean), clean);
        }
    }

    #[test]
    fn secret_masking_section_is_optional_and_validated() {
        let base = "[sensitive_files]\npatterns = []\n";
        assert!(Config::parse(base).unwrap().secret_formats.is_empty());
        let disabled =
            format!("{base}[secret_masking.formats.x]\npattern = 'X-[0-9]+'\nenabled = false\n");
        assert!(Config::parse(&disabled).unwrap().secret_formats.is_empty());
        let bad = format!("{base}[secret_masking.formats.x]\npattern = 'a['\n");
        assert!(Config::parse(&bad).is_err());
        let unknown = format!("{base}[secret_masking.formats.x]\npattern = 'a'\nother = 1\n");
        assert!(Config::parse(&unknown).is_err());
    }

    #[test]
    fn default_container_limits_are_written() {
        let limits = Config::parse(DEFAULT_CONFIG).unwrap().container_limits;
        assert_eq!(
            limits,
            Some(ContainerLimits {
                memory_mib: 4096,
                pids: 1024,
                cpus: 2.0
            })
        );
    }

    #[test]
    fn container_limits_are_optional_and_validated() {
        let base = "[sensitive_files]\npatterns = []\n";
        assert_eq!(Config::parse(base).unwrap().container_limits, None);
        let with = |body: &str| Config::parse(&format!("{base}[container_limits]\n{body}\n"));
        let ok = with("memory_mib = 512\npids = 64\ncpus = 1").unwrap();
        assert_eq!(ok.container_limits.unwrap().cpus, 1.0);
        assert_eq!(
            with("memory_mib = 512\npids = 64\ncpus = 0.5")
                .unwrap()
                .container_limits
                .unwrap()
                .cpus,
            0.5
        );
        for bad in [
            "memory_mib = 63\npids = 64\ncpus = 1",
            "memory_mib = 512\npids = 15\ncpus = 1",
            "memory_mib = 512\npids = 64\ncpus = 0",
            "memory_mib = 512\npids = 64\ncpus = nan",
            "memory_mib = 512\npids = 64",
            "memory_mib = 512\npids = 64\ncpus = 1\nother = 1",
            "memory_mib = -1\npids = 64\ncpus = 1",
        ] {
            assert!(with(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn oversized_config_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut text = String::from("[sensitive_files]\npatterns = []\n");
        text.push_str(&"#".repeat(MAX_CONFIG_BYTES as usize));
        std::fs::write(dir.path().join(CONFIG_FILE), text).unwrap();
        assert!(matches!(
            Config::load(dir.path()),
            Err(ConfigError::TooLarge)
        ));
    }
}
