//! `trusted <nom> [--arg valeur…]` dans une ligne de la console (décisions
//! D3.2 et D3.3) : seule, en tête de pipe, ou dans une suite `;` / `&&`.
//!
//! La commande tourne dans le conteneur de la session (`container`), avec
//! son propre délai. En tête de pipe, sa sortie est bornée à
//! [`PIPE_MAX_BYTES`] (début et fin gardés) pour que la commande suivante
//! voie le milieu d'une longue sortie. Seules les redirections `2>&1` et
//! vers `/dev/null` sont acceptées.

use super::ErrorKind;
use crate::parse::{Redirect, SimpleCommand};
use crate::sink::{CallerSink, PipeSink, Sink};

use super::{is_dev_null, sink_to_exec, Ctx, ExecError, ExecOutcome, SimpleResult};

/// Borne de la sortie de `trusted` qui entre dans un pipe (D3.3).
pub const PIPE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// Lance `trusted` : `final_output` est vrai quand sa sortie va dans la
/// réponse, faux quand elle entre dans un pipe.
pub(super) fn exec(
    cmd: &SimpleCommand,
    ctx: &Ctx,
    final_output: bool,
) -> Result<SimpleResult, ExecError> {
    let streams = Streams::of(&cmd.redirects)?;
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
    let (stdout, stderr) = streams.apply(done.stdout.into_bytes(), done.stderr);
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

/// Redirections acceptées par `trusted` : `2>&1` (D3.3) et `/dev/null`
/// (D5.3), qui ne lisent ni n'écrivent aucun fichier.
#[derive(Debug, Default, PartialEq, Eq)]
struct Streams {
    err_to_out: bool,
    drop_out: bool,
    drop_err: bool,
}

impl Streams {
    fn of(redirects: &[Redirect]) -> Result<Self, ExecError> {
        let mut streams = Self::default();
        for redirect in redirects {
            match redirect {
                Redirect::ErrToOut => streams.err_to_out = true,
                Redirect::Out { path, .. } if is_dev_null(path) => streams.drop_out = true,
                Redirect::Err { path } if is_dev_null(path) => streams.drop_err = true,
                Redirect::All { path, .. } if is_dev_null(path) => {
                    streams.drop_out = true;
                    streams.drop_err = true;
                }
                _ => {
                    return Err(ExecError::Denied(
                        "trusted : seules les redirections 2>&1 et vers /dev/null sont acceptées"
                            .to_string(),
                    ))
                }
            }
        }
        Ok(streams)
    }

    /// Comme pour les autres commandes, l'ordre des redirections n'est pas
    /// suivi : `>/dev/null 2>&1` jette tout.
    fn apply(&self, mut stdout: Vec<u8>, mut stderr: String) -> (Vec<u8>, String) {
        if self.err_to_out {
            // Les deux flux sont capturés à part : stderr suit stdout.
            stdout.extend_from_slice(stderr.as_bytes());
            stderr.clear();
        }
        if self.drop_out {
            stdout.clear();
        }
        if self.drop_err {
            stderr.clear();
        }
        (stdout, stderr)
    }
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
        assert!(denial("trusted test < /dev/null").contains("2>&1"));
        assert!(denial("trusted test > /dev/nul").contains("2>&1"));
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
            "trusted test 2>/dev/null",
            "trusted test >/dev/null 2>&1",
            "trusted test &>/dev/null",
            "trusted test >>/dev/null",
            "trusted test 2>/dev/null | grep x",
            "echo a && trusted test",
            "trusted test; echo a",
        ] {
            assert_eq!(denial(cmd), "trusted indisponible", "{cmd}");
        }
    }

    #[test]
    fn dev_null_drops_streams_and_2_to_1_merges_them() {
        let parse = |cmd: &str| match crate::parse::parse_input(cmd).unwrap() {
            crate::parse::Node::Simple(cmd) => Streams::of(&cmd.redirects).unwrap(),
            other => panic!("{other:?}"),
        };
        let apply = |cmd: &str| parse(cmd).apply(b"out\n".to_vec(), "err\n".to_string());
        let both = (b"out\n".to_vec(), "err\n".to_string());
        assert_eq!(apply("trusted t"), both);
        assert_eq!(
            apply("trusted t 2>&1"),
            (b"out\nerr\n".to_vec(), String::new())
        );
        assert_eq!(
            apply("trusted t 2>/dev/null"),
            (b"out\n".to_vec(), String::new())
        );
        assert_eq!(
            apply("trusted t >/dev/null"),
            (Vec::new(), "err\n".to_string())
        );
        assert_eq!(
            apply("trusted t >>/dev/null"),
            (Vec::new(), "err\n".to_string())
        );
        for all in ["trusted t &>/dev/null", "trusted t >/dev/null 2>&1"] {
            assert_eq!(apply(all), (Vec::new(), String::new()), "{all}");
        }
    }
}
