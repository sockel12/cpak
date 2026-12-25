//! The client side of the registry protocol (see the protocol reference in
//! the documentation): index lookups, archive downloads, publishing.

use std::cell::OnceCell;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::PathBuf;
use std::time::Duration;

use fracht_core::archive;
use fracht_core::checksum::Sha256;
use fracht_core::index::{
    self, ChangeState, IndexChange, IndexEntry, IndexError, IndexFile, RegistryConfig,
};
use fracht_core::name::{PackageName, RegistryName, package_id};
use fracht_core::settings::CredentialError;
use fracht_core::version::Version;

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

struct Current {
    file: IndexFile,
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

/// Where [`RegistryClient::entries`] took a package's index lines from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexCopy {
    /// The registry, just now.
    Read,
    /// The copy kept from an earlier lookup, which the caller accepted.
    Kept,
    /// The kept copy, since `--offline` forbids asking the registry.
    Offline,
}

pub struct RegistryClient<'a> {
    name: RegistryName,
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
    Denied { registry: String, source: HttpError, reason: Denial },
    #[error("registry `{registry}` has no {CONFIG_FILE} at {index}\n  {hint}")]
    NoConfig { registry: String, index: String, hint: NoConfigHint },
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
    #[error(
        "registry `{registry}`: `{key}` in its {CONFIG_FILE} is `{value}`, which is neither an http or \
         https URL nor relative to the index; a registry on the network may not name files on this machine\n  \
         ask the registry's operators to correct {CONFIG_FILE}, or check `index` under [registries.{registry}] in config.toml"
    )]
    LocalLocation { registry: String, key: &'static str, value: String },
    #[error("registry `{registry}` does not accept uploads: its {CONFIG_FILE} names no `api`")]
    NoApi { registry: String },
    /// What the registry's host answered to a request that changes the registry.
    #[error(
        "registry `{registry}` refused {package} {version} ({status}): {detail}{}",
        denial.as_ref().map(|denial| format!("\n  {denial}")).unwrap_or_default()
    )]
    Refused {
        registry: String,
        package: PackageName,
        version: Version,
        status: u16,
        detail: String,
        denial: Option<Denial>,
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

/// What went with a request that was answered with 401 or 403.
#[derive(Debug, thiserror::Error)]
pub enum Denial {
    #[error(transparent)]
    Credential(CredentialError),
    #[error("no credentials were sent: registry `{registry}` has no `auth` in config.toml")]
    NoAuth { registry: String },
    #[error(
        "the credentials of registry `{registry}` are sent only to {index_origin}, where its index is, \
         and not to mirrors on other hosts\n  \
         to use a mirror of a private registry, configure the mirror as the registry's `index`"
    )]
    NotSentToMirror { registry: String, index_origin: String },
    #[error(
        "the credentials of registry `{registry}` are sent only to {index_origin}, where its index is{}",
        if *https_move { "\n  if the registry moved to https, use https in its `index`" } else { "" }
    )]
    NotSentToOtherOrigin { registry: String, index_origin: String, https_move: bool },
    #[error(
        "the credentials of registry `{registry}` were sent but not accepted; \
         check that they are valid and allowed to do this"
    )]
    NotAccepted { registry: String },
}

/// What to check when a registry has no `config.json` where its index should be.
#[derive(Debug, thiserror::Error)]
pub enum NoConfigHint {
    #[error(
        "write it once by hand, as described under \"Registry hosting\" in the documentation, \
         or check `index` under [registries.{registry}] in config.toml"
    )]
    LocalDirectory { registry: String },
    #[error(
        "check `index` under [registries.{registry}] in config.toml; a private registry can also \
         look empty to requests without credentials, and none were sent:\n  {missing}"
    )]
    NoCredentials { registry: String, missing: CredentialError },
    #[error(
        "check `index` under [registries.{registry}] in config.toml; if the registry is private, \
         also set `auth` there and give it a token"
    )]
    NoAuth { registry: String },
    #[error(
        "check `index` under [registries.{registry}] in config.toml; [mirrors] sends it to another host, \
         and credentials are not sent to mirrors on other hosts\n  \
         to use a mirror of a private registry, configure the mirror as the registry's `index`"
    )]
    Mirrored { registry: String },
    #[error(
        "check `index` under [registries.{registry}] in config.toml, and that its token may read the index"
    )]
    TokenMayNotRead { registry: String },
}

