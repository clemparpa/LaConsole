use super::{
    collect_paths, open_read, read_bounded, skipped_notice, Ctx, ExecError, RawOutput, Skipped,
};
use crate::access::{AccessError, Opened};
use crate::parse::{Arg, SimpleCommand};
use grep::matcher::Matcher;

pub const DEFAULT_MAX_GREP_MATCHES: usize = 10_000;
/// Taille maximale d'un fichier cherché par `grep` (D1.7) : 10 Mio.
pub const DEFAULT_MAX_GREP_FILE_BYTES: usize = 10 * 1024 * 1024;
/// Hard bound on -B/-A/-C context lines (memory bound for the searcher buffers).
pub const MAX_CONTEXT_LINES: usize = 100;
/// Hard bound on the --group-separator length, in bytes.
pub const MAX_GROUP_SEPARATOR_BYTES: usize = 64;
/// Default bound on the total number of --include/--exclude/--exclude-dir globs.
pub const DEFAULT_MAX_GREP_GLOBS: usize = 64;
/// Hard bound on a single glob filter (--include/--exclude/--exclude-dir), in bytes.
pub const MAX_GREP_GLOB_BYTES: usize = 256;
/// Default bound on the total number of patterns (-e flags plus -f/--file lines).
pub const DEFAULT_MAX_GREP_PATTERNS: usize = 10_000;
/// Hard bound on a single pattern line read from a -f/--file, in bytes.
pub const MAX_GREP_PATTERN_BYTES: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OutMode {
    Lines,
    Count,
    FilesWith,
    FilesWithout,
    Quiet,
}

#[derive(Clone, Debug)]
struct Opts {
    all: bool,
    case_insensitive: bool,
    invert: bool,
    word: bool,
    whole_line: bool,
    fixed: bool,
    count: bool,
    only_matching: bool,
    line_number: bool,
    /// `-H` (`Some(true)`), `-h` (`Some(false)`) ; sinon comme GNU grep.
    with_filename: Option<bool>,
    recursive: bool,
    files_with: bool,
    files_without: bool,
    quiet: bool,
    max_count: Option<u64>,
    before: usize,
    after: usize,
    group_separator: String,
    patterns: Vec<String>,
    pattern_files: Vec<String>,
    exclude_from: Vec<String>,
    includes: Vec<String>,
    excludes: Vec<String>,
    exclude_dirs: Vec<String>,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            all: false,
            case_insensitive: false,
            invert: false,
            word: false,
            whole_line: false,
            fixed: false,
            count: false,
            only_matching: false,
            line_number: false,
            with_filename: None,
            recursive: false,
            files_with: false,
            files_without: false,
            quiet: false,
            max_count: None,
            before: 0,
            after: 0,
            group_separator: "--".to_string(),
            patterns: Vec::new(),
            pattern_files: Vec::new(),
            exclude_from: Vec::new(),
            includes: Vec::new(),
            excludes: Vec::new(),
            exclude_dirs: Vec::new(),
        }
    }
}

/// Output-mode priority, same as GNU grep: -q > -l > -L > -c > -o > plain lines.
fn resolve_mode(o: &Opts) -> OutMode {
    if o.quiet {
        OutMode::Quiet
    } else if o.files_with {
        OutMode::FilesWith
    } else if o.files_without {
        OutMode::FilesWithout
    } else if o.count {
        OutMode::Count
    } else {
        OutMode::Lines
    }
}

fn no_value(flag: &str, inline: Option<String>) -> Result<(), ExecError> {
    if inline.is_some() {
        return Err(ExecError::Fail(format!(
            "grep: option {flag} doesn't take a value"
        )));
    }
    Ok(())
}

fn opt_value(
    flag: &str,
    inline: Option<String>,
    args: &[Arg],
    i: &mut usize,
) -> Result<String, ExecError> {
    if let Some(v) = inline {
        return Ok(v);
    }
    *i += 1;
    if *i >= args.len() {
        return Err(ExecError::Fail(format!(
            "grep: option {flag} requires an argument"
        )));
    }
    Ok(args[*i].text.clone())
}

fn parse_num(flag: &str, v: &str) -> Result<u64, ExecError> {
    v.parse::<u64>()
        .map_err(|_| ExecError::Fail(format!("grep: invalid number '{v}' for {flag}")))
}

fn parse_ctx(flag: &str, v: &str) -> Result<usize, ExecError> {
    let n = v
        .parse::<usize>()
        .map_err(|_| ExecError::Fail(format!("grep: invalid number '{v}' for {flag}")))?;
    if n > MAX_CONTEXT_LINES {
        return Err(ExecError::Fail(format!(
            "grep: {flag} too large (max {MAX_CONTEXT_LINES})"
        )));
    }
    Ok(n)
}

fn check_glob(flag: &str, v: &str) -> Result<String, ExecError> {
    if v.is_empty() || v.contains('\0') {
        return Err(ExecError::Fail(format!("grep: empty glob for {flag}")));
    }
    if v.len() > MAX_GREP_GLOB_BYTES {
        return Err(ExecError::Fail(format!(
            "grep: {flag} glob too long (max {MAX_GREP_GLOB_BYTES} bytes)"
        )));
    }
    Ok(v.to_string())
}

/// Reads patterns from a `-f`/`--file` file through the secured read pipeline:
/// `read_bounded` = resolve() (no escape) + sensitive-file denial + regular
/// file only + max_read_bytes. Strict UTF-8, empty lines ignored, per-line and
/// total bounds enforced. The patterns themselves are compiled later with the
/// same linear-time regex engine as `-e` patterns.
fn read_pattern_file(ctx: &Ctx, rel: &str) -> Result<Vec<String>, ExecError> {
    let bytes = read_bounded(ctx, rel)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| ExecError::Fail(format!("grep: {rel}: pattern file is not valid UTF-8")))?;
    let mut pats = Vec::new();
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        if line.len() > MAX_GREP_PATTERN_BYTES {
            return Err(ExecError::Fail(format!(
                "grep: {rel}: pattern line too long (max {MAX_GREP_PATTERN_BYTES} bytes)"
            )));
        }
        pats.push(line.to_string());
    }
    if pats.len() > ctx.limits.max_grep_patterns {
        return Err(ExecError::Limit(format!(
            "grep: {rel}: too many patterns (max {})",
            ctx.limits.max_grep_patterns
        )));
    }
    Ok(pats)
}

/// Reads exclude globs from an `--exclude-from` file, same secured read
/// pipeline and bounds as `read_pattern_file`. Each non-empty line becomes an
/// `--exclude` glob; the total glob count (command line + file) is bounded in
/// `build_walk_filters`.
fn read_glob_file(ctx: &Ctx, rel: &str) -> Result<Vec<String>, ExecError> {
    let bytes = read_bounded(ctx, rel)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| ExecError::Fail(format!("grep: {rel}: exclude file is not valid UTF-8")))?;
    let mut globs = Vec::new();
    let mut probe = ignore::overrides::OverrideBuilder::new(ctx.resolver.root());
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        let g = check_glob("--exclude-from", line)?;
        probe.add(&format!("!{g}")).map_err(|err| {
            ExecError::Fail(format!(
                "grep: {rel}: invalid --exclude-from glob '{line}': {err}"
            ))
        })?;
        globs.push(g);
    }
    Ok(globs)
}

fn short_refused(c: char, raw: &str) -> ExecError {
    let why = match c {
        'P' => "PCRE is a ReDoS risk; the dialect is ERE (-E)",
        'G' => "the dialect is ERE (-E)",
        'z' => "NUL-separated lines are not supported",
        'b' => "byte offsets are not supported; use -n for line numbers",
        'R' => "following symlinks is refused (escape vector)",
        'd' | 'D' => {
            "reading directories/devices directly is refused; directories are always searched recursively"
        }
        'I' => "already the default: binary files are skipped",
        _ => "not supported",
    };
    ExecError::Fail(format!(
        "grep: option '-{c}' in '{raw}' not supported: {why}"
    ))
}

fn long_refused(name: &str) -> ExecError {
    let why = match name {
        "perl-regexp" => "PCRE is a ReDoS risk; the dialect is ERE (-E)",
        "basic-regexp" => "the dialect is ERE (-E)",
        "null-data" => "NUL-separated lines are not supported",
        "dereference-recursive" => "following symlinks is refused (escape vector)",
        "directories" | "devices" | "binary-files" => {
            "not supported; directories are always searched recursively and binary files always skipped"
        }
        "text" => {
            "reading binaries as text is not supported; '-a'/'--all' here means search hidden + gitignored files (ripgrep semantics)"
        }
        _ => "not supported",
    };
    ExecError::Fail(format!("grep: option --{name} not supported: {why}"))
}

