use std::io::Read;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use fracht_core::name::PackageName;
use fracht_core::version::Version;

use crate::config::{ServerConfig, Token};
use crate::http::{BINARY, Body, JSON, RequestHead, Response, TEXT};
use crate::route::{self, Area, Route, RouteError};
use crate::storage::{Published, Storage, StorageError, StoredFile, Yanked};
use crate::upload;

/// Answers requests from the files in a data directory.
pub struct Registry {
    storage: Storage,
    config_json: Vec<u8>,
    tokens: Vec<Token>,
    require_token_for_reads: bool,
    max_upload_bytes: u64,
    uploads: Uploads,
}

/// Uploads taken in at the same time. Each is held in memory with what it
/// unpacks to, up to five times the upload limit.
pub const UPLOADS_AT_ONCE: usize = 2;
/// How long an upload waits for one of the others to finish.
pub const UPLOAD_WAIT: Duration = Duration::from_secs(30);

struct Uploads {
    busy: Mutex<usize>,
    done: Condvar,
    wait: Duration,
}

/// One of the [`UPLOADS_AT_ONCE`] places, given back when dropped.
struct UploadPlace<'a>(&'a Uploads);

impl Uploads {
    fn new(wait: Duration) -> Self {
        Self { busy: Mutex::new(0), done: Condvar::new(), wait }
    }

    fn take(&self) -> Option<UploadPlace<'_>> {
        let busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut busy, _) = self
            .done
            .wait_timeout_while(busy, self.wait, |busy| *busy >= UPLOADS_AT_ONCE)
            .unwrap_or_else(PoisonError::into_inner);
        if *busy >= UPLOADS_AT_ONCE {
            return None;
        }
        *busy += 1;
        Some(UploadPlace(self))
    }
}

impl Drop for UploadPlace<'_> {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.done.notify_one();
    }
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error(
        "reads are set to require a token, but no token is configured, so nobody could read; configure a token or do not require one for reads"
    )]
    ReadsNeedToken,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

impl Registry {
    /// Creates the data directory's layout if needed and writes `config.json`.
    pub fn open(config: &ServerConfig) -> Result<Self, OpenError> {
        if config.require_token_for_reads && config.tokens.is_empty() {
            return Err(OpenError::ReadsNeedToken);
        }
        // Serializing two strings cannot fail.
        let mut config_json =
            serde_json::to_vec_pretty(&config.base_url.registry_config()).unwrap_or_default();
        config_json.push(b'\n');

        let storage = Storage::open(&config.data_dir)?;
        // Served from memory; the copy on disk keeps the directory usable as a static registry.
        storage.write_config(&config_json)?;
        Ok(Self {
            storage,
            config_json,
            tokens: config.tokens.clone(),
            require_token_for_reads: config.require_token_for_reads,
            max_upload_bytes: config.max_upload_bytes,
            uploads: Uploads::new(UPLOAD_WAIT),
        })
    }

    /// `body` yields the request body; it is only read for an upload that is
    /// authorized and small enough.
    pub fn handle(&self, head: &RequestHead, body: &mut dyn Read) -> Response {
        let needs_token = match route::area(&head.target) {
            Area::Api => true,
            Area::Read => self.require_token_for_reads,
        };
        if needs_token && !self.is_authorized(head.authorization.as_deref()) {
            return self.unauthorized();
        }

        let route = match route::route(head.method, &head.target) {
            Ok(route) => route,
            Err(RouteError::NotFound) => return Response::text(404, "not found"),
            Err(RouteError::MethodNotAllowed { allow }) => {
                return Response::text(405, format!("this path only supports {allow}"))
                    .with_header("Allow", allow);
            }
            Err(RouteError::BadRequest(reason)) => return Response::text(400, reason),
        };

        let response = match route {
            Route::Config => Ok(Response::new(200, JSON, Body::Bytes(self.config_json.clone()))),
            Route::Index(name) => self.storage.index(&name).map(|file| {
                stored(file, TEXT, || format!("package `{name}` is not in this registry"))
            }),
            Route::Archive { name, version } => self.storage.archive(&name, &version).map(|file| {
                stored(file, BINARY, || format!("{name} {version} is not in this registry"))
            }),
            Route::Publish { name, version } => {
                self.publish(&name, &version, head.content_length, body)
            }
            Route::SetYanked { name, version, yanked } => {
                self.storage.set_yanked(&name, &version, yanked).map(|outcome| match outcome {
                    Yanked::Updated if yanked => {
                        Response::text(200, format!("yanked {name} {version}"))
                    }
                    Yanked::Updated => Response::text(200, format!("unyanked {name} {version}")),
                    Yanked::NoSuchVersion => {
                        Response::text(404, format!("{name} {version} is not in this registry"))
                    }
                })
            }
        };
        response.unwrap_or_else(|error| {
            let mut response =
                Response::text(500, "the registry failed to handle the request; see its log");
            response.failure = Some(error.to_string());
            response
        })
    }

