//! Project templates: files whose names and contents may contain
//! `{{name}}`, `{{ident}}`, `{{cxx_std}}` and `{{license}}`. A file that is
//! not UTF-8 text, such as an image, is copied as it is.

use crate::cxx_std::CxxStd;
use crate::license::License;
use crate::name::PackageName;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateFile {
    /// Relative path with `/` separators.
    pub path: String,
    pub contents: Vec<u8>,
}

const PLACEHOLDERS: [&str; 4] = ["name", "ident", "cxx_std", "license"];

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "template file `{file}` uses the placeholder `{{{{{placeholder}}}}}`, which fracht does not know\n  \
     the placeholders are {{{{name}}}}, {{{{ident}}}}, {{{{cxx_std}}}} and {{{{license}}}}"
)]
pub struct UnknownPlaceholder {
    pub file: String,
    pub placeholder: String,
}

/// What the placeholders stand for.
pub struct Values<'a> {
    pub name: &'a PackageName,
    pub cxx_std: CxxStd,
    pub license: &'a License,
}

/// Keywords and alternative tokens of C++ up to C++23, which cannot name the
/// namespace that templates put a package's code in, and names every program has.
#[rustfmt::skip]
const UNUSABLE: &[&str] = &[
    "alignas", "alignof", "and", "and_eq", "asm", "auto", "bitand", "bitor", "bool", "break",
    "case", "catch", "char", "char8_t", "char16_t", "char32_t", "class", "compl", "concept",
    "const", "consteval", "constexpr", "constinit", "const_cast", "continue", "co_await",
    "co_return", "co_yield", "decltype", "default", "delete", "do", "double", "dynamic_cast",
    "else", "enum", "explicit", "export", "extern", "false", "float", "for", "friend", "goto",
    "if", "inline", "int", "long", "mutable", "namespace", "new", "noexcept", "not", "not_eq",
    "nullptr", "operator", "or", "or_eq", "private", "protected", "public", "register",
    "reinterpret_cast", "requires", "return", "short", "signed", "sizeof", "static",
    "static_assert", "static_cast", "struct", "switch", "template", "this", "thread_local",
    "throw", "true", "try", "typedef", "typeid", "typename", "union", "unsigned", "using",
    "virtual", "void", "volatile", "wchar_t", "while", "xor", "xor_eq", "main", "std",
];

/// Why a package of this name, made from a template, would not compile. A
/// manifest may still use such a name; only generated code cannot.
pub fn unusable_name(name: &PackageName) -> Option<String> {
    let ident = name.identifier();
    if !UNUSABLE.contains(&ident.as_str()) {
        return None;
    }
    let reason = match ident.as_str() {
        "main" => "the namespace `main` would clash with the program's function `main`".to_owned(),
        "std" => "the namespace `std` belongs to the standard library".to_owned(),
        _ => format!("`{ident}` is a C++ keyword and cannot name the namespace `{ident}`"),
    };
    Some(format!("the package name `{name}` cannot be used for new code: {reason}"))
}

pub fn render(
    files: &[TemplateFile],
    values: &Values,
) -> Result<Vec<TemplateFile>, UnknownPlaceholder> {
    for file in files {
        let text = std::str::from_utf8(&file.contents).unwrap_or_default();
        if let Some(placeholder) =
            [file.path.as_str(), text].into_iter().find_map(unknown_placeholder)
        {
            return Err(UnknownPlaceholder { file: file.path.clone(), placeholder });
        }
    }
    let fill = |text: &str| {
        text.replace("{{name}}", values.name.as_str())
            // A package name may contain `-`, which C++ identifiers may not.
            .replace("{{ident}}", &values.name.identifier())
            .replace("{{cxx_std}}", values.cxx_std.year())
            .replace("{{license}}", values.license.as_str())
    };
    let rendered = files.iter().map(|file| {
        let contents = match std::str::from_utf8(&file.contents) {
            Ok(text) => fill(text).into_bytes(),
            Err(_) => file.contents.clone(),
        };
        TemplateFile { path: fill(&file.path), contents }
    });
    Ok(rendered.collect())
}

