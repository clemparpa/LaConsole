use std::sync::Arc;

use super::{is_available, CommandSpec, Ctx, ExecError, RawOutput, COMMANDS};
use crate::parse::SimpleCommand;
use crate::sink::DiskQuota;

pub(crate) fn run(
    cmd: &SimpleCommand,
    _input: &[u8],
    ctx: &Ctx,
    _quota: &Arc<DiskQuota>,
) -> Result<RawOutput, ExecError> {
    match cmd.argv.get(1) {
        None => Ok(RawOutput {
            code: 0,
            stdout: render_all(ctx).into_bytes(),
            stderr: Vec::new(),
        }),
        Some(arg) if arg.text == "trusted" && !arg.glob && ctx.trusted.is_some() => Ok(RawOutput {
            code: 0,
            stdout: trusted_section(ctx).into_bytes(),
            stderr: Vec::new(),
        }),
        Some(arg) => {
            if arg.glob {
                return Err(ExecError::Fail("help: glob is not allowed".to_string()));
            }
            match COMMANDS.iter().find(|spec| spec.name == arg.text) {
                Some(spec) if !is_available(spec.name, &ctx.limits) => Err(ExecError::Fail(
                    format!("help: commande indisponible: '{}'", arg.text),
                )),
                Some(spec) => Ok(RawOutput {
                    code: 0,
                    stdout: render_one(spec).into_bytes(),
                    stderr: Vec::new(),
                }),
                None => Err(ExecError::Fail(format!(
                    "help: unknown command '{}'",
                    arg.text
                ))),
            }
        }
    }
}

pub(crate) fn render_all(ctx: &Ctx) -> String {
    let mut out = String::from("available commands:\n");
    for spec in COMMANDS
        .iter()
        .filter(|spec| is_available(spec.name, &ctx.limits))
    {
        out.push_str(&format!("  {} - {}\n", spec.name, spec.summary));
        for syntax in spec.syntaxes {
            out.push_str(&format!("    {syntax}\n"));
        }
    }
    out.push_str(WRITING);
    out.push_str(&trusted_section(ctx));
    out
}

/// Section « écriture » de `help` (phase 4).
const WRITING: &str = "\
writing files:
  <cmd> > <path>     replace the file with the output
  <cmd> >> <path>    append the output
  <cmd> 2> <path>    replace the file with the errors
  <cmd> &> <path>    replace the file with output and errors
  <cmd> 2>/dev/null  drop the errors (also >, >>, &>): nothing is written
  cat <<'EOF' > <path>   write the lines that follow, literally, up to a
  line EOF alone (here-document; also | <cmd> or >>)
  each write is atomic: the file is replaced only once the content is complete.
  protected paths are never written: .git, la-console.toml, trusted.toml,
  .la-console/, sensitive files, declared lockfiles and [protected_files].
  a request writes at most the quota of [write_limits] (all files together).
";

/// Section `trusted` (D3.1) : les commandes du manifeste, ou la raison de
/// leur absence ; vide sans session.
fn trusted_section(ctx: &Ctx) -> String {
    ctx.trusted
        .as_ref()
        .map(|session| session.help())
        .unwrap_or_default()
}

