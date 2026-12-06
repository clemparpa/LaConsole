//! Noms écrits par la console (décision D6b.2).
//!
//! Un système de fichiers insensible à la casse (APFS, NTFS) ou à la
//! normalisation Unicode (APFS) confond des noms que la comparaison des zones
//! distingue : `truſted.toml` y est `trusted.toml`. Ce module donne :
//!
//! - [`variants`] : les formes d'un chemin à contrôler en plus de celle
//!   demandée (pliage de casse complet, formes normalisées) ;
//! - [`deceptive`] : le premier caractère trompeur d'un nom, refusé à
//!   l'écriture : invisible ou de contrôle, ou non ASCII mais plié en
//!   ASCII (`ſ`, signe Kelvin, ligature `ﬀ`…). Les lettres accentuées
//!   ordinaires restent permises.

use unicode_normalization::UnicodeNormalization;

/// Pliage de casse complet approché : majuscules puis minuscules, ce qui
/// ramène `ſ` à `s`, `ß` à `ss`, le signe Kelvin à `k`.
fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .collect()
}

/// Formes de `rel` qu'un système de fichiers peut confondre avec lui, sans
/// `rel` lui-même : pliée puis composée (NFC) et décomposée (NFD).
pub fn variants(rel: &str) -> Vec<String> {
    let folded = fold(&rel.nfd().collect::<String>());
    let mut out: Vec<String> = [folded.nfc().collect(), folded.nfd().collect()]
        .into_iter()
        .filter(|form: &String| form != rel)
        .collect();
    out.dedup();
    out
}

/// Forme pliée puis composée (NFC) de `text` : celle que [`variants`]
/// contrôle. Les motifs de zone y sont aussi ramenés, car leur comparaison
/// n'ignore que la casse ASCII.
pub fn folded(text: &str) -> String {
    fold(&text.nfd().collect::<String>()).nfc().collect()
}

/// Premier caractère trompeur de `name`, s'il y en a un.
pub fn deceptive(name: &str) -> Option<char> {
    name.chars().find(|&c| invisible(c) || folds_to_ascii(c))
}

fn folds_to_ascii(c: char) -> bool {
    !c.is_ascii() && {
        let folded: String = fold(c.encode_utf8(&mut [0; 4])).nfc().collect();
        folded.is_ascii()
    }
}

/// Caractères de contrôle et de format (catégories Cc, Cf), sélecteurs de
/// variante et lettres de remplissage : invisibles dans un nom.
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{0600}'..='\u{0605}'
                | '\u{061C}'
                | '\u{06DD}'
                | '\u{070F}'
                | '\u{0890}'..='\u{0891}'
                | '\u{08E2}'
                | '\u{115F}'..='\u{1160}'
                | '\u{17B4}'..='\u{17B5}'
                | '\u{180B}'..='\u{180F}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{3164}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{FFF0}'..='\u{FFFB}'
                | '\u{110BD}'
                | '\u{110CD}'
                | '\u{13430}'..='\u{1343F}'
                | '\u{1BCA0}'..='\u{1BCA3}'
                | '\u{1D173}'..='\u{1D17A}'
                | '\u{E0000}'..='\u{E0FFF}'
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookalikes_and_invisibles_are_deceptive() {
        for name in [
            "tru\u{17F}ted.toml", // ſ
            "\u{212A}ey",         // signe Kelvin
            "\u{FB00}.txt",       // ligature ff
            "\u{131}ndex",        // i sans point
            "Stra\u{DF}e.txt",    // ß, plié en `ss` (règle B de D6b.2)
            "a\u{200B}b",         // espace de largeur nulle
            "a\u{202E}b",         // inversion de direction
            "a\u{FEFF}b",
            "a\u{FE0F}b",
            "a\u{7}b",
            "a\u{E0041}b",
        ] {
            assert!(deceptive(name).is_some(), "{name:?}");
        }
    }

    #[test]
    fn ordinary_names_are_not_deceptive() {
        for name in [
            "main.rs",
            "Café.md",
            "cafe\u{301}.md", // é décomposé
            "ÉTÉ",
            "Ωmega",
            "日本語.txt",
            "Ｆullwidth",
        ] {
            assert_eq!(deceptive(name), None, "{name:?}");
        }
    }

    #[test]
    fn variants_cover_case_folding_and_normalization() {
        assert!(variants("tru\u{17F}ted.toml").contains(&"trusted.toml".to_string()));
        assert!(variants("TRUSTED.toml").contains(&"trusted.toml".to_string()));
        assert!(variants("\u{212A}.lock").contains(&"k.lock".to_string()));
        let v = variants("secrets/cle\u{301}.txt");
        assert!(v.contains(&"secrets/clé.txt".to_string()), "{v:?}");
        assert!(variants("src/main.rs").is_empty());
    }
}