    fn is_authorized(&self, authorization: Option<&str>) -> bool {
        let presented = authorization
            .and_then(|value| value.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
            .map(|(_, token)| token.trim_start());
        match presented {
            // Every token is tried, so timing does not show which one matched.
            Some(presented) => {
                self.tokens.iter().fold(false, |any, token| any | token.matches(presented))
            }
            None => false,
        }
    }

    fn unauthorized(&self) -> Response {
        let message = if self.tokens.is_empty() {
            "this registry has no token configured, so its publish API is switched off"
        } else {
            "a valid token is required; send it as `Authorization: Bearer <token>`"
        };
        Response::text(401, message).with_header("WWW-Authenticate", "Bearer")
    }

    fn publish(
        &self,
        name: &PackageName,
        version: &Version,
        content_length: Option<u64>,
        body: &mut dyn Read,
    ) -> Result<Response, StorageError> {
        let Some(length) = content_length else {
            return Ok(Response::text(411, "send the archive with a Content-Length header"));
        };
        if length > self.max_upload_bytes {
            return Ok(Response::text(
                413,
                format!(
                    "the archive has {length} bytes; this registry accepts at most {}",
                    self.max_upload_bytes
                ),
            ));
        }

        let Some(_place) = self.uploads.take() else {
            return Ok(Response::text(
                503,
                format!(
                    "the registry has been taking in {UPLOADS_AT_ONCE} other uploads for {} seconds; try again later",
                    UPLOAD_WAIT.as_secs()
                ),
            )
            .with_header("Retry-After", "30"));
        };

        let mut archive = Vec::new();
        let received = body.take(length).read_to_end(&mut archive);
        if received.is_err() || archive.len() as u64 != length {
            return Ok(Response::text(400, "the upload ended before the whole archive arrived"));
        }
        let entry = match upload::check(name, version, &archive, self.max_upload_bytes) {
            Ok(entry) => entry,
            Err(error) => return Ok(Response::text(400, error.to_string())),
        };

        Ok(match self.storage.publish(&entry, &archive)? {
            Published::Added => Response::text(201, format!("published {name} {version}")),
            Published::NameTaken(existing) => Response::text(
                409,
                format!(
                    "this registry already has the package `{existing}`, whose name differs only by `-` and `_`, \
                     which it treats as the same; publish under `{existing}` or choose another name"
                ),
            ),
            Published::VersionExists => Response::text(
                409,
                format!(
                    "{name} {version} is already published and versions are immutable; publish a new version instead"
                ),
            ),
        })
    }
}

fn stored(
    file: Option<StoredFile>,
    content_type: &'static str,
    missing: impl FnOnce() -> String,
) -> Response {
    match file {
        Some(StoredFile { file, len }) => {
            Response::new(200, content_type, Body::File { file, len })
        }
        None => Response::text(404, missing()),
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use fracht_core::archive::{self, Entry};
    use fracht_core::checksum::Sha256;
    use fracht_core::index::{RegistryConfig, parse_index};

    use super::*;
    use crate::http::Method;
    use crate::testdir::TestDir;

    const TOKEN: &str = "s3cret";

    fn config(dir: &TestDir) -> ServerConfig {
        let mut config = ServerConfig::new(dir.path(), "http://registry.test/".parse().unwrap());
        config.tokens = vec![TOKEN.parse().unwrap()];
        config
    }

    fn registry(dir: &TestDir) -> Registry {
        Registry::open(&config(dir)).unwrap()
    }

    fn package(name: &str, version: &str) -> Vec<u8> {
        let manifest =
            format!("[package]\nname = \"{name}\"\nversion = \"{version}\"\ncxx-std = \"17\"\n");
        let manifest = Entry {
            path: "Fracht.toml".into(),
            contents: manifest.into_bytes(),
            executable: false,
        };
        archive::pack(&[manifest]).unwrap()
    }

    fn request(method: Method, target: &str, token: Option<&str>) -> RequestHead {
        let mut head = RequestHead::new(method, target);
        head.authorization = token.map(|token| format!("Bearer {token}"));
        head
    }

    fn send(registry: &Registry, head: &RequestHead) -> (u16, Vec<u8>) {
        answer(registry.handle(head, &mut io::empty()))
    }

    fn get(registry: &Registry, target: &str) -> (u16, Vec<u8>) {
        send(registry, &request(Method::Get, target, None))
    }

    fn put(registry: &Registry, target: &str, token: Option<&str>, body: &[u8]) -> (u16, String) {
        let mut head = request(Method::Put, target, token);
        head.content_length = Some(body.len() as u64);
        let (status, body) = answer(registry.handle(&head, &mut &body[..]));
        (status, String::from_utf8(body).unwrap())
    }

    fn answer(response: Response) -> (u16, Vec<u8>) {
        let body = match response.body {
            Body::Bytes(bytes) => bytes,
            Body::File { mut file, len } => {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).unwrap();
                assert_eq!(bytes.len() as u64, len);
                bytes
            }
        };
        (response.status, body)
    }

    /// Fails the test if the handler touches the request body.
    struct Untouchable;

    impl Read for Untouchable {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            panic!("the request body was read");
        }
    }

