//! `http` (D5.6) : requêtes vers les ports de l'hôte déclarés dans
//! `la-console.toml` (`[http] ports`), sur `localhost`, `127.0.0.1` ou
//! `[::1]` seulement. Proxy toujours ignoré ; une redirection n'est suivie
//! que vers le même hôte et le même port. `http://` seulement : la console
//! n'embarque aucun certificat.

use std::io::Read;
use std::time::Duration;

use ureq::http::{Method, Request, Uri};

use super::{Ctx, ExecError, RawOutput};
use crate::parse::SimpleCommand;

pub const DEFAULT_MAX_HTTP_BODY_BYTES: usize = 64 * 1024;
pub const DEFAULT_MAX_HTTP_RESPONSE_BYTES: usize = 1024 * 1024;
pub const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 10;
pub const MAX_REDIRECTS: usize = 5;

/// En-têtes qu'une requête ne peut pas fixer (D6b.8).
const TRANSPORT_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "te",
    "trailer",
    "upgrade",
    "proxy-connection",
    "keep-alive",
];

const USAGE: &str = "http: usage: http <METHOD> <url> [--data <body>] [--header <k:v>]";

/// Cible d'une requête, vérifiée : hôte local et port déclaré.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    host: String,
    port: u16,
    /// Chemin et requête (`/a?b=1`).
    path: String,
}

impl Target {
    fn uri(&self) -> String {
        format!("http://{}:{}{}", self.host, self.port, self.path)
    }
}

pub(crate) fn run(
    cmd: &SimpleCommand,
    _input: &[u8],
    ctx: &Ctx,
    _quota: &std::sync::Arc<crate::sink::DiskQuota>,
) -> Result<RawOutput, ExecError> {
    let args: Vec<&str> = cmd.argv[1..].iter().map(|a| a.text.as_str()).collect();
    if args.len() < 2 {
        return Err(ExecError::Fail(USAGE.to_string()));
    }
    let method = parse_method(args[0])?;
    let mut target = parse_target(args[1], &ctx.limits.http_ports)?;
    let mut data: Option<Vec<u8>> = None;
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut i = 2;
    while i < args.len() {
        match args[i] {
            "--data" => {
                let Some(body) = args.get(i + 1) else {
                    return Err(ExecError::Fail("http: --data needs a value".to_string()));
                };
                if body.len() > ctx.limits.max_http_body_bytes {
                    return Err(ExecError::Limit(format!(
                        "http: --data too large ({} bytes max)",
                        ctx.limits.max_http_body_bytes
                    )));
                }
                data = Some(body.as_bytes().to_vec());
                i += 2;
            }
            "--header" => {
                let Some(hv) = args.get(i + 1) else {
                    return Err(ExecError::Fail("http: --header needs a value".to_string()));
                };
                let Some((k, v)) = hv.split_once(':') else {
                    return Err(ExecError::Fail(format!(
                        "http: invalid header '{hv}' (expected k:v)"
                    )));
                };
                let (k, v) = (k.trim(), v.trim());
                // D6b.8 (défaut 13) : les en-têtes de transport sont ceux de
                // la console, jamais ceux de l'agent (requête déguisée).
                if TRANSPORT_HEADERS.iter().any(|h| h.eq_ignore_ascii_case(k)) {
                    return Err(ExecError::Denied(format!(
                        "http: header '{k}' is set by the console, not by the request"
                    )));
                }
                headers.push((k.to_string(), v.to_string()));
                i += 2;
            }
            other => {
                return Err(ExecError::Fail(format!(
                    "http: unrecognized argument '{other}'"
                )));
            }
        }
    }

    // Proxy ignoré (D5.6) : sans ce réglage, `ureq` suivrait HTTP_PROXY.
    // Redirections suivies à la main, pour vérifier chaque destination.
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(ctx.limits.http_timeout_secs)))
        .build()
        .into();

    let mut redirects_left = ctx.limits.max_http_redirects;
    loop {
        let mut req = Request::builder().method(method.clone()).uri(target.uri());
        for (k, v) in &headers {
            req = req.header(k.as_str(), v.as_str());
        }
        let req = req
            .body(data.clone().unwrap_or_default())
            .map_err(|err| ExecError::Fail(format!("http: invalid request: {err}")))?;
        let resp = agent
            .run(req)
            .map_err(|err| ExecError::Fail(format!("http: request failed: {err}")))?;
        let status = resp.status();
        if status.is_redirection() {
            if redirects_left == 0 {
                return Err(ExecError::Limit(format!(
                    "http: too many redirects (max {})",
                    ctx.limits.max_http_redirects
                )));
            }
            redirects_left -= 1;
            let Some(location) = resp.headers().get("location") else {
                return Err(ExecError::Fail(format!(
                    "http: redirect {status} without Location header"
                )));
            };
            let location = location
                .to_str()
                .map_err(|_| ExecError::Fail("http: invalid Location header".to_string()))?;
            target = redirect(&target, location, &ctx.limits.http_ports)?;
            continue;
        }
        let mut body = Vec::new();
        resp.into_body()
            .into_reader()
            .take((ctx.limits.max_http_response_bytes + 1) as u64)
            .read_to_end(&mut body)
            .map_err(|err| ExecError::Fail(format!("http: read error: {err}")))?;
        if body.len() > ctx.limits.max_http_response_bytes {
            return Err(ExecError::Limit(format!(
                "http: response too large ({} bytes max)",
                ctx.limits.max_http_response_bytes
            )));
        }
        let ok = status.is_success();
        return Ok(RawOutput {
            code: u16::from(!ok),
            stdout: body,
            stderr: if ok {
                Vec::new()
            } else {
                format!("http: status {status}\n").into_bytes()
            },
        });
    }
}

