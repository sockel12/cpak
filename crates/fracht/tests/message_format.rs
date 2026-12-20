use std::path::Path;
use std::process::Command;

use fracht_testkit::fakecc::{self, clang_tools};
use fracht_testkit::{Assert, package, project};
use serde_json::{Value, json};

fn with_reason<'a>(lines: &'a [Value], reason: &str) -> Vec<&'a Value> {
    lines.iter().filter(|line| line["reason"] == reason).collect()
}

#[test]
fn a_warning_is_a_compiler_message() {
    let p = package("app").file("src/main.cpp", "#warning be careful\nint main() {}\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let run = p.fracht("build --message-format json").toolchain(&gcc).assert().success();
    let run = run.stderr_has("Compiling app src/main.cpp").stderr_has("Finished dev profile");

    let lines = run.json_lines(true);
    let main = p.root().join("src/main.cpp");
    let main = main.to_str().unwrap();
    assert_eq!(
        with_reason(&lines, "compiler-message"),
        [&json!({
            "reason": "compiler-message",
            "package": "app",
            "severity": "warning",
            "message": "be careful",
            "file": main,
            "line": 1,
            "column": 2,
            "notes": [],
            "rendered": format!("{main}:1:2: warning: be careful\n"),
        })]
    );
    assert_eq!(lines.len(), 2, "{lines:?}");
}

#[test]
fn a_compile_error_ends_with_the_failed_step_and_an_unsuccessful_build() {
    let p = package("app").file("src/app.cpp", "#error this cannot work\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let run = p.fracht("build --message-format json -j 1").toolchain(&gcc).assert().failure();

    let lines = run.json_lines(false);
    let errors = with_reason(&lines, "compiler-message");
    assert_eq!(errors.len(), 1, "{lines:?}");
    assert_eq!(errors[0]["severity"], "error");
    assert_eq!(errors[0]["message"], "this cannot work");
    assert_eq!(
        with_reason(&lines, "fracht-message"),
        [&json!({
            "reason": "fracht-message",
            "severity": "error",
            "message": "Compiling app src/app.cpp failed (exit status: 1)",
        })]
    );
    assert!(run.stderr().lines().all(|line| !line.contains("error")), "{}", run.stderr());
}

#[test]
fn what_the_compiler_prints_besides_diagnostics_is_tool_output() {
    let p = package("app")
        .file(
            "src/main.cpp",
            "// fakecc stderr: In file included from $SOURCE:1:\n\
             // fakecc stderr: $SOURCE:3: warning: no column, as GCC 4.4 prints it\n\
             // fakecc stderr: $SOURCE:1:5: note:   declared here\n\
             // fakecc stderr: cc1plus: note: something about the whole run\n\
             int main() {}\n",
        )
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let run = p.fracht("build --message-format json").toolchain(&gcc).assert().success();

    let lines = run.json_lines(true);
    let main = p.root().join("src/main.cpp");
    let main = main.to_str().unwrap();
    let messages = with_reason(&lines, "compiler-message");
    assert_eq!(messages.len(), 1, "{lines:?}");
    assert_eq!(messages[0]["line"], 3);
    assert!(messages[0].get("column").is_none());
    assert_eq!(
        messages[0]["notes"],
        json!([{"message": "declared here", "file": main, "line": 1, "column": 5}])
    );
    assert!(messages[0]["rendered"].as_str().unwrap().starts_with("In file included from"));
    assert_eq!(
        with_reason(&lines, "tool-output"),
        [&json!({
            "reason": "tool-output",
            "package": "app",
            "step": "Compiling app src/main.cpp",
            "text": "cc1plus: note: something about the whole run\n",
        })]
    );
}

#[test]
fn a_link_failure_is_tool_output_of_the_link_step() {
    let p = package("app")
        .file(
            "src/main.cpp",
            "// fakecc link error: undefined reference to `helper()'\nint main() {}\n",
        )
        .build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let run = p.fracht("build --message-format json").toolchain(&gcc).assert().failure();

    let lines = run.json_lines(false);
    assert!(with_reason(&lines, "compiler-message").is_empty(), "{lines:?}");
    assert_eq!(
        with_reason(&lines, "tool-output"),
        [&json!({
            "reason": "tool-output",
            "package": "app",
            "step": "Linking app",
            "text": "undefined reference to `helper()'\ncollect2: error: ld returned 1 exit status\n",
        })]
    );
    let failed = with_reason(&lines, "fracht-message");
    assert_eq!(failed[0]["message"], "Linking app failed (exit status: 1)");
}

#[test]
fn a_manifest_that_does_not_parse_is_a_fracht_message_at_its_place() {
    let p = package("app").build();
    p.write("Fracht.toml", "[package]\nname = \"app\nversion = \"0.1.0\"\n");
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let run = p.fracht("build --message-format json").toolchain(&gcc).assert().failure();

    let lines = run.json_lines(false);
    assert_eq!(lines.len(), 2, "{lines:?}");
    let error = &lines[0];
    assert_eq!(error["reason"], "fracht-message");
    assert_eq!(error["severity"], "error");
    assert_eq!(error["file"], p.root().join("Fracht.toml").to_str().unwrap());
    assert_eq!((&error["line"], &error["column"]), (&json!(2), &json!(12)));
    assert!(error["message"].as_str().unwrap().contains("TOML parse error"), "{error}");
    assert_eq!(run.stderr(), "");

    let compdb = p.fracht("compdb --message-format json").toolchain(&gcc).assert().failure();
    assert_eq!(compdb.json_lines(false)[0]["line"], 2);
}

#[test]
fn a_fracht_warning_is_a_fracht_message() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("4.4.7"));
    p.write("Fracht.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"11\"\n");
    let run = p.fracht("compdb --message-format json").toolchain(&gcc).assert().success();

    let lines = run.json_lines(true);
    let warning = with_reason(&lines, "fracht-message");
    assert_eq!(warning.len(), 1, "{lines:?}");
    assert_eq!(warning[0]["severity"], "warning");
    let message = warning[0]["message"].as_str().unwrap();
    assert!(message.starts_with("GCC 4.4.7 knows C++11 only as a draft (-std=c++0x)"), "{message}");
    assert!(message.contains("\n  a dependency written for the finished standard"), "{message}");
}

