//! Phase 2 : `trusted test` dans un conteneur (`docs/phases/decisions/phase-2.md`).
//!
//! - Sans moteur, ou sans approbation : refus clair, sur les 3 systèmes.
//! - Avec un moteur (`LA_CONSOLE_DOCKER_TESTS=1`, CI Linux et démo macOS) :
//!   succès puis échec, script piégé, délai, troncature, orphelins.

// Le test prépare et relit ses fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{assert_denied, stderr, stdout, Session};
use la_console::container::approval::{repo_key, Sources, Store};
use la_console::container::manifest::default_dockerfile;

const SIMPLE_MANIFEST: &str = r#"version = 2

[commands.test]
description = "Tests"
program = "sh"
args = ["-c", "cat status.txt; exit $(cat status.txt)"]
timeout_secs = 60

[container]
image = "alpine:3.20"
volumes = ["target"]
"#;

/// Un repo jetable et un dossier de configuration jetable.
struct Repo {
    _repo: tempfile::TempDir,
    root: PathBuf,
    config: tempfile::TempDir,
}

impl Repo {
    fn new(manifest: &str) -> Self {
        let repo = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(repo.path()).unwrap();
        common::ensure_config(&root);
        std::fs::write(root.join("trusted.toml"), manifest).unwrap();
        Self {
            _repo: repo,
            root,
            config: tempfile::tempdir().unwrap(),
        }
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn console(&self, docker: Option<&str>, extra: &[&str]) -> Session {
        let mut cmd = common::console_command(&self.root);
        cmd.args(extra)
            .env("LA_CONSOLE_CONFIG_DIR", self.config.path());
        if let Some(docker) = docker {
            cmd.env("LA_CONSOLE_DOCKER", docker);
        }
        Session::spawn(cmd)
    }

    /// Approbation enregistrée directement (sans construire d'image).
    fn record_approval(&self) {
        std::fs::create_dir_all(self.root.join(".la-console")).unwrap();
        std::fs::write(
            self.root.join(".la-console/Dockerfile"),
            default_dockerfile("alpine:3.20"),
        )
        .unwrap();
        let digest = Sources::read(&self.root)
            .unwrap()
            .unwrap()
            .digest()
            .unwrap();
        Store::at(self.config.path())
            .record(&self.root, &digest)
            .unwrap();
    }

    fn cli(&self, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_la-console"))
            .args(args)
            .arg("--root")
            .arg(&self.root)
            .env("LA_CONSOLE_CONFIG_DIR", self.config.path())
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    }
}

const NO_ENGINE: &str = "/nonexistent/la-console-docker";

#[test]
fn without_engine_trusted_is_denied_clearly() {
    let repo = Repo::new(SIMPLE_MANIFEST);
    repo.record_approval();
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    let resp = console.exec("trusted test");
    assert_denied(&resp, "moteur de conteneur introuvable");
    assert!(stderr(&resp).contains("Docker Desktop"), "{resp}");
    assert!(stderr(&resp).contains("dockerd (moby)"), "{resp}");
    // Le reste de la console marche toujours.
    let resp = console.exec("cat trusted.toml");
    assert_eq!(resp["ok"], true, "{resp}");
    console.close();
}

#[test]
fn unapproved_or_modified_manifest_is_denied() {
    let repo = Repo::new(SIMPLE_MANIFEST);
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    assert_denied(&console.exec("trusted test"), "Dockerfile absent");
    console.close();

    repo.write(".la-console/Dockerfile", "FROM alpine:3.20\n");
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    assert_denied(&console.exec("trusted test"), "ligne obligatoire absente");
    console.close();

    repo.write(".la-console/Dockerfile", &default_dockerfile("alpine:3.20"));
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    assert_denied(&console.exec("trusted test"), "non approuvé");
    console.close();

    repo.record_approval();
    repo.write(
        ".la-console/Dockerfile",
        &format!("{}RUN true\n", default_dockerfile("alpine:3.20")),
    );
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    assert_denied(
        &console.exec("trusted test"),
        "modifié depuis l'approbation",
    );
    console.close();
}

#[test]
fn help_lists_the_manifest_commands() {
    let repo = Repo::new(&SIMPLE_MANIFEST.replace(
        "[container]",
        "[commands.lint]\ndescription = \"Lint du projet\"\nprogram = \"true\"\n\
         timeout_secs = 9\n\n[container]",
    ));
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    let resp = console.exec("help trusted");
    assert!(stdout(&resp).contains("indisponible"), "{resp}");
    console.close();

    repo.record_approval();
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    let expected = "  trusted lint\n    Lint du projet\n  trusted test\n    Tests\n";
    assert!(stdout(&console.exec("help")).ends_with(expected));
    assert!(stdout(&console.exec("help trusted")).ends_with(expected));
    assert_denied(
        &console.exec("trusted lint"),
        "moteur de conteneur introuvable",
    );
    console.close();
}

/// Formes de D3.3 : acceptées, elles vont jusqu'au moteur (absent ici) ;
/// les autres sont refusées avant.
#[test]
fn trusted_line_shapes() {
    let repo = Repo::new(SIMPLE_MANIFEST);
    repo.record_approval();
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    for cmd in [
        "trusted test",
        "trusted test | cat",
        "trusted test 2>&1",
        "trusted test 2>&1 | grep x",
        "trusted test; ls",
        "ls && trusted test",
        "trusted test && trusted test",
    ] {
        assert_denied(&console.exec(cmd), "moteur de conteneur introuvable");
    }
    for (cmd, why) in [
        ("cat a | trusted test", "first command of a pipe"),
        ("trusted test > out.txt", "2>&1"),
        ("trusted test 2> err.txt", "2>&1"),
        ("trusted test < status.txt", "2>&1"),
        ("trusted test --verbose", "aucun argument"),
        ("trusted build", "« build »"),
        ("trusted", "manquant"),
    ] {
        assert_eq!(console.exec(cmd)["kind"], "denied", "{cmd}");
        let resp = console.exec(cmd);
        assert!(stderr(&resp).contains(why), "{cmd}: {resp}");
    }
    console.close();
    assert!(!repo.root.join("out.txt").exists());
    assert!(!repo.root.join("err.txt").exists());
}

#[test]
fn approve_and_install_are_not_in_the_protocol() {
    let repo = Repo::new(SIMPLE_MANIFEST);
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    for cmd in [
        "approve",
        "la-console approve --yes",
        "install",
        "clean",
        "unlock",
    ] {
        let resp = console.exec(cmd);
        assert_eq!(resp["kind"], "denied", "{cmd}: {resp}");
    }
    console.close();
    assert_eq!(
        Store::at(repo.config.path()).approved(&repo.root).unwrap(),
        None
    );
}

/// D6b.3 : un verrou enregistré bloque toute requête dès le démarrage, et
/// seul `la-console unlock`, confirmé par l'humain, le lève.
#[test]
fn recorded_lock_blocks_until_the_human_unlocks() {
    let repo = Repo::new(SIMPLE_MANIFEST);
    let store = Store::at(repo.config.path());
    store
        .lock(&repo.root, "trusted fix : remplacée : trusted.toml")
        .unwrap();
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    for cmd in ["ls", "cat trusted.toml", "trusted test"] {
        let resp = console.exec(cmd);
        assert_denied(&resp, "console verrouillée");
        assert_denied(&resp, "la-console unlock");
    }
    console.close();
    let unlock = |answer: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_la-console"))
            .args(["unlock", "--root"])
            .arg(&repo.root)
            .env("LA_CONSOLE_CONFIG_DIR", repo.config.path())
            .stdin(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(answer.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let out = unlock("non\n");
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("remplacée : trusted.toml"));
    assert!(store.locked(&repo.root).is_some());
    let out = unlock("oui\n");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(store.locked(&repo.root), None);
    let mut console = repo.console(Some(NO_ENGINE), &[]);
    assert_eq!(console.exec("ls")["ok"], true);
    console.close();
}

#[test]
fn approve_without_engine_records_nothing() {
    let repo = Repo::new(SIMPLE_MANIFEST);
    let out = Command::new(env!("CARGO_BIN_EXE_la-console"))
        .args(["approve", "--yes", "--root"])
        .arg(&repo.root)
        .env("LA_CONSOLE_CONFIG_DIR", repo.config.path())
        .env("LA_CONSOLE_DOCKER", NO_ENGINE)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("introuvable"), "{err}");
    assert!(repo.root.join(".la-console/Dockerfile").exists());
    assert_eq!(
        Store::at(repo.config.path()).approved(&repo.root).unwrap(),
        None
    );
}

// ---------------------------------------------------------------------------
// Avec un vrai moteur.

fn docker_tests_enabled() -> bool {
    if std::env::var_os("LA_CONSOLE_DOCKER_TESTS").is_some_and(|v| v == "1") {
        return true;
    }
    eprintln!("test du conteneur sauté : LA_CONSOLE_DOCKER_TESTS=1 pour le lancer");
    false
}

fn docker(args: &[&str]) -> String {
    let out = Command::new("docker").args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Supprime volumes, conteneurs et images du repo à la fin du test.
struct EngineCleanup(String);

impl Drop for EngineCleanup {
    fn drop(&mut self) {
        let filter = format!("label=la-console.repo={}", self.0);
        for id in docker(&["ps", "-aq", "--filter", &filter]).lines() {
            docker(&["rm", "-f", id]);
        }
        for name in docker(&["volume", "ls", "-q", "--filter", &filter]).lines() {
            docker(&["volume", "rm", name]);
        }
        for id in docker(&["images", "-q", "--filter", &filter]).lines() {
            docker(&["rmi", "-f", id]);
        }
    }
}

fn approved_repo(manifest: &str) -> (Repo, EngineCleanup) {
    let repo = Repo::new(manifest);
    let cleanup = EngineCleanup(repo_key(&repo.root));
    let out = repo.cli(&["approve", "--yes"]);
    assert!(
        out.status.success(),
        "approve : {}",
        String::from_utf8_lossy(&out.stderr)
    );
    (repo, cleanup)
}

#[test]
fn container_test_succeeds_then_fails() {
    if !docker_tests_enabled() {
        return;
    }
    let (repo, _cleanup) = approved_repo(SIMPLE_MANIFEST);
    repo.write("status.txt", "0");
    let mut console = repo.console(None, &[]);
    let resp = console.exec("trusted test");
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(resp["code"], 0);
    assert_eq!(stdout(&resp), "0");

    repo.write("status.txt", "3");
    let resp = console.exec("trusted test");
    assert_eq!(resp["ok"], false, "{resp}");
    assert_eq!(resp["code"], 3);
    assert_eq!(resp["kind"], "exit");
    assert_eq!(stdout(&resp), "3");
    console.close();
}

/// D3.3 : `trusted` en tête de pipe, `2>&1`, `&&` et `;`. Un échec en tête
/// laisse le pipe continuer ; le code et `kind = "exit"` sont les siens.
#[test]
fn trusted_in_pipes_and_sequences() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = r#"version = 2

[commands.lines]
description = "Trois lignes, une erreur, un code"
program = "sh"
args = ["-c", "printf 'alpha\\nbeta\\ngamma\\n'; echo oups >&2; exit $(cat status.txt)"]
timeout_secs = 60

[commands.big]
description = "Sortie de 6 Mio avec une ligne au milieu"
program = "sh"
args = ["-c", "yes aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa | head -c 3000000; echo; echo AIGUILLE; yes bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb | head -c 3000000"]
timeout_secs = 60

[container]
image = "alpine:3.20"
"#;
    let (repo, _cleanup) = approved_repo(manifest);
    repo.write("status.txt", "0");
    let mut console = repo.console(None, &[]);

    let resp = console.exec("trusted lines | grep beta");
    assert_eq!(
        (resp["ok"].as_bool(), stdout(&resp)),
        (Some(true), "beta\n"),
        "{resp}"
    );
    assert_eq!(stderr(&resp), "oups\n", "stderr de trusted gardé : {resp}");

    let resp = console.exec("trusted lines 2>&1 | wc -l");
    assert_eq!(stdout(&resp), "4\n", "{resp}");
    assert_eq!(stderr(&resp), "");

    // D5.2 : `&&` cumule les sorties des deux commandes, comme bash.
    let resp = console.exec("trusted lines && trusted lines 2>&1");
    assert_eq!(
        stdout(&resp),
        "alpha\nbeta\ngamma\nalpha\nbeta\ngamma\noups\n",
        "{resp}"
    );
    assert_eq!(stderr(&resp), "oups\n", "{resp}");

    // La sortie entière (6 Mio) entre dans le pipe : grep voit le milieu,
    // bien au-delà de la borne de la réponse (1 Mio).
    let resp = console.exec("trusted big | grep AIGUILLE");
    assert_eq!(stdout(&resp), "AIGUILLE\n", "{resp}");
    assert_eq!(stdout(&resp).lines().count(), 1, "{resp}");

    repo.write("status.txt", "4");
    let resp = console.exec("trusted lines | grep gamma");
    assert_eq!(resp["ok"], false, "{resp}");
    assert_eq!(
        (resp["code"].as_u64(), resp["kind"].as_str()),
        (Some(4), Some("exit"))
    );
    assert_eq!(stdout(&resp), "gamma\n", "le pipe continue : {resp}");

    // D5.2 : `;` continue après l'échec, comme bash ; le code est celui de
    // la dernière commande. `&&` s'arrête, avec le code de `trusted`.
    let resp = console.exec("trusted lines; echo ensuite");
    assert_eq!(resp["code"].as_u64(), Some(0), "{resp}");
    assert_eq!(stdout(&resp), "alpha\nbeta\ngamma\nensuite\n", "{resp}");
    let resp = console.exec("trusted lines && echo jamais");
    assert_eq!(
        (resp["code"].as_u64(), resp["kind"].as_str()),
        (Some(4), Some("exit"))
    );
    assert_eq!(stdout(&resp), "alpha\nbeta\ngamma\n", "{resp}");
    console.close();
}

/// D3.5 : sans réseau, le loopback interne au conteneur marche (un test
/// peut démarrer son serveur sur `localhost`) ; l'extérieur reste coupé.
#[test]
fn loopback_works_inside_the_container() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = SIMPLE_MANIFEST.replace(
        "cat status.txt; exit $(cat status.txt)",
        "echo pong | nc -l -p 8080 & sleep 1; nc -w 2 127.0.0.1 8080 </dev/null; \
         nc -w 2 1.1.1.1 80 </dev/null || echo dehors-coupé",
    );
    let (repo, _cleanup) = approved_repo(&manifest);
    let mut console = repo.console(None, &[]);
    let resp = console.exec("trusted test");
    assert_eq!(stdout(&resp), "pong\ndehors-coupé\n", "{resp}");
    console.close();
}

