use std::fs::Metadata;
use std::time::UNIX_EPOCH;

use super::{collect_names, open_read, Ctx, ExecError, RawOutput};
use crate::access::Opened;
use crate::parse::{Arg, SimpleCommand};

#[derive(Debug, Default, Clone, Copy)]
struct Opts {
    all: bool,
    long: bool,
}

pub(crate) fn run(
    cmd: &SimpleCommand,
    _input: &[u8],
    ctx: &Ctx,
    _quota: &std::sync::Arc<crate::sink::DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let mut opts = Opts::default();
    let mut positional: Vec<&Arg> = Vec::new();
    let mut opts_done = false;
    for arg in &cmd.argv[1..] {
        let text = arg.text.as_str();
        let is_opt = !opts_done && !arg.glob && text.starts_with('-') && text.len() > 1;
        if !is_opt {
            positional.push(arg);
        } else if text == "--" {
            opts_done = true;
        } else if text == "--all" {
            opts.all = true;
        } else if text.starts_with("--") {
            return Err(unrecognized(text));
        } else {
            for c in text[1..].chars() {
                match c {
                    'a' => opts.all = true,
                    'l' => opts.long = true,
                    // Une entrée par ligne : déjà le cas.
                    '1' => {}
                    _ => return Err(unrecognized(&format!("-{c}"))),
                }
            }
        }
    }
    let names = collect_names(ctx, positional.iter().copied())?;
    let mut stderr = names.notice("ls");
    let mut code = u16::from(names.has_unmatched());
    // Comme sous bash, un glob sans correspondance reste un argument : il
    // compte pour décider d'afficher les en-têtes.
    let operands = names.list.len() + names.unmatched.len();
    let mut paths = names.list;
    if positional.is_empty() {
        paths.push(".".to_string());
    }
    // Comme GNU ls (D5.14) : les arguments sont triés, les fichiers d'abord,
    // puis un bloc par dossier.
    paths.sort();

    let mut files: Vec<Entry> = Vec::new();
    let mut dirs: Vec<(String, Vec<Entry>)> = Vec::new();
    for path in &paths {
        match classify(ctx, path, opts) {
            Ok(Listed::File(entry)) => files.push(entry),
            Ok(Listed::Dir(entries)) => dirs.push((path.clone(), entries)),
            Err(ExecError::Denied(msg)) => return Err(ExecError::Denied(msg)),
            Err(ExecError::Limit(msg)) => return Err(ExecError::Limit(msg)),
            Err(ExecError::Fail(msg)) => {
                code = 1;
                stderr.extend_from_slice(format!("ls: {msg}\n").as_bytes());
            }
        }
    }
    let mut stdout = Vec::new();
    write_entries(&mut stdout, &files);
    let headers = operands > 1;
    for (dir, entries) in &dirs {
        if headers {
            if !stdout.is_empty() {
                stdout.push(b'\n');
            }
            stdout.extend_from_slice(format!("{dir}:\n").as_bytes());
        }
        write_entries(&mut stdout, entries);
    }
    Ok(RawOutput {
        code,
        stdout,
        stderr,
    })
}

fn unrecognized(opt: &str) -> ExecError {
    ExecError::Fail(format!("ls: unrecognized option '{opt}'"))
}

/// A name, with its `-l` details when asked.
type Entry = (String, Option<Long>);

/// What an operand of `ls` gives: itself (a file), or its entries (a
/// directory).
enum Listed {
    File(Entry),
    Dir(Vec<Entry>),
}

/// One line of `ls -l`: what is shown of an entry. Never the owner, never
/// the target of a link (it may name a path of the host).
#[derive(Debug)]
struct Long {
    kind: char,
    /// `None` for a sensitive entry: its size and date stay hidden.
    detail: Option<(u64, String)>,
}

fn long_of(meta: &Metadata, sensitive: bool) -> Long {
    let kind = if meta.is_symlink() {
        'l'
    } else if meta.is_dir() {
        'd'
    } else {
        '-'
    };
    let detail = (!sensitive).then(|| (meta.len(), mtime(meta)));
    Long { kind, detail }
}

/// Modification date, UTC, `YYYY-MM-DD HH:MM` (like
/// `ls -l --time-style=long-iso`, without depending on a time zone).
fn mtime(meta: &Metadata) -> String {
    let Some(secs) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
    else {
        return "????-??-?? ??:??".to_string();
    };
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60
    )
}

