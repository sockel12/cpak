//! Writes the file that names the software inside the shipped programs and
//! reproduces its licenses, as those licenses ask of whoever passes on a binary.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use fracht_core::archive;
use serde_json::Value;

use crate::dist;
use crate::shell::{Result, cargo, root};

const FILE: &str = "LICENSE_THIRD_PARTY.txt";
const PROGRAMS: [&str; 2] = ["fracht", "fracht-registry"];
/// Built on a Mac by hand, not by `dist`, but passed on all the same.
const MACOS_TARGETS: [&str; 2] = ["aarch64-apple-darwin", "x86_64-apple-darwin"];
/// License texts that no package on this machine holds.
const SUPPLIED_DIR: &str = "xtask/third-party";
const BUILTIN_DIR: &str = "crates/fracht-ops/builtin";

/// Crates whose package has no license file, and the file in [`SUPPLIED_DIR`] that makes up for it.
const WITHOUT_LICENSE_FILE: [(&str, &str); 2] =
    [("include_dir", "include_dir-LICENSE.txt"), ("include_dir_macros", "include_dir-LICENSE.txt")];

/// Texts of licenses that a crate offers and fracht does not take.
const NOT_TAKEN: [(&str, &str); 1] = [("priority-queue", "LGPL-3.0-or-later.txt")];

const INTRODUCTION: &str = "\
Third-party software in fracht
==============================

The programs fracht and fracht-registry contain the software listed below.
Each entry names its license and where its source code is. The texts of the
licenses follow the list.

