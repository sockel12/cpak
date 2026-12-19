//! Builds the static Linux binaries. The build runs in a container because
//! it needs a musl C cross-compiler (for the TLS library) and the Rust
//! standard library of each target, which a plain host install lacks.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::docker;
use crate::elf::{self, Machine};
use crate::shell::{self, Result, cargo, root};
use crate::third_party;

/// The oldest machines fracht supports run this target.
pub const BASELINE: &str = "i686-unknown-linux-musl";

const TARGETS: &[(&str, Machine)] = &[
    (BASELINE, Machine::X86),
    ("x86_64-unknown-linux-musl", Machine::X86_64),
    ("aarch64-unknown-linux-musl", Machine::Aarch64),
];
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
    let dir = dir(BASELINE);
    if dir.join("fracht").is_file() {
        Ok(dir)
    } else {
        Err(format!("no {BASELINE} binaries; run `cargo xtask dist` first").into())
    }
}

pub fn run(args: &[String]) -> Result<()> {
    if args.iter().any(|arg| arg == IN_CONTAINER) {
        return TARGETS.iter().try_for_each(|(target, _)| build(target));
    }

    third_party::run(&["--check".to_owned()])?;
    docker::require()?;
    let image = docker::build_image("dist")?;
    shell::run(
        Command::new("docker")
            .args(["run", "--rm", "--volume"])
            .arg(docker::mount(&root(), "/work"))
            // Named volumes keep the build fast: bind mounts are slow on macOS.
            .args(["--volume", "fracht-dist-target:/target"])
            .args(["--volume", "fracht-dist-registry:/usr/local/cargo/registry"])
            .args(["--workdir", "/work", "--env", "CARGO_TARGET_DIR=/target", &image])
            .args(["cargo", "run", "--quiet", "--package", "xtask", "--", "dist", IN_CONTAINER]),
    )?;

    for (target, machine) in TARGETS {
        let binary = dir(target).join("fracht");
        elf::require_static(&binary, *machine)?;
        let size = fs::metadata(&binary)?.len();
        println!("{target}: static, {:.1} MB", size as f64 / 1_048_576.0);
    }
    Ok(())
}

fn build(target: &str) -> Result<()> {
    let output = cargo()
        .args(["zigbuild", "--release", "--target", target])
        .args(["--workspace", "--exclude", "xtask", "--bins", "--examples", "--tests"])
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
        let destination = if is_test { dir.join("tests").join(name) } else { dir.join(name) };
        fs::copy(executable, destination)?;
    }
    for file in LICENSE_FILES {
        fs::copy(root().join(file), dir.join(file))?;
    }
    Ok(())
}
