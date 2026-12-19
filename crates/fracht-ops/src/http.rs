//! Fetching and sending over HTTP(S), and reading `file://` URLs and plain
//! paths the same way, so a registry can be a server or a directory.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fracht_core::settings::Settings;
use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig, parse_pem};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REDIRECTS: usize = 10;
const MAX_BODY_BYTES: u64 = 1024 * 1024 * 1024;

/// A header that authenticates requests to one host.
pub type AuthHeader = (String, String);

pub struct Http {
    agent: ureq::Agent,
    settings: Settings,
    offline: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("{url} is needed but `--offline` forbids the network")]
    Offline { url: String },
    #[error("{url}: {message}")]
    Transport { url: String, message: String },
    #[error("{url}: the server answered {status}{}", if detail.is_empty() { String::new() } else { format!(": {detail}") })]
    Status { url: String, status: u16, detail: String, authenticated: bool, mirrored: bool },
    #[error("{url}: more than {MAX_REDIRECTS} redirects")]
    TooManyRedirects { url: String },
    #[error("cannot read {}: {source}", path.display())]
    File { path: PathBuf, source: io::Error },
    #[error("cannot use the certificate bundle {}: {message}", path.display())]
    CaBundle { path: PathBuf, message: String },
    #[error("invalid proxy `{proxy}`: {message}")]
    Proxy { proxy: String, message: String },
}

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    /// The URL that answered, after any redirects.
    pub url: String,
    /// Whether the request to that URL carried the credentials.
    pub authenticated: bool,
    /// Whether `[mirrors]` sent the request to another origin than the one asked for.
    pub mirrored: bool,
}

impl Http {
    pub fn new(settings: Settings, offline: bool) -> Result<Self, HttpError> {
        #[expect(
            deprecated,
            reason = "ring only lacks post-quantum key exchange; aws-lc, the alternative, does not build for i686-musl"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls = TlsConfig::builder().unversioned_rustls_crypto_provider(provider);
        let bundle =
            settings.http.ca_bundle.clone().or_else(|| std::env::var("SSL_CERT_FILE").ok());
        if let Some(bundle) = bundle.filter(|path| !path.is_empty()) {
            tls = tls.root_certs(root_certificates(Path::new(&bundle))?);
        }

        let timeout = settings.http.timeout_seconds.map_or(DEFAULT_TIMEOUT, Duration::from_secs);
        let mut config = ureq::Agent::config_builder()
            .tls_config(tls.build())
            .timeout_global(Some(timeout))
            // Redirects are followed here, to decide per hop whether credentials may go along.
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(concat!("fracht/", env!("CARGO_PKG_VERSION")));
        if let Some(proxy) = &settings.http.proxy {
            let parsed = ureq::Proxy::new(proxy).map_err(|error| HttpError::Proxy {
                proxy: proxy.clone(),
                message: error.to_string(),
            })?;
            config = config.proxy(Some(parsed));
        }
        Ok(Self { agent: config.build().new_agent(), settings, offline })
    }

    pub fn offline(&self) -> bool {
        self.offline
    }