fn render_one(spec: &CommandSpec) -> String {
    let mut out = format!("{} - {}\n", spec.name, spec.summary);
    for syntax in spec.syntaxes {
        out.push_str(&format!("  {syntax}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Limits;
    use crate::parse::parse_input;
    use crate::resolve::Resolver;

    /// Session réelle sur un repo sans manifeste : `trusted` indisponible,
    /// avec sa raison.
    fn session(dir: &tempfile::TempDir) -> Arc<crate::container::session::Session> {
        let config = crate::config::Config::parse(crate::config::DEFAULT_CONFIG).unwrap();
        Arc::new(crate::container::session::Session::load(
            dir.path(),
            &config,
            crate::container::engine::Engine::new("/nonexistent/docker"),
            Ok(crate::container::approval::Store::at(
                dir.path().join("cfg"),
            )),
            1024,
        ))
    }

    fn ctx_with(dir: &tempfile::TempDir, with_session: bool) -> Ctx {
        Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: with_session.then(|| session(dir)),
        }
    }

    fn run_with(
        dir: &tempfile::TempDir,
        cmd: &str,
        with_session: bool,
    ) -> Result<RawOutput, ExecError> {
        let ctx = ctx_with(dir, with_session);
        let node = parse_input(cmd).unwrap();
        let crate::parse::Node::Simple(simple) = node else {
            panic!("expected simple command");
        };
        run(&simple, &[], &ctx, &Arc::new(DiskQuota::new(1024)))
    }

    fn run_cmd(dir: &tempfile::TempDir, cmd: &str) -> Result<RawOutput, ExecError> {
        run_with(dir, cmd, false)
    }

    #[test]
    fn registry_entries_are_unique_and_documented() {
        let mut names: Vec<_> = COMMANDS.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), COMMANDS.len(), "duplicate command names");
        for spec in COMMANDS {
            assert!(!spec.name.is_empty());
            assert!(!spec.syntaxes.is_empty(), "{} has no syntax", spec.name);
            assert!(!spec.summary.is_empty(), "{} has no summary", spec.name);
            for syntax in spec.syntaxes {
                assert!(
                    syntax.starts_with(spec.name),
                    "syntax {syntax} of {}",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn help_lists_every_available_command_with_all_syntaxes() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "help").unwrap();
        assert_eq!(out.code, 0);
        let text = String::from_utf8(out.stdout).unwrap();
        for spec in COMMANDS {
            let header = format!("  {} - ", spec.name);
            if !is_available(spec.name, &crate::commands::Limits::default()) {
                assert!(!text.contains(&header), "{} listed", spec.name);
                continue;
            }
            assert!(text.contains(&header), "missing {}", spec.name);
            assert!(text.contains(spec.summary));
            for syntax in spec.syntaxes {
                assert!(text.contains(syntax), "missing syntax {syntax}");
            }
        }
    }

    #[test]
    fn available_commands_are_registered() {
        for name in crate::commands::AVAILABLE_COMMANDS {
            assert!(COMMANDS.iter().any(|spec| spec.name == *name), "{name}");
        }
    }

    /// D5.6 : `http` est disponible, et listé, seulement avec des ports.
    #[test]
    fn http_is_available_only_with_declared_ports() {
        use crate::commands::{check_available, is_available, Limits};
        let none = Limits::default();
        let some = Limits {
            http_ports: vec![3000],
            ..Limits::default()
        };
        assert!(!is_available("http", &none));
        assert!(is_available("http", &some));
        let line = crate::parse::parse_input("echo a; http GET http://localhost:3000/").unwrap();
        let err = check_available(&line, &none).unwrap_err();
        assert!(matches!(err, ExecError::Denied(m) if m.contains("[http] ports")));
        assert!(check_available(&line, &some).is_ok());
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = Ctx {
            resolver: crate::resolve::Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: none,
            trusted: None,
        };
        assert!(!render_all(&ctx).contains("  http - "));
        ctx.limits = some;
        assert!(render_all(&ctx).contains("  http - "));
    }

    #[test]
    fn help_on_unavailable_command_is_a_fail() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "help http").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("commande indisponible")));
    }

    #[test]
    fn help_one_command_shows_only_its_syntaxes() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "help echo").unwrap();
        assert_eq!(out.code, 0);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("echo <text>"));
        assert!(!text.contains("> <path>"));
        assert!(!text.contains("cat <path...>"));
    }

    #[test]
    fn help_unknown_command_is_a_fail() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "help nope").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("unknown command")));
    }

    #[test]
    fn help_shows_the_trusted_section_with_a_session() {
        let dir = tempfile::tempdir().unwrap();
        let section = session(&dir).help();
        assert!(
            section.starts_with("trusted - ") && section.contains("aucun trusted.toml"),
            "{section}"
        );
        let all = run_with(&dir, "help", true).unwrap();
        let text = String::from_utf8(all.stdout).unwrap();
        assert!(text.starts_with("available commands:\n"));
        assert!(text.ends_with(&section), "{text}");
        let one = run_with(&dir, "help trusted", true).unwrap();
        assert_eq!(one.stdout, section.as_bytes());
        assert!(run_cmd(&dir, "help trusted").is_err());
        assert!(!String::from_utf8(run_cmd(&dir, "help").unwrap().stdout)
            .unwrap()
            .contains("trusted - "));
    }
}
