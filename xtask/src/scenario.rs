//! What the registry hosting scenarios share: running fracht with its own
//! home, checking what it printed, and the sources of the packages they publish.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use fracht_core::brand;

use crate::shell::{self, Result};

/// The fracht built for this run, from the target directory.
pub fn build_fracht() -> Result<PathBuf> {
    shell::run(shell::cargo().args(["build", "--package", "fracht", "--bin", "fracht"]))?;
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| shell::root().join("target"), PathBuf::from);
    Ok(target.join("debug").join("fracht"))
}

/// Removes a container with its anonymous volumes; an image may declare a volume.
pub fn remove_container(container: &str) -> bool {
    output(Command::new("docker").args(["rm", "--force", "--volumes", container]))
        .is_ok_and(|result| result.status.success())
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
    pub stdout: String,
    pub stderr: String,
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
            if name_text.starts_with("FRACHT_") || name_text == "SSL_CERT_FILE" {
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

    fn run(&self, dir: &Path, args: &[&str]) -> Result<(bool, Ran, String)> {
        let result = output(&mut self.command(dir, args))?;
        let ran = Ran {
            stdout: String::from_utf8_lossy(&result.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&result.stderr).into_owned(),
        };
        Ok((
            result.status.success(),
            ran,
            format!("`fracht {}` in {}", args.join(" "), dir.display()),
        ))
    }

    pub fn ok(&self, dir: &Path, args: &[&str]) -> Result<Ran> {
        let (success, ran, what) = self.run(dir, args)?;
        if success {
            Ok(ran)
        } else {
            Err(format!("{what} failed:\n{}{}", ran.stdout, ran.stderr).into())
        }
    }

    pub fn fails(&self, dir: &Path, args: &[&str], needles: &[&str]) -> Result<Ran> {
        let (success, ran, what) = self.run(dir, args)?;
        if success {
            return Err(format!(
                "{what} succeeded but should have failed:\n{}{}",
                ran.stdout, ran.stderr
            )
            .into());
        }
        for needle in needles {
            ran.stderr_has(needle).map_err(|error| format!("{what}: {error}"))?;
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
