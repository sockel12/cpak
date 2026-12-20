//! The client side of the registry protocol (see the protocol reference in
//! the documentation): index lookups, archive downloads, publishing.

use std::cell::OnceCell;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::time::Duration;

use fracht_core::checksum::Sha256;
use fracht_core::index::{self, ChangeState, IndexChange, IndexEntry, IndexError, RegistryConfig};
use fracht_core::name::PackageName;
use fracht_core::settings::CredentialError;
use fracht_core::version::Version;
use fracht_core::{archive, brand};

use crate::fsx::{self, IoError};
use crate::http::{self, AuthHeader, HttpError};
use crate::session::Session;
use crate::store;

const CONFIG_FILE: &str = "config.json";
/// Hexadecimal digits of an archive's checksum in the name of its unpacked
/// directory: 128 bits, too many to find two archives that share them.
const SOURCE_DIGEST_LENGTH: usize = 32;
const INDEX_WRITES: u32 = 6;
/// How long a written index file has to stay as written. Another writer
/// replaces it only within the moment between its own read and write, which
/// is one round trip; this is many of them.
const SETTLE: Duration = Duration::from_millis(250);

/// What writing the index took beyond the plan.
#[derive(Debug, Default)]
pub struct Written {
    /// Times the index file or the archive had to be written again because
    /// another writer changed it at the same moment.
    pub rewrites: u32,
    /// An earlier publish of the same archive had stopped after its claim.
    pub resumed: bool,
}

struct IndexFile {
    entries: Vec<IndexEntry>,
    etag: Option<String>,
    exists: bool,
}

/// Up to a tenth of a second of randomness, so that writers that collided do not collide again.
fn jitter() -> Duration {
    let random = RandomState::new().build_hasher().finish();
    Duration::from_millis(random % 100)
}

fn pause(attempt: u32) -> Duration {
    Duration::from_millis(50 * u64::from(attempt)) + jitter()
}

fn settle() -> Duration {
    SETTLE + jitter()
}

/// Whether `answered` is `index` with https instead of http, on any port.
fn moved_to_https(index: &str, answered: &str) -> bool {
    let host = |origin: &str| {
        let authority = origin.split_once("://").map_or(origin, |(_, rest)| rest);
        authority.rsplit_once(':').map_or(authority, |(host, _)| host).to_ascii_lowercase()
    };
    index.starts_with("http://")
        && answered.starts_with("https://")
        && host(index) == host(answered)
}

