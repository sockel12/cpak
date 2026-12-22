//! `fracht lsp` as an editor runs it: the built program, spoken to over pipes.

use fracht_testkit::lsp::{
    answer, at, change, close, diagnostics, edit, exit, file_uri, in_document, initialize,
    initialized, input, messages, open, shutdown,
};
use fracht_testkit::project;
use serde_json::{Value, json};

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";

#[test]
fn the_editor_and_the_command_line_report_a_mistake_in_the_same_words() {
    for mistake in [
        "[build]\nsystem = \"cmake\"\nflags = [\"-O3\"]\n",
        "[dependencies]\nfmt = { pth = \"../fmt\" }\n",
        "[[test]]\nname = \"app\"\nsources = [\"tests/a.cpp\"]\n",
        "[target.'cfg(os = \"mac\")'.build]\n",
    ] {
        let text = format!("{MANIFEST}{mistake}");
        let p = project().file("Fracht.toml", &text).build();
        let build = p.fracht("build").assert().failure();
        let uri = file_uri(&p.root().join("Fracht.toml"));
        let session = input(&[initialize(1), open(&uri, &text), shutdown(2), exit()]);
        let lsp = p.fracht("lsp").assert_with_input(&session).success();
        let messages = messages(lsp.stdout().as_bytes());
        let found = diagnostics(&messages, &uri);
        let message = found[0]["message"].as_str().unwrap();
        assert!(build.stderr().contains(message), "{message}\n---\n{}", build.stderr());
        assert!(!message.is_empty());
    }
}

#[test]
fn a_hostile_manifest_gets_answers_not_a_crash() {
    let nested = format!("cfg({}unix{})", "not(".repeat(20_000), ")".repeat(20_000));
    let comments = "# a comment\n".repeat(200_000);
    let text = format!("{MANIFEST}[target.'{nested}'.build]\n{comments}defines = [\"X\"]\n");
    let p = project().file("Fracht.toml", MANIFEST).build();
    let uri = file_uri(&p.root().join("Fracht.toml"));
    let session = input(&[
        initialize(1),
        open(&uri, &text),
        at(2, "textDocument/completion", &uri, 200_005, 3),
        shutdown(3),
        exit(),
    ]);
    let lsp = p.fracht("lsp").assert_with_input(&session).success();
    let messages = messages(lsp.stdout().as_bytes());
    let message = diagnostics(&messages, &uri)[0]["message"].as_str().unwrap();
    assert!(message.contains("conditions are nested more than 64 deep"), "{message}");
    let items = answer(&messages, 2)["result"].as_array().unwrap();
    assert!(items.iter().any(|item| item["label"] == "defines"), "{items:?}");
}

#[test]
fn a_session_over_pipes_writes_only_messages_and_ends_with_exit() {
    let p = project()
        .file("Fracht.toml", MANIFEST)
        .file("include/app.hpp", "")
        .file("src/app.cpp", "")
        .file("tests/app_test.cpp", "")
        .build();
    let uri = file_uri(&p.root().join("Fracht.toml"));
    let typing = format!("{MANIFEST}[profile.release]\nlink = \"st");
    let session = input(&[
        initialize(1),
        initialized(),
        open(&uri, MANIFEST),
        change(&uri, 2, &typing),
        at(2, "textDocument/completion", &uri, 5, 10),
        at(3, "textDocument/hover", &uri, 5, 1),
        shutdown(4),
        exit(),
    ]);
    let lsp = p.fracht("lsp").assert_with_input(&session).success().stderr_lacks("error");
    let messages = messages(lsp.stdout().as_bytes());
    assert_eq!(answer(&messages, 1)["result"]["serverInfo"]["name"], "fracht");
    assert!(diagnostics(&messages, &uri)[0]["message"].as_str().unwrap().contains("string"));
    let items = answer(&messages, 2)["result"].as_array().unwrap();
    let inserted: Vec<&str> =
        items.iter().map(|item| item["textEdit"]["newText"].as_str().unwrap()).collect();
    assert_eq!(inserted, ["dynamic\"", "static-runtime\"", "static\""], "they close the string");
    let hover = answer(&messages, 3)["result"]["contents"]["value"].as_str().unwrap();
    assert!(hover.starts_with("`link` in `[profile.…]`"), "{hover}");
    assert_eq!(answer(&messages, 4)["result"], json!(null));
}

#[test]
fn a_path_dependency_that_does_not_read_is_reported_as_the_build_reports_it() {
    for (path, other) in [
        ("../nope", None),
        ("../bad", Some("[package\n")),
        ("../other", Some("[package]\nname = \"other\"\nversion = \"1.0.0\"\n")),
    ] {
        let text = format!("{MANIFEST}[dependencies]\nzip = {{ path = \"{path}\" }}\n");
        let mut builder = project()
            .file("Fracht.toml", &text)
            .file("include/app.hpp", "")
            .file("src/app.cpp", "")
            .file("tests/app_test.cpp", "");
        if let Some(other) = other {
            builder = builder.file(&format!("{path}/Fracht.toml"), other);
            for dir in ["include", "src", "tests"] {
                builder = builder.file(&format!("{path}/{dir}/.keep"), "");
            }
        }
        let p = builder.build();
        let build = p.fracht("build").assert().failure();
        let uri = file_uri(&p.root().canonicalize().unwrap().join("Fracht.toml"));
        let session = input(&[initialize(1), open(&uri, &text), shutdown(2), exit()]);
        let lsp = p.fracht("lsp").assert_with_input(&session).success();
        let messages = messages(lsp.stdout().as_bytes());
        let found = diagnostics(&messages, &uri);
        assert_eq!(found.len(), 1, "{path}: {found:?}");
        let message = found[0]["message"].as_str().unwrap();
        assert!(build.stderr().contains(message), "{message}\n---\n{}", build.stderr());
        let line = text.lines().position(|line| line.starts_with("zip")).unwrap();
        let column = text.lines().nth(line).unwrap().find('"').unwrap();
        assert_eq!(found[0]["range"]["start"], json!({ "line": line, "character": column }));
    }
}

