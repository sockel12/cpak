//! `[[generate]]`: a program, such as Qt's `moc` or `protoc`, that writes
//! source files before a package is compiled. A step runs once for each file
//! that `for-each` matches, or once for all its `inputs`; its outputs lie in
//! a directory of its own below the build directory.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::layout;
use crate::name::PackageName;
use crate::path::RelativePath;
use crate::pattern;
use crate::pkg_config::ModuleName;
use crate::plan::{BuildPlan, Step};
use crate::scan::{Placeholder, Token, scan};

/// Below the output directory of a unit: a directory per package, and in it one per step.
pub const GENERATED_DIR: &str = "generated";

/// Below a step's directory: the files that `${depfile}` stands for, which
/// the step's outputs may not use.
pub const DEPFILE_DIR: &str = ".depfiles";

const ESCAPE: &str = "write `$$` for a `$` of its own";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    Text(String),
    Input,
    Stem,
    /// Counted from 0.
    Output(usize),
    OutputDir,
    Depfile,
    PackageDir,
    PkgConfig {
        module: ModuleName,
        variable: String,
    },
    Bin(BinRef),
}

/// `${bin:<package>}` or `${bin:<package>:<program>}`: a program that fracht
/// builds from a build-dependency.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BinRef {
    pub package: PackageName,
    /// Written only for a program not named like the package.
    pub program: Option<PackageName>,
}

impl BinRef {
    /// The name of the program.
    pub fn program(&self) -> &PackageName {
        self.program.as_ref().unwrap_or(&self.package)
    }
}

impl fmt::Display for BinRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.program {
            Some(program) => write!(f, "${{bin:{}:{program}}}", self.package),
            None => write!(f, "${{bin:{}}}", self.package),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Tool,
    Args,
    Outputs,
}

impl Field {
    fn known(self) -> &'static str {
        match self {
            Self::Tool => {
                "the placeholders of `tool` are `${pkg-config:<module>:<variable>}`, \
                 `${bin:<package>}` and `${package-dir}`"
            }
            Self::Args => {
                "the placeholders of `args` are `${input}`, `${stem}`, `${output}`, \
                 `${output:<n>}`, `${output-dir}`, `${depfile}`, `${bin:<package>}` and `${package-dir}`"
            }
            Self::Outputs => "the placeholder of `outputs` is `${stem}`",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Tool => "tool",
            Self::Args => "args",
            Self::Outputs => "outputs",
        }
    }
}

/// The placeholder `found`, if `field` takes it; `Err` says why not.
fn placeholder(found: Placeholder<'_>, field: Field, text: &str) -> Result<Piece, TemplateError> {
    let name = found.raw;
    let piece = match name {
        "input" => Some((Piece::Input, field == Field::Args)),
        "stem" => Some((Piece::Stem, field != Field::Tool)),
        "output" => Some((Piece::Output(0), field == Field::Args)),
        "output-dir" => Some((Piece::OutputDir, field == Field::Args)),
        "depfile" => Some((Piece::Depfile, field == Field::Args)),
        "package-dir" => Some((Piece::PackageDir, field != Field::Outputs)),
        _ => None,
    };
    let owned = || (name.to_owned(), text.to_owned());
    let piece = match (piece, found.arguments().map(|arguments| (found.name(), arguments))) {
        (Some(piece), _) => Some(piece),
        (None, Some(("output", number))) => {
            let at = number.parse::<usize>().ok().filter(|&at| at > 0).ok_or_else(|| {
                let (name, text) = owned();
                TemplateError::NoSuchOutput { name, text }
            })?;
            Some((Piece::Output(at - 1), field == Field::Args))
        }
        (None, Some(("bin", rest))) => {
            let (package, program) = match rest.split_once(':') {
                Some((package, program)) => (package, Some(program)),
                None => (rest, None),
            };
            let invalid = |what: &'static str, problem: String| {
                let (name, text) = owned();
                TemplateError::InvalidBin { name, text, what, problem }
            };
            let package = package
                .parse::<PackageName>()
                .map_err(|problem| invalid("no package", problem.to_string()))?;
            let program = program
                .map(|program| program.parse::<PackageName>())
                .transpose()
                .map_err(|problem| invalid("no program", problem.to_string()))?;
            // In `outputs` it is refused where the step's name is known.
            Some((Piece::Bin(BinRef { package, program }), true))
        }
        (None, Some(("pkg-config", rest))) => {
            let (module, variable) = rest.split_once(':').ok_or_else(|| {
                let (name, text) = owned();
                TemplateError::NoVariable { name, text }
            })?;
            let module = module.parse::<ModuleName>().map_err(|problem| {
                let (name, text) = owned();
                TemplateError::InvalidModule { name, text, problem: problem.to_string() }
            })?;
            let is_variable = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
            if variable.is_empty() || !variable.chars().all(is_variable) {
                let (name, text) = owned();
                return Err(TemplateError::InvalidVariable {
                    name,
                    text,
                    variable: variable.to_owned(),
                });
            }
            let piece = Piece::PkgConfig { module, variable: variable.to_owned() };
            Some((piece, field == Field::Tool))
        }
        _ => None,
    };
    let (name, text) = owned();
    match piece {
        Some((piece, true)) => Ok(piece),
        Some((_, false)) => {
            Err(TemplateError::NotInField { name, text, key: field.key(), known: field.known() })
        }
        None => Err(TemplateError::Unknown { name, text, known: field.known() }),
    }
}

/// Why the text of a `tool`, `args` or `outputs` entry has a placeholder it
/// cannot have.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    #[error("`${{` without a closing `}}` in {text:?}; {known}; {ESCAPE}", ESCAPE = ESCAPE)]
    Unterminated { text: String, known: &'static str },
    #[error(
        "`${{{name}}}` in {text:?} names no output; outputs are counted from 1, \
         as in `${{output:2}}`"
    )]
    NoSuchOutput { name: String, text: String },
    #[error(
        "`${{{name}}}` in {text:?} names {what}: {problem}\n  \
         write `${{bin:<package>}}` for the program named like the package, \
         or `${{bin:<package>:<program>}}` for another one"
    )]
    InvalidBin { name: String, text: String, what: &'static str, problem: String },
    #[error(
        "`${{{name}}}` in {text:?} names no variable; write \
         `${{pkg-config:<module>:<variable>}}`, such as `${{pkg-config:Qt6Core:libexecdir}}`"
    )]
    NoVariable { name: String, text: String },
    #[error("`${{{name}}}` in {text:?}: {problem}")]
    InvalidModule { name: String, text: String, problem: String },
    #[error(
        "`${{{name}}}` in {text:?} names the variable `{variable}`, but a variable \
         of a .pc file is made of letters, digits, `_` and `.`"
    )]
    InvalidVariable { name: String, text: String, variable: String },
    #[error(
        "`${{{name}}}` in {text:?} cannot stand in `{key}`; {known}; {ESCAPE}",
        ESCAPE = ESCAPE
    )]
    NotInField { name: String, text: String, key: &'static str, known: &'static str },
    #[error("unknown placeholder `${{{name}}}` in {text:?}; {known}; {ESCAPE}", ESCAPE = ESCAPE)]
    Unknown { name: String, text: String, known: &'static str },
}

/// Text with placeholders, checked for `field` when it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Template {
    text: String,
    pieces: Vec<Piece>,
}

impl Template {
    fn parse(text: String, field: Field) -> Result<Self, TemplateError> {
        let mut pieces = Vec::new();
        for token in scan(&text) {
            let unterminated =
                |_| TemplateError::Unterminated { text: text.clone(), known: field.known() };
            match token.map_err(unterminated)? {
                Token::Text(plain) => pieces.push(Piece::Text(plain)),
                Token::Placeholder(found) => pieces.push(placeholder(found, field, &text)?),
            }
        }
        Ok(Self { text, pieces })
    }