    /// The body, or `None` if the server or directory has no such file.
    pub fn get(&self, url: &str, auth: Option<&AuthHeader>) -> Result<Option<Vec<u8>>, HttpError> {
        let target = self.settings.mirrored(url);
        if let Some(path) = local_path(&target) {
            return match fs::read(&path) {
                Ok(contents) => Ok(Some(contents)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(source) => Err(HttpError::File { path, source }),
            };
        }
        let response = self.request("GET", url, &target, auth, None)?;
        match response.status {
            200 => Ok(Some(response.body)),
            404 | 410 => Ok(None),
            status => {
                let detail =
                    server_message(&response.body).unwrap_or_else(|| first_line(&response.body));
                let Response { url, authenticated, mirrored, .. } = response;
                Err(HttpError::Status { url, status, detail, authenticated, mirrored })
            }
        }
    }

    /// Sends a body and returns whatever the server answers; the caller judges the status.
    pub fn send(
        &self,
        method: &str,
        url: &str,
        auth: Option<&AuthHeader>,
        body: &[u8],
    ) -> Result<Response, HttpError> {
        self.request(method, url, &self.settings.mirrored(url), auth, Some(body))
    }

    /// `auth` belongs to the origin of `requested`; `url` is where `[mirrors]` sends it.
    fn request(
        &self,
        method: &str,
        requested: &str,
        url: &str,
        auth: Option<&AuthHeader>,
        body: Option<&[u8]>,
    ) -> Result<Response, HttpError> {
        if self.offline {
            return Err(HttpError::Offline { url: url.to_owned() });
        }
        let mirrored = !same_origin(url, requested);
        let transport = |url: &str| {
            let url = url.to_owned();
            move |error: ureq::Error| HttpError::Transport { url, message: error.to_string() }
        };
        let mut current = url.to_owned();
        for _ in 0..=MAX_REDIRECTS {
            let mut request = ureq::http::Request::builder().method(method).uri(&current);
            // Credentials belong to the host they were issued for and follow
            // neither a mirror nor a redirect elsewhere.
            let credentials = auth.filter(|_| same_origin(&current, requested));
            if let Some((name, value)) = credentials {
                request = request.header(name, value);
            }
            let request = request.body(body.unwrap_or_default()).map_err(|error| {
                HttpError::Transport { url: current.clone(), message: error.to_string() }
            })?;
            let mut response = self.agent.run(request).map_err(transport(&current))?;
            let status = response.status().as_u16();

            let location = response.headers().get("location").and_then(|value| value.to_str().ok());
            if let (301 | 302 | 303 | 307 | 308, Some(location)) = (status, location) {
                current = resolve(&current, location);
                continue;
            }
            let body = response
                .body_mut()
                .with_config()
                .limit(MAX_BODY_BYTES)
                .read_to_vec()
                .map_err(transport(&current))?;
            return Ok(Response {
                status,
                body,
                url: current,
                authenticated: credentials.is_some(),
                mirrored,
            });
        }
        Err(HttpError::TooManyRedirects { url: url.to_owned() })
    }
}

fn root_certificates(path: &Path) -> Result<RootCerts, HttpError> {
    let invalid = |message: String| HttpError::CaBundle { path: path.to_owned(), message };
    let pem = fs::read(path).map_err(|error| invalid(error.to_string()))?;
    let mut certificates: Vec<Certificate<'static>> = Vec::new();
    for item in parse_pem(&pem) {
        if let PemItem::Certificate(certificate) =
            item.map_err(|error| invalid(error.to_string()))?
        {
            certificates.push(certificate);
        }
    }
    if certificates.is_empty() {
        return Err(invalid("it contains no certificate".to_owned()));
    }
    Ok(RootCerts::new_with_certs(&certificates))
}

/// The file a `file://` URL or a plain path names; `None` for network URLs.
pub fn local_path(url: &str) -> Option<PathBuf> {
    match url.strip_prefix("file://") {
        Some(path) => Some(PathBuf::from(path)),
        None => (!url.contains("://")).then(|| PathBuf::from(url)),
    }
}

/// Scheme, host and port: what credentials are bound to.
pub fn origin(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |at| at + 3);
    let end = url[after_scheme..].find('/').map_or(url.len(), |at| after_scheme + at);
    &url[..end]
}

/// Host names are case-insensitive, and so is the scheme.
pub fn same_origin(a: &str, b: &str) -> bool {
    origin(a).eq_ignore_ascii_case(origin(b))
}

fn resolve(base: &str, location: &str) -> String {
    if location.contains("://") {
        location.to_owned()
    } else if location.starts_with('/') {
        format!("{}{location}", origin(base))
    } else {
        join(base, location)
    }
}

/// `relative` seen from the directory of `base`, for URLs and paths alike.
pub fn join(base: &str, relative: &str) -> String {
    let directory_end = base.rfind('/').map_or(0, |at| at + 1);
    let joined =
        format!("{}{relative}", &base[..directory_end.max(origin(base).len().min(base.len()))]);
    if local_path(base).is_some() { joined } else { without_dot_segments(&joined) }
}

