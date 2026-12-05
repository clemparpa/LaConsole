//! Tests de la commande `git` : les dépôts sont construits avec le binaire
//! `git` de la machine de test (configuration de l'hôte neutralisée, dates
//! fixes), puis lus par la commande intégrée.

use std::path::Path;
use std::process::Command;

use crate::commands::{execute, Ctx, ExecError, ExecOutcome, Limits};
use crate::parse::parse_input;
use crate::resolve::Resolver;

/// Lance le vrai `git` dans `dir` (préparation des dépôts de test).
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let empty = dir.join(".no-global-gitconfig");
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .env("GIT_AUTHOR_DATE", "2026-01-02T03:04:05+00:00")
        .env("GIT_COMMITTER_DATE", "2026-01-02T03:04:05+00:00")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .expect("git binary available for tests");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Dépôt avec un commit (`a.txt`).
pub(crate) fn repo_with_commit() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    std::fs::write(dir.path().join("a.txt"), "un\n").unwrap();
    git(dir.path(), &["add", "a.txt"]);
    git(dir.path(), &["commit", "-q", "-m", "premier"]);
    dir
}

pub(crate) fn run_in(root: &Path, line: &str) -> Result<ExecOutcome, ExecError> {
    let ctx = Ctx {
        resolver: Resolver::new(root).unwrap(),
        sensibles: crate::config::Config::parse(crate::config::DEFAULT_CONFIG)
            .unwrap()
            .sensibles,
        protected: Default::default(),
        limits: Limits::default(),
        trusted: None,
    };
    execute(&parse_input(line).unwrap(), &ctx)
}

fn denied(res: Result<ExecOutcome, ExecError>) -> String {
    match res {
        Err(ExecError::Denied(msg)) => msg,
        other => panic!("expected denied, got {other:?}"),
    }
}

fn failed(res: Result<ExecOutcome, ExecError>) -> String {
    match res {
        Err(ExecError::Fail(msg)) => msg,
        other => panic!("expected fail, got {other:?}"),
    }
}

#[test]
fn rev_parse_matches_git() {
    let dir = repo_with_commit();
    let head = git(dir.path(), &["rev-parse", "HEAD"]);
    assert_eq!(
        run_in(dir.path(), "git rev-parse HEAD").unwrap().stdout,
        head
    );
    let short = git(dir.path(), &["rev-parse", "--short", "HEAD"]);
    assert_eq!(
        run_in(dir.path(), "git rev-parse --short HEAD")
            .unwrap()
            .stdout,
        short
    );
    let out = run_in(dir.path(), "git rev-parse --short=12 HEAD").unwrap();
    assert_eq!(out.stdout, format!("{}\n", &head[..12]));
    let out = run_in(dir.path(), "git --no-pager rev-parse --abbrev-ref HEAD").unwrap();
    assert_eq!(out.stdout, "main\n");
    let out = run_in(dir.path(), "git rev-parse --show-toplevel").unwrap();
    assert_eq!(out.stdout, "/\n");
    let out = run_in(dir.path(), "git rev-parse HEAD | wc -l").unwrap();
    assert_eq!(out.stdout.trim(), "1");
}

#[test]
fn detached_head_abbrev_ref_is_head() {
    let dir = repo_with_commit();
    git(dir.path(), &["checkout", "-q", "--detach"]);
    let out = run_in(dir.path(), "git rev-parse --abbrev-ref HEAD").unwrap();
    assert_eq!(out.stdout, "HEAD\n");
}

#[test]
fn reflog_and_odd_revisions_are_refused() {
    let dir = repo_with_commit();
    for line in [
        "git rev-parse 'HEAD@{1}'",
        "git rev-parse :/premier",
        "git rev-parse HEAD:a.txt",
    ] {
        let msg = failed(run_in(dir.path(), line));
        assert!(msg.contains("not accepted"), "{line}: {msg}");
    }
    let msg = failed(run_in(dir.path(), "git rev-parse nope"));
    assert!(msg.contains("unknown revision"), "{msg}");
}

#[test]
fn subcommands_outside_the_list_are_refused() {
    let dir = repo_with_commit();
    for sub in ["config", "remote", "reflog", "stash"] {
        let msg = denied(run_in(dir.path(), &format!("git {sub}")));
        assert!(
            msg.contains("refused") && msg.contains("accepted: git"),
            "{msg}"
        );
    }
    for line in [
        "git commit -m x",
        "git push",
        "git fetch",
        "git gc",
        "git checkout main",
    ] {
        let msg = denied(run_in(dir.path(), line));
        assert!(
            msg.contains("not available") && msg.contains("rev-parse"),
            "{msg}"
        );
    }
    for line in [
        "git -C .. rev-parse HEAD",
        "git -c core.pager=x rev-parse HEAD",
        "git --git-dir=/x rev-parse HEAD",
        "git --work-tree=.. rev-parse HEAD",
    ] {
        let msg = denied(run_in(dir.path(), line));
        assert!(msg.contains("global option"), "{line}: {msg}");
    }
    failed(run_in(dir.path(), "git"));
    failed(run_in(dir.path(), "git rev-parse --git-dir"));
}

#[test]
fn not_a_repository_fails() {
    let dir = tempfile::tempdir().unwrap();
    let msg = failed(run_in(dir.path(), "git rev-parse HEAD"));
    assert!(msg.contains("not a git repository"), "{msg}");
}

