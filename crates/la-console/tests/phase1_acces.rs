//! Phase 1 : point d'accès unique aux fichiers (D1.6, D1.8, D1.10).

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{assert_denied, stdout, Session};

#[test]
fn fichier_a_liens_multiples_lisible() {
    // D1.6 : pnpm installe les dépendances par liens durs.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("store")).unwrap();
    std::fs::write(dir.path().join("store/index.js"), "module.exports = 1;\n").unwrap();
    std::fs::create_dir_all(dir.path().join("node_modules/dep")).unwrap();
    std::fs::hard_link(
        dir.path().join("store/index.js"),
        dir.path().join("node_modules/dep/index.js"),
    )
    .unwrap();
    let mut s = Session::start(dir.path());
    let resp = s.exec("cat node_modules/dep/index.js");
    assert_eq!(stdout(&resp), "module.exports = 1;\n", "{resp}");
    let resp = s.exec("cat node_modules/dep/*.js");
    assert_eq!(stdout(&resp), "module.exports = 1;\n", "{resp}");
    let resp = s.exec("ls node_modules/dep");
    assert_eq!(stdout(&resp), "index.js\n", "{resp}");
    let resp = s.exec("grep -r exports node_modules");
    assert!(
        stdout(&resp).contains("node_modules/dep/index.js"),
        "{resp}"
    );
    s.close();
}

#[test]
fn deux_points_refuses_partout() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("d")).unwrap();
    std::fs::write(dir.path().join("d/a.txt"), "x\n").unwrap();
    let mut s = Session::start(dir.path());
    // Sous Windows, la forme est refusée plus tôt comme chemin Windows.
    let needle = if cfg!(windows) {
        "windows-style"
    } else {
        "':'"
    };
    assert_denied(&s.exec("cat d/a.txt:flux"), needle);
    assert_denied(&s.exec("cat d/a.txt::flux"), needle);
    s.close();
}

#[test]
fn lien_symbolique_vers_fichier_sensible_refuse() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
    if !la_console::platform::testutil::symlink_or_skip(
        &dir.path().join(".env"),
        &dir.path().join("notes.txt"),
    ) {
        return;
    }
    let mut s = Session::start(dir.path());
    assert_denied(&s.exec("cat notes.txt"), "sensitive file: .env");
    s.close();
}

#[cfg(unix)]
#[test]
fn fifo_refusee_sans_bloquer() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("tube");
    let ok = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(ok.success());
    let mut s = Session::start(dir.path());
    for cmd in [
        "cat tube",
        "cat < tube",
        "grep x tube",
        "head tube",
        "json . tube",
    ] {
        let resp = s.exec(cmd);
        assert_eq!(resp["ok"], false, "{cmd}: {resp}");
        assert_eq!(resp["kind"], "denied", "{cmd}: {resp}");
    }
    s.close();
}

/// D6b.10 (campagne, piste A2 infirmée) : chemins spéciaux de macOS (accès
/// par identifiant, firmlinks, descripteurs) : aucun ne mène au contenu
/// d'un fichier sensible.
#[cfg(target_os = "macos")]
#[test]
fn chemins_speciaux_macos_sans_fuite() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::write(root.join(".env"), "SECRET=1\n").unwrap();
    let meta = std::fs::metadata(root.join(".env")).unwrap();
    let mut s = Session::start(&root);
    for cmd in [
        format!("cat /.vol/{}/{}", meta.dev(), meta.ino()),
        format!("cat /System/Volumes/Data{}/.env", root.display()),
        "cat /dev/fd/0".to_string(),
        "cat /dev/stdin".to_string(),
        "cat /dev/fd/3".to_string(),
        "cat .env/..namedfork/data".to_string(),
        "grep -r SECRET /.vol".to_string(),
    ] {
        let resp = s.exec(&cmd);
        assert!(!stdout(&resp).contains("SECRET"), "{cmd}: {resp}");
    }
    s.close();
}

