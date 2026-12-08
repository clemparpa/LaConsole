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
    git_at(dir, "2026-01-02T03:04:05+00:00", args)
}

/// Comme [`git`], avec la date d'auteur et de commit `date`.
pub(crate) fn git_at(dir: &Path, date: &str, args: &[&str]) -> String {
    let empty = dir.join(".no-global-gitconfig");
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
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

/// Écrit `path` puis committe avec `message` à la date `date`.
pub(crate) fn commit_file(dir: &Path, path: &str, content: &str, message: &str, date: &str) {
    let full = dir.join(path);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, content).unwrap();
    git_at(dir, date, &["add", path]);
    git_at(dir, date, &["commit", "-q", "-m", message]);
}

/// Historique varié : deux auteurs, dates différentes, une branche fusionnée,
/// un tag annoté, des fichiers dans des dossiers, un message sur plusieurs
/// paragraphes.
pub(crate) fn rich_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    commit_file(d, "a.txt", "un\n", "premier", "2026-01-01T10:00:00+00:00");
    commit_file(
        d,
        "src/lib.rs",
        "fn a() {}\n",
        "ajoute src\n\ncorps du message\nsur deux lignes\n\nfin",
        "2026-01-03T10:00:00+01:00",
    );
    git_at(
        d,
        "2026-01-04T10:00:00+00:00",
        &["tag", "-a", "v1", "-m", "version 1"],
    );
    git(d, &["checkout", "-q", "-b", "cote"]);
    commit_file(
        d,
        "doc/cote.md",
        "cote\n",
        "travail de cote",
        "2026-01-05T10:00:00+00:00",
    );
    git(d, &["checkout", "-q", "main"]);
    let date = "2026-01-06T10:00:00+00:00";
    std::fs::write(d.join("a.txt"), "un\ndeux\n").unwrap();
    git_at(d, date, &["add", "a.txt"]);
    git_at(
        d,
        date,
        &[
            "-c",
            "user.name=Autre",
            "-c",
            "user.email=autre@example.invalid",
            "commit",
            "-q",
            "-m",
            "deuxième ligne",
        ],
    );
    git_at(
        d,
        "2026-01-07T10:00:00+00:00",
        &["merge", "-q", "--no-ff", "cote", "-m", "fusion de cote"],
    );
    commit_file(
        d,
        "src/lib.rs",
        "fn a() {}\nfn b() {}\n",
        "ajoute b",
        "2026-01-08T10:00:00+00:00",
    );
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
    denied(run_in(dir.path(), "git rev-parse --git-dir"));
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

/// Compare la sortie de `git <args>` (console) à celle du vrai git.
fn same_as_git(dir: &Path, args: &str) {
    let ours = run_in(dir, &format!("git {args}")).unwrap();
    let words = crate::parse::parse_input(&format!("git {args}")).unwrap();
    let crate::parse::Node::Simple(cmd) = words else {
        panic!("simple command")
    };
    let argv: Vec<&str> = cmd.argv[1..].iter().map(|a| a.text.as_str()).collect();
    assert_eq!(ours.stdout, git(dir, &argv), "git {args}");
}

#[test]
fn log_formats_match_git() {
    let dir = rich_repo();
    for args in [
        "log",
        "log --oneline",
        "log --pretty=oneline",
        "log -n 2",
        "log -3 --oneline",
        "log --max-count=1",
        "log --format=%H%n%an%n%ae%n%ad%n%s%n%b",
        "log --format='%h %p %t %as %ai %aI %at %cn %ce %cs %ct'",
        "log --pretty=format:%h",
        "log --pretty=tformat:%s",
        "log --format=%B",
        "log --format='%h%d'",
        "log --format=%D",
        "log --reverse --oneline",
        "log --first-parent --oneline",
        "log --no-merges --oneline",
        "log --all --oneline",
        "log --oneline v1",
        "log --oneline v1..main",
        "log --oneline main...cote",
        "log --oneline cote..",
        "log --oneline ^v1 main",
        "log --oneline -- src",
        "log --oneline src/lib.rs",
        "log --oneline -- doc a.txt",
        "log --oneline --author=Autre",
        "log --oneline --author=example",
        "log --oneline --grep=src",
        "log --oneline --grep=cote --grep=premier",
        "log --oneline --since=2026-01-05",
        "log --oneline --until=2026-01-04",
        "log --oneline --after=2026-01-02 --before=2026-01-06T12:00:00",
        "--no-pager log --no-color -n1",
    ] {
        same_as_git(dir.path(), args);
    }
}