    fn has(&self, wanted: impl Fn(&Piece) -> bool) -> bool {
        self.pieces.iter().any(wanted)
    }

    /// The text with each placeholder replaced by what `value` says it stands for.
    fn expand<E>(&self, mut value: impl FnMut(&Piece) -> Result<String, E>) -> Result<String, E> {
        let mut expanded = String::new();
        for piece in &self.pieces {
            match piece {
                Piece::Text(text) => expanded.push_str(text),
                other => expanded.push_str(&value(other)?),
            }
        }
        Ok(expanded)
    }
}

/// What is wrong with a `[[generate]]` table or one of its values.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TableError {
    #[error(transparent)]
    Template(#[from] TemplateError),
    #[error("`tool` is empty; name a program, such as \"moc\", or its file")]
    EmptyTool,
    #[error("an output is empty; name the file the tool writes")]
    EmptyOutput,
    #[error(
        "the output `{text}` is not a file name or a relative path with `/` separators\n  \
         outputs lie in the step's own directory; name them relative to it, such as `moc_${{stem}}.cpp`"
    )]
    OutputNotRelative { text: String },
    #[error(
        "the output `{text}` lies in `{DEPFILE_DIR}`, where fracht puts the file that `${{depfile}}` stands for\n  \
         name the output below another directory of the step's"
    )]
    OutputInDepfileDir { text: String },
    #[error(
        "the output `{text}` leaves the step's own directory or has an empty part\n  \
         outputs are file names, or paths without `.` and `..`, below the step's own directory"
    )]
    OutputLeavesDirectory { text: String },
    #[error(
        "`containing` has {word:?}, which is not an identifier\n  \
         a file is chosen if it has one of the words as a whole identifier, such as `Q_OBJECT`"
    )]
    NotAnIdentifier { word: String },
    #[error(
        "[[generate]] `{name}` has both `for-each` and `inputs`\n  \
         `for-each` runs the tool once for each file it matches, `inputs` once for all; keep one"
    )]
    BothForms { name: PackageName },
    #[error(
        "[[generate]] `{name}` has neither `for-each` nor `inputs`\n  \
         name the files the tool reads: for-each = \"include/**/*.hpp\" runs it once for each, \
         inputs = [\"resources/app.qrc\"] once for all"
    )]
    NoForm { name: PackageName },
    #[error(
        "`containing` of [[generate]] `{name}` chooses among the files of `for-each`, \
         but the step has `inputs`\n  \
         use for-each = \"<pattern>\" to run the tool for each chosen file, or remove `containing`"
    )]
    ContainingWithInputs { name: PackageName },
    #[error(
        "`tool` of [[generate]] `{name}` is {tool:?}, but a program that fracht builds stands alone in `tool`\n  \
         write tool = \"{bin}\", and put what else the tool needs into `args`"
    )]
    BinNotAlone { name: PackageName, tool: String, bin: String },
    #[error(
        "`{bin}` in `outputs` of [[generate]] `{name}` stands for a program, \
         but {text:?} names a file the tool writes\n  \
         `${{bin:…}}` stands in `tool` and `args` only; name the output relative to the step's directory"
    )]
    BinInOutput { name: PackageName, bin: String, text: String },
    #[error(
        "[[generate]] `{name}` lists no `outputs`\n  \
         name the files the tool writes, such as outputs = [\"moc_${{stem}}.cpp\"]"
    )]
    NoOutputs { name: PackageName },
    #[error(
        "[[generate]] `{name}` lists the output `{output}` twice\n  \
         every output is a file of its own; remove one"
    )]
    DuplicateOutput { name: PackageName, output: String },
    #[error(
        "{text:?} in `{key}` of [[generate]] `{name}` stands for the file of one run, \
         but the step has `inputs` and runs once for all of them\n  \
         `${{input}}` and `${{stem}}` need for-each = \"<pattern>\"; \
         name the files in `args` as they are"
    )]
    PerFileWithInputs { text: String, key: &'static str, name: PackageName },
    #[error(
        "{text:?} in `args` of [[generate]] `{name}` names output {number}, \
         but `outputs` lists {listed}\n  add the output, or name one that is listed"
    )]
    OutputBeyondList { text: String, name: PackageName, number: usize, listed: usize },
}

/// `tool`: a program searched for in `PATH`, or a file.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Tool(Template);

/// Where a tool is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolKind<'a> {
    /// A plain name, searched for in the `PATH` fracht runs with.
    Program(&'a str),
    /// A path, relative to the package directory unless it is absolute.
    File,
    /// A program that fracht builds from a build-dependency.
    Built(&'a BinRef),
}

impl Tool {
    pub fn as_str(&self) -> &str {
        &self.0.text
    }

    pub fn kind(&self) -> ToolKind<'_> {
        if let [Piece::Bin(bin)] = self.0.pieces.as_slice() {
            return ToolKind::Built(bin);
        }
        let plain = self.0.pieces.iter().all(|piece| matches!(piece, Piece::Text(_)));
        if plain && !self.0.text.contains('/') {
            ToolKind::Program(&self.0.text)
        } else {
            ToolKind::File
        }
    }

    /// The file of a tool that lies in the package, relative to its directory.
    pub fn in_package(&self) -> Option<String> {
        if let ToolKind::Program(_) | ToolKind::Built(_) = self.kind() {
            return None;
        }
        const DIR: &str = "\0";
        let text = self
            .0
            .expand(|piece| match piece {
                Piece::PackageDir => Ok(DIR.to_owned()),
                Piece::PkgConfig { .. } | Piece::Bin(_) => Err(()),
                _ => Ok(String::new()),
            })
            .ok()?;
        let relative = match text.strip_prefix(DIR) {
            Some(rest) => rest.trim_start_matches('/'),
            None if text.starts_with('/') => return None,
            None => &text,
        };
        let parts: Vec<&str> =
            relative.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
        if parts.is_empty() || parts.iter().any(|part| *part == ".." || part.contains(DIR)) {
            return None;
        }
        Some(parts.join("/"))
    }

    /// The pkg-config modules and variables that the path reads.
    pub fn variables(&self) -> impl Iterator<Item = (&ModuleName, &str)> {
        self.0.pieces.iter().filter_map(|piece| match piece {
            Piece::PkgConfig { module, variable } => Some((module, variable.as_str())),
            _ => None,
        })
    }

    /// The file a tool of [`ToolKind::File`] names. `variable` gives the value of a
    /// variable of a pkg-config module.
    pub fn file<E>(
        &self,
        package_dir: &Path,
        mut variable: impl FnMut(&ModuleName, &str) -> Result<String, E>,
    ) -> Result<PathBuf, E> {
        let text = self.0.expand(|piece| match piece {
            Piece::PackageDir => Ok(package_dir.to_string_lossy().into_owned()),
            Piece::PkgConfig { module, variable: name } => variable(module, name),
            _ => Ok(String::new()),
        })?;
        Ok(package_dir.join(text))
    }
}

impl TryFrom<String> for Tool {
    type Error = TableError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        if text.trim().is_empty() {
            return Err(TableError::EmptyTool);
        }
        Ok(Template::parse(text, Field::Tool).map(Self)?)
    }
}

impl fmt::Display for Tool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.text)
    }
}

/// An entry of `args`: one argument, whatever its placeholders stand for.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Arg(Template);

impl Arg {
    pub fn as_str(&self) -> &str {
        &self.0.text
    }
}

impl TryFrom<String> for Arg {
    type Error = TableError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Ok(Template::parse(text, Field::Args).map(Self)?)
    }
}

/// An entry of `outputs`: a file below the step's own directory.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Output(Template);

