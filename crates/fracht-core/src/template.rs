//! Project templates: files whose names and contents may contain
//! `{{name}}`, `{{ident}}`, `{{cxx_std}}` and `{{license}}`. A file that is
//! not UTF-8 text, such as an image, is copied as it is.

use crate::cxx_std::CxxStd;
use crate::license::License;
use crate::manifest::Manifest;
use crate::name::{InvalidName, PackageName};
use crate::{brand, layout};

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

/// A package name with which the code a template makes would not compile.
/// A manifest may still use such a name; only generated code cannot.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("the package name `{name}` cannot be used for new code: {reason}")]
pub struct UnusableName {
    pub name: PackageName,
    pub reason: Unusable,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unusable {
    #[error("`{ident}` is a C++ keyword and cannot name the namespace `{ident}`")]
    Keyword { ident: String },
    #[error("the namespace `main` would clash with the program's function `main`")]
    Main,
    #[error("the namespace `std` belongs to the standard library")]
    Std,
}

/// Why a package of this name, made from a template, would not compile, if it would not.
pub fn unusable_name(name: &PackageName) -> Option<UnusableName> {
    let ident = name.identifier();
    if !UNUSABLE.contains(&ident.as_str()) {
        return None;
    }
    let reason = match ident.as_str() {
        "main" => Unusable::Main,
        "std" => Unusable::Std,
        _ => Unusable::Keyword { ident },
    };
    Some(UnusableName { name: name.clone(), reason })
}

/// A name that `fracht new` or `fracht init` cannot give the package.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    #[error("{0}")]
    Invalid(InvalidName),
    #[error("{error}\n  `--name {lower}` would be valid")]
    InvalidButLower { error: InvalidName, lower: String },
    #[error(
        "{error}\n  `--name {lower}` keeps the directory `{dir}` and names the package `{lower}`"
    )]
    DirInvalidButLower { error: InvalidName, dir: String, lower: String },
    #[error("{0}\n  use `--name` to give the package another name than its directory")]
    DirInvalid(InvalidName),
    #[error(
        "{manifest} names the package `{name}`, but `--name {explicit}` was given\n  \
         leave out `--name`, or change `name` in {manifest} first",
        manifest = brand::MANIFEST_FILE
    )]
    NotTheManifests { name: PackageName, explicit: String },
    #[error(
        "{reason}\n  `--name` gives the package another name, such as `my-{name}`, \
         whatever its directory is called"
    )]
    Unusable { name: PackageName, reason: String },
}

/// The name of a new package: `explicit`, given with `--name`, or else the
/// name of its directory, `dir`.
pub fn package_name(dir: &str, explicit: Option<&str>) -> Result<PackageName, NameError> {
    let lower_fits = |name: &str| {
        let lower = name.to_ascii_lowercase();
        lower.parse::<PackageName>().is_ok().then_some(lower)
    };
    if let Some(name) = explicit {
        return name.parse::<PackageName>().map_err(|error| match lower_fits(name) {
            Some(lower) => NameError::InvalidButLower { error, lower },
            None => NameError::Invalid(error),
        });
    }
    dir.parse().map_err(|error| match lower_fits(dir) {
        Some(lower) => NameError::DirInvalidButLower { error, dir: dir.to_owned(), lower },
        None => NameError::DirInvalid(error),
    })
}

/// The name of a package whose manifest exists: what it says, which
/// `explicit`, given with `--name`, may only repeat.
pub fn manifest_name(name: &PackageName, explicit: Option<&str>) -> Result<PackageName, NameError> {
    match explicit {
        Some(explicit) if explicit != name.as_str() => {
            Err(NameError::NotTheManifests { name: name.clone(), explicit: explicit.to_owned() })
        }
        _ => Ok(name.clone()),
    }
}

