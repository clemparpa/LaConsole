use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;

use crate::commands::{check_available, execute, Ctx, ErrorKind, Limits};
use crate::resolve::Resolver;

#[derive(Debug, Deserialize)]
pub struct Request {
    pub op: String,
    pub cmd: String,
}

#[derive(Debug, Serialize)]
pub struct Response {
    pub ok: bool,
    pub code: u16,
    /// Structured error classification, present only on failure so successful
    /// responses keep the exact v1 contract.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ErrorKind>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

pub struct Options {
    pub timeout_secs: u64,
    pub max_output_bytes: Option<usize>,
    /// Liste des fichiers sensibles, issue de `la-console.toml`.
    pub sensibles: crate::config::Sensibles,
    /// Zones protégées en écriture (D4.4).
    pub protected: crate::protected::Protected,
    /// Quota d'écriture d'une requête (D4.6).
    pub max_request_write_bytes: u64,
    /// Formats de secrets masqués dans toutes les réponses (D1.9).
    pub secret_formats: crate::mask::SecretFormats,
    /// Session `trusted` v2 (phase 2) ; `None` : `trusted` indisponible.
    pub container: Option<Arc<crate::container::session::Session>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout_secs: crate::commands::DEFAULT_COMMAND_TIMEOUT_SECS,
            max_output_bytes: None,
            sensibles: crate::config::Sensibles::none(),
            protected: crate::protected::Protected::default(),
            max_request_write_bytes: crate::commands::DEFAULT_MAX_REQUEST_WRITE_BYTES,
            secret_formats: crate::mask::SecretFormats::none(),
            container: None,
        }
    }
}

pub fn run<R: BufRead, W: Write>(
    root: &Path,
    opts: &Options,
    mut input: R,
    mut output: W,
) -> std::io::Result<()> {
    let resolver = Resolver::new(root)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string()))?;
    let sensibles = opts.sensibles.clone();
    let limits = Limits {
        command_timeout_secs: opts.timeout_secs,
        max_output_bytes: opts
            .max_output_bytes
            .unwrap_or(crate::sink::DEFAULT_MAX_OUTPUT_BYTES),
        max_request_write_bytes: opts.max_request_write_bytes,
        ..Limits::default()
    };
    let ctx = Ctx {
        resolver,
        sensibles,
        protected: opts.protected.clone(),
        limits,
        trusted: opts.container.clone(),
    };
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        // Une requête non UTF-8 reçoit une réponse d'erreur ; elle n'arrête
        // jamais la console.
        let mut response = match std::str::from_utf8(&line) {
            Ok(text) => handle_line(text, &ctx),
            Err(_) => denied("request is not valid UTF-8".to_string()),
        };
        // Masquage par format (D1.9), sur la réponse complète : sortie
        // normale et messages d'erreur.
        mask_response(&mut response, &opts.secret_formats);
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

fn mask_response(response: &mut Response, formats: &crate::mask::SecretFormats) {
    for text in [&mut response.stdout, &mut response.stderr] {
        if let std::borrow::Cow::Owned(masked) = formats.mask(text) {
            *text = masked;
        }
    }
}

fn error_response(kind: ErrorKind, message: String) -> Response {
    let prefix = match kind {
        ErrorKind::Denied => "denied",
        ErrorKind::Limit => "limit",
        ErrorKind::Fail | ErrorKind::Exit => "fail",
    };
    Response {
        ok: false,
        code: kind.code(),
        kind: Some(kind),
        stdout: String::new(),
        stderr: format!("{prefix}: {message}"),
        truncated: false,
    }
}

fn denied(message: String) -> Response {
    error_response(ErrorKind::Denied, message)
}

fn handle_line(line: &str, ctx: &Ctx) -> Response {
    // D4.7 : après qu'une commande `writes = true` a touché une zone, plus
    // rien n'est lu ni écrit jusqu'au redémarrage par l'humain.
    if let Some(reason) = ctx.trusted.as_ref().and_then(|session| session.locked()) {
        return denied(format!(
            "console verrouillée ({reason}) : l'humain doit vérifier le dépôt, puis \
             relancer la console"
        ));
    }
    match serde_json::from_str::<Request>(line) {
        Ok(req) if req.op == "exec" => {
            let vars = HashMap::new();
            match crate::parse::parse_input(&req.cmd, &vars) {
                Err(err) => denied(err.to_string()),
                Ok(node) => match check_available(&node).and_then(|()| execute(&node, ctx)) {
                    Ok(outcome) => Response {
                        ok: outcome.code == 0,
                        code: outcome.code,
                        kind: match (outcome.code, outcome.exit) {
                            (0, _) => None,
                            (_, true) => Some(ErrorKind::Exit),
                            (_, false) => Some(ErrorKind::Fail),
                        },
                        stdout: outcome.stdout,
                        stderr: outcome.stderr,
                        truncated: outcome.truncated,
                    },
                    Err(err) => error_response(err.kind(), err.to_string()),
                },
            }
        }
        Ok(_) => denied("unknown op".to_string()),
        Err(_) => denied("invalid JSON request".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_console_refuses_every_request() {
        let dir = tempfile::tempdir().unwrap();
        let config = crate::config::Config::parse(crate::config::DEFAULT_CONFIG).unwrap();
        let session = Arc::new(crate::container::session::Session::load(
            dir.path(),
            &config,
            crate::container::engine::Engine::new("/nonexistent/docker"),
            Ok(crate::container::approval::Store::at(
                dir.path().join("cfg"),
            )),
            1024,
        ));
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: Some(session.clone()),
        };
        let line = r#"{"op":"exec","cmd":"echo ok"}"#;
        assert!(handle_line(line, &ctx).ok);
        session.lock("trusted fix : créée : web/.git".to_string());
        session.lock("seconde raison ignorée".to_string());
        for line in [line, r#"{"op":"exec","cmd":"ls"}"#, "pas du json"] {
            let resp = handle_line(line, &ctx);
            assert_eq!(resp.kind, Some(ErrorKind::Denied));
            assert!(
                resp.stderr.contains("console verrouillée"),
                "{}",
                resp.stderr
            );
            assert!(resp.stderr.contains("créée : web/.git"), "{}", resp.stderr);
        }
    }

    #[test]
    fn exit_kind_is_serialized() {
        let json = serde_json::to_string(&ErrorKind::Exit).unwrap();
        assert_eq!(json, "\"exit\"");
    }
}
