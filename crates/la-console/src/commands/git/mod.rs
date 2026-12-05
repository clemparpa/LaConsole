//! Commande `git` intégrée, en lecture seule (phase 6).
//!
//! Exécutée dans le processus de la console avec `gix` (D6.1) : aucun
//! programme lancé, aucune écriture dans `.git` (D6.13), aucun accès réseau
//! (D6.17). Sous-commandes et options en liste fermée (D6.6 à D6.8) ; tout le
//! reste est refusé avec la liste de ce qui est accepté.

mod blame;
mod diff;
mod diff_cmd;
mod fmt;
mod grep;
mod history;
mod log;
mod ls_files;
mod ls_tree;
mod paths;
mod refs;
mod repo;
mod rev;
mod rev_parse;
mod show;
mod status;
mod worktree;

use std::time::{Duration, Instant};

use super::{Ctx, ExecError, RawOutput};
use crate::parse::SimpleCommand;

/// Sous-commandes disponibles.
const SUBCOMMANDS: &[&str] = &[
    "blame",
    "branch",
    "describe",
    "diff",
    "grep",
    "log",
    "ls-files",
    "ls-tree",
    "merge-base",
    "rev-list",
    "rev-parse",
    "shortlog",
    "show",
    "status",
    "tag",
];

/// Sous-commandes refusées dans tous les cas (D6.7) : elles écrivent, lisent
/// la configuration ou les remotes, ou l'historique local des références.
const REFUSED: &[&str] = &["config", "remote", "reflog", "stash"];

/// Options globales refusées (D6.8) : elles changent le dépôt lu, la
/// configuration ou le dossier de travail.
const REFUSED_GLOBAL: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--exec-path",
    "--config-env",
    "--bare",
];

pub(crate) fn run(
    cmd: &SimpleCommand,
    _input: &[u8],
    ctx: &Ctx,
    _quota: &std::sync::Arc<crate::sink::DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let args: Vec<&str> = cmd.argv[1..].iter().map(|a| a.text.as_str()).collect();
    let (sub, rest) = split_global(&args)?;
    let git = Git {
        repo: repo::open(ctx.resolver.root())?,
        ctx,
        sensibles: &ctx.sensibles,
        overlay: worktree::Overlay::default(),
        budget: Budget {
            deadline: Instant::now() + Duration::from_secs(ctx.limits.command_timeout_secs),
            max_output: ctx.limits.max_output_bytes,
            max_blob: ctx.limits.max_read_bytes,
        },
    };
    if sub == "grep" {
        let (stdout, stderr, code) = grep::run(&git, rest)?;
        return Ok(RawOutput {
            code,
            stdout: stdout.into_bytes(),
            stderr: stderr.into_bytes(),
        });
    }
    let (stdout, stderr) = match sub {
        "blame" => (blame::run(&git, rest)?, String::new()),
        "branch" => (refs::branch(&git, rest)?, String::new()),
        "describe" => (history::describe(&git, rest)?, String::new()),
        "diff" => (diff_cmd::run(&git, rest)?, String::new()),
        "log" => log::run(&git, rest)?,
        "ls-files" => (ls_files::run(&git, rest)?, String::new()),
        "ls-tree" => (ls_tree::run(&git, rest)?, String::new()),
        "merge-base" => (history::merge_base(&git, rest)?, String::new()),
        "rev-list" => (history::rev_list(&git, rest)?, String::new()),
        "rev-parse" => (rev_parse::run(&git.repo, rest)?, String::new()),
        "shortlog" => (history::shortlog(&git, rest)?, String::new()),
        "show" => (show::run(&git, rest)?, String::new()),
        "status" => (status::run(&git, rest)?, String::new()),
        "tag" => (refs::tag(&git, rest)?, String::new()),
        _ => unreachable!("split_global only returns available subcommands"),
    };
    Ok(RawOutput {
        code: 0,
        stdout: stdout.into_bytes(),
        stderr: stderr.into_bytes(),
    })
}

/// Contexte d'une commande `git` : dépôt ouvert, fichiers sensibles (D6.10),
/// budget (D6.14).
pub(super) struct Git<'a> {
    pub repo: repo::Repo,
    /// Contexte de la console : lectures de l'arbre de travail par l'accès
    /// confiné (D6.23).
    pub ctx: &'a Ctx,
    pub sensibles: &'a crate::config::Sensibles,
    /// Objets calculés en mémoire (index, arbre de travail).
    overlay: worktree::Overlay,
    pub budget: Budget,
}

