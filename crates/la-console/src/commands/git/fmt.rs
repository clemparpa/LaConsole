//! Mise en forme des commits, au format de git (D6.9) : `medium` (défaut),
//! `--oneline`, `--pretty=oneline`, et `--format`/`--pretty=format:` avec
//! une liste fermée de champs (D6.8).

use std::collections::HashMap;

use gix::bstr::ByteSlice;

use super::repo::Repo;
use crate::commands::ExecError;

/// Forme d'affichage d'un commit.
#[derive(Debug, Clone)]
pub(super) enum Format {
    /// `medium` : en-tête `commit`, `Author`, `Date`, message indenté.
    Medium,
    /// `--oneline` : identifiant abrégé et sujet.
    Oneline,
    /// `--pretty=oneline` : identifiant complet et sujet.
    PrettyOneline,
    /// `--format=<modèle>` (`tformat:` : un saut de ligne après chaque
    /// commit) ou `--pretty=format:<modèle>` (entre deux commits).
    Template { template: String, terminator: bool },
}

/// Champs acceptés dans un modèle `--format`.
const PLACEHOLDERS: &[&str] = &[
    "H", "h", "T", "t", "P", "p", "an", "ae", "ad", "ai", "aI", "as", "at", "cn", "ce", "cd", "ci",
    "cI", "cs", "ct", "s", "b", "B", "d", "D", "n", "%",
];

impl Format {
    /// `--pretty=<x>` ou `--format=<x>`.
    pub(super) fn parse(value: &str, is_format: bool) -> Result<Format, ExecError> {
        let format = match value {
            "medium" if !is_format => Format::Medium,
            "oneline" if !is_format => Format::PrettyOneline,
            _ => {
                let (template, terminator) = if let Some(t) = value.strip_prefix("format:") {
                    (t, false)
                } else if let Some(t) = value.strip_prefix("tformat:") {
                    (t, true)
                } else if value.contains('%') || is_format {
                    (value, true)
                } else {
                    return Err(ExecError::Fail(format!(
                        "git: unsupported pretty format '{value}' (medium, oneline, format:<template>)"
                    )));
                };
                check_template(template)?;
                Format::Template {
                    template: template.to_string(),
                    terminator,
                }
            }
        };
        Ok(format)
    }

    /// Vrai si le modèle demande les références (`%d`, `%D`).
    pub(super) fn wants_refs(&self) -> bool {
        matches!(self, Format::Template { template, .. } if template.contains("%d") || template.contains("%D"))
    }
}

fn check_template(template: &str) -> Result<(), ExecError> {
    let mut rest = template;
    while let Some(pos) = rest.find('%') {
        let after = &rest[pos + 1..];
        let Some(name) = PLACEHOLDERS
            .iter()
            .filter(|p| after.starts_with(**p))
            .max_by_key(|p| p.len())
        else {
            return Err(ExecError::Fail(format!(
                "git: unsupported format placeholder '%{}' (accepted: %{})",
                after.chars().take(2).collect::<String>(),
                PLACEHOLDERS.join(" %")
            )));
        };
        rest = &after[name.len()..];
    }
    Ok(())
}

/// Références par commit, pour `%d` et `%D`.
pub(super) struct Decorations {
    by_commit: HashMap<gix::ObjectId, Vec<String>>,
}

impl Decorations {
    pub(super) fn load(repo: &Repo) -> Result<Decorations, ExecError> {
        let fail =
            |err: &dyn std::fmt::Display| ExecError::Fail(format!("git: {}", repo.scrub(err)));
        let mut entries: Vec<(u8, String, gix::ObjectId)> = Vec::new();
        let platform = repo.repo.references().map_err(|e| fail(&e))?;
        let all = platform.all().map_err(|e| fail(&e))?;
        let head_ref = repo
            .repo
            .head_name()
            .ok()
            .flatten()
            .map(|n| n.as_bstr().to_string());
        for reference in all {
            let Ok(mut reference) = reference else {
                continue;
            };
            let full = reference.name().as_bstr().to_string();
            let Ok(id) = reference.peel_to_id() else {
                continue;
            };
            let id = id.detach();
            let (rank, label) = if let Some(short) = full.strip_prefix("refs/heads/") {
                if head_ref.as_deref() == Some(full.as_str()) {
                    continue;
                }
                (1, short.to_string())
            } else if let Some(short) = full.strip_prefix("refs/remotes/") {
                (2, short.to_string())
            } else if let Some(short) = full.strip_prefix("refs/tags/") {
                (3, format!("tag: {short}"))
            } else {
                continue;
            };
            entries.push((rank, label, id));
        }
        if let Ok(head) = repo.repo.head_id() {
            let label = match &head_ref {
                Some(name) => format!(
                    "HEAD -> {}",
                    name.strip_prefix("refs/heads/").unwrap_or(name)
                ),
                None => "HEAD".to_string(),
            };
            entries.push((0, label, head.detach()));
        }
        entries.sort();
        let mut by_commit: HashMap<gix::ObjectId, Vec<String>> = HashMap::new();
        for (_, label, id) in entries {
            by_commit.entry(id).or_default().push(label);
        }
        Ok(Decorations { by_commit })
    }

