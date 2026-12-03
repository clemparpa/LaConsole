// Les tests créent et relisent leurs fichiers directement.
#![allow(clippy::disallowed_methods)]

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;

#[test]
fn e2e_json_line_protocol() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(stdin, r#"{{"op": "exec", "cmd": "rm -rf /"}}"#).unwrap();
    writeln!(stdin, "ceci n'est pas du JSON").unwrap();
    stdin.flush().unwrap();

    for _ in 0..2 {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["code"], 2);
        assert_eq!(resp["kind"], "denied");
        assert!(resp["stdout"].is_string());
        assert!(resp["stderr"].is_string());
        assert_eq!(resp["truncated"], false);
    }

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn e2e_rejects_sub_execution_at_parse_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(stdin, r#"{{"op": "exec", "cmd": "ls `rm -rf /`"}}"#).unwrap();
    writeln!(stdin, r#"{{"op": "exec", "cmd": "cat a | trusted build"}}"#).unwrap();
    stdin.flush().unwrap();

    for _ in 0..2 {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["code"], 2);
        assert!(resp["stderr"].as_str().unwrap().starts_with("denied:"));
    }

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn e2e_sed_on_stream_in_pipe() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("app.log"),
        "INFO start\nERROR boom\nINFO end\n",
    )
    .unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let cmds = [
        r#"cat app.log | sed "s/ERROR/FATAL/" | grep FATAL"#,
        r#"cat app.log | sed "s/ERROR/FATAL/""#,
        r#"cat app.log | sed -i "s/ERROR/FATAL/" app.log"#,
        "cat app.log | sub ERROR FATAL app.log",
        r#"sed "s/a/b/""#,
        r#"sed "s/a/b/" | grep x"#,
    ];
    for cmd in cmds {
        writeln!(
            stdin,
            r#"{{"op": "exec", "cmd": {}}}"#,
            serde_json::to_string(cmd).unwrap()
        )
        .unwrap();
    }
    stdin.flush().unwrap();

    let mut next = || {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(resp["stdout"], "(stdin):2:FATAL boom\n");

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "INFO start\nFATAL boom\nINFO end\n");

    for _ in 0..4 {
        let resp = next();
        assert_eq!(resp["ok"], false);
        assert_eq!(resp["code"], 2);
        assert_eq!(resp["kind"], "denied");
    }

    drop(stdin);
    assert!(child.wait().unwrap().success());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("app.log")).unwrap(),
        "INFO start\nERROR boom\nINFO end\n"
    );
}

#[test]
#[ignore = "phase 1 : écriture indisponible (D1.5), à réactiver en phase 4"]
fn e2e_tee_copies_stream_to_file_in_pipe() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("app.log"),
        "INFO start\nERROR boom\nINFO end\n",
    )
    .unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let cmds = [
        r#"cat app.log | tee copy.txt | grep ERROR"#,
        r#"cat app.log | tee c2.txt > c3.txt"#,
        "cat copy.txt",
        "tee x.txt",
        r#"cat app.log | tee ../evil.txt"#,
        r#"cat app.log | tee -a out.txt"#,
    ];
    for cmd in cmds {
        writeln!(
            stdin,
            r#"{{"op": "exec", "cmd": {}}}"#,
            serde_json::to_string(cmd).unwrap()
        )
        .unwrap();
    }
    stdin.flush().unwrap();

    let mut next = || {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["code"], 0);
    assert_eq!(resp["stdout"], "(stdin):2:ERROR boom\n");

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "");

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "INFO start\nERROR boom\nINFO end\n");

    // tee alone (no pipe): denied at parse
    let resp = next();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");

    // tee to an escaping path: denied, nothing created outside the root
    let resp = next();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");

    // tee with an unknown option: fail (code 1)
    let resp = next();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 1);
    assert_eq!(resp["kind"], "fail");

    drop(stdin);
    assert!(child.wait().unwrap().success());
    let expected = "INFO start\nERROR boom\nINFO end\n";
    assert_eq!(
        std::fs::read_to_string(dir.path().join("copy.txt")).unwrap(),
        expected
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("c2.txt")).unwrap(),
        expected
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("c3.txt")).unwrap(),
        expected
    );
    assert!(!dir.path().join("x.txt").exists());
    assert!(!dir.path().parent().unwrap().join("evil.txt").exists());
    assert!(!dir.path().join("out.txt").exists());
}

