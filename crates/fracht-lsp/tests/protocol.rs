//! The server in-process, fed framed messages as an editor sends them.

use std::io::{self, Write};
use std::path::PathBuf;

use fracht_lsp::{Ending, FramingError, serve};
use fracht_testkit::lsp::{
    accept, answer, at, change, diagnostics, exit, file_uri, in_document, initialize, initialized,
    input, messages, notification, open, request, save, shutdown,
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
    let range = &typing["diagnostics"][0]["range"];
    assert_eq!(range["start"], json!({ "line": 7, "character": 8 }), "the last character");
    assert_eq!(range["end"], json!({ "line": 7, "character": 9 }));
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

/// The completion items for the cursor at `line` and `character` of a manifest.
fn completions(text: &str, line: u32, character: u32) -> (String, Vec<Value>) {
    let p = project().build();
    let root = p.root().canonicalize().unwrap_or_else(|_| p.root().to_path_buf());
    let uri = file_uri(&root.join("Fracht.toml"));
    let (_, output) = run(
        &[initialize(1), open(&uri, text), at(2, "textDocument/completion", &uri, line, character)],
        None,
    );
    let items = answer(&messages(&output), 2)["result"].as_array().cloned().unwrap_or_default();
    (text.to_owned(), items)
}

fn parses(text: &str) -> bool {
    text.parse::<toml::Table>().is_ok()
}

#[test]
fn completion_inside_a_condition_offers_conditions_and_replaces_only_the_condition() {
    for table in ["dependencies", "build"] {
        let text = format!("{MANIFEST}[target.'cfg()'.{table}]\n");
        let (text, items) = completions(&text, 4, 13);
        let labels: Vec<&str> = items.iter().map(|item| item["label"].as_str().unwrap()).collect();
        assert!(labels.contains(&"cfg(unix)"), "{labels:?}");
        assert!(labels.iter().all(|label| label.starts_with("cfg(")), "{labels:?}");
        let unix = items.iter().find(|item| item["label"] == "cfg(unix)").unwrap();
        assert!(accept(&text, unix).ends_with(&format!("[target.'cfg(unix)'.{table}]\n")));
        for item in &items {
            assert!(parses(&accept(&text, item)), "{item}");
        }
    }
}

/// The completion items where `^` marks the cursor; the text without it.
fn completions_at(marked: &str) -> (String, Vec<Value>) {
    let offset = marked.find('^').unwrap_or(marked.len());
    let line = marked[..offset].matches('\n').count();
    let character = offset - marked[..offset].rfind('\n').map_or(0, |at| at + 1);
    let (line, character) =
        (u32::try_from(line).unwrap_or(0), u32::try_from(character).unwrap_or(0));
    completions(&marked.replacen('^', "", 1), line, character)
}

#[test]
fn completion_in_the_middle_of_a_word_replaces_the_whole_word() {
    let package = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";
    for (marked, label, accepted) in [
        ("[bu^.cmake]\n", "build", "[build.cmake]"),
        ("[profile.re^.x]\n", "release", "[profile.release.x]"),
        ("[target.'cfg(^)'.build]\n", "cfg(unix)", "[target.'cfg(unix)'.build]"),
        (
            "[target.\"cfg(^)\".build]\n",
            "cfg(os = \"linux\")",
            "[target.\"cfg(os = \\\"linux\\\")\".build]",
        ),
        ("c^-s = \"11\"\n", "c-std", "c-std = \"11\""),
        ("cxx-std = \"1^x\"\n", "\"17\"", "cxx-std = \"17\""),
        ("[profile.dev]\nlink = \"st^ic\"\n", "\"static\"", "link = \"static\""),
        ("[profile.dev]\nopt-level = 1^ # quick\n", "3", "opt-level = 3 # quick"),
    ] {
        let (text, items) = completions_at(&format!("{package}{marked}"));
        let item = items.iter().find(|item| item["label"] == label);
        let item = item.unwrap_or_else(|| panic!("{marked}: no {label} in {items:?}"));
        let after = accept(&text, item);
        assert!(after.ends_with(&format!("{accepted}\n")), "{marked}: {after}");
        for item in &items {
            assert!(parses(&accept(&text, item)), "{marked}: {item}");
        }
    }
}

#[test]
fn a_path_dependency_whose_package_does_not_read_is_reported_at_its_path() {
    let text = format!("{MANIFEST}[dev-dependencies]\nzip = {{ path = \"../nope\" }}\n");
    let p = project()
        .file("Fracht.toml", &text)
        .file("include/app.hpp", "")
        .file("src/app.cpp", "")
        .file("tests/app_test.cpp", "")
        .build();
    let root = p.root().canonicalize().unwrap();
    let uri = file_uri(&root.join("Fracht.toml"));
    let session = || messages(&run(&[initialize(1), open(&uri, &text), save(&uri)], None).1);
    let first = session();
    let found = diagnostics(&first, &uri);
    assert_eq!(found.len(), 1, "{found:?}");
    let missing = root.join("../nope/Fracht.toml");
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.starts_with(&format!("cannot read {}: ", missing.display())), "{message}");
    assert_eq!(found[0]["range"]["start"], json!({ "line": 5, "character": 15 }));
    assert_eq!(found[0]["range"]["end"], json!({ "line": 5, "character": 24 }));

    p.write("../nope/Fracht.toml", "[package]\nname = \"zip\"\nversion = \"0.1.0\"\n");
    for dir in ["include", "src", "tests"] {
        p.write(format!("../nope/{dir}/.keep"), "");
    }
    assert!(diagnostics(&session(), &uri).is_empty());
}

