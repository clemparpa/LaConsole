use std::path::Path;

pub const DEFAULT_MAX_GLOB_MATCHES: usize = 1024;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("missing command")]
    MissingCommand,
    #[error("unterminated quote")]
    UnterminatedQuote,
    #[error("'`' is not allowed (no command substitution): write it in single quotes or as \\` for a literal backtick")]
    Backticks,
    #[error("background '&' is not allowed")]
    BackgroundAmpersand,
    #[error("appending stderr ('2>>' / '&>>') is not supported in v1")]
    AppendStderrUnsupported,
    #[error("parentheses (subshells) are not allowed")]
    SubshellParens,
    #[error("'trusted' is only allowed as the first command of a pipe (never after '|')")]
    TrustedInPipe,
    #[error("redirection is only allowed on the last command of a pipe")]
    RedirectInPipe,
    #[error("'sed' without a file path is only allowed in stream position (after '|' in a pipe); usage: sed [-i] s/<pat>/<repl>/[g] <path...>")]
    SedStreamNeedsPipe,
    #[error("'sed -i' is not allowed in stream position (after '|'): in-place rewrite stays a standalone command with file paths")]
    SedInPlaceInPipe,
    #[error("'tee' is only allowed in stream position (after '|' in a pipe): there is no terminal stdin in this protocol; usage: <cmd> | tee <path>")]
    TeeNeedsPipe,
    #[error("variable assignment is not allowed")]
    Assignment,
    #[error("'$' is not allowed (no variables, no substitution): write '$x' in single quotes or \\$x for a literal '$'")]
    Dollar,
    #[error("a trailing '\\' escapes nothing")]
    TrailingBackslash,
    #[error("unexpected operator '{0}'")]
    UnexpectedOperator(String),
    #[error("brace expansion ('{{a,b}}', '{{1..3}}') is not supported: write each word, or quote the braces for a literal")]
    BraceExpansion,
    #[error("'{{ ... }}' (command group) is not supported: write the commands with ';' or '&&'")]
    BraceGroup,
    #[error("redirection is missing a target path")]
    MissingRedirectTarget,
    #[error("here-document: missing delimiter after '<<' (write <<'EOF', then the lines, then EOF alone on its line)")]
    HereDocNoDelimiter,
    #[error("here-document: no line '{0}' closes the body")]
    HereDocUnterminated(String),
    #[error("here-document: with an unquoted delimiter, bash would expand '$', '`' and '\\' in the body; quote the delimiter (<<'{0}') for a literal body")]
    HereDocExpansion(String),
    #[error("'<<-' (here-document with tab stripping) is not supported: write <<'EOF'")]
    HereDocDash,
    #[error("'<<<' (here-string) is not supported: write echo '...' | <cmd>")]
    HereString,
    #[error("invalid glob pattern: {0}")]
    InvalidGlob(String),
    #[error("glob i/o error: {0}")]
    GlobIo(String),
    #[error("glob match denied: {0}")]
    GlobDenied(String),
    #[error("glob matched more than {0} files")]
    TooManyGlobMatches(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// Commandes enchaînées, chacune avec l'opérateur qui la précède (le
    /// premier lien est [`Link::Then`]).
    Seq(Vec<(Link, Node)>),
    Pipe(Vec<SimpleCommand>),
    Simple(SimpleCommand),
}

