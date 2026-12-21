//! Follows the Artifactory section of the registry hosting documentation
//! against a real Artifactory OSS in Docker: a generic repository that holds
//! the index and the archives, `fracht publish` and `fracht yank` writing it,
//! every kind of credentials, refusals, checksums and redirects; then the same
//! through a reverse proxy with HTTPS, and publishes that race each other.

mod proxy;
mod race;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::scenario::{
    Container, Fracht, Scenario, after_yank, bump_base, consume_greeter, expect_status, has,
    make_greeter, output, registry_toml, set_version, stdout_of, write,
};
use crate::shell::{self, Result};

const IMAGE: &str = "releases-docker.jfrog.io/jfrog/artifactory-oss:7.161.26";
const ADMIN: &str = "admin:password";
const REPOSITORY: &str = "fracht-generic";
/// An empty file here makes Access write an admin token to [`ADMIN_TOKEN_FILE`]
/// at startup; the REST API of Artifactory OSS cannot make one with a password.
const BOOTSTRAP_KEYS: &str = "/var/opt/jfrog/artifactory/bootstrap/etc/access/keys";
const ADMIN_TOKEN_FILE: &str = "/var/opt/jfrog/artifactory/etc/access/keys/token.json";

const ADMIN_TOKEN_WAIT: Duration = Duration::from_secs(180);

static ARTIFACTORY: Scenario = Scenario { name: "artifactory", host: "Artifactory" };

pub fn run() -> Result<()> {
    ARTIFACTORY.run(&["curl", "c++"], |scratch, program| {
        let started = Instant::now();
        let network = Network::create()?;
        let artifactory = Artifactory::start(&network)?;
        let ready = started.elapsed().as_secs();
        let all = || -> Result<()> {
            scenario(&artifactory, scratch, program)?;
            race::scenario(&artifactory, scratch, program)?;
            let proxy = proxy::Proxy::start(&network, &artifactory, scratch)?;
            proxy::scenario(&artifactory, &proxy, scratch, program)
        };
        all().inspect_err(|_| artifactory.container.show_log())?;
        Ok(format!(", {ready} s of them until Artifactory was ready"))
    })
}

fn step(what: &str) {
    ARTIFACTORY.step(what);
}

/// Prints what fracht said when it refused, so that the log shows the message itself.
fn quote(said: &str) {
    for line in said.lines().filter(|line| !line.trim().is_empty()) {
        println!("artifactory:   | {line}");
    }
}