pub struct RegistryClient<'a> {
    name: String,
    /// Ends with `/`.
    index: String,
    /// A missing credential only matters once the registry asks for one.
    auth: Result<Option<AuthHeader>, CredentialError>,
    session: &'a Session,
    config: OnceCell<RegistryConfig>,
}

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error(transparent)]
    Credential(#[from] CredentialError),
    #[error(
        "`{package}` is to come from registry `{registry}`, which is not configured\n  add [registries.{registry}] with its `index` to config.toml"
    )]
    NotConfigured { registry: String, package: PackageName },
    #[error("registry `{registry}`: {source}")]
    Http { registry: String, source: HttpError },
    #[error("registry `{registry}`: {source}\n  {reason}")]
    Denied { registry: String, source: HttpError, reason: String },
    #[error("registry `{registry}` has no {CONFIG_FILE} at {index}\n  {hint}")]
    NoConfig { registry: String, index: String, hint: String },
    #[error("registry `{registry}`: {CONFIG_FILE} is invalid: {message}")]
    InvalidConfig { registry: String, message: String },
    #[error("registry `{registry}`: the index of `{package}` is invalid: {source}")]
    InvalidIndex { registry: String, package: PackageName, source: IndexError },
    #[error("registry `{registry}` has no archive for {package} {version} at {url}")]
    NoArchive { registry: String, package: PackageName, version: Version, url: String },
    #[error(
        "{package} {version} from registry `{registry}` has the checksum {actual}, but its index says {expected}\n  the download is damaged or the archive was replaced"
    )]
    Checksum {
        registry: String,
        package: PackageName,
        version: Version,
        expected: Sha256,
        actual: Sha256,
    },
    #[error("{package} {version} from registry `{registry}`: {source}")]
    Archive {
        registry: String,
        package: PackageName,
        version: Version,
        source: archive::ArchiveError,
    },
    #[error("registry `{registry}` does not accept uploads: its {CONFIG_FILE} names no `api`")]
    NoApi { registry: String },
    #[error("registry `{registry}` refused {package} {version} ({status}): {detail}")]
    Refused {
        registry: String,
        package: PackageName,
        version: Version,
        status: u16,
        detail: String,
    },
    #[error(
        "registry `{registry}` refused {package} {version} (409): someone else published this version at the same moment, with the archive {sha256}"
    )]
    VersionTaken { registry: String, package: PackageName, version: Version, sha256: Sha256 },
    #[error(
        "registry `{registry}` refused {package} {version} (404): this version is not in the registry"
    )]
    NoSuchVersion { registry: String, package: PackageName, version: Version },
    #[error(
        "registry `{registry}` refused {package} {version} (409): this version is already published and versions are immutable"
    )]
    AlreadyPublished { registry: String, package: PackageName, version: Version },
    #[error(
        "registry `{registry}` refused {package} {version} (409): this version is published and yanked; `fracht yank --undo` puts it back"
    )]
    PublishedAndYanked { registry: String, package: PackageName, version: Version },
    #[error(
        "registry `{registry}` refused {package} {version} (409): {url} changed under every one of {attempts} attempts to write it; \
         other publishes or yanks of {package} are running, try again once they are done"
    )]
    IndexContended {
        registry: String,
        package: PackageName,
        version: Version,
        url: String,
        attempts: u32,
    },
    #[error(
        "{source}\n  the archive at {archive_url} is now this one, which does not match the index; \
         whoever published the other one must upload it again, or yank the version"
    )]
    ArchiveReplaced { source: Box<RegistryError>, archive_url: String },
    #[error(transparent)]
    Io(#[from] IoError),
}

impl<'a> RegistryClient<'a> {
    pub(crate) fn new(
        name: &str,
        index: &str,
        auth: Result<Option<AuthHeader>, CredentialError>,
        session: &'a Session,
    ) -> Self {
        let index = format!("{}/", index.trim_end_matches('/'));
        Self { name: name.to_owned(), index, auth, session, config: OnceCell::new() }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn cache(&self) -> Result<PathBuf, IoError> {
        self.session.home.registry_cache(&self.name)
    }

    /// Credentials go to the host of the index only: a `dl` or `api` that
    /// the registry's config names elsewhere does not get to see them.
    fn auth_for(&self, url: &str) -> Option<&AuthHeader> {
        let auth = self.auth.as_ref().ok()?.as_ref()?;
        http::same_origin(url, &self.index).then_some(auth)
    }

    /// `url`, and the URL it stands for if `[mirrors]` rewrote it.
    fn shown(&self, url: &str) -> String {
        match self.session.settings.mirrored(url) {
            mirrored if mirrored == url => mirrored,
            mirrored => format!("{mirrored} (the mirror of {url})"),
        }
    }

    /// What went with a request answered with 401 or 403 from `url`.
    fn denied_reason(&self, authenticated: bool, mirrored: bool, url: &str) -> String {
        match &self.auth {
            Err(missing) => missing.to_string(),
            Ok(None) => format!(
                "no credentials were sent: registry `{}` has no `auth` in config.toml",
                self.name
            ),
            Ok(Some(_)) if !authenticated && mirrored => format!(
                "the credentials of registry `{}` are sent only to {}, where its index is, \
                 and not to mirrors on other hosts\n  \
                 to use a mirror of a private registry, configure the mirror as the registry's `index`",
                self.name,
                http::origin(&self.index)
            ),
            Ok(Some(_)) if !authenticated => {
                let index = http::origin(&self.index);
                let mut reason = format!(
                    "the credentials of registry `{}` are sent only to {index}, where its index is",
                    self.name
                );
                if moved_to_https(index, http::origin(url)) {
                    reason.push_str("\n  if the registry moved to https, use https in its `index`");
                }
                reason
            }
            Ok(Some(_)) => format!(
                "the credentials of registry `{}` were sent but not accepted; \
                 check that they are valid and allowed to do this",
                self.name
            ),
        }
    }

    fn http_error(&self) -> impl Fn(HttpError) -> RegistryError + '_ {
        move |source| {
            let registry = self.name.clone();
            match source {
                HttpError::Status {
                    ref url, status: 401 | 403, authenticated, mirrored, ..
                } => {
                    let reason = self.denied_reason(authenticated, mirrored, url);
                    RegistryError::Denied { registry, source, reason }
                }
                source => RegistryError::Http { registry, source },
            }
        }
    }