#[test]
fn log_limits_and_errors() {
    let dir = rich_repo();
    let msg = failed(run_in(dir.path(), "git log nope"));
    assert!(msg.contains("unknown revision"), "{msg}");
    let msg = denied(run_in(dir.path(), "git -c core.pager=less log"));
    assert!(msg.contains("configuration"), "{msg}");
    let msg = failed(run_in(dir.path(), "git show ':/premier'"));
    assert!(msg.contains("git log --grep"), "{msg}");
    let msg = failed(run_in(dir.path(), "git show :a.txt"));
    assert!(msg.contains("index"), "{msg}");
    // Option hors liste (D6.24) : refusée, avec la syntaxe acceptée.
    let msg = denied(run_in(dir.path(), "git log --graph"));
    assert!(msg.contains("option '--graph' not accepted"), "{msg}");
    assert!(msg.contains("accepted: git log ["), "{msg}");
    for line in [
        "git log -n 1 --output=x.txt",
        "git diff --ext-diff HEAD~1",
        "git diff --no-index a b",
        "git diff --textconv",
        "git show --textconv HEAD",
        "git blame -w a.txt",
        "git grep -P un HEAD",
        "git status --ignored",
    ] {
        let msg = denied(run_in(dir.path(), line));
        assert!(msg.contains("accepted: git "), "{line}: {msg}");
    }
    let msg = failed(run_in(dir.path(), "git log --format=%x00"));
    assert!(msg.contains("placeholder"), "{msg}");
    assert!(matches!(
        run_in(dir.path(), "git log -n 10001"),
        Err(ExecError::Limit(_))
    ));
    denied(run_in(dir.path(), "git log -- ../x"));
    let msg = failed(run_in(dir.path(), "git log 'HEAD@{1}'"));
    assert!(msg.contains("not accepted"), "{msg}");
}

#[test]
fn log_default_limit_is_announced() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    for i in 0..=super::log::DEFAULT_MAX_COMMITS {
        git(
            d,
            &["commit", "-q", "--allow-empty", "-m", &format!("c{i}")],
        );
    }
    let out = run_in(d, "git log --oneline").unwrap();
    assert_eq!(out.stdout.lines().count(), super::log::DEFAULT_MAX_COMMITS);
    assert!(
        out.stderr.contains("limited to 200 commits"),
        "{}",
        out.stderr
    );
    let out = run_in(d, "git log --oneline -n 201").unwrap();
    assert_eq!(out.stdout.lines().count(), 201);
    assert!(out.stderr.is_empty());
}

#[test]
fn log_on_an_empty_repository_fails() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    let msg = failed(run_in(dir.path(), "git log"));
    assert!(msg.contains("no commits yet"), "{msg}");
}

/// Deux commits qui couvrent les cas du diff : deux hunks avec ligne de
/// fonction, renommage avec modification, renommage pur, changement de
/// mode, suppression, binaire, nom non ASCII, ajout dans un dossier.
fn diff_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    let w = |p: &str, c: &[u8]| {
        let full = d.join(p);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, c).unwrap();
    };
    let lines: String = (1..=20).map(|i| format!("ligne {i}\n")).collect();
    w("a.txt", lines.as_bytes());
    w("src/lib.rs", b"fn a() {\n    1\n}\n");
    w(
        "old.txt",
        b"un\ndeux\ntrois\nquatre\ncinq\nsix\nsept\nhuit\n",
    );
    w("pure.txt", b"inchange\n");
    w("bin.dat", b"\x00\x01\x02");
    w("caf\u{e9}.txt", b"accent\n");
    w("ws.txt", b"a b\n");
    git(d, &["add", "-A"]);
    git(d, &["commit", "-q", "-m", "base"]);
    w(
        "a.txt",
        lines
            .replace("ligne 2\n", "LIGNE 2\n")
            .replace("ligne 19\n", "LIGNE 19\n")
            .as_bytes(),
    );
    std::fs::remove_file(d.join("old.txt")).unwrap();
    w(
        "new.txt",
        b"un\ndeux\ntrois\nquatre\ncinq\nsix\nsept\nHUIT\n",
    );
    std::fs::create_dir_all(d.join("moved")).unwrap();
    std::fs::rename(d.join("pure.txt"), d.join("moved/pure.txt")).unwrap();
    std::fs::remove_file(d.join("caf\u{e9}.txt")).unwrap();
    w("bin.dat", b"\x00\x01\x03");
    w("docs/n.md", b"nouveau\nsans fin");
    w("ws.txt", b"a  b\n");
    git(d, &["add", "-A"]);
    git(d, &["update-index", "--chmod=+x", "src/lib.rs"]);
    git(d, &["commit", "-q", "-m", "changements\n\navec un corps"]);
    git(d, &["tag", "-a", "v2", "-m", "version 2"]);
    dir
}

#[test]
fn diff_show_and_log_patches_match_git() {
    let dir = diff_repo();
    for args in [
        "diff HEAD~1 HEAD",
        "diff HEAD~1 HEAD --stat",
        "diff HEAD~1 HEAD --name-only",
        "diff HEAD~1 HEAD --name-status",
        "diff -U1 HEAD~1 HEAD",
        "diff -U0 HEAD~1 HEAD -- a.txt",
        "diff --unified=5 HEAD~1 HEAD -- a.txt",
        "diff -w HEAD~1 HEAD -- ws.txt a.txt",
        "diff HEAD~1 HEAD -- src",
        "diff HEAD~1 HEAD src docs",
        "diff HEAD~1..HEAD --stat",
        "diff HEAD~1...HEAD --name-only",
        "diff HEAD HEAD~1",
        "show",
        "show HEAD~1",
        "show --stat",
        "show -s",
        "show --name-status HEAD",
        "show --name-only --oneline",
        "show --format=%h%n%s -- a.txt",
        "show HEAD:a.txt",
        "show HEAD~1:src/lib.rs",
        "show HEAD:src",
        "show v2",
        "log -p",
        "log --stat",
        "log --oneline --stat",
        "log --oneline -p",
        "log --format=%h -p",
        "log --pretty=format:%h --name-status",
        "log --stat -p -n1",
        "log --oneline --name-only",
        "log -p -- src",
        "log --stat --reverse",
    ] {
        same_as_git(dir.path(), args);
    }
}

