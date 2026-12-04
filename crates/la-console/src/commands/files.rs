//! `mkdir`, `rm` et `mv` (phase 4, décision D4.3).
//!
//! Toutes passent par [`crate::write`]. Chaque commande contrôle d'abord
//! tous ses opérandes : un refus (zone protégée, sortie du repo) ou une
//! limite arrête la commande avant toute modification. Un opérande en
//! échec ordinaire (fichier absent...) est signalé sur stderr et la
//! commande continue avec les autres, puis finit avec le code 1.
//!
//! - `rm` supprime des fichiers, des liens et des dossiers vides ; pas de
//!   `-r` (D4.3). `-f` ignore les opérandes absents.
//! - `mv` renomme atomiquement ; un dossier n'est déplacé que si rien de
//!   ce qu'il contient n'est sensible ou protégé.
//! - `rm` et `mv` désignent un lien lui-même, pas sa cible, comme un shell.

use std::sync::Arc;

use super::stream::unsupported_opt;
use super::{collect_paths, Ctx, ExecError, RawOutput};
use crate::parse::{Arg, SimpleCommand};
use crate::sink::DiskQuota;
use crate::write::{Existing, Target, WriteError, Writer};

/// Résultat d'une commande : opérandes en échec sur stderr, code 1 s'il y
/// en a.
#[derive(Default)]
struct Report {
    stderr: String,
}

impl Report {
    fn fail(&mut self, name: &str, err: WriteError) -> Result<(), ExecError> {
        match err {
            WriteError::Fail(msg) => {
                self.stderr.push_str(&format!("{name}: {msg}\n"));
                Ok(())
            }
            other => Err(other.into()),
        }
    }

    fn line(&mut self, name: &str, msg: &str) {
        self.stderr.push_str(&format!("{name}: {msg}\n"));
    }

    /// `paths` : opérandes après expansion ; un glob sans correspondance
    /// donne le code 1, un fichier sensible sauté est seulement signalé,
    /// comme pour les autres commandes.
    fn finish(self, name: &str, paths: Option<&super::Paths>) -> RawOutput {
        let unmatched = paths.is_some_and(|paths| paths.has_unmatched());
        let code = u16::from(!self.stderr.is_empty() || unmatched);
        let mut stderr = paths.map(|paths| paths.notice(name)).unwrap_or_default();
        stderr.extend_from_slice(self.stderr.as_bytes());
        RawOutput {
            code,
            stdout: Vec::new(),
            stderr,
        }
    }
}

/// Sépare les options (en tête) des opérandes.
fn split_options(cmd: &SimpleCommand) -> (Vec<&str>, &[Arg]) {
    let args = &cmd.argv[1..];
    let count = args
        .iter()
        .take_while(|arg| arg.text.starts_with('-') && arg.text.len() > 1 && !arg.glob)
        .count();
    let options = args[..count].iter().map(|arg| arg.text.as_str()).collect();
    (options, &args[count..])
}

fn no_glob(name: &str, args: &[Arg]) -> Result<(), ExecError> {
    match args.iter().find(|arg| arg.glob) {
        Some(arg) => Err(ExecError::Fail(format!(
            "{name}: glob not allowed here: {}",
            arg.text
        ))),
        None => Ok(()),
    }
}

