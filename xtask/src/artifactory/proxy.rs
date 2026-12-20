//! Artifactory behind nginx with HTTPS, as JFrog describes a reverse proxy:
//! a certificate from a certificate authority made for this run, the Custom
//! Base URL on the https address, and a plain-http port that redirects there.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Artifactory, Auth, Network, REPOSITORY, quote, registry_toml, step};
use crate::scenario::{Fracht, has, remove_container, stdout_of, write};
use crate::shell::{self, Result};

const IMAGE: &str = "nginx:1.31.11-alpine";
const PAYLOAD_BYTES: usize = 4 * 1024 * 1024;

/// The proxy container, removed when this value goes away.
pub struct Proxy {
    container: String,
    https_port: u16,
    http_port: u16,
    /// The certificate of the authority that issued the proxy's certificate.
    ca: PathBuf,
}

impl Proxy {
    pub fn start(network: &Network, artifactory: &Artifactory, scratch: &Path) -> Result<Proxy> {
        let tls = scratch.join("tls");
        fs::create_dir_all(&tls)?;
        step("a certificate authority made for this run issues a certificate for 127.0.0.1");
        issue_certificates(&tls)?;
        let container = format!("{}-proxy", artifactory.container);
        let mut attempt = 0;
        let proxy = loop {
            attempt += 1;
            // Both listeners at once, so that the two ports differ.
            let (https, http) = (free_port()?, free_port()?);
            let (https_port, http_port) = (https.local_addr()?.port(), http.local_addr()?.port());
            drop((https, http));
            // The proxy listens on the ports the host publishes, so that `$server_port`
            // in the base URL it passes on is the one clients use.
            let conf = nginx_conf(https_port, http_port, &artifactory.container);
            write(&tls.join("nginx.conf"), &conf)?;
            step(&format!(
                "starting {IMAGE} as container {container} on https://127.0.0.1:{https_port}"
            ));
            let proxy = Proxy {
                container: container.clone(),
                https_port,
                http_port,
                ca: tls.join("ca.pem"),
            };
            let mount =
                |file: &str, target: &str| format!("{}:{target}:ro", tls.join(file).display());
            let started = shell::run_quiet(
                Command::new("docker")
                    .args(["run", "--detach", "--name", &container, "--network", &network.name])
                    .args(["--publish", &format!("127.0.0.1:{https_port}:{https_port}")])
                    .args(["--publish", &format!("127.0.0.1:{http_port}:{http_port}")])
                    .args(["--volume", &mount("nginx.conf", "/etc/nginx/nginx.conf")])
                    .args(["--volume", &mount("server.pem", "/etc/nginx/server.pem")])
                    .args(["--volume", &mount("server.key", "/etc/nginx/server.key")])
                    .arg(IMAGE),
            );
            match started {
                Ok(()) => break proxy,
                // Another program took a port between our check and Docker's bind.
                Err(error) if attempt < 3 && error.to_string().contains("already in use") => {
                    drop(proxy);
                }
                Err(error) => return Err(error),
            }
        };
        shell::run_quiet(
            Command::new("curl")
                .args(["--silent", "--fail", "--output", "/dev/null", "--cacert"])
                .arg(&proxy.ca)
                .args(["--retry", "30", "--retry-delay", "1", "--retry-all-errors"])
                .arg(format!("{}/artifactory/api/system/ping", proxy.url())),
        )?;
        Ok(proxy)
    }

    fn url(&self) -> String {
        format!("https://127.0.0.1:{}", self.https_port)
    }

    fn tls(&self) -> Vec<String> {
        vec!["--cacert".to_owned(), self.ca.to_string_lossy().into_owned()]
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        if remove_container(&self.container) {
            step(&format!("removed container {}", self.container));
        } else {
            eprintln!(
                "artifactory: could not remove container {}; run `docker rm -f -v {0}`",
                self.container
            );
        }
    }
}