#[test]
fn e2e_max_output_bytes_truncates_stdout() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = common::console_command(dir.path())
        .arg("--max-output-bytes")
        .arg("10")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(
        stdin,
        r#"{{"op": "exec", "cmd": "echo hello world this is long"}}"#
    )
    .unwrap();
    stdin.flush().unwrap();

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["truncated"], true);
    assert!(resp["stdout"].as_str().unwrap().len() <= 10);

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
#[ignore = "phase 1 : écriture indisponible (D1.5), à réactiver en phase 4"]
fn e2e_help_lists_append_syntax() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(stdin, r#"{{"op": "exec", "cmd": "help echo"}}"#).unwrap();
    stdin.flush().unwrap();

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], true);
    let out = resp["stdout"].as_str().unwrap();
    assert!(
        out.contains("echo <text> >> <path>"),
        "help echo missing >> syntax: {out}"
    );

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn e2e_stdin_redirect_feeds_file() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("in.txt"), "hello from file\n").unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(stdin, r#"{{"op": "exec", "cmd": "cat < in.txt"}}"#).unwrap();
    writeln!(stdin, r#"{{"op": "exec", "cmd": "cat < ../outside.txt"}}"#).unwrap();
    writeln!(stdin, r#"{{"op": "exec", "cmd": "grep from < in.txt"}}"#).unwrap();
    stdin.flush().unwrap();

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "hello from file\n");

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], true);
    assert!(resp["stdout"].as_str().unwrap().contains("hello from file"));

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn e2e_grep_include_exclude_dir_filters() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::create_dir_all(dir.path().join("target")).unwrap();
    std::fs::write(dir.path().join("src/a.rs"), "alpha\n").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "alpha\n").unwrap();
    std::fs::write(dir.path().join("target/gen.rs"), "alpha\n").unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(
        stdin,
        r#"{{"op": "exec", "cmd": "grep --include=*.rs --exclude-dir=target alpha ."}}"#
    )
    .unwrap();
    writeln!(
        stdin,
        r#"{{"op": "exec", "cmd": "grep --include='[bad' alpha ."}}"#
    )
    .unwrap();
    stdin.flush().unwrap();

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "src/a.rs:1:alpha\n");

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["kind"], "fail");
    assert!(resp["stderr"]
        .as_str()
        .unwrap()
        .contains("invalid --include glob"));

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[test]
fn e2e_json_extractor_on_pipe_and_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("data.json"),
        r#"{"body":{"items":[{"name":"first"},{"name":"second"}],"n":3},"ok":true}"#,
    )
    .unwrap();
    std::fs::write(dir.path().join("bad.json"), "{not json").unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let cmds = [
        r#"cat data.json | json body.items[0].name"#,
        r#"cat data.json | json body | json items[1] | json name"#,
        "json body.n data.json",
        "json body.nope data.json",
        "json . data.json",
        "cat bad.json | json a",
        "json -r body data.json",
        "json a ../escape.json",
    ];
    for cmd in cmds {
        writeln!(
            stdin,
            r#"{{"op": "exec", "cmd": {}}}"#,
            serde_json::to_string(cmd).unwrap()
        )
        .unwrap();
    }
    stdin.flush().unwrap();

    let mut next = || {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<serde_json::Value>(&line).unwrap()
    };

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "\"first\"\n");

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "\"second\"\n");

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "3\n");

    let resp = next();
    assert_eq!(resp["ok"], true);
    assert_eq!(resp["stdout"], "null\n");

    let resp = next();
    assert_eq!(resp["ok"], true);
    let whole = resp["stdout"].as_str().unwrap();
    assert!(serde_json::from_str::<serde_json::Value>(whole.trim()).is_ok());

    let resp = next();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["kind"], "fail");
    assert!(resp["stderr"].as_str().unwrap().contains("invalid JSON"));

    let resp = next();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["kind"], "fail");
    assert!(resp["stderr"]
        .as_str()
        .unwrap()
        .contains("unsupported option"));

    let resp = next();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["kind"], "denied");

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

/// Windows-style paths are refused fail-closed on every OS, not only on
/// Windows (spec/platform.md). Quoted so the shell tokenizer keeps the
/// backslash verbatim up to `resolve()`.
#[test]
fn e2e_refuses_windows_style_paths() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(stdin, r#"{{"op": "exec", "cmd": "cat 'C:\\foo'"}}"#).unwrap();
    stdin.flush().unwrap();

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

/// On macOS/Linux a backslash in a quoted path is refused fail-closed (on Windows it
/// is the native separator and stays valid for relative paths).
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn e2e_refuses_backslash_paths_on_macos_linux() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = common::console_command(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    writeln!(stdin, r#"{{"op": "exec", "cmd": "cat 'a\\b'"}}"#).unwrap();
    stdin.flush().unwrap();

    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(resp["ok"], false);
    assert_eq!(resp["code"], 2);
    assert_eq!(resp["kind"], "denied");

    drop(stdin);
    assert!(child.wait().unwrap().success());
}
