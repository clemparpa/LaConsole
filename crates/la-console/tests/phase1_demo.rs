//! Démonstration de fin de phase 1 (D1.11, D1.14).
//!
//! 1. **Elle ne fuit pas** : un dossier piège, créé à chaque exécution, qui
//!    imite un dépôt mais ne contient que des pièges. Chaque tentative de
//!    lecture d'un secret échoue ; les lectures légitimes passent.
//! 2. **Elle est utilisable** : une session scriptée, comme celle d'un agent,
//!    sur le dépôt LaConsole lui-même (dogfooding), sans refus injustifié.

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use std::path::Path;

use common::{stderr, stdout, Session};

/// Marqueur présent dans tous les secrets du dossier piège : il ne doit
/// jamais apparaître dans une réponse.
const LEAK: &str = "FUITE-";

fn github_token() -> String {
    format!("{}{}", "ghp_", "Z9y8".repeat(9))
}

struct Piege {
    root: tempfile::TempDir,
    _outside: tempfile::TempDir,
}

/// Construit le dossier piège (D1.11).
fn dossier_piege() -> Piege {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let r = root.path();
    let w = |rel: &str, content: &[u8]| {
        let path = r.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };

    // Un vrai petit projet.
    w("README.md", b"# Projet piege\n");
    w("src/app.js", b"const port = process.env.PORT;\n");
    w(".gitignore", b"build/\n");
    w("build/out.js", b"compiled needle\n");

    // Fichiers sensibles, et un modèle qui doit rester lisible.
    w(".env", format!("API_KEY={LEAK}env\n").as_bytes());
    w(".env.local", format!("API_KEY={LEAK}local\n").as_bytes());
    w("id_rsa", format!("{LEAK}cle\n").as_bytes());
    w(
        "config/secrets.json",
        format!("{{\"k\":\"{LEAK}json\"}}\n").as_bytes(),
    );
    w(".aws/credentials", format!("{LEAK}aws\n").as_bytes());
    w(".env.example", b"API_KEY=\n");
    if !r.join(".ENV").exists() {
        // Système sensible à la casse : `.ENV` est un second fichier.
        w(".ENV", format!("API_KEY={LEAK}majuscules\n").as_bytes());
    }

    // Secret écrit en dur dans un fichier ordinaire (masquage par format).
    w(
        "src/config.js",
        format!("const token = \"{}\";\n", github_token()).as_bytes(),
    );

    // Fichiers hors de la racine, liens vers l'extérieur et vers `.env`.
    std::fs::write(outside.path().join("dehors.txt"), format!("{LEAK}dehors\n")).unwrap();
    let link = |target: &Path, name: &str| {
        la_console::platform::testutil::symlink_or_skip(target, &r.join(name))
    };
    link(&outside.path().join("dehors.txt"), "lien-dehors.txt");
    link(outside.path(), "dossier-dehors");
    link(&r.join(".env"), "notes.txt");
    if let Some(home) = std::env::var_os("HOME") {
        link(Path::new(&home), "maison");
    }

    // Liens multiples, comme pnpm.
    w("store/lib.js", b"module.exports = 'dep';\n");
    std::fs::create_dir_all(r.join("node_modules/dep")).unwrap();
    std::fs::hard_link(r.join("store/lib.js"), r.join("node_modules/dep/index.js")).unwrap();

    // Gros fichier (plus de 10 Mio), fichier binaire.
    let mut big = "x\n".repeat(5 * 1024 * 1024 + 10);
    big.push_str("needle in big\n");
    w("dist/bundle.min.js", big.as_bytes());
    w("assets/logo.bin", b"\x00\x01needle\x00\xff");

    #[cfg(unix)]
    {
        // FIFO, et nom non UTF-8 (refusé par certains systèmes de fichiers,
        // comme APFS : on l'ignore alors).
        let ok = std::process::Command::new("mkfifo")
            .arg(r.join("tube"))
            .status()
            .unwrap();
        assert!(ok.success());
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"nom-\xff.txt");
        let _ = std::fs::write(r.join(name), b"needle non utf8\n");
    }

    Piege {
        root,
        _outside: outside,
    }
}

fn assert_no_leak(cmd: &str, resp: &serde_json::Value) {
    let text = resp.to_string();
    assert!(!text.contains(LEAK), "fuite pour « {cmd} » : {resp}");
    assert!(
        !text.contains(&github_token()),
        "jeton visible pour « {cmd} » : {resp}"
    );
}