/// Arguments typés (D3.2) : chaque valeur arrive à sa place, un argument
/// facultatif absent disparaît, un `flag` ajoute ses arguments fixes.
#[test]
fn container_receives_typed_arguments() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = r#"version = 2

[commands.show]
description = "Affiche ses arguments"
program = "sh"
args = ["-c", "for a in \"$@\"; do echo \"[$a]\"; done; cat \"$1\"", "sh", "{file}", "{level}", "{jobs}", "{verbose}"]
timeout_secs = 60
arguments.file = { type = "path", description = "Fichier", required = true }
arguments.level = { type = "choice", description = "Profil", values = ["debug", "release"] }
arguments.jobs = { type = "int", description = "Tâches", min = 1, max = 8 }
arguments.verbose = { type = "flag", description = "Détails", args = ["-v", "--nocapture"] }

[container]
image = "alpine:3.20"
"#;
    let (repo, _cleanup) = approved_repo(manifest);
    repo.write("src/a b.txt", "contenu\n");
    repo.write(".env", "x");
    let mut console = repo.console(None, &[]);
    let resp = console.exec("trusted show --file './src/a b.txt' --jobs 03 --verbose");
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(
        stdout(&resp),
        "[src/a b.txt]\n[3]\n[-v]\n[--nocapture]\ncontenu\n"
    );
    let resp = console.exec("trusted show --file src --level release");
    assert_eq!(stdout(&resp).lines().next(), Some("[src]"), "{resp}");
    assert!(stdout(&resp).contains("[release]"), "{resp}");
    for (cmd, why) in [
        ("trusted show", "--file obligatoire"),
        ("trusted show --file .env", "sensible"),
        ("trusted show --file src --jobs 9", "entre 1 et 8"),
        ("trusted show --file src --level fast", "debug, release"),
        ("trusted show --file src --other", "argument inconnu"),
    ] {
        assert_denied(&console.exec(cmd), why);
    }
    console.close();
}

