//! Masquage des secrets par format (décision D1.9).
//!
//! La console ne détient aucun secret. En filet, elle remplace dans toutes
//! ses sorties, messages d'erreur compris, les chaînes qui ont la forme d'un
//! jeton connu : `[secret masqué : <format>]`. Les formats viennent de
//! `la-console.toml` : chacun s'active, se désactive ou se modifie.
//!
//! C'est un filet, pas une garantie : une transformation (par exemple `sed`)
//! peut produire une chaîne qui ne ressemble plus au format.

use std::borrow::Cow;

use regex::{NoExpand, Regex};

/// Formats de secrets actifs, appliqués dans l'ordre de leur nom.
#[derive(Debug, Clone, Default)]
pub struct SecretFormats {
    formats: Vec<SecretFormat>,
}

#[derive(Debug, Clone)]
struct SecretFormat {
    regex: Regex,
    replacement: String,
}

impl SecretFormats {
    /// Aucun format : rien n'est masqué.
    pub fn none() -> Self {
        Self::default()
    }

    /// `formats` : paires (nom, expression régulière). Le nom n'admet que
    /// lettres minuscules, chiffres et `-` : il apparaît dans les sorties.
    pub fn new<'a>(formats: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Self, String> {
        let mut out = Vec::new();
        for (name, pattern) in formats {
            let valid_name = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !valid_name {
                return Err(format!(
                    "nom de format invalide « {name} » (lettres minuscules, chiffres et `-`)"
                ));
            }
            let regex = Regex::new(pattern)
                .map_err(|err| format!("format « {name} » : expression invalide : {err}"))?;
            if regex.is_match("") {
                return Err(format!(
                    "format « {name} » : l'expression accepte le texte vide"
                ));
            }
            out.push(SecretFormat {
                regex,
                replacement: format!("[secret masqué : {name}]"),
            });
        }
        Ok(Self { formats: out })
    }

    pub fn is_empty(&self) -> bool {
        self.formats.is_empty()
    }

    /// Remplace chaque chaîne au format d'un secret par sa mention.
    pub fn mask<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let mut out = Cow::Borrowed(text);
        for format in &self.formats {
            if let Cow::Owned(replaced) = format
                .regex
                .replace_all(&out, NoExpand(&format.replacement))
            {
                out = Cow::Owned(replaced);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_each_match_with_named_mention() {
        let f = SecretFormats::new([("maison", "MAISON-[0-9]{4}")]).unwrap();
        assert_eq!(
            f.mask("a MAISON-1234 b MAISON-5678"),
            "a [secret masqué : maison] b [secret masqué : maison]"
        );
        assert!(matches!(f.mask("rien"), Cow::Borrowed("rien")));
    }

    #[test]
    fn replacement_is_literal() {
        let f = SecretFormats::new([("x", "(a)b")]).unwrap();
        assert_eq!(f.mask("ab"), "[secret masqué : x]");
    }

    #[test]
    fn rejects_bad_names_bad_patterns_and_empty_matches() {
        assert!(SecretFormats::new([("Bad Name", "a")]).is_err());
        assert!(SecretFormats::new([("", "a")]).is_err());
        assert!(SecretFormats::new([("x", "a[")]).is_err());
        assert!(SecretFormats::new([("x", "a*")]).is_err());
    }

    #[test]
    fn none_masks_nothing() {
        assert!(SecretFormats::none().is_empty());
        assert_eq!(SecretFormats::none().mask("ghp_x"), "ghp_x");
    }
}