    fn get(&self, url: &str) -> Result<Option<Vec<u8>>, RegistryError> {
        self.session.http.get(url, self.auth_for(url)).map_err(self.http_error())
    }

    /// Every published version of a package; empty if the registry does not
    /// have it. The copy kept from an earlier lookup is used without asking
    /// the registry if `cache_suffices` accepts it, and whenever offline.
    pub fn entries(
        &self,
        package: &PackageName,
        cache_suffices: impl Fn(&[IndexEntry]) -> bool,
    ) -> Result<Vec<IndexEntry>, RegistryError> {
        let relative = index::index_path(package);
        let cache_file = self.cache()?.join("index").join(&relative);
        let parse = |text: &str| {
            index::parse_index(text).map_err(|source| RegistryError::InvalidIndex {
                registry: self.name.clone(),
                package: package.clone(),
                source,
            })
        };
        let cached = fsx::read_to_string(&cache_file).ok().and_then(|text| parse(&text).ok());
        if let Some(cached) =
            cached.filter(|entries| self.session.http.offline() || cache_suffices(entries))
        {
            return Ok(cached);
        }

        let url = format!("{}{relative}", self.index);
        let Some(body) = self.get(&url)? else {
            // A host that hides private files answers 404 for everything, which
            // would otherwise read as "no such package".
            self.config()?;
            fsx::write(&cache_file, b"")?;
            return Ok(Vec::new());
        };
        let text = String::from_utf8_lossy(&body);
        let entries = parse(&text)?;
        fsx::write(&cache_file, text.as_bytes())?;
        Ok(entries)
    }

    fn config(&self) -> Result<&RegistryConfig, RegistryError> {
        if let Some(config) = self.config.get() {
            return Ok(config);
        }
        let cache_file = self.cache()?.join(CONFIG_FILE);
        let url = format!("{}{CONFIG_FILE}", self.index);
        let body = match self.session.http.get(&url, self.auth_for(&url)) {
            Ok(Some(body)) => {
                fsx::write(&cache_file, &body)?;
                body
            }
            Ok(None) => {
                return Err(RegistryError::NoConfig {
                    registry: self.name.clone(),
                    index: self.shown(&self.index),
                    hint: self.no_config_hint(),
                });
            }
            Err(HttpError::Offline { .. }) if cache_file.is_file() => fsx::read(&cache_file)?,
            Err(error) => return Err(self.http_error()(error)),
        };
        let config: RegistryConfig = serde_json::from_slice(&body).map_err(|error| {
            RegistryError::InvalidConfig { registry: self.name.clone(), message: error.to_string() }
        })?;
        Ok(self.config.get_or_init(|| config))
    }

    fn no_config_hint(&self) -> String {
        let check = format!("check `index` under [registries.{}] in config.toml", self.name);
        match &self.auth {
            _ if http::local_path(&self.index).is_some() => format!(
                "write it once by hand, as described under \"Registry hosting\" in the documentation, or {check}"
            ),
            Err(missing) => format!(
                "{check}; a private registry can also look empty to requests without credentials, and none were sent:\n  {missing}"
            ),
            Ok(None) => format!(
                "{check}; if the registry is private, also set `auth` there and give it a token"
            ),
            Ok(Some(_))
                if !http::same_origin(
                    &self.session.settings.mirrored(&self.index),
                    &self.index,
                ) =>
            {
                format!(
                    "{check}; [mirrors] sends it to another host, and credentials are not sent to mirrors on other hosts\n  \
                     to use a mirror of a private registry, configure the mirror as the registry's `index`"
                )
            }
            Ok(Some(_)) => format!("{check}, and that its token may read the index"),
        }
    }