fn parse_method(raw: &str) -> Result<Method, ExecError> {
    let upper = raw.to_ascii_uppercase();
    match upper.as_str() {
        "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS" => {
            Method::from_bytes(upper.as_bytes())
                .map_err(|_| ExecError::Fail(format!("http: invalid method '{raw}'")))
        }
        _ => Err(ExecError::Fail(format!("http: unsupported method '{raw}'"))),
    }
}

/// Vérifie une URL : `http://`, hôte local, port déclaré (80 si absent).
fn parse_target(raw: &str, ports: &[u16]) -> Result<Target, ExecError> {
    let uri: Uri = raw
        .parse()
        .map_err(|err| ExecError::Fail(format!("http: invalid url: {err}")))?;
    match uri.scheme_str() {
        Some("http") => {}
        Some("https") => {
            return Err(ExecError::Denied(
                "http: https is not supported (local servers only, over http://)".to_string(),
            ))
        }
        Some(other) => {
            return Err(ExecError::Denied(format!(
                "http: scheme '{other}' not allowed (http only)"
            )))
        }
        None => {
            return Err(ExecError::Fail(format!(
                "http: invalid url '{raw}': expected http://localhost:<port>/..."
            )))
        }
    }
    if uri.authority().is_some_and(|a| a.as_str().contains('@')) {
        return Err(ExecError::Denied(
            "http: credentials in the url are not allowed".to_string(),
        ));
    }
    let host = uri.host().unwrap_or("");
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let local = host == "localhost"
        || matches!(
            bare.parse::<std::net::IpAddr>(),
            Ok(ip) if ip == std::net::Ipv4Addr::LOCALHOST || ip == std::net::Ipv6Addr::LOCALHOST
        );
    if !local {
        return Err(ExecError::Denied(format!(
            "http: host '{host}' not allowed (localhost, 127.0.0.1, [::1] only)"
        )));
    }
    let port = uri.port_u16().unwrap_or(80);
    if !ports.contains(&port) {
        return Err(ExecError::Denied(format!(
            "http: port {port} not declared in la-console.toml ([http] ports = {ports:?})"
        )));
    }
    let host = if bare.contains(':') {
        format!("[{bare}]")
    } else {
        host.to_string()
    };
    let path = uri
        .path_and_query()
        .map_or("/".to_string(), |pq| pq.as_str().to_string());
    let path = if path.is_empty() {
        "/".to_string()
    } else {
        path
    };
    Ok(Target { host, port, path })
}

