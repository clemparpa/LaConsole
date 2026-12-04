// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};

struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<std::process::ChildStdout>,
}

impl Session {
    fn spawn(root: &std::path::Path) -> Self {
        let mut child = common::console_command(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn send(&mut self, cmd: &str) -> serde_json::Value {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(
            stdin,
            r#"{{"op": "exec", "cmd": {}}}"#,
            serde_json::to_string(cmd).unwrap()
        )
        .unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

#[test]
fn e2e_cat_reads_file_within_root() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("hello.txt"), "hello\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat hello.txt");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(resp["stdout"], "hello\n");
    assert_eq!(resp["stderr"], "");
    assert_eq!(resp["truncated"], false);
}

#[test]
fn e2e_cat_denies_path_escape() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat ../../etc/passwd");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert!(resp["stderr"].as_str().unwrap().starts_with("denied:"));
}

#[test]
fn e2e_cat_missing_file_returns_code_1() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat nope.txt");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 1);
    assert!(resp["stderr"].as_str().unwrap().contains("nope.txt"));
}

#[test]
fn e2e_unknown_command_is_denied() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("shred -u a");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert!(resp["stderr"].as_str().unwrap().contains("unknown command"));
    // `rm -r` reste refusé (D4.3).
    let resp = session.send("rm -rf /");
    assert_eq!(resp["code"], 2);
    assert!(resp["stderr"].as_str().unwrap().contains("rm -r"));
}

#[test]
fn e2e_seq_chains_cat_commands() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "A").unwrap();
    std::fs::write(dir.path().join("b.txt"), "B").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat a.txt && cat b.txt");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "AB");
    let resp = session.send("cat missing.txt && cat b.txt");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 1);
    assert_eq!(resp["kind"], "fail");
    let resp = session.send("cat missing.txt ; cat b.txt");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "B");
    // D5.2 : un refus arrête la ligne, les sorties déjà produites restent.
    let resp = session.send("cat a.txt ; cat ../x ; cat b.txt");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");
    assert_eq!(resp["stdout"], "A");
}

#[test]
fn e2e_redirect_roundtrip_through_file_sink() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.txt"), "payload\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat in.txt > out.txt");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "");
    let resp = session.send("cat out.txt");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "payload\n");
}

#[test]
fn e2e_ls_lists_root_and_subdir() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("b.txt"), "").unwrap();
    std::fs::write(dir.path().join("a.txt"), "").unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/x.rs"), "").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("ls");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(resp["stdout"], "a.txt\nb.txt\nla-console.toml\nsrc\n");
    let resp = session.send("ls src");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "x.rs\n");
}

#[test]
fn e2e_ls_all_lists_hidden_and_ignored() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("keep.txt"), "").unwrap();
    std::fs::write(dir.path().join(".hidden"), "").unwrap();
    std::fs::write(dir.path().join("target.log"), "").unwrap();
    std::fs::write(dir.path().join(".gitignore"), "target.log\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("ls");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "keep.txt\nla-console.toml\n");
    let resp = session.send("ls --all");
    assert_eq!(resp["ok"], true);
    let stdout = resp["stdout"].as_str().unwrap();
    assert!(stdout.contains(".hidden"));
    assert!(stdout.contains("target.log"));
    assert!(stdout.contains("keep.txt"));
}

#[test]
fn e2e_ls_denies_escape_and_missing() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("ls ..");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert!(resp["stderr"].as_str().unwrap().starts_with("denied:"));
    // D5.26 : `/etc` désigne `etc` du repo, absent.
    let resp = session.send("ls /etc");
    assert_eq!(resp["code"], 1);
    assert!(resp["stderr"].as_str().unwrap().contains("/etc"));
    let resp = session.send("ls nope");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 1);
    assert!(resp["stderr"].as_str().unwrap().contains("nope"));
}

#[test]
fn e2e_echo_prints_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("echo hello la-console");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(resp["stdout"], "hello la-console\n");
    let resp = session.send("echo *.txt");
    assert_eq!(resp["stdout"], "*.txt\n");
}

#[test]
fn e2e_echo_redirect_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("echo payload > out.txt");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "");
    let resp = session.send("cat out.txt");
    assert_eq!(resp["stdout"], "payload\n");
    let resp = session.send("echo more >> out.txt");
    assert_eq!(resp["ok"], true);
    let resp = session.send("cat out.txt");
    assert_eq!(resp["stdout"], "payload\nmore\n");
}