fn parse_opts(args: &[Arg]) -> Result<(Opts, Vec<&Arg>), ExecError> {
    let mut o = Opts::default();
    let mut positional: Vec<&Arg> = Vec::new();
    let mut i = 0usize;
    let mut opts_done = false;
    while i < args.len() {
        let arg = &args[i];
        let text = arg.text.as_str();
        if !opts_done && text == "--" {
            opts_done = true;
        } else if !opts_done && text.starts_with("--") && text.len() > 2 {
            let body = &text[2..];
            let (name, inline) = match body.find('=') {
                Some(p) => (&body[..p], Some(body[p + 1..].to_string())),
                None => (body, None),
            };
            match name {
                "all" => {
                    no_value("--all", inline)?;
                    o.all = true;
                }
                "ignore-case" => {
                    no_value("--ignore-case", inline)?;
                    o.case_insensitive = true;
                }
                "no-ignore-case" => {
                    no_value("--no-ignore-case", inline)?;
                }
                "invert-match" => {
                    no_value("--invert-match", inline)?;
                    o.invert = true;
                }
                "word-regexp" => {
                    no_value("--word-regexp", inline)?;
                    o.word = true;
                }
                "line-regexp" => {
                    no_value("--line-regexp", inline)?;
                    o.whole_line = true;
                }
                "line-number" => {
                    no_value("--line-number", inline)?;
                    o.line_number = true;
                }
                "with-filename" => {
                    no_value("--with-filename", inline)?;
                    o.with_filename = Some(true);
                }
                "no-filename" => {
                    no_value("--no-filename", inline)?;
                    o.with_filename = Some(false);
                }
                "count" => {
                    no_value("--count", inline)?;
                    o.count = true;
                }
                "only-matching" => {
                    no_value("--only-matching", inline)?;
                    o.only_matching = true;
                }
                "files-with-matches" => {
                    no_value("--files-with-matches", inline)?;
                    o.files_with = true;
                }
                "files-without-match" => {
                    no_value("--files-without-match", inline)?;
                    o.files_without = true;
                }
                "quiet" | "silent" => {
                    no_value("--quiet", inline)?;
                    o.quiet = true;
                }
                "extended-regexp" => {
                    no_value("--extended-regexp", inline)?;
                }
                "fixed-strings" => {
                    no_value("--fixed-strings", inline)?;
                    o.fixed = true;
                }
                "recursive" => {
                    no_value("--recursive", inline)?;
                    o.recursive = true;
                }
                "regexp" => {
                    let v = opt_value("--regexp", inline, args, &mut i)?;
                    o.patterns.push(v);
                }
                "max-count" => {
                    let v = opt_value("--max-count", inline, args, &mut i)?;
                    o.max_count = Some(parse_num("--max-count", &v)?);
                }
                "before-context" => {
                    let v = opt_value("--before-context", inline, args, &mut i)?;
                    o.before = parse_ctx("--before-context", &v)?;
                }
                "after-context" => {
                    let v = opt_value("--after-context", inline, args, &mut i)?;
                    o.after = parse_ctx("--after-context", &v)?;
                }
                "context" => {
                    let v = opt_value("--context", inline, args, &mut i)?;
                    let n = parse_ctx("--context", &v)?;
                    o.before = n;
                    o.after = n;
                }
                "group-separator" => {
                    let v = opt_value("--group-separator", inline, args, &mut i)?;
                    if v.len() > MAX_GROUP_SEPARATOR_BYTES {
                        return Err(ExecError::Fail(format!(
                            "grep: --group-separator too long (max {MAX_GROUP_SEPARATOR_BYTES} bytes)"
                        )));
                    }
                    o.group_separator = v;
                }
                "file" => {
                    let v = opt_value("--file", inline, args, &mut i)?;
                    o.pattern_files.push(v);
                }
                "exclude-from" => {
                    let v = opt_value("--exclude-from", inline, args, &mut i)?;
                    o.exclude_from.push(v);
                }
                "include" | "exclude" | "exclude-dir" => {
                    let v = opt_value(&format!("--{name}"), inline, args, &mut i)?;
                    let v = check_glob(&format!("--{name}"), &v)?;
                    match name {
                        "include" => o.includes.push(v),
                        "exclude" => o.excludes.push(v),
                        _ => o.exclude_dirs.push(v),
                    }
                }
                other => return Err(long_refused(other)),
            }
        } else if !opts_done && text.starts_with('-') && text.len() > 1 {
            let chars: Vec<char> = text[1..].chars().collect();
            let mut j = 0usize;
            while j < chars.len() {
                let c = chars[j];
                match c {
                    'a' => o.all = true,
                    'i' => o.case_insensitive = true,
                    'v' => o.invert = true,
                    'w' => o.word = true,
                    'x' => o.whole_line = true,
                    'n' => o.line_number = true,
                    'H' => o.with_filename = Some(true),
                    'h' => o.with_filename = Some(false),
                    'c' => o.count = true,
                    'o' => o.only_matching = true,
                    'l' => o.files_with = true,
                    'L' => o.files_without = true,
                    'q' => o.quiet = true,
                    'E' => {}
                    'F' => o.fixed = true,
                    'r' => o.recursive = true,
                    'e' | 'f' | 'm' | 'B' | 'A' | 'C' => {
                        let rest: String = chars[j + 1..].iter().collect();
                        let v = if !rest.is_empty() {
                            rest
                        } else {
                            i += 1;
                            if i >= args.len() {
                                return Err(ExecError::Fail(format!(
                                    "grep: option '-{c}' requires an argument"
                                )));
                            }
                            args[i].text.clone()
                        };
                        match c {
                            'e' => o.patterns.push(v),
                            'f' => o.pattern_files.push(v),
                            'm' => o.max_count = Some(parse_num("-m", &v)?),
                            'B' => o.before = parse_ctx("-B", &v)?,
                            'A' => o.after = parse_ctx("-A", &v)?,
                            'C' => {
                                let n = parse_ctx("-C", &v)?;
                                o.before = n;
                                o.after = n;
                            }
                            _ => unreachable!(),
                        }
                        break;
                    }
                    other => return Err(short_refused(other, text)),
                }
                j += 1;
            }
        } else if !opts_done && text == "-" {
            return Err(ExecError::Fail(
                "grep: '-' (stdin) is implicit: omit the path to read stdin".to_string(),
            ));
        } else {
            positional.push(arg);
        }
        i += 1;
    }
    Ok((o, positional))
}

#[allow(clippy::needless_lifetimes)]
fn split_patterns<'a>(
    opts: &Opts,
    positional: Vec<&'a Arg>,
) -> Result<(Vec<String>, Vec<&'a Arg>), ExecError> {
    if opts.patterns.is_empty() && opts.pattern_files.is_empty() {
        let mut it = positional.into_iter();
        match it.next() {
            Some(first) => Ok((vec![first.text.clone()], it.collect())),
            None => Err(ExecError::Fail("grep: missing pattern".to_string())),
        }
    } else if opts.patterns.is_empty() {
        Err(ExecError::Fail(
            "grep: no patterns found in -f/--file file(s)".to_string(),
        ))
    } else {
        Ok((opts.patterns.clone(), positional))
    }
}

/// `\|` est le « ou », comme dans GNU grep (D5.19 révisée) : il devient `|`
/// pour le moteur. `\\|` (barre oblique littérale, puis `|`) et le contenu
/// des crochets `[...]` ne changent pas.
/// Motif refusé : le message cite le motif tel qu'écrit et la cause, sans
/// l'expression réécrite en interne (démo D6.18).
pub(crate) fn pattern_error(cmd: &str, patterns: &[String], err: &str) -> ExecError {
    let cause = err
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("error: "))
        .unwrap_or_else(|| err.lines().last().unwrap_or(err).trim());
    let shown = patterns
        .iter()
        .map(|p| format!("'{p}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let hint = if cause.contains("group") || cause.contains("parenthes") {
        " ('(' opens a group in this dialect: write '\\(' for a literal '(')"
    } else {
        ""
    };
    ExecError::Fail(format!("{cmd}: invalid pattern {shown}: {cause}{hint}"))
}

