//! Builds a registry in a directory, for tests that need packages to depend on.

use std::fs;
use std::path::{Path, PathBuf};

use fracht_core::archive::{self, Entry};
use fracht_core::brand;
use fracht_core::checksum::Sha256;
use fracht_core::index::{self, IndexEntry};
use fracht_core::manifest::Manifest;

use crate::project::Project;

pub fn registry() -> RegistryBuilder {
    RegistryBuilder { packages: Vec::new() }
}

pub struct RegistryBuilder {
    packages: Vec<Published>,
}

struct Published {
    name: String,
    version: String,
    /// Empty for none.
    cxx_std: String,
    /// Empty for none.
    c_std: String,
    /// Name, requirement and, if named, registry.
    dependencies: Vec<(String, String, Option<String>)>,
    files: Vec<(String, String)>,
    manifest_tables: String,
    yanked: bool,
}

impl RegistryBuilder {
    /// Starts a package; the calls that follow describe it until the next `package`.
    /// It has one header and one source file and needs C++11.
    pub fn package(mut self, name: &str, version: &str) -> Self {
        let files = vec![
            (
                format!("include/{name}/{name}.hpp"),
                format!("#pragma once\nint {name}_version();\n"),
            ),
            (
                format!("src/{name}.cpp"),
                format!("#include \"{name}/{name}.hpp\"\nint {name}_version() {{ return 1; }}\n"),
            ),
        ];
        self.packages.push(Published {
            name: name.to_owned(),
            version: version.to_owned(),
            cxx_std: "11".to_owned(),
            c_std: String::new(),
            dependencies: Vec::new(),
            files,
            manifest_tables: String::new(),
            yanked: false,
        });
        self
    }

    fn last(&mut self) -> &mut Published {
        self.packages.last_mut().expect("call `package` first")
    }

    pub fn cxx_std(mut self, cxx_std: &str) -> Self {
        self.last().cxx_std = cxx_std.to_owned();
        self
    }

    pub fn c_std(mut self, c_std: &str) -> Self {
        self.last().c_std = c_std.to_owned();
        self
    }

    /// Makes the package a library of C with the standard `c_std`, its
    /// source `src/<name>.c`, which names no C++ standard.
    pub fn written_in_c(mut self, c_std: &str) -> Self {
        let package = self.last();
        let name = package.name.clone();
        package.cxx_std = String::new();
        package.c_std = c_std.to_owned();
        package.files = vec![
            (format!("include/{name}/{name}.h"), format!("int {name}_version(void);\n")),
            (
                format!("src/{name}.c"),
                format!("#include \"{name}/{name}.h\"\nint {name}_version(void) {{ return 1; }}\n"),
            ),
        ];
        self
    }

    pub fn dep(mut self, name: &str, requirement: &str) -> Self {
        self.last().dependencies.push((name.to_owned(), requirement.to_owned(), None));
        self
    }

    /// A dependency that names its registry, so its index line does too.
    pub fn dep_from(mut self, name: &str, requirement: &str, registry: &str) -> Self {
        let dependency = (name.to_owned(), requirement.to_owned(), Some(registry.to_owned()));
        self.last().dependencies.push(dependency);
        self
    }

    pub fn file(mut self, path: &str, contents: &str) -> Self {
        self.last().files.push((path.to_owned(), contents.to_owned()));
        self
    }

    /// Appends tables such as `[build]` to the package's manifest.
    pub fn manifest_tables(mut self, toml: &str) -> Self {
        self.last().manifest_tables.push_str(toml);
        self
    }

    pub fn yanked(mut self) -> Self {
        self.last().yanked = true;
        self
    }

    /// Writes the registry into the project's sandbox and makes it the
    /// project's default registry.
    pub fn publish(self, project: &Project) -> Registry {
        let registry = self.write_to(project.root().with_file_name("registry"));
        let settings = format!("[registries.default]\nindex = \"{}\"\n", registry.dir.display());
        project.write_home("config.toml", &settings);
        registry
    }

