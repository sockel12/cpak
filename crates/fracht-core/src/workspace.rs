//! Workspaces: packages below one top manifest with `[workspace]` that share
//! one lockfile and one build directory, and may take values from the top
//! manifest with `{ workspace = true }`.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde::de::IgnoredAny;
use toml_edit::{DocumentMut, InlineTable, Item, TableLike, Value};

use crate::brand;
use crate::c_std::CStd;
use crate::conan::{ConanTable, TargetConan};
use crate::cxx_std::CxxStandard;
use crate::libraries::LibrariesTable;
use crate::manifest::{Dependency, Manifest, Override, Patch, Profiles, Replacements, Targets};
use crate::name::PackageName;
use crate::path::RelativePath;
use crate::pattern;
use crate::target::{Cfg, CfgFacts};
use crate::version::Version;

/// The key that makes a value come from the workspace.
pub const KEY: &str = "workspace";
/// The fields of `[package]` that a member can take from `[workspace.package]`.
pub const INHERITABLE_FIELDS: [&str; 4] = ["version", "license", "cxx-std", "c-std"];
/// What a member can add to a dependency it takes from `[workspace.dependencies]`.
pub const DEPENDENCY_ADDITIONS: [&str; 2] = ["features", "optional"];
const DEPENDENCY_TABLES: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// The tables that only the root manifest has a say in: of the workspace's
/// top in a workspace, else of the package a command runs in. The same
/// table in a member is ignored, with a warning.
pub const ROOT_ONLY_TABLES: [&str; 3] = ["conan", "libraries", "profile"];

/// The `[workspace]` table of a top manifest.
#[derive(Clone, Debug)]
pub struct WorkspaceTable {
    pub members: Vec<RelativePath>,
    pub exclude: Vec<RelativePath>,
    /// `[workspace.package]`, as written, by key.
    package: BTreeMap<String, Value>,
    /// `[workspace.dependencies]`, each as an inline table or a requirement.
    dependencies: BTreeMap<PackageName, Value>,
}

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    #[error("{0}")]
    Syntax(#[from] toml::de::Error),
    #[error(
        "`optional` under [workspace.dependencies] for `{0}` has no effect there\n  \
         whether a dependency is optional is each member's choice: \
         write `{0} = {{ workspace = true, optional = true }}` in the member"
    )]
    OptionalDependency(PackageName),
}

#[derive(Deserialize)]
struct File {
    workspace: Option<Typed>,
}

/// Read only to check the table and to report a mistake at its place.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Typed {
    #[serde(default)]
    members: Vec<RelativePath>,
    #[serde(default)]
    exclude: Vec<RelativePath>,
    #[serde(default)]
    #[expect(dead_code, reason = "parsed to check it")]
    package: TypedPackage,
    #[serde(default)]
    dependencies: BTreeMap<PackageName, Dependency>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
#[expect(dead_code, reason = "parsed to check it")]
struct TypedPackage {
    version: Option<Version>,
    license: Option<String>,
    cxx_std: Option<CxxStandard>,
    c_std: Option<CStd>,
}

/// Which part a package below a workspace's top has in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Membership {
    /// The top manifest itself.
    Top,
    Member,
    /// Named by `exclude`: a package of its own.
    Excluded,
    /// Neither a member nor excluded, which is a mistake.
    Outside,
}

impl WorkspaceTable {
    /// The `[workspace]` table of a manifest, if it has one.
    pub fn parse(text: &str) -> Result<Option<Self>, WorkspaceError> {
        let File { workspace } = toml::from_str(text)?;
        let Some(typed) = workspace else { return Ok(None) };
        if let Some((name, _)) =
            typed.dependencies.iter().find(|(_, dependency)| dependency.optional)
        {
            return Err(WorkspaceError::OptionalDependency(name.clone()));
        }
        // It parsed as TOML above, so it does here.
        let document: DocumentMut = text.parse().unwrap_or_default();
        let table = document.get(KEY).and_then(Item::as_table_like);
        let section = |name: &str| table.and_then(|table| table.get(name)?.as_table_like());
        let mut package = BTreeMap::new();
        for (key, item) in section("package").into_iter().flat_map(|section| section.iter()) {
            if let Some(value) = as_value(item) {
                package.insert(key.to_owned(), value);
            }
        }
        let mut dependencies = BTreeMap::new();
        for (name, item) in section("dependencies").into_iter().flat_map(|section| section.iter()) {
            let (Ok(name), Some(value)) = (name.parse::<PackageName>(), as_value(item)) else {
                continue;
            };
            dependencies.insert(name, value);
        }
        Ok(Some(Self { members: typed.members, exclude: typed.exclude, package, dependencies }))
    }