    fn of(&self, id: &gix::ObjectId) -> Option<String> {
        self.by_commit.get(id).map(|labels| labels.join(", "))
    }
}

/// Commit décodé, prêt à être affiché.
pub(super) struct CommitView {
    pub id: gix::ObjectId,
    pub short: String,
    pub tree: gix::ObjectId,
    pub short_tree: String,
    pub parents: Vec<gix::ObjectId>,
    pub short_parents: Vec<String>,
    pub author: Person,
    pub committer: Person,
    /// Message brut.
    pub message: String,
}

pub(super) struct Person {
    pub name: String,
    pub email: String,
    pub time: gix::date::Time,
}

impl Person {
    pub(super) fn date(&self, format: gix::date::time::CustomFormat) -> String {
        self.time.format(format).unwrap_or_default()
    }

    /// Date ISO 8601 stricte ; git écrit `Z` pour UTC.
    fn date_strict(&self) -> String {
        let text = self.date(gix::date::time::format::ISO8601_STRICT);
        match text.strip_suffix("+00:00") {
            Some(base) => format!("{base}Z"),
            None => text,
        }
    }
}

impl CommitView {
    pub(super) fn load(repo: &Repo, id: gix::ObjectId) -> Result<CommitView, ExecError> {
        let fail =
            |err: &dyn std::fmt::Display| ExecError::Fail(format!("git: {}", repo.scrub(err)));
        let commit = repo.repo.find_commit(id).map_err(|e| fail(&e))?;
        let decoded = commit.decode().map_err(|e| fail(&e))?;
        let person = |sig: gix::actor::SignatureRef<'_>| Person {
            name: sig.name.trim().to_str_lossy().into_owned(),
            email: sig.email.trim().to_str_lossy().into_owned(),
            time: sig.time().unwrap_or_default(),
        };
        let tree = decoded.tree();
        let parents: Vec<gix::ObjectId> = decoded.parents().collect();
        let short = |id: &gix::ObjectId| short_id(repo, *id);
        Ok(CommitView {
            id,
            short: short(&id),
            tree,
            short_tree: short(&tree),
            short_parents: parents.iter().map(short).collect(),
            parents,
            author: person(decoded.author().map_err(|e| fail(&e))?),
            committer: person(decoded.committer().map_err(|e| fail(&e))?),
            message: decoded.message.to_str_lossy().into_owned(),
        })
    }

    /// Sujet : premier paragraphe, lignes jointes par une espace.
    pub(super) fn subject(&self) -> String {
        let first = self.message.trim_start_matches('\n');
        let para = first.split("\n\n").next().unwrap_or("");
        para.lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Corps : ce qui suit le premier paragraphe, avec un saut de ligne final.
    pub(super) fn body(&self) -> String {
        let first = self.message.trim_start_matches('\n');
        match first.split_once("\n\n") {
            Some((_, rest)) => {
                let rest = rest.trim_start_matches('\n').trim_end();
                if rest.is_empty() {
                    String::new()
                } else {
                    format!("{rest}\n")
                }
            }
            None => String::new(),
        }
    }

    /// En-tête au format `medium`, message compris, sans ligne vide finale.
    pub(super) fn medium(&self, out: &mut String) {
        out.push_str(&format!("commit {}\n", self.id));
        if self.parents.len() > 1 {
            out.push_str(&format!("Merge: {}\n", self.short_parents.join(" ")));
        }
        out.push_str(&format!(
            "Author: {} <{}>\nDate:   {}\n\n",
            self.author.name,
            self.author.email,
            self.author.date(gix::date::time::format::DEFAULT)
        ));
        let message = self.message.trim_start_matches('\n').trim_end();
        for line in message.lines() {
            out.push_str("    ");
            out.push_str(line.trim_end());
            out.push('\n');
        }
    }

    /// Développe un modèle `--format`.
    pub(super) fn expand(&self, template: &str, refs: Option<&Decorations>) -> String {
        use gix::date::time::format::{ISO8601, SHORT};
        let mut out = String::new();
        let mut rest = template;
        while let Some(pos) = rest.find('%') {
            out.push_str(&rest[..pos]);
            let after = &rest[pos + 1..];
            let name = PLACEHOLDERS
                .iter()
                .filter(|p| after.starts_with(**p))
                .max_by_key(|p| p.len())
                .copied()
                .unwrap_or("%");
            let decoration = || refs.and_then(|r| r.of(&self.id));
            let value = match name {
                "H" => self.id.to_string(),
                "h" => self.short.clone(),
                "T" => self.tree.to_string(),
                "t" => self.short_tree.clone(),
                "P" => join(self.parents.iter().map(|p| p.to_string())),
                "p" => self.short_parents.join(" "),
                "an" => self.author.name.clone(),
                "ae" => self.author.email.clone(),
                "ad" => self.author.date(gix::date::time::format::DEFAULT),
                "ai" => self.author.date(ISO8601),
                "aI" => self.author.date_strict(),
                "as" => self.author.date(SHORT),
                "at" => self.author.time.seconds.to_string(),
                "cn" => self.committer.name.clone(),
                "ce" => self.committer.email.clone(),
                "cd" => self.committer.date(gix::date::time::format::DEFAULT),
                "ci" => self.committer.date(ISO8601),
                "cI" => self.committer.date_strict(),
                "cs" => self.committer.date(SHORT),
                "ct" => self.committer.time.seconds.to_string(),
                "s" => self.subject(),
                "b" => self.body(),
                "B" => {
                    let m = self.message.trim_start_matches('\n').trim_end();
                    format!("{m}\n")
                }
                "d" => decoration().map(|d| format!(" ({d})")).unwrap_or_default(),
                "D" => decoration().unwrap_or_default(),
                "n" => "\n".to_string(),
                _ => "%".to_string(),
            };
            out.push_str(&value);
            rest = &after[name.len().min(after.len())..];
        }
        out.push_str(rest);
        out
    }
}

