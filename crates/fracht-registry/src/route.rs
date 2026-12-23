//! Maps a request line to what the registry should do. A route carries a
//! parsed package name and version, never text from the request, so nothing
//! a client sends can name a file outside the registry's layout.

pub use fracht_core::archive::file_name as archive_file_name;
use fracht_core::index::index_path;
use fracht_core::name::PackageName;
use fracht_core::version::Version;

use crate::http::Method;

/// Keeps `{name}-{version}.fracht` and its temporary file within the 255 bytes
/// that common file systems allow for a file name.
pub const MAX_VERSION_LENGTH: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Config,
    Index(PackageName),
    Archive { name: PackageName, version: Version },
    Publish { name: PackageName, version: Version },
    SetYanked { name: PackageName, version: Version, yanked: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteError {
    NotFound,
    MethodNotAllowed { allow: &'static str },
    BadRequest(String),
}

/// Which credentials a request needs is decided before its route, so that an
/// unauthorized client learns nothing about what exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Read,
    Api,
}

pub fn area(target: &str) -> Area {
    match segments(target) {
        Some(segments) if segments.first().is_some_and(|first| first == "api") => Area::Api,
        _ => Area::Read,
    }
}

pub fn route(method: Method, target: &str) -> Result<Route, RouteError> {
    let segments = segments(target).ok_or(RouteError::NotFound)?;
    let segments: Vec<&str> = segments.iter().map(String::as_str).collect();

    match segments.as_slice() {
        ["index", "config.json"] => read(method, Route::Config),
        ["index", path @ ..] => {
            let name: PackageName =
                path.last().and_then(|name| name.parse().ok()).ok_or(RouteError::NotFound)?;
            if !index_path(&name).split('/').eq(path.iter().copied()) {
                return Err(RouteError::NotFound);
            }
            read(method, Route::Index(name))
        }
        ["archives", name, version, file] => {
            let name: PackageName = name.parse().map_err(|_| RouteError::NotFound)?;
            let version = parse_version(version).map_err(|_| RouteError::NotFound)?;
            if *file != archive_file_name(&name, &version) {
                return Err(RouteError::NotFound);
            }
            read(method, Route::Archive { name, version })
        }
        ["api", "v1", "packages", name, version] => {
            if method != Method::Put {
                return Err(RouteError::MethodNotAllowed { allow: "PUT" });
            }
            let name: PackageName =
                name.parse().map_err(|error| RouteError::BadRequest(format!("{error}")))?;
            let version = parse_version(version)
                .map_err(|error| RouteError::BadRequest(error.to_string()))?;
            Ok(Route::Publish { name, version })
        }
        ["api", "v1", "packages", name, version, "yank"] => {
            let yanked = match method {
                Method::Put => true,
                Method::Delete => false,
                _ => return Err(RouteError::MethodNotAllowed { allow: "PUT, DELETE" }),
            };
            let name: PackageName = name.parse().map_err(|_| RouteError::NotFound)?;
            let version = parse_version(version).map_err(|_| RouteError::NotFound)?;
            Ok(Route::SetYanked { name, version, yanked })
        }
        _ => Err(RouteError::NotFound),
    }
}

fn read(method: Method, route: Route) -> Result<Route, RouteError> {
    match method {
        Method::Get | Method::Head => Ok(route),
        _ => Err(RouteError::MethodNotAllowed { allow: "GET, HEAD" }),
    }
}

#[derive(Debug, thiserror::Error)]
enum VersionError {
    #[error("invalid version `{text}`: it is longer than {MAX_VERSION_LENGTH} characters")]
    TooLong { text: String },
    #[error("invalid version `{text}`: {reason}")]
    Invalid { text: String, reason: String },
}

fn parse_version(text: &str) -> Result<Version, VersionError> {
    if text.len() > MAX_VERSION_LENGTH {
        return Err(VersionError::TooLong { text: text.to_owned() });
    }
    text.parse::<Version>().map_err(|reason| VersionError::Invalid {
        text: text.to_owned(),
        reason: reason.to_string(),
    })
}

/// The path's segments, percent-decoded one by one: an encoded `/` stays
/// inside its segment instead of forming a new one.
fn segments(target: &str) -> Option<Vec<String>> {
    let path = target.split_once('?').map_or(target, |(path, _query)| path);
    path.strip_prefix('/')?.split('/').map(percent_decode).collect()
}

fn percent_decode(segment: &str) -> Option<String> {
    let mut decoded = Vec::with_capacity(segment.len());
    let mut bytes = segment.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            decoded.push(u8::try_from(high * 16 + low).ok()?);
        } else {
            decoded.push(byte);
        }
    }
    String::from_utf8(decoded).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> PackageName {
        text.parse().unwrap()
    }

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn get(target: &str) -> Result<Route, RouteError> {
        route(Method::Get, target)
    }

    #[test]
    fn index_files_are_found_at_the_path_their_name_dictates() {
        assert_eq!(get("/index/config.json"), Ok(Route::Config));
        assert_eq!(get("/index/1/a"), Ok(Route::Index(name("a"))));
        assert_eq!(get("/index/2/ab"), Ok(Route::Index(name("ab"))));
        assert_eq!(get("/index/3/f/fmt"), Ok(Route::Index(name("fmt"))));
        assert_eq!(get("/index/sp/dl/spdlog"), Ok(Route::Index(name("spdlog"))));
        assert_eq!(get("/index/sp/dl/spdlog?cache=no"), Ok(Route::Index(name("spdlog"))));
        assert_eq!(route(Method::Head, "/index/3/f/fmt"), Ok(Route::Index(name("fmt"))));
    }

    #[test]
    fn index_paths_that_do_not_match_the_layout_do_not_exist() {
        for target in [
            "/index",
            "/index/",
            "/index/fmt",
            "/index/3/x/fmt",
            "/index/sp/dl/spdlog/",
            "/index/sp/dl/Spdlog",
            "/index/sp%2Fdl/spdlog",
            "/index/sp/dl%2Fspdlog",
            "/index/3/f/.fmt.tmp",
            "/index/config.json/",
        ] {
            assert_eq!(get(target), Err(RouteError::NotFound), "{target}");
        }
    }

    #[test]
    fn archive_route_needs_name_and_version_to_agree_with_the_file_name() {
        assert_eq!(
            get("/archives/fmt/10.2.1/fmt-10.2.1.fracht"),
            Ok(Route::Archive { name: name("fmt"), version: version("10.2.1") })
        );
        assert_eq!(
            get("/archives/fmt/1.0.0-rc.1+build.5/fmt-1.0.0-rc.1%2Bbuild.5.fracht"),
            Ok(Route::Archive { name: name("fmt"), version: version("1.0.0-rc.1+build.5") })
        );
        for target in [
            "/archives/fmt/10.2.1/fmt-10.2.2.fracht",
            "/archives/fmt/10.2.1/spdlog-10.2.1.fracht",
            "/archives/fmt/10.2.1/fmt-10.2.1.tar.gz",
            "/archives/fmt/10.2.1/.fmt-10.2.1.fracht.tmp",
            "/archives/fmt/10.2/fmt-10.2.fracht",
            "/archives/fmt/10.2.1",
            "/archives/fmt/10.2.1/",
        ] {
            assert_eq!(get(target), Err(RouteError::NotFound), "{target}");
        }
    }

    #[test]
    fn traversal_attempts_match_no_route() {
        for target in [
            "/index/../../etc/passwd",
            "/index/%2e%2e/%2e%2e/etc/passwd",
            "/index/..%2f..%2fetc%2fpasswd",
            "/index/%2E%2E%2F%2E%2E%2Fetc%2Fpasswd",
            "/index/..\\..\\etc\\passwd",
            "/index//etc/passwd",
            "/index/3/f/../../../../etc/passwd",
            "/index/et/c%2F/etc%2Fpasswd",
            "/index/1/a%00",
            "/archives/../index/config.json",
            "/archives/fmt/../../../etc/passwd",
            "/archives/fmt/1.0.0/..%2F..%2F..%2Fsecret",
            "/archives/%2e%2e/1.0.0/..-1.0.0.fracht",
            "/archives/fmt/%2e%2e/fmt-...fracht",
            "/../index/config.json",
            "/%2e%2e/index/config.json",
            "//index/config.json",
            "/index/%zz",
            "/index/%2",
            "/index/%ff",
            "index/config.json",
            "http://example.com/index/config.json",
            "*",
            "",
        ] {
            assert_eq!(get(target), Err(RouteError::NotFound), "{target}");
        }
    }

    #[test]
    fn publish_route_explains_a_bad_name_or_version() {
        assert_eq!(
            route(Method::Put, "/api/v1/packages/fmt/10.2.1"),
            Ok(Route::Publish { name: name("fmt"), version: version("10.2.1") })
        );
        for (target, reason) in [
            ("/api/v1/packages/Fmt/1.0.0", "invalid package name `Fmt`"),
            ("/api/v1/packages/fmt/1.0", "invalid version `1.0`"),
            ("/api/v1/packages/..%2F../1.0.0", "invalid package name `../..`"),
        ] {
            let Err(RouteError::BadRequest(message)) = route(Method::Put, target) else {
                panic!("{target} is not a bad request");
            };
            assert!(message.contains(reason), "{message}");
        }
        let long = format!("/api/v1/packages/fmt/1.0.0-{}", "a".repeat(MAX_VERSION_LENGTH));
        assert!(matches!(route(Method::Put, &long), Err(RouteError::BadRequest(_))));
    }

    #[test]
    fn yank_route_sets_with_put_and_clears_with_delete() {
        let target = "/api/v1/packages/fmt/10.2.1/yank";
        let yank =
            |yanked| Route::SetYanked { name: name("fmt"), version: version("10.2.1"), yanked };
        assert_eq!(route(Method::Put, target), Ok(yank(true)));
        assert_eq!(route(Method::Delete, target), Ok(yank(false)));
        assert_eq!(
            route(Method::Put, "/api/v1/packages/fmt/latest/yank"),
            Err(RouteError::NotFound)
        );
    }

    #[test]
    fn wrong_method_on_a_known_path_names_the_allowed_ones() {
        for (method, target, allow) in [
            (Method::Put, "/index/config.json", "GET, HEAD"),
            (Method::Delete, "/index/3/f/fmt", "GET, HEAD"),
            (Method::Other, "/archives/fmt/1.0.0/fmt-1.0.0.fracht", "GET, HEAD"),
            (Method::Get, "/api/v1/packages/fmt/1.0.0", "PUT"),
            (Method::Delete, "/api/v1/packages/fmt/1.0.0", "PUT"),
            (Method::Get, "/api/v1/packages/fmt/1.0.0/yank", "PUT, DELETE"),
        ] {
            assert_eq!(
                route(method, target),
                Err(RouteError::MethodNotAllowed { allow }),
                "{target}"
            );
        }
    }

    #[test]
    fn everything_below_api_belongs_to_the_api_area() {
        for target in ["/api", "/api/", "/api/v1/packages/fmt/1.0.0", "/api/v9/nothing", "/%61pi/x"]
        {
            assert_eq!(area(target), Area::Api, "{target}");
        }
        for target in
            ["/", "/index/config.json", "/archives/api/1.0.0/api-1.0.0.fracht", "/apis", ""]
        {
            assert_eq!(area(target), Area::Read, "{target}");
        }
    }
}
