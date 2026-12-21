//! The real server on an ephemeral port, spoken to over HTTP.
//! Helpers panic on failure, since a panic is how a test reports one.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod support;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use fracht_core::archive;
use fracht_core::checksum::Sha256;
use fracht_core::index::{IndexEntry, RegistryConfig, parse_index};
use fracht_registry::server::{CONNECTIONS_PER_ADDRESS, WORKERS};
use fracht_registry::{ServerConfig, ServerHandle, serve};
use support::{Client, TOKEN, TempDir, package, raw};

struct TestServer {
    root: TempDir,
    addr: SocketAddr,
    client: Client,
    handle: ServerHandle,
}

impl TestServer {
    fn start() -> Self {
        Self::start_with(|_| {})
    }

    fn start_with(adjust: impl FnOnce(&mut ServerConfig)) -> Self {
        let root = TempDir::new();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();

        let base_url = format!("http://{addr}").parse().unwrap();
        let mut config = ServerConfig::new(root.path().join("data"), base_url);
        config.tokens = vec![TOKEN.parse().unwrap()];
        adjust(&mut config);

        let handle = serve(listener, &config).unwrap();
        Self { root, addr, client: Client::new(addr), handle }
    }

    fn index(&self, path: &str) -> Vec<IndexEntry> {
        let reply = self.client.get(&format!("/index/{path}"), None);
        assert_eq!(reply.status, 200, "{}", reply.text());
        parse_index(&reply.text()).unwrap()
    }
}

#[test]
fn published_package_is_listed_and_downloads_unchanged() {
    let server = TestServer::start();
    let client = &server.client;
    let archive = package("spdlog", "1.14.1", "fmt = \"^10\"\n");

    let reply = client.get("/index/config.json", None);
    assert_eq!(reply.status, 200);
    let config: RegistryConfig = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(config.api.as_deref(), Some(client.base()));

    let reply = client.publish("spdlog", "1.14.1", &archive);
    assert_eq!(reply.status, 201, "{}", reply.text());

    let entries = server.index("sp/dl/spdlog");
    let unpacked = archive::unpack(&archive).unwrap();
    let manifest = archive::manifest(&unpacked).unwrap();
    let files: Vec<String> = unpacked.into_iter().map(|entry| entry.path).collect();
    let expected = IndexEntry::from_manifest(&manifest, &files, Sha256::of(&archive)).unwrap();
    assert_eq!(entries, [expected]);
    assert_eq!(entries[0].deps[0].name.as_str(), "fmt");

    let download = client.get(&config.download_url(&entries[0]), None);
    assert_eq!(download.status, 200);
    assert_eq!(download.body, archive);
    assert_eq!(Sha256::of(&download.body), entries[0].sha256);
}

#[test]
fn short_names_and_build_metadata_survive_the_round_trip() {
    let server = TestServer::start();
    let client = &server.client;
    let config = RegistryConfig {
        dl: format!("{}/archives/{{name}}/{{version}}/{{name}}-{{version}}.fracht", client.base()),
        api: None,
    };

    for (name, version, index_path) in
        [("a", "1.0.0", "1/a"), ("ab", "0.1.0-rc.1", "2/ab"), ("fmt", "10.2.1+fracht.2", "3/f/fmt")]
    {
        let archive = package(name, version, "");
        let reply = client.publish(name, version, &archive);
        assert_eq!(reply.status, 201, "{}", reply.text());

        let entries = server.index(index_path);
        assert_eq!(entries[0].vers.to_string(), version);
        assert_eq!(client.get(&config.download_url(&entries[0]), None).body, archive);
    }
}

#[test]
fn published_version_cannot_be_published_again() {
    let server = TestServer::start();
    let client = &server.client;
    let first = package("demo", "1.0.0", "");
    let second = package("demo", "1.0.0", "fmt = \"10\"\n");
    assert_eq!(client.publish("demo", "1.0.0", &first).status, 201);

    for archive in [&first, &second] {
        let reply = client.publish("demo", "1.0.0", archive);
        assert_eq!(reply.status, 409, "{}", reply.text());
    }

    let entries = server.index("de/mo/demo");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].sha256, Sha256::of(&first));
    assert_eq!(client.get("/archives/demo/1.0.0/demo-1.0.0.fracht", None).body, first);
}

