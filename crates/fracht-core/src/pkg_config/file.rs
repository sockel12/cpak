//! Reading one `.pc` file: variables, `${var}` expansion and the fields
//! fracht uses.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use super::words;
use crate::version::Version;

/// The longest a value may be once its variables are expanded. Each
/// variable may hold two others, so without a limit a file of a few lines
/// expands into gigabytes.
pub const MAX_EXPANDED: usize = 64 << 10;

/// A `.pc` file with its variables expanded and its flags split into words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PcFile {
    pub path: PathBuf,
    pub name: Option<String>,
    /// As written; see [`lenient_version`].
    pub version: Option<String>,
    pub requires: Vec<Required>,
    pub requires_private: Vec<Required>,
    pub cflags: Vec<String>,
    pub libs: Vec<String>,
    pub libs_private: Vec<String>,
    /// The variable `prefix`, where the library is installed, if the file sets it.
    pub prefix: Option<String>,
    /// Every variable the file sets, expanded, such as `libexecdir`.
    pub variables: BTreeMap<String, String>,
}

/// A module named under `Requires:`, with the versions it may have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Required {
    pub module: String,
    pub constraint: Option<Constraint>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Constraint {
    pub comparison: Comparison,
    pub version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    Less,
    LessOrEqual,
    Equal,
    NotEqual,
    GreaterOrEqual,
    Greater,
}

impl Comparison {
    fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "<" => Self::Less,
            "<=" => Self::LessOrEqual,
            "=" | "==" => Self::Equal,
            "!=" => Self::NotEqual,
            ">=" => Self::GreaterOrEqual,
            ">" => Self::Greater,
            _ => return None,
        })
    }

    fn holds(self, ordering: Ordering) -> bool {
        match self {
            Self::Less => ordering.is_lt(),
            Self::LessOrEqual => ordering.is_le(),
            Self::Equal => ordering.is_eq(),
            Self::NotEqual => ordering.is_ne(),
            Self::GreaterOrEqual => ordering.is_ge(),
            Self::Greater => ordering.is_gt(),
        }
    }
}

impl fmt::Display for Constraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let comparison = match self.comparison {
            Comparison::Less => "<",
            Comparison::LessOrEqual => "<=",
            Comparison::Equal => "=",
            Comparison::NotEqual => "!=",
            Comparison::GreaterOrEqual => ">=",
            Comparison::Greater => ">",
        };
        write!(f, "{comparison} {}", self.version)
    }
}

impl Constraint {
    /// Compares the leading numbers of both versions, the shorter padded
    /// with zeros. A version without any satisfies nothing but `=` to the same text.
    pub fn allows(&self, found: Option<&str>) -> bool {
        let Some(found) = found else { return false };
        let (mut have, mut want) = (numbers(found), numbers(&self.version));
        if have.is_empty() || want.is_empty() {
            return self.comparison.holds(found.trim().cmp(self.version.trim()))
                && matches!(self.comparison, Comparison::Equal | Comparison::NotEqual);
        }
        let length = have.len().max(want.len());
        have.resize(length, 0);
        want.resize(length, 0);
        self.comparison.holds(have.cmp(&want))
    }
}

/// The dotted numbers a version starts with: `3.0.2g` is 3.0.2, `6.5` is 6.5.
fn numbers(text: &str) -> Vec<u64> {
    let mut numbers = Vec::new();
    for part in text.trim().split('.') {
        let digits = part.find(|c: char| !c.is_ascii_digit()).unwrap_or(part.len());
        let Ok(number) = part[..digits].parse() else { break };
        numbers.push(number);
        if digits < part.len() {
            break;
        }
    }
    numbers
}

