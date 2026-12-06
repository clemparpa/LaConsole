//! Manifeste `trusted.toml`, version 2 (décision D2.2 de la phase 2).
//!
//! Écrit par l'humain à la racine du repo. Il dit ce que `trusted <nom>`
//! lance : un programme et ses arguments, sans shell. Les noms des commandes
//! sont libres (D3.1) ; le conteneur et les volumes sont communs.
//!
//! Tout champ inconnu est refusé.

use std::collections::BTreeMap;

use serde::Deserialize;

/// Nom du manifeste, à la racine du repo.
pub const MANIFEST_FILE: &str = "trusted.toml";

/// Dockerfile du repo, créé par `la-console approve` s'il n'existe pas (D2.5).
pub const DOCKERFILE: &str = ".la-console/Dockerfile";

/// `timeout` copié dans l'image (D3.7) : le conteneur s'arrête seul, même
/// si la console a disparu.
pub const TIMEOUT_PROGRAM: &str = "/usr/local/lib/la-console/timeout";

/// Ligne du Dockerfile qui copie `timeout` : le binaire statique de busybox,
/// sous le nom `timeout` (busybox choisit son outil d'après ce nom).
pub const TIMEOUT_LINE: &str =
    "COPY --from=busybox:1.37-musl /bin/busybox /usr/local/lib/la-console/timeout";

/// Marge du `timeout` du conteneur sur le délai de la console, qui reste la
/// borne principale.
pub const TIMEOUT_MARGIN_SECS: u64 = 30;

/// Dockerfile créé par `la-console approve` s'il n'existe pas.
pub fn default_dockerfile(image: &str) -> String {
    format!("FROM {image}\n{TIMEOUT_LINE}\n")
}

/// Le Dockerfile doit contenir [`TIMEOUT_LINE`] (D3.7).
pub fn check_dockerfile(dockerfile: &[u8]) -> Result<(), String> {
    let text = String::from_utf8_lossy(dockerfile);
    if text.lines().any(|line| line.trim() == TIMEOUT_LINE) {
        Ok(())
    } else {
        Err(format!(
            "{DOCKERFILE} : ligne obligatoire absente, ajoutez-la après le FROM final :\n  \
             {TIMEOUT_LINE}"
        ))
    }
}

/// Taille maximale du manifeste et du Dockerfile.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;

/// Version du format.
pub const VERSION: u32 = 2;

/// Longueur maximale d'un nom de commande.
pub const MAX_NAME_LEN: usize = 64;

/// Durée maximale d'une commande : un jour.
pub const MAX_TIMEOUT_SECS: u64 = 24 * 3600;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("{MANIFEST_FILE} : {0}")]
pub struct ManifestError(pub String);

fn invalid(message: impl Into<String>) -> ManifestError {
    ManifestError(message.into())
}

/// Un programme et ses arguments, lancé sans shell. `program` est cherché
/// dans le `PATH` de l'image.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Program {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// Une commande que l'agent peut lancer par `trusted <nom>`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustedCommand {
    pub description: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub timeout_secs: u64,
    /// Variables fixes passées au conteneur (D2.11). Jamais de secret : le
    /// manifeste est dans le repo.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Arguments typés venant de l'agent (D3.2), placés dans `args` par
    /// `"{nom}"`.
    #[serde(default)]
    pub arguments: BTreeMap<String, super::arguments::Argument>,
    /// Repo inscriptible pour cette commande (D4.7) : zones protégées en
    /// lecture seule, changements de zones détectés après coup.
    #[serde(default)]
    pub writes: bool,
}

