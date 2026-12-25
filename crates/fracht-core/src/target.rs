//! The system a compiler produces code for, and the `cfg(…)` conditions of
//! `[target]` tables that are evaluated against it.

use std::fmt;
use std::str::FromStr;

use crate::feature::FeatureSet;
use crate::toolchain::Vendor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Macos,
    Windows,
    Freebsd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch {
    X86,
    X86_64,
    Arm,
    Aarch64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompilerKind {
    Gcc,
    /// Apple Clang included.
    Clang,
    Msvc,
}

impl Os {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Linux, "linux"),
        (Self::Macos, "macos"),
        (Self::Windows, "windows"),
        (Self::Freebsd, "freebsd"),
    ];

    pub fn is_unix(self) -> bool {
        matches!(self, Self::Linux | Self::Macos | Self::Freebsd)
    }
}

impl Arch {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::X86, "x86"),
        (Self::X86_64, "x86_64"),
        (Self::Arm, "arm"),
        (Self::Aarch64, "aarch64"),
    ];
}

impl CompilerKind {
    pub const ALL: [(Self, &'static str); 3] =
        [(Self::Gcc, "gcc"), (Self::Clang, "clang"), (Self::Msvc, "msvc")];
}

impl From<Vendor> for CompilerKind {
    fn from(vendor: Vendor) -> Self {
        match vendor {
            Vendor::Gcc => Self::Gcc,
            Vendor::Clang | Vendor::AppleClang => Self::Clang,
        }
    }
}

fn name_of<T: PartialEq + Copy>(all: &[(T, &'static str)], value: T) -> &'static str {
    all.iter().find(|(known, _)| *known == value).map_or("", |(_, name)| name)
}

impl fmt::Display for Os {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(name_of(&Self::ALL, *self))
    }
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(name_of(&Self::ALL, *self))
    }
}

impl fmt::Display for CompilerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(name_of(&Self::ALL, *self))
    }
}

/// What a `-dumpmachine` triple says about the system. A part fracht does
/// not recognize is `None`, and every condition on it is false.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub os: Option<Os>,
    pub arch: Option<Arch>,
}

impl Target {
    /// Reads triples as GCC and Clang print them, such as `x86_64-redhat-linux`,
    /// `arm64-apple-darwin25.1.0` or `x86_64-w64-mingw32`.
    pub fn from_triple(triple: &str) -> Self {
        let mut parts = triple.trim().split('-');
        let arch = parts.next().and_then(arch_of);
        let parts: Vec<String> = parts.map(str::to_ascii_lowercase).collect();
        // `x86_64-linux-android` is not Linux for this purpose, nor Cygwin Windows.
        let other_system = ["android", "cygwin", "ios", "tvos", "watchos"];
        let is_other = parts.iter().any(|part| other_system.iter().any(|os| part.starts_with(os)));
        let os = if is_other { None } else { parts.iter().find_map(|part| os_of(part)) };
        Self { os, arch }
    }

    /// The compiler that is usual for the system, for a command that does
    /// not look for one: Clang on macOS and FreeBSD, GCC elsewhere.
    pub fn usual_compiler(&self) -> CompilerKind {
        match self.os {
            Some(Os::Macos | Os::Freebsd) => CompilerKind::Clang,
            _ => CompilerKind::Gcc,
        }
    }

    pub fn is_recognized(&self) -> bool {
        self.os.is_some() && self.arch.is_some()
    }
}

/// A triple as the compiler prints it for `-dumpmachine`, and what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Triple {
    text: String,
    target: Target,
}

impl Triple {
    pub fn new(text: String) -> Self {
        let target = Target::from_triple(&text);
        Self { text, target }
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn target(&self) -> Target {
        self.target
    }
}

impl fmt::Display for Triple {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// A target as `--target` names it. It is also the name of a directory
/// below `build/target/`, so it is one plain path component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetName(Triple);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TargetNameError {
    #[error("a target is a triple such as x86_64-linux-musl, not an empty word")]
    Empty,
    #[error(
        "`{0}` is not a target triple: it may contain only letters, digits, `-`, `_` and `.`, \
         and start with a letter or digit\n  name the target as its compiler is prefixed, \
         such as x86_64-linux-musl for x86_64-linux-musl-g++"
    )]
    Invalid(String),
}

impl FromStr for TargetName {
    type Err = TargetNameError;

    fn from_str(text: &str) -> Result<Self, TargetNameError> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        match text.chars().next() {
            None => Err(TargetNameError::Empty),
            Some(first) if first.is_ascii_alphanumeric() && text.chars().all(allowed) => {
                Ok(Self(Triple::new(text.to_owned())))
            }
            Some(_) => Err(TargetNameError::Invalid(text.to_owned())),
        }
    }
}

