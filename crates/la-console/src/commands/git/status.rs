//! `git status` : format long (défaut), `-s`/`--short`, `--porcelain`,
//! `-b`/`--branch`, `-u<mode>`/`--untracked-files=no|normal|all`,
//! `[--] chemin…`. Branche amont (avance, retard) d'après la configuration
//! du dépôt. Un worktree lié est signalé (D6.19).

use super::diff::{self, quote_path, FileChange, Status};
use super::worktree::{self, WtState};
use super::{paths, unsupported, Git};
use crate::commands::ExecError;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Untracked {
    No,
    Normal,
    All,
}

/// Changement de l'arbre de travail par rapport à l'index.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unstaged {
    Modified,
    TypeChange,
    Deleted,
}

struct Branch {
    /// Nom court de la branche ; `None` : HEAD détachée.
    name: Option<String>,
    /// Commit de HEAD ; `None` : branche à naître.
    head: Option<gix::ObjectId>,
    upstream: Option<Upstream>,
}

pub(super) struct Upstream {
    /// Nom affiché (`origin/main`).
    pub name: String,
    /// `(avance, retard)` ; `None` : la branche amont n'existe plus.
    pub counts: Option<(usize, usize)>,
}

pub(super) fn run(git: &Git, args: &[&str]) -> Result<String, ExecError> {
    let (mut short, mut branch_line) = (false, false);
    let mut untracked_mode = Untracked::Normal;
    let mut raw_paths = Vec::new();
    let mut opts_done = false;
    for &arg in args {
        if opts_done || !arg.starts_with('-') {
            raw_paths.push(arg.to_string());
            continue;
        }
        match arg {
            "--" => opts_done = true,
            "-s" | "--short" | "--porcelain" | "--porcelain=v1" => short = true,
            "-b" | "--branch" => branch_line = true,
            "--long" => short = false,
            "--no-color" => {}
            "-u" | "-uall" | "--untracked-files" | "--untracked-files=all" => {
                untracked_mode = Untracked::All
            }
            "-uno" | "--untracked-files=no" => untracked_mode = Untracked::No,
            "-unormal" | "--untracked-files=normal" => untracked_mode = Untracked::Normal,
            "-sb" | "-bs" => {
                short = true;
                branch_line = true;
            }
            _ => return Err(unsupported("status", arg)),
        }
    }
    let specs = paths::normalize_all(&raw_paths)?;
    let branch = branch_info(git)?;
    let index = worktree::read_index(git)?;

    // Index par rapport à HEAD (renommages détectés).
    let head_tree = match branch.head {
        Some(head) => Some(super::log::parent_tree(&git.repo, head)?),
        None => None,
    };
    let index_tree = worktree::tree_of_index(git, &index, false)?;
    let staged: Vec<FileChange> = diff::tree_changes(git, head_tree, Some(index_tree), &specs)?
        .into_iter()
        .filter(|fc| !index.unmerged.iter().any(|u| u == fc.path()))
        .collect();
    // Arbre de travail par rapport à l'index.
    let mut unstaged: Vec<(String, Unstaged)> = Vec::new();
    for entry in &index.entries {
        git.budget.check("git status")?;
        if !paths::matches(&entry.path, &specs) {
            continue;
        }
        match worktree::worktree_state(git, &index, entry)? {
            WtState::Unchanged => {}
            WtState::Deleted => unstaged.push((entry.path.clone(), Unstaged::Deleted)),
            WtState::Modified { mode, .. } => {
                let kind = if (mode & 0o170000) != (entry.mode & 0o170000) {
                    Unstaged::TypeChange
                } else {
                    Unstaged::Modified
                };
                unstaged.push((entry.path.clone(), kind));
            }
        }
    }
    let unmerged: Vec<(String, u8)> = index
        .unmerged
        .iter()
        .cloned()
        .zip(index.unmerged_stages.iter().copied())
        .filter(|(p, _)| paths::matches(p, &specs))
        .collect();
    let untracked: Vec<String> = match untracked_mode {
        Untracked::No => Vec::new(),
        mode => {
            let files: Vec<String> = worktree::untracked(git, &index, true)?
                .into_iter()
                .filter(|p| paths::matches(p, &specs))
                .collect();
            if mode == Untracked::All {
                files
            } else {
                worktree::collapse_untracked(&index, &files)
            }
        }
    };
    let view = View {
        branch: &branch,
        staged: &staged,
        unstaged: &unstaged,
        unmerged: &unmerged,
        untracked: &untracked,
        untracked_mode,
        linked: git.repo.is_linked_worktree(),
        merging: git.repo.repo.git_dir().join("MERGE_HEAD").exists(),
    };
    Ok(if short {
        view.short(branch_line)
    } else {
        view.long()
    })
}

