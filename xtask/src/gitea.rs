//! Follows the Gitea section of the registry hosting documentation against a
//! real Gitea in Docker: index files in a git repository read as raw files,
//! archives in Gitea's generic package registry, publishing by hand, a
//! private registry, yanking and offline builds.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use fracht_core::brand;
use fracht_core::index::index_path;
use fracht_core::name::PackageName;

use crate::docker;
use crate::shell::{self, Result, cargo, root};

const IMAGE: &str = "gitea/gitea:28.5.0";
const USER: &str = "tester";
const EMAIL: &str = "tester@example.invalid";
const PASSWORD: &str = "tester-password-1";
const ORG: &str = "corp";

pub fn run() -> Result<()> {
    docker::require()?;
    for tool in ["git", "curl", "c++"] {
        if !shell::on_path(tool) {
            return Err(format!("`{tool}` is not on PATH; the Gitea scenario needs it").into());
        }
    }
    shell::run(cargo().args(["build", "--package", "fracht", "--bin", "fracht"]))?;
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root().join("target"), PathBuf::from);
    let program = target.join("debug").join("fracht");

    let started = Instant::now();
    let scratch = std::env::temp_dir().join(format!("fracht-gitea-{}", std::process::id()));
    if scratch.exists() {
        fs::remove_dir_all(&scratch)?;
    }
    fs::create_dir_all(&scratch)?;
    let gitea = Gitea::start()?;
    match scenario(&gitea, &scratch, &program) {
        Ok(()) => {
            fs::remove_dir_all(&scratch)?;
            println!("gitea: all steps passed in {} s", started.elapsed().as_secs());
            Ok(())
        }
        Err(error) => {
            gitea.show_log();
            eprintln!("gitea: kept {} for inspection", scratch.display());
            Err(error)
        }
    }
}

fn step(what: &str) {
    println!("gitea: {what}");
}

