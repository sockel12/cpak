//! What a command knows about the user's setup: home directory, settings,
//! credentials and the network.

use std::path::{Path, PathBuf};

use fracht_core::archive::Entry;
use fracht_core::archive::Limit;
use fracht_core::checksum::Sha256;
use fracht_core::manifest::{RelativePath, Source};
use fracht_core::name::RegistryName;
use fracht_core::patch_file::{self, Patch, PatchError};
use fracht_core::settings::{
    self, AuthScheme, Binding, Credential, CredentialError, Credentials, IgnoredSetting, Settings,
};
use fracht_core::{archive, brand};

use crate::fsx::{self, IoError};
use crate::home::Home;
use crate::http::{self, Http, HttpError};
use crate::registry::RegistryClient;
use crate::{store, vendor};

/// Set to a non-empty value to forbid network access, like `--offline`.
pub const OFFLINE_ENV: &str = "FRACHT_OFFLINE";
/// Settings a project shares with everyone who works on it, relative to its root.
pub const PROJECT_SETTINGS: &str = ".fracht/config.toml";

/// Told a text, such as which download starts.
pub type Notice = Box<dyn Fn(&str)>;

pub struct Session {
    pub home: Home,
    pub settings: Settings,
    /// The user's own settings, which alone can bind credentials to a host.
    user_settings: Settings,
    /// The project's settings file and the registries it defines.
    project: Option<(PathBuf, Settings)>,
    ignored: Vec<IgnoredSetting>,
    credentials: Credentials,
    pub http: Http,
    vendor_checks: vendor::Checks,
    /// Told what is being downloaded, before it is.
    on_download: Option<Notice>,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("{}: {source}", path.display())]
    Syntax { path: PathBuf, source: toml::de::Error },
    #[error(
        "{}: line {line}, column {column}: {message}\n  the line is not shown because the file holds secrets",
        path.display()
    )]
    CredentialsSyntax { path: PathBuf, line: usize, column: usize, message: String },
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
        "{url} is {kind}, which {tool} does not unpack\n  \
         the file is not damaged, but {tool} unpacks .tar, .tar.gz, .tar.xz, .tar.bz2, .tar.zst \
         and .zip files, by their content; point `url` to one of those with the same code and \
         update `sha256`, or repack the file and use a file:// URL",
        tool = brand::TOOL_NAME
    )]
    Format { url: String, kind: &'static str },
    #[error(
        "{url} is not a package: it has no {manifest}, neither at its top nor in a single top-level directory\n  a `url` dependency must be a package archive, as `{tool} package` writes it",
        manifest = brand::MANIFEST_FILE,
        tool = brand::TOOL_NAME
    )]
    NoManifest { url: String },
    #[error(
        "`{url}` is not an http or https URL; a package from registry `{registry}`, which is on the \
         network, may not take its code from a file on this machine\n  \
         ask the package's publisher to name an http or https URL in `[source] url`"
    )]
    Local { url: String, registry: String },
    #[error("{url} holds files outside `{prefix}`, which `strip-prefix` names")]
    Prefix { url: String, prefix: String },
    #[error(transparent)]
    PatchFile(#[from] PatchFileError),
    #[error(transparent)]
    Patch(#[from] PatchError),
    #[error(transparent)]
    Io(#[from] IoError),
}

#[derive(Debug, thiserror::Error)]
pub enum PatchFileError {
    #[error(
        "patch `{path}`, which `patches` under [source] lists, is not in {}\n  \
         add the file to the recipe, or remove it from `patches`",
        recipe.display()
    )]
    Missing { path: String, recipe: PathBuf },
    #[error(
        "patch `{path}`, which `patches` under [source] lists, leads to {}, outside the recipe in {}\n  \
         a recipe's patches travel with it; copy the file into the recipe's directory",
        target.display(),
        recipe.display()
    )]
    Outside { path: String, target: PathBuf, recipe: PathBuf },
    #[error(transparent)]
    Io(#[from] IoError),
}

