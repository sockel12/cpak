//! User and project settings (`config.toml`) and credentials
//! (`credentials.toml`): where registries are and how to reach them.

use std::collections::BTreeMap;

use serde::Deserialize;

/// The registry a dependency uses when it names none.
pub const DEFAULT_REGISTRY: &str = "default";

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Settings {
    pub registries: BTreeMap<String, RegistrySettings>,
    /// URL prefixes and what to fetch instead, for machines that reach the
    /// outside world only through an internal copy.
    pub mirrors: BTreeMap<String, String>,
    pub http: HttpSettings,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct RegistrySettings {
    /// URL or directory of the index.
    pub index: String,
    #[serde(default)]
    pub auth: AuthScheme,
}

/// How a registry's host wants credentials presented.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum AuthScheme {
    #[default]
    None,
    Bearer,
    Basic,
    /// The token alone in a header of this name, e.g. `X-JFrog-Art-Api`.
    Header(String),
}

impl TryFrom<String> for AuthScheme {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        match (text.as_str(), text.strip_prefix("header:")) {
            ("none", _) => Ok(Self::None),
            ("bearer", _) => Ok(Self::Bearer),
            ("basic", _) => Ok(Self::Basic),
            (_, Some(name)) if is_header_name(name) => Ok(Self::Header(name.to_owned())),
            _ => Err(format!(
                "unknown auth scheme `{text}`; expected `bearer`, `basic`, `header:<Name>` or `none`"
            )),
        }
    }
}

fn is_header_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct HttpSettings {
    /// PEM file with the certificate authorities to trust instead of the built-in ones.
    pub ca_bundle: Option<String>,
    pub proxy: Option<String>,
    pub timeout_seconds: Option<u64>,
}

impl Settings {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Settings of a project win over the user's, entry by entry.
    pub fn overridden_by(mut self, project: Self) -> Self {
        self.registries.extend(project.registries);
        self.mirrors.extend(project.mirrors);
        self.http = HttpSettings {
            ca_bundle: project.http.ca_bundle.or(self.http.ca_bundle),
            proxy: project.http.proxy.or(self.http.proxy),
            timeout_seconds: project.http.timeout_seconds.or(self.http.timeout_seconds),
        };
        self
    }

    /// The URL to fetch in place of `url`: the longest matching mirror prefix is replaced.
    pub fn mirrored(&self, url: &str) -> String {
        let matching = self.mirrors.iter().filter(|(prefix, _)| url.starts_with(prefix.as_str()));
        match matching.max_by_key(|(prefix, _)| prefix.len()) {
            Some((prefix, replacement)) => format!("{replacement}{}", &url[prefix.len()..]),
            None => url.to_owned(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Credentials {
    pub registries: BTreeMap<String, Credential>,
}

#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Credential {
    pub token: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    /// The index the user allows these credentials to go to; only its origin counts.
    pub index: Option<String>,
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credential(hidden)")
    }
}

impl Credential {
    pub fn has_secret(&self) -> bool {
        self.token.is_some() || self.username.is_some() || self.password.is_some()
    }
}

impl Credentials {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }
}

/// The message of an error in `credentials.toml` without the values it
/// quotes, which may be secrets.
pub fn credentials_message(error: &toml::de::Error) -> String {
    without_values(error.message())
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

/// The environment variable that can hold a registry's token: `FRACHT_REGISTRY_<NAME>_TOKEN`.
pub fn token_variable(registry: &str) -> String {
    registry_variable(registry, "TOKEN")
}

/// The environment variable that names the index a registry's credentials
/// may go to: `FRACHT_REGISTRY_<NAME>_INDEX`.
pub fn index_variable(registry: &str) -> String {
    registry_variable(registry, "INDEX")
}

fn registry_variable(registry: &str, suffix: &str) -> String {
    let name: String = registry
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' })
        .collect();
    format!("{}_REGISTRY_{name}_{suffix}", crate::brand::TOOL_NAME.to_ascii_uppercase())
}

/// The origin that a registry's credentials are bound to, and who named it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    pub origin: String,
    pub named_by: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CredentialError {
    #[error("registry `{registry}` uses {scheme} authentication, but no token is known for it\n  set {variable} or add `token` under [registries.{registry}] in credentials.toml", variable = token_variable(registry))]
    NoToken { registry: String, scheme: &'static str },
    #[error(
        "registry `{registry}` uses basic authentication, which needs `username` and `password` (or `token`) under [registries.{registry}] in credentials.toml"
    )]
    NoPassword { registry: String },
    #[error(
        "the credentials of registry `{registry}` are not sent to {origin}, where {pointed_by} points it; {bound}\n  \
         if that host may have them, add `index = \"{index}\"` under [registries.{registry}] in {credentials_file}, or set {variable} to that URL",
        bound = match bound {
            Some(Binding { origin, named_by }) => format!("they are bound to {origin} by {named_by}"),
            None => "they are not bound to any host".to_owned(),
        },
        variable = index_variable(registry)
    )]
    Withheld {
        registry: String,
        origin: String,
        index: String,
        pointed_by: String,
        bound: Option<Binding>,
        credentials_file: String,
    },
}