#[test]
fn e2e_echo_redirect_escape_is_denied() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("echo x > ../evil.txt");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert!(resp["stderr"].as_str().unwrap().starts_with("denied:"));
    assert!(!dir.path().parent().unwrap().join("evil.txt").exists());
}

#[test]
fn e2e_grep_finds_matches_and_denies_escape() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "foo one\nbar\nfoo two\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("grep foo a.txt");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "foo one\nfoo two\n");
    let resp = session.send("grep zzz a.txt");
    assert_eq!(resp["code"], 1);
    let resp = session.send("grep foo ../outside.txt");
    assert_eq!(resp["code"], 2);
    assert!(resp["stderr"].as_str().unwrap().starts_with("denied:"));
}

#[test]
fn e2e_http_localhost_only() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nping")
                .unwrap();
            stream.flush().unwrap();
        }
    });
    let dir = tempfile::tempdir().unwrap();
    // Sans port déclaré, `http` est indisponible (D5.6).
    let mut session = Session::spawn(dir.path());
    let resp = session.send(&format!("http GET http://127.0.0.1:{port}/"));
    assert_eq!(resp["kind"], "denied", "{resp}");
    assert!(resp["stderr"].as_str().unwrap().contains("[http] ports"));
    drop(session);
    let config = la_console::config::DEFAULT_CONFIG.replacen(
        "\nports = []\n",
        &format!("\nports = [{port}]\n"),
        1,
    );
    assert!(config.contains(&format!("ports = [{port}]")));
    std::fs::write(dir.path().join(la_console::config::CONFIG_FILE), config).unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send(&format!("http GET http://127.0.0.1:{port}/"));
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(resp["stdout"], "ping");
    let resp = session.send("http GET http://169.254.169.254/latest/meta-data");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert!(resp["stderr"].as_str().unwrap().starts_with("denied:"));
    let resp = session.send("http GET http://example.com/");
    assert_eq!(resp["code"], 2);
    let resp = session.send("http GET http://127.0.0.1:1/");
    assert_eq!(resp["code"], 2);
}

#[test]
fn e2e_success_response_has_no_kind_field() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("hello.txt"), "hello\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat hello.txt");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert!(resp.get("kind").is_none());
}

#[test]
fn e2e_error_kind_denied_for_security_refusal() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat ../../etc/passwd");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");
    let resp = session.send("rm -rf /");
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");
}

#[test]
fn e2e_error_kind_limit_for_read_bound() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("big.bin"), vec![0u8; 1024 * 1024 + 1]).unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat big.bin");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 3);
    assert_eq!(resp["kind"], "limit");
}

#[test]
fn e2e_error_kind_fail_for_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat nope.txt");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 1);
    assert_eq!(resp["kind"], "fail");
}

#[test]
fn e2e_help_lists_every_command_with_all_its_syntaxes() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("help");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    let stdout = resp["stdout"].as_str().unwrap();
    for expected in [
        "cat [-n] <path...>",
        "echo <text>",
        "ls [path...]",
        "ls [path...] --all",
        "ls [-l] [-a] [path...]",
        "pwd",
        "find [path...] [-name P] [-iname P] [-path P] [-type f|d] [-maxdepth N] [-mindepth N] [--all]",
        "sed -n 'N[,M]p' <path...>",
        "grep <pattern> <path...>",
        "grep <pattern> <path...> --all",
        "sed s/<pat>/<repl>/[g] <path...>",
        "head [-n N|-N] [path...]",
        "tail [-n N|-N] [path...]",
        "wc [-l|-w|-c] [path...]",
        "sort [-r] [-n] [-u] [path...]",
        "uniq [-c] [path...]",
        "cut -d <sep> -f <n[,m...]> [path...]",
        "tr <from> <to> [path...]",
        "help",
    ] {
        assert!(
            stdout.contains(expected),
            "help output missing {expected:?}:\n{stdout}"
        );
    }
}

#[test]
fn e2e_help_specific_command_shows_only_its_syntaxes() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("help echo");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    let stdout = resp["stdout"].as_str().unwrap();
    assert!(stdout.contains("echo <text>"));
    assert!(!stdout.contains("> <path>"));
    assert!(!stdout.contains("cat <path...>"));
}

#[test]
fn e2e_help_unknown_command_is_a_fail() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("help nope");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 1);
    assert_eq!(resp["kind"], "fail");
}