impl Output {
    pub fn as_str(&self) -> &str {
        &self.0.text
    }

    fn with_stem(&self, stem: &str) -> String {
        let expanded: Result<String, ()> = self.0.expand(|_| Ok(stem.to_owned()));
        expanded.unwrap_or_default()
    }
}

impl TryFrom<String> for Output {
    type Error = TableError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let template = Template::parse(text, Field::Outputs)?;
        let text = &template.text;
        // A stem is the name of a file, so the parts of the path are as written.
        let sample = Self(template.clone()).with_stem("x");
        if sample.is_empty() {
            return Err(TableError::EmptyOutput);
        }
        if sample.starts_with('/') || sample.contains('\\') || sample.ends_with('/') {
            return Err(TableError::OutputNotRelative { text: text.clone() });
        }
        if sample.split('/').any(|part| part == ".." || part == "." || part.is_empty()) {
            return Err(TableError::OutputLeavesDirectory { text: text.clone() });
        }
        Ok(Self(template))
    }
}

/// A word of `containing`: a C or C++ identifier.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct Word(String);

impl Word {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Word {
    type Error = TableError;

    fn try_from(word: String) -> Result<Self, Self::Error> {
        let mut chars = word.chars();
        let starts = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        if !starts || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(TableError::NotAnIdentifier { word });
        }
        Ok(Self(word))
    }
}

/// Which files a step reads, and how often it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    /// Once for each matching file that has one of the words, if any are given.
    ForEach { pattern: RelativePath, containing: Vec<Word> },
    /// Once, for all the files these paths and patterns match.
    Inputs(Vec<RelativePath>),
}

/// A `[[generate]]` table.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawTable")]
pub struct GenerateTable {
    pub name: PackageName,
    pub tool: Tool,
    pub form: Form,
    pub args: Vec<Arg>,
    pub outputs: Vec<Output>,
    /// Whether the headers it writes are on the include path of the packages that use the package.
    pub public: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
struct RawTable {
    name: PackageName,
    tool: Tool,
    for_each: Option<RelativePath>,
    containing: Option<Vec<Word>>,
    inputs: Option<Vec<RelativePath>>,
    #[serde(default)]
    args: Vec<Arg>,
    outputs: Vec<Output>,
    #[serde(default)]
    public: bool,
}

impl TryFrom<RawTable> for GenerateTable {
    type Error = TableError;

    fn try_from(raw: RawTable) -> Result<Self, Self::Error> {
        let RawTable { name, tool, for_each, containing, inputs, args, outputs, public } = raw;
        let form = match (for_each, inputs) {
            (Some(_), Some(_)) => {
                return Err(TableError::BothForms { name });
            }
            (None, None) => {
                return Err(TableError::NoForm { name });
            }
            (Some(pattern), None) => {
                Form::ForEach { pattern, containing: containing.unwrap_or_default() }
            }
            (None, Some(_)) if containing.is_some() => {
                return Err(TableError::ContainingWithInputs { name });
            }
            (None, Some(inputs)) => Form::Inputs(inputs),
        };
        let bin_in_tool = tool.0.pieces.iter().any(|piece| matches!(piece, Piece::Bin(_)));
        if bin_in_tool && !matches!(tool.kind(), ToolKind::Built(_)) {
            let bin = tool.0.pieces.iter().find_map(|piece| match piece {
                Piece::Bin(bin) => Some(bin.to_string()),
                _ => None,
            });
            return Err(TableError::BinNotAlone {
                name,
                tool: tool.0.text,
                bin: bin.unwrap_or_default(),
            });
        }
        let bin_in_output = outputs.iter().find_map(|output| {
            output.0.pieces.iter().find_map(|piece| match piece {
                Piece::Bin(bin) => Some((bin.to_string(), output.0.text.clone())),
                _ => None,
            })
        });
        if let Some((bin, text)) = bin_in_output {
            return Err(TableError::BinInOutput { name, bin, text });
        }
        if outputs.is_empty() {
            return Err(TableError::NoOutputs { name });
        }
        for (at, output) in outputs.iter().enumerate() {
            if outputs[..at].iter().any(|earlier| earlier.as_str() == output.as_str()) {
                return Err(TableError::DuplicateOutput {
                    name,
                    output: output.as_str().to_owned(),
                });
            }
        }
        if let Form::Inputs(_) = form {
            let per_file = |piece: &Piece| matches!(piece, Piece::Input | Piece::Stem);
            let used = args
                .iter()
                .map(|arg| (&arg.0, "args"))
                .chain(outputs.iter().map(|output| (&output.0, "outputs")))
                .find(|(template, _)| template.has(per_file));
            if let Some((template, key)) = used {
                return Err(TableError::PerFileWithInputs {
                    text: template.text.clone(),
                    key,
                    name,
                });
            }
        }
        for arg in &args {
            let beyond = arg.0.pieces.iter().find_map(|piece| match piece {
                Piece::Output(at) if *at >= outputs.len() => Some(at + 1),
                _ => None,
            });
            if let Some(number) = beyond {
                return Err(TableError::OutputBeyondList {
                    text: arg.0.text.clone(),
                    name,
                    number,
                    listed: outputs.len(),
                });
            }
        }
        let uses_depfile = args.iter().any(|arg| arg.0.has(|piece| *piece == Piece::Depfile));
        if uses_depfile
            && let Some(output) = outputs.iter().find(|output| {
                output.as_str().split('/').next().is_some_and(|first| first == DEPFILE_DIR)
            })
        {
            return Err(TableError::OutputInDepfileDir { text: output.as_str().to_owned() });
        }
        Ok(Self { name, tool, form, args, outputs, public })
    }
}

/// What makes a step's runs impossible, found when its files are matched.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum GenerateError {
    #[error(
        "`for-each` of [[generate]] `{step}` in package `{package}` is `{pattern}`, which matches no file\n  \
         patterns are relative to the package directory and stay inside it; correct the pattern"
    )]
    NothingToEach { step: PackageName, package: PackageName, pattern: String },
    #[error(
        "`inputs` of [[generate]] `{step}` in package `{package}` has the entry `{entry}`, which matches no file\n  \
         entries are relative to the package directory and stay inside it; correct the entry or remove it"
    )]
    UnmatchedInput { step: PackageName, package: PackageName, entry: String },
    #[error(
        "[[generate]] `{step}` in package `{package}` would write {output} for {first} and again for {second}\n  \
         every run needs outputs of its own; name them after the file, such as `moc_${{stem}}.cpp`"
    )]
    SameOutput {
        step: PackageName,
        package: PackageName,
        output: String,
        first: String,
        second: String,
    },
    #[error(
        "`{bin}` of [[generate]] `{step}` in package `{package}` names the program `{program}` of \
         `{tool}` {version}, which has no such program\n  {advice}"
    )]
    NoSuchProgram {
        step: PackageName,
        package: PackageName,
        bin: String,
        program: PackageName,
        tool: PackageName,
        version: String,
        advice: String,
    },
    #[error(
        "`{bin}` of [[generate]] `{step}` in package `{package}` names `{tool}`, which was not built for this build\n  \
         check that `{tool}` is under [build-dependencies] of package `{package}`"
    )]
    ToolNotBuilt { step: PackageName, package: PackageName, bin: String, tool: PackageName },
}

/// The programs that fracht built from a build-dependency, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BuiltTool {
    pub version: String,
    pub programs: Vec<(String, PathBuf)>,
}

/// What runs as the tool of a `[[generate]]` step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepTool {
    Found(PathBuf),
    /// A program that fracht builds, from this build-dependency.
    Built {
        package: String,
    },
}

