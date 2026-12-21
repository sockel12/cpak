use super::*;

/// Real output, captured with `-Wall -Wextra` from the files of the same
/// names: Apple clang 21 and Homebrew GCC 16 on macOS, GCC 13.3 and
/// clang-tidy 18 on Ubuntu 24.04, clang-tidy 14 on Debian 12. The directory
/// of the macOS captures is replaced by `/work`, where the others ran. The
/// clang-tidy captures hold its standard output and error together. The
/// GCC 16 template and overload captures and Apple clang's `#pragma message`
/// come from the sources `template.cpp` and `overload.cpp` of the same names.
const SAMPLES: &[(&str, &str, &[&str])] = &[
    (
        "gcc13-warn",
        include_str!("samples/gcc13-warn.txt"),
        &["Warning /work/src/warn.cpp:2:9 unused variable 'x' [-Wunused-variable]"],
    ),
    (
        "gcc13-error",
        include_str!("samples/gcc13-error.txt"),
        &["Error /work/src/error.cpp:2:12 'y' was not declared in this scope"],
    ),
    (
        "gcc13-fatal",
        include_str!("samples/gcc13-fatal.txt"),
        &["Error /work/src/fatal.cpp:1:10 missing.hpp: No such file or directory"],
    ),
    (
        "gcc13-template",
        include_str!("samples/gcc13-template.txt"),
        &[
            "Error /work/src/template.cpp:2:57 no match for 'operator*' (operand types are 'std::__cxx11::basic_string<char>' and 'int')",
            "  note /work/src/template.cpp:3:55 required from 'int call(T) [with T = std::__cxx11::basic_string<char>]'",
            "  note /work/src/template.cpp:6:16 required from here",
        ],
    ),
    (
        "gcc13-include",
        include_str!("samples/gcc13-include.txt"),
        &["Warning /work/include/inner.hpp:1:26 unused variable 'unused' [-Wunused-variable]"],
    ),
    (
        "gcc13-notes",
        include_str!("samples/gcc13-notes.txt"),
        &[
            "Error /work/src/notes.cpp:3:16 invalid conversion from 'const char*' to 'int' [-fpermissive]",
            "  note /work/src/notes.cpp:1:8 initializing argument 1 of 'void f(int)'",
        ],
    ),
    (
        "gcc13-space",
        include_str!("samples/gcc13-space.txt"),
        &["Warning /work/with space/warn.cpp:2:9 unused variable 'x' [-Wunused-variable]"],
    ),
    (
        "gcc13-colon",
        include_str!("samples/gcc13-colon.txt"),
        &["Warning /work/co:lon/warn.cpp:2:9 unused variable 'x' [-Wunused-variable]"],
    ),
    (
        "gcc13-relative",
        include_str!("samples/gcc13-relative.txt"),
        &["Warning /work/src/warn.cpp:2:9 unused variable 'x' [-Wunused-variable]"],
    ),
    (
        "gcc13-color",
        include_str!("samples/gcc13-color.txt"),
        &["Warning /work/src/warn.cpp:2:9 unused variable 'x' [-Wunused-variable]"],
    ),
    (
        "gcc13-werror",
        include_str!("samples/gcc13-werror.txt"),
        &[
            "Error /work/src/warn.cpp:2:9 unused variable 'x' [-Werror=unused-variable]",
            "text: cc1plus: all warnings being treated as errors",
        ],
    ),
    (
        "gcc13-badflag",
        include_str!("samples/gcc13-badflag.txt"),
        &["text: g++: error: unrecognized command-line option '-Wbogus-flag'"],
    ),
    (
        "gnu-ld-link",
        include_str!("samples/gnu-ld-link.txt"),
        &["text: /usr/bin/ld: /tmp/link.o: in function `main':"],
    ),
    (
        "gcc16-macos-ld-link",
        include_str!("samples/gcc16-macos-ld-link.txt"),
        &["text: ld: library 'System' not found"],
    ),
    (
        "apple-clang-warn",
        include_str!("samples/apple-clang-warn.txt"),
        &[
            "Warning /work/src/warn.cpp:2:9 unused variable 'x' [-Wunused-variable]",
            "text: 1 warning generated.",
        ],
    ),
    (
        "apple-clang-error",
        include_str!("samples/apple-clang-error.txt"),
        &[
            "Error /work/src/error.cpp:2:12 use of undeclared identifier 'y'",
            "text: 1 error generated.",
        ],
    ),
    (
        "apple-clang-fatal",
        include_str!("samples/apple-clang-fatal.txt"),
        &[
            "Error /work/src/fatal.cpp:1:10 'missing.hpp' file not found",
            "text: 1 error generated.",
        ],
    ),
    (
        "apple-clang-template",
        include_str!("samples/apple-clang-template.txt"),
        &[
            "Error /work/src/template.cpp:2:57 invalid operands to binary expression ('std::string' and 'int')",
            "  note /work/src/template.cpp:3:50 in instantiation of function template specialization 'twice<std::string>' requested here",
            "  note /work/src/template.cpp:6:12 in instantiation of function template specialization 'call<std::string>' requested here",
            "text: 1 error generated.",
        ],
    ),
    (
        "apple-clang-include",
        include_str!("samples/apple-clang-include.txt"),
        &[
            "Warning /work/include/inner.hpp:1:26 unused variable 'unused' [-Wunused-variable]",
            "text: 1 warning generated.",
        ],
    ),
    (
        "apple-clang-notes",
        include_str!("samples/apple-clang-notes.txt"),
        &[
            "Error /work/src/notes.cpp:3:14 no matching function for call to 'f'",
            "  note /work/src/notes.cpp:1:6 candidate function not viable: no known conversion from 'const char[2]' to 'int' for 1st argument",
            "  note /work/src/notes.cpp:2:6 candidate function not viable: requires 2 arguments, but 1 was provided",
            "text: 1 error generated.",
        ],
    ),
    (
        "apple-clang-space",
        include_str!("samples/apple-clang-space.txt"),
        &[
            "Warning /work/with space/warn.cpp:2:9 unused variable 'x' [-Wunused-variable]",
            "text: 1 warning generated.",
        ],
    ),
    (
        "apple-clang-colon",
        include_str!("samples/apple-clang-colon.txt"),
        &[
            "Warning /work/co:lon/warn.cpp:2:9 unused variable 'x' [-Wunused-variable]",
            "text: 1 warning generated.",
        ],
    ),
    (
        "apple-clang-link",
        include_str!("samples/apple-clang-link.txt"),
        &["text: Undefined symbols for architecture arm64:"],
    ),
    (
        "clang-tidy18-warn",
        include_str!("samples/clang-tidy18-warn.txt"),
        &[
            "text: 2 warnings generated.",
            "Warning /work/src/warn.cpp:2:9 variable 'x' is not initialized [cppcoreguidelines-init-variables]",
            "Warning /work/src/warn.cpp:2:9 variable name 'x' is too short, expected at least 3 characters [readability-identifier-length]",
        ],
    ),
    (
        "clang-tidy14-warn",
        include_str!("samples/clang-tidy14-warn.txt"),
        &[
            "text: 2 warnings generated.",
            "Warning /work/src/warn.cpp:2:9 variable 'x' is not initialized [cppcoreguidelines-init-variables]",
            "Warning /work/src/warn.cpp:2:9 variable name 'x' is too short, expected at least 3 characters [readability-identifier-length]",
        ],
    ),
    (
        "clang-tidy18-error",
        include_str!("samples/clang-tidy18-error.txt"),
        &[
            "text: 1 error generated.",
            "Error /work/src/error.cpp:2:12 use of undeclared identifier 'y' [clang-diagnostic-error]",
        ],
    ),
    (
        "clang-tidy18-include",
        include_str!("samples/clang-tidy18-include.txt"),
        &["text: 1 warning generated."],
    ),
    (
        "gcc16-template",
        include_str!("samples/gcc16-template.txt"),
        &[
            "Error /work/include/shapes/measure.hpp:7:18 'const struct Point' has no member named 'size'",
            "  note /work/include/shapes/measure.hpp:12:19 required from 'int shapes::measure(const T&) [with T = Point]'",
            "  note /work/src/template.cpp:9:27 required from here",
        ],
    ),
    (
        "gcc16-overload",
        include_str!("samples/gcc16-overload.txt"),
        &[
            "Note /work/src/overload.cpp:1:37 '#pragma message: remember the units'",
            "Warning /work/src/overload.cpp:4:17 unused parameter 'value' [-Wunused-parameter]",
            "Error /work/src/overload.cpp:7:16 call of overloaded 'pick(long int)' is ambiguous",
            "  note  there are 2 candidates",
            "  note /work/src/overload.cpp:3:5 candidate 1: 'int pick(int)'",
            "  note /work/src/overload.cpp:4:5 candidate 2: 'int pick(double)'",
        ],
    ),
    (
        "apple-clang-pragma",
        include_str!("samples/apple-clang-pragma.txt"),
        &[
            "Warning /work/src/overload.cpp:1:9 remember the units [-W#pragma-messages]",
            "Warning /work/src/overload.cpp:4:17 unused parameter 'value' [-Wunused-parameter]",
            "Error /work/src/overload.cpp:7:12 call to 'pick' is ambiguous",
            "  note /work/src/overload.cpp:3:5 candidate function",
            "  note /work/src/overload.cpp:4:5 candidate function",
            "text: 2 warnings and 1 error generated.",
        ],
    ),
];

