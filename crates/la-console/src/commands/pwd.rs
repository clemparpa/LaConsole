use super::{Ctx, ExecError, RawOutput};
use crate::parse::SimpleCommand;

/// `pwd`: the agent always works at the root of the repo, which it sees as
/// `/`. Never the path of the host (D5.3).
pub(crate) fn run(
    cmd: &SimpleCommand,
    _input: &[u8],
    _ctx: &Ctx,
    _quota: &std::sync::Arc<crate::sink::DiskQuota>,
) -> Result<RawOutput, ExecError> {
    if let Some(arg) = cmd.argv.get(1) {
        return Err(ExecError::Fail(format!(
            "pwd: unexpected argument '{}': pwd takes none",
            arg.text
        )));
    }
    Ok(RawOutput {
        code: 0,
        stdout: b"/\n".to_vec(),
        stderr: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::{execute, Ctx, ExecError, Limits};
    use crate::parse::parse_input;
    use crate::resolve::Resolver;

    #[test]
    fn pwd_prints_the_root_never_the_host_path() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: None,
        };
        let out = execute(&parse_input("pwd").unwrap(), &ctx).unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "/\n");
        let err = execute(&parse_input("pwd -P").unwrap(), &ctx).unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("takes none")));
    }
}