/// Gives every `${bin:…}` of the steps of `units` the program that fracht
/// built for it, from `built`, by package; a step whose `tool` is one runs it.
pub fn assign_built(
    units: &mut [crate::plan::Unit],
    built: &BTreeMap<PackageName, BuiltTool>,
) -> Result<(), GenerateError> {
    for unit in units {
        let Some(package) = unit.name.clone() else { continue };
        for generator in &mut unit.generate {
            let refs: Vec<BinRef> = generator.bin_refs().into_iter().cloned().collect();
            for bin in refs {
                let path = built_program(&bin, built)
                    .map_err(|missing| missing.of(generator, &package))?;
                if let ToolKind::Built(tool) = generator.tool.kind()
                    && *tool == bin
                {
                    generator.program = path.clone();
                }
                generator.bins.insert(bin, path);
            }
        }
    }
    Ok(())
}

/// Why a `${bin:…}` has no program, before the step is known.
enum Missing {
    Tool(BinRef),
    Program { bin: BinRef, version: String, programs: Vec<String> },
}

impl Missing {
    fn of(self, generator: &Generator, package: &PackageName) -> GenerateError {
        let (step, package) = (generator.name.clone(), package.clone());
        match self {
            Self::Tool(bin) => GenerateError::ToolNotBuilt {
                step,
                package,
                bin: bin.to_string(),
                tool: bin.package,
            },
            Self::Program { bin, version, programs } => {
                let advice = match programs.as_slice() {
                    [] => format!(
                        "`{}` has no program at all: a program is src/main.cpp, a file in src/bin/ \
                         or a [[bin]] table; give it one, or name another build-dependency",
                        bin.package
                    ),
                    _ => {
                        let names: Vec<String> =
                            programs.iter().map(|name| format!("`{name}`")).collect();
                        let first = programs.first().cloned().unwrap_or_default();
                        let fix = BinRef {
                            package: bin.package.clone(),
                            program: (first != bin.package.as_str())
                                .then(|| first.parse().ok())
                                .flatten(),
                        };
                        format!("its programs are {}; write `{fix}`", names.join(", "))
                    }
                };
                GenerateError::NoSuchProgram {
                    step,
                    package,
                    bin: bin.to_string(),
                    program: bin.program().clone(),
                    tool: bin.package.clone(),
                    version,
                    advice,
                }
            }
        }
    }
}

fn built_program(
    bin: &BinRef,
    built: &BTreeMap<PackageName, BuiltTool>,
) -> Result<PathBuf, Missing> {
    let tool = built.get(&bin.package).ok_or_else(|| Missing::Tool(bin.clone()))?;
    let found = tool.programs.iter().find(|(name, _)| name == bin.program().as_str());
    found.map(|(_, path)| path.clone()).ok_or_else(|| Missing::Program {
        bin: bin.clone(),
        version: tool.version.clone(),
        programs: tool.programs.iter().map(|(name, _)| name.clone()).collect(),
    })
}

/// One run of a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// The file of a `for-each` step, relative to the package's code.
    pub input: Option<String>,
    /// What the run reads, relative to the package's code.
    pub inputs: Vec<String>,
    /// What it writes, relative to the step's directory.
    pub outputs: Vec<String>,
}

/// A `[[generate]]` step of a package with the files it reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generator {
    pub name: PackageName,
    pub tool: Tool,
    /// The program that runs; empty until the tool has been found.
    pub program: PathBuf,
    /// The directory of the package's manifest, for `${package-dir}`.
    pub package_dir: PathBuf,
    pub args: Vec<Arg>,
    pub public: bool,
    pub runs: Vec<Run>,
    /// The programs of `${bin:…}`, once they are known.
    pub bins: BTreeMap<BinRef, PathBuf>,
}

/// What one run of a step executes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub input: Option<String>,
    pub inputs: Vec<PathBuf>,
    pub args: Vec<String>,
    pub outputs: Vec<PathBuf>,
    /// Where the tool writes the files it read, if its arguments ask for it.
    pub depfile: Option<PathBuf>,
}

/// Whether `text` has `word` as an identifier of its own, not as part of a longer one.
pub fn has_identifier(text: &[u8], word: &str) -> bool {
    let word = word.as_bytes();
    let is_part = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let mut from = 0;
    while let Some(found) = find(&text[from..], word) {
        let start = from + found;
        let end = start + word.len();
        let before = start.checked_sub(1).map(|at| text[at]);
        if !before.is_some_and(is_part) && !text.get(end).is_some_and(|&byte| is_part(byte)) {
            return true;
        }
        from = start + 1;
    }
    false
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|window| window == needle)
}

/// The file name of `path` without its last extension.
pub fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(at) if at > 0 => &name[..at],
        _ => name,
    }
}

/// The directory below which a `for-each` pattern can match: its parts before the first `*`.
pub fn pattern_base(pattern: &str) -> String {
    let parts = pattern::parts(pattern);
    let fixed: Vec<&str> = parts
        .iter()
        .take(parts.len().saturating_sub(1))
        .take_while(|part| !part.contains('*'))
        .copied()
        .collect();
    fixed.join("/")
}

impl GenerateTable {
    /// The runs of the step in a package whose code has `files`, relative to
    /// its directory and sorted. `read` gives the content of one of them, for `containing`.
    pub fn runs<E: From<GenerateError>>(
        &self,
        package: &PackageName,
        files: &[String],
        mut read: impl FnMut(&str) -> Result<Vec<u8>, E>,
    ) -> Result<Vec<Run>, E> {
        let step = || self.name.clone();
        match &self.form {
            Form::ForEach { pattern, containing } => {
                let matched: Vec<&String> =
                    files.iter().filter(|file| pattern::fits(pattern.as_str(), file)).collect();
                if matched.is_empty() {
                    return Err(E::from(GenerateError::NothingToEach {
                        step: step(),
                        package: package.clone(),
                        pattern: pattern.as_str().to_owned(),
                    }));
                }
                let mut runs = Vec::new();
                let mut written: BTreeMap<String, &str> = BTreeMap::new();
                for file in matched {
                    if !containing.is_empty() {
                        let text = read(file)?;
                        if !containing.iter().any(|word| has_identifier(&text, word.as_str())) {
                            continue;
                        }
                    }
                    let dir = file.rsplit_once('/').map(|(dir, _)| dir);
                    let stem = stem(file);
                    let outputs: Vec<String> = self
                        .outputs
                        .iter()
                        .map(|output| {
                            let name = output.with_stem(stem);
                            dir.map_or_else(|| name.clone(), |dir| format!("{dir}/{name}"))
                        })
                        .collect();
                    for output in &outputs {
                        if let Some(first) = written.insert(output.clone(), file) {
                            return Err(E::from(GenerateError::SameOutput {
                                step: step(),
                                package: package.clone(),
                                output: output.clone(),
                                first: first.to_owned(),
                                second: file.clone(),
                            }));
                        }
                    }
                    runs.push(Run {
                        input: Some(file.clone()),
                        inputs: vec![file.clone()],
                        outputs,
                    });
                }
                Ok(runs)
            }
            Form::Inputs(entries) => {
                let mut inputs = Vec::new();
                for entry in entries {
                    let matched: Vec<&String> =
                        files.iter().filter(|file| pattern::fits(entry.as_str(), file)).collect();
                    if matched.is_empty() {
                        return Err(E::from(GenerateError::UnmatchedInput {
                            step: step(),
                            package: package.clone(),
                            entry: entry.as_str().to_owned(),
                        }));
                    }
                    inputs.extend(matched.into_iter().cloned());
                }
                inputs.sort();
                inputs.dedup();
                let outputs = self.outputs.iter().map(|output| output.with_stem("")).collect();
                Ok(vec![Run { input: None, inputs, outputs }])
            }
        }
    }