fn package() -> fracht_testkit::Project {
    project()
        .file("Fracht.toml", MANIFEST)
        .file("include/app.hpp", "")
        .file("src/app.cpp", "")
        .file("tests/app_test.cpp", "")
        .build()
}

#[test]
fn keystrokes_are_applied_to_the_text_the_editor_has() {
    let p = package();
    let uri = file_uri(&p.root().join("Fracht.toml"));
    let session = input(&[
        initialize(1),
        open(&uri, MANIFEST),
        edit(&uri, 2, &[(Some([(4, 0), (4, 0)]), "[profile.release]\r\nlink = \"\"\r\n")]),
        edit(&uri, 3, &[(Some([(5, 8), (5, 8)]), "😀")]),
        at(2, "textDocument/hover", &uri, 4, 3),
        edit(&uri, 4, &[(Some([(5, 7), (5, 11)]), "\"static\"")]),
        edit(&uri, 5, &[(None, MANIFEST), (Some([(1, 8), (1, 11)]), "lib")]),
        shutdown(3),
        exit(),
    ]);
    let p = p.fracht("lsp").assert_with_input(&session).success();
    let messages = messages(p.stdout().as_bytes());
    let published: Vec<&Value> = messages
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .collect();
    let count = |at: usize| published[at]["params"]["diagnostics"].as_array().unwrap().len();
    assert_eq!((count(0), count(1), count(2), count(3), count(4)), (0, 1, 1, 0, 0));
    let range = &published[2]["params"]["diagnostics"][0]["range"];
    assert_eq!(range["start"], json!({ "line": 5, "character": 7 }));
    assert_eq!(range["end"], json!({ "line": 5, "character": 11 }));
    let hover = answer(&messages, 2)["result"]["contents"]["value"].as_str().unwrap();
    assert!(hover.starts_with("`[profile]`"), "{hover}");
}

#[test]
fn a_closed_document_is_cleared_and_read_again_when_opened() {
    let p = package();
    let uri = file_uri(&p.root().join("Fracht.toml"));
    let bad = format!("{MANIFEST}[buld]\n");
    let session = input(&[
        initialize(1),
        open(&uri, &bad),
        close(&uri),
        at(2, "textDocument/hover", &uri, 4, 2),
        close(&uri),
        edit(&uri, 3, &[(Some([(0, 0), (0, 0)]), "x")]),
        open(&uri, &p.read("Fracht.toml")),
        shutdown(3),
        exit(),
    ]);
    let p = p.fracht("lsp").assert_with_input(&session).success();
    let messages = messages(p.stdout().as_bytes());
    let published: Vec<usize> = messages
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .map(|message| message["params"]["diagnostics"].as_array().unwrap().len())
        .collect();
    assert_eq!(published, [1, 0, 0], "{messages:?}");
    assert_eq!(answer(&messages, 2)["result"], json!(null));
}

/// Language clients built on Microsoft's library for Node pass `--stdio`.
#[test]
fn the_stdio_option_of_language_clients_changes_nothing() {
    let p = project().file("Fracht.toml", MANIFEST).build();
    let uri = file_uri(&p.root().join("Fracht.toml"));
    let session = input(&[
        initialize(1),
        open(&uri, &format!("{MANIFEST}[build]\nflag = []\n")),
        in_document(2, "textDocument/documentSymbol", &uri),
        shutdown(3),
        exit(),
    ]);
    let plain = p.fracht("lsp").assert_with_input(&session).success();
    let stdio = p.fracht("lsp --stdio").assert_with_input(&session).success();
    assert_eq!(stdio.stdout(), plain.stdout());
    assert_eq!(stdio.stderr(), "");
    assert_eq!(answer(&messages(stdio.stdout().as_bytes()), 2)["result"][1]["name"], "build");
}

#[test]
fn a_client_that_goes_away_or_breaks_the_framing_ends_the_server() {
    let p = project().build();
    p.fracht("lsp").assert_with_input(&input(&[initialize(1)])).failure().stderr_lacks("error");
    p.fracht("lsp").assert_with_input(&input(&[initialize(1), exit()])).failure();
    p.fracht("lsp")
        .assert_with_input(b"Content-Type: text/plain\r\n\r\n{}")
        .failure()
        .stderr_has("error: the client sent a message without a valid `Content-Length` header");
}

#[test]
fn a_path_dependency_whose_manifest_is_a_device_is_reported_at_once() {
    let text = format!("{MANIFEST}[dependencies]\nzip = {{ path = \"zip\" }}\n");
    let p = project()
        .file("Fracht.toml", &text)
        .file("include/app.hpp", "")
        .file("src/app.cpp", "")
        .file("tests/app_test.cpp", "")
        .build();
    std::fs::create_dir_all(p.root().join("zip")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", p.root().join("zip/Fracht.toml")).unwrap();
    let uri = file_uri(&p.root().canonicalize().unwrap().join("Fracht.toml"));
    let session = input(&[initialize(1), open(&uri, &text), shutdown(2), exit()]);
    let started = std::time::Instant::now();
    let lsp = p.fracht("lsp").assert_with_input(&session).success();
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
    let messages = messages(lsp.stdout().as_bytes());
    let found = diagnostics(&messages, &uri);
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.contains("it is a character device, not a regular file"), "{message}");
}