#[test]
fn e2e_sed_print_mode_previews_without_touching_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "foo bar foo\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send(r#"sed "s/foo/baz/g" a.txt"#);
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert!(resp.get("kind").is_none());
    assert_eq!(resp["stdout"], "baz bar baz\n");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "foo bar foo\n"
    );
}

#[test]
fn e2e_sed_in_place_rewrites_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "foo\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send(r#"sed -i "s/foo/baz/g" a.txt"#);
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "baz\n"
    );
}

#[test]
fn e2e_sed_unsupported_forms_are_precise_fail_errors() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let cases = [
        (r#"sed "s/a/b/i" a.txt"#, "unsupported flag 'i'"),
        (r#"sed "2d" a.txt"#, "unsupported command '2'"),
        (r#"sed "s/a/b/;s/c/d/" a.txt"#, "multi-command"),
        (r#"sed -n "s/a/b/" a.txt"#, "with -n, only a line"),
        (r#"sed -E "s/a/b/" a.txt"#, "unsupported option '-E'"),
    ];
    for (cmd, expected) in cases {
        let resp = session.send(cmd);
        assert_eq!(resp["ok"], false, "{cmd}");
        assert_eq!(resp["code"], 1, "{cmd}");
        assert_eq!(resp["kind"], "fail", "{cmd}");
        assert!(
            resp["stderr"].as_str().unwrap().contains(expected),
            "{cmd}: stderr {:?} missing {expected:?}",
            resp["stderr"]
        );
    }
    // Path-less sed outside a stream position is now rejected at parse time.
    for cmd in ["sed", r#"sed "s/a/b/""#, r#"sed "s/a/b/" | grep x"#] {
        let resp = session.send(cmd);
        assert_eq!(resp["ok"], false, "{cmd}");
        assert_eq!(resp["code"], 2, "{cmd}");
        assert_eq!(resp["kind"], "denied", "{cmd}");
        assert!(
            resp["stderr"].as_str().unwrap().contains("usage"),
            "{cmd}: stderr {:?}",
            resp["stderr"]
        );
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt")).unwrap(),
        "x\n"
    );
}

#[test]
fn e2e_grep_flags_search_log() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("app.log"),
        "INFO start\nERROR disk full\nerror retry\nINFO ok\n",
    )
    .unwrap();
    let mut session = Session::spawn(dir.path());

    let resp = session.send("grep -i error app.log");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(
        resp["stdout"].as_str().unwrap(),
        "ERROR disk full\nerror retry\n"
    );

    let resp = session.send("grep -v INFO app.log");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(
        resp["stdout"].as_str().unwrap(),
        "ERROR disk full\nerror retry\n"
    );

    let resp = session.send("grep -c -i error app.log");
    assert_eq!(resp["stdout"].as_str().unwrap(), "2\n");

    let resp = session.send("grep -q -i error app.log");
    assert_eq!(resp["code"], 0);
    assert_eq!(resp["stdout"].as_str().unwrap(), "");

    let resp = session.send("grep -q nomatch app.log");
    assert_eq!(resp["code"], 1);
    assert_eq!(resp["stdout"].as_str().unwrap(), "");

    let resp = session.send("grep -C 1 ERROR app.log");
    assert_eq!(
        resp["stdout"].as_str().unwrap(),
        "INFO start\nERROR disk full\nerror retry\n"
    );
}

#[test]
fn e2e_grep_pipe_with_flags_and_o() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.txt"), "foo bar foo\nplain\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("cat in.txt | grep -o foo");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(resp["stdout"].as_str().unwrap(), "foo\nfoo\n");
    let resp = session.send("cat in.txt | grep -v plain");
    assert_eq!(resp["stdout"].as_str().unwrap(), "foo bar foo\n");
    let resp = session.send("grep -l foo in.txt nope.txt");
    assert_eq!(resp["stdout"].as_str().unwrap(), "in.txt\n");
    assert_eq!(resp["code"], 0);
}

#[test]
fn e2e_grep_refused_flags_are_fail_not_denied() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut session = Session::spawn(dir.path());
    for cmd in ["grep -P x a.txt", "grep --text x a.txt", "grep -z x a.txt"] {
        let resp = session.send(cmd);
        assert_eq!(resp["ok"], false, "{cmd}");
        assert_eq!(resp["code"], 1, "{cmd}");
        assert_eq!(resp["kind"], "fail", "{cmd}");
        assert!(
            resp["stderr"].as_str().unwrap().contains("not supported"),
            "{cmd}: {:?}",
            resp["stderr"]
        );
    }
    // path escape is still denied (kind=denied, code 2) even with flags
    let resp = session.send("grep -v x ../../etc/passwd");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");
}