fn scenario(artifactory: &Artifactory, scratch: &Path, program: &Path) -> Result<()> {
    let repository = artifactory.repository_url();
    let index = format!("{repository}index/");
    let base = scratch.join("base");

    step("the repository REST API is for Artifactory Pro; patching the configuration works");
    let refused = artifactory.call(
        Auth::Admin,
        &["--request", "PUT", "--header", "Content-Type: application/json"],
        &["--data", r#"{"rclass":"local","packageType":"generic"}"#],
        &artifactory.api("api/repositories/pro-only"),
    )?;
    refused.expect(400, "creating a repository through the REST API")?;
    has(&refused.body, "available only in Artifactory Pro")?;
    artifactory.configure(&format!("localRepositories:\n  {REPOSITORY}:\n    type: generic\n"))?;
    has(
        &artifactory.call(Auth::Admin, &[], &[], &artifactory.api("api/repositories"))?.body,
        &format!("\"key\" : \"{REPOSITORY}\""),
    )?;

    step("config.json uploaded with curl; anonymous requests get 401");
    let config = scratch.join("config.json");
    write(&config, "{\"dl\": \"../archives/{name}/{version}/{name}-{version}.fracht\"}\n")?;
    artifactory
        .upload(Auth::Admin, &config, &format!("{index}config.json"))?
        .expect(201, "an upload")?;
    for url in [format!("{index}config.json"), format!("{index}no/such/file")] {
        artifactory.call(Auth::None, &[], &[], &url)?.expect(401, "an anonymous request")?;
    }

    let home = scratch.join("home");
    let fracht = Fracht::new(program, &home);
    write(&home.join("config.toml"), &registry_toml(&index, "bearer"))?;
    write(
        &home.join("credentials.toml"),
        &format!("[registries.default]\ntoken = \"{}\"\n", artifactory.publisher_token),
    )?;

    step("`fracht publish` writes base 0.1.0, archive and index file, with an access token");
    fracht.ok(scratch, &["new", "base", "--lib", "--vcs", "none"])?;
    fracht.ok(&base, &["publish"])?.stderr_has("Published base 0.1.0 to registry `default`")?;
    let base_index = format!("{index}ba/se/base");
    let line =
        artifactory.call(Auth::Admin, &[], &[], &base_index)?.expect(200, "the index file")?;
    has(
        &line,
        "{\"name\":\"base\",\"vers\":\"0.1.0\",\"cxx-std\":\"17\",\"deps\":[],\"sha256\":\"",
    )?;
    let archive_url = format!("{repository}archives/base/0.1.0/base-0.1.0.fracht");
    let head = artifactory.call(Auth::Admin, &["--head"], &[], &archive_url)?;
    head.expect(200, "HEAD of an archive")?;
    has(&head.body.to_ascii_lowercase(), &format!("x-checksum-sha256: {}", sha256_of(&line)?))?;

    step(
        "greeter 0.1.0 depends on base and is published the same way; a second publish is refused",
    );
    let greeter = make_greeter(&fracht, scratch)?;
    fracht.ok(&greeter, &["publish"])?.stderr_has("Published greeter 0.1.0")?;
    fracht.fails(
        &greeter,
        &["publish"],
        &["refused greeter 0.1.0 (409): this version is already published"],
    )?;

    step("base 0.1.1 published with user and password, to an index URL without a trailing slash");
    let basic = Fracht::new(program, &scratch.join("basic-home"));
    write(&basic.home.join("config.toml"), &registry_toml(index.trim_end_matches('/'), "basic"))?;
    write(
        &basic.home.join("credentials.toml"),
        "[registries.default]\nusername = \"admin\"\npassword = \"password\"\n",
    )?;
    bump_base(&base)?;
    basic.ok(&base, &["publish"])?.stderr_has("Published base 0.1.1")?;

    step("an application resolves, fetches, builds, runs and tests with a read-only token");
    let reader = Fracht::new(program, &scratch.join("reader-home"));
    write(&reader.home.join("config.toml"), &registry_toml(&index, "bearer"))?;
    let reader = reader.with_token(&artifactory.reader_token);
    let app = consume_greeter(&reader, scratch)?;
    reader.ok(&app, &["clean"])?;
    reader.ok(&app, &["run", "--offline"])?.stdout_has("Hello from base 0.1.1! via greeter")?;

    step("a read-only token cannot publish; a token without permissions cannot read");
    set_version(&base, "0.1.1", "0.1.2")?;
    reader.fails(
        &base,
        &["publish"],
        &[
            "refused base 0.1.2 (403): User token:reader is not permitted to deploy",
            "were sent but not accepted",
        ],
    )?;
    let tokenless = Fracht::new(program, &scratch.join("tokenless-home"));
    write(&tokenless.home.join("config.toml"), &registry_toml(&index, "bearer"))?;
    tokenless.with_token(&artifactory.outsider_token).fails(
        &app,
        &["update"],
        &[
            &format!(
                "{index}gr/ee/greeter: the server answered 403: Download request for repo:path"
            ),
            "were sent but not accepted",
        ],
    )?;
    for url in [base_index.clone(), format!("{index}no/such/file")] {
        artifactory
            .call(Auth::Bearer(&artifactory.outsider_token), &[], &[], &url)?
            .expect(403, "a token without permissions, for a file that exists or not")?;
    }
    artifactory
        .call(Auth::Bearer(&artifactory.reader_token), &[], &[], &format!("{index}no/such/file"))?
        .expect(404, "a reader asking for a missing file")?;

    step("API keys are gone; the X-JFrog-Art-Api header takes an access token, and yanks");
    let api_key = artifactory.call(
        Auth::Admin,
        &["--request", "POST"],
        &[],
        &artifactory.api("api/security/apiKey"),
    )?;
    has(&api_key.body, "API Key generation is deprecated")?;
    let header = Fracht::new(program, &scratch.join("header-home"));
    write(&header.home.join("config.toml"), &registry_toml(&index, "header:X-JFrog-Art-Api"))?;
    let header = header.with_token(&artifactory.publisher_token);
    header.ok(scratch, &["yank", "0.1.1", "--package", "base"])?.stderr_has("Yanked base 0.1.1")?;
    let lines =
        artifactory.call(Auth::Admin, &[], &[], &base_index)?.expect(200, "the index file")?;
    has(&lines, "\"vers\":\"0.1.1\",\"cxx-std\":\"17\",\"deps\":[],\"sha256\"")?;
    has(&lines, "\"yanked\":true")?;
    after_yank(&reader, scratch, &app)?;
    header.ok(scratch, &["yank", "0.1.1", "--package", "base", "--undo"])?;
    has(
        &artifactory.call(Auth::Admin, &[], &[], &base_index)?.body,
        "\"vers\":\"0.1.1\",\"cxx-std\":\"17\",\"deps\":[],\"sha256\"",
    )?;

    step("a version with build metadata: `+` stays literal in the archive's URL");
    set_version(&base, "0.1.2", "0.2.0+build.7")?;
    fracht.ok(&base, &["publish"])?.stderr_has("Published base 0.2.0+build.7")?;
    for plus in ["+", "%2B"] {
        let url =
            format!("{repository}archives/base/0.2.0{plus}build.7/base-0.2.0{plus}build.7.fracht");
        artifactory.call(Auth::Admin, &["--head"], &[], &url)?.expect(200, "HEAD of an archive")?;
    }
    reader.ok(scratch, &["new", "metadata", "--vcs", "none"])?;
    let metadata = scratch.join("metadata");
    reader.ok(&metadata, &["add", "base@0.2"])?;
    reader.ok(&metadata, &["fetch"])?;
    has(&fs::read_to_string(metadata.join("Fracht.lock"))?, "version = \"0.2.0+build.7\"")?;

    step("refusals: no auth, no token, a wrong token, a wrong password");
    let anonymous = Fracht::new(program, &scratch.join("anonymous-home"));
    write(
        &anonymous.home.join("config.toml"),
        &format!("[registries.default]\nindex = \"{index}\"\n"),
    )?;
    anonymous.fails(
        &app,
        &["update"],
        &[
            "the server answered 401: Authentication is required",
            "no credentials were sent: registry `default` has no `auth` in config.toml",
        ],
    )?;
    tokenless.fails(
        &app,
        &["update"],
        &["the server answered 401", "uses bearer authentication, but no token is known for it"],
    )?;
    tokenless.with_token("wrong").fails(
        &app,
        &["update"],
        &["the server answered 401", "were sent but not accepted"],
    )?;
    write(
        &basic.home.join("credentials.toml"),
        "[registries.default]\nusername = \"admin\"\npassword = \"wrong\"\n",
    )?;
    basic.fails(&app, &["update"], &["the server answered 401", "were sent but not accepted"])?;

    step("Artifactory replaces an archive on PUT; the checksum in the index catches it");
    let original = scratch.join("original.fracht");
    shell::run_quiet(
        Command::new("curl")
            .args(["--silent", "--fail", "--user", ADMIN, "--output"])
            .arg(&original)
            .arg(&archive_url),
    )?;
    let junk = scratch.join("junk.fracht");
    write(&junk, "not an archive\n")?;
    artifactory.upload(Auth::Admin, &junk, &archive_url)?.expect(201, "replacing an archive")?;
    let fresh = Fracht::new(program, &scratch.join("fresh-home"));
    write(&fresh.home.join("config.toml"), &registry_toml(&index, "bearer"))?;
    let fresh = fresh.with_token(&artifactory.reader_token);
    fresh.fails(
        &app,
        &["fetch"],
        &["base 0.1.0 from registry `default` has the checksum", "the archive was replaced"],
    )?;
    artifactory.upload(Auth::Admin, &original, &archive_url)?.expect(201, "an upload")?;
    fresh.ok(&app, &["fetch"])?;

    step("a redirect to Artifactory's base URL on another origin gets no credentials");
    let port = artifactory.port;
    artifactory.configure(&format!("urlBase: http://localhost:{port}\n"))?;
    let folder = format!("{repository}archives/base/0.1.0");
    let moved = artifactory.call(Auth::Admin, &[], &[], &folder)?;
    moved.expect(302, "a folder URL without a trailing slash")?;
    has(&moved.redirect, &format!("http://localhost:{port}/artifactory/"))?;
    let redirected = format!("{repository}redirected/");
    let folder_dl = format!("{repository}archives/{{name}}/{{version}}");
    write(&config, &format!("{{\"dl\": \"{folder_dl}\"}}\n"))?;
    artifactory
        .upload(Auth::Admin, &config, &format!("{redirected}config.json"))?
        .expect(201, "an upload")?;
    write(&scratch.join("base-index"), &lines)?;
    artifactory
        .upload(Auth::Admin, &scratch.join("base-index"), &format!("{redirected}ba/se/base"))?
        .expect(201, "an upload")?;
    let elsewhere = Fracht::new(program, &scratch.join("redirected-home"));
    write(&elsewhere.home.join("config.toml"), &registry_toml(&redirected, "bearer"))?;
    elsewhere.ok(scratch, &["new", "direct", "--vcs", "none"])?;
    let direct = scratch.join("direct");
    let manifest = fs::read_to_string(direct.join("Fracht.toml"))?;
    write(
        &direct.join("Fracht.toml"),
        &manifest.replace("[dependencies]\n", "[dependencies]\nbase = \"0.1.0\"\n"),
    )?;
    elsewhere.with_token(&artifactory.reader_token).fails(
        &direct,
        &["fetch"],
        &[
            &format!(
                "http://localhost:{port}/artifactory/{REPOSITORY}/archives/base/0.1.0/: the server answered 401"
            ),
            &format!(
                "the credentials of registry `default` are sent only to {}, where its index is",
                artifactory.url
            ),
        ],
    )?;
    Ok(())
}

/// The `sha256` of the first line of an index file.
fn sha256_of(index_line: &str) -> Result<String> {
    let entry: serde_json::Value = serde_json::from_str(index_line.lines().next().unwrap_or(""))?;
    entry["sha256"].as_str().map(str::to_owned).ok_or_else(|| "no sha256 in the index".into())
}

#[derive(Clone, Copy)]
enum Auth<'a> {
    None,
    Admin,
    Bearer(&'a str),
}

struct Answer {
    status: u16,
    body: String,
    redirect: String,
}

impl Answer {
    fn expect(&self, status: u16, what: &str) -> Result<String> {
        expect_status("Artifactory", self.status, status, what)
            .map_err(|error| format!("{error}\n{}", self.body))?;
        Ok(self.body.clone())
    }
}

struct Artifactory {
    container: Container,
    port: u16,
    url: String,
    /// Can deploy, overwrite and delete: an access token of the user `admin`.
    publisher_token: String,
    /// A token of the group `readers`, which may read every repository.
    reader_token: String,
    /// A token of a group that has no permissions.
    outsider_token: String,
}

impl Artifactory {
    fn start(network: &Network) -> Result<Artifactory> {
        let name = ARTIFACTORY.run_name();
        step(&format!("starting {IMAGE} as container {name}"));
        let entrypoint = format!(
            "mkdir -p {BOOTSTRAP_KEYS} && touch {BOOTSTRAP_KEYS}/generate.token.json \
             && exec /usr/local/bin/fips-entrypoint.sh /entrypoint-artifactory.sh"
        );
        // Docker picks the host port: one that we found free could be taken
        // again by the time Docker binds it.
        let container = Container::start(&ARTIFACTORY, name, |run| {
            run.args(["--network", &network.name, "--publish", "127.0.0.1::8082"])
                // The embedded Derby; since 7.84.7, anything but PostgreSQL needs this switch.
                .args(["--env", "JF_SHARED_DATABASE_ALLOWNONPOSTGRESQL=true"])
                .args(["--entrypoint", "sh", IMAGE, "-c", &entrypoint]);
        })?;
        let port = container.published_port("8082/tcp")?;
        let mut artifactory = Artifactory {
            container,
            port,
            url: format!("http://127.0.0.1:{port}"),
            publisher_token: String::new(),
            reader_token: String::new(),
            outsider_token: String::new(),
        };
        step(&format!("Artifactory answers on {}", artifactory.url));

        step("waiting for Artifactory to start, which takes minutes");
        // Artifactory deletes the token file a minute after writing it, which
        // can be before it answers; read it as soon as it is there.
        let admin_token = artifactory.admin_token()?;
        artifactory.wait_until_up()?;
        artifactory.publisher_token =
            artifactory.token(&admin_token, "admin", "applied-permissions/user")?;
        artifactory.reader_token =
            artifactory.token(&admin_token, "reader", "applied-permissions/groups:readers")?;
        artifactory.outsider_token =
            artifactory.token(&admin_token, "outsider", "applied-permissions/groups:outsiders")?;
        Ok(artifactory)
    }

    fn wait_until_up(&self) -> Result<()> {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(900) {
            let ping = output(Command::new("curl").args([
                "--silent",
                "--fail",
                "--output",
                "/dev/null",
                "--max-time",
                "10",
                &self.api("api/system/ping"),
            ]))?;
            if ping.status.success() {
                return Ok(());
            }
            let running = stdout_of(Command::new("docker").args([
                "inspect",
                "--format",
                "{{.State.Running}}",
                &self.container.name,
            ]))?;
            if running.trim() != "true" {
                return Err(
                    format!("container {} stopped while starting", self.container.name).into()
                );
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        Err("Artifactory did not start within 15 minutes".into())
    }

    fn admin_token(&self) -> Result<String> {
        let started = Instant::now();
        let mut last_length = None;
        while started.elapsed() < ADMIN_TOKEN_WAIT {
            let read = output(Command::new("docker").args([
                "exec",
                &self.container.name,
                "cat",
                ADMIN_TOKEN_FILE,
            ]))?;
            if read.status.success() {
                last_length = Some(read.stdout.len());
                if let Some(token) = usable_token(&read.stdout) {
                    return Ok(token);
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        let seen = match last_length {
            Some(length) => format!("the last read found {length} bytes that are no token yet"),
            None => "the file never existed".to_owned(),
        };
        Err(format!(
            "Artifactory wrote no usable admin token to {ADMIN_TOKEN_FILE} within {} seconds; {seen}",
            ADMIN_TOKEN_WAIT.as_secs()
        )
        .into())
    }

    fn token(&self, admin_token: &str, user: &str, scope: &str) -> Result<String> {
        let answer = self.call(
            Auth::Bearer(admin_token),
            &["--request", "POST"],
            &[
                "--data",
                &format!("username={user}"),
                "--data-urlencode",
                &format!("scope={scope}"),
                "--data",
                "expires_in=0",
            ],
            &format!("{}/access/api/v1/tokens", self.url),
        )?;
        let body = answer.expect(200, "a token request")?;
        let json: serde_json::Value = serde_json::from_str(&body)?;
        json["access_token"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("no access_token in {body}").into())
    }

    /// Merges YAML into the configuration, as `PATCH /api/system/configuration` does.
    fn configure(&self, yaml: &str) -> Result<()> {
        let answer = self.call(
            Auth::Admin,
            &["--request", "PATCH", "--header", "Content-Type: application/yaml"],
            &["--data-binary", yaml],
            &self.api("api/system/configuration"),
        )?;
        has(&answer.expect(200, "a configuration patch")?, "merged successfully")
    }

    fn api(&self, path: &str) -> String {
        format!("{}/artifactory/{path}", self.url)
    }

    /// The index file of a package, or an empty text if there is none.
    fn index_of(&self, index: &str, name: &str) -> Result<String> {
        let path = fracht_core::index::index_path(&name.parse()?);
        let answer = self.call(Auth::Admin, &[], &[], &format!("{index}{path}"))?;
        Ok(if answer.status == 200 { answer.body } else { String::new() })
    }

    fn repository_url(&self) -> String {
        self.api(&format!("{REPOSITORY}/"))
    }

    fn upload(&self, auth: Auth<'_>, file: &Path, url: &str) -> Result<Answer> {
        let file = file.to_string_lossy();
        self.call(auth, &["--upload-file", &file], &[], url)
    }

    fn call(&self, auth: Auth<'_>, options: &[&str], data: &[&str], url: &str) -> Result<Answer> {
        let mut curl = Command::new("curl");
        curl.args(["--silent", "--show-error", "--write-out", "\n%{http_code} %{redirect_url}"]);
        match auth {
            Auth::None => {}
            Auth::Admin => {
                curl.args(["--user", ADMIN]);
            }
            Auth::Bearer(token) => {
                curl.args(["--header", &format!("Authorization: Bearer {token}")]);
            }
        }
        let written = stdout_of(curl.args(options).args(data).arg(url))?;
        let (body, last) = written.rsplit_once('\n').unwrap_or(("", &written));
        let (status, redirect) = last.split_once(' ').unwrap_or((last, ""));
        Ok(Answer { status: status.parse()?, body: body.to_owned(), redirect: redirect.to_owned() })
    }
}

/// A Docker network for Artifactory and the proxy in front of it, removed
/// when this value goes away; declare it first, so it goes last.
struct Network {
    name: String,
}

impl Network {
    fn create() -> Result<Network> {
        let name = ARTIFACTORY.run_name();
        shell::run_quiet(Command::new("docker").args(["network", "create", &name]))?;
        Ok(Network { name })
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        let removed = output(Command::new("docker").args(["network", "rm", &self.name]));
        if !removed.is_ok_and(|result| result.status.success()) {
            eprintln!(
                "artifactory: could not remove network {}; run `docker network rm {0}`",
                self.name
            );
        }
    }
}

/// The token in the content of `token.json`, or nothing while Artifactory has
/// created the file but not written all of it.
fn usable_token(content: &[u8]) -> Option<String> {
    let file: serde_json::Value = serde_json::from_slice(content).ok()?;
    file["token"].as_str().filter(|token| !token.is_empty()).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::usable_token;

    #[test]
    fn nothing_yet_is_no_token() {
        assert_eq!(usable_token(b""), None);
        assert_eq!(usable_token(b" \n\t"), None);
    }

    #[test]
    fn a_cut_off_file_is_no_token() {
        assert_eq!(usable_token(br#"{"token":"abc"#), None);
        assert_eq!(usable_token(b"{"), None);
    }

    #[test]
    fn a_file_without_the_field_is_no_token() {
        assert_eq!(usable_token(b"{}"), None);
        assert_eq!(usable_token(br#"{"token":""}"#), None);
        assert_eq!(usable_token(br#"{"token":7}"#), None);
    }

    #[test]
    fn a_complete_file_gives_its_token() {
        assert_eq!(usable_token(br#"{"token": "abc"}"#), Some("abc".to_owned()));
    }
}