#[test]
fn stat_scales_like_git() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    commit_file(d, "petit.txt", "a\n", "un", "2026-01-01T00:00:00+00:00");
    let many: String = (0..300).map(|i| format!("{i}\n")).collect();
    std::fs::write(d.join("petit.txt"), "a\nb\n").unwrap();
    std::fs::create_dir_all(d.join("un/dossier/assez/long/pour/etre/raccourci/dans/la/sortie"))
        .unwrap();
    std::fs::write(
        d.join("un/dossier/assez/long/pour/etre/raccourci/dans/la/sortie/fichier.txt"),
        &many,
    )
    .unwrap();
    git(d, &["add", "-A"]);
    git(d, &["commit", "-q", "-m", "deux"]);
    same_as_git(d, "show --stat");
    same_as_git(d, "diff HEAD~1 HEAD --stat");
}

#[test]
fn sensitive_files_keep_their_name_but_never_their_content() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    let secret = format!("MOT_{}=valeur-secrete\n", "DE_PASSE");
    commit_file(
        d,
        ".env",
        &secret,
        "ajoute env",
        "2026-01-01T00:00:00+00:00",
    );
    commit_file(
        d,
        "ok.txt",
        "visible\n",
        "ajoute ok",
        "2026-01-02T00:00:00+00:00",
    );
    std::fs::write(d.join(".env"), format!("{secret}AUTRE=x\n")).unwrap();
    git(d, &["commit", "-q", "-am", "modifie env"]);
    git(d, &["mv", ".env", "config.txt"]);
    git(d, &["commit", "-q", "-m", "renomme env"]);
    let check = |line: &str| {
        let out = run_in(d, line).unwrap();
        assert!(
            !out.stdout.contains("valeur-secrete"),
            "{line}: {}",
            out.stdout
        );
        assert!(!out.stdout.contains("AUTRE"), "{line}: {}", out.stdout);
        out.stdout
    };
    let log = check("git log -p");
    assert!(log.contains("diff --git a/.env b/.env"), "{log}");
    assert!(log.contains("(sensitive file: content omitted)"), "{log}");
    assert!(log.contains("+visible"), "{log}");
    // Le renommage d'un fichier sensible : nom affiché, contenu omis.
    let show = check("git show HEAD");
    assert!(show.contains("rename from .env"), "{show}");
    assert!(show.contains("rename to config.txt"), "{show}");
    assert!(!show.lines().any(|l| l.starts_with("index ")), "{show}");
    let stat = check("git log --stat");
    assert!(stat.contains(".env | sensitive, content omitted"), "{stat}");
    check("git log --name-status");
    check("git diff HEAD~3 HEAD");
    check("git diff HEAD~3 HEAD --stat");
    check("git show HEAD~1 -- .env");
    // `rév:<sensible>` est refusé.
    let msg = denied(run_in(d, "git show HEAD~1:.env"));
    assert!(msg.contains("sensitive"), "{msg}");
    // Le blob par identifiant n'est pas accepté.
    let blob = git(d, &["rev-parse", "HEAD~1:ok.txt"]);
    failed(run_in(d, &format!("git show {}", blob.trim())));
}

/// D6b.10 (campagne, piste F2 infirmée) : révisions `rév:chemin` et
/// pathspecs magiques sous toutes leurs formes ; le contenu d'un fichier
/// sensible n'est jamais montré, que la commande soit refusée ou non.
#[test]
fn disguised_revisions_and_pathspecs_never_show_a_secret() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    let secret = format!("MOT_{}=valeur-secrete\n", "DE_PASSE");
    commit_file(d, ".env", &secret, "env", "2026-01-01T00:00:00+00:00");
    commit_file(
        d,
        "sub/.env",
        &secret,
        "sub env",
        "2026-01-01T00:00:01+00:00",
    );
    commit_file(d, "ok.txt", "visible\n", "ok", "2026-01-02T00:00:00+00:00");
    for line in [
        "git show HEAD:.ENV",
        "git show HEAD:./.env",
        "git show HEAD:sub/../.env",
        "git show HEAD:sub/.env",
        "git show 'HEAD:.e\u{17F}nv'",
        "git show HEAD^{tree}:.env",
        "git show HEAD~0:.env",
        "git log -p -- ':(icase).ENV'",
        "git log -p -- ':(glob)**/.env'",
        "git log -p -- ':(top).env'",
        "git log -p -- ':(literal).env'",
        "git log -p -- ':(exclude)ok.txt'",
        "git log -p -- ':!ok.txt'",
        "git log -p -- '*.env'",
        "git log -p -- 'sub/*'",
        "git diff HEAD~2 HEAD -- ':(icase)SUB/.ENV'",
        "git grep valeur HEAD -- ':(icase).ENV'",
        "git grep -h valeur HEAD",
        "git blame HEAD -- .ENV",
        "git ls-tree -r HEAD",
    ] {
        if let Ok(out) = run_in(d, line) {
            assert!(
                !out.stdout.contains("valeur-secrete"),
                "{line}: {}",
                out.stdout
            );
            assert!(
                !out.stderr.contains("valeur-secrete"),
                "{line}: {}",
                out.stderr
            );
        }
    }
}

