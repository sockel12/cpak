//! Follows the Gitea section of the registry hosting documentation against a
//! real Gitea in Docker: index files in a git repository read as raw files,
//! archives in Gitea's generic package registry, publishing by hand, a
//! private registry, yanking and offline builds.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

use fracht_core::index::{ChangeState, IndexChange, index_path, parse_index};
use fracht_core::name::PackageName;
use fracht_core::version::Version;

use crate::scenario::{
    Container, Fracht, Scenario, after_yank, bump_base, consume_greeter, expect_status, has,
    make_greeter, registry_toml, stdout_of, write,
};
use crate::shell::{self, Result};

const IMAGE: &str = "gitea/gitea:28.5.0";
const USER: &str = "tester";
const EMAIL: &str = "tester@example.invalid";
const PASSWORD: &str = "tester-password-1";
const ORG: &str = "corp";
static GITEA: Scenario = Scenario { name: "gitea", host: "Gitea" };

pub fn run() -> Result<()> {
    GITEA.run(&["git", "curl", "c++"], |scratch, program| {
        let gitea = Gitea::start()?;
        scenario(&gitea, scratch, program).inspect_err(|_| gitea.container.show_log())?;
        Ok(String::new())
    })
}

fn step(what: &str) {
    GITEA.step(what);
}

fn scenario(gitea: &Gitea, scratch: &Path, program: &Path) -> Result<()> {
    let git = Git { token: gitea.repository_token.clone(), config: scratch.join("gitconfig") };
    fs::write(&git.config, "")?;
    let base = scratch.join("base");

    step("index repository with config.json, committed with git");
    gitea.api("POST", "/api/v1/user/repos", &repository_json("fracht-index", false))?;
    let index = git.clone(&gitea.repo_url(USER, "fracht-index"), &scratch.join("index"))?;
    index.write("config.json", &gitea.config_json(&gitea.url, USER))?;
    index.commit("registry configuration")?;

    let home = scratch.join("home");
    let fracht = Fracht::new(program, &home);
    write(
        &home.join("config.toml"),
        &registry_toml(&gitea.index_url(USER, "fracht-index"), "bearer"),
    )?;
    write(
        &home.join("credentials.toml"),
        &format!("[registries.default]\ntoken = \"{}\"\n", gitea.read_token),
    )?;

    step("publish base 0.1.0 by hand: curl uploads the archive, git commits the index line");
    fracht.ok(scratch, &["new", "base", "--lib", "--vcs", "none"])?;
    publish_by_hand(&fracht, gitea, &index, &base, USER, "base", "0.1.0")?;

    step("greeter 0.1.0 depends on base; `fracht publish` stops at the index and uploads nothing");
    let greeter = make_greeter(&fracht, scratch)?;
    let archive_url = gitea.archive_url(USER, "greeter", "0.1.0");
    let upload_only = gitea.token("upload-only", "write:package")?;
    fracht.with_token(&upload_only).fails(
        &greeter,
        &["publish"],
        &["config.json: the server answered 403", "were sent but not accepted"],
    )?;
    fracht.with_token(&gitea.package_token).fails(
        &greeter,
        &["publish"],
        &["refused greeter 0.1.0 (405): ", "/raw/branch/main/gr/ee/greeter does not accept PUT"],
    )?;
    let line = fracht.ok(&greeter, &["package", "--index-line"])?.stdout;
    let archive = greeter.join("build/package/greeter-0.1.0.fracht");
    expect_status("Gitea", gitea.upload(&archive, &archive_url)?, 201, "an upload")?;
    expect_status(
        "Gitea",
        gitea.upload(&archive, &archive_url)?,
        409,
        "replacing an existing archive",
    )?;
    index.append(&index_path(&"greeter".parse::<PackageName>()?), &line)?;
    index.commit("greeter 0.1.0")?;

    step("publish base 0.1.1 by hand");
    bump_base(&base)?;
    publish_by_hand(&fracht, gitea, &index, &base, USER, "base", "0.1.1")?;

    step("an application resolves, fetches, builds, runs and tests against the registry");
    let app = consume_greeter(&fracht, scratch)?;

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
    let yanked = yank(&fs::read_to_string(index.dir.join(&base_index))?, "0.1.1")?;
    has(&yanked, "\"vers\":\"0.1.1\",\"cxx-std\":\"17\",\"deps\":[],\"sha256\"")?;
    has(&yanked, "\"yanked\":true")?;
    index.write(&base_index, &yanked)?;
    index.commit("yank base 0.1.1")?;
    after_yank(&fracht, scratch, &app)?;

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
        "Gitea",
        gitea.anonymous_status(&format!("{}config.json", gitea.index_url(ORG, "fracht-index")))?,
        404,
        "an anonymous raw file",
    )?;
    expect_status(
        "Gitea",
        gitea.anonymous_status(&gitea.archive_url(ORG, "base", "0.1.1"))?,
        401,
        "an anonymous package download",
    )?;

    let reader = Fracht::new(program, &scratch.join("private-home"));
    write(
        &reader.home.join("config.toml"),
        &registry_toml(&gitea.index_url(ORG, "fracht-index"), "bearer"),
    )?;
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
    write(
        &splitter.home.join("config.toml"),
        &registry_toml(&gitea.index_url(ORG, "split"), "bearer"),
    )?;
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
        "Gitea",
        gitea.upload(&archive, &gitea.archive_url(owner, name, version))?,
        201,
        "an upload",
    )?;
    index.append(&index_path(&name.parse::<PackageName>()?), &line)?;
    index.commit(&format!("{name} {version}"))
}