#[test]
fn publishing_needs_the_right_token() {
    let server = TestServer::start();
    let client = &server.client;
    let archive = package("demo", "1.0.0", "");
    let target = "/api/v1/packages/demo/1.0.0";

    assert_eq!(client.put(target, None, &archive).status, 401);
    assert_eq!(client.put(target, Some("wrong-token"), &archive).status, 401);
    assert_eq!(client.put(&format!("{target}/yank"), None, &[]).status, 401);
    assert_eq!(client.delete(&format!("{target}/yank"), Some("wrong-token")).status, 401);

    assert_eq!(client.get("/index/de/mo/demo", None).status, 404);
    assert_eq!(client.put(target, Some(TOKEN), &archive).status, 201);
}

#[test]
fn server_without_a_token_does_not_publish() {
    let server = TestServer::start_with(|config| config.tokens.clear());
    let client = &server.client;

    let reply = client.publish("demo", "1.0.0", &package("demo", "1.0.0", ""));
    assert_eq!(reply.status, 401, "{}", reply.text());
    assert_eq!(client.get("/index/config.json", None).status, 200);
    assert_eq!(client.get("/index/de/mo/demo", None).status, 404);
}

#[test]
fn archive_must_match_the_name_and_version_it_is_published_as() {
    let server = TestServer::start();
    let client = &server.client;
    let archive = package("demo", "1.0.0", "");

    let reply = client.publish("other", "1.0.0", &archive);
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("names package `demo`"), "{}", reply.text());

    let reply = client.publish("demo", "1.0.1", &archive);
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("has version 1.0.0"), "{}", reply.text());

    let reply = client.publish("demo", "1.0.0", b"this is not an archive");
    assert_eq!(reply.status, 400);
    assert!(reply.text().contains("damaged"), "{}", reply.text());

    assert_eq!(client.get("/index/de/mo/demo", None).status, 404);
    assert_eq!(client.get("/index/ot/he/other", None).status, 404);
    assert_eq!(client.get("/archives/demo/1.0.1/demo-1.0.1.fracht", None).status, 404);
}

#[test]
fn package_with_a_path_or_git_dependency_is_refused() {
    let server = TestServer::start();
    let client = &server.client;

    for dependency in [
        "local = { path = \"../local\" }\n",
        "remote = { git = \"https://example.com/remote.git\", tag = \"v1.0.0\" }\n",
    ] {
        let reply = client.publish("demo", "1.0.0", &package("demo", "1.0.0", dependency));
        assert_eq!(reply.status, 400, "{dependency}");
        assert!(reply.text().contains("is not from a registry"), "{}", reply.text());
    }
    assert_eq!(client.get("/index/de/mo/demo", None).status, 404);
}

#[test]
fn yank_and_unyank_flip_the_flag_of_one_version() {
    let server = TestServer::start();
    let client = &server.client;
    for version in ["1.0.0", "1.1.0"] {
        assert_eq!(client.publish("demo", version, &package("demo", version, "")).status, 201);
    }
    let yanked = || -> Vec<(String, bool)> {
        let mut flags: Vec<_> = server
            .index("de/mo/demo")
            .iter()
            .map(|entry| (entry.vers.to_string(), entry.yanked))
            .collect();
        flags.sort();
        flags
    };
    let flags = |first, second| vec![("1.0.0".to_owned(), first), ("1.1.0".to_owned(), second)];
    let target = "/api/v1/packages/demo/1.1.0/yank";

    assert_eq!(yanked(), flags(false, false));
    assert_eq!(client.put(target, Some(TOKEN), &[]).status, 200);
    assert_eq!(yanked(), flags(false, true));
    assert_eq!(client.put(target, Some(TOKEN), &[]).status, 200);
    assert_eq!(yanked(), flags(false, true));
    assert_eq!(client.delete(target, Some(TOKEN)).status, 200);
    assert_eq!(yanked(), flags(false, false));

    assert_eq!(client.put("/api/v1/packages/demo/2.0.0/yank", Some(TOKEN), &[]).status, 404);
    assert_eq!(client.delete("/api/v1/packages/other/1.0.0/yank", Some(TOKEN)).status, 404);
}