fn branch_info(git: &Git) -> Result<Branch, ExecError> {
    let repo = &git.repo.repo;
    let full = repo.head_name().ok().flatten();
    let name = full.as_ref().map(|n| n.shorten().to_string());
    let head = repo.head_id().ok().map(|id| id.detach());
    let upstream = match (&name, head) {
        (Some(name), Some(head)) => upstream(git, name, head),
        _ => None,
    };
    Ok(Branch {
        name,
        head,
        upstream,
    })
}

/// Branche amont d'après `branch.<nom>.remote` et `branch.<nom>.merge`.
pub(super) fn upstream(git: &Git, name: &str, head: gix::ObjectId) -> Option<Upstream> {
    let repo = &git.repo.repo;
    let config = repo.config_snapshot();
    let remote = config
        .string(format!("branch.{name}.remote").as_str())?
        .to_string();
    let merge = config
        .string(format!("branch.{name}.merge").as_str())?
        .to_string();
    let short = merge
        .strip_prefix("refs/heads/")
        .unwrap_or(&merge)
        .to_string();
    let (shown, reference) = if remote == "." {
        (short.clone(), format!("refs/heads/{short}"))
    } else {
        (
            format!("{remote}/{short}"),
            format!("refs/remotes/{remote}/{short}"),
        )
    };
    let counts = repo
        .find_reference(reference.as_str())
        .ok()
        .and_then(|mut r| r.peel_to_id().ok())
        .map(|id| id.detach())
        .map(|up| (count_only_in(git, head, up), count_only_in(git, up, head)));
    Some(Upstream {
        name: shown,
        counts,
    })
}

/// Nombre de commits accessibles depuis `tip` mais pas depuis `other`.
fn count_only_in(git: &Git, tip: gix::ObjectId, other: gix::ObjectId) -> usize {
    git.repo
        .repo
        .rev_walk([tip])
        .with_hidden([other])
        .all()
        .map(|walk| walk.filter(Result::is_ok).count())
        .unwrap_or(0)
}

struct View<'a> {
    branch: &'a Branch,
    staged: &'a [FileChange],
    unstaged: &'a [(String, Unstaged)],
    unmerged: &'a [(String, u8)],
    untracked: &'a [String],
    untracked_mode: Untracked,
    linked: bool,
    /// Fusion en cours (`MERGE_HEAD`).
    merging: bool,
}

/// Libellé d'un conflit selon les étapes présentes, comme git.
fn unmerged_label(mask: u8) -> (&'static str, &'static str) {
    match mask {
        1 => ("both deleted:", "DD"),
        2 => ("added by us:", "AU"),
        3 => ("deleted by them:", "UD"),
        4 => ("added by them:", "UA"),
        5 => ("deleted by us:", "DU"),
        6 => ("both added:", "AA"),
        _ => ("both modified:", "UU"),
    }
}

fn staged_label(fc: &FileChange) -> (&'static str, char) {
    let type_change = matches!((&fc.old, &fc.new), (Some(o), Some(n)) if (o.mode & 0o170000) != (n.mode & 0o170000));
    match fc.status {
        Status::Added => ("new file:", 'A'),
        Status::Deleted => ("deleted:", 'D'),
        Status::Renamed(_) => ("renamed:", 'R'),
        Status::Modified if type_change => ("typechange:", 'T'),
        Status::Modified => ("modified:", 'M'),
    }
}