/// Reads the patches a recipe in `recipe` lists, in their order, with the
/// names they are listed by. Each must be a file inside the recipe.
pub fn read_patches(
    recipe: &Path,
    patches: &[RelativePath],
) -> Result<Vec<(String, Vec<u8>)>, PatchFileError> {
    if patches.is_empty() {
        return Ok(Vec::new());
    }
    let root = std::fs::canonicalize(recipe).map_err(fsx::error("read", recipe))?;
    let mut read = Vec::with_capacity(patches.len());
    for path in patches {
        let name = path.as_str().to_owned();
        let file = recipe.join(path.as_str());
        let target = match std::fs::canonicalize(&file) {
            Ok(target) => target,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(PatchFileError::Missing { path: name, recipe: recipe.to_owned() });
            }
            Err(error) => return Err(fsx::error("read", &file)(error).into()),
        };
        if !target.starts_with(&root) {
            return Err(PatchFileError::Outside { path: name, target, recipe: recipe.to_owned() });
        }
        let bytes = fsx::read_small(&target, fsx::Small::PATCH)?;
        read.push((name, bytes));
    }
    Ok(read)
}

/// Parses patches that [`read_patches`] read.
pub fn parse_patches(read: &[(String, Vec<u8>)]) -> Result<Vec<Patch>, PatchError> {
    patch_file::check_count(read.len())?;
    read.iter().map(|(name, bytes)| Patch::parse(name, bytes)).collect()
}

impl Session {
    pub fn open(
        home: Home,
        project_root: Option<&Path>,
        offline: bool,
    ) -> Result<Self, SessionError> {
        let user_settings = read_settings(&home.settings_file())?;
        let mut settings = user_settings.clone();
        let mut project = None;
        let mut ignored = Vec::new();
        if let Some(root) = project_root {
            let path = root.join(PROJECT_SETTINGS);
            let project_settings = read_settings(&path)?;
            let keys;
            (settings, keys) = settings.overridden_by(project_settings.clone());
            ignored = keys
                .into_iter()
                .map(|key| IgnoredSetting {
                    key,
                    project_file: path.display().to_string(),
                    user_file: home.settings_file().display().to_string(),
                })
                .collect();
            project = Some((path, project_settings));
        }
        let credentials_file = home.credentials_file();
        let credentials = match read_optional(&credentials_file)? {
            Some(text) => Credentials::parse(&text)
                .map_err(|error| syntax_error_without_source(credentials_file, &text, &error))?,
            None => Credentials::default(),
        };
        let offline =
            offline || std::env::var_os(OFFLINE_ENV).is_some_and(|value| !value.is_empty());
        let http = Http::new(settings.clone(), offline)?;
        let vendor_checks = vendor::Checks::default();
        Ok(Self {
            home,
            settings,
            user_settings,
            project,
            ignored,
            credentials,
            http,
            vendor_checks,
            on_download: None,
        })
    }

    /// Has `notice` called with `<name> <version>` before the code of a recipe
    /// is downloaded, so that a slow download is not silent.
    pub fn announce_downloads(&mut self, notice: Notice) {
        self.on_download = Some(notice);
    }

    /// Keys of the project's settings that only the user's settings may set.
    pub fn ignored_settings(&self) -> &[IgnoredSetting] {
        &self.ignored
    }