    /// The archive of one version, from the cache or the registry, checked against the index.
    pub fn archive(&self, entry: &IndexEntry) -> Result<Vec<u8>, RegistryError> {
        let file_name = format!("{}-{}.{}", entry.name, entry.vers, brand::ARCHIVE_EXTENSION);
        let cache_file = self.cache()?.join("archives").join(file_name);
        if let Ok(cached) = fsx::read(&cache_file)
            && Sha256::of(&cached) == entry.sha256
        {
            return Ok(cached);
        }
        let url = self.archive_url(entry)?;

        let bytes = self.get(&url)?.ok_or_else(|| RegistryError::NoArchive {
            registry: self.name.clone(),
            package: entry.name.clone(),
            version: entry.vers.clone(),
            url: self.shown(&url),
        })?;
        let actual = Sha256::of(&bytes);
        if actual != entry.sha256 {
            return Err(RegistryError::Checksum {
                registry: self.name.clone(),
                package: entry.name.clone(),
                version: entry.vers.clone(),
                expected: entry.sha256.clone(),
                actual,
            });
        }
        fsx::write(&cache_file, &bytes)?;
        Ok(bytes)
    }

    /// Makes the source of one version available on disk and returns its directory.
    pub fn source(&self, entry: &IndexEntry) -> Result<PathBuf, RegistryError> {
        // Named after the archive too: a registry that serves another archive
        // under the same version must not be answered with the old sources.
        let digest = &entry.sha256.as_str()[..SOURCE_DIGEST_LENGTH];
        let id = format!("{}-{}-{digest}", entry.name, entry.vers);
        let destination = self.session.home.sources()?.join(&self.name).join(id);
        if !destination.is_dir() {
            let entries = archive::unpack(&self.archive(entry)?).map_err(|source| {
                RegistryError::Archive {
                    registry: self.name.clone(),
                    package: entry.name.clone(),
                    version: entry.vers.clone(),
                    source,
                }
            })?;
            store::place(&destination, &entries)?;
        }
        Ok(destination)
    }

    fn archive_url(&self, entry: &IndexEntry) -> Result<String, RegistryError> {
        let template = self.config()?.download_url(entry);
        // A registry that is a plain directory can name its archives relative to the index.
        let relative = !template.contains("://") && !template.starts_with('/');
        Ok(if relative { http::join(&self.index, &template) } else { template })
    }

    /// Publishes through the registry's API if it has one. Otherwise the
    /// registry is plain storage, and fracht writes it itself: it reserves
    /// the version with a yanked line in the index file, uploads the archive,
    /// and then completes the line. A loser of a race for the same version
    /// thus uploads nothing, and nobody resolves to a version whose archive is
    /// not there yet.
    pub fn publish(&self, entry: &IndexEntry, archive: &[u8]) -> Result<Written, RegistryError> {
        let (name, version) = (&entry.name, &entry.vers);
        let mut written = Written::default();
        if let Some(api) = self.api()? {
            let url = format!("{api}/api/v1/packages/{name}/{version}");
            self.send("PUT", &url, archive, name, version, &[])?;
            return Ok(written);
        }
        let archive_url = self.archive_url(entry)?;
        let published = self.entries(name, |_| false)?;
        if let Some(known) = published.iter().find(|known| known.vers == *version) {
            let mine = known.sha256 == entry.sha256;
            if !mine || self.archive_is(&archive_url, &entry.sha256)? {
                let (registry, package, version) =
                    (self.name.clone(), name.clone(), version.clone());
                return Err(if mine && known.yanked {
                    RegistryError::PublishedAndYanked { registry, package, version }
                } else {
                    RegistryError::AlreadyPublished { registry, package, version }
                });
            }
            written.resumed = true;
        } else {
            self.update_index(&IndexChange::Claim(entry), name, version, &mut written)?;
        }
        if let Err(error) = self.send("PUT", &archive_url, archive, name, version, &[]) {
            if !written.resumed {
                // Best effort: if the claim stays, the next publish of the same archive finishes it.
                let _ =
                    self.update_index(&IndexChange::Withdraw(entry), name, version, &mut written);
            }
            return Err(error);
        }
        self.update_index(&IndexChange::Complete(entry), name, version, &mut written)
            .map_err(|error| self.after_upload(error, &archive_url, entry))?;
        // Only somebody racing for the same version can have replaced the archive since.
        if !self.archive_is(&archive_url, &entry.sha256)? {
            written.rewrites += 1;
            self.send("PUT", &archive_url, archive, name, version, &[])?;
        }
        Ok(written)
    }