#[test]
fn dotgit_file_pointing_outside_is_refused() {
    let other = repo_with_commit();
    let dir = tempfile::tempdir().unwrap();
    let target = other.path().join(".git");
    std::fs::write(
        dir.path().join(".git"),
        format!("gitdir: {}\n", target.display()),
    )
    .unwrap();
    let msg = denied(run_in(dir.path(), "git rev-parse HEAD"));
    assert!(msg.contains("outside the root"), "{msg}");
    assert!(!msg.contains(&other.path().display().to_string()), "{msg}");
}

#[test]
fn dotgit_file_pointing_inside_the_root_is_read() {
    let dir = repo_with_commit();
    std::fs::rename(dir.path().join(".git"), dir.path().join("vrai-git")).unwrap();
    std::fs::write(dir.path().join(".git"), "gitdir: vrai-git\n").unwrap();
    let out = run_in(dir.path(), "git rev-parse --abbrev-ref HEAD").unwrap();
    assert_eq!(out.stdout, "main\n");
}

#[test]
fn linked_worktree_is_read() {
    let main = repo_with_commit();
    let parent = tempfile::tempdir().unwrap();
    let wt = parent.path().join("wt");
    git(
        main.path(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "travail",
            wt.to_str().unwrap(),
        ],
    );
    let out = run_in(&wt, "git rev-parse --abbrev-ref HEAD").unwrap();
    assert_eq!(out.stdout, "travail\n");
    let head = git(main.path(), &["rev-parse", "HEAD"]);
    assert_eq!(run_in(&wt, "git rev-parse main").unwrap().stdout, head);
}

#[test]
fn linked_worktree_with_mismatched_back_link_is_refused() {
    let main = repo_with_commit();
    let parent = tempfile::tempdir().unwrap();
    let (wt1, wt2) = (parent.path().join("wt1"), parent.path().join("wt2"));
    git(
        main.path(),
        &["worktree", "add", "-q", "-b", "b1", wt1.to_str().unwrap()],
    );
    git(
        main.path(),
        &["worktree", "add", "-q", "-b", "b2", wt2.to_str().unwrap()],
    );
    // wt2 désigne le dossier de wt1 : le lien retour désigne wt1, pas wt2.
    let wt1_link = std::fs::read_to_string(wt1.join(".git")).unwrap();
    std::fs::write(wt2.join(".git"), wt1_link).unwrap();
    let msg = denied(run_in(&wt2, "git rev-parse HEAD"));
    assert!(msg.contains("not a verified linked worktree"), "{msg}");
    // Un dossier qui n'est pas sous `<commun>/worktrees/` : refusé.
    let fake = parent.path().join("faux").join("wt3");
    std::fs::create_dir_all(&fake).unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(".git"),
        format!("gitdir: {}\n", fake.display()),
    )
    .unwrap();
    std::fs::write(fake.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        fake.join("gitdir"),
        format!("{}\n", dir.path().join(".git").display()),
    )
    .unwrap();
    denied(run_in(dir.path(), "git rev-parse HEAD"));
}

#[test]
fn common_dir_or_alternates_outside_the_root_are_refused() {
    let other = repo_with_commit();
    let dir = repo_with_commit();
    let commondir = dir.path().join(".git").join("commondir");
    std::fs::write(
        &commondir,
        format!("{}\n", other.path().join(".git").display()),
    )
    .unwrap();
    let msg = denied(run_in(dir.path(), "git rev-parse HEAD"));
    assert!(msg.contains("common directory"), "{msg}");
    std::fs::remove_file(&commondir).unwrap();

    let alternates = dir.path().join(".git/objects/info/alternates");
    std::fs::create_dir_all(alternates.parent().unwrap()).unwrap();
    std::fs::write(
        &alternates,
        format!("{}\n", other.path().join(".git/objects").display()),
    )
    .unwrap();
    let msg = denied(run_in(dir.path(), "git rev-parse HEAD"));
    assert!(msg.contains("alternates"), "{msg}");

    // Un alternate sous la racine est accepté.
    let inner = dir.path().join("annexe");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(&alternates, format!("{}\n", inner.display())).unwrap();
    run_in(dir.path(), "git rev-parse HEAD").unwrap();
}

#[test]
fn config_includes_and_host_environment_are_ignored() {
    let dir = repo_with_commit();
    let head = git(dir.path(), &["rev-parse", "HEAD"]);
    let outside = tempfile::tempdir().unwrap();
    let trap = outside.path().join("piege.conf");
    std::fs::write(&trap, "[core\n not a valid config").unwrap();
    git(
        dir.path(),
        &["config", "--local", "include.path", trap.to_str().unwrap()],
    );
    // `include` non suivi : le fichier invalide n'est pas lu.
    assert_eq!(
        run_in(dir.path(), "git rev-parse HEAD").unwrap().stdout,
        head
    );
}

#[cfg(unix)]
#[test]
fn dotgit_symlink_is_refused() {
    let other = repo_with_commit();
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(other.path().join(".git"), dir.path().join(".git")).unwrap();
    let msg = denied(run_in(dir.path(), "git rev-parse HEAD"));
    assert!(msg.contains("symbolic link"), "{msg}");
}