    /// What the package in `dir` is to the workspace, with `dir` relative to
    /// the top and `/` between its names, the top itself being `.`. A member
    /// that `members` names without a pattern stays one even where
    /// `exclude` covers it.
    pub fn membership(&self, dir: &str) -> Membership {
        let dir = pattern::parts(dir);
        if dir.is_empty() {
            return Membership::Top;
        }
        let named = |entry: &RelativePath| pattern::parts(entry.as_str()) == dir;
        if self.members.iter().any(named) {
            return Membership::Member;
        }
        let covers = |entry: &RelativePath| {
            let excluded = pattern::parts(entry.as_str());
            dir.starts_with(&excluded) && !excluded.is_empty()
        };
        if self.exclude.iter().any(covers) {
            return Membership::Excluded;
        }
        let fits = |entry: &RelativePath| pattern::matches(&pattern::parts(entry.as_str()), &dir);
        if self.members.iter().any(fits) { Membership::Member } else { Membership::Outside }
    }

    /// Whether `[workspace.package]` or `[workspace.dependencies]` give anything.
    pub fn inherits_anything(&self) -> bool {
        !self.package.is_empty() || !self.dependencies.is_empty()
    }

    /// The keys that `[workspace.package]` sets, in the order of [`INHERITABLE_FIELDS`].
    pub fn package_keys(&self) -> Vec<&'static str> {
        INHERITABLE_FIELDS.into_iter().filter(|key| self.package.contains_key(*key)).collect()
    }

    /// The names in `[workspace.dependencies]`, for completion.
    pub fn dependency_names(&self) -> impl Iterator<Item = &PackageName> {
        self.dependencies.keys()
    }
}

/// An item as a value of one line: a table becomes an inline table.
fn as_value(item: &Item) -> Option<Value> {
    let mut value = match item {
        Item::Value(value) => value.clone(),
        Item::Table(table) => Value::InlineTable(table.clone().into_inline_table()),
        _ => return None,
    };
    value.decor_mut().clear();
    Some(value)
}

/// What a manifest takes from its workspace, wrong.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum InheritError {
    #[error(
        "{place} is `{{ workspace = false }}`, which takes nothing from the workspace\n  \
         write the value itself, or `{{ workspace = true }}` to take it from [workspace.{section}] of {top}"
    )]
    False { place: String, section: &'static str, top: String },
    #[error(
        "{place} has `workspace = {found}`, but only `true` takes a value from the workspace\n  \
         write `{{ workspace = true }}`"
    )]
    NotTrue { place: String, found: String },
    #[error(
        "`{key}` under [package] is taken from the workspace, but [workspace.package] of {top} has no `{key}`\n  \
         add `{key}` under [workspace.package] there, or write the value here"
    )]
    UndefinedField { key: String, top: String },
    #[error(
        "`{name}` under [{table}] is taken from the workspace, but [workspace.dependencies] of {top} has no `{name}`\n  \
         add `{name}` under [workspace.dependencies] there, such as {name} = \"1.0\", or write the requirement here"
    )]
    UndefinedDependency { name: String, table: String, top: String },
    #[error(
        "`{key}` under [package] cannot be taken from the workspace\n  \
         only {} can; write the value itself",
        crate::feature::listed(INHERITABLE_FIELDS.into_iter())
    )]
    NotInheritable { key: String },
    #[error(
        "`{key}` under [package] has `workspace = true` and other keys\n  \
         a value taken from the workspace stands alone: write `{key} = {{ workspace = true }}`"
    )]
    FieldWithKeys { key: String },
    #[error(
        "`{name}` under [{table}] is taken from the workspace and also sets `{key}`\n  \
         only `features` and `optional` can be added to an inherited dependency; \
         set `{key}` for `{name}` under [workspace.dependencies] of {top}"
    )]
    DependencyWithKey { name: String, table: String, key: String, top: String },
    #[error(
        "{place} is taken from the workspace, but this package is in no workspace\n  \
         no {manifest} with [workspace] that lists it as a member is above it; write the value itself",
        manifest = brand::MANIFEST_FILE
    )]
    NoWorkspace { place: String },
}

/// Where a value is taken from the workspace, for messages and positions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inherited {
    /// `version under [package]` or `fmt under [dependencies]`, as messages name it.
    pub place: String,
    /// The keys of the tables and the key itself, to find the line.
    pub path: Vec<String>,
}

