pub mod cat;
pub mod cut;
pub mod echo;
pub mod files;
pub mod find;
pub mod git;
pub mod grep;
pub mod head;
pub mod help;
pub mod http;
pub mod json;
pub mod ls;
pub mod pwd;
pub mod sed;
pub mod sort;
pub(crate) mod stream;
pub mod tail;
pub mod tee;
pub mod tr;
pub mod trusted;
pub mod uniq;
pub mod wc;

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use crate::parse::{expand_globs, Arg, Link, Node, Redirect, SimpleCommand};
use crate::resolve::Resolver;
use crate::sink::{CallerSink, DiskQuota, PipeSink, Sink, SinkError};
use crate::write::{WriteError, Writer};

pub const DEFAULT_MAX_READ_BYTES: usize = 1024 * 1024;
pub const DEFAULT_MAX_LS_ENTRIES: usize = 10_000;
pub const DEFAULT_COMMAND_TIMEOUT_SECS: u64 = 30;
/// Quota d'écriture d'une requête, tous fichiers confondus (D4.6).
pub const DEFAULT_MAX_REQUEST_WRITE_BYTES: u64 = 16 * 1024 * 1024;
/// Default bound on the number of lines a buffering stream filter (`sort`)
/// may hold in memory.
pub const DEFAULT_MAX_STREAM_LINES: usize = 100_000;
/// Default bound on the nesting depth of a parsed JSON document (`json`).
/// Matches serde_json's own parser recursion limit.
pub const DEFAULT_MAX_JSON_DEPTH: usize = 128;

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_output_bytes: usize,
    pub max_read_bytes: usize,
    pub max_glob_matches: usize,
    pub max_ls_entries: usize,
    pub max_grep_files: usize,
    pub max_grep_file_bytes: usize,
    pub max_grep_matches: usize,
    pub max_grep_globs: usize,
    pub max_grep_patterns: usize,
    pub max_stream_lines: usize,
    pub max_json_depth: usize,
    pub max_http_body_bytes: usize,
    pub max_http_response_bytes: usize,
    pub max_http_redirects: usize,
    /// Ports joignables par `http` (D5.6), déclarés dans `la-console.toml` ;
    /// vide : `http` indisponible.
    pub http_ports: Vec<u16>,
    pub http_timeout_secs: u64,
    pub command_timeout_secs: u64,
    pub max_request_write_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_output_bytes: crate::sink::DEFAULT_MAX_OUTPUT_BYTES,
            max_read_bytes: DEFAULT_MAX_READ_BYTES,
            max_glob_matches: crate::parse::DEFAULT_MAX_GLOB_MATCHES,
            max_ls_entries: DEFAULT_MAX_LS_ENTRIES,
            max_grep_files: DEFAULT_MAX_LS_ENTRIES,
            max_grep_file_bytes: grep::DEFAULT_MAX_GREP_FILE_BYTES,
            max_grep_matches: grep::DEFAULT_MAX_GREP_MATCHES,
            max_grep_globs: grep::DEFAULT_MAX_GREP_GLOBS,
            max_grep_patterns: grep::DEFAULT_MAX_GREP_PATTERNS,
            max_stream_lines: DEFAULT_MAX_STREAM_LINES,
            max_json_depth: DEFAULT_MAX_JSON_DEPTH,
            max_http_body_bytes: http::DEFAULT_MAX_HTTP_BODY_BYTES,
            max_http_response_bytes: http::DEFAULT_MAX_HTTP_RESPONSE_BYTES,
            max_http_redirects: http::MAX_REDIRECTS,
            http_ports: Vec::new(),
            http_timeout_secs: http::DEFAULT_HTTP_TIMEOUT_SECS,
            command_timeout_secs: DEFAULT_COMMAND_TIMEOUT_SECS,
            max_request_write_bytes: DEFAULT_MAX_REQUEST_WRITE_BYTES,
        }
    }
}

#[derive(Clone)]
pub struct Ctx {
    pub resolver: Resolver,
    pub sensibles: crate::config::Sensibles,
    /// Zones protégées en écriture (D4.4).
    pub protected: crate::protected::Protected,
    pub limits: Limits,
    /// Session `trusted` (conteneur) : `None`, `trusted` est indisponible
    /// et `help` n'a pas de section `trusted`.
    pub trusted: Option<Arc<crate::container::session::Session>>,
}

impl Ctx {
    /// Règles d'écriture de la requête, avec son quota.
    pub(crate) fn writer<'a>(&'a self, quota: &'a DiskQuota) -> Writer<'a> {
        Writer {
            resolver: &self.resolver,
            sensibles: &self.sensibles,
            protected: &self.protected,
            quota,
        }
    }
}

/// Structured classification of an execution error, serialized into the
/// JSON response `kind` field so the caller can tell a security refusal
/// apart from a limit being exceeded without parsing `stderr`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// Security refusal (path escape, sensitive file, unknown command, ...).
    Denied,
    /// A configured limit was exceeded (timeout, disk quota, read/write
    /// bounds, match counts, ...): not forbidden, just too much.
    Limit,
    /// Usage or I/O failure of an otherwise allowed command.
    Fail,
    /// Une commande `trusted` a tourné et s'est terminée avec un code non
    /// nul (D2.12) : le `code` de la réponse est son code de sortie.
    Exit,
}

impl ErrorKind {
    /// Préfixe du message d'erreur dans `stderr`.
    pub fn prefix(self) -> &'static str {
        match self {
            ErrorKind::Denied => "denied",
            ErrorKind::Limit => "limit",
            ErrorKind::Fail | ErrorKind::Exit => "fail",
        }
    }

    /// Exit-style code carried in the JSON response: 2 denied, 3 limit, 1 fail.
    pub fn code(self) -> u16 {
        match self {
            ErrorKind::Denied => 2,
            ErrorKind::Limit => 3,
            ErrorKind::Fail | ErrorKind::Exit => 1,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    #[error("{0}")]
    Denied(String),
    #[error("{0}")]
    Limit(String),
    #[error("{0}")]
    Fail(String),
}

impl ExecError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            ExecError::Denied(_) => ErrorKind::Denied,
            ExecError::Limit(_) => ErrorKind::Limit,
            ExecError::Fail(_) => ErrorKind::Fail,
        }
    }
}

#[derive(Debug)]
pub struct ExecOutcome {
    pub code: u16,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    /// Type de l'échec quand ce n'est pas un simple `fail` : `exit` pour une
    /// commande `trusted` qui a échoué (D2.12, D3.3) ; dans une ligne
    /// enchaînée, celui de la dernière commande (D5.2).
    pub kind: Option<ErrorKind>,
}

