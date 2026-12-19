//! What a command knows about the user's setup: home directory, settings,
//! credentials and the network.

use std::path::{Path, PathBuf};

use fracht_core::archive::Entry;
use fracht_core::checksum::Sha256;
use fracht_core::manifest::Source;
use fracht_core::settings::{self, Credential, Credentials, Settings};
use fracht_core::{archive, brand};

use crate::fsx::{self, IoError};
use crate::home::Home;
use crate::http::{self, Http, HttpError};
use crate::registry::RegistryClient;
use crate::store;

/// Set to a non-empty value to forbid network access, like `--offline`.
pub const OFFLINE_ENV: &str = "FRACHT_OFFLINE";
/// Settings a project shares with everyone who works on it, relative to its root.
pub const PROJECT_SETTINGS: &str = ".fracht/config.toml";

pub struct Session {
    pub home: Home,
    pub settings: Settings,
    credentials: Credentials,
    pub http: Http,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("{}: {source}", path.display())]
    Syntax { path: PathBuf, source: toml::de::Error },
    #[error(
        "{}: line {line}, column {column}: {message}
  the line is not shown because the file holds secrets",
        path.display()
    )]
    SecretSyntax { path: PathBuf, line: usize, column: usize, message: String },
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error(transparent)]
    Io(#[from] IoError),
}

#[derive(Debug, thiserror::Error)]
pub enum UrlSourceError {
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error("{url} does not exist")]
    NotFound { url: String },
    #[error("{url} has the checksum {actual}, but the manifest expects {expected}")]
    Checksum { url: String, expected: Sha256, actual: Sha256 },
    #[error("{url}: {source}")]
    Archive { url: String, source: archive::ArchiveError },
    #[error(
        "{url} is not a package: it has no {manifest}, neither at its top nor in a single top-level directory\n  a `url` dependency must be a package archive, as `{tool} package` writes it",
        manifest = brand::MANIFEST_FILE,
        tool = brand::TOOL_NAME
    )]
    NoManifest { url: String },
    #[error("{url} holds files outside `{prefix}`, which `strip-prefix` names")]
    Prefix { url: String, prefix: String },
    #[error(transparent)]
    Io(#[from] IoError),
}

impl Session {
    pub fn open(
        home: Home,
        project_root: Option<&Path>,
        offline: bool,
    ) -> Result<Self, SessionError> {
        let mut settings = read_settings(&home.settings_file())?;
        if let Some(root) = project_root {
            settings = settings.overridden_by(read_settings(&root.join(PROJECT_SETTINGS))?);
        }
        let credentials_file = home.credentials_file();
        let credentials = match read_optional(&credentials_file)? {
            Some(text) => Credentials::parse(&text)
                .map_err(|error| secret_syntax(credentials_file, &text, &error))?,
            None => Credentials::default(),
        };
        let offline =
            offline || std::env::var_os(OFFLINE_ENV).is_some_and(|value| !value.is_empty());
        let http = Http::new(settings.clone(), offline)?;
        Ok(Self { home, settings, credentials, http })
    }

    /// The client for a configured registry, or `None` if no such registry is configured.
    pub fn registry(&self, name: &str) -> Option<RegistryClient<'_>> {
        let registry = self.settings.registries.get(name)?;
        let from_env =
            std::env::var(settings::token_variable(name)).ok().filter(|token| !token.is_empty());
        let mut credential = self.credentials.registries.get(name).cloned();
        if let Some(token) = from_env {
            credential = Some(Credential { token: Some(token), ..credential.unwrap_or_default() });
        }
        let auth = settings::auth_header(name, &registry.auth, credential.as_ref());
        Some(RegistryClient::new(name, &registry.index, auth, self))
    }

    /// Makes the package archive behind a `url` dependency available on disk.
    pub fn url_source(&self, url: &str, expected: &Sha256) -> Result<PathBuf, UrlSourceError> {
        let destination = self.home.sources().join("url").join(expected.as_str());
        if destination.is_dir() {
            return Ok(destination);
        }
        let entries = self.download(url, expected, archive::unpack)?;
        let has_manifest = entries.iter().any(|entry| entry.path == brand::MANIFEST_FILE);
        let entries = if has_manifest { entries } else { archive::without_wrapping_dir(entries) };
        if !entries.iter().any(|entry| entry.path == brand::MANIFEST_FILE) {
            return Err(UrlSourceError::NoManifest { url: url.to_owned() });
        }
        store::place(&destination, &entries)?;
        Ok(destination)
    }

    /// Makes the code that a recipe's `[source]` names available on disk.
    pub fn upstream_source(&self, source: &Source) -> Result<PathBuf, UrlSourceError> {
        let Source { url, sha256, strip_prefix } = source;
        let variant = strip_prefix.as_deref().map(|prefix| format!("-{}", store::key(prefix)));
        let name = format!("{sha256}{}", variant.unwrap_or_default());
        let destination = self.home.sources().join("upstream").join(name);
        if destination.is_dir() {
            return Ok(destination);
        }
        let entries = self.download(url, sha256, archive::unpack_upstream)?;
        let entries = match strip_prefix {
            Some(prefix) => archive::strip_prefix(entries, prefix).ok_or_else(|| {
                UrlSourceError::Prefix { url: url.clone(), prefix: prefix.clone() }
            })?,
            None => archive::without_wrapping_dir(entries),
        };
        store::place(&destination, &entries)?;
        Ok(destination)
    }

    fn download(
        &self,
        url: &str,
        expected: &Sha256,
        unpack: fn(&[u8]) -> Result<Vec<Entry>, archive::ArchiveError>,
    ) -> Result<Vec<Entry>, UrlSourceError> {
        let bytes = self
            .http
            .get(url, None)?
            .ok_or_else(|| UrlSourceError::NotFound { url: url.to_owned() })?;
        let actual = Sha256::of(&bytes);
        if actual != *expected {
            return Err(UrlSourceError::Checksum {
                url: url.to_owned(),
                expected: expected.clone(),
                actual,
            });
        }
        unpack(&bytes).map_err(|source| UrlSourceError::Archive { url: url.to_owned(), source })
    }
}

