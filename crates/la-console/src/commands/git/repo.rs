//! Ouverture du dépôt git de la racine (D6.12, D6.19, D6.22).
//!
//! Avant que `gix` ne lise quoi que ce soit, la console vérifie où mène
//! `.git` :
//!
//! - un dossier `.git` à la racine, ou un fichier `.git` qui désigne un
//!   dossier sous la racine ;
//! - sinon, un worktree lié vérifié dans les deux sens (D6.19) : le fichier
//!   `.git` désigne D, D est directement sous `<commun>/worktrees/`,
//!   `D/commondir` désigne `<commun>` et `D/gitdir` désigne en retour le
//!   `.git` de la racine ;
//! - le dossier commun, le dossier des objets et tous les dépôts d'objets
//!   annexes (alternates, D6.22) restent sous la racine ou, pour un
//!   worktree lié vérifié, sous le dossier commun.
//!
//! Tout le reste est refusé. `gix` est ouvert en mode isolé : ni
//! configuration globale ou système, ni variables `GIT_*` de l'hôte, ni
//! `include` de configuration. Les messages d'erreur ne montrent jamais un
//! chemin de l'hôte.

use std::path::{Path, PathBuf};

use crate::commands::ExecError;

/// Taille maximale lue d'un petit fichier de lien (`.git`, `gitdir`,
/// `commondir`).
const MAX_LINK_FILE_BYTES: u64 = 4096;

pub(crate) struct Repo {
    pub repo: gix::Repository,
    /// Racine de la console (canonique).
    root: PathBuf,
    /// Dossier commun d'un worktree lié vérifié (D6.19), hors de la racine.
    common: Option<PathBuf>,
}

impl Repo {
    /// Racine de la console (canonique).
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Vrai pour un worktree lié (D6.19).
    pub fn is_linked_worktree(&self) -> bool {
        self.common.is_some()
    }

    /// Message d'une erreur de `gix`, sans chemin de l'hôte.
    pub fn scrub(&self, msg: impl std::fmt::Display) -> String {
        scrub(&msg.to_string(), &self.root, self.common.as_deref())
    }
}

/// Ouvre le dépôt de `root` (chemin canonique de la racine).
pub(crate) fn open(root: &Path) -> Result<Repo, ExecError> {
    let dotgit = root.join(".git");
    let meta = match std::fs::symlink_metadata(&dotgit) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(ExecError::Fail(
                "not a git repository (no .git at the root)".to_string(),
            ))
        }
        Err(err) => return Err(ExecError::Fail(format!("cannot read .git: {}", err.kind()))),
    };
    let (git_dir, common) = if meta.is_dir() {
        (canonical(&dotgit, ".git")?, None)
    } else if meta.is_file() {
        from_dotgit_file(root, &dotgit)?
    } else {
        return Err(denied(".git is a symbolic link or a special file"));
    };
    let allowed = |path: &Path| {
        path.starts_with(root) || common.as_deref().is_some_and(|c| path.starts_with(c))
    };

    // Dossier commun déclaré par le dossier git lui-même (`commondir`) : pour
    // un worktree lié vérifié, c'est celui déjà contrôlé ; sinon, il doit
    // rester sous la racine.
    let common_dir = match read_link_file(&git_dir.join("commondir"), "commondir")? {
        Some(target) => canonical(&git_dir.join(target), "commondir")?,
        None => git_dir.clone(),
    };
    if !allowed(&common_dir) {
        return Err(denied(".git declares a common directory outside the root"));
    }
    let objects = canonical(&common_dir.join("objects"), "objects")?;
    if !allowed(&objects) {
        return Err(denied(".git object directory is outside the root"));
    }
    let cwd = root.to_path_buf();
    let alternates = gix::odb::alternate::resolve(objects.clone(), &cwd)
        .map_err(|_| denied("unreadable object alternates (objects/info/alternates)"))?;
    for alt in alternates {
        let alt = canonical(&alt, "alternates")?;
        if !allowed(&alt) {
            return Err(denied(
                "object alternates (objects/info/alternates) point outside the root",
            ));
        }
    }

    let repo = gix::open_opts(root, gix::open::Options::isolated()).map_err(|err| {
        ExecError::Fail(format!(
            "cannot open the repository: {}",
            scrub(&err.to_string(), root, common.as_deref())
        ))
    })?;
    Ok(Repo {
        repo,
        root: root.to_path_buf(),
        common,
    })
}