fn three_warnings() -> fracht_testkit::Project {
    package("app")
        .file("src/app.cpp", "#warning in app\nint answer() { return 42; }\n")
        .file("src/more.cpp", "#warning in more\n")
        .file("src/main.cpp", "#warning in main\nint main() {}\n")
        .build()
}

fn messages(run: &Assert) -> Vec<Value> {
    let lines = run.json_lines(true);
    let messages = with_reason(&lines, "compiler-message").into_iter();
    messages.map(|line| line["message"].clone()).collect()
}

#[test]
fn a_second_build_repeats_the_warnings_in_the_order_of_the_plan() {
    let p = three_warnings();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let first = p.fracht("build -j 8 --message-format json").toolchain(&gcc).assert().success();
    let mut compiled = messages(&first);
    compiled.sort_by_key(Value::to_string);
    assert_eq!(compiled, ["in app", "in main", "in more"]);
    gcc.clear_invocations();

    let one_job = p.fracht("build -j 1 --message-format json").toolchain(&gcc).assert().success();
    let eight_jobs =
        p.fracht("build -j 8 --message-format json").toolchain(&gcc).assert().success();
    assert!(gcc.compilations().is_empty(), "nothing was compiled again");
    assert_eq!(messages(&one_job), ["in app", "in more", "in main"]);
    assert_eq!(messages(&eight_jobs), messages(&one_job));
    one_job.stderr_lacks("Compiling").stderr_lacks("Fresh");

    let text = p.fracht("build -j 8").toolchain(&gcc).assert().success();
    let main = p.root().join("src/main.cpp");
    let expected = format!(
        "       Fresh app src/app.cpp\n{}:1:2: warning: in app\n       Fresh app src/more.cpp\n\
         {}:1:2: warning: in more\n       Fresh app src/main.cpp\n{}:1:2: warning: in main\n",
        p.root().join("src/app.cpp").display(),
        p.root().join("src/more.cpp").display(),
        main.display()
    );
    assert!(text.stderr().starts_with(&expected), "{}", text.stderr());
    assert_eq!(text.stdout(), "");

    p.write("src/main.cpp", "int main() {}\n");
    let fixed = p.fracht("build --message-format json").toolchain(&gcc).assert().success();
    assert_eq!(messages(&fixed), ["in app", "in more"]);
}

#[test]
fn clean_removes_what_the_steps_printed() {
    let p = three_warnings();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").toolchain(&gcc).assert().success();
    p.fracht("clean").assert().success();
    assert!(!p.root().join("build").exists());
    gcc.clear_invocations();

    let again = p.fracht("build --message-format json").toolchain(&gcc).assert().success();
    assert_eq!(gcc.compilations().len(), 3, "every step ran again");
    assert_eq!(messages(&again).len(), 3);
}

