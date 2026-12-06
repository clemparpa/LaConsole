//! Fichiers que lit `la-console install` (décision D6b.4).
//!
//! `install` a le réseau : il ne doit lire que des fichiers que l'humain
//! contrôle. Le conteneur d'installation ne voit donc pas le dépôt, mais une
//! copie de ces seuls fichiers, faite hors du dépôt :
//!
//! - `inputs` (et les `lockfiles`, d'office) : protégés en écriture,
//!   empreintes enregistrées par `approve` ; un changement exige une
//!   nouvelle approbation ;
//! - `extra_inputs` : fichiers dont l'outil exige la présence sans les
//!   interpréter (sources), copiés tels quels, ni protégés ni approuvés.
//!
//! Un fichier sensible, un lien ou un fichier spécial désigné est refusé.

use std::collections::BTreeMap;
use std::path::Path;

use super::manifest::Container;
use crate::config::{ConfigError, Sensibles};

/// Motifs `.gitignore` de `inputs` ou `extra_inputs`, casse ignorée.
pub fn matcher(patterns: &[String]) -> Result<Sensibles, ConfigError> {
    let patterns: Vec<&str> = patterns.iter().map(String::as_str).collect();
    Sensibles::new(&patterns)
}

/// Rôle d'un fichier vu par `install`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Protégé et approuvé.
    Input,
    /// Copié tel quel.
    Extra,
}

/// Fichiers du dépôt que verra `install`, chemin relatif → rôle. Volumes et
/// `.git` sautés.
pub fn collect(
    root: &Path,
    container: &Container,
    sensibles: &Sensibles,
) -> Result<BTreeMap<String, Kind>, String> {
    let inputs = matcher(&container.inputs).map_err(|err| err.to_string())?;
    let extra = matcher(&container.extra_inputs).map_err(|err| err.to_string())?;
    let mut out = BTreeMap::new();
    for entry in super::plan::walk(root, &container.volumes) {
        let entry = entry.map_err(|err| format!("parcours du repo : {err}"))?;
        if entry.depth() == 0 {
            continue;
        }
        let rel = super::plan::relative(root, entry.path())?;
        if rel.split('/').any(|part| part.eq_ignore_ascii_case(".git")) {
            continue;
        }
        let Some(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            continue;
        }
        let role = if container.lockfiles.contains(&rel) || inputs.is_sensitive(&rel, false) {
            Kind::Input
        } else if extra.is_sensitive(&rel, false) {
            Kind::Extra
        } else {
            continue;
        };
        if !kind.is_file() {
            return Err(format!(
                "entrée d'install « {rel} » : lien ou fichier spécial refusé"
            ));
        }
        if sensibles.is_sensitive(&rel, false) {
            return Err(format!(
                "entrée d'install « {rel} » : fichier sensible, jamais montré au conteneur"
            ));
        }
        out.insert(rel, role);
    }
    Ok(out)
}

/// Empreinte de chaque fichier de `files`, copié dans `dest` s'il est donné
/// (dossiers créés). L'empreinte est celle des octets copiés.
#[allow(clippy::disallowed_methods)] // fichiers désignés par l'humain, jamais montrés à l'agent
pub fn stage(
    root: &Path,
    files: &BTreeMap<String, Kind>,
    dest: Option<&Path>,
) -> Result<BTreeMap<String, String>, String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    let mut out = BTreeMap::new();
    for rel in files.keys() {
        let fail = |err: &dyn std::fmt::Display| format!("entrée d'install « {rel} » : {err}");
        let native = rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c));
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let mut file = options.open(&native).map_err(|err| fail(&err))?;
        if !file.metadata().map_err(|err| fail(&err))?.is_file() {
            return Err(fail(&"pas un fichier ordinaire"));
        }
        let mut copy = match dest {
            Some(dest) => {
                let target = rel.split('/').fold(dest.to_path_buf(), |p, c| p.join(c));
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|err| fail(&err))?;
                }
                Some(std::fs::File::create(&target).map_err(|err| fail(&err))?)
            }
            None => None,
        };
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buf).map_err(|err| fail(&err))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            if let Some(copy) = copy.as_mut() {
                copy.write_all(&buf[..n]).map_err(|err| fail(&err))?;
            }
        }
        let digest: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        out.insert(rel.clone(), digest);
    }
    Ok(out)
}