/// The tables whose entries may take from the workspace, by their keys,
/// with their names as messages write them: `[package]`, the dependency
/// tables, and those of the `[target.'cfg(…)']` tables.
fn inheriting_tables(document: &toml_edit::Table) -> Vec<(Vec<String>, String)> {
    let mut tables = vec![(vec!["package".to_owned()], "package".to_owned())];
    tables.extend(DEPENDENCY_TABLES.map(|table| (vec![table.to_owned()], table.to_owned())));
    let targets = document.get("target").and_then(Item::as_table_like);
    for (cfg, _) in targets.into_iter().flat_map(|targets| targets.iter()) {
        for table in DEPENDENCY_TABLES {
            let keys = vec!["target".to_owned(), cfg.to_owned(), table.to_owned()];
            tables.push((keys, format!("target.'{cfg}'.{table}")));
        }
    }
    tables
}

fn table_at<'a>(document: &'a toml_edit::Table, keys: &[String]) -> Option<&'a dyn TableLike> {
    let (first, rest) = keys.split_first()?;
    let mut table = document.get(first)?.as_table_like()?;
    for key in rest {
        table = table.get(key)?.as_table_like()?;
    }
    Some(table)
}

fn table_at_mut<'a>(
    document: &'a mut toml_edit::Table,
    keys: &[String],
) -> Option<&'a mut dyn TableLike> {
    let (first, rest) = keys.split_first()?;
    let mut table = document.get_mut(first)?.as_table_like_mut()?;
    for key in rest {
        table = table.get_mut(key)?.as_table_like_mut()?;
    }
    Some(table)
}

/// Every place in a manifest that takes something from the workspace, in
/// the order of the tables. Empty for a manifest that is not valid TOML.
pub fn inherited(text: &str) -> Vec<Inherited> {
    let Ok(document) = text.parse::<DocumentMut>() else { return Vec::new() };
    let mut found = Vec::new();
    for (keys, section) in inheriting_tables(document.as_table()) {
        let Some(table) = table_at(document.as_table(), &keys) else { continue };
        for (key, item) in table.iter() {
            if item.as_table_like().is_some_and(|entry| entry.contains_key(KEY)) {
                let mut path = keys.clone();
                path.push(key.to_owned());
                found.push(Inherited { place: format!("`{key}` under [{section}]"), path });
            }
        }
    }
    found
}

/// Where in a manifest's text the key at `path` begins, for messages.
pub fn offset_of(text: &str, path: &[String]) -> Option<usize> {
    let document = toml_edit::Document::parse(text).ok()?;
    let (last, tables) = path.split_last()?;
    let table = table_at(document.as_table(), tables)?;
    let (key, _) = table.get_key_value(last)?;
    key.span().map(|span| span.start)
}

/// Replaces every `{ workspace = true }` of a member's manifest with what
/// `workspace` gives. `to_top` leads from the member's directory to the
/// workspace's top, such as `..` or `../..`, `.` for the top itself, and
/// keeps the `path` of an inherited dependency pointing where it did.
/// `top` names the top manifest in messages.
pub fn inherit(
    text: &str,
    workspace: &WorkspaceTable,
    to_top: &str,
    top: &str,
) -> Result<String, (InheritError, Vec<String>)> {
    let Ok(mut document) = text.parse::<DocumentMut>() else { return Ok(text.to_owned()) };
    let at = |section: &str, key: &str| vec![section.to_owned(), key.to_owned()];
    if let Some(package) = document.get_mut("package").and_then(Item::as_table_like_mut) {
        let keys: Vec<String> = package.iter().map(|(key, _)| key.to_owned()).collect();
        for key in keys {
            let Some(entry) = package.get(&key).and_then(Item::as_table_like) else { continue };
            if !entry.contains_key(KEY) {
                continue;
            }
            let error = |error| (error, at("package", &key));
            let place = format!("`{key}` under [package]");
            switch(entry, &place, "package", top).map_err(error)?;
            if !INHERITABLE_FIELDS.contains(&key.as_str()) {
                return Err(error(InheritError::NotInheritable { key: key.clone() }));
            }
            if entry.len() > 1 {
                return Err(error(InheritError::FieldWithKeys { key: key.clone() }));
            }
            let Some(value) = workspace.package.get(&key) else {
                let top = top.to_owned();
                return Err(error(InheritError::UndefinedField { key: key.clone(), top }));
            };
            package.insert(&key, Item::Value(value.clone()));
        }
    }
    let tables = inheriting_tables(document.as_table());
    for (keys, table) in tables.into_iter().skip(1) {
        let Some(dependencies) = table_at_mut(document.as_table_mut(), &keys) else {
            continue;
        };
        let names: Vec<String> = dependencies.iter().map(|(name, _)| name.to_owned()).collect();
        for name in names {
            let Some(entry) = dependencies.get(&name).and_then(Item::as_table_like) else {
                continue;
            };
            if !entry.contains_key(KEY) {
                continue;
            }
            let error = |error| {
                let mut path = keys.clone();
                path.push(name.clone());
                (error, path)
            };
            let place = format!("`{name}` under [{table}]");
            switch(entry, &place, "dependencies", top).map_err(error)?;
            let extra = entry
                .iter()
                .map(|(key, _)| key)
                .find(|key| *key != KEY && !DEPENDENCY_ADDITIONS.contains(key));
            if let Some(key) = extra {
                let (name, key, top) = (name.clone(), key.to_owned(), top.to_owned());
                let table = table.clone();
                return Err(error(InheritError::DependencyWithKey { name, table, key, top }));
            }
            let given =
                name.parse::<PackageName>().ok().and_then(|name| workspace.dependencies.get(&name));
            let Some(given) = given else {
                let (name, top) = (name.clone(), top.to_owned());
                let table = table.clone();
                return Err(error(InheritError::UndefinedDependency { name, table, top }));
            };
            let merged = merged_dependency(given, entry, to_top);
            dependencies.insert(&name, Item::Value(Value::InlineTable(merged)));
        }
    }
    Ok(document.to_string())
}