/// Opérateur entre deux commandes d'une ligne (D5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// `;` ou fin de ligne : la commande part toujours.
    Then,
    /// `&&` : seulement si la précédente a réussi.
    And,
    /// `||` : seulement si la précédente a échoué.
    Or,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimpleCommand {
    pub argv: Vec<Arg>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arg {
    pub text: String,
    pub glob: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Redirect {
    In {
        path: String,
    },
    /// Here-document (`<<'EOF'`, D5.27) : le corps, littéral, est l'entrée.
    Here {
        body: String,
    },
    Out {
        path: String,
        append: bool,
    },
    Err {
        path: String,
    },
    ErrToOut,
    All {
        path: String,
        append: bool,
    },
}

/// Seul chemin absolu accepté dans une redirection (D5.3) : rien n'y est
/// écrit, rien n'en est lu.
pub const DEV_NULL: &str = "/dev/null";

pub fn is_trusted(cmd: &SimpleCommand) -> bool {
    cmd.argv.first().is_some_and(|a| a.text == "trusted")
}

fn cmd_name(cmd: &SimpleCommand) -> Option<&str> {
    cmd.argv.first().map(|a| a.text.as_str())
}

/// Shape of a `sed` argv relevant to the stream-position rule:
/// `(in_place, has_path_operands)`. Mirrors the leading-flag skipping of
/// `commands::sed::run`: only leading `-i` and `-n` flags are consumed, the
/// next word is the script, the rest are path operands.
fn sed_args_shape(argv: &[Arg]) -> (bool, bool) {
    let mut in_place = false;
    let mut i = 1usize;
    while i < argv.len() {
        match argv[i].text.as_str() {
            "-i" => in_place = true,
            "-n" => {}
            _ => break,
        }
        i += 1;
    }
    (in_place, argv.len() > i + 1)
}

/// True when a parsed node violates the stream-position rules: `sed -i`
/// after the head of a pipe,
/// a path-less `sed` outside a stream position, or a `tee` outside a stream
/// position. The parser rejects all of these; this predicate lets
/// proptest/fuzz assert the invariant on any input that parsed successfully.
pub fn pipe_has_stream_forbidden(node: &Node) -> bool {
    match node {
        Node::Seq(nodes) => nodes.iter().any(|(_, n)| pipe_has_stream_forbidden(n)),
        Node::Pipe(cmds) => cmds.iter().enumerate().any(|(idx, cmd)| {
            let stream = idx > 0;
            match cmd_name(cmd) {
                Some("tee") if !stream => true,
                Some("sed") => {
                    let (in_place, has_paths) = sed_args_shape(&cmd.argv);
                    (stream && in_place) || (!stream && !has_paths)
                }
                _ => false,
            }
        }),
        Node::Simple(cmd) => {
            cmd_name(cmd) == Some("tee")
                || (cmd_name(cmd) == Some("sed") && !sed_args_shape(&cmd.argv).1)
        }
    }
}

pub fn all_commands(node: &Node) -> Vec<&SimpleCommand> {
    let mut out = Vec::new();
    collect_commands(node, &mut out);
    out
}

fn collect_commands<'a>(node: &'a Node, out: &mut Vec<&'a SimpleCommand>) {
    match node {
        Node::Seq(nodes) => {
            for (_, n) in nodes {
                collect_commands(n, out);
            }
        }
        Node::Pipe(cmds) => out.extend(cmds.iter()),
        Node::Simple(cmd) => out.push(cmd),
    }
}

pub fn pipe_has_trusted(node: &Node) -> bool {
    match node {
        Node::Seq(nodes) => nodes.iter().any(|(_, n)| pipe_has_trusted(n)),
        Node::Pipe(cmds) => cmds.iter().any(is_trusted),
        Node::Simple(_) => false,
    }
}

/// True when a `trusted` command sits in a pipe but not at its head. Only the
/// head position is allowed: it is the only one that keeps trusted's stdin
/// closed to piped data (the shell child always runs with stdin null).
pub fn pipe_has_misplaced_trusted(node: &Node) -> bool {
    match node {
        Node::Seq(nodes) => nodes.iter().any(|(_, n)| pipe_has_misplaced_trusted(n)),
        Node::Pipe(cmds) => cmds.iter().skip(1).any(is_trusted),
        Node::Simple(_) => false,
    }
}

/// Analyse une ligne de commande (décision D5.1 : lexeur unique, quotes et
/// échappements du shell POSIX, aucune variable).
pub fn parse_input(input: &str) -> Result<Node, ParseError> {
    let tokens = lex(input)?;
    let mut parser = TokenParser { tokens, pos: 0 };
    let node = parser.parse_seq()?;
    if parser.pos != parser.tokens.len() {
        return Err(ParseError::UnexpectedOperator(format!(
            "{:?}",
            parser.tokens[parser.pos]
        )));
    }
    Ok(node)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    And,
    Or,
    Semi,
    /// Fin de ligne hors quotes : sépare deux commandes comme `;` (D5.22).
    Newline,
    Pipe,
    In,
    Out,
    Append,
    ErrOut,
    ErrToOut,
    AllOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Word(Word),
    Op(Op),
    /// Corps d'un here-document, rempli à la fin de la ligne qui l'ouvre.
    HereDoc(String),
}

/// Here-document ouvert, dont le corps commence à la prochaine fin de ligne.
struct PendingHereDoc {
    token: usize,
    delimiter: String,
    quoted: bool,
}

/// Lit le délimiteur après `<<` : un mot sans espace ni opérateur. Des
/// quotes ou un `\\` n'importe où le rendent « entre quotes » (corps
/// littéral, comme bash) ; ils sont retirés du délimiteur.
fn heredoc_delimiter(chars: &[char], mut i: usize) -> Result<(String, bool, usize), ParseError> {
    while matches!(chars.get(i), Some(' ' | '\t')) {
        i += 1;
    }
    let mut delimiter = String::new();
    let mut quoted = false;
    while let Some(&c) = chars.get(i) {
        match c {
            '\'' | '"' => {
                quoted = true;
                let len = chars[i + 1..]
                    .iter()
                    .position(|&q| q == c)
                    .ok_or(ParseError::UnterminatedQuote)?;
                delimiter.extend(&chars[i + 1..i + 1 + len]);
                i += len + 2;
            }
            '\\' => {
                quoted = true;
                if let Some(&next) = chars.get(i + 1) {
                    delimiter.push(next);
                }
                i += 2;
            }
            _ if c.is_whitespace() || ";|&<>()".contains(c) => break,
            _ => {
                delimiter.push(c);
                i += 1;
            }
        }
    }
    if delimiter.is_empty() || delimiter.contains('\n') {
        return Err(ParseError::HereDocNoDelimiter);
    }
    Ok((delimiter, quoted, i))
}

/// Lit les corps des here-documents ouverts, dans l'ordre, à partir de `i`
/// (juste après la fin de ligne) ; rend la position après le dernier
/// délimiteur.
fn heredoc_bodies(
    chars: &[char],
    mut i: usize,
    pending: &mut Vec<PendingHereDoc>,
    tokens: &mut [Tok],
) -> Result<usize, ParseError> {
    for doc in pending.drain(..) {
        let mut body = String::new();
        loop {
            if i >= chars.len() {
                return Err(ParseError::HereDocUnterminated(doc.delimiter));
            }
            let end = chars[i..]
                .iter()
                .position(|&c| c == '\n')
                .map_or(chars.len(), |n| i + n);
            let line: String = chars[i..end].iter().collect();
            i = (end + 1).min(chars.len());
            if line == doc.delimiter {
                break;
            }
            body.push_str(&line);
            body.push('\n');
        }
        if !doc.quoted && body.contains(['$', '`', '\\']) {
            return Err(ParseError::HereDocExpansion(doc.delimiter));
        }
        tokens[doc.token] = Tok::HereDoc(body);
    }
    Ok(i)
}

/// Un mot sorti du lexeur : chaque caractère avec son statut. Un caractère
/// entre quotes ou échappé (`quoted`) est littéral : il ne forme jamais un
/// glob ni une affectation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Word {
    chars: Vec<(char, bool)>,
}

impl Word {
    fn text(&self) -> String {
        self.chars.iter().map(|&(c, _)| c).collect()
    }

    /// Le mot contient un métacaractère de glob hors quotes.
    fn has_active_glob(&self) -> bool {
        self.chars
            .iter()
            .any(|&(c, quoted)| !quoted && matches!(c, '*' | '?' | '['))
    }

    /// `NOM=valeur` avec le nom et le `=` hors quotes (forme d'affectation
    /// POSIX).
    fn is_assignment(&self) -> bool {
        let Some(eq) = self
            .chars
            .iter()
            .position(|&(c, quoted)| c == '=' && !quoted)
        else {
            return false;
        };
        let name = &self.chars[..eq];
        name.iter().all(|&(_, quoted)| !quoted)
            && is_valid_var_name(&name.iter().map(|&(c, _)| c).collect::<String>())
    }

    /// Motif `wax` d'un mot qui contient un glob actif : les caractères
    /// littéraux que `wax` lirait comme métacaractères sont échappés.
    fn glob_pattern(&self) -> Result<String, ParseError> {
        let mut out = String::new();
        for &(c, quoted) in &self.chars {
            if c == '\\' {
                return Err(ParseError::InvalidGlob(
                    "a backslash cannot appear in a glob pattern".to_string(),
                ));
            }
            let meta = matches!(
                c,
                '$' | '(' | ')' | '*' | ',' | ':' | '<' | '>' | '?' | '[' | ']' | '{' | '}'
            );
            // `,`, `{` et `}` n'ont de sens que dans `{a,b}`, que la console
            // ne développe pas (D6.26) : toujours littéraux.
            if (quoted && meta) || matches!(c, ',' | '{' | '}') {
                out.push('\\');
            }
            out.push(c);
        }
        Ok(out)
    }

    fn into_arg(self) -> Result<Arg, ParseError> {
        if self.has_active_glob() {
            Ok(Arg {
                text: self.glob_pattern()?,
                glob: true,
            })
        } else {
            Ok(Arg {
                text: self.text(),
                glob: false,
            })
        }
    }
}

