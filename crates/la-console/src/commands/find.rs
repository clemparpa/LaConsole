//! `find` (D5.5) : un sous-ensemble en lecture seule.
//!
//! Prédicats `-name`, `-iname`, `-path`, `-type f|d`, `-maxdepth`,
//! `-mindepth`, combinés par « et » ; `.gitignore` et fichiers cachés
//! respectés sauf `--all`, comme `ls` et `grep`. Les fichiers sensibles sont
//! omis et comptés ; on n'entre jamais dans un dossier sensible. Aucune
//! action : `-exec`, `-delete`, `-print` et les autres sont refusés.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use globset::{GlobBuilder, GlobMatcher};

use super::{collect_paths, open_read, skipped_notice, Ctx, ExecError, RawOutput, Skipped};
use crate::access::Opened;
use crate::parse::{Arg, SimpleCommand};

/// Borne de la longueur d'un motif de `-name`, `-iname` ou `-path`.
const MAX_FIND_PATTERN_BYTES: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Dir,
}

#[derive(Debug, Clone)]
enum Pred {
    /// Motif sur le nom (dernier élément du chemin affiché).
    Name(GlobMatcher),
    /// Motif sur le chemin affiché entier ; `*` y traverse les `/`.
    Path(GlobMatcher),
    Type(Kind),
}

#[derive(Debug, Default)]
struct Query {
    all: bool,
    preds: Vec<Pred>,
    max_depth: Option<usize>,
    min_depth: usize,
}

fn fail(msg: impl std::fmt::Display) -> ExecError {
    ExecError::Fail(format!("find: {msg}"))
}

fn pattern(flag: &str, text: &str, case_insensitive: bool) -> Result<GlobMatcher, ExecError> {
    if text.len() > MAX_FIND_PATTERN_BYTES {
        return Err(fail(format!(
            "{flag}: pattern too long (max {MAX_FIND_PATTERN_BYTES} bytes)"
        )));
    }
    GlobBuilder::new(text)
        .literal_separator(false)
        .backslash_escape(true)
        .case_insensitive(case_insensitive)
        .build()
        .map(|glob| glob.compile_matcher())
        .map_err(|err| fail(format!("{flag}: invalid pattern: {err}")))
}

/// Refus d'un prédicat hors du sous-ensemble, avec la raison.
fn refused(flag: &str) -> ExecError {
    let why = match flag {
        "-exec" | "-execdir" | "-ok" | "-okdir" | "-delete" | "-print" | "-print0" | "-printf"
        | "-fprint" | "-fprint0" | "-fprintf" | "-fls" | "-ls" | "-prune" | "-quit" => {
            "actions are not supported: find only prints the matching paths"
        }
        "-o" | "-or" | "!" | "-not" | "(" | ")" => {
            "only 'and' is supported: predicates are combined implicitly"
        }
        "-L" | "-H" | "-follow" => "following symlinks is refused (escape vector)",
        _ => "not supported: use -name, -iname, -path, -type f|d, -maxdepth N, -mindepth N",
    };
    fail(format!("'{flag}': {why}"))
}

/// Sépare les chemins de départ (avant le premier prédicat) et la requête.
fn parse(args: &[Arg]) -> Result<(Query, Vec<&Arg>), ExecError> {
    let mut query = Query::default();
    let mut starts = Vec::new();
    let mut in_preds = false;
    let mut i = 0usize;
    let value = |i: &mut usize, flag: &str| -> Result<String, ExecError> {
        *i += 1;
        args.get(*i)
            .map(|arg| arg.text.clone())
            .ok_or_else(|| fail(format!("missing argument to '{flag}'")))
    };
    let depth = |flag: &str, text: &str| -> Result<usize, ExecError> {
        text.parse::<usize>()
            .map_err(|_| fail(format!("{flag}: invalid depth '{text}'")))
    };
    while i < args.len() {
        let text = args[i].text.as_str();
        let is_pred = !args[i].glob && (text.starts_with('-') || matches!(text, "!" | "(" | ")"));
        if text == "--all" {
            query.all = true;
        } else if !is_pred {
            if in_preds {
                return Err(fail(format!(
                    "unexpected argument '{text}': paths come before the predicates"
                )));
            }
            starts.push(&args[i]);
        } else {
            in_preds = true;
            match text {
                "-name" | "-iname" => {
                    let v = value(&mut i, text)?;
                    query
                        .preds
                        .push(Pred::Name(pattern(text, &v, text == "-iname")?));
                }
                "-path" | "-wholename" => {
                    let v = value(&mut i, text)?;
                    query.preds.push(Pred::Path(pattern(text, &v, false)?));
                }
                "-type" => {
                    let kind = match value(&mut i, text)?.as_str() {
                        "f" => Kind::File,
                        "d" => Kind::Dir,
                        other => {
                            return Err(fail(format!(
                                "-type {other}: only 'f' (file) and 'd' (directory) are supported"
                            )))
                        }
                    };
                    query.preds.push(Pred::Type(kind));
                }
                "-maxdepth" => query.max_depth = Some(depth(text, &value(&mut i, text)?)?),
                "-mindepth" => query.min_depth = depth(text, &value(&mut i, text)?)?,
                // « et » est implicite.
                "-a" | "-and" => {}
                other => return Err(refused(other)),
            }
        }
        i += 1;
    }
    Ok((query, starts))
}

