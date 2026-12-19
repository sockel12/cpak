//! Where registry credentials go: never to a mirror on another host, and
//! never into what fracht prints.

use fracht_testkit::{FileHost, Flavor, HostRules, Project, fakecc, package, registry};

const TOKEN: &str = "s3cret-company-token";
const PROJECT_SETTINGS: &str = ".fracht/config.toml";

fn app() -> Project {
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\ncxx-std = \"17\"\n\n\
                    [dependencies]\nsecretlib = { version = \"1\", registry = \"company\" }\n";
    package("app").file("Fracht.toml", manifest).build()
}

fn private() -> HostRules {
    HostRules { private_token: Some(TOKEN.to_owned()), ..HostRules::default() }
}

/// Two hosts over one registry holding `secretlib`: the company's, which
/// needs the token, and one that serves anyone.
fn company_and_elsewhere(p: &Project, company_rules: HostRules) -> (FileHost, FileHost) {
    let reg = registry().package("secretlib", "1.0.0").publish(p);
    p.write_home("config.toml", "");
    (FileHost::start(reg.dir(), company_rules), FileHost::start(reg.dir(), HostRules::default()))
}

fn bearer_registry(url: &str) -> String {
    format!("[registries.company]\nindex = \"{url}/\"\nauth = \"bearer\"\n")
}

fn token_file(extra: &str) -> String {
    format!("[registries.company]\ntoken = \"{TOKEN}\"\n{extra}")
}

#[track_caller]
fn never_authorized(host: &FileHost) {
    let requests = host.requests();
    assert!(requests.iter().all(|request| request.authorization.is_none()), "{requests:?}");
}

#[test]
fn a_mirror_on_another_host_gets_no_credentials_and_errors_name_it() {
    let p = app();
    let (company, _) = company_and_elsewhere(&p, private());
    let mirror_dir = p.root().with_file_name("mirror");
    let mirror = FileHost::start(&mirror_dir, private());
    let registry = bearer_registry(company.url());
    let mirrors = format!("[mirrors]\n\"{}/\" = \"{}/\"\n", company.url(), mirror.url());
    p.write_home("config.toml", &format!("{registry}{mirrors}"));
    p.write_home("credentials.toml", &token_file(""));

    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: [..]registry `company` has no config.json at {}/ (the mirror of {}/)",
            mirror.url(),
            company.url()
        ))
        .stderr_has("[..]credentials are not sent to mirrors on other hosts")
        .stderr_has("  to use a mirror of a private registry, configure the mirror as the registry's `index`");
    never_authorized(&mirror);
    assert!(company.requests().is_empty());

    // The same through a mirror in the project's settings.
    let artifactory =
        FileHost::start(&mirror_dir, HostRules { flavor: Flavor::Artifactory, ..private() });
    p.write_home("config.toml", &registry);
    p.write(
        PROJECT_SETTINGS,
        &format!("[mirrors]\n\"{}/\" = \"{}/\"\n", company.url(), artifactory.url()),
    );
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: [..]registry `company`: {}/se/cr/secretlib: the server answered 401: Authentication is required",
            artifactory.url()
        ))
        .stderr_has(&format!(
            "  the credentials of registry `company` are sent only to {}, where its index is, and not to mirrors on other hosts",
            company.url()
        ));
    never_authorized(&artifactory);
    assert!(company.requests().is_empty());
}

#[test]
fn a_typo_in_credentials_toml_does_not_show_the_secret() {
    let p = app();
    p.write_home("credentials.toml", &token_file("tokn = \"SECOND-SECRET\"\n"));
    p.fracht("build")
        .assert()
        .failure()
        .stderr_has(
            "error: [..]/home/.fracht/credentials.toml: line 3, column 1: unknown field `tokn`, expected one of [..]",
        )
        .stderr_has("  the line is not shown because the file holds secrets")
        .stderr_lacks(TOKEN)
        .stderr_lacks("SECOND-SECRET");
    p.write_home("credentials.toml", "[registries.company]\ntoken = 4242424242\n");
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: [..]credentials.toml: line 2, column 9: invalid type: integer, expected a string")
        .stderr_lacks("4242424242");
}

#[test]
fn tokens_never_appear_in_the_output() {
    const ENV_TOKEN: &str = "env-only-secret-token";
    let p = app();
    let (company, _) = company_and_elsewhere(&p, private());
    p.write_home("config.toml", &bearer_registry(company.url()));
    p.write_home("credentials.toml", &token_file(""));
    let gcc = p.install(fakecc::gcc("13.2.0"));
    for command in ["-v build", "-v tree", "doctor"] {
        p.fracht(command)
            .toolchain(&gcc)
            .assert()
            .success()
            .stdout_lacks(TOKEN)
            .stderr_lacks(TOKEN);
    }
    assert!(!p.read("Fracht.lock").contains(TOKEN));
    p.wipe_home();
    p.write_home("config.toml", &bearer_registry(company.url()));
    p.write_home("credentials.toml", &token_file(""));
    for command in ["-v build", "-v tree", "doctor"] {
        p.fracht(command)
            .toolchain(&gcc)
            .env("FRACHT_REGISTRY_COMPANY_TOKEN", ENV_TOKEN)
            .assert()
            .stdout_lacks(TOKEN)
            .stderr_lacks(TOKEN)
            .stdout_lacks(ENV_TOKEN)
            .stderr_lacks(ENV_TOKEN);
    }

    let lib = package("mylib").build();
    let host = FileHost::start(
        &lib.root().with_file_name("host"),
        HostRules { flavor: Flavor::Artifactory, ..private() },
    );
    host.write("index/config.json", r#"{"dl": "archives/{name}-{version}.fracht"}"#);
    lib.write_home(
        "config.toml",
        &format!("[registries.default]\nindex = \"{}/index/\"\nauth = \"bearer\"\n", host.url()),
    );
    lib.write_home("credentials.toml", &format!("[registries.default]\ntoken = \"{TOKEN}-old\"\n"));
    for env in [None, Some(ENV_TOKEN)] {
        let mut publish = lib.fracht("-v publish");
        if let Some(token) = env {
            publish = publish.env("FRACHT_REGISTRY_DEFAULT_TOKEN", token);
        }
        publish
            .assert()
            .failure()
            .stderr_has("[..]the server answered 401[..]")
            .stdout_lacks(TOKEN)
            .stderr_lacks(TOKEN)
            .stdout_lacks(ENV_TOKEN)
            .stderr_lacks(ENV_TOKEN);
    }
}