#[derive(Debug)]
pub struct RawOutput {
    pub code: u16,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

struct SimpleResult {
    outcome: ExecOutcome,
    pipe_data: Vec<u8>,
}

/// Exécute une requête. Toutes ses écritures partagent un quota (D4.6).
pub fn execute(node: &Node, ctx: &Ctx) -> Result<ExecOutcome, ExecError> {
    let quota = Arc::new(DiskQuota::new(ctx.limits.max_request_write_bytes));
    exec_node(node, &[], ctx, &quota).map(|r| r.outcome)
}

fn exec_node(
    node: &Node,
    input: &[u8],
    ctx: &Ctx,
    quota: &Arc<DiskQuota>,
) -> Result<SimpleResult, ExecError> {
    match node {
        Node::Seq(nodes) => Ok(SimpleResult {
            outcome: exec_seq(nodes, ctx, quota),
            pipe_data: Vec::new(),
        }),
        Node::Pipe(cmds) => {
            // Comme bash (D5.23) : chaque élément tourne, même après l'échec
            // du précédent (son entrée est alors ce qu'il a produit, ou
            // rien) ; les stderr sont cumulés ; le code est celui du dernier.
            // Un refus arrête la ligne.
            let mut data = input.to_vec();
            let mut stderr = CallerSink::new(ctx.limits.max_output_bytes);
            let mut truncated = false;
            // `trusted` en tête (D3.3) : si elle échoue, la réponse prend son
            // code.
            let mut head: Option<ExecOutcome> = None;
            for (idx, cmd) in cmds.iter().enumerate() {
                let is_last = idx + 1 == cmds.len();
                if is_last {
                    let mut result = exec_simple(cmd, &data, ctx, quota, true)?;
                    let outcome = &mut result.outcome;
                    // Écrire dans un `CallerSink` n'échoue jamais : il tronque.
                    let _ = stderr.write(outcome.stderr.as_bytes());
                    let (text, cut) = stderr.finish();
                    outcome.stderr = text;
                    outcome.truncated |= truncated || cut;
                    if let Some(head) = head.filter(|h| h.kind == Some(ErrorKind::Exit)) {
                        outcome.code = head.code;
                        outcome.kind = head.kind;
                    }
                    return Ok(result);
                }
                match exec_simple(cmd, &data, ctx, quota, false) {
                    Ok(result) => {
                        let _ = stderr.write(result.outcome.stderr.as_bytes());
                        truncated |= result.outcome.truncated;
                        if crate::parse::is_trusted(cmd) {
                            head = Some(result.outcome);
                        }
                        data = result.pipe_data;
                    }
                    Err(err) if err.kind() == ErrorKind::Denied => return Err(err),
                    Err(err) => {
                        let line = format!("{}: {err}\n", err.kind().prefix());
                        let _ = stderr.write(line.as_bytes());
                        data = Vec::new();
                    }
                }
            }
            unreachable!("parser guarantees at least one command in a Pipe")
        }
        Node::Simple(cmd) => exec_simple(cmd, input, ctx, quota, true),
    }
}

fn exec_simple(
    cmd: &SimpleCommand,
    input: &[u8],
    ctx: &Ctx,
    quota: &Arc<DiskQuota>,
    final_output: bool,
) -> Result<SimpleResult, ExecError> {
    if crate::parse::is_trusted(cmd) {
        return trusted::exec(cmd, ctx, final_output);
    }
    let writer = ctx.writer(quota);

    // Cibles contrôlées avant de lancer la commande ; écrites après, d'un
    // bloc et atomiquement (D4.9).
    // `None` comme cible : `/dev/null`, le flux est jeté sans rien écrire.
    let target = |path: &str| -> Result<Option<crate::write::Target>, ExecError> {
        if is_dev_null(path) {
            Ok(None)
        } else {
            Ok(Some(writer.target(path)?))
        }
    };
    let mut out_file: Option<(Option<crate::write::Target>, bool)> = None;
    let mut err_file: Option<Option<crate::write::Target>> = None;
    let mut err_to_out = false;
    let mut all_to_out = false;
    let mut in_file: Option<&str> = None;
    let mut here: Option<&str> = None;
    for redir in &cmd.redirects {
        match redir {
            Redirect::In { path } => {
                in_file = Some(path);
                here = None;
            }
            Redirect::Here { body } => {
                here = Some(body);
                in_file = None;
            }
            Redirect::Out { path, append } => {
                out_file = Some((target(path)?, *append));
            }
            Redirect::All { path, append } => {
                out_file = Some((target(path)?, *append));
                all_to_out = true;
            }
            Redirect::Err { path } => {
                err_file = Some(target(path)?);
            }
            Redirect::ErrToOut => err_to_out = true,
        }
    }

    let effective_input: Vec<u8> = match (in_file, here) {
        (_, Some(body)) => body.as_bytes().to_vec(),
        (Some(path), None) if is_dev_null(path) => Vec::new(),
        (Some(path), None) => read_bounded(ctx, path)?,
        (None, None) => input.to_vec(),
    };

    let raw = run_with_timeout(cmd, &effective_input, ctx, quota.clone())?;

    let mut truncated = false;
    let mut pipe_data = Vec::new();
    let mut out_string = String::new();
    let mut err_string = String::new();

    if let Some((target, append)) = &out_file {
        let mut bytes = raw.stdout.clone();
        if all_to_out || err_to_out {
            bytes.extend_from_slice(&raw.stderr);
        }
        match target {
            None => {}
            Some(target) if *append => writer.append(target, &bytes)?,
            Some(target) => writer.replace(target, &bytes)?,
        }
    } else {
        let bytes = if err_to_out {
            let mut combined = raw.stdout.clone();
            combined.extend_from_slice(&raw.stderr);
            combined
        } else {
            raw.stdout.clone()
        };
        if final_output {
            let mut sink = CallerSink::new(ctx.limits.max_output_bytes);
            sink.write(&bytes).map_err(sink_to_exec)?;
            let (text, was_truncated) = sink.finish();
            out_string = text;
            truncated |= was_truncated;
        } else {
            let mut sink = PipeSink::new(ctx.limits.max_output_bytes);
            sink.write(&bytes).map_err(sink_to_exec)?;
            let (bytes, _was_truncated) = sink.finish();
            pipe_data = bytes;
        }
    }

    if !all_to_out && !err_to_out {
        if let Some(target) = &err_file {
            if let Some(target) = target {
                writer.replace(target, &raw.stderr)?;
            }
        } else {
            let mut sink = CallerSink::new(ctx.limits.max_output_bytes);
            sink.write(&raw.stderr).map_err(sink_to_exec)?;
            let (text, was_truncated) = sink.finish();
            err_string = text;
            truncated |= was_truncated;
        }
    }

    Ok(SimpleResult {
        outcome: ExecOutcome {
            code: raw.code,
            stdout: out_string,
            stderr: err_string,
            truncated,
            kind: None,
        },
        pipe_data,
    })
}

/// `/dev/null` comme cible de redirection (D5.3) : le flux est jeté, rien
/// n'est écrit ; en entrée, il est vide. C'est le seul chemin absolu accepté.
pub(crate) fn is_dev_null(path: &str) -> bool {
    path == crate::parse::DEV_NULL
}

/// Ligne enchaînée (D5.2) : `;` continue après un échec, `&&` et `||`
/// selon le code de la commande précédente. Sorties cumulées dans la limite
/// de sortie, code de la dernière commande lancée. Un `fail` ou une `limit`
/// est un échec ordinaire ; un refus (`denied`, verrouillage D4.7 compris)
/// arrête la ligne.
fn exec_seq(nodes: &[(Link, Node)], ctx: &Ctx, quota: &Arc<DiskQuota>) -> ExecOutcome {
    let max = ctx.limits.max_output_bytes;
    let mut stdout = CallerSink::new(max);
    let mut stderr = CallerSink::new(max);
    let mut code = 0;
    let mut kind = None;
    let mut truncated = false;
    for (link, child) in nodes {
        let run = match link {
            Link::Then => true,
            Link::And => code == 0,
            Link::Or => code != 0,
        };
        if !run {
            continue;
        }
        let (outcome, stop) = match exec_node(child, &[], ctx, quota) {
            Ok(result) => (result.outcome, false),
            Err(err) => (
                ExecOutcome {
                    code: err.kind().code(),
                    stdout: String::new(),
                    stderr: format!("{}: {err}\n", err.kind().prefix()),
                    truncated: false,
                    kind: Some(err.kind()),
                },
                err.kind() == ErrorKind::Denied,
            ),
        };
        // Écrire dans un `CallerSink` n'échoue jamais : il tronque.
        let _ = stdout.write(outcome.stdout.as_bytes());
        let _ = stderr.write(outcome.stderr.as_bytes());
        truncated |= outcome.truncated;
        code = outcome.code;
        kind = outcome.kind;
        if stop {
            break;
        }
    }
    let (stdout, cut_out) = stdout.finish();
    let (stderr, cut_err) = stderr.finish();
    ExecOutcome {
        code,
        stdout,
        stderr,
        truncated: truncated || cut_out || cut_err,
        kind,
    }
}

/// One entry of the command registry: the single source of truth shared by
/// the dispatcher and the `help` command, so the two can never drift apart.
/// `syntaxes` lists every accepted form of the command (including alternate
/// spellings of the same command).
pub type RunFn = fn(&SimpleCommand, &[u8], &Ctx, &Arc<DiskQuota>) -> Result<RawOutput, ExecError>;

pub struct CommandSpec {
    pub name: &'static str,
    pub syntaxes: &'static [&'static str],
    pub summary: &'static str,
    pub run: RunFn,
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "cat",
        syntaxes: &[
            "cat [-n] <path...>",
            "cat [-n] < <path>",
        ],
        summary: "print file contents (bounded read, globs allowed); -n numbers the lines",
        run: cat::run,
    },
    CommandSpec {
        name: "echo",
        syntaxes: &[
            "echo <text>",
        ],
        summary: "print text",
        run: echo::run,
    },
    CommandSpec {
        name: "find",
        syntaxes: &[
            "find [path...] [-name P] [-iname P] [-path P] [-type f|d] [-maxdepth N] [-mindepth N] [--all]",
        ],
        summary: "list the paths under each path (default .) that match every predicate; .gitignore and hidden files respected unless --all; sensitive entries omitted and counted; no actions (-exec, -delete, -print... refused)",
        run: find::run,
    },
    CommandSpec {
        name: "git",
        syntaxes: &[
            "git blame [-L <a>,<b>|-L <a>,+<n>]... [<rev>] [--] <file>",
            "git branch [-a|-r] [-v|-vv] [--show-current] [--contains [<rev>]] [--merged [<rev>]] [-l <pattern>...]",
            "git describe [--tags] [--always] [--long] [--abbrev=0] [--first-parent] [--exact-match] [<rev>...]",
            "git diff [--stat|--name-only|--name-status] [-U<n>] [-w] [--staged|--cached [<rev>] | <rev> | <rev1> <rev2> | <a>..<b> | <a>...<b>] [-- <path>...]",
            "git grep [-n] [-i] [-w] [-v] [-l|-c] [-F|-E|-G] [-e] <pattern> <rev>... [[--] <path>...]",
            "git log [-p|--stat|--name-only|--name-status] [-S TEXT|-G RE] [--follow] [-n N] [--oneline] [--pretty=oneline|medium|format:T] [--format=T] [--author=RE] [--grep=RE] [--since=D] [--until=D] [--no-merges] [--first-parent] [--reverse] [--all] [<rev>|<a>..<b>|<a>...<b>|^<rev>]... [-- <path>...]",
            "git ls-files [-c] [-m] [-o [--exclude-standard]] [[--] <path>...]",
            "git ls-tree [-r] [--name-only] <rev> [[--] <path>...]",
            "git merge-base <rev1> <rev2>",
            "git rev-list --count [--all] [--no-merges] [--first-parent] [<rev>|<a>..<b>|<a>...<b>|^<rev>]... [-- <path>...]",
            "git rev-parse [--short[=N]] <rev>... | --abbrev-ref HEAD | --show-toplevel",
            "git shortlog -s [-n] [-e] [--all] [--no-merges] [<rev>|<a>..<b>|<a>...<b>|^<rev>]... [-- <path>...]",
            "git show [-s|--stat|--name-only|--name-status] [--oneline|--format=T] [<rev>...] [-- <path>...]",
            "git show <rev>:<path>",
            "git status [-s|--porcelain] [-b] [-uno|-uall] [[--] <path>...]",
            "git tag [-l <pattern>...] [--contains [<rev>]]",
        ],
        summary: "read-only git run inside the console (no git program, no write to .git, no network); the repository is the one at the root (linked worktrees verified); revisions: HEAD, HEAD~n, HEAD^, branch, tag, abbreviated id (no reflog @{...}); sensitive files: name shown, content never (show <rev>:<sensitive> refused); no diff driver, textconv or filter is ever run; config, remote, reflog, stash refused",
        run: git::run,
    },
    CommandSpec {
        name: "grep",
        syntaxes: &[
            "grep <pattern> <path...>",
            "grep [flags] <pattern> [path...]",
            "grep -e <pattern>... [path...]",
            "grep <pattern> <path...> --all",
            "grep [flags] <pattern> < <path>",
        ],
        summary: "search files, ERE dialect; output like GNU grep (file name when several files or a directory, -H/-h to force); flags: -i -v -w -x -F -n -c -o -l -L -q -m N -B/-A/-C N (-a = --all, -f FILE reads patterns from FILE, -r without path searches .); directories are always searched recursively; file filters --include/--exclude/--exclude-dir GLOB, --exclude-from FILE (recursive only, gitignore globs); .gitignore respected unless --all",
        run: grep::run,
    },
    CommandSpec {
        name: "http",
        syntaxes: &["http <METHOD> http://localhost:<port>/<path> [--data <body>] [--header <k:v>]"],
        summary: "HTTP request to a port of the host declared in la-console.toml ([http] ports), on localhost/127.0.0.1/[::1] only; http:// only; proxy ignored; redirects followed on the same host and port only",
        run: http::run,
    },
    CommandSpec {
        name: "json",
        syntaxes: &[
            "json <selector> [path...]",
            "json <selector> < <path>",
        ],
        summary: "extract a JSON field (selector a.b[0].c, '.' = whole document); reads pipe/'<' input when no path; bounded depth, fail-closed parse",
        run: json::run,
    },
    CommandSpec {
        name: "ls",
        syntaxes: &[
            "ls [path...]",
            "ls [path...] --all",
            "ls [-l] [-a] [path...]",
        ],
        summary: "list directory entries (.gitignore respected unless --all/-a); several operands: files first, then one block per directory under a `dir:` header; -l adds kind, size and UTC date (no owner, no link target)",
        run: ls::run,
    },
    CommandSpec {
        name: "pwd",
        syntaxes: &["pwd"],
        summary: "print the working directory: always / (the root of the repo)",
        run: pwd::run,
    },
    CommandSpec {
        name: "sed",
        syntaxes: &[
            "sed s/<pat>/<repl>/[g] <path...>",
            "sed -i s/<pat>/<repl>/[g] <path...>",
            "sed s/<pat>/<repl>/[g] (no path: pipe stream only, after '|')",
            "sed -n 'N[,M]p' <path...> (M may be $; no path: after '|')",
        ],
        summary: "restricted sed (s///[g] only, ERE): prints transformed content to stdout, or rewrites the files with -i; -n 'N,Mp' prints a range of lines (several: '1,5p;20,30p'); without a path, reads the pipe input when after '|'",
        run: sed::run,
    },
    CommandSpec {
        name: "cut",
        syntaxes: &[
            "cut -d <sep> -f <n[,m...]> [path...]",
            "cut -d <sep> -f <n[,m...]> < <path>",
        ],
        summary: "extract fields (1-char delimiter, bounded list) from each line; reads pipe/stdin when no path",
        run: cut::run,
    },
    CommandSpec {
        name: "head",
        syntaxes: &[
            "head [-n N|-N] [path...]",
            "head [-n N|-N] < <path>",
        ],
        summary: "print the first N lines (default 10, N bounded); streaming",
        run: head::run,
    },
    CommandSpec {
        name: "sort",
        syntaxes: &[
            "sort [-r] [-n] [-u] [path...]",
            "sort [-r] [-n] [-u] < <path>",
        ],
        summary: "sort lines in byte order, -n by leading number, -u keeps one line per equal key, -r reverses; buffered lines bounded by max_stream_lines",
        run: sort::run,
    },
    CommandSpec {
        name: "tail",
        syntaxes: &[
            "tail [-n N|-N] [path...]",
            "tail [-n N|-N] < <path>",
        ],
        summary: "print the last N lines (default 10, N bounded); bounded ring buffer",
        run: tail::run,
    },
    CommandSpec {
        name: "tr",
        syntaxes: &[
            "tr <from> <to> [path...]",
            "tr <from> <to> < <path>",
        ],
        summary: "translate characters (simple ranges like a-z, bounded sets); UTF-8 in/out",
        run: tr::run,
    },
    CommandSpec {
        name: "uniq",
        syntaxes: &[
            "uniq [-c] [path...]",
            "uniq [-c] < <path>",
        ],
        summary: "drop adjacent duplicate lines (-c prefixes the run count); streaming",
        run: uniq::run,
    },
    CommandSpec {
        name: "wc",
        syntaxes: &[
            "wc [-l|-w|-c] [path...]",
            "wc [-l|-w|-c] < <path>",
        ],
        summary: "count lines/words/bytes (all three by default); one line per file, then a total, like GNU",
        run: wc::run,
    },
    CommandSpec {
        name: "tee",
        syntaxes: &[
            "tee <path> (pipe stream only, after '|')",
            "tee <path> (after '|') | <cmd...>",
            "tee <path> (after '|', last element) > <path>",
        ],
        summary: "copy the pipe/'<' input to a file (atomic replace; protected and sensitive paths denied; request write quota) and pass it through unchanged; stream position only (after '|'), exactly one target path, no options",
        run: tee::run,
    },
    CommandSpec {
        name: "mkdir",
        syntaxes: &["mkdir [-p] <path...>"],
        summary: "create directories (-p: with their parents, no error if they exist)",
        run: files::mkdir,
    },
    CommandSpec {
        name: "mv",
        syntaxes: &["mv <src> <dst>", "mv <src...> <directory>"],
        summary: "rename or move files and directories (atomic rename; an existing file is replaced; a link is moved itself)",
        run: files::mv,
    },
    CommandSpec {
        name: "rm",
        syntaxes: &["rm [-f] <path...>"],
        summary: "remove files, links and empty directories (no -r; -f ignores missing paths; a link is removed itself)",
        run: files::rm,
    },
    CommandSpec {
        name: "help",
        syntaxes: &["help", "help <command>"],
        summary: "list available commands and their syntaxes",
        run: help::run,
    },
];

