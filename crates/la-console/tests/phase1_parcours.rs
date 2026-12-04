//! Phase 1 : parcours (grep récursif, globs) et listes (D1.4, D1.7).

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{assert_denied, stderr, stdout, Session};

const MIB: usize = 1024 * 1024;

#[test]
fn grep_recursif_ignore_les_fichiers_trop_gros_avec_mention() {
    let dir = tempfile::tempdir().unwrap();
    // 2 Mio : au-dessus de l'ancienne limite de 1 Mio, cherché désormais.
    let mut lock = "x\n".repeat(MIB);
    lock.push_str("needle in lock\n");
    std::fs::write(dir.path().join("package-lock.json"), lock).unwrap();
    // Plus de 10 Mio : ignoré avec une mention.
    let mut huge = "y\n".repeat(5 * MIB + 1);
    huge.push_str("needle in huge\n");
    std::fs::write(dir.path().join("bundle.min.js"), huge).unwrap();
    std::fs::write(dir.path().join("a.txt"), "needle in a\n").unwrap();
    let mut s = Session::start(dir.path());
    let resp = s.exec("grep -r needle .");
    assert_eq!(resp["ok"], true, "{resp}");
    let out = stdout(&resp);
    assert!(out.contains("a.txt"), "{resp}");
    assert!(out.contains("package-lock.json"), "{resp}");
    assert!(!out.contains("huge"), "{resp}");
    assert!(
        stderr(&resp).contains("1 fichier trop gros ignoré"),
        "{resp}"
    );

    // Un fichier nommé explicitement au-delà de la limite garde l'erreur.
    let resp = s.exec("grep needle bundle.min.js");
    assert_eq!(resp["kind"], "limit", "{resp}");
    s.close();
}

#[test]
fn globs_hors_de_la_racine_refuses_avant_expansion() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("present.txt"), "x").unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let linked =
        la_console::platform::testutil::symlink_or_skip(outside.path(), &dir.path().join("out"));
    let mut s = Session::start(dir.path());
    for cmd in ["cat ../*", "ls ../*"] {
        assert_denied(&s.exec(cmd), "glob");
    }
    // D5.26 : un glob en `/` est cherché depuis la racine du repo ; la
    // réponse ne dépend pas de ce qui existe à l'extérieur.
    // Sous Windows, le chemin de l'hôte n'est pas en `/` (`C:\…`) : il est
    // refusé ; seule l'égalité des deux réponses compte alors.
    let a = s.exec(&format!("cat {}/pres*", outside.path().display()));
    let b = s.exec(&format!("cat {}/absent*", outside.path().display()));
    if cfg!(unix) {
        assert_eq!(a["code"], 1, "{a}");
        assert!(stderr(&a).contains("aucun fichier ne correspond"), "{a}");
    }
    assert_eq!(
        stderr(&a).replace("pres*", "X"),
        stderr(&b).replace("absent*", "X")
    );
    if linked {
        // Même réponse, que le fichier existe ou non à l'extérieur.
        let a = s.exec("cat out/pres*");
        let b = s.exec("cat out/absent*");
        assert_denied(&a, "glob leaves root");
        assert_denied(&b, "glob leaves root");
        let a = stderr(&a).replace("pres*", "X");
        let b = stderr(&b).replace("absent*", "X");
        assert_eq!(a, b);
    }
    s.close();
}

#[test]
fn globs_ignorent_les_fichiers_sensibles_avec_mention() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(dir.path().join(".env.example"), "SECRET=\n").unwrap();
    let mut s = Session::start(dir.path());
    let resp = s.exec("cat .env*");
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(stdout(&resp), "SECRET=\n");
    assert!(
        stderr(&resp).contains("1 fichier sensible ignoré"),
        "{resp}"
    );
    let resp = s.exec("grep SECRET .env*");
    assert!(!stdout(&resp).contains("SECRET=1"), "{resp}");
    assert!(
        stderr(&resp).contains("1 fichier sensible ignoré"),
        "{resp}"
    );
    s.close();
}

#[test]
fn ls_affiche_toujours_le_nom_des_fichiers_sensibles() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
    std::fs::create_dir(dir.path().join(".aws")).unwrap();
    std::fs::write(dir.path().join(".aws/credentials"), "k\n").unwrap();
    let mut s = Session::start(dir.path());
    assert!(stdout(&s.exec("ls --all")).contains(".env\n"));
    assert_eq!(stdout(&s.exec("ls .env")), ".env\n");
    assert!(stdout(&s.exec("ls .e*")).contains(".env\n"));
    // Entrer dans un dossier sensible reste refusé.
    assert_denied(&s.exec("ls .aws"), "sensitive file");
    s.close();
}

#[test]
fn grep_glob_est_un_parcours_pour_les_gros_fichiers() {
    let dir = tempfile::tempdir().unwrap();
    let mut huge = "y\n".repeat(5 * MIB + 1);
    huge.push_str("needle huge\n");
    std::fs::write(dir.path().join("big.json"), huge).unwrap();
    std::fs::write(dir.path().join("a.json"), "needle a\n").unwrap();
    let mut s = Session::start(dir.path());
    let resp = s.exec("grep needle *.json");
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(stdout(&resp), "a.json:needle a\n", "{resp}");
    assert!(
        stderr(&resp).contains("1 fichier trop gros ignoré"),
        "{resp}"
    );
    s.close();
}

#[test]
fn glob_sans_correspondance_donne_une_erreur() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.json"), "needle a\n").unwrap();
    let mut s = Session::start(dir.path());
    for cmd in [
        "cat *.xyz",
        "head *.xyz",
        "ls *.xyz",
        "json . *.xyz",
        "sed s/a/b/ *.xyz",
    ] {
        let resp = s.exec(cmd);
        assert_eq!(resp["code"], 1, "{cmd}: {resp}");
        assert!(
            stderr(&resp).contains("*.xyz: aucun fichier ne correspond"),
            "{cmd}: {resp}"
        );
        assert_eq!(stdout(&resp), "", "{cmd}: {resp}");
    }
    // Les autres arguments sont quand même traités.
    let resp = s.exec("grep needle *.json *.yaml");
    assert_eq!(stdout(&resp), "a.json:needle a\n", "{resp}");
    assert!(
        stderr(&resp).contains("*.yaml: aucun fichier ne correspond"),
        "{resp}"
    );
    // Un glob dont tous les fichiers sont sensibles n'est pas « sans
    // correspondance » : la mention des fichiers ignorés suffit.
    std::fs::write(dir.path().join(".env"), "S=1\n").unwrap();
    let resp = s.exec("cat .env*");
    assert!(!stderr(&resp).contains("aucun fichier"), "{resp}");
    assert!(
        stderr(&resp).contains("1 fichier sensible ignoré"),
        "{resp}"
    );
    s.close();
}