/// The header that authenticates a request, or none for an open registry.
pub fn auth_header(
    registry: &str,
    scheme: &AuthScheme,
    credential: Option<&Credential>,
) -> Result<Option<(String, String)>, CredentialError> {
    let token = || credential.and_then(|credential| credential.token.clone());
    let no_token = |scheme| CredentialError::NoToken { registry: registry.to_owned(), scheme };
    Ok(Some(match scheme {
        AuthScheme::None => return Ok(None),
        AuthScheme::Bearer => (
            "Authorization".to_owned(),
            format!("Bearer {}", token().ok_or_else(|| no_token("bearer"))?),
        ),
        AuthScheme::Header(name) => (name.clone(), token().ok_or_else(|| no_token("header"))?),
        AuthScheme::Basic => {
            let username = credential.and_then(|credential| credential.username.clone());
            let password =
                credential.and_then(|credential| credential.password.clone()).or_else(token);
            let (Some(username), Some(password)) = (username, password) else {
                return Err(CredentialError::NoPassword { registry: registry.to_owned() });
            };
            (
                "Authorization".to_owned(),
                format!("Basic {}", base64(format!("{username}:{password}").as_bytes())),
            )
        }
    }))
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::new();
    for chunk in bytes.chunks(3) {
        let group = chunk.iter().fold(0u32, |group, byte| (group << 8) | u32::from(*byte))
            << (8 * (3 - chunk.len()));
        for position in 0..4 {
            let sextet = (group >> (18 - 6 * position)) & 0x3f;
            let padding = position > chunk.len();
            encoded.push(if padding { '=' } else { char::from(ALPHABET[sextet as usize]) });
        }
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_parse_and_project_entries_win() {
        let user = Settings::parse(
            "[registries.default]\nindex = \"https://a.example/index/\"\n\
             [registries.company]\nindex = \"https://b.example/index/\"\nauth = \"header:X-JFrog-Art-Api\"\n\
             [http]\nproxy = \"http://proxy:3128\"\n",
        )
        .unwrap();
        assert_eq!(
            user.registries["company"].auth,
            AuthScheme::Header("X-JFrog-Art-Api".to_owned())
        );
        assert_eq!(user.registries["default"].auth, AuthScheme::None);

        let project = Settings::parse(
            "[registries.default]\nindex = \"/srv/registry\"\n[http]\nca-bundle = \"ca.pem\"\n",
        )
        .unwrap();
        let merged = user.overridden_by(project);
        assert_eq!(merged.registries["default"].index, "/srv/registry");
        assert!(merged.registries.contains_key("company"));
        assert_eq!(merged.http.proxy.as_deref(), Some("http://proxy:3128"));
        assert_eq!(merged.http.ca_bundle.as_deref(), Some("ca.pem"));
    }

    #[test]
    fn unknown_scheme_and_unknown_key_are_errors() {
        let error = Settings::parse("[registries.x]\nindex = \"i\"\nauth = \"digest\"\n")
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown auth scheme `digest`"), "{error}");
        assert!(Settings::parse("[registry.x]\nindex = \"i\"\n").is_err());
    }

    #[test]
    fn longest_mirror_prefix_is_replaced() {
        let settings = Settings::parse(
            "[mirrors]\n\"https://github.com/\" = \"https://mirror.corp/github/\"\n\
             \"https://github.com/google/\" = \"https://mirror.corp/google/\"\n",
        )
        .unwrap();
        assert_eq!(
            settings.mirrored("https://github.com/google/x.tar.gz"),
            "https://mirror.corp/google/x.tar.gz"
        );
        assert_eq!(
            settings.mirrored("https://github.com/fmtlib/x.tar.gz"),
            "https://mirror.corp/github/fmtlib/x.tar.gz"
        );
        assert_eq!(settings.mirrored("https://example.com/x"), "https://example.com/x");
    }

    #[test]
    fn auth_headers_per_scheme() {
        let credentials = Credentials::parse(
            "[registries.r]\ntoken = \"t0k\"\nusername = \"Aladdin\"\npassword = \"open sesame\"\n",
        )
        .unwrap();
        let credential = credentials.registries.get("r");
        let header = |scheme| auth_header("r", &scheme, credential).unwrap();
        assert_eq!(header(AuthScheme::None), None);
        assert_eq!(
            header(AuthScheme::Bearer),
            Some(("Authorization".to_owned(), "Bearer t0k".to_owned()))
        );
        assert_eq!(
            header(AuthScheme::Header("X-Api".to_owned())),
            Some(("X-Api".to_owned(), "t0k".to_owned()))
        );
        assert_eq!(
            header(AuthScheme::Basic),
            Some(("Authorization".to_owned(), "Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ==".to_owned()))
        );
        assert_eq!(format!("{credential:?}"), "Some(Credential(hidden))");
    }

    #[test]
    fn missing_token_names_the_variable_to_set() {
        let error = auth_header("my-corp", &AuthScheme::Bearer, None).unwrap_err().to_string();
        assert!(error.contains("set FRACHT_REGISTRY_MY_CORP_TOKEN"), "{error}");
        assert_eq!(index_variable("my-corp"), "FRACHT_REGISTRY_MY_CORP_INDEX");
    }

    #[test]
    fn base64_pads_short_groups() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