fn gnu_alternation(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('|') if !in_class => out.push('|'),
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push('\\'),
            },
            '[' if !in_class => {
                in_class = true;
                out.push('[');
                // `[]…]` et `[^]…]` : le `]` de tête est un caractère.
                if chars.peek() == Some(&'^') {
                    out.push('^');
                    chars.next();
                }
                if chars.peek() == Some(&']') {
                    out.push(']');
                    chars.next();
                }
            }
            ']' if in_class => {
                in_class = false;
                out.push(']');
            }
            other => out.push(other),
        }
    }
    out
}

/// Glob filters for recursive searches, built once per command from
/// --include/--exclude/--exclude-dir. Applied via `filter_entry`, i.e. after
/// the walker's own hidden/.gitignore filters, so a glob can never make a
/// hidden or gitignored file visible without --all.
struct WalkFilters {
    files: Option<ignore::overrides::Override>,
    dirs: Option<ignore::overrides::Override>,
}

fn build_walk_filters(ctx: &Ctx, opts: &Opts) -> Result<WalkFilters, ExecError> {
    let total = opts.includes.len() + opts.excludes.len() + opts.exclude_dirs.len();
    if total > ctx.limits.max_grep_globs {
        return Err(ExecError::Limit(format!(
            "grep: too many glob filters (max {})",
            ctx.limits.max_grep_globs
        )));
    }
    let files = if opts.includes.is_empty() && opts.excludes.is_empty() {
        None
    } else {
        let mut b = ignore::overrides::OverrideBuilder::new(ctx.resolver.root());
        for g in &opts.includes {
            b.add(g).map_err(|err| {
                ExecError::Fail(format!("grep: invalid --include glob '{g}': {err}"))
            })?;
        }
        for g in &opts.excludes {
            b.add(&format!("!{g}")).map_err(|err| {
                ExecError::Fail(format!("grep: invalid --exclude glob '{g}': {err}"))
            })?;
        }
        Some(
            b.build()
                .map_err(|err| ExecError::Fail(format!("grep: invalid glob filter: {err}")))?,
        )
    };
    let dirs =
        if opts.exclude_dirs.is_empty() {
            None
        } else {
            let mut b = ignore::overrides::OverrideBuilder::new(ctx.resolver.root());
            for g in &opts.exclude_dirs {
                b.add(&format!("!{g}")).map_err(|err| {
                    ExecError::Fail(format!("grep: invalid --exclude-dir glob '{g}': {err}"))
                })?;
            }
            Some(b.build().map_err(|err| {
                ExecError::Fail(format!("grep: invalid --exclude-dir glob: {err}"))
            })?)
        };
    Ok(WalkFilters { files, dirs })
}

pub(crate) fn run(
    cmd: &SimpleCommand,
    input: &[u8],
    ctx: &Ctx,
    _quota: &std::sync::Arc<crate::sink::DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let (mut opts, positional) = parse_opts(&cmd.argv[1..])?;
    let pattern_files = opts.pattern_files.clone();
    for pf in &pattern_files {
        let pats = read_pattern_file(ctx, pf)?;
        opts.patterns.extend(pats);
    }
    let exclude_from = opts.exclude_from.clone();
    for ef in &exclude_from {
        let globs = read_glob_file(ctx, ef)?;
        opts.excludes.extend(globs);
    }
    let (patterns, path_args) = split_patterns(&opts, positional)?;
    let originals = patterns.clone();
    let patterns: Vec<String> = if opts.fixed {
        patterns
    } else {
        patterns.iter().map(|p| gnu_alternation(p)).collect()
    };
    let mode = resolve_mode(&opts);

    let mut mb = grep::regex::RegexMatcherBuilder::new();
    mb.case_insensitive(opts.case_insensitive)
        .word(opts.word)
        .whole_line(opts.whole_line)
        .fixed_strings(opts.fixed);
    let matcher = mb
        .build_many(&patterns)
        .map_err(|err| pattern_error("grep", &originals, &err.to_string()))?;

    let mut sb = grep::searcher::SearcherBuilder::new();
    sb.line_number(opts.line_number)
        .invert_match(opts.invert)
        .before_context(opts.before)
        .after_context(opts.after)
        .binary_detection(grep::searcher::BinaryDetection::quit(b'\0'));
    if let Some(max) = opts.max_count {
        sb.max_matches(Some(max));
    }
    let mut searcher = sb.build();

    // Comme GNU grep : `-r` sans chemin cherche dans le dossier courant.
    let here = Arg {
        text: ".".to_string(),
        glob: false,
    };
    let mut path_args = path_args;
    if path_args.is_empty() && opts.recursive {
        path_args.push(&here);
    }
    let targets = collect_paths(ctx, path_args.iter().copied())?;
    let fmt = Format {
        mode,
        only_matching: opts.only_matching,
        sep: opts.group_separator.clone(),
        line_number: opts.line_number,
        with_filename: opts.with_filename,
        // Sous bash, un glob sans correspondance reste un argument : il
        // compte comme un fichier (absent).
        many: targets.list.len() + targets.unmatched.len() > 1,
    };
    let mut skipped_sensitive = targets.skipped_sensitive;
    let mut skipped_too_large = 0usize;
    let filters = build_walk_filters(ctx, &opts)?;

    let mut stdout = Vec::new();
    // Globs sans correspondance ; les fichiers sensibles ignorés (globs et
    // parcours) sont comptés ensemble à la fin.
    let mut stderr: Vec<u8> = targets
        .unmatched
        .iter()
        .flat_map(|p| format!("grep: {p}: aucun fichier ne correspond\n").into_bytes())
        .collect();
    let mut found_any = false;
    let mut global = 0usize;
    let limit = ctx.limits.max_grep_matches;

    if targets.reads_input() {
        let st = search_slice(
            &mut searcher,
            &matcher,
            &fmt,
            fmt.with_filename == Some(true),
            STDIN_LABEL,
            input,
            &mut stdout,
            &mut global,
            limit,
        )?;
        if st.overflow {
            return Err(ExecError::Limit(format!(
                "grep: too many matches (max {limit})"
            )));
        }
        found_any |= st.found;
    }
    for (rel, &globbed) in targets.list.iter().zip(&targets.globbed) {
        match search_target(
            ctx,
            &filters,
            &mut searcher,
            &matcher,
            rel,
            globbed,
            opts.all,
            &fmt,
            &mut stdout,
            &mut global,
            limit,
        ) {
            Ok(st) => {
                if st.overflow {
                    return Err(ExecError::Limit(format!(
                        "grep: too many matches (max {limit})"
                    )));
                }
                found_any |= st.found;
                skipped_sensitive += st.skipped_sensitive;
                skipped_too_large += st.skipped_too_large;
            }
            Err(ExecError::Denied(msg)) => return Err(ExecError::Denied(msg)),
            Err(ExecError::Limit(msg)) => return Err(ExecError::Limit(msg)),
            Err(ExecError::Fail(msg)) => {
                stderr.extend_from_slice(format!("grep: {msg}\n").as_bytes());
            }
        }
    }
    stderr.extend_from_slice(
        skipped_notice("grep", skipped_sensitive, Skipped::Sensitive).as_bytes(),
    );
    stderr
        .extend_from_slice(skipped_notice("grep", skipped_too_large, Skipped::TooLarge).as_bytes());
    let code = if found_any { 0 } else { 1 };
    Ok(RawOutput {
        code,
        stdout,
        stderr,
    })
}

/// Limite propre à `grep` (D1.7) : il lit par blocs, la limite de lecture de
/// `cat` ne s'applique pas. Un fichier nommé au-delà donne une erreur.
fn check_grep_bound(ctx: &Ctx, rel: &str, len: u64) -> Result<(), ExecError> {
    if len > ctx.limits.max_grep_file_bytes as u64 {
        return Err(ExecError::Limit(format!(
            "{rel}: file too large for grep ({} bytes max)",
            ctx.limits.max_grep_file_bytes
        )));
    }
    Ok(())
}

/// Nom de l'entrée standard dans la sortie, comme GNU grep.
const STDIN_LABEL: &str = "(standard input)";

/// Forme de la sortie, alignée sur GNU grep (D5.13).
struct Format {
    mode: OutMode,
    only_matching: bool,
    sep: String,
    line_number: bool,
    with_filename: Option<bool>,
    /// Plus d'un fichier nommé (après expansion des globs).
    many: bool,
}

impl Format {
    /// Le nom est affiché devant chaque ligne : forcé par `-H`/`-h`, sinon
    /// s'il y a plusieurs fichiers ou si le fichier vient d'un parcours.
    fn show_name(&self, walked: bool) -> bool {
        self.with_filename.unwrap_or(self.many || walked)
    }
}