fn join(items: impl Iterator<Item = String>) -> String {
    items.collect::<Vec<_>>().join(" ")
}

/// Identifiant abrégé, unique dans le dépôt (7 caractères au moins).
pub(super) fn short_id(repo: &Repo, id: gix::ObjectId) -> String {
    use gix::prelude::ObjectIdExt;
    id.attach(&repo.repo).shorten_or_id().to_string()
}

/// Ajoute un commit à la sortie selon `format`. `first` : premier commit
/// affiché (pas de séparateur avant).
pub(super) fn render(
    out: &mut String,
    view: &CommitView,
    format: &Format,
    refs: Option<&Decorations>,
    first: bool,
) {
    match format {
        Format::Medium => {
            if !first {
                out.push('\n');
            }
            view.medium(out);
        }
        Format::Oneline => out.push_str(&format!("{} {}\n", view.short, view.subject())),
        Format::PrettyOneline => out.push_str(&format!("{} {}\n", view.id, view.subject())),
        Format::Template {
            template,
            terminator,
        } => {
            if !first && !terminator {
                out.push('\n');
            }
            out.push_str(&view.expand(template, refs));
            if *terminator {
                out.push('\n');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_accept_only_known_placeholders() {
        assert!(check_template("%h %s %an <%ae> %ad%n%b%%").is_ok());
        assert!(check_template("%x00").is_err());
        assert!(check_template("%(trailers)").is_err());
        assert!(check_template("%").is_err());
    }

    #[test]
    fn pretty_values() {
        assert!(matches!(
            Format::parse("oneline", false),
            Ok(Format::PrettyOneline)
        ));
        assert!(matches!(Format::parse("medium", false), Ok(Format::Medium)));
        assert!(matches!(
            Format::parse("format:%h", false),
            Ok(Format::Template {
                terminator: false,
                ..
            })
        ));
        assert!(matches!(
            Format::parse("%h", true),
            Ok(Format::Template {
                terminator: true,
                ..
            })
        ));
        assert!(Format::parse("fuller", false).is_err());
    }
}
