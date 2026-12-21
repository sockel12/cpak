//! Builds the static Linux binaries. The build runs in a container because
//! it needs a musl C cross-compiler (for the TLS library) and the Rust
//! standard library of each target, which a plain host install lacks.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::docker;
use crate::elf::{self, Machine};
use crate::shell::{self, Result, cargo, root};
use crate::third_party;

/// The oldest machines fracht supports run this target.
pub const BASELINE: &str = "i686-unknown-linux-musl";
pub const X86_64: &str = "x86_64-unknown-linux-musl";

const TARGETS: &[(&str, Machine)] = &[
    (BASELINE, Machine::X86),
    (X86_64, Machine::X86_64),
    ("aarch64-unknown-linux-musl", Machine::Aarch64),
];
/// fracht links the language server only into 64-bit builds (see its
/// `Cargo.toml`), so the server's own tests are left out of the others.
const ONLY_64_BIT: &[&str] = &["fracht-lsp"];
const IN_CONTAINER: &str = "--in-container";
/// Whoever gets the binaries has to get these with them.
const LICENSE_FILES: [&str; 3] =
    ["LICENSE_MIT.txt", "LICENSE_APACHE.txt", "LICENSE_THIRD_PARTY.txt"];

pub fn targets() -> impl Iterator<Item = &'static str> {
    TARGETS.iter().map(|(target, _)| *target)
}

/// Where the binaries of a target end up: the product at the top, test
/// executables in `tests/`.
pub fn dir(target: &str) -> PathBuf {
    root().join("target/dist").join(target)
}

pub fn built_baseline() -> Result<PathBuf> {
    built(BASELINE)
}

pub fn built(target: &str) -> Result<PathBuf> {
    let dir = dir(target);
    if dir.join("fracht").is_file() {
        Ok(dir)
    } else {
        Err(format!("no {target} binaries; run `cargo xtask dist` first").into())
    }
}

pub fn run(args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == IN_CONTAINER) {
        return TARGETS.iter().try_for_each(|(target, machine)| build(target, *machine));
    }

    third_party::run(&["--check".to_owned()])?;
    docker::require()?;
    let image = docker::build_image("dist")?;
    let mut docker_run = Command::new("docker");
    docker_run
        .args(["run", "--rm", "--volume"])
        .arg(docker::mount(&root(), "/work"))
        // Named volumes keep the build fast: bind mounts are slow on macOS.
        .args(["--volume", "fracht-dist-target:/target"])
        .args(["--volume", "fracht-dist-registry:/usr/local/cargo/registry"]);
    // Git inside the container may refuse the mounted repository, so ask it here.
    if let (Some(commit), Some(date)) =
        (git(&["rev-parse", "--short=9", "HEAD"]), git(&["log", "-1", "--format=%cs"]))
    {
        docker_run.args(["--env", &format!("FRACHT_BUILD_COMMIT={commit}")]);
        docker_run.args(["--env", &format!("FRACHT_BUILD_DATE={date}")]);
    }
    docker_run.args(["--workdir", "/work", "--env", "CARGO_TARGET_DIR=/target", &image]).args([
        "cargo",
        "run",
        "--quiet",
        "--locked",
        "--package",
        "xtask",
        "--",
        "dist",
        IN_CONTAINER,
    ]);
    shell::run(&mut docker_run)?;

    for (target, machine) in TARGETS {
        let binary = dir(target).join("fracht");
        elf::require_static(&binary, *machine)?;
        let size = fs::metadata(&binary)?.len();
        println!("{target}: static, {:.1} MB", size as f64 / 1_048_576.0);
    }
    Ok(())
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").current_dir(root()).args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (output.status.success() && !text.is_empty()).then(|| text.to_owned())
}

fn build(target: &str, machine: Machine) -> Result<()> {
    let mut command = cargo();
    command.args(["zigbuild", "--release", "--locked", "--target", target]).args([
        "--workspace",
        "--exclude",
        "xtask",
        "--bins",
        "--examples",
        "--tests",
    ]);
    if machine == Machine::X86 {
        ONLY_64_BIT.iter().for_each(|krate| {
            command.args(["--exclude", krate]);
        });
    }
    let output = command
        .arg("--message-format=json-render-diagnostics")
        .stderr(Stdio::inherit())
        .output()?;
    if !output.status.success() {
        return Err(format!("build for {target} failed with {}", output.status).into());
    }

    let dir = dir(target);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("tests"))?;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Ok(message) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let (Some(executable), Some(name)) =
            (message["executable"].as_str(), message["target"]["name"].as_str())
        else {
            continue;
        };
        let is_test = message["profile"]["test"].as_bool().unwrap_or(false);
        let destination = if is_test {
            // Two crates may both have a test file of one name, such as `cli`.
            let manifest = Path::new(message["manifest_path"].as_str().unwrap_or_default());
            let krate = manifest.parent().and_then(Path::file_name).unwrap_or_default();
            dir.join("tests").join(format!("{}-{name}", krate.to_string_lossy()))
        } else {
            dir.join(name)
        };
        if is_test && destination.exists() {
            return Err(format!("two programs would be {}", destination.display()).into());
        }
        fs::copy(executable, destination)?;
    }
    for file in LICENSE_FILES {
        fs::copy(root().join(file), dir.join(file))?;
    }
    Ok(())
}
