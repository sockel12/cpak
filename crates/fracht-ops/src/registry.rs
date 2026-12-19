//! The client side of the registry protocol (see the protocol reference in
//! the documentation): index lookups, archive downloads, publishing.

use std::cell::OnceCell;
use std::path::PathBuf;

use fracht_core::checksum::Sha256;
use fracht_core::index::{self, IndexEntry, IndexError, RegistryConfig};
use fracht_core::name::PackageName;
use fracht_core::settings::CredentialError;
use fracht_core::version::Version;
use fracht_core::{archive, brand};

use crate::fsx::{self, IoError};
use crate::http::{self, AuthHeader, HttpError};
use crate::session::Session;
use crate::store;

const CONFIG_FILE: &str = "config.json";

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
    #[error("registry `{registry}` has no {CONFIG_FILE} at {index}")]
    NoConfig { registry: String, index: String },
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

    fn cache(&self) -> PathBuf {
        self.session.home.registry_cache(&self.name)
    }

    /// Credentials go to the host of the index only: a `dl` or `api` that
    /// the registry's config names elsewhere does not get to see them.
    fn auth_for(&self, url: &str) -> Option<&AuthHeader> {
        let auth = self.auth.as_ref().ok()?.as_ref()?;
        (http::origin(url) == http::origin(&self.index)).then_some(auth)
    }

    /// Why a request to `url` went out without credentials, if it did and the registry has some.
    fn unauthenticated(&self, url: &str) -> Option<String> {
        match &self.auth {
            Err(missing) => Some(missing.to_string()),
            Ok(Some(_)) if self.auth_for(url).is_none() => Some(format!(
                "the credentials of registry `{}` are sent only to {}, where its index is",
                self.name,
                http::origin(&self.index)
            )),
            Ok(_) => None,
        }
    }

    fn http_error<'u>(&'u self, url: &'u str) -> impl Fn(HttpError) -> RegistryError + 'u {
        move |source| {
            let registry = self.name.clone();
            let denied = matches!(source, HttpError::Status { status: 401 | 403, .. });
            match self.unauthenticated(url).filter(|_| denied) {
                Some(reason) => RegistryError::Denied { registry, source, reason },
                None => RegistryError::Http { registry, source },
            }
        }
    }

    fn get(&self, url: &str) -> Result<Option<Vec<u8>>, RegistryError> {
        self.session.http.get(url, self.auth_for(url)).map_err(self.http_error(url))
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
        let cache_file = self.cache().join("index").join(&relative);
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
        let Some(body) = self.get(&url)? else { return Ok(Vec::new()) };
        let text = String::from_utf8_lossy(&body);
        let entries = parse(&text)?;
        fsx::write(&cache_file, text.as_bytes())?;
        Ok(entries)
    }

    fn config(&self) -> Result<&RegistryConfig, RegistryError> {
        if let Some(config) = self.config.get() {
            return Ok(config);
        }
        let cache_file = self.cache().join(CONFIG_FILE);
        let url = format!("{}{CONFIG_FILE}", self.index);
        let body = match self.session.http.get(&url, self.auth_for(&url)) {
            Ok(Some(body)) => {
                fsx::write(&cache_file, &body)?;
                body
            }
            Ok(None) => {
                return Err(RegistryError::NoConfig {
                    registry: self.name.clone(),
                    index: self.index.clone(),
                });
            }
            Err(HttpError::Offline { .. }) if cache_file.is_file() => fsx::read(&cache_file)?,
            Err(error) => return Err(self.http_error(&url)(error)),
        };
        let config: RegistryConfig = serde_json::from_slice(&body).map_err(|error| {
            RegistryError::InvalidConfig { registry: self.name.clone(), message: error.to_string() }
        })?;
        Ok(self.config.get_or_init(|| config))
    }

    /// The archive of one version, from the cache or the registry, checked against the index.
    pub fn archive(&self, entry: &IndexEntry) -> Result<Vec<u8>, RegistryError> {
        let file_name = format!("{}-{}.{}", entry.name, entry.vers, brand::ARCHIVE_EXTENSION);
        let cache_file = self.cache().join("archives").join(file_name);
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
            url,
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
        let id = format!("{}-{}", entry.name, entry.vers);
        let destination = self.session.home.sources().join(&self.name).join(id);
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
    /// registry is plain storage, and the archive and the index file are
    /// written to it directly.
    pub fn publish(&self, entry: &IndexEntry, archive: &[u8]) -> Result<(), RegistryError> {
        let (name, version) = (&entry.name, &entry.vers);
        if let Some(api) = self.api()? {
            let url = format!("{api}/api/v1/packages/{name}/{version}");
            return self.send("PUT", &url, archive, name, version);
        }
        let published = self.entries(name, |_| false)?;
        if published.iter().any(|known| known.vers == *version) {
            let detail = "this version is already published and versions are immutable";
            return Err(self.refused(name, version, 409, detail.to_owned()));
        }
        self.send("PUT", &self.archive_url(entry)?, archive, name, version)?;
        self.write_index(published.into_iter().chain([entry.clone()]), name, version)
    }

    /// Marks a version as one that new resolutions pass over, or takes the mark back.
    pub fn set_yanked(
        &self,
        name: &PackageName,
        version: &Version,
        yanked: bool,
    ) -> Result<(), RegistryError> {
        if let Some(api) = self.api()? {
            let method = if yanked { "PUT" } else { "DELETE" };
            let url = format!("{api}/api/v1/packages/{name}/{version}/yank");
            return self.send(method, &url, &[], name, version);
        }
        let mut published = self.entries(name, |_| false)?;
        let Some(entry) = published.iter_mut().find(|known| known.vers == *version) else {
            let detail = "this version is not in the registry";
            return Err(self.refused(name, version, 404, detail.to_owned()));
        };
        entry.yanked = yanked;
        self.write_index(published.into_iter(), name, version)
    }

    fn api(&self) -> Result<Option<String>, RegistryError> {
        Ok(self.config()?.api.as_ref().map(|api| api.trim_end_matches('/').to_owned()))
    }

    fn write_index(
        &self,
        entries: impl Iterator<Item = IndexEntry>,
        name: &PackageName,
        version: &Version,
    ) -> Result<(), RegistryError> {
        let lines: String = entries.map(|entry| entry.to_line() + "\n").collect();
        let index_file = format!("{}{}", self.index, index::index_path(name));
        self.send("PUT", &index_file, lines.as_bytes(), name, version)
    }

    fn send(
        &self,
        method: &str,
        url: &str,
        body: &[u8],
        name: &PackageName,
        version: &Version,
    ) -> Result<(), RegistryError> {
        if let Some(path) = http::local_path(url) {
            return Ok(fsx::write(&path, body)?);
        }
        if let Err(missing) = &self.auth {
            return Err(missing.clone().into());
        }
        let auth = self.auth_for(url);
        let response =
            self.session.http.send(method, url, auth, body).map_err(self.http_error(url))?;
        match response.status {
            200 | 201 | 204 => Ok(()),
            status => {
                let mut detail = String::from_utf8_lossy(&response.body).trim().to_owned();
                if let (401 | 403, Some(reason)) = (status, self.unauthenticated(url)) {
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