#[test]
fn e2e_grep_file_patterns_and_exclude_from() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/a.rs"), "alpha\nbeta\n").unwrap();
    std::fs::write(dir.path().join("src/b.txt"), "alpha\n").unwrap();
    std::fs::write(dir.path().join("pats.txt"), "alpha\n\nbeta\n").unwrap();
    std::fs::write(dir.path().join("ex.txt"), "*.txt\n").unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("grep -f pats.txt src");
    assert_eq!(resp["ok"], true);
    assert_eq!(
        resp["stdout"],
        "src/a.rs:alpha\nsrc/a.rs:beta\nsrc/b.txt:alpha\n"
    );
    let resp = session.send("grep -f pats.txt --exclude-from=ex.txt src");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "src/a.rs:alpha\nsrc/a.rs:beta\n");
    // -f hors du root = denied
    let resp = session.send("grep -f ../pats.txt alpha src");
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");
}

#[test]
fn e2e_help_grep_lists_flags() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let resp = session.send("help grep");
    assert_eq!(resp["ok"], true);
    let stdout = resp["stdout"].as_str().unwrap();
    assert!(stdout.contains("grep [flags] <pattern> [path...]"));
    assert!(stdout.contains("-i -v -w -x -F -n -c -o -l -L -q -m N -B/-A/-C N"));
    assert!(stdout.contains("-H/-h"));
    assert!(stdout.contains("--all"));
}

#[test]
fn e2e_stream_filters_full_pipeline() {
    let dir = tempfile::tempdir().unwrap();
    let content: String = (1..=20).map(|i| format!("row{i:02}:val{i}\n")).collect();
    std::fs::write(dir.path().join("data.csv"), content).unwrap();
    std::fs::write(dir.path().join("log.txt"), "ERR\nOK\nERR\nERR\nOK\n").unwrap();
    let mut session = Session::spawn(dir.path());

    let resp = session.send("cat data.csv | head -n 2");
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "row01:val1\nrow02:val2\n");

    let resp = session.send("cat data.csv | tail -n 2");
    assert_eq!(resp["stdout"], "row19:val19\nrow20:val20\n");

    let resp = session.send("cat data.csv | wc -l");
    assert_eq!(resp["stdout"], "20\n");

    let resp = session.send("cat data.csv | sort -r | head -n 1");
    assert_eq!(resp["stdout"], "row20:val20\n");

    let resp = session.send("cat log.txt | sort | uniq -c");
    assert_eq!(resp["stdout"], "3 ERR\n2 OK\n");

    let resp = session.send("cat data.csv | cut -d: -f 1 | head -n 1");
    assert_eq!(resp["stdout"], "row01\n");

    let resp = session.send("cat data.csv | tr a-z A-Z | head -n 1");
    assert_eq!(resp["stdout"], "ROW01:VAL1\n");

    let resp = session.send("head -n 1 < data.csv");
    assert_eq!(resp["stdout"], "row01:val1\n");

    let resp = session.send("cat log.txt | tail -n 1");
    assert_eq!(resp["stdout"], "OK\n");
}

#[test]
fn e2e_stream_filters_unknown_option_is_fail() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "x\n").unwrap();
    let mut session = Session::spawn(dir.path());
    for cmd in [
        "sort -q a.txt",
        "head -q a.txt",
        "wc -z a.txt",
        "uniq -d a.txt",
        "cut -s -d: -f1 a.txt",
        "tr -d a b a.txt",
        "tail --nope a.txt",
    ] {
        let resp = session.send(cmd);
        assert_eq!(resp["ok"], false, "cmd {cmd}");
        assert_eq!(resp["code"], 1, "cmd {cmd}");
        assert_eq!(resp["kind"], "fail", "cmd {cmd}");
    }
}

#[test]
fn e2e_stream_filters_deny_escape() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    for cmd in [
        "head ../secret.txt",
        "tail -n 1 ../../etc/passwd",
        "sort ../x",
        "wc -l ../../etc/passwd",
        "uniq ../x",
        "cut -d: -f1 ../x",
        "tr a b ../x",
    ] {
        let resp = session.send(cmd);
        assert_eq!(resp["ok"], false, "cmd {cmd}");
        assert_eq!(resp["code"], 2, "cmd {cmd}");
        assert_eq!(resp["kind"], "denied", "cmd {cmd}");
    }
}