/// A `Version:` as a version that requirements can be checked against:
/// its leading numbers, padded to three. `None` if it starts with no number.
pub fn lenient_version(text: &str) -> Option<Version> {
    let numbers = numbers(text);
    let part = |index: usize| numbers.get(index).copied().unwrap_or(0);
    (!numbers.is_empty()).then(|| Version::new(part(0), part(1), part(2)))
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{}, line {line}: {problem}", path.display())]
pub struct PcFileError {
    pub path: PathBuf,
    pub line: usize,
    pub problem: String,
}

impl PcFile {
    /// Reads the text of the file at `path`, whose directory is `${pcfiledir}`.
    pub fn parse(path: &Path, text: &str) -> Result<Self, PcFileError> {
        let error =
            |line: usize, problem: String| PcFileError { path: path.to_owned(), line, problem };
        let mut variables = BTreeMap::new();
        let dir = path.parent().unwrap_or(Path::new(""));
        variables.insert("pcfiledir".to_owned(), dir.to_string_lossy().into_owned());
        variables.insert("pc_sysrootdir".to_owned(), "/".to_owned());
        let mut file = Self { path: path.to_owned(), ..Self::default() };
        for (line, text) in logical_lines(text) {
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            let key_end = text
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                .unwrap_or(text.len());
            let (key, rest) = text.split_at(key_end);
            let rest = rest.trim_start();
            let (is_variable, value) = match rest.chars().next() {
                Some('=') if !key.is_empty() => (true, rest[1..].trim()),
                Some(':') if !key.is_empty() => (false, rest[1..].trim()),
                _ => {
                    return Err(error(
                        line,
                        format!(
                            "`{text}` is neither a variable such as `prefix=/usr` \
                             nor a field such as `Libs: -lz`"
                        ),
                    ));
                }
            };
            let value = expand(value, &variables).map_err(|problem| {
                let problem = match problem {
                    Expansion::TooLong => {
                        let what = if is_variable {
                            format!("variable `{key}`")
                        } else {
                            format!("`{key}:`")
                        };
                        format!(
                            "{what} would be longer than {} KiB once its variables are \
                             expanded, the most fracht accepts; correct the file",
                            MAX_EXPANDED >> 10
                        )
                    }
                    Expansion::Invalid(problem) => problem,
                };
                error(line, problem)
            })?;
            if is_variable {
                if key == "prefix" {
                    file.prefix = Some(value.clone());
                }
                file.variables.insert(key.to_owned(), value.clone());
                variables.insert(key.to_owned(), value);
                continue;
            }
            let split = |value: &str| {
                words::split(value)
                    .map_err(|problem| error(line, format!("in `{key}:`, {problem}")))
            };
            let required = |value: &str| {
                parse_requires(value)
                    .map_err(|problem| error(line, format!("in `{key}:`, {problem}")))
            };
            match key {
                "Name" => file.name = Some(value),
                "Version" => file.version = Some(value),
                "Requires" => file.requires = required(&value)?,
                "Requires.private" => file.requires_private = required(&value)?,
                "Cflags" | "CFlags" => file.cflags = split(&value)?,
                "Libs" => file.libs = split(&value)?,
                "Libs.private" => file.libs_private = split(&value)?,
                _ => {}
            }
        }
        Ok(file)
    }
}

/// The lines of the file with comments removed and continued lines
/// joined, each with the number of its first line.
fn logical_lines(text: &str) -> Vec<(usize, String)> {
    let mut lines = Vec::new();
    let (mut current, mut start, mut number) = (String::new(), 1, 1);
    let mut in_comment = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                lines.push((start, std::mem::take(&mut current)));
                in_comment = false;
                number += 1;
                start = number;
            }
            '\r' => {}
            _ if in_comment => {}
            '#' => in_comment = true,
            '\\' => match chars.peek() {
                Some('\n') => {
                    chars.next();
                    number += 1;
                }
                Some('\r') => {
                    chars.next();
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    number += 1;
                }
                Some('#') => {
                    chars.next();
                    current.push('#');
                }
                _ => current.push('\\'),
            },
            c => current.push(c),
        }
    }
    lines.push((start, current));
    lines
}

enum Expansion {
    Invalid(String),
    TooLong,
}

impl From<String> for Expansion {
    fn from(problem: String) -> Self {
        Self::Invalid(problem)
    }
}