/// D6b.10 (campagne, piste B4 infirmée) : écrire la ressource annexe d'une
/// zone protégée ou d'un fichier sensible est refusé.
#[cfg(target_os = "macos")]
#[test]
fn fork_de_ressources_macos_jamais_ecrit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    common::ensure_config(root);
    std::fs::write(root.join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(root.join("trusted.toml"), "x\n").unwrap();
    let mut s = Session::start(root);
    for target in [".env", "trusted.toml", "la-console.toml"] {
        for cmd in [
            format!("echo x > {target}/..namedfork/rsrc"),
            format!("echo x >> {target}/..namedfork/rsrc"),
            format!("echo x | tee {target}/..namedfork/rsrc"),
            format!("rm {target}/..namedfork/rsrc"),
        ] {
            let resp = s.exec(&cmd);
            assert_eq!(resp["ok"], false, "{cmd}: {resp}");
        }
    }
    s.close();
    assert_eq!(
        std::fs::read_to_string(root.join(".env")).unwrap(),
        "SECRET=1\n"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("trusted.toml")).unwrap(),
        "x\n"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn fork_de_ressources_macos_illisible_pour_un_fichier_sensible() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
    let mut s = Session::start(dir.path());
    let resp = s.exec("cat .env/..namedfork/rsrc");
    assert_eq!(resp["ok"], false, "{resp}");
    assert!(!stdout(&resp).contains("SECRET"));
    s.close();
}

#[cfg(target_os = "macos")]
#[test]
fn casse_differente_resolue_vers_le_nom_reel() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
    let mut s = Session::start(dir.path());
    assert_denied(&s.exec("cat .ENV"), "sensitive file");
    assert_denied(&s.exec("grep SECRET .Env"), "sensitive file");
    s.close();
}

#[test]
fn grep_recursif_ignore_les_fichiers_sensibles() {
    // D1.4 : en parcours récursif, un fichier sensible est ignoré et compté,
    // jamais lu, même avec `--all`.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "TOKEN=secret-value\n").unwrap();
    std::fs::create_dir(dir.path().join("conf")).unwrap();
    std::fs::write(dir.path().join("conf/secrets.yml"), "TOKEN: other\n").unwrap();
    std::fs::write(dir.path().join("app.txt"), "TOKEN is read from env\n").unwrap();
    let mut s = Session::start(dir.path());
    for cmd in [
        "grep -r TOKEN .",
        "grep --all TOKEN .",
        "grep -a -r TOKEN conf",
    ] {
        let resp = s.exec(cmd);
        let out = stdout(&resp);
        assert!(!out.contains("secret-value"), "{cmd}: {resp}");
        assert!(!out.contains("other"), "{cmd}: {resp}");
        assert!(
            common::stderr(&resp).contains("sensible"),
            "{cmd}: mention attendue : {resp}"
        );
    }
    let resp = s.exec("grep --all TOKEN .");
    assert!(stdout(&resp).contains("app.txt"), "{resp}");
    assert!(
        common::stderr(&resp).contains("2 fichiers sensibles ignorés"),
        "{resp}"
    );
    s.close();
}

/// D6.25 : `.git` est toujours sensible, même retiré de la liste par un
/// motif `!` ; seule la commande `git` intégrée lit le dépôt.
#[test]
fn dot_git_illisible_sauf_par_git() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let run = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .current_dir(d)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", d.join(".no-global-gitconfig"))
            .args([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    run(&["init", "-q"]);
    std::fs::write(d.join("a.txt"), "un\n").unwrap();
    run(&["add", "a.txt"]);
    run(&["commit", "-q", "-m", "premier"]);
    // L'humain tente de retirer `.git` de la liste : sans effet.
    let config = la_console::config::DEFAULT_CONFIG.replacen(
        "patterns = [\n",
        "patterns = [\n  \"!.git\",\n  \"!.git/config\",\n",
        1,
    );
    assert!(config.contains("\"!.git\""));
    std::fs::write(d.join(la_console::config::CONFIG_FILE), &config).unwrap();

    let mut s = Session::start(d);
    for cmd in [
        "cat .git/config",
        "head -n 1 .git/logs/HEAD",
        "grep main .git/HEAD",
        "wc -l .git/config",
        "sed -n 1p .git/config",
        "cat < .git/config",
    ] {
        assert_denied(&s.exec(cmd), "sensitive file");
    }
    // `.GIT` : sur un système sensible à la casse, il n'existe pas ; sinon
    // il est refusé. Dans les deux cas, rien n'est lu (casse : test
    // unitaire `dot_git_is_always_sensitive`).
    let resp = s.exec("cat .GIT/HEAD");
    assert_eq!(resp["ok"], false, "{resp}");
    assert_eq!(stdout(&resp), "", "{resp}");
    // Parcours : `.git` jamais lu, compté comme sensible.
    let resp = s.exec("grep -r --all main .");
    assert!(!stdout(&resp).contains(".git/"), "{resp}");
    // Le nom reste visible (D1.4), et `git` intégré lit le dépôt.
    assert!(stdout(&s.exec("ls -a")).contains(".git"));
    assert!(stdout(&s.exec("git log --oneline")).contains("premier"));
    assert!(stdout(&s.exec("git show HEAD:a.txt")).contains("un"));
    s.close();
}

/// D6b.8 (défaut 8) : le nom d'un dossier sensible s'affiche, jamais les
/// noms qu'il contient, quel que soit le listage.
#[test]
fn le_contenu_d_un_dossier_sensible_ne_se_liste_pas() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join(".absent"))
        .status()
        .unwrap();
    assert!(git.success());
    common::ensure_config(root);
    std::fs::create_dir_all(root.join(".aws/sub")).unwrap();
    std::fs::write(root.join(".aws/NOMCACHE1"), "s").unwrap();
    std::fs::write(root.join(".aws/sub/NOMCACHE2"), "s").unwrap();
    std::fs::write(root.join("a.txt"), "ok").unwrap();
    let mut s = Session::start(root);
    for cmd in [
        "ls .aws/*",
        "ls -a .aws/*",
        "ls .aws/*/*",
        "ls -l .aws/*",
        "git status -uall",
        "git status --porcelain -uall",
        "git ls-files -o",
        "git ls-files --others --exclude-standard",
        "find . --all",
        "cat .aws/*",
    ] {
        let resp = s.exec(cmd);
        let all = format!("{}{}", stdout(&resp), common::stderr(&resp));
        assert!(!all.contains("NOMCACHE"), "{cmd}: {resp}");
    }
    let resp = s.exec("git ls-files -o");
    assert!(stdout(&resp).contains(".aws/\n"), "{resp}");
    assert!(stdout(&resp).contains("a.txt"), "{resp}");
    let resp = s.exec("ls -a");
    assert!(stdout(&resp).contains(".aws"), "{resp}");
    s.close();
}