/// Commandes offertes à l'agent. Liste d'autorisation : toute commande
/// absente est refusée. `http` s'y ajoute seulement si `la-console.toml`
/// déclare des ports (D5.6, [`is_available`]).
/// `trusted` est traitée par la console avant ces commandes (`container`).
/// Depuis la phase 4, l'écriture est disponible : elle passe toujours par
/// [`crate::write`].
pub const AVAILABLE_COMMANDS: &[&str] = &[
    "cat", "cut", "echo", "find", "git", "grep", "head", "help", "json", "ls", "mkdir", "mv",
    "pwd", "rm", "sed", "sort", "tail", "tee", "tr", "uniq", "wc",
];

pub fn is_available(name: &str, limits: &Limits) -> bool {
    AVAILABLE_COMMANDS.contains(&name) || (name == "http" && !limits.http_ports.is_empty())
}

/// Vérifie, avant toute exécution, qu'une ligne n'utilise que des commandes
/// de [`AVAILABLE_COMMANDS`]. Appelée par la console sur l'arbre complet,
/// avant que la moindre commande de la ligne ne s'exécute.
pub fn check_available(node: &Node, limits: &Limits) -> Result<(), ExecError> {
    let cmds: Vec<&SimpleCommand> = match node {
        Node::Simple(cmd) => vec![cmd],
        Node::Pipe(cmds) => cmds.iter().collect(),
        Node::Seq(nodes) => {
            for (_, child) in nodes {
                check_available(child, limits)?;
            }
            return Ok(());
        }
    };
    for cmd in cmds {
        let name = cmd.argv[0].text.as_str();
        if COMMANDS.iter().any(|spec| spec.name == name) && !is_available(name, limits) {
            let why = if name == "http" {
                " (aucun port déclaré : [http] ports dans la-console.toml)"
            } else {
                ""
            };
            return Err(ExecError::Denied(format!(
                "commande indisponible: {name}{why}"
            )));
        }
    }
    Ok(())
}

