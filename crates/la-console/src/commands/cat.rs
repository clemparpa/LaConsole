use super::stream::unsupported_opt;
use super::{collect_paths, read_bounded, Ctx, ExecError, RawOutput};
use crate::parse::{Arg, SimpleCommand};

/// `cat [-n] [path...]`. `-n` (`--number`) numbers every output line like
/// GNU cat: number right-aligned on 6 columns, a tab, then the line; the
/// numbering runs on across files.
pub(crate) fn run(
    cmd: &SimpleCommand,
    input: &[u8],
    ctx: &Ctx,
    _quota: &std::sync::Arc<crate::sink::DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let mut number = false;
    let mut operands: Vec<&Arg> = Vec::new();
    let mut opts_done = false;
    for arg in &cmd.argv[1..] {
        let text = arg.text.as_str();
        if opts_done || !text.starts_with('-') || text == "-" {
            operands.push(arg);
        } else if text == "--" {
            opts_done = true;
        } else if text == "--number" || text == "-n" {
            number = true;
        } else {
            return Err(unsupported_opt("cat", text));
        }
    }
    let paths = collect_paths(ctx, operands)?;

    let mut stdout = Vec::new();
    let mut stderr = paths.notice("cat");
    let mut code = u16::from(paths.has_unmatched());
    if paths.reads_input() {
        stdout.extend_from_slice(input);
    }
    for path in &paths.list {
        match read_bounded(ctx, path) {
            Ok(bytes) => stdout.extend_from_slice(&bytes),
            Err(ExecError::Denied(msg)) => return Err(ExecError::Denied(msg)),
            Err(ExecError::Limit(msg)) => return Err(ExecError::Limit(msg)),
            Err(ExecError::Fail(msg)) => {
                code = 1;
                stderr.extend_from_slice(format!("cat: {msg}\n").as_bytes());
            }
        }
    }
    if number {
        stdout = number_lines(&stdout);
    }
    Ok(RawOutput {
        code,
        stdout,
        stderr,
    })
}

/// Numbers each line of `data` (bytes, so any content is kept as is).
fn number_lines(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 8);
    for (i, line) in data.split_inclusive(|&b| b == b'\n').enumerate() {
        out.extend_from_slice(format!("{:>6}\t", i + 1).as_bytes());
        out.extend_from_slice(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{execute, Ctx, ExecError, ExecOutcome, Limits};
    use super::number_lines;
    use crate::parse::parse_input;
    use crate::resolve::Resolver;
    use std::fs;

    fn run_cmd(dir: &tempfile::TempDir, cmd: &str) -> Result<ExecOutcome, ExecError> {
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: None,
        };
        execute(&parse_input(cmd).unwrap(), &ctx)
    }

    #[test]
    fn number_lines_like_gnu_cat() {
        assert_eq!(number_lines(b""), b"");
        assert_eq!(number_lines(b"a\n\nb"), b"     1\ta\n     2\t\n     3\tb");
        let many: Vec<u8> = b"x\n".repeat(1_000_000);
        let out = number_lines(&many);
        assert!(out.ends_with(b"1000000\tx\n"));
    }

    #[test]
    fn cat_n_numbers_across_files_and_input() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "un\ndeux\n").unwrap();
        fs::write(dir.path().join("b.txt"), "trois\n").unwrap();
        for cmd in ["cat -n a.txt b.txt", "cat --number a.txt b.txt"] {
            let out = run_cmd(&dir, cmd).unwrap();
            assert_eq!(
                out.stdout, "     1\tun\n     2\tdeux\n     3\ttrois\n",
                "{cmd}"
            );
        }
        let out = run_cmd(&dir, "cat b.txt | cat -n").unwrap();
        assert_eq!(out.stdout, "     1\ttrois\n");
        let out = run_cmd(&dir, "cat -n < a.txt").unwrap();
        assert_eq!(out.stdout, "     1\tun\n     2\tdeux\n");
    }

    #[test]
    fn cat_options_end_with_double_dash_and_others_fail() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("-n"), "tiret\n").unwrap();
        let out = run_cmd(&dir, "cat -- -n").unwrap();
        assert_eq!(out.stdout, "tiret\n");
        for cmd in ["cat -A -n", "cat -v -n", "cat --show-all"] {
            let err = run_cmd(&dir, cmd).unwrap_err();
            assert!(
                matches!(err, ExecError::Fail(ref m) if m.contains("unsupported option")),
                "{cmd}: {err:?}"
            );
        }
    }
}