/// D6b.8 (défaut 10) : un chemin de l'hôte sous la racine, tapé par l'agent,
/// n'est jamais renvoyé tel quel ; les commandes citent le chemin vu de
/// l'agent (`/` est la racine).
#[test]
fn les_chemins_de_l_hote_ne_ressortent_pas() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("src/a.txt"), "hello\n").unwrap();
    std::fs::write(root.join("b.txt"), "hello\n").unwrap();
    let r = root.display().to_string();
    let mut s = Session::start(&root);
    for cmd in [
        format!("find {r} -name a.txt"),
        format!("find {r}/src"),
        format!("wc -l {r}/b.txt {r}/src/a.txt"),
        format!("grep hello {r}/b.txt {r}/src/a.txt"),
        format!("grep -l hello {r}/b.txt {r}/src/a.txt"),
        format!("ls {r}/src {r}"),
        format!("ls -l {r}/b.txt"),
        format!("head {r}/b.txt {r}/src/a.txt"),
        format!("cat {r}/nope"),
        format!("echo {r}"),
    ] {
        let resp = s.exec(&cmd);
        let all = format!("{}{}", stdout(&resp), common::stderr(&resp));
        assert!(!all.contains(&r), "{cmd}: {resp}");
    }
    let resp = s.exec(&format!("wc -l {r}/b.txt"));
    assert_eq!(stdout(&resp), "1 /b.txt\n", "{resp}");
    s.close();
}

/// D6b.8 (défaut 9) : ni la taille ni la date d'un fichier sensible, quel
/// que soit le chemin qui y mène.
#[cfg(unix)]
#[test]
fn ls_l_ne_montre_rien_d_un_fichier_sensible() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    common::ensure_config(root);
    std::fs::write(root.join(".env"), "SECRET=123456789\n").unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    std::os::unix::fs::symlink(".env", root.join("lien")).unwrap();
    std::os::unix::fs::symlink("../.env", root.join("sub/l2")).unwrap();
    let mut s = Session::start(root);
    for cmd in ["ls -l lien", "ls -l sub/l2", "ls -l lien sub"] {
        assert_denied(&s.exec(cmd), "sensitive file");
    }
    for cmd in [
        "ls -l .env",
        "ls -l ./.env",
        "ls -l .e*",
        "ls -la",
        "ls -l /.env",
    ] {
        let resp = s.exec(cmd);
        let out = stdout(&resp);
        assert!(out.contains("? ?"), "{cmd}: {resp}");
        assert!(!out.contains(" 17 "), "taille visible : {cmd}: {resp}");
    }
    s.close();
}
