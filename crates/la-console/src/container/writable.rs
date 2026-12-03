//! Repo inscriptible pour une commande `writes = true` (décision D4.7).
//!
//! Le repo est monté en écriture ; les zones protégées existantes sont
//! remontées en lecture seule avec leur contenu, les fichiers sensibles
//! restent recouverts par le vide. Ce montage ne peut pas empêcher deux
//! choses, que la console **détecte après coup** sans pouvoir les annuler :
//!
//! - la création d'une zone protégée ou sensible qui n'existait pas
//!   (un nouveau `.env.local`, un lockfile absent) ;
//! - le déplacement d'une zone par le renommage d'un dossier parent
//!   (`web/` qui contient `web/pnpm-lock.yaml`).
//!
//! [`Zones::changes`] compare l'état relevé avant la commande à celui
//! d'après. Avant de lancer, [`shared_hardlinks`] refuse un repo où un
//! fichier ordinaire partage son contenu (lien dur) avec une zone : écrire
//! dans l'un modifierait l'autre.

use std::collections::BTreeMap;
use std::path::Path;

use super::plan::{find_protected, find_sensitive, Overlays};
use crate::config::Sensibles;
use crate::platform::FileId;
use crate::protected::Protected;

/// Zones protégées et sensibles relevées dans le repo, avec l'identité de
/// chacune.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zones {
    /// Zones protégées existantes, remontées en lecture seule.
    pub protected: Overlays,
    ids: BTreeMap<String, Identity>,
}

impl Zones {
    /// Relève les zones du repo `root` (volumes sautés).
    pub fn scan(
        root: &Path,
        protected: &Protected,
        sensibles: &Sensibles,
        volumes: &[String],
    ) -> Result<Self, String> {
        let mut zones = find_protected(root, protected, volumes)?;
        let sensitive = find_sensitive(root, sensibles, volumes)?;
        let ids = zones
            .files
            .iter()
            .chain(&zones.dirs)
            .chain(&sensitive.files)
            .chain(&sensitive.dirs)
            .map(|rel| (rel.clone(), id_of(&root.join(rel))))
            .collect();
        // Un lien n'est pas remonté : le moteur suivrait sa cible sur
        // l'hôte, peut-être hors du repo. Il reste relevé dans `ids`.
        let is_link = |rel: &String| {
            std::fs::symlink_metadata(root.join(rel)).map_or(true, |meta| meta.is_symlink())
        };
        zones.files.retain(|rel| !is_link(rel));
        zones.dirs.retain(|rel| !is_link(rel));
        Ok(Self {
            protected: zones,
            ids,
        })
    }

    /// Ce qui a changé entre `self` (avant) et `after` : zones créées,
    /// déplacées ou supprimées, remplacées. Vide si rien n'a bougé.
    pub fn changes(&self, after: &Zones) -> Vec<String> {
        let mut out = Vec::new();
        for (rel, id) in &self.ids {
            match after.ids.get(rel) {
                None => out.push(format!("déplacée ou supprimée : {rel}")),
                Some(now) if now != id => out.push(format!("remplacée : {rel}")),
                Some(_) => {}
            }
        }
        for rel in after.ids.keys() {
            if !self.ids.contains_key(rel) {
                out.push(format!("créée : {rel}"));
            }
        }
        out
    }
}

/// Ce qui distingue une zone d'une autre au même chemin. L'inode seul ne
/// suffit pas : Linux réutilise aussitôt le numéro d'un fichier supprimé.
/// S'y ajoutent le type (lien, fichier, dossier) et, sous Unix, la date de
/// changement d'état (`ctime`) d'un fichier ou d'un lien, qu'aucun programme
/// ne peut fixer à la main.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Identity {
    id: Option<FileId>,
    kind: Option<&'static str>,
    changed: Option<(i64, i64)>,
}

fn id_of(path: &Path) -> Identity {
    let meta = std::fs::symlink_metadata(path).ok();
    let kind = meta.as_ref().map(|meta| {
        let kind = meta.file_type();
        if kind.is_symlink() {
            "lien"
        } else if kind.is_dir() {
            "dossier"
        } else {
            "fichier"
        }
    });
    // Pas pour un dossier : le moteur change sa `ctime` en le montant, et un
    // dossier monté ne peut pas être supprimé puis recréé pendant la commande.
    #[cfg(unix)]
    let changed = meta.as_ref().filter(|meta| !meta.is_dir()).map(|meta| {
        use std::os::unix::fs::MetadataExt;
        (meta.ctime(), meta.ctime_nsec())
    });
    #[cfg(not(unix))]
    let changed = None;
    Identity {
        id: crate::platform::link_info(path).map(|(id, _)| id),
        kind,
        changed,
    }
}

