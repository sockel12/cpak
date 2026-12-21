//! The `fracht-registry` binary: its flags, its token sources and its refusals.
//! Helpers panic on failure, since a panic is how a test reports one.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod support;

use std::fs;
use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::{Child, ChildStderr, Command, Output, Stdio};

use fracht_core::index::{RegistryConfig, parse_index};
use support::{Client, TempDir, package};

const TOKEN_ENV: &str = "FRACHT_REGISTRY_TOKEN";

/// The server program: the one in `FRACHT_TEST_BIN_DIR` when the tests run
/// without cargo, as in a container, and else the one cargo built.
fn program() -> PathBuf {
    match std::env::var_os("FRACHT_TEST_BIN_DIR") {
        Some(dir) => PathBuf::from(dir).join("fracht-registry"),
        None => PathBuf::from(env!("CARGO_BIN_EXE_fracht-registry")),
    }
}

fn binary(dir: &TempDir, args: &[&str]) -> Command {
    let mut command = Command::new(program());
    command.arg("--data").arg(dir.path().join("data")).args(["--listen", "127.0.0.1:0"]);
    command.args(args).env_remove(TOKEN_ENV).stdin(Stdio::null());
    command
}

struct Running {
    child: Child,
    stderr: BufReader<ChildStderr>,
    client: Client,
}

impl Running {
    /// Waits for the line that announces the address the server listens on.
    fn start(mut command: Command) -> Self {
        let mut child = command.stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let mut announcement = String::new();
        stderr.read_line(&mut announcement).unwrap();
        let addr: SocketAddr = announcement
            .split_once(" on ")
            .and_then(|(_, rest)| rest.split_once(" as "))
            .and_then(|(addr, _)| addr.parse().ok())
            .unwrap_or_else(|| panic!("unexpected first line: {announcement:?}"));
        Self { child, stderr, client: Client::new(addr) }
    }