impl Query {
    fn matches(&self, shown: &str, kind: Option<Kind>, depth: usize) -> bool {
        if depth < self.min_depth {
            return false;
        }
        let name = Path::new(shown)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(shown);
        self.preds.iter().all(|pred| match pred {
            Pred::Name(m) => m.is_match(name),
            Pred::Path(m) => m.is_match(shown),
            Pred::Type(want) => kind == Some(*want),
        })
    }
}

fn kind_of(file_type: Option<std::fs::FileType>) -> Option<Kind> {
    match file_type {
        Some(t) if t.is_file() => Some(Kind::File),
        Some(t) if t.is_dir() => Some(Kind::Dir),
        _ => None,
    }
}

/// Chemin affiché pour une entrée : le départ tel qu'il est écrit, suivi du
/// chemin sous lui (`.` donne `./src/a.rs`, comme GNU find).
fn shown(start: &str, sub: &str) -> String {
    if sub.is_empty() {
        start.to_string()
    } else if start.ends_with('/') {
        format!("{start}{sub}")
    } else {
        format!("{start}/{sub}")
    }
}

pub(crate) fn run(
    cmd: &SimpleCommand,
    _input: &[u8],
    ctx: &Ctx,
    _quota: &Arc<crate::sink::DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let (query, start_args) = parse(&cmd.argv[1..])?;
    let here = Arg {
        text: ".".to_string(),
        glob: false,
    };
    let start_args = if start_args.is_empty() {
        vec![&here]
    } else {
        start_args
    };
    let starts = collect_paths(ctx, start_args)?;
    let mut stderr = starts.notice("find");
    let mut code = u16::from(starts.has_unmatched());
    let skipped = Arc::new(AtomicUsize::new(starts.skipped_sensitive));
    let mut stdout = Vec::new();
    let mut seen = 0usize;
    for start in &starts.list {
        match walk(ctx, &query, start, &skipped, &mut seen, &mut stdout) {
            Ok(()) => {}
            Err(ExecError::Denied(msg)) => return Err(ExecError::Denied(msg)),
            Err(ExecError::Limit(msg)) => return Err(ExecError::Limit(msg)),
            Err(ExecError::Fail(msg)) => {
                code = 1;
                stderr.extend_from_slice(format!("find: {msg}\n").as_bytes());
            }
        }
    }
    stderr.extend_from_slice(
        skipped_notice("find", skipped.load(Ordering::Relaxed), Skipped::Sensitive).as_bytes(),
    );
    Ok(RawOutput {
        code,
        stdout,
        stderr,
    })
}

