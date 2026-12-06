use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;

use crate::commands::{check_available, execute, Ctx, ErrorKind, Limits};
use crate::resolve::Resolver;

#[derive(Debug, Deserialize)]
pub struct Request {
    pub op: String,
    pub cmd: String,
}

#[derive(Debug, Serialize)]
pub struct Response {
    pub ok: bool,
    pub code: u16,
    /// Structured error classification, present only on failure so successful
    /// responses keep the exact v1 contract.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ErrorKind>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

pub struct Options {
    pub timeout_secs: u64,
    pub max_output_bytes: Option<usize>,
    /// Liste des fichiers sensibles, issue de `la-console.toml`.
    pub sensibles: crate::config::Sensibles,
    /// Zones protégées en écriture (D4.4).
    pub protected: crate::protected::Protected,
    /// Quota d'écriture d'une requête (D4.6).
    pub max_request_write_bytes: u64,
    /// Formats de secrets masqués dans toutes les réponses (D1.9).
    pub secret_formats: crate::mask::SecretFormats,
    /// Ports joignables par `http` (D5.6) ; vide : `http` indisponible.
    pub http_ports: Vec<u16>,
    /// Session `trusted` v2 (phase 2) ; `None` : `trusted` indisponible.
    pub container: Option<Arc<crate::container::session::Session>>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            timeout_secs: crate::commands::DEFAULT_COMMAND_TIMEOUT_SECS,
            max_output_bytes: None,
            sensibles: crate::config::Sensibles::none(),
            protected: crate::protected::Protected::default(),
            max_request_write_bytes: crate::commands::DEFAULT_MAX_REQUEST_WRITE_BYTES,
            secret_formats: crate::mask::SecretFormats::none(),
            http_ports: Vec::new(),
            container: None,
        }
    }
}

pub fn run<R: BufRead, W: Write>(
    root: &Path,
    opts: &Options,
    mut input: R,
    mut output: W,
) -> std::io::Result<()> {
    let resolver = Resolver::new(root)
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidInput, err.to_string()))?;
    let sensibles = opts.sensibles.clone();
    let limits = Limits {
        command_timeout_secs: opts.timeout_secs,
        max_output_bytes: opts
            .max_output_bytes
            .unwrap_or(crate::sink::DEFAULT_MAX_OUTPUT_BYTES),
        max_request_write_bytes: opts.max_request_write_bytes,
        http_ports: opts.http_ports.clone(),
        ..Limits::default()
    };
    let ctx = Ctx {
        resolver,
        sensibles,
        protected: opts.protected.clone(),
        limits,
        trusted: opts.container.clone(),
    };
    // D5.12 : formes du root sur l'hôte, la plus longue d'abord.
    let mut roots: Vec<String> = vec![ctx.resolver.root().display().to_string()];
    if root.is_absolute() {
        roots.push(root.display().to_string());
    }
    roots.sort_by_key(|root| std::cmp::Reverse(root.len()));
    roots.dedup();
    let mut host_paths: Vec<(String, &str)> = Vec::new();
    if let Some(dir) = opts.container.as_ref().and_then(|s| s.config_dir()) {
        host_paths.push((dir.display().to_string(), "<config>"));
        if let Ok(canonical) = std::fs::canonicalize(dir) {
            host_paths.push((canonical.display().to_string(), "<config>"));
        }
    }
    for var in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(var).filter(|h| !h.is_empty()) {
            host_paths.push((std::path::PathBuf::from(home).display().to_string(), "~"));
        }
    }
    host_paths.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
    host_paths.dedup();
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        // Une requête non UTF-8 reçoit une réponse d'erreur ; elle n'arrête
        // jamais la console.
        let mut response = match std::str::from_utf8(&line) {
            Ok(text) => handle_line(text, &ctx, &roots),
            Err(_) => denied("request is not valid UTF-8".to_string()),
        };
        hide_root(&mut response.stderr, &roots);
        hide_host_paths(&mut response.stderr, &host_paths);
        // Masquage par format (D1.9), sur la réponse complète : sortie
        // normale et messages d'erreur.
        mask_response(&mut response, &opts.secret_formats);
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
}