impl TargetName {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Why a compiler that reports `reported` for `-dumpmachine` does not
    /// build for this target, or `None` if it does. The processor and the
    /// operating system must agree, however the triples spell them; a part
    /// fracht does not recognize is compared as written. If this triple
    /// names a C library, the compiler's must be the same.
    pub fn mismatch(&self, reported: &Triple) -> Option<Mismatch> {
        if !self.same_system(reported) {
            return Some(Mismatch::System);
        }
        let wanted = CLibrary::named_by(&self.0)?;
        // Every musl toolchain names musl in its triple; GNU ones may name no C library.
        let found = CLibrary::named_by(reported)
            .or_else(|| (reported.target().os == Some(Os::Linux)).then_some(CLibrary::Gnu));
        (found != Some(wanted)).then_some(Mismatch::CLibrary { wanted, found })
    }

    fn same_system(&self, reported: &Triple) -> bool {
        let (wanted, found) = (self.0.target(), reported.target());
        let first_part = |triple: &Triple| {
            triple.as_str().trim().split('-').next().unwrap_or_default().to_ascii_lowercase()
        };
        let arch = match (wanted.arch, found.arch) {
            (Some(wanted), Some(found)) => wanted == found,
            _ => first_part(&self.0) == first_part(reported),
        };
        let os = match (wanted.os, found.os) {
            (Some(wanted), Some(found)) => wanted == found,
            (wanted, found) => wanted.is_none() && found.is_none(),
        };
        arch && os
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mismatch {
    /// The processor or the operating system differs.
    System,
    /// The C library differs; `found` is `None` if the compiler's triple names
    /// none and is not for Linux.
    CLibrary { wanted: CLibrary, found: Option<CLibrary> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CLibrary {
    Gnu,
    Musl,
}

impl CLibrary {
    /// The C library the environment part of a triple names, as in
    /// `x86_64-linux-musl` or `arm-linux-gnueabihf`.
    fn named_by(triple: &Triple) -> Option<Self> {
        let parts: Vec<&str> = triple.as_str().trim().split('-').collect();
        let environment = parts.last().filter(|_| parts.len() >= 3)?.to_ascii_lowercase();
        if environment.starts_with("musl") {
            Some(Self::Musl)
        } else if environment.starts_with("gnu") {
            Some(Self::Gnu)
        } else {
            None
        }
    }
}

impl fmt::Display for CLibrary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gnu => "glibc",
            Self::Musl => "musl",
        })
    }
}

impl fmt::Display for TargetName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

fn arch_of(part: &str) -> Option<Arch> {
    let is_x86 = |name: &str| match name.as_bytes() {
        [b'i', digit, b'8', b'6'] => (b'3'..=b'7').contains(digit),
        _ => name == "x86",
    };
    match part {
        "x86_64" | "amd64" | "x86_64h" => Some(Arch::X86_64),
        "aarch64" | "aarch64_be" | "arm64" | "arm64e" => Some(Arch::Aarch64),
        _ if is_x86(part) => Some(Arch::X86),
        _ if part.starts_with("arm") || part.starts_with("thumb") => Some(Arch::Arm),
        _ => None,
    }
}

fn os_of(part: &str) -> Option<Os> {
    let starts = |prefix: &str| part.starts_with(prefix);
    if starts("linux") {
        Some(Os::Linux)
    } else if starts("darwin") || starts("macos") {
        Some(Os::Macos)
    } else if starts("mingw") || starts("windows") || starts("win32") {
        Some(Os::Windows)
    } else if starts("freebsd") {
        Some(Os::Freebsd)
    } else {
        None
    }
}

/// A parsed `cfg(…)` condition. It keeps the text it was written as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cfg {
    text: String,
    expression: Expression,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expression {
    Os(Os),
    Arch(Arch),
    Compiler(CompilerKind),
    Feature(String),
    Unix,
    Windows,
    All(Vec<Expression>),
    Any(Vec<Expression>),
    Not(Box<Expression>),
}

/// What a condition is evaluated against: the system and compiler of the
/// build, and the features that are on for the package.
#[derive(Clone, Copy, Debug)]
pub struct CfgFacts<'a> {
    pub target: &'a Target,
    pub compiler: CompilerKind,
    pub features: &'a FeatureSet,
}

impl Cfg {
    pub fn matches(&self, facts: &CfgFacts<'_>) -> bool {
        self.expression.matches(facts)
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The features the condition names, each once, in the order they are written.
    pub fn features(&self) -> Vec<&str> {
        let mut found = Vec::new();
        self.expression.features(&mut found);
        found
    }
}

impl Expression {
    fn matches(&self, facts: &CfgFacts<'_>) -> bool {
        let CfgFacts { target, compiler, features } = facts;
        match self {
            Self::Os(os) => target.os == Some(*os),
            Self::Arch(arch) => target.arch == Some(*arch),
            Self::Compiler(kind) => compiler == kind,
            Self::Feature(name) => features.contains(name.as_str()),
            Self::Unix => target.os.is_some_and(Os::is_unix),
            Self::Windows => target.os == Some(Os::Windows),
            Self::All(all) => all.iter().all(|each| each.matches(facts)),
            Self::Any(any) => any.iter().any(|each| each.matches(facts)),
            Self::Not(inner) => !inner.matches(facts),
        }
    }

