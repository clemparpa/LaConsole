//! Moteur de conteneur : la CLI `docker` (décision D2.4), pour Docker
//! Desktop et Rancher Desktop en mode `dockerd (moby)`.
//!
//! La console ne démarre jamais le moteur. Sans moteur, ou moteur arrêté,
//! `trusted` répond `denied` avec un message qui dit quoi faire.

use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::capture::{Captured, HeadTail};

/// Variable qui remplace le programme `docker` (tests, harness).
pub const DOCKER_ENV: &str = "LA_CONSOLE_DOCKER";

/// Délai des appels courts au moteur (vérification, volumes, nettoyage).
pub const SHORT_TIMEOUT: Duration = Duration::from_secs(30);

/// Budget de sortie des appels courts.
const SHORT_OUTPUT_BYTES: usize = 64 * 1024;

const HOW_TO_START: &str = "démarrez Docker Desktop, ou Rancher Desktop en mode \
                            « dockerd (moby) » ; la console ne démarre jamais le moteur";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EngineError {
    #[error(
        "moteur de conteneur introuvable (commande `{0}`) : installez Docker Desktop, \
         ou Rancher Desktop en mode « dockerd (moby) »"
    )]
    Missing(String),
    #[error("moteur de conteneur arrêté ou injoignable : {HOW_TO_START} ({0})")]
    Unreachable(String),
    #[error("le moteur exécute des conteneurs « {0} » : passez-le en conteneurs Linux")]
    NotLinux(String),
    #[error("moteur de conteneur : {0}")]
    Failed(String),
}

/// Fin d'un processus lancé par [`Engine::run`].
#[derive(Debug)]
pub struct Finished {
    /// Code de sortie ; `None` si le processus a été tué par un signal.
    pub code: Option<i32>,
    pub stdout: Captured,
    pub stderr: Captured,
    /// Vrai si le délai a été dépassé (le processus a alors été arrêté).
    pub timed_out: bool,
}

impl Finished {
    pub fn success(&self) -> bool {
        !self.timed_out && self.code == Some(0)
    }

    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout.bytes).into_owned()
    }

    /// Première ligne non vide de stderr, pour les messages d'erreur.
    pub fn stderr_line(&self) -> String {
        String::from_utf8_lossy(&self.stderr.bytes)
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("sans message")
            .to_string()
    }
}

#[derive(Debug, Clone)]
pub struct Engine {
    program: OsString,
}

impl Engine {
    pub fn new(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
        }
    }

    /// `$LA_CONSOLE_DOCKER` s'il est défini, sinon `docker` cherché dans le
    /// `PATH` de la console.
    pub fn from_env() -> Self {
        Self::new(
            std::env::var_os(DOCKER_ENV)
                .filter(|program| !program.is_empty())
                .unwrap_or_else(|| "docker".into()),
        )
    }

    fn shown(&self) -> String {
        PathBuf::from(&self.program).display().to_string()
    }

    /// Vérifie que le moteur répond et exécute des conteneurs Linux.
    pub fn check(&self) -> Result<(), EngineError> {
        let done = self.run(
            &["version", "--format", "{{.Server.Os}}"],
            SHORT_TIMEOUT,
            SHORT_OUTPUT_BYTES,
            None,
            || {},
        )?;
        if done.timed_out {
            return Err(EngineError::Unreachable("pas de réponse".to_string()));
        }
        if !done.success() {
            return Err(EngineError::Unreachable(done.stderr_line()));
        }
        let os = done.stdout_text().trim().to_string();
        if os != "linux" {
            return Err(EngineError::NotLinux(os));
        }
        Ok(())
    }

    /// Appel court au moteur ; échoue si la commande échoue.
    pub fn call(&self, args: &[&str]) -> Result<String, EngineError> {
        let done = self.run(args, SHORT_TIMEOUT, SHORT_OUTPUT_BYTES, None, || {})?;
        if !done.success() {
            return Err(EngineError::Failed(format!(
                "`{}` : {}",
                args.first().copied().unwrap_or_default(),
                if done.timed_out {
                    "pas de réponse".to_string()
                } else {
                    done.stderr_line()
                }
            )));
        }
        Ok(done.stdout_text())
    }

    /// Lance `docker <args>` avec `stdin` en entrée et la sortie affichée
    /// directement dans le terminal de l'humain (`la-console approve`).
    pub fn run_inherit(&self, args: &[String], stdin: &[u8]) -> Result<bool, EngineError> {
        use std::io::Write;
        let mut child = Command::new(&self.program)
            .args(args)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => EngineError::Missing(self.shown()),
                _ => EngineError::Failed(format!("lancement de `{}` : {err}", self.shown())),
            })?;
        let mut pipe = child.stdin.take().expect("stdin demandé");
        let written = pipe.write_all(stdin);
        drop(pipe);
        let status = child
            .wait()
            .map_err(|err| EngineError::Failed(format!("attente du processus : {err}")))?;
        Ok(written.is_ok() && status.success())
    }

    /// Lance `docker <args>`, stdin vide ou `stdin`, lit stdout et stderr en
    /// parallèle avec un budget de `max_output` octets chacun. Au-delà de
    /// `timeout`, appelle `on_timeout` (qui arrête le conteneur) puis tue le
    /// processus.
    pub fn run<S: AsRef<std::ffi::OsStr>>(
        &self,
        args: &[S],
        timeout: Duration,
        max_output: usize,
        stdin: Option<Vec<u8>>,
        on_timeout: impl FnOnce(),
    ) -> Result<Finished, EngineError> {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => EngineError::Missing(self.shown()),
            _ => EngineError::Failed(format!("lancement de `{}` : {err}", self.shown())),
        })?;
        let writer = stdin.map(|bytes| {
            let mut pipe = child.stdin.take().expect("stdin demandé");
            std::thread::spawn(move || {
                use std::io::Write;
                let _ = pipe.write_all(&bytes);
            })
        });
        let stdout = reader(child.stdout.take().expect("stdout demandé"), max_output);
        let stderr = reader(child.stderr.take().expect("stderr demandé"), max_output);
        let (code, timed_out) = wait(&mut child, timeout, on_timeout)?;
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        Ok(Finished {
            code,
            stdout: join(stdout),
            stderr: join(stderr),
            timed_out,
        })
    }
}

