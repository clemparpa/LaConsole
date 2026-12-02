//! Phase 1, D1.9 : masquage par format, configurable dans `la-console.toml`.
//! Les faux secrets sont construits à l'exécution : le dépôt public ne
//! contient aucune chaîne qui ressemble à un vrai jeton.

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{stderr, stdout, Session};
use la_console::config::{CONFIG_FILE, DEFAULT_CONFIG};

fn github_token() -> String {
    format!("{}{}", "ghp_", "a1B2".repeat(9))
}

fn private_key() -> String {
    format!(
        "-----BEGIN {k}-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\nbodyline2secret\n-----END {k}-----\n",
        k = "RSA PRIVATE KEY"
    )
}

#[test]
fn formats_connus_masques_dans_la_sortie() {
    let dir = tempfile::tempdir().unwrap();
    let token = github_token();
    let aws = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
    let text = format!("token = \"{token}\"\naws = {aws}\n{}", private_key());
    std::fs::write(dir.path().join("config.rs"), &text).unwrap();
    let mut s = Session::start(dir.path());
    let resp = s.exec("cat config.rs");
    let out = stdout(&resp);
    assert!(!out.contains(&token), "{resp}");
    assert!(!out.contains(&aws), "{resp}");
    assert!(!out.contains("bodyline2secret"), "{resp}");
    assert!(out.contains("[secret masqué : github-token]"), "{resp}");
    assert!(out.contains("[secret masqué : aws-access-key]"), "{resp}");
    assert!(out.contains("[secret masqué : private-key]"), "{resp}");
    // Le reste du texte est intact.
    assert!(out.starts_with("token = \""), "{resp}");

    // Un grep ou une transformation de casse ne contourne pas le masquage
    // de la clé privée.
    let resp = s.exec("cat config.rs | tr a-z A-Z");
    assert!(!stdout(&resp).contains("BODYLINE2SECRET"), "{resp}");
    s.close();
}

#[test]
fn masquage_applique_aux_messages_d_erreur() {
    let dir = tempfile::tempdir().unwrap();
    let token = github_token();
    let mut s = Session::start(dir.path());
    let resp = s.exec(&format!("cat {token}"));
    assert!(!stderr(&resp).contains(&token), "{resp}");
    assert!(
        stderr(&resp).contains("[secret masqué : github-token]"),
        "{resp}"
    );
    s.close();
}

#[test]
fn jwt_non_masque_par_defaut() {
    let dir = tempfile::tempdir().unwrap();
    let jwt = format!(
        "{}.{}.{}",
        "eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiIxIn0", "c2lnbmF0dXJl"
    );
    std::fs::write(
        dir.path().join("fixture.json"),
        format!("{{\"t\":\"{jwt}\"}}\n"),
    )
    .unwrap();
    let mut s = Session::start(dir.path());
    assert!(stdout(&s.exec("cat fixture.json")).contains(&jwt));
    s.close();
}

#[test]
fn format_desactivable_dans_la_config() {
    let dir = tempfile::tempdir().unwrap();
    let config = DEFAULT_CONFIG.replace(
        "[secret_masking.formats.github-token]\n",
        "[secret_masking.formats.github-token]\nenabled = false\n",
    );
    assert_ne!(config, DEFAULT_CONFIG, "section github-token attendue");
    std::fs::write(dir.path().join(CONFIG_FILE), config).unwrap();
    let token = github_token();
    std::fs::write(dir.path().join("a.txt"), format!("{token}\n")).unwrap();
    let mut s = Session::start(dir.path());
    assert_eq!(stdout(&s.exec("cat a.txt")), format!("{token}\n"));
    s.close();
}

#[test]
fn format_ajoute_par_l_utilisateur() {
    let dir = tempfile::tempdir().unwrap();
    let config = format!(
        "{DEFAULT_CONFIG}\n[secret_masking.formats.maison]\npattern = 'MAISON-[0-9]{{8}}'\n"
    );
    std::fs::write(dir.path().join(CONFIG_FILE), config).unwrap();
    std::fs::write(dir.path().join("a.txt"), "id MAISON-12345678 fin\n").unwrap();
    let mut s = Session::start(dir.path());
    assert_eq!(
        stdout(&s.exec("cat a.txt")),
        "id [secret masqué : maison] fin\n"
    );
    s.close();
}