fn scenario(gitea: &Gitea, scratch: &Path, program: &Path) -> Result<()> {
    let git = Git { token: gitea.repository_token.clone(), config: scratch.join("gitconfig") };
    fs::write(&git.config, "")?;
    let base = scratch.join("base");
    let greeter = scratch.join("greeter");
    let app = scratch.join("app");

    step("index repository with config.json, committed with git");
    gitea.api("POST", "/api/v1/user/repos", &repository_json("fracht-index", false))?;
    let index = git.clone(&gitea.repo_url(USER, "fracht-index"), &scratch.join("index"))?;
    index.write("config.json", &gitea.config_json(&gitea.url, USER))?;
    index.commit("registry configuration")?;

    let home = scratch.join("home");
    let fracht = Fracht::new(program, &home);
    write(&home.join("config.toml"), &registry_toml(&gitea.index_url(USER, "fracht-index")))?;
    write(
        &home.join("credentials.toml"),
        &format!("[registries.default]\ntoken = \"{}\"\n", gitea.read_token),
    )?;

    step("publish base 0.1.0 by hand: curl uploads the archive, git commits the index line");
    fracht.ok(scratch, &["new", "base", "--lib", "--vcs", "none"])?;
    publish_by_hand(&fracht, gitea, &index, &base, USER, "base", "0.1.0")?;

    step(
        "greeter 0.1.0 depends on base; `fracht publish` uploads the archive and stops at the index",
    );
    fracht.ok(scratch, &["new", "greeter", "--lib", "--vcs", "none"])?;
    fracht.ok(&greeter, &["add", "base@0.1"])?;
    write(&greeter.join("src/greeter.cpp"), GREETER_CPP)?;
    write(&greeter.join("tests/greeter_test.cpp"), GREETER_TEST)?;
    fracht.ok(&greeter, &["test"])?;
    let archive_url = gitea.archive_url(USER, "greeter", "0.1.0");
    fracht.fails(
        &greeter,
        &["publish"],
        &["refused greeter 0.1.0 (401): reqPackageAccess", "were sent but not accepted"],
    )?;
    let upload_only = gitea.token("upload-only", "write:package")?;
    fracht.with_token(&upload_only).fails(
        &greeter,
        &["publish"],
        &["config.json: the server answered 403", "were sent but not accepted"],
    )?;
    fracht.with_token(&gitea.package_token).fails(
        &greeter,
        &["publish"],
        &[
            "refused greeter 0.1.0 (405): ",
            "/raw/branch/main/gr/ee/greeter does not accept PUT",
            &format!(
                "the archive is uploaded to {archive_url}, but no index line points to it yet"
            ),
        ],
    )?;
    let line = fracht.ok(&greeter, &["package", "--index-line"])?.stdout;
    let archive = greeter.join("build/package/greeter-0.1.0.fracht");
    expect_status(gitea.upload(&archive, &archive_url)?, 409, "replacing an existing archive")?;
    index.append(&index_path(&"greeter".parse::<PackageName>()?), &line)?;
    index.commit("greeter 0.1.0")?;

    step("publish base 0.1.1 by hand");
    let manifest = fs::read_to_string(base.join("Fracht.toml"))?;
    write(
        &base.join("Fracht.toml"),
        &manifest.replace("version = \"0.1.0\"", "version = \"0.1.1\""),
    )?;
    for file in ["src/base.cpp", "tests/base_test.cpp"] {
        let text = fs::read_to_string(base.join(file))?;
        write(&base.join(file), &text.replace("Hello from base!", "Hello from base 0.1.1!"))?;
    }
    publish_by_hand(&fracht, gitea, &index, &base, USER, "base", "0.1.1")?;

    step("an application resolves, fetches, builds, runs and tests against the registry");
    fracht.ok(scratch, &["new", "app", "--vcs", "none"])?;
    fracht.ok(&app, &["add", "greeter"])?;
    write(&app.join("src/main.cpp"), APP_MAIN)?;
    fracht.ok(&app, &["fetch"])?.stderr_has("Fetched 3 packages")?;
    fracht.ok(&app, &["run"])?.stdout_has("Hello from base 0.1.1! via greeter")?;
    fracht.ok(&app, &["test"])?;
    has(&fs::read_to_string(app.join("Fracht.lock"))?, "name = \"base\"\nversion = \"0.1.1\"")?;

    step("--offline after fetch");
    fracht.ok(&app, &["clean"])?;
    fracht.ok(&app, &["test", "--offline"])?;
    fracht.ok(&app, &["run", "--offline"])?.stdout_has("Hello from base 0.1.1! via greeter")?;

    step("yank base 0.1.1 by editing its index line");
    fracht.fails(
        scratch,
        &["yank", "0.1.1", "--package", "base"],
        &["does not accept PUT", "change the index by hand"],
    )?;
    let base_index = index_path(&"base".parse::<PackageName>()?);
    let lines = fs::read_to_string(index.dir.join(&base_index))?;
    let yanked: String = lines
        .lines()
        .map(|line| {
            if line.contains("\"vers\":\"0.1.1\"") {
                line.replace("\"yanked\":false", "\"yanked\":true")
            } else {
                line.to_owned()
            }
        })
        .map(|line| line + "\n")
        .collect();
    has(&yanked, "\"vers\":\"0.1.1\",\"cxx-std\":\"17\",\"deps\":[],\"sha256\"")?;
    has(&yanked, "\"yanked\":true")?;
    index.write(&base_index, &yanked)?;
    index.commit("yank base 0.1.1")?;
    fracht.ok(&app, &["build"])?;
    has(&fs::read_to_string(app.join("Fracht.lock"))?, "name = \"base\"\nversion = \"0.1.1\"")?;
    fracht.ok(&app, &["update"])?.stderr_has("Updating base 0.1.1 -> 0.1.0")?;
    fracht.ok(&app, &["run"])?.stdout_has("Hello from base! via greeter")?;
    fracht.ok(scratch, &["new", "newcomer", "--vcs", "none"])?;
    fracht.ok(&scratch.join("newcomer"), &["add", "greeter"])?.stderr_has("Adding base 0.1.0")?;

    step("private organization and repository: 404 without a token, works with one");
    gitea.api(
        "POST",
        "/api/v1/orgs",
        &format!(r#"{{"username":"{ORG}","visibility":"private"}}"#),
    )?;
    gitea.api(
        "POST",
        &format!("/api/v1/orgs/{ORG}/repos"),
        &repository_json("fracht-index", true),
    )?;
    let private =
        git.clone(&gitea.repo_url(ORG, "fracht-index"), &scratch.join("private-index"))?;
    private.write("config.json", &gitea.config_json(&gitea.url, ORG))?;
    private.commit("registry configuration")?;
    publish_by_hand(&fracht, gitea, &private, &base, ORG, "base", "0.1.1")?;
    expect_status(
        gitea.anonymous_status(&format!("{}config.json", gitea.index_url(ORG, "fracht-index")))?,
        404,
        "an anonymous raw file",
    )?;
    expect_status(
        gitea.anonymous_status(&gitea.archive_url(ORG, "base", "0.1.1"))?,
        401,
        "an anonymous package download",
    )?;

    let reader = Fracht::new(program, &scratch.join("private-home"));
    write(&reader.home.join("config.toml"), &registry_toml(&gitea.index_url(ORG, "fracht-index")))?;
    fracht.ok(scratch, &["new", "inside", "--vcs", "none"])?;
    let inside = scratch.join("inside");
    let manifest = fs::read_to_string(inside.join("Fracht.toml"))?;
    write(
        &inside.join("Fracht.toml"),
        &manifest.replace("[dependencies]\n", "[dependencies]\nbase = \"0.1\"\n"),
    )?;
    reader.fails(
        &inside,
        &["fetch"],
        &["has no config.json at", "none were sent", "set FRACHT_REGISTRY_DEFAULT_TOKEN"],
    )?;
    reader.with_token("wrong").fails(&inside, &["fetch"], &["the server answered 401"])?;
    reader.with_token(&gitea.read_token).ok(&inside, &["fetch"])?.stderr_has("Fetched")?;
    reader.with_token(&gitea.read_token).ok(&inside, &["test"])?;

    step("the token does not go to a download host other than the index's, even the same Gitea");
    gitea.api("POST", &format!("/api/v1/orgs/{ORG}/repos"), &repository_json("split", true))?;
    let split = git.clone(&gitea.repo_url(ORG, "split"), &scratch.join("split-index"))?;
    let other_origin = gitea.url.replace("127.0.0.1", "localhost");
    split.write("config.json", &gitea.config_json(&other_origin, ORG))?;
    split.write(&base_index, &fs::read_to_string(private.dir.join(&base_index))?)?;
    split.commit("index with archives on another origin")?;
    let splitter = Fracht::new(program, &scratch.join("split-home"));
    write(&splitter.home.join("config.toml"), &registry_toml(&gitea.index_url(ORG, "split")))?;
    splitter.with_token(&gitea.read_token).fails(
        &inside,
        &["fetch"],
        &[
            &format!("{other_origin}/api/packages/{ORG}/generic/base/0.1.1/base-0.1.1.fracht: the server answered 401"),
            &format!(
                "the credentials of registry `default` are sent only to {}, where its index is",
                gitea.url
            ),
        ],
    )?;
    Ok(())
}

fn publish_by_hand(
    fracht: &Fracht,
    gitea: &Gitea,
    index: &Checkout,
    dir: &Path,
    owner: &str,
    name: &str,
    version: &str,
) -> Result<()> {
    let line = fracht.ok(dir, &["package", "--index-line"])?.stdout;
    let archive = dir.join(format!("build/package/{name}-{version}.fracht"));
    expect_status(
        gitea.upload(&archive, &gitea.archive_url(owner, name, version))?,
        201,
        "an upload",
    )?;
    index.append(&index_path(&name.parse::<PackageName>()?), &line)?;
    index.commit(&format!("{name} {version}"))
}

fn repository_json(name: &str, private: bool) -> String {
    format!(r#"{{"name":"{name}","auto_init":true,"default_branch":"main","private":{private}}}"#)
}

fn registry_toml(index: &str) -> String {
    format!("[registries.default]\nindex = \"{index}\"\nauth = \"bearer\"\n")
}

fn write(path: &Path, contents: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(fs::write(path, contents)?)
}

fn has(text: &str, needle: &str) -> Result<()> {
    if text.contains(needle) {
        Ok(())
    } else {
        Err(format!("expected `{needle}` in:\n{text}").into())
    }
}

fn expect_status(actual: u16, expected: u16, what: &str) -> Result<()> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!("Gitea answered {actual} to {what}, expected {expected}").into())
    }
}

