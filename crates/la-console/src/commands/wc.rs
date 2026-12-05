use std::sync::Arc;

use super::stream::{unsupported_opt, utf8};
use super::{collect_paths, read_bounded, Ctx, ExecError, RawOutput};
use crate::parse::{Arg, SimpleCommand};
use crate::sink::DiskQuota;

struct WcOpts {
    lines: bool,
    words: bool,
    bytes: bool,
}

/// Parses `[-l] [-w] [-c]` (combinable, plus long forms); `--` ends options.
fn parse_opts<'a>(name: &str, args: &'a [Arg]) -> Result<(WcOpts, Vec<&'a Arg>), ExecError> {
    let mut o = WcOpts {
        lines: false,
        words: false,
        bytes: false,
    };
    let mut positional = Vec::new();
    let mut i = 0usize;
    let mut opts_done = false;
    while i < args.len() {
        let text = args[i].text.as_str();
        if !opts_done && text == "--" {
            opts_done = true;
        } else if !opts_done && text.starts_with("--") && text.len() > 2 {
            let body = &text[2..];
            let (opt, inline) = match body.find('=') {
                Some(p) => (&body[..p], Some(body[p + 1..].to_string())),
                None => (body, None),
            };
            match opt {
                "lines" => {
                    reject_value(name, "--lines", inline)?;
                    o.lines = true;
                }
                "words" => {
                    reject_value(name, "--words", inline)?;
                    o.words = true;
                }
                "bytes" | "chars" => {
                    reject_value(name, &format!("--{opt}"), inline)?;
                    o.bytes = true;
                }
                _ => return Err(unsupported_opt(name, text)),
            }
        } else if !opts_done && text.starts_with('-') && text.len() > 1 {
            for c in text[1..].chars() {
                match c {
                    'l' => o.lines = true,
                    'w' => o.words = true,
                    'c' => o.bytes = true,
                    other => return Err(unsupported_opt(name, &format!("-{other}"))),
                }
            }
        } else {
            positional.push(&args[i]);
        }
        i += 1;
    }
    Ok((o, positional))
}

fn reject_value(name: &str, opt: &str, inline: Option<String>) -> Result<(), ExecError> {
    if inline.is_some() {
        return Err(ExecError::Fail(format!(
            "{name}: option {opt} doesn't take a value"
        )));
    }
    Ok(())
}

/// `wc [-l|-w|-c] [path...]`, comme GNU : les comptes (les trois par défaut)
/// de chaque fichier, suivis de son nom ; une ligne `total` s'il y a plus
/// d'un fichier ; l'entrée sans nom. Colonnes alignées à droite.
pub(crate) fn run(
    cmd: &SimpleCommand,
    input: &[u8],
    ctx: &Ctx,
    _quota: &Arc<DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let (opts, args) = parse_opts("wc", &cmd.argv[1..])?;
    let paths = collect_paths(ctx, args.iter().copied())?;
    let mut stderr = paths.notice("wc");
    let mut code = u16::from(paths.has_unmatched());
    let mut rows: Vec<(Vec<usize>, Option<String>)> = Vec::new();
    if paths.reads_input() {
        rows.push((counts(&opts, &utf8("wc", input.to_vec())?), None));
    }
    for rel in &paths.list {
        match read_bounded(ctx, rel) {
            Ok(bytes) => rows.push((counts(&opts, &utf8_named(rel, bytes)?), Some(rel.clone()))),
            Err(ExecError::Fail(msg)) => {
                code = 1;
                stderr.extend_from_slice(format!("wc: {msg}\n").as_bytes());
            }
            Err(other) => return Err(other),
        }
    }
    if paths.operands > 1 {
        let width = rows.first().map_or(0, |(c, _)| c.len());
        let mut total = vec![0usize; width];
        for (c, _) in &rows {
            for (t, n) in total.iter_mut().zip(c) {
                *t += n;
            }
        }
        if rows.is_empty() {
            total = counts(&opts, "");
        }
        rows.push((total, Some("total".to_string())));
    }
    let width = rows
        .iter()
        .flat_map(|(c, _)| c.iter())
        .map(|n| n.to_string().len())
        .max()
        .unwrap_or(1);
    let single = rows.len() == 1 && rows[0].0.len() == 1;
    let mut stdout = String::new();
    for (c, name) in &rows {
        let cols: Vec<String> = c
            .iter()
            .map(|n| {
                if single {
                    n.to_string()
                } else {
                    format!("{n:>width$}")
                }
            })
            .collect();
        stdout.push_str(&cols.join(" "));
        if let Some(name) = name {
            stdout.push(' ');
            stdout.push_str(name);
        }
        stdout.push('\n');
    }
    Ok(RawOutput {
        code,
        stdout: stdout.into_bytes(),
        stderr,
    })
}