pub fn scenario(
    artifactory: &Artifactory,
    proxy: &Proxy,
    scratch: &Path,
    program: &Path,
) -> Result<()> {
    let https = proxy.url();
    let index = format!("{https}/artifactory/{REPOSITORY}/index/");
    let ca = proxy.ca.to_string_lossy().into_owned();
    let tls: Vec<String> = proxy.tls();
    let tls: Vec<&str> = tls.iter().map(String::as_str).collect();

    step("the Custom Base URL is the https address; folder redirects lead there");
    artifactory.configure(&format!("urlBase: {https}\n"))?;
    let folder = format!("{https}/artifactory/{REPOSITORY}/archives/base/0.1.0");
    let moved = artifactory.call(Auth::Admin, &tls, &[], &folder)?;
    moved.expect(302, "a folder URL through the proxy")?;
    has(&moved.redirect, &format!("{folder}/"))?;

    step("without the certificate authority, fracht refuses the certificate and says what to set");
    let home = scratch.join("https-home");
    let untrusting = Fracht::new(program, &home);
    write(&home.join("config.toml"), &registry_toml(&index, "bearer"))?;
    let untrusting = untrusting.with_token(&artifactory.publisher_token);
    fracht_in(&untrusting, scratch, &["new", "payload", "--lib", "--vcs", "none"])?;
    let payload = scratch.join("payload");
    write_payload(&payload.join("include/payload/data.bin"))?;
    let refused = untrusting.fails(&payload, &["publish"], &[&format!("{https}/"), "ca-bundle"])?;
    quote(&refused.stderr);

    step("with `ca-bundle`, a package of several MiB is published, fetched, built and yanked");
    let settings = format!("{}\n[http]\nca-bundle = \"{ca}\"\n", registry_toml(&index, "bearer"));
    write(&home.join("config.toml"), &settings)?;
    let trusting = untrusting.clone();
    trusting.ok(&payload, &["publish"])?.stderr_has("Published payload 0.1.0")?;
    let archive =
        format!("{https}/artifactory/{REPOSITORY}/archives/payload/0.1.0/payload-0.1.0.fracht");
    let head = artifactory.call(Auth::Admin, &[&tls[..], &["--head"]].concat(), &[], &archive)?;
    head.expect(200, "HEAD of the large archive")?;
    let length = head
        .body
        .lines()
        .find_map(|line| {
            line.to_ascii_lowercase().strip_prefix("content-length: ").map(str::to_owned)
        })
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if length < PAYLOAD_BYTES {
        return Err(format!(
            "the archive through the proxy has {length} bytes, expected more than {PAYLOAD_BYTES}"
        )
        .into());
    }
    fracht_in(&trusting, scratch, &["new", "consumer", "--vcs", "none"])?;
    let consumer = scratch.join("consumer");
    let reader = trusting.with_token(&artifactory.reader_token);
    reader.ok(&consumer, &["add", "payload@0.1"])?;
    reader.ok(&consumer, &["build"])?;
    trusting
        .ok(scratch, &["yank", "0.1.0", "--package", "payload"])?
        .stderr_has("Yanked payload 0.1.0")?;
    let line = artifactory.call(Auth::Admin, &tls, &[], &format!("{index}pa/yl/payload"))?;
    has(&line.expect(200, "the index file")?, "\"yanked\":true")?;
    trusting.ok(scratch, &["yank", "0.1.0", "--package", "payload", "--undo"])?;

    step("SSL_CERT_FILE works as well as `ca-bundle`");
    let by_environment = Fracht::new(program, &scratch.join("environment-home"));
    write(&by_environment.home.join("config.toml"), &registry_toml(&index, "bearer"))?;
    by_environment
        .with_token(&artifactory.reader_token)
        .with_env("SSL_CERT_FILE", &ca)
        .ok(&consumer, &["fetch"])?;

    step("a certificate for another host name is refused");
    let other_name = index.replace("127.0.0.1", "localhost");
    let misnamed = Fracht::new(program, &scratch.join("misnamed-home"));
    write(
        &misnamed.home.join("config.toml"),
        &format!("{}\n[http]\nca-bundle = \"{ca}\"\n", registry_toml(&other_name, "bearer")),
    )?;
    let refused = misnamed.with_token(&artifactory.reader_token).fails(
        &consumer,
        &["update"],
        &[&format!("https://localhost:{}/", proxy.https_port), "host name"],
    )?;
    quote(&refused.stderr);

    step("an http index that the proxy redirects to https gets no credentials there");
    let plain = format!("http://127.0.0.1:{}/artifactory/{REPOSITORY}/index/", proxy.http_port);
    let redirected = Fracht::new(program, &scratch.join("redirected-https-home"));
    write(
        &redirected.home.join("config.toml"),
        &format!("{}\n[http]\nca-bundle = \"{ca}\"\n", registry_toml(&plain, "bearer")),
    )?;
    let refused = redirected.with_token(&artifactory.reader_token).fails(
        &consumer,
        &["update"],
        &[
            &format!("{https}/artifactory/{REPOSITORY}/index/"),
            "the server answered 401",
            &format!("are sent only to http://127.0.0.1:{}", proxy.http_port),
            "use https in its `index`",
        ],
    )?;
    quote(&refused.stderr);
    Ok(())
}