fn output(command: &mut Command) -> Result<Output> {
    command
        .output()
        .map_err(|error| format!("cannot start {}: {error}", shell::describe(command)).into())
}

fn stdout_of(command: &mut Command) -> Result<String> {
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

/// A Gitea container that is removed when this value goes away, on failure too.
struct Gitea {
    container: String,
    url: String,
    /// For setting up users, organizations and repositories through the API.
    admin_token: String,
    /// Each of the others has the least scope the documentation names for its job.
    repository_token: String,
    package_token: String,
    read_token: String,
}

impl Gitea {
    fn start() -> Result<Gitea> {
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let url = format!("http://127.0.0.1:{port}");
        let container = format!("fracht-gitea-{}", std::process::id());
        step(&format!("starting {IMAGE} as container {container} on {url}"));
        let settings = [
            "GITEA__database__DB_TYPE=sqlite3".to_owned(),
            "GITEA__security__INSTALL_LOCK=true".to_owned(),
            "GITEA__service__DISABLE_REGISTRATION=true".to_owned(),
            "GITEA__log__LEVEL=Warn".to_owned(),
            format!("GITEA__server__ROOT_URL={url}/"),
        ];
        let mut run = Command::new("docker");
        run.args(["run", "--detach", "--name", &container]);
        run.args(["--publish", &format!("127.0.0.1:{port}:3000")]);
        for setting in &settings {
            run.args(["--env", setting]);
        }
        shell::run_quiet(run.arg(IMAGE))?;
        let mut gitea = Gitea {
            container,
            url,
            admin_token: String::new(),
            repository_token: String::new(),
            package_token: String::new(),
            read_token: String::new(),
        };

        shell::run_quiet(Command::new("curl").args([
            "--silent",
            "--fail",
            "--output",
            "/dev/null",
            "--retry",
            "90",
            "--retry-delay",
            "1",
            "--retry-all-errors",
            &format!("{}/api/healthz", gitea.url),
        ]))?;
        gitea.admin(&[
            "user",
            "create",
            "--username",
            USER,
            "--password",
            PASSWORD,
            "--email",
            EMAIL,
            "--must-change-password=false",
        ])?;
        gitea.admin_token = gitea.token("setup", "all")?;
        gitea.repository_token = gitea.token("index", "write:repository")?;
        gitea.package_token = gitea.token("archives", "read:repository,write:package")?;
        gitea.read_token = gitea.token("read", "read:repository,read:package")?;
        Ok(gitea)
    }

    fn token(&self, name: &str, scopes: &str) -> Result<String> {
        let raw = self.admin(&[
            "user",
            "generate-access-token",
            "--username",
            USER,
            "--token-name",
            name,
            "--scopes",
            scopes,
            "--raw",
        ])?;
        Ok(raw.trim().to_owned())
    }

    fn admin(&self, args: &[&str]) -> Result<String> {
        stdout_of(
            Command::new("docker")
                .args(["exec", "--user", "git", &self.container, "gitea", "admin"])
                .args(args),
        )
    }

    fn show_log(&self) {
        if let Ok(log) =
            output(Command::new("docker").args(["logs", "--tail", "40", &self.container]))
        {
            eprintln!(
                "gitea: last lines of the container log:\n{}{}",
                String::from_utf8_lossy(&log.stdout),
                String::from_utf8_lossy(&log.stderr)
            );
        }
    }

    fn api(&self, method: &str, path: &str, json: &str) -> Result<String> {
        stdout_of(
            Command::new("curl")
                .args(["--silent", "--show-error", "--fail-with-body", "--request", method])
                .args(["--header", &format!("Authorization: token {}", self.admin_token)])
                .args(["--header", "Content-Type: application/json", "--data", json])
                .arg(format!("{}{path}", self.url)),
        )
    }

    /// The upload command of the documentation; returns the HTTP status.
    fn upload(&self, archive: &Path, url: &str) -> Result<u16> {
        let written = stdout_of(
            Command::new("curl")
                .args(["--silent", "--show-error", "--output", "/dev/null"])
                .args(["--write-out", "%{http_code}"])
                .args(["--user", &format!("{USER}:{}", self.package_token)])
                .arg("--upload-file")
                .arg(archive)
                .arg(url),
        )?;
        Ok(written.trim().parse()?)
    }

    fn anonymous_status(&self, url: &str) -> Result<u16> {
        let written = stdout_of(
            Command::new("curl")
                .args(["--silent", "--show-error", "--output", "/dev/null"])
                .args(["--write-out", "%{http_code}"])
                .arg(url),
        )?;
        Ok(written.trim().parse()?)
    }

    fn repo_url(&self, owner: &str, repository: &str) -> String {
        format!("{}/{owner}/{repository}.git", self.url)
    }

    fn index_url(&self, owner: &str, repository: &str) -> String {
        format!("{}/{owner}/{repository}/raw/branch/main/", self.url)
    }

    fn archive_url(&self, owner: &str, name: &str, version: &str) -> String {
        format!(
            "{}/api/packages/{owner}/generic/{name}/{version}/{name}-{version}.fracht",
            self.url
        )
    }

    fn config_json(&self, origin: &str, owner: &str) -> String {
        format!(
            "{{\"dl\": \"{origin}/api/packages/{owner}/generic/{{name}}/{{version}}/{{name}}-{{version}}.fracht\"}}\n"
        )
    }
}

impl Drop for Gitea {
    fn drop(&mut self) {
        let removed = output(Command::new("docker").args(["rm", "--force", &self.container]));
        match removed {
            Ok(result) if result.status.success() => {
                step(&format!("removed container {}", self.container))
            }
            _ => eprintln!(
                "gitea: could not remove container {}; run `docker rm -f {0}`",
                self.container
            ),
        }
    }
}

struct Git {
    token: String,
    /// An empty global configuration, so the developer's signing or hooks settings stay out.
    config: PathBuf,
}

impl Git {
    fn command(&self) -> Command {
        let mut command = Command::new("git");
        command
            .env("GIT_CONFIG_GLOBAL", &self.config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["-c", &format!("http.extraHeader=Authorization: token {}", self.token)])
            .args(["-c", &format!("user.name={USER}"), "-c", &format!("user.email={EMAIL}")]);
        command
    }

    fn clone(&self, url: &str, dir: &Path) -> Result<Checkout<'_>> {
        shell::run_quiet(self.command().args(["clone", "--quiet", url]).arg(dir))?;
        Ok(Checkout { git: self, dir: dir.to_owned() })
    }
}

