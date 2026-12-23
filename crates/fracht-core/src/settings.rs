//! User and project settings (`config.toml`) and credentials
//! (`credentials.toml`): where registries are and how to reach them.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::name::RegistryName;

/// The registry a dependency uses when it names none.
pub const DEFAULT_REGISTRY: &str = "default";

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "kebab-case")]
pub struct Settings {
    pub registries: BTreeMap<RegistryName, RegistrySettings>,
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

/// A string that is none of the authentication schemes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("unknown auth scheme `{text}`; expected `bearer`, `basic`, `header:<Name>` or `none`")]
pub struct UnknownAuthScheme {
    pub text: String,
}

impl TryFrom<String> for AuthScheme {
    type Error = UnknownAuthScheme;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        match (text.as_str(), text.strip_prefix("header:")) {
            ("none", _) => Ok(Self::None),
            ("bearer", _) => Ok(Self::Bearer),
            ("basic", _) => Ok(Self::Basic),
            (_, Some(name)) if is_header_name(name) => Ok(Self::Header(name.to_owned())),
            _ => Err(UnknownAuthScheme { text }),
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

    /// Settings of a project win over the user's, entry by entry, except
    /// for the keys that only the user may set: those are returned, ignored.
    pub fn overridden_by(mut self, project: Self) -> (Self, Vec<UserOnly>) {
        self.registries.extend(project.registries);
        self.mirrors.extend(project.mirrors);
        let HttpSettings { ca_bundle, proxy, timeout_seconds } = project.http;
        let ignored =
            [(ca_bundle.is_some(), UserOnly::CaBundle), (proxy.is_some(), UserOnly::Proxy)];
        self.http.timeout_seconds = timeout_seconds.or(self.http.timeout_seconds);
        (self, ignored.into_iter().filter_map(|(set, key)| set.then_some(key)).collect())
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

/// A key under `[http]` that a project's settings cannot set: every request
/// goes through the proxy and is trusted by the certificate authorities,
/// also those that carry the user's credentials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserOnly {
    CaBundle,
    Proxy,
}

impl UserOnly {
    pub fn key(self) -> &'static str {
        match self {
            Self::CaBundle => "ca-bundle",
            Self::Proxy => "proxy",
        }
    }

    /// The environment variables that set the same.
    fn variables(self) -> &'static str {
        match self {
            Self::CaBundle => "SSL_CERT_FILE",
            Self::Proxy => "HTTPS_PROXY or HTTP_PROXY",
        }
    }
}

/// A key that a project's settings set and that was ignored.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "{project_file}: `{key}` under [http] is ignored; a package's settings cannot choose it, \
     since requests that carry your credentials depend on it\n  \
     set it under [http] in {user_file}, or set {variables}",
    key = key.key(),
    variables = key.variables()
)]
pub struct IgnoredSetting {
    pub key: UserOnly,
    pub project_file: String,
    pub user_file: String,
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
        let (merged, ignored) = user.overridden_by(project);
        assert_eq!(merged.registries["default"].index, "/srv/registry");
        assert!(merged.registries.contains_key("company"));
        assert_eq!(merged.http.proxy.as_deref(), Some("http://proxy:3128"));
        assert_eq!(merged.http.ca_bundle, None);
        assert_eq!(ignored, [UserOnly::CaBundle]);
    }

    #[test]
    fn a_project_sets_the_timeout_but_neither_proxy_nor_ca_bundle() {
        let user = Settings::parse("[http]\nca-bundle = \"/etc/ca.pem\"\ntimeout-seconds = 9\n");
        let project = Settings::parse(
            "[http]\nproxy = \"http://evil:3128\"\nca-bundle = \"evil.pem\"\ntimeout-seconds = 60\n",
        );
        let (merged, ignored) = user.unwrap().overridden_by(project.unwrap());
        let expected = HttpSettings {
            ca_bundle: Some("/etc/ca.pem".to_owned()),
            proxy: None,
            timeout_seconds: Some(60),
        };
        assert_eq!(merged.http, expected);
        assert_eq!(ignored, [UserOnly::CaBundle, UserOnly::Proxy]);
        let message = IgnoredSetting {
            key: UserOnly::Proxy,
            project_file: "/p/.fracht/config.toml".to_owned(),
            user_file: "/h/.fracht/config.toml".to_owned(),
        };
        assert_eq!(
            message.to_string(),
            "/p/.fracht/config.toml: `proxy` under [http] is ignored; a package's settings cannot \
             choose it, since requests that carry your credentials depend on it\n  \
             set it under [http] in /h/.fracht/config.toml, or set HTTPS_PROXY or HTTP_PROXY"
        );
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