/// Checks that `workspace` is `true` in an entry.
fn switch(
    entry: &dyn TableLike,
    place: &str,
    section: &'static str,
    top: &str,
) -> Result<(), InheritError> {
    let value = entry.get(KEY).and_then(Item::as_value);
    match value.and_then(Value::as_bool) {
        Some(true) => Ok(()),
        Some(false) => {
            Err(InheritError::False { place: place.to_owned(), section, top: top.to_owned() })
        }
        None => {
            let found = value.map_or_else(|| "a table".to_owned(), |value| value.to_string());
            Err(InheritError::NotTrue { place: place.to_owned(), found: found.trim().to_owned() })
        }
    }
}

/// The workspace's dependency with the member's additions, and its `path`
/// relative to the member.
fn merged_dependency(given: &Value, member: &dyn TableLike, to_top: &str) -> InlineTable {
    let mut table = match given {
        Value::InlineTable(table) => table.clone(),
        requirement => {
            let mut table = InlineTable::new();
            let mut requirement = requirement.clone();
            requirement.decor_mut().clear();
            table.insert("version", requirement);
            table
        }
    };
    if let Some(path) = table.get("path").and_then(Value::as_str)
        && to_top != "."
        && !path.starts_with('/')
    {
        let rebased = format!("{to_top}/{path}");
        table.insert("path", Value::from(rebased));
    }
    let added = member.get("features").and_then(Item::as_array);
    if let Some(added) = added {
        let mut features =
            table.get("features").and_then(Value::as_array).cloned().unwrap_or_default();
        let known: Vec<String> =
            features.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        for feature in added.iter().filter_map(Value::as_str) {
            if !known.iter().any(|known| known == feature) {
                features.push(feature);
            }
        }
        table.insert("features", Value::Array(features));
    }
    if member.get("optional").and_then(Item::as_bool) == Some(true) {
        table.insert("optional", Value::from(true));
    }
    for (_, value) in table.iter_mut() {
        value.decor_mut().clear();
    }
    table.fmt();
    table
}

/// Which members a command acts on, by their names in the workspace's order.
/// `-p` names them, `--workspace` takes all; without either, the member a
/// command was started in, or all of them at the top, even where the top is
/// a package itself.
pub fn select<'a>(
    members: &'a [PackageName],
    started_in: Option<&PackageName>,
    named: &[PackageName],
    all: bool,
) -> Result<Vec<&'a PackageName>, SelectError> {
    if let Some(unknown) = named.iter().find(|name| !members.contains(name)) {
        let listed = crate::feature::listed(members.iter().map(PackageName::as_str));
        return Err(SelectError::NotAMember { name: unknown.clone(), members: listed });
    }
    let chosen = |member: &&PackageName| {
        all || named.contains(member)
            || (named.is_empty() && started_in.is_none_or(|started| started == *member))
    };
    Ok(members.iter().filter(chosen).collect())
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum SelectError {
    #[error("package `{name}` is not a member of the workspace\n  its members are {members}")]
    NotAMember { name: PackageName, members: String },
}

/// The tables that only the root manifest has a say in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RootTables {
    pub conan: Option<ConanTable>,
    pub libraries: Option<LibrariesTable>,
    pub profile: Profiles,
    /// `[patch]` and `[override]`, which a member may not have.
    pub replacements: Replacements,
    /// `[target.'cfg(…)'.conan]` of the root manifest, in file order.
    pub conan_targets: Vec<(Cfg, TargetConan)>,
}

