//! The server in-process, fed framed messages as an editor sends them.

use std::io::{self, Write};
use std::path::PathBuf;

use fracht_lsp::{Ending, FramingError, serve};
use fracht_testkit::lsp::{
    answer, at, change, diagnostics, exit, file_uri, in_document, initialize, initialized, input,
    messages, notification, open, request, save, shutdown,
};
use fracht_testkit::project;
use serde_json::{Value, json};

const MANIFEST: &str = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n";

fn run(session: &[Value], home: Option<PathBuf>) -> (Result<Ending, FramingError>, Vec<u8>) {
    let mut output = Vec::new();
    let ending = serve(&input(session)[..], &mut output, home);
    (ending, output)
}

fn run_raw(bytes: &[u8]) -> (Result<Ending, FramingError>, Vec<u8>) {
    let mut output = Vec::new();
    let ending = serve(bytes, &mut output, None);
    (ending, output)
}

#[test]
fn a_session_opens_changes_completes_hovers_navigates_and_shuts_down() {
    let p = project()
        .file("Fracht.toml", &format!("{MANIFEST}[build]\nflag = [\"-x\"]\n"))
        .file("include/app.hpp", "")
        .file("src/app.cpp", "")
        .file("tests/app_test.cpp", "")
        .file("../lib/Fracht.toml", "[package]\nname = \"lib\"\nversion = \"1.0.0\"\n")
        .build();
    let root = p.root().canonicalize().unwrap();
    let uri = file_uri(&root.join("Fracht.toml"));
    let typing = format!(
        "{MANIFEST}[dependencies]\nlib = {{ path = \"../lib\" }}\n[build]\nsystem = \n[profile.release]\nopt-level = 3\n"
    );
    let fixed = typing.replace("system = ", "system = \"native\"");
    let (ending, output) = run(
        &[
            initialize(1),
            initialized(),
            open(&uri, &p.read("Fracht.toml")),
            change(&uri, 2, &typing),
            at(2, "textDocument/completion", &uri, 7, 9),
            change(&uri, 3, &fixed),
            at(3, "textDocument/hover", &uri, 9, 2),
            at(4, "textDocument/definition", &uri, 5, 17),
            in_document(5, "textDocument/documentSymbol", &uri),
            in_document(6, "textDocument/documentLink", &uri),
            shutdown(7),
            exit(),
        ],
        p.home().join(".fracht").canonicalize().ok(),
    );
    assert_eq!(ending.unwrap(), Ending::Exit);
    let messages = messages(&output);

    let capabilities = &answer(&messages, 1)["result"]["capabilities"];
    assert_eq!(capabilities["positionEncoding"], "utf-16");
    assert_eq!(capabilities["textDocumentSync"]["change"], 2);

    let published: Vec<&Value> = messages
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .collect();
    assert_eq!(published.len(), 3, "{published:?}");
    let first = &published[0]["params"]["diagnostics"][0];
    assert!(
        first["message"].as_str().unwrap().starts_with("unknown field `flag`, expected one of"),
        "{first}"
    );
    assert_eq!(
        first["range"],
        json!({ "start": { "line": 5, "character": 0 }, "end": { "line": 5, "character": 4 } })
    );
    assert_eq!(first["source"], "fracht");
    let typing = &published[1]["params"];
    assert_eq!(typing["version"], 2);
    assert_eq!(typing["diagnostics"][0]["range"]["start"], json!({ "line": 7, "character": 9 }));
    assert_eq!(published[2]["params"]["diagnostics"], json!([]), "a fixed manifest has none");

    let items = answer(&messages, 2)["result"].as_array().unwrap();
    let labels: Vec<&str> = items.iter().map(|item| item["label"].as_str().unwrap()).collect();
    assert_eq!(labels, ["\"native\"", "\"cmake\""]);
    assert_eq!(items[0]["textEdit"]["newText"], "\"native\"");

    let hover = &answer(&messages, 3)["result"];
    let text = hover["contents"]["value"].as_str().unwrap();
    assert!(text.starts_with("`opt-level` in `[profile.…]`"), "{text}");
    assert!(text.contains("manifest.html#profiledev-and-profilerelease"), "{text}");

    let definition = &answer(&messages, 4)["result"];
    let lib = root.parent().unwrap().join("lib/Fracht.toml");
    assert_eq!(definition["uri"], file_uri(&lib), "{definition}");

    let symbols = answer(&messages, 5)["result"].as_array().unwrap();
    let names: Vec<&str> = symbols.iter().map(|symbol| symbol["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["package", "dependencies", "build", "profile"]);
    assert_eq!(symbols[0]["children"][0]["name"], "name");

    let links = answer(&messages, 6)["result"].as_array().unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0]["target"], file_uri(&lib));
    assert_eq!(answer(&messages, 7)["result"], Value::Null);
}

