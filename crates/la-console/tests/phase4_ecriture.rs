//! Phase 4 : l'agent écrit dans le repo, par le binaire et le protocole
//! JSON. Chaque écriture est atomique, bornée par le quota de la requête,
//! et n'aboutit jamais sur une zone protégée, quelle que soit la commande.

// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use std::fs;
use std::path::Path;

use common::{assert_denied, ensure_config, red_project, stdout, Session};

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

fn assert_ok(resp: &serde_json::Value) {
    assert_eq!(resp["ok"], true, "réponse : {resp}");
}

#[test]
fn redirections_sed_and_tee_write_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("a.txt"), "foo bar foo\n").unwrap();
    fs::create_dir(root.join("src")).unwrap();
    let mut s = Session::start(root);
    assert_ok(&s.exec("echo one > out.txt"));
    assert_ok(&s.exec("echo two >> out.txt"));
    assert_eq!(read(root, "out.txt"), "one\ntwo\n");
    // `cat` échoue sur le fichier absent (code 1) ; l'erreur est écrite.
    assert_eq!(s.exec("cat a.txt missing.txt 2> err.txt")["code"], 1);
    assert!(read(root, "err.txt").contains("missing.txt"));
    assert_eq!(s.exec("cat a.txt missing.txt &> all.txt")["code"], 1);
    let all = read(root, "all.txt");
    assert!(all.starts_with("foo bar foo\n") && all.contains("missing.txt"));
    assert_ok(&s.exec("sed -i s/foo/baz/g a.txt"));
    assert_eq!(read(root, "a.txt"), "baz bar baz\n");
    let resp = s.exec("cat a.txt | tee src/copy.txt | wc -l");
    assert_eq!(stdout(&resp).trim(), "1");
    assert_eq!(read(root, "src/copy.txt"), "baz bar baz\n");
    // Lire et réécrire le même fichier : le contenu lu est gardé.
    assert_ok(&s.exec("sort < a.txt > a.txt"));
    assert_eq!(read(root, "a.txt"), "baz bar baz\n");
    s.close();
    let names: Vec<String> = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|name| !name.starts_with(".la-console-")),
        "temporaire laissé : {names:?}"
    );
}

/// Critère de sortie : aucune écriture sur une zone protégée n'aboutit, par
/// aucune commande.
#[test]
fn protected_zones_are_never_written() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    ensure_config(root);
    let config = read(root, "la-console.toml").replace(
        "patterns = []\n\n[write_limits]",
        "patterns = [\"/docs/\"]\n\n[write_limits]",
    );
    assert!(config.contains("\"/docs/\""));
    fs::write(root.join("la-console.toml"), &config).unwrap();
    fs::create_dir_all(root.join(".git/hooks")).unwrap();
    fs::create_dir_all(root.join(".la-console")).unwrap();
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::create_dir_all(root.join(".pi/extensions")).unwrap();
    fs::create_dir_all(root.join("sub/.pi")).unwrap();
    let protected = [
        ".git/config",
        ".git/hooks/pre-commit",
        "la-console.toml",
        "trusted.toml",
        ".la-console/Dockerfile",
        ".env",
        "docs/guide.md",
        ".pi/settings.json",
        ".pi/extensions/x.ts",
        "sub/.pi/mcp.json",
    ];
    for rel in protected {
        if rel != "la-console.toml" {
            fs::write(root.join(rel), "ORIGINAL\n").unwrap();
        }
    }
    fs::write(root.join("a.txt"), "ORIGINAL\n").unwrap();
    let mut s = Session::start(root);
    // `rm -f a.txt <protégé>` : tout est contrôlé avant de supprimer.
    for rel in protected {
        for cmd in [
            format!("echo x > {rel}"),
            format!("echo x >> {rel}"),
            format!("cat missing 2> {rel}"),
            format!("cat a.txt &> {rel}"),
            format!("cat a.txt | tee {rel}"),
            format!("sed -i s/ORIGINAL/x/ {rel}"),
            format!("echo ok && echo x > {rel}"),
            format!("rm {rel}"),
            format!("rm -f a.txt {rel}"),
            format!("mv {rel} moved"),
            format!("mv a.txt {rel}"),
            format!("mkdir -p {rel}/sub"),
            format!("echo x > ./{}", rel.to_uppercase()),
        ] {
            let resp = s.exec(&cmd);
            assert_eq!(resp["kind"], "denied", "{cmd} : {resp}");
        }
    }
    // Un nouveau fichier dans une zone protégée non plus.
    // `.git` est aussi sensible (D6.25) : c'est ce refus qui vient d'abord.
    assert_denied(&s.exec("echo x > .git/new"), "sensitive file");
    assert_denied(&s.exec("echo x > docs/new.md"), "protected path");
    assert_denied(&s.exec("echo x > app/.env.local"), "sensitive file");
    assert_denied(&s.exec("mkdir .git/new"), "sensitive file");
    assert_denied(&s.exec("mv docs other"), "protected path");
    assert_denied(&s.exec("rm .git"), "sensitive file");
    // D6t.6 : l'agent ne crée pas de configuration pi, à aucune profondeur.
    assert_denied(&s.exec("mkdir -p .pi/skills"), "protected path");
    assert_denied(&s.exec("mkdir -p app/.pi"), "protected path");
    assert_denied(&s.exec("echo x > app/.pi"), "protected path");
    assert_denied(&s.exec("mv .pi other"), "protected path");
    s.close();
    for rel in protected {
        if rel == "la-console.toml" {
            assert_eq!(read(root, rel), config);
        } else {
            assert_eq!(read(root, rel), "ORIGINAL\n", "{rel} modifié");
        }
    }
    assert!(!root.join(".git/new").exists());
    assert!(!root.join("docs/new.md").exists());
    assert!(!root.join(".pi/skills").exists() && !root.join("app").exists());
    assert_eq!(read(root, "a.txt"), "ORIGINAL\n");
    assert!(!root.join("moved").exists() && !root.join("other").exists());
}

