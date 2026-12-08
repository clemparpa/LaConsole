// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

use la_console::parse::{
    all_commands, parse_input, pipe_has_misplaced_trusted, pipe_has_stream_forbidden,
    pipe_has_trusted, Link, Node, ParseError,
};
use proptest::prelude::*;

/// Les mots de l'unique commande simple de `input`.
fn words(input: &str) -> Vec<String> {
    let node = parse_input(input).unwrap_or_else(|err| panic!("{input:?}: {err}"));
    let cmds = all_commands(&node);
    assert_eq!(cmds.len(), 1, "{input:?}");
    cmds[0].argv.iter().map(|arg| arg.text.clone()).collect()
}

/// `s` entre quotes simples, à la manière POSIX (`'it'\''s'`).
fn single_quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[test]
fn trusted_is_allowed_only_as_pipe_head() {
    assert!(matches!(
        parse_input("cat a | trusted x"),
        Err(ParseError::TrustedInPipe)
    ));
    assert!(matches!(
        parse_input("cat a | trusted x | cat b"),
        Err(ParseError::TrustedInPipe)
    ));
    assert!(matches!(
        parse_input("trusted a | trusted b"),
        Err(ParseError::TrustedInPipe)
    ));
    assert!(parse_input("trusted x | cat a").is_ok());
}

