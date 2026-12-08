//! Commandes de l'humain : `la-console approve` et `la-console clean`
//! (décisions D2.1, D2.5 et D2.7). Elles n'existent que dans la ligne de
//! commande, jamais dans le protocole de l'agent.

use std::io::Write;
use std::path::Path;

use super::approval::{image_tag, repo_key, Sources, Store};
use super::engine::Engine;
use super::inputs;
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
    sensibles: &crate::config::Sensibles,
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
    // D6b.6 : un fichier sensible n'entre jamais dans l'image.
    if let Some(rel) = sources
        .context
        .keys()
        .find(|rel| sensibles.is_sensitive(rel, false))
    {
        return Err(err(format!(
            "contexte de construction : {rel} est un fichier sensible"
        )));
    }
    // D6b.4 : ce que verra `install`, empreintes prises maintenant.
    let files = inputs::collect(root, &manifest.container, sensibles).map_err(err)?;
    let staged = inputs::stage(root, &files, None).map_err(err)?;
    let approved_inputs = inputs::approved_part(&files, &staged);
    write!(
        out,
        "--- {MANIFEST_FILE} ---\n{}\n--- {DOCKERFILE} ---\n{}\n---\n\
         L'agent pourra lancer ces commandes dans un conteneur construit à partir de ce \
         Dockerfile (image {image}).\n",
        String::from_utf8_lossy(&sources.manifest).trim_end(),
        String::from_utf8_lossy(&dockerfile).trim_end(),
    )
    .map_err(err)?;
    // D6b.1 : le code des commandes peut lire un fichier sensible malgré le
    // recouvrement (système de fichiers insensible à la casse).
    let sensitive =
        super::plan::find_sensitive(root, sensibles, &manifest.container.volumes).map_err(err)?;
    let present: Vec<String> = sensitive
        .files
        .iter()
        .cloned()
        .chain(sensitive.dirs.iter().map(|dir| format!("{dir}/")))
        .filter(|rel| {
            !rel.trim_end_matches('/')
                .split('/')
                .any(|part| part.eq_ignore_ascii_case(".git"))
        })
        .collect();
    if !present.is_empty() {
        writeln!(
            out,
            "ATTENTION : fichiers sensibles présents dans le dépôt : {}\n\
             L'agent ne peut pas les lire par ses commandes, mais le code lancé par \
             `trusted` le peut (docs/securite.md, « Secrets et trusted »). Sortez les \
             secrets de ce dépôt.",
            present.join(", ")
        )
        .map_err(err)?;
    }
    match &manifest.container.build_context {
        Some(dir) => writeln!(
            out,
            "Contexte de construction « {dir} » (protégé en écriture) : {}",
            sources
                .context
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ),
        None => writeln!(
            out,
            "Aucun contexte de construction : rien du dépôt n'entre dans l'image."
        ),
    }
    .map_err(err)?;
    if manifest.container.install.is_some() {
        let list = |kind: inputs::Kind| {
            let names: Vec<&str> = files
                .iter()
                .filter(|(_, k)| **k == kind)
                .map(|(rel, _)| rel.as_str())
                .collect();
            if names.is_empty() {
                "aucun".to_string()
            } else {
                names.join(", ")
            }
        };
        writeln!(
            out,
            "`la-console install` (avec réseau) ne verra que ces fichiers :\n\
             - entrées, protégées en écriture, approuvées ici : {}\n\
             - lus tels quels, non protégés : {}",
            list(inputs::Kind::Input),
            list(inputs::Kind::Extra),
        )
        .map_err(err)?;
    }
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
    let context = manifest
        .container
        .build_context
        .as_deref()
        .map(|dir| dir.split('/').fold(root.to_path_buf(), |p, c| p.join(c)));
    let args = build_args(&key, &image, context.as_deref());
    let ok = engine.run_inherit(&args, &dockerfile).map_err(err)?;
    if !ok {
        return Err(err(
            "construction de l'image échouée : rien n'est enregistré",
        ));
    }
    store.record_inputs(root, &approved_inputs).map_err(err)?;
    let path = store.record(root, &digest).map_err(err)?;
    writeln!(out, "Approuvé ({}).", path.display()).map_err(err)?;
    // Anciennes images du repo (D3.7) : au mieux, une image encore utilisée
    // par un conteneur reste.
    let removed = remove_images(engine, &key, Some(&image));
    if !removed.is_empty() {
        writeln!(out, "Anciennes images supprimées : {}", removed.join(", ")).map_err(err)?;
    }
    Ok(Approved::Done { image })
}

