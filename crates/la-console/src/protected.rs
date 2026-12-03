//! Zones protégées en écriture (décision D4.4 de la phase 4).
//!
//! Aucune écriture de la console n'y aboutit : ni création, ni
//! modification, ni déplacement, ni suppression. Sont protégés :
//!
//! - [`ALWAYS_PROTECTED`] : `.git` et la configuration de la console, pour
//!   tous les dépôts ;
//! - les fichiers sensibles de `la-console.toml` (déjà illisibles) ;
//! - les lockfiles déclarés dans `trusted.toml` ;
//! - les motifs ajoutés par l'humain dans `[protected_files]`.
//!
//! Comme les fichiers sensibles, la comparaison ne tient pas compte de la
//! casse : sur un système insensible à la casse, `.GIT/config` est
//! `.git/config`.

use crate::config::{ConfigError, Sensibles};

/// Motifs protégés dans tout dépôt, au format `.gitignore`. Un dépôt git
/// imbriqué (`.git` d'un sous-module) est protégé aussi.
pub const ALWAYS_PROTECTED: &[&str] =
    &[".git", "/la-console.toml", "/trusted.toml", "/.la-console/"];

/// Ensemble des zones protégées d'un dépôt.
#[derive(Debug, Clone)]
pub struct Protected {
    /// [`ALWAYS_PROTECTED`], motifs de l'humain et lockfiles.
    zones: Sensibles,
    sensibles: Sensibles,
}

impl Protected {
    /// `patterns` : motifs de `[protected_files]` ; `lockfiles` : chemins
    /// exacts déclarés dans `trusted.toml`.
    pub fn new(
        patterns: &[String],
        sensibles: Sensibles,
        lockfiles: &[String],
    ) -> Result<Self, ConfigError> {
        let lockfiles: Vec<String> = lockfiles.iter().map(|path| exact(path)).collect();
        let all: Vec<&str> = ALWAYS_PROTECTED
            .iter()
            .copied()
            .chain(patterns.iter().map(String::as_str))
            .chain(lockfiles.iter().map(String::as_str))
            .collect();
        Ok(Self {
            zones: Sensibles::new(&all)?,
            sensibles,
        })
    }

    /// Vrai si `rel` (relatif à la racine, avec des `/`) est protégé,
    /// lui-même ou par l'un de ses dossiers parents.
    pub fn is_protected(&self, rel: &str, is_dir: bool) -> bool {
        self.zones.is_sensitive(rel, is_dir) || self.sensibles.is_sensitive(rel, is_dir)
    }
}

/// Sans configuration : [`ALWAYS_PROTECTED`] seulement.
impl Default for Protected {
    fn default() -> Self {
        Self::new(&[], Sensibles::none(), &[]).expect("motifs constants valides")
    }
}

/// Motif `.gitignore` qui ne désigne que le chemin `path`, depuis la racine.
fn exact(path: &str) -> String {
    let path = path.trim_start_matches("./");
    let mut out = String::from("/");
    for c in path.chars() {
        if matches!(c, '\\' | '*' | '?' | '[' | ']' | '!' | '#' | ' ') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn protected(patterns: &[&str], lockfiles: &[&str]) -> Protected {
        let patterns: Vec<String> = patterns.iter().map(|p| p.to_string()).collect();
        let lockfiles: Vec<String> = lockfiles.iter().map(|p| p.to_string()).collect();
        let sensibles = Sensibles::new(&[".env", "*.pem"]).unwrap();
        Protected::new(&patterns, sensibles, &lockfiles).unwrap()
    }

    #[test]
    fn always_protected_zones() {
        let p = protected(&[], &[]);
        for (rel, is_dir) in [
            (".git", true),
            (".git/config", false),
            (".git/hooks/pre-commit", false),
            ("vendor/lib/.git", false),
            ("vendor/lib/.git/HEAD", false),
            (".GIT/config", false),
            ("la-console.toml", false),
            ("LA-CONSOLE.TOML", false),
            ("trusted.toml", false),
            (".la-console", true),
            (".la-console/Dockerfile", false),
        ] {
            assert!(p.is_protected(rel, is_dir), "{rel} devrait être protégé");
        }
        for rel in [
            "src/la-console.toml",
            "examples/demo/trusted.toml",
            ".github/workflows/ci.yml",
            ".gitignore",
            "src/main.rs",
        ] {
            assert!(!p.is_protected(rel, false), "{rel} ne devrait pas l'être");
        }
    }

    #[test]
    fn default_keeps_the_fixed_zones() {
        let p = Protected::default();
        assert!(p.is_protected(".git/config", false));
        assert!(p.is_protected("trusted.toml", false));
        assert!(!p.is_protected("src/main.rs", false));
    }

    #[test]
    fn sensitive_files_are_protected() {
        let p = protected(&[], &[]);
        assert!(p.is_protected(".env", false));
        assert!(p.is_protected("app/.env", false));
        assert!(p.is_protected("certs/a.pem", false));
    }

    #[test]
    fn user_patterns_add_zones() {
        let p = protected(&["/docs/", "*.snap"], &[]);
        assert!(p.is_protected("docs/a.md", false));
        assert!(p.is_protected("src/x.snap", false));
        assert!(!p.is_protected("src/docs/a.md", false));
    }

    #[test]
    fn lockfiles_are_exact_paths() {
        let p = protected(&[], &["Cargo.lock", "./web/pnpm-lock.yaml", "a[1]*.lock"]);
        assert!(p.is_protected("Cargo.lock", false));
        assert!(p.is_protected("cargo.lock", false));
        assert!(p.is_protected("web/pnpm-lock.yaml", false));
        assert!(p.is_protected("a[1]*.lock", false));
        assert!(!p.is_protected("sub/Cargo.lock", false));
        assert!(!p.is_protected("pnpm-lock.yaml", false));
        assert!(!p.is_protected("a1x.lock", false));
    }
}
