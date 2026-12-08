//! Chemins donnés à `git` (`-- chemin`) : relatifs à la racine, `/` étant
//! la racine (D5.26) ; un chemin désigne un fichier ou tout un dossier.

use super::fmt::CommitView;
use super::repo::Repo;
use crate::commands::ExecError;

/// Normalise les chemins : `./` et `/` de tête retirés, `..` refusé.
/// Un chemin qui désigne la racine (`.`, `/`) annule le filtre : la liste
/// rendue est alors vide.
pub(super) fn normalize_all(paths: &[String]) -> Result<Vec<String>, ExecError> {
    let mut out = Vec::new();
    for path in paths {
        let mut parts = Vec::new();
        for part in path.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    return Err(ExecError::Denied(format!(
                        "git: path '{path}' leaves the root"
                    )))
                }
                _ => parts.push(part),
            }
        }
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        out.push(parts.join("/"));
    }
    Ok(out)
}

/// Vrai si `path` (chemin d'une entrée, relatif à la racine) est désigné par
/// l'un des chemins normalisés `specs` (lui-même ou un dossier parent) ;
/// toujours vrai si `specs` est vide.
pub(super) fn matches(path: &str, specs: &[String]) -> bool {
    specs.is_empty()
        || specs.iter().any(|spec| {
            path == spec
                || (path.len() > spec.len()
                    && path.starts_with(spec.as_str())
                    && path.as_bytes()[spec.len()] == b'/')
        })
}

/// Vrai si `operand` désigne une entrée existante de l'arbre de travail.
pub(super) fn exists_in_worktree(repo: &Repo, operand: &str) -> bool {
    match normalize_all(&[operand.to_string()]) {
        Ok(parts) if parts.is_empty() => true,
        Ok(parts) => std::fs::symlink_metadata(repo.root().join(&parts[0])).is_ok(),
        Err(_) => false,
    }
}

/// Vrai si le commit change l'un des chemins par rapport à chacun de ses
/// parents (un commit identique à l'un de ses parents pour ces chemins est
/// omis, comme dans git) ; un commit racine, s'il contient l'un d'eux.
pub(super) fn touches(repo: &Repo, view: &CommitView, specs: &[String]) -> Result<bool, ExecError> {
    let fail = |err: &dyn std::fmt::Display| ExecError::Fail(format!("git: {}", repo.scrub(err)));
    let ids = |tree_id: gix::ObjectId| -> Result<Vec<Option<gix::ObjectId>>, ExecError> {
        let tree = repo.repo.find_tree(tree_id).map_err(|e| fail(&e))?;
        Ok(specs
            .iter()
            .map(|spec| {
                tree.lookup_entry_by_path(spec)
                    .ok()
                    .flatten()
                    .map(|entry| entry.object_id())
            })
            .collect())
    };
    let mine = ids(view.tree)?;
    if view.parents.is_empty() {
        return Ok(mine.iter().any(Option::is_some));
    }
    for parent in &view.parents {
        let parent_tree = repo
            .repo
            .find_commit(*parent)
            .and_then(|c| c.tree_id().map(|id| id.detach()))
            .map_err(|e| fail(&e))?;
        if ids(parent_tree)? == mine {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize() {
        let specs = normalize_all(&["./src/".to_string(), "/doc/a.md".to_string()]).unwrap();
        assert_eq!(specs, ["src", "doc/a.md"]);
        assert!(normalize_all(&[".".to_string()]).unwrap().is_empty());
        assert!(matches("src/main.rs", &specs));
        assert!(matches("doc/a.md", &specs));
        assert!(!matches("srcx/main.rs", &specs));
        assert!(!matches("doc/a.mdx", &specs));
        assert!(matches("any", &[]));
        assert!(normalize_all(&["../x".to_string()]).is_err());
    }
}