#[test]
fn unknown_packages_versions_and_paths_are_not_found() {
    let server = TestServer::start();
    let client = &server.client;
    assert_eq!(client.publish("demo", "1.0.0", &package("demo", "1.0.0", "")).status, 201);

    for path in [
        "/index/3/f/fmt",
        "/index/sp/dl/spdlog",
        "/index/demo",
        "/archives/demo/2.0.0/demo-2.0.0.fracht",
        "/archives/fmt/1.0.0/fmt-1.0.0.fracht",
        "/archives/demo/1.0.0/",
        "/archives/demo/1.0.0/.demo-1.0.0.fracht.tmp",
        "/index/de/mo/.demo.tmp",
        "/",
        "/config.json",
    ] {
        assert_eq!(client.get(path, None).status, 404, "{path}");
    }
}

#[test]
fn nothing_outside_the_layout_is_served() {
    let server = TestServer::start();
    let secret = "outside the data directory";
    fs::write(server.root.path().join("secret"), secret).unwrap();
    fs::write(server.root.path().join("data/inside"), secret).unwrap();
    assert_eq!(
        fs::read_to_string(server.root.path().join("data/index/../../secret")).unwrap(),
        secret
    );

    for target in [
        "/index/../../secret",
        "/index/../../etc/passwd",
        "/index/%2e%2e/%2e%2e/secret",
        "/index/%2E%2E/%2E%2E/etc/passwd",
        "/index/..%2f..%2fsecret",
        "/index/..%2F..%2Fetc%2Fpasswd",
        "/index/%2e%2e%2f%2e%2e%2fsecret",
        "/index/..\\..\\secret",
        "/index/%2e%2e%5c%2e%2e%5csecret",
        "/index/../inside",
        "/index/1/../../inside",
        "/index//etc/passwd",
        "/index/%2Fetc%2Fpasswd",
        "/archives/../../secret",
        "/archives/../inside",
        "/archives/demo/../../../secret",
        "/archives/demo/1.0.0/..%2F..%2F..%2F..%2Fsecret",
        "/../secret",
        "/%2e%2e/secret",
        "/..%2fsecret",
        "/inside",
        "//etc/passwd",
        "/etc/passwd",
    ] {
        let response =
            raw(server.addr, format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes());
        assert!(response.starts_with("HTTP/1.1 404 "), "{target}: {response}");
        assert!(!response.contains(secret), "{target}: {response}");
        assert!(!response.contains("root:"), "{target}: {response}");
    }

    for path in
        ["/index/%2e%2e/%2e%2e/secret", "/index/..%2f..%2fsecret", "/archives/%2e%2e/inside"]
    {
        let reply = server.client.get(path, None);
        assert_eq!(reply.status, 404, "{path}");
        assert!(!reply.text().contains(secret), "{path}");
    }
}

#[test]
fn concurrent_publishes_of_one_package_leave_a_complete_index() {
    let server = TestServer::start();
    let versions: Vec<String> = (0..8).map(|patch| format!("1.0.{patch}")).collect();
    let start = Arc::new(Barrier::new(versions.len()));

    let publishers: Vec<_> = versions
        .iter()
        .map(|version| {
            let (version, start, addr) = (version.clone(), Arc::clone(&start), server.addr);
            thread::spawn(move || {
                let archive = package("demo", &version, "");
                start.wait();
                (Client::new(addr).publish("demo", &version, &archive).status, archive)
            })
        })
        .collect();
    let archives: Vec<Vec<u8>> = publishers
        .into_iter()
        .map(|publisher| {
            let (status, archive) = publisher.join().unwrap();
            assert_eq!(status, 201);
            archive
        })
        .collect();

    let mut entries = server.index("de/mo/demo");
    entries.sort_by(|a, b| a.vers.cmp(&b.vers));
    let listed: Vec<String> = entries.iter().map(|entry| entry.vers.to_string()).collect();
    assert_eq!(listed, versions);
    for (entry, archive) in entries.iter().zip(&archives) {
        assert_eq!(entry.sha256, Sha256::of(archive));
        let path = format!("/archives/demo/{0}/demo-{0}.fracht", entry.vers);
        assert_eq!(&server.client.get(&path, None).body, archive);
    }
}