/// Fichiers du repo hors zones qui partagent leur contenu (lien dur) avec
/// un fichier d'une zone protégée ou sensible. Parcourt tout le repo,
/// volumes sautés. Un fichier dont l'identité est illisible compte comme
/// partagé (refus au doute).
pub fn shared_hardlinks(
    root: &Path,
    protected: &Protected,
    sensibles: &Sensibles,
    volumes: &[String],
) -> Result<Vec<String>, String> {
    use std::collections::{BTreeSet, HashSet};
    let mut in_zones: HashSet<(u64, u64)> = HashSet::new();
    let mut outside: Vec<((u64, u64), String)> = Vec::new();
    let mut unknown: BTreeSet<String> = BTreeSet::new();
    for entry in super::plan::walk(root, volumes) {
        let entry = entry.map_err(|err| format!("parcours du repo : {err}"))?;
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let rel = super::plan::relative(root, entry.path())?;
        let Some((id, links)) = crate::platform::link_info(entry.path()) else {
            unknown.insert(rel);
            continue;
        };
        if links < 2 {
            continue;
        }
        let id = (id.dev, id.ino);
        if protected.is_protected(&rel, false) || sensibles.is_sensitive(&rel, false) {
            in_zones.insert(id);
        } else {
            outside.push((id, rel));
        }
    }
    let mut shared: BTreeSet<String> = outside
        .into_iter()
        .filter(|(id, _)| in_zones.contains(id))
        .map(|(_, rel)| rel)
        .collect();
    shared.extend(unknown);
    Ok(shared.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn rules() -> (Protected, Sensibles) {
        (
            Protected::new(&[], &["web/app.lock".to_string()]).unwrap(),
            Sensibles::new(&[".env*"]).unwrap(),
        )
    }

    fn scan(root: &Path) -> Zones {
        let (protected, sensibles) = rules();
        Zones::scan(root, &protected, &sensibles, &["target".to_string()]).unwrap()
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("web")).unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join(".git/config"), "x").unwrap();
        fs::write(root.join("trusted.toml"), "x").unwrap();
        fs::write(root.join("web/app.lock"), "x").unwrap();
        fs::write(root.join("web/.env"), "x").unwrap();
        fs::write(root.join("src.rs"), "x").unwrap();
        // Dans un volume : invisible pour le conteneur, ignoré.
        fs::write(root.join("target/.env"), "x").unwrap();
        dir
    }

    #[test]
    fn scan_lists_existing_protected_zones() {
        let dir = repo();
        let zones = scan(dir.path());
        assert_eq!(zones.protected.dirs, [".git"]);
        let mut files = zones.protected.files.clone();
        files.sort();
        assert_eq!(files, ["trusted.toml", "web/app.lock"]);
    }

    #[cfg(unix)]
    #[test]
    fn links_are_watched_but_never_mounted() {
        let dir = repo();
        let root = dir.path();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret"), "x").unwrap();
        fs::remove_file(root.join("trusted.toml")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret"), root.join("trusted.toml"))
            .unwrap();
        let before = scan(root);
        assert!(!before.protected.files.contains(&"trusted.toml".to_string()));
        fs::remove_file(root.join("trusted.toml")).unwrap();
        fs::write(root.join("trusted.toml"), "y").unwrap();
        assert_eq!(before.changes(&scan(root)), ["remplacée : trusted.toml"]);
    }

    /// Un fichier supprimé puis recréé : Linux peut redonner le même inode.
    #[test]
    fn a_recreated_file_is_replaced_even_with_the_same_inode() {
        let dir = repo();
        let root = dir.path();
        let before = scan(root);
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::remove_file(root.join("web/app.lock")).unwrap();
        fs::write(root.join("web/app.lock"), "x").unwrap();
        assert_eq!(before.changes(&scan(root)), ["remplacée : web/app.lock"]);
    }

    #[test]
    fn nothing_changed_means_no_change() {
        let dir = repo();
        let before = scan(dir.path());
        fs::write(dir.path().join("src.rs"), "y").unwrap();
        fs::write(dir.path().join("new.rs"), "y").unwrap();
        assert!(before.changes(&scan(dir.path())).is_empty());
    }

    #[test]
    fn created_moved_and_replaced_zones_are_reported() {
        let dir = repo();
        let root = dir.path();
        let before = scan(root);
        fs::rename(root.join("web"), root.join("web2")).unwrap();
        fs::create_dir(root.join("web")).unwrap();
        fs::write(root.join("web/app.lock"), "y").unwrap();
        fs::write(root.join(".env.local"), "y").unwrap();
        fs::remove_file(root.join("trusted.toml")).unwrap();
        let changes = before.changes(&scan(root));
        assert!(
            changes.contains(&"remplacée : web/app.lock".to_string()),
            "{changes:?}"
        );
        assert!(
            changes.contains(&"déplacée ou supprimée : web/.env".to_string()),
            "{changes:?}"
        );
        assert!(
            changes.contains(&"créée : .env.local".to_string()),
            "{changes:?}"
        );
        assert!(
            changes.contains(&"déplacée ou supprimée : trusted.toml".to_string()),
            "{changes:?}"
        );
        assert!(
            changes.contains(&"créée : web2/.env".to_string()),
            "{changes:?}"
        );
    }

    #[test]
    fn hardlinks_into_zones_are_found() {
        let dir = repo();
        let root = dir.path();
        let (protected, sensibles) = rules();
        let find =
            || shared_hardlinks(root, &protected, &sensibles, &["target".to_string()]).unwrap();
        assert!(find().is_empty());
        fs::hard_link(root.join("src.rs"), root.join("copy.rs")).unwrap();
        assert!(find().is_empty(), "lien entre deux fichiers ordinaires");
        fs::hard_link(root.join(".git/config"), root.join("cfg")).unwrap();
        fs::hard_link(root.join("web/.env"), root.join("env-copy")).unwrap();
        assert_eq!(find(), ["cfg", "env-copy"]);
    }
}