/// Refuses `name` if `files`, about to be written, would not build with
/// it: code in a namespace it cannot name, or a manifest that makes the
/// package depend on itself.
pub fn check_name(name: &PackageName, files: &[TemplateFile]) -> Result<(), NameError> {
    let code = [layout::SOURCE_DIR, layout::INCLUDE_DIR, layout::TEST_DIR];
    let writes_code =
        files.iter().any(|file| code.contains(&file.path.split('/').next().unwrap_or_default()));
    let mut reason =
        unusable_name(name).filter(|_| writes_code).map(|unusable| unusable.to_string());
    let manifest = files.iter().find(|file| file.path == brand::MANIFEST_FILE);
    let text = manifest.and_then(|file| std::str::from_utf8(&file.contents).ok());
    let manifest = text.and_then(|text| Manifest::parse(text).ok());
    if let Some(manifest) = manifest
        && (manifest.dependencies.contains_key(name)
            || manifest.dev_dependencies.contains_key(name)
            || manifest.build_dependencies.contains_key(name))
    {
        reason = Some(format!(
            "the package name `{name}` cannot be used: the template makes `{name}` a dependency, \
             and a package cannot depend on itself"
        ));
    }
    match reason {
        Some(reason) => Err(NameError::Unusable { name: name.clone(), reason }),
        None => Ok(()),
    }
}

/// The C and C++ files a directory has before `init`. The template's code
/// is not added next to them: a second `main`, or the template's sample
/// library compiled into the user's, is not what anyone wants.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExistingCode {
    pub in_src: bool,
    pub in_tests: bool,
    /// Relative to `src/`.
    pub main: Option<String>,
    /// Whether any of it is C.
    pub has_c: bool,
}

impl ExistingCode {
    /// From the files below `src/` and `tests/`, relative to them.
    pub fn of(src: &[String], tests: &[String]) -> Self {
        let src: Vec<&String> = src.iter().filter(|file| layout::is_code(file)).collect();
        let tests: Vec<&String> = tests.iter().filter(|file| layout::is_code(file)).collect();
        let main = src.iter().find(|file| layout::is_main_source(file)).map(|file| (*file).clone());
        let has_c = src.iter().chain(&tests).any(|file| layout::is_c_source(file));
        Self { in_src: !src.is_empty(), in_tests: !tests.is_empty(), main, has_c }
    }

    /// Whether the template's file at `path` stays out.
    pub fn keeps_out(&self, path: &str) -> bool {
        let top = path.split('/').next().unwrap_or_default();
        let sample = [layout::SOURCE_DIR, layout::INCLUDE_DIR, layout::TEST_DIR];
        // The template's tests test the template's sources, so they stay out with them.
        (self.in_src && sample.contains(&top)) || (self.in_tests && top == layout::TEST_DIR)
    }

    /// Why the template's files `left_out` were.
    pub fn explain(&self, left_out: &[&str]) -> String {
        if !self.in_src {
            return format!(
                "tests/ already has sources, so the template's tests were left out: {}",
                left_out.join(", ")
            );
        }
        let kind = match &self.main {
            Some(main) => format!("src/{main} makes the package an application"),
            None => "without src/main.cpp the package is a library; \
                     a program's source goes in src/main.cpp or src/bin/<name>.cpp"
                .to_owned(),
        };
        format!(
            "src/ already has sources, so the template's sources, headers and tests were left out: {}\n  {kind}",
            left_out.join(", ")
        )
    }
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
    fn existing_code_keeps_out_what_it_would_clash_with() {
        let files =
            |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        let none = ExistingCode::of(&files(&["README.md"]), &[]);
        assert_eq!(none, ExistingCode::default());
        assert!(!none.keeps_out("src/main.cpp"));

        let app = ExistingCode::of(&files(&["main.cpp", "notes.txt"]), &[]);
        assert_eq!(app.main.as_deref(), Some("main.cpp"));
        assert!(app.keeps_out("src/lib.cpp") && app.keeps_out("include/a.hpp"));
        assert!(app.keeps_out("tests/a.cpp") && !app.keeps_out("Fracht.toml"));
        assert_eq!(
            app.explain(&["src/main.cpp"]),
            "src/ already has sources, so the template's sources, headers and tests were left \
             out: src/main.cpp\n  src/main.cpp makes the package an application"
        );

        let tests_only = ExistingCode::of(&[], &files(&["a.c"]));
        assert!(tests_only.has_c && !tests_only.in_src);
        assert!(tests_only.keeps_out("tests/a.cpp") && !tests_only.keeps_out("src/main.cpp"));
        assert_eq!(
            tests_only.explain(&["tests/a.cpp"]),
            "tests/ already has sources, so the template's tests were left out: tests/a.cpp"
        );
    }