    fn next_line(&mut self) -> String {
        let mut line = String::new();
        self.stderr.read_line(&mut line).unwrap();
        line
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn failure(output: &Output) -> String {
    assert!(!output.status.success());
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn token_from_a_file_authorizes_publishing() {
    let dir = TempDir::new();
    let token_file = dir.path().join("tokens");
    fs::write(&token_file, "first-token\nsecond-token\n").unwrap();
    let args =
        ["--base-url", "https://registry.test/", "--token-file", token_file.to_str().unwrap()];
    let server = Running::start(binary(&dir, &args));
    let client = &server.client;
    let archive = package("demo", "1.0.0", "");
    let target = "/api/v1/packages/demo/1.0.0";

    assert_eq!(client.put(target, Some("third-token"), &archive).status, 401);
    assert_eq!(client.put(target, Some("second-token"), &archive).status, 201);

    let index = client.get("/index/de/mo/demo", None);
    assert_eq!(parse_index(&index.text()).unwrap().len(), 1);
    assert_eq!(client.get("/archives/demo/1.0.0/demo-1.0.0.fracht", None).body, archive);
    assert!(dir.path().join("data/archives/demo/1.0.0/demo-1.0.0.fracht").is_file());

    let config: RegistryConfig =
        serde_json::from_slice(&client.get("/index/config.json", None).body).unwrap();
    assert_eq!(config.api.as_deref(), Some("https://registry.test"));
    assert!(config.dl.starts_with("https://registry.test/archives/"), "{}", config.dl);
}

#[test]
fn token_from_the_environment_authorizes_publishing() {
    let dir = TempDir::new();
    let mut command = binary(&dir, &["--base-url", "http://registry.test"]);
    command.env(TOKEN_ENV, "from-the-environment");
    let server = Running::start(command);

    let archive = package("demo", "1.0.0", "");
    let target = "/api/v1/packages/demo/1.0.0";
    assert_eq!(server.client.put(target, Some("something-else"), &archive).status, 401);
    assert_eq!(server.client.put(target, Some("from-the-environment"), &archive).status, 201);
}

#[test]
fn without_a_token_the_server_reads_but_does_not_publish() {
    let dir = TempDir::new();
    let mut server = Running::start(binary(&dir, &["--base-url", "http://registry.test"]));
    assert!(server.next_line().contains("publishing is disabled"));

    let archive = package("demo", "1.0.0", "");
    for token in [None, Some("anything")] {
        assert_eq!(server.client.put("/api/v1/packages/demo/1.0.0", token, &archive).status, 401);
    }
    assert_eq!(server.client.get("/index/config.json", None).status, 200);
}

#[test]
fn reads_can_be_restricted_from_the_command_line() {
    let dir = TempDir::new();
    let mut command =
        binary(&dir, &["--base-url", "http://registry.test", "--require-token-for-reads"]);
    command.env(TOKEN_ENV, "reader");
    let server = Running::start(command);

    assert_eq!(server.client.get("/index/config.json", None).status, 401);
    assert_eq!(server.client.get("/index/config.json", Some("reader")).status, 200);
}

#[test]
fn internal_failure_is_logged_for_the_operator_and_kept_from_the_client() {
    let dir = TempDir::new();
    let mut command = binary(&dir, &["--base-url", "http://registry.test"]);
    command.env(TOKEN_ENV, "publisher");
    let mut server = Running::start(command);
    let index_file = dir.path().join("data/index/de/mo/demo");
    fs::create_dir_all(index_file.parent().unwrap()).unwrap();
    fs::write(&index_file, "this is not an index line\n").unwrap();

    let archive = package("demo", "1.0.0", "");
    let reply = server.client.put("/api/v1/packages/demo/1.0.0", Some("publisher"), &archive);

    assert_eq!(reply.status, 500);
    assert!(!reply.text().contains("data"), "{}", reply.text());
    let logged = server.next_line();
    assert!(logged.starts_with("error: the index file `"), "{logged}");
    assert!(logged.contains("demo` is damaged"), "{logged}");
}

#[test]
fn settings_that_cannot_work_stop_the_server_from_starting() {
    let dir = TempDir::new();
    let empty = dir.path().join("empty");
    fs::write(&empty, "\n").unwrap();
    let missing = dir.path().join("missing");
    let spaced = dir.path().join("spaced");
    fs::write(&spaced, "two words\n").unwrap();
    let base = ["--base-url", "http://registry.test"];

    for (args, complaint) in [
        (vec!["--require-token-for-reads"], "no token is configured"),
        (vec!["--token-file", empty.to_str().unwrap()], "holds no token"),
        (vec!["--token-file", missing.to_str().unwrap()], "cannot read the token file"),
        (vec!["--token-file", spaced.to_str().unwrap()], "contains a space"),
    ] {
        let output = binary(&dir, &base).args(&args).output().unwrap();
        let stderr = failure(&output);
        assert!(stderr.starts_with("error: "), "{args:?}: {stderr}");
        assert!(stderr.contains(complaint), "{args:?}: {stderr}");
    }

    let output = binary(&dir, &base).env(TOKEN_ENV, "").output().unwrap();
    assert!(failure(&output).contains("the token is empty"));

    let output = binary(&dir, &["--base-url", "registry.test"]).output().unwrap();
    assert!(failure(&output).contains("it must start with `http://` or `https://`"));

    let output = Command::new(program())
        .args(["--data", dir.path().to_str().unwrap(), "--listen", "not-an-address"])
        .args(base)
        .env_remove(TOKEN_ENV)
        .output()
        .unwrap();
    assert!(failure(&output).contains("cannot listen on `not-an-address`"));
}

#[cfg(unix)]
#[test]
fn data_directory_that_other_users_can_write_to_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new();
    let data = dir.path().join("data");
    fs::create_dir(&data).unwrap();
    fs::set_permissions(&data, fs::Permissions::from_mode(0o777)).unwrap();

    let output = binary(&dir, &["--base-url", "http://registry.test"]).output().unwrap();
    assert_eq!(
        failure(&output),
        format!(
            "error: other users can write to `{0}` (mode 777), so they could change what the \
             registry serves; take that away with `chmod go-w {0}`\n",
            data.display()
        )
    );
}

#[test]
fn second_server_on_the_same_data_directory_does_not_start() {
    let dir = TempDir::new();
    let first = Running::start(binary(&dir, &["--base-url", "http://registry.test"]));

    let output = binary(&dir, &["--base-url", "http://registry.test"]).output().unwrap();
    assert_eq!(
        failure(&output),
        format!(
            "error: the data directory `{}` is in use by another registry server (process {}); \
             stop it, or give this one a directory of its own\n",
            dir.path().join("data").display(),
            first.child.id()
        )
    );
    assert_eq!(first.client.get("/index/config.json", None).status, 200);
}