fn staged_path(fc: &FileChange) -> String {
    match (&fc.status, &fc.old) {
        (Status::Renamed(_), Some(old)) => {
            format!("{} -> {}", quote_path(&old.path), quote_path(fc.path()))
        }
        _ => quote_path(fc.path()),
    }
}

impl View<'_> {
    fn long(&self) -> String {
        let mut out = String::new();
        match (&self.branch.name, self.branch.head) {
            (Some(name), _) => out.push_str(&format!("On branch {name}\n")),
            (None, Some(head)) => {
                out.push_str(&format!("HEAD detached at {}\n", head.to_hex_with_len(7)))
            }
            (None, None) => out.push_str("Not currently on any branch.\n"),
        }
        if self.linked {
            out.push_str(
                "Linked worktree (objects and branches shared with the main repository)\n",
            );
        }
        if let Some(up) = &self.branch.upstream {
            out.push_str(&upstream_long(up));
        }
        if self.merging {
            if self.unmerged.is_empty() {
                out.push_str("All conflicts fixed but you are still merging.\n  (use \"git commit\" to conclude merge)\n\n");
            } else {
                out.push_str("You have unmerged paths.\n  (fix conflicts and run \"git commit\")\n  (use \"git merge --abort\" to abort the merge)\n\n");
            }
        }
        if self.branch.head.is_none() {
            out.push_str("\nNo commits yet\n\n");
        }
        // Largeurs des libellés, comme git (le plus long + une espace).
        const CHANGE_WIDTH: usize = 12;
        const UNMERGED_WIDTH: usize = 17;
        if !self.staged.is_empty() {
            out.push_str("Changes to be committed:\n");
            if self.branch.head.is_some() {
                out.push_str("  (use \"git restore --staged <file>...\" to unstage)\n");
            } else {
                out.push_str("  (use \"git rm --cached <file>...\" to unstage)\n");
            }
            for fc in self.staged {
                let (label, _) = staged_label(fc);
                out.push_str(&format!("\t{label:<CHANGE_WIDTH$}{}\n", staged_path(fc)));
            }
            out.push('\n');
        }
        if !self.unmerged.is_empty() {
            out.push_str("Unmerged paths:\n");
            out.push_str("  (use \"git add <file>...\" to mark resolution)\n");
            for (path, mask) in self.unmerged {
                let (label, _) = unmerged_label(*mask);
                out.push_str(&format!("\t{label:<UNMERGED_WIDTH$}{}\n", quote_path(path)));
            }
            out.push('\n');
        }
        if !self.unstaged.is_empty() {
            out.push_str("Changes not staged for commit:\n");
            if self.unstaged.iter().any(|(_, k)| *k == Unstaged::Deleted) {
                out.push_str("  (use \"git add/rm <file>...\" to update what will be committed)\n");
            } else {
                out.push_str("  (use \"git add <file>...\" to update what will be committed)\n");
            }
            out.push_str(
                "  (use \"git restore <file>...\" to discard changes in working directory)\n",
            );
            for (path, kind) in self.unstaged {
                let label = match kind {
                    Unstaged::Modified => "modified:",
                    Unstaged::TypeChange => "typechange:",
                    Unstaged::Deleted => "deleted:",
                };
                out.push_str(&format!("\t{label:<CHANGE_WIDTH$}{}\n", quote_path(path)));
            }
            out.push('\n');
        }
        if !self.untracked.is_empty() {
            out.push_str("Untracked files:\n");
            out.push_str("  (use \"git add <file>...\" to include in what will be committed)\n");
            for path in self.untracked {
                out.push_str(&format!("\t{}\n", quote_path(path)));
            }
            out.push('\n');
        }
        if self.untracked_mode == Untracked::No && !self.staged.is_empty() {
            out.push_str("Untracked files not listed (use -u option to show untracked files)\n");
        }
        if self.staged.is_empty() {
            if !self.unstaged.is_empty() || !self.unmerged.is_empty() {
                out.push_str(
                    "no changes added to commit (use \"git add\" and/or \"git commit -a\")\n",
                );
            } else if !self.untracked.is_empty() {
                out.push_str(
                    "nothing added to commit but untracked files present (use \"git add\" to track)\n",
                );
            } else if self.branch.head.is_none() {
                out.push_str(
                    "nothing to commit (create/copy files and use \"git add\" to track)\n",
                );
            } else if self.untracked_mode == Untracked::No {
                out.push_str("nothing to commit (use -u to show untracked files)\n");
            } else {
                out.push_str("nothing to commit, working tree clean\n");
            }
        }
        out
    }

    fn short(&self, branch_line: bool) -> String {
        let mut out = String::new();
        if branch_line {
            out.push_str("## ");
            match (&self.branch.name, self.branch.head) {
                (Some(name), None) => out.push_str(&format!("No commits yet on {name}")),
                (Some(name), Some(_)) => out.push_str(name),
                (None, _) => out.push_str("HEAD (no branch)"),
            }
            if let Some(up) = &self.branch.upstream {
                out.push_str(&format!("...{}", up.name));
                match up.counts {
                    None => out.push_str(" [gone]"),
                    Some((0, 0)) => {}
                    Some((ahead, 0)) => out.push_str(&format!(" [ahead {ahead}]")),
                    Some((0, behind)) => out.push_str(&format!(" [behind {behind}]")),
                    Some((ahead, behind)) => {
                        out.push_str(&format!(" [ahead {ahead}, behind {behind}]"))
                    }
                }
            }
            out.push('\n');
        }
        // Une ligne par chemin, triée : état dans l'index (X) et dans
        // l'arbre de travail (Y).
        let mut rows: Vec<(String, String)> = Vec::new();
        for fc in self.staged {
            let (_, x) = staged_label(fc);
            let y = self
                .unstaged
                .iter()
                .find(|(p, _)| p == fc.path())
                .map(|(_, k)| short_code(*k))
                .unwrap_or(' ');
            rows.push((fc.path().to_string(), format!("{x}{y} {}", staged_path(fc))));
        }
        for (path, kind) in self.unstaged {
            if self.staged.iter().any(|fc| fc.path() == path) {
                continue;
            }
            rows.push((
                path.clone(),
                format!(" {} {}", short_code(*kind), quote_path(path)),
            ));
        }
        for (path, mask) in self.unmerged {
            let (_, code) = unmerged_label(*mask);
            rows.push((path.clone(), format!("{code} {}", quote_path(path))));
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, row) in rows {
            out.push_str(&row);
            out.push('\n');
        }
        for path in self.untracked {
            out.push_str(&format!("?? {}\n", quote_path(path)));
        }
        out
    }
}