/// Resolves `.` and `..` in the path of a URL, as RFC 3986 asks of the
/// client: servers such as Artifactory take them literally and answer 404.
fn without_dot_segments(url: &str) -> String {
    let origin = origin(url);
    let rest = &url[origin.len()..];
    let (path, suffix) = rest.find(['?', '#']).map_or((rest, ""), |at| rest.split_at(at));
    if path.is_empty() {
        return url.to_owned();
    }
    let segments: Vec<&str> = path.split('/').skip(1).collect();
    let mut kept: Vec<&str> = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        if !matches!(*segment, "." | "..") {
            kept.push(segment);
            continue;
        }
        if *segment == ".." {
            kept.pop();
        }
        if index + 1 == segments.len() {
            kept.push("");
        }
    }
    format!("{origin}/{}{suffix}", kept.join("/"))
}

fn first_line(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    text.lines().next().unwrap_or_default().chars().take(200).collect()
}

/// The message of an error body in JSON, as Artifactory
/// (`{"errors":[{"message":...}]}`) and others (`{"message":...}`) send it.
pub fn server_message(body: &[u8]) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(body).ok()?;
    let text = |value: &serde_json::Value| value.as_str().map(|text| text.trim().to_owned());
    let messages: Vec<String> = match json.get("errors").and_then(|errors| errors.as_array()) {
        Some(errors) => errors.iter().filter_map(|error| text(error.get("message")?)).collect(),
        None => json.get("message").and_then(text).into_iter().collect(),
    };
    let joined = messages.join("; ");
    (!joined.is_empty()).then_some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_is_scheme_host_and_port() {
        assert_eq!(origin("https://a.example:8443/x/y"), "https://a.example:8443");
        assert_eq!(origin("https://a.example"), "https://a.example");
        assert!(same_origin("https://A.example/x", "HTTPS://a.example/y"));
        assert!(!same_origin("https://a.example/x", "https://a.example:8443/x"));
        assert!(!same_origin("https://a.example/x", "http://a.example/x"));
    }

    #[test]
    fn redirect_targets_resolve_against_the_request() {
        let base = "https://a.example/dir/file";
        assert_eq!(resolve(base, "https://b.example/z"), "https://b.example/z");
        assert_eq!(resolve(base, "/z"), "https://a.example/z");
        assert_eq!(resolve(base, "z"), "https://a.example/dir/z");
    }

    #[test]
    fn local_and_network_locations_are_told_apart() {
        assert_eq!(
            local_path("file:///srv/registry/config.json"),
            Some("/srv/registry/config.json".into())
        );
        assert_eq!(local_path("/srv/registry"), Some("/srv/registry".into()));
        assert_eq!(local_path("https://a.example/x"), None);
    }

    #[test]
    fn dot_segments_of_urls_are_resolved_and_those_of_paths_kept() {
        let base = "https://a.example/artifactory/repo/index/";
        assert_eq!(
            join(base, "../archives/x.fracht"),
            "https://a.example/artifactory/repo/archives/x.fracht"
        );
        assert_eq!(
            join(base, "./a/../b?q=../c"),
            "https://a.example/artifactory/repo/index/b?q=../c"
        );
        assert_eq!(join(base, "../../../../x"), "https://a.example/x");
        assert_eq!(join(base, "a/.."), "https://a.example/artifactory/repo/index/");
        assert_eq!(resolve("https://a.example/d/f", "../z"), "https://a.example/z");
        assert_eq!(join("file:///srv/index/", "../x"), "file:///srv/index/../x");
    }

    #[test]
    fn json_error_bodies_are_reduced_to_their_messages() {
        let artifactory = b"{\n  \"errors\" : [ {\n    \"status\" : 401,\n    \"message\" : \"Authentication is required\"\n  } ]\n}";
        assert_eq!(server_message(artifactory).as_deref(), Some("Authentication is required"));
        assert_eq!(server_message(br#"{"message":"not found"}"#).as_deref(), Some("not found"));
        assert_eq!(server_message(b"plain text"), None);
        assert_eq!(server_message(br#"{"errors":[]}"#), None);
        assert_eq!(server_message(b"[1]"), None);
    }

    #[test]
    fn joining_keeps_the_directory_of_the_base() {
        assert_eq!(
            join("https://a.example/index/", "fm/t-/fmt"),
            "https://a.example/index/fm/t-/fmt"
        );
        assert_eq!(
            join("/srv/registry/index/", "../archives/x.fracht"),
            "/srv/registry/index/../archives/x.fracht"
        );
    }
}