fn dispatch(
    cmd: &SimpleCommand,
    input: &[u8],
    ctx: &Ctx,
    quota: &Arc<DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let name = cmd.argv[0].text.as_str();
    match COMMANDS.iter().find(|spec| spec.name == name) {
        Some(spec) => (spec.run)(cmd, input, ctx, quota),
        None => Err(ExecError::Denied(format!("unknown command: {name}"))),
    }
}

/// Runs one whitelisted command on a worker thread with a hard time bound.
/// On timeout the response is sent immediately; the abandoned worker keeps
/// running but stays capped by the quota of its request.
fn run_with_timeout(
    cmd: &SimpleCommand,
    input: &[u8],
    ctx: &Ctx,
    quota: Arc<DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let timeout_secs = ctx.limits.command_timeout_secs;
    let timeout = Duration::from_secs(timeout_secs);
    let (tx, rx) = std::sync::mpsc::channel();
    let owned = ctx.clone();
    let cmd = cmd.clone();
    let input = input.to_vec();
    std::thread::spawn(move || {
        let _ = tx.send(dispatch(&cmd, &input, &owned, &quota));
    });
    match rx.recv_timeout(timeout) {
        Ok(result) => result,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(ExecError::Limit(format!(
            "command timed out after {timeout_secs}s"
        ))),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            Err(ExecError::Fail("command worker panicked".to_string()))
        }
    }
}

pub(crate) fn sink_to_exec(err: SinkError) -> ExecError {
    match err {
        SinkError::Io(io) => ExecError::Fail(format!("i/o error: {io}")),
    }
}

impl From<WriteError> for ExecError {
    fn from(err: WriteError) -> Self {
        match err {
            WriteError::Denied(msg) => ExecError::Denied(msg),
            WriteError::Limit(msg) => ExecError::Limit(msg),
            WriteError::Fail(msg) => ExecError::Fail(msg),
        }
    }
}

/// Chemins à lire, après expansion des globs.
#[derive(Debug)]
pub(crate) struct Paths {
    pub list: Vec<String>,
    /// Nombre d'arguments chemin donnés (avant expansion) : zéro signifie
    /// « lire l'entrée », même si l'expansion ne donne aucun chemin.
    pub operands: usize,
    /// Fichiers sensibles retirés de l'expansion d'un glob (D1.4).
    pub skipped_sensitive: usize,
    /// `globbed[i]` : `list[i]` vient d'un glob, donc d'un parcours.
    pub globbed: Vec<bool>,
    /// Globs qui n'ont trouvé aucun fichier.
    pub unmatched: Vec<String>,
}

impl Paths {
    /// Vrai quand aucun chemin n'a été donné : la commande lit son entrée.
    pub fn reads_input(&self) -> bool {
        self.operands == 0
    }

    /// Vrai si un glob n'a trouvé aucun fichier : la commande finit en
    /// erreur (code 1), après avoir traité les autres arguments.
    pub fn has_unmatched(&self) -> bool {
        !self.unmatched.is_empty()
    }

    /// Lignes pour stderr : globs sans correspondance, puis fichiers
    /// sensibles ignorés.
    pub fn notice(&self, name: &str) -> Vec<u8> {
        let mut out = String::new();
        for pattern in &self.unmatched {
            out.push_str(&format!("{name}: {pattern}: aucun fichier ne correspond\n"));
        }
        out.push_str(&skipped_notice(
            name,
            self.skipped_sensitive,
            Skipped::Sensitive,
        ));
        out.into_bytes()
    }
}

pub(crate) enum Skipped {
    Sensitive,
    TooLarge,
}

/// « N fichiers sensibles ignorés » (D1.4) ou « N fichiers trop gros
/// ignorés » (D1.7), une ligne sur stderr ; vide si `n` vaut zéro.
pub(crate) fn skipped_notice(name: &str, n: usize, what: Skipped) -> String {
    let what = match (what, n) {
        (_, 0) => return String::new(),
        (Skipped::Sensitive, 1) => "fichier sensible ignoré",
        (Skipped::Sensitive, _) => "fichiers sensibles ignorés",
        (Skipped::TooLarge, 1) => "fichier trop gros ignoré",
        (Skipped::TooLarge, _) => "fichiers trop gros ignorés",
    };
    format!("{name}: {n} {what}\n")
}

/// Développe les globs. Un fichier sensible trouvé par un glob est retiré et
/// compté (parcours, D1.4) ; un chemin écrit en entier reste tel quel, et
/// sera refusé à l'ouverture.
pub(crate) fn collect_paths<'a>(
    ctx: &Ctx,
    args: impl IntoIterator<Item = &'a Arg>,
) -> Result<Paths, ExecError> {
    collect(ctx, args, true)
}

/// Comme [`collect_paths`], sans retirer les fichiers sensibles : pour `ls`,
/// qui n'affiche que des noms (D1.4).
pub(crate) fn collect_names<'a>(
    ctx: &Ctx,
    args: impl IntoIterator<Item = &'a Arg>,
) -> Result<Paths, ExecError> {
    collect(ctx, args, false)
}