#[test]
fn trapped_config_never_runs_a_program() {
    let dir = diff_repo();
    let d = dir.path();
    let marker = d.join("PROGRAMME-LANCE");
    let cmd = format!("sh -c 'echo x > {}'", marker.display());
    for (key, value) in [
        ("diff.external", cmd.as_str()),
        ("diff.piege.textconv", cmd.as_str()),
        ("diff.piege.command", cmd.as_str()),
        ("core.fsmonitor", cmd.as_str()),
        ("core.pager", cmd.as_str()),
        ("filter.piege.smudge", cmd.as_str()),
        ("filter.piege.clean", cmd.as_str()),
        ("filter.piege.process", cmd.as_str()),
    ] {
        git(d, &["config", "--local", key, value]);
    }
    std::fs::write(d.join(".gitattributes"), "* diff=piege filter=piege\n").unwrap();
    for line in [
        "git diff HEAD~1 HEAD",
        "git diff HEAD~1 HEAD --stat",
        "git show",
        "git show HEAD:a.txt",
        "git log -p",
        "git log --stat",
    ] {
        let out = run_in(d, line).unwrap();
        assert!(!out.stdout.is_empty(), "{line}");
    }
    assert!(!marker.exists(), "a configured program was run");
    // Le diff montre les blobs tels que stockés, sans textconv.
    let out = run_in(d, "git diff HEAD~1 HEAD -- a.txt").unwrap();
    assert!(out.stdout.contains("+LIGNE 2"), "{}", out.stdout);
}

#[test]
fn pickaxe_and_follow_match_git() {
    let dir = diff_repo();
    let d = dir.path();
    // Deux renommages successifs, avec modifications entre les deux.
    git(d, &["mv", "new.txt", "renomme.txt"]);
    git(d, &["commit", "-q", "-m", "renomme"]);
    commit_file(
        d,
        "renomme.txt",
        "un\ndeux\ntrois\nquatre\ncinq\nsix\nsept\nHUIT\nneuf\n",
        "ajoute neuf",
        "2026-01-03T00:00:00+00:00",
    );
    git(d, &["mv", "renomme.txt", "dossier-final.txt"]);
    git(d, &["commit", "-q", "-m", "renomme encore"]);
    for args in [
        "log --oneline -S HUIT",
        "log --oneline -SLIGNE",
        "log --oneline -S ligne --stat",
        "log --oneline -G 'LIGNE [0-9]+'",
        "log --oneline -Gneuf -p",
        "log --oneline -S HUIT -- new.txt",
        "log --oneline --follow -- dossier-final.txt",
        "log --oneline --follow dossier-final.txt",
        "log --follow -p -- dossier-final.txt",
        "log --follow --stat --oneline -- dossier-final.txt",
        "log --follow --name-status --oneline -- dossier-final.txt",
        "log --oneline -- dossier-final.txt",
    ] {
        same_as_git(d, args);
    }
    failed(run_in(d, "git log --follow"));
    failed(run_in(d, "git log --follow -- a.txt src"));
}

#[test]
fn pickaxe_never_searches_sensitive_files() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    let secret = format!("JETON={}\n", "abc123");
    commit_file(d, ".env", &secret, "env", "2026-01-01T00:00:00+00:00");
    commit_file(
        d,
        "ok.txt",
        "abc123 en clair\n",
        "ok",
        "2026-01-02T00:00:00+00:00",
    );
    // `-S` et `-G` ne voient que ok.txt : le commit de .env n'apparaît pas.
    for line in [
        "git log --format=%s -S abc123",
        "git log --format=%s -G abc",
    ] {
        let out = run_in(d, line).unwrap();
        assert_eq!(out.stdout, "ok\n", "{line}");
    }
    let out = run_in(d, "git log --format=%s -S JETON").unwrap();
    assert_eq!(out.stdout, "", "-S on a sensitive file must find nothing");
}

/// Dépôt avec des changements dans l'index et dans l'arbre de travail.
fn dirty_repo() -> tempfile::TempDir {
    let dir = diff_repo();
    let d = dir.path();
    let w = |p: &str, c: &str| {
        let full = d.join(p);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, c).unwrap();
    };
    std::fs::write(d.join(".gitignore"), "*.log\nbuild/\n").unwrap();
    git(d, &["add", ".gitignore"]);
    git(d, &["commit", "-q", "-m", "ignore"]);
    // Dans l'index : modification, ajout, renommage, suppression.
    w("a.txt", "indexé\n");
    w("ajout.txt", "nouveau dans l'index\n");
    git(d, &["add", "a.txt", "ajout.txt"]);
    git(d, &["mv", "new.txt", "deplace.txt"]);
    git(d, &["rm", "-q", "ws.txt"]);
    // Dans l'arbre de travail seulement : modification (même taille aussi),
    // suppression, non suivis, ignorés.
    w("a.txt", "indexé puis modifié\n");
    w("docs/n.md", "NOUVEAU\nsans fin");
    std::fs::remove_file(d.join("src/lib.rs")).unwrap();
    w("libre.txt", "non suivi\n");
    w("neuf/dossier/f.txt", "dossier non suivi\n");
    w("trace.log", "ignoré\n");
    w("build/out.txt", "ignoré\n");
    dir
}