#[test]
fn the_package_directory_is_checked_on_open_and_on_save() {
    let p = project()
        .file("Fracht.toml", MANIFEST)
        .file("src/zlib.c", "")
        .file("include/z.h", "")
        .build();
    let root = p.root().canonicalize().unwrap();
    let uri = file_uri(&root.join("Fracht.toml"));
    let session = || messages(&run(&[initialize(1), open(&uri, MANIFEST), save(&uri)], None).1);
    let first = session();
    let missing = diagnostics(&first, &uri);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_eq!(
        missing[0]["message"],
        "package `app` has no `tests/` directory\n  a package keeps its files in include/, src/ and tests/; `fracht init` creates what is missing"
    );
    assert_eq!(missing[0]["range"]["start"], json!({ "line": 0, "character": 0 }));
    assert_eq!(missing[0]["range"]["end"], json!({ "line": 0, "character": 9 }));

    p.write("tests/z_test.cpp", "");
    let found_now = session();
    let found = diagnostics(&found_now, &uri);
    let message = found[0]["message"].as_str().unwrap();
    assert!(
        message.starts_with("package `app` has the C source src/zlib.c, but no C standard"),
        "{message}"
    );
    assert_eq!(found.len(), 1);

    let with_c = format!("{MANIFEST}c-std = \"11\"\n");
    p.write("Fracht.toml", &with_c);
    let (_, output) = run(&[initialize(1), open(&uri, &with_c)], None);
    assert!(diagnostics(&messages(&output), &uri).is_empty());
}

#[test]
fn problems_found_on_disk_follow_the_text_as_it_changes() {
    let manifest = format!("{MANIFEST}[build]\nexclude = [\"src/old/**\"]\n");
    let p = project()
        .file("Fracht.toml", &manifest)
        .file("include/a.hpp", "")
        .file("src/a.cpp", "")
        .file("tests/a_test.cpp", "")
        .build();
    let uri = file_uri(&p.root().canonicalize().unwrap().join("Fracht.toml"));
    let moved = format!("# a comment\n\n{manifest}");
    let (_, output) = run(&[initialize(1), open(&uri, &manifest), change(&uri, 2, &moved)], None);
    let messages = messages(&output);
    let found = diagnostics(&messages, &uri);
    assert!(found[0]["message"].as_str().unwrap().starts_with(
        "`exclude` under [build] of package `app` has the pattern `src/old/**`, which matches none of its sources"
    ));
    assert_eq!(found[0]["range"]["start"], json!({ "line": 7, "character": 11 }));
}

#[test]
fn malformed_and_untimely_messages_get_errors_and_the_session_goes_on() {
    let mut bytes = input(&[request(1, "textDocument/hover", json!({}))]);
    bytes.extend_from_slice(b"Content-Length: 9\r\n\r\n{not json");
    bytes.extend(input(&[
        initialize(2),
        initialize(3),
        request(4, "workspace/symbol", json!({ "query": "" })),
        request(5, "textDocument/hover", json!({ "textDocument": {} })),
        notification("$/cancelRequest", json!({ "id": 4 })),
        json!({ "jsonrpc": "2.0", "id": 99, "result": null }),
        shutdown(6),
        in_document(7, "textDocument/documentSymbol", "file:///x/Fracht.toml"),
        exit(),
    ]));
    let (ending, output) = run_raw(&bytes);
    assert_eq!(ending.unwrap(), Ending::Exit);
    let messages = messages(&output);
    let code = |id: Value| {
        let message =
            messages.iter().find(|message| message["id"] == id && message.get("error").is_some());
        message.map(|message| message["error"]["code"].clone())
    };
    assert_eq!(code(json!(1)), Some(json!(-32002)));
    assert_eq!(code(Value::Null), Some(json!(-32700)));
    assert!(answer(&messages, 2)["result"]["capabilities"].is_object());
    assert_eq!(code(json!(3)), Some(json!(-32600)));
    assert_eq!(code(json!(4)), Some(json!(-32601)));
    assert_eq!(code(json!(5)), Some(json!(-32602)));
    assert_eq!(answer(&messages, 6)["result"], Value::Null);
    assert_eq!(code(json!(7)), Some(json!(-32600)));
    assert_eq!(messages.len(), 8, "{messages:?}");
}