    /// Writes the registry next to the one of [`RegistryBuilder::publish`]
    /// and adds it to the project's home configuration under `name`.
    pub fn publish_as(self, project: &Project, name: &str) -> Registry {
        let registry = self.write_to(project.root().with_file_name(format!("registry-{name}")));
        let config = project.home().join(brand::HOME_DIR_NAME).join("config.toml");
        let mut settings = fs::read_to_string(&config).unwrap_or_default();
        settings
            .push_str(&format!("\n[registries.{name}]\nindex = \"{}\"\n", registry.dir.display()));
        project.write_home("config.toml", &settings);
        registry
    }

    fn write_to(self, dir: PathBuf) -> Registry {
        let registry = Registry { dir };
        registry.write("config.json", br#"{"dl": "archives/{name}-{version}.fracht"}"#);
        for package in &self.packages {
            registry.add(package);
        }
        registry
    }
}

pub struct Registry {
    dir: PathBuf,
}

impl Registry {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn archive_path(&self, name: &str, version: &str) -> PathBuf {
        self.dir.join(format!("archives/{name}-{version}.fracht"))
    }

    fn write(&self, relative: &str, contents: &[u8]) {
        let path = self.dir.join(relative);
        fs::create_dir_all(path.parent().expect("registry file has a parent"))
            .expect("create registry directory");
        fs::write(path, contents).expect("write registry file");
    }

    fn add(&self, package: &Published) {
        let Published { name, version, cxx_std, c_std, .. } = package;
        let line = |key: &str, value: &String| {
            if value.is_empty() { String::new() } else { format!("{key} = \"{value}\"\n") }
        };
        let standard = format!("{}{}", line("cxx-std", cxx_std), line("c-std", c_std));
        let mut manifest = format!(
            "[package]\nname = \"{name}\"\nversion = \"{version}\"\n{standard}\n[dependencies]\n"
        );
        for (dependency, requirement, registry) in &package.dependencies {
            match registry {
                Some(registry) => manifest.push_str(&format!(
                    "{dependency} = {{ version = \"{requirement}\", registry = \"{registry}\" }}\n"
                )),
                None => manifest.push_str(&format!("{dependency} = \"{requirement}\"\n")),
            }
        }
        manifest.push_str(&package.manifest_tables);
        let mut entries: Vec<Entry> = package
            .files
            .iter()
            .map(|(path, contents)| Entry {
                path: path.clone(),
                contents: contents.clone().into_bytes(),
                executable: false,
            })
            .collect();
        entries.push(Entry {
            path: "Fracht.toml".to_owned(),
            contents: manifest.clone().into_bytes(),
            executable: false,
        });
        let archive = archive::pack(&entries).expect("pack test package");
        self.write(&format!("archives/{name}-{version}.fracht"), &archive);

        let manifest = Manifest::parse(&manifest).expect("test package manifest");
        let files: Vec<String> = entries.iter().map(|entry| entry.path.clone()).collect();
        let mut entry = IndexEntry::from_manifest(&manifest, &files, Sha256::of(&archive))
            .expect("index entry");
        entry.yanked = package.yanked;
        let index_file = self.dir.join(index::index_path(&manifest.package.name));
        let mut lines = fs::read_to_string(&index_file).unwrap_or_default();
        lines.push_str(&entry.to_line());
        lines.push('\n');
        self.write(&index::index_path(&manifest.package.name), lines.as_bytes());
    }
}

/// A package archive as another tool could write it, without the checks
/// that [`archive::pack`] makes: for archives that fracht has to refuse.
pub fn unchecked_archive(files: &[(&str, &str)]) -> Vec<u8> {
    use flate2::Compression;
    use flate2::write::GzEncoder;

    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (path, contents) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        tar.append_data(&mut header, path, contents.as_bytes()).expect("add file to archive");
    }
    let gzip = tar.into_inner().expect("finish tar");
    gzip.finish().expect("finish gzip")
}
