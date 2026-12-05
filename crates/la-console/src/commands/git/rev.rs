//! Révisions acceptées (D6.8) : `HEAD`, `HEAD~n`, `HEAD^`, branches, tags,
//! identifiants abrégés. Pas de reflog (`@{…}`), ni recherche par message
//! (`:/…`, `^{/…}`), ni chemin dans l'index (`:chemin`) : ces formes sont
//! refusées avant d'arriver à `gix`.

use super::repo::Repo;
use crate::commands::ExecError;

/// Contrôle la forme d'une révision, sans la résoudre.
pub(super) fn check(spec: &str) -> Result<(), ExecError> {
    let bad = spec.is_empty()
        || spec.starts_with('-')
        || spec.contains("@{")
        || spec.contains(':')
        || spec.contains("^{")
        || spec.contains("..")
        || spec.chars().any(|c| c.is_whitespace() || c.is_control());
    if bad {
        return Err(ExecError::Fail(format!(
            "git: revision '{spec}' not accepted (HEAD, HEAD~n, HEAD^, branch, tag or abbreviated id; no reflog @{{...}})"
        )));
    }
    Ok(())
}

/// Résout une révision en identifiant d'objet.
pub(super) fn resolve(repo: &Repo, spec: &str) -> Result<gix::ObjectId, ExecError> {
    check(spec)?;
    repo.repo
        .rev_parse_single(spec)
        .map(|id| id.detach())
        .map_err(|_| ExecError::Fail(format!("git: unknown revision '{spec}'")))
}

/// Résout une révision en commit (un tag annoté est suivi).
pub(super) fn resolve_commit(repo: &Repo, spec: &str) -> Result<gix::ObjectId, ExecError> {
    let id = resolve(repo, spec)?;
    repo.repo
        .find_object(id)
        .ok()
        .and_then(|obj| obj.peel_to_commit().ok())
        .map(|commit| commit.id)
        .ok_or_else(|| ExecError::Fail(format!("git: '{spec}' is not a commit")))
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn revision_forms() {
        for ok in [
            "HEAD",
            "HEAD~3",
            "HEAD^",
            "HEAD^2",
            "main",
            "v1.0",
            "a1b2c3d",
            "feature/x",
            "@",
        ] {
            assert!(check(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "-n",
            "HEAD@{1}",
            "@{-1}",
            ":/fix",
            "HEAD^{/fix}",
            "HEAD:src",
            "a..b",
            "a b",
        ] {
            assert!(check(bad).is_err(), "{bad}");
        }
    }
}