/// Filet de D5.12 : aucun message ne montre le chemin du root sur l'hôte.
/// Chaque erreur est déjà écrite avec des chemins relatifs ; si une
/// bibliothèque en glisse un absolu, le root y devient `/`, comme le voit
/// l'agent (`pwd`). Seul stderr est concerné : stdout est le contenu des
/// fichiers, rendu tel quel.
fn hide_root(text: &mut String, roots: &[String]) {
    for root in roots {
        replace_path(text, root, "/");
    }
}

/// D6b.8 (défaut 10) : un chemin de l'hôte sous le root, tapé par l'agent,
/// devient le même chemin vu de l'agent (`/` est le root, D5.26) avant
/// l'analyse : les commandes qui citent leurs opérandes (`find`, `wc`,
/// `grep`, `ls`) ne montrent jamais le chemin de l'hôte.
fn agent_view(mut cmd: String, roots: &[String]) -> String {
    hide_root(&mut cmd, roots);
    cmd
}

/// D6b.9 : autres chemins de l'hôte qu'un message d'erreur peut citer
/// (moteur, approbations) : dossier de configuration de la console, puis
/// dossier personnel. Le root est masqué avant, par [`hide_root`].
fn hide_host_paths(text: &mut String, paths: &[(String, &str)]) {
    for (path, label) in paths {
        replace_path(text, path, label);
    }
}