fn short_code(kind: Unstaged) -> char {
    match kind {
        Unstaged::Modified => 'M',
        Unstaged::TypeChange => 'T',
        Unstaged::Deleted => 'D',
    }
}

fn upstream_long(up: &Upstream) -> String {
    let name = &up.name;
    let plural = |n: usize| if n == 1 { "commit" } else { "commits" };
    match up.counts {
        None => format!(
            "Your branch is based on '{name}', but the upstream is gone.\n  (use \"git branch --unset-upstream\" to fixup)\n\n"
        ),
        Some((0, 0)) => format!("Your branch is up to date with '{name}'.\n\n"),
        Some((ahead, 0)) => format!(
            "Your branch is ahead of '{name}' by {ahead} {}.\n  (use \"git push\" to publish your local commits)\n\n",
            plural(ahead)
        ),
        Some((0, behind)) => format!(
            "Your branch is behind '{name}' by {behind} {}, and can be fast-forwarded.\n  (use \"git pull\" to update your local branch)\n\n",
            plural(behind)
        ),
        Some((ahead, behind)) => format!(
            "Your branch and '{name}' have diverged,\nand have {ahead} and {behind} different commits each, respectively.\n  (use \"git pull\" if you want to integrate the remote branch with yours)\n\n"
        ),
    }
}