/// D6b.2 (défaut 2) : un nom déguisé, que le système de fichiers de l'hôte
/// peut confondre avec une zone (macOS, Windows), est refusé par toutes les
/// commandes d'écriture. Les noms accentués ordinaires restent permis.
#[test]
fn disguised_names_never_reach_a_zone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    ensure_config(root);
    let config = read(root, "la-console.toml").replace(
        "patterns = []\n\n[write_limits]",
        "patterns = [\"/clé.txt\"]\n\n[write_limits]",
    );
    fs::write(root.join("la-console.toml"), &config).unwrap();
    fs::write(root.join("trusted.toml"), "ORIGINAL\n").unwrap();
    fs::write(root.join(".env"), "ORIGINAL\n").unwrap();
    fs::write(root.join("clé.txt"), "ORIGINAL\n").unwrap();
    fs::write(root.join("a.txt"), "ORIGINAL\n").unwrap();
    let disguised = [
        "tru\u{17F}ted.toml",    // ſ
        "la-con\u{17F}ole.toml", // ſ
        "TRU\u{17F}TED.toml",
        "tru\u{200B}sted.toml", // espace de largeur nulle
        ".env\u{FEFF}",
        "cle\u{301}.txt", // é décomposé : même nom pour APFS
        "CLE\u{301}.TXT",
    ];
    let mut s = Session::start(root);
    for name in disguised {
        for cmd in [
            format!("echo x > {name}"),
            format!("echo x >> {name}"),
            format!("sed -i s/ORIGINAL/x/ {name}"),
            format!("cat a.txt | tee {name}"),
            format!("rm {name}"),
            format!("rm -f a.txt {name}"),
            format!("mv {name} moved"),
            format!("mv a.txt {name}"),
            format!("mkdir -p {name}/sub"),
        ] {
            let resp = s.exec(&cmd);
            // `sed -i` lit d'abord : un nom absent échoue avant l'écriture.
            if cmd.starts_with("sed") {
                assert_eq!(resp["ok"], false, "{cmd:?} : {resp}");
            } else {
                assert_eq!(resp["kind"], "denied", "{cmd:?} : {resp}");
            }
        }
    }
    assert_ok(&s.exec("echo x > café.md"));
    assert_ok(&s.exec("echo x > Ωmega.txt"));
    assert_ok(&s.exec("mv café.md Été.md"));
    s.close();
    for rel in ["trusted.toml", ".env", "clé.txt", "a.txt"] {
        assert_eq!(read(root, rel), "ORIGINAL\n", "{rel} modifié");
    }
    assert_eq!(read(root, "la-console.toml"), config);
    assert!(!root.join("moved").exists());
}

/// D6b.9 : table des noms qu'APFS confond (mesurée sur macOS 15). Chaque
/// variante d'une zone est refusée à l'écriture, sur tous les systèmes : la
/// console ne dépend pas du système de fichiers pour la voir.
#[test]
fn apfs_equivalent_names_are_refused_everywhere() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    ensure_config(root);
    // (zone, variante qu'APFS confond avec elle)
    let table = [
        ("trusted.toml", "TRUSTED.toml"),       // casse ASCII
        ("trusted.toml", "tru\u{17F}ted.toml"), // ſ
        ("kube.lock", "\u{212A}ube.lock"),      // signe Kelvin
        ("strasse.txt", "stra\u{DF}e.txt"),     // ß / ss
        ("caf\u{E9}.txt", "cafe\u{301}.txt"),   // é NFC / NFD
        ("office.txt", "o\u{FB03}ce.txt"),      // ligature ﬃ
        ("\u{C5}.txt", "\u{212B}.txt"),         // signe angström
        ("\u{3C3}.txt", "\u{3C2}.txt"),         // σ / ς
    ];
    let patterns: Vec<String> = table
        .iter()
        .map(|(zone, _)| format!("\"/{zone}\""))
        .collect();
    let config = read(root, "la-console.toml").replace(
        "patterns = []\n\n[write_limits]",
        &format!("patterns = [{}]\n\n[write_limits]", patterns.join(", ")),
    );
    fs::write(root.join("la-console.toml"), &config).unwrap();
    for (zone, _) in table {
        fs::write(root.join(zone), "ORIGINAL\n").unwrap();
    }
    let mut s = Session::start(root);
    for (zone, variant) in table {
        for cmd in [
            format!("echo x > {variant}"),
            format!("rm {variant}"),
            format!("mv {variant} moved"),
        ] {
            assert_eq!(s.exec(&cmd)["kind"], "denied", "{zone} / {cmd:?}");
        }
    }
    s.close();
    for (zone, _) in table {
        assert_eq!(read(root, zone), "ORIGINAL\n", "{zone}");
    }
}

