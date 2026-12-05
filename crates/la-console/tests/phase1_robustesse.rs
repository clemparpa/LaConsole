//! Phase 1, robustesse en lecture : aucune entrée ne doit arrêter la console.

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use common::{stdout, Session};

#[test]
fn entree_non_utf8_donne_une_reponse_d_erreur() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut s = Session::start(dir.path());
    let resp = s.send_raw(b"{\"op\": \"exec\", \"cmd\": \"cat \xff\xfe\"}");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["kind"], "denied");
    // La console répond toujours ensuite.
    assert_eq!(stdout(&s.exec("cat a.txt")), "x\n");
    s.close();
}