/// Le conteneur commun à toutes les commandes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Container {
    /// Image de base, écrite dans le `FROM` du Dockerfile créé par
    /// `la-console approve` (D2.5).
    pub image: String,
    /// Installation des dépendances, lancée par `la-console install` (D2.6).
    #[serde(default)]
    pub install: Option<Program>,
    /// Dossiers du repo remplacés par des volumes persistants inscriptibles
    /// (D2.7), chemins relatifs à la racine.
    #[serde(default)]
    pub volumes: Vec<String>,
    /// Fichiers dont le changement exige une nouvelle installation
    /// (D3.4 bis), chemins relatifs à la racine.
    #[serde(default)]
    pub lockfiles: Vec<String>,
    /// Fichiers que lit `install` (D6b.4), motifs `.gitignore` : protégés en
    /// écriture et enregistrés par `approve`. Les lockfiles en font partie
    /// d'office.
    #[serde(default)]
    pub inputs: Vec<String>,
    /// Fichiers qu'`install` doit voir sans les interpréter (sources dont
    /// l'outil exige la présence) : copiés tels quels, ni protégés ni
    /// approuvés. Aucun fichier de réglage d'outil ici.
    #[serde(default)]
    pub extra_inputs: Vec<String>,
    /// Sous-dossier du repo servant de contexte à la construction de l'image
    /// (D6b.6). Absent : aucun contexte, rien du repo n'entre dans l'image.
    /// Déclaré : protégé en écriture (son `.dockerignore` compris), contenu
    /// compris dans l'empreinte approuvée.
    #[serde(default)]
    pub build_context: Option<String>,
}

impl Container {
    /// Motifs protégés en écriture qui viennent du manifeste, en plus des
    /// lockfiles : entrées d'`install` (D6b.4), contexte de construction
    /// (D6b.6).
    pub fn protected_patterns(&self) -> Vec<String> {
        let mut out = self.inputs.clone();
        if let Some(context) = &self.build_context {
            out.push(format!("/{context}/"));
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    version: u32,
    commands: BTreeMap<String, TrustedCommand>,
    container: Container,
}

/// Manifeste chargé et validé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub commands: BTreeMap<String, TrustedCommand>,
    pub container: Container,
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, ManifestError> {
        let raw: RawManifest = toml::from_str(text).map_err(|err| invalid(err.to_string()))?;
        if raw.version != VERSION {
            return Err(invalid(format!(
                "version {} non prise en charge (attendu : version = {VERSION})",
                raw.version
            )));
        }
        if raw.commands.is_empty() {
            return Err(invalid("aucune commande déclarée dans [commands]"));
        }
        for (name, cmd) in &raw.commands {
            if !is_command_name(name) {
                return Err(invalid(format!(
                    "commande « {name} » : nom invalide (une minuscule, puis des \
                     minuscules, chiffres ou `-`, {MAX_NAME_LEN} caractères au plus)"
                )));
            }
            check_command(name, cmd)?;
        }
        check_container(&raw.container)?;
        Ok(Self {
            commands: raw.commands,
            container: raw.container,
        })
    }

    pub fn command(&self, name: &str) -> Option<&TrustedCommand> {
        self.commands.get(name)
    }
}

/// Nom de commande (D3.1) : `[a-z][a-z0-9-]*`.
pub fn is_command_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= MAX_NAME_LEN
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn check_text(what: &str, value: &str) -> Result<(), ManifestError> {
    if value.chars().any(char::is_control) {
        return Err(invalid(format!("{what} : caractère de contrôle interdit")));
    }
    Ok(())
}

fn check_program(what: &str, program: &str, args: &[String]) -> Result<(), ManifestError> {
    if program.trim().is_empty() {
        return Err(invalid(format!("{what} : `program` vide")));
    }
    check_text(what, program)?;
    for arg in args {
        check_text(what, arg)?;
    }
    Ok(())
}

fn check_command(name: &str, cmd: &TrustedCommand) -> Result<(), ManifestError> {
    let what = format!("commande « {name} »");
    check_text(&what, &cmd.description)?;
    check_program(&what, &cmd.program, &cmd.args)?;
    if cmd.timeout_secs == 0 || cmd.timeout_secs > MAX_TIMEOUT_SECS {
        return Err(invalid(format!(
            "{what} : `timeout_secs` doit être entre 1 et {MAX_TIMEOUT_SECS}"
        )));
    }
    for (key, value) in &cmd.env {
        if !is_env_name(key) {
            return Err(invalid(format!(
                "{what} : nom de variable invalide « {key} »"
            )));
        }
        check_text(&what, value)?;
    }
    super::arguments::check_places(&cmd.args, &cmd.arguments)
        .map_err(|err| invalid(format!("{what} : {err}")))
}

fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn check_container(container: &Container) -> Result<(), ManifestError> {
    let image = &container.image;
    if image.is_empty()
        || image.starts_with('-')
        || image.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(invalid(format!("[container] : image invalide « {image} »")));
    }
    if let Some(install) = &container.install {
        check_program("[container] install", &install.program, &install.args)?;
    }
    for (idx, volume) in container.volumes.iter().enumerate() {
        if !is_volume_path(volume) {
            return Err(invalid(format!(
                "[container] : volume invalide « {volume} » (chemin relatif au repo, \
                 caractères autorisés : lettres, chiffres, `._@+-` et `/` entre les parties)"
            )));
        }
        for other in &container.volumes[..idx] {
            if overlaps(volume, other) {
                return Err(invalid(format!(
                    "[container] : volumes « {other} » et « {volume} » imbriqués ou en double"
                )));
            }
        }
    }
    for (field, patterns) in [
        ("inputs", &container.inputs),
        ("extra_inputs", &container.extra_inputs),
    ] {
        super::inputs::matcher(patterns)
            .map_err(|err| invalid(format!("[container] {field} : {err}")))?;
    }
    if let Some(context) = &container.build_context {
        if !is_volume_path(context)
            || context
                .split('/')
                .any(|part| part.eq_ignore_ascii_case(".git"))
        {
            return Err(invalid(format!(
                "[container] : build_context invalide « {context} » (sous-dossier du repo)"
            )));
        }
        if let Some(volume) = container.volumes.iter().find(|v| overlaps(context, v)) {
            return Err(invalid(format!(
                "[container] : build_context « {context} » et volume « {volume} » imbriqués"
            )));
        }
    }
    for (idx, lockfile) in container.lockfiles.iter().enumerate() {
        if !is_volume_path(lockfile) {
            return Err(invalid(format!(
                "[container] : lockfile invalide « {lockfile} » (chemin relatif au repo)"
            )));
        }
        if container.lockfiles[..idx].contains(lockfile) {
            return Err(invalid(format!(
                "[container] : lockfile « {lockfile} » en double"
            )));
        }
        if let Some(volume) = container.volumes.iter().find(|v| overlaps(lockfile, v)) {
            return Err(invalid(format!(
                "[container] : lockfile « {lockfile} » dans le volume « {volume} »"
            )));
        }
    }
    Ok(())
}

