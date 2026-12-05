//! Phase 1 : `la-console.toml` (D1.1, D1.2, D1.3, D1.12, D1.13).

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use std::ffi::OsStr;

use common::{assert_denied, run_bin, stdout, Session};
use la_console::config::{CONFIG_FILE, DEFAULT_CONFIG};

#[test]
fn sans_config_la_console_ne_demarre_pas() {
    let dir = tempfile::tempdir().unwrap();
    let out = run_bin(&[OsStr::new("--root"), dir.path().as_os_str()]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(CONFIG_FILE), "{err}");
    assert!(err.contains("la-console init"), "{err}");
    assert!(out.stdout.is_empty());
}

#[test]
fn init_ecrit_la_config_de_base_une_seule_fois() {
    let dir = tempfile::tempdir().unwrap();
    let args = [
        OsStr::new("init"),
        OsStr::new("--root"),
        dir.path().as_os_str(),
    ];
    let out = run_bin(&args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let written = std::fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap();
    assert_eq!(written, DEFAULT_CONFIG);

    std::fs::write(dir.path().join(CONFIG_FILE), "# modifié\n").unwrap();
    let out = run_bin(&args);
    assert!(!out.status.success());
    assert_eq!(
        std::fs::read_to_string(dir.path().join(CONFIG_FILE)).unwrap(),
        "# modifié\n"
    );
}

#[test]
fn config_invalide_empeche_le_demarrage() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(CONFIG_FILE), "[sensitive_files]\n").unwrap();
    let out = run_bin(&[OsStr::new("--root"), dir.path().as_os_str()]);
    assert!(!out.status.success());
}

#[test]
fn liste_de_base_appliquee() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(dir.path().join(".env.example"), "SECRET=\n").unwrap();
    std::fs::write(dir.path().join("Secrets.JSON"), "{}\n").unwrap();
    let mut s = Session::start(dir.path());
    assert_denied(&s.exec("cat .env"), "sensitive file");
    assert_denied(&s.exec("cat Secrets.JSON"), "sensitive file");
    assert_eq!(stdout(&s.exec("cat .env.example")), "SECRET=\n");
    s.close();
}

#[test]
fn liste_entierement_configurable() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(CONFIG_FILE),
        "[sensitive_files]\npatterns = [\"*.secret\"]\n",
    )
    .unwrap();
    std::fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(dir.path().join("a.SECRET"), "x\n").unwrap();
    let mut s = Session::start(dir.path());
    assert_eq!(stdout(&s.exec("cat .env")), "SECRET=1\n");
    assert_denied(&s.exec("cat a.SECRET"), "sensitive file");
    s.close();
}

#[test]
fn anciennes_options_retirees() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(CONFIG_FILE), DEFAULT_CONFIG).unwrap();
    for opt in ["--sensibles-file", "--secrets-file"] {
        let out = run_bin(&[
            OsStr::new("--root"),
            dir.path().as_os_str(),
            OsStr::new(opt),
            OsStr::new("x.txt"),
        ]);
        assert!(!out.status.success(), "{opt}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("unexpected argument"), "{opt}: {err}");
    }
}