/// Vrai si un `$` suivi de `next` ouvrirait une expansion sous bash (nom,
/// paramètre spécial, `${`, `$(`, et hors quotes `$'…'` ou `$"…"`) : refusé.
/// Sinon (`^$`, `"a$"`, `$ `), le `$` est littéral, comme sous bash.
fn starts_expansion(next: Option<char>, in_double_quotes: bool) -> bool {
    match next {
        None => false,
        Some(c) if c.is_ascii_alphanumeric() => true,
        Some('_' | '{' | '(' | '@' | '*' | '#' | '?' | '$' | '!' | '-') => true,
        Some('\'' | '"') => !in_double_quotes,
        Some(_) => false,
    }
}

/// Vrai si `c` termine un mot hors quotes.
fn ends_word(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '\r' | ';' | '|' | '&' | '<' | '>' | '(' | ')'
    )
}

/// Vrai si le `{` en `start` ouvre une expansion d'accolades de bash : un
/// `}` correspondant dans le même mot, avec une `,` ou un `..` au premier
/// niveau. Les caractères entre quotes ne comptent pas.
fn is_brace_expansion(chars: &[char], start: usize) -> bool {
    let (mut depth, mut found, mut quote) = (0usize, false, None::<char>);
    let mut j = start;
    while let Some(&c) = chars.get(j) {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '\'' | '"' => quote = Some(c),
                '\\' => j += 1,
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return found;
                    }
                }
                ',' if depth == 1 => found = true,
                '.' if depth == 1 && chars.get(j + 1) == Some(&'.') => found = true,
                _ if ends_word(c) => return false,
                _ => {}
            },
        }
        j += 1;
    }
    false
}

/// Découpe la ligne en mots et opérateurs, comme le shell POSIX :
///
/// - entre quotes simples, tout est littéral ;
/// - entre quotes doubles, `\` n'échappe que `"`, `\`, `$`, `` ` `` et la
///   fin de ligne ; `` ` `` et un `$` qui ouvrirait une expansion sont
///   refusés ;
/// - hors quotes, `\` rend littéral le caractère suivant ;
/// - `` ` `` et un `$` qui ouvrirait une expansion sont refusés : aucune
///   variable, aucune substitution ; un autre `$` (`^$`) est littéral.
fn lex(input: &str) -> Result<Vec<Tok>, ParseError> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut word = Word::default();
    // Une paire de quotes vide (`''`) forme quand même un mot.
    let mut started = false;
    let mut i = 0usize;
    let mut pending: Vec<PendingHereDoc> = Vec::new();
    macro_rules! flush {
        () => {
            if started {
                tokens.push(Tok::Word(std::mem::take(&mut word)));
                started = false;
            }
        };
    }
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => match chars.get(i + 1) {
                None => return Err(ParseError::TrailingBackslash),
                // Continuation de ligne : retirée.
                Some('\n') => i += 2,
                Some(&next) => {
                    started = true;
                    word.chars.push((next, true));
                    i += 2;
                }
            },
            '\'' => {
                started = true;
                let len = chars[i + 1..]
                    .iter()
                    .position(|&c| c == '\'')
                    .ok_or(ParseError::UnterminatedQuote)?;
                word.chars
                    .extend(chars[i + 1..i + 1 + len].iter().map(|&c| (c, true)));
                i += len + 2;
            }
            '"' => {
                started = true;
                i += 1;
                loop {
                    match chars.get(i) {
                        None => return Err(ParseError::UnterminatedQuote),
                        Some('"') => {
                            i += 1;
                            break;
                        }
                        Some('\\') => match chars.get(i + 1) {
                            Some('\n') => i += 2,
                            Some(&next @ ('"' | '\\' | '$' | '`')) => {
                                word.chars.push((next, true));
                                i += 2;
                            }
                            _ => {
                                word.chars.push(('\\', true));
                                i += 1;
                            }
                        },
                        Some('$') if starts_expansion(chars.get(i + 1).copied(), true) => {
                            return Err(ParseError::Dollar)
                        }
                        Some('`') => return Err(ParseError::Backticks),
                        Some(&c) => {
                            word.chars.push((c, true));
                            i += 1;
                        }
                    }
                }
            }
            '`' => return Err(ParseError::Backticks),
            '$' if starts_expansion(chars.get(i + 1).copied(), false) => {
                return Err(ParseError::Dollar)
            }
            // `$` qui n'ouvre aucune expansion (`^$`, `a$ b`) : littéral,
            // comme bash.
            '$' => {
                started = true;
                word.chars.push(('$', true));
                i += 1;
            }
            // Commentaire (D5.21) : `#` en début de mot, jusqu'à la fin de
            // la ligne.
            '#' if !started => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '\n' => {
                flush!();
                tokens.push(Tok::Op(Op::Newline));
                i = heredoc_bodies(&chars, i + 1, &mut pending, &mut tokens)?;
            }
            _ if c.is_whitespace() => {
                flush!();
                i += 1;
            }
            '&' => {
                flush!();
                match chars.get(i + 1) {
                    Some('&') => {
                        tokens.push(Tok::Op(Op::And));
                        i += 2;
                    }
                    Some('>') => {
                        if chars.get(i + 2) == Some(&'>') {
                            return Err(ParseError::AppendStderrUnsupported);
                        }
                        tokens.push(Tok::Op(Op::AllOut));
                        i += 2;
                    }
                    _ => return Err(ParseError::BackgroundAmpersand),
                }
            }
            '|' => {
                flush!();
                if chars.get(i + 1) == Some(&'|') {
                    tokens.push(Tok::Op(Op::Or));
                    i += 2;
                } else {
                    tokens.push(Tok::Op(Op::Pipe));
                    i += 1;
                }
            }
            ';' => {
                flush!();
                tokens.push(Tok::Op(Op::Semi));
                i += 1;
            }
            '>' => {
                // `2>` : le descripteur est un mot `2` hors quotes, collé.
                if started && word.chars == [('2', false)] {
                    word = Word::default();
                    started = false;
                    if chars.get(i + 1) == Some(&'>') {
                        return Err(ParseError::AppendStderrUnsupported);
                    }
                    if chars.get(i + 1) == Some(&'&') && chars.get(i + 2) == Some(&'1') {
                        tokens.push(Tok::Op(Op::ErrToOut));
                        i += 3;
                    } else {
                        tokens.push(Tok::Op(Op::ErrOut));
                        i += 1;
                    }
                } else {
                    flush!();
                    if chars.get(i + 1) == Some(&'>') {
                        tokens.push(Tok::Op(Op::Append));
                        i += 2;
                    } else {
                        tokens.push(Tok::Op(Op::Out));
                        i += 1;
                    }
                }
            }
            '<' => {
                flush!();
                if chars.get(i + 1) == Some(&'<') {
                    match chars.get(i + 2) {
                        Some('<') => return Err(ParseError::HereString),
                        Some('-') => return Err(ParseError::HereDocDash),
                        _ => {}
                    }
                    let (delimiter, quoted, next) = heredoc_delimiter(&chars, i + 2)?;
                    pending.push(PendingHereDoc {
                        token: tokens.len(),
                        delimiter,
                        quoted,
                    });
                    tokens.push(Tok::HereDoc(String::new()));
                    i = next;
                } else {
                    tokens.push(Tok::Op(Op::In));
                    i += 1;
                }
            }
            // D6.26 : `{` et `}` sont littéraux comme dans bash, sauf un
            // groupe de commandes (`{` ou `}` seuls) et une expansion
            // d'accolades (`{a,b}`, `{1..3}`), refusés.
            '{' | '}' => {
                let alone = !started && chars.get(i + 1).is_none_or(|&n| ends_word(n));
                if alone {
                    return Err(ParseError::BraceGroup);
                }
                if c == '{' && is_brace_expansion(&chars, i) {
                    return Err(ParseError::BraceExpansion);
                }
                started = true;
                word.chars.push((c, false));
                i += 1;
            }
            '(' | ')' => return Err(ParseError::SubshellParens),
            _ => {
                started = true;
                word.chars.push((c, false));
                i += 1;
            }
        }
    }
    if started {
        tokens.push(Tok::Word(word));
    }
    if let Some(doc) = pending.first() {
        return Err(ParseError::HereDocUnterminated(doc.delimiter.clone()));
    }
    Ok(tokens)
}

