//! Lockfiles déclarés par l'humain (décision D3.4 bis).
//!
//! `la-console install` enregistre leur empreinte, hors du repo. Si l'un
//! d'eux change ensuite, `trusted` est refusé : l'agent sait qu'il doit
//! demander à l'humain de relancer `install`. Aucune liste propre à une
//! chaîne d'outils dans la console.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::resolve::Resolver;

/// Empreinte d'un lockfile absent.
pub const ABSENT: &str = "absent";

/// Empreinte sha256 de chaque lockfile, ou [`ABSENT`]. Chaque chemin est
/// résolu dans le repo : un lien qui en sort est refusé.
#[allow(clippy::disallowed_methods)] // fichiers déclarés par l'humain, lus par la console
pub fn digests(root: &Path, lockfiles: &[String]) -> Result<BTreeMap<String, String>, String> {
    let resolver = Resolver::new(root).map_err(|err| err.to_string())?;
    let mut out = BTreeMap::new();
    for lockfile in lockfiles {
        let fail = |err: &dyn std::fmt::Display| format!("lockfile « {lockfile} » : {err}");
        let path = resolver.resolve_read(lockfile).map_err(|err| fail(&err))?;
        let digest = match std::fs::File::open(&path) {
            Ok(mut file) => {
                let mut hasher = Sha256::new();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = file.read(&mut buf).map_err(|err| fail(&err))?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                }
                hasher
                    .finalize()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect()
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => ABSENT.to_string(),
            Err(err) => return Err(fail(&err)),
        };
        out.insert(lockfile.clone(), digest);
    }
    Ok(out)
}

/// Lockfiles modifiés depuis l'installation enregistrée.
pub fn changed(
    installed: &BTreeMap<String, String>,
    now: &BTreeMap<String, String>,
) -> Vec<String> {
    now.iter()
        .filter(|(name, digest)| installed.get(*name) != Some(digest))
        .map(|(name, _)| name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_follow_the_content() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.lock"), "1").unwrap();
        let names = ["a.lock".to_string(), "b.lock".to_string()];
        let first = digests(dir.path(), &names).unwrap();
        assert_eq!(first["b.lock"], ABSENT);
        assert_eq!(first["a.lock"].len(), 64);
        assert!(changed(&first, &first).is_empty());
        std::fs::write(dir.path().join("b.lock"), "2").unwrap();
        let second = digests(dir.path(), &names).unwrap();
        assert_eq!(changed(&first, &second), ["b.lock"]);
        std::fs::write(dir.path().join("a.lock"), "1bis").unwrap();
        let third = digests(dir.path(), &names).unwrap();
        assert_eq!(changed(&first, &third), ["a.lock", "b.lock"]);
        assert_eq!(changed(&BTreeMap::new(), &first), ["a.lock", "b.lock"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_repo_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("x"), "1").unwrap();
        std::os::unix::fs::symlink(outside.path().join("x"), dir.path().join("a.lock")).unwrap();
        let err = digests(dir.path(), &["a.lock".to_string()]).unwrap_err();
        assert!(err.contains("a.lock"), "{err}");
    }
}