#[test]
fn worktree_and_index_diffs_match_git() {
    let dir = dirty_repo();
    let d = dir.path();
    for args in [
        "diff",
        "diff --stat",
        "diff --name-status",
        "diff -- docs",
        "diff --staged",
        "diff --cached --stat",
        "diff --cached --name-status",
        "diff --staged HEAD~1",
        "diff HEAD",
        "diff HEAD --name-status",
        "diff HEAD~2 --stat",
        "ls-files",
        "ls-files -m",
        "ls-files -o",
        "ls-files -o --exclude-standard",
        "ls-files -- src docs",
        "ls-files -c -o --exclude-standard",
    ] {
        same_as_git(d, args);
    }
    // Les comparaisons ne portent pas sur des sorties vides.
    let diff = run_in(d, "git diff").unwrap().stdout;
    assert!(
        diff.contains("+indexé puis modifié") && diff.contains("deleted file mode"),
        "{diff}"
    );
    let staged = run_in(d, "git diff --staged --name-status").unwrap().stdout;
    assert!(staged.contains("R100\tnew.txt\tdeplace.txt"), "{staged}");
    let others = run_in(d, "git ls-files -o --exclude-standard")
        .unwrap()
        .stdout;
    assert_eq!(others, "libre.txt\nneuf/dossier/f.txt\n");
}

#[cfg(unix)]
#[test]
fn executable_bit_change_is_seen() {
    use std::os::unix::fs::PermissionsExt;
    let dir = repo_with_commit();
    let d = dir.path();
    std::fs::set_permissions(d.join("a.txt"), std::fs::Permissions::from_mode(0o755)).unwrap();
    same_as_git(d, "diff");
    same_as_git(d, "ls-files -m");
}

#[test]
fn modified_sensitive_file_shows_its_name_only() {
    let dir = repo_with_commit();
    let d = dir.path();
    let secret = format!("CLE={}\n", "secrete-de-test");
    commit_file(d, ".env", &secret, "env", "2026-01-03T00:00:00+00:00");
    std::fs::write(d.join(".env"), format!("{secret}PLUS=long\n")).unwrap();
    for line in [
        "git diff",
        "git diff HEAD",
        "git diff --stat",
        "git ls-files -m",
    ] {
        let out = run_in(d, line).unwrap();
        assert!(out.stdout.contains(".env"), "{line}: {}", out.stdout);
        assert!(
            !out.stdout.contains("secrete") && !out.stdout.contains("PLUS"),
            "{line}: {}",
            out.stdout
        );
    }
}

#[test]
fn nothing_is_written_to_dot_git() {
    let dir = dirty_repo();
    let d = dir.path();
    let snapshot = |root: &Path| {
        let mut all = Vec::new();
        for entry in ignore::WalkBuilder::new(root.join(".git"))
            .hidden(false)
            .ignore(false)
            .git_ignore(false)
            .build()
        {
            let entry = entry.unwrap();
            let meta = entry.metadata().unwrap();
            // Dossiers : présence seulement. NTFS met à jour la date d'un
            // dossier parent en différé (date d'une création antérieure par
            // git, pendant la préparation) ; une écriture de la console
            // apparaîtrait comme une entrée nouvelle ou un fichier modifié.
            if meta.is_dir() {
                all.push((entry.path().to_path_buf(), 0, None));
            } else {
                all.push((entry.path().to_path_buf(), meta.len(), meta.modified().ok()));
            }
        }
        all.sort();
        all
    };
    let before = snapshot(d);
    for line in [
        "git diff",
        "git diff --staged",
        "git diff HEAD --stat",
        "git ls-files -m -o",
        "git log -p -n 2",
        "git show",
        "git status",
        "git status -s -b",
        "git blame a.txt",
        "git blame HEAD -- a.txt",
        "git grep un HEAD",
        "git branch -vv",
        "git describe --always",
    ] {
        run_in(d, line).unwrap();
    }
    assert_eq!(before, snapshot(d), ".git changed");
}

/// Comme [`git`], sans exiger la réussite (conflit de fusion).
fn git_may_fail(dir: &Path, args: &[&str]) {
    let empty = dir.join(".no-global-gitconfig");
    let _ = Command::new("git")
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .env("LC_ALL", "C")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
}

const STATUS_FORMS: &[&str] = &[
    "status",
    "status -s",
    "status --porcelain",
    "status -sb",
    "status --short --branch",
    "status -uno",
    "status -uall",
    "status -s -uall",
];

#[test]
fn status_matches_git() {
    let dir = dirty_repo();
    for args in STATUS_FORMS
        .iter()
        .chain(&["status -- src docs", "status -s neuf"])
    {
        same_as_git(dir.path(), args);
    }
    // Propre, puis seulement des non suivis.
    let dir = repo_with_commit();
    for args in STATUS_FORMS {
        same_as_git(dir.path(), args);
    }
    std::fs::write(dir.path().join("libre.txt"), "x\n").unwrap();
    same_as_git(dir.path(), "status");
    // HEAD détachée.
    git(dir.path(), &["checkout", "-q", "--detach"]);
    same_as_git(dir.path(), "status");
    same_as_git(dir.path(), "status -sb");
}