/// Fichier `.git` : `gitdir: <chemin>`. Rend le dossier git et, pour un
/// worktree lié vérifié hors de la racine, son dossier commun.
fn from_dotgit_file(root: &Path, dotgit: &Path) -> Result<(PathBuf, Option<PathBuf>), ExecError> {
    let text = read_link_file(dotgit, ".git")?.unwrap_or_default();
    let target = text
        .strip_prefix("gitdir:")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| denied(".git file is not a 'gitdir:' link"))?;
    let git_dir = canonical(&root.join(target), ".git")?;
    if git_dir.starts_with(root) {
        return Ok((git_dir, None));
    }
    let outside = ".git points outside the root and is not a verified linked worktree";
    // D est directement sous `<commun>/worktrees/`.
    let parent = git_dir.parent().ok_or_else(|| denied(outside))?;
    if parent.file_name().and_then(|n| n.to_str()) != Some("worktrees") {
        return Err(denied(outside));
    }
    let common = parent
        .parent()
        .ok_or_else(|| denied(outside))?
        .to_path_buf();
    // `D/commondir` désigne bien `<commun>`.
    let declared =
        read_link_file(&git_dir.join("commondir"), "commondir")?.ok_or_else(|| denied(outside))?;
    if canonical(&git_dir.join(declared), "commondir")? != common {
        return Err(denied(outside));
    }
    // `D/gitdir` désigne en retour le `.git` de la racine.
    let back = read_link_file(&git_dir.join("gitdir"), "gitdir")?.ok_or_else(|| denied(outside))?;
    let back = canonical(&git_dir.join(back), "gitdir").map_err(|_| denied(outside))?;
    if back != dotgit {
        return Err(denied(outside));
    }
    Ok((git_dir, Some(common)))
}

/// Lit un petit fichier de lien (borné, UTF-8, espaces de fin retirés).
/// `None` s'il n'existe pas.
#[allow(clippy::disallowed_methods)] // liens de .git, créés par l'humain (.git est protégé en écriture)
fn read_link_file(path: &Path, what: &str) -> Result<Option<String>, ExecError> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(ExecError::Fail(format!(
                "cannot read {what}: {}",
                err.kind()
            )))
        }
    };
    let mut buf = Vec::new();
    file.take(MAX_LINK_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|err| ExecError::Fail(format!("cannot read {what}: {}", err.kind())))?;
    if buf.len() as u64 > MAX_LINK_FILE_BYTES {
        return Err(denied(&format!("{what} is too large to be a git link")));
    }
    let text = String::from_utf8(buf).map_err(|_| denied(&format!("{what} is not UTF-8")))?;
    Ok(Some(text.trim_end().to_string()))
}

fn canonical(path: &Path, what: &str) -> Result<PathBuf, ExecError> {
    crate::platform::canonicalize(path)
        .map_err(|err| ExecError::Fail(format!("cannot resolve {what}: {}", err.kind())))
}

fn denied(msg: &str) -> ExecError {
    ExecError::Denied(format!("git: {msg}"))
}

/// Retire d'un message les chemins de l'hôte : la racine devient `/`, le
/// dossier commun `<common>`.
fn scrub(msg: &str, root: &Path, common: Option<&Path>) -> String {
    let mut out = msg.to_string();
    if let Some(common) = common {
        out = out.replace(&common.display().to_string(), "<common>");
    }
    let root = root.display().to_string();
    out.replace(&format!("{root}{}", std::path::MAIN_SEPARATOR), "/")
        .replace(&format!("{root}/"), "/")
        .replace(&root, "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_removes_host_paths() {
        let root = Path::new("/h/u/repo");
        let common = Path::new("/h/u/main/.git");
        assert_eq!(
            scrub(
                "bad /h/u/repo/.git/HEAD and /h/u/main/.git/x",
                root,
                Some(common)
            ),
            "bad /.git/HEAD and <common>/x"
        );
        assert_eq!(scrub("at /h/u/repo", root, None), "at /");
    }
}
