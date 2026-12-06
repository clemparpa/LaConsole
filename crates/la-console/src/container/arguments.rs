//! Arguments typés d'une commande du manifeste (décisions D3.2 et D3.11).
//!
//! L'humain déclare chaque argument (`path`, `choice`, `int`, `flag`,
//! `commit`) et sa
//! place dans `args` : un élément entier `"{nom}"`, remplacé par la valeur,
//! ou retiré si l'argument facultatif est absent. L'agent écrit
//! `trusted test --nom valeur` (`--nom` seul pour un `flag`). Aucun texte
//! libre : chaque valeur est contrôlée avant de lancer le conteneur.

use std::collections::BTreeMap;

use serde::Deserialize;

/// Nombre maximal d'arguments déclarés par commande.
pub const MAX_ARGUMENTS: usize = 32;

/// Type d'un argument et ses contraintes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Chemin relatif au repo, existant, confiné, non sensible, hors des
    /// volumes, ne commençant pas par `-`.
    Path,
    /// Une valeur de la liste.
    Choice(Vec<String>),
    /// Entier entre deux bornes incluses.
    Int { min: i64, max: i64 },
    /// Présent ou absent ; présent, il ajoute ces arguments fixes.
    Flag(Vec<String>),
    /// Identifiant de commit git : 4 à 40 chiffres hexadécimaux en
    /// minuscules (D5.4, `git show`). Jamais un nom de branche ni une option.
    Commit,
}

/// Un argument déclaré dans `[commands.<nom>.arguments.<arg>]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawArgument")]
pub struct Argument {
    pub kind: Kind,
    pub required: bool,
    pub description: String,
}

/// Forme lue dans le TOML, avant le contrôle des champs propres à chaque
/// type.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawArgument {
    #[serde(rename = "type")]
    kind: String,
    description: String,
    required: Option<bool>,
    values: Option<Vec<String>>,
    min: Option<i64>,
    max: Option<i64>,
    args: Option<Vec<String>>,
}

impl TryFrom<RawArgument> for Argument {
    type Error = String;

    fn try_from(raw: RawArgument) -> Result<Self, String> {
        let RawArgument {
            kind,
            description,
            required,
            values,
            min,
            max,
            args,
        } = raw;
        let extra = |allowed: &[&str]| -> Result<(), String> {
            let given = [
                ("values", values.is_some()),
                ("min", min.is_some()),
                ("max", max.is_some()),
                ("args", args.is_some()),
                ("required", required.is_some() && kind == "flag"),
            ];
            match given
                .iter()
                .find(|(name, set)| *set && !allowed.contains(name))
            {
                Some((name, _)) => Err(format!("champ `{name}` interdit pour le type {kind}")),
                None => Ok(()),
            }
        };
        let kind = match kind.as_str() {
            "path" => {
                extra(&[])?;
                Kind::Path
            }
            "choice" => {
                extra(&["values"])?;
                let values = values.unwrap_or_default();
                if values.is_empty() {
                    return Err("type choice : `values` vide ou absent".to_string());
                }
                for (idx, value) in values.iter().enumerate() {
                    if value.is_empty() || value.chars().any(char::is_control) {
                        return Err(format!("type choice : valeur invalide {value:?}"));
                    }
                    if values[..idx].contains(value) {
                        return Err(format!("type choice : valeur {value:?} en double"));
                    }
                }
                Kind::Choice(values)
            }
            "int" => {
                extra(&["min", "max"])?;
                let (Some(min), Some(max)) = (min, max) else {
                    return Err("type int : `min` et `max` obligatoires".to_string());
                };
                if min > max {
                    return Err(format!("type int : min ({min}) supérieur à max ({max})"));
                }
                Kind::Int { min, max }
            }
            "commit" => {
                extra(&[])?;
                Kind::Commit
            }
            "flag" => {
                extra(&["args"])?;
                let args = args.unwrap_or_default();
                if args.is_empty() {
                    return Err("type flag : `args` vide ou absent".to_string());
                }
                if args.iter().any(|a| a.chars().any(char::is_control)) {
                    return Err("type flag : caractère de contrôle interdit".to_string());
                }
                Kind::Flag(args)
            }
            other => {
                return Err(format!(
                    "type « {other} » inconnu (path, choice, int, flag ou commit)"
                ))
            }
        };
        if description.chars().any(char::is_control) {
            return Err("description : caractère de contrôle interdit".to_string());
        }
        Ok(Self {
            kind,
            required: required.unwrap_or(false),
            description,
        })
    }
}

