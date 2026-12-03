//! Outils partagés des tests de bout en bout : une session pilote le binaire
//! `la-console` par le protocole JSON ligne par ligne, comme le ferait un
//! agent.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

pub struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Session {
    /// Lance la console sur `root`, sans autre option. Écrit le
    /// `la-console.toml` de base s'il est absent.
    pub fn start(root: &Path) -> Self {
        Self::start_with(root, &[])
    }

    /// Lance la console sur `root` avec des arguments supplémentaires.
    pub fn start_with(root: &Path, extra: &[&str]) -> Self {
        let mut cmd = console_command(root);
        cmd.args(extra);
        Self::spawn(cmd)
    }

    /// Lance une commande console déjà préparée (environnement compris).
    pub fn spawn(mut cmd: Command) -> Self {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("lancement de la-console");
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
        }
    }

    /// Envoie une ligne brute et lit la réponse JSON.
    pub fn send_raw(&mut self, line: &[u8]) -> serde_json::Value {
        let stdin = self.stdin.as_mut().unwrap();
        stdin.write_all(line).unwrap();
        stdin.write_all(b"\n").unwrap();
        stdin.flush().unwrap();
        let mut out = String::new();
        self.stdout.read_line(&mut out).unwrap();
        assert!(!out.is_empty(), "la console s'est arrêtée");
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("réponse non JSON ({e}): {out}"))
    }

    /// Exécute une commande et renvoie la réponse JSON.
    pub fn exec(&mut self, cmd: &str) -> serde_json::Value {
        let req = serde_json::json!({ "op": "exec", "cmd": cmd });
        self.send_raw(req.to_string().as_bytes())
    }

    /// Envoie une commande sans attendre sa réponse.
    pub fn send_only(&mut self, cmd: &str) {
        let req = serde_json::json!({ "op": "exec", "cmd": cmd });
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
    }

    /// Tue la console net, comme un arrêt brutal.
    pub fn kill(mut self) {
        self.child.kill().unwrap();
        let _ = self.child.wait();
    }

    /// Ferme l'entrée et vérifie que la console se termine proprement.
    pub fn close(mut self) {
        drop(self.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}

/// Raccourcis de lecture d'une réponse.
pub fn stdout(resp: &serde_json::Value) -> &str {
    resp["stdout"].as_str().unwrap()
}

pub fn stderr(resp: &serde_json::Value) -> &str {
    resp["stderr"].as_str().unwrap()
}

pub fn assert_denied(resp: &serde_json::Value, needle: &str) {
    assert_eq!(resp["kind"], "denied", "réponse : {resp}");
    assert_eq!(resp["code"], 2, "réponse : {resp}");
    assert!(
        stderr(resp).contains(needle),
        "stderr ne contient pas « {needle} » : {resp}"
    );
}

/// Écrit le `la-console.toml` de base dans `root` s'il est absent.
pub fn ensure_config(root: &Path) {
    let path = root.join(la_console::config::CONFIG_FILE);
    if !path.exists() {
        std::fs::write(path, la_console::config::DEFAULT_CONFIG).unwrap();
    }
}

/// Lance le binaire avec `args` et attend sa fin.
pub fn run_bin(args: &[&std::ffi::OsStr]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_la-console"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Commande `la-console --root <root>`, avec le `la-console.toml` de base
/// écrit s'il est absent.
pub fn console_command(root: &Path) -> Command {
    ensure_config(root);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_la-console"));
    cmd.arg("--root").arg(root);
    cmd
}

/// Petit projet avec un test rouge : `add` soustrait.
pub fn red_project(root: &Path) {
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("test")).unwrap();
    std::fs::write(
        root.join("src/calc.js"),
        "exports.add = (a, b) => {\n  return a - b;\n};\n",
    )
    .unwrap();
    std::fs::write(
        root.join("test/calc.test.js"),
        "const test = require('node:test');\nconst assert = require('node:assert');\n\
         const { add } = require('../src/calc.js');\n\
         test('add', () => assert.strictEqual(add(2, 3), 5));\n",
    )
    .unwrap();
}