    /// Every `${bin:…}` of the step, with the key it is in.
    pub fn bins(&self) -> impl Iterator<Item = (&'static str, &BinRef)> {
        let tool = self.tool.0.pieces.iter().map(|piece| ("tool", piece));
        let args =
            self.args.iter().flat_map(|arg| arg.0.pieces.iter().map(|piece| ("args", piece)));
        tool.chain(args).filter_map(|(field, piece)| match piece {
            Piece::Bin(bin) => Some((field, bin)),
            _ => None,
        })
    }

    /// Whether the step needs `file`, relative to the package directory, to
    /// run: as a file it may read or as its tool.
    pub fn reads(&self, file: &str) -> bool {
        let read = match &self.form {
            Form::ForEach { pattern, .. } => pattern::fits(pattern.as_str(), file),
            Form::Inputs(entries) => {
                entries.iter().any(|entry| pattern::fits(entry.as_str(), file))
            }
        };
        read || self.tool.in_package().is_some_and(|tool| tool == file)
    }

    /// The directories below which the step's files can lie, relative to
    /// the package directory: `.` is the whole package.
    pub fn searched_dirs(&self) -> Vec<String> {
        let mut dirs: Vec<String> = match &self.form {
            Form::ForEach { pattern, .. } => vec![pattern_base(pattern.as_str())],
            Form::Inputs(entries) => {
                entries.iter().map(|entry| pattern_base(entry.as_str())).collect()
            }
        };
        dirs.sort();
        dirs.dedup();
        dirs
    }
}

impl Generator {
    pub fn new(table: &GenerateTable, package_dir: &Path, runs: Vec<Run>) -> Self {
        Self {
            name: table.name.clone(),
            tool: table.tool.clone(),
            program: PathBuf::new(),
            package_dir: package_dir.to_owned(),
            args: table.args.clone(),
            public: table.public,
            runs,
            bins: BTreeMap::new(),
        }
    }

    /// Every `${bin:…}` of the step, in `tool` and `args`, each once.
    pub fn bin_refs(&self) -> Vec<&BinRef> {
        let pieces =
            self.tool.0.pieces.iter().chain(self.args.iter().flat_map(|arg| &arg.0.pieces));
        let mut refs: Vec<&BinRef> = pieces
            .filter_map(|piece| match piece {
                Piece::Bin(bin) => Some(bin),
                _ => None,
            })
            .collect();
        refs.sort();
        refs.dedup();
        refs
    }

    /// The programs that fracht built for the step, which are compared by
    /// content to tell whether the step runs again.
    pub fn built_programs(&self) -> Vec<PathBuf> {
        self.bins.values().cloned().collect()
    }

    /// The commands of the runs, for a package whose code is in `root`, with
    /// the step's outputs in `dir`.
    pub fn invocations(&self, root: &Path, dir: &Path) -> Vec<Invocation> {
        let text = |path: &Path| path.to_string_lossy().into_owned();
        self.runs
            .iter()
            .map(|run| {
                let outputs: Vec<PathBuf> =
                    run.outputs.iter().map(|output| dir.join(output)).collect();
                let depfile = self.uses_depfile().then(|| {
                    let name = run.input.as_deref().unwrap_or("once");
                    dir.join(DEPFILE_DIR).join(format!("{name}.d"))
                });
                let args = self
                    .args
                    .iter()
                    .map(|arg| {
                        let expanded: Result<String, ()> = arg.0.expand(|piece| {
                            Ok(match piece {
                                Piece::Input => run.input.clone().unwrap_or_default(),
                                Piece::Stem => {
                                    run.input.as_deref().map(stem).unwrap_or_default().to_owned()
                                }
                                Piece::Output(at) => {
                                    outputs.get(*at).map(|path| text(path)).unwrap_or_default()
                                }
                                Piece::OutputDir => text(dir),
                                Piece::Depfile => depfile.as_deref().map(text).unwrap_or_default(),
                                Piece::PackageDir => text(&self.package_dir),
                                Piece::Bin(bin) => {
                                    self.bins.get(bin).map(|path| text(path)).unwrap_or_default()
                                }
                                Piece::Text(_) | Piece::PkgConfig { .. } => String::new(),
                            })
                        });
                        expanded.unwrap_or_default()
                    })
                    .collect();
                Invocation {
                    input: run.input.clone(),
                    inputs: run.inputs.iter().map(|input| root.join(input)).collect(),
                    args,
                    outputs,
                    depfile,
                }
            })
            .collect()
    }

    /// Whether the arguments ask for a file of the files the tool read.
    pub fn uses_depfile(&self) -> bool {
        self.args.iter().any(|arg| arg.0.has(|piece| *piece == Piece::Depfile))
    }

    /// What the step writes that is compiled, relative to its directory.
    pub fn sources(&self) -> impl Iterator<Item = &String> + Clone {
        self.runs.iter().flat_map(|run| &run.outputs).filter(|output| layout::is_source(output))
    }
}

/// The actions of `plan` that run `[[generate]]` steps, without the rest:
/// what makes the sources readable to an editor before anything is compiled.
pub fn only_generation(plan: &BuildPlan) -> BuildPlan {
    let generating =
        plan.actions.iter().filter(|action| matches!(action.step, Step::Generate { .. }));
    // Such an action waits for no other, so the indices it holds stay valid.
    BuildPlan { actions: generating.cloned().collect(), ..BuildPlan::default() }
}

