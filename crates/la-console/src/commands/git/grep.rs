//! `git grep` sur une révision (D6.7) : `[options] [-e] motif <rév>…
//! [[--] chemin…]`. Fichiers sensibles omis (comptés sur stderr, D1.4),
//! comme les fichiers au-delà de la borne de lecture. Sans révision, la
//! recherche dans l'arbre de travail passe par le `grep` de la console.
//!
//! Options : `-n`, `-i`, `-w`, `-v`, `-l`, `-c`, `-F`, `-E`, `-G` (défaut,
//! expression basique comme git), `-e`.

use gix::bstr::ByteSlice;
use grep::matcher::Matcher;

use super::{paths, rev, unsupported, Git};
use crate::commands::{skipped_notice, ExecError, Skipped};

#[derive(Clone, Copy, PartialEq)]
enum Dialect {
    Basic,
    Extended,
    Fixed,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Lines,
    Names,
    Count,
}

struct Search<'a> {
    git: &'a Git<'a>,
    matcher: grep::regex::RegexMatcher,
    invert: bool,
    numbers: bool,
    mode: Mode,
    specs: Vec<String>,
    out: String,
    sensitive: usize,
    too_large: usize,
}

/// Sortie, avis sur stderr, et code (1 sans correspondance, comme git).
pub(super) fn run(git: &Git, args: &[&str]) -> Result<(String, String, u16), ExecError> {
    let (mut numbers, mut icase, mut word, mut invert) = (false, false, false, false);
    let mut mode = Mode::Lines;
    let mut dialect = Dialect::Basic;
    let mut patterns: Vec<String> = Vec::new();
    let mut operands = Vec::new();
    let mut raw_paths = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let arg = args[idx];
        idx += 1;
        match arg {
            "--" => {
                raw_paths.extend(args[idx..].iter().map(|p| p.to_string()));
                break;
            }
            "-e" => {
                let value = args
                    .get(idx)
                    .ok_or_else(|| ExecError::Fail("git grep: -e needs a value".to_string()))?;
                idx += 1;
                patterns.push(value.to_string());
            }
            "-n" | "--line-number" => numbers = true,
            "-i" | "--ignore-case" => icase = true,
            "-w" | "--word-regexp" => word = true,
            "-v" | "--invert-match" => invert = true,
            "-l" | "--files-with-matches" => mode = Mode::Names,
            "-c" | "--count" => mode = Mode::Count,
            "-F" | "--fixed-strings" => dialect = Dialect::Fixed,
            "-E" | "--extended-regexp" => dialect = Dialect::Extended,
            "-G" | "--basic-regexp" => dialect = Dialect::Basic,
            "--no-color" => {}
            _ if arg.starts_with('-') && arg != "-" => return Err(unsupported("grep", arg)),
            _ => operands.push(arg),
        }
    }
    let mut operands = operands.into_iter();
    if patterns.is_empty() {
        let pattern = operands
            .next()
            .ok_or_else(|| ExecError::Fail("git grep: a pattern is needed".to_string()))?;
        patterns.push(pattern.to_string());
    }
    // Révisions d'abord, puis chemins.
    let mut revs = Vec::new();
    let mut operand_paths = Vec::new();
    for operand in operands {
        if operand_paths.is_empty() && rev::resolve(&git.repo, operand).is_ok() {
            revs.push(operand);
        } else {
            operand_paths.push(operand.to_string());
        }
    }
    raw_paths.splice(0..0, operand_paths);
    if revs.is_empty() {
        return Err(ExecError::Fail(
            "git grep: a revision is needed (e.g. git grep <pattern> HEAD); to search the working tree, use the console's grep"
                .to_string(),
        ));
    }
    let originals = patterns.clone();
    let patterns: Vec<String> = match dialect {
        Dialect::Basic => patterns.iter().map(|p| basic_to_extended(p)).collect(),
        _ => patterns,
    };
    let matcher = grep::regex::RegexMatcherBuilder::new()
        .case_insensitive(icase)
        .word(word)
        .fixed_strings(dialect == Dialect::Fixed)
        .build_many(&patterns)
        .map_err(|err| {
            crate::commands::grep::pattern_error("git grep", &originals, &err.to_string())
        })?;
    let mut search = Search {
        git,
        matcher,
        invert,
        numbers,
        mode,
        specs: paths::normalize_all(&raw_paths)?,
        out: String::new(),
        sensitive: 0,
        too_large: 0,
    };
    let mut found = false;
    for spec in revs {
        let id = rev::resolve(&git.repo, spec)?;
        let tree = git
            .repo
            .repo
            .find_object(id)
            .ok()
            .and_then(|o| o.peel_to_tree().ok())
            .ok_or_else(|| {
                ExecError::Fail(format!("git grep: '{spec}' is not a commit or tree"))
            })?;
        found |= search.tree(tree.id, "", spec)?;
    }
    let mut notice = skipped_notice("git grep", search.sensitive, Skipped::Sensitive);
    notice.push_str(&skipped_notice(
        "git grep",
        search.too_large,
        Skipped::TooLarge,
    ));
    Ok((search.out, notice, if found { 0 } else { 1 }))
}