fn collect<'a>(
    ctx: &Ctx,
    args: impl IntoIterator<Item = &'a Arg>,
    skip_sensitive: bool,
) -> Result<Paths, ExecError> {
    let mut paths = Paths {
        list: Vec::new(),
        operands: 0,
        skipped_sensitive: 0,
        globbed: Vec::new(),
        unmatched: Vec::new(),
    };
    for arg in args {
        paths.operands += 1;
        if !arg.glob {
            paths.list.push(arg.text.clone());
            paths.globbed.push(false);
            continue;
        }
        let matches =
            match expand_globs(ctx.resolver.root(), &arg.text, ctx.limits.max_glob_matches) {
                // Comme bash (D5.25) : un motif invalide (`[`) est un nom
                // littéral, contrôlé à l'ouverture comme les autres.
                Err(crate::parse::ParseError::InvalidGlob(_)) => {
                    paths.list.push(arg.text.clone());
                    paths.globbed.push(false);
                    continue;
                }
                other => other,
            }
            .map_err(|err| match err {
                crate::parse::ParseError::TooManyGlobMatches(_) => {
                    ExecError::Limit(err.to_string())
                }
                crate::parse::ParseError::GlobDenied(_) => ExecError::Denied(err.to_string()),
                _ => ExecError::Fail(err.to_string()),
            })?;
        if matches.is_empty() {
            paths.unmatched.push(arg.text.clone());
        }
        for rel in matches {
            let is_dir = ctx.resolver.root().join(&rel).is_dir();
            // `ls` montre le nom d'un fichier sensible, jamais ce que
            // contient un dossier sensible (D6b.8).
            let hidden = if skip_sensitive {
                ctx.sensibles.is_sensitive(&rel, is_dir)
            } else {
                ctx.sensibles.sensitive_parent(&rel).is_some()
            };
            if hidden {
                paths.skipped_sensitive += 1;
            } else {
                paths.list.push(rel);
                paths.globbed.push(true);
            }
        }
    }
    Ok(paths)
}

/// Erreur d'un parcours de dossier (`ls`, `grep -r`), sans chemin de l'hôte
/// (D5.12) : le chemin relatif au root (`rel` à défaut) et le type
/// d'erreur.
pub(crate) fn walk_error(ctx: &Ctx, rel: &str, err: &ignore::Error) -> String {
    fn parts(err: &ignore::Error) -> (Option<&std::path::Path>, String) {
        match err {
            ignore::Error::WithPath { path, err } => {
                let (inner, what) = parts(err);
                (inner.or(Some(path)), what)
            }
            ignore::Error::WithDepth { err, .. } | ignore::Error::WithLineNumber { err, .. } => {
                parts(err)
            }
            ignore::Error::Loop { child, .. } => (Some(child), "symbolic link loop".to_string()),
            ignore::Error::Io(io) => (None, io.kind().to_string()),
            ignore::Error::Partial(errs) => {
                errs.first().map_or((None, "walk error".to_string()), parts)
            }
            _ => (None, "walk error".to_string()),
        }
    }
    let (path, what) = parts(err);
    let place = path
        .and_then(|path| path.strip_prefix(ctx.resolver.root()).ok())
        .map(crate::platform::path_to_slash)
        .filter(|place| !place.is_empty())
        .unwrap_or_else(|| rel.to_string());
    format!("{place}: {what}")
}

impl From<crate::access::AccessError> for ExecError {
    fn from(err: crate::access::AccessError) -> Self {
        match err {
            crate::access::AccessError::Denied(msg) => ExecError::Denied(msg),
            err @ crate::access::AccessError::Sensitive(_) => ExecError::Denied(err.to_string()),
            crate::access::AccessError::Fail(msg) => ExecError::Fail(msg),
        }
    }
}

/// Ouvre `rel` par le point d'accès unique ([`crate::access`]).
pub(crate) fn open_read(ctx: &Ctx, rel: &str) -> Result<crate::access::Opened, ExecError> {
    Ok(crate::access::open(&ctx.resolver, &ctx.sensibles, rel)?)
}

/// Ouvre le fichier ordinaire `rel` par le point d'accès unique.
pub(crate) fn open_read_file(ctx: &Ctx, rel: &str) -> Result<crate::access::OpenedFile, ExecError> {
    Ok(crate::access::open_file(
        &ctx.resolver,
        &ctx.sensibles,
        rel,
    )?)
}

pub(crate) fn check_read_bound(ctx: &Ctx, rel: &str, len: u64) -> Result<(), ExecError> {
    if len > ctx.limits.max_read_bytes as u64 {
        return Err(ExecError::Limit(format!(
            "{rel}: file too large ({} bytes max)",
            ctx.limits.max_read_bytes
        )));
    }
    Ok(())
}