/// One line per item: a diagnostic as `severity file:line:column message [option]`
/// and its notes indented below it, a text as `text:` and its first line.
fn describe(items: &[Item]) -> Vec<String> {
    let place = |place: &Place| {
        let column = place.column.map(|column| format!(":{column}")).unwrap_or_default();
        format!("{}:{}{column}", place.file, place.line)
    };
    let mut lines = Vec::new();
    for item in items {
        match item {
            Item::Diagnostic(diagnostic) => {
                let option = diagnostic.option.as_ref().map(|o| format!(" [{o}]"));
                lines.push(format!(
                    "{:?} {} {}{}",
                    diagnostic.severity,
                    place(&diagnostic.place),
                    diagnostic.message,
                    option.unwrap_or_default()
                ));
                for note in &diagnostic.notes {
                    let at = note.place.as_ref().map(place).unwrap_or_default();
                    lines.push(format!("  note {at} {}", note.message));
                }
            }
            Item::Text(text) => lines.push(format!("text: {}", text.lines().next().unwrap_or(""))),
        }
    }
    lines
}

fn joined(items: &[Item]) -> String {
    let parts = items.iter().map(|item| match item {
        Item::Diagnostic(diagnostic) => diagnostic.rendered.as_str(),
        Item::Text(text) => text.as_str(),
    });
    parts.collect()
}

