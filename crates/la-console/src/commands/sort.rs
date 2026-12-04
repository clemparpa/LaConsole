use std::cmp::Ordering;
use std::sync::Arc;

use super::stream::{read_sources, split_lines, unsupported_opt, utf8};
use super::{Ctx, ExecError, RawOutput};
use crate::parse::{Arg, SimpleCommand};
use crate::sink::DiskQuota;

#[derive(Debug, Default, Clone, Copy)]
struct Opts {
    reverse: bool,
    numeric: bool,
    unique: bool,
}

/// Parses `-r`, `-n`, `-u` (combinable: `-nr`) and their long forms; `--`
/// ends options. Any other option is a `fail` (fail-closed: no `-k`, `-t`…).
fn parse_opts<'a>(name: &str, args: &'a [Arg]) -> Result<(Opts, Vec<&'a Arg>), ExecError> {
    let mut opts = Opts::default();
    let mut positional = Vec::new();
    let mut opts_done = false;
    for arg in args {
        let text = arg.text.as_str();
        if !opts_done && text == "--" {
            opts_done = true;
        } else if !opts_done && text.starts_with("--") && text.len() > 2 {
            match &text[2..] {
                "reverse" => opts.reverse = true,
                "numeric-sort" => opts.numeric = true,
                "unique" => opts.unique = true,
                _ => return Err(unsupported_opt(name, text)),
            }
        } else if !opts_done && text.starts_with('-') && text.len() > 1 {
            for c in text[1..].chars() {
                match c {
                    'r' => opts.reverse = true,
                    'n' => opts.numeric = true,
                    'u' => opts.unique = true,
                    _ => return Err(unsupported_opt(name, &format!("-{c}"))),
                }
            }
        } else {
            positional.push(arg);
        }
    }
    Ok((opts, positional))
}

/// Numeric key of a line, like GNU `sort -n`: leading blanks, optional `-`,
/// digits, optional `.` and digits. No number = zero. Returned as
/// `(sign, integer part, fractional part)` without non-significant zeros, so
/// that any length compares exactly (no float rounding).
fn numeric_key(line: &str) -> (i8, &str, &str) {
    let s = line.trim_start_matches([' ', '\t']);
    let (negative, s) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s),
    };
    let int_len = s.bytes().take_while(u8::is_ascii_digit).count();
    let int = s[..int_len].trim_start_matches('0');
    let frac = match s[int_len..].strip_prefix('.') {
        Some(rest) => {
            let len = rest.bytes().take_while(u8::is_ascii_digit).count();
            rest[..len].trim_end_matches('0')
        }
        None => "",
    };
    if int.is_empty() && frac.is_empty() {
        return (0, "", "");
    }
    (if negative { -1 } else { 1 }, int, frac)
}

fn numeric_cmp(a: &str, b: &str) -> Ordering {
    let (sa, ia, fa) = numeric_key(a);
    let (sb, ib, fb) = numeric_key(b);
    let magnitude = || ia.len().cmp(&ib.len()).then(ia.cmp(ib)).then(fa.cmp(fb));
    match sa.cmp(&sb) {
        Ordering::Equal if sa < 0 => magnitude().reverse(),
        Ordering::Equal => magnitude(),
        other => other,
    }
}

