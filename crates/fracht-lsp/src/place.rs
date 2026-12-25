//! Where in a manifest an error belongs. The checks that run after the TOML
//! has been read name tables, keys and values but carry no position; this
//! turns what an error names into a path and finds that path in toml's
//! span-preserving parse of the same text.

use std::ops::Range;

use fracht_core::generate::GenerateError;
use fracht_core::language::StandardError;
use fracht_core::layout::{LayoutError, Origin};
use fracht_core::manifest::{ManifestError, Table};
use fracht_core::name::PackageName;
use fracht_core::target::Cfg;
use fracht_ops::package::PackageError;
use toml::Spanned;
use toml::de::{DeTable, DeValue};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Key(String),
    /// Any key of the table, the first that leads to a match.
    Any,
    /// The table of an array of tables whose `name` is this, the first or
    /// the last of them.
    Named {
        name: String,
        last: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    /// The header of the table the path leads to.
    Header,
    Key,
    Value,
    /// The entry of the array with this text, else the whole array.
    Entry(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: Vec<Step>,
    pub spot: Spot,
}

impl Place {
    fn new(path: Vec<Step>, spot: Spot) -> Self {
        Self { path, spot }
    }

    fn below(mut path: Vec<Step>, key: &str, spot: Spot) -> Self {
        path.push(key_step(key));
        Self { path, spot }
    }
}

fn key_step(key: &str) -> Step {
    Step::Key(key.to_owned())
}

fn keys(keys: &[&str]) -> Vec<Step> {
    keys.iter().map(|key| key_step(key)).collect()
}

fn conditional(cfg: Option<&Cfg>, rest: &[&str]) -> Vec<Step> {
    let mut path = match cfg {
        Some(cfg) => vec![key_step("target"), key_step(cfg.as_str())],
        None => Vec::new(),
    };
    path.extend(keys(rest));
    path
}

fn table_path(table: &Table) -> Vec<Step> {
    match table {
        Table::Build(cfg) => conditional(cfg.as_ref(), &["build"]),
        Table::BuildTest(cfg) => conditional(cfg.as_ref(), &["build", "test"]),
        Table::BuildCMake(cfg) => conditional(cfg.as_ref(), &["build", "cmake"]),
        Table::Exports(cfg) => conditional(cfg.as_ref(), &["exports"]),
        Table::Profile(kind) => keys(&["profile", kind.dir_name()]),
    }
}

/// `[[bin]]` or `[[test]]`, as the errors write them.
fn array_of(table: &str) -> &str {
    table.trim_start_matches("[[").trim_end_matches("]]")
}

fn program(table: &str, name: &str, last: bool) -> Vec<Step> {
    vec![key_step(array_of(table)), Step::Named { name: name.to_owned(), last }]
}

/// A key of the step of `[[generate]]` or of `[[target.'cfg(…)'.generate]]` that is named `name`.
fn in_generate(name: &str, last: bool, key: &str, spot: Spot) -> Vec<Place> {
    let conditional = vec![
        key_step("target"),
        Step::Any,
        key_step("generate"),
        Step::Named { name: name.to_owned(), last },
    ];
    vec![
        Place::below(program(GENERATE, name, last), key, spot.clone()),
        Place::below(conditional, key, spot),
    ]
}

fn package_header() -> Vec<Place> {
    vec![Place::new(keys(&["package"]), Spot::Header)]
}

/// The places an error names, the most precise first. An error with a
/// position of its own, or none at all, has none.
pub fn of_manifest_error(error: &ManifestError) -> Vec<Place> {
    let build_any = || vec![key_step("target"), Step::Any, key_step("build")];
    match error {
        ManifestError::Syntax(_) => Vec::new(),
        ManifestError::RecipeOnly { key } => vec![Place::below(keys(&["build"]), key, Spot::Key)],
        ManifestError::NoEffect { key, table, .. } => {
            vec![Place::below(table_path(table), key, Spot::Key)]
        }
        ManifestError::EmptyEntry { list, table } => {
            vec![Place::below(table_path(table), list, Spot::Entry(String::new()))]
        }
        ManifestError::ExcludeWithCMake => vec![
            Place::below(keys(&["build"]), "exclude", Spot::Key),
            Place::below(build_any(), "exclude", Spot::Key),
        ],
        ManifestError::SourceDirWithoutCMake => {
            vec![Place::new(keys(&["build", "cmake", "source-dir"]), Spot::Key)]
        }
        ManifestError::SourceDirInBuildOutput { .. } => {
            vec![Place::new(keys(&["build", "cmake", "source-dir"]), Spot::Value)]
        }
        ManifestError::ProgramWithoutFixedLayout { table, .. } => match *table {
            "[build.test]" => vec![
                Place::new(keys(&["build", "test"]), Spot::Header),
                Place::below(build_any(), "test", Spot::Header),
            ],
            table => vec![Place::new(vec![key_step(array_of(table))], Spot::Header)],
        },
        ManifestError::ProgramWithoutSources { table, name, .. } => {
            vec![Place::below(program(table, name, false), "sources", Spot::Value)]
        }
        ManifestError::DuplicateProgram { table, name } => {
            vec![Place::below(program(table, name, true), "name", Spot::Value)]
        }
        ManifestError::TestNamedLikePackage { name } => {
            vec![Place::below(program("[[test]]", name, false), "name", Spot::Value)]
        }
        ManifestError::TestOutsideTests { name, pattern } => {
            let entry = Spot::Entry(pattern.clone());
            vec![Place::below(program("[[test]]", name, false), "sources", entry)]
        }
        ManifestError::TargetSourcesWithoutSources { cfg } => {
            vec![Place::new(keys(&["target", cfg, "build", "sources"]), Spot::Key)]
        }
        ManifestError::UnknownCfgFeature { cfg, .. } => {
            vec![Place::new(keys(&["target", cfg]), Spot::Key)]
        }
        ManifestError::OptionalDevDependency { name } => optional_key("dev-dependencies", name),
        ManifestError::OptionalBuildDependency { name } => optional_key("build-dependencies", name),
        ManifestError::BuildDependsOnItself { name } => {
            vec![Place::new(keys(&["build-dependencies", name.as_str()]), Spot::Key)]
        }
        ManifestError::UnreachableOptional { name } => optional_key("dependencies", name),
        ManifestError::DifferingEntries { name, kind, condition, .. } => {
            let mut path = vec![kind.table(), name.as_str()];
            if let Some(condition) = condition {
                path.splice(0..0, ["target", condition.as_str()]);
            }
            vec![Place::new(keys(&path), Spot::Key)]
        }
        ManifestError::RequiredDependencyEntry { feature, name } => {
            vec![Place::new(keys(&["features", feature]), Spot::Entry(format!("dep:{name}")))]
        }
        ManifestError::UnknownDependencyEntry { feature, entry, .. } => {
            vec![Place::new(keys(&["features", feature]), Spot::Entry(entry.clone()))]
        }
        ManifestError::DuplicateGenerate { name } => in_generate(name, true, "name", Spot::Value),
        ManifestError::DuplicateConditionalGenerate { name, .. } => {
            let mut places = in_generate(name, true, "name", Spot::Value);
            places.reverse();
            places
        }
        ManifestError::ConditionalConanWithoutConan { cfg } => {
            vec![Place::new(keys(&["target", cfg, "conan"]), Spot::Header)]
        }
        ManifestError::GenerateWithCMake { name } => in_generate(name, false, "name", Spot::Value),
        ManifestError::GenerateModuleNotDeclared { name, .. } => {
            in_generate(name, false, "tool", Spot::Value)
        }
        ManifestError::GenerateBinUnknown { step, field, .. } => {
            in_generate(step, false, field, Spot::Value)
        }
        ManifestError::ReplacesItself { table, name } => {
            vec![Place::new(keys(&[table, name.as_str()]), Spot::Key)]
        }
        ManifestError::Workspace(_) => vec![Place::new(keys(&["workspace"]), Spot::Header)],
    }
}

const GENERATE: &str = "[[generate]]";

fn of_generate_error(error: &GenerateError) -> Vec<Place> {
    match error {
        GenerateError::NothingToEach { step, .. } => {
            in_generate(step.as_str(), false, "for-each", Spot::Value)
        }
        GenerateError::UnmatchedInput { step, entry, .. } => {
            in_generate(step.as_str(), false, "inputs", Spot::Entry(entry.clone()))
        }
        GenerateError::SameOutput { step, .. } => {
            in_generate(step.as_str(), false, "outputs", Spot::Value)
        }
        GenerateError::NoSuchProgram { step, .. } | GenerateError::ToolNotBuilt { step, .. } => {
            let mut places =
                vec![Place::new(program(GENERATE, step.as_str(), false), Spot::Header)];
            let any = [key_step("target"), Step::Any, key_step("generate")];
            let named = Step::Named { name: step.as_str().to_owned(), last: false };
            places.push(Place::new([any.to_vec(), vec![named]].concat(), Spot::Header));
            places
        }
    }
}

fn optional_key(section: &str, name: &PackageName) -> Vec<Place> {
    let dependency = keys(&[section, name.as_str()]);
    vec![Place::below(dependency.clone(), "optional", Spot::Key), Place::new(dependency, Spot::Key)]
}

/// What loading a package from its directory reports, except the errors of
/// its manifest, which [`of_manifest_error`] places.
pub fn of_package_error(error: &PackageError) -> Vec<Place> {
    match error {
        PackageError::NotFound { .. }
        | PackageError::Manifest { .. }
        | PackageError::AngleIncludes(_)
        | PackageError::Workspace(_)
        | PackageError::Io(_) => Vec::new(),
        PackageError::Inherit(failure) => {
            let path: Vec<&str> = failure.at.iter().map(String::as_str).collect();
            vec![Place::new(keys(&path), Spot::Key)]
        }
        PackageError::MissingDirectory { .. } => package_header(),
        PackageError::UnmatchedExclude { table, pattern, .. } => {
            vec![Place::below(table_path(table), "exclude", Spot::Entry(pattern.clone()))]
        }
        PackageError::Layout { source, .. } => of_layout_error(source),
        PackageError::Generate(error) => of_generate_error(error),
        PackageError::UnmatchedConditionalSource { cfg, entry, .. } => {
            let path = keys(&["target", cfg, "build", "sources"]);
            vec![Place::new(path, Spot::Entry(entry.clone()))]
        }
    }
}

fn origin(origin: &Origin) -> Option<Vec<Step>> {
    match origin {
        Origin::Bin { name } => Some(program("[[bin]]", name, false)),
        Origin::Test { name } => Some(program("[[test]]", name, false)),
        Origin::Main { .. }
        | Origin::BinFile { .. }
        | Origin::BinDir { .. }
        | Origin::DefaultTests { .. } => None,
    }
}

fn at_origins(origins: [&Origin; 2], key: &str, spot: &Spot) -> Vec<Place> {
    let paths = origins.into_iter().filter_map(origin);
    paths.map(|path| Place::below(path, key, spot.clone())).collect()
}

pub fn of_layout_error(error: &LayoutError) -> Vec<Place> {
    match error {
        LayoutError::UnmatchedExclude { table, pattern } => {
            vec![Place::below(table_path(table), "exclude", Spot::Entry(pattern.clone()))]
        }
        LayoutError::InvalidProgramName { .. } | LayoutError::TwoMains { .. } => Vec::new(),
        LayoutError::SameName { first, second, .. }
        | LayoutError::SameMacro { first, second, .. }
        | LayoutError::SameOutput { first, second, .. } => {
            at_origins([second, first], "name", &Spot::Value)
        }
        LayoutError::ClaimedTwice { first, second, .. } => {
            at_origins([second, first], "sources", &Spot::Value)
        }
        LayoutError::UnmatchedProgram { target, pattern, .. } => {
            at_origins([target, target], "sources", &Spot::Entry(pattern.clone()))
        }
        LayoutError::ProgramInTests { target, file } => {
            at_origins([target, target], "sources", &Spot::Entry(file.clone()))
        }
    }
}

/// The table of a member that only the workspace's top may have.
pub fn of_member_table(table: &str) -> Vec<Place> {
    vec![Place::new(keys(&[table]), Spot::Header)]
}

/// The `path` of a dependency, with the dependency's name if it has none.
/// `condition` is that of the target table the entry is in, if any.
pub fn of_path_dependency(condition: Option<&str>, section: &str, name: &str) -> Vec<Place> {
    let mut entry: Vec<&str> = condition.map(|cfg| vec!["target", cfg]).unwrap_or_default();
    entry.extend([section, name]);
    let mut path = entry.clone();
    path.push("path");
    vec![Place::new(keys(&path), Spot::Value), Place::new(keys(&entry), Spot::Key)]
}

pub fn of_standard_error(error: &StandardError) -> Vec<Place> {
    match error {
        StandardError::MissingC { .. }
        | StandardError::MissingCxx { .. }
        | StandardError::RootWithoutCxx { .. } => package_header(),
    }
}

/// The span of the first of `places` that the text has.
pub fn locate(root: &DeTable<'_>, places: &[Place]) -> Option<Range<usize>> {
    places.iter().find_map(|place| find_in_table(root, &place.path, &place.spot))
}

fn find_in_table(table: &DeTable<'_>, steps: &[Step], spot: &Spot) -> Option<Range<usize>> {
    let (step, rest) = steps.split_first()?;
    let matching = |key: &Spanned<_>| match step {
        Step::Key(name) => key_text(key) == name,
        Step::Any => true,
        Step::Named { .. } => false,
    };
    table
        .iter()
        .filter(|(key, _)| matching(key))
        .find_map(|(key, value)| find(value, key.span(), rest, spot))
}

fn key_text<'a>(key: &'a Spanned<std::borrow::Cow<'_, str>>) -> &'a str {
    key.get_ref()
}

fn find(
    value: &Spanned<DeValue<'_>>,
    key: Range<usize>,
    steps: &[Step],
    spot: &Spot,
) -> Option<Range<usize>> {
    let Some((step, rest)) = steps.split_first() else {
        return Some(at(value, key, spot));
    };
    match (step, value.get_ref()) {
        (Step::Named { name, last }, DeValue::Array(array)) => {
            let named = |table: &&Spanned<DeValue<'_>>| {
                let table = table.get_ref().as_table();
                table.and_then(|table| name_of(table)) == Some(name.as_str())
            };
            let mut matching = array.iter().filter(named);
            let table = if *last { matching.next_back() } else { matching.next() }?;
            let span = table.span();
            match rest.is_empty() {
                true => Some(at(table, span, spot)),
                false => find_in_table(table.get_ref().as_table()?, rest, spot),
            }
        }
        (_, DeValue::Table(table)) => find_in_table(table, steps, spot),
        _ => None,
    }
}