/// Chemin relatif simple : des parties non vides séparées par `/`, sans `.`
/// ni `..`. Les caractères sont restreints parce que le chemin entre dans
/// l'option `--mount` du moteur (séparée par des virgules).
fn is_volume_path(path: &str) -> bool {
    !path.is_empty()
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._@+-".contains(c))
        })
}

fn overlaps(a: &str, b: &str) -> bool {
    let within = |inner: &str, outer: &str| {
        inner == outer
            || inner
                .strip_prefix(outer)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    within(a, b) || within(b, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
version = 2

[commands.test]
description = "Tests du projet"
program = "cargo"
args = ["test", "--workspace"]
timeout_secs = 900
env = { RUST_BACKTRACE = "1" }

[container]
image = "rust:1.83"
install = { program = "cargo", args = ["fetch"] }
volumes = ["target"]
"#;

    fn with(old: &str, new: &str) -> Result<Manifest, ManifestError> {
        assert!(EXAMPLE.contains(old), "{old}");
        Manifest::parse(&EXAMPLE.replacen(old, new, 1))
    }

    #[test]
    fn example_of_the_decision_parses() {
        let m = Manifest::parse(EXAMPLE).unwrap();
        let test = m.command("test").unwrap();
        assert_eq!(test.program, "cargo");
        assert_eq!(test.args, ["test", "--workspace"]);
        assert_eq!(test.timeout_secs, 900);
        assert_eq!(test.env["RUST_BACKTRACE"], "1");
        assert_eq!(m.container.image, "rust:1.83");
        assert_eq!(m.container.install.as_ref().unwrap().args, ["fetch"]);
        assert_eq!(m.container.volumes, ["target"]);
        assert!(m.command("build").is_none());
    }

    #[test]
    fn optional_fields_default_to_empty() {
        let m = Manifest::parse(
            "version = 2\n[commands.test]\ndescription = \"t\"\nprogram = \"make\"\n\
             timeout_secs = 1\n[container]\nimage = \"alpine:3.20\"\n",
        )
        .unwrap();
        let test = m.command("test").unwrap();
        assert!(test.args.is_empty() && test.env.is_empty());
        assert!(m.container.install.is_none() && m.container.volumes.is_empty());
    }

    #[test]
    fn unknown_fields_are_refused() {
        assert!(with("version = 2", "version = 2\nother = 1").is_err());
        assert!(with("timeout_secs = 900", "timeout_secs = 900\nshell = true").is_err());
        assert!(with("volumes = [\"target\"]", "volumes = []\nnetwork = \"host\"").is_err());
        assert!(with("args = [\"fetch\"] }", "args = [], env = {} }").is_err());
    }

    #[test]
    fn lockfiles_are_checked() {
        let lock = |list: &str| {
            with(
                "volumes = [\"target\"]",
                &format!("volumes = [\"target\"]\nlockfiles = {list}"),
            )
        };
        let m = lock("[\"Cargo.lock\", \"web/pnpm-lock.yaml\"]").unwrap();
        assert_eq!(m.container.lockfiles, ["Cargo.lock", "web/pnpm-lock.yaml"]);
        assert!(Manifest::parse(EXAMPLE)
            .unwrap()
            .container
            .lockfiles
            .is_empty());
        for bad in [
            "[\"/abs\"]",
            "[\"../x\"]",
            "[\"a,b\"]",
            "[\"a\", \"a\"]",
            "[\"target/x\"]",
            "[\"target\"]",
        ] {
            assert!(lock(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn dockerfile_must_copy_timeout() {
        let generated = default_dockerfile("rust:1.93");
        assert_eq!(
            generated,
            "FROM rust:1.93\nCOPY --from=busybox:1.37-musl /bin/busybox \
             /usr/local/lib/la-console/timeout\n"
        );
        assert!(check_dockerfile(generated.as_bytes()).is_ok());
        let indented = format!("FROM a\r\n  {TIMEOUT_LINE}  \r\nRUN x\n");
        assert!(check_dockerfile(indented.as_bytes()).is_ok());
        let err = check_dockerfile(b"FROM a\n").unwrap_err();
        assert!(err.contains(TIMEOUT_LINE), "{err}");
        assert!(check_dockerfile(format!("# {TIMEOUT_LINE}\n").as_bytes()).is_err());
    }

    #[test]
    fn version_must_be_2() {
        let err = with("version = 2", "version = 1").unwrap_err();
        assert!(err.to_string().contains("version = 2"), "{err}");
        assert!(with("version = 2\n", "").is_err());
    }

    #[test]
    fn command_names_are_free_but_checked() {
        let m = with(
            "[container]",
            "[commands.build-2]\ndescription = \"b\"\nprogram = \"make\"\n\
             timeout_secs = 60\n[container]",
        )
        .unwrap();
        assert_eq!(m.commands.keys().collect::<Vec<_>>(), ["build-2", "test"]);
        assert_eq!(m.command("build-2").unwrap().program, "make");
        for bad in ["Build", "1build", "-b", "b_c", "b.c", "b c", "é", ""] {
            let err = with("[commands.test]", &format!("[commands.\"{bad}\"]")).unwrap_err();
            assert!(err.to_string().contains("nom invalide"), "{bad}: {err}");
        }
        assert!(is_command_name(&"a".repeat(MAX_NAME_LEN)));
        assert!(!is_command_name(&"a".repeat(MAX_NAME_LEN + 1)));
        assert!(!is_command_name(""));
        let empty = "version = 2\ncommands = {}\n[container]\nimage = \"a\"\n";
        assert!(Manifest::parse(empty).is_err());
    }

    #[test]
    fn arguments_are_declared_and_placed() {
        let m = with(
            "args = [\"test\", \"--workspace\"]",
            "args = [\"test\", \"{file}\"]\n\
             arguments.file = { type = \"path\", description = \"Fichier\" }",
        )
        .unwrap();
        let test = m.command("test").unwrap();
        assert_eq!(
            test.arguments["file"].kind,
            super::super::arguments::Kind::Path
        );
        let err = with(
            "args = [\"test\", \"--workspace\"]",
            "args = [\"--file={file}\"]\n\
             arguments.file = { type = \"path\", description = \"Fichier\" }",
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("commande « test » : `--file={file}`"),
            "{err}"
        );
        let err = with(
            "args = [\"test\", \"--workspace\"]",
            "arguments.file = { type = \"texte\", description = \"x\" }",
        )
        .unwrap_err();
        assert!(err.to_string().contains("texte"), "{err}");
    }

    #[test]
    fn program_and_timeout_are_checked() {
        assert!(with("program = \"cargo\"", "program = \" \"").is_err());
        assert!(with("program = \"cargo\"", "program = \"car\\ngo\"").is_err());
        assert!(with("\"--workspace\"", "\"a\\u0000b\"").is_err());
        assert!(with("timeout_secs = 900", "timeout_secs = 0").is_err());
        assert!(with("timeout_secs = 900", "timeout_secs = 86401").is_err());
        assert!(with("timeout_secs = 900", "timeout_secs = 86400").is_ok());
        assert!(
            with("timeout_secs = 900\n", "").is_err(),
            "timeout obligatoire"
        );
        assert!(with("{ program = \"cargo\"", "{ program = \"\"").is_err());
    }

    #[test]
    fn env_names_are_checked() {
        for bad in ["1A", "A-B", "A B", ""] {
            let env = format!("env = {{ \"{bad}\" = \"1\" }}");
            assert!(
                with("env = { RUST_BACKTRACE = \"1\" }", &env).is_err(),
                "{bad}"
            );
        }
        assert!(with("env = { RUST_BACKTRACE = \"1\" }", "env = { _a1 = \"x\" }").is_ok());
        assert!(with("\"1\" }", "\"a\\nb\" }").is_err());
    }

    #[test]
    fn image_is_checked() {
        for bad in ["", "-x", "rust 1", "rust\n:1"] {
            let image = format!("image = {bad:?}");
            assert!(with("image = \"rust:1.83\"", &image).is_err(), "{bad}");
        }
        let ok = "image = \"ghcr.io/org/img@sha256:abc\"";
        assert!(with("image = \"rust:1.83\"", ok).is_ok());
    }

    #[test]
    fn volumes_are_checked() {
        for good in [
            "target",
            "node_modules",
            "a/.venv",
            "x/__snapshots__",
            "a@b+c-d",
        ] {
            let v = format!("volumes = [{good:?}]");
            assert!(with("volumes = [\"target\"]", &v).is_ok(), "{good}");
        }
        for bad in [
            "", "/abs", "a/../b", "..", ".", "a//b", "a/", "a,b", "a=b", "a b", "a\\b", "a:b", "é",
        ] {
            let v = format!("volumes = [{bad:?}]");
            assert!(with("volumes = [\"target\"]", &v).is_err(), "{bad}");
        }
        for (a, b) in [("a", "a"), ("a", "a/b"), ("a/b", "a")] {
            let v = format!("volumes = [{a:?}, {b:?}]");
            assert!(with("volumes = [\"target\"]", &v).is_err(), "{a} {b}");
        }
        let v = "volumes = [\"a\", \"ab\", \"b/a\"]";
        assert!(with("volumes = [\"target\"]", v).is_ok());
    }
}