#[derive(Default)]
struct FileStats {
    found: bool,
    count: u64,
    overflow: bool,
    /// Fichiers sensibles ignorés pendant un parcours récursif (D1.4).
    skipped_sensitive: usize,
    /// Fichiers au-delà de la limite de `grep` ignorés pendant un parcours
    /// récursif (D1.7).
    skipped_too_large: usize,
}

#[allow(clippy::too_many_arguments)]
fn search_target(
    ctx: &Ctx,
    filters: &WalkFilters,
    searcher: &mut grep::searcher::Searcher,
    matcher: &grep::regex::RegexMatcher,
    rel: &str,
    globbed: bool,
    all: bool,
    fmt: &Format,
    out: &mut Vec<u8>,
    global: &mut usize,
    limit: usize,
) -> Result<FileStats, ExecError> {
    let target = match open_read(ctx, rel)? {
        Opened::File(opened) => {
            // Un fichier trouvé par un glob vient d'un parcours : trop gros,
            // il est ignoré avec une mention ; nommé, il donne `limit`.
            if globbed && opened.len > ctx.limits.max_grep_file_bytes as u64 {
                return Ok(FileStats {
                    skipped_too_large: 1,
                    ..FileStats::default()
                });
            }
            check_grep_bound(ctx, rel, opened.len)?;
            return search_file(
                searcher,
                matcher,
                fmt,
                fmt.show_name(false),
                rel,
                &opened.file,
                out,
                global,
                limit,
            );
        }
        Opened::Dir(target) => target,
    };
    let mut walker = ignore::WalkBuilder::new(&target);
    walker
        .follow_links(false)
        .parents(false)
        .require_git(false)
        .hidden(!all)
        .ignore(!all)
        .git_ignore(!all)
        .git_global(!all)
        .git_exclude(!all);
    let files_filter = filters.files.clone();
    let dirs_filter = filters.dirs.clone();
    walker.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        if entry.file_type().is_some_and(|ft| ft.is_dir()) {
            if let Some(dirs) = &dirs_filter {
                return !dirs.matched(entry.path(), true).is_ignore();
            }
            return true;
        }
        if let Some(files) = &files_filter {
            return !files.matched(entry.path(), false).is_ignore();
        }
        true
    });
    let mut files: Vec<String> = Vec::new();
    for entry in walker.build() {
        let entry = entry.map_err(|err| ExecError::Fail(super::walk_error(ctx, rel, &err)))?;
        if entry.depth() == 0 || !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        if files.len() > ctx.limits.max_grep_files {
            return Err(ExecError::Limit(format!(
                "grep: too many files (max {}): narrow the search with a \
                 directory, --include or --exclude-dir (e.g. --exclude-dir target){}",
                ctx.limits.max_grep_files,
                if all {
                    "; --all also searches ignored directories"
                } else {
                    ""
                }
            )));
        }
        let Ok(rel) = entry.path().strip_prefix(ctx.resolver.root()) else {
            continue;
        };
        // Un nom non UTF-8 ne peut pas être désigné par l'agent : ignoré,
        // sans interrompre le parcours.
        if rel.to_str().is_none() {
            continue;
        }
        files.push(crate::platform::path_to_slash(rel));
    }
    files.sort();
    let mut agg = FileStats::default();
    for entry_rel in files {
        // Parcours récursif (D1.4) : un fichier sensible est ignoré et
        // compté, jamais lu, même avec `--all`. Tout passe par le point
        // d'accès unique.
        let opened = match crate::access::open_file(&ctx.resolver, &ctx.sensibles, &entry_rel) {
            Ok(opened) => opened,
            Err(AccessError::Sensitive(_)) => {
                agg.skipped_sensitive += 1;
                continue;
            }
            // Chemin modifié pendant le parcours ou fichier spécial : ignoré.
            Err(AccessError::Denied(_)) => continue,
            Err(err) => return Err(err.into()),
        };
        if opened.len > ctx.limits.max_grep_file_bytes as u64 {
            agg.skipped_too_large += 1;
            continue;
        }
        let st = search_file(
            searcher,
            matcher,
            fmt,
            fmt.show_name(true),
            &entry_rel,
            &opened.file,
            out,
            global,
            limit,
        )?;
        agg.found |= st.found;
        agg.count += st.count;
        if st.overflow {
            agg.overflow = true;
            return Ok(agg);
        }
    }
    Ok(agg)
}

#[allow(clippy::too_many_arguments)]
fn search_slice(
    searcher: &mut grep::searcher::Searcher,
    matcher: &grep::regex::RegexMatcher,
    fmt: &Format,
    show_name: bool,
    label: &str,
    data: &[u8],
    out: &mut Vec<u8>,
    global: &mut usize,
    limit: usize,
) -> Result<FileStats, ExecError> {
    let mut sink = CollectSink {
        rel: label.to_string(),
        fmt,
        show_name,
        out,
        matcher,
        stats: FileStats::default(),
        global,
        limit,
    };
    searcher
        .search_slice(matcher, data, &mut sink)
        .map_err(|err| ExecError::Fail(format!("{label}: {err}")))?;
    Ok(sink.stats)
}

#[allow(clippy::too_many_arguments)]
fn search_file(
    searcher: &mut grep::searcher::Searcher,
    matcher: &grep::regex::RegexMatcher,
    fmt: &Format,
    show_name: bool,
    rel: &str,
    file: &std::fs::File,
    out: &mut Vec<u8>,
    global: &mut usize,
    limit: usize,
) -> Result<FileStats, ExecError> {
    let mut sink = CollectSink {
        rel: rel.to_string(),
        fmt,
        show_name,
        out,
        matcher,
        stats: FileStats::default(),
        global,
        limit,
    };
    searcher
        .search_file(matcher, file, &mut sink)
        .map_err(|err| ExecError::Fail(format!("{rel}: {err}")))?;
    Ok(sink.stats)
}

struct CollectSink<'a> {
    rel: String,
    fmt: &'a Format,
    show_name: bool,
    out: &'a mut Vec<u8>,
    matcher: &'a grep::regex::RegexMatcher,
    stats: FileStats,
    global: &'a mut usize,
    limit: usize,
}

impl CollectSink<'_> {
    /// Écrit une ligne : `nom:`, `numéro:` selon le format (`-` au lieu de
    /// `:` pour une ligne de contexte), puis le texte.
    fn line(&mut self, line_no: Option<u64>, mark: char, text: &str) {
        let mut line = String::new();
        if self.show_name {
            line.push_str(&self.rel);
            line.push(mark);
        }
        if let (true, Some(n)) = (self.fmt.line_number, line_no) {
            line.push_str(&n.to_string());
            line.push(mark);
        }
        line.push_str(text);
        line.push('\n');
        self.out.extend_from_slice(line.as_bytes());
    }
}