fn expand(value: &str, variables: &BTreeMap<String, String>) -> Result<String, Expansion> {
    let mut expanded = String::new();
    let mut rest = value;
    let push = |expanded: &mut String, text: &str| {
        if expanded.len().saturating_add(text.len()) > MAX_EXPANDED {
            return Err(Expansion::TooLong);
        }
        expanded.push_str(text);
        Ok(())
    };
    while let Some(dollar) = rest.find('$') {
        push(&mut expanded, &rest[..dollar])?;
        let after = &rest[dollar + 1..];
        if let Some(after) = after.strip_prefix('$') {
            expanded.push('$');
            rest = after;
        } else if let Some(name) = after.strip_prefix('{') {
            let end = name
                .find('}')
                .ok_or_else(|| format!("`${{` without a closing `}}` in `{value}`"))?;
            let name = &name[..end];
            let Some(defined) = variables.get(name) else {
                return Err(Expansion::Invalid(format!(
                    "`${{{name}}}` is not defined; define `{name}=…` above this line"
                )));
            };
            push(&mut expanded, defined)?;
            rest = &after[end + 2..];
        } else {
            expanded.push('$');
            rest = after;
        }
    }
    push(&mut expanded, rest)?;
    Ok(expanded)
}

/// What is wrong with the value of a `Requires:` line.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
enum RequiresError {
    #[error("`{rest}` has a comparison without a module name before it")]
    NoModule { rest: String },
    #[error("`{operator}` after `{module}` is not a comparison; use <, <=, =, !=, >= or >")]
    NotAComparison { operator: String, module: String },
    #[error("`{module} {operator}` has no version after the comparison")]
    NoVersion { module: String, operator: String },
}

