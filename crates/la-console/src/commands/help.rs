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
        Some(arg) if arg.text == "trusted" && !arg.glob && ctx.trusted_help.is_some() => {
            Ok(RawOutput {
                code: 0,
                stdout: ctx.trusted_help.as_deref().unwrap_or_default().into(),
                stderr: Vec::new(),
            })
        }
        Some(arg) => {
            if arg.glob {
                return Err(ExecError::Fail("help: glob is not allowed".to_string()));
            }
            match COMMANDS.iter().find(|spec| spec.name == arg.text) {
                Some(spec) if !is_available(spec.name) => Err(ExecError::Fail(format!(
                    "help: commande indisponible: '{}'",
                    arg.text
                ))),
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
    for spec in COMMANDS.iter().filter(|spec| is_available(spec.name)) {
        out.push_str(&format!("  {} - {}\n", spec.name, spec.summary));
        for syntax in spec.syntaxes {
            out.push_str(&format!("    {syntax}\n"));
        }
    }
    if let Some(trusted) = &ctx.trusted_help {
        out.push_str(trusted);
    }
    out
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
    use std::collections::HashMap;

    fn ctx_with(dir: &tempfile::TempDir, trusted_help: Option<&str>) -> Ctx {
        Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            limits: Limits::default(),
            trusted_help: trusted_help.map(Arc::from),
        }
    }

    fn run_with(
        dir: &tempfile::TempDir,
        cmd: &str,
        trusted_help: Option<&str>,
    ) -> Result<RawOutput, ExecError> {
        let ctx = ctx_with(dir, trusted_help);
        let node = parse_input(cmd, &HashMap::new()).unwrap();
        let crate::parse::Node::Simple(simple) = node else {
            panic!("expected simple command");
        };
        run(&simple, &[], &ctx, &Arc::new(DiskQuota::new(1024)))
    }

    fn run_cmd(dir: &tempfile::TempDir, cmd: &str) -> Result<RawOutput, ExecError> {
        run_with(dir, cmd, None)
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
            if !is_available(spec.name) {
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

    #[test]
    fn help_on_unavailable_command_is_a_fail() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "help tee").unwrap_err();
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
    fn help_shows_the_trusted_section_when_given() {
        let dir = tempfile::tempdir().unwrap();
        let section = "trusted - x\n  trusted test\n    t\n";
        let all = run_with(&dir, "help", Some(section)).unwrap();
        let text = String::from_utf8(all.stdout).unwrap();
        assert!(text.starts_with("available commands:\n"));
        assert!(text.ends_with(section), "{text}");
        let one = run_with(&dir, "help trusted", Some(section)).unwrap();
        assert_eq!(one.stdout, section.as_bytes());
        assert!(run_cmd(&dir, "help trusted").is_err());
        assert!(!String::from_utf8(run_cmd(&dir, "help").unwrap().stdout)
            .unwrap()
            .contains("trusted"));
    }
}
