//! What the registry hosting scenarios share: the frame of a run, containers,
//! running fracht with its own home, checking what it printed, and the
//! packages they publish and consume.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use fracht_core::brand;

use crate::docker;
use crate::shell::{self, Result};

pub struct Scenario {
    /// Prefixes the log lines and names the containers and the work directory.
    pub name: &'static str,
    pub host: &'static str,
}

impl Scenario {
    pub fn step(&self, what: &str) {
        println!("{}: {what}", self.name);
    }

    /// Checks the tools, builds fracht and calls `body` with a fresh work
    /// directory and the program. The work directory is removed when `body`
    /// succeeds and kept when it fails. `body` returns what to add to the
    /// closing line.
    pub fn run(
        &self,
        tools: &[&str],
        body: impl FnOnce(&Path, &Path) -> Result<String>,
    ) -> Result<()> {
        docker::require()?;
        for tool in tools {
            if !shell::on_path(tool) {
                return Err(format!(
                    "`{tool}` is not on PATH; the {} scenario needs it",
                    self.host
                )
                .into());
            }
        }
        let program = build_fracht()?;

        let started = Instant::now();
        let scratch = std::env::temp_dir().join(self.run_name());
        if scratch.exists() {
            fs::remove_dir_all(&scratch)?;
        }
        fs::create_dir_all(&scratch)?;
        match body(&scratch, &program) {
            Ok(note) => {
                fs::remove_dir_all(&scratch)?;
                println!(
                    "{}: all steps passed in {} s{note}",
                    self.name,
                    started.elapsed().as_secs()
                );
                Ok(())
            }
            Err(error) => {
                eprintln!("{}: kept {} for inspection", self.name, scratch.display());
                Err(error)
            }
        }
    }

    /// Names the work directory and what this run creates in Docker.
    pub fn run_name(&self) -> String {
        format!("fracht-{}-{}", self.name, std::process::id())
    }
}

/// A container that is removed with its volumes when this value goes away.
pub struct Container {
    pub name: String,
    scenario: &'static Scenario,
}

impl Container {
    /// `docker run --detach --name <name>`, then what `options` adds. The
    /// guard exists before Docker is asked, so that a run that creates the
    /// container and then fails does not leave it behind.
    pub fn start(
        scenario: &'static Scenario,
        name: String,
        options: impl FnOnce(&mut Command),
    ) -> Result<Container> {
        let container = Container { name, scenario };
        let mut run = Command::new("docker");
        run.args(["run", "--detach", "--name", &container.name]);
        options(&mut run);
        shell::run_quiet(&mut run)?;
        Ok(container)
    }

    /// The host port that Docker published `port` (as `8082/tcp`) on at 127.0.0.1.
    pub fn published_port(&self, port: &str) -> Result<u16> {
        let published = stdout_of(Command::new("docker").args(["port", &self.name, port]))?;
        loopback_port(&published)
            .ok_or_else(|| format!("`docker port` gave no port: {published}").into())
    }

    pub fn show_log(&self) {
        if let Ok(log) = output(Command::new("docker").args(["logs", "--tail", "40", &self.name])) {
            eprintln!(
                "{}: last lines of the container log:\n{}{}",
                self.scenario.name,
                String::from_utf8_lossy(&log.stdout),
                String::from_utf8_lossy(&log.stderr)
            );
        }
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        // An image may declare a volume; `--force` succeeds for a container that is not there.
        let removed =
            output(Command::new("docker").args(["rm", "--force", "--volumes", &self.name]));
        if removed.is_ok_and(|result| result.status.success()) {
            self.scenario.step(&format!("removed container {}", self.name));
        } else {
            eprintln!(
                "{}: could not remove container {}; run `docker rm -f -v {1}`",
                self.scenario.name, self.name
            );
        }
    }
}

fn loopback_port(published: &str) -> Option<u16> {
    published
        .lines()
        .find_map(|line| line.strip_prefix("127.0.0.1:"))
        .and_then(|port| port.trim().parse().ok())
}