/// A request that changes the registry and did not go through.
enum SendError {
    Credential(CredentialError),
    Http { method: &'static str, source: HttpError },
}

impl<'a> RegistryClient<'a> {
    pub(crate) fn new(
        name: &RegistryName,
        index: &str,
        auth: Result<Option<AuthHeader>, CredentialError>,
        session: &'a Session,
    ) -> Self {
        let index = format!("{}/", index.trim_end_matches('/'));
        Self { name: name.clone(), index, auth, session, config: OnceCell::new() }
    }

    pub fn name(&self) -> &RegistryName {
        &self.name
    }

    /// Whether the index is reached over the network rather than read from a directory.
    pub fn is_remote(&self) -> bool {
        http::local_path(&self.index).is_none()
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
    fn denial(&self, authenticated: bool, mirrored: bool, url: &str) -> Denial {
        let registry = self.name.to_string();
        let index_origin = http::origin(&self.index).to_owned();
        match &self.auth {
            Err(missing) => Denial::Credential(missing.clone()),
            Ok(None) => Denial::NoAuth { registry },
            Ok(Some(_)) if !authenticated && mirrored => {
                Denial::NotSentToMirror { registry, index_origin }
            }
            Ok(Some(_)) if !authenticated => {
                let https_move = moved_to_https(&index_origin, http::origin(url));
                Denial::NotSentToOtherOrigin { registry, index_origin, https_move }
            }
            Ok(Some(_)) => Denial::NotAccepted { registry },
        }
    }

    /// The one place where a failed request becomes an error. `write` is
    /// the method, package and version of a request that changes the registry.
    fn failed(
        &self,
        error: HttpError,
        write: Option<(&str, &PackageName, &Version)>,
    ) -> RegistryError {
        let registry = self.name.to_string();
        let (url, status, detail, denial) = match &error {
            HttpError::Status { url, status, detail, authenticated, mirrored } => {
                let denied = matches!(status, 401 | 403);
                let denial = denied.then(|| self.denial(*authenticated, *mirrored, url));
                (url.clone(), *status, detail.clone(), denial)
            }
            _ => {
                return match error {
                    HttpError::Write(source) => RegistryError::Io(source),
                    source => RegistryError::Http { registry, source },
                };
            }
        };
        let Some((method, package, version)) = write else {
            return match denial {
                Some(reason) => RegistryError::Denied { registry, source: error, reason },
                None => RegistryError::Http { registry, source: error },
            };
        };
        let detail = if status == 405 {
            format!(
                "{url} does not accept {method}, so fracht cannot write this registry itself\n  \
                 change the index by hand, as described under \"Registry hosting\" in the documentation"
            )
        } else if detail.is_empty() {
            format!("{method} {url} was refused without a reason")
        } else {
            detail
        };
        RegistryError::Refused {
            registry,
            package: package.clone(),
            version: version.clone(),
            status,
            detail,
            denial,
        }
    }

    fn write_failed(
        &self,
        error: SendError,
        package: &PackageName,
        version: &Version,
    ) -> RegistryError {
        match error {
            SendError::Credential(missing) => missing.into(),
            SendError::Http { method, source } => {
                self.failed(source, Some((method, package, version)))
            }
        }
    }

    fn get(&self, url: &str) -> Result<Option<Vec<u8>>, RegistryError> {
        self.session.http.get(url, self.auth_for(url)).map_err(|error| self.failed(error, None))
    }

    /// Every published version of a package; empty if the registry does not
    /// have it. The copy kept from an earlier lookup is used without asking
    /// the registry if `cache_suffices` accepts it, and whenever offline.
    pub fn entries(
        &self,
        package: &PackageName,
        cache_suffices: impl Fn(&[IndexEntry]) -> bool,
    ) -> Result<(Vec<IndexEntry>, IndexCopy), RegistryError> {
        let relative = index::index_path(package);
        let cache_file = self.cache()?.join("index").join(&relative);
        let parse = |text: &str| {
            index::parse_index(text).map_err(|source| RegistryError::InvalidIndex {
                registry: self.name.to_string(),
                package: package.clone(),
                source,
            })
        };
        let cached = fsx::read_to_string(&cache_file).ok().and_then(|text| parse(&text).ok());
        if let Some(cached) = cached {
            if self.session.http.offline() {
                return Ok((cached, IndexCopy::Offline));
            }
            if cache_suffices(&cached) {
                return Ok((cached, IndexCopy::Kept));
            }
        }

        let url = format!("{}{relative}", self.index);
        let Some(body) = self.get(&url)? else {
            // A host that hides private files answers 404 for everything, which
            // would otherwise read as "no such package".
            self.config()?;
            fsx::replace(&cache_file, b"")?;
            return Ok((Vec::new(), IndexCopy::Read));
        };
        let text = String::from_utf8_lossy(&body);
        let entries = parse(&text)?;
        fsx::replace(&cache_file, text.as_bytes())?;
        Ok((entries, IndexCopy::Read))
    }

    fn config(&self) -> Result<&RegistryConfig, RegistryError> {
        if let Some(config) = self.config.get() {
            return Ok(config);
        }
        let cache_file = self.cache()?.join(CONFIG_FILE);
        let url = format!("{}{CONFIG_FILE}", self.index);
        let body = match self.session.http.get(&url, self.auth_for(&url)) {
            Ok(Some(body)) => {
                fsx::replace(&cache_file, &body)?;
                body
            }
            Ok(None) => {
                return Err(RegistryError::NoConfig {
                    registry: self.name.to_string(),
                    index: self.shown(&self.index),
                    hint: self.no_config_hint(),
                });
            }
            Err(HttpError::Offline { .. }) if cache_file.is_file() => fsx::read(&cache_file)?,
            Err(error) => return Err(self.failed(error, None)),
        };
        let config: RegistryConfig =
            serde_json::from_slice(&body).map_err(|error| RegistryError::InvalidConfig {
                registry: self.name.to_string(),
                message: error.to_string(),
            })?;
        Ok(self.config.get_or_init(|| config))
    }

    fn no_config_hint(&self) -> NoConfigHint {
        let registry = self.name.to_string();
        match &self.auth {
            _ if http::local_path(&self.index).is_some() => {
                NoConfigHint::LocalDirectory { registry }
            }
            Err(missing) => NoConfigHint::NoCredentials { registry, missing: missing.clone() },
            Ok(None) => NoConfigHint::NoAuth { registry },
            Ok(Some(_))
                if !http::same_origin(
                    &self.session.settings.mirrored(&self.index),
                    &self.index,
                ) =>
            {
                NoConfigHint::Mirrored { registry }
            }
            Ok(Some(_)) => NoConfigHint::TokenMayNotRead { registry },
        }
    }

    /// The archive of one version, from the cache or the registry, checked against the index.
    pub fn archive(&self, entry: &IndexEntry) -> Result<Vec<u8>, RegistryError> {
        let file_name = archive::file_name(&entry.name, &entry.vers);
        let cache_file = self.cache()?.join("archives").join(file_name);
        if let Ok(cached) = fsx::read(&cache_file)
            && Sha256::of(&cached) == entry.sha256
        {
            return Ok(cached);
        }
        let url = self.archive_url(entry)?;

        let bytes = self.get(&url)?.ok_or_else(|| RegistryError::NoArchive {
            registry: self.name.to_string(),
            package: entry.name.clone(),
            version: entry.vers.clone(),
            url: self.shown(&url),
        })?;
        let actual = Sha256::of(&bytes);
        if actual != entry.sha256 {
            return Err(RegistryError::Checksum {
                registry: self.name.to_string(),
                package: entry.name.clone(),
                version: entry.vers.clone(),
                expected: entry.sha256.clone(),
                actual,
            });
        }
        fsx::replace(&cache_file, &bytes)?;
        Ok(bytes)
    }

    /// Makes the source of one version available on disk and returns its directory.
    pub fn source(&self, entry: &IndexEntry) -> Result<PathBuf, RegistryError> {
        // Named after the archive too: a registry that serves another archive
        // under the same version must not be answered with the old sources.
        let digest = entry.sha256.abbreviated(SOURCE_DIGEST_LENGTH);
        let id = format!("{}-{digest}", package_id(&entry.name, &entry.vers));
        let destination = self.session.home.sources()?.join(self.name.as_str()).join(id);
        if !destination.is_dir() {
            let entries = archive::unpack(&self.archive(entry)?).map_err(|source| {
                RegistryError::Archive {
                    registry: self.name.to_string(),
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
        self.located("dl", &template)
    }

    /// A location that `config.json` names, joined to the index if relative.
    fn located(&self, key: &'static str, value: &str) -> Result<String, RegistryError> {
        located(&self.index, value).ok_or_else(|| RegistryError::LocalLocation {
            registry: self.name.to_string(),
            key,
            value: value.to_owned(),
        })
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
            self.send("PUT", &url, archive, &[])
                .map_err(|error| self.write_failed(error, name, version))?;
            return Ok(written);
        }
        let archive_url = self.archive_url(entry)?;
        let (published, _) = self.entries(name, |_| false)?;
        if let Some(known) =
            published.iter().find(|known| index::is_same_release(&known.vers, version))
        {
            let mine = known.sha256 == entry.sha256;
            if !mine || self.archive_is(&archive_url, &entry.sha256)? {
                let (registry, package, version) =
                    (self.name.to_string(), name.clone(), version.clone());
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
        if let Err(error) = self.send("PUT", &archive_url, archive, &[]) {
            if !written.resumed {
                // Best effort: if the claim stays, the next publish of the same archive finishes it.
                let _ =
                    self.update_index(&IndexChange::Withdraw(entry), name, version, &mut written);
            }
            return Err(self.write_failed(error, name, version));
        }
        self.update_index(&IndexChange::Complete(entry), name, version, &mut written)
            .map_err(|error| self.after_upload(error, &archive_url, entry))?;
        // Only somebody racing for the same version can have replaced the archive since.
        if !self.archive_is(&archive_url, &entry.sha256)? {
            written.rewrites += 1;
            self.send("PUT", &archive_url, archive, &[])
                .map_err(|error| self.write_failed(error, name, version))?;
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
            self.send(method, &url, &[], &[])
                .map_err(|error| self.write_failed(error, name, version))?;
            return Ok(written);
        }
        let change = IndexChange::Yank { version, yanked };
        self.update_index(&change, name, version, &mut written)?;
        Ok(written)
    }

    fn api(&self) -> Result<Option<String>, RegistryError> {
        let Some(api) = &self.config()?.api else { return Ok(None) };
        Ok(Some(self.located("api", api)?.trim_end_matches('/').to_owned()))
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
            let mut file = current.file;
            self.expect_holds(change.apply_to_file(&mut file), name, version)?;
            let lines = file.to_text();
            let condition = match (current.exists, current.etag.as_deref()) {
                (false, _) => Some(("If-None-Match", "*")),
                (true, Some(tag)) => Some(("If-Match", tag)),
                (true, None) => None,
            };
            let conditions: Vec<(&str, &str)> = condition.into_iter().collect();
            match self.send("PUT", &url, lines.as_bytes(), &conditions) {
                Err(SendError::Http { source: HttpError::Status { status: 412, .. }, .. }) => {
                    continue;
                }
                result => result.map_err(|error| self.write_failed(error, name, version))?,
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
            registry: self.name.to_string(),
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
        match change.check(self.read_index(url, name)?.file.entries()) {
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
        let (registry, package, version) = (self.name.to_string(), name.clone(), version.clone());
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
    fn read_index(&self, url: &str, name: &PackageName) -> Result<Current, RegistryError> {
        let fetched = self
            .session
            .http
            .fetch(url, self.auth_for(url))
            .map_err(|error| self.failed(error, None))?;
        let Some(fetched) = fetched else {
            return Ok(Current { file: IndexFile::default(), etag: None, exists: false });
        };
        let file = IndexFile::parse(&String::from_utf8_lossy(&fetched.body)).map_err(|source| {
            RegistryError::InvalidIndex {
                registry: self.name.to_string(),
                package: name.clone(),
                source,
            }
        })?;
        Ok(Current { file, etag: fetched.etag, exists: true })
    }

    fn send(
        &self,
        method: &'static str,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
    ) -> Result<(), SendError> {
        if let Err(missing) = &self.auth
            && !self.session.http.writes_file(url)
        {
            return Err(SendError::Credential(missing.clone()));
        }
        self.session
            .http
            .send(method, url, self.auth_for(url), body, headers)
            .map_err(|source| SendError::Http { method, source })
    }
}

/// `value` as a URL or path, or `None` if an index on the network names a
/// file: there only http(s) URLs and locations relative to the index count.
fn located(index: &str, value: &str) -> Option<String> {
    let relative = !http::has_scheme(value) && !value.starts_with('/');
    if relative {
        return Some(http::join(index, value));
    }
    let web = ["http://", "https://"].iter().any(|scheme| {
        value.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    (web || http::local_path(index).is_some()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_on_the_network_names_only_urls_and_relative_locations() {
        let remote = "https://r.example/index/";
        assert_eq!(
            located(remote, "../a/x.fracht").as_deref(),
            Some("https://r.example/a/x.fracht")
        );
        assert_eq!(located(remote, "../../../../x").as_deref(), Some("https://r.example/x"));
        assert_eq!(
            located(remote, "HTTP://cdn.example/x").as_deref(),
            Some("HTTP://cdn.example/x")
        );
        for local in ["/etc/passwd", "file:///etc/passwd", "//other.example/x", "ftp://f.example/x"]
        {
            assert_eq!(located(remote, local), None, "{local}");
        }
        for index in ["/srv/registry/", "file:///srv/registry/"] {
            assert_eq!(located(index, "/srv/archives/x").as_deref(), Some("/srv/archives/x"));
            assert_eq!(located(index, "file:///srv/x").as_deref(), Some("file:///srv/x"));
        }
        assert_eq!(located("/srv/registry/", "a/x").as_deref(), Some("/srv/registry/a/x"));
    }

    #[test]
    fn reasons_and_hints_name_the_registry_and_what_to_change() {
        let registry = || "corp".to_owned();
        let index_origin = || "http://r.example".to_owned();
        let moved = Denial::NotSentToOtherOrigin {
            registry: registry(),
            index_origin: index_origin(),
            https_move: true,
        };
        assert_eq!(
            moved.to_string(),
            "the credentials of registry `corp` are sent only to http://r.example, where its index is\n  \
             if the registry moved to https, use https in its `index`"
        );
        let elsewhere = Denial::NotSentToOtherOrigin {
            registry: registry(),
            index_origin: index_origin(),
            https_move: false,
        };
        assert!(!elsewhere.to_string().contains('\n'));
        assert_eq!(
            NoConfigHint::LocalDirectory { registry: registry() }.to_string(),
            "write it once by hand, as described under \"Registry hosting\" in the documentation, \
             or check `index` under [registries.corp] in config.toml"
        );
        assert_eq!(
            NoConfigHint::TokenMayNotRead { registry: registry() }.to_string(),
            "check `index` under [registries.corp] in config.toml, and that its token may read the index"
        );
    }

    #[test]
    fn an_https_answer_from_the_host_of_an_http_index_is_a_move() {
        assert!(moved_to_https("http://registry.example", "https://registry.example"));
        assert!(moved_to_https("http://127.0.0.1:8080", "https://127.0.0.1:8443"));
        assert!(!moved_to_https("http://registry.example", "https://cdn.example"));
        assert!(!moved_to_https("https://registry.example", "https://registry.example"));
        assert!(!moved_to_https("http://registry.example", "http://registry.example:81"));
    }
}
