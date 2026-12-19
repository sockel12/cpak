//! Project templates: plain files whose names and contents may contain
//! `{{name}}`, `{{ident}}`, `{{cxx_std}}` and `{{license}}`.

use crate::cxx_std::CxxStd;
use crate::license::License;
use crate::name::PackageName;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateFile {
    /// Relative path with `/` separators.
    pub path: String,
    pub contents: String,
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

pub fn render(files: &[TemplateFile], values: &Values) -> Vec<TemplateFile> {
    let fill = |text: &str| {
        text.replace("{{name}}", values.name.as_str())
            // A package name may contain `-`, which C++ identifiers may not.
            .replace("{{ident}}", &values.name.identifier())
            .replace("{{cxx_std}}", values.cxx_std.year())
            .replace("{{license}}", values.license.as_str())
    };
    files
        .iter()
        .map(|file| TemplateFile { path: fill(&file.path), contents: fill(&file.contents) })
        .collect()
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
            contents: "namespace {{ident}} {} // C++{{cxx_std}}, {{license}}".to_owned(),
        }];
        let (name, license) = ("my-lib".parse().unwrap(), "ISC".parse().unwrap());
        let values = Values { name: &name, cxx_std: CxxStd::Cxx14, license: &license };
        let rendered = render(&files, &values);
        assert_eq!(rendered[0].path, "include/my-lib/my-lib.hpp");
        assert_eq!(rendered[0].contents, "namespace my_lib {} // C++14, ISC");
    }
}