Where an entry offers several licenses (\"OR\"), any of them may be taken.
priority-queue is used under the Mozilla Public License 2.0. The software
under that license (pubgrub, version-ranges, priority-queue) is used
unchanged; its source code is at the address of its entry.

This file is written by `cargo xtask third-party`. Do not edit it.
";

struct Component {
    name: String,
    version: Option<String>,
    license: String,
    origin: String,
    note: Option<&'static str>,
    texts: Vec<Text>,
}

struct Text {
    file: String,
    body: String,
}

pub fn run(args: &[String]) -> Result<()> {
    let check = match args {
        [] => false,
        [flag] if flag == "--check" => true,
        _ => return Err("expected no argument or `--check`".into()),
    };
    let mut components = vec![musl()?, rust_std()];
    components.extend(googletest()?);
    components.extend(crates()?);
    let contents = render(&components);

    let path = root().join(FILE);
    if !check {
        fs::write(&path, &contents)?;
        println!("{FILE}: {} components, {} bytes", components.len(), contents.len());
        return Ok(());
    }
    if fs::read_to_string(&path).ok().as_ref() == Some(&contents) {
        Ok(())
    } else {
        Err(format!("{FILE} is out of date; run `cargo xtask third-party`").into())
    }
}

fn supplied(file: &str) -> Result<Text> {
    let path = root().join(SUPPLIED_DIR).join(file);
    let body = fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(Text { file: file.to_owned(), body })
}

fn musl() -> Result<Component> {
    Ok(Component {
        name: "musl libc".to_owned(),
        version: None,
        license: "MIT".to_owned(),
        origin: "https://musl.libc.org".to_owned(),
        note: Some("The C library inside the programs for Linux."),
        texts: vec![supplied("musl-COPYRIGHT.txt")?],
    })
}

fn rust_std() -> Component {
    Component {
        name: "Rust standard library".to_owned(),
        version: None,
        license: "MIT OR Apache-2.0".to_owned(),
        origin: "https://github.com/rust-lang/rust".to_owned(),
        note: Some(
            "Copyright (c) The Rust Project Contributors. The texts of both licenses are\n    \
             below, as other entries use them too. The library contains further software,\n    \
             which the file COPYRIGHT at the address above lists.",
        ),
        texts: Vec::new(),
    }
}

/// The googletest releases that fracht carries as source archives.
fn googletest() -> Result<Vec<Component>> {
    let dir = root().join(BUILTIN_DIR);
    let mut files: Vec<_> = fs::read_dir(&dir)?
        .collect::<std::io::Result<Vec<_>>>()?
        .iter()
        .map(fs::DirEntry::path)
        .collect();
    files.sort();
    let mut releases = Vec::new();
    for file in files {
        let entries = archive::unpack(&fs::read(&file)?)?;
        let package = archive::manifest(&entries)?.package;
        let texts = entries
            .iter()
            .filter(|entry| is_license_file(&entry.path))
            .map(|entry| Text {
                file: entry.path.clone(),
                body: String::from_utf8_lossy(&entry.contents).into_owned(),
            })
            .collect::<Vec<_>>();
        if texts.is_empty() {
            return Err(format!("{} holds no license file", file.display()).into());
        }
        let component = Component {
            name: package.name.to_string(),
            version: Some(package.version.to_string()),
            license: package.license.unwrap_or_default(),
            origin: "https://github.com/google/googletest".to_owned(),
            note: Some("Carried as source code, for the tests of the projects fracht builds."),
            texts,
        };
        releases.push((package.version, component));
    }
    releases.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(releases.into_iter().map(|(_, component)| component).collect())
}

/// The crates from the registry that are linked into the programs, on any
/// platform they are built for: what is only needed to build or to test is not shipped.
fn crates() -> Result<Vec<Component>> {
    let metadata: Value =
        serde_json::from_str(&cargo_output(&["metadata", "--format-version", "1", "--locked"])?)?;
    let mut linked = BTreeSet::new();
    for target in dist::targets().chain(MACOS_TARGETS) {
        // `cargo metadata` would also name optional dependencies that are switched off.
        let mut tree = vec!["tree", "--locked", "--prefix", "none", "--format", "{p}"];
        tree.extend(["--edges", "normal", "--target", target]);
        tree.extend(PROGRAMS.iter().flat_map(|program| ["--package", program]));
        linked.extend(listed(&cargo_output(&tree)?));
    }
    let found: BTreeMap<(String, String), &Value> = list(&metadata["packages"])
        .iter()
        .filter(|package| !package["source"].is_null())
        .map(|package| ((text(package, "name"), text(package, "version")), package))
        .filter(|(key, _)| linked.contains(key))
        .collect();

    let mut components = Vec::new();
    for ((name, version), package) in &found {
        let dir = package_dir(package).ok_or_else(|| format!("crate `{name}` has no directory"))?;
        let mut texts = license_files(&dir, name)?;
        if texts.is_empty() {
            let known = WITHOUT_LICENSE_FILE.iter().find(|(known, _)| known == name);
            if let Some((_, file)) = known {
                texts.push(supplied(file)?);
            }
        }
        if texts.is_empty() {
            return Err(format!(
                "crate `{name}` ships no license file\n  \
                 put its license text into {SUPPLIED_DIR}/ and name it in third_party.rs"
            )
            .into());
        }
        let repository = text(package, "repository");
        components.push(Component {
            name: name.clone(),
            version: Some(version.clone()),
            license: text(package, "license"),
            origin: if repository.is_empty() {
                format!("https://crates.io/crates/{name}")
            } else {
                repository
            },
            note: None,
            texts,
        });
    }
    Ok(components)
}

fn text(package: &Value, key: &str) -> String {
    package[key].as_str().unwrap_or_default().to_owned()
}

fn package_dir(package: &Value) -> Option<std::path::PathBuf> {
    Path::new(package["manifest_path"].as_str()?).parent().map(Path::to_owned)
}

fn cargo_output(args: &[&str]) -> Result<String> {
    let output = cargo().args(args).current_dir(root()).output()?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let reason = String::from_utf8_lossy(&output.stderr);
        Err(format!("`cargo {}` failed: {}", args.join(" "), reason.trim()).into())
    }
}

/// Name and version from each line of `cargo tree --format {p}`, such as `clap v4.6.10 (*)`.
fn listed(tree: &str) -> impl Iterator<Item = (String, String)> {
    tree.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let (name, version) = (words.next()?, words.next()?.strip_prefix('v')?);
        Some((name.to_owned(), version.to_owned()))
    })
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn license_files(dir: &Path, name: &str) -> Result<Vec<Text>> {
    let mut texts = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file = entry.file_name().to_string_lossy().into_owned();
        let not_taken = NOT_TAKEN.contains(&(name, file.as_str()));
        if entry.file_type()?.is_file() && is_license_file(&file) && !not_taken {
            let body = String::from_utf8_lossy(&fs::read(entry.path())?).into_owned();
            texts.push(Text { file, body });
        }
    }
    texts.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(texts)
}