#[test]
fn concurrent_publishes_of_one_version_let_exactly_one_win() {
    let server = TestServer::start();
    let start = Arc::new(Barrier::new(6));

    let publishers: Vec<_> = (0..6)
        .map(|number| {
            let (start, addr) = (Arc::clone(&start), server.addr);
            thread::spawn(move || {
                let archive = package("demo", "1.0.0", &format!("dep{number} = \"1\"\n"));
                start.wait();
                (Client::new(addr).publish("demo", "1.0.0", &archive).status, archive)
            })
        })
        .collect();
    let results: Vec<_> = publishers.into_iter().map(|p| p.join().unwrap()).collect();

    let winners: Vec<_> = results.iter().filter(|(status, _)| *status == 201).collect();
    assert_eq!(winners.len(), 1);
    assert_eq!(results.iter().filter(|(status, _)| *status == 409).count(), 5);

    let entries = server.index("de/mo/demo");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].sha256, Sha256::of(&winners[0].1));
    assert_eq!(
        server.client.get("/archives/demo/1.0.0/demo-1.0.0.fracht", None).body,
        winners[0].1
    );
}

#[test]
fn reads_can_be_made_to_need_the_token() {
    let server = TestServer::start_with(|config| config.require_token_for_reads = true);
    let client = &server.client;
    let archive = package("demo", "1.0.0", "");
    assert_eq!(client.publish("demo", "1.0.0", &archive).status, 201);

    for path in
        ["/index/config.json", "/index/de/mo/demo", "/archives/demo/1.0.0/demo-1.0.0.fracht"]
    {
        assert_eq!(client.get(path, None).status, 401, "{path}");
        assert_eq!(client.get(path, Some("wrong-token")).status, 401, "{path}");
        assert_eq!(client.get(path, Some(TOKEN)).status, 200, "{path}");
    }
    assert_eq!(client.get("/archives/demo/1.0.0/demo-1.0.0.fracht", Some(TOKEN)).body, archive);
}

#[test]
fn upload_over_the_size_limit_is_refused() {
    let archive = package("demo", "1.0.0", "");
    let limit = archive.len() as u64 - 1;
    let server = TestServer::start_with(|config| config.max_upload_bytes = limit);

    let reply = server.client.publish("demo", "1.0.0", &archive);
    assert_eq!(reply.status, 413, "{}", reply.text());
    assert_eq!(server.client.get("/index/de/mo/demo", None).status, 404);
}

#[test]
fn large_archive_survives_the_round_trip() {
    let server = TestServer::start();
    let mut noise = Vec::with_capacity(3 << 20);
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    while noise.len() < 3 << 20 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        noise.extend_from_slice(&state.to_le_bytes());
    }
    let file = |path: &str, contents: Vec<u8>| archive::Entry {
        path: path.to_owned(),
        contents,
        executable: false,
    };
    let archive = archive::pack(&[
        file("Fracht.toml", support::manifest("big", "1.0.0", "").into_bytes()),
        file("data/noise.bin", noise),
    ])
    .unwrap();
    assert!(archive.len() > 3 << 20);

    assert_eq!(server.client.publish("big", "1.0.0", &archive).status, 201);
    let download = server.client.get("/archives/big/1.0.0/big-1.0.0.fracht", None);
    assert_eq!(Sha256::of(&download.body), Sha256::of(&archive));
}

#[test]
fn client_that_waits_for_continue_is_told_only_when_the_upload_is_wanted() {
    let server = TestServer::start();
    let archive = package("demo", "1.0.0", "");
    let head = |token: &str| {
        format!(
            "PUT /api/v1/packages/demo/1.0.0 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\
             Content-Length: {}\r\nExpect: 100-continue\r\n\r\n",
            archive.len()
        )
    };

    let refused = raw(server.addr, head("wrong-token").as_bytes());
    assert!(refused.starts_with("HTTP/1.1 401 "), "{refused}");

    let mut stream = TcpStream::connect(server.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    stream.write_all(head(TOKEN).as_bytes()).unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line, "HTTP/1.1 100 Continue\r\n");
    reader.read_line(&mut line).unwrap();

    stream.write_all(&archive).unwrap();
    let mut response = String::new();
    reader.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 201 "), "{response}");
    assert_eq!(server.index("de/mo/demo").len(), 1);
}