pub(crate) fn read_bounded(ctx: &Ctx, rel: &str) -> Result<Vec<u8>, ExecError> {
    let opened = open_read_file(ctx, rel)?;
    check_read_bound(ctx, rel, opened.len)?;
    // `take(limit + 1)` caps the actual read even if the file grew between
    // the metadata check and the read (no unbounded read into memory).
    let file = opened.file;
    let mut bytes = Vec::new();
    file.take((ctx.limits.max_read_bytes + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|err| ExecError::Fail(format!("{rel}: {err}")))?;
    if bytes.len() > ctx.limits.max_read_bytes {
        return Err(ExecError::Limit(format!(
            "{rel}: file too large ({} bytes max)",
            ctx.limits.max_read_bytes
        )));
    }
    Ok(bytes)
}

/// Écrit `bytes` dans `rel` par le point d'accès unique en écriture
/// ([`crate::write`]) : remplacement, ou ajout si `append`.
pub(crate) fn write_file(
    ctx: &Ctx,
    rel: &str,
    bytes: &[u8],
    append: bool,
    quota: &DiskQuota,
) -> Result<(), ExecError> {
    let writer = ctx.writer(quota);
    let target = writer.target(rel)?;
    if append {
        writer.append(&target, bytes)?;
    } else {
        writer.replace(&target, bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_input;
    use std::fs;

    fn make_ctx(
        resolver: Resolver,
        sensibles: crate::config::Sensibles,
        max_read_bytes: usize,
    ) -> Ctx {
        Ctx {
            resolver,
            sensibles,
            protected: Default::default(),
            limits: Limits {
                max_read_bytes,
                ..Limits::default()
            },
            trusted: None,
        }
    }

    fn run_cmd(dir: &tempfile::TempDir, cmd: &str) -> Result<ExecOutcome, ExecError> {
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = make_ctx(resolver, Default::default(), DEFAULT_MAX_READ_BYTES);
        let node = parse_input(cmd).unwrap();
        execute(&node, &ctx)
    }

    /// D5.27 : le corps d'un here-document est l'entrée de la commande.
    #[test]
    fn heredoc_feeds_the_command_and_writes_files() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "cat <<'EOF' > a.md\n# T\nl'a `b` $c\nEOF").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(
            fs::read_to_string(dir.path().join("a.md")).unwrap(),
            "# T\nl'a `b` $c\n"
        );
        let out = run_cmd(&dir, "cat <<'EOF' | sort | tee b.txt\nz\na\nEOF").unwrap();
        assert_eq!(out.stdout, "a\nz\n");
        assert_eq!(
            fs::read_to_string(dir.path().join("b.txt")).unwrap(),
            "a\nz\n"
        );
        let out = run_cmd(&dir, "cat <<'EOF' >> a.md\nsuite\nEOF").unwrap();
        assert_eq!(out.code, 0);
        assert!(fs::read_to_string(dir.path().join("a.md"))
            .unwrap()
            .ends_with("$c\nsuite\n"));
        // Comme bash : le here-document remplace l'entrée venue du pipe.
        let out = run_cmd(&dir, "echo pipe | cat <<'EOF'\nhere\nEOF").unwrap();
        assert_eq!(out.stdout, "here\n");
        // Les règles d'écriture s'appliquent : rien hors du root.
        let err = run_cmd(&dir, "cat <<'EOF' > ../x\nx\nEOF").unwrap_err();
        assert!(matches!(err, ExecError::Denied(_)), "{err:?}");
    }

    #[test]
    fn cat_reads_file_within_root() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("hello.txt"), b"hello\n").unwrap();
        let out = run_cmd(&dir, "cat hello.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "hello\n");
        assert_eq!(out.stderr, "");
        assert!(!out.truncated);
    }

    #[test]
    fn cat_denies_parent_dir_escape() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "cat ../evil.txt").unwrap_err();
        assert!(matches!(err, ExecError::Denied(_)));
    }

    #[test]
    fn cat_reads_absolute_path_from_the_root() {
        let dir = tempfile::tempdir().unwrap();
        // D5.26 : `/etc/passwd` désigne `etc/passwd` du repo.
        fs::create_dir_all(dir.path().join("etc")).unwrap();
        fs::write(dir.path().join("etc/passwd"), "du-repo\n").unwrap();
        let out = run_cmd(&dir, "cat /etc/passwd").unwrap();
        assert_eq!(out.stdout, "du-repo\n", "{out:?}");
    }

    #[test]
    fn stdin_redirect_feeds_file_content_to_cat() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("in.txt"), b"from-stdin\n").unwrap();
        let out = run_cmd(&dir, "cat < in.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "from-stdin\n");
    }

    #[test]
    fn stdin_redirect_denies_escape() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "cat < ../evil.txt").unwrap_err();
        assert!(matches!(err, ExecError::Denied(_)));
    }

    #[test]
    fn stdin_redirect_reads_absolute_path_from_the_root() {
        let dir = tempfile::tempdir().unwrap();
        // D5.26 : `/etc/passwd` désigne `etc/passwd` du repo.
        fs::create_dir_all(dir.path().join("etc")).unwrap();
        fs::write(dir.path().join("etc/passwd"), "du-repo\n").unwrap();
        let out = run_cmd(&dir, "cat < /etc/passwd").unwrap();
        assert_eq!(out.stdout, "du-repo\n", "{out:?}");
    }

    #[test]
    fn stdin_redirect_denies_sensitive_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".env"), b"SECRET=1").unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let sensibles = crate::config::Sensibles::new(&["*.env"]).unwrap();
        let ctx = make_ctx(resolver, sensibles, DEFAULT_MAX_READ_BYTES);
        let node = parse_input("cat < .env").unwrap();
        let err = execute(&node, &ctx).unwrap_err();
        assert!(matches!(err, ExecError::Denied(_)));
    }

    #[test]
    fn stdin_redirect_respects_read_bound() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("big.txt"), vec![b'x'; 2048]).unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = make_ctx(resolver, Default::default(), 1024);
        let node = parse_input("cat < big.txt").unwrap();
        let err = execute(&node, &ctx).unwrap_err();
        assert!(matches!(err, ExecError::Limit(_)));
    }

    #[test]
    fn stdin_redirect_overrides_pipe_input() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("override.txt"), b"file-wins\n").unwrap();
        fs::write(dir.path().join("pipe.txt"), b"pipe-data\n").unwrap();
        let out = run_cmd(&dir, "cat pipe.txt | cat < override.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "file-wins\n");
    }

    #[test]
    fn cat_denies_sensitive_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".env"), b"SECRET=1").unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let sensibles = crate::config::Sensibles::new(&["*.env"]).unwrap();
        let ctx = make_ctx(resolver, sensibles, DEFAULT_MAX_READ_BYTES);
        let node = parse_input("cat .env").unwrap();
        let err = execute(&node, &ctx).unwrap_err();
        assert!(matches!(err, ExecError::Denied(_)));
    }

    #[test]
    fn cat_denies_file_over_read_bound() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("big.txt"), b"0123456789").unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = make_ctx(resolver, Default::default(), 4);
        let node = parse_input("cat big.txt").unwrap();
        let err = execute(&node, &ctx).unwrap_err();
        assert!(matches!(err, ExecError::Limit(_)));
    }

    #[test]
    fn cat_missing_file_returns_code_1() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "cat nope.txt").unwrap();
        assert_eq!(out.code, 1);
        assert!(out.stderr.contains("nope.txt"));
    }

    #[test]
    fn cat_expands_glob_within_root() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"A").unwrap();
        fs::write(dir.path().join("b.txt"), b"B").unwrap();
        fs::write(dir.path().join("c.rs"), b"C").unwrap();
        let out = run_cmd(&dir, "cat *.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "AB");
    }

    #[test]
    fn unknown_command_is_denied() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_cmd(&dir, "shred -u a").unwrap_err();
        assert!(matches!(err, ExecError::Denied(m) if m.contains("unknown command")));
        // `rm -r` existe, mais reste refusé (D4.3).
        let err = run_cmd(&dir, "rm -rf /").unwrap_err();
        assert!(matches!(err, ExecError::Denied(m) if m.contains("rm -r")));
    }

    #[test]
    fn seq_accumulates_every_output() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"A").unwrap();
        fs::write(dir.path().join("b.txt"), b"B").unwrap();
        let out = run_cmd(&dir, "cat a.txt && cat b.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "AB");
    }

    /// D5.2 : `;` continue, `&&` et `||` selon le code précédent, sorties
    /// cumulées, code de la dernière commande lancée.
    #[test]
    fn seq_follows_the_shell_operators() {
        let dir = tempfile::tempdir().unwrap();
        let run = |cmd: &str| run_cmd(&dir, cmd).unwrap();
        let out = run("echo un ; echo deux");
        assert_eq!((out.code, out.stdout.as_str()), (0, "un\ndeux\n"));
        let out = run("cat absent ; echo suite");
        assert_eq!((out.code, out.stdout.as_str()), (0, "suite\n"));
        assert!(out.stderr.contains("absent"), "{}", out.stderr);
        let out = run("echo a ; cat absent");
        assert_eq!((out.code, out.stdout.as_str()), (1, "a\n"));
        let out = run("cat absent || echo secours");
        assert_eq!((out.code, out.stdout.as_str()), (0, "secours\n"));
        let out = run("echo ok || echo jamais");
        assert_eq!((out.code, out.stdout.as_str()), (0, "ok\n"));
        // Comme bash : `a || b && c` se lit `(a || b) && c`.
        let out = run("echo a || echo b && echo c");
        assert_eq!(out.stdout, "a\nc\n");
        let out = run("cat absent && echo b || echo c");
        assert_eq!((out.code, out.stdout.as_str()), (0, "c\n"));
        let out = run("cat absent && echo b");
        assert_eq!((out.code, out.stdout.as_str()), (1, ""));
        let out = run("echo a\necho b # commentaire\n\n");
        assert_eq!(out.stdout, "a\nb\n");
    }

    /// Un `fail` (usage) est un échec ordinaire ; un refus arrête la ligne
    /// et garde les sorties déjà produites.
    #[test]
    fn seq_continues_after_fail_and_stops_on_denied() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "head -z ; echo suite").unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (0, "suite\n"));
        assert!(out.stderr.starts_with("fail: "), "{}", out.stderr);
        let out = run_cmd(&dir, "head -z || echo secours").unwrap();
        assert_eq!(out.stdout, "secours\n");
        let out = run_cmd(&dir, "echo avant ; cat ../x ; echo jamais").unwrap();
        assert_eq!(out.code, 2);
        assert_eq!(out.kind, Some(ErrorKind::Denied));
        assert_eq!(out.stdout, "avant\n");
        assert!(out.stderr.starts_with("denied: "), "{}", out.stderr);
        let out = run_cmd(&dir, "cat ../x || echo jamais").unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (2, ""));
    }

    /// Sorties cumulées : la limite de sortie vaut pour toute la ligne.
    #[test]
    fn seq_output_stays_within_the_output_limit() {
        let dir = tempfile::tempdir().unwrap();
        let mut ctx = make_ctx(
            Resolver::new(dir.path()).unwrap(),
            Default::default(),
            DEFAULT_MAX_READ_BYTES,
        );
        ctx.limits.max_output_bytes = 8;
        let node = parse_input("echo 12345 ; echo 67890").unwrap();
        let out = execute(&node, &ctx).unwrap();
        // Début et fin gardés, comme pour une commande seule.
        assert!(out.truncated);
        assert_eq!(out.stdout, "1234890\n");
    }

    /// D5.3 : `/dev/null` jette le flux, rien n'est écrit nulle part.
    #[test]
    fn dev_null_drops_the_stream_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"A\n").unwrap();
        let listing = || {
            let mut names: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let before = listing();
        for (cmd, stdout, stderr, code) in [
            ("cat a.txt > /dev/null", "", "", 0),
            ("cat a.txt >> /dev/null", "", "", 0),
            ("cat a.txt nope.txt 2>/dev/null", "A\n", "", 1),
            ("cat a.txt nope.txt &>/dev/null", "", "", 1),
            ("cat a.txt nope.txt >/dev/null 2>&1", "", "", 1),
            ("cat a.txt nope.txt > /dev/null", "", "nope.txt", 1),
            ("cat < /dev/null", "", "", 0),
            ("wc -l < /dev/null", "0\n", "", 0),
            ("cat a.txt 2>/dev/null | wc -l", "1\n", "", 0),
        ] {
            let out = run_cmd(&dir, cmd).unwrap();
            assert_eq!(out.stdout, stdout, "{cmd}");
            assert!(
                out.stderr.contains(stderr) && (stderr.is_empty() == out.stderr.is_empty()),
                "{cmd}: {:?}",
                out.stderr
            );
            assert_eq!(out.code, code, "{cmd}");
        }
        assert_eq!(listing(), before);
        // Seul `/dev/null` est à part : `/dev/nul`, `/dev/./null` ou
        // `/dev/zero` désignent `dev/…` du repo (D5.26), absent ici.
        for cmd in [
            "cat a.txt > /dev/nul",
            "cat a.txt > /dev/./null",
            "cat < /dev/zero",
        ] {
            let ok = matches!(run_cmd(&dir, cmd), Ok(out) if out.code == 0);
            assert!(!ok, "{cmd}");
        }
        assert!(!dir.path().join("dev").exists());
    }

    /// D5.25 : un motif invalide est un nom littéral, comme sous bash.
    #[test]
    fn invalid_glob_is_a_literal_name() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_cmd(&dir, "cat [").unwrap();
        assert_eq!(out.code, 1);
        assert!(out.stderr.contains("cat: [:"), "{}", out.stderr);
        fs::write(dir.path().join("["), b"crochet\n").unwrap();
        assert_eq!(run_cmd(&dir, "cat [").unwrap().stdout, "crochet\n");
        assert_eq!(run_cmd(&dir, "ls [").unwrap().stdout, "[\n");
        assert_eq!(run_cmd(&dir, "grep -c c [").unwrap().stdout, "1\n");
        assert!(matches!(
            run_cmd(&dir, "cat ../["),
            Err(ExecError::Denied(_))
        ));
    }

    /// Un glob préfixé `./` (D5.24) ne contourne pas les fichiers sensibles.
    #[test]
    fn dot_slash_globs_keep_sensitive_files_out() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("cfg")).unwrap();
        fs::write(dir.path().join(".env"), b"SECRET=1\n").unwrap();
        fs::write(dir.path().join("cfg/.env.local"), b"SECRET=2\n").unwrap();
        fs::write(dir.path().join("a.txt"), b"A\n").unwrap();
        let ctx = make_ctx(
            Resolver::new(dir.path()).unwrap(),
            crate::config::Sensibles::new(&[".env*"]).unwrap(),
            DEFAULT_MAX_READ_BYTES,
        );
        let run = |cmd: &str| execute(&parse_input(cmd).unwrap(), &ctx);
        for cmd in [
            "cat ./.e*",
            "cat ./cfg/.e*",
            "cat .//.e*",
            "grep -r SECRET ./",
            "cat ./*",
        ] {
            let out = run(cmd).unwrap();
            assert!(!out.stdout.contains("SECRET"), "{cmd}: {}", out.stdout);
        }
        for cmd in ["cat ./.env", "cat ./cfg/.env.local", "cat .//.env"] {
            assert!(matches!(run(cmd), Err(ExecError::Denied(_))), "{cmd}");
        }
        assert_eq!(run("cat ./*").unwrap().stdout, "A\n");
    }

    /// D5.23 : comme bash, un pipe continue après l'échec d'un élément ;
    /// le code est celui du dernier ; un refus arrête tout.
    #[test]
    fn pipe_runs_every_stage_like_bash() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"x\ny\n").unwrap();
        let out = run_cmd(&dir, "cat nope.txt | wc -l").unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (0, "0\n"));
        assert!(out.stderr.contains("nope.txt"), "{}", out.stderr);
        let out = run_cmd(&dir, "cat a.txt nope.txt | grep y").unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (0, "y\n"));
        assert!(out.stderr.contains("nope.txt"), "{}", out.stderr);
        let out = run_cmd(&dir, "cat a.txt | head -q | wc -l").unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (0, "0\n"));
        assert!(out.stderr.starts_with("fail: head:"), "{}", out.stderr);
        let out = run_cmd(&dir, "cat a.txt | grep z | wc -l").unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (0, "0\n"));
        let out = run_cmd(&dir, "cat a.txt | wc -l | grep z").unwrap();
        assert_eq!(out.code, 1);
        assert!(matches!(
            run_cmd(&dir, "cat ../x | wc -l"),
            Err(ExecError::Denied(_))
        ));
    }

    #[test]
    fn seq_stops_at_first_failure() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("b.txt"), b"B").unwrap();
        let out = run_cmd(&dir, "cat missing.txt && cat b.txt").unwrap();
        assert_eq!(out.code, 1);
        assert!(out.stdout.is_empty());
    }

    #[test]
    fn pipe_feeds_stdout_to_next_command() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"A").unwrap();
        fs::write(dir.path().join("b.txt"), b"B").unwrap();
        let out = run_cmd(&dir, "cat a.txt | cat b.txt").unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "B");
    }

    #[test]
    fn redirect_writes_through_file_sink() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("in.txt"), b"token=tok-abc123\n").unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = make_ctx(resolver, Default::default(), DEFAULT_MAX_READ_BYTES);
        let node = parse_input("cat in.txt > out.txt").unwrap();
        let out = execute(&node, &ctx).unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "");
        let content = fs::read_to_string(dir.path().join("out.txt")).unwrap();
        assert_eq!(content, "token=tok-abc123\n");
    }

    #[test]
    fn redirect_target_is_validated_before_execution() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("in.txt"), b"data").unwrap();
        let err = run_cmd(&dir, "cat in.txt > ../evil.txt").unwrap_err();
        assert!(matches!(err, ExecError::Denied(_)));
        assert!(!dir.path().parent().unwrap().join("evil.txt").exists());
    }
}