/// Date of the proleptic Gregorian calendar from a day count since
/// 1970-01-01 (algorithm of Howard Hinnant, `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Writes the entries, one per line; with `-l`, sizes are right-aligned on
/// the widest one.
fn write_entries(out: &mut Vec<u8>, entries: &[Entry]) {
    let width = entries
        .iter()
        .filter_map(|(_, long)| long.as_ref()?.detail.as_ref())
        .map(|(size, _)| size.to_string().len())
        .max()
        .unwrap_or(1);
    for (name, long) in entries {
        let line = match long {
            None => format!("{name}\n"),
            Some(Long {
                kind,
                detail: Some((size, date)),
            }) => format!("{kind} {size:>width$} {date} {name}\n"),
            Some(Long { kind, detail: None }) => {
                format!("{kind} {:>width$} {:16} {name}\n", "?", "?")
            }
        };
        out.extend_from_slice(line.as_bytes());
    }
}

fn classify(ctx: &Ctx, rel: &str, opts: Opts) -> Result<Listed, ExecError> {
    // `ls` n'affiche que des noms, jamais de contenu : un fichier, même
    // sensible, est affiché sans être ouvert (D1.4). Un dossier passe par le
    // point d'accès unique ; entrer dans un dossier sensible est refusé.
    let resolved = ctx
        .resolver
        .resolve_read(rel)
        .map_err(|err| ExecError::Denied(format!("{rel}: {err}")))?;
    let meta = std::fs::symlink_metadata(&resolved)
        .map_err(|err| ExecError::Fail(format!("{rel}: {err}")))?;
    // D6b.8 (défaut 9) : un autre chemin vers un fichier sensible (lien,
    // autre forme du nom) ne montre ni sa taille ni sa date.
    if opts.long {
        let real = resolved
            .strip_prefix(ctx.resolver.root())
            .map(crate::platform::path_to_slash)
            .unwrap_or_default();
        if !ctx.sensibles.is_sensitive(rel, meta.is_dir())
            && ctx.sensibles.is_sensitive(&real, meta.is_dir())
        {
            return Err(ExecError::Denied(format!("sensitive file: {rel}")));
        }
    }
    let single = |meta: &Metadata| {
        let long = opts
            .long
            .then(|| long_of(meta, ctx.sensibles.is_sensitive(rel, meta.is_dir())));
        Listed::File((rel.to_string(), long))
    };
    if !meta.is_dir() {
        return Ok(single(&meta));
    }
    let target = match open_read(ctx, rel)? {
        Opened::Dir(target) => target,
        Opened::File(_) => return Ok(single(&meta)),
    };
    let all = opts.all;
    let mut walker = ignore::WalkBuilder::new(&target);
    walker
        .max_depth(Some(1))
        .follow_links(false)
        .parents(false)
        .require_git(false)
        .hidden(!all)
        .ignore(!all)
        .git_ignore(!all)
        .git_global(!all)
        .git_exclude(!all);
    let mut entries: Vec<Entry> = Vec::new();
    for entry in walker.build() {
        let entry = entry.map_err(|err| ExecError::Fail(super::walk_error(ctx, rel, &err)))?;
        if entry.depth() == 0 {
            continue;
        }
        let Some(name) = entry.file_name().to_str() else {
            continue;
        };
        let Ok(entry_rel) = entry.path().strip_prefix(ctx.resolver.root()) else {
            continue;
        };
        let entry_rel = crate::platform::path_to_slash(entry_rel);
        if ctx.resolver.resolve_read(&entry_rel).is_err() {
            continue;
        }
        let long = if opts.long {
            let meta = entry
                .metadata()
                .map_err(|err| ExecError::Fail(super::walk_error(ctx, &entry_rel, &err)))?;
            let sensitive = ctx.sensibles.is_sensitive(&entry_rel, meta.is_dir());
            Some(long_of(&meta, sensitive))
        } else {
            None
        };
        entries.push((name.to_string(), long));
        if entries.len() > ctx.limits.max_ls_entries {
            return Err(ExecError::Limit(format!(
                "ls: too many entries (max {})",
                ctx.limits.max_ls_entries
            )));
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(Listed::Dir(entries))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{execute, Limits};
    use crate::parse::parse_input;
    use crate::resolve::Resolver;
    use std::fs;

    fn run_cmd(dir: &tempfile::TempDir, cmd: &str) -> Result<super::super::ExecOutcome, ExecError> {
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
    fn lists_root_entries_sorted() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("b.txt"), b"").unwrap();
        fs::write(dir.path().join("a.txt"), b"").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        let out = run_cmd(&dir, "ls").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "a.txt\nb.txt\nsub\n");
    }

    #[test]
    fn lists_subdirectory() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/x.rs"), b"").unwrap();
        let out = run_cmd(&dir, "ls src").unwrap();
        assert_eq!(out.stdout, "x.rs\n");
    }

    #[test]
    fn file_argument_prints_its_path() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"").unwrap();
        let out = run_cmd(&dir, "ls a.txt").unwrap();
        assert_eq!(out.stdout, "a.txt\n");
    }

    #[test]
    fn hidden_entries_only_with_all() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("visible.txt"), b"").unwrap();
        fs::write(dir.path().join(".hidden"), b"").unwrap();
        let out = run_cmd(&dir, "ls").unwrap();
        assert_eq!(out.stdout, "visible.txt\n");
        let out = run_cmd(&dir, "ls --all").unwrap();
        assert_eq!(out.stdout, ".hidden\nvisible.txt\n");
    }

    #[test]
    fn respects_gitignore_unless_all() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("keep.txt"), b"").unwrap();
        fs::write(dir.path().join("target.log"), b"").unwrap();
        fs::write(dir.path().join(".gitignore"), "target.log\n").unwrap();
        let out = run_cmd(&dir, "ls").unwrap();
        assert_eq!(out.stdout, "keep.txt\n");
        let out = run_cmd(&dir, "ls --all").unwrap();
        assert!(out.stdout.contains("target.log"));
        assert!(out.stdout.contains("keep.txt"));
    }

    #[test]
    fn denies_parent_dir_escape() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "ls ..").unwrap_err();
        assert!(matches!(err, ExecError::Denied(_)));
    }

    #[test]
    fn shows_sensitive_file_name_but_denies_sensitive_dir() {
        // D1.4 : `ls` affiche toujours le nom ; entrer dans un dossier
        // sensible reste refusé.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".env"), b"X=1").unwrap();
        fs::create_dir(dir.path().join(".aws")).unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let sensibles = crate::config::Sensibles::new(&["*.env", ".aws/"]).unwrap();
        let ctx = Ctx {
            resolver,
            sensibles,
            protected: Default::default(),
            limits: Limits::default(),
            trusted: None,
        };
        let node = parse_input("ls .env").unwrap();
        assert_eq!(execute(&node, &ctx).unwrap().stdout, ".env\n");
        let node = parse_input("ls .aws").unwrap();
        let err = execute(&node, &ctx).unwrap_err();
        assert!(matches!(err, ExecError::Denied(_)));
    }

    #[test]
    fn missing_path_is_code_1() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "ls nope").unwrap();
        assert_eq!(out.code, 1);
        assert!(out.stderr.contains("nope"));
    }

    #[test]
    fn unknown_option_is_fail() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "ls --bogus").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("--bogus")));
    }

    #[test]
    fn supports_glob_arguments() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/a.rs"), b"").unwrap();
        fs::write(dir.path().join("src/b.rs"), b"").unwrap();
        fs::write(dir.path().join("top.txt"), b"").unwrap();
        let out = run_cmd(&dir, "ls src/*.rs").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "src/a.rs\nsrc/b.rs\n");
    }

    #[test]
    fn long_listing_shows_kind_size_and_date_never_the_owner() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"12345").unwrap();
        fs::write(dir.path().join("big.txt"), vec![b'x'; 1234]).unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        for cmd in ["ls -l", "ls -l .", "ls -1l"] {
            let out = run_cmd(&dir, cmd).unwrap();
            let lines: Vec<&str> = out.stdout.lines().collect();
            assert_eq!(lines.len(), 3, "{cmd}: {}", out.stdout);
            assert!(lines[0].starts_with("-    5 "), "{}", lines[0]);
            assert!(lines[0].ends_with(" a.txt"), "{}", lines[0]);
            assert!(lines[1].starts_with("- 1234 "), "{}", lines[1]);
            assert!(lines[2].starts_with("d "), "{}", lines[2]);
            assert!(lines[2].ends_with(" src"), "{}", lines[2]);
            // `- 1234 2026-12-04 10:31 big.txt`
            let date = &lines[1][7..23];
            assert_eq!(date.len(), 16);
            assert_eq!(&date[4..5], "-");
            assert_eq!(&date[10..11], " ");
            assert_eq!(&date[13..14], ":");
        }
        let out = run_cmd(&dir, "ls -l a.txt").unwrap();
        assert!(out.stdout.starts_with("- 5 "), "{}", out.stdout);
        assert!(out.stdout.ends_with(" a.txt\n"), "{}", out.stdout);
        let out = run_cmd(&dir, "ls -la").unwrap();
        assert_eq!(out.stdout.lines().count(), 3);
        let out = run_cmd(&dir, "ls -al --all").unwrap();
        assert_eq!(out.stdout.lines().count(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn long_listing_never_shows_a_link_target_nor_a_sensitive_size() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".env"), b"SECRET=1").unwrap();
        fs::write(dir.path().join("cible.txt"), b"x").unwrap();
        std::os::unix::fs::symlink("cible.txt", dir.path().join("lien")).unwrap();
        // Un lien vers l'extérieur n'est pas listé du tout.
        std::os::unix::fs::symlink("/etc/hosts", dir.path().join("dehors")).unwrap();
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: crate::config::Sensibles::new(&["*.env"]).unwrap(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: None,
        };
        let out = execute(&parse_input("ls -la").unwrap(), &ctx).unwrap();
        assert!(!out.stdout.contains("dehors"), "{}", out.stdout);
        assert!(!out.stdout.contains("->"), "{}", out.stdout);
        let lines: Vec<&str> = out.stdout.lines().collect();
        assert_eq!(lines.len(), 3, "{}", out.stdout);
        assert_eq!(lines[0], format!("- ? {:16} .env", "?"));
        assert!(lines[1].starts_with("- 1 "), "{}", lines[1]);
        assert!(lines[2].starts_with("l 9 "), "{}", lines[2]);
        assert!(lines[2].ends_with(" lien"), "{}", lines[2]);
        let out = execute(&parse_input("ls -l .env").unwrap(), &ctx).unwrap();
        assert_eq!(out.stdout, format!("- ? {:16} .env\n", "?"));
    }

    #[test]
    fn civil_dates_are_exact() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(20_791), (2026, 12, 4));
    }

    #[test]
    fn options_end_with_double_dash() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("-l"), b"").unwrap();
        let out = run_cmd(&dir, "ls -- -l").unwrap();
        assert_eq!(out.stdout, "-l\n");
        let err = run_cmd(&dir, "ls -lR").unwrap_err();
        assert!(matches!(err, ExecError::Fail(m) if m.contains("'-R'")));
    }

    /// D5.14 : comme un shell, les fichiers d'abord, puis un bloc par
    /// dossier, précédé d'une ligne vide et de l'en-tête `dossier:`.
    #[test]
    fn several_operands_list_files_then_one_block_per_directory() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("src/sub")).unwrap();
        fs::create_dir(dir.path().join("docs")).unwrap();
        fs::create_dir(dir.path().join("vide")).unwrap();
        fs::write(dir.path().join("src/a.rs"), b"").unwrap();
        fs::write(dir.path().join("src/sub/b.rs"), b"").unwrap();
        fs::write(dir.path().join("docs/x.md"), b"").unwrap();
        fs::write(dir.path().join("z.txt"), b"").unwrap();
        for (cmd, expected) in [
            ("ls src", "a.rs\nsub\n"),
            ("ls src docs", "docs:\nx.md\n\nsrc:\na.rs\nsub\n"),
            ("ls z.txt src", "z.txt\n\nsrc:\na.rs\nsub\n"),
            ("ls src/*", "src/a.rs\n\nsrc/sub:\nb.rs\n"),
            ("ls src vide", "src:\na.rs\nsub\n\nvide:\n"),
            ("ls src src", "src:\na.rs\nsub\n\nsrc:\na.rs\nsub\n"),
        ] {
            let out = run_cmd(&dir, cmd).unwrap();
            assert_eq!(out.stdout, expected, "{cmd}");
            assert_eq!(out.code, 0, "{cmd}");
        }
        // Un argument absent compte, comme sous bash.
        let out = run_cmd(&dir, "ls nope src").unwrap();
        assert_eq!(out.code, 1);
        assert_eq!(out.stdout, "src:\na.rs\nsub\n");
        assert!(out.stderr.contains("nope"));
        let out = run_cmd(&dir, "ls *.none src").unwrap();
        assert_eq!(out.stdout, "src:\na.rs\nsub\n");
        // `-l` : les fichiers alignés ensemble.
        fs::write(dir.path().join("big.txt"), vec![b'x'; 100]).unwrap();
        let out = run_cmd(&dir, "ls -l z.txt big.txt").unwrap();
        let lines: Vec<&str> = out.stdout.lines().collect();
        assert!(lines[0].starts_with("- 100 "), "{}", out.stdout);
        assert!(lines[1].starts_with("-   0 "), "{}", out.stdout);
    }
}