/// Images du repo `key` : `(identifiant, référence)`, la référence valant
/// `<none>:<none>` pour une image sans étiquette.
fn repo_images(engine: &Engine, key: &str) -> Result<Vec<(String, String)>, AdminError> {
    let filter = format!("label={LABEL_REPO}={key}");
    let list = engine
        .call(&[
            "images",
            "--no-trunc",
            "--filter",
            &filter,
            "--format",
            "{{.ID}} {{.Repository}}:{{.Tag}}",
        ])
        .map_err(err)?;
    Ok(parse_images(&list))
}

fn parse_images(list: &str) -> Vec<(String, String)> {
    list.lines()
        .filter_map(|line| {
            let (id, reference) = line.trim().split_once(' ')?;
            Some((id.to_string(), reference.to_string()))
        })
        .collect()
}

/// Ce qu'il faut passer à `docker image rm` pour chaque image, sauf `keep` :
/// la référence d'une image étiquetée (une image partagée par deux
/// étiquettes perd seulement la sienne), l'identifiant sinon, s'il n'est
/// pas celui de `keep`.
fn images_to_remove(images: &[(String, String)], keep: Option<&str>) -> Vec<String> {
    let kept_id = keep.and_then(|keep| {
        images
            .iter()
            .find(|(_, reference)| reference == keep)
            .map(|(id, _)| id.as_str())
    });
    let mut targets: Vec<String> = Vec::new();
    for (id, reference) in images {
        let target = if reference.contains("<none>") {
            if Some(id.as_str()) == kept_id {
                continue;
            }
            id
        } else if Some(reference.as_str()) == keep {
            continue;
        } else {
            reference
        };
        if !targets.contains(target) {
            targets.push(target.clone());
        }
    }
    targets
}

/// Supprime les images du repo sauf `keep`, au mieux. Renvoie ce qui a été
/// supprimé.
fn remove_images(engine: &Engine, key: &str, keep: Option<&str>) -> Vec<String> {
    let Ok(images) = repo_images(engine, key) else {
        return Vec::new();
    };
    images_to_remove(&images, keep)
        .into_iter()
        .filter(|target| engine.call(&["image", "rm", target]).is_ok())
        .collect()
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

/// Arguments de `docker build` (D6b.6). Sans contexte déclaré, `-` : le
/// Dockerfile arrive par l'entrée standard et rien du repo n'est envoyé au
/// moteur, `.dockerignore` compris.
fn build_args(key: &str, image: &str, context: Option<&Path>) -> Vec<String> {
    let mut args = vec![
        "build".to_string(),
        format!("--label={LABEL}"),
        format!("--label={LABEL_REPO}={key}"),
        format!("--tag={image}"),
    ];
    match context {
        Some(dir) => args.extend(["--file=-".to_string(), dir.to_string_lossy().into_owned()]),
        None => args.push("-".to_string()),
    }
    args
}

/// Ce que `unlock` a fait.
#[derive(Debug, PartialEq, Eq)]
pub enum Unlocked {
    /// Le dépôt n'était pas verrouillé.
    NotLocked,
    /// Verrou levé.
    Done,
    /// L'humain a refusé : le verrou reste.
    Declined,
}

/// `la-console unlock` (D6b.3) : affiche la raison du verrou, demande
/// confirmation, puis le lève. Réservée à l'humain.
pub fn unlock(
    root: &Path,
    store: &Store,
    out: &mut dyn Write,
    confirm: &mut dyn FnMut() -> bool,
) -> Result<Unlocked, AdminError> {
    let Some(reason) = store.locked(root) else {
        writeln!(out, "{} n'est pas verrouillé.", root.display()).map_err(err)?;
        return Ok(Unlocked::NotLocked);
    };
    write!(
        out,
        "Dépôt verrouillé : {reason}\n\
         Vérifiez le dépôt (git status, fichiers protégés et sensibles) avant de \
         lever le verrou. Lever le verrou ? [o/N] "
    )
    .map_err(err)?;
    out.flush().map_err(err)?;
    if !confirm() {
        writeln!(out, "Refusé : le verrou reste.").map_err(err)?;
        return Ok(Unlocked::Declined);
    }
    store.unlock(root).map_err(err)?;
    writeln!(out, "Verrou levé.").map_err(err)?;
    Ok(Unlocked::Done)
}

/// Ce que `clean` a supprimé.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleaned {
    pub volumes: Vec<String>,
    pub images: Vec<String>,
}

