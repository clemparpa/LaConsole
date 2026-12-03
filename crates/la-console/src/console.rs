use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;

use crate::commands::{check_available, execute, Ctx, ErrorKind, ExecError, Limits};
use crate::parse::Node;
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
        ..Limits::default()
    };
    let ctx = Ctx {
        resolver,
        sensibles,
        limits,
        trusted_help: opts
            .container
            .as_ref()
            .map(|session| Arc::from(session.help())),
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
            Ok(text) => handle_line(text, &ctx, opts.container.as_deref()),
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

fn handle_line(
    line: &str,
    ctx: &Ctx,
    container: Option<&crate::container::session::Session>,
) -> Response {
    match serde_json::from_str::<Request>(line) {
        Ok(req) if req.op == "exec" => {
            let vars = HashMap::new();
            match crate::parse::parse_input(&req.cmd, &vars) {
                Err(err) => denied(err.to_string()),
                Ok(node) => match trusted_request(&node) {
                    Some(Ok(request)) => run_trusted(&request, container),
                    Some(Err(err)) => error_response(err.kind(), err.to_string()),
                    None => match check_available(&node).and_then(|()| execute(&node, ctx)) {
                        Ok(outcome) => Response {
                            ok: outcome.code == 0,
                            code: outcome.code,
                            kind: (outcome.code != 0).then_some(ErrorKind::Fail),
                            stdout: outcome.stdout,
                            stderr: outcome.stderr,
                            truncated: outcome.truncated,
                        },
                        Err(err) => error_response(err.kind(), err.to_string()),
                    },
                },
            }
        }
        Ok(_) => denied("unknown op".to_string()),
        Err(_) => denied("invalid JSON request".to_string()),
    }
}

/// Une demande `trusted <nom> [--arg valeur…]`.
#[derive(Debug, PartialEq, Eq)]
struct TrustedRequest {
    name: String,
    words: Vec<String>,
}

/// `trusted` (D2.2, D2.12, D3.2) : seul sur la ligne, sans pipe, sans
/// redirection, sans `;` ni `&&`, suivi du nom de la commande du manifeste et
/// de ses arguments. `None` si la ligne n'utilise pas `trusted`.
fn trusted_request(node: &Node) -> Option<Result<TrustedRequest, ExecError>> {
    let uses_trusted = crate::parse::all_commands(node)
        .into_iter()
        .any(crate::parse::is_trusted);
    if !uses_trusted {
        return None;
    }
    let Node::Simple(cmd) = node else {
        return Some(Err(ExecError::Denied(
            "trusted doit être lancée seule : pas de pipe, de `;` ni de `&&`".to_string(),
        )));
    };
    if !cmd.redirects.is_empty() {
        return Some(Err(ExecError::Denied(
            "trusted doit être lancée seule : pas de redirection".to_string(),
        )));
    }
    let Some(name) = cmd.argv.get(1) else {
        return Some(Err(ExecError::Denied(
            "trusted <nom> : nom de commande manquant (voir `help trusted`)".to_string(),
        )));
    };
    if let Some(glob) = cmd.argv[1..].iter().find(|arg| arg.glob) {
        return Some(Err(ExecError::Denied(format!(
            "trusted : motif « {} » non accepté, donnez un chemin exact",
            glob.text
        ))));
    }
    Some(Ok(TrustedRequest {
        name: name.text.clone(),
        words: cmd.argv[2..].iter().map(|arg| arg.text.clone()).collect(),
    }))
}

fn run_trusted(
    request: &TrustedRequest,
    container: Option<&crate::container::session::Session>,
) -> Response {
    let Some(session) = container else {
        return denied("trusted indisponible".to_string());
    };
    match session.run(&request.name, &request.words) {
        Ok(outcome) => Response {
            ok: outcome.code == 0,
            code: u16::try_from(outcome.code).unwrap_or(1),
            kind: (outcome.code != 0).then_some(ErrorKind::Exit),
            stdout: outcome.stdout,
            stderr: outcome.stderr,
            truncated: outcome.truncated,
        },
        Err(err) => error_response(err.kind(), err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sort de la ligne : `Some(Err)` si le parseur ou la garde la refuse.
    fn request(cmd: &str) -> Option<Result<String, String>> {
        match crate::parse::parse_input(cmd, &HashMap::new()) {
            Ok(node) => trusted_request(&node).map(|r| {
                r.map(|req| [vec![req.name], req.words].concat().join(" "))
                    .map_err(|e| e.to_string())
            }),
            Err(err) => Some(Err(format!("parseur : {err}"))),
        }
    }

    #[test]
    fn trusted_alone_with_a_name_is_accepted() {
        assert_eq!(request("trusted test"), Some(Ok("test".to_string())));
        assert_eq!(request("trusted 'test'"), Some(Ok("test".to_string())));
        assert_eq!(
            request("trusted test --file 'src/a b.rs' --release"),
            Some(Ok("test --file src/a b.rs --release".to_string()))
        );
        assert_eq!(request("ls"), None);
        assert_eq!(request("cat a | grep trusted"), None);
    }

    #[test]
    fn trusted_in_a_compound_line_is_denied() {
        for cmd in [
            "trusted test | cat",
            "cat a | trusted test",
            "trusted test; ls",
            "ls && trusted test",
            "trusted test > out",
            "trusted test 2>&1",
            "trusted test < a",
        ] {
            let result = request(cmd).unwrap_or_else(|| panic!("{cmd}"));
            let err = result.unwrap_err();
            assert!(
                err.contains("seule") || err.starts_with("parseur"),
                "{cmd}: {err}"
            );
        }
    }

    #[test]
    fn trusted_name_is_required_and_globs_are_denied() {
        assert!(request("trusted")
            .unwrap()
            .unwrap_err()
            .contains("manquant"));
        let err = request("trusted test --file src/*.rs")
            .unwrap()
            .unwrap_err();
        assert!(err.contains("motif"), "{err}");
        // Même entre quotes : la console ne fait aucune expansion pour trusted.
        assert!(request("trusted test --file 'src/*.rs'")
            .unwrap()
            .unwrap_err()
            .contains("motif"));
    }

    #[test]
    fn without_session_trusted_is_denied() {
        let request = TrustedRequest {
            name: "test".to_string(),
            words: Vec::new(),
        };
        let resp = run_trusted(&request, None);
        assert_eq!(
            (resp.ok, resp.code, resp.kind),
            (false, 2, Some(ErrorKind::Denied))
        );
    }

    #[test]
    fn exit_kind_is_serialized() {
        let json = serde_json::to_string(&ErrorKind::Exit).unwrap();
        assert_eq!(json, "\"exit\"");
    }
}