    /// An error after the own archive was uploaded: if the index names
    /// another archive for the version, the upload may have replaced it.
    fn after_upload(
        &self,
        error: RegistryError,
        archive_url: &str,
        entry: &IndexEntry,
    ) -> RegistryError {
        let contested = matches!(
            error,
            RegistryError::VersionTaken { .. } | RegistryError::IndexContended { .. }
        );
        if contested && self.archive_is(archive_url, &entry.sha256).unwrap_or(true) {
            let archive_url = archive_url.to_owned();
            return RegistryError::ArchiveReplaced { source: Box::new(error), archive_url };
        }
        error
    }

    fn archive_is(&self, url: &str, sha256: &Sha256) -> Result<bool, RegistryError> {
        Ok(self.get(url)?.is_some_and(|bytes| Sha256::of(&bytes) == *sha256))
    }

    /// Marks a version as one that new resolutions pass over, or takes the mark back.
    pub fn set_yanked(
        &self,
        name: &PackageName,
        version: &Version,
        yanked: bool,
    ) -> Result<Written, RegistryError> {
        let mut written = Written::default();
        if let Some(api) = self.api()? {
            let method = if yanked { "PUT" } else { "DELETE" };
            let url = format!("{api}/api/v1/packages/{name}/{version}/yank");
            self.send(method, &url, &[], name, version, &[])?;
            return Ok(written);
        }
        let change = IndexChange::Yank { version, yanked };
        self.update_index(&change, name, version, &mut written)?;
        Ok(written)
    }

    fn api(&self) -> Result<Option<String>, RegistryError> {
        Ok(self.config()?.api.as_ref().map(|api| api.trim_end_matches('/').to_owned()))
    }

    /// Reads the index file, applies `change`, writes it back with the
    /// condition that it has not changed since if the host supports that, and
    /// reads it again, twice, to see that no other writer replaced it with a
    /// copy that lacks the change. If one did, it starts over.
    fn update_index(
        &self,
        change: &IndexChange<'_>,
        name: &PackageName,
        version: &Version,
        written: &mut Written,
    ) -> Result<(), RegistryError> {
        let url = format!("{}{}", self.index, index::index_path(name));
        for attempt in 0..INDEX_WRITES {
            if attempt > 0 {
                written.rewrites += 1;
                std::thread::sleep(pause(attempt));
            }
            let current = self.read_index(&url, name)?;
            let mut entries = current.entries;
            self.expect_holds(change.apply(&mut entries), name, version)?;
            let lines: String = entries.iter().map(|entry| entry.to_line() + "\n").collect();
            let condition = match (current.exists, current.etag.as_deref()) {
                (false, _) => Some(("If-None-Match", "*")),
                (true, Some(tag)) => Some(("If-Match", tag)),
                (true, None) => None,
            };
            let conditions: Vec<(&str, &str)> = condition.into_iter().collect();
            match self.send("PUT", &url, lines.as_bytes(), name, version, &conditions) {
                Err(RegistryError::Refused { status: 412, .. }) => continue,
                result => result?,
            }
            if !self.index_shows(change, &url, name, version)? {
                continue;
            }
            std::thread::sleep(settle());
            if self.index_shows(change, &url, name, version)? {
                return Ok(());
            }
        }
        Err(RegistryError::IndexContended {
            registry: self.name.clone(),
            package: name.clone(),
            version: version.clone(),
            url,
            attempts: INDEX_WRITES,
        })
    }