impl RootTables {
    /// `[conan]` as it reads where `facts` hold: the profiles of the
    /// conditional tables that apply replace those of `[conan]`, the later table winning.
    pub fn conan_on(&self, facts: &CfgFacts<'_>) -> Option<ConanTable> {
        let table = self.conan.as_ref()?;
        let mut profiles = TargetConan::default();
        for (cfg, conan) in &self.conan_targets {
            if cfg.matches(facts) {
                profiles.extend(conan);
            }
        }
        Some(table.with(&profiles))
    }

    /// Whether the profiles of `[conan]` depend on the target, so that a
    /// build has to know it before Conan installs.
    pub fn conan_depends_on_target(&self) -> bool {
        !self.conan_targets.is_empty()
    }
}

impl From<&Manifest> for RootTables {
    fn from(manifest: &Manifest) -> Self {
        let conan_targets = manifest
            .target
            .iter()
            .filter(|table| !table.conan.is_empty())
            .map(|table| (table.cfg.clone(), table.conan.clone()))
            .collect();
        Self {
            conan: manifest.conan.clone(),
            libraries: manifest.libraries.clone(),
            profile: manifest.profile.clone(),
            replacements: Replacements::of(manifest),
            conan_targets,
        }
    }
}

/// The tables of [`ROOT_ONLY_TABLES`] that a manifest sets.
pub fn root_only_tables_in(manifest: &Manifest) -> Vec<&'static str> {
    let set = [
        manifest.conan.is_some(),
        manifest.libraries.is_some(),
        manifest.profile != Profiles::default(),
    ];
    ROOT_ONLY_TABLES.into_iter().zip(set).filter(|(_, set)| *set).map(|(table, _)| table).collect()
}

/// The top manifest of a workspace that is no package: `[workspace]` and
/// the tables that only the root manifest has a say in.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VirtualManifest {
    #[expect(dead_code, reason = "read by `WorkspaceTable::parse`")]
    workspace: IgnoredAny,
    conan: Option<ConanTable>,
    libraries: Option<LibrariesTable>,
    #[serde(default)]
    profile: Profiles,
    #[serde(default)]
    patch: BTreeMap<PackageName, Patch>,
    #[serde(default, rename = "override")]
    overrides: BTreeMap<PackageName, Override>,
    #[serde(default)]
    target: Targets,
}

/// Reads the tables a top manifest without `[package]` may have.
pub fn virtual_root_tables(text: &str) -> Result<RootTables, toml::de::Error> {
    use serde::de::Error;
    let VirtualManifest { conan, libraries, profile, patch, overrides, target, .. } =
        toml::from_str(text)?;
    let replacements = Replacements::new(&patch, &overrides);
    let mut conan_targets = Vec::new();
    for table in target.iter() {
        if !table.only_conan() {
            return Err(Error::custom(format!(
                "[target.'{}'] in a manifest without [package] may hold only `conan`\n  \
                 the other tables describe a package; put them in the manifest of a member",
                table.cfg
            )));
        }
        if !table.cfg.features().is_empty() {
            return Err(Error::custom(format!(
                "`{}` names a feature, but a manifest without [package] has none\n  \
                 use a condition on the system, such as cfg(os = \"linux\")",
                table.cfg
            )));
        }
        if conan.is_none() && !table.conan.is_empty() {
            return Err(Error::custom(format!(
                "[target.'{}'.conan] has no [conan] to change\n  \
                 `conanfile` cannot be conditional: write [conan] with it, and put only \
                 `profile` and `build-profile` under the condition",
                table.cfg
            )));
        }
        if !table.conan.is_empty() {
            conan_targets.push((table.cfg.clone(), table.conan.clone()));
        }
    }
    Ok(RootTables { conan, libraries, profile, replacements, conan_targets })
}

/// The manifest without its `[workspace]` table, if it has one.
pub fn without_workspace(text: &str) -> String {
    let Ok(mut document) = text.parse::<DocumentMut>() else { return text.to_owned() };
    if document.remove(KEY).is_none() {
        return text.to_owned();
    }
    document.to_string()
}

/// The manifest of a new member, which takes `keys` from the workspace: each
/// of them that `[package]` has becomes `{ workspace = true }`.
pub fn take_from_workspace(text: &str, keys: &[&str]) -> String {
    let Ok(mut document) = text.parse::<DocumentMut>() else { return text.to_owned() };
    let Some(package) = document.get_mut("package").and_then(Item::as_table_like_mut) else {
        return text.to_owned();
    };
    for key in keys {
        if let Some(item) = package.get_mut(key) {
            let mut taken = InlineTable::new();
            taken.insert(KEY, Value::from(true));
            let decor = item.as_value().map(|value| value.decor().clone());
            let mut value = Value::InlineTable(taken);
            if let Some(decor) = decor {
                *value.decor_mut() = decor;
            }
            *item = Item::Value(value);
        }
    }
    document.to_string()
}