/// The fracht built for this run, from the target directory.
pub fn build_fracht() -> Result<PathBuf> {
    let mut build = shell::cargo();
    build.args(["build", "--locked", "--package", "fracht", "--bin", "fracht"]);
    shell::run(&mut build)?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| shell::root().join("target"), PathBuf::from);
    Ok(target.join("debug").join("fracht"))
}

pub fn registry_toml(index: &str, auth: &str) -> String {
    format!("[registries.default]\nindex = \"{index}\"\nauth = \"{auth}\"\n")
}

pub fn set_version(dir: &Path, from: &str, to: &str) -> Result<()> {
    let manifest = fs::read_to_string(dir.join("Fracht.toml"))?;
    write(
        &dir.join("Fracht.toml"),
        &manifest.replace(&format!("version = \"{from}\""), &format!("version = \"{to}\"")),
    )
}

/// Makes `base` in `dir` version 0.1.1, with a greeting of its own.
pub fn bump_base(dir: &Path) -> Result<()> {
    set_version(dir, "0.1.0", "0.1.1")?;
    for file in ["src/base.cpp", "tests/base_test.cpp"] {
        let text = fs::read_to_string(dir.join(file))?;
        write(&dir.join(file), &text.replace("Hello from base!", "Hello from base 0.1.1!"))?;
    }
    Ok(())
}

/// Creates `greeter`, which depends on `base` 0.1 from the registry, and
/// tests it; returns its directory.
pub fn make_greeter(fracht: &Fracht, scratch: &Path) -> Result<PathBuf> {
    let greeter = scratch.join("greeter");
    fracht.ok(scratch, &["new", "greeter", "--lib", "--vcs", "none"])?;
    fracht.ok(&greeter, &["add", "base@0.1"])?;
    write(&greeter.join("src/greeter.cpp"), GREETER_CPP)?;
    write(&greeter.join("tests/greeter_test.cpp"), GREETER_TEST)?;
    fracht.ok(&greeter, &["test"])?;
    Ok(greeter)
}

/// Creates `app`, which uses `greeter`, and fetches, runs and tests it
/// against base 0.1.1; returns its directory.
pub fn consume_greeter(fracht: &Fracht, scratch: &Path) -> Result<PathBuf> {
    let app = scratch.join("app");
    fracht.ok(scratch, &["new", "app", "--vcs", "none"])?;
    fracht.ok(&app, &["add", "greeter"])?;
    write(&app.join("src/main.cpp"), APP_MAIN)?;
    fracht.ok(&app, &["fetch"])?.stderr_has("Fetched 3 packages")?;
    fracht.ok(&app, &["run"])?.stdout_has("Hello from base 0.1.1! via greeter")?;
    fracht.ok(&app, &["test"])?;
    has(&fs::read_to_string(app.join("Fracht.lock"))?, "name = \"base\"\nversion = \"0.1.1\"")?;
    Ok(app)
}

/// Once base 0.1.1 is yanked: `app` keeps it until `update`, and a new
/// project does not get it.
pub fn after_yank(fracht: &Fracht, scratch: &Path, app: &Path) -> Result<()> {
    fracht.ok(app, &["build"])?;
    has(&fs::read_to_string(app.join("Fracht.lock"))?, "name = \"base\"\nversion = \"0.1.1\"")?;
    fracht.ok(app, &["update"])?.stderr_has("Updating base 0.1.1 -> 0.1.0")?;
    fracht.ok(app, &["run"])?.stdout_has("Hello from base! via greeter")?;
    fracht.ok(scratch, &["new", "newcomer", "--vcs", "none"])?;
    fracht.ok(&scratch.join("newcomer"), &["add", "greeter"])?.stderr_has("Adding base 0.1.0")?;
    Ok(())
}

pub fn write(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(fs::write(path, contents)?)
}

pub fn has(text: &str, needle: &str) -> Result<()> {
    if text.contains(needle) {
        Ok(())
    } else {
        Err(format!("expected `{needle}` in:\n{text}").into())
    }
}

pub fn expect_status(host: &str, actual: u16, expected: u16, what: &str) -> Result<()> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{host} answered {actual} to {what}, expected {expected}").into())
    }
}

pub fn output(command: &mut Command) -> Result<Output> {
    command
        .output()
        .map_err(|error| format!("cannot start {}: {error}", shell::describe(command)).into())
}