struct TokenParser {
    tokens: Vec<Tok>,
    pos: usize,
}

impl TokenParser {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.pos)
    }

    fn peek_op(&self) -> Option<Op> {
        match self.peek() {
            Some(Tok::Op(op)) => Some(*op),
            _ => None,
        }
    }

    /// Saute les fins de ligne : permises en tête de ligne, entre deux
    /// commandes et après `&&`, `||`, `|`, comme dans le shell.
    fn skip_newlines(&mut self) {
        while self.peek_op() == Some(Op::Newline) {
            self.pos += 1;
        }
    }

    fn parse_seq(&mut self) -> Result<Node, ParseError> {
        let mut nodes = Vec::new();
        let mut link = Link::Then;
        self.skip_newlines();
        loop {
            nodes.push((link, self.parse_pipe()?));
            link = match self.peek_op() {
                Some(Op::And) => Link::And,
                Some(Op::Or) => Link::Or,
                Some(Op::Semi | Op::Newline) => Link::Then,
                _ => break,
            };
            self.pos += 1;
            self.skip_newlines();
            // `ls;` ou `ls` suivi d'une fin de ligne : la ligne est finie.
            if link == Link::Then && self.peek().is_none() {
                break;
            }
        }
        if nodes.len() == 1 {
            Ok(nodes.pop().expect("one node was just pushed").1)
        } else {
            Ok(Node::Seq(nodes))
        }
    }

    fn parse_pipe(&mut self) -> Result<Node, ParseError> {
        let mut cmds = vec![self.parse_simple()?];
        while self.peek_op() == Some(Op::Pipe) {
            self.pos += 1;
            self.skip_newlines();
            cmds.push(self.parse_simple()?);
        }
        for (idx, cmd) in cmds.iter().enumerate() {
            if cmds.len() > 1 && idx != 0 && is_trusted(cmd) {
                return Err(ParseError::TrustedInPipe);
            }
            // Avant un `|`, seules deux redirections laissent stdout au
            // pipe : `2>/dev/null` (D5.3) et, pour `trusted`, `2>&1` (D3.3).
            let keeps_stdout = |r: &Redirect| match r {
                Redirect::Err { path } => path == DEV_NULL,
                // L'entrée de la tête du pipe (D5.27) : stdout reste au pipe.
                Redirect::Here { .. } => idx == 0,
                Redirect::ErrToOut => is_trusted(cmd),
                _ => false,
            };
            if idx + 1 < cmds.len() && !cmd.redirects.iter().all(keeps_stdout) {
                return Err(ParseError::RedirectInPipe);
            }
            let stream_pos = cmds.len() > 1 && idx > 0;
            match cmd_name(cmd) {
                Some("tee") if !stream_pos => return Err(ParseError::TeeNeedsPipe),
                Some("sed") => {
                    let (in_place, has_paths) = sed_args_shape(&cmd.argv);
                    if stream_pos {
                        if in_place {
                            return Err(ParseError::SedInPlaceInPipe);
                        }
                    } else if !has_paths {
                        return Err(ParseError::SedStreamNeedsPipe);
                    }
                }
                _ => {}
            }
        }
        if cmds.len() == 1 {
            Ok(Node::Simple(
                cmds.pop().expect("one command was just pushed"),
            ))
        } else {
            Ok(Node::Pipe(cmds))
        }
    }

    fn parse_simple(&mut self) -> Result<SimpleCommand, ParseError> {
        let mut argv = Vec::new();
        let mut redirects = Vec::new();
        loop {
            match self.peek_op() {
                Some(op) if is_redirect(op) => {
                    self.pos += 1;
                    match op {
                        Op::ErrToOut => redirects.push(Redirect::ErrToOut),
                        Op::In | Op::Out | Op::Append | Op::ErrOut | Op::AllOut => {
                            let Some(Tok::Word(word)) = self.peek() else {
                                return Err(ParseError::MissingRedirectTarget);
                            };
                            if word.has_active_glob() {
                                return Err(ParseError::InvalidGlob(
                                    "glob in redirection target".to_string(),
                                ));
                            }
                            let path = word.text();
                            self.pos += 1;
                            redirects.push(match op {
                                Op::In => Redirect::In { path },
                                Op::Out => Redirect::Out {
                                    path,
                                    append: false,
                                },
                                Op::Append => Redirect::Out { path, append: true },
                                Op::ErrOut => Redirect::Err { path },
                                Op::AllOut => Redirect::All {
                                    path,
                                    append: false,
                                },
                                _ => unreachable!("matched redirect ops above"),
                            });
                        }
                        _ => unreachable!("is_redirect filter"),
                    }
                }
                _ => match self.peek() {
                    Some(Tok::HereDoc(body)) => {
                        redirects.push(Redirect::Here { body: body.clone() });
                        self.pos += 1;
                    }
                    Some(Tok::Word(word)) => {
                        // Comme le shell : une affectation n'existe qu'avant
                        // le nom de la commande.
                        if argv.is_empty() && word.is_assignment() {
                            return Err(ParseError::Assignment);
                        }
                        argv.push(word.clone().into_arg()?);
                        self.pos += 1;
                    }
                    _ => break,
                },
            }
        }
        if argv.is_empty() {
            return Err(ParseError::MissingCommand);
        }
        Ok(SimpleCommand { argv, redirects })
    }
}

fn is_redirect(op: Op) -> bool {
    matches!(
        op,
        Op::In | Op::Out | Op::Append | Op::ErrOut | Op::ErrToOut | Op::AllOut
    )
}