impl grep::searcher::Sink for CollectSink<'_> {
    type Error = std::io::Error;

    fn matched(
        &mut self,
        _searcher: &grep::searcher::Searcher,
        mat: &grep::searcher::SinkMatch<'_>,
    ) -> Result<bool, Self::Error> {
        self.stats.found = true;
        *self.global += 1;
        if *self.global > self.limit {
            self.stats.overflow = true;
            return Ok(false);
        }
        self.stats.count += 1;
        match self.fmt.mode {
            OutMode::Quiet => Ok(false),
            OutMode::Count | OutMode::FilesWith | OutMode::FilesWithout => Ok(true),
            OutMode::Lines => {
                let line_no = mat.line_number();
                let line = String::from_utf8_lossy(mat.bytes());
                let trimmed = line.trim_end_matches('\n');
                if self.fmt.only_matching {
                    let bytes = trimmed.as_bytes();
                    let mut pieces = Vec::new();
                    let mut at = 0usize;
                    while at <= bytes.len() {
                        match self.matcher.find_at(bytes, at) {
                            Ok(Some(m)) => {
                                // Comme GNU grep, `-o` n'affiche pas les
                                // correspondances vides.
                                if m.end() > m.start() {
                                    pieces.push(
                                        String::from_utf8_lossy(&bytes[m.start()..m.end()])
                                            .into_owned(),
                                    );
                                    at = m.end();
                                } else {
                                    at = m.end() + 1;
                                }
                            }
                            Ok(None) | Err(_) => break,
                        }
                    }
                    for piece in pieces {
                        self.line(line_no, ':', &piece);
                    }
                } else {
                    let text = trimmed.to_string();
                    self.line(line_no, ':', &text);
                }
                Ok(true)
            }
        }
    }

    fn context(
        &mut self,
        _searcher: &grep::searcher::Searcher,
        ctx: &grep::searcher::SinkContext<'_>,
    ) -> Result<bool, Self::Error> {
        if self.fmt.mode == OutMode::Lines {
            let line = String::from_utf8_lossy(ctx.bytes());
            let text = line.trim_end_matches('\n').to_string();
            self.line(ctx.line_number(), '-', &text);
        }
        Ok(true)
    }

    fn context_break(&mut self, _searcher: &grep::searcher::Searcher) -> Result<bool, Self::Error> {
        if self.fmt.mode == OutMode::Lines {
            self.out
                .extend_from_slice(format!("{}\n", self.fmt.sep).as_bytes());
        }
        Ok(true)
    }

    fn finish(
        &mut self,
        _searcher: &grep::searcher::Searcher,
        _fin: &grep::searcher::SinkFinish,
    ) -> Result<(), Self::Error> {
        match self.fmt.mode {
            OutMode::Count => {
                let count = self.stats.count.to_string();
                self.line(None, ':', &count);
            }
            OutMode::FilesWith if self.stats.found => {
                self.out
                    .extend_from_slice(format!("{}\n", self.rel).as_bytes());
            }
            OutMode::FilesWithout if !self.stats.found => {
                self.out
                    .extend_from_slice(format!("{}\n", self.rel).as_bytes());
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{execute, Ctx, ExecError, ExecOutcome, Limits};
    use crate::parse::parse_input;
    use crate::resolve::Resolver;
    use proptest::prelude::*;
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

    fn ctx_with(
        dir: &tempfile::TempDir,
        sensibles: crate::config::Sensibles,
        max_read: usize,
    ) -> Ctx {
        Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles,
            protected: Default::default(),
            limits: Limits {
                max_read_bytes: max_read,
                ..Limits::default()
            },
            trusted: None,
        }
    }

    #[test]
    fn grep_finds_matches_in_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "foo one\nbar\nfoo two\n").unwrap();
        let out = run_cmd(&dir, "grep foo a.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "foo one\nfoo two\n");
    }

    #[test]
    fn grep_no_match_is_code_1() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "nothing\n").unwrap();
        let out = run_cmd(&dir, "grep zzz a.txt").unwrap();
        assert_eq!(out.code, 1);
        assert_eq!(out.stdout, "");
    }

    #[test]
    fn grep_searches_directories_recursively() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/a.rs"), "let x = 1;\n").unwrap();
        fs::write(dir.path().join("b.txt"), "let y = 2;\n").unwrap();
        let out = run_cmd(&dir, "grep let .").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "b.txt:let y = 2;\nsrc/a.rs:let x = 1;\n");
    }

    #[test]
    fn grep_respects_gitignore_unless_all() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("keep.txt"), "hit\n").unwrap();
        fs::write(dir.path().join("ignored.log"), "hit\n").unwrap();
        fs::write(dir.path().join(".gitignore"), "ignored.log\n").unwrap();
        let out = run_cmd(&dir, "grep hit .").unwrap();
        assert_eq!(out.stdout, "keep.txt:hit\n");
        let out = run_cmd(&dir, "grep --all hit .").unwrap();
        assert!(out.stdout.contains("ignored.log:hit"));
        assert!(out.stdout.contains("keep.txt:hit"));
    }

    #[test]
    fn grep_supports_glob_paths() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hit\n").unwrap();
        fs::write(dir.path().join("b.rs"), "hit\n").unwrap();
        let out = run_cmd(&dir, "grep hit *.txt").unwrap();
        assert_eq!(out.stdout, "hit\n");
    }

    #[test]
    fn grep_denies_escape_and_sensitive() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            run_cmd(&dir, "grep x ../secret.txt").unwrap_err(),
            ExecError::Denied(_)
        ));
        fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
        let ctx = ctx_with(
            &dir,
            crate::config::Sensibles::new(&["*.env"]).unwrap(),
            1024 * 1024,
        );
        let node = parse_input("grep SECRET .env").unwrap();
        assert!(matches!(
            execute(&node, &ctx).unwrap_err(),
            ExecError::Denied(_)
        ));
    }

    #[test]
    fn grep_denies_oversized_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("big.txt"), vec![b'a'; 2048]).unwrap();
        let mut ctx = ctx_with(&dir, Default::default(), 1024 * 1024);
        ctx.limits.max_grep_file_bytes = 1024;
        let node = parse_input("grep a big.txt").unwrap();
        assert!(matches!(
            execute(&node, &ctx).unwrap_err(),
            ExecError::Limit(_)
        ));
    }

    #[test]
    fn grep_invalid_pattern_is_fail() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "grep '[' a.txt").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("invalid pattern")));
    }

    #[test]
    fn grep_missing_operands() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "grep").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("missing pattern")));
    }

    #[test]
    fn grep_reads_stdin_when_no_file_operand() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("in.txt"), "hello world\nfoo bar\n").unwrap();
        let out = run_cmd(&dir, "grep foo < in.txt").unwrap();
        assert_eq!(out.code, 0);
        assert!(out.stdout.contains("foo bar"));
        assert!(!out.stdout.contains("hello world"));
    }

    #[test]
    fn grep_skips_binary_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("bin.dat"), b"hit\0hit\n").unwrap();
        fs::write(dir.path().join("text.txt"), "hit\n").unwrap();
        let out = run_cmd(&dir, "grep hit .").unwrap();
        assert_eq!(out.stdout, "text.txt:hit\n");
    }

    // ---- flags ----

    #[test]
    fn grep_flag_i_case_insensitive() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("log.txt"), "ERROR one\nerror two\nok\n").unwrap();
        let out = run_cmd(&dir, "grep -i error log.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "ERROR one\nerror two\n");
        let out = run_cmd(&dir, "grep --ignore-case ERROR log.txt").unwrap();
        assert_eq!(out.stdout, "ERROR one\nerror two\n");
    }

    #[test]
    fn grep_flag_v_invert() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("log.txt"), "INFO a\nERROR b\nINFO c\n").unwrap();
        let out = run_cmd(&dir, "grep -v INFO log.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "ERROR b\n");
        let out = run_cmd(&dir, "grep -v 'INFO|ERROR' log.txt").unwrap();
        assert_eq!(out.code, 1);
        assert_eq!(out.stdout, "");
    }

    #[test]
    fn grep_flag_w_word() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "cat\nconcatenate\ncatapult\n").unwrap();
        let out = run_cmd(&dir, "grep -w cat a.txt").unwrap();
        assert_eq!(out.stdout, "cat\n");
    }

    #[test]
    fn grep_flag_x_whole_line() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "INFO\nINFO extra\n").unwrap();
        let out = run_cmd(&dir, "grep -x INFO a.txt").unwrap();
        assert_eq!(out.stdout, "INFO\n");
    }

    #[test]
    fn grep_flag_f_fixed_strings() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "a.b\naxb\na*b\n").unwrap();
        let out = run_cmd(&dir, "grep -F 'a.b' a.txt").unwrap();
        assert_eq!(out.stdout, "a.b\n");
        let out = run_cmd(&dir, "grep -F 'a*b' a.txt").unwrap();
        assert_eq!(out.stdout, "a*b\n");
        fs::write(dir.path().join("b.txt"), "x [ y\n").unwrap();
        let out = run_cmd(&dir, "grep -F '[' b.txt").unwrap();
        assert_eq!(out.stdout, "x [ y\n");
        let err = run_cmd(&dir, "grep '[' b.txt").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("invalid pattern")));
    }

    #[test]
    fn grep_flag_e_explicit_and_multiple_patterns_are_or() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "foo\nbar\nbaz\n").unwrap();
        let out = run_cmd(&dir, "grep -e foo -e bar a.txt").unwrap();
        assert_eq!(out.stdout, "foo\nbar\n");
        let out = run_cmd(&dir, "grep --regexp=foo --regexp bar a.txt").unwrap();
        assert_eq!(out.stdout, "foo\nbar\n");
        let out = run_cmd(&dir, "grep -efoo -ebar a.txt").unwrap();
        assert_eq!(out.stdout, "foo\nbar\n");
        fs::write(dir.path().join("bar"), "foo inside bar\n").unwrap();
        let out = run_cmd(&dir, "grep -e foo a.txt bar").unwrap();
        assert!(out.stdout.contains("a.txt:foo"));
        assert!(out.stdout.contains("bar:foo inside bar"));
    }

    #[test]
    fn grep_flag_e_is_noop_and_n_adds_line_numbers() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "foo one\nbar\n").unwrap();
        let plain = run_cmd(&dir, "grep foo a.txt").unwrap();
        assert_eq!(plain.stdout, "foo one\n");
        let out = run_cmd(&dir, "grep -E foo a.txt").unwrap();
        assert_eq!(out.stdout, plain.stdout);
        for cmd in [
            "grep -n foo a.txt",
            "grep --extended-regexp --line-number foo a.txt",
        ] {
            assert_eq!(run_cmd(&dir, cmd).unwrap().stdout, "1:foo one\n", "{cmd}");
        }
    }

    /// D5.13 : même sortie que GNU grep.
    #[test]
    fn grep_output_like_gnu_grep() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "x\ny\nx\n").unwrap();
        fs::write(dir.path().join("b.txt"), "x\n").unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/c.rs"), "x\n").unwrap();
        for (cmd, expected) in [
            // Entrée standard : la ligne seule, le nombre seul.
            ("cat a.txt | grep x", "x\nx\n"),
            ("cat a.txt | grep -c x", "2\n"),
            ("cat a.txt | grep -n x", "1:x\n3:x\n"),
            (
                "cat a.txt | grep -H x",
                "(standard input):x\n(standard input):x\n",
            ),
            ("cat a.txt | grep -l x", "(standard input)\n"),
            // Un fichier : pas de nom ; plusieurs : le nom.
            ("grep x a.txt", "x\nx\n"),
            ("grep -c x a.txt", "2\n"),
            ("grep -n x a.txt", "1:x\n3:x\n"),
            ("grep -c x a.txt b.txt", "a.txt:2\nb.txt:1\n"),
            ("grep -n x a.txt b.txt", "a.txt:1:x\na.txt:3:x\nb.txt:1:x\n"),
            ("grep x b.t*", "x\n"),
            ("grep x b.txt *.none", "b.txt:x\n"),
            ("grep x *.txt", "a.txt:x\na.txt:x\nb.txt:x\n"),
            // `-h` et `-H` forcent.
            ("grep -h x a.txt b.txt", "x\nx\nx\n"),
            ("grep --no-filename -c x a.txt b.txt", "2\n1\n"),
            ("grep -H x b.txt", "b.txt:x\n"),
            ("grep --with-filename -n x b.txt", "b.txt:1:x\n"),
            // Parcours d'un dossier : le nom de chaque fichier trouvé.
            ("grep x src", "src/c.rs:x\n"),
            ("grep -rh x src", "x\n"),
            // `-r` sans chemin : le dossier courant.
            ("grep -rl x", "a.txt\nb.txt\nsrc/c.rs\n"),
            ("grep -rc x", "a.txt:2\nb.txt:1\nsrc/c.rs:1\n"),
            // Contexte : `-` comme séparateur.
            ("grep -n -A1 y a.txt", "2:y\n3-x\n"),
            ("grep -A1 y a.txt b.txt", "a.txt:y\na.txt-x\n"),
            // `-o` : chaque correspondance non vide.
            ("grep -on x a.txt", "1:x\n3:x\n"),
        ] {
            let out = run_cmd(&dir, cmd).unwrap();
            assert_eq!(out.stdout, expected, "{cmd}");
        }
        // Espaces et `\r` de fin de ligne gardés.
        fs::write(dir.path().join("crlf.txt"), "x \r\n").unwrap();
        assert_eq!(run_cmd(&dir, "grep x crlf.txt").unwrap().stdout, "x \r\n");
    }

    #[test]
    fn grep_refused_flags_are_fail_with_message() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "x\n").unwrap();
        for cmd in [
            "grep -P 'x' a.txt",
            "grep -G x a.txt",
            "grep -z x a.txt",
            "grep -b x a.txt",
            "grep -R x .",
            "grep --text x a.txt",
            "grep --label=STDIN x a.txt",
            "grep --binary-files=text x a.txt",
            "grep --color x a.txt",
            "grep -Q x a.txt",
            "grep --nope x a.txt",
        ] {
            let err = run_cmd(&dir, cmd).unwrap_err();
            assert!(
                matches!(&err, ExecError::Fail(m) if m.contains("not supported") || m.contains("unrecognized")),
                "cmd {cmd:?} -> {err:?}"
            );
        }
        let err = run_cmd(&dir, "grep -P x a.txt").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("ERE")));
    }

    /// D5.19 révisée : `\|` est le « ou », comme dans GNU grep, avec ou sans
    /// `-E` ; littéral avec `-F`, et dans des crochets.
    #[test]
    fn grep_gnu_alternation() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "a\nb|c\nx\\|y\nz\n").unwrap();
        for cmd in [
            r"grep 'a\|b' a.txt",
            r"grep -E 'a\|b' a.txt",
            r"grep -e zz -e 'a\|b' a.txt",
        ] {
            let out = run_cmd(&dir, cmd).unwrap();
            assert_eq!(out.stdout, "a\nb|c\n", "{cmd}");
        }
        let out = run_cmd(&dir, r"grep -F 'b|' a.txt").unwrap();
        assert_eq!(out.stdout, "b|c\n");
        let out = run_cmd(&dir, r"grep -F 'x\|' a.txt").unwrap();
        assert_eq!(out.stdout, "x\\|y\n");
        // `\\|` : une barre oblique littérale, puis un « ou ».
        let out = run_cmd(&dir, r"grep -o 'x\\|y' a.txt").unwrap();
        assert_eq!(out.stdout, "x\\\ny\n");
        assert_eq!(super::gnu_alternation(r"a\|b"), "a|b");
        assert_eq!(super::gnu_alternation(r"a\\|b"), r"a\\|b");
        assert_eq!(super::gnu_alternation(r"[\|]x\|y"), r"[\|]x|y");
        assert_eq!(super::gnu_alternation(r"[]\|]\|z"), r"[]\|]|z");
    }

    #[test]
    fn grep_dash_alone_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "grep x -").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("stdin")));
    }

    #[test]
    fn grep_context_too_large_is_fail() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "x\n").unwrap();
        let err = run_cmd(&dir, "grep -C 101 x a.txt").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("too large")));
        let err = run_cmd(&dir, "grep --context=99999999999999999999 x a.txt").unwrap_err();
        assert!(
            matches!(err, ExecError::Fail(m) if m.contains("invalid number") || m.contains("too large"))
        );
        let err = run_cmd(&dir, "grep -m abc x a.txt").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("invalid number")));
        let err = run_cmd(&dir, "grep -m").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("requires an argument")));
    }

    #[test]
    fn grep_mode_priority_l_over_c() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "x\nx\n").unwrap();
        let out = run_cmd(&dir, "grep -c -l x a.txt").unwrap();
        assert_eq!(out.stdout, "a.txt\n");
    }

    #[test]
    fn grep_v_with_o_prints_nothing_but_code_zero() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hello\n").unwrap();
        let out = run_cmd(&dir, "grep -v -o x a.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "");
    }

    #[test]
    fn grep_flags_do_not_weaken_path_security() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            run_cmd(&dir, "grep -v x ../secret.txt").unwrap_err(),
            ExecError::Denied(_)
        ));
        // D5.26 : `/etc/passwd` désigne `etc/passwd` du repo.
        fs::create_dir_all(dir.path().join("etc")).unwrap();
        fs::write(dir.path().join("etc/passwd"), "x\n").unwrap();
        let out = run_cmd(&dir, "grep -i -l x /etc/passwd").unwrap();
        assert_eq!(out.stdout, "/etc/passwd\n", "{out:?}");
        fs::remove_dir_all(dir.path().join("etc")).unwrap();
        fs::write(dir.path().join(".env"), "SECRET=1\n").unwrap();
        let ctx = ctx_with(
            &dir,
            crate::config::Sensibles::new(&["*.env"]).unwrap(),
            1024 * 1024,
        );
        let node = parse_input("grep -i SECRET .env").unwrap();
        assert!(matches!(
            execute(&node, &ctx).unwrap_err(),
            ExecError::Denied(_)
        ));
    }

    #[test]
    fn grep_too_many_matches_is_limit_even_with_flags() {
        let dir = tempfile::tempdir().unwrap();
        let mut content = String::new();
        for _ in 0..50 {
            content.push_str("hit\n");
        }
        fs::write(dir.path().join("a.txt"), content).unwrap();
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits {
                max_grep_matches: 10,
                ..Limits::default()
            },
            trusted: None,
        };
        for cmd in ["grep hit a.txt", "grep -o hit a.txt", "grep -v zzz a.txt"] {
            let node = parse_input(cmd).unwrap();
            assert!(
                matches!(execute(&node, &ctx).unwrap_err(), ExecError::Limit(_)),
                "cmd {cmd:?} should hit the match limit"
            );
        }
    }

    /// Démo D5.10 : la limite de fichiers dit comment réduire la recherche.
    #[test]
    fn grep_file_limit_suggests_how_to_narrow() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..5 {
            fs::write(dir.path().join(format!("f{i}.txt")), "x\n").unwrap();
        }
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits {
                max_grep_files: 2,
                ..Limits::default()
            },
            trusted: None,
        };
        for (cmd, all) in [("grep -r x .", false), ("grep -r x . --all", true)] {
            let node = parse_input(cmd).unwrap();
            let err = execute(&node, &ctx).unwrap_err();
            assert!(
                matches!(&err, ExecError::Limit(m) if m.contains("--exclude-dir")
                    && m.contains("--all also") == all),
                "{cmd}: {err:?}"
            );
        }
    }

    #[test]
    fn grep_binary_skipped_even_with_invert() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("bin.dat"), b"hit\0hit\n").unwrap();
        let out = run_cmd(&dir, "grep -v zzz bin.dat").unwrap();
        assert_eq!(out.code, 1);
        assert_eq!(out.stdout, "");
    }

    #[test]
    fn grep_flags_work_on_globs_stdin_and_pipes() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "HIT\n").unwrap();
        fs::write(dir.path().join("b.rs"), "HIT\n").unwrap();
        let out = run_cmd(&dir, "grep -i hit *.txt").unwrap();
        assert_eq!(out.stdout, "HIT\n");
        fs::write(dir.path().join("in.txt"), "Foo Bar\nbaz\n").unwrap();
        let out = run_cmd(&dir, "grep -i foo < in.txt").unwrap();
        assert_eq!(out.stdout, "Foo Bar\n");
        let out = run_cmd(&dir, "cat in.txt | grep -v baz").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "Foo Bar\n");
        let out = run_cmd(&dir, "cat in.txt | grep -o -i foo").unwrap();
        assert_eq!(out.stdout, "Foo\n");
        let out = run_cmd(&dir, "grep -ia hit .").unwrap();
        assert!(out.stdout.contains("a.txt:HIT"));
        assert!(out.stdout.contains("b.rs:HIT"));
    }

    #[test]
    fn grep_include_filters_recursively_at_any_depth() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src/deep")).unwrap();
        fs::write(dir.path().join("a.rs"), "hit\n").unwrap();
        fs::write(dir.path().join("src/deep/b.rs"), "hit\n").unwrap();
        fs::write(dir.path().join("c.txt"), "hit\n").unwrap();
        let out = run_cmd(&dir, "grep --include=*.rs hit .").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "a.rs:hit\nsrc/deep/b.rs:hit\n");
    }

    #[test]
    fn grep_include_value_as_separate_arg() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.rs"), "hit\n").unwrap();
        fs::write(dir.path().join("b.txt"), "hit\n").unwrap();
        let out = run_cmd(&dir, "grep --include '*.rs' hit .").unwrap();
        assert_eq!(out.stdout, "a.rs:hit\n");
    }

    #[test]
    fn grep_exclude_and_include_combine() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/a.rs"), "hit\n").unwrap();
        fs::write(dir.path().join("src/a_test.rs"), "hit\n").unwrap();
        fs::write(dir.path().join("notes.txt"), "hit\n").unwrap();
        let out = run_cmd(&dir, "grep --include=*.rs --exclude=*_test.rs hit .").unwrap();
        assert_eq!(out.stdout, "src/a.rs:hit\n");
    }

    #[test]
    fn grep_exclude_dir_skips_whole_subtree() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("keep")).unwrap();
        fs::create_dir_all(dir.path().join("target/gen")).unwrap();
        fs::write(dir.path().join("keep/hit.txt"), "hit\n").unwrap();
        fs::write(dir.path().join("target/gen/hit.rs"), "hit\n").unwrap();
        let out = run_cmd(&dir, "grep --exclude-dir=target hit .").unwrap();
        assert_eq!(out.stdout, "keep/hit.txt:hit\n");
        let out = run_cmd(&dir, "grep --exclude-dir=gen hit .").unwrap();
        assert_eq!(out.stdout, "keep/hit.txt:hit\n");
    }

    #[test]
    fn grep_include_does_not_bypass_hidden_or_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".hidden.rs"), "hit\n").unwrap();
        fs::write(dir.path().join("visible.rs"), "hit\n").unwrap();
        fs::write(dir.path().join("ignored.log"), "hit\n").unwrap();
        fs::write(dir.path().join("keep.log"), "hit\n").unwrap();
        fs::write(dir.path().join(".gitignore"), "ignored.log\n").unwrap();
        let out = run_cmd(&dir, "grep --include=*.rs hit .").unwrap();
        assert_eq!(out.stdout, "visible.rs:hit\n");
        let out = run_cmd(&dir, "grep --include=*.log hit .").unwrap();
        assert_eq!(out.stdout, "keep.log:hit\n");
        let out = run_cmd(&dir, "grep -a --include=*.rs hit .").unwrap();
        assert_eq!(out.stdout, ".hidden.rs:hit\nvisible.rs:hit\n");
    }

    #[test]
    fn grep_glob_filters_do_not_apply_to_explicit_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("c.txt"), "hit\n").unwrap();
        let out = run_cmd(&dir, "grep --include=*.rs hit c.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "hit\n");
    }

    #[test]
    fn grep_glob_too_long_is_fail() {
        let dir = tempfile::tempdir().unwrap();
        let long = "a".repeat(super::MAX_GREP_GLOB_BYTES + 1);
        let err = run_cmd(&dir, &format!("grep --include={long} hit .")).unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("too long")));
    }

    #[test]
    fn grep_too_many_glob_filters_is_limit() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hit\n").unwrap();
        let mut cmd = String::from("grep");
        for i in 0..(super::DEFAULT_MAX_GREP_GLOBS + 1) {
            cmd.push_str(&format!(" --include=g{i}.rs"));
        }
        cmd.push_str(" hit .");
        let err = run_cmd(&dir, &cmd).unwrap_err();
        assert!(matches!(err, ExecError::Limit(ref m) if m.contains("too many glob filters")));
    }

    #[test]
    fn grep_invalid_glob_is_fail() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "hit\n").unwrap();
        let err = run_cmd(&dir, "grep --include='[a' hit .").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("invalid --include glob")));
        let err = run_cmd(&dir, "grep --exclude-dir='[a' hit .").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("invalid --exclude-dir glob")));
    }

    #[test]
    fn grep_glob_filters_never_read_outside_root() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("secret.txt"), "TOPSECRET\n").unwrap();
        if !crate::platform::testutil::symlink_or_skip(
            &outside.path().join("secret.txt"),
            &dir.path().join("link.txt"),
        ) {
            return;
        }
        fs::write(dir.path().join("inside.txt"), "hit\n").unwrap();
        let out = run_cmd(&dir, "grep --include=** TOPSECRET .").unwrap();
        assert_eq!(out.code, 1);
        assert_eq!(out.stdout, "");
        let out = run_cmd(&dir, "grep -a --include=** TOPSECRET .").unwrap();
        assert_eq!(out.code, 1);
        assert_eq!(out.stdout, "");
    }

    #[test]
    fn grep_file_flag_reads_patterns_one_per_line() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "alpha\nbeta\ngamma\n").unwrap();
        fs::write(dir.path().join("pats.txt"), "alpha\n\nbeta\n").unwrap();
        let out = run_cmd(&dir, "grep -f pats.txt a.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "alpha\nbeta\n");
        let out = run_cmd(&dir, "grep --file=pats.txt a.txt").unwrap();
        assert_eq!(out.stdout, "alpha\nbeta\n");
    }

    #[test]
    fn grep_file_and_e_combine_as_union() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "alpha\nbeta\ngamma\n").unwrap();
        fs::write(dir.path().join("pats.txt"), "alpha\n").unwrap();
        let out = run_cmd(&dir, "grep -e beta -f pats.txt a.txt").unwrap();
        assert_eq!(out.stdout, "alpha\nbeta\n");
        let out = run_cmd(&dir, "grep -f pats.txt --file pats.txt a.txt").unwrap();
        assert_eq!(out.stdout, "alpha\n");
    }

    #[test]
    fn grep_file_empty_without_e_is_fail() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("pats.txt"), "\n\n").unwrap();
        fs::write(dir.path().join("a.txt"), "x\n").unwrap();
        let err = run_cmd(&dir, "grep -f pats.txt a.txt").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("no patterns")));
    }

    #[test]
    fn grep_file_denies_sensitive_and_escape() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".env"), "alpha\n").unwrap();
        let ctx = ctx_with(
            &dir,
            crate::config::Sensibles::new(&["*.env"]).unwrap(),
            1024 * 1024,
        );
        let node = parse_input("grep -f .env x .").unwrap();
        assert!(matches!(
            execute(&node, &ctx).unwrap_err(),
            ExecError::Denied(_)
        ));
        let node = parse_input("grep --exclude-from=.env x .").unwrap();
        assert!(matches!(
            execute(&node, &ctx).unwrap_err(),
            ExecError::Denied(_)
        ));
        assert!(matches!(
            run_cmd(&dir, "grep -f ../pats.txt x .").unwrap_err(),
            ExecError::Denied(_)
        ));
    }

    #[test]
    fn grep_file_denies_oversized_and_rejects_non_utf8() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("big.txt"), vec![b'a'; 2048]).unwrap();
        let ctx = ctx_with(&dir, Default::default(), 1024);
        let node = parse_input("grep -f big.txt x .").unwrap();
        assert!(matches!(
            execute(&node, &ctx).unwrap_err(),
            ExecError::Limit(_)
        ));
        fs::write(dir.path().join("bad.bin"), vec![0xff, 0xfe, b'\n']).unwrap();
        let err = run_cmd(&dir, "grep -f bad.bin x .").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("UTF-8")));
    }

    #[test]
    fn grep_file_rejects_invalid_pattern_and_long_line() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "ok\n").unwrap();
        fs::write(dir.path().join("pats.txt"), "ok\n[\n").unwrap();
        let err = run_cmd(&dir, "grep -f pats.txt a.txt").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("invalid pattern")));
        let long = "a".repeat(super::MAX_GREP_PATTERN_BYTES + 1);
        fs::write(dir.path().join("long.txt"), format!("{long}\n")).unwrap();
        let err = run_cmd(&dir, "grep -f long.txt a.txt").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("too long")));
    }

    #[test]
    fn grep_too_many_patterns_from_file_is_limit() {
        let dir = tempfile::tempdir().unwrap();
        let mut pats = String::new();
        for i in 0..11 {
            pats.push_str(&format!("p{i}\n"));
        }
        fs::write(dir.path().join("pats.txt"), pats).unwrap();
        fs::write(dir.path().join("a.txt"), "p0\n").unwrap();
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits {
                max_grep_patterns: 10,
                ..Limits::default()
            },
            trusted: None,
        };
        let node = parse_input("grep -f pats.txt a.txt").unwrap();
        assert!(matches!(
            execute(&node, &ctx).unwrap_err(),
            ExecError::Limit(ref m) if m.contains("too many patterns")
        ));
    }

    #[test]
    fn grep_exclude_from_applies_globs_and_counts_toward_limit() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.rs"), "hit\n").unwrap();
        fs::write(dir.path().join("b.txt"), "hit\n").unwrap();
        fs::write(dir.path().join("ex.txt"), "*.txt\n\n").unwrap();
        let out = run_cmd(&dir, "grep --exclude-from=ex.txt hit .").unwrap();
        assert_eq!(out.stdout, "a.rs:hit\n");
        let out = run_cmd(&dir, "grep --exclude=*.md --exclude-from=ex.txt hit .").unwrap();
        assert_eq!(out.stdout, "a.rs:hit\n");
        let mut cmd = String::from("grep --exclude-from=ex.txt");
        for i in 0..super::DEFAULT_MAX_GREP_GLOBS {
            cmd.push_str(&format!(" --exclude=g{i}.x"));
        }
        cmd.push_str(" hit .");
        let err = run_cmd(&dir, &cmd).unwrap_err();
        assert!(matches!(err, ExecError::Limit(ref m) if m.contains("too many glob filters")));
        fs::write(dir.path().join("bad_ex.txt"), "[a\n").unwrap();
        let err = run_cmd(&dir, "grep --exclude-from=bad_ex.txt hit .").unwrap_err();
        assert!(matches!(err, ExecError::Fail(ref m) if m.contains("invalid --exclude-from glob")));
    }

    proptest! {
        #[test]
        fn proptest_glob_filters_never_list_symlink_escape(
            globs in proptest::collection::vec("[a-z*?_.]{1,10}", 0..6),
        ) {
            let dir = tempfile::tempdir().unwrap();
            let outside = tempfile::tempdir().unwrap();
            fs::write(outside.path().join("secret.txt"), "LEAKME\n").unwrap();
            if !crate::platform::testutil::symlink_or_skip(
                &outside.path().join("secret.txt"),
                &dir.path().join("link"),
            ) {
                return Ok(());
            }
            fs::write(dir.path().join("inside.txt"), "hit\n").unwrap();
            let mut cmd = String::from("grep");
            for g in &globs {
                cmd.push_str(&format!(" --include={g} --exclude={g}"));
            }
            cmd.push_str(" LEAKME .");
            let node = match parse_input(&cmd) {
                Ok(n) => n,
                Err(_) => return Ok(()),
            };
            let ctx = Ctx {
                resolver: Resolver::new(dir.path()).unwrap(),
                sensibles: Default::default(),
                protected: Default::default(),
                limits: Limits::default(),
                trusted: None,
            };
            match execute(&node, &ctx) {
                Ok(out) => {
                    let bytes = out.stdout.clone().into_bytes();
                    let stdout = String::from_utf8_lossy(&bytes);
                    prop_assert!(!stdout.contains("link"), "symlink escape listed: {stdout}");
                    prop_assert!(!stdout.contains("LEAKME"), "outside content leaked: {stdout}");
                }
                Err(ExecError::Fail(_)) | Err(ExecError::Denied(_)) => {}
                Err(other) => return Err(proptest::test_runner::TestCaseError::fail(format!("unexpected error: {other:?}"))),
            }
        }
    }

    proptest! {
        #[test]
        fn proptest_random_pattern_and_flag_never_panics(
            pattern in ".*",
            flag in prop::sample::select(vec!["-i", "-v", "-w", "-x", "-F", "-c", "-o", "-l", "-L", "-q", "-n", "-E", "-a", "-vi", "-cF", "--invert-match", "--count"]),
        ) {
            prop_assume!(!pattern.contains('\0'));
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("a.txt"), "hello ERROR world\nfoo bar\n").unwrap();
            let quoted = format!("'{}'", pattern.replace('\'', "'\\''"));
            let cmd = format!("grep {flag} -e {quoted} a.txt");
            let node = match parse_input(&cmd) {
                Ok(n) => n,
                Err(_) => return Ok(()),
            };
            let ctx = Ctx {
                resolver: Resolver::new(dir.path()).unwrap(),
                sensibles: Default::default(),
                protected: Default::default(),
                limits: Limits::default(),
                trusted: None,
            };
            match execute(&node, &ctx) {
                Ok(out) => {
                    prop_assert!(out.code == 0 || out.code == 1, "unexpected code {}", out.code);
                    prop_assert!(String::from_utf8(out.stdout.clone().into_bytes()).is_ok(), "stdout not utf8");
                }
                // fail-closed refusals are fine (usage error or security refusal);
                // anything else (limit) would be a bug for this tiny input
                Err(ExecError::Fail(_)) | Err(ExecError::Denied(_)) => {}
                Err(other) => return Err(proptest::test_runner::TestCaseError::fail(format!("unexpected error: {other:?}"))),
            }
        }
    }

    #[test]
    fn invalid_pattern_message_shows_the_pattern_as_written() {
        let err = super::pattern_error(
            "grep",
            &["7 (\\|phase 7".to_string()],
            "regex parse error:\n    (?:7 (|phase 7)\n    ^\nerror: unclosed group",
        );
        let ExecError::Fail(msg) = err else {
            panic!("fail attendu")
        };
        assert_eq!(
            msg,
            "grep: invalid pattern '7 (\\|phase 7': unclosed group ('(' opens a group in this dialect: write '\\(' for a literal '(')"
        );
        assert!(!msg.contains("(?:"));
    }
}