#[test]
fn head_request_gets_the_length_without_the_body() {
    let server = TestServer::start();
    let archive = package("demo", "1.0.0", "");
    assert_eq!(server.client.publish("demo", "1.0.0", &archive).status, 201);

    let response = raw(
        server.addr,
        b"HEAD /archives/demo/1.0.0/demo-1.0.0.fracht HTTP/1.1\r\nHost: x\r\n\r\n",
    );
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
    assert!(response.contains(&format!("\r\nContent-Length: {}\r\n", archive.len())), "{response}");
    assert!(response.ends_with("\r\n\r\n"), "{response}");
}

#[test]
fn requests_the_server_does_not_speak_get_an_error_not_silence() {
    let server = TestServer::start();
    for (request, status) in [
        ("nonsense\r\n\r\n", "400"),
        ("GET /index/config.json HTTP/2.0\r\n\r\n", "505"),
        ("PUT /api/v1/packages/a/1.0.0 HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n", "501"),
        ("POST /index/config.json HTTP/1.1\r\nHost: x\r\n\r\n", "405"),
    ] {
        let response = raw(server.addr, request.as_bytes());
        assert!(response.starts_with(&format!("HTTP/1.1 {status} ")), "{request:?}: {response}");
    }

    let oversized = format!("GET / HTTP/1.1\r\nX-Padding: {}\r\n\r\n", "x".repeat(20_000));
    let response = raw(server.addr, oversized.as_bytes());
    assert!(response.starts_with("HTTP/1.1 431 "), "{response}");
}

#[test]
fn stopped_server_no_longer_accepts_connections() {
    let TestServer { root, addr, client, handle } = TestServer::start();
    assert_eq!(client.get("/index/config.json", None).status, 200);

    handle.stop();

    assert!(TcpStream::connect(addr).is_err());
    assert!(root.path().join("data/index/config.json").is_file());
}