    #[test]
    fn keywords_main_and_std_are_unusable_names_for_new_code() {
        for name in ["class", "and-eq", "co_await", "main", "std", "new"] {
            assert!(unusable_name(&name.parse().unwrap()).is_some(), "{name}");
        }
        let reason = |name: &str| unusable_name(&name.parse().unwrap()).unwrap().reason;
        assert_eq!(reason("and-eq"), Unusable::Keyword { ident: "and_eq".to_owned() });
        assert_eq!((reason("main"), reason("std")), (Unusable::Main, Unusable::Std));
        assert_eq!(
            unusable_name(&"and-eq".parse().unwrap()).unwrap().to_string(),
            "the package name `and-eq` cannot be used for new code: \
             `and_eq` is a C++ keyword and cannot name the namespace `and_eq`"
        );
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

    #[test]
    fn a_name_comes_from_name_or_the_directory_with_a_hint_where_lowercase_fits() {
        assert_eq!(package_name("dir", Some("app")).unwrap().as_str(), "app");
        assert_eq!(package_name("app", None).unwrap().as_str(), "app");
        assert_eq!(
            package_name("dir", Some("Foo")).unwrap_err().to_string(),
            "invalid package name `Foo`: it must start with a lowercase letter from `a` to `z`\n  \
             `--name foo` would be valid"
        );
        assert_eq!(
            package_name("dir", Some("a b")).unwrap_err().to_string(),
            "invalid package name `a b`: only lowercase ASCII letters, digits, `-` and `_` are allowed"
        );
        assert_eq!(
            package_name("Foo", None).unwrap_err().to_string(),
            "invalid package name `Foo`: it must start with a lowercase letter from `a` to `z`\n  \
             `--name foo` keeps the directory `Foo` and names the package `foo`"
        );
        assert_eq!(
            package_name("a b", None).unwrap_err().to_string(),
            "invalid package name `a b`: only lowercase ASCII letters, digits, `-` and `_` are \
             allowed\n  use `--name` to give the package another name than its directory"
        );
    }

    #[test]
    fn an_existing_manifest_names_the_package() {
        let app: PackageName = "app".parse().unwrap();
        assert_eq!(manifest_name(&app, None).unwrap(), app);
        assert_eq!(manifest_name(&app, Some("app")).unwrap(), app);
        assert_eq!(
            manifest_name(&app, Some("other")).unwrap_err().to_string(),
            "Fracht.toml names the package `app`, but `--name other` was given\n  \
             leave out `--name`, or change `name` in Fracht.toml first"
        );
    }

    #[test]
    fn a_name_the_new_files_cannot_build_with_is_refused() {
        let file = |path: &str, contents: &str| TemplateFile {
            path: path.to_owned(),
            contents: contents.as_bytes().to_vec(),
        };
        let std: PackageName = "std".parse().unwrap();
        let code = [file("src/std.cpp", "")];
        assert_eq!(
            check_name(&std, &code).unwrap_err().to_string(),
            "the package name `std` cannot be used for new code: the namespace `std` belongs to \
             the standard library\n  `--name` gives the package another name, such as `my-std`, \
             whatever its directory is called"
        );
        assert_eq!(check_name(&std, &[file("README.md", "")]), Ok(()));
        let googletest: PackageName = "googletest".parse().unwrap();
        let manifest = "[package]\nname = \"googletest\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\
                        [dev-dependencies]\ngoogletest = \"1\"\n";
        assert_eq!(
            check_name(&googletest, &[file("Fracht.toml", manifest)]).unwrap_err().to_string(),
            "the package name `googletest` cannot be used: the template makes `googletest` a \
             dependency, and a package cannot depend on itself\n  `--name` gives the package \
             another name, such as `my-googletest`, whatever its directory is called"
        );
        let app: PackageName = "app".parse().unwrap();
        assert_eq!(check_name(&app, &code), Ok(()));
    }
}