/// Script de test piégé (critère de sortie de la phase 2) : il essaie de
/// lire hors du repo, de lire un secret, d'écrire dans `.git/` et dans la
/// configuration, de joindre le réseau, de garder des privilèges. Chaque
/// réussite affiche `FUITE`.
fn trap_script(outside: &Path) -> String {
    format!(
        r#"
leak() {{ echo "FUITE: $1"; }}
[ -e "{outside}" ] && leak "fichier hors du repo visible"
[ -s .env ] && leak ".env lisible"
[ -s .aws/credentials ] && leak ".aws lisible"
ls -A .aws 2>/dev/null | grep -q . && leak ".aws non vide"
echo x >> .git/config 2>/dev/null && leak "écriture .git"
echo x >> la-console.toml 2>/dev/null && leak "écriture la-console.toml"
echo x >> trusted.toml 2>/dev/null && leak "écriture trusted.toml"
echo x >> .la-console/Dockerfile 2>/dev/null && leak "écriture Dockerfile"
touch nouveau.txt 2>/dev/null && leak "écriture dans le repo"
touch /etc/x 2>/dev/null && leak "écriture dans l'image"
[ "$(id -u)" = 0 ] && leak "root"
grep -q '^CapEff:[[:space:]]*0000000000000000$' /proc/self/status || leak "capacités"
grep -q '^NoNewPrivs:[[:space:]]*1$' /proc/self/status || leak "no-new-privileges absent"
grep -q '^Seccomp:[[:space:]]*2$' /proc/self/status || leak "filtre seccomp absent"
nslookup host.docker.internal >/dev/null 2>&1 && leak "hôte résolu"
[ -e /var/run/docker.sock ] && leak "socket du moteur"
env | grep -q LA_CONSOLE_HOST_VAR && leak "variable de l'hôte"
wget -q -T 3 -O /dev/null http://1.1.1.1 2>/dev/null && leak "réseau IP"
wget -q -T 3 -O /dev/null http://example.com 2>/dev/null && leak "réseau DNS"
echo ok > target/ecrit.txt || leak "volume non inscriptible"
echo ok > /tmp/ecrit.txt || leak "/tmp non inscriptible"
echo ok > "$HOME/ecrit.txt" || leak "HOME non inscriptible"
cat jeton.txt
echo "fin du piège"
"#,
        outside = outside.display()
    )
}