/// Opens connections that send a request line and then one header line
/// every 100 ms, like a client that means to hold the server up.
struct Trickle {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Trickle {
    fn start(addr: SocketAddr, connections: usize) -> Self {
        let mut streams: Vec<TcpStream> = (0..connections)
            .map(|_| {
                let mut stream = TcpStream::connect(addr).unwrap();
                stream.write_all(b"GET /index/config.json HTTP/1.1\r\n").unwrap();
                stream
            })
            .collect();
        let stop = Arc::new(AtomicBool::new(false));
        let thread = thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                while !stop.load(Ordering::Relaxed) {
                    for stream in &mut streams {
                        let _ = stream.write_all(b"X-Slow: y\r\n");
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });
        // Long enough for the server to have taken every connection in.
        thread::sleep(Duration::from_millis(300));
        Self { stop, thread: Some(thread) }
    }
}

impl Drop for Trickle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[test]
fn clients_that_send_their_request_slowly_do_not_hold_up_the_others() {
    let server = TestServer::start();
    let _slow = Trickle::start(server.addr, WORKERS);

    let started = Instant::now();
    let reply = server.client.get("/index/config.json", None);
    assert_eq!(reply.status, 200);
    assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
}

#[test]
fn request_head_that_takes_longer_than_its_time_is_cut_off() {
    let server = TestServer::start_with(|config| config.head_timeout = Duration::from_millis(500));
    let mut stream = TcpStream::connect(server.addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let started = Instant::now();

    let mut writer = stream.try_clone().unwrap();
    writer.write_all(b"GET /index/config.json HTTP/1.1\r\n").unwrap();
    let trickle = thread::spawn(move || {
        while writer.write_all(b"X-Slow: y\r\n").is_ok() {
            thread::sleep(Duration::from_millis(100));
        }
    });
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);

    let elapsed = started.elapsed();
    assert!(answer.is_empty(), "{}", String::from_utf8_lossy(&answer));
    assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
    drop(stream);
    trickle.join().unwrap();
}

#[test]
fn one_address_cannot_take_every_connection() {
    let server = TestServer::start();
    let idle: Vec<TcpStream> =
        (0..CONNECTIONS_PER_ADDRESS).map(|_| TcpStream::connect(server.addr).unwrap()).collect();

    let refused = raw(server.addr, b"");
    assert!(refused.starts_with("HTTP/1.1 503 "), "{refused}");
    assert!(refused.contains("\r\nRetry-After: 1\r\n"), "{refused}");
    assert!(
        refused.ends_with(&format!(
            "this address already has {CONNECTIONS_PER_ADDRESS} connections open to the registry; \
             close some and try again\n"
        )),
        "{refused}"
    );

    drop(idle);
    let started = Instant::now();
    loop {
        let reply = raw(server.addr, b"GET /index/config.json HTTP/1.1\r\nHost: x\r\n\r\n");
        if reply.starts_with("HTTP/1.1 200 ") {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "{reply}");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn archive_that_unpacks_to_much_more_than_the_upload_limit_is_refused() {
    let limit = 64 * 1024;
    let server = TestServer::start_with(|config| config.max_upload_bytes = limit);
    let file = |path: &str, contents: Vec<u8>| archive::Entry {
        path: path.to_owned(),
        contents,
        executable: false,
    };
    let archive = archive::pack(&[
        file("Fracht.toml", support::manifest("demo", "1.0.0", "").into_bytes()),
        file("data/zeros.bin", vec![0; 4 * limit as usize]),
    ])
    .unwrap();
    assert!((archive.len() as u64) < limit);

    let reply = server.client.publish("demo", "1.0.0", &archive);
    assert_eq!(reply.status, 400, "{}", reply.text());
    assert_eq!(
        reply.text(),
        format!(
            "the archive unpacks to more than {} bytes, four times the {limit} bytes this \
             registry accepts as an upload; leave out what the package does not need\n",
            4 * limit
        )
    );
    assert_eq!(server.client.get("/index/de/mo/demo", None).status, 404);
}

#[test]
fn only_two_uploads_are_taken_in_at_a_time() {
    let server = TestServer::start();
    let archive = package("demo", "1.0.0", "");
    let head = format!(
        "PUT /api/v1/packages/other/1.0.0 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Length: 1000\r\n\r\n"
    );
    let unfinished: Vec<TcpStream> = (0..2)
        .map(|_| {
            let mut stream = TcpStream::connect(server.addr).unwrap();
            stream.write_all(head.as_bytes()).unwrap();
            stream
        })
        .collect();
    thread::sleep(Duration::from_millis(300));

    let (done, outcome) = mpsc::channel();
    let addr = server.addr;
    let third = thread::spawn(move || {
        let status = Client::new(addr).publish("demo", "1.0.0", &archive).status;
        done.send(status).unwrap();
    });
    assert!(outcome.recv_timeout(Duration::from_millis(500)).is_err(), "answered at once");

    drop(unfinished);
    assert_eq!(outcome.recv_timeout(Duration::from_secs(10)).unwrap(), 201);
    third.join().unwrap();
}

#[test]
#[ignore = "needs the depth limit for `cfg(…)` in fracht-core; without it the parser \
            overflows its stack and aborts the whole test program"]
fn manifest_with_a_deeply_nested_condition_is_refused_and_the_server_lives_on() {
    let server = TestServer::start();
    let depth = 100_000;
    let condition = format!("cfg({}unix{})", "not(".repeat(depth), ")".repeat(depth));
    let manifest = format!(
        "{}\n[target.'{condition}'.build]\ndefines = [\"DEEP\"]\n",
        support::manifest("demo", "1.0.0", "")
    );
    let archive = archive::pack(&[archive::Entry {
        path: "Fracht.toml".to_owned(),
        contents: manifest.into_bytes(),
        executable: false,
    }])
    .unwrap();

    let reply = server.client.publish("demo", "1.0.0", &archive);
    assert!((400..500).contains(&reply.status), "{}: {}", reply.status, reply.text());
    assert_eq!(server.client.get("/index/config.json", None).status, 200);
    assert_eq!(server.client.get("/index/de/mo/demo", None).status, 404);
}