#[cfg(test)]
mod bound_tests {
    use super::*;
    use crate::parse::parse_input;
    use std::fs;

    fn ctx_with(dir: &tempfile::TempDir, limits: Limits) -> Ctx {
        Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits,
            trusted: None,
        }
    }

    #[test]
    fn command_time_bound_denies_slow_command() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                std::thread::sleep(std::time::Duration::from_secs(30));
                drop(stream);
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let limits = Limits {
            command_timeout_secs: 1,
            http_ports: vec![port],
            ..Limits::default()
        };
        let ctx = ctx_with(&dir, limits);
        let node = parse_input(&format!("http GET http://127.0.0.1:{port}/")).unwrap();
        let err = execute(&node, &ctx).unwrap_err();
        assert!(
            matches!(err, ExecError::Limit(ref m) if m.contains("timed out")),
            "got {err:?}"
        );
    }

    #[test]
    fn command_time_bound_allows_fast_command() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"fast").unwrap();
        let limits = Limits {
            command_timeout_secs: 5,
            ..Limits::default()
        };
        let ctx = ctx_with(&dir, limits);
        let node = parse_input("cat a.txt").unwrap();
        let out = execute(&node, &ctx).unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(out.stdout, "fast");
    }

    #[test]
    fn disk_quota_denies_writes_over_per_command_bound() {
        let dir = tempfile::tempdir().unwrap();
        let limits = Limits {
            max_request_write_bytes: 5,
            ..Limits::default()
        };
        let ctx = ctx_with(&dir, limits);
        let node = parse_input("echo hello > out.txt").unwrap();
        let err = execute(&node, &ctx).unwrap_err();
        assert!(
            matches!(err, ExecError::Limit(ref m) if m.contains("write quota")),
            "got {err:?}"
        );
    }

    #[test]
    fn disk_quota_allows_writes_under_bound() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("in.txt"), "hi").unwrap();
        let limits = Limits {
            max_request_write_bytes: 100,
            ..Limits::default()
        };
        let ctx = ctx_with(&dir, limits);
        let node = parse_input("cat in.txt > out.txt").unwrap();
        let out = execute(&node, &ctx).unwrap();
        assert_eq!(out.code, 0);
        assert_eq!(
            fs::read_to_string(dir.path().join("out.txt")).unwrap(),
            "hi"
        );
    }

    #[test]
    fn disk_quota_is_per_request_in_a_seq() {
        let dir = tempfile::tempdir().unwrap();
        let limits = Limits {
            max_request_write_bytes: 4,
            ..Limits::default()
        };
        let ctx = ctx_with(&dir, limits);
        let node = parse_input("echo ab > a.txt && echo cd > b.txt").unwrap();
        let out = execute(&node, &ctx).unwrap();
        assert_eq!((out.code, out.kind), (3, Some(ErrorKind::Limit)));
        assert!(out.stderr.starts_with("limit: "), "{}", out.stderr);
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "ab\n"
        );
        assert!(!dir.path().join("b.txt").exists());
        // Le quota vaut pour une requête : la suivante repart de zéro.
        let node = parse_input("echo cd > b.txt").unwrap();
        assert_eq!(execute(&node, &ctx).unwrap().code, 0);
    }
}

