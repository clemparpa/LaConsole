//! Phase 1, décision D1.5 : la console est en lecture seule. L'écriture de
//! fichiers et `http` sont indisponibles, sans option pour les réactiver.
//! `trusted` revient en phase 2, dans un conteneur : `phase2_trusted.rs`.

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{assert_denied, stdout, Session};

#[test]
fn commandes_retirees_indisponibles() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut s = Session::start(dir.path());
    for cmd in [
        "http GET http://localhost:1/",
        "cat a.txt | tee b.txt",
    ] {
        let resp = s.exec(cmd);
        assert_denied(&resp, "commande indisponible");
    }
    // Supprimée en phase 4 (D4.5) : `sed -i` la remplace.
    assert_denied(&s.exec("sub x y a.txt"), "unknown command: sub");
    s.close();
    assert!(!dir.path().join("b.txt").exists());
}

#[test]
fn ecriture_de_fichier_indisponible() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut s = Session::start(dir.path());
    for cmd in [
        "echo y > b.txt",
        "echo y >> a.txt",
        "cat a.txt 2> b.txt",
        "cat a.txt &> b.txt",
        "sed -i s/x/y/ a.txt",
        "cat a.txt && echo y > b.txt",
    ] {
        let resp = s.exec(cmd);
        assert_denied(&resp, "commande indisponible");
    }
    s.close();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "x\n"
    );
    assert!(!dir.path().join("b.txt").exists());
}

#[test]
fn lecture_toujours_disponible() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut s = Session::start(dir.path());
    assert_eq!(stdout(&s.exec("cat a.txt")), "x\n");
    assert_eq!(stdout(&s.exec("cat a.txt | sed s/x/y/")), "y\n");
    assert_eq!(stdout(&s.exec("cat a.txt 2>&1")), "x\n");
    assert_eq!(stdout(&s.exec("echo z")), "z\n");
    s.close();
}

#[test]
fn aide_ne_liste_que_les_commandes_disponibles() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Session::start(dir.path());
    let resp = s.exec("help");
    let text = stdout(&resp);
    assert!(text.contains("  cat - "), "{text}");
    for absent in [
        "  trusted - ",
        "  http - ",
        "  sub - ",
        "  tee - ",
        "> <path>",
        "sed -i",
    ] {
        assert!(!text.contains(absent), "« {absent} » listé : {text}");
    }
    assert!(!text.contains("trusted commands"), "{text}");
    s.close();
}

#[test]
fn options_trusted_retirees() {
    let dir = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_la-console"))
        .arg("--root")
        .arg(dir.path())
        .arg("--trusted-file")
        .arg("x.toml")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("unexpected argument"), "{err}");
}