/// `mkdir [-p] <path...>`
pub(crate) fn mkdir(
    cmd: &SimpleCommand,
    _input: &[u8],
    ctx: &Ctx,
    quota: &Arc<DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let (options, operands) = split_options(cmd);
    let mut parents = false;
    for option in options {
        match option {
            "-p" => parents = true,
            other => return Err(unsupported_opt("mkdir", other)),
        }
    }
    if operands.is_empty() {
        return Err(ExecError::Fail("mkdir: usage: mkdir [-p] <path...>".into()));
    }
    no_glob("mkdir", operands)?;
    let writer = ctx.writer(quota);
    let mut report = Report::default();
    let mut plan: Vec<Target> = Vec::new();
    for arg in operands {
        let steps = if parents {
            prefixes(&arg.text)
        } else {
            vec![arg.text.clone()]
        };
        let last = steps.len().saturating_sub(1);
        for (idx, step) in steps.iter().enumerate() {
            let target = match writer.target(step) {
                Ok(target) => target,
                Err(err) => {
                    report.fail("mkdir", err)?;
                    break;
                }
            };
            match target.existing {
                Existing::Nothing if !plan.iter().any(|t| t.rel == target.rel) => plan.push(target),
                Existing::Nothing => {}
                Existing::Dir if parents => {}
                Existing::Dir if idx == last => {
                    report.line("mkdir", &format!("{}: already exists", target.rel));
                }
                _ => {
                    report.line("mkdir", &format!("{}: not a directory", target.rel));
                    break;
                }
            }
        }
    }
    for target in &plan {
        if let Err(err) = writer.create_dir(target) {
            report.fail("mkdir", err)?;
        }
    }
    Ok(report.finish("mkdir", None))
}

/// Préfixes successifs d'un chemin : `a/b/c` donne `a`, `a/b`, `a/b/c`.
fn prefixes(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = std::path::PathBuf::new();
    for component in std::path::Path::new(path).components() {
        current.push(component);
        if matches!(component, std::path::Component::Normal(_)) {
            out.push(crate::platform::path_to_slash(&current));
        }
    }
    out
}

/// `rm [-f] <path...>`
pub(crate) fn rm(
    cmd: &SimpleCommand,
    _input: &[u8],
    ctx: &Ctx,
    quota: &Arc<DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let (options, operands) = split_options(cmd);
    let mut force = false;
    for option in options {
        if option.starts_with("--") {
            return Err(unsupported_opt("rm", option));
        }
        for flag in option[1..].chars() {
            match flag {
                'f' => force = true,
                'r' | 'R' => {
                    return Err(ExecError::Denied(
                        "rm -r n'est pas disponible : supprimez les fichiers, puis le \
                         dossier vide"
                            .into(),
                    ))
                }
                _ => return Err(unsupported_opt("rm", option)),
            }
        }
    }
    if operands.is_empty() {
        return Err(ExecError::Fail("rm: usage: rm [-f] <path...>".into()));
    }
    let paths = collect_paths(ctx, operands)?;
    let writer = ctx.writer(quota);
    let mut report = Report::default();
    let mut plan: Vec<Target> = Vec::new();
    for rel in &paths.list {
        match writer.entry(rel) {
            Ok(target) if target.existing == Existing::Nothing => {
                if !force {
                    report.line("rm", &format!("{rel}: no such file or directory"));
                }
            }
            Ok(target) => plan.push(target),
            Err(err) => report.fail("rm", err)?,
        }
    }
    for target in &plan {
        if let Err(err) = writer.remove(target) {
            report.fail("rm", err)?;
        }
    }
    Ok(report.finish("rm", Some(&paths)))
}

/// `mv <src> <dst>` ou `mv <src...> <dossier>`
pub(crate) fn mv(
    cmd: &SimpleCommand,
    _input: &[u8],
    ctx: &Ctx,
    quota: &Arc<DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let (options, operands) = split_options(cmd);
    if let Some(option) = options.first() {
        return Err(unsupported_opt("mv", option));
    }
    let Some((dest, sources)) = operands.split_last().filter(|(_, s)| !s.is_empty()) else {
        return Err(ExecError::Fail(
            "mv: usage: mv <src> <dst> | mv <src...> <directory>".into(),
        ));
    };
    no_glob("mv", std::slice::from_ref(dest))?;
    let paths = collect_paths(ctx, sources)?;
    let writer = ctx.writer(quota);
    let dest = destination(&writer, &dest.text)?;
    let into_dir = dest.existing == Existing::Dir;
    if !into_dir && paths.list.len() > 1 {
        return Err(ExecError::Fail(format!(
            "mv: {}: target is not a directory",
            dest.rel
        )));
    }
    let mut report = Report::default();
    let mut plan: Vec<(Target, Target)> = Vec::new();
    for rel in &paths.list {
        match plan_move(&writer, ctx, rel, &dest, into_dir) {
            Ok(Some(pair)) => plan.push(pair),
            Ok(None) => {}
            Err(err) => report.fail("mv", err)?,
        }
    }
    for (src, dst) in &plan {
        if let Err(err) = writer.rename(src, dst) {
            report.fail("mv", err)?;
        }
    }
    Ok(report.finish("mv", Some(&paths)))
}