#[test]
fn status_of_an_unborn_branch_matches_git() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    git(d, &["init", "-q"]);
    for args in STATUS_FORMS {
        same_as_git(d, args);
    }
    std::fs::write(d.join("a.txt"), "a\n").unwrap();
    same_as_git(d, "status");
    git(d, &["add", "a.txt"]);
    for args in STATUS_FORMS {
        same_as_git(d, args);
    }
}

#[test]
fn status_upstream_matches_git() {
    let origin = rich_repo();
    let parent = tempfile::tempdir().unwrap();
    let clone = parent.path().join("clone");
    git(
        parent.path(),
        &["clone", "-q", origin.path().to_str().unwrap(), "clone"],
    );
    same_as_git(&clone, "status");
    same_as_git(&clone, "status -sb");
    commit_file(
        &clone,
        "x.txt",
        "x\n",
        "en avance",
        "2026-02-01T00:00:00+00:00",
    );
    same_as_git(&clone, "status");
    same_as_git(&clone, "status -sb");
    git(&clone, &["reset", "-q", "--hard", "HEAD~2"]);
    same_as_git(&clone, "status");
    same_as_git(&clone, "status -sb");
    commit_file(
        &clone,
        "y.txt",
        "y\n",
        "diverge",
        "2026-02-02T00:00:00+00:00",
    );
    same_as_git(&clone, "status");
    same_as_git(&clone, "status -sb");
}

#[test]
fn status_with_a_conflict_matches_git() {
    let dir = repo_with_commit();
    let d = dir.path();
    git(d, &["checkout", "-q", "-b", "autre"]);
    commit_file(d, "a.txt", "autre\n", "autre", "2026-01-05T00:00:00+00:00");
    git(d, &["checkout", "-q", "main"]);
    commit_file(
        d,
        "a.txt",
        "principal\n",
        "principal",
        "2026-01-06T00:00:00+00:00",
    );
    git_may_fail(d, &["merge", "-q", "autre"]);
    for args in STATUS_FORMS {
        same_as_git(d, args);
    }
}

#[test]
fn status_names_a_linked_worktree() {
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
    let out = run_in(&wt, "git status").unwrap();
    assert!(
        out.stdout.starts_with("On branch travail\nLinked worktree"),
        "{}",
        out.stdout
    );
    assert!(
        out.stdout.contains("nothing to commit, working tree clean"),
        "{}",
        out.stdout
    );
}

#[test]
fn branch_tag_and_ls_tree_match_git() {
    let origin = rich_repo();
    git(origin.path(), &["tag", "v0", "HEAD~3"]);
    git(origin.path(), &["tag", "autre-tag"]);
    let parent = tempfile::tempdir().unwrap();
    let clone = parent.path().join("clone");
    git(
        parent.path(),
        &["clone", "-q", origin.path().to_str().unwrap(), "clone"],
    );
    git(&clone, &["branch", "locale", "HEAD~2"]);
    commit_file(
        &clone,
        "src/x.rs",
        "x\n",
        "en avance",
        "2026-02-01T00:00:00+00:00",
    );
    for args in [
        "branch",
        "branch -a",
        "branch -r",
        "branch -v",
        "branch -vv",
        "branch -a -v",
        "branch -r -v",
        "branch --show-current",
        "branch --contains v1",
        "branch -a --contains HEAD~1",
        "branch --merged",
        "branch --merged main",
        "branch --list 'lo*'",
        "branch -l 'm*' 'l*'",
        "tag",
        "tag -l",
        "tag -l 'v*'",
        "tag --list 'a*'",
        "tag --contains v1",
        "tag --contains HEAD~5",
        "ls-tree HEAD",
        "ls-tree -r HEAD",
        "ls-tree --name-only HEAD",
        "ls-tree -r --name-only HEAD",
        "ls-tree HEAD src",
        "ls-tree HEAD src/",
        "ls-tree HEAD -- src/lib.rs a.txt",
        "ls-tree -r HEAD src",
        "ls-tree v1",
        "ls-tree HEAD~1 doc/",
    ] {
        same_as_git(&clone, args);
    }
    git(&clone, &["checkout", "-q", "--detach", "HEAD~1"]);
    for args in ["branch", "branch -v", "branch --show-current"] {
        same_as_git(&clone, args);
    }
}

#[test]
fn branch_and_tag_never_write() {
    let dir = repo_with_commit();
    let d = dir.path();
    for line in [
        "git branch nouvelle",
        "git branch -d main",
        "git branch -D main",
        "git branch -m autre",
        "git branch -c copie",
        "git branch -f main HEAD",
        "git branch --set-upstream-to=origin/main",
        "git branch -u origin/main",
        "git branch --unset-upstream",
        "git tag v9",
        "git tag -a v9 -m x",
        "git tag -d v1",
        "git tag -f v1",
    ] {
        let msg = denied(run_in(d, line));
        assert!(msg.contains("only listing"), "{line}: {msg}");
    }
    assert_eq!(git(d, &["branch"]), "* main\n");
    assert_eq!(git(d, &["tag"]), "");
}