/// The index file `lines` with `version` marked yanked, as a person edits it.
fn yank(lines: &str, version: &str) -> Result<String> {
    let mut entries = parse_index(lines)?;
    let version: Version = version.parse()?;
    match (IndexChange::Yank { version: &version, yanked: true }).apply(&mut entries) {
        ChangeState::Holds => Ok(entries.iter().map(|entry| entry.to_line() + "\n").collect()),
        state => Err(format!("cannot yank {version}: {state:?}").into()),
    }
}

fn repository_json(name: &str, private: bool) -> String {
    format!(r#"{{"name":"{name}","auto_init":true,"default_branch":"main","private":{private}}}"#)
}

struct Gitea {
    container: Container,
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
        let name = GITEA.run_name();
        step(&format!("starting {IMAGE} as container {name} on {url}"));
        let settings = [
            "GITEA__database__DB_TYPE=sqlite3".to_owned(),
            "GITEA__security__INSTALL_LOCK=true".to_owned(),
            "GITEA__service__DISABLE_REGISTRATION=true".to_owned(),
            "GITEA__log__LEVEL=Warn".to_owned(),
            format!("GITEA__server__ROOT_URL={url}/"),
        ];
        let container = Container::start(&GITEA, name, |run| {
            run.args(["--publish", &format!("127.0.0.1:{port}:3000")]);
            for setting in &settings {
                run.args(["--env", setting]);
            }
            run.arg(IMAGE);
        })?;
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
                .args(["exec", "--user", "git", &self.container.name, "gitea", "admin"])
                .args(args),
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    const LINES: &str = concat!(
        r#"{"name":"base","vers":"0.1.0","cxx-std":"17","deps":[],"sha256":""#,
        "1111111111111111111111111111111111111111111111111111111111111111",
        r#"","yanked":false}"#,
        "\n",
        r#"{"name":"base","vers":"0.1.1","cxx-std":"17","deps":[],"sha256":""#,
        "2222222222222222222222222222222222222222222222222222222222222222",
        r#""}"#,
        "\n",
    );

    #[test]
    fn yank_marks_only_that_version() {
        let entries = parse_index(&yank(LINES, "0.1.1").unwrap()).unwrap();
        let yanked: Vec<_> =
            entries.iter().map(|entry| (entry.vers.to_string(), entry.yanked)).collect();
        assert_eq!(yanked, [("0.1.0".to_owned(), false), ("0.1.1".to_owned(), true)]);
    }

    #[test]
    fn yank_of_a_missing_version_fails() {
        assert!(yank(LINES, "0.2.0").is_err());
    }
}