#[test]
fn e2e_stream_filters_invalid_utf8_is_fail() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bin.dat"), vec![0xff, 0xfe, b'\n']).unwrap();
    let mut session = Session::spawn(dir.path());
    for cmd in [
        "sort bin.dat",
        "head bin.dat",
        "wc bin.dat",
        "tr a b bin.dat",
    ] {
        let resp = session.send(cmd);
        assert_eq!(resp["ok"], false, "cmd {cmd}");
        assert_eq!(resp["code"], 1, "cmd {cmd}");
        assert_eq!(resp["kind"], "fail", "cmd {cmd}");
        assert!(
            resp["stderr"].as_str().unwrap().contains("UTF-8"),
            "cmd {cmd}"
        );
    }
}

/// D5.12 : aucun message ne montre le chemin du dépôt sur l'hôte.
#[test]
fn e2e_no_message_shows_the_host_path() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/a.rs"), "a\n").unwrap();
    let host = [
        dir.path().display().to_string(),
        dir.path().canonicalize().unwrap().display().to_string(),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.path().join("locked");
        std::fs::create_dir(&locked).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    }
    let mut session = Session::spawn(dir.path());
    for cmd in [
        "cat nope/*.rs",
        "cat w[1].txt",
        "cat */*.rs",
        "grep -r a .",
        "ls locked",
        "ls -l",
        "cat src",
        "echo x > src",
        "cat ../x",
        "pwd",
    ] {
        let resp = session.send(cmd);
        let text = format!("{}{}", resp["stdout"], resp["stderr"]);
        for host in &host {
            assert!(!text.contains(host.as_str()), "{cmd}: {text}");
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked = dir.path().join("locked");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// D5.12 : les messages de `trusted` qui guident l'humain (`approve`,
/// `install`) ne montrent pas non plus le chemin du dépôt sur l'hôte.
#[test]
fn e2e_trusted_messages_hide_the_host_path() {
    let dir = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("trusted.toml"),
        "version = 2\n[commands.test]\ndescription = \"t\"\nprogram = \"true\"\n\
         timeout_secs = 5\n[container]\nimage = \"alpine:3\"\n",
    )
    .unwrap();
    let host = [
        dir.path().display().to_string(),
        dir.path().canonicalize().unwrap().display().to_string(),
    ];
    let mut cmd = common::console_command(dir.path());
    cmd.env("LA_CONSOLE_CONFIG_DIR", config.path());
    let mut session = common::Session::spawn(cmd);
    for line in ["help trusted", "trusted test"] {
        let resp = session.exec(line);
        let text = format!("{}{}", resp["stdout"], resp["stderr"]);
        assert!(text.contains("approve --root <dépôt>"), "{line}: {text}");
        for host in &host {
            assert!(!text.contains(host.as_str()), "{line}: {text}");
        }
    }
    session.close();
}

/// D5.27 : écrire un fichier Markdown par un here-document, sans jongler
/// avec les quotes ; les fichiers sensibles, les zones protégées et
/// `trusted` gardent leurs règles.
#[test]
fn e2e_heredoc_writes_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::spawn(dir.path());
    let doc = "# Titre\n\nL'apostrophe, `code`, \"quotes\", $PATH et \\n.\n";
    let resp = session.send(&format!("cat <<'EOF' > notes.md\n{doc}EOF"));
    assert_eq!(resp["code"], 0, "{resp}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).unwrap(),
        doc
    );
    for (cmd, needle) in [
        ("cat <<'EOF' > .env\nX=1\nEOF", "sensitive"),
        ("cat <<'EOF' > la-console.toml\nx\nEOF", "protected"),
        ("trusted test <<'EOF'\nx\nEOF", "trusted"),
        ("cat <<EOF > a.md\n$HOME\nEOF", "<<'EOF'"),
    ] {
        let resp = session.send(cmd);
        assert_eq!(resp["kind"], "denied", "{cmd}: {resp}");
        assert!(
            resp["stderr"].as_str().unwrap().contains(needle),
            "{cmd}: {resp}"
        );
    }
    assert!(!dir.path().join(".env").exists());
}