    /// The client for a configured registry, or `None` if no such registry is configured.
    pub fn registry(&self, name: &RegistryName) -> Option<RegistryClient<'_>> {
        let registry = self.settings.registries.get(name)?;
        let credential = self.credential(name.as_str());
        let auth = match self.withheld(name.as_str()) {
            Some(withheld) => Err(withheld),
            None => settings::auth_header(name.as_str(), &registry.auth, credential.as_ref()),
        };
        Some(RegistryClient::new(name, &registry.index, auth, self))
    }

    pub fn vendor_checks(&self) -> &vendor::Checks {
        &self.vendor_checks
    }

    /// Registries whose credentials stay home because a project points them elsewhere.
    pub fn withheld_credentials(&self) -> Vec<CredentialError> {
        self.settings.registries.keys().filter_map(|name| self.withheld(name.as_str())).collect()
    }

    fn credential(&self, name: &str) -> Option<Credential> {
        let from_env = env_value(&settings::token_variable(name));
        let mut credential = self.credentials.registries.get(name).cloned();
        if let Some(token) = from_env {
            credential = Some(Credential { token: Some(token), ..credential.unwrap_or_default() });
        }
        credential.filter(Credential::has_secret)
    }

    fn withheld(&self, name: &str) -> Option<CredentialError> {
        let registry = self.settings.registries.get(name)?;
        if registry.auth == AuthScheme::None || self.credential(name).is_none() {
            return None;
        }
        let pointed_by = match &self.project {
            Some((path, project)) if project.registries.contains_key(name) => path,
            _ => &self.home.settings_file(),
        };
        withheld(
            name,
            &registry.index,
            pointed_by,
            self.binding(name),
            &self.home.credentials_file(),
        )
    }

    /// The first of: `index` in credentials.toml, `FRACHT_REGISTRY_<NAME>_INDEX`,
    /// and `index` in the user's config.toml.
    fn binding(&self, name: &str) -> Option<Binding> {
        let variable = settings::index_variable(name);
        let candidates = [
            self.credentials
                .registries
                .get(name)
                .and_then(|credential| credential.index.clone())
                .map(|index| (index, self.home.credentials_file().display().to_string())),
            env_value(&variable).map(|index| (index, variable.clone())),
            self.user_settings.registries.get(name).map(|registry| {
                (registry.index.clone(), self.home.settings_file().display().to_string())
            }),
        ];
        let (index, named_by) = candidates.into_iter().flatten().next()?;
        http::local_path(&index)
            .is_none()
            .then(|| Binding { origin: http::origin(&index).to_owned(), named_by })
    }

    /// Makes the package archive behind a `url` dependency available on disk.
    pub fn url_source(&self, url: &str, expected: &Sha256) -> Result<PathBuf, UrlSourceError> {
        let destination = self.home.sources()?.join("url").join(expected.as_str());
        if destination.is_dir() {
            return Ok(destination);
        }
        let entries = self.download(url, expected, archive::unpack_pinned)?;
        let has_manifest = entries.iter().any(|entry| entry.path == brand::MANIFEST_FILE);
        let entries = if has_manifest { entries } else { archive::without_wrapping_dir(entries) };
        if !entries.iter().any(|entry| entry.path == brand::MANIFEST_FILE) {
            return Err(UrlSourceError::NoManifest { url: url.to_owned() });
        }
        store::place(&destination, &entries)?;
        Ok(destination)
    }

    /// Makes the code that a recipe's `[source]` names available on disk,
    /// with the recipe's patches applied. `recipe` is the recipe's directory,
    /// `remote` the registry on the network that it came from, if any.
    pub fn upstream_source(
        &self,
        source: &Source,
        recipe: &Path,
        remote: Option<&RegistryName>,
        package: &str,
    ) -> Result<PathBuf, UrlSourceError> {
        let Source { url, sha256, strip_prefix, patches } = source;
        if let Some(registry) = remote.filter(|_| http::local_path(url).is_some()) {
            let (url, registry) = (url.clone(), registry.to_string());
            return Err(UrlSourceError::Local { url, registry });
        }
        let patches = read_patches(recipe, patches)?;
        let digests: Vec<Sha256> = patches.iter().map(|(_, bytes)| Sha256::of(bytes)).collect();
        let name = patch_file::tree_name(sha256, strip_prefix.as_deref(), &digests);
        let destination = self.home.sources()?.join("upstream").join(name);
        if destination.is_dir() {
            return Ok(destination);
        }
        let patches = parse_patches(&patches)?;
        if let Some(notice) = self.on_download.as_ref().filter(|_| http::local_path(url).is_none())
        {
            notice(package);
        }
        let entries = self.download(url, sha256, archive::unpack_upstream)?;
        let entries = match strip_prefix {
            Some(prefix) => archive::strip_prefix(entries, prefix).ok_or_else(|| {
                UrlSourceError::Prefix { url: url.clone(), prefix: prefix.clone() }
            })?,
            None => archive::without_wrapping_dir(entries),
        };
        // The patches change the entries in memory, so the tree is written
        // once, to a new directory, and no link is ever followed.
        let entries = patch_file::apply(entries, &patches, Limit::Pinned)?;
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
        unpack(&bytes).map_err(|source| match source {
            archive::ArchiveError::Unsupported(kind) => {
                UrlSourceError::Format { url: url.to_owned(), kind }
            }
            source => UrlSourceError::Archive { url: url.to_owned(), source },
        })
    }
}