#[test]
fn test_takes_json_only_without_running_the_tests() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let refused = p.fracht("test --message-format json").toolchain(&gcc).assert().failure();
    assert_eq!(refused.code(), Some(2));
    let refused = refused.stderr_has("[..]--no-run[..]");
    assert_eq!(refused.stdout(), "");
    p.fracht("run --message-format json")
        .toolchain(&gcc)
        .assert()
        .failure()
        .stderr_has("error: unexpected argument '--message-format' found");

    let built = p.fracht("test --no-run --message-format json").toolchain(&gcc).assert().success();
    assert_eq!(built.json_lines(true).len(), 1);
    built.stderr_has("Built build/dev/bin/app-tests");
}

#[test]
fn tidy_findings_are_compiler_messages() {
    let p =
        package("app").file("src/main.cpp", "int main() { return 0; } // TIDY_WARNING\n").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    let tools = p.install_tools(clang_tools("18.1.8"));
    let run = p
        .fracht("tidy --message-format json")
        .toolchain(&gcc)
        .clang_tools(&tools)
        .assert()
        .success()
        .stderr_has("Checked src/main.cpp");

    let lines = run.json_lines(true);
    let findings = with_reason(&lines, "compiler-message");
    assert_eq!(findings.len(), 1, "{lines:?}");
    assert_eq!(findings[0]["option"], "fake-warning");
    assert_eq!(findings[0]["message"], "marker found");
    assert_eq!(findings[0]["file"], p.root().join("src/main.cpp").to_str().unwrap());
}

#[test]
fn compilers_are_asked_for_english_without_changing_the_other_categories() {
    let p = package("app").build();
    let gcc = p.install(fakecc::gcc("13.2.0"));
    p.fracht("build").env("LC_ALL", "de_DE.UTF-8").toolchain(&gcc).assert().success();

    let compile = gcc.compilation_of("src/main.cpp");
    assert_eq!(compile.locale.get("LC_ALL"), None);
    assert_eq!(compile.locale.get("LC_MESSAGES").map(String::as_str), Some("C"));
    assert_eq!(compile.locale.get("LC_CTYPE").map(String::as_str), Some("de_DE.UTF-8"));
    assert_eq!(compile.locale.get("LC_COLLATE").map(String::as_str), Some("de_DE.UTF-8"));
}

/// As in `real_compiler.rs`: the compiler of this machine, or a visible skip.
fn compiler_present() -> bool {
    let works = |program: &str| {
        let path = Path::new("/usr/bin").join(program);
        path.is_file()
            && Command::new(path)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
    };
    // `ar` has no option that every implementation answers, so its presence has to do.
    let present =
        ["c++", "g++", "clang++"].into_iter().any(works) && Path::new("/usr/bin/ar").is_file();
    if !present {
        eprintln!("SKIPPED: no C++ compiler in /usr/bin");
    }
    present
}

#[test]
fn a_real_compilers_warning_is_read_and_repeated() {
    if !compiler_present() {
        return;
    }
    let p = project().build();
    p.fracht("new app").assert().success();
    p.write("app/src/main.cpp", "int main() {\n    int unused;\n    return 0;\n}\n");
    let main = p.root().join("app/src/main.cpp");

    let first = p.fracht("-C app build --message-format json").assert().success();
    let lines = first.json_lines(true);
    let warnings = with_reason(&lines, "compiler-message");
    assert_eq!(warnings.len(), 1, "{lines:?}");
    let warning = warnings[0];
    assert_eq!(warning["severity"], "warning", "{warning}");
    assert_eq!(warning["file"], json!(main), "{warning}");
    assert_eq!(warning["line"], 2, "{warning}");
    assert!(warning.get("column").is_none_or(|column| *column == 9), "{warning}");
    let rendered = warning["rendered"].as_str().unwrap_or_default();
    assert!(rendered.contains(&*main.to_string_lossy()), "{warning}");

    let second = p.fracht("-C app build --message-format json").assert().success();
    let again = second.json_lines(true);
    assert_eq!(with_reason(&again, "compiler-message"), warnings);
}

#[test]
fn a_real_compilers_error_is_read() {
    if !compiler_present() {
        return;
    }
    let p = project().build();
    p.fracht("new app").assert().success();
    p.write("app/src/main.cpp", "int main() {\n    return undeclared;\n}\n");
    let main = p.root().join("app/src/main.cpp");

    let run = p.fracht("-C app build --message-format json").assert().failure();
    let lines = run.json_lines(false);
    let errors = with_reason(&lines, "compiler-message");
    let at_the_place = |message: &&Value| {
        message["severity"] == "error" && message["file"] == json!(main) && message["line"] == 2
    };
    assert!(errors.iter().any(at_the_place), "{lines:?}");
}