fn read_sample(text: &str) -> Vec<Item> {
    read(&without_escapes(text), Path::new("/work"))
}

#[test]
fn real_outputs_are_read_as_expected_and_nothing_is_lost() {
    for (name, text, expected) in SAMPLES {
        let items = read_sample(text);
        assert_eq!(describe(&items), *expected, "{name}");
        assert_eq!(joined(&items), without_escapes(text), "{name}");
    }
}

fn first_diagnostic(text: &str) -> Option<Diagnostic> {
    read_sample(text).into_iter().find_map(|item| match item {
        Item::Diagnostic(diagnostic) => Some(diagnostic),
        Item::Text(_) => None,
    })
}

#[test]
fn rendered_holds_the_context_before_and_the_lines_after() {
    let include = first_diagnostic(include_str!("samples/gcc13-include.txt")).unwrap();
    assert!(include.rendered.starts_with("In file included from /work/include/outer.hpp:1,\n"));
    assert!(include.rendered.contains("inner.hpp: In function 'int inner()':\n"));
    assert!(include.rendered.ends_with("      |                          ^~~~~~\n"));

    let template = first_diagnostic(include_str!("samples/gcc13-template.txt")).unwrap();
    assert!(template.rendered.starts_with("/work/src/template.cpp: In instantiation of"));

    let fatal = first_diagnostic(include_str!("samples/gcc13-fatal.txt")).unwrap();
    assert!(fatal.rendered.ends_with("compilation terminated.\n"));
}

#[test]
fn colors_do_not_reach_the_text() {
    let colored = include_str!("samples/gcc13-color.txt");
    assert!(colored.contains('\x1b'));
    let plain = include_str!("samples/gcc13-warn.txt");
    assert_eq!(without_escapes(colored), plain);
    let link =
        "\x1b]8;;https://gcc.gnu.org/onlinedocs/gcc/Warning-Options.html\x07-Wall\x1b]8;;\x07";
    assert_eq!(without_escapes(link), "-Wall");
    assert_eq!(without_escapes("\x1b]8;;url\x1b\\x\x1b]8;;\x1b\\"), "x");
}