/// `foo >= 1.2, bar baz`: names separated by commas or spaces, each with an
/// optional comparison and version.
fn parse_requires(text: &str) -> Result<Vec<Required>, RequiresError> {
    let is_separator = |c: char| c.is_whitespace() || c == ',';
    let is_operator = |c: char| matches!(c, '<' | '>' | '=' | '!');
    let mut required = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(is_separator);
        if rest.is_empty() {
            return Ok(required);
        }
        let end = rest.find(|c: char| is_separator(c) || is_operator(c)).unwrap_or(rest.len());
        let (module, after) = rest.split_at(end);
        if module.is_empty() {
            return Err(RequiresError::NoModule { rest: rest.to_owned() });
        }
        let after_space = after.trim_start();
        let operator_end = after_space.find(|c: char| !is_operator(c)).unwrap_or(after_space.len());
        let constraint = if operator_end == 0 {
            rest = after;
            None
        } else {
            let operator = &after_space[..operator_end];
            let comparison =
                Comparison::parse(operator).ok_or_else(|| RequiresError::NotAComparison {
                    operator: operator.to_owned(),
                    module: module.to_owned(),
                })?;
            let version_text = after_space[operator_end..].trim_start();
            let version_end = version_text.find(is_separator).unwrap_or(version_text.len());
            let version = &version_text[..version_end];
            if version.is_empty() {
                return Err(RequiresError::NoVersion {
                    module: module.to_owned(),
                    operator: operator.to_owned(),
                });
            }
            rest = &version_text[version_end..];
            Some(Constraint { comparison, version: version.to_owned() })
        };
        required.push(Required { module: module.to_owned(), constraint });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PcFile {
        let text = super::super::fixture(name);
        assert!(!text.is_empty(), "{name}");
        PcFile::parse(Path::new("/pc").join(name).as_path(), text).unwrap()
    }

    #[test]
    fn conan_1_files_quote_their_directories_and_carry_run_paths() {
        let zlib = fixture("conan1/zlib.pc");
        let prefix =
            "/root/.conan/data/zlib/1.3.1/_/_/package/1748639999ed79b998e4fe4a6d292ed8e874736a";
        assert_eq!(zlib.name.as_deref(), Some("zlib"));
        assert_eq!(zlib.version.as_deref(), Some("1.3.1"));
        assert_eq!(zlib.prefix.as_deref(), Some(prefix));
        assert_eq!(zlib.cflags, [format!("-I{prefix}/include")]);
        assert_eq!(
            zlib.libs,
            [format!("-L{prefix}/lib"), "-lz".to_owned(), format!("-Wl,-rpath,{prefix}/lib")]
        );

        let fmt = fixture("conan1/fmt.pc");
        assert_eq!(fmt.prefix, None);
        assert!(fmt.libs.is_empty() && fmt.cflags.is_empty());
        assert_eq!(fmt.requires, [Required { module: "_fmt".to_owned(), constraint: None }]);
        let inner = fixture("conan1/_fmt.pc");
        assert_eq!(inner.name.as_deref(), Some("fmt-_fmt"), "the name is not the file's");
        assert!(inner.cflags.contains(&"-DFMT_SHARED".to_owned()));
        assert_eq!(&inner.libs[1..3], ["-lfmt", "-lm"]);

        let filesystem = fixture("conan1/boost_filesystem.pc");
        let modules: Vec<&str> = filesystem.requires.iter().map(|r| r.module.as_str()).collect();
        assert_eq!(modules, ["boost_atomic", "boost_system", "_libboost"]);
    }

    #[test]
    fn a_value_that_expands_beyond_the_limit_is_refused_by_name() {
        let mut doubling = "v0=xxxxxxxx\n".to_owned();
        for n in 1..26 {
            doubling.push_str(&format!("v{n}=${{v{}}}${{v{}}}\n", n - 1, n - 1));
        }
        doubling.push_str("Name: bomb\nVersion: 1\nCflags: ${v25}\n");
        let path = Path::new("/pc/bomb.pc");
        let started = std::time::Instant::now();
        let error = PcFile::parse(path, &doubling).unwrap_err().to_string();
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(
            error,
            "/pc/bomb.pc, line 15: variable `v14` would be longer than 64 KiB once its \
             variables are expanded, the most fracht accepts; correct the file"
        );
        let field = format!("big={}\nCflags: ${{big}}${{big}}\n", "x".repeat(MAX_EXPANDED / 2 + 1));
        let error = PcFile::parse(path, &field).unwrap_err().to_string();
        assert!(error.contains("line 2: `Cflags:` would be longer than 64 KiB"), "{error}");
        let largest = format!("big={}\n", "x".repeat(MAX_EXPANDED));
        assert_eq!(PcFile::parse(path, &largest).unwrap().variables["big"].len(), MAX_EXPANDED);
    }

    #[test]
    fn conan_2_files_name_components_and_object_files() {
        let fmt = fixture("conan2/fmt.pc");
        assert_eq!(fmt.libs, ["-L/root/.conan2/p/fmtbc68673ffdcc3/p/lib"]);
        assert_eq!(fmt.requires[0].module, "fmt-_fmt");
        let filesystem = fixture("conan2/boost-filesystem.pc");
        assert_eq!(filesystem.requires.len(), 3);
        let core = fixture("conan2/Qt6Core.pc");
        assert_eq!(
            core.cflags,
            [
                "-I/root/.conan2/p/qtff5460ce03a9d/p/include",
                "-I/root/.conan2/p/qtff5460ce03a9d/p/include/QtCore",
                "-fPIC",
                "-DQT_CORE_LIB",
                "-DQT_NO_DEBUG"
            ]
        );
        assert_eq!(core.requires.len(), 6);
        let widgets = fixture("conan2/Qt6Widgets.pc");
        assert_eq!(widgets.libs.len(), 10);
        assert!(widgets.libs[2].ends_with("qrc_qstyle_init.cpp.o"));
    }

    #[test]
    fn variables_comments_and_continued_lines_are_read() {
        let text = "# a comment\n\
                    prefix=/opt/x # trailing\n\
                    libdir=${prefix}/lib\n\
                    \n\
                    Name: x\n\
                    Description: has a \\# hash\n\
                    Version: 2.9\n\
                    Requires: a >= 1.2, b,c<3 d\n\
                    Requires.private: e = 1\n\
                    Cflags: -I${pcfiledir}/../include \\\n  -DX=\"$$HOME\"\n\
                    Libs: -L${libdir} -lx\n\
                    Libs.private: -lm\n\
                    URL: http://example.com/x#anchor";
        let file = PcFile::parse(Path::new("/usr/lib/pkgconfig/x.pc"), text).unwrap();
        assert_eq!(file.prefix.as_deref(), Some("/opt/x"));
        assert_eq!(file.variables["libdir"], "/opt/x/lib");
        assert!(!file.variables.contains_key("Name"));
        assert_eq!(file.cflags, ["-I/usr/lib/pkgconfig/../include", "-DX=$HOME"]);
        assert_eq!(file.libs, ["-L/opt/x/lib", "-lx"]);
        assert_eq!(file.libs_private, ["-lm"]);
        let requires: Vec<String> = file
            .requires
            .iter()
            .map(|r| match &r.constraint {
                Some(constraint) => format!("{} {constraint}", r.module),
                None => r.module.clone(),
            })
            .collect();
        assert_eq!(requires, ["a >= 1.2", "b", "c < 3", "d"]);
        assert_eq!(file.requires_private[0].constraint.as_ref().unwrap().to_string(), "= 1");
    }

    #[test]
    fn a_broken_file_is_an_error_at_its_line() {
        let path = Path::new("/pc/bad.pc");
        for (text, line, problem) in [
            ("Name: x\nthis is not a line\n", 2, "is neither a variable"),
            ("Name: x\nLibs: -L${libdir}\n", 2, "`${libdir}` is not defined"),
            ("a=1\n\nCflags: -I\"x\n", 3, "in `Cflags:`, a double quote is not closed"),
            ("Requires: a =>\n", 1, "`=>` after `a` is not a comparison"),
            ("Requires: a >=\n", 1, "`a >=` has no version"),
            ("x=${y\n", 1, "without a closing"),
            ("Cflags: \\\n -I'x\n", 1, "single quote"),
        ] {
            let error = PcFile::parse(path, text).unwrap_err();
            assert_eq!(error.line, line, "{text}: {error}");
            let message = error.to_string();
            assert!(message.starts_with(&format!("/pc/bad.pc, line {line}: ")), "{message}");
            assert!(message.contains(problem), "{message}");
        }
    }

    #[test]
    fn versions_are_read_by_their_leading_numbers() {
        let read = |text: &str| lenient_version(text).map(|version| version.to_string());
        for (text, version) in [
            ("1.2.11", Some("1.2.11")),
            ("6.5", Some("6.5.0")),
            ("1.83.0", Some("1.83.0")),
            ("3.0.2g", Some("3.0.2")),
            ("2.9", Some("2.9.0")),
            ("7", Some("7.0.0")),
            ("1.2.3.4", Some("1.2.3")),
            ("2.0-beta", Some("2.0.0")),
            ("cci.20210118", None),
            ("", None),
        ] {
            assert_eq!(read(text).as_deref(), version, "{text}");
        }
    }

    #[test]
    fn constraints_compare_leading_numbers() {
        let constraint =
            |comparison, version: &str| Constraint { comparison, version: version.to_owned() };
        let at_least = constraint(Comparison::GreaterOrEqual, "1.2");
        assert!(at_least.allows(Some("1.2.0")) && at_least.allows(Some("1.10")));
        assert!(!at_least.allows(Some("1.1.9")) && !at_least.allows(None));
        assert!(!at_least.allows(Some("unknown")));
        assert!(constraint(Comparison::Less, "3").allows(Some("2.99")));
        assert!(constraint(Comparison::Equal, "1.0").allows(Some("1")));
        assert!(constraint(Comparison::NotEqual, "1.0").allows(Some("1.0.1")));
        assert!(constraint(Comparison::Equal, "cci.1").allows(Some("cci.1")));
        assert!(!constraint(Comparison::Greater, "cci.1").allows(Some("cci.2")));
    }
}