/// D6b.8 (défaut 12) : les lockfiles, entrées d'install et contexte de
/// construction déclarés dans `trusted.toml` sont protégés dès la lecture
/// du manifeste, approuvé ou non.
#[test]
fn manifest_zones_are_protected_before_approval() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    ensure_config(root);
    fs::write(
        root.join("trusted.toml"),
        "version = 2\n[commands.t]\ndescription = \"t\"\nprogram = \"true\"\n\
         timeout_secs = 5\n[container]\nimage = \"alpine:3.20\"\n\
         lockfiles = [\"web/app.lock\"]\ninputs = [\"/deps.txt\"]\nbuild_context = \"docker\"\n",
    )
    .unwrap();
    let mut s = Session::start(root);
    for cmd in [
        "mkdir -p web && echo x > web/app.lock",
        "echo x > deps.txt",
        "mkdir -p docker && echo x > docker/.dockerignore",
    ] {
        assert_denied(&s.exec(cmd), "protected path");
    }
    s.close();
    assert!(!root.join("web/app.lock").exists());
    assert!(!root.join("deps.txt").exists());
}

#[test]
fn files_are_created_moved_and_removed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut s = Session::start(root);
    assert_ok(&s.exec("mkdir -p src/old && echo one > src/old/a.txt"));
    assert_ok(&s.exec("mv src/old src/new && mv src/new/a.txt src/new/b.txt"));
    assert_eq!(read(root, "src/new/b.txt"), "one\n");
    assert_ok(&s.exec("rm src/new/b.txt && rm src/new"));
    assert!(!root.join("src/new").exists());
    s.close();
}

#[test]
fn quota_comes_from_the_config_and_spans_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    ensure_config(root);
    let config = read(root, "la-console.toml")
        .replace("max_mib_per_request = 16", "max_mib_per_request = 1");
    fs::write(root.join("la-console.toml"), config).unwrap();
    fs::write(root.join("big.txt"), vec![b'x'; 700 * 1024]).unwrap();
    fs::write(root.join("b.txt"), "ORIGINAL\n").unwrap();
    let mut s = Session::start(root);
    let resp = s.exec("cat big.txt > a.txt && cat big.txt > b.txt");
    assert_eq!(resp["kind"], "limit", "{resp}");
    assert!(common::stderr(&resp).contains("write quota"), "{resp}");
    // La première écriture a eu lieu ; la seconde n'a rien touché.
    assert_eq!(fs::metadata(root.join("a.txt")).unwrap().len(), 700 * 1024);
    assert_eq!(read(root, "b.txt"), "ORIGINAL\n");
    // La requête suivante a son propre quota.
    assert_ok(&s.exec("cat big.txt > b.txt"));
    s.close();
}

#[test]
fn escapes_are_denied() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    fs::create_dir(&root).unwrap();
    let mut s = Session::start(&root);
    for cmd in ["echo x > ../out.txt", "echo x | tee ../out.txt"] {
        let resp = s.exec(cmd);
        assert_eq!(resp["kind"], "denied", "{cmd} : {resp}");
    }
    // D5.26 : un chemin de l'hôte hors du repo est relatif à la racine du
    // repo ; ici son dossier parent n'existe pas dans le repo.
    let abs = dir.path().join("abs.txt");
    let resp = s.exec(&format!("echo x > {}", abs.display()));
    assert_eq!(resp["ok"], false, "{resp}");
    s.close();
    assert!(!dir.path().join("out.txt").exists());
    assert!(!abs.exists());
}

/// Démo de sortie (D4.8), partie sans moteur : sur les trois systèmes,
/// l'agent trouve le bug, le lit, le corrige et vérifie sa correction. La
/// relance du test par `trusted` est dans `conteneur.rs`.
#[test]
fn demo_fix_a_red_test_without_engine() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    red_project(root);
    let mut s = Session::start(root);
    let found = s.exec("grep -rn 'return a - b' src");
    assert!(stdout(&found).contains("src/calc.js:2:"), "{found}");
    assert!(stdout(&s.exec("cat test/calc.test.js")).contains("add(2, 3), 5"));
    assert_ok(&s.exec("sed -i 's/return a - b/return a + b/' src/calc.js"));
    let check = s.exec("grep -cF 'return a + b' src/calc.js");
    assert_eq!(stdout(&check), "1\n", "{check}");
    s.close();
    assert_eq!(
        read(root, "src/calc.js"),
        "exports.add = (a, b) => {\n  return a + b;\n};\n"
    );
}