/// Destination de `mv` : un lien vers un dossier vaut ce dossier, comme
/// dans un shell ; sinon l'entrée elle-même.
fn destination(writer: &Writer<'_>, text: &str) -> Result<Target, ExecError> {
    let entry = writer.entry(text)?;
    if entry.existing == Existing::Link {
        let target = writer.target(text)?;
        if target.existing == Existing::Dir {
            return Ok(target);
        }
    }
    Ok(entry)
}

fn plan_move(
    writer: &Writer<'_>,
    ctx: &Ctx,
    rel: &str,
    dest: &Target,
    into_dir: bool,
) -> Result<Option<(Target, Target)>, WriteError> {
    let src = writer.entry(rel)?;
    if src.existing == Existing::Nothing {
        return Err(WriteError::Fail(format!(
            "{rel}: no such file or directory"
        )));
    }
    let dst = if into_dir {
        writer.child(dest, src.name())?
    } else {
        dest.clone()
    };
    if dst.rel == src.rel {
        return Err(WriteError::Fail(format!(
            "{}: source and destination are the same",
            src.rel
        )));
    }
    if dst.existing == Existing::Dir {
        return Err(WriteError::Fail(format!(
            "{}: destination is an existing directory",
            dst.rel
        )));
    }
    if src.existing == Existing::Dir {
        if dst.rel.starts_with(&format!("{}/", src.rel)) {
            return Err(WriteError::Fail(format!(
                "{}: cannot move a directory into itself",
                src.rel
            )));
        }
        if dst.existing != Existing::Nothing {
            return Err(WriteError::Fail(format!(
                "{}: destination exists and is not a directory",
                dst.rel
            )));
        }
        writer.check_tree(&src, &dst, ctx.limits.max_ls_entries)?;
    }
    Ok(Some((src, dst)))
}

#[cfg(test)]
mod tests {
    use super::super::{execute, Ctx, ExecError, ExecOutcome, Limits};
    use crate::parse::parse_input;
    use crate::resolve::Resolver;
    use std::fs;
    use std::path::Path;

    fn ctx(root: &Path) -> Ctx {
        Ctx {
            resolver: Resolver::new(root).unwrap(),
            sensibles: crate::config::Sensibles::new(&[".env"]).unwrap(),
            protected: crate::protected::Protected::new(&["/docs/".to_string()], &[]).unwrap(),
            limits: Limits::default(),
            trusted: None,
        }
    }

    fn run(root: &Path, cmd: &str) -> Result<ExecOutcome, ExecError> {
        let node = parse_input(cmd).unwrap();
        execute(&node, &ctx(root))
    }

    fn ok(root: &Path, cmd: &str) {
        let out = run(root, cmd).unwrap();
        assert_eq!(out.code, 0, "{cmd} : {}", out.stderr);
    }

    fn denied(root: &Path, cmd: &str) -> String {
        match run(root, cmd) {
            Err(ExecError::Denied(msg)) => msg,
            other => panic!("{cmd} : refus attendu, reçu {other:?}"),
        }
    }

    fn failed(root: &Path, cmd: &str) -> String {
        let out = run(root, cmd).unwrap();
        assert_eq!(out.code, 1, "{cmd} : échec attendu");
        out.stderr
    }