impl Git<'_> {
    fn object_error(&self, err: impl std::fmt::Display) -> ExecError {
        ExecError::Fail(format!("git: {}", self.repo.scrub(err)))
    }

    /// Données d'un objet, de la couche en mémoire ou du dépôt.
    pub(super) fn object(
        &self,
        id: gix::ObjectId,
    ) -> Result<(gix::object::Kind, Vec<u8>), ExecError> {
        if let Some(found) = self.overlay.get(&id) {
            return Ok(found);
        }
        let object = self
            .repo
            .repo
            .find_object(id)
            .map_err(|e| self.object_error(e))?;
        Ok((object.kind, object.detach().data))
    }

    /// Type et taille d'un objet.
    pub(super) fn header(&self, id: gix::ObjectId) -> Result<(gix::object::Kind, u64), ExecError> {
        if let Some((kind, data)) = self.overlay.get(&id) {
            return Ok((kind, data.len() as u64));
        }
        let header = self
            .repo
            .repo
            .find_header(id)
            .map_err(|e| self.object_error(e))?;
        Ok((header.kind(), header.size()))
    }

    /// Identifiant abrégé ; 7 caractères pour un objet calculé en mémoire.
    pub(super) fn short(&self, id: gix::ObjectId) -> String {
        if self.overlay.contains(&id) {
            id.to_hex_with_len(7).to_string()
        } else {
            fmt::short_id(&self.repo, id)
        }
    }
}

/// Budget d'une commande `git` (D6.14) : temps (celui de toute commande)
/// et taille de sortie, au-delà de laquelle la production s'arrête (la
/// sortie est de toute façon tronquée).
pub(super) struct Budget {
    deadline: Instant,
    pub max_output: usize,
    /// Taille au-delà de laquelle le contenu d'un blob n'est pas montré
    /// (borne de lecture de la console).
    pub max_blob: usize,
}

impl Budget {
    /// Refus `limit` quand le temps est écoulé ; appelée dans les boucles.
    pub(super) fn check(&self, what: &str) -> Result<(), ExecError> {
        if Instant::now() > self.deadline {
            return Err(ExecError::Limit(format!("{what}: time budget exceeded")));
        }
        Ok(())
    }
}

/// Sépare les options globales (seule `--no-pager` est acceptée, sans
/// effet) de la sous-commande et de ses arguments.
fn split_global<'a>(args: &'a [&'a str]) -> Result<(&'a str, &'a [&'a str]), ExecError> {
    let mut idx = 0;
    while let Some(&arg) = args.get(idx) {
        if arg == "--no-pager" {
            idx += 1;
            continue;
        }
        if arg.starts_with('-') {
            let name = arg.split('=').next().unwrap_or(arg);
            if name == "-c" || name == "--config-env" {
                return Err(ExecError::Denied(format!(
                    "git: global option '{name}' refused (the configuration is never set from the command line)"
                )));
            }
            if REFUSED_GLOBAL.contains(&name) {
                return Err(ExecError::Denied(format!(
                    "git: global option '{name}' refused (the repository is always the one at the root)"
                )));
            }
            return Err(ExecError::Denied(format!(
                "git: global option '{arg}' not accepted (only --no-pager)"
            )));
        }
        break;
    }
    let Some(&sub) = args.get(idx) else {
        return Err(ExecError::Fail(format!(
            "git: missing subcommand ({})",
            accepted()
        )));
    };
    if SUBCOMMANDS.contains(&sub) {
        return Ok((sub, &args[idx + 1..]));
    }
    let why = if REFUSED.contains(&sub) {
        "refused (read-only git, no configuration, remotes, reflog or stash)"
    } else {
        "not available"
    };
    Err(ExecError::Denied(format!(
        "git {sub}: {why}; {}",
        accepted()
    )))
}

fn accepted() -> String {
    format!("accepted: git {}", SUBCOMMANDS.join(", git "))
}

/// Option hors liste (D6.24) : refusée, avec la syntaxe acceptée de la
/// sous-commande (D6.6).
pub(super) fn unsupported(sub: &str, opt: &str) -> ExecError {
    let prefix = format!("git {sub} ");
    let accepted: Vec<&str> = super::COMMANDS
        .iter()
        .filter(|spec| spec.name == "git")
        .flat_map(|spec| spec.syntaxes.iter().copied())
        .filter(|syntax| syntax.starts_with(&prefix))
        .collect();
    ExecError::Denied(format!(
        "git {sub}: option '{opt}' not accepted; accepted: {}",
        accepted.join(" | ")
    ))
}

#[cfg(test)]
pub(crate) mod tests;