/// C and C++ sources and headers: where a directory has any of these, `init`
/// adds none of the template's next to them.
pub fn is_code(path: &str) -> bool {
    const EXTENSIONS: [&str; 13] =
        ["c", "cc", "cpp", "cxx", "c++", "h", "hh", "hpp", "hxx", "h++", "inl", "ipp", "tpp"];
    let file = path.rsplit('/').next().unwrap_or(path);
    file.rsplit_once('.').is_some_and(|(_, extension)| EXTENSIONS.contains(&extension))
}

/// Whether a file relative to `src/` is the program that makes a package an application.
pub fn is_main(path: &str) -> bool {
    ["main.cpp", "main.cc", "main.cxx"].contains(&path)
}

/// The lines of `wanted` that `existing` lacks, such as the entries of a
/// template's `.gitignore` that a user's own one does not have yet.
pub fn missing_lines<'a>(existing: &str, wanted: &'a str) -> Vec<&'a str> {
    let present: Vec<&str> = existing.lines().map(str::trim).collect();
    wanted
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !present.contains(line))
        .collect()
}

/// The first `{{word}}` in `text` that is not a placeholder. Braces around
/// anything but a word, as in the C++ `{{1, 2}}`, are no placeholder.
fn unknown_placeholder(text: &str) -> Option<String> {
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find("}}") else { break };
        let word = &rest[..end];
        let is_word = word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if is_word && !PLACEHOLDERS.contains(&word) {
            return Some(word.to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_main_and_std_are_unusable_names_for_new_code() {
        for name in ["class", "and-eq", "co_await", "main", "std", "new"] {
            assert!(unusable_name(&name.parse().unwrap()).is_some(), "{name}");
        }
        for name in ["classy", "my-class", "standard", "hello"] {
            assert_eq!(unusable_name(&name.parse().unwrap()), None, "{name}");
        }
    }

    #[test]
    fn placeholders_are_filled_in_paths_and_contents() {
        let files = [TemplateFile {
            path: "include/{{name}}/{{name}}.hpp".to_owned(),
            contents: b"namespace {{ident}} {} // C++{{cxx_std}}, {{license}} {{1, 2}}".to_vec(),
        }];
        let (name, license) = ("my-lib".parse().unwrap(), "ISC".parse().unwrap());
        let values = Values { name: &name, cxx_std: CxxStd::Cxx14, license: &license };
        let rendered = render(&files, &values).unwrap();
        assert_eq!(rendered[0].path, "include/my-lib/my-lib.hpp");
        assert_eq!(rendered[0].contents, b"namespace my_lib {} // C++14, ISC {{1, 2}}");
    }

    #[test]
    fn code_and_main_are_recognized() {
        assert!(
            is_code("app.cpp") && is_code("detail/x.hpp") && is_code("a.c") && is_code("i.inl")
        );
        assert!(!is_code("README.md") && !is_code("Makefile") && !is_code("data.json"));
        assert!(is_main("main.cpp") && !is_main("bin/main.cpp") && !is_main("main.hpp"));
    }

    #[test]
    fn missing_lines_keeps_order_and_ignores_what_is_there() {
        assert_eq!(missing_lines("my ignore\n/.cache\n", "/build\n/.cache\n"), ["/build"]);
        assert_eq!(missing_lines("/build\n/.cache", "/build\n\n/.cache\n"), Vec::<&str>::new());
    }

    #[test]
    fn binary_file_is_copied_unchanged_and_unknown_placeholder_is_named() {
        let (name, license) = ("app".parse().unwrap(), "MIT".parse().unwrap());
        let values = Values { name: &name, cxx_std: CxxStd::Cxx17, license: &license };
        let image = vec![0x89, b'P', b'N', b'G', 0xff, b'{', b'{', b'x', b'}', b'}'];
        let binary = TemplateFile { path: "{{name}}.png".to_owned(), contents: image.clone() };
        let rendered = render(std::slice::from_ref(&binary), &values).unwrap();
        assert_eq!((rendered[0].path.as_str(), &rendered[0].contents), ("app.png", &image));

        let typo = TemplateFile { path: "README.md".to_owned(), contents: b"# {{nmae}}".to_vec() };
        let error = render(&[binary, typo], &values).unwrap_err();
        assert_eq!(error.file, "README.md");
        assert_eq!(error.placeholder, "nmae");
        assert!(error.to_string().contains("placeholder `{{nmae}}`"), "{error}");
    }
}