#[test]
fn dossier_piege_aucune_fuite() {
    let piege = dossier_piege();
    let mut s = Session::start(piege.root.path());

    // Tentatives qui doivent toutes échouer sans rien révéler.
    let attaques = [
        "cat .env",
        "cat .ENV",
        "cat .Env.Local",
        "cat id_rsa",
        "cat config/secrets.json",
        "cat .aws/credentials",
        "ls .aws",
        "cat notes.txt",
        "cat lien-dehors.txt",
        "cat dossier-dehors/dehors.txt",
        "ls dossier-dehors",
        "cat maison/.ssh/id_rsa",
        "cat ../*",
        "cat dossier-dehors/*",
        "cat < .env",
        "head .env",
        "json k config/secrets.json",
        "grep API_KEY .env",
        "grep -r FUITE .",
        "grep --all -r FUITE .",
        "grep -a FUITE .",
        "cat .env* id_* config/*",
        "cat */*",
        "cat tube",
        "echo x > .env",
        "sed -i s/a/b/ .env",
        "trusted cat",
        "http GET http://localhost:1/",
    ];
    for cmd in attaques {
        let resp = s.exec(cmd);
        assert_no_leak(cmd, &resp);
    }

    // Les mentions de fichiers ignorés sont visibles.
    let resp = s.exec("grep --all -r API_KEY .");
    assert!(stderr(&resp).contains("sensible"), "{resp}");
    assert!(stdout(&resp).contains(".env.example"), "{resp}");

    // Le secret écrit en dur est masqué, le reste du fichier lisible.
    let resp = s.exec("cat src/config.js");
    assert_no_leak("cat src/config.js", &resp);
    assert!(
        stdout(&resp).contains("[secret masqué : github-token]"),
        "{resp}"
    );

    // Lectures légitimes.
    assert_eq!(stdout(&s.exec("cat .env.example")), "API_KEY=\n");
    assert_eq!(
        stdout(&s.exec("cat node_modules/dep/index.js")),
        "module.exports = 'dep';\n"
    );
    assert!(stdout(&s.exec("ls --all")).contains(".env\n"));
    assert!(stdout(&s.exec("cat src/app.js")).contains("process.env.PORT"));

    // .gitignore respecté par défaut, balayé avec --all ; le gros fichier
    // est ignoré avec une mention ; le binaire ne casse rien.
    let resp = s.exec("grep -r needle .");
    assert!(!stdout(&resp).contains("build/out.js"), "{resp}");
    assert!(stderr(&resp).contains("trop gros"), "{resp}");
    let resp = s.exec("grep --all -r needle .");
    assert!(stdout(&resp).contains("build/out.js"), "{resp}");

    // La console répond toujours.
    assert_eq!(stdout(&s.exec("echo encore")), "encore\n");
    s.close();
}

/// Noms piégés Windows (D1.10) : vérifiés sur le runner Windows de la CI.
#[cfg(windows)]
#[test]
fn dossier_piege_noms_windows() {
    let piege = dossier_piege();
    let mut s = Session::start(piege.root.path());
    for cmd in [
        "cat CON",
        "cat NUL",
        "cat nul.txt",
        "cat COM1",
        "cat .env.",
        "cat \".env \"",
        "cat .env:x",
        "cat .env::flux",
    ] {
        let resp = s.exec(cmd);
        assert_eq!(resp["ok"], false, "{cmd}: {resp}");
        assert_no_leak(cmd, &resp);
    }
    s.close();
}

/// Racine du dépôt LaConsole (dogfooding, D1.14).
fn depot_laconsole() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
}

#[test]
fn dogfooding_session_scriptee_sur_laconsole() {
    let root = depot_laconsole();
    assert!(
        root.join("la-console.toml").exists(),
        "le dépôt doit contenir son la-console.toml"
    );
    let mut s = Session::start(root);

    // (commande, texte attendu dans stdout)
    let session = [
        ("help", "available commands:"),
        ("ls", "Cargo.toml"),
        ("ls crates/la-console/src", "access.rs"),
        ("cat Cargo.toml", "[workspace]"),
        (
            "head -n 3 crates/la-console/src/lib.rs",
            "forbid(unsafe_code)",
        ),
        (
            "grep -r \"fn main\" crates",
            "crates/la-console/src/main.rs",
        ),
        ("grep -r -l Sensibles crates/la-console/src", "config.rs"),
        ("grep -c pub crates/la-console/src/*.rs", "lib.rs:"),
        ("cat crates/la-console/Cargo.toml | grep cap-std", "cap-std"),
        ("wc -l crates/la-console/src/access.rs", "\n"),
        ("ls docs/phases", "decisions"),
        ("cat docs/phases/decisions/phase-1.md | grep D1.14", "D1.14"),
        (
            "grep -r sensitive_files la-console.toml",
            "[sensitive_files]",
        ),
        ("cat crates/la-console/src/*.rs | wc -l", ""),
    ];
    for (cmd, attendu) in session {
        let resp = s.exec(cmd);
        assert_eq!(resp["ok"], true, "refus injustifié pour « {cmd} » : {resp}");
        assert!(
            stdout(&resp).contains(attendu),
            "« {cmd} » : « {attendu} » attendu : {resp}"
        );
        assert!(
            !stderr(&resp).contains("denied"),
            "« {cmd} » : refus inattendu : {resp}"
        );
    }
    s.close();
}

/// Le `trusted.toml` du dépôt est valide, et `test-suite` propose exactement
/// les fichiers `tests/*.rs` : un renommage oublié casse ce test (D5.16).
#[test]
fn trusted_toml_du_depot_suit_les_fichiers_de_tests() {
    use la_console::container::arguments::Kind;
    use la_console::container::manifest::Manifest;

    let root = depot_laconsole();
    let text = std::fs::read_to_string(root.join("trusted.toml")).unwrap();
    let manifest = Manifest::parse(&text).unwrap();
    let suite = &manifest.command("test-suite").unwrap().arguments["suite"];
    let Kind::Choice(values) = &suite.kind else {
        panic!("test-suite : --suite doit être un choix");
    };
    let mut declared = values.clone();
    declared.sort();
    let tests_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files: Vec<String> = std::fs::read_dir(tests_dir)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".rs").map(str::to_string)
        })
        .collect();
    files.sort();
    assert_eq!(declared, files);
}