/// Remplace `path` par `label` là où il forme un chemin entier : `/repo`
/// ne touche ni `/repository` ni `/repo.bak`, mais une phrase peut finir par
/// `/repo.`. Remplacé par `/`, le séparateur qui suit est absorbé.
fn replace_path(text: &mut String, path: &str, label: &str) {
    if path.len() < 2 || !text.contains(path) {
        return;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(path) {
        let after = &rest[at + path.len()..];
        let mut next = after.chars();
        let boundary = match next.next() {
            None => true,
            Some('.') => !next.next().is_some_and(char::is_alphanumeric),
            Some(c) => !(c.is_alphanumeric() || matches!(c, '_' | '-')),
        };
        out.push_str(&rest[..at]);
        if boundary {
            out.push_str(label);
            rest = if label == "/" {
                after.strip_prefix(['/', '\\']).unwrap_or(after)
            } else {
                after
            };
        } else {
            out.push_str(path);
            rest = after;
        }
    }
    out.push_str(rest);
    *text = out;
}

fn mask_response(response: &mut Response, formats: &crate::mask::SecretFormats) {
    for text in [&mut response.stdout, &mut response.stderr] {
        if let std::borrow::Cow::Owned(masked) = formats.mask(text) {
            *text = masked;
        }
    }
}

fn error_response(kind: ErrorKind, message: String) -> Response {
    let prefix = kind.prefix();
    Response {
        ok: false,
        code: kind.code(),
        kind: Some(kind),
        stdout: String::new(),
        stderr: format!("{prefix}: {message}"),
        truncated: false,
    }
}

fn denied(message: String) -> Response {
    error_response(ErrorKind::Denied, message)
}

/// `roots` : formes du root sur l'hôte, la plus longue d'abord.
fn handle_line(line: &str, ctx: &Ctx, roots: &[String]) -> Response {
    // D4.7, D6b.3 : après qu'une commande `writes = true` a touché une zone,
    // plus rien n'est lu ni écrit jusqu'à ce que l'humain lève le verrou.
    if let Some(reason) = ctx.trusted.as_ref().and_then(|session| session.locked()) {
        return denied(format!(
            "console verrouillée ({reason}) : l'humain doit vérifier le dépôt, puis \
             lancer `{}`",
            crate::container::session::UNLOCK
        ));
    }
    match serde_json::from_str::<Request>(line) {
        Ok(req) if req.op == "exec" => match crate::parse::parse_input(&agent_view(req.cmd, roots))
        {
            Err(err) => denied(err.to_string()),
            Ok(node) => {
                match check_available(&node, &ctx.limits).and_then(|()| execute(&node, ctx)) {
                    Ok(outcome) => Response {
                        ok: outcome.code == 0,
                        code: outcome.code,
                        kind: match outcome.code {
                            0 => None,
                            _ => Some(outcome.kind.unwrap_or(ErrorKind::Fail)),
                        },
                        stdout: outcome.stdout,
                        stderr: outcome.stderr,
                        truncated: outcome.truncated,
                    },
                    Err(err) => error_response(err.kind(), err.to_string()),
                }
            }
        },
        Ok(_) => denied("unknown op".to_string()),
        Err(_) => denied("invalid JSON request".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_console_refuses_every_request() {
        let dir = tempfile::tempdir().unwrap();
        let config = crate::config::Config::parse(crate::config::DEFAULT_CONFIG).unwrap();
        let session = Arc::new(crate::container::session::Session::load(
            dir.path(),
            &config,
            crate::container::engine::Engine::new("/nonexistent/docker"),
            Ok(crate::container::approval::Store::at(
                dir.path().join("cfg"),
            )),
            1024,
        ));
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits::default(),
            trusted: Some(session.clone()),
        };
        let line = r#"{"op":"exec","cmd":"echo ok"}"#;
        assert!(handle_line(line, &ctx, &[]).ok);
        session.lock("trusted fix : créée : web/.git".to_string());
        session.lock("seconde raison ignorée".to_string());
        for line in [line, r#"{"op":"exec","cmd":"ls"}"#, "pas du json"] {
            let resp = handle_line(line, &ctx, &[]);
            assert_eq!(resp.kind, Some(ErrorKind::Denied));
            assert!(
                resp.stderr.contains("console verrouillée"),
                "{}",
                resp.stderr
            );
            assert!(resp.stderr.contains("créée : web/.git"), "{}", resp.stderr);
            assert!(resp.stderr.contains("la-console unlock"), "{}", resp.stderr);
        }
        // D6b.3 : le verrou survit au redémarrage de la console.
        let restarted = crate::container::session::Session::load(
            dir.path(),
            &config,
            crate::container::engine::Engine::new("/nonexistent/docker"),
            Ok(crate::container::approval::Store::at(
                dir.path().join("cfg"),
            )),
            1024,
        );
        let reason = restarted.locked().expect("verrou relu");
        assert!(reason.contains("créée : web/.git"), "{reason}");
    }

    #[test]
    fn exit_kind_is_serialized() {
        let json = serde_json::to_string(&ErrorKind::Exit).unwrap();
        assert_eq!(json, "\"exit\"");
    }

    #[test]
    fn host_root_never_shows_in_a_message() {
        let roots = ["/private/var/x/repo".to_string(), "/var/x/repo".to_string()];
        let hide = |text: &str| {
            let mut text = text.to_string();
            hide_root(&mut text, &roots);
            text
        };
        assert_eq!(
            hide("fail: `/private/var/x/repo/src/a`: e"),
            "fail: `/src/a`: e"
        );
        assert_eq!(hide("a /var/x/repo/w.txt b"), "a /w.txt b");
        assert_eq!(hide("root: /var/x/repo."), "root: /.");
        assert_eq!(hide("/var/x/repo"), "/");
        assert_eq!(hide("/var/x/repository/a"), "/var/x/repository/a");
        assert_eq!(hide("/var/x/repo.bak/a"), "/var/x/repo.bak/a");
        assert_eq!(hide("rien"), "rien");
        let paths = [
            (
                "/Users/u/Library/Application Support/la-console".to_string(),
                "<config>",
            ),
            ("/Users/u".to_string(), "~"),
        ];
        let mut text = "denied: invalid mount: /Users/u/Library/Application Support/\
                        la-console/mounts/empty-file ; /Users/u/x ; /Users/uv"
            .to_string();
        hide_host_paths(&mut text, &paths);
        assert_eq!(
            text,
            "denied: invalid mount: <config>/mounts/empty-file ; ~/x ; /Users/uv"
        );
    }
}