/// Seulement les entrées approuvées (`Kind::Input`) de `digests`.
pub fn approved_part(
    files: &BTreeMap<String, Kind>,
    digests: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    digests
        .iter()
        .filter(|(rel, _)| files.get(*rel) == Some(&Kind::Input))
        .map(|(rel, digest)| (rel.clone(), digest.clone()))
        .collect()
}

/// Entrées ajoutées, retirées ou modifiées depuis l'approbation.
pub fn changed(approved: &BTreeMap<String, String>, now: &BTreeMap<String, String>) -> Vec<String> {
    let mut out: Vec<String> = now
        .iter()
        .filter(|(rel, digest)| approved.get(*rel) != Some(digest))
        .map(|(rel, _)| rel.clone())
        .collect();
    out.extend(
        approved
            .keys()
            .filter(|rel| !now.contains_key(*rel))
            .cloned(),
    );
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn container(inputs: &[&str], extra: &[&str]) -> Container {
        let list = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
        Container {
            image: "alpine:3.20".to_string(),
            install: None,
            volumes: vec!["target".to_string()],
            lockfiles: vec!["Cargo.lock".to_string(), "absent.lock".to_string()],
            inputs: list(inputs),
            extra_inputs: list(extra),
            build_context: None,
        }
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for rel in [
            "Cargo.toml",
            "Cargo.lock",
            "crates/a/Cargo.toml",
            "crates/a/src/lib.rs",
            "crates/a/src/other.rs",
            ".cargo/config.toml",
            ".env",
            "target/Cargo.toml",
            ".git/Cargo.toml",
        ] {
            let path = root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, rel).unwrap();
        }
        dir
    }

    fn sensibles() -> Sensibles {
        Sensibles::new(&[".env*"]).unwrap()
    }

    #[test]
    fn collect_takes_inputs_lockfiles_and_extras_only() {
        let dir = repo();
        let files = collect(
            dir.path(),
            &container(&["Cargo.toml"], &["crates/*/src/lib.rs"]),
            &sensibles(),
        )
        .unwrap();
        let expected: BTreeMap<String, Kind> = [
            ("Cargo.lock", Kind::Input),
            ("Cargo.toml", Kind::Input),
            ("crates/a/Cargo.toml", Kind::Input),
            ("crates/a/src/lib.rs", Kind::Extra),
        ]
        .into_iter()
        .map(|(rel, kind)| (rel.to_string(), kind))
        .collect();
        assert_eq!(
            files, expected,
            "ni volume, ni .git, ni réglage non déclaré"
        );
    }

    #[test]
    fn sensitive_or_linked_inputs_are_refused() {
        let dir = repo();
        let err = collect(dir.path(), &container(&[".env"], &[]), &sensibles()).unwrap_err();
        assert!(err.contains("fichier sensible"), "{err}");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", dir.path().join("link.toml")).unwrap();
            let err = collect(dir.path(), &container(&["*.toml"], &[]), &sensibles()).unwrap_err();
            assert!(err.contains("lien"), "{err}");
        }
    }

    #[test]
    fn stage_copies_and_digests_the_same_bytes() {
        let dir = repo();
        let files = collect(
            dir.path(),
            &container(&["Cargo.toml"], &["crates/*/src/lib.rs"]),
            &sensibles(),
        )
        .unwrap();
        let dest = tempfile::tempdir().unwrap();
        let staged = stage(dir.path(), &files, Some(dest.path())).unwrap();
        assert_eq!(staged, stage(dir.path(), &files, None).unwrap());
        assert_eq!(
            fs::read_to_string(dest.path().join("crates/a/src/lib.rs")).unwrap(),
            "crates/a/src/lib.rs"
        );
        assert!(!dest.path().join(".cargo").exists());
        let approved = approved_part(&files, &staged);
        assert!(!approved.contains_key("crates/a/src/lib.rs"));
        assert!(changed(&approved, &approved).is_empty());
        fs::write(dir.path().join("Cargo.toml"), "changé").unwrap();
        let now = approved_part(&files, &stage(dir.path(), &files, None).unwrap());
        assert_eq!(changed(&approved, &now), ["Cargo.toml"]);
        let mut fewer = now.clone();
        fewer.remove("Cargo.lock");
        assert_eq!(changed(&approved, &fewer), ["Cargo.lock", "Cargo.toml"]);
    }
}