fn is_valid_var_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn expand_globs(
    root: &Path,
    pattern: &str,
    max_matches: usize,
) -> Result<Vec<String>, ParseError> {
    // `./*.txt` : `wax` ne comprend pas le préfixe `./` ; il est retiré pour
    // l'expansion et remis sur chaque résultat, comme bash (`./a.txt`).
    // `/src/*.rs` : `/` est la racine (D5.26), même traitement.
    let mut bare = pattern.trim_start_matches('/');
    while let Some(rest) = bare.strip_prefix("./") {
        bare = rest.trim_start_matches('/');
    }
    if bare.len() == pattern.len() {
        return expand_bare(root, pattern, max_matches);
    }
    let prefix = &pattern[..pattern.len() - bare.len()];
    Ok(expand_bare(root, bare, max_matches)?
        .into_iter()
        .map(|rel| format!("{prefix}{rel}"))
        .collect())
}

fn expand_bare(root: &Path, pattern: &str, max_matches: usize) -> Result<Vec<String>, ParseError> {
    use wax::walk::Entry as _;
    // Refus avant toute expansion, avec une réponse qui ne dépend pas du
    // contenu du disque : motif absolu, remontée `..`, chemin Windows, `:`,
    // ou partie fixe du motif qui sort de la racine (lien vers l'extérieur).
    let outside = || ParseError::GlobDenied(format!("glob leaves root: {pattern}"));
    if pattern.contains(':') || crate::platform::looks_like_windows_path(pattern) {
        return Err(outside());
    }
    if Path::new(pattern).components().any(|c| {
        matches!(
            c,
            std::path::Component::RootDir
                | std::path::Component::Prefix(_)
                | std::path::Component::ParentDir
        )
    }) {
        return Err(outside());
    }
    let glob = wax::Glob::new(pattern).map_err(|e| ParseError::InvalidGlob(e.to_string()))?;
    let resolver =
        crate::resolve::Resolver::new(root).map_err(|e| ParseError::GlobDenied(e.to_string()))?;
    let (prefix, _) = glob.clone().partition();
    if !prefix.as_os_str().is_empty() {
        let prefix = crate::platform::path_to_slash(&prefix);
        resolver.resolve_read(&prefix).map_err(|_| outside())?;
    }
    let pattern_parts: Vec<&str> = pattern
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    let mut matches = Vec::new();
    for entry in glob.walk(resolver.root()) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                // Message sans chemin de l'hôte (D5.12) : chemin relatif et
                // type d'erreur seulement.
                let rel = err
                    .path()
                    .and_then(|path| path.strip_prefix(resolver.root()).ok())
                    .map(crate::platform::path_to_slash)
                    .unwrap_or_else(|| pattern.to_string());
                let kind = std::io::Error::from(err).kind();
                // Comme bash : un dossier absent ou illisible ne donne
                // simplement aucune correspondance.
                if matches!(
                    kind,
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
                ) {
                    continue;
                }
                return Err(ParseError::GlobIo(format!("{rel}: {kind}")));
            }
        };
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(resolver.root()) else {
            continue;
        };
        // Un nom non UTF-8 ne peut pas être désigné par l'agent : ignoré.
        if rel.to_str().is_none() {
            continue;
        }
        // Slash-normalized relative path: stable across OS and re-feedable to
        // `resolve()` (accepts `/` everywhere, unlike a native `\` on macOS/Linux).
        let rel_str = crate::platform::path_to_slash(rel);
        // Le root lui-même (`**` peut le donner) n'est jamais un résultat,
        // comme sous bash.
        if rel_str.is_empty() {
            continue;
        }
        if !hidden_allowed(&pattern_parts, &rel_str.split('/').collect::<Vec<_>>()) {
            continue;
        }
        resolver
            .resolve_read(&rel_str)
            .map_err(|e| ParseError::GlobDenied(e.to_string()))?;
        matches.push(rel_str);
        if matches.len() > max_matches {
            return Err(ParseError::TooManyGlobMatches(max_matches));
        }
    }
    matches.sort();
    Ok(matches)
}

