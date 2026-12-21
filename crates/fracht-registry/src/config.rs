use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use fracht_core::brand;
use fracht_core::checksum::Sha256;
use fracht_core::index::RegistryConfig;

pub const DEFAULT_MAX_UPLOAD_BYTES: u64 = 64 * 1024 * 1024;
pub const DEFAULT_HEAD_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct ServerConfig {
    /// Holds `index/` and `archives/`. Only one server may use it at a time:
    /// writes are serialized within the process, not across processes.
    pub data_dir: PathBuf,
    pub base_url: BaseUrl,
    /// Any of these authorizes a request. With none, the publish API is disabled.
    pub tokens: Vec<Token>,
    pub require_token_for_reads: bool,
    pub max_upload_bytes: u64,
    /// For the request line and all headers together, however slowly they come.
    pub head_timeout: Duration,
}

impl ServerConfig {
    pub fn new(data_dir: impl Into<PathBuf>, base_url: BaseUrl) -> Self {
        Self {
            data_dir: data_dir.into(),
            base_url,
            tokens: Vec::new(),
            require_token_for_reads: false,
            max_upload_bytes: DEFAULT_MAX_UPLOAD_BYTES,
            head_timeout: DEFAULT_HEAD_TIMEOUT,
        }
    }
}

/// The URL under which clients reach the server, without a trailing slash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaseUrl(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid base URL `{url}`: {reason}")]
pub struct InvalidBaseUrl {
    url: String,
    reason: &'static str,
}

impl BaseUrl {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The `config.json` that points clients at this server.
    pub fn registry_config(&self) -> RegistryConfig {
        let extension = brand::ARCHIVE_EXTENSION;
        RegistryConfig {
            dl: format!(
                "{}/archives/{{name}}/{{version}}/{{name}}-{{version}}.{extension}",
                self.0
            ),
            api: Some(self.0.clone()),
        }
    }
}

impl FromStr for BaseUrl {
    type Err = InvalidBaseUrl;

    fn from_str(url: &str) -> Result<Self, Self::Err> {
        let host_and_path = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"));
        let reason = match host_and_path {
            None => Some("it must start with `http://` or `https://`"),
            Some(rest) if rest.is_empty() || rest.starts_with('/') => Some("it names no host"),
            // Braces would be taken for placeholders of the download URL template.
            Some(_) if url.contains(|c: char| !c.is_ascii_graphic() || "?#{}".contains(c)) => {
                Some("it must not contain spaces, `?`, `#`, `{` or `}`")
            }
            Some(_) => None,
        };
        match reason {
            Some(reason) => Err(InvalidBaseUrl { url: url.to_owned(), reason }),
            None => Ok(Self(url.trim_end_matches('/').to_owned())),
        }
    }
}

impl fmt::Display for BaseUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A bearer token the server accepts.
#[derive(Clone)]
pub struct Token(String);

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum InvalidToken {
    #[error("the token is empty")]
    Empty,
    #[error("the token contains a space or a character outside printable ASCII")]
    UnsupportedCharacter,
}

impl Token {
    pub fn matches(&self, presented: &str) -> bool {
        // Digests have one length and are compared in full, so timing reveals
        // neither the token's length nor how much of a guess was right.
        let expected = Sha256::of(self.0.as_bytes());
        let presented = Sha256::of(presented.as_bytes());
        let difference = expected
            .as_str()
            .bytes()
            .zip(presented.as_str().bytes())
            .fold(0, |all, (a, b)| all | (a ^ b));
        difference == 0
    }
}

impl FromStr for Token {
    type Err = InvalidToken;

    fn from_str(token: &str) -> Result<Self, Self::Err> {
        if token.is_empty() {
            Err(InvalidToken::Empty)
        } else if !token.chars().all(|c| c.is_ascii_graphic()) {
            Err(InvalidToken::UnsupportedCharacter)
        } else {
            Ok(Self(token.to_owned()))
        }
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<hidden>)")
    }
}

/// Reads a token file: one token per line, blank lines ignored.
pub fn parse_tokens(text: &str) -> Result<Vec<Token>, InvalidToken> {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::parse).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_loses_its_trailing_slash() {
        let url: BaseUrl = "https://registry.example.com/fracht/".parse().unwrap();
        assert_eq!(url.as_str(), "https://registry.example.com/fracht");
    }

    #[test]
    fn base_url_without_scheme_host_or_with_template_characters_is_rejected() {
        for url in [
            "registry.example.com",
            "ftp://registry.example.com",
            "http://",
            "http:///path",
            "http://host/?query",
            "http://host/#fragment",
            "http://host/{name}",
            "http://ho st",
        ] {
            assert!(url.parse::<BaseUrl>().is_err(), "{url}");
        }
    }

    #[test]
    fn registry_config_points_at_the_archive_route_and_the_api() {
        let url: BaseUrl = "http://127.0.0.1:8080".parse().unwrap();
        let config = url.registry_config();
        assert_eq!(
            config.dl,
            "http://127.0.0.1:8080/archives/{name}/{version}/{name}-{version}.fracht"
        );
        assert_eq!(config.api.as_deref(), Some("http://127.0.0.1:8080"));
    }

    #[test]
    fn token_matches_only_itself() {
        let token: Token = "s3cret".parse().unwrap();
        assert!(token.matches("s3cret"));
        for wrong in ["", "s3cre", "s3cret ", "S3CRET", "s3cretx"] {
            assert!(!token.matches(wrong), "{wrong:?}");
        }
    }

    #[test]
    fn empty_or_unprintable_token_is_rejected() {
        assert_eq!("".parse::<Token>().unwrap_err(), InvalidToken::Empty);
        for token in ["a b", "tab\there", "größe"] {
            assert_eq!(token.parse::<Token>().unwrap_err(), InvalidToken::UnsupportedCharacter);
        }
    }

    #[test]
    fn token_does_not_show_in_debug_output() {
        let token: Token = "s3cret".parse().unwrap();
        assert!(!format!("{token:?}").contains("s3cret"));
    }

    #[test]
    fn token_file_holds_one_token_per_line() {
        let tokens = parse_tokens("first\n\n  second  \r\n").unwrap();
        assert_eq!(tokens.len(), 2);
        assert!(tokens[0].matches("first"));
        assert!(tokens[1].matches("second"));
        assert!(parse_tokens("\n\n").unwrap().is_empty());
        assert!(parse_tokens("two words\n").is_err());
    }
}