#[cfg(unix)]
#[test]
fn a_dependency_manifest_that_is_a_link_is_named_by_the_file_it_quotes() {
    let text = format!("{MANIFEST}[dependencies]\nzip = {{ path = \"../zip\" }}\n");
    let p = project()
        .file("Fracht.toml", &text)
        .file("include/app.hpp", "")
        .file("src/app.cpp", "")
        .file("tests/app_test.cpp", "")
        .file("../other/credentials.toml", "[registries.corp]\ntoken = \"x\"\n")
        .file("../zip/.keep", "")
        .build();
    let root = p.root().canonicalize().unwrap();
    let target = root.join("../other/credentials.toml").canonicalize().unwrap();
    std::os::unix::fs::symlink(&target, root.join("../zip/Fracht.toml")).unwrap();
    let uri = file_uri(&root.join("Fracht.toml"));
    let (_, output) = run(&[initialize(1), open(&uri, &text)], None);
    let messages = messages(&output);
    let found = diagnostics(&messages, &uri);
    assert_eq!(found.len(), 1, "{found:?}");
    let message = found[0]["message"].as_str().unwrap();
    assert!(message.starts_with(&format!("{}: TOML parse error", target.display())), "{message}");
    assert!(message.contains("[registries.corp]"), "{message}");
}

#[test]
fn a_string_left_open_is_marked_on_a_character() {
    let p = project().build();
    let uri = file_uri(&p.root().canonicalize().unwrap().join("Fracht.toml"));
    let text = format!("{MANIFEST}license = \"MIT\n");
    let (_, output) = run(&[initialize(1), open(&uri, &text)], None);
    let messages = messages(&output);
    let found = &diagnostics(&messages, &uri)[0];
    assert_eq!(found["range"]["start"], json!({ "line": 4, "character": 13 }));
    assert_eq!(found["range"]["end"], json!({ "line": 4, "character": 14 }));
}

#[test]
fn hover_on_a_dependency_name_tells_what_it_names() {
    let p = project()
        .file("../zip/Fracht.toml", "[package]\nname = \"zip\"\nversion = \"0.3.1\"\n")
        .build();
    let uri = file_uri(&p.root().canonicalize().unwrap().join("Fracht.toml"));
    let text = format!("{MANIFEST}[dependencies]\nzip = {{ path = \"../zip\" }}\nfmt = \"10\"\n");
    let (_, output) = run(
        &[
            initialize(1),
            open(&uri, &text),
            at(2, "textDocument/hover", &uri, 5, 1),
            at(3, "textDocument/hover", &uri, 6, 0),
        ],
        None,
    );
    let messages = messages(&output);
    let zip = &answer(&messages, 2)["result"];
    let markdown = zip["contents"]["value"].as_str().unwrap();
    assert!(markdown.starts_with("`zip` in `[dependencies]`\n\nThe package in the directory `../zip`.\n\nThere: `zip` 0.3.1."), "{markdown}");
    assert_eq!(
        zip["range"],
        json!({ "start": { "line": 5, "character": 0 }, "end": { "line": 5, "character": 3 } })
    );
    let fmt = answer(&messages, 3)["result"]["contents"]["value"].as_str().unwrap();
    assert!(fmt.contains("From the registry `default`, versions `^10`."), "{fmt}");
}