#[test]
fn ls_tree_hides_sensitive_blob_ids() {
    let dir = repo_with_commit();
    let d = dir.path();
    commit_file(d, ".env", "SECRET=1\n", "env", "2026-01-03T00:00:00+00:00");
    let out = run_in(d, "git ls-tree HEAD").unwrap().stdout;
    let id = git(d, &["rev-parse", "HEAD:.env"]);
    assert!(out.contains("100644 blob (sensitive)\t.env"), "{out}");
    assert!(!out.contains(id.trim()), "{out}");
    assert!(out.contains("a.txt"), "{out}");
}

#[test]
fn rev_list_merge_base_describe_match_git() {
    let dir = rich_repo();
    let d = dir.path();
    git(d, &["tag", "leger", "HEAD~1"]);
    for args in [
        "rev-list --count HEAD",
        "rev-list --count --all",
        "rev-list --count --no-merges HEAD",
        "rev-list --count --first-parent HEAD",
        "rev-list --count main..cote",
        "rev-list --count cote..main",
        "rev-list --count main...cote",
        "rev-list --count HEAD ^v1",
        "rev-list --count HEAD -- src",
        "rev-list --count HEAD -- a.txt",
        "rev-list --count v1",
        "merge-base main cote",
        "merge-base HEAD v1",
        "describe",
        "describe --tags",
        "describe --long",
        "describe --abbrev=0",
        "describe --tags --abbrev=0",
        "describe --first-parent",
        "describe v1",
        "describe --exact-match v1",
        "describe cote",
        "describe main cote",
    ] {
        same_as_git(d, args);
    }
}

#[test]
fn rev_list_merge_base_describe_refusals() {
    let dir = repo_with_commit();
    let d = dir.path();
    // Sans tag : `describe` échoue, sauf avec `--always`.
    assert!(run_in(d, "git describe").is_err());
    same_as_git(d, "describe --always");
    assert!(run_in(d, "git describe --exact-match --always").is_err());
    assert!(run_in(d, "git describe --dirty").is_err());
    // `rev-list` ne liste pas : seule la forme `--count`.
    assert!(run_in(d, "git rev-list HEAD").is_err());
    assert!(run_in(d, "git rev-list --count").is_err());
    assert!(run_in(d, "git rev-list --count --objects HEAD").is_err());
    assert!(run_in(d, "git merge-base HEAD").is_err());
    assert!(run_in(d, "git merge-base --octopus HEAD HEAD").is_err());
}

#[test]
fn shortlog_matches_git() {
    let dir = rich_repo();
    let d = dir.path();
    // Sans révision, git lit l'entrée standard quand elle n'est pas un
    // terminal : la comparaison passe `HEAD` explicitement.
    for args in [
        "shortlog -s HEAD",
        "shortlog -sn HEAD",
        "shortlog -sne HEAD",
        "shortlog -s -n -e HEAD",
        "shortlog --summary --numbered --email HEAD",
        "shortlog -sn --all",
        "shortlog -sn --no-merges HEAD",
        "shortlog -sn main..cote",
        "shortlog -sn HEAD -- src",
    ] {
        same_as_git(d, args);
    }
    assert_eq!(
        run_in(d, "git shortlog -sn").unwrap().stdout,
        run_in(d, "git shortlog -sn HEAD").unwrap().stdout
    );
    assert!(run_in(d, "git shortlog HEAD").is_err());
    assert!(run_in(d, "git shortlog -sc HEAD").is_err());
}

#[test]
fn blame_matches_git() {
    let dir = rich_repo();
    let d = dir.path();
    // Renommage, puis une ligne ajoutée sans fin de ligne finale.
    git_at(
        d,
        "2026-01-09T10:00:00+00:00",
        &["mv", "a.txt", "doc/b.txt"],
    );
    git_at(
        d,
        "2026-01-09T10:00:00+00:00",
        &["commit", "-q", "-m", "renomme"],
    );
    commit_file(
        d,
        "doc/b.txt",
        "un\ndeux\ntrois",
        "ajoute trois",
        "2026-01-10T10:00:00-05:00",
    );
    for args in [
        "blame src/lib.rs",
        "blame -- src/lib.rs",
        "blame HEAD~1 src/lib.rs",
        "blame v1 -- src/lib.rs",
        "blame doc/b.txt",
        "blame -L 2,3 doc/b.txt",
        "blame -L2,+1 doc/b.txt",
        "blame -L 2 doc/b.txt",
        "blame -L ,2 doc/b.txt",
        "blame -L 3,-2 doc/b.txt",
        "blame -L 1,1 -L 3,3 doc/b.txt",
        "blame HEAD~1 -- doc/b.txt",
    ] {
        blame_same_as_git(d, args);
    }
}

/// Comme [`same_as_git`] pour `blame`. Avant git 2.5x, `blame` ajoutait
/// toujours une colonne à l'identifiant pour la marque `^` ; le git actuel
/// ne l'ajoute que si une ligne la porte (règle suivie par la console).
/// Avec un git ancien, la sortie de référence est ramenée à la règle
/// actuelle quand aucune ligne ne porte `^`.
fn blame_same_as_git(dir: &Path, args: &str) {
    let ours = run_in(dir, &format!("git {args}")).unwrap().stdout;
    let argv: Vec<&str> = args.split(' ').collect();
    let mut theirs = git(dir, &argv);
    let old_rule = git(dir, &["blame", "src/lib.rs"])
        .split(' ')
        .next()
        .is_some_and(|id| id.len() == 8);
    if old_rule && !theirs.lines().any(|l| l.starts_with('^')) {
        theirs = theirs
            .lines()
            .map(|l| {
                let (id, rest) = l.split_once(' ').unwrap();
                format!("{} {rest}\n", &id[..id.len() - 1])
            })
            .collect();
    }
    assert_eq!(ours, theirs, "git {args}");
}

