//! Phase 1, décision D1.5 : `http` est indisponible, sans option pour le
//! réactiver. L'écriture, indisponible en phase 1, revient en phase 4
//! (`phase4_ecriture.rs`) ; `trusted` revient en phase 2, dans un conteneur
//! (`phase2_trusted.rs`).

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{assert_denied, stdout, Session};

#[test]
fn commandes_retirees_indisponibles() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut s = Session::start(dir.path());
    assert_denied(
        &s.exec("http GET http://localhost:1/"),
        "commande indisponible",
    );
    // Supprimée en phase 4 (D4.5) : `sed -i` la remplace.
    assert_denied(&s.exec("sub x y a.txt"), "unknown command: sub");
    s.close();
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
    assert!(text.contains("  tee - "), "{text}");
    assert!(text.contains("sed -i "), "{text}");
    for absent in ["  trusted - ", "  http - ", "  sub - "] {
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
