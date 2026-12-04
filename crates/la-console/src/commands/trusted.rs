//! `trusted <nom> [--arg valeur…]` dans une ligne de la console (décisions
//! D3.2 et D3.3) : seule, en tête de pipe, ou dans une suite `;` / `&&`.
//!
//! La commande tourne dans le conteneur de la session (`container`), avec
//! son propre délai. En tête de pipe, sa sortie est bornée à
//! [`PIPE_MAX_BYTES`] (début et fin gardés) pour que la commande suivante
//! voie le milieu d'une longue sortie. Seule la redirection `2>&1` est
//! acceptée.

use super::ErrorKind;
use crate::parse::{Redirect, SimpleCommand};
use crate::sink::{CallerSink, PipeSink, Sink};

use super::{sink_to_exec, Ctx, ExecError, ExecOutcome, SimpleResult};

/// Borne de la sortie de `trusted` qui entre dans un pipe (D3.3).
pub const PIPE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Lance `trusted` : `final_output` est vrai quand sa sortie va dans la
/// réponse, faux quand elle entre dans un pipe.
pub(super) fn exec(
    cmd: &SimpleCommand,
    ctx: &Ctx,
    final_output: bool,
) -> Result<SimpleResult, ExecError> {
    let mut err_to_out = false;
    for redirect in &cmd.redirects {
        match redirect {
            Redirect::ErrToOut => err_to_out = true,
            _ => {
                return Err(ExecError::Denied(
                    "trusted : seule la redirection 2>&1 est acceptée".to_string(),
                ))
            }
        }
    }
    let Some(name) = cmd.argv.get(1) else {
        return Err(ExecError::Denied(
            "trusted <nom> : nom de commande manquant (voir `help trusted`)".to_string(),
        ));
    };
    if let Some(glob) = cmd.argv[1..].iter().find(|arg| arg.glob) {
        return Err(ExecError::Denied(format!(
            "trusted : motif « {} » non accepté, donnez un chemin exact",
            glob.text
        )));
    }
    let Some(session) = ctx.trusted.as_deref() else {
        return Err(ExecError::Denied("trusted indisponible".to_string()));
    };
    let words: Vec<String> = cmd.argv[2..].iter().map(|arg| arg.text.clone()).collect();
    let max = if final_output {
        ctx.limits.max_output_bytes
    } else {
        PIPE_MAX_BYTES
    };
    let done = session.run(&name.text, &words, max)?;
    let mut stdout = done.stdout.into_bytes();
    let mut stderr = done.stderr;
    if err_to_out {
        // Les deux flux sont capturés à part : stderr suit stdout.
        stdout.extend_from_slice(stderr.as_bytes());
        stderr.clear();
    }
    let mut truncated = done.truncated;
    let (text, pipe_data) = if final_output {
        let mut sink = CallerSink::new(ctx.limits.max_output_bytes);
        sink.write(&stdout).map_err(sink_to_exec)?;
        let (text, cut) = sink.finish();
        truncated |= cut;
        (text, Vec::new())
    } else {
        let mut sink = PipeSink::new(PIPE_MAX_BYTES);
        sink.write(&stdout).map_err(sink_to_exec)?;
        let (bytes, cut) = sink.finish();
        truncated |= cut;
        (String::new(), bytes)
    };
    let code = u16::try_from(done.code).unwrap_or(1);
    Ok(SimpleResult {
        outcome: ExecOutcome {
            code,
            stdout: text,
            stderr,
            truncated,
            kind: (code != 0).then_some(ErrorKind::Exit),
        },
        pipe_data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{execute, Limits};
    use crate::resolve::Resolver;

    fn ctx(dir: &tempfile::TempDir) -> Ctx {
        Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: None,
        }
    }

    fn run(cmd: &str) -> Result<ExecOutcome, ExecError> {
        let dir = tempfile::tempdir().unwrap();
        let node = crate::parse::parse_input(cmd).unwrap();
        execute(&node, &ctx(&dir))
    }

    fn denial(cmd: &str) -> String {
        match run(cmd) {
            Err(ExecError::Denied(message)) => message,
            // Ligne enchaînée (D5.2) : le refus arrive dans la réponse.
            Ok(out) if out.kind == Some(ErrorKind::Denied) => out
                .stderr
                .lines()
                .last()
                .and_then(|line| line.strip_prefix("denied: "))
                .unwrap_or_default()
                .to_string(),
            other => panic!("{cmd} : refus attendu, reçu {other:?}"),
        }
    }

    #[test]
    fn shape_is_checked_before_the_session() {
        assert!(denial("trusted").contains("manquant"));
        assert!(denial("trusted test < a").contains("2>&1"));
        assert!(denial("trusted test 2> err").contains("2>&1"));
        assert!(denial("trusted test --file src/*.rs").contains("motif"));
        // D5.1 : entre quotes, un chemin littéral, contrôlé comme les autres.
        assert!(!denial("trusted test --file 'src/*.rs'").contains("motif"));
    }

    #[test]
    fn without_session_every_accepted_form_is_denied() {
        for cmd in [
            "trusted test",
            "trusted test --file a",
            "trusted test 2>&1",
            "trusted test | cat",
            "trusted test 2>&1 | grep x",
            "echo a && trusted test",
            "trusted test; echo a",
        ] {
            assert_eq!(denial(cmd), "trusted indisponible", "{cmd}");
        }
    }
}