    #[test]
    fn mkdir_creates_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        ok(root, "mkdir a b");
        assert!(root.join("a").is_dir() && root.join("b").is_dir());
        ok(root, "mkdir -p c/d/e a/x");
        assert!(root.join("c/d/e").is_dir() && root.join("a/x").is_dir());
        ok(root, "mkdir -p c/d");
        assert!(failed(root, "mkdir a").contains("already exists"));
        assert!(failed(root, "mkdir f/g").contains("parent directory does not exist"));
        fs::write(root.join("file"), "x").unwrap();
        assert!(failed(root, "mkdir -p file/sub").contains("not a directory"));
        assert!(run(root, "mkdir").is_err());
        assert!(run(root, "mkdir -x a").is_err());
        assert!(run(root, "mkdir a*").is_err());
        // D5.1 : entre quotes, `*` est un caractère du nom (interdit sous
        // Windows).
        #[cfg(unix)]
        {
            ok(root, "mkdir 'a*'");
            assert!(root.join("a*").is_dir());
        }
    }

    #[test]
    fn mkdir_refuses_protected_zones_before_creating() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(denied(root, "mkdir ok .git").contains("protected"));
        assert!(!root.join("ok").exists());
        assert!(denied(root, "mkdir -p sub/.git/hooks").contains("protected"));
        assert!(!root.join("sub").exists());
        assert!(denied(root, "mkdir .la-console").contains("protected"));
        assert!(denied(root, "mkdir -p docs/x").contains("protected"));
        assert!(denied(root, "mkdir .env").contains("sensitive"));
        assert!(denied(root, "mkdir ../out").contains("../out"));
    }

    #[test]
    fn rm_removes_files_links_and_empty_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.txt"), "x").unwrap();
        fs::write(root.join("b.log"), "x").unwrap();
        fs::write(root.join("c.log"), "x").unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        ok(root, "rm a.txt *.log empty");
        // Un glob saute le fichier sensible et le signale, sans échec.
        fs::write(root.join("d.log"), "x").unwrap();
        fs::write(root.join(".env"), "x").unwrap();
        let out = run(root, "rm *.log .e*").unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(out.code, 0, "{}", out.stderr);
        assert!(
            out.stderr.contains("1 fichier sensible ignoré"),
            "{}",
            out.stderr
        );
        assert!(root.join(".env").exists() && !root.join("d.log").exists());
        assert!(failed(root, "rm *.nothing").contains("aucun fichier"));
        for rel in ["a.txt", "b.log", "c.log", "empty"] {
            assert!(!root.join(rel).exists(), "{rel}");
        }
        assert!(failed(root, "rm missing").contains("no such file"));
        ok(root, "rm -f missing");
        fs::create_dir(root.join("full")).unwrap();
        fs::write(root.join("full/x"), "x").unwrap();
        assert!(failed(root, "rm full").contains("rm -r is not available"));
        assert!(root.join("full/x").exists());
        for cmd in ["rm -r full", "rm -rf full", "rm -fR full"] {
            assert!(denied(root, cmd).contains("rm -r"), "{cmd}");
        }
        assert!(run(root, "rm --force x").is_err());
        assert!(run(root, "rm").is_err());
    }

    #[test]
    fn rm_removes_the_link_not_its_target() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("real.txt"), "x").unwrap();
        if !crate::platform::testutil::symlink_or_skip(&root.join("real.txt"), &root.join("l")) {
            return;
        }
        ok(root, "rm l");
        assert!(root.join("real.txt").exists());
        assert!(root.join("l").symlink_metadata().is_err());
    }

    #[test]
    fn rm_refuses_protected_zones_before_removing_anything() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        for rel in ["a.txt", ".git/config", "trusted.toml", "docs/x.md", ".env"] {
            fs::write(root.join(rel), "x").unwrap();
        }
        for cmd in [
            "rm a.txt .git/config",
            "rm a.txt trusted.toml",
            "rm a.txt docs/x.md",
            "rm a.txt .env",
            "rm .git",
        ] {
            denied(root, cmd);
            assert!(root.join("a.txt").exists(), "{cmd}");
        }
        // Un glob saute les fichiers sensibles, mais pas les zones protégées.
        assert!(denied(root, "rm docs/*").contains("protected"));
        for rel in [".git/config", "trusted.toml", "docs/x.md", ".env"] {
            assert!(root.join(rel).exists(), "{rel}");
        }
    }

    #[test]
    fn mv_renames_and_moves_into_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("a.txt"), "a").unwrap();
        fs::write(root.join("b.txt"), "b").unwrap();
        fs::write(root.join("old.txt"), "old").unwrap();
        fs::create_dir(root.join("d")).unwrap();
        ok(root, "mv a.txt c.txt");
        assert_eq!(fs::read_to_string(root.join("c.txt")).unwrap(), "a");
        assert!(!root.join("a.txt").exists());
        ok(root, "mv c.txt old.txt");
        assert_eq!(fs::read_to_string(root.join("old.txt")).unwrap(), "a");
        ok(root, "mv old.txt b.txt d");
        assert!(root.join("d/old.txt").exists() && root.join("d/b.txt").exists());
        ok(root, "mv d e");
        assert!(root.join("e/b.txt").exists() && !root.join("d").exists());
        fs::write(root.join("x"), "x").unwrap();
        fs::write(root.join("y"), "y").unwrap();
        assert!(failed(root, "mv missing z").contains("no such file"));
        assert!(run(root, "mv x y z").is_err());
        assert!(failed(root, "mv e e/sub").contains("into itself"));
        assert!(failed(root, "mv x x").contains("same"));
        assert!(run(root, "mv x").is_err());
        assert!(run(root, "mv -f x y").is_err());
        assert!(run(root, "mv x *.txt").is_err());
        #[cfg(unix)]
        {
            ok(root, "mv x '*.txt'");
            assert!(root.join("*.txt").is_file());
        }
    }

    #[test]
    fn mv_refuses_protected_zones_on_both_sides() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::create_dir_all(root.join("pkg/inner")).unwrap();
        fs::create_dir_all(root.join("app")).unwrap();
        for rel in [
            "a.txt",
            ".git/config",
            "trusted.toml",
            "app/.env",
            "pkg/inner/x",
        ] {
            fs::write(root.join(rel), "x").unwrap();
        }
        for cmd in [
            "mv .git/config a2",
            "mv trusted.toml t2",
            "mv a.txt trusted.toml",
            "mv a.txt .git/hooks",
            "mv a.txt .git",
            "mv a.txt docs",
            "mv a.txt docs/a.txt",
            "mv a.txt .env",
            // Un dossier qui contient un fichier sensible ne bouge pas.
            "mv app app2",
            // Un dossier qui deviendrait protégé non plus.
            "mv pkg docs",
            "mv pkg .git/pkg",
        ] {
            denied(root, cmd);
        }
        for rel in [
            "a.txt",
            ".git/config",
            "trusted.toml",
            "app/.env",
            "pkg/inner/x",
        ] {
            assert!(root.join(rel).exists(), "{rel}");
        }
        assert!(!root.join("docs/pkg").exists());
    }

    #[test]
    fn mv_moves_the_link_itself() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join(".git")).unwrap();
        fs::write(root.join(".git/config"), "x").unwrap();
        if !crate::platform::testutil::symlink_or_skip(&root.join(".git/config"), &root.join("cfg"))
        {
            return;
        }
        ok(root, "mv cfg cfg2");
        assert!(root.join("cfg2").symlink_metadata().unwrap().is_symlink());
        assert!(root.join(".git/config").exists());
    }

    #[test]
    fn moving_a_big_tree_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("big")).unwrap();
        for i in 0..5 {
            fs::write(root.join(format!("big/{i}")), "x").unwrap();
        }
        let mut ctx = ctx(root);
        ctx.limits.max_ls_entries = 3;
        let node = parse_input("mv big big2").unwrap();
        assert!(matches!(execute(&node, &ctx), Err(ExecError::Limit(_))));
        assert!(root.join("big").exists());
    }
}