    #[test]
    fn config_json_is_served_and_written_to_the_data_directory() {
        let dir = TestDir::new();
        let (status, body) = get(&registry(&dir), "/index/config.json");
        assert_eq!(status, 200);
        let config: RegistryConfig = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            config.dl,
            "http://registry.test/archives/{name}/{version}/{name}-{version}.fracht"
        );
        assert_eq!(config.api.as_deref(), Some("http://registry.test"));
        assert_eq!(std::fs::read(dir.path().join("index/config.json")).unwrap(), body);
    }

    #[test]
    fn published_package_can_be_read_back() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        let archive = package("demo", "1.0.0");

        let (status, body) = put(&registry, "/api/v1/packages/demo/1.0.0", Some(TOKEN), &archive);
        assert_eq!((status, body.as_str()), (201, "published demo 1.0.0\n"));

        let (status, index) = get(&registry, "/index/de/mo/demo");
        assert_eq!(status, 200);
        let entries = parse_index(&String::from_utf8(index).unwrap()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].sha256, Sha256::of(&archive));

        let (status, downloaded) = get(&registry, "/archives/demo/1.0.0/demo-1.0.0.fracht");
        assert_eq!(status, 200);
        assert_eq!(downloaded, archive);
    }

    #[test]
    fn second_publish_of_a_version_is_a_conflict() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        let archive = package("demo", "1.0.0");
        put(&registry, "/api/v1/packages/demo/1.0.0", Some(TOKEN), &archive);

        let (status, body) = put(&registry, "/api/v1/packages/demo/1.0.0", Some(TOKEN), &archive);
        assert_eq!(status, 409);
        assert!(body.contains("already published"), "{body}");
    }

    #[test]
    fn api_refuses_a_missing_wrong_or_differently_presented_token() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        let target = "/api/v1/packages/demo/1.0.0";

        for authorization in [
            None,
            Some("Bearer wrong"),
            Some("Bearer"),
            Some("Bearer "),
            Some("Basic s3cret"),
            Some("s3cret"),
        ] {
            let mut head = RequestHead::new(Method::Put, target);
            head.authorization = authorization.map(str::to_owned);
            head.content_length = Some(1 << 20);
            let response = registry.handle(&head, &mut Untouchable);
            assert_eq!(response.status, 401, "{authorization:?}");
            assert_eq!(response.headers, [("WWW-Authenticate", "Bearer")]);
        }
        assert!(!dir.path().join("index/de").exists());
    }

    #[test]
    fn unauthorized_client_learns_nothing_about_the_api() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        for (method, target) in [
            (Method::Get, "/api/v1/packages/demo/1.0.0"),
            (Method::Put, "/api/v1/packages/Not-A-Name/1.0.0"),
            (Method::Put, "/api/v1/packages/demo/1.0.0/yank"),
            (Method::Get, "/api/v2/unknown"),
        ] {
            assert_eq!(send(&registry, &request(method, target, None)).0, 401, "{target}");
        }
    }

    #[test]
    fn bearer_scheme_is_case_insensitive() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        let mut head = RequestHead::new(Method::Put, "/api/v1/packages/demo/1.0.0/yank");
        head.authorization = Some(format!("bearer {TOKEN}"));
        assert_eq!(send(&registry, &head).0, 404);
    }

    #[test]
    fn without_a_token_the_api_is_switched_off() {
        let dir = TestDir::new();
        let mut config = config(&dir);
        config.tokens.clear();
        let registry = Registry::open(&config).unwrap();

        for token in [None, Some(""), Some(TOKEN)] {
            let (status, body) =
                put(&registry, "/api/v1/packages/demo/1.0.0", token, &package("demo", "1.0.0"));
            assert_eq!(status, 401);
            assert!(body.contains("switched off"), "{body}");
        }
        assert_eq!(get(&registry, "/index/config.json").0, 200);
    }

    #[test]
    fn any_configured_token_is_accepted() {
        let dir = TestDir::new();
        let mut config = config(&dir);
        config.tokens.push("second".parse().unwrap());
        let registry = Registry::open(&config).unwrap();
        for (version, token) in [("1.0.0", TOKEN), ("1.0.1", "second")] {
            let target = format!("/api/v1/packages/demo/{version}");
            let (status, _) = put(&registry, &target, Some(token), &package("demo", version));
            assert_eq!(status, 201);
        }
    }

    #[test]
    fn reads_need_the_token_only_when_asked_to() {
        let dir = TestDir::new();
        let mut config = config(&dir);
        config.require_token_for_reads = true;
        let registry = Registry::open(&config).unwrap();
        put(&registry, "/api/v1/packages/demo/1.0.0", Some(TOKEN), &package("demo", "1.0.0"));

        for target in [
            "/index/config.json",
            "/index/de/mo/demo",
            "/archives/demo/1.0.0/demo-1.0.0.fracht",
            "/index/no/ne/nonexistent",
            "/",
        ] {
            assert_eq!(get(&registry, target).0, 401, "{target}");
            assert_eq!(send(&registry, &request(Method::Get, target, Some("wrong"))).0, 401);
        }
        for target in
            ["/index/config.json", "/index/de/mo/demo", "/archives/demo/1.0.0/demo-1.0.0.fracht"]
        {
            assert_eq!(send(&registry, &request(Method::Get, target, Some(TOKEN))).0, 200);
        }

        config.tokens.clear();
        assert!(matches!(Registry::open(&config), Err(OpenError::ReadsNeedToken)));
    }

    #[test]
    fn invalid_uploads_are_bad_requests_that_say_why() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        let archive = package("demo", "1.0.0");

        for (target, body, reason) in [
            ("/api/v1/packages/other/1.0.0", &archive[..], "names package `demo`"),
            ("/api/v1/packages/demo/2.0.0", &archive[..], "has version 1.0.0"),
            ("/api/v1/packages/demo/1.0.0", &b"junk"[..], "damaged"),
            ("/api/v1/packages/demo/1.0.0", &b""[..], "damaged"),
            ("/api/v1/packages/Demo/1.0.0", &archive[..], "invalid package name"),
            ("/api/v1/packages/demo/one", &archive[..], "invalid version"),
        ] {
            let (status, message) = put(&registry, target, Some(TOKEN), body);
            assert_eq!(status, 400, "{target}: {message}");
            assert!(message.contains(reason), "{target}: {message}");
        }
        assert_eq!(get(&registry, "/index/de/mo/demo").0, 404);
        assert_eq!(get(&registry, "/index/ot/he/other").0, 404);
    }

    #[test]
    fn upload_must_announce_a_length_within_the_limit() {
        let dir = TestDir::new();
        let mut config = config(&dir);
        let archive = package("demo", "1.0.0");
        config.max_upload_bytes = archive.len() as u64 - 1;
        let registry = Registry::open(&config).unwrap();

        let mut head = request(Method::Put, "/api/v1/packages/demo/1.0.0", Some(TOKEN));
        assert_eq!(registry.handle(&head, &mut Untouchable).status, 411);
        head.content_length = Some(archive.len() as u64);
        assert_eq!(registry.handle(&head, &mut Untouchable).status, 413);
    }

    #[test]
    fn upload_shorter_than_announced_is_refused() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        let archive = package("demo", "1.0.0");
        let mut head = request(Method::Put, "/api/v1/packages/demo/1.0.0", Some(TOKEN));
        head.content_length = Some(archive.len() as u64 + 1);

        let (status, _) = answer(registry.handle(&head, &mut &archive[..]));
        assert_eq!(status, 400);
        assert_eq!(get(&registry, "/index/de/mo/demo").0, 404);
    }

    #[test]
    fn yank_and_unyank_flip_the_flag() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        put(&registry, "/api/v1/packages/demo/1.0.0", Some(TOKEN), &package("demo", "1.0.0"));
        let yanked = |registry: &Registry| {
            let (_, index) = get(registry, "/index/de/mo/demo");
            parse_index(&String::from_utf8(index).unwrap()).unwrap()[0].yanked
        };
        let target = "/api/v1/packages/demo/1.0.0/yank";

        assert!(!yanked(&registry));
        assert_eq!(send(&registry, &request(Method::Put, target, Some(TOKEN))).0, 200);
        assert!(yanked(&registry));
        assert_eq!(send(&registry, &request(Method::Delete, target, Some(TOKEN))).0, 200);
        assert!(!yanked(&registry));

        for missing in ["/api/v1/packages/demo/9.9.9/yank", "/api/v1/packages/other/1.0.0/yank"] {
            assert_eq!(send(&registry, &request(Method::Put, missing, Some(TOKEN))).0, 404);
            assert_eq!(send(&registry, &request(Method::Delete, missing, Some(TOKEN))).0, 404);
        }
    }

    #[test]
    fn unknown_things_are_not_found_and_wrong_methods_not_allowed() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        for target in [
            "/",
            "/index/de/mo/demo",
            "/archives/demo/1.0.0/demo-1.0.0.fracht",
            "/index/../../etc/passwd",
            "/favicon.ico",
        ] {
            assert_eq!(get(&registry, target).0, 404, "{target}");
        }
        let response =
            registry.handle(&request(Method::Delete, "/index/config.json", None), &mut io::empty());
        assert_eq!(response.status, 405);
        assert_eq!(response.headers, [("Allow", "GET, HEAD")]);
    }

    #[test]
    fn storage_failure_is_an_internal_error_without_details() {
        let dir = TestDir::new();
        let registry = registry(&dir);
        let index_file = dir.path().join("index/de/mo/demo");
        std::fs::create_dir_all(index_file.parent().unwrap()).unwrap();
        std::fs::write(&index_file, "{broken\n").unwrap();

        let archive = package("demo", "1.0.0");
        let mut head = request(Method::Put, "/api/v1/packages/demo/1.0.0", Some(TOKEN));
        head.content_length = Some(archive.len() as u64);
        let response = registry.handle(&head, &mut &archive[..]);

        assert_eq!(response.status, 500);
        let failure = response.failure.clone().unwrap();
        assert!(failure.contains("demo` is damaged"), "{failure}");
        let (_, body) = answer(response);
        assert!(!String::from_utf8(body).unwrap().contains("index"));
    }

    #[test]
    fn upload_waits_for_a_place_and_is_refused_if_none_comes_free() {
        let dir = TestDir::new();
        let mut registry = registry(&dir);
        registry.uploads = Uploads::new(Duration::ZERO);
        let first = registry.uploads.take().unwrap();
        let _second = registry.uploads.take().unwrap();

        let mut head = request(Method::Put, "/api/v1/packages/demo/1.0.0", Some(TOKEN));
        head.content_length = Some(10);
        let response = registry.handle(&head, &mut Untouchable);
        assert_eq!(response.status, 503);
        assert_eq!(response.headers, [("Retry-After", "30")]);
        let (_, body) = answer(response);
        assert_eq!(
            String::from_utf8(body).unwrap(),
            "the registry has been taking in 2 other uploads for 30 seconds; try again later\n"
        );

        drop(first);
        let archive = package("demo", "1.0.0");
        let (status, body) = put(&registry, "/api/v1/packages/demo/1.0.0", Some(TOKEN), &archive);
        assert_eq!((status, body.as_str()), (201, "published demo 1.0.0\n"));
    }
}