/// The shape GCC printed before 4.5, which had no columns.
#[test]
fn a_diagnostic_without_column_has_none() {
    let text = "a.cpp: In function 'int main()':\na.cpp:3: warning: unused variable 'x'\n";
    let diagnostic = first_diagnostic(text).unwrap();
    assert_eq!(diagnostic.place, Place { file: "/work/a.cpp".into(), line: 3, column: None });
    assert_eq!(diagnostic.rendered, text);
}

#[test]
fn a_bracket_is_an_option_only_if_it_looks_like_one() {
    assert_eq!(split_option("x [-Wall]"), ("x", Some("-Wall")));
    assert_eq!(split_option("x [misc-unused,cert-a]"), ("x", Some("misc-unused,cert-a")));
    assert_eq!(split_option("x [enabled by default]"), ("x [enabled by default]", None));
    assert_eq!(
        split_option("candidate f(T) [with T = int]"),
        ("candidate f(T) [with T = int]", None)
    );
    assert_eq!(split_option("expected ']'"), ("expected ']'", None));
    assert_eq!(split_option("m [-W#pragma-messages]"), ("m", Some("-W#pragma-messages")));
    assert_eq!(
        split_option("m [clang-diagnostic-#warnings]"),
        ("m", Some("clang-diagnostic-#warnings"))
    );
    assert_eq!(split_option("m [-Wc++98-compat]"), ("m", Some("-Wc++98-compat")));
    assert_eq!(split_option("m [-Wformat=2]"), ("m", Some("-Wformat=2")));
}

#[test]
fn a_note_without_a_diagnostic_before_stands_alone() {
    let diagnostic = first_diagnostic("a.cpp:1:9: note: '#pragma message: hello'\n").unwrap();
    assert_eq!(diagnostic.severity, Severity::Note);
    assert!(diagnostic.notes.is_empty());
}

#[test]
fn context_that_introduces_nothing_is_text() {
    let items = read_sample("In file included from a.cpp:1:\nsomething else\n");
    assert_eq!(items, [Item::Text("In file included from a.cpp:1:\nsomething else\n".into())]);
}

#[test]
fn gcc_16_source_below_a_required_from_line_belongs_to_the_diagnostic() {
    let text = include_str!("samples/gcc16-template.txt");
    let items = read_sample(text);
    assert_eq!(items.len(), 1, "{items:?}");
    let error = first_diagnostic(text).unwrap();
    assert!(error.rendered.starts_with("In file included from /work/src/template.cpp:1:\n"));
    assert!(error.rendered.contains("   12 |     return size_of(value);\n"));
}

#[test]
fn a_nested_note_without_a_place_line_has_no_place_and_a_star_is_no_bullet() {
    let text = "a.cpp:1:2: error: e\n  • first\n    • second\n      not a place\n  * star\n";
    let error = first_diagnostic(text).unwrap();
    let notes: Vec<(&str, bool)> =
        error.notes.iter().map(|note| (note.message.as_str(), note.place.is_some())).collect();
    assert_eq!(notes, [("first", false), ("second", false)]);
    assert_eq!(error.rendered, text);
}

#[test]
fn source_lines_after_context_without_a_required_from_line_stay_text() {
    let text = "In file included from a.cpp:1:\n    1 | x\n";
    assert_eq!(read_sample(text), [Item::Text(text.into())]);
}

#[test]
fn a_very_long_line_of_places_is_read_at_once() {
    let line = "1:2:".repeat(50_000);
    assert_eq!(line.len(), 200_000);
    let started = std::time::Instant::now();
    let items = read(&format!("{line}\n"), Path::new("/work"));
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    assert_eq!(joined(&items), format!("{line}\n"));
    assert!(items.iter().all(|item| matches!(item, Item::Text(_))));
}

#[test]
fn a_stray_escape_does_not_swallow_the_lines_after_it() {
    let text = "a.cpp:1:2: warning: x\x1b]8;;broken\nnext line\nb.cpp:3:4: error: y\n";
    assert_eq!(without_escapes(text), "a.cpp:1:2: warning: x\nnext line\nb.cpp:3:4: error: y\n");
    assert_eq!(without_escapes("a\x1b[31\nb\n"), "a\nb\n");
    assert_eq!(without_escapes("a\x1b]0;title"), "a");
}