    fn index_shows(
        &self,
        change: &IndexChange<'_>,
        url: &str,
        name: &PackageName,
        version: &Version,
    ) -> Result<bool, RegistryError> {
        match change.check(&self.read_index(url, name)?.entries) {
            ChangeState::Missing => Ok(false),
            state => self.expect_holds(state, name, version).map(|()| true),
        }
    }

    fn expect_holds(
        &self,
        state: ChangeState,
        name: &PackageName,
        version: &Version,
    ) -> Result<(), RegistryError> {
        let (registry, package, version) = (self.name.clone(), name.clone(), version.clone());
        match state {
            ChangeState::Holds | ChangeState::Missing => Ok(()),
            ChangeState::NoSuchVersion => {
                Err(RegistryError::NoSuchVersion { registry, package, version })
            }
            ChangeState::Taken { sha256 } => {
                Err(RegistryError::VersionTaken { registry, package, version, sha256 })
            }
        }
    }

    /// The index file as it is now, past any cache.
    fn read_index(&self, url: &str, name: &PackageName) -> Result<IndexFile, RegistryError> {
        let fetched =
            self.session.http.fetch(url, self.auth_for(url)).map_err(self.http_error())?;
        let Some(fetched) = fetched else {
            return Ok(IndexFile { entries: Vec::new(), etag: None, exists: false });
        };
        let entries =
            index::parse_index(&String::from_utf8_lossy(&fetched.body)).map_err(|source| {
                RegistryError::InvalidIndex {
                    registry: self.name.clone(),
                    package: name.clone(),
                    source,
                }
            })?;
        Ok(IndexFile { entries, etag: fetched.etag, exists: true })
    }

    fn send(
        &self,
        method: &str,
        url: &str,
        body: &[u8],
        name: &PackageName,
        version: &Version,
        headers: &[(&str, &str)],
    ) -> Result<(), RegistryError> {
        if let Some(path) = http::local_path(url) {
            return Ok(fsx::write(&path, body)?);
        }
        if let Err(missing) = &self.auth {
            return Err(missing.clone().into());
        }
        let auth = self.auth_for(url);
        let response =
            self.session.http.send(method, url, auth, body, headers).map_err(self.http_error())?;
        match response.status {
            200 | 201 | 204 => Ok(()),
            status => {
                let mut detail = http::server_message(&response.body)
                    .unwrap_or_else(|| String::from_utf8_lossy(&response.body).trim().to_owned());
                if status == 405 {
                    detail = format!(
                        "{} does not accept {method}, so fracht cannot write this registry itself\n  \
                         change the index by hand, as described under \"Registry hosting\" in the documentation",
                        response.url
                    );
                } else if detail.is_empty() {
                    detail = format!("{method} {} was refused without a reason", response.url);
                }
                if matches!(status, 401 | 403) {
                    let reason = self.denied_reason(
                        response.authenticated,
                        response.mirrored,
                        &response.url,
                    );
                    detail = format!("{detail}\n  {reason}");
                }
                Err(self.refused(name, version, status, detail))
            }
        }
    }

    fn refused(
        &self,
        name: &PackageName,
        version: &Version,
        status: u16,
        detail: String,
    ) -> RegistryError {
        RegistryError::Refused {
            registry: self.name.clone(),
            package: name.clone(),
            version: version.clone(),
            status,
            detail,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::moved_to_https;

    #[test]
    fn an_https_answer_from_the_host_of_an_http_index_is_a_move() {
        assert!(moved_to_https("http://registry.example", "https://registry.example"));
        assert!(moved_to_https("http://127.0.0.1:8080", "https://127.0.0.1:8443"));
        assert!(!moved_to_https("http://registry.example", "https://cdn.example"));
        assert!(!moved_to_https("https://registry.example", "https://registry.example"));
        assert!(!moved_to_https("http://registry.example", "http://registry.example:81"));
    }
}