fn utf8_named(rel: &str, bytes: Vec<u8>) -> Result<String, ExecError> {
    String::from_utf8(bytes)
        .map_err(|_| ExecError::Fail(format!("wc: {rel}: input is not valid UTF-8")))
}

/// Lignes, mots et octets demandés, dans cet ordre (les trois par défaut).
fn counts(opts: &WcOpts, text: &str) -> Vec<usize> {
    let any = opts.lines || opts.words || opts.bytes;
    let mut out = Vec::new();
    if opts.lines || !any {
        out.push(text.bytes().filter(|b| *b == b'\n').count());
    }
    if opts.words || !any {
        out.push(text.split_whitespace().count());
    }
    if opts.bytes || !any {
        out.push(text.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{execute, Ctx, ExecError, ExecOutcome, Limits};
    use crate::parse::parse_input;
    use crate::resolve::Resolver;
    use std::fs;

    fn run_cmd(dir: &tempfile::TempDir, cmd: &str) -> Result<ExecOutcome, ExecError> {
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = Ctx {
            resolver,
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: None,
        };
        let node = parse_input(cmd).unwrap();
        execute(&node, &ctx)
    }

    #[test]
    fn wc_defaults_to_lines_words_bytes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "one two\nthree\n").unwrap();
        let out = run_cmd(&dir, "wc a.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, " 2  3 14 a.txt\n");
    }

    #[test]
    fn wc_selected_flags_and_combinations() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "a b\nc\n").unwrap();
        assert_eq!(run_cmd(&dir, "wc -l a.txt").unwrap().stdout, "2 a.txt\n");
        assert_eq!(run_cmd(&dir, "wc -w a.txt").unwrap().stdout, "3 a.txt\n");
        assert_eq!(run_cmd(&dir, "wc -c a.txt").unwrap().stdout, "6 a.txt\n");
        assert_eq!(run_cmd(&dir, "wc -lw a.txt").unwrap().stdout, "2 3 a.txt\n");
        assert_eq!(
            run_cmd(&dir, "wc --lines --bytes a.txt").unwrap().stdout,
            "2 6 a.txt\n"
        );
        assert_eq!(
            run_cmd(&dir, "wc --words a.txt").unwrap().stdout,
            "3 a.txt\n"
        );
    }

    #[test]
    fn wc_empty_input_and_pipe() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("empty.txt"), "").unwrap();
        let out = run_cmd(&dir, "wc empty.txt").unwrap();
        assert_eq!(out.stdout, "0 0 0 empty.txt\n");
        fs::write(dir.path().join("in.txt"), "x y\n").unwrap();
        let out = run_cmd(&dir, "cat in.txt | wc -l").unwrap();
        assert_eq!(out.stdout, "1\n");
        let out = run_cmd(&dir, "wc -c < in.txt").unwrap();
        assert_eq!(out.stdout, "4\n");
    }

    #[test]
    fn wc_unknown_option_is_fail() {
        let dir = tempfile::tempdir().unwrap();
        for cmd in ["wc -q", "wc --nope", "wc -l --lines=3"] {
            let err = run_cmd(&dir, cmd).unwrap_err();
            assert!(matches!(err, ExecError::Fail(_)), "cmd {cmd}: {err:?}");
        }
    }

    #[test]
    fn wc_denies_escape_and_invalid_utf8() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            run_cmd(&dir, "wc ../evil.txt").unwrap_err(),
            ExecError::Denied(_)
        ));
        fs::write(dir.path().join("bin.dat"), vec![0xff, b'\n']).unwrap();
        let err = run_cmd(&dir, "wc bin.dat").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("UTF-8")));
    }

    #[test]
    fn wc_missing_file_is_code_1() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "wc nope.txt").unwrap();
        assert_eq!(out.code, 1);
        assert!(out.stderr.contains("nope.txt"));
        assert_eq!(out.stdout, "");
    }

    /// Comme GNU : une ligne par fichier, puis `total` ; colonnes alignées ;
    /// un fichier absent est signalé sans arrêter les autres.
    #[test]
    fn wc_several_files_one_line_each_then_total() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "a\n").unwrap();
        fs::write(dir.path().join("b.txt"), "b\n".repeat(12)).unwrap();
        let out = run_cmd(&dir, "wc -l a.txt b.txt").unwrap();
        assert_eq!(out.stdout, " 1 a.txt\n12 b.txt\n13 total\n");
        let out = run_cmd(&dir, "wc -l *.txt nope.txt").unwrap();
        assert_eq!(out.stdout, " 1 a.txt\n12 b.txt\n13 total\n");
        assert_eq!(out.code, 1);
        assert!(out.stderr.contains("nope.txt"), "{}", out.stderr);
    }
}
