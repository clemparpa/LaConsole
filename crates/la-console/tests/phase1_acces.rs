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
