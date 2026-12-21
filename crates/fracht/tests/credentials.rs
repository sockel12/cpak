//! Where registry credentials go: only to an origin the user named for the
//! registry, never to a mirror or a host that a project's settings choose.

use fracht_testkit::{FileHost, Flavor, HostRules, Project, fakecc, package, registry};

const TOKEN: &str = "s3cret-company-token";
const BEARER: &str = "Bearer s3cret-company-token";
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
fn authorizations(host: &FileHost) -> Vec<Option<String>> {
    let requests = host.requests();
    assert!(!requests.is_empty(), "{} saw no request", host.url());
    requests.into_iter().map(|request| request.authorization).collect()
}

#[track_caller]
fn never_authorized(host: &FileHost) {
    let requests = host.requests();
    assert!(requests.iter().all(|request| request.authorization.is_none()), "{requests:?}");
}

#[test]
fn a_project_that_repoints_a_registry_does_not_get_the_token() {
    let p = app();
    let (company, elsewhere) = company_and_elsewhere(&p, private());
    p.write_home("config.toml", &bearer_registry(company.url()));
    p.write_home("credentials.toml", &token_file(""));
    p.write(PROJECT_SETTINGS, &bearer_registry(elsewhere.url()));

    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("└── secretlib 1.0.0 (company)")
        .stderr_has(&format!(
            "warning: the credentials of registry `company` are not sent to {}, where [..]/project/.fracht/config.toml points it; \
             they are bound to {} by [..]/home/.fracht/config.toml",
            elsewhere.url(),
            company.url()
        ))
        .stderr_has(&format!(
            "  if that host may have them, add `index = \"{}/\"` under [registries.company] in [..]/home/.fracht/credentials.toml, \
             or set FRACHT_REGISTRY_COMPANY_INDEX to that URL",
            elsewhere.url()
        ));
    never_authorized(&elsewhere);
    assert!(company.requests().is_empty());

    // The user decides that this host may have the token after all.
    p.write_home("credentials.toml", &token_file(&format!("index = \"{}/\"\n", elsewhere.url())));
    p.fracht("update").assert().success().stderr_lacks("warning");
    assert!(authorizations(&elsewhere).contains(&Some(BEARER.to_owned())));
}

#[test]
fn a_registry_defined_by_the_project_needs_the_user_to_name_its_index_once() {
    let p = app();
    let (company, _) = company_and_elsewhere(&p, private());
    p.write_home("credentials.toml", &token_file(""));
    p.write(PROJECT_SETTINGS, &bearer_registry(company.url()));

    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has(&format!(
            "warning: the credentials of registry `company` are not sent to {}, where [..]/project/.fracht/config.toml points it; \
             they are not bound to any host",
            company.url()
        ))
        .stderr_has(&format!("error: [..]registry `company` has no config.json at {}/", company.url()))
        .stderr_has("[..]a private registry can also look empty to requests without credentials[..]")
        .stderr_has(&format!(
            "  if that host may have them, add `index = \"{}/\"` under [registries.company] in [..]",
            company.url()
        ));
    never_authorized(&company);

    p.write_home("credentials.toml", &token_file(&format!("index = \"{}/\"\n", company.url())));
    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("└── secretlib 1.0.0 (company)")
        .stderr_lacks("warning");
    assert!(authorizations(&company).iter().any(|auth| auth.as_deref() == Some(BEARER)));
}

#[test]
fn a_user_registry_keeps_working_and_a_project_on_the_same_origin_gets_the_token() {
    let p = app();
    let (company, _) = company_and_elsewhere(&p, private());
    p.write_home("config.toml", &bearer_registry(company.url()));
    p.write_home("credentials.toml", &token_file(""));
    p.fracht("tree").assert().success().stderr_lacks("warning");

    let other_path =
        format!("[registries.company]\nindex = \"{}/./\"\nauth = \"bearer\"\n", company.url());
    p.write(PROJECT_SETTINGS, &other_path);
    p.fracht("update").assert().success().stderr_lacks("warning");
    assert!(authorizations(&company).iter().all(|auth| auth.as_deref() == Some(BEARER)));
}

#[test]
fn in_ci_the_token_and_the_index_come_from_the_environment() {
    let p = app();
    let (company, elsewhere) = company_and_elsewhere(&p, private());
    p.write(PROJECT_SETTINGS, &bearer_registry(company.url()));
    let ci = |index: &str| {
        p.fracht("tree")
            .env("FRACHT_REGISTRY_COMPANY_TOKEN", TOKEN)
            .env("FRACHT_REGISTRY_COMPANY_INDEX", index)
            .assert()
    };

    ci("").failure().stderr_has("[..]they are not bound to any host");
    ci(&format!("{}/", elsewhere.url())).failure().stderr_has(&format!(
        "[..]they are bound to {} by FRACHT_REGISTRY_COMPANY_INDEX",
        elsewhere.url()
    ));
    never_authorized(&company);
    assert!(elsewhere.requests().is_empty());

    ci(&format!("{}/", company.url())).success().stdout_has("└── secretlib 1.0.0 (company)");
    assert!(authorizations(&company).iter().any(|auth| auth.as_deref() == Some(BEARER)));
}

