//! Commande `git` intégrée, en lecture seule (phase 6).
//!
//! Exécutée dans le processus de la console avec `gix` (D6.1) : aucun
//! programme lancé, aucune écriture dans `.git` (D6.13), aucun accès réseau
//! (D6.17). Sous-commandes et options en liste fermée (D6.6 à D6.8) ; tout le
//! reste est refusé avec la liste de ce qui est accepté.

mod diff;
mod diff_cmd;
mod fmt;
mod log;
mod paths;
mod repo;
mod rev;
mod rev_parse;
mod show;

use std::time::{Duration, Instant};

use super::{Ctx, ExecError, RawOutput};
use crate::parse::SimpleCommand;

/// Sous-commandes disponibles.
const SUBCOMMANDS: &[&str] = &["diff", "log", "rev-parse", "show"];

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
        sensibles: &ctx.sensibles,
        budget: Budget {
            deadline: Instant::now() + Duration::from_secs(ctx.limits.command_timeout_secs),
            max_output: ctx.limits.max_output_bytes,
            max_blob: ctx.limits.max_read_bytes,
        },
    };
    let (stdout, stderr) = match sub {
        "diff" => (diff_cmd::run(&git, rest)?, String::new()),
        "log" => log::run(&git, rest)?,
        "rev-parse" => (rev_parse::run(&git.repo, rest)?, String::new()),
        "show" => (show::run(&git, rest)?, String::new()),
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
    pub sensibles: &'a crate::config::Sensibles,
    pub budget: Budget,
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
            if REFUSED_GLOBAL.contains(&name) {
                return Err(ExecError::Denied(format!(
                    "git: global option '{name}' refused (the repository is always the one at the root)"
                )));
            }
            return Err(ExecError::Fail(format!(
                "git: unsupported global option '{arg}' (only --no-pager)"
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

/// Option non acceptée par une sous-commande.
pub(super) fn unsupported(sub: &str, opt: &str) -> ExecError {
    ExecError::Fail(format!("git {sub}: unsupported option '{opt}'"))
}

#[cfg(test)]
pub(crate) mod tests;