/// Credentials go to a host only if the user, not a project, named it for them.
fn withheld(
    registry: &str,
    index: &str,
    pointed_by: &Path,
    bound: Option<Binding>,
    credentials_file: &Path,
) -> Option<CredentialError> {
    let local = http::local_path(index).is_some();
    if local || bound.as_ref().is_some_and(|bound| http::same_origin(&bound.origin, index)) {
        return None;
    }
    Some(CredentialError::Withheld {
        registry: registry.to_owned(),
        origin: http::origin(index).to_owned(),
        index: index.to_owned(),
        pointed_by: pointed_by.display().to_string(),
        bound,
        credentials_file: credentials_file.display().to_string(),
    })
}

fn env_value(variable: &str) -> Option<String> {
    std::env::var(variable).ok().filter(|value| !value.is_empty())
}

/// A syntax error without the source line, which may hold a token.
fn syntax_error_without_source(path: PathBuf, text: &str, error: &toml::de::Error) -> SessionError {
    let start = error.span().map_or(0, |span| span.start).min(text.len());
    let before = &text.as_bytes()[..start];
    let line = 1 + before.iter().filter(|byte| **byte == b'\n').count();
    let line_start = before.iter().rposition(|byte| *byte == b'\n').map_or(0, |at| at + 1);
    let column = 1 + String::from_utf8_lossy(&before[line_start..]).chars().count();
    let message = settings::credentials_message(error);
    SessionError::CredentialsSyntax { path, line, column, message }
}

fn read_optional(path: &Path) -> Result<Option<String>, IoError> {
    if path.exists() {
        fsx::read_small_text(path, fsx::Small::SETTINGS).map(Some)
    } else {
        Ok(None)
    }
}

fn read_settings(path: &Path) -> Result<Settings, SessionError> {
    let Some(text) = read_optional(path)? else { return Ok(Settings::default()) };
    let mut settings = Settings::parse(&text)
        .map_err(|source| SessionError::Syntax { path: path.to_owned(), source })?;
    // Paths relative to the settings file stay valid from any working directory.
    let base = path.parent().unwrap_or(Path::new("."));
    for registry in settings.registries.values_mut() {
        if let Some(local) = http::local_path(&registry.index).filter(|local| local.is_relative()) {
            registry.index = base.join(local).to_string_lossy().into_owned();
        }
    }
    if let Some(bundle) = settings.http.ca_bundle.as_mut().filter(|bundle| !bundle.is_empty()) {
        *bundle = base.join(&*bundle).to_string_lossy().into_owned();
    }
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error_of(text: &str) -> String {
        let error = Credentials::parse(text).unwrap_err();
        syntax_error_without_source(PathBuf::from("/h/credentials.toml"), text, &error).to_string()
    }

    /// `settings::credentials_message` depends on how toml and serde word their messages,
    /// which they do not promise to keep: this runs the real parser on each
    /// kind of mistake that can put a secret into a message.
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
            "[registries.a]\nSECRET7\n",
            "[registries.a]\ntoken = [\"SECRET8\"]\n",
            "[registries.a]\ntoken = \"SECRET9\" \"SECRET10\"\n",
            "[registries.a]\ntoken = \"\"\"SECRET11\n",
            "[registries.a]\ntoken = { value = \"SECRET12\" }\n",
            "registries = \"SECRET14\"\n",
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

    fn bound(origin: &str) -> Option<Binding> {
        Some(Binding { origin: origin.to_owned(), named_by: "credentials.toml".to_owned() })
    }

    #[test]
    fn credentials_go_only_to_the_origin_the_user_named() {
        let check = |index: &str, binding| {
            withheld("corp", index, Path::new("/p/.fracht/config.toml"), binding, Path::new("/h/c"))
        };
        assert_eq!(check("https://a.example/index/", bound("https://a.example")), None);
        assert_eq!(check("https://A.example/other/", bound("https://a.example")), None);
        assert_eq!(check("/srv/registry", None), None);
        assert!(check("https://a.example:8443/index/", bound("https://a.example")).is_some());

        let other = check("https://b.example/index/", bound("https://a.example")).unwrap();
        assert_eq!(
            other.to_string(),
            "the credentials of registry `corp` are not sent to https://b.example, where \
             /p/.fracht/config.toml points it; they are bound to https://a.example by credentials.toml\n  \
             if that host may have them, add `index = \"https://b.example/index/\"` under \
             [registries.corp] in /h/c, or set FRACHT_REGISTRY_CORP_INDEX to that URL"
        );
        let unbound = check("https://b.example/index/", None).unwrap().to_string();
        assert!(unbound.contains("points it; they are not bound to any host\n"), "{unbound}");
    }
}