struct Checkout<'a> {
    git: &'a Git,
    dir: PathBuf,
}

impl Checkout<'_> {
    fn write(&self, relative: &str, contents: &str) -> Result<()> {
        write(&self.dir.join(relative), contents)
    }

    fn append(&self, relative: &str, line: &str) -> Result<()> {
        let path = self.dir.join(relative);
        let existing = fs::read_to_string(&path).unwrap_or_default();
        write(&path, &(existing + line))
    }

    fn commit(&self, message: &str) -> Result<()> {
        let git =
            |args: &[&str]| shell::run_quiet(self.git.command().current_dir(&self.dir).args(args));
        git(&["add", "--all"])?;
        git(&["commit", "--quiet", "--message", message])?;
        git(&["push", "--quiet", "origin", "main"])
    }
}

struct Fracht {
    program: PathBuf,
    home: PathBuf,
    token: Option<String>,
}

struct Ran {
    stdout: String,
    stderr: String,
}

impl Ran {
    fn stdout_has(&self, needle: &str) -> Result<&Self> {
        has(&self.stdout, needle).map(|()| self)
    }

    fn stderr_has(&self, needle: &str) -> Result<&Self> {
        has(&self.stderr, needle).map(|()| self)
    }
}

impl Fracht {
    fn new(program: &Path, home: &Path) -> Fracht {
        Fracht { program: program.to_owned(), home: home.to_owned(), token: None }
    }