fn is_license_file(name: &str) -> bool {
    const BEGINNINGS: [&str; 9] = [
        "license",
        "licence",
        "copying",
        "copyright",
        "notice",
        "unlicense",
        "mpl-",
        "apache-",
        "mit-",
    ];
    let name = name.to_ascii_lowercase();
    BEGINNINGS.iter().any(|beginning| name.starts_with(beginning))
}

fn render(components: &[Component]) -> String {
    let title = |component: &Component| match &component.version {
        Some(version) => format!("{} {version}", component.name),
        None => component.name.clone(),
    };
    let mut out = format!("{INTRODUCTION}\n\nComponents\n----------\n");
    for component in components {
        out.push_str(&format!(
            "\n{}\n    {}\n    {}\n",
            title(component),
            component.license,
            component.origin
        ));
        if let Some(note) = component.note {
            out.push_str(&format!("    {note}\n"));
        }
    }

    // Most crates carry the same few texts: each is printed once, under all that use it.
    let mut order = Vec::new();
    let mut users: BTreeMap<String, (Vec<String>, &str)> = BTreeMap::new();
    for component in components {
        for Text { file, body } in &component.texts {
            let wording = body.split_whitespace().collect::<Vec<_>>().join(" ");
            let user = format!("{}: {file}", title(component));
            if !users.contains_key(&wording) {
                order.push(wording.clone());
            }
            users.entry(wording).or_insert_with(|| (Vec::new(), body)).0.push(user);
        }
    }
    out.push_str("\n\nLicense texts\n-------------\n");
    let rule = "=".repeat(78);
    for wording in &order {
        let Some((users, body)) = users.get(wording) else { continue };
        let body = body.replace("\r\n", "\n");
        out.push_str(&format!("\n{rule}\n{}\n{rule}\n\n{}\n", users.join("\n"), body.trim()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn component(name: &str, texts: &[(&str, &str)]) -> Component {
        Component {
            name: name.to_owned(),
            version: Some("1.0.0".to_owned()),
            license: "MIT".to_owned(),
            origin: format!("https://example.com/{name}"),
            note: None,
            texts: texts
                .iter()
                .map(|(file, body)| Text { file: (*file).to_owned(), body: (*body).to_owned() })
                .collect(),
        }
    }

    #[test]
    fn license_files_are_told_from_other_files() {
        for name in ["LICENSE", "LICENSE-MIT", "license.md", "COPYING", "UNLICENSE", "MPL-2.0.txt"]
        {
            assert!(is_license_file(name), "{name}");
        }
        for name in ["Cargo.toml", "README.md", "src", "build.rs"] {
            assert!(!is_license_file(name), "{name}");
        }
    }

    #[test]
    fn a_text_is_printed_once_under_everything_that_uses_it() {
        let shared = "Permission is hereby granted";
        let out = render(&[
            component("a", &[("LICENSE", shared)]),
            component(
                "b",
                &[("LICENSE-MIT", "Permission is\r\nhereby   granted\n"), ("NOTICE", "b's own")],
            ),
        ]);
        assert!(out.contains("\na 1.0.0\n    MIT\n    https://example.com/a\n"), "{out}");
        assert!(out.contains("a 1.0.0: LICENSE\nb 1.0.0: LICENSE-MIT\n"), "{out}");
        assert_eq!(out.matches("hereby").count(), 1, "{out}");
        assert!(out.contains("b 1.0.0: NOTICE\n"), "{out}");
    }

    #[test]
    fn packages_are_read_from_the_lines_of_cargo_tree() {
        let tree = "fracht v0.1.0 (/work/crates/fracht)\nclap v4.6.10\nclap v4.6.10 (*)\n\n\
                    serde_derive v1.0.230 (proc-macro)\n";
        let packages: Vec<_> = listed(tree).collect();
        let pair = |name: &str, version: &str| (name.to_owned(), version.to_owned());
        assert_eq!(
            packages,
            [
                pair("fracht", "0.1.0"),
                pair("clap", "4.6.10"),
                pair("clap", "4.6.10"),
                pair("serde_derive", "1.0.230")
            ]
        );
    }
}