    fn features<'a>(&'a self, found: &mut Vec<&'a str>) {
        match self {
            Self::Feature(name) if !found.contains(&name.as_str()) => found.push(name),
            Self::All(list) | Self::Any(list) => list.iter().for_each(|each| each.features(found)),
            Self::Not(inner) => inner.features(found),
            _ => {}
        }
    }
}

impl fmt::Display for Cfg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// The system and compiler that packages are built for, which the
/// conditions of their dependencies are evaluated against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Platform {
    pub target: Target,
    pub compiler: CompilerKind,
}

/// The condition of a dependency: a [`Cfg`] that names no feature, since
/// which features are on is known only once the dependencies are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DependencyCfg(Cfg);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DependencyCfgError {
    #[error(transparent)]
    Cfg(#[from] CfgError),
    #[error(
        "`{cfg}` names the feature `{feature}`, but a dependency cannot depend on a feature\n  \
         write the dependency with `optional = true` under [dependencies] and list \
         `dep:<name>` in the feature `{feature}` under [features]"
    )]
    Feature { cfg: String, feature: String },
}

impl DependencyCfg {
    /// The one rule for whether a conditional dependency counts on `platform`.
    pub fn holds(&self, platform: &Platform) -> bool {
        let none = FeatureSet::new();
        let facts =
            CfgFacts { target: &platform.target, compiler: platform.compiler, features: &none };
        self.0.matches(&facts)
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl TryFrom<&Cfg> for DependencyCfg {
    type Error = DependencyCfgError;

    fn try_from(cfg: &Cfg) -> Result<Self, DependencyCfgError> {
        match cfg.features().first() {
            Some(feature) => Err(DependencyCfgError::Feature {
                cfg: cfg.to_string(),
                feature: (*feature).to_owned(),
            }),
            None => Ok(Self(cfg.clone())),
        }
    }
}

impl FromStr for DependencyCfg {
    type Err = DependencyCfgError;

    fn from_str(text: &str) -> Result<Self, DependencyCfgError> {
        Self::try_from(&text.parse::<Cfg>()?)
    }
}

impl fmt::Display for DependencyCfg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl serde::Serialize for DependencyCfg {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> serde::Deserialize<'de> for DependencyCfg {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

const KEYS: &str = "`os`, `arch`, `compiler` and `feature`";
const WORDS: &str = "`unix` and `windows`";

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CfgError {
    #[error(
        "`{0}` is not a condition; target tables are chosen by `cfg(…)`, \
         such as [target.'cfg(os = \"linux\")'.build]"
    )]
    NotCfg(String),
    #[error("expected {expected}, found {found}")]
    Expected { expected: &'static str, found: String },
    #[error("a string is not closed with `\"`")]
    UnclosedString,
    #[error("unknown key `{0}`; the keys are {KEYS}")]
    UnknownKey(String),
    #[error("unknown value \"{value}\" for `{key}`; the values are {choices}")]
    UnknownValue { key: &'static str, value: String, choices: String },
    #[error("`{0}` needs a value, such as {0} = \"{example}\"", example = example(.0))]
    MissingValue(&'static str),
    #[error("unknown word `{word}`; the words that stand alone are {WORDS}{hint}", hint = word_hint(.word))]
    UnknownWord { word: String },
    #[error("`not` takes exactly one condition, found {0}")]
    NotArity(usize),
    #[error(
        "conditions are nested more than {MAX_DEPTH} deep; \
         write the condition with fewer levels of `all`, `any` and `not`"
    )]
    TooDeep,
}

/// Parsing and evaluating recurse once per level, so the depth bounds the stack.
const MAX_DEPTH: usize = 64;

fn example(key: &str) -> &'static str {
    match key {
        "arch" => "x86_64",
        "compiler" => "gcc",
        "feature" => "tls",
        _ => "linux",
    }
}

fn word_hint(word: &str) -> String {
    let as_value = [
        ("os", Os::ALL.iter().any(|(_, name)| *name == word)),
        ("arch", Arch::ALL.iter().any(|(_, name)| *name == word)),
        ("compiler", CompilerKind::ALL.iter().any(|(_, name)| *name == word)),
    ];
    match as_value.into_iter().find(|(_, known)| *known) {
        Some((key, _)) => format!("; write {key} = \"{word}\""),
        None => String::new(),
    }
}

fn choices<T>(all: &[(T, &'static str)]) -> String {
    let names: Vec<String> = all.iter().map(|(_, name)| format!("\"{name}\"")).collect();
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

fn value_of<T: Copy>(
    key: &'static str,
    all: &[(T, &'static str)],
    value: &str,
) -> Result<T, CfgError> {
    all.iter().find(|(_, name)| *name == value).map(|(known, _)| *known).ok_or_else(|| {
        CfgError::UnknownValue { key, value: value.to_owned(), choices: choices(all) }
    })
}

impl FromStr for Cfg {
    type Err = CfgError;

    fn from_str(text: &str) -> Result<Self, CfgError> {
        let tokens = tokenize(text)?;
        let mut parser = Parser { tokens: &tokens, at: 0, depth: 0 };
        let starts_with_cfg = matches!(parser.peek(), Some(Token::Word("cfg")))
            && matches!(tokens.get(1), Some(Token::Open));
        if !starts_with_cfg {
            return Err(CfgError::NotCfg(text.to_owned()));
        }
        parser.at = 2;
        let expression = parser.expression()?;
        parser.expect(&Token::Close, "`)`")?;
        if let Some(token) = parser.peek() {
            return Err(CfgError::Expected {
                expected: "nothing after `cfg(…)`",
                found: token.describe(),
            });
        }
        Ok(Self { text: text.trim().to_owned(), expression })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token<'a> {
    Word(&'a str),
    Str(&'a str),
    Open,
    Close,
    Comma,
    Equals,
    Other(char),
}

impl Token<'_> {
    fn describe(&self) -> String {
        match self {
            Self::Word(word) => format!("`{word}`"),
            Self::Str(string) => format!("\"{string}\""),
            Self::Open => "`(`".to_owned(),
            Self::Close => "`)`".to_owned(),
            Self::Comma => "`,`".to_owned(),
            Self::Equals => "`=`".to_owned(),
            Self::Other(other) => format!("`{other}`"),
        }
    }
}

fn tokenize(text: &str) -> Result<Vec<Token<'_>>, CfgError> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let (token, length) = match first {
            c if c.is_whitespace() => (None, c.len_utf8()),
            '(' => (Some(Token::Open), 1),
            ')' => (Some(Token::Close), 1),
            ',' => (Some(Token::Comma), 1),
            '=' => (Some(Token::Equals), 1),
            '"' => {
                let end = rest[1..].find('"').ok_or(CfgError::UnclosedString)?;
                (Some(Token::Str(&rest[1..=end])), end + 2)
            }
            c if is_word(c) => {
                let end = rest.find(|c: char| !is_word(c)).unwrap_or(rest.len());
                (Some(Token::Word(&rest[..end])), end)
            }
            other => (Some(Token::Other(other)), other.len_utf8()),
        };
        tokens.extend(token);
        rest = &rest[length..];
    }
    Ok(tokens)
}

struct Parser<'t, 'a> {
    tokens: &'t [Token<'a>],
    at: usize,
    depth: usize,
}

const END: &str = "the end";

impl<'a> Parser<'_, 'a> {
    fn peek(&self) -> Option<&Token<'a>> {
        self.tokens.get(self.at)
    }

    fn found(&self) -> String {
        self.peek().map_or(END.to_owned(), Token::describe)
    }

    fn next(&mut self) -> Option<Token<'a>> {
        let token = self.peek().cloned();
        self.at += usize::from(token.is_some());
        token
    }

    fn expect(&mut self, token: &Token<'_>, expected: &'static str) -> Result<(), CfgError> {
        if self.peek() == Some(token) {
            self.at += 1;
            Ok(())
        } else {
            Err(CfgError::Expected { expected, found: self.found() })
        }
    }

    fn expression(&mut self) -> Result<Expression, CfgError> {
        let found = self.found();
        let Some(Token::Word(word)) = self.next() else {
            return Err(CfgError::Expected { expected: "a condition", found });
        };
        match word {
            "all" | "any" | "not" => {
                self.expect(&Token::Open, "`(` after the operator")?;
                if self.depth == MAX_DEPTH {
                    return Err(CfgError::TooDeep);
                }
                self.depth += 1;
                let list = self.list()?;
                self.depth -= 1;
                match word {
                    "all" => Ok(Expression::All(list)),
                    "any" => Ok(Expression::Any(list)),
                    _ => match <[Expression; 1]>::try_from(list) {
                        Ok([only]) => Ok(Expression::Not(Box::new(only))),
                        Err(list) => Err(CfgError::NotArity(list.len())),
                    },
                }
            }
            _ if self.peek() == Some(&Token::Equals) => {
                self.at += 1;
                let found = self.found();
                let Some(Token::Str(value)) = self.next() else {
                    return Err(CfgError::Expected { expected: "a value in quotes", found });
                };
                match word {
                    "os" => value_of("os", &Os::ALL, value).map(Expression::Os),
                    "arch" => value_of("arch", &Arch::ALL, value).map(Expression::Arch),
                    "compiler" => {
                        value_of("compiler", &CompilerKind::ALL, value).map(Expression::Compiler)
                    }
                    "feature" => Ok(Expression::Feature(value.to_owned())),
                    _ => Err(CfgError::UnknownKey(word.to_owned())),
                }
            }
            "unix" => Ok(Expression::Unix),
            "windows" => Ok(Expression::Windows),
            "os" => Err(CfgError::MissingValue("os")),
            "arch" => Err(CfgError::MissingValue("arch")),
            "compiler" => Err(CfgError::MissingValue("compiler")),
            "feature" => Err(CfgError::MissingValue("feature")),
            _ => Err(CfgError::UnknownWord { word: word.to_owned() }),
        }
    }

    /// The conditions up to the closing parenthesis, which it consumes.
    /// Empty lists and a trailing comma are allowed, as in Cargo.
    fn list(&mut self) -> Result<Vec<Expression>, CfgError> {
        let mut list = Vec::new();
        loop {
            if self.peek() == Some(&Token::Close) {
                self.at += 1;
                return Ok(list);
            }
            list.push(self.expression()?);
            match self.next() {
                Some(Token::Comma) => {}
                Some(Token::Close) => return Ok(list),
                other => {
                    let found = other.map_or(END.to_owned(), |token| token.describe());
                    return Err(CfgError::Expected { expected: "`,` or `)`", found });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(os: Option<Os>, arch: Option<Arch>) -> Target {
        Target { os, arch }
    }

    #[test]
    fn triples_that_gcc_and_clang_print_are_recognized() {
        use Arch::*;
        use Os::*;
        for (triple, os, arch) in [
            ("x86_64-linux-gnu", Linux, X86_64),
            ("x86_64-pc-linux-gnu", Linux, X86_64),
            ("x86_64-redhat-linux", Linux, X86_64),
            ("i686-redhat-linux", Linux, X86),
            ("i386-linux-gnu", Linux, X86),
            ("i686-linux-musl", Linux, X86),
            ("aarch64-linux-gnu", Linux, Aarch64),
            ("aarch64-unknown-linux-musl", Linux, Aarch64),
            ("arm-linux-gnueabihf", Linux, Arm),
            ("armv7l-unknown-linux-gnueabihf", Linux, Arm),
            ("armv7l-linux-gnueabihf", Linux, Arm),
            ("arm64-apple-darwin25.1.0", Macos, Aarch64),
            ("x86_64-apple-darwin23.6.0", Macos, X86_64),
            ("x86_64-apple-darwin", Macos, X86_64),
            ("x86_64-w64-mingw32", Windows, X86_64),
            ("i686-w64-mingw32", Windows, X86),
            ("x86_64-pc-windows-msvc", Windows, X86_64),
            ("aarch64-pc-windows-msvc", Windows, Aarch64),
            ("x86_64-unknown-freebsd14.1", Freebsd, X86_64),
            ("amd64-portbld-freebsd14.1", Freebsd, X86_64),
            ("amd64-unknown-linux-gnu", Linux, X86_64),
            ("x86_64-unknown-linux-gnu\n", Linux, X86_64),
        ] {
            let parsed = Target::from_triple(triple);
            assert_eq!(parsed, target(Some(os), Some(arch)), "{triple}");
            assert!(parsed.is_recognized(), "{triple}");
        }
    }

    #[test]
    fn unknown_parts_of_a_triple_stay_unknown() {
        for (triple, expected) in [
            ("", target(None, None)),
            ("riscv64-linux-gnu", target(Some(Os::Linux), None)),
            ("powerpc64le-linux-gnu", target(Some(Os::Linux), None)),
            ("x86_64-unknown-netbsd10.0", target(None, Some(Arch::X86_64))),
            ("aarch64-linux-android34", target(None, Some(Arch::Aarch64))),
            ("arm64-apple-ios17.0", target(None, Some(Arch::Aarch64))),
            ("x86_64-pc-cygwin", target(None, Some(Arch::X86_64))),
            ("i886-linux-gnu", target(Some(Os::Linux), None)),
            ("wasm32-unknown-emscripten", target(None, None)),
        ] {
            assert_eq!(Target::from_triple(triple), expected, "{triple}");
            assert!(!expected.is_recognized());
        }
    }

    #[test]
    fn target_name_is_one_plain_path_component() {
        for valid in
            ["x86_64-linux-musl", "aarch64-unknown-linux-gnu", "arm-linux-gnueabihf", "i686"]
        {
            assert_eq!(valid.parse::<TargetName>().unwrap().as_str(), valid);
        }
        assert_eq!("".parse::<TargetName>(), Err(TargetNameError::Empty));
        for invalid in ["..", ".hidden", "-x", "x86_64/linux", "a b", "x86_64-linux-musl\n"] {
            assert_eq!(
                invalid.parse::<TargetName>(),
                Err(TargetNameError::Invalid(invalid.to_owned())),
                "{invalid:?}"
            );
        }
    }

    fn mismatch(wanted: &str, reported: &str) -> Option<Mismatch> {
        let wanted: TargetName = wanted.parse().unwrap();
        wanted.mismatch(&Triple::new(reported.to_owned()))
    }

    #[test]
    fn target_is_built_by_a_compiler_of_the_same_processor_and_system() {
        for (wanted, reported) in [
            ("x86_64-linux-musl", "x86_64-unknown-linux-musl\n"),
            ("x86_64-linux-musl", "x86_64-linux-musl"),
            ("x86_64-linux-musl", "x86_64-alpine-linux-musl"),
            ("x86_64-unknown-linux-musl", "x86_64-alpine-linux-musl"),
            ("aarch64-linux-gnu", "aarch64-unknown-linux-gnu"),
            ("riscv64-linux-gnu", "riscv64-unknown-linux-gnu"),
            ("x86_64-w64-mingw32", "x86_64-pc-windows-gnu"),
            ("arm64-apple-darwin", "aarch64-apple-darwin24.0.0"),
        ] {
            assert_eq!(mismatch(wanted, reported), None, "{wanted} by {reported}");
        }
        for (wanted, reported) in [
            ("aarch64-linux-gnu", "x86_64-pc-linux-gnu"),
            ("x86_64-linux-musl", "x86_64-apple-darwin"),
            ("riscv64-linux-gnu", "powerpc64le-linux-gnu"),
            ("riscv64-linux-gnu", "riscv64-unknown-netbsd"),
            ("aarch64-linux-android", "aarch64-linux-gnu"),
            ("musl", "x86_64-linux-musl"),
        ] {
            assert_eq!(
                mismatch(wanted, reported),
                Some(Mismatch::System),
                "{wanted} by {reported}"
            );
        }
    }

    #[test]
    fn c_library_named_by_the_target_must_be_the_compilers() {
        use CLibrary::*;
        for (wanted, reported) in [
            ("x86_64-linux-gnu", "x86_64-redhat-linux"),
            ("x86_64-linux-gnu", "x86_64-pc-linux-gnu"),
            ("arm-linux-gnueabihf", "armv7l-unknown-linux-gnueabihf"),
            ("arm-linux-musleabihf", "arm-linux-musleabihf"),
            ("x86_64-linux", "x86_64-alpine-linux-musl"),
            ("x86_64-unknown-linux", "x86_64-pc-linux-gnu"),
        ] {
            assert_eq!(mismatch(wanted, reported), None, "{wanted} by {reported}");
        }
        for (wanted, reported, expected) in [
            ("x86_64-linux-musl", "x86_64-pc-linux-gnu", Some(Gnu)),
            ("x86_64-linux-musl", "x86_64-redhat-linux", Some(Gnu)),
            ("aarch64-linux-musl", "aarch64-linux-gnu", Some(Gnu)),
            ("aarch64-linux-gnu", "aarch64-alpine-linux-musl", Some(Musl)),
            ("arm-linux-musleabihf", "arm-linux-gnueabihf", Some(Gnu)),
            ("arm-linux-gnueabihf", "arm-linux-musleabihf", Some(Musl)),
            ("i686-linux-musl", "i386-linux-gnu", Some(Gnu)),
            ("x86_64-pc-windows-gnu", "x86_64-w64-mingw32", None),
        ] {
            let wanted_library = if wanted.contains("musl") { Musl } else { Gnu };
            assert_eq!(
                mismatch(wanted, reported),
                Some(Mismatch::CLibrary { wanted: wanted_library, found: expected }),
                "{wanted} by {reported}"
            );
        }
    }

    #[test]
    fn apple_clang_counts_as_clang() {
        assert_eq!(CompilerKind::from(Vendor::AppleClang), CompilerKind::Clang);
        assert_eq!(CompilerKind::from(Vendor::Clang), CompilerKind::Clang);
        assert_eq!(CompilerKind::from(Vendor::Gcc), CompilerKind::Gcc);
    }

    fn cfg(text: &str) -> Cfg {
        text.parse().unwrap()
    }

    fn holds(text: &str, triple: &str, compiler: CompilerKind) -> bool {
        let target = Target::from_triple(triple);
        let features = ["tls".parse().unwrap()].into();
        cfg(text).matches(&CfgFacts { target: &target, compiler, features: &features })
    }

    #[test]
    fn every_form_of_condition_is_evaluated() {
        use CompilerKind::*;
        let linux = "x86_64-pc-linux-gnu";
        let mac = "arm64-apple-darwin25.1.0";
        let mingw = "x86_64-w64-mingw32";
        for (text, triple, compiler, expected) in [
            ("cfg(os = \"linux\")", linux, Gcc, true),
            ("cfg(os = \"linux\")", mac, Clang, false),
            ("cfg(os = \"macos\")", mac, Clang, true),
            ("cfg(os = \"windows\")", mingw, Gcc, true),
            ("cfg(os = \"freebsd\")", "x86_64-unknown-freebsd14.1", Clang, true),
            ("cfg(arch = \"aarch64\")", mac, Clang, true),
            ("cfg(arch = \"x86\")", "i686-w64-mingw32", Gcc, true),
            ("cfg(arch = \"arm\")", "arm-linux-gnueabihf", Gcc, true),
            ("cfg(arch = \"x86_64\")", linux, Gcc, true),
            ("cfg(compiler = \"gcc\")", linux, Gcc, true),
            ("cfg(compiler = \"clang\")", linux, Gcc, false),
            ("cfg(compiler = \"msvc\")", "x86_64-pc-windows-msvc", Msvc, true),
            ("cfg(unix)", linux, Gcc, true),
            ("cfg(unix)", mac, Clang, true),
            ("cfg(unix)", "x86_64-unknown-freebsd14.1", Clang, true),
            ("cfg(unix)", mingw, Gcc, false),
            ("cfg(windows)", mingw, Gcc, true),
            ("cfg(windows)", linux, Gcc, false),
            ("cfg(not(windows))", linux, Gcc, true),
            ("cfg(all(os = \"linux\", arch = \"x86_64\"))", linux, Gcc, true),
            ("cfg(all(os = \"linux\", arch = \"x86_64\"))", "aarch64-linux-gnu", Gcc, false),
            ("cfg(any(os = \"macos\", windows))", mingw, Gcc, true),
            ("cfg(any(os = \"macos\", windows))", linux, Gcc, false),
            ("cfg(all(unix, not(any(os = \"macos\", compiler = \"clang\"))))", linux, Gcc, true),
            ("cfg(all(unix, not(any(os = \"macos\", compiler = \"clang\"))))", linux, Clang, false),
            ("cfg(all())", linux, Gcc, true),
            ("cfg(any())", linux, Gcc, false),
            ("  cfg ( all ( unix ,windows, ) )\n", linux, Gcc, false),
            ("cfg(any(unix,))", linux, Gcc, true),
            ("cfg(feature = \"tls\")", linux, Gcc, true),
            ("cfg(feature = \"zlib\")", linux, Gcc, false),
            ("cfg(all(unix, not(feature = \"zlib\")))", mac, Clang, true),
        ] {
            assert_eq!(holds(text, triple, compiler), expected, "{text} on {triple} {compiler}");
        }
    }

    #[test]
    fn on_an_unknown_target_only_negations_hold() {
        let unknown = "riscv64-unknown-netbsd";
        for text in ["cfg(unix)", "cfg(windows)", "cfg(os = \"linux\")", "cfg(arch = \"x86\")"] {
            assert!(!holds(text, unknown, CompilerKind::Gcc), "{text}");
            let negated = format!("cfg(not({}))", &text[4..text.len() - 1]);
            assert!(holds(&negated, unknown, CompilerKind::Gcc), "{negated}");
        }
    }

    #[test]
    fn features_are_named_once_in_order() {
        let condition =
            cfg("cfg(any(feature = \"b\", not(feature = \"a\"), all(unix, feature = \"b\")))");
        assert_eq!(condition.features(), ["b", "a"]);
        assert!(cfg("cfg(unix)").features().is_empty());
    }

    #[test]
    fn a_dependency_condition_holds_by_system_and_compiler_and_names_no_feature() {
        let platform =
            |triple: &str, compiler| Platform { target: Target::from_triple(triple), compiler };
        let linux = platform("x86_64-pc-linux-gnu", CompilerKind::Gcc);
        let mac = platform("arm64-apple-darwin25.1.0", CompilerKind::Clang);
        for (text, on_linux, on_mac) in [
            ("cfg(os = \"linux\")", true, false),
            ("cfg(all(unix, not(os = \"linux\")))", false, true),
            ("cfg(any(compiler = \"clang\", arch = \"x86_64\"))", true, true),
            ("cfg(windows)", false, false),
        ] {
            let condition: DependencyCfg = text.parse().unwrap();
            assert_eq!(
                (condition.holds(&linux), condition.holds(&mac)),
                (on_linux, on_mac),
                "{text}"
            );
            assert_eq!(condition.to_string(), text);
        }
        let error = "cfg(any(unix, feature = \"tls\"))".parse::<DependencyCfg>().unwrap_err();
        assert_eq!(
            error.to_string(),
            "`cfg(any(unix, feature = \"tls\"))` names the feature `tls`, but a dependency cannot \
             depend on a feature\n  write the dependency with `optional = true` under \
             [dependencies] and list `dep:<name>` in the feature `tls` under [features]"
        );
        assert!(matches!("cfg(os)".parse::<DependencyCfg>(), Err(DependencyCfgError::Cfg(_))));
    }

    #[test]
    fn condition_keeps_its_text() {
        assert_eq!(cfg(" cfg(unix) ").to_string(), "cfg(unix)");
        assert_eq!(cfg("cfg(not( windows ))").as_str(), "cfg(not( windows ))");
    }

    fn error(text: &str) -> String {
        text.parse::<Cfg>().unwrap_err().to_string()
    }

    #[test]
    fn every_mistake_is_explained() {
        for (text, message) in [
            (
                "x86_64-pc-linux-gnu",
                "`x86_64-pc-linux-gnu` is not a condition; target tables are chosen by `cfg(…)`, \
                 such as [target.'cfg(os = \"linux\")'.build]",
            ),
            (
                "unix",
                "`unix` is not a condition; target tables are chosen by `cfg(…)`, such as [target.'cfg(os = \"linux\")'.build]",
            ),
            (
                "cfg(oss = \"linux\")",
                "unknown key `oss`; the keys are `os`, `arch`, `compiler` and `feature`",
            ),
            (
                "cfg(os = \"mac\")",
                "unknown value \"mac\" for `os`; the values are \"linux\", \"macos\", \"windows\" and \"freebsd\"",
            ),
            (
                "cfg(arch = \"amd64\")",
                "unknown value \"amd64\" for `arch`; the values are \"x86\", \"x86_64\", \"arm\" and \"aarch64\"",
            ),
            (
                "cfg(compiler = \"apple-clang\")",
                "unknown value \"apple-clang\" for `compiler`; the values are \"gcc\", \"clang\" and \"msvc\"",
            ),
            ("cfg(os = \"Linux\")", "unknown value \"Linux\" for `os`"),
            ("cfg(os)", "`os` needs a value, such as os = \"linux\""),
            ("cfg(arch)", "`arch` needs a value, such as arch = \"x86_64\""),
            ("cfg(compiler)", "`compiler` needs a value, such as compiler = \"gcc\""),
            ("cfg(feature)", "`feature` needs a value, such as feature = \"tls\""),
            (
                "cfg(linux)",
                "unknown word `linux`; the words that stand alone are `unix` and `windows`; \
                 write os = \"linux\"",
            ),
            (
                "cfg(gcc)",
                "unknown word `gcc`; the words that stand alone are `unix` and `windows`; \
                 write compiler = \"gcc\"",
            ),
            (
                "cfg(posix)",
                "unknown word `posix`; the words that stand alone are `unix` and `windows`",
            ),
            ("cfg(not(unix, windows))", "`not` takes exactly one condition, found 2"),
            ("cfg(not())", "`not` takes exactly one condition, found 0"),
            ("cfg(os = linux)", "expected a value in quotes, found `linux`"),
            ("cfg(os = \"linux)", "a string is not closed with `\"`"),
            ("cfg(unix", "expected `)`, found the end"),
            ("cfg(all(unix windows))", "expected `,` or `)`, found `windows`"),
            ("cfg(all(unix,", "expected a condition, found the end"),
            ("cfg(not unix)", "expected `(` after the operator, found `unix`"),
            ("cfg()", "expected a condition, found `)`"),
            ("cfg(unix) cfg(windows)", "expected nothing after `cfg(…)`, found `cfg`"),
            ("cfg(unix && windows)", "expected `)`, found `&`"),
            ("cfg(\"linux\")", "expected a condition, found \"linux\""),
        ] {
            let found = error(text);
            assert!(found.starts_with(message), "{text}: {found}");
        }
    }

    fn nested(depth: usize) -> String {
        format!("cfg({}unix{})", "not(".repeat(depth), ")".repeat(depth))
    }

    #[test]
    fn nesting_is_limited_instead_of_overflowing_the_stack() {
        assert!(holds(&nested(64), "x86_64-pc-linux-gnu", CompilerKind::Gcc));
        for depth in [65, 20_000] {
            assert_eq!(
                error(&nested(depth)),
                "conditions are nested more than 64 deep; \
                 write the condition with fewer levels of `all`, `any` and `not`"
            );
        }
        let wide = format!("cfg(all({}))", "all(),".repeat(20_000));
        assert!(wide.parse::<Cfg>().is_ok());
    }
}