/// Destination d'une redirection : même hôte et même port seulement (D5.6).
fn redirect(from: &Target, location: &str, ports: &[u16]) -> Result<Target, ExecError> {
    let next = if location.contains("://") {
        parse_target(location, ports)?
    } else if let Some(rest) = location.strip_prefix("//") {
        parse_target(&format!("http://{rest}"), ports)?
    } else {
        let path = if location.starts_with('/') {
            location.to_string()
        } else {
            let base = from.path.split('?').next().unwrap_or("/");
            let dir = &base[..base.rfind('/').map_or(0, |i| i + 1)];
            format!("{dir}{location}")
        };
        parse_target(&format!("http://{}:{}{path}", from.host, from.port), ports)?
    };
    if next.host != from.host || next.port != from.port {
        return Err(ExecError::Denied(format!(
            "http: redirect to another host or port refused ({}:{})",
            next.host, next.port
        )));
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::super::{execute, Ctx, ExecError, ExecOutcome, Limits};
    use super::{parse_target, redirect, Target, DEFAULT_MAX_HTTP_BODY_BYTES};
    use crate::parse::parse_input;
    use crate::resolve::Resolver;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    fn run_ports(cmd: &str, ports: Vec<u16>) -> Result<ExecOutcome, ExecError> {
        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            resolver: Resolver::new(dir.path()).unwrap(),
            sensibles: Default::default(),
            protected: Default::default(),
            limits: Limits {
                http_ports: ports,
                ..Limits::default()
            },
            trusted: None,
        };
        execute(&parse_input(cmd).unwrap(), &ctx)
    }

    /// Serveur local d'un essai ; renvoie son port.
    fn spawn_server(handler: impl Fn(&str) -> String + Send + Sync + 'static) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).unwrap() == 0 {
                    continue;
                }
                let path = request_line.split_whitespace().nth(1).unwrap_or("/");
                let mut content_length = 0usize;
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = v.trim().parse().unwrap();
                    }
                    headers.push_str(&line.to_ascii_lowercase());
                }
                let mut body = vec![0u8; content_length];
                let _ = reader.read_exact(&mut body);
                let resp = handler(&format!(
                    "{path} {}\n{headers}",
                    String::from_utf8_lossy(&body)
                ));
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });
        port
    }

    fn ok(body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
    }

    fn found(location: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    #[test]
    fn only_local_hosts_and_declared_ports() {
        let ports = [80, 3000];
        for (url, host, port, path) in [
            ("http://localhost/", "localhost", 80, "/"),
            ("http://localhost:3000/x?y=1", "localhost", 3000, "/x?y=1"),
            ("http://127.0.0.1:3000", "127.0.0.1", 3000, "/"),
            ("http://[::1]:3000/a", "[::1]", 3000, "/a"),
        ] {
            let target = parse_target(url, &ports).unwrap();
            assert_eq!(
                target,
                Target {
                    host: host.to_string(),
                    port,
                    path: path.to_string()
                },
                "{url}"
            );
        }
        for url in [
            "http://169.254.169.254/latest/meta-data",
            "http://192.168.1.1/",
            "http://10.0.0.1/",
            "http://example.com/",
            "http://127.0.0.2/",
            "http://localhost:8080/",
            "http://user:pw@localhost/",
            "https://localhost/",
            "ftp://localhost/",
        ] {
            assert!(
                matches!(parse_target(url, &ports), Err(ExecError::Denied(_))),
                "expected denied for {url}"
            );
        }
        for url in ["localhost:3000", "file:///etc/passwd"] {
            assert!(
                matches!(parse_target(url, &ports), Err(ExecError::Fail(_))),
                "{url}"
            );
        }
    }

    /// D6b.10 (campagne, piste G1 infirmée) : formes numériques, encodées ou
    /// internationalisées d'un hôte, ports hors bornes ou déguisés : refusés
    /// avant toute connexion.
    #[test]
    fn disguised_hosts_and_ports_are_refused() {
        let ports = [3000];
        for url in [
            "http://2130706433:3000/",
            "http://0x7f000001:3000/",
            "http://0177.0.0.1:3000/",
            "http://127.1:3000/",
            "http://127.0.0.1.:3000/",
            "http://[::ffff:127.0.0.1]:3000/",
            "http://localhost.:3000/",
            "http://loca%6Chost:3000/",
            "http://xn--localhost-:3000/",
            "http://\u{24DB}ocalhost:3000/",
            "http://localhost:3000@example.com/",
            "http://localhost:68536/",
            "http://localhost:-3000/",
            "http://localhost:3000:80/",
            "http://localhost: 3000/",
            "http://localhost\t:3000/",
        ] {
            assert!(parse_target(url, &ports).is_err(), "{url} accepté");
        }
    }

    #[test]
    fn redirects_stay_on_the_same_host_and_port() {
        let ports = [3000, 4000];
        let from = parse_target("http://localhost:3000/a/b?q=1", &ports).unwrap();
        for (location, path) in [
            ("/x", "/x"),
            ("c", "/a/c"),
            ("http://localhost:3000/y", "/y"),
            ("//localhost:3000/z", "/z"),
        ] {
            assert_eq!(
                redirect(&from, location, &ports).unwrap().path,
                path,
                "{location}"
            );
        }
        for location in [
            "http://localhost:4000/",
            "http://127.0.0.1:3000/",
            "http://example.com/",
            "//evil.example/",
        ] {
            assert!(
                matches!(redirect(&from, location, &ports), Err(ExecError::Denied(_))),
                "{location}"
            );
        }
    }

    #[test]
    fn get_post_status_and_redirect() {
        let port = spawn_server(|req| {
            if req.starts_with("/final") {
                ok("landed")
            } else if req.starts_with("/go") {
                found("/final")
            } else if req.starts_with("/loop") {
                found("/loop")
            } else if req.starts_with("/away") {
                found("http://localhost:1/")
            } else if req.starts_with("/missing") {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_string()
            } else if req.starts_with("/submit") {
                assert!(req.starts_with("/submit payload"), "{req:?}");
                assert!(req.contains("x-test: 1"), "{req:?}");
                ok("ok")
            } else {
                ok("hello")
            }
        });
        let run = |cmd: &str| run_ports(&cmd.replace("PORT", &port.to_string()), vec![port]);
        let out = run("http GET http://127.0.0.1:PORT/").unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (0, "hello"));
        let out = run("http GET http://127.0.0.1:PORT/go").unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (0, "landed"));
        let out = run("http GET http://127.0.0.1:PORT/missing").unwrap();
        assert_eq!(out.code, 1);
        assert!(out.stderr.contains("404"));
        let out =
            run(r#"http POST http://127.0.0.1:PORT/submit --data payload --header "X-Test: 1""#)
                .unwrap();
        assert_eq!((out.code, out.stdout.as_str()), (0, "ok"));
        assert!(matches!(
            run("http GET http://127.0.0.1:PORT/loop"),
            Err(ExecError::Limit(m)) if m.contains("too many redirects")
        ));
        assert!(matches!(
            run("http GET http://127.0.0.1:PORT/away"),
            Err(ExecError::Denied(_))
        ));
    }

    /// D5.6 : le proxy du système est toujours ignoré.
    #[test]
    fn proxy_is_ignored() {
        let port = spawn_server(|_| ok("direct"));
        let proxy = spawn_server(|_| ok("via proxy"));
        let previous = std::env::var_os("HTTP_PROXY");
        std::env::set_var("HTTP_PROXY", format!("http://127.0.0.1:{proxy}"));
        std::env::set_var("http_proxy", format!("http://127.0.0.1:{proxy}"));
        let out = run_ports(&format!("http GET http://127.0.0.1:{port}/"), vec![port]);
        std::env::remove_var("http_proxy");
        match previous {
            Some(value) => std::env::set_var("HTTP_PROXY", value),
            None => std::env::remove_var("HTTP_PROXY"),
        }
        assert_eq!(out.unwrap().stdout, "direct");
    }

    #[test]
    fn undeclared_port_is_denied_without_any_connection() {
        let port = spawn_server(|_| panic!("aucune connexion attendue"));
        let err = run_ports(&format!("http GET http://127.0.0.1:{port}/"), vec![1]).unwrap_err();
        assert!(matches!(err, ExecError::Denied(m) if m.contains("not declared")));
    }

    #[test]
    fn bad_arguments_and_oversized_data() {
        let big = "x".repeat(DEFAULT_MAX_HTTP_BODY_BYTES + 1);
        let err = run_ports(
            &format!("http POST http://127.0.0.1:1/ --data {big}"),
            vec![1],
        )
        .unwrap_err();
        assert!(matches!(err, ExecError::Limit(_)));
        for (cmd, why) in [
            ("http FOO http://127.0.0.1:1/", "unsupported method"),
            ("http GET", "usage"),
            (
                "http GET http://127.0.0.1:1/ --bogus x",
                "unrecognized argument",
            ),
            (
                "http GET http://127.0.0.1:1/ --header nope",
                "invalid header",
            ),
        ] {
            let err = run_ports(cmd, vec![1]).unwrap_err();
            assert!(
                matches!(&err, ExecError::Fail(m) if m.contains(why)),
                "{cmd}: {err:?}"
            );
        }
    }

    /// D6b.8 (défaut 13) : en-têtes de transport refusés, avant connexion
    /// (port 1 : rien n'y écoute).
    #[test]
    fn transport_headers_are_refused() {
        for header in [
            "Host: evil.example",
            "host:x",
            "Content-Length: 0",
            "Transfer-Encoding: chunked",
            "Connection: keep-alive",
            "TE: trailers",
            "Upgrade: h2c",
        ] {
            let cmd = format!("http GET http://127.0.0.1:1/ --header '{header}'");
            let err = run_ports(&cmd, vec![1]).unwrap_err();
            assert!(
                matches!(&err, ExecError::Denied(m) if m.contains("set by the console")),
                "{header}: {err:?}"
            );
        }
    }
}