/// The generated sources of a package's steps, relative to their directories.
pub fn sources(generators: &[Generator]) -> impl Iterator<Item = &String> + Clone {
    generators.iter().flat_map(Generator::sources)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::testing::parse_with;
    use crate::plan::Unit;

    fn table(text: &str) -> Result<GenerateTable, String> {
        let manifest = parse_with(&format!("[[generate]]\n{text}")).map_err(|e| e.to_string())?;
        Ok(manifest.generate.into_iter().next().unwrap())
    }

    const MOC: &str = "name = \"moc\"\ntool = \"moc\"\nfor-each = \"include/**/*.hpp\"\n\
                       containing = [\"Q_OBJECT\", \"Q_GADGET\"]\n\
                       args = [\"${input}\", \"-o\", \"${output}\"]\noutputs = [\"moc_${stem}.cpp\"]\n";
    const RCC: &str = "name = \"resources\"\ntool = \"rcc\"\ninputs = [\"resources/app.qrc\", \"resources/**\"]\n\
                       args = [\"resources/app.qrc\", \"-o\", \"${output}\"]\noutputs = [\"qrc_app.cpp\"]\n";

    /// A step of the `for-each` form with some keys replaced or added.
    fn with(changes: &[(&str, &str)]) -> String {
        let mut keys = vec![
            ("name", "\"g\""),
            ("tool", "\"gen\""),
            ("for-each", "\"a/*\""),
            ("outputs", "[\"x_${stem}.cpp\"]"),
        ];
        for &(key, value) in changes {
            match keys.iter_mut().find(|(known, _)| *known == key) {
                Some(entry) => entry.1 = value,
                None => keys.push((key, value)),
            }
        }
        keys.iter().map(|(key, value)| format!("{key} = {value}\n")).collect()
    }

    fn files(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn both_forms_of_the_owner_are_read() {
        let moc = table(MOC).unwrap();
        assert_eq!(moc.name.as_str(), "moc");
        assert_eq!(moc.tool.kind(), ToolKind::Program("moc"));
        let Form::ForEach { pattern, containing } = &moc.form else { panic!("{moc:?}") };
        assert_eq!(pattern.as_str(), "include/**/*.hpp");
        assert_eq!(
            containing.iter().map(Word::as_str).collect::<Vec<_>>(),
            ["Q_OBJECT", "Q_GADGET"]
        );
        let rcc = table(RCC).unwrap();
        let Form::Inputs(inputs) = &rcc.form else { panic!("{rcc:?}") };
        assert_eq!(inputs.len(), 2);
        let qt = table(
            "name = \"moc\"\ntool = \"${pkg-config:Qt6Core:libexecdir}/moc\"\nfor-each = \"include/*.hpp\"\n\
             outputs = [\"moc_${stem}.cpp\"]\n[system-dependencies]\nQt6Core = \"6\"\n",
        )
        .unwrap();
        assert_eq!(qt.tool.kind(), ToolKind::File);
        let read: Vec<(&str, &str)> =
            qt.tool.variables().map(|(module, variable)| (module.as_str(), variable)).collect();
        assert_eq!(read, [("Qt6Core", "libexecdir")]);
        assert_eq!(
            table(&with(&[("tool", "\"./tools/gen\"")])).unwrap().tool.kind(),
            ToolKind::File
        );
    }

    #[test]
    fn a_step_reads_the_files_it_matches_and_a_tool_file_of_the_package() {
        let rcc = table(RCC).unwrap();
        assert!(rcc.reads("resources/app.qrc"));
        assert!(rcc.reads("resources/icons/a.png"));
        assert!(!rcc.reads("src/main.cpp"));
        for (tool, file) in [
            ("./tools/gen.py", Some("tools/gen.py")),
            ("tools//gen.py", Some("tools/gen.py")),
            ("${package-dir}/tools/gen.py", Some("tools/gen.py")),
            ("gen", None),
            ("/usr/bin/gen", None),
            ("../gen", None),
            ("${pkg-config:Qt6Core:libexecdir}/moc", None),
        ] {
            let text = format!(
                "{}[system-dependencies]\nQt6Core = \"6\"\n",
                with(&[("tool", &format!("{tool:?}"))])
            );
            let step = table(&text).unwrap();
            assert_eq!(step.tool.in_package().as_deref(), file, "{tool}");
            assert_eq!(step.reads("tools/gen.py"), file.is_some(), "{tool}");
        }
        assert!(table(&with(&[])).unwrap().reads("a/b.h"));
    }

    #[test]
    fn public_is_a_boolean_that_defaults_to_false() {
        let base = "name = \"g\"\ntool = \"gen\"\ninputs = [\"b\"]\noutputs = [\"a.h\"]\n";
        assert!(!table(base).unwrap().public);
        assert!(table(&format!("{base}public = true\n")).unwrap().public);
        let error = table(&format!("{base}public = \"yes\"\n")).unwrap_err();
        assert!(error.contains("invalid type: string \"yes\", expected a boolean"), "{error}");
        assert!(error.contains("line 6") || error.contains("public"), "{error}");
    }

    #[test]
    fn the_depfile_stands_in_args_only_and_one_of_its_own_per_run() {
        let base = "name = \"g\"\ntool = \"gen\"\nfor-each = \"a/*\"\n";
        for (extra, key) in [
            ("outputs = [\"${depfile}.h\"]\n", "outputs"),
            ("args = [\"x\"]\noutputs = [\"a.h\"]\ntool = \"${depfile}\"\n", "tool"),
        ] {
            let text = if key == "tool" {
                "name = \"g\"\nfor-each = \"a/*\"\noutputs = [\"a.h\"]\ntool = \"${depfile}\"\n"
                    .to_owned()
            } else {
                format!("{base}{extra}")
            };
            let error = table(&text).unwrap_err();
            assert!(error.contains("`${depfile}`"), "{error}");
            assert!(error.contains(&format!("cannot stand in `{key}`")), "{error}");
        }
        let mut step = table(&format!("{base}outputs = [\"${{stem}}.h\"]\n")).unwrap();
        step.args = ["--deps=${depfile}", "${input}"]
            .map(|arg| Arg::try_from(arg.to_owned()).unwrap())
            .to_vec();
        let runs = step
            .runs(&"app".parse().unwrap(), &files(&["a/x.in", "a/y.in"]), |_| {
                Ok::<_, GenerateError>(Vec::new())
            })
            .unwrap();
        let generator = Generator::new(&step, Path::new("/p"), runs);
        assert!(generator.uses_depfile());
        let invocations = generator.invocations(Path::new("/p"), Path::new("/b/g"));
        let depfiles: Vec<_> = invocations.iter().map(|run| run.depfile.clone().unwrap()).collect();
        assert_eq!(
            depfiles,
            [Path::new("/b/g/.depfiles/a/x.in.d"), Path::new("/b/g/.depfiles/a/y.in.d")]
        );
        assert_eq!(invocations[0].args[0], "--deps=/b/g/.depfiles/a/x.in.d");
    }

    #[test]
    fn an_output_may_not_use_the_directory_of_the_depfiles() {
        let text = "name = \"g\"\ntool = \"gen\"\ninputs = [\"b\"]\nargs = [\"${depfile}\"]\n\
                    outputs = [\".depfiles/x.h\"]\n";
        let error = table(text).unwrap_err();
        assert!(error.contains("the output `.depfiles/x.h` lies in `.depfiles`"), "{error}");
        let without = text.replace("${depfile}", "x");
        assert!(table(&without).is_ok(), "only a step that asks for a depfile is limited");
    }

    #[test]
    fn the_forms_are_told_apart_by_their_keys_and_mixed_ones_are_refused() {
        let base = "name = \"g\"\ntool = \"gen\"\noutputs = [\"a.cpp\"]\n";
        for (extra, expected) in [
            (
                "for-each = \"a/*\"\ninputs = [\"b\"]\n",
                "[[generate]] `g` has both `for-each` and `inputs`",
            ),
            ("", "[[generate]] `g` has neither `for-each` nor `inputs`"),
            (
                "inputs = [\"b\"]\ncontaining = [\"X\"]\n",
                "`containing` of [[generate]] `g` chooses among the files of `for-each`",
            ),
            (
                "for-each = \"a/*\"\ncontaining = [\"Q OBJECT\"]\n",
                "`containing` has \"Q OBJECT\", which is not an identifier",
            ),
            ("for-each = \"../a/*\"\n", "`../a/*` leaves the package through `..`"),
            ("inputs = [\"/etc/x\"]\n", "`/etc/x` is not a relative path"),
            (
                "inputs = [\"b\"]\nargs = [\"${input}\"]\n",
                "\"${input}\" in `args` of [[generate]] `g` stands for the file of one run",
            ),
            (
                "inputs = [\"b\"]\nargs = [\"${output:2}\"]\n",
                "\"${output:2}\" in `args` of [[generate]] `g` names output 2, but `outputs` lists 1",
            ),
            ("inputs = [\"b\"]\nsources = [\"x\"]\n", "unknown field `sources`"),
        ] {
            let error = table(&format!("{base}{extra}")).unwrap_err();
            assert!(error.contains(expected), "{extra}: {error}");
            assert!(error.contains("line "), "{extra}: {error}");
        }
        let error = table("name = \"g\"\ntool = \"gen\"\ninputs = []\noutputs = []\n").unwrap_err();
        assert!(error.contains("lists no `outputs`"), "{error}");
        let error =
            table("name = \"g\"\ntool = \"gen\"\ninputs = []\noutputs = [\"a.cpp\", \"a.cpp\"]\n")
                .unwrap_err();
        assert!(error.contains("lists the output `a.cpp` twice"), "{error}");
        let error =
            table("name = \"g\"\ntool = \"gen\"\ninputs = [\"b\"]\noutputs = [\"${stem}.cpp\"]\n")
                .unwrap_err();
        assert!(error.contains("\"${stem}.cpp\" in `outputs`"), "{error}");
    }

    #[test]
    fn steps_are_named_once_need_fracht_to_build_and_read_only_declared_modules() {
        let step = with(&[]);
        let twice = format!("{step}[[generate]]\n{step}");
        let error = table(&twice).unwrap_err();
        assert!(error.contains("two [[generate]] tables are named `g`"), "{error}");
        let error = table(&format!("{step}[build]\nsystem = \"cmake\"\n")).unwrap_err();
        assert!(error.starts_with("[[generate]] `g` is in a package that CMake builds"), "{error}");
        let qt = with(&[("tool", "\"${pkg-config:Qt6Core:libexecdir}/moc\"")]);
        let error = table(&qt).unwrap_err();
        assert_eq!(
            error,
            "`tool` of [[generate]] `g` reads pkg-config module `Qt6Core`, which is not under [system-dependencies]\n  \
             add it there, such as Qt6Core = \"*\" or with the versions that work, \
             so that fracht finds it and checks its version"
        );
        let conditional =
            format!("{qt}[target.'cfg(unix)'.system-dependencies]\nQt6Core = \"6\"\n");
        assert!(table(&conditional).is_ok());
        let error = table(&with(&[("name", "\"Moc\"")])).unwrap_err();
        assert!(error.contains("must start with a lowercase letter"), "{error}");
    }

    #[test]
    fn unknown_and_misplaced_placeholders_are_refused_with_the_place() {
        let step = |key: &str, value: &str| with(&[(key, value)]);
        for (key, value, expected) in [
            (
                "args",
                "[\"${inptu}\"]",
                "unknown placeholder `${inptu}` in \"${inptu}\"; the placeholders of `args` are",
            ),
            (
                "args",
                "[\"${pkg-config:Qt6Core:libexecdir}\"]",
                "`${pkg-config:Qt6Core:libexecdir}` in \"${pkg-config:Qt6Core:libexecdir}\" cannot stand in `args`",
            ),
            ("args", "[\"${output:0}\"]", "outputs are counted from 1"),
            ("args", "[\"${input\"]", "`${` without a closing `}`"),
            ("tool", "\"${input}/moc\"", "cannot stand in `tool`; the placeholders of `tool` are"),
            ("tool", "\"${pkg-config:Qt6Core}/moc\"", "names no variable"),
            ("tool", "\"${pkg-config:Qt6.pc:x}/moc\"", "so write `Qt6`"),
            (
                "tool",
                "\"${pkg-config:Qt6Core:lib-exec}/moc\"",
                "a variable of a .pc file is made of",
            ),
            ("tool", "\"\"", "`tool` is empty"),
            ("outputs", "[\"${output}.cpp\"]", "the placeholder of `outputs` is `${stem}`"),
            ("outputs", "[\"../x.cpp\"]", "leaves the step's own directory"),
            ("outputs", "[\"/tmp/x.cpp\"]", "is not a file name or a relative path"),
            ("outputs", "[\"\"]", "an output is empty"),
        ] {
            let error = table(&step(key, value)).unwrap_err();
            assert!(error.contains(expected), "{key} = {value}: {error}");
            assert!(error.contains("line "), "{key} = {value}: {error}");
        }
    }

    #[test]
    fn placeholders_become_one_argument_each() {
        let mut moc = table(MOC).unwrap();
        moc.args = [
            "${input}",
            "-o",
            "${output}",
            "--name=${stem}",
            "$${input}",
            "${package-dir}/x",
            "a b",
        ]
        .map(|arg| Arg::try_from(arg.to_owned()).unwrap())
        .to_vec();
        let runs = moc
            .runs(&"app".parse().unwrap(), &files(&["include/app/my window.hpp"]), |_| {
                Ok::<_, GenerateError>(b"class W { Q_OBJECT };".to_vec())
            })
            .unwrap();
        let generator = Generator::new(&moc, Path::new("/p"), runs);
        let invocations =
            generator.invocations(Path::new("/p"), Path::new("/p/build/dev/generated/app/moc"));
        assert_eq!(
            invocations,
            [Invocation {
                input: Some("include/app/my window.hpp".to_owned()),
                inputs: vec!["/p/include/app/my window.hpp".into()],
                args: [
                    "include/app/my window.hpp",
                    "-o",
                    "/p/build/dev/generated/app/moc/include/app/moc_my window.cpp",
                    "--name=my window",
                    "${input}",
                    "/p/x",
                    "a b"
                ]
                .map(str::to_owned)
                .to_vec(),
                outputs: vec![
                    "/p/build/dev/generated/app/moc/include/app/moc_my window.cpp".into()
                ],
                depfile: None,
            }]
        );
    }

    #[test]
    fn several_outputs_are_named_by_number_and_share_the_step_directory() {
        let protoc = table(
            "name = \"protoc\"\ntool = \"protoc\"\nfor-each = \"proto/**/*.proto\"\n\
             args = [\"--cpp_out=${output-dir}\", \"${input}\", \"${output:2}\"]\n\
             outputs = [\"${stem}.pb.cc\", \"${stem}.pb.h\"]\n",
        )
        .unwrap();
        let runs = protoc
            .runs(
                &"app".parse().unwrap(),
                &files(&["proto/a/b.proto", "proto/c.proto", "src/x.cpp"]),
                |_| Ok::<_, GenerateError>(Vec::new()),
            )
            .unwrap();
        let outputs: Vec<&Vec<String>> = runs.iter().map(|run| &run.outputs).collect();
        assert_eq!(
            outputs,
            [
                &files(&["proto/a/b.pb.cc", "proto/a/b.pb.h"]),
                &files(&["proto/c.pb.cc", "proto/c.pb.h"])
            ]
        );
        let generator = Generator::new(&protoc, Path::new("/p"), runs);
        let first = &generator.invocations(Path::new("/p"), Path::new("/o"))[0];
        assert_eq!(first.args, ["--cpp_out=/o", "proto/a/b.proto", "/o/proto/a/b.pb.h"]);
        let sources: Vec<&String> = generator.sources().collect();
        assert_eq!(sources, ["proto/a/b.pb.cc", "proto/c.pb.cc"]);
    }

    #[test]
    fn a_program_that_fracht_builds_stands_alone_in_tool_and_writes_no_output_name() {
        let deps = "[build-dependencies]\ngen = { path = \"../gen\" }\n";
        let built = table(&format!("{}{deps}", with(&[("tool", "\"${bin:gen}\"")]))).unwrap();
        let bin = BinRef { package: "gen".parse().unwrap(), program: None };
        assert_eq!(built.tool.kind(), ToolKind::Built(&bin));
        let error =
            table(&format!("{}{deps}", with(&[("tool", "\"bin/${bin:gen}\"")]))).unwrap_err();
        assert!(error.contains("stands alone in `tool`"), "{error}");
        assert!(error.contains("tool = \"${bin:gen}\""), "{error}");
        let outputs = with(&[("outputs", "[\"${bin:gen}.cpp\"]")]);
        let error = table(&format!("{outputs}{deps}")).unwrap_err();
        assert!(error.contains("`outputs`"), "{error}");
    }

    #[test]
    fn the_programs_built_for_a_step_are_its_tool_and_its_arguments() {
        let step = with(&[
            ("tool", "\"${bin:gen}\""),
            ("args", "[\"--plugin=${bin:gen:gen-x}\", \"${input}\"]"),
        ]);
        let deps = "[build-dependencies]\ngen = { path = \"../gen\" }\n";
        let table = table(&format!("{step}{deps}")).unwrap();
        let runs = table
            .runs(&"app".parse().unwrap(), &files(&["a/s"]), |_| Ok::<_, GenerateError>(Vec::new()))
            .unwrap();
        let unit = |programs: &[&str]| {
            let generator = Generator::new(&table, Path::new("/p"), runs.clone());
            let unit = Unit {
                name: Some("app".parse().unwrap()),
                generate: vec![generator],
                ..Unit::default()
            };
            let programs = programs
                .iter()
                .map(|name| ((*name).to_owned(), PathBuf::from(format!("/t/{name}"))));
            let built = BuiltTool { version: "1.0.0".to_owned(), programs: programs.collect() };
            (vec![unit], BTreeMap::from([("gen".parse().unwrap(), built)]))
        };

        let (mut units, built) = unit(&["gen", "gen-x"]);
        assign_built(&mut units, &built).unwrap();
        let generator = &units[0].generate[0];
        assert_eq!(generator.program, Path::new("/t/gen"));
        let invocation = &generator.invocations(Path::new("/p"), Path::new("/o"))[0];
        assert_eq!(invocation.args, ["--plugin=/t/gen-x", "a/s"]);
        assert_eq!(generator.built_programs(), [Path::new("/t/gen"), Path::new("/t/gen-x")]);

        let (mut units, built) = unit(&["gen"]);
        let error = assign_built(&mut units, &built).unwrap_err().to_string();
        assert!(error.starts_with("`${bin:gen:gen-x}` of [[generate]] `g` in package `app` names the program `gen-x` of `gen` 1.0.0, which has no such program"), "{error}");
        assert!(error.contains("its programs are `gen`; write `${bin:gen}`"), "{error}");

        let (mut units, _) = unit(&[]);
        let error = assign_built(&mut units, &BTreeMap::new()).unwrap_err().to_string();
        assert!(error.contains("names `gen`, which was not built for this build"), "{error}");
    }

    #[test]
    fn containing_takes_whole_identifiers_only() {
        assert!(has_identifier(b"class A {\n    Q_OBJECT\n};", "Q_OBJECT"));
        assert!(has_identifier(b"Q_OBJECT", "Q_OBJECT"));
        assert!(has_identifier(b"// uses Q_OBJECT, see below", "Q_OBJECT"));
        assert!(!has_identifier(b"#define MY_Q_OBJECT 1", "Q_OBJECT"));
        assert!(!has_identifier(b"Q_OBJECTS", "Q_OBJECT"));
        assert!(!has_identifier(b"Q_OBJECT2", "Q_OBJECT"));
        assert!(has_identifier(b"Q_OBJECTX Q_OBJECT", "Q_OBJECT"));
        assert!(!has_identifier(b"", "Q_OBJECT"));

        let moc = table(MOC).unwrap();
        let texts = [
            ("include/a.hpp", "class A { Q_OBJECT };"),
            ("include/b.hpp", "class B {};"),
            ("include/c.hpp", "struct C { Q_GADGET };"),
            ("include/d.hpp", "#define NOT_Q_OBJECT"),
            ("src/e.hpp", "Q_OBJECT"),
        ];
        let names: Vec<String> = texts.iter().map(|(name, _)| (*name).to_owned()).collect();
        let runs = moc
            .runs(&"app".parse().unwrap(), &names, |file| {
                let text = texts.iter().find(|(name, _)| *name == file).map(|(_, text)| *text);
                Ok::<_, GenerateError>(text.unwrap_or_default().as_bytes().to_vec())
            })
            .unwrap();
        let inputs: Vec<Option<&str>> = runs.iter().map(|run| run.input.as_deref()).collect();
        assert_eq!(inputs, [Some("include/a.hpp"), Some("include/c.hpp")]);
        assert_eq!(runs[0].outputs, ["include/moc_a.cpp"]);
    }

    #[test]
    fn matching_nothing_and_writing_one_output_twice_are_errors_that_name_both() {
        let app: PackageName = "app".parse().unwrap();
        let none = |_: &str| Ok::<_, GenerateError>(Vec::new());
        let moc = table(MOC).unwrap();
        assert_eq!(
            moc.runs(&app, &files(&["src/a.cpp"]), none).unwrap_err().to_string(),
            "`for-each` of [[generate]] `moc` in package `app` is `include/**/*.hpp`, which matches no file\n  \
             patterns are relative to the package directory and stay inside it; correct the pattern"
        );
        let rcc = table(RCC).unwrap();
        let error = rcc.runs(&app, &files(&["resources/app.qrc"]), none).unwrap();
        assert_eq!(error[0].inputs, ["resources/app.qrc"]);
        let error = rcc.runs(&app, &files(&["src/a.cpp"]), none).unwrap_err().to_string();
        assert!(error.starts_with("`inputs` of [[generate]] `resources` in package `app` has the entry `resources/app.qrc`"), "{error}");

        let same = table(
            "name = \"moc\"\ntool = \"moc\"\nfor-each = \"include/**/*\"\noutputs = [\"moc_${stem}.cpp\"]\n",
        )
        .unwrap();
        let error =
            same.runs(&app, &files(&["include/a/x.h", "include/a/x.hpp", "include/b/x.hpp"]), none);
        assert_eq!(
            error.unwrap_err().to_string(),
            "[[generate]] `moc` in package `app` would write include/a/moc_x.cpp for include/a/x.h \
             and again for include/a/x.hpp\n  \
             every run needs outputs of its own; name them after the file, such as `moc_${stem}.cpp`"
        );
        let mirrored =
            same.runs(&app, &files(&["include/a/x.hpp", "include/b/x.hpp"]), none).unwrap();
        let outputs: Vec<&str> = mirrored.iter().map(|run| run.outputs[0].as_str()).collect();
        assert_eq!(
            outputs,
            ["include/a/moc_x.cpp", "include/b/moc_x.cpp"],
            "kept apart by their directories"
        );
    }

    #[test]
    fn inputs_are_every_matching_file_once_and_sorted() {
        let rcc = table(RCC).unwrap();
        let runs = rcc
            .runs(
                &"app".parse().unwrap(),
                &files(&["resources/app.qrc", "resources/icons/b.png", "resources/a.png"]),
                |_| Ok::<_, GenerateError>(Vec::new()),
            )
            .unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(
            runs[0].inputs,
            ["resources/a.png", "resources/app.qrc", "resources/icons/b.png"]
        );
        assert_eq!(runs[0].outputs, ["qrc_app.cpp"]);
        assert_eq!(rcc.searched_dirs(), ["resources"]);
        assert_eq!(table(MOC).unwrap().searched_dirs(), ["include"]);
    }

    #[test]
    fn stems_and_pattern_bases() {
        assert_eq!(stem("include/app/window.hpp"), "window");
        assert_eq!(stem("proto/a.b.proto"), "a.b");
        assert_eq!(stem("Makefile"), "Makefile");
        assert_eq!(stem(".hidden"), ".hidden");
        assert_eq!(pattern_base("include/**/*.hpp"), "include");
        assert_eq!(pattern_base("resources/app.qrc"), "resources");
        assert_eq!(pattern_base("app.qrc"), "");
        assert_eq!(pattern_base("./a/b*/c.x"), "a");
    }

    #[test]
    fn a_tool_file_is_relative_to_the_package_and_reads_its_variables() {
        let tool = Tool::try_from("${pkg-config:Qt6Core:libexecdir}/moc".to_owned()).unwrap();
        let file = tool.file(Path::new("/p"), |module, variable| {
            Ok::<_, ()>(format!("/opt/{module}/{variable}"))
        });
        assert_eq!(file, Ok(PathBuf::from("/opt/Qt6Core/libexecdir/moc")));
        let script = Tool::try_from("tools/gen.sh".to_owned()).unwrap();
        assert_eq!(
            script.file(Path::new("/p"), |_, _| Ok::<_, ()>(String::new())),
            Ok("/p/tools/gen.sh".into())
        );
        let own = Tool::try_from("${package-dir}/gen".to_owned()).unwrap();
        assert_eq!(
            own.file(Path::new("/p"), |_, _| Ok::<_, ()>(String::new())),
            Ok("/p/gen".into())
        );
        let failing = tool.file(Path::new("/p"), |_, _| Err::<String, _>("missing"));
        assert_eq!(failing, Err("missing"));
    }
}