fn fracht_in(fracht: &Fracht, dir: &Path, args: &[&str]) -> Result<()> {
    fracht.ok(dir, args).map(|_| ())
}

/// Bytes that gzip cannot shrink, so the archive is as large as they are.
fn write_payload(path: &Path) -> Result<()> {
    let mut state: u64 = 0x2545_f491_4f6c_dd1d;
    let mut bytes = Vec::with_capacity(PAYLOAD_BYTES);
    while bytes.len() < PAYLOAD_BYTES {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    Ok(fs::write(path, bytes)?)
}

fn free_port() -> Result<TcpListener> {
    Ok(TcpListener::bind("127.0.0.1:0")?)
}

/// openssl from the Artifactory image, run as the current user so that the
/// files belong to them; the host needs no openssl of its own.
fn issue_certificates(dir: &Path) -> Result<()> {
    let user = format!(
        "{}:{}",
        stdout_of(Command::new("id").arg("-u"))?.trim(),
        stdout_of(Command::new("id").arg("-g"))?.trim()
    );
    write(
        &dir.join("server.ext"),
        "basicConstraints = CA:FALSE\nkeyUsage = digitalSignature, keyEncipherment\n\
         extendedKeyUsage = serverAuth\nsubjectAltName = IP:127.0.0.1\n",
    )?;
    let script = "set -e; cd /work; \
        openssl req -x509 -newkey rsa:2048 -nodes -days 2 -keyout ca.key -out ca.pem \
          -subj '/CN=fracht test authority' \
          -addext 'basicConstraints = critical, CA:TRUE' \
          -addext 'keyUsage = critical, keyCertSign, cRLSign' 2>/dev/null; \
        openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr \
          -subj '/CN=127.0.0.1' 2>/dev/null; \
        openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
          -days 2 -extfile server.ext -out server.pem 2>/dev/null; \
        rm ca.key";
    shell::run_quiet(
        Command::new("docker")
            .args(["run", "--rm", "--user", &user, "--entrypoint", "sh"])
            .args(["--volume", &format!("{}:/work", dir.display())])
            .args([super::IMAGE, "-c", script]),
    )
}

/// The settings JFrog gives for nginx in front of Artifactory 7.
fn nginx_conf(https_port: u16, http_port: u16, artifactory: &str) -> String {
    format!(
        "events {{}}
http {{
    server {{
        listen {http_port};
        return 301 https://$host:{https_port}$request_uri;
    }}
    server {{
        listen {https_port} ssl;
        ssl_certificate /etc/nginx/server.pem;
        ssl_certificate_key /etc/nginx/server.key;
        client_max_body_size 0;
        if ($http_x_forwarded_proto = '') {{
            set $http_x_forwarded_proto $scheme;
        }}
        location / {{
            proxy_pass http://{artifactory}:8082;
            proxy_read_timeout 900;
            proxy_set_header Host $http_host;
            proxy_set_header X-JFrog-Override-Base-Url $http_x_forwarded_proto://$host:$server_port;
            proxy_set_header X-Forwarded-Port $server_port;
            proxy_set_header X-Forwarded-Proto $http_x_forwarded_proto;
            proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        }}
    }}
}}
"
    )
}