/// The shape the documentation states, which the extension relies on.
#[test]
fn the_outline_nests_keys_under_their_tables() {
    let p = project().build();
    let uri = file_uri(&p.root().canonicalize().unwrap().join("Fracht.toml"));
    let text = format!(
        "{MANIFEST}[dependencies]\nzip = {{ path = \"../zip\" }}\n[build]\ncmake.source-dir = \"c\"\n\
         [[bin]]\nname = \"tool\"\nsources = [\"t/*.cpp\"]\n[[bin]]\nsources = [\"u/*.cpp\"]\n"
    );
    let (_, output) = run(
        &[initialize(1), open(&uri, &text), in_document(2, "textDocument/documentSymbol", &uri)],
        None,
    );
    let messages = messages(&output);
    fn shape(symbol: &Value) -> Value {
        let children: Vec<Value> =
            symbol["children"].as_array().unwrap().iter().map(shape).collect();
        json!([symbol["name"], symbol["kind"], children])
    }
    let outline: Vec<Value> =
        answer(&messages, 2)["result"].as_array().unwrap().iter().map(shape).collect();
    assert_eq!(
        json!(outline),
        json!([
            ["package", 3, [["name", 7, []], ["version", 7, []], ["cxx-std", 7, []]]],
            ["dependencies", 3, [["zip", 3, [["path", 7, []]]]]],
            ["build", 3, [["cmake", 3, [["source-dir", 7, []]]]]],
            [
                "bin",
                18,
                [
                    ["tool", 19, [["name", 7, []], ["sources", 7, []]]],
                    ["#2", 19, [["sources", 7, []]]],
                ]
            ],
        ])
    );
}

#[test]
fn a_workspace_top_without_a_package_and_a_member_that_inherits_are_no_problems() {
    let top = "[workspace]\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.3.0\"\ncxx-std = \"17\"\n\n[profile.dev]\nopt-level = 1\n";
    let member = "[package]\nname = \"app\"\nversion = { workspace = true }\ncxx-std = { workspace = true }\n";
    let p = project()
        .file("Fracht.toml", top)
        .file("app/Fracht.toml", member)
        .file("app/include/app.hpp", "")
        .file("app/src/app.cpp", "")
        .file("app/tests/app_test.cpp", "")
        .build();
    let root = p.root().canonicalize().unwrap();
    let top_uri = file_uri(&root.join("Fracht.toml"));
    let member_uri = file_uri(&root.join("app/Fracht.toml"));
    let session = [initialize(1), open(&top_uri, top), open(&member_uri, member)];
    let found = messages(&run(&session, None).1);
    assert!(diagnostics(&found, &top_uri).is_empty(), "{found:?}");
    assert!(diagnostics(&found, &member_uri).is_empty(), "{found:?}");

    let wrong = format!("{member}license = {{ workspace = true }}\n");
    let found = messages(&run(&[initialize(1), open(&member_uri, &wrong)], None).1);
    let problems = diagnostics(&found, &member_uri);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let message = problems[0]["message"].as_str().unwrap();
    assert!(message.contains("license"), "{message}");
    assert_eq!(problems[0]["range"]["start"]["line"], json!(4));

    let stray = format!("{top}[build]\nflags = []\n");
    let found = messages(&run(&[initialize(1), open(&top_uri, &stray)], None).1);
    let problems = diagnostics(&found, &top_uri);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let message = problems[0]["message"].as_str().unwrap();
    assert!(message.contains("unknown field `build`"), "{message}");
}