#[test]
fn sed_without_path_is_only_allowed_in_stream_position() {
    for cmd in [
        "sed",
        r#"sed "s/a/b/""#,
        "sed -i",
        r#"sed -i "s/a/b/""#,
        r#"sed "s/a/b/" | grep x"#,
        r#"sed "s/a/b/" < f.txt"#,
    ] {
        assert!(
            matches!(parse_input(cmd), Err(ParseError::SedStreamNeedsPipe)),
            "{cmd}"
        );
    }
    assert!(parse_input(r#"cat x | sed "s/a/b/""#).is_ok());
    assert!(parse_input(r#"cat x | sed "s/a/b/" | grep b"#).is_ok());
    assert!(parse_input(r#"cat x | sed "s/a/b/" > out.txt"#).is_ok());
    assert!(parse_input(r#"sed "s/a/b/" f.txt"#).is_ok());
    assert!(parse_input(r#"sed -i "s/a/b/" f.txt"#).is_ok());
    assert!(parse_input(r#"sed "s/a/b/" f.txt | grep x"#).is_ok());
}

#[test]
fn tee_is_only_allowed_in_stream_position() {
    for cmd in [
        "tee out.txt",
        "tee out.txt | grep x",
        "tee out.txt < in.txt",
        "ls && tee out.txt",
    ] {
        assert!(
            matches!(parse_input(cmd), Err(ParseError::TeeNeedsPipe)),
            "{cmd}"
        );
    }
    assert!(parse_input("cat a | tee out.txt").is_ok());
    assert!(parse_input("cat a | tee out.txt | grep x").is_ok());
    assert!(parse_input("cat a | tee out.txt > out2.txt").is_ok());
    assert!(parse_input("cat a | tee out.txt < in.txt").is_ok());
}

#[test]
fn sed_dash_i_and_sub_are_denied_in_stream_position() {
    assert!(matches!(
        parse_input(r#"cat x | sed -i "s/a/b/" f.txt"#),
        Err(ParseError::SedInPlaceInPipe)
    ));
    assert!(matches!(
        parse_input(r#"cat x | sed -i "s/a/b/""#),
        Err(ParseError::SedInPlaceInPipe)
    ));
    assert!(parse_input(r#"sed -i "s/a/b/" f.txt | grep x"#).is_ok());
}

mod proptests {
    use super::*;

    proptest! {
        #[test]
        fn never_trusted_after_a_pipe_head(input in any::<String>()) {
            if let Ok(node) = parse_input(&input) {
                prop_assert!(
                    !pipe_has_misplaced_trusted(&node),
                    "trusted after pipe head for {input:?}"
                );
            }
        }

        #[test]
        fn never_stream_forbidden_command(input in any::<String>()) {
            if let Ok(node) = parse_input(&input) {
                prop_assert!(
                    !pipe_has_stream_forbidden(&node),
                    "sed -i/tee misplaced in a pipe or path-less sed/tee outside stream for {input:?}"
                );
            }
        }

        /// Sans quote ni `\\`, un backtick ou un `$` d'expansion est toujours
        /// refusé : aucune variable, aucune substitution (D5.1).
        #[test]
        fn never_sub_execution(input in any::<String>()) {
            // Hors quotes : un `` ` `` ou un `$` qui ouvrirait une expansion
            // sous bash (nom, `{`, `(`, paramètre spécial) est toujours
            // refusé ; un autre `$` (`^$`) est littéral, comme bash.
            let chars: Vec<char> = input.chars().collect();
            let expands = chars.windows(2).any(|w| {
                w[0] == '$'
                    && (w[1].is_ascii_alphanumeric() || "_{(@*#?$!-".contains(w[1]))
            });
            if !input.contains(['\'', '"', '\\']) && (input.contains('`') || expands) {
                prop_assert!(parse_input(&input).is_err(), "accepted: {input:?}");
            }
        }

        /// Tout texte entre quotes simples revient tel quel, sans glob.
        #[test]
        fn single_quotes_are_literal(s in any::<String>()) {
            let input = format!("echo {}", single_quoted(&s));
            let node = parse_input(&input).unwrap();
            let cmds = all_commands(&node);
            prop_assert_eq!(&cmds[0].argv[1].text, &s);
            prop_assert!(!cmds[0].argv[1].glob);
        }

        /// Entre quotes doubles, `\\` rend littéraux `"`, `\\`, `$`, `` ` ``.
        #[test]
        fn double_quotes_with_escapes_are_literal(s in any::<String>()) {
            let mut escaped = String::new();
            for c in s.chars() {
                if matches!(c, '"' | '\\' | '$' | '`') {
                    escaped.push('\\');
                }
                escaped.push(c);
            }
            let node = parse_input(&format!("echo \"{escaped}\"")).unwrap();
            let cmds = all_commands(&node);
            prop_assert_eq!(&cmds[0].argv[1].text, &s);
            prop_assert!(!cmds[0].argv[1].glob);
        }

        /// Hors quotes, `\\` rend littéral tout caractère sauf la fin de ligne.
        #[test]
        fn backslash_escapes_any_char(s in any::<String>().prop_filter("non vide, sans fin de ligne", |s| !s.is_empty() && !s.contains('\n'))) {
            let escaped: String = s.chars().flat_map(|c| ['\\', c]).collect();
            let node = parse_input(&format!("echo {escaped}")).unwrap();
            let cmds = all_commands(&node);
            prop_assert_eq!(&cmds[0].argv[1].text, &s);
            prop_assert!(!cmds[0].argv[1].glob);
        }

        #[test]
        fn parser_never_panics(input in any::<String>()) {
            let _ = parse_input(&input);
        }
    }
}

#[test]
fn fuzz_crash_escaped_backtick_in_double_quotes() {
    // Cas trouvé par le fuzzer (run nightly 42305933996), quand un backtick
    // était toujours refusé. Avec D5.1, un backtick échappé est littéral.
    assert_eq!(words("echo \"a\\`b\""), ["echo", "a`b"]);
    let bytes: &[u8] = &[
        103, 6, 34, 43, 77, 1, 63, 37, 101, 1, 1, 92, 92, 91, 92, 97, 92, 91, 92, 96, 92, 91, 92,
        92, 0, 34,
    ];
    let input: String = bytes.iter().map(|&b| b as char).collect();
    assert!(parse_input(&input).is_ok());
}

#[test]
fn stray_paren_close_is_rejected() {
    assert!(matches!(
        parse_input("echo a)b"),
        Err(ParseError::SubshellParens)
    ));
}

/// D6.26 : `{` et `}` littéraux comme dans bash quand il n'y a ni groupe
/// de commandes ni expansion d'accolades.
#[test]
fn braces_are_literal_without_expansion() {
    for (line, word) in [
        ("echo a}b", "a}b"),
        ("git show HEAD@{1}", "HEAD@{1}"),
        ("echo {}", "{}"),
        ("echo {a}", "{a}"),
        ("echo x{", "x{"),
        ("echo '{a,b}'", "{a,b}"),
        ("echo {a','b}", "{a,b}"),
        ("echo \\{a,b}", "{a,b}"),
    ] {
        let node = parse_input(line).unwrap_or_else(|e| panic!("{line}: {e}"));
        let cmds = all_commands(&node);
        assert_eq!(cmds[0].argv.last().unwrap().text, word, "{line}");
    }
}

#[test]
fn brace_expansion_and_group_are_rejected() {
    for line in [
        "echo {a,b}",
        "echo x{1..3}y",
        "echo {a,{b,c}}",
        "ls src/{a,b}.rs",
    ] {
        assert!(
            matches!(parse_input(line), Err(ParseError::BraceExpansion)),
            "{line}"
        );
    }
    for line in ["{ echo a; }", "echo a; }", "{ ls"] {
        assert!(
            matches!(parse_input(line), Err(ParseError::BraceGroup)),
            "{line}"
        );
    }
}

#[test]
fn backslash_outside_quotes_escapes_next_char() {
    let node = parse_input("echo a\\b c").unwrap();
    let cmds = all_commands(&node);
    assert_eq!(cmds[0].argv.len(), 3);
    assert_eq!(cmds[0].argv[1].text, "ab");
    assert_eq!(cmds[0].argv[2].text, "c");
}

#[test]
fn backslash_is_literal_in_single_quotes() {
    let node = parse_input("echo 'a\\b'").unwrap();
    let cmds = all_commands(&node);
    assert_eq!(cmds[0].argv[1].text, "a\\b");
}

/// Les formes de l'état des lieux 05, comme sous bash (D5.1).
#[test]
fn posix_quoting_like_bash() {
    assert_eq!(words(r"echo 'it'\''s'"), ["echo", "it's"]);
    assert_eq!(words(r"echo a\ b"), ["echo", "a b"]);
    assert_eq!(words("grep -F '$x' f"), ["grep", "-F", "$x", "f"]);
    assert_eq!(words(r#"echo "a\$b" \$c"#), ["echo", "a$b", "$c"]);
    assert_eq!(
        words(r#"echo "a\b" "\\" "\"""#),
        ["echo", r"a\b", r"\", "\""]
    );
    assert_eq!(words(r#"echo "a"'b'c '' """#), ["echo", "abc", "", ""]);
    assert_eq!(words("echo a\\\nb"), ["echo", "ab"]);
    assert_eq!(words("echo '(a){b}<c>|d;e&f'"), ["echo", "(a){b}<c>|d;e&f"]);
    assert_eq!(parse_input("echo a\\"), Err(ParseError::TrailingBackslash));
    assert_eq!(parse_input("echo \"$x\""), Err(ParseError::Dollar));
    assert_eq!(parse_input("echo 'a"), Err(ParseError::UnterminatedQuote));
    assert_eq!(parse_input("echo \"a"), Err(ParseError::UnterminatedQuote));
}

/// Un métacaractère de glob entre quotes ou échappé est littéral ; hors
/// quotes, il rend le mot glob et les parties littérales sont échappées pour
/// `wax`.
#[test]
fn quoted_glob_characters_are_literal() {
    let arg = |input: &str| {
        let node = parse_input(input).unwrap();
        let arg = all_commands(&node)[0].argv[1].clone();
        (arg.text, arg.glob)
    };
    assert_eq!(arg("cat 'src/*.txt'"), ("src/*.txt".into(), false));
    assert_eq!(arg(r"cat src/\*.txt"), ("src/*.txt".into(), false));
    assert_eq!(arg("cat \"w[1].txt\""), ("w[1].txt".into(), false));
    assert_eq!(arg("cat src/*.txt"), ("src/*.txt".into(), true));
    assert_eq!(arg("cat 'a [b]'/*.txt"), (r"a \[b\]/*.txt".into(), true));
    assert_eq!(arg("cat '{x,y}'*"), (r"\{x\,y\}*".into(), true));
    assert_eq!(arg("cat a,b*"), (r"a\,b*".into(), true));
    assert!(matches!(
        parse_input(r"cat 'a\b'*"),
        Err(ParseError::InvalidGlob(_))
    ));
    assert!(parse_input("echo x > 'out*'").is_ok());
    assert!(matches!(
        parse_input("echo x > out*"),
        Err(ParseError::InvalidGlob(_))
    ));
}

/// `2>` n'est une redirection que si `2` est un mot nu, collé à `>`.
#[test]
fn only_a_bare_2_is_a_file_descriptor() {
    for input in ["echo '2'> f", "echo \\2> f", "echo a2> f", "echo 2 > f"] {
        let node = parse_input(input).unwrap();
        let cmd = all_commands(&node)[0];
        assert!(
            cmd.argv.iter().any(|arg| arg.text.ends_with('2')),
            "{input}"
        );
    }
}

/// Liens d'une ligne enchaînée (D5.2, D5.22).
fn links(input: &str) -> Vec<Link> {
    match parse_input(input).unwrap_or_else(|err| panic!("{input:?}: {err}")) {
        Node::Seq(nodes) => nodes.into_iter().map(|(link, _)| link).collect(),
        _ => vec![Link::Then],
    }
}

#[test]
fn seq_operators_and_line_ends_like_bash() {
    use Link::{And, Or, Then};
    assert_eq!(links("ls ; ls && ls || ls"), [Then, Then, And, Or]);
    assert_eq!(links("ls\nls"), [Then, Then]);
    // Fins de ligne permises en tête, en fin, après `;`, `&&`, `||`, `|`.
    assert_eq!(links("\n\nls ;\n\n ls\n"), [Then, Then]);
    assert_eq!(links("ls &&\n ls ||\n ls"), [Then, And, Or]);
    assert_eq!(links("ls;"), [Then]);
    assert!(matches!(
        parse_input("cat a |\n grep x").unwrap(),
        Node::Pipe(_)
    ));
    // Une fin de ligne entre quotes reste dans le texte.
    assert_eq!(words("echo 'a\nb'"), ["echo", "a\nb"]);
    for bad in [
        "", "\n", ";", "; ls", "ls ;; ls", "ls ||", "ls &&\n", "ls |\n",
    ] {
        assert_eq!(parse_input(bad), Err(ParseError::MissingCommand), "{bad:?}");
    }
}

/// `#` en début de mot ouvre un commentaire jusqu'à la fin de la ligne
/// (D5.21).
#[test]
fn comments_like_bash() {
    assert_eq!(words("echo a # b c"), ["echo", "a"]);
    assert_eq!(words("echo a#b '#c' \\#d"), ["echo", "a#b", "#c", "#d"]);
    assert_eq!(links("echo a # x ; rm f\necho b"), [Link::Then, Link::Then]);
    assert_eq!(words("echo a;#x"), ["echo", "a"]);
    assert_eq!(parse_input("# rien"), Err(ParseError::MissingCommand));
}

#[test]
fn all_commands_collects_seq_and_pipe() {
    let node = parse_input("ls && cat a | grep b; echo done").unwrap();
    let names: Vec<&str> = all_commands(&node)
        .iter()
        .map(|c| c.argv[0].text.as_str())
        .collect();
    assert_eq!(names, ["ls", "cat", "grep", "echo"]);
}

#[test]
fn pipe_has_trusted_flags_pipe_and_seq() {
    use la_console::parse::{Arg, SimpleCommand};
    let trusted = || SimpleCommand {
        argv: vec![Arg {
            text: "trusted".to_string(),
            glob: false,
        }],
        redirects: vec![],
    };
    let plain = || SimpleCommand {
        argv: vec![Arg {
            text: "cat".to_string(),
            glob: false,
        }],
        redirects: vec![],
    };
    assert!(pipe_has_trusted(&Node::Pipe(vec![plain(), trusted()])));
    assert!(pipe_has_trusted(&Node::Seq(vec![(
        Link::Then,
        Node::Pipe(vec![trusted()])
    )])));
    assert!(!pipe_has_trusted(&Node::Simple(trusted())));
    assert!(!pipe_has_trusted(&Node::Pipe(vec![plain(), plain()])));
}
