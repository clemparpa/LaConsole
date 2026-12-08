//! Property-based invariants for `tee` (whitelist-expansion package E):
//! unknown options are never accepted, target paths containing `..` are
//! always `denied` (fail-closed, nothing is created), a `/name` target lands
//! inside the root (D5.26), and a successful `tee` always writes the exact input inside the
//! root while passing the stream through unchanged.

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

use la_console::commands::{execute, Ctx, ExecError, Limits};
use la_console::parse::parse_input;
use la_console::resolve::Resolver;
use proptest::prelude::*;

fn ctx_for(dir: &tempfile::TempDir) -> Ctx {
    Ctx {
        resolver: Resolver::new(dir.path()).unwrap(),
        sensibles: Default::default(),
        protected: Default::default(),
        limits: Limits::default(),
        trusted: None,
    }
}

fn exec(
    dir: &tempfile::TempDir,
    line: &str,
) -> Result<la_console::commands::ExecOutcome, ExecError> {
    let node = parse_input(line).unwrap();
    execute(&node, &ctx_for(dir))
}

proptest! {
    #[test]
    fn unknown_option_is_never_accepted(suffix in "[a-zA-Z0-9-]{0,8}") {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"data\n").unwrap();
        for line in [
            format!("cat a.txt | tee -{suffix} out.txt"),
            format!("cat a.txt | tee --{suffix} out.txt"),
            format!("cat a.txt | tee out.txt -{suffix}"),
        ] {
            prop_assert!(
                matches!(exec(&dir, &line), Err(ExecError::Fail(_))),
                "unknown option accepted: {line:?}"
            );
        }
    }

    #[test]
    fn escaping_target_is_always_denied(path in "\\.\\./[a-zA-Z0-9._/-]{0,24}") {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"data\n").unwrap();
        let line = format!("cat a.txt | tee {path}");
        prop_assert!(
            matches!(exec(&dir, &line), Err(ExecError::Denied(_))),
            "tee to escaping path accepted: {line:?}"
        );
    }

    /// D5.26 : un chemin en `/` hors de la racine sur l'hôte est relatif à la
    /// racine ; une écriture réussie atterrit dans le repo.
    #[test]
    fn absolute_target_is_written_inside_root(path in "/[a-z][a-z0-9]{0,8}\\.txt") {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"data\n").unwrap();
        let line = format!("cat a.txt | tee {path}");
        let out = exec(&dir, &line).expect("tee to /name must execute");
        prop_assert_eq!(out.code, 0);
        prop_assert_eq!(std::fs::read(dir.path().join(&path[1..])).unwrap(), b"data\n");
    }

    #[test]
    fn successful_tee_writes_exact_input_inside_root_and_passes_through(path in "[a-zA-Z0-9._][a-zA-Z0-9._-]{0,15}\\.txt") {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"hello\n").unwrap();
        let line = format!("cat a.txt | tee {path}");
        let out = exec(&dir, &line).expect("tee in stream position must execute");
        prop_assert_eq!(out.code, 0, "tee failed for {:?}", path);
        prop_assert_eq!(out.stdout, "hello\n");
        prop_assert_eq!(
            std::fs::read(dir.path().join(&path)).unwrap(),
            b"hello\n",
            "tee file content mismatch for {:?}",
            path
        );
    }

    #[test]
    fn tee_never_accepts_a_glob_target(suffix in "[*?][a-zA-Z0-9.*?-]{0,10}") {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), b"data\n").unwrap();
        let line = format!("cat a.txt | tee {suffix}");
        prop_assert!(
            matches!(exec(&dir, &line), Err(ExecError::Fail(_))),
            "glob target accepted: {line:?}"
        );
    }
}