fn walk(
    ctx: &Ctx,
    query: &Query,
    start: &str,
    skipped: &Arc<AtomicUsize>,
    seen: &mut usize,
    out: &mut Vec<u8>,
) -> Result<(), ExecError> {
    let resolved = ctx
        .resolver
        .resolve_read(start)
        .map_err(|err| ExecError::Denied(format!("{start}: {err}")))?;
    let meta = std::fs::symlink_metadata(&resolved).map_err(|err| fail_io(start, &err))?;
    if ctx.sensibles.is_sensitive(start, meta.is_dir()) {
        skipped.fetch_add(1, Ordering::Relaxed);
        return Ok(());
    }
    if !meta.is_dir() {
        if query.matches(start, kind_of(Some(meta.file_type())), 0) {
            out.extend_from_slice(format!("{start}\n").as_bytes());
        }
        return Ok(());
    }
    let target = match open_read(ctx, start)? {
        Opened::Dir(target) => target,
        Opened::File(_) => return Ok(()),
    };
    let all = query.all;
    let mut walker = ignore::WalkBuilder::new(&target);
    walker
        .max_depth(query.max_depth)
        .follow_links(false)
        .parents(false)
        .require_git(false)
        .hidden(!all)
        .ignore(!all)
        .git_ignore(!all)
        .git_global(!all)
        .git_exclude(!all)
        .sort_by_file_name(|a, b| a.cmp(b));
    // On n'entre jamais dans un dossier sensible ; un fichier sensible est
    // omis. Les deux sont comptés (D1.4).
    let root = ctx.resolver.root().to_path_buf();
    let sensibles = ctx.sensibles.clone();
    let counter = Arc::clone(skipped);
    walker.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        let Ok(rel) = entry.path().strip_prefix(&root) else {
            return false;
        };
        let is_dir = entry.file_type().is_some_and(|t| t.is_dir());
        let sensitive = sensibles.is_sensitive(&crate::platform::path_to_slash(rel), is_dir);
        if sensitive {
            counter.fetch_add(1, Ordering::Relaxed);
        }
        !sensitive
    });
    for entry in walker.build() {
        let entry = entry.map_err(|err| ExecError::Fail(super::walk_error(ctx, start, &err)))?;
        *seen += 1;
        if *seen > ctx.limits.max_ls_entries {
            return Err(ExecError::Limit(format!(
                "find: too many entries (max {})",
                ctx.limits.max_ls_entries
            )));
        }
        let Ok(rel) = entry.path().strip_prefix(ctx.resolver.root()) else {
            continue;
        };
        // Un nom non UTF-8 ne peut pas être désigné par l'agent : ignoré.
        let Some(rel) = rel.to_str().map(|_| crate::platform::path_to_slash(rel)) else {
            continue;
        };
        // Un lien qui sort du root n'est pas montré, comme pour `ls`.
        if entry.depth() > 0 && ctx.resolver.resolve_read(&rel).is_err() {
            continue;
        }
        let Ok(sub) = entry.path().strip_prefix(&target) else {
            continue;
        };
        let shown = shown(start, &crate::platform::path_to_slash(sub));
        if query.matches(&shown, kind_of(entry.file_type()), entry.depth()) {
            out.extend_from_slice(shown.as_bytes());
            out.push(b'\n');
        }
    }
    Ok(())
}