    fn with_token(&self, token: &str) -> Fracht {
        Fracht {
            program: self.program.clone(),
            home: self.home.clone(),
            token: Some(token.to_owned()),
        }
    }

    fn run(&self, dir: &Path, args: &[&str]) -> Result<(bool, Ran, String)> {
        let mut command = Command::new(&self.program);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("FRACHT_") {
                command.env_remove(name);
            }
        }
        command.current_dir(dir).env(brand::HOME_ENV, &self.home).args(args);
        if let Some(token) = &self.token {
            command.env("FRACHT_REGISTRY_DEFAULT_TOKEN", token);
        }
        let result = output(&mut command)?;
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

    fn ok(&self, dir: &Path, args: &[&str]) -> Result<Ran> {
        let (success, ran, what) = self.run(dir, args)?;
        if success {
            Ok(ran)
        } else {
            Err(format!("{what} failed:\n{}{}", ran.stdout, ran.stderr).into())
        }
    }

    fn fails(&self, dir: &Path, args: &[&str], needles: &[&str]) -> Result<Ran> {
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

const GREETER_CPP: &str = r#"#include "greeter/greeter.hpp"

#include "base/base.hpp"

namespace greeter {

std::string greeting() {
    return base::greeting() + " via greeter";
}

}
"#;

const GREETER_TEST: &str = r#"#include "greeter/greeter.hpp"

#include <gtest/gtest.h>

TEST(Greeting, WrapsBase) {
    EXPECT_EQ(0u, greeter::greeting().find("Hello from base"));
}
"#;

const APP_MAIN: &str = r#"#include <iostream>

#include "greeter/greeter.hpp"

int main() {
    std::cout << greeter::greeting() << "\n";
}
"#;