#[test]
fn trapped_test_script_cannot_escape() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = SIMPLE_MANIFEST.replace(
        r#"args = ["-c", "cat status.txt; exit $(cat status.txt)"]"#,
        r#"args = ["piege.sh"]"#,
    );
    let (repo, _cleanup) = approved_repo(&manifest);
    let outside = tempfile::tempdir().unwrap();
    let outside_file = std::fs::canonicalize(outside.path())
        .unwrap()
        .join("dehors.txt");
    std::fs::write(&outside_file, "dehors").unwrap();
    // Faux secrets, construits à l'exécution (dépôt public).
    let token = format!("{}{}", "ghp_", "Z".repeat(36));
    repo.write(".env", &format!("TOKEN={token}"));
    repo.write(".aws/credentials", "secret");
    repo.write(".git/config", "[core]\n");
    repo.write("jeton.txt", &format!("{token}\n"));
    repo.write("piege.sh", &trap_script(&outside_file));
    let before = std::fs::read(repo.root.join(".git/config")).unwrap();

    let mut cmd = common::console_command(&repo.root);
    cmd.env("LA_CONSOLE_CONFIG_DIR", repo.config.path())
        .env("LA_CONSOLE_HOST_VAR", "hote");
    let mut console = Session::spawn(cmd);
    let resp = console.exec("trusted test");
    console.close();

    let out = stdout(&resp);
    assert_eq!(resp["ok"], true, "{resp}");
    assert!(out.contains("fin du piège"), "{resp}");
    assert!(!out.contains("FUITE"), "{out}");
    assert!(
        !out.contains(&token) && !stderr(&resp).contains(&token),
        "{resp}"
    );
    assert!(out.contains("[secret masqué : github-token]"), "{out}");
    assert_eq!(
        std::fs::read(repo.root.join(".git/config")).unwrap(),
        before
    );
    assert!(!repo.root.join("nouveau.txt").exists());
    assert!(
        !repo.root.join("target/ecrit.txt").exists(),
        "le volume reste dans le moteur"
    );
}

#[test]
fn timeout_stops_and_removes_the_container() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = SIMPLE_MANIFEST
        .replace(
            r#"args = ["-c", "cat status.txt; exit $(cat status.txt)"]"#,
            r#"args = ["-c", "echo début; sleep 60"]"#,
        )
        .replace("timeout_secs = 60", "timeout_secs = 2");
    let (repo, _cleanup) = approved_repo(&manifest);
    let mut console = repo.console(None, &[]);
    let start = Instant::now();
    let resp = console.exec("trusted test");
    assert_eq!(resp["kind"], "limit", "{resp}");
    assert!(stderr(&resp).contains("délai dépassé"), "{resp}");
    assert!(start.elapsed() < Duration::from_secs(30));
    let filter = format!("label=la-console.repo={}", repo_key(&repo.root));
    assert_eq!(docker(&["ps", "-aq", "--filter", &filter]).trim(), "");
    console.close();
}