#[test]
fn a_client_that_goes_away_ends_the_session() {
    let (ending, _) = run(&[initialize(1)], None);
    assert_eq!(ending.unwrap(), Ending::ClientGone);
    let (ending, _) = run(&[initialize(1), exit()], None);
    assert_eq!(ending.unwrap(), Ending::ExitWithoutShutdown);
    let (ending, _) = run_raw(b"Content-Length: 50\r\n\r\n{\"jsonrpc\"");
    assert!(matches!(ending, Err(FramingError::Truncated)), "{ending:?}");
    let (ending, _) = run_raw(b"Content-Type: text/plain\r\n\r\n{}");
    assert!(matches!(ending, Err(FramingError::NoLength)), "{ending:?}");

    struct Gone;
    impl Write for Gone {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let ending = serve(&input(&[initialize(1), shutdown(2), exit()])[..], Gone, None);
    assert_eq!(ending.unwrap(), Ending::ClientGone);
}

#[test]
fn files_that_are_not_fracht_s_get_no_answers() {
    let uri = "file:///w/app/Cargo.toml";
    let (_, output) = run(
        &[
            initialize(1),
            open(uri, "[package]\nname = 1\n"),
            open("untitled:Untitled-1", "[package]\n"),
            at(2, "textDocument/completion", uri, 0, 1),
            at(3, "textDocument/hover", uri, 1, 1),
            in_document(4, "textDocument/documentSymbol", uri),
        ],
        None,
    );
    let messages = messages(&output);
    assert!(messages.iter().all(|message| message.get("method").is_none()), "{messages:?}");
    for id in 2..=4 {
        assert_eq!(answer(&messages, id)["result"], Value::Null);
    }
}

#[test]
fn credentials_show_no_secret_anywhere() {
    let p = project().build();
    let home = p.home().join(".fracht");
    let text = "[registries.corp]\ntoken = \"SECRET-1\"\npassword = 4711\ntokn = \"SECRET-2\"\n";
    p.write_home(".fracht/credentials.toml", text);
    let home = home.canonicalize().unwrap();
    let uri = file_uri(&home.join("credentials.toml"));
    let (_, output) = run(
        &[
            initialize(1),
            open(&uri, text),
            at(2, "textDocument/hover", &uri, 1, 12),
            at(3, "textDocument/completion", &uri, 1, 12),
            in_document(4, "textDocument/documentSymbol", &uri),
            in_document(5, "textDocument/documentLink", &uri),
            change(&uri, 2, "[registries.corp]\ntoken = SECRET-3\n"),
        ],
        Some(home),
    );
    let all = String::from_utf8(output.clone()).unwrap();
    assert!(!all.contains("SECRET") && !all.contains("4711"), "{all}");
    let messages = messages(&output);
    let published: Vec<&Value> = messages
        .iter()
        .filter(|message| message["method"] == "textDocument/publishDiagnostics")
        .collect();
    assert_eq!(
        published[0]["params"]["diagnostics"][0]["message"],
        "invalid type: integer, expected a string"
    );
    assert!(
        answer(&messages, 2)["result"]["contents"]["value"]
            .as_str()
            .unwrap()
            .starts_with("`token`")
    );
}

#[test]
fn utf8_positions_are_used_when_the_client_offers_them() {
    let p = project().build();
    let uri = file_uri(&p.root().canonicalize().unwrap().join(".fracht/config.toml"));
    let text = "[mirrors]\n\"https://ä.example/\" = \"x\"\n[http]\nproxi = \"p\"\n";
    let initialize = request(
        1,
        "initialize",
        json!({ "capabilities": { "general": { "positionEncodings": ["utf-16", "utf-8"] } } }),
    );
    let (_, output) = run(&[initialize, open(&uri, text)], None);
    let messages = messages(&output);
    assert_eq!(answer(&messages, 1)["result"]["capabilities"]["positionEncoding"], "utf-8");
    let found = diagnostics(&messages, &uri);
    assert_eq!(found[0]["range"]["end"], json!({ "line": 3, "character": 5 }));
}

#[test]
fn documents_in_two_workspace_folders_are_served_each_on_its_own() {
    let a = project().file("Fracht.toml", "[package]\nname = \"a\"\n").build();
    let b = project().file("Fracht.toml", "[package]\nname = \"B\"\nversion = \"1.0.0\"\n").build();
    let (uri_a, uri_b) =
        (file_uri(&a.root().join("Fracht.toml")), file_uri(&b.root().join("Fracht.toml")));
    let initialize = request(
        1,
        "initialize",
        json!({
            "capabilities": {},
            "workspaceFolders": [
                { "uri": file_uri(&a.root()), "name": "a" },
                { "uri": file_uri(&b.root()), "name": "b" },
            ],
        }),
    );
    let (_, output) = run(
        &[initialize, open(&uri_a, &a.read("Fracht.toml")), open(&uri_b, &b.read("Fracht.toml"))],
        None,
    );
    let messages = messages(&output);
    assert_eq!(diagnostics(&messages, &uri_a)[0]["message"], "missing field `version`");
    let message = diagnostics(&messages, &uri_b)[0]["message"].as_str().unwrap();
    assert!(message.starts_with("invalid package name `B`"), "{message}");
}
