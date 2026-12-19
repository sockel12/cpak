//! Shared by the test binaries; each uses a different part.
#![allow(dead_code)]

use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use fracht_core::archive::{self, Entry};

pub const TOKEN: &str = "correct-horse-battery-staple";

/// A directory of its own for one test, removed when the test ends.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let dir = std::env::temp_dir().join("fracht-registry-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn manifest(name: &str, version: &str, dependencies: &str) -> String {
    format!(
        "[package]\nname = \"{name}\"\nversion = \"{version}\"\ncxx-std = \"17\"\n\n\
         [dependencies]\n{dependencies}"
    )
}

pub fn package(name: &str, version: &str, dependencies: &str) -> Vec<u8> {
    let file = |path: &str, contents: String| Entry {
        path: path.to_owned(),
        contents: contents.into_bytes(),
        executable: false,
    };
    archive::pack(&[
        file("Fracht.toml", manifest(name, version, dependencies)),
        file(
            &format!("src/{name}.cpp"),
            format!("const char* version() {{ return \"{version}\"; }}\n"),
        ),
    ])
    .unwrap()
}

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }
}

/// An HTTP client for one server. Error statuses are replies, not failures.
pub struct Client {
    base: String,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(addr: SocketAddr) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Self { base: format!("http://{addr}"), agent: config.into() }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// `location` is a path on the server or a complete URL.
    pub fn get(&self, location: &str, token: Option<&str>) -> Reply {
        let mut request = self.agent.get(self.url(location));
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        reply(request.call().unwrap())
    }

    pub fn put(&self, location: &str, token: Option<&str>, body: &[u8]) -> Reply {
        let mut request = self.agent.put(self.url(location));
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        reply(request.send(body).unwrap())
    }

    pub fn delete(&self, location: &str, token: Option<&str>) -> Reply {
        let mut request = self.agent.delete(self.url(location));
        if let Some(token) = token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        reply(request.call().unwrap())
    }

    pub fn publish(&self, name: &str, version: &str, archive: &[u8]) -> Reply {
        self.put(&format!("/api/v1/packages/{name}/{version}"), Some(TOKEN), archive)
    }

    fn url(&self, location: &str) -> String {
        if location.starts_with('/') {
            format!("{}{location}", self.base)
        } else {
            location.to_owned()
        }
    }
}

fn reply(mut response: ureq::http::Response<ureq::Body>) -> Reply {
    Reply { status: response.status().as_u16(), body: response.body_mut().read_to_vec().unwrap() }
}

/// Sends bytes exactly as given, which an HTTP client would not always do,
/// and returns everything the server answers until it closes the connection.
pub fn raw(addr: SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    stream.write_all(request).unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    String::from_utf8_lossy(&response).into_owned()
}