/// `"{nom}"` si l'élément de `args` est la place d'un argument : un nom
/// valide entre accolades. `{}` ou `{ x }` restent du texte.
pub fn placeholder(arg: &str) -> Option<&str> {
    arg.strip_prefix('{')?
        .strip_suffix('}')
        .filter(|name| super::manifest::is_command_name(name))
}

/// Contrôle la place des arguments dans `args` : chaque argument déclaré
/// apparaît exactement une fois, comme élément entier ; une place inconnue
/// ou une substitution au milieu d'une chaîne est refusée.
pub fn check_places(args: &[String], arguments: &BTreeMap<String, Argument>) -> Result<(), String> {
    if arguments.len() > MAX_ARGUMENTS {
        return Err(format!("plus de {MAX_ARGUMENTS} arguments déclarés"));
    }
    for name in arguments.keys() {
        if !super::manifest::is_command_name(name) {
            return Err(format!(
                "argument « {name} » : nom invalide (une minuscule, puis des minuscules, \
                 chiffres ou `-`)"
            ));
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    for arg in args {
        if let Some(name) = placeholder(arg) {
            if !arguments.contains_key(name) {
                return Err(format!("`{arg}` : argument « {name} » non déclaré"));
            }
            if seen.contains(&name) {
                return Err(format!("`{arg}` : argument placé deux fois dans `args`"));
            }
            seen.push(name);
            continue;
        }
        if let Some(name) = arguments
            .keys()
            .find(|name| arg.contains(&format!("{{{name}}}")))
        {
            return Err(format!(
                "`{arg}` : « {{{name}}} » doit être un élément entier de `args` \
                 (pas de substitution au milieu d'une chaîne)"
            ));
        }
    }
    if let Some(name) = arguments.keys().find(|name| !seen.contains(&name.as_str())) {
        return Err(format!(
            "argument « {name} » déclaré mais absent de `args` (ajoutez \"{{{name}}}\")"
        ));
    }
    Ok(())
}

/// Syntaxe d'une commande pour `help` : `trusted test --file <path> [--release]`.
pub fn syntax(name: &str, arguments: &BTreeMap<String, Argument>) -> String {
    let mut out = format!("trusted {name}");
    for (arg, spec) in arguments {
        let value = match &spec.kind {
            Kind::Path => format!("--{arg} <path>"),
            Kind::Choice(values) => format!("--{arg} <{}>", values.join("|")),
            Kind::Int { min, max } => format!("--{arg} <{min}..{max}>"),
            Kind::Flag(_) => format!("--{arg}"),
            Kind::Commit => format!("--{arg} <commit>"),
        };
        if spec.required {
            out.push_str(&format!(" {value}"));
        } else {
            out.push_str(&format!(" [{value}]"));
        }
    }
    out
}

/// Remplace les places de `args` par les valeurs données par l'agent.
///
/// `words` : ce qui suit `trusted <nom>`. `check_path` contrôle une valeur
/// de type `path` et rend le chemin à passer au programme.
pub fn bind(
    args: &[String],
    arguments: &BTreeMap<String, Argument>,
    words: &[String],
    check_path: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Vec<String>, String> {
    let mut given: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        let Some(name) = word.strip_prefix("--") else {
            return Err(format!(
                "« {word} » : argument attendu sous la forme --nom{}",
                hint(arguments)
            ));
        };
        let Some((name, spec)) = arguments.get_key_value(name) else {
            let detail = if name.contains('=') {
                " (écrivez --nom valeur, sans `=`)".to_string()
            } else {
                hint(arguments)
            };
            return Err(format!("argument inconnu « {word} »{detail}"));
        };
        if given.contains_key(name.as_str()) {
            return Err(format!("argument --{name} donné deux fois"));
        }
        let value = match &spec.kind {
            Kind::Flag(fixed) => fixed.clone(),
            kind => {
                let Some(raw) = words.next() else {
                    return Err(format!("--{name} : valeur manquante"));
                };
                vec![check_value(name, kind, raw, check_path)?]
            }
        };
        given.insert(name, value);
    }
    if let Some((name, _)) = arguments
        .iter()
        .find(|(name, spec)| spec.required && !given.contains_key(name.as_str()))
    {
        return Err(format!("--{name} obligatoire"));
    }
    let mut out = Vec::with_capacity(args.len());
    for arg in args {
        match placeholder(arg).filter(|name| arguments.contains_key(*name)) {
            Some(name) => out.extend(given.remove(name).unwrap_or_default()),
            None => out.push(arg.clone()),
        }
    }
    Ok(out)
}

fn hint(arguments: &BTreeMap<String, Argument>) -> String {
    if arguments.is_empty() {
        " ; cette commande n'accepte aucun argument".to_string()
    } else {
        let names: Vec<String> = arguments.keys().map(|n| format!("--{n}")).collect();
        format!(" (arguments : {})", names.join(", "))
    }
}

fn check_value(
    name: &str,
    kind: &Kind,
    raw: &str,
    check_path: &dyn Fn(&str) -> Result<String, String>,
) -> Result<String, String> {
    match kind {
        Kind::Path => check_path(raw).map_err(|err| format!("--{name} : {err}")),
        Kind::Choice(values) => {
            if values.iter().any(|v| v == raw) {
                Ok(raw.to_string())
            } else {
                Err(format!(
                    "--{name} : « {raw} » n'est pas une valeur permise ({})",
                    values.join(", ")
                ))
            }
        }
        Kind::Int { min, max } => {
            let out_of =
                || format!("--{name} : entier entre {min} et {max} attendu, « {raw} » reçu");
            let digits = raw.strip_prefix('-').unwrap_or(raw);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(out_of());
            }
            match raw.parse::<i64>() {
                Ok(value) if (*min..=*max).contains(&value) => Ok(value.to_string()),
                _ => Err(out_of()),
            }
        }
        Kind::Commit => {
            let hex = raw
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            if (4..=40).contains(&raw.len()) && hex {
                Ok(raw.to_string())
            } else {
                Err(format!(
                    "--{name} : identifiant de commit attendu (4 à 40 caractères 0-9a-f, \
                     comme dans git log --oneline), « {raw} » reçu"
                ))
            }
        }
        Kind::Flag(_) => unreachable!("un flag n'a pas de valeur"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(toml_text: &str) -> Result<BTreeMap<String, Argument>, String> {
        #[derive(Deserialize)]
        struct Wrapper {
            arguments: BTreeMap<String, Argument>,
        }
        toml::from_str::<Wrapper>(toml_text)
            .map(|w| w.arguments)
            .map_err(|err| err.to_string())
    }

    const DECLARED: &str = r#"
[arguments.file]
type = "path"
description = "Fichier de test"
[arguments.level]
type = "choice"
description = "Profil"
values = ["debug", "release"]
required = true
[arguments.jobs]
type = "int"
description = "Tâches"
min = 1
max = 16
[arguments.verbose]
type = "flag"
description = "Détails"
args = ["-v", "--nocapture"]
"#;

    fn declared() -> BTreeMap<String, Argument> {
        arguments(DECLARED).unwrap()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn args() -> Vec<String> {
        strings(&["test", "{level}", "{jobs}", "{file}", "{verbose}", "--"])
    }

    fn accept_path(value: &str) -> Result<String, String> {
        Ok(format!("checked/{value}"))
    }

    fn run(words: &[&str]) -> Result<Vec<String>, String> {
        bind(&args(), &declared(), &strings(words), &accept_path)
    }

    #[test]
    fn the_four_types_parse() {
        let a = declared();
        assert_eq!(a["file"].kind, Kind::Path);
        assert!(!a["file"].required);
        assert_eq!(
            a["level"].kind,
            Kind::Choice(strings(&["debug", "release"]))
        );
        assert!(a["level"].required);
        assert_eq!(a["jobs"].kind, Kind::Int { min: 1, max: 16 });
        assert_eq!(
            a["verbose"].kind,
            Kind::Flag(strings(&["-v", "--nocapture"]))
        );
        assert_eq!(a["verbose"].description, "Détails");
    }

    #[test]
    fn declarations_are_checked() {
        let one = |body: &str| arguments(&format!("[arguments.a]\ndescription = \"d\"\n{body}"));
        for bad in [
            "type = \"text\"",
            "type = \"path\"\nvalues = [\"a\"]",
            "type = \"path\"\nother = 1",
            "type = \"choice\"",
            "type = \"choice\"\nvalues = []",
            "type = \"choice\"\nvalues = [\"a\", \"a\"]",
            "type = \"choice\"\nvalues = [\"\"]",
            "type = \"choice\"\nvalues = [\"a\\nb\"]",
            "type = \"int\"\nmin = 1",
            "type = \"int\"\nmin = 2\nmax = 1",
            "type = \"int\"\nmin = 1\nmax = 2\nargs = [\"x\"]",
            "type = \"flag\"",
            "type = \"flag\"\nargs = []",
            "type = \"flag\"\nargs = [\"x\"]\nrequired = true",
            "type = \"flag\"\nargs = [\"a\\u0000\"]",
        ] {
            assert!(one(bad).is_err(), "{bad}");
        }
        assert!(
            arguments("[arguments.a]\ntype = \"path\"\n").is_err(),
            "description"
        );
        assert!(one("type = \"path\"\nrequired = true").is_ok());
        assert!(one("type = \"int\"\nmin = -3\nmax = -3").is_ok());
    }

    #[test]
    fn places_are_checked() {
        let a = declared();
        assert!(check_places(&args(), &a).is_ok());
        let missing = strings(&["{level}", "{jobs}", "{file}"]);
        assert!(check_places(&missing, &a)
            .unwrap_err()
            .contains("« verbose »"));
        let twice = [args(), strings(&["{file}"])].concat();
        assert!(check_places(&twice, &a).unwrap_err().contains("deux fois"));
        let unknown = [args(), strings(&["{other}"])].concat();
        assert!(check_places(&unknown, &a)
            .unwrap_err()
            .contains("non déclaré"));
        let inside = [args(), strings(&["--file={file}"])].concat();
        assert!(check_places(&inside, &a)
            .unwrap_err()
            .contains("élément entier"));
        // Les accolades sans rapport avec un argument restent du texte.
        let literal = strings(&["{}", "{ x }", "a{b}c"]);
        assert!(check_places(&literal, &BTreeMap::new()).is_ok());
        let mut bad_name = BTreeMap::new();
        bad_name.insert("Bad".to_string(), a["file"].clone());
        assert!(check_places(&strings(&["{Bad}"]), &bad_name)
            .unwrap_err()
            .contains("nom invalide"));
    }

    #[test]
    fn values_take_their_place_and_absent_ones_disappear() {
        assert_eq!(run(&["--level", "debug"]).unwrap(), ["test", "debug", "--"]);
        assert_eq!(
            run(&[
                "--verbose",
                "--file",
                "src/a.rs",
                "--jobs",
                "4",
                "--level",
                "release"
            ])
            .unwrap(),
            [
                "test",
                "release",
                "4",
                "checked/src/a.rs",
                "-v",
                "--nocapture",
                "--"
            ]
        );
    }

    #[test]
    fn agent_errors_are_explained() {
        let err = |words: &[&str]| run(words).unwrap_err();
        assert!(err(&[]).contains("--level obligatoire"));
        assert!(err(&["--level"]).contains("valeur manquante"));
        assert!(err(&["--level", "fast"]).contains("debug, release"));
        assert!(err(&["--level", "debug", "--level", "debug"]).contains("deux fois"));
        assert!(err(&["--other", "x"]).contains("--file"));
        assert!(err(&["--level=debug"]).contains("sans `=`"));
        assert!(err(&["debug"]).contains("--nom"));
        for bad in [
            "0",
            "17",
            "+4",
            "04x",
            "",
            "-",
            "1e3",
            "99999999999999999999",
        ] {
            assert!(
                err(&["--level", "debug", "--jobs", bad]).contains("entre 1 et 16"),
                "{bad}"
            );
        }
        let refuse = |_: &str| Err("refusé".to_string());
        let out = bind(&args(), &declared(), &strings(&["--file", "x"]), &refuse);
        assert_eq!(out.unwrap_err(), "--file : refusé");
        let none = bind(
            &strings(&["a"]),
            &BTreeMap::new(),
            &strings(&["--x"]),
            &accept_path,
        );
        assert!(none.unwrap_err().contains("aucun argument"));
    }

    /// D6b.9, D6b.10 (campagne, piste C8) : `int` et `choice` aux limites ;
    /// toute autre forme est refusée, jamais transmise.
    #[test]
    fn typed_arguments_at_their_limits() {
        let ok = |words: &[&str]| run(words).unwrap();
        assert_eq!(ok(&["--level", "debug", "--jobs", "1"])[2], "1");
        assert_eq!(ok(&["--level", "debug", "--jobs", "16"])[2], "16");
        for bad in [
            "\u{FF14}", " 4", "4 ", "4\n", "0x4", "4.0", "--4", "\u{0664}",
        ] {
            assert!(
                run(&["--level", "debug", "--jobs", bad]).is_err(),
                "{bad:?}"
            );
        }
        for bad in [
            "DEBUG",
            "debug ",
            "debug;true",
            "debug\n",
            "deb",
            "debug\u{200B}",
        ] {
            assert!(run(&["--level", bad]).is_err(), "{bad:?}");
        }
        let wide = arguments(&format!(
            "[arguments.n]\ntype = \"int\"\ndescription = \"d\"\nmin = {}\nmax = {}\n",
            i64::MIN,
            i64::MAX
        ))
        .unwrap();
        let bind_n = |value: &str| {
            bind(
                &strings(&["{n}"]),
                &wide,
                &strings(&["--n", value]),
                &accept_path,
            )
        };
        assert_eq!(
            bind_n(&i64::MIN.to_string()).unwrap(),
            [i64::MIN.to_string()]
        );
        assert_eq!(
            bind_n(&i64::MAX.to_string()).unwrap(),
            [i64::MAX.to_string()]
        );
        assert!(bind_n("9223372036854775808").is_err());
        assert!(bind_n("-9223372036854775809").is_err());
    }

    #[test]
    fn ints_are_rendered_canonically() {
        assert_eq!(run(&["--level", "debug", "--jobs", "007"]).unwrap()[2], "7");
        let neg =
            arguments("[arguments.n]\ntype = \"int\"\ndescription = \"d\"\nmin = -5\nmax = 5\n")
                .unwrap();
        let out = bind(
            &strings(&["{n}"]),
            &neg,
            &strings(&["--n", "-0"]),
            &accept_path,
        );
        assert_eq!(out.unwrap(), ["0"]);
    }

    #[test]
    fn syntax_lists_every_argument() {
        assert_eq!(
            syntax("test", &declared()),
            "trusted test [--file <path>] [--jobs <1..16>] --level <debug|release> [--verbose]"
        );
        assert_eq!(syntax("lint", &BTreeMap::new()), "trusted lint");
    }

    /// D5.4 : `git show` ne reçoit qu'un identifiant hexadécimal.
    #[test]
    fn commit_accepts_only_a_hex_id() {
        let args = arguments(
            "[arguments.commit]\ntype = \"commit\"\ndescription = \"c\"\nrequired = true\n",
        )
        .unwrap();
        let no_path = |_: &str| -> Result<String, String> { unreachable!() };
        let run = |value: &str| {
            bind(
                &["show".into(), "{commit}".into()],
                &args,
                &["--commit".into(), value.into()],
                &no_path,
            )
        };
        assert_eq!(run("0565516").unwrap(), ["show", "0565516"]);
        assert_eq!(run(&"a".repeat(40)).unwrap()[1], "a".repeat(40));
        for bad in [
            "abc",
            "HEAD",
            "main",
            "--output=x",
            "-p",
            "0565516~1",
            "ABCDEF",
            "g123",
            &"a".repeat(41),
        ] {
            assert!(
                run(bad).unwrap_err().contains("identifiant de commit"),
                "{bad}"
            );
        }
        assert_eq!(
            syntax("git-show", &args),
            "trusted git-show --commit <commit>"
        );
        assert!(
            arguments("[arguments.c]\ntype = \"commit\"\ndescription = \"c\"\nmin = 1\n").is_err()
        );
    }
}