fn fail_io(start: &str, err: &std::io::Error) -> ExecError {
    if err.kind() == std::io::ErrorKind::NotFound {
        ExecError::Fail(format!("'{start}': No such file or directory"))
    } else {
        ExecError::Fail(format!("'{start}': {}", err.kind()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{execute, Ctx, ExecError, ExecOutcome, Limits};
    use crate::parse::parse_input;
    use crate::resolve::Resolver;
    use std::fs;

    fn ctx(dir: &tempfile::TempDir) -> Ctx {
        Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: crate::config::Sensibles::new(&["*.env", "secrets/"]).unwrap(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: None,
        }
    }

    fn run(dir: &tempfile::TempDir, cmd: &str) -> Result<ExecOutcome, ExecError> {
        execute(&parse_input(cmd).unwrap(), &ctx(dir))
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        fs::create_dir_all(root.join("secrets")).unwrap();
        fs::create_dir_all(root.join(".hidden")).unwrap();
        fs::write(root.join("src/a.rs"), "").unwrap();
        fs::write(root.join("src/B.RS"), "").unwrap();
        fs::write(root.join("src/deep/c.rs"), "").unwrap();
        fs::write(root.join("src/notes.txt"), "").unwrap();
        fs::write(root.join("secrets/key.rs"), "").unwrap();
        fs::write(root.join(".hidden/h.rs"), "").unwrap();
        fs::write(root.join("app.env"), "").unwrap();
        fs::write(root.join("build.log"), "").unwrap();
        fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        dir
    }

    #[test]
    fn find_lists_like_gnu_find() {
        let dir = repo();
        for (cmd, expected) in [
            (
                "find src",
                "src\nsrc/B.RS\nsrc/a.rs\nsrc/deep\nsrc/deep/c.rs\nsrc/notes.txt\n",
            ),
            (
                "find src/",
                "src/\nsrc/B.RS\nsrc/a.rs\nsrc/deep\nsrc/deep/c.rs\nsrc/notes.txt\n",
            ),
            ("find src -name '*.rs'", "src/a.rs\nsrc/deep/c.rs\n"),
            (
                "find src -iname '*.rs'",
                "src/B.RS\nsrc/a.rs\nsrc/deep/c.rs\n",
            ),
            ("find src -type d", "src\nsrc/deep\n"),
            (
                "find src -type f -maxdepth 1 -name '*.txt'",
                "src/notes.txt\n",
            ),
            ("find src -mindepth 2", "src/deep/c.rs\n"),
            ("find src -maxdepth 0", "src\n"),
            ("find src -path '*deep*'", "src/deep\nsrc/deep/c.rs\n"),
            ("find src -path 'src/*.rs'", "src/a.rs\nsrc/deep/c.rs\n"),
            (
                "find src -name '*.rs' -a -type f",
                "src/a.rs\nsrc/deep/c.rs\n",
            ),
            ("find src/a.rs", "src/a.rs\n"),
            ("find src/a.rs -type d", ""),
            ("find . -maxdepth 1 -type d", ".\n./src\n"),
            // `.gitignore` est un fichier caché : seulement avec `--all`.
            ("find -maxdepth 1 -type f", ""),
            (
                "find --all -maxdepth 1 -type f",
                "./.gitignore\n./build.log\n",
            ),
            ("find s* -maxdepth 0", "src\n"),
        ] {
            let out = run(&dir, cmd).unwrap();
            assert_eq!(out.stdout, expected, "{cmd}");
        }
    }

    #[test]
    fn find_respects_gitignore_and_hidden_unless_all() {
        let dir = repo();
        let out = run(&dir, "find . -name '*.log'").unwrap();
        assert_eq!(out.stdout, "");
        let out = run(&dir, "find . --all -name '*.log'").unwrap();
        assert_eq!(out.stdout, "./build.log\n");
        let out = run(&dir, "find --all . -name 'h.rs'").unwrap();
        assert_eq!(out.stdout, "./.hidden/h.rs\n");
    }

    #[test]
    fn find_omits_and_counts_sensitive_entries() {
        let dir = repo();
        let out = run(&dir, "find . --all -name '*'").unwrap();
        assert!(!out.stdout.contains("app.env"), "{}", out.stdout);
        assert!(!out.stdout.contains("secrets"), "{}", out.stdout);
        assert_eq!(out.stderr, "find: 2 fichiers sensibles ignorés\n");
        let out = run(&dir, "find app.env secrets").unwrap();
        assert_eq!(out.stdout, "");
        assert_eq!(out.stderr, "find: 2 fichiers sensibles ignorés\n");
        assert_eq!(out.code, 0);
    }

    #[test]
    fn find_refuses_actions_and_unknown_predicates() {
        let dir = repo();
        for (cmd, why) in [
            ("find . -exec cat", "actions"),
            ("find . -delete", "actions"),
            ("find . -print", "actions"),
            ("find . -name a -o -name b", "only 'and'"),
            ("find . ! -name a", "only 'and'"),
            ("find -L .", "symlinks"),
            ("find . -size +1k", "not supported"),
            ("find . -type l", "only 'f'"),
            ("find . -maxdepth x", "invalid depth"),
            ("find . -name", "missing argument"),
            ("find . -name a src", "paths come before"),
            ("find . -name '['", "invalid pattern"),
        ] {
            let err = run(&dir, cmd).unwrap_err();
            assert!(
                matches!(&err, ExecError::Fail(m) if m.contains(why)),
                "{cmd}: {err:?}"
            );
        }
    }

    #[test]
    fn find_never_leaves_the_root() {
        let dir = repo();
        for cmd in ["find ..", "find ../x -name a"] {
            assert!(matches!(run(&dir, cmd), Err(ExecError::Denied(_))), "{cmd}");
        }
        // D5.26 : `/` est la racine du repo.
        let out = run(&dir, "find / -name a.rs").unwrap();
        assert_eq!(out.stdout, "/src/a.rs\n");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", dir.path().join("src/dehors")).unwrap();
            let out = run(&dir, "find src").unwrap();
            assert!(!out.stdout.contains("dehors"), "{}", out.stdout);
        }
        let out = run(&dir, "find nope").unwrap();
        assert_eq!(out.code, 1);
        assert_eq!(out.stderr, "find: 'nope': No such file or directory\n");
    }

    #[test]
    fn find_is_bounded() {
        let dir = repo();
        let mut ctx = ctx(&dir);
        ctx.limits.max_ls_entries = 3;
        let err = execute(&parse_input("find src").unwrap(), &ctx).unwrap_err();
        assert!(matches!(err, ExecError::Limit(m) if m.contains("too many entries")));
    }
}
