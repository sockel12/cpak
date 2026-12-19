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