pub fn stdout_of(command: &mut Command) -> Result<String> {
    let result = output(command)?;
    if !result.status.success() {
        return Err(format!(
            "{} failed with {}\n{}{}",
            shell::describe(command),
            result.status,
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        )
        .into());
    }
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}

#[derive(Clone)]
pub struct Fracht {
    program: PathBuf,
    pub home: PathBuf,
    token: Option<String>,
    env: Vec<(String, String)>,
}

pub struct Ran {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
    /// The command and where it ran, for messages.
    pub what: String,
}

impl Ran {
    pub fn stdout_has(&self, needle: &str) -> Result<&Self> {
        has(&self.stdout, needle).map(|()| self)
    }

    pub fn stderr_has(&self, needle: &str) -> Result<&Self> {
        has(&self.stderr, needle).map(|()| self)
    }
}

impl Fracht {
    pub fn new(program: &Path, home: &Path) -> Fracht {
        Fracht { program: program.to_owned(), home: home.to_owned(), token: None, env: Vec::new() }
    }

    pub fn with_token(&self, token: &str) -> Fracht {
        Fracht { token: Some(token.to_owned()), ..self.clone() }
    }

    pub fn with_env(&self, name: &str, value: &str) -> Fracht {
        let mut env = self.env.clone();
        env.push((name.to_owned(), value.to_owned()));
        Fracht { env, ..self.clone() }
    }

    /// The command line of one run, to start several at once.
    pub fn command(&self, dir: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        for (name, _) in std::env::vars_os() {
            let name_text = name.to_string_lossy();
            if name_text.starts_with("FRACHT_")
                || name_text.starts_with("CONAN")
                || name_text == "SSL_CERT_FILE"
            {
                command.env_remove(name);
            }
        }
        command.current_dir(dir).env(brand::HOME_ENV, &self.home).args(args);
        if let Some(token) = &self.token {
            command.env("FRACHT_REGISTRY_DEFAULT_TOKEN", token);
        }
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        command
    }

    fn run(&self, dir: &Path, args: &[&str]) -> Result<Ran> {
        let result = output(&mut self.command(dir, args))?;
        Ok(Ran {
            success: result.status.success(),
            stdout: String::from_utf8_lossy(&result.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&result.stderr).into_owned(),
            what: format!("`fracht {}` in {}", args.join(" "), dir.display()),
        })
    }

    pub fn ok(&self, dir: &Path, args: &[&str]) -> Result<Ran> {
        let ran = self.run(dir, args)?;
        if ran.success {
            Ok(ran)
        } else {
            Err(format!("{} failed:\n{}{}", ran.what, ran.stdout, ran.stderr).into())
        }
    }

    pub fn fails(&self, dir: &Path, args: &[&str], needles: &[&str]) -> Result<Ran> {
        let ran = self.run(dir, args)?;
        if ran.success {
            return Err(format!(
                "{} succeeded but should have failed:\n{}{}",
                ran.what, ran.stdout, ran.stderr
            )
            .into());
        }
        for needle in needles {
            ran.stderr_has(needle).map_err(|error| format!("{}: {error}", ran.what))?;
        }
        Ok(ran)
    }
}

pub const GREETER_CPP: &str = r#"#include "greeter/greeter.hpp"

#include "base/base.hpp"

namespace greeter {

std::string greeting() {
    return base::greeting() + " via greeter";
}

}
"#;

pub const GREETER_TEST: &str = r#"#include "greeter/greeter.hpp"

#include <gtest/gtest.h>

TEST(Greeting, WrapsBase) {
    EXPECT_EQ(0u, greeter::greeting().find("Hello from base"));
}
"#;

pub const APP_MAIN: &str = r#"#include <iostream>

#include "greeter/greeter.hpp"

int main() {
    std::cout << greeter::greeting() << "\n";
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_port_is_the_one_on_loopback() {
        assert_eq!(loopback_port("127.0.0.1:49153\n"), Some(49153));
        assert_eq!(loopback_port("0.0.0.0:80\n127.0.0.1:8080\n"), Some(8080));
        assert_eq!(loopback_port("[::1]:49153\n"), None);
        assert_eq!(loopback_port(""), None);
    }
}
