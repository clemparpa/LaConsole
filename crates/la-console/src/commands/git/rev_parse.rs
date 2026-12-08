//! `git rev-parse` (D6.8) : `<rev>...`, `--short[=N] <rev>`,
//! `--abbrev-ref HEAD`, `--show-toplevel` (répond `/`, D5.12).

use super::repo::Repo;
use super::{rev, unsupported};
use crate::commands::ExecError;
use gix::prelude::ObjectIdExt;

pub(super) fn run(repo: &Repo, args: &[&str]) -> Result<String, ExecError> {
    let mut short: Option<Option<usize>> = None;
    let mut abbrev_ref = false;
    let mut out = String::new();
    let mut revs = Vec::new();
    for &arg in args {
        match arg {
            "--no-color" => {}
            "--short" => short = Some(None),
            "--abbrev-ref" => abbrev_ref = true,
            "--show-toplevel" => out.push_str("/\n"),
            _ if arg.starts_with("--short=") => {
                let n = arg["--short=".len()..]
                    .parse::<usize>()
                    .map_err(|_| unsupported("rev-parse", arg))?;
                short = Some(Some(n.clamp(4, 40)));
            }
            _ if arg.starts_with('-') => return Err(unsupported("rev-parse", arg)),
            _ => revs.push(arg),
        }
    }
    for spec in revs {
        if abbrev_ref {
            if spec != "HEAD" {
                return Err(ExecError::Fail(
                    "git rev-parse --abbrev-ref: only HEAD is accepted".to_string(),
                ));
            }
            match repo.repo.head_name() {
                Ok(Some(name)) => out.push_str(&format!("{}\n", name.shorten())),
                Ok(None) => out.push_str("HEAD\n"),
                Err(err) => return Err(ExecError::Fail(format!("git: {}", repo.scrub(err)))),
            }
            continue;
        }
        let id = rev::resolve(repo, spec)?;
        let text = match short {
            None => id.to_string(),
            Some(len) => {
                let prefix = id.attach(&repo.repo).shorten_or_id().to_string();
                match len {
                    Some(n) if n > prefix.len() => id.to_hex_with_len(n).to_string(),
                    _ => prefix,
                }
            }
        };
        out.push_str(&text);
        out.push('\n');
    }
    Ok(out)
}