/// A syntax error without the source line, which may hold a token.
fn secret_syntax(path: PathBuf, text: &str, error: &toml::de::Error) -> SessionError {
    let start = error.span().map_or(0, |span| span.start).min(text.len());
    let before = &text.as_bytes()[..start];
    let line = 1 + before.iter().filter(|byte| **byte == b'\n').count();
    let line_start = before.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
    let column = 1 + String::from_utf8_lossy(&before[line_start..]).chars().count();
    let message = without_values(error.message());
    SessionError::SecretSyntax { path, line, column, message }
}

/// serde names the value it did not expect, as in ``invalid type: integer `123`, expected a string``.
fn without_values(message: &str) -> String {
    if !message.starts_with("invalid") {
        return message.to_owned();
    }
    let (head, tail) = message.split_once(", expected").unwrap_or((message, ""));
    let mut kept = String::new();
    let mut quote = None;
    for c in head.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '`' || c == '"' => quote = Some(c),
            None => kept.push(c),
        }
    }
    let separator = if tail.is_empty() { "" } else { ", expected" };
    format!("{}{separator}{tail}", kept.trim_end())
}

fn read_optional(path: &Path) -> Result<Option<String>, IoError> {
    if path.is_file() { fsx::read_to_string(path).map(Some) } else { Ok(None) }
}

fn read_settings(path: &Path) -> Result<Settings, SessionError> {
    let Some(text) = read_optional(path)? else { return Ok(Settings::default()) };
    let mut settings = Settings::parse(&text)
        .map_err(|source| SessionError::Syntax { path: path.to_owned(), source })?;
    // A directory registry given relative to the settings file stays valid from any working directory.
    let base = path.parent().unwrap_or(Path::new("."));
    for registry in settings.registries.values_mut() {
        if let Some(local) = http::local_path(&registry.index).filter(|local| local.is_relative()) {
            registry.index = base.join(local).to_string_lossy().into_owned();
        }
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error_of(text: &str) -> String {
        let error = Credentials::parse(text).unwrap_err();
        secret_syntax(PathBuf::from("/h/credentials.toml"), text, &error).to_string()
    }

    #[test]
    fn syntax_errors_in_credentials_show_no_values() {
        let typo = error_of("[registries.a]\ntoken = \"SECRET1\"\ntokn = \"SECRET2\"\n");
        assert!(typo.starts_with("/h/credentials.toml: line 3, column 1: unknown field `tokn`"));
        for text in [
            "[registries.a]\ntoken = 123456789\n",
            "[registries.a]\ntoken = SECRET3\n",
            "[registries.a]\ntoken = \"SECRET4\n",
            "[registries]\na = \"SECRET5\"\n",
            "[registries.a]\ntoken = 'x'\ntoken = 'SECRET6'\n",
        ] {
            let error = error_of(text);
            assert!(!error.contains("SECRET") && !error.contains("123456789"), "{error}");
        }
        assert_eq!(
            error_of("[registries.a]\ntoken = 123456789\n"),
            "/h/credentials.toml: line 2, column 9: invalid type: integer, expected a string\n  \
             the line is not shown because the file holds secrets"
        );
    }
}