/// Whether a manifest's text has a `[package]` table.
pub fn has_package(text: &str) -> bool {
    text.parse::<DocumentMut>().is_ok_and(|document| document.contains_key("package"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOP: &str = "[workspace]\nmembers = [\"app\", \"libs/*\"]\nexclude = [\"libs/experimental\"]\n\n\
        [workspace.package]\nversion = \"1.4.0\"\nlicense = \"MIT\"\ncxx-std = \"17\"\n\n\
        [workspace.dependencies]\nfmt = \"10.2\"\n\
        spdlog = { version = \">=1.12, <2\", registry = \"company\" }\n\
        core = { path = \"libs/core\", features = [\"fast\"] }\n";

    fn table() -> WorkspaceTable {
        WorkspaceTable::parse(TOP).unwrap().unwrap()
    }

    #[test]
    fn members_are_matched_by_pattern_and_exclude_takes_away() {
        let table = table();
        assert_eq!(table.membership("."), Membership::Top);
        assert_eq!(table.membership("app"), Membership::Member);
        assert_eq!(table.membership("./app"), Membership::Member);
        assert_eq!(table.membership("libs/core"), Membership::Member);
        assert_eq!(table.membership("libs/experimental"), Membership::Excluded);
        assert_eq!(table.membership("libs/experimental/inner"), Membership::Excluded);
        assert_eq!(table.membership("libs/core/inner"), Membership::Outside);
        assert_eq!(table.membership("tools"), Membership::Outside);
        let named =
            WorkspaceTable::parse("[workspace]\nmembers = [\"libs/old\"]\nexclude = [\"libs\"]\n")
                .unwrap()
                .unwrap();
        assert_eq!(named.membership("libs/old"), Membership::Member, "named outright, it stays");
        assert_eq!(named.membership("libs/new"), Membership::Excluded);
    }

    #[test]
    fn a_manifest_without_workspace_has_no_table() {
        assert!(WorkspaceTable::parse("[package]\nname = \"a\"\n").unwrap().is_none());
    }

    #[test]
    fn mistakes_in_the_table_are_found_at_their_place() {
        for (text, expected) in [
            ("[workspace]\nmembers = [\"../x\"]\n", "leaves the package through `..`"),
            ("[workspace]\nmembrs = []\n", "unknown field `membrs`"),
            ("[workspace.package]\nname = \"x\"\n", "unknown field `name`"),
            ("[workspace.package]\nversion = \"one\"\n", "line 2"),
            (
                "[workspace.dependencies]\nfmt = { version = \"1\", optional = true }\n",
                "is each member's choice",
            ),
        ] {
            let error = WorkspaceTable::parse(text).unwrap_err().to_string();
            assert!(error.contains(expected), "{text}: {error}");
        }
    }

    fn inherit_into(member: &str, to_top: &str) -> Result<String, InheritError> {
        inherit(member, &table(), to_top, "/w/Fracht.toml").map_err(|(error, _)| error)
    }

    #[test]
    fn fields_and_dependencies_are_written_out() {
        let member = "[package]\nname = \"core\"\nversion = { workspace = true }\n\
            license.workspace = true\ncxx-std = { workspace = true }\n\n\
            [dependencies]\nfmt = { workspace = true }\n\
            spdlog = { workspace = true, features = [\"async\"], optional = true }\n\
            [dev-dependencies]\ncore = { workspace = true, features = [\"slow\", \"fast\"] }\n";
        let text = inherit_into(member, "../..").unwrap();
        let manifest =
            Manifest::parse(&format!("{text}[features]\nlog = [\"dep:spdlog\"]\n")).unwrap();
        assert_eq!(manifest.package.version.to_string(), "1.4.0");
        assert_eq!(manifest.package.license.as_deref(), Some("MIT"));
        assert_eq!(manifest.package.cxx_std.unwrap().to_string(), "C++17");
        assert!(text.contains("fmt = { version = \"10.2\" }"), "{text}");
        assert!(
            text.contains(
                "spdlog = { version = \">=1.12, <2\", registry = \"company\", features = [\"async\"], optional = true }"
            ),
            "{text}"
        );
        assert!(
            text.contains("core = { path = \"../../libs/core\", features = [\"fast\", \"slow\"] }"),
            "{text}"
        );
        assert_eq!(text.lines().count(), member.lines().count(), "lines stay where they were");
        let at_top = inherit_into(
            "[package]\nname = \"w\"\nversion = \"1.0.0\"\n[dependencies]\ncore.workspace = true\n",
            ".",
        )
        .unwrap();
        assert!(at_top.contains("core = { path = \"libs/core\""), "{at_top}");
    }

    #[test]
    fn a_target_table_takes_dependencies_from_the_workspace_too() {
        let member = "[package]\nname = \"core\"\nversion = \"1.0.0\"\n\
            [target.'cfg(unix)'.dependencies]\nfmt = { workspace = true, features = [\"posix\"] }\n\
            [target.'cfg(windows)'.build-dependencies]\nfmt.workspace = true\n";
        let text = inherit_into(member, "..").unwrap();
        assert!(text.contains("fmt = { version = \"10.2\", features = [\"posix\"] }"), "{text}");
        assert!(
            text.contains(
                "[target.'cfg(windows)'.build-dependencies]\nfmt = { version = \"10.2\" }"
            ),
            "{text}"
        );
        Manifest::parse(&text).unwrap();
        let places: Vec<String> =
            inherited(member).into_iter().map(|inherited| inherited.place).collect();
        assert_eq!(
            places,
            [
                "`fmt` under [target.'cfg(unix)'.dependencies]",
                "`fmt` under [target.'cfg(windows)'.build-dependencies]"
            ]
        );
        let missing = "[target.'cfg(unix)'.dependencies]\nzlib = { workspace = true }\n";
        let (error, at) = inherit(missing, &table(), "..", "/w/Fracht.toml").unwrap_err();
        assert!(
            error.to_string().contains("`zlib` under [target.'cfg(unix)'.dependencies]"),
            "{error}"
        );
        assert_eq!(at, ["target", "cfg(unix)", "dependencies", "zlib"]);
        let at = offset_of(missing, &at).unwrap();
        assert_eq!(&missing[at..at + 4], "zlib");
    }

    #[test]
    fn what_cannot_be_inherited_is_named() {
        let package = |line: &str| format!("[package]\nname = \"core\"\n{line}\n");
        for (member, expected) in [
            (package("version = { workspace = false }"), "takes nothing from the workspace"),
            (package("version = { workspace = 1 }"), "has `workspace = 1`"),
            (package("c-std = { workspace = true }"), "has no `c-std`"),
            (
                package("description = { workspace = true }"),
                "`description` under [package] cannot be taken",
            ),
            (package("version = { workspace = true, x = 1 }"), "stands alone"),
            ("[dependencies]\nzlib = { workspace = true }\n".to_owned(), "has no `zlib`"),
            (
                "[dependencies]\nfmt = { workspace = true, version = \"9\" }\n".to_owned(),
                "also sets `version`",
            ),
        ] {
            let error = inherit_into(&member, "..").unwrap_err().to_string();
            assert!(error.contains(expected), "{member}: {error}");
        }
    }

    #[test]
    fn inherited_places_are_listed() {
        let places: Vec<String> = inherited(
            "[package]\nname = \"a\"\nversion.workspace = true\n[dependencies]\nfmt = \"1\"\nzlib = { workspace = true }\n",
        )
        .into_iter()
        .map(|inherited| inherited.place)
        .collect();
        assert_eq!(places, ["`version` under [package]", "`zlib` under [dependencies]"]);
        assert!(inherited("[package\n").is_empty());
        let text = "[package]\nname = \"a\"\n[dependencies]\nzlib = { workspace = true }\n";
        let at = offset_of(text, &["dependencies".to_owned(), "zlib".to_owned()]).unwrap();
        assert_eq!(&text[at..at + 4], "zlib");
    }

    #[test]
    fn a_command_acts_on_the_member_it_starts_in_or_on_all_at_the_top() {
        let names: Vec<PackageName> =
            ["app", "core", "util"].iter().map(|name| name.parse().unwrap()).collect();
        let chosen = |started: Option<&str>, named: &[&str], all: bool| -> Vec<String> {
            let started: Option<PackageName> = started.map(|name| name.parse().unwrap());
            let named: Vec<PackageName> = named.iter().map(|name| name.parse().unwrap()).collect();
            select(&names, started.as_ref(), &named, all)
                .unwrap()
                .into_iter()
                .map(ToString::to_string)
                .collect()
        };
        assert_eq!(chosen(None, &[], false), ["app", "core", "util"]);
        assert_eq!(chosen(Some("core"), &[], false), ["core"]);
        assert_eq!(chosen(Some("core"), &[], true), ["app", "core", "util"]);
        assert_eq!(chosen(Some("core"), &["util", "app"], false), ["app", "util"]);
        assert_eq!(chosen(None, &["util"], false), ["util"]);
        let error = select(&names, None, &["tool".parse().unwrap()], false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "package `tool` is not a member of the workspace\n  its members are `app`, `core` and `util`"
        );
    }

    #[test]
    fn root_only_tables_are_found() {
        let manifest = crate::manifest::testing::parse_with(
            "[profile.release]\nopt-level = \"s\"\n[conan]\nconanfile = \"conanfile.txt\"\n",
        )
        .unwrap();
        assert_eq!(root_only_tables_in(&manifest), ["conan", "profile"]);
        let plain = crate::manifest::testing::parse_with("").unwrap();
        assert!(root_only_tables_in(&plain).is_empty());
    }

    #[test]
    fn a_virtual_top_has_only_its_own_tables() {
        let tables = virtual_root_tables(
            "[workspace]\nmembers = []\n[profile.dev]\nopt-level = 1\n\
             [patch]\nfmt = { path = \"../fmt\" }\n[override]\nzlib = \"1.3\"\n",
        )
        .unwrap();
        assert_eq!(tables.replacements.tables(), ["patch", "override"]);
        assert_eq!(tables.conan, None);
        assert_ne!(tables.profile, Profiles::default());
        let error = virtual_root_tables("[workspace]\n[dependencies]\nfmt = \"1\"\n").unwrap_err();
        assert!(error.to_string().contains("unknown field `dependencies`"), "{error}");
        let error =
            virtual_root_tables("[workspace]\n[target.'cfg(unix)'.dependencies]\nfmt = \"1\"\n")
                .unwrap_err();
        assert!(error.to_string().contains("may hold only `conan`"), "{error}");
        assert!(!has_package("[workspace]\n"));
        let new = "[package]\nname = \"a\"\nversion = \"0.1.0\"\ncxx-std = \"17\" # oldest\nlicense = \"MIT\"\n";
        assert_eq!(
            take_from_workspace(new, &["version", "cxx-std", "c-std"]),
            "[package]\nname = \"a\"\nversion = { workspace = true }\ncxx-std = { workspace = true } # oldest\nlicense = \"MIT\"\n"
        );
        let top = "[package]\nname = \"a\"\n\n[workspace]\nmembers = [\"b\"]\n\n[dependencies]\nb = \"1\"\n";
        assert_eq!(
            without_workspace(top),
            "[package]\nname = \"a\"\n\n[dependencies]\nb = \"1\"\n"
        );
        assert_eq!(without_workspace("[package]\n"), "[package]\n");
        assert!(has_package("[package]\nname = \"a\"\n[workspace]\n"));
    }

    #[test]
    fn the_conan_of_the_root_reads_per_target_also_without_a_package() {
        use crate::feature::FeatureSet;
        use crate::target::{CompilerKind, Target};

        let top = "[workspace]\nmembers = []\n[conan]\nconanfile = \"conanfile.txt\"\nprofile = \"base\"\n\
                   [target.'cfg(arch = \"aarch64\")'.conan]\nprofile = \"profiles/aarch64\"\n\
                   build-profile = \"profiles/x86_64\"\n";
        let tables = virtual_root_tables(top).unwrap();
        assert!(tables.conan_depends_on_target());
        let features = FeatureSet::default();
        let shown = |triple: &str| {
            let target = Target::from_triple(triple);
            let facts =
                CfgFacts { target: &target, compiler: CompilerKind::Gcc, features: &features };
            tables.conan_on(&facts).unwrap().to_string()
        };
        assert_eq!(shown("x86_64-linux-gnu"), "conanfile.txt with profile base");
        assert_eq!(
            shown("aarch64-linux-gnu"),
            "conanfile.txt with profile profiles/aarch64 and build profile profiles/x86_64"
        );

        for (text, message) in [
            (
                "[workspace]\n[target.'cfg(unix)'.build]\ndefines = [\"X\"]\n",
                "may hold only `conan`",
            ),
            (
                "[workspace]\n[conan]\nconanfile = \"c\"\n[features]\nx = []\n",
                "unknown field `features`",
            ),
            (
                "[workspace]\n[conan]\nconanfile = \"c\"\n[target.'cfg(feature = \"x\")'.conan]\nprofile = \"p\"\n",
                "names a feature, but a manifest without [package] has none",
            ),
            (
                "[workspace]\n[target.'cfg(unix)'.conan]\nprofile = \"p\"\n",
                "has no [conan] to change",
            ),
        ] {
            let error = virtual_root_tables(text).unwrap_err();
            assert!(error.to_string().contains(message), "{text}: {error}");
        }

        let package = Manifest::parse(
            "[package]\nname = \"a\"\nversion = \"1.0.0\"\ncxx-std = \"17\"\n[conan]\nconanfile = \"c\"\n\
             [target.'cfg(unix)'.conan]\nprofile = \"p\"\n[target.'cfg(windows)'.build]\ndefines = [\"X\"]\n",
        )
        .unwrap();
        assert_eq!(RootTables::from(&package).conan_targets.len(), 1);
    }
}