/// Comme bash (D5.24) : un élément caché du chemin (`.git`) n'est trouvé
/// que par un élément du motif qui commence lui-même par `.` ; `**` ne
/// traverse pas les dossiers cachés. Le motif a déjà été vérifié par `wax` :
/// il ne reste qu'à aligner ses éléments sur ceux du chemin.
fn hidden_allowed(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|k| {
            path[..k].iter().all(|part| !part.starts_with('.')) && hidden_allowed(rest, &path[k..])
        }),
        Some((part, rest)) => match path.split_first() {
            None => false,
            Some((name, tail)) => {
                (!name.starts_with('.') || part.starts_with('.')) && hidden_allowed(rest, tail)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> Result<Node, ParseError> {
        parse_input(input)
    }

    /// Les mots d'une commande simple.
    fn words(input: &str) -> Vec<String> {
        match parse(input) {
            Ok(Node::Simple(cmd)) => cmd.argv.into_iter().map(|arg| arg.text).collect(),
            other => panic!("{input}: {other:?}"),
        }
    }

    fn arg(text: &str) -> Arg {
        Arg {
            text: text.to_string(),
            glob: text.contains(['*', '?', '[']),
        }
    }

    fn simple(argv: &[&str], redirects: Vec<Redirect>) -> Node {
        Node::Simple(SimpleCommand {
            argv: argv.iter().map(|a| arg(a)).collect(),
            redirects,
        })
    }

    #[test]
    fn parses_simple_command() {
        assert_eq!(parse("ls src").unwrap(), simple(&["ls", "src"], vec![]));
    }

    #[test]
    fn parses_and_chain() {
        let node = parse("ls && cat a.txt").unwrap();
        let Node::Seq(nodes) = node else {
            panic!("expected Seq");
        };
        assert_eq!(nodes.len(), 2);
    }

    #[test]
    fn semicolon_behaves_like_and_chain() {
        let node = parse("ls; cat a.txt").unwrap();
        assert!(matches!(node, Node::Seq(_)));
    }

    #[test]
    fn parses_pipe() {
        let node = parse("cat a.txt | grep foo").unwrap();
        let Node::Pipe(cmds) = node else {
            panic!("expected Pipe");
        };
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].argv[0].text, "cat");
    }

    #[test]
    fn parses_pipe_without_spaces() {
        let node = parse("cat a.txt|grep foo").unwrap();
        assert!(matches!(node, Node::Pipe(_)));
    }

    #[test]
    fn parses_stdin_redirection() {
        let node = parse("cat < in.txt").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert_eq!(cmd.argv[0].text, "cat");
        assert_eq!(
            cmd.redirects,
            vec![Redirect::In {
                path: "in.txt".to_string()
            }]
        );
    }

    #[test]
    fn stdin_redirect_rejects_glob_target() {
        assert!(matches!(
            parse("cat < *.txt"),
            Err(ParseError::InvalidGlob(_))
        ));
    }

    #[test]
    fn parses_redirections() {
        let node = parse("echo hi > out.txt").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert_eq!(
            cmd.redirects,
            vec![Redirect::Out {
                path: "out.txt".to_string(),
                append: false
            }]
        );
        let node = parse("echo hi >> out.txt").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert_eq!(
            cmd.redirects,
            vec![Redirect::Out {
                path: "out.txt".to_string(),
                append: true
            }]
        );
    }

    #[test]
    fn parses_stderr_redirections() {
        let node = parse("ls 2> err.txt").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert_eq!(
            cmd.redirects,
            vec![Redirect::Err {
                path: "err.txt".to_string()
            }]
        );
        let node = parse("ls 2>&1").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert_eq!(cmd.redirects, vec![Redirect::ErrToOut]);
        let node = parse("ls &> all.txt").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert_eq!(
            cmd.redirects,
            vec![Redirect::All {
                path: "all.txt".to_string(),
                append: false
            }]
        );
    }

    #[test]
    fn quoted_operators_are_literal() {
        let node = parse("echo \"a|b\" 'c&&d'").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert_eq!(cmd.argv[1].text, "a|b");
        assert_eq!(cmd.argv[2].text, "c&&d");
    }

    #[test]
    fn quoted_fd2_is_not_a_redirect() {
        let node = parse("echo \"2\"> out.txt").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert_eq!(cmd.argv[1].text, "2");
        assert_eq!(
            cmd.redirects,
            vec![Redirect::Out {
                path: "out.txt".to_string(),
                append: false
            }]
        );
    }

    #[test]
    fn rejects_backticks_outside_single_quotes() {
        assert!(matches!(parse("ls `rm -rf /`"), Err(ParseError::Backticks)));
        assert!(matches!(parse("echo \"a`b\""), Err(ParseError::Backticks)));
        assert_eq!(
            words("echo 'a`b' \"c\\`d\" e\\`f"),
            ["echo", "a`b", "c`d", "e`f"]
        );
    }

    #[test]
    fn rejects_subshell_parens() {
        assert!(matches!(parse("(ls)"), Err(ParseError::SubshellParens)));
        assert!(matches!(parse("ls $(rm -rf /)"), Err(ParseError::Dollar)));
    }

    #[test]
    fn rejects_every_expansion_outside_single_quotes() {
        for input in [
            "echo $?",
            "echo $0",
            "echo $$",
            "ls $ROOT",
            "ls ${ROOT}",
            "ls $(ROOT)",
            "echo $_x",
            "echo $'a'",
            "echo $\"a\"",
            "echo \"$x\"",
            "echo \"$(x)\"",
            "echo \"a$-\"",
        ] {
            assert_eq!(parse(input), Err(ParseError::Dollar), "{input}");
        }
    }

    /// Démo D5.10 : comme bash, un `$` qui n'ouvre aucune expansion est
    /// littéral (`grep -c "^$" f`).
    #[test]
    fn dollar_without_expansion_is_literal() {
        assert_eq!(words("grep -c \"^$\" f"), ["grep", "-c", "^$", "f"]);
        assert_eq!(words("grep ^$ f"), ["grep", "^$", "f"]);
        assert_eq!(words("echo a$ \"b$ c\" $"), ["echo", "a$", "b$ c", "$"]);
        let Node::Pipe(cmds) = parse("echo a$|cat").unwrap() else {
            panic!()
        };
        assert_eq!(cmds[0].argv[1].text, "a$");
        let Node::Simple(cmd) = parse("ls *$").unwrap() else {
            panic!()
        };
        assert!(cmd.argv[1].glob);
    }

    #[test]
    fn rejects_assignment_before_the_command_only() {
        for input in ["FOO=bar ls", "FOO=\"bar\" ls", "FOO= ls", "ls && A=1"] {
            assert_eq!(parse(input), Err(ParseError::Assignment), "{input}");
        }
        // Après le nom de la commande, ou avec un nom entre quotes : un mot.
        for input in ["echo FOO=bar", "grep key=value f", "'FOO'=bar", "F\\OO=bar"] {
            assert!(parse(input).is_ok(), "{input}");
        }
        assert_eq!(words("echo \"FOO=bar\" a=b"), ["echo", "FOO=bar", "a=b"]);
    }

    #[test]
    fn rejects_unsupported_operators() {
        assert!(matches!(
            parse("ls &"),
            Err(ParseError::BackgroundAmpersand)
        ));
        assert!(matches!(
            parse("ls 2>> e"),
            Err(ParseError::AppendStderrUnsupported)
        ));
        assert!(matches!(
            parse("ls &>> e"),
            Err(ParseError::AppendStderrUnsupported)
        ));
    }

    #[test]
    fn allows_trusted_only_as_pipe_head() {
        let node = parse("trusted build | cat log").unwrap();
        let Node::Pipe(cmds) = node else {
            panic!("expected Pipe");
        };
        assert_eq!(cmds.len(), 2);
        assert!(is_trusted(&cmds[0]));
        assert!(!is_trusted(&cmds[1]));
        let node = parse("ls && trusted build | grep err | cat").unwrap();
        let Node::Seq(nodes) = node else {
            panic!("expected Seq");
        };
        let (Link::And, Node::Pipe(cmds)) = &nodes[1] else {
            panic!("expected Pipe");
        };
        assert!(is_trusted(&cmds[0]));
        assert!(matches!(
            parse("cat log | trusted build"),
            Err(ParseError::TrustedInPipe)
        ));
        assert!(matches!(
            parse("cat a | trusted build | cat b"),
            Err(ParseError::TrustedInPipe)
        ));
        assert!(matches!(
            parse("trusted a | trusted b"),
            Err(ParseError::TrustedInPipe)
        ));
    }

    #[test]
    fn allows_trusted_in_seq() {
        let node = parse("ls && trusted build").unwrap();
        let Node::Seq(nodes) = node else {
            panic!("expected Seq");
        };
        assert!(is_trusted(match &nodes[1] {
            (Link::And, Node::Simple(cmd)) => cmd,
            _ => panic!("expected Simple"),
        }));
    }

    #[test]
    fn rejects_redirect_on_non_last_pipe_element() {
        assert!(matches!(
            parse("ls > out.txt | cat"),
            Err(ParseError::RedirectInPipe)
        ));
        let node = parse("ls | cat > out.txt").unwrap();
        assert!(matches!(node, Node::Pipe(_)));
        assert!(matches!(
            parse("ls 2>&1 | cat"),
            Err(ParseError::RedirectInPipe)
        ));
        let node = parse("trusted test 2>&1 | cat").unwrap();
        assert!(matches!(node, Node::Pipe(_)));
        // D5.3 : `2>/dev/null` laisse stdout au pipe ; rien d'autre.
        for good in [
            "grep -r x 2>/dev/null | head",
            "trusted test 2>/dev/null | cat",
            "trusted test 2>&1 2>/dev/null | cat",
        ] {
            assert!(parse(good).is_ok(), "{good}");
        }
        for bad in [
            "trusted test > out | cat",
            "trusted test 2>&1 < a | cat",
            "ls > /dev/null | cat",
            "ls &> /dev/null | cat",
            "ls < /dev/null | cat",
            "ls 2> err | cat",
        ] {
            assert!(
                matches!(parse(bad), Err(ParseError::RedirectInPipe)),
                "{bad}"
            );
        }
    }

    #[test]
    fn tee_is_only_allowed_in_stream_position() {
        for cmd in [
            "tee out.txt",
            "tee out.txt | grep x",
            "tee out.txt < in.txt",
            "ls && tee out.txt",
        ] {
            assert!(matches!(parse(cmd), Err(ParseError::TeeNeedsPipe)), "{cmd}");
        }
        assert!(parse("cat a | tee out.txt").is_ok());
        assert!(parse("cat a | tee out.txt | grep x").is_ok());
        assert!(parse("cat a | tee out.txt > out2.txt").is_ok());
        assert!(parse("cat a | tee out.txt < in.txt").is_ok());
    }

    fn cmd(argv: &[&str]) -> SimpleCommand {
        SimpleCommand {
            argv: argv.iter().map(|a| arg(a)).collect(),
            redirects: vec![],
        }
    }

    fn pipe_of(cmds: &[&[&str]]) -> Node {
        Node::Pipe(cmds.iter().map(|argv| cmd(argv)).collect())
    }

    /// Chaque branche de la garde, sur des arbres construits à la main (le
    /// parseur refuse déjà ces formes, état des lieux 02).
    #[test]
    fn pipe_has_stream_forbidden_covers_every_position_rule() {
        let forbidden = |node: Node| pipe_has_stream_forbidden(&node);
        assert!(forbidden(pipe_of(&[
            &["cat", "a"],
            &["sed", "-i", "s/a/b/", "f"]
        ])));
        assert!(!forbidden(pipe_of(&[&["cat", "a"], &["sed", "s/a/b/"]])));
        assert!(forbidden(pipe_of(&[&["sed", "s/a/b/"], &["cat"]])));
        assert!(!forbidden(pipe_of(&[&["sed", "s/a/b/", "f"], &["cat"]])));
        assert!(!forbidden(pipe_of(&[
            &["sed", "-i", "s/a/b/", "f"],
            &["cat"]
        ])));
        assert!(!forbidden(pipe_of(&[
            &["sed", "-n", "s/a/b/", "f"],
            &["cat"]
        ])));
        assert!(forbidden(pipe_of(&[
            &["sed", "-i", "-i", "s/a/b/"],
            &["cat"]
        ])));
        assert!(forbidden(Node::Simple(cmd(&["sed", "s/a/b/"]))));
        assert!(!forbidden(Node::Simple(cmd(&["sed", "s/a/b/", "f"]))));
        assert!(forbidden(Node::Seq(vec![
            (Link::Then, Node::Simple(cmd(&["ls"]))),
            (
                Link::Then,
                pipe_of(&[&["cat", "a"], &["sed", "-i", "s/a/b/", "f"]])
            ),
        ])));
        assert!(!forbidden(Node::Seq(vec![
            (Link::Then, Node::Simple(cmd(&["ls"]))),
            (Link::Then, pipe_of(&[&["cat", "a"], &["tee", "f"]])),
        ])));
    }

    #[test]
    fn pipe_has_misplaced_trusted_covers_every_shape() {
        let misplaced = |node: Node| pipe_has_misplaced_trusted(&node);
        assert!(!misplaced(Node::Simple(cmd(&["trusted", "test"]))));
        assert!(!misplaced(pipe_of(&[&["trusted", "test"], &["cat"]])));
        assert!(misplaced(pipe_of(&[&["cat", "a"], &["trusted", "test"]])));
        assert!(misplaced(Node::Seq(vec![
            (Link::Then, Node::Simple(cmd(&["ls"]))),
            (Link::Then, pipe_of(&[&["cat", "a"], &["trusted", "test"]])),
        ])));
        assert!(!misplaced(Node::Seq(vec![
            (Link::Then, Node::Simple(cmd(&["trusted", "test"]))),
            (Link::Then, pipe_of(&[&["trusted", "test"], &["cat"]])),
        ])));
    }

    #[test]
    fn pipe_has_stream_forbidden_flags_misplaced_tee() {
        let tee = || SimpleCommand {
            argv: vec![arg("tee"), arg("out.txt")],
            redirects: vec![],
        };
        let cat = || SimpleCommand {
            argv: vec![arg("cat"), arg("a")],
            redirects: vec![],
        };
        assert!(pipe_has_stream_forbidden(&Node::Simple(tee())));
        assert!(pipe_has_stream_forbidden(&Node::Pipe(vec![tee(), cat()])));
        assert!(!pipe_has_stream_forbidden(&Node::Pipe(vec![cat(), tee()])));
        assert!(!pipe_has_stream_forbidden(&Node::Simple(cat())));
    }

    #[test]
    fn rejects_empty_and_dangling_operators() {
        assert!(matches!(parse(""), Err(ParseError::MissingCommand)));
        assert!(matches!(parse("&& ls"), Err(ParseError::MissingCommand)));
        assert!(matches!(parse("ls &&"), Err(ParseError::MissingCommand)));
        assert!(matches!(parse("ls |"), Err(ParseError::MissingCommand)));
        assert!(matches!(
            parse("ls >"),
            Err(ParseError::MissingRedirectTarget)
        ));
    }

    #[test]
    fn marks_glob_arguments() {
        let node = parse("ls src/*.rs").unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        assert!(cmd.argv[1].glob);
        assert!(!cmd.argv[0].glob);
    }

    #[test]
    fn rejects_glob_in_redirect_target() {
        assert!(matches!(
            parse("ls > *.txt"),
            Err(ParseError::InvalidGlob(_))
        ));
    }

    #[test]
    fn expand_globs_lists_matches_within_root() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), b"a").unwrap();
        std::fs::write(dir.path().join("src/b.rs"), b"b").unwrap();
        std::fs::write(dir.path().join("src/c.txt"), b"c").unwrap();
        let matches = expand_globs(dir.path(), "src/*.rs", DEFAULT_MAX_GLOB_MATCHES).unwrap();
        assert_eq!(
            matches,
            vec!["src/a.rs".to_string(), "src/b.rs".to_string()]
        );
    }

    #[test]
    fn expand_globs_normalizes_matches_to_slash_with_backslash_root() {
        // On Windows the root is `C:\...`: internal matches are normalized to
        // `/` so they stay valid inputs for `resolve()` on every OS.
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("weird\\root");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), b"").unwrap();
        let matches = expand_globs(&root, "src/*.rs", DEFAULT_MAX_GLOB_MATCHES).unwrap();
        assert_eq!(matches, vec!["src/a.rs".to_string()]);
    }

    #[test]
    fn expand_globs_respects_match_bound() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..5 {
            std::fs::write(dir.path().join(format!("f{n}.txt")), b"x").unwrap();
        }
        assert!(matches!(
            expand_globs(dir.path(), "*.txt", 3),
            Err(ParseError::TooManyGlobMatches(3))
        ));
    }

    /// Comme bash : un dossier absent ou illisible ne correspond à rien ;
    /// jamais d'erreur qui montre le chemin de l'hôte (D5.12).
    #[test]
    fn expand_globs_skips_missing_and_unreadable_dirs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/a.rs"), b"a").unwrap();
        for pattern in ["nope/*.rs", "w[1].txt", "src/nope/**/*.rs"] {
            assert_eq!(
                expand_globs(dir.path(), pattern, DEFAULT_MAX_GLOB_MATCHES).unwrap(),
                Vec::<String>::new(),
                "{pattern}"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = dir.path().join("locked");
            std::fs::create_dir(&locked).unwrap();
            std::fs::write(locked.join("x.rs"), b"x").unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            // Sous root, le dossier reste lisible : rien à vérifier.
            let readable = std::fs::read_dir(&locked).is_ok();
            let found = expand_globs(dir.path(), "*/*.rs", DEFAULT_MAX_GLOB_MATCHES);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
            if !readable {
                assert_eq!(found.unwrap(), vec!["src/a.rs".to_string()]);
            }
        }
    }

    /// D5.24 : comme bash, `*` et `**` ne trouvent pas les noms cachés.
    #[test]
    fn expand_globs_skips_hidden_names_like_bash() {
        let dir = tempfile::tempdir().unwrap();
        for dir_name in [".git", "src", "src/.cache"] {
            std::fs::create_dir_all(dir.path().join(dir_name)).unwrap();
        }
        for file in [
            ".env",
            "a.txt",
            ".git/config",
            "src/.hidden",
            "src/b.rs",
            "src/.cache/c",
        ] {
            std::fs::write(dir.path().join(file), b"x").unwrap();
        }
        let glob =
            |pattern: &str| expand_globs(dir.path(), pattern, DEFAULT_MAX_GLOB_MATCHES).unwrap();
        assert_eq!(glob("*"), ["a.txt", "src"]);
        assert_eq!(glob("*/*"), ["src/b.rs"]);
        assert_eq!(glob("**/*"), ["a.txt", "src", "src/b.rs"]);
        assert_eq!(glob(".*"), [".env", ".git"]);
        assert_eq!(glob(".git/*"), [".git/config"]);
        assert_eq!(glob("src/.*"), ["src/.cache", "src/.hidden"]);
        assert_eq!(glob("src/.cache/*"), ["src/.cache/c"]);
        assert_eq!(glob("**/.hidden"), ["src/.hidden"]);
        assert_eq!(glob("./*.txt"), ["./a.txt"]);
        assert_eq!(glob(".//src/*.rs"), [".//src/b.rs"]);
        assert_eq!(glob("./.git/*"), ["./.git/config"]);
    }

    #[test]
    fn expand_globs_rejects_invalid_pattern() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            expand_globs(dir.path(), "[", DEFAULT_MAX_GLOB_MATCHES),
            Err(ParseError::InvalidGlob(_))
        ));
    }

    fn here_body(node: &Node) -> Option<String> {
        let cmd = match node {
            Node::Simple(cmd) => cmd,
            Node::Pipe(cmds) => &cmds[0],
            Node::Seq(nodes) => return here_body(&nodes[0].1),
        };
        cmd.redirects.iter().find_map(|r| match r {
            Redirect::Here { body } => Some(body.clone()),
            _ => None,
        })
    }

    /// D5.27 : here-document littéral, comme bash avec un délimiteur entre
    /// quotes.
    #[test]
    fn heredoc_body_is_literal() {
        let node =
            parse_input("cat <<'EOF' > a.md\n# Titre\nl'apostrophe, `code`, $x, \\n\nEOF").unwrap();
        assert_eq!(
            here_body(&node).unwrap(),
            "# Titre\nl'apostrophe, `code`, $x, \\n\n"
        );
        let Node::Simple(cmd) = &node else { panic!() };
        assert_eq!(cmd.argv[0].text, "cat");
        assert!(matches!(&cmd.redirects[1], Redirect::Out { path, .. } if path == "a.md"));
        // `"EOF"`, `\EOF` : aussi entre quotes ; espace après `<<` permis.
        for line in ["cat << \"END\"\n$x\nEND\n", "cat <<\\END\n$x\nEND"] {
            assert_eq!(
                here_body(&parse_input(line).unwrap()).unwrap(),
                "$x\n",
                "{line:?}"
            );
        }
        // Corps vide ; délimiteur sans quotes et sans caractère spécial.
        assert_eq!(
            here_body(&parse_input("cat <<'E'\nE").unwrap()).unwrap(),
            ""
        );
        assert_eq!(
            here_body(&parse_input("cat <<EOF\nsimple text\nEOF").unwrap()).unwrap(),
            "simple text\n"
        );
    }

    #[test]
    fn heredoc_then_more_commands_and_pipes() {
        let node = parse_input("cat <<'A' | grep x && echo ok\nx1\ny\nA\necho after").unwrap();
        let Node::Seq(nodes) = &node else {
            panic!("{node:?}")
        };
        assert_eq!(nodes.len(), 3);
        assert_eq!(here_body(&nodes[0].1).unwrap(), "x1\ny\n");
        let Node::Simple(last) = &nodes[2].1 else {
            panic!()
        };
        assert_eq!(last.argv[1].text, "after");
        // Une ligne qui contient le délimiteur avec autre chose ne ferme pas.
        let node = parse_input("cat <<'A'\n A\nA \nA").unwrap();
        assert_eq!(here_body(&node).unwrap(), " A\nA \n");
    }

    #[test]
    fn heredoc_errors_are_clear() {
        for (line, want) in [
            ("cat <<'EOF'", ParseError::HereDocUnterminated("EOF".into())),
            (
                "cat <<'EOF'\nabc\n",
                ParseError::HereDocUnterminated("EOF".into()),
            ),
            ("cat <<", ParseError::HereDocNoDelimiter),
            ("cat << > f\nx", ParseError::HereDocNoDelimiter),
            (
                "cat <<EOF\n$HOME\nEOF",
                ParseError::HereDocExpansion("EOF".into()),
            ),
            (
                "cat <<EOF\na`b`\nEOF",
                ParseError::HereDocExpansion("EOF".into()),
            ),
            ("cat <<-EOF\nx\nEOF", ParseError::HereDocDash),
            ("cat <<< x", ParseError::HereString),
        ] {
            assert_eq!(parse_input(line), Err(want), "{line:?}");
        }
        // Le message dit quoi écrire.
        let msg = ParseError::HereDocExpansion("EOF".into()).to_string();
        assert!(msg.contains("<<'EOF'"), "{msg}");
    }
}