fn name_of<'a>(table: &'a DeTable<'_>) -> Option<&'a str> {
    let (_, name) = table.iter().find(|(key, _)| key_text(key) == "name")?;
    name.get_ref().as_str()
}

fn at(value: &Spanned<DeValue<'_>>, key: Range<usize>, spot: &Spot) -> Range<usize> {
    match spot {
        Spot::Header | Spot::Value => value.span(),
        Spot::Key => key,
        Spot::Entry(entry) => {
            let array = value.get_ref().as_array();
            let found = array.and_then(|array| {
                array.iter().find(|item| item.get_ref().as_str() == Some(entry.as_str()))
            });
            found.map_or_else(|| value.span(), Spanned::span)
        }
    }
}

/// serde reports an unknown key of a map that is checked as a whole, such
/// as `[tools]`, at the table; this finds the key in it.
pub fn unknown_key_in_table(
    root: &DeTable<'_>,
    table_span: &Range<usize>,
    key: &str,
) -> Option<Range<usize>> {
    root.iter().find_map(|(_, value)| key_in(value, table_span, key))
}

fn key_in(
    value: &Spanned<DeValue<'_>>,
    table_span: &Range<usize>,
    key: &str,
) -> Option<Range<usize>> {
    match value.get_ref() {
        DeValue::Table(table) => {
            if value.span() == *table_span
                && let Some((found, _)) = table.iter().find(|(found, _)| key_text(found) == key)
            {
                return Some(found.span());
            }
            table.iter().find_map(|(_, value)| key_in(value, table_span, key))
        }
        DeValue::Array(array) => array.iter().find_map(|value| key_in(value, table_span, key)),
        _ => None,
    }
}