fn reader<R: Read + Send + 'static>(pipe: R, max: usize) -> JoinHandle<Captured> {
    std::thread::spawn(move || {
        HeadTail::read_all(pipe, max).unwrap_or_else(|_| HeadTail::new(0).finish())
    })
}

fn join(handle: JoinHandle<Captured>) -> Captured {
    handle.join().unwrap_or_else(|_| HeadTail::new(0).finish())
}

fn wait(
    child: &mut Child,
    timeout: Duration,
    on_timeout: impl FnOnce(),
) -> Result<(Option<i32>, bool), EngineError> {
    let deadline = Instant::now() + timeout;
    let failed = |err: std::io::Error| EngineError::Failed(format!("attente du processus : {err}"));
    loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            return Ok((status.code(), false));
        }
        if Instant::now() >= deadline {
            on_timeout();
            let _ = child.kill();
            let status = child.wait().map_err(failed)?;
            return Ok((status.code(), true));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_engine_is_a_clear_refusal() {
        let engine = Engine::new("/nonexistent/la-console-docker");
        let err = engine.check().unwrap_err();
        assert!(matches!(err, EngineError::Missing(_)));
        let msg = err.to_string();
        assert!(msg.contains("Docker Desktop"), "{msg}");
        assert!(msg.contains("dockerd (moby)"), "{msg}");
    }

    #[test]
    fn from_env_defaults_to_docker() {
        if std::env::var_os(DOCKER_ENV).is_none() {
            assert_eq!(Engine::from_env().program, "docker");
        }
    }

    #[cfg(unix)]
    mod fake {
        use super::*;

        /// Le script est écrit par un processus à part : si ce processus-ci
        /// tenait le fichier ouvert en écriture, un `fork` d'un autre test
        /// pourrait hériter du descripteur, et le lancement échouerait sur
        /// « Text file busy » (ETXTBSY).
        fn script(dir: &tempfile::TempDir, body: &str) -> Engine {
            let path = dir.path().join("docker");
            let status = std::process::Command::new("/bin/sh")
                .args([
                    "-c",
                    "printf '%s' \"$1\" > \"$2\" && chmod 755 \"$2\"",
                    "sh",
                ])
                .arg(format!("#!/bin/sh\n{body}\n"))
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success());
            Engine::new(path)
        }

        #[test]
        fn stopped_engine_is_reported_with_its_message() {
            let dir = tempfile::tempdir().unwrap();
            let engine = script(
                &dir,
                "echo 'Cannot connect to the Docker daemon' >&2; exit 1",
            );
            let err = engine.check().unwrap_err();
            assert_eq!(
                err,
                EngineError::Unreachable("Cannot connect to the Docker daemon".to_string())
            );
            let msg = err.to_string();
            assert!(msg.contains("dockerd (moby)") && msg.contains("ne démarre jamais"));
        }

        #[test]
        fn windows_containers_are_refused() {
            let dir = tempfile::tempdir().unwrap();
            let engine = script(&dir, "echo windows");
            assert_eq!(
                engine.check().unwrap_err(),
                EngineError::NotLinux("windows".to_string())
            );
            let engine = script(&dir, "echo linux");
            engine.check().unwrap();
        }

        #[test]
        fn run_reads_both_streams_and_the_exit_code() {
            let dir = tempfile::tempdir().unwrap();
            let engine = script(
                &dir,
                "cat; echo out; i=0; while [ $i -lt 2000 ]; do echo errerrerrerr >&2; i=$((i+1)); done; exit 7",
            );
            let done = engine
                .run(
                    &["x"],
                    Duration::from_secs(20),
                    1000,
                    Some(b"in\n".to_vec()),
                    || {},
                )
                .unwrap();
            assert_eq!(done.code, Some(7));
            assert!(!done.timed_out && !done.success());
            assert_eq!(done.stdout.bytes, b"in\nout\n");
            assert!(done.stderr.cut > 0);
            assert!(done.stderr.bytes.len() < 1100);
        }

        #[test]
        fn run_stops_at_the_timeout_and_calls_the_hook() {
            let dir = tempfile::tempdir().unwrap();
            let engine = script(&dir, "echo started; exec sleep 30");
            let start = Instant::now();
            let mut hooked = false;
            let done = engine
                .run(&["x"], Duration::from_secs(2), 1000, None, || hooked = true)
                .unwrap();
            assert!(done.timed_out && hooked);
            assert!(start.elapsed() < Duration::from_secs(10));
            assert_eq!(done.stdout.bytes, b"started\n");
        }

        #[test]
        fn call_reports_failures() {
            let dir = tempfile::tempdir().unwrap();
            let engine = script(&dir, "echo boom >&2; exit 2");
            let err = engine.call(&["volume", "ls"]).unwrap_err();
            assert_eq!(err, EngineError::Failed("`volume` : boom".to_string()));
        }
    }
}