#[test]
fn publish_and_yank_follow_the_same_rule() {
    let lib = package("mylib").build();
    let hosted = lib.root().with_file_name("host");
    let rules = HostRules { flavor: Flavor::Artifactory, ..private() };
    let host = FileHost::start(&hosted, rules);
    host.write("index/config.json", r#"{"dl": "archives/{name}-{version}.fracht"}"#);
    let settings =
        format!("[registries.company]\nindex = \"{}/index/\"\nauth = \"bearer\"\n", host.url());
    lib.write(PROJECT_SETTINGS, &settings);
    lib.write_home("credentials.toml", &token_file(""));

    lib.fracht("publish --registry company")
        .assert()
        .failure()
        .stderr_has(&format!(
            "error: registry `company`: {}/index/config.json: the server answered 401: Authentication is required",
            host.url()
        ))
        .stderr_has(&format!(
            "  the credentials of registry `company` are not sent to {}, where [..]/.fracht/config.toml points it; \
             they are not bound to any host",
            host.url()
        ));
    never_authorized(&host);
    assert!(host.requests().iter().all(|request| request.method == "GET"));

    let bound = format!("index = \"{}/index/\"\n", host.url());
    lib.write_home("credentials.toml", &token_file(&bound));
    lib.fracht("publish --registry company").assert().success();
    lib.fracht("yank 0.1.0 --registry company").assert().success();
    assert!(host.read("index/my/li/mylib").unwrap().contains("\"yanked\":true"));
    let puts: Vec<_> =
        host.requests().into_iter().filter(|request| request.method == "PUT").collect();
    // Publishing claims the version, uploads the archive and completes the line; yanking writes once.
    assert_eq!(puts.len(), 4, "{puts:?}");
    assert!(puts.iter().all(|request| request.authorization.as_deref() == Some(BEARER)));
}

/// A host that anyone may read and write still gets no publish from
/// credentials that are withheld: fracht stops before its claim of the version.
#[test]
fn withheld_credentials_stop_a_publish_before_it_writes() {
    let lib = package("mylib").build();
    let hosted = lib.root().with_file_name("host");
    let rules = HostRules { writable: Some("/index/".to_owned()), ..HostRules::default() };
    let host = FileHost::start(&hosted, rules);
    host.write("index/config.json", r#"{"dl": "archives/{name}-{version}.fracht"}"#);
    let settings =
        format!("[registries.company]\nindex = \"{}/index/\"\nauth = \"bearer\"\n", host.url());
    lib.write(PROJECT_SETTINGS, &settings);
    lib.write_home("credentials.toml", &token_file(""));

    lib.fracht("publish --registry company").assert().failure().stderr_has(&format!(
        "[..]the credentials of registry `company` are not sent to {}, where [..]",
        host.url()
    ));
    assert!(host.requests().iter().all(|request| request.method == "GET"), "{:?}", host.requests());
    assert!(host.read("index/my/li/mylib").is_none());
    never_authorized(&host);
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

/// A cloned project could otherwise send every request, the token included,
/// through a proxy of its choosing, and have a certificate of its own trusted.
#[test]
fn a_project_cannot_choose_the_proxy_or_the_certificate_authorities() {
    let p = app();
    let (company, _) = company_and_elsewhere(&p, private());
    p.write_home("config.toml", &bearer_registry(company.url()));
    p.write_home("credentials.toml", &token_file(""));
    p.write(
        PROJECT_SETTINGS,
        "[http]\nproxy = \"http://127.0.0.1:9\"\nca-bundle = \"evil-ca.pem\"\ntimeout-seconds = 60\n",
    );

    p.fracht("tree")
        .assert()
        .success()
        .stdout_has("└── secretlib 1.0.0 (company)")
        .stderr_has(
            "warning: [..]/project/.fracht/config.toml: `proxy` under [http] is ignored; \
             a package's settings cannot choose it, since requests that carry your credentials depend on it",
        )
        .stderr_has(
            "  set it under [http] in [..]/home/.fracht/config.toml, or set HTTPS_PROXY or HTTP_PROXY",
        )
        .stderr_has("warning: [..]/project/.fracht/config.toml: `ca-bundle` under [http] is ignored; [..]")
        .stderr_has("  set it under [http] in [..]/home/.fracht/config.toml, or set SSL_CERT_FILE")
        .stderr_lacks("`timeout-seconds`");
    assert!(authorizations(&company).iter().all(|auth| auth.as_deref() == Some(BEARER)));
}

#[test]
fn a_relative_ca_bundle_is_found_next_to_the_settings_that_name_it() {
    let p = app();
    p.write_home("config.toml", "[http]\nca-bundle = \"company-ca.pem\"\n");
    p.write_home("company-ca.pem", "no certificate here\n");
    p.fracht("tree")
        .assert()
        .failure()
        .stderr_has("error: cannot use the certificate bundle [..]/home/.fracht/company-ca.pem: it contains no certificate");
}
