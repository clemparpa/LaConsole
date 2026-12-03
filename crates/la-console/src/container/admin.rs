//! Commandes de l'humain : `la-console approve` et `la-console clean`
//! (décisions D2.1, D2.5 et D2.7). Elles n'existent que dans la ligne de
//! commande, jamais dans le protocole de l'agent.

use std::io::Write;
use std::path::Path;

use super::approval::{image_tag, repo_key, Sources, Store};
use super::engine::Engine;
use super::manifest::{check_dockerfile, default_dockerfile, Manifest, DOCKERFILE, MANIFEST_FILE};
use super::plan::{LABEL, LABEL_REPO};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct AdminError(pub String);

fn err(message: impl std::fmt::Display) -> AdminError {
    AdminError(message.to_string())
}

/// Ce que `approve` a fait.
#[derive(Debug, PartialEq, Eq)]
pub enum Approved {
    /// Empreinte enregistrée, image construite.
    Done { image: String },
    /// L'humain a refusé : rien n'est enregistré.
    Declined,
}

/// `la-console approve` : crée `.la-console/Dockerfile` (`FROM <image>` et
/// la copie de `timeout`) s'il n'existe pas, refuse un Dockerfile sans cette
/// copie (D3.7), affiche le manifeste et le Dockerfile,
/// demande confirmation (sauf `assume_yes`), construit l'image avec ces
/// octets-là puis enregistre leur empreinte.
pub fn approve(
    root: &Path,
    engine: &Engine,
    store: &Store,
    assume_yes: bool,
    out: &mut dyn Write,
    confirm: &mut dyn FnMut() -> bool,
) -> Result<Approved, AdminError> {
    let sources = Sources::read(root)
        .map_err(err)?
        .ok_or_else(|| err(format!("aucun {MANIFEST_FILE} dans {}", root.display())))?;
    let text = std::str::from_utf8(&sources.manifest)
        .map_err(|_| err(format!("{MANIFEST_FILE} n'est pas en UTF-8")))?;
    let manifest = Manifest::parse(text).map_err(err)?;
    let sources = if sources.dockerfile.is_none() {
        create_dockerfile(root, &manifest.container.image)?;
        writeln!(
            out,
            "{DOCKERFILE} créé (FROM {}, avec timeout).",
            manifest.container.image
        )
        .map_err(err)?;
        Sources::read(root)
            .map_err(err)?
            .ok_or_else(|| err(format!("{MANIFEST_FILE} a disparu")))?
    } else {
        sources
    };
    let dockerfile = sources.dockerfile.clone().expect("Dockerfile lu");
    check_dockerfile(&dockerfile).map_err(err)?;
    let digest = sources.digest().expect("Dockerfile lu");
    let image = image_tag(&repo_key(root), &digest);
    write!(
        out,
        "--- {MANIFEST_FILE} ---\n{}\n--- {DOCKERFILE} ---\n{}\n---\n\
         L'agent pourra lancer ces commandes dans un conteneur construit à partir de ce \
         Dockerfile (image {image}).\n",
        String::from_utf8_lossy(&sources.manifest).trim_end(),
        String::from_utf8_lossy(&dockerfile).trim_end(),
    )
    .map_err(err)?;
    if !assume_yes {
        write!(out, "Approuver et construire l'image ? [o/N] ").map_err(err)?;
        out.flush().map_err(err)?;
        if !confirm() {
            writeln!(out, "Refusé : rien n'est enregistré.").map_err(err)?;
            return Ok(Approved::Declined);
        }
    }
    engine.check().map_err(err)?;
    let key = repo_key(root);
    let args = [
        "build".to_string(),
        format!("--label={LABEL}"),
        format!("--label={LABEL_REPO}={key}"),
        format!("--tag={image}"),
        "--file=-".to_string(),
        root.to_string_lossy().into_owned(),
    ];
    let ok = engine.run_inherit(&args, &dockerfile).map_err(err)?;
    if !ok {
        return Err(err(
            "construction de l'image échouée : rien n'est enregistré",
        ));
    }
    let path = store.record(root, &digest).map_err(err)?;
    writeln!(out, "Approuvé ({}).", path.display()).map_err(err)?;
    Ok(Approved::Done { image })
}

#[allow(clippy::disallowed_methods)] // écrit par `la-console approve`, jamais par l'agent
fn create_dockerfile(root: &Path, image: &str) -> Result<(), AdminError> {
    let path = root.join(DOCKERFILE);
    let dir = path.parent().expect("dossier .la-console");
    std::fs::create_dir_all(dir).map_err(|e| err(format!("{}: {e}", dir.display())))?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| err(format!("{DOCKERFILE} : {e}")))?;
    file.write_all(default_dockerfile(image).as_bytes())
        .map_err(|e| err(format!("{DOCKERFILE} : {e}")))
}

/// Réponse affirmative à la question de `approve`.
pub fn is_yes(answer: &str) -> bool {
    matches!(
        answer.trim().to_lowercase().as_str(),
        "o" | "oui" | "y" | "yes"
    )
}