/// `sort [-rnu] [path...]`: sorts all input lines, byte order (`-n`: by the
/// leading number). Like GNU sort, lines with equal keys are ordered by the
/// whole line, except with `-u`, which keeps only the first line of each
/// group of equal keys. The only buffering filter: the line vector is bounded
/// by `Limits::max_stream_lines` (over = `limit`, code 3). Output lines are
/// always newline-terminated.
pub(crate) fn run(
    cmd: &SimpleCommand,
    input: &[u8],
    ctx: &Ctx,
    _quota: &Arc<DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let (opts, paths) = parse_opts("sort", &cmd.argv[1..])?;
    let (data, stderr, code) = read_sources("sort", ctx, &paths, input)?;
    let text = utf8("sort", data)?;
    let (mut lines, _trailing) = split_lines(&text);
    if lines.len() > ctx.limits.max_stream_lines {
        return Err(ExecError::Limit(format!(
            "sort: too many lines to buffer (max {})",
            ctx.limits.max_stream_lines
        )));
    }
    let key = |a: &&str, b: &&str| {
        if opts.numeric {
            numeric_cmp(a, b)
        } else {
            a.cmp(b)
        }
    };
    let order = |a: &&str, b: &&str| {
        let ord = key(a, b);
        let ord = if opts.unique { ord } else { ord.then(a.cmp(b)) };
        if opts.reverse {
            ord.reverse()
        } else {
            ord
        }
    };
    // Tri stable : avec `-u`, la première ligne d'un groupe égal reste devant.
    lines.sort_by(order);
    if opts.unique {
        lines.dedup_by(|b, a| key(a, b) == Ordering::Equal);
    }
    let mut stdout = Vec::new();
    for line in lines {
        stdout.extend_from_slice(line.as_bytes());
        stdout.push(b'\n');
    }
    Ok(RawOutput {
        code,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{execute, Ctx, ExecError, ExecOutcome, Limits};
    use crate::parse::parse_input;
    use crate::resolve::Resolver;
    use std::fs;

    fn run_cmd(dir: &tempfile::TempDir, cmd: &str) -> Result<ExecOutcome, ExecError> {
        run_cmd_limits(dir, cmd, Limits::default())
    }

    fn run_cmd_limits(
        dir: &tempfile::TempDir,
        cmd: &str,
        limits: Limits,
    ) -> Result<ExecOutcome, ExecError> {
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = Ctx {
            resolver,
            sensibles: Default::default(),
            protected: Default::default(),
            limits,
            trusted: None,
        };
        let node = parse_input(cmd).unwrap();
        execute(&node, &ctx)
    }

    #[test]
    fn sort_orders_lines_lexicographically() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "banana\napple\ncherry\n").unwrap();
        let out = run_cmd(&dir, "sort a.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "apple\nbanana\ncherry\n");
        let out = run_cmd(&dir, "sort -r a.txt").unwrap();
        assert_eq!(out.stdout, "cherry\nbanana\napple\n");
        let out = run_cmd(&dir, "sort --reverse a.txt").unwrap();
        assert_eq!(out.stdout, "cherry\nbanana\napple\n");
    }

    #[test]
    fn sort_terminates_last_line_and_handles_empty() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "b\na").unwrap();
        let out = run_cmd(&dir, "sort a.txt").unwrap();
        assert_eq!(out.stdout, "a\nb\n");
        fs::write(dir.path().join("empty.txt"), "").unwrap();
        let out = run_cmd(&dir, "sort empty.txt").unwrap();
        assert_eq!(out.stdout, "");
    }

    #[test]
    fn sort_works_on_pipe_and_redirect() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("in.txt"), "z\ny\nx\n").unwrap();
        let out = run_cmd(&dir, "cat in.txt | sort").unwrap();
        assert_eq!(out.stdout, "x\ny\nz\n");
        let out = run_cmd(&dir, "sort -r < in.txt").unwrap();
        assert_eq!(out.stdout, "z\ny\nx\n");
        let out = run_cmd(&dir, "cat in.txt | sort > out.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(
            fs::read_to_string(dir.path().join("out.txt")).unwrap(),
            "x\ny\nz\n"
        );
    }

    #[test]
    fn sort_unknown_options_are_fail() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "x\n").unwrap();
        for cmd in [
            "sort -k 1 a.txt",
            "sort -t , a.txt",
            "sort -nk 1 a.txt",
            "sort --numeric a.txt",
            "sort --reverse=1 a.txt",
            "sort -q a.txt",
        ] {
            let err = run_cmd(&dir, cmd).unwrap_err();
            assert!(matches!(err, ExecError::Fail(_)), "cmd {cmd}: {err:?}");
        }
    }

    #[test]
    fn sort_numeric_like_gnu_sort() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("a.txt"),
            "10\n9\nx\n-2\n 3\n1.5\n-10\n007\n1.50\n0\n",
        )
        .unwrap();
        // Ni chiffre ni signe : zéro ; égalité départagée par la ligne entière.
        let out = run_cmd(&dir, "sort -n a.txt").unwrap();
        assert_eq!(out.stdout, "-10\n-2\n0\nx\n1.5\n1.50\n 3\n007\n9\n10\n");
        let out = run_cmd(&dir, "sort -nr a.txt").unwrap();
        assert_eq!(out.stdout, "10\n9\n007\n 3\n1.50\n1.5\nx\n0\n-2\n-10\n");
        let out = run_cmd(&dir, "sort --numeric-sort --reverse a.txt").unwrap();
        assert_eq!(out.stdout, "10\n9\n007\n 3\n1.50\n1.5\nx\n0\n-2\n-10\n");
        // Au-delà de la précision d'un flottant.
        fs::write(
            dir.path().join("big.txt"),
            "12345678901234567891\n12345678901234567890\n",
        )
        .unwrap();
        let out = run_cmd(&dir, "sort -n big.txt").unwrap();
        assert_eq!(out.stdout, "12345678901234567890\n12345678901234567891\n");
    }

    #[test]
    fn sort_unique_keeps_the_first_of_equal_keys() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "b\na\nb\nc\na\n").unwrap();
        for cmd in ["sort -u a.txt", "sort --unique a.txt"] {
            let out = run_cmd(&dir, cmd).unwrap();
            assert_eq!(out.stdout, "a\nb\nc\n", "{cmd}");
        }
        let out = run_cmd(&dir, "sort -ru a.txt").unwrap();
        assert_eq!(out.stdout, "c\nb\na\n");
        fs::write(dir.path().join("n.txt"), "2 b\n1 z\n2 a\n01 y\n").unwrap();
        let out = run_cmd(&dir, "sort -nu n.txt").unwrap();
        assert_eq!(out.stdout, "1 z\n2 b\n");
        let out = run_cmd(&dir, "sort -u -n -r n.txt").unwrap();
        assert_eq!(out.stdout, "2 b\n1 z\n");
    }

    #[test]
    fn sort_buffer_is_bounded_by_max_stream_lines() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "1\n2\n3\n4\n5\n").unwrap();
        let limits = Limits {
            max_stream_lines: 4,
            ..Limits::default()
        };
        let err = run_cmd_limits(&dir, "sort a.txt", limits).unwrap_err();
        assert!(
            matches!(err, ExecError::Limit(ref m) if m.contains("too many lines")),
            "got {err:?}"
        );
        let out = run_cmd_limits(
            &dir,
            "sort a.txt",
            Limits {
                max_stream_lines: 5,
                ..Limits::default()
            },
        )
        .unwrap();
        assert_eq!(out.stdout, "1\n2\n3\n4\n5\n");
    }

    #[test]
    fn sort_denies_escape_and_invalid_utf8() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            run_cmd(&dir, "sort ../evil.txt").unwrap_err(),
            ExecError::Denied(_)
        ));
        fs::write(dir.path().join("bin.dat"), vec![0xff, b'\n']).unwrap();
        let err = run_cmd(&dir, "sort bin.dat").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("UTF-8")));
    }

    #[test]
    fn sort_missing_file_is_code_1() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "sort nope.txt").unwrap();
        assert_eq!(out.code, 1);
        assert!(out.stderr.contains("nope.txt"));
    }
}