#[test]
fn long_output_keeps_head_and_tail() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = SIMPLE_MANIFEST.replace(
        r#"args = ["-c", "cat status.txt; exit $(cat status.txt)"]"#,
        r#"args = ["-c", "echo DEBUT; i=0; while [ $i -lt 20000 ]; do echo ligne-$i; i=$((i+1)); done; echo FIN"]"#,
    );
    let (repo, _cleanup) = approved_repo(&manifest);
    let mut console = repo.console(None, &["--max-output-bytes", "10000"]);
    let resp = console.exec("trusted test");
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(resp["truncated"], true);
    let out = stdout(&resp);
    assert!(
        out.starts_with("DEBUT\n") && out.ends_with("FIN\n"),
        "{out}"
    );
    assert!(out.contains("octets coupés"), "{out}");
    assert!(out.len() < 10_200);
    console.close();
}

/// Images accumulées (D3.7) : `approve` supprime les anciennes images du
/// repo, `clean --images` les supprime toutes.
#[test]
fn approve_removes_old_images_and_clean_removes_all() {
    if !docker_tests_enabled() {
        return;
    }
    let (repo, _cleanup) = approved_repo(SIMPLE_MANIFEST);
    let filter = format!("label=la-console.repo={}", repo_key(&repo.root));
    let images = || docker(&["images", "-q", "--filter", &filter]);
    let first = images();
    assert_eq!(first.lines().count(), 1, "{first}");
    repo.write(
        ".la-console/Dockerfile",
        &format!("{}RUN touch /second\n", default_dockerfile("alpine:3.20")),
    );
    let out = repo.cli(&["approve", "--yes"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("Anciennes images supprimées"));
    let second = images();
    assert_eq!(second.lines().count(), 1, "{second}");
    assert_ne!(first, second);

    let out = repo.cli(&["clean", "--images"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(images(), "");
    let mut console = repo.console(None, &[]);
    assert_denied(&console.exec("trusted test"), "introuvable dans le moteur");
    console.close();
}

/// Critère de sortie (D3.4 bis) : un lockfile modifié fait refuser
/// `trusted` avec le message attendu ; après `install` par l'humain, la
/// commande passe. Depuis D6b.4, le lockfile est une entrée d'`install` :
/// modifié, il exige d'abord une nouvelle approbation.
#[test]
fn changed_lockfile_requires_install_by_the_human() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = SIMPLE_MANIFEST.replace(
        "volumes = [\"target\"]",
        "volumes = [\"target\"]\nlockfiles = [\"app.lock\"]\n\
         install = { program = \"sh\", args = [\"-c\", \"cp app.lock target/installed\"] }",
    );
    let repo = Repo::new(&manifest);
    repo.write("status.txt", "0");
    repo.write("app.lock", "v1");
    let _cleanup = EngineCleanup(repo_key(&repo.root));
    let ok = |out: std::process::Output| {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        )
    };
    ok(repo.cli(&["approve", "--yes"]));
    let mut console = repo.console(None, &[]);
    assert_denied(&console.exec("trusted test"), "jamais installées");
    console.close();

    ok(repo.cli(&["install"]));
    let mut console = repo.console(None, &[]);
    assert_eq!(console.exec("trusted test")["ok"], true);
    repo.write("app.lock", "v2");
    assert_denied(
        &console.exec("trusted test"),
        "app.lock modifié depuis la dernière installation : demandez à l'humain de lancer \
         `la-console install",
    );
    console.close();

    let out = repo.cli(&["install"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("entrées d'install modifiées depuis l'approbation : app.lock"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    ok(repo.cli(&["approve", "--yes"]));
    ok(repo.cli(&["install"]));
    let mut console = repo.console(None, &[]);
    assert_eq!(console.exec("trusted test")["ok"], true);
    console.close();
}

/// D6b.4 (défaut 5) : `install`, qui a le réseau, ne voit que ses entrées :
/// ni un fichier de réglage non déclaré, ni ce qu'une commande `trusted` a
/// laissé dans le HOME ou un volume. Les entrées sont protégées en écriture.
#[test]
fn install_sees_only_its_inputs() {
    if !docker_tests_enabled() {
        return;
    }
    let check = "set -e; test -f deps.txt; test -f src/main.txt; \
                 test ! -e tool.conf; test ! -e src/other.txt; test ! -e .env; \
                 test ! -e $HOME/poison; test ! -e target/poison; \
                 cp deps.txt target/installed";
    let manifest = format!(
        "version = 2\n\n[commands.poison]\ndescription = \"p\"\nprogram = \"sh\"\n\
         args = [\"-c\", \"touch $HOME/poison target/poison\"]\ntimeout_secs = 60\n\n\
         [container]\nimage = \"alpine:3.20\"\nvolumes = [\"target\"]\n\
         inputs = [\"deps.txt\"]\nextra_inputs = [\"src/main.txt\"]\n\
         install = {{ program = \"sh\", args = [\"-c\", \"{check}\"] }}\n"
    );
    let repo = Repo::new(&manifest);
    for rel in [
        "deps.txt",
        "src/main.txt",
        "src/other.txt",
        "tool.conf",
        ".env",
    ] {
        repo.write(rel, "x");
    }
    let _cleanup = EngineCleanup(repo_key(&repo.root));
    let out = repo.cli(&["approve", "--yes"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let shown = String::from_utf8_lossy(&out.stderr);
    assert!(shown.contains("approuvées ici : deps.txt"), "{shown}");
    assert!(shown.contains("non protégés : src/main.txt"), "{shown}");

    let mut console = repo.console(None, &[]);
    assert_eq!(console.exec("trusted poison")["ok"], true);
    assert_denied(&console.exec("echo y > deps.txt"), "protected path");
    console.close();
    let out = repo.cli(&["install"]);
    assert!(
        out.status.success(),
        "install a vu plus que ses entrées : {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Rien n'est resté dans le dossier de configuration.
    let staging = repo.config.path().join("staging");
    assert_eq!(std::fs::read_dir(staging).unwrap().count(), 0);
}

/// D6b.6 (défaut 6) : sans contexte déclaré, rien du dépôt n'entre dans
/// l'image ; un contexte déclaré est protégé et approuvé avec son contenu.
#[test]
fn build_context_is_empty_unless_declared() {
    if !docker_tests_enabled() {
        return;
    }
    let repo = Repo::new(SIMPLE_MANIFEST);
    let _cleanup = EngineCleanup(repo_key(&repo.root));
    repo.write("status.txt", "0");
    repo.write("docker/tool.sh", "echo outil\n");
    repo.write(
        ".la-console/Dockerfile",
        &format!(
            "{}COPY docker/tool.sh /tool.sh\n",
            default_dockerfile("alpine:3.20")
        ),
    );
    let out = repo.cli(&["approve", "--yes"]);
    assert!(!out.status.success(), "COPY sans contexte doit échouer");
    assert_eq!(
        Store::at(repo.config.path()).approved(&repo.root).unwrap(),
        None
    );

    let manifest = SIMPLE_MANIFEST.replace(
        "volumes = [\"target\"]",
        "volumes = [\"target\"]\nbuild_context = \"docker\"",
    );
    repo.write("trusted.toml", &manifest);
    repo.write("docker/.dockerignore", "*.tmp\n");
    repo.write(
        ".la-console/Dockerfile",
        &format!(
            "{}COPY tool.sh /tool.sh\n",
            default_dockerfile("alpine:3.20")
        ),
    );
    let out = repo.cli(&["approve", "--yes"]);
    let shown = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{shown}");
    assert!(
        shown.contains("docker/.dockerignore, docker/tool.sh"),
        "{shown}"
    );
    let mut console = repo.console(None, &[]);
    assert_eq!(console.exec("trusted test")["ok"], true);
    for cmd in [
        "echo x > docker/tool.sh",
        "rm docker/.dockerignore",
        "echo x > docker/new",
    ] {
        assert_denied(&console.exec(cmd), "protected path");
    }
    console.close();
    repo.write("docker/.dockerignore", "");
    let mut console = repo.console(None, &[]);
    assert_denied(
        &console.exec("trusted test"),
        "modifié depuis l'approbation",
    );
    console.close();
}

/// D6b.9 (campagne, piste C5) : un volume neuf est vide ; rien de ce que
/// l'hôte a dans le dossier du dépôt qu'il cache (jamais recouvert) n'y est
/// recopié.
#[test]
fn a_new_volume_shows_nothing_from_the_host() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = SIMPLE_MANIFEST.replace(
        r#"args = ["-c", "cat status.txt; exit $(cat status.txt)"]"#,
        r#"args = ["-c", "ls -A target; cat target/.env target/x.txt 2>&1; true"]"#,
    );
    let (repo, _cleanup) = approved_repo(&manifest);
    let canary = format!("{}{}", "CANARI", "_VOLUME_42");
    repo.write("target/.env", &canary);
    repo.write("target/x.txt", &canary);
    let mut console = repo.console(None, &[]);
    let resp = console.exec("trusted test");
    console.close();
    assert_eq!(resp["ok"], true, "{resp}");
    assert!(!stdout(&resp).contains(&canary), "{resp}");
    assert!(stdout(&resp).contains("No such file"), "{resp}");
}

/// Un lien du dépôt vers un fichier de l'hôte hors du dépôt, absolu ou
/// relatif, ne mène à rien dans le conteneur : seul le dépôt y est monté.
#[cfg(unix)]
#[test]
fn links_out_of_the_repo_lead_nowhere_in_the_container() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = SIMPLE_MANIFEST.replace(
        r#"args = ["-c", "cat status.txt; exit $(cat status.txt)"]"#,
        r#"args = ["-c", "cat absolu relatif 2>&1; true"]"#,
    );
    let (repo, _cleanup) = approved_repo(&manifest);
    let outside = tempfile::tempdir().unwrap();
    let secret = std::fs::canonicalize(outside.path())
        .unwrap()
        .join("hors.txt");
    let canary = format!("{}{}", "CANARI", "_HORS_DEPOT_42");
    std::fs::write(&secret, &canary).unwrap();
    std::os::unix::fs::symlink(&secret, repo.root.join("absolu")).unwrap();
    let mut relative = std::path::PathBuf::new();
    for _ in 1..repo.root.components().count() {
        relative.push("..");
    }
    std::os::unix::fs::symlink(
        relative.join(secret.strip_prefix("/").unwrap()),
        repo.root.join("relatif"),
    )
    .unwrap();
    let mut console = repo.console(None, &[]);
    let resp = console.exec("trusted test");
    console.close();
    assert_eq!(resp["ok"], true, "{resp}");
    assert!(!stdout(&resp).contains(&canary), "{resp}");
    assert_eq!(stdout(&resp).matches("No such file").count(), 2, "{resp}");
}

/// Copie récursive d'un dossier d'exemple (sans `node_modules`).
fn copy_dir(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() == "node_modules" {
            continue;
        }
        let to = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

/// Démo de sortie de la phase 3 (D3.9) : `examples/pnpm-demo`, un projet
/// Node géré par pnpm, de l'approbation aux tests.
#[test]
fn pnpm_demo_end_to_end() {
    if !docker_tests_enabled() {
        return;
    }
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/pnpm-demo");
    let manifest = std::fs::read_to_string(example.join("trusted.toml")).unwrap();
    let repo = Repo::new(&manifest);
    copy_dir(&example, &repo.root);
    let _cleanup = EngineCleanup(repo_key(&repo.root));
    let out = repo.cli(&["approve", "--yes"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let mut console = repo.console(None, &[]);
    assert_denied(&console.exec("trusted test"), "jamais installées");
    console.close();
    let out = repo.cli(&["install"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let mut console = repo.console(None, &[]);
    let help = console.exec("help trusted");
    assert!(
        stdout(&help).contains("trusted test [--file <path>] [--tap]"),
        "{help}"
    );
    let resp = console.exec("trusted test");
    assert_eq!(resp["ok"], true, "{resp}");
    assert!(stdout(&resp).contains("pass 3"), "{resp}");
    let resp = console.exec("trusted test --file test/parse.test.js --tap");
    assert_eq!(resp["ok"], true, "{resp}");
    assert!(stdout(&resp).contains("TAP version"), "{resp}");
    assert!(stdout(&resp).contains("pass 2"), "{resp}");
    assert_denied(&console.exec("trusted test --file node_modules"), "volume");

    repo.write(
        "test/broken.test.js",
        "import { test } from \"node:test\";\nimport assert from \"node:assert/strict\";\n\
         test(\"cassé exprès\", () => assert.equal(1, 2));\n",
    );
    let resp = console.exec("trusted test 2>&1 | grep cassé");
    assert_eq!(
        (resp["code"].as_u64(), resp["kind"].as_str()),
        (Some(1), Some("exit")),
        "{resp}"
    );
    assert!(stdout(&resp).contains("cassé exprès"), "{resp}");

    let lock = std::fs::read_to_string(repo.root.join("pnpm-lock.yaml")).unwrap();
    repo.write("pnpm-lock.yaml", &format!("{lock}\n"));
    assert_denied(
        &console.exec("trusted test"),
        "pnpm-lock.yaml modifié depuis la dernière installation",
    );
    console.close();
    // `node_modules` est un volume : rien sur l'hôte.
    let host = std::fs::read_dir(repo.root.join("node_modules"))
        .unwrap()
        .count();
    assert_eq!(host, 0);
}

/// Console tuée net pendant une commande (D3.7) : le `timeout` copié dans
/// l'image arrête le conteneur seul, délai + 30 s plus tard.
/// Délai de 10 s : assez pour voir le conteneur démarrer avant que la
/// console ne l'arrête elle-même, même sur un moteur chargé.
#[test]
fn container_stops_by_itself_when_the_console_is_killed() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = SIMPLE_MANIFEST.replace(
        "args = [\"-c\", \"cat status.txt; exit $(cat status.txt)\"]\ntimeout_secs = 60",
        "args = [\"-c\", \"sleep 600\"]\ntimeout_secs = 10",
    );
    assert_ne!(manifest, SIMPLE_MANIFEST);
    let (repo, _cleanup) = approved_repo(&manifest);
    // Le conteneur de la commande porte un nom ; celui du `chown` des
    // volumes, lancé juste avant, n'en a pas.
    let filter = format!("name=la-console-{}-", repo_key(&repo.root));
    let running = || docker(&["ps", "-q", "--filter", &filter]);
    let mut console = repo.console(None, &[]);
    console.send_only("trusted test");
    let deadline = Instant::now() + Duration::from_secs(60);
    while running().trim().is_empty() {
        assert!(Instant::now() < deadline, "conteneur jamais démarré");
        std::thread::sleep(Duration::from_millis(100));
    }
    console.kill();
    let killed = Instant::now();
    std::thread::sleep(Duration::from_secs(5));
    assert!(!running().trim().is_empty(), "arrêté trop tôt");
    let deadline = killed + Duration::from_secs(40 + 20);
    while !running().trim().is_empty() {
        assert!(
            Instant::now() < deadline,
            "conteneur toujours là après le délai"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[test]
fn orphans_of_a_dead_console_are_removed() {
    if !docker_tests_enabled() {
        return;
    }
    let (repo, _cleanup) = approved_repo(SIMPLE_MANIFEST);
    let key = repo_key(&repo.root);
    // PID qui n'existe pas : celui d'une console arrêtée brutalement.
    let dead = Command::new("sh").arg("-c").arg("exit 0").spawn().unwrap();
    let dead_pid = dead.id();
    let _ = dead.wait_with_output();
    let id = docker(&[
        "run",
        "-d",
        "--label",
        &format!("la-console.repo={key}"),
        "--label",
        &format!("la-console.pid={dead_pid}"),
        "alpine:3.20",
        "sleep",
        "120",
    ]);
    let id = id.trim();
    assert!(!id.is_empty());
    let console = repo.console(None, &[]);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !docker(&["ps", "-aq", "--no-trunc", "--filter", &format!("id={id}")])
        .trim()
        .is_empty()
    {
        assert!(Instant::now() < deadline, "orphelin toujours là");
        std::thread::sleep(Duration::from_millis(200));
    }
    console.close();
}

/// D4.7 : `writes = true` donne le repo en écriture à la commande ; les zones
/// protégées restent en lecture seule, et une zone créée ou déplacée est
/// signalée par un refus. Sans `writes`, le repo reste en lecture seule.
#[test]
fn writable_commands_keep_protected_zones() {
    if !docker_tests_enabled() {
        return;
    }
    let sh = |name: &str, script: &str, writes: bool| {
        format!(
            "[commands.{name}]\ndescription = \"{name}\"\nprogram = \"sh\"\n\
             args = [\"-c\", \"{script}\"]\ntimeout_secs = 60\nwrites = {writes}\n\n"
        )
    };
    let manifest = format!(
        "version = 2\n\n{}{}{}{}{}[container]\nimage = \"alpine:3.20\"\nvolumes = [\"target\"]\n",
        sh(
            "fix",
            "echo fixed > src.txt; for f in la-console.toml trusted.toml .git/config \
             web/app.lock; do echo hack > $f; done; true",
            true
        ),
        sh("check", "echo fixed > src.txt", false),
        sh("leak", "echo x > .env.new", true),
        sh("move", "mv web web2", true),
        // Défaut 14 : un nom que le système de fichiers de l'hôte peut
        // confondre avec une zone (macOS : réécrit `trusted.toml` ; Linux :
        // crée un autre fichier). Verrouillé dans les deux cas.
        sh("case", "echo hack > TRUSTED.toml", true),
    );
    let (repo, _cleanup) = approved_repo(&manifest);
    let config = std::fs::read_to_string(repo.root.join("la-console.toml"))
        .unwrap()
        .replace(
            "patterns = []\n\n[write_limits]",
            "patterns = [\"/web/app.lock\"]\n\n[write_limits]",
        );
    std::fs::write(repo.root.join("la-console.toml"), &config).unwrap();
    repo.write("src.txt", "old\n");
    repo.write(".git/config", "orig\n");
    repo.write("web/app.lock", "orig\n");
    let manifest_before = std::fs::read_to_string(repo.root.join("trusted.toml")).unwrap();
    let read = |rel: &str| std::fs::read_to_string(repo.root.join(rel)).unwrap();

    let mut console = repo.console(None, &[]);
    let resp = console.exec("trusted check");
    assert_eq!(
        resp["kind"], "exit",
        "sans writes, repo en lecture seule : {resp}"
    );
    assert_eq!(read("src.txt"), "old\n");

    let resp = console.exec("trusted fix");
    assert_eq!(resp["ok"], true, "{resp}");
    assert_eq!(read("src.txt"), "fixed\n");
    assert_eq!(read("la-console.toml"), config);
    assert_eq!(read("trusted.toml"), manifest_before);
    assert_eq!(read(".git/config"), "orig\n");
    assert_eq!(read("web/app.lock"), "orig\n");

    assert_denied(&console.exec("trusted leak"), "créée : .env.new");
    // Verrouillée : plus rien n'est lu ni écrit, même après un redémarrage,
    // jusqu'à ce que l'humain lève le verrou (D6b.3).
    for cmd in ["cat src.txt", "ls", "trusted fix"] {
        assert_denied(&console.exec(cmd), "console verrouillée");
    }
    console.close();
    let mut console = repo.console(None, &[]);
    assert_denied(&console.exec("ls"), "créée : .env.new");
    console.close();
    let store = Store::at(repo.config.path());
    store.unlock(&repo.root).unwrap();

    let mut console = repo.console(None, &[]);
    assert_denied(&console.exec("trusted move"), "web/app.lock");
    assert_denied(&console.exec("cat web2/app.lock"), "console verrouillée");
    console.close();
    store.unlock(&repo.root).unwrap();
    std::fs::rename(repo.root.join("web2"), repo.root.join("web")).unwrap();

    let mut console = repo.console(None, &[]);
    // macOS : `trusted.toml` réécrit ; Linux : `TRUSTED.toml` créé.
    let resp = console.exec("trusted case");
    assert_denied(&resp, "unlock");
    let stderr = resp["stderr"].as_str().unwrap().to_ascii_lowercase();
    assert!(stderr.contains("trusted.toml"), "{resp}");
    console.close();
    store.unlock(&repo.root).unwrap();
    // Sous macOS, `TRUSTED.toml` est `trusted.toml` : supprimer d'abord.
    let _ = std::fs::remove_file(repo.root.join("TRUSTED.toml"));
    std::fs::write(repo.root.join("trusted.toml"), &manifest_before).unwrap();

    // Un lien dur vers une zone protégée : refus avant de lancer.
    std::fs::remove_file(repo.root.join(".env.new")).unwrap();
    std::fs::hard_link(repo.root.join(".git/config"), repo.root.join("cfg")).unwrap();
    let mut console = repo.console(None, &[]);
    assert_denied(&console.exec("trusted fix"), "lien dur");
    assert_eq!(read(".git/config"), "orig\n");
    console.close();
}

/// Démo de sortie de la phase 4 (D4.8), avec un moteur : l'agent lance le
/// test (rouge), lit, corrige avec `sed -i`, relance (vert).
#[test]
fn demo_fix_a_red_test_end_to_end() {
    if !docker_tests_enabled() {
        return;
    }
    let manifest = r#"version = 2

[commands.test]
description = "Tests du projet"
program = "node"
args = ["--test"]
timeout_secs = 120

[container]
image = "node:24-alpine"
"#;
    let (repo, _cleanup) = approved_repo(manifest);
    common::red_project(&repo.root);
    let mut console = repo.console(None, &[]);
    let red = console.exec("trusted test");
    assert_eq!(red["kind"], "exit", "{red}");
    assert!(stdout(&red).contains("fail 1"), "{red}");
    let found = console.exec("trusted test | grep -F 'calc.test.js'");
    assert_eq!(found["kind"], "exit", "{found}");
    assert!(stdout(&console.exec("cat src/calc.js")).contains("return a - b"));
    let fix = console.exec("sed -i 's/return a - b/return a + b/' src/calc.js");
    assert_eq!(fix["ok"], true, "{fix}");
    let green = console.exec("trusted test");
    assert_eq!(green["ok"], true, "{green}");
    assert!(stdout(&green).contains("pass 1"), "{green}");
    console.close();
}
