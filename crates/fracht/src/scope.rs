//! The packages a command acts on: the package it was started in, or the
//! selected members of the workspace.

use std::path::PathBuf;

use fracht_core::manifest::ProfileKind;
use fracht_core::name::PackageName;
use fracht_core::target::TargetName;
use fracht_core::workspace::RootTables;
use fracht_core::{brand, layout};
use fracht_ops::package::Package;
use fracht_ops::workspace::{self as workspaces, Found, Workspace, WorkspaceError};

use crate::Context;
use crate::error::CliError;

/// Which members of a workspace a command acts on.
#[derive(clap::Args, Default)]
pub struct PackageSelection {
    /// Act on this member of the workspace; may be given more than once
    #[arg(short = 'p', long = "package", value_name = "NAME")]
    pub packages: Vec<PackageName>,
    /// Act on every member of the workspace
    #[arg(long)]
    pub workspace: bool,
}

/// The packages a command acts on, and where what they share is.
pub struct Scope {
    /// Where `Fracht.lock`, `build/`, `vendor/` and `.fracht/` are: the
    /// workspace's top, or the package's own directory.
    pub dir: PathBuf,
    pub workspace: Option<Workspace>,
    /// The package, or every member of the workspace.
    pub members: Vec<Package>,
    /// The members the command acts on, by their place in `members`.
    pub selected: Vec<usize>,
    /// The tables only the root manifest has a say in: the top's in a
    /// workspace, else the package's own.
    pub root_tables: RootTables,
}

impl Scope {
    /// The package or workspace the command was started in, and the
    /// members `selection` chooses. Warns about tables of members that only
    /// the top manifest has a say in.
    pub fn find(context: &Context, selection: &PackageSelection) -> crate::Result<Self> {
        let scope = Self::load(context, selection)?;
        let _ = context.top.set(scope.dir.clone());
        Ok(scope)
    }

    fn load(context: &Context, selection: &PackageSelection) -> crate::Result<Self> {
        match workspaces::find(&context.cwd)? {
            Found::Package(dir) => {
                let package = Package::load(&dir)?;
                package.check_layout()?;
                let own = &package.manifest.package.name;
                if let Some(name) = selection.packages.iter().find(|name| *name != own) {
                    return Err(Box::new(CliError::NotHere {
                        name: name.clone(),
                        dir,
                        own: own.clone(),
                    }));
                }
                let root_tables = RootTables::from(&package.manifest);
                Ok(Self {
                    dir,
                    workspace: None,
                    members: vec![package],
                    selected: vec![0],
                    root_tables,
                })
            }
            Found::Workspace { workspace, started_in } => {
                let members: Vec<Package> = workspace
                    .members
                    .iter()
                    .map(|dir| Package::load(dir))
                    .collect::<Result<_, _>>()?;
                for (at, member) in members.iter().enumerate() {
                    let name = &member.manifest.package.name;
                    if let Some(first) =
                        members[..at].iter().find(|other| other.manifest.package.name == *name)
                    {
                        return Err(Box::new(WorkspaceError::SameName {
                            name: name.to_string(),
                            first: first.root.clone(),
                            second: member.root.clone(),
                        }));
                    }
                }
                let names: Vec<PackageName> =
                    members.iter().map(|member| member.manifest.package.name.clone()).collect();
                let started = started_in
                    .and_then(|dir| members.iter().position(|member| member.root == dir))
                    .map(|at| &names[at]);
                let chosen = fracht_core::workspace::select(
                    &names,
                    started,
                    &selection.packages,
                    selection.workspace,
                )?;
                let selected: Vec<usize> = chosen
                    .iter()
                    .filter_map(|name| names.iter().position(|known| known == *name))
                    .collect();
                for &at in &selected {
                    members[at].check_layout()?;
                }
                warn_about_root_only_tables(context, &workspace, &members);
                refuse_member_replacements(&workspace, &members)?;
                Ok(Self {
                    dir: workspace.root.clone(),
                    root_tables: workspace.root_tables.clone(),
                    workspace: Some(*workspace),
                    members,
                    selected,
                })
            }
        }
    }

    pub fn selected(&self) -> impl Iterator<Item = &Package> {
        self.selected.iter().filter_map(|&at| self.members.get(at))
    }

    /// The one package a command that acts on one acts on.
    pub fn one(&self, command: &str) -> crate::Result<&Package> {
        match (self.selected().collect::<Vec<_>>().as_slice(), &self.workspace) {
            ([one], _) => Ok(one),
            (several, Some(workspace)) => Err(Box::new(CliError::SeveralSelected {
                command: command.to_owned(),
                count: several.len(),
                top: workspace.root.clone(),
                members: fracht_core::feature::listed(
                    self.members.iter().map(|member| member.manifest.package.name.as_str()),
                ),
            })),
            _ => Err(Box::new(CliError::NoneSelected { command: command.to_owned() })),
        }
    }

    /// The output directory of a build of `package`: in a workspace, one per
    /// member below the profile's directory, which the members share for
    /// their dependencies.
    pub fn out_dirs(
        &self,
        package: &Package,
        target: Option<&TargetName>,
        profile: ProfileKind,
    ) -> (PathBuf, PathBuf) {
        let shared = layout::out_dir(&self.dir, target, profile);
        match &self.workspace {
            None => (shared.clone(), shared),
            Some(_) => {
                let name = &package.manifest.package.name;
                (layout::member_out_dir(&self.dir, target, profile, name), shared)
            }
        }
    }
}

/// `[profile]` and `[conan]` of a member are ignored: the top's apply.
fn warn_about_root_only_tables(context: &Context, workspace: &Workspace, members: &[Package]) {
    for member in members.iter().filter(|member| member.root != workspace.root) {
        for table in fracht_core::workspace::root_only_tables_in(&member.manifest) {
            context.shell.warn(format!(
                "[{table}] of member `{}` is ignored: in a workspace only the {} at its top sets [{table}]\n  \
                 move it to {}, where it applies to every member",
                member.manifest.package.name,
                brand::MANIFEST_FILE,
                workspace.manifest_path().display()
            ));
        }
    }
}

/// `[patch]` and `[override]` of a member would change what the whole
/// workspace resolves to, so they are refused rather than ignored.
fn refuse_member_replacements(workspace: &Workspace, members: &[Package]) -> crate::Result<()> {
    for member in members.iter().filter(|member| member.root != workspace.root) {
        let replacements = fracht_core::manifest::Replacements::of(&member.manifest);
        if let Some(table) = replacements.tables().into_iter().next() {
            return Err(Box::new(WorkspaceError::MemberReplacement {
                table,
                member: member.manifest.package.name.to_string(),
                top: workspace.manifest_path(),
            }));
        }
    }
    Ok(())
}

/// Loads the package the command was started in, or the one member of a
/// workspace that `member` or the directory names, without its
/// dependencies, together with the directory of the shared settings.
pub fn root_package(
    context: &Context,
    member: Option<&PackageName>,
    command: &str,
) -> crate::Result<(PathBuf, Package)> {
    let packages = member.into_iter().cloned().collect();
    let scope = Scope::find(context, &PackageSelection { packages, workspace: false })?;
    let package = scope.one(command)?.clone();
    Ok((scope.dir, package))
}