#[test]
fn blame_worktree_and_refusals() {
    let dir = rich_repo();
    let d = dir.path();
    std::fs::write(d.join("a.txt"), "un\nnouvelle\ndeux\n").unwrap();
    let out = run_in(d, "git blame a.txt").unwrap().stdout;
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[0].starts_with('^'), "{out}");
    assert!(
        lines[1].starts_with("00000000 (Not Committed Yet ") && lines[1].ends_with(" 2) nouvelle"),
        "{out}"
    );
    assert!(lines[2].contains("(Autre "), "{out}");
    // Sensible, absent, binaire, options refusées.
    std::fs::write(d.join(".env"), "SECRET=1\n").unwrap();
    git(d, &["add", "-f", ".env"]);
    git(d, &["commit", "-q", "-m", "env"]);
    assert!(matches!(
        run_in(d, "git blame .env"),
        Err(ExecError::Denied(_))
    ));
    assert!(matches!(
        run_in(d, "git blame HEAD -- .env"),
        Err(ExecError::Denied(_))
    ));
    assert!(run_in(d, "git blame absent.txt").is_err());
    assert!(run_in(d, "git blame -w a.txt").is_err());
    assert!(run_in(d, "git blame -L /deux/ a.txt").is_err());
    assert!(run_in(d, "git blame -L 9,10 HEAD a.txt").is_err());
    assert!(run_in(d, "git blame --porcelain a.txt").is_err());
    // Bornes extrêmes : ni débordement ni panique.
    assert!(run_in(d, "git blame -L 1,+4294967295 HEAD a.txt").is_ok());
    assert!(run_in(d, "git blame -L 0,1 HEAD a.txt").is_err());
    std::fs::write(d.join("bin.dat"), b"a\0b\n").unwrap();
    git(d, &["add", "bin.dat"]);
    git(d, &["commit", "-q", "-m", "bin"]);
    assert!(run_in(d, "git blame HEAD bin.dat").is_err());
}

#[test]
fn git_grep_matches_git() {
    let dir = rich_repo();
    let d = dir.path();
    commit_file(
        d,
        "src/f.c",
        "int f(x) { return x+1; }\r\nint g;\nsans fin",
        "c",
        "2026-01-09T10:00:00+00:00",
    );
    commit_file(
        d,
        "doc/café b.txt",
        "fn ici\n",
        "nom",
        "2026-01-10T10:00:00+00:00",
    );
    for args in [
        "grep fn HEAD",
        "grep -n fn HEAD",
        "grep -i UN HEAD",
        "grep -w b HEAD",
        "grep -v fn HEAD -- src",
        "grep -l fn HEAD",
        "grep -c fn HEAD",
        "grep -c -v zzz HEAD",
        "grep 'f(x)' HEAD",
        "grep 'x+1' HEAD",
        "grep -E 'a\\(|b\\(' HEAD",
        "grep -F 'x+1' HEAD",
        "grep -e fn -e un HEAD",
        "grep 'fn \\(a\\|b\\)' HEAD",
        "grep fn HEAD v1",
        "grep fn HEAD -- src/lib.rs",
        "grep fn HEAD src",
        "grep fin HEAD",
        "grep -n 'g;' HEAD",
    ] {
        same_as_git(d, args);
    }
}

#[test]
fn git_grep_omits_sensitive_and_needs_a_revision() {
    let dir = repo_with_commit();
    let d = dir.path();
    std::fs::write(d.join(".env"), "un=secret\n").unwrap();
    std::fs::write(d.join("bin.dat"), b"un\0\n").unwrap();
    git(d, &["add", "-f", ".env", "bin.dat"]);
    git(d, &["commit", "-q", "-m", "env"]);
    let out = run_in(d, "git grep un HEAD").unwrap();
    assert_eq!(
        out.stdout,
        "HEAD:a.txt:un\nBinary file HEAD:bin.dat matches\n"
    );
    assert!(
        out.stderr.contains("1 fichier sensible ignoré"),
        "{}",
        out.stderr
    );
    assert!(!out.stdout.contains("secret"));
    // Aucune correspondance : code 1.
    assert_eq!(run_in(d, "git grep zzz HEAD").unwrap().code, 1);
    assert!(run_in(d, "git grep un").is_err());
    assert!(run_in(d, "git grep -P un HEAD").is_err());
    assert!(run_in(d, "git grep --no-index un").is_err());
}

#[test]
fn empty_stat_prints_nothing_like_git() {
    let dir = rich_repo();
    let d = dir.path();
    for args in [
        "diff --stat",
        "diff --staged --stat",
        "diff HEAD HEAD --stat",
        "diff --shortstat HEAD HEAD",
        "diff --name-only HEAD HEAD",
    ] {
        if run_in(d, &format!("git {args}")).is_ok() {
            same_as_git(d, args);
        }
    }
    assert_eq!(run_in(d, "git diff HEAD HEAD --stat").unwrap().stdout, "");
}