/// `la-console clean` : supprime les volumes du repo (D2.7) et, avec
/// `images`, ses images (D3.7) ; l'approbation reste, `approve` reconstruit
/// l'image.
pub fn clean(root: &Path, engine: &Engine, images: bool) -> Result<Cleaned, AdminError> {
    engine.check().map_err(err)?;
    let key = repo_key(root);
    let mut cleaned = Cleaned {
        volumes: clean_volumes(engine, &key)?,
        images: Vec::new(),
    };
    if images {
        cleaned.images = remove_images(engine, &key, None);
        // Une suppression peut échouer parce qu'une précédente a déjà
        // emporté l'image : seul compte ce qui reste.
        let left = repo_images(engine, &key)?;
        if !left.is_empty() {
            let refs: Vec<&str> = left.iter().map(|(_, r)| r.as_str()).collect();
            return Err(err(format!(
                "images encore présentes (utilisées par un conteneur ?) : {}",
                refs.join(", ")
            )));
        }
    }
    Ok(cleaned)
}

fn clean_volumes(engine: &Engine, key: &str) -> Result<Vec<String>, AdminError> {
    let filter = format!("label={LABEL_REPO}={key}");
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

    /// D6b.1 : `approve` avertit des fichiers sensibles présents, avant la
    /// question.
    #[test]
    fn approve_warns_about_sensitive_files() {
        let repo = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        std::fs::write(repo.path().join(MANIFEST_FILE), MANIFEST).unwrap();
        std::fs::write(repo.path().join(".env"), "S=1").unwrap();
        std::fs::create_dir_all(repo.path().join("secrets")).unwrap();
        std::fs::create_dir_all(repo.path().join(".git")).unwrap();
        let sensibles = crate::config::Sensibles::new(&[".env*", "/secrets/"])
            .unwrap()
            .with_dot_git();
        let mut out = Vec::new();
        approve(
            repo.path(),
            &missing_engine(),
            &Store::at(config.path()),
            &sensibles,
            false,
            &mut out,
            &mut || false,
        )
        .unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(
            shown.contains("fichiers sensibles présents dans le dépôt : .env, secrets/\n"),
            "{shown}"
        );
        assert!(shown.find("ATTENTION") < shown.find("Approuver"), "{shown}");
    }

    #[test]
    fn build_has_no_context_unless_declared() {
        let args = build_args("k", "img:1", None);
        assert_eq!(args.last().unwrap(), "-");
        assert!(!args.iter().any(|a| a.starts_with("--file")));
        let args = build_args("k", "img:1", Some(Path::new("/repo/docker")));
        assert_eq!(&args[args.len() - 2..], ["--file=-", "/repo/docker"]);
    }

    #[test]
    fn unlock_shows_the_reason_and_asks_first() {
        let repo = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let store = Store::at(config.path());
        let mut out = Vec::new();
        let mut never = || -> bool { panic!("rien à demander") };
        assert_eq!(
            unlock(repo.path(), &store, &mut out, &mut never).unwrap(),
            Unlocked::NotLocked
        );
        store.lock(repo.path(), "remplacée : trusted.toml").unwrap();
        let mut out = Vec::new();
        assert_eq!(
            unlock(repo.path(), &store, &mut out, &mut || false).unwrap(),
            Unlocked::Declined
        );
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains("remplacée : trusted.toml"), "{shown}");
        assert!(store.locked(repo.path()).is_some());
        let mut out = Vec::new();
        assert_eq!(
            unlock(repo.path(), &store, &mut out, &mut || true).unwrap(),
            Unlocked::Done
        );
        assert_eq!(store.locked(repo.path()), None);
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
            &Default::default(),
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
            &Default::default(),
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
            &Default::default(),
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
            &Default::default(),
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
            &Default::default(),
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
            &Default::default(),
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
        assert!(clean(repo.path(), &missing_engine(), true).is_err());
    }

    #[test]
    fn old_images_are_selected_for_removal() {
        let images = parse_images(
            "sha256:aa la-console-k:new\n\
             sha256:bb la-console-k:old\n\
             sha256:aa la-console-k:same-layers\n\
             sha256:cc <none>:<none>\n\
             sha256:aa <none>:<none>\n\
             \n",
        );
        assert_eq!(images.len(), 5);
        assert_eq!(
            images_to_remove(&images, Some("la-console-k:new")),
            ["la-console-k:old", "la-console-k:same-layers", "sha256:cc"]
        );
        assert_eq!(
            images_to_remove(&images, None),
            [
                "la-console-k:new",
                "la-console-k:old",
                "la-console-k:same-layers",
                "sha256:cc",
                "sha256:aa"
            ]
        );
    }
}