/// `la-console clean` : supprime les volumes du repo (D2.7). Renvoie leurs
/// noms.
pub fn clean(root: &Path, engine: &Engine) -> Result<Vec<String>, AdminError> {
    engine.check().map_err(err)?;
    let filter = format!("label={LABEL_REPO}={}", repo_key(root));
    let list = engine
        .call(&["volume", "ls", "--quiet", "--filter", &filter])
        .map_err(err)?;
    let names: Vec<String> = list
        .lines()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(String::from)
        .collect();
    for name in &names {
        engine.call(&["volume", "rm", name]).map_err(err)?;
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "version = 2\n[commands.test]\ndescription = \"t\"\n\
        program = \"true\"\ntimeout_secs = 5\n[container]\nimage = \"alpine:3.20\"\n";

    fn missing_engine() -> Engine {
        Engine::new("/nonexistent/la-console-docker")
    }

    #[test]
    fn approve_creates_the_dockerfile_and_asks_first() {
        let repo = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let store = Store::at(config.path());
        std::fs::write(repo.path().join(MANIFEST_FILE), MANIFEST).unwrap();
        let mut out = Vec::new();
        let mut asked = false;
        let result = approve(
            repo.path(),
            &missing_engine(),
            &store,
            false,
            &mut out,
            &mut || {
                asked = true;
                false
            },
        )
        .unwrap();
        assert_eq!(result, Approved::Declined);
        assert!(asked);
        assert_eq!(
            std::fs::read_to_string(repo.path().join(DOCKERFILE)).unwrap(),
            default_dockerfile("alpine:3.20")
        );
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains("program = \"true\"") && shown.contains("FROM alpine:3.20"));
        assert_eq!(store.approved(repo.path()).unwrap(), None);
    }

    #[test]
    fn approve_keeps_an_existing_dockerfile_with_timeout() {
        let repo = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        std::fs::write(repo.path().join(MANIFEST_FILE), MANIFEST).unwrap();
        std::fs::create_dir(repo.path().join(".la-console")).unwrap();
        let custom = format!("{}RUN true\n", default_dockerfile("alpine:3.20"));
        std::fs::write(repo.path().join(DOCKERFILE), &custom).unwrap();
        let mut out = Vec::new();
        approve(
            repo.path(),
            &missing_engine(),
            &Store::at(config.path()),
            false,
            &mut out,
            &mut || false,
        )
        .unwrap();
        assert!(String::from_utf8(out).unwrap().contains("RUN true"));
        assert_eq!(
            std::fs::read_to_string(repo.path().join(DOCKERFILE)).unwrap(),
            custom
        );
    }

    #[test]
    fn approve_refuses_a_dockerfile_without_timeout() {
        let repo = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        std::fs::write(repo.path().join(MANIFEST_FILE), MANIFEST).unwrap();
        std::fs::create_dir(repo.path().join(".la-console")).unwrap();
        std::fs::write(repo.path().join(DOCKERFILE), "FROM alpine:3.20\n").unwrap();
        let mut out = Vec::new();
        let err = approve(
            repo.path(),
            &missing_engine(),
            &Store::at(config.path()),
            false,
            &mut out,
            &mut || panic!("refus avant la question"),
        )
        .unwrap_err();
        assert!(
            err.0.contains(super::super::manifest::TIMEOUT_LINE),
            "{err}"
        );
        assert!(out.is_empty());
    }

    #[test]
    fn approve_records_nothing_without_engine() {
        let repo = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let store = Store::at(config.path());
        std::fs::write(repo.path().join(MANIFEST_FILE), MANIFEST).unwrap();
        let result = approve(
            repo.path(),
            &missing_engine(),
            &store,
            true,
            &mut Vec::new(),
            &mut || panic!("--yes : pas de question"),
        );
        assert!(result.unwrap_err().0.contains("introuvable"));
        assert_eq!(store.approved(repo.path()).unwrap(), None);
    }

    #[test]
    fn approve_refuses_an_invalid_manifest_before_anything() {
        let repo = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let store = Store::at(config.path());
        assert!(approve(
            repo.path(),
            &missing_engine(),
            &store,
            true,
            &mut Vec::new(),
            &mut || true
        )
        .unwrap_err()
        .0
        .contains("aucun trusted.toml"));
        std::fs::write(repo.path().join(MANIFEST_FILE), "version = 1\n").unwrap();
        assert!(approve(
            repo.path(),
            &missing_engine(),
            &store,
            true,
            &mut Vec::new(),
            &mut || true
        )
        .is_err());
        assert!(!repo.path().join(".la-console").exists());
    }

    #[test]
    fn yes_answers() {
        for yes in ["o", "O", "oui", "y", "yes\n", " Oui "] {
            assert!(is_yes(yes), "{yes}");
        }
        for no in ["", "n", "non", "no", "ok", "oui!"] {
            assert!(!is_yes(no), "{no}");
        }
    }

    #[test]
    fn clean_needs_the_engine() {
        let repo = tempfile::tempdir().unwrap();
        assert!(clean(repo.path(), &missing_engine()).is_err());
    }
}
