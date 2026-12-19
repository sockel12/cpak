//! Registry credentials never show up in what fracht prints.

use fracht_testkit::{FileHost, Flavor, HostRules, Project, fakecc, package, registry};

const TOKEN: &str = "s3cret-company-token";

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