impl Search<'_> {
    /// Parcourt l'arbre en profondeur, dans l'ordre de git ; vrai si une
    /// ligne a été retenue.
    fn tree(&mut self, id: gix::ObjectId, prefix: &str, rev: &str) -> Result<bool, ExecError> {
        let git = self.git;
        let tree = git
            .repo
            .repo
            .find_tree(id)
            .map_err(|e| ExecError::Fail(format!("git grep: {}", git.repo.scrub(e))))?;
        let mut found = false;
        for entry in tree.iter() {
            git.budget.check("git grep")?;
            if self.out.len() > git.budget.max_output {
                break;
            }
            let entry =
                entry.map_err(|e| ExecError::Fail(format!("git grep: {}", git.repo.scrub(e))))?;
            let path = format!("{prefix}{}", entry.filename().to_str_lossy());
            let mode = entry.mode();
            if mode.is_tree() {
                let inside = self.specs.is_empty()
                    || self.specs.iter().any(|s| {
                        paths::matches(&path, std::slice::from_ref(s))
                            || s.starts_with(&format!("{path}/"))
                    });
                if inside {
                    found |= self.tree(entry.object_id(), &format!("{path}/"), rev)?;
                }
                continue;
            }
            if mode.is_commit() || !paths::matches(&path, &self.specs) {
                continue;
            }
            if git.sensibles.is_sensitive(&path, false) {
                self.sensitive += 1;
                continue;
            }
            let (_, size) = git.header(entry.object_id())?;
            if size > git.budget.max_blob as u64 {
                self.too_large += 1;
                continue;
            }
            let data = git.object(entry.object_id())?.1;
            found |= self.blob(&data, &format!("{rev}:{}", super::diff::quote_path(&path)));
        }
        Ok(found)
    }

    fn blob(&mut self, data: &[u8], name: &str) -> bool {
        let binary = data[..data.len().min(8000)].contains(&0);
        let mut count = 0usize;
        for (idx, line) in data.lines_with_terminator().enumerate() {
            let line = line.strip_suffix(b"\n").unwrap_or(line);
            if self.matcher.is_match(line).unwrap_or(false) == self.invert {
                continue;
            }
            count += 1;
            if binary {
                self.out.push_str(&format!("Binary file {name} matches\n"));
                return true;
            }
            match self.mode {
                Mode::Names => {
                    self.out.push_str(name);
                    self.out.push('\n');
                    return true;
                }
                Mode::Count => {}
                Mode::Lines => {
                    self.out.push_str(name);
                    self.out.push(':');
                    if self.numbers {
                        self.out.push_str(&format!("{}:", idx + 1));
                    }
                    self.out.push_str(&line.to_str_lossy());
                    self.out.push('\n');
                }
            }
        }
        if self.mode == Mode::Count && count > 0 {
            self.out.push_str(&format!("{name}:{count}\n"));
        }
        count > 0
    }
}

/// Expression basique (défaut de git) vers la syntaxe étendue : `\(`,
/// `\)`, `\{`, `\}`, `\|`, `\+`, `\?` sont des opérateurs ; `(`, `)`, `{`,
/// `}`, `|`, `+`, `?` seuls sont des caractères.
fn basic_to_extended(pattern: &str) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        if in_class {
            out.push(c);
            if c == ']' {
                in_class = false;
            }
            continue;
        }
        match c {
            '\\' => match chars.next() {
                Some(op @ ('(' | ')' | '{' | '}' | '|' | '+' | '?')) => out.push(op),
                Some(next) => {
                    out.push('\\');
                    out.push(next);
                }
                None => out.push_str("\\\\"),
            },
            '(' | ')' | '{' | '}' | '|' | '+' | '?' => {
                out.push('\\');
                out.push(c);
            }
            '[' => {
                in_class = true;
                out.push('[');
                if chars.peek() == Some(&'^') {
                    out.push('^');
                    chars.next();
                }
                if chars.peek() == Some(&']') {
                    out.push(']');
                    chars.next();
                }
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::basic_to_extended;

    #[test]
    fn basic_regex_translation() {
        assert_eq!(basic_to_extended("a+b"), "a\\+b");
        assert_eq!(basic_to_extended("a\\+b"), "a+b");
        assert_eq!(basic_to_extended("f(x)"), "f\\(x\\)");
        assert_eq!(basic_to_extended("\\(a\\|b\\)"), "(a|b)");
        assert_eq!(basic_to_extended("[(+]x"), "[(+]x");
        assert_eq!(basic_to_extended("[]a]"), "[]a]");
        assert_eq!(basic_to_extended("a\\.b"), "a\\.b");
    }
}