#[cfg(test)]
mod helper_tests {
    use super::*;
    use crate::parse::parse_input;
    use std::fs;

    fn make_ctx(resolver: Resolver, sensibles: crate::config::Sensibles, limits: Limits) -> Ctx {
        Ctx {
            resolver,
            sensibles,
            protected: Default::default(),
            limits,
            trusted: None,
        }
    }

    fn test_quota() -> Arc<DiskQuota> {
        Arc::new(DiskQuota::new(1024))
    }

    fn args(input: &str) -> Vec<Arg> {
        let node = parse_input(input).unwrap();
        let Node::Simple(cmd) = node else {
            panic!("expected Simple");
        };
        cmd.argv
    }

    #[test]
    fn collect_paths_passes_plain_args_and_expands_globs() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"").unwrap();
        fs::write(dir.path().join("b.txt"), b"").unwrap();
        fs::write(dir.path().join("c.rs"), b"").unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = make_ctx(resolver, Default::default(), Limits::default());
        let argv = args("cmd plain.txt *.txt");
        let paths = collect_paths(&ctx, &argv[1..]).unwrap();
        assert_eq!(paths.list, vec!["plain.txt", "a.txt", "b.txt"]);
    }

    /// D5.12 : l'erreur d'un parcours ne montre que le chemin relatif.
    #[test]
    fn walk_error_never_shows_the_host_path() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = make_ctx(
            Resolver::new(dir.path()).unwrap(),
            Default::default(),
            Limits::default(),
        );
        let io = |kind| ignore::Error::Io(std::io::Error::from(kind));
        let err = ignore::Error::WithDepth {
            depth: 2,
            err: Box::new(ignore::Error::WithPath {
                path: ctx.resolver.root().join("src/locked"),
                err: Box::new(io(std::io::ErrorKind::PermissionDenied)),
            }),
        };
        assert_eq!(
            super::walk_error(&ctx, "src", &err),
            "src/locked: permission denied"
        );
        let err = ignore::Error::Loop {
            ancestor: ctx.resolver.root().join("a"),
            child: ctx.resolver.root().join("a/b"),
        };
        assert_eq!(
            super::walk_error(&ctx, ".", &err),
            "a/b: symbolic link loop"
        );
        // Un chemin hors du root n'est jamais affiché.
        let err = ignore::Error::WithPath {
            path: "/ailleurs/x".into(),
            err: Box::new(io(std::io::ErrorKind::NotFound)),
        };
        assert_eq!(
            super::walk_error(&ctx, "src", &err),
            "src: entity not found"
        );
    }

    #[test]
    fn collect_paths_denies_glob_overflow() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..5 {
            fs::write(dir.path().join(format!("f{n}.txt")), b"").unwrap();
        }
        let resolver = Resolver::new(dir.path()).unwrap();
        let limits = Limits {
            max_glob_matches: 3,
            ..Limits::default()
        };
        let ctx = make_ctx(resolver, Default::default(), limits);
        let argv = args("cmd *.txt");
        assert!(matches!(
            collect_paths(&ctx, &argv[1..]),
            Err(ExecError::Limit(_))
        ));
    }

    #[test]
    fn read_bounded_reads_regular_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"data").unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = make_ctx(resolver, Default::default(), Limits::default());
        assert_eq!(read_bounded(&ctx, "a.txt").unwrap(), b"data");
    }

    #[test]
    fn read_bounded_rejects_dir_missing_oversize_escape_sensitive() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("big.bin"), vec![0u8; 2048]).unwrap();
        fs::write(dir.path().join(".env"), b"X=1").unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let sensibles = crate::config::Sensibles::new(&["*.env"]).unwrap();
        let limits = Limits {
            max_read_bytes: 1024,
            ..Limits::default()
        };
        let ctx = make_ctx(resolver, sensibles, limits);
        assert!(matches!(
            read_bounded(&ctx, "sub"),
            Err(ExecError::Fail(m)) if m.contains("not a regular file")
        ));
        assert!(matches!(
            read_bounded(&ctx, "missing.txt"),
            Err(ExecError::Fail(_))
        ));
        assert!(matches!(
            read_bounded(&ctx, "big.bin"),
            Err(ExecError::Limit(_))
        ));
        assert!(matches!(
            read_bounded(&ctx, "../escape.txt"),
            Err(ExecError::Denied(_))
        ));
        assert!(matches!(
            read_bounded(&ctx, ".env"),
            Err(ExecError::Denied(_))
        ));
    }

    #[test]
    fn write_file_writes_appends_and_enforces_rules() {
        let dir = tempfile::tempdir().unwrap();
        let resolver = Resolver::new(dir.path()).unwrap();
        let ctx = make_ctx(resolver.clone(), Default::default(), Limits::default());
        write_file(&ctx, "out.txt", b"hello ", false, &test_quota()).unwrap();
        write_file(&ctx, "out.txt", b"world", true, &test_quota()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("out.txt")).unwrap(),
            "hello world"
        );
        assert!(matches!(
            write_file(&ctx, "../evil.txt", b"x", false, &test_quota()),
            Err(ExecError::Denied(_))
        ));
        assert!(!dir.path().parent().unwrap().join("evil.txt").exists());
        let sensibles = crate::config::Sensibles::new(&["*.env"]).unwrap();
        let ctx = make_ctx(resolver.clone(), sensibles, Limits::default());
        assert!(matches!(
            write_file(&ctx, ".env", b"x", false, &test_quota()),
            Err(ExecError::Denied(_))
        ));
        assert!(!dir.path().join(".env").exists());
        let ctx = make_ctx(resolver.clone(), Default::default(), Limits::default());
        assert!(matches!(
            write_file(&ctx, "big.txt", b"too long", false, &DiskQuota::new(3)),
            Err(ExecError::Limit(_))
        ));
        assert!(!dir.path().join("big.txt").exists());
    }

    #[test]
    fn limits_defaults_are_sane() {
        let l = Limits::default();
        assert!(l.max_output_bytes > 0);
        assert!(l.max_read_bytes > 0);
        assert!(l.max_request_write_bytes > 0);
        assert!(l.max_glob_matches > 0);
        assert!(l.max_ls_entries > 0);
        assert!(l.max_grep_files > 0);
        assert!(l.max_grep_matches > 0);
        assert!(l.max_grep_globs > 0);
        assert!(l.max_grep_patterns > 0);
        assert!(l.max_stream_lines > 0);
        assert!(l.max_json_depth > 0);
        assert!(l.max_http_body_bytes > 0);
        assert!(l.max_http_response_bytes > 0);
        assert!(l.max_http_redirects > 0);
        assert!(l.http_timeout_secs > 0);
    }
}
