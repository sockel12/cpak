//! A plain file host over HTTP. By default it behaves like a git forge
//! serving raw files: it accepts uploads only below one path, refuses writes
//! elsewhere with 405, and can hide everything from requests without the
//! right token by answering 404, as Gitea does for private repositories.
//! As [`Flavor::Artifactory`] it behaves like a generic repository of JFrog
//! Artifactory instead.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub struct FileHost {
    url: String,
    dir: PathBuf,
    requests: Arc<Mutex<Vec<Request>>>,
}

/// What the host saw of one request.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub authorization: Option<String>,
}

#[derive(Default)]
pub struct HostRules {
    /// Requests without `Authorization: Bearer <token>` see 404 for everything.
    pub private_token: Option<String>,
    /// URL path prefix below which `PUT` stores files.
    pub writable: Option<String>,
    pub flavor: Flavor,
    /// A URL path prefix and the origin that requests below it are sent to
    /// with 302, as Artifactory sends folder URLs to its custom base URL.
    pub redirect: Option<(String, String)>,
}

#[derive(Default, PartialEq, Eq)]
pub enum Flavor {
    #[default]
    Forge,
    /// `PUT` stores and replaces files anywhere, a request without the
    /// token gets 401 with an error body in JSON, and `.` and `..` in a path
    /// are taken literally.
    Artifactory,
}

const ARTIFACTORY_401: &str = "{\n  \"errors\" : [ {\n    \"status\" : 401,\n    \"message\" : \"Authentication is required\"\n  } ]\n}";

impl FileHost {
    /// Serves `dir` on a free port until the test process ends.
    pub fn start(dir: &Path, rules: HostRules) -> FileHost {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind file host");
        let url = format!("http://{}", listener.local_addr().expect("file host address"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let served =
            Arc::new(Served { dir: dir.to_owned(), rules, requests: Arc::clone(&requests) });
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let served = Arc::clone(&served);
                std::thread::spawn(move || served.answer(stream));
            }
        });
        FileHost { url, dir: dir.to_owned(), requests }
    }

    /// Every request answered so far, in order.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().expect("request log").clone()
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn write(&self, relative: &str, contents: &str) {
        let path = self.dir.join(relative);
        fs::create_dir_all(path.parent().expect("hosted file has a parent"))
            .expect("create hosted directory");
        fs::write(path, contents).expect("write hosted file");
    }

    pub fn read(&self, relative: &str) -> Option<String> {
        fs::read_to_string(self.dir.join(relative)).ok()
    }
}

struct Served {
    dir: PathBuf,
    rules: HostRules,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Served {
    fn answer(&self, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().expect("clone connection"));
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).is_err() {
            return;
        }
        let mut words = request_line.split_whitespace();
        let (method, path) = (words.next().unwrap_or(""), words.next().unwrap_or("/"));
        let (mut length, mut authorization) = (0, None);
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                let value = value.trim().to_owned();
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.parse().unwrap_or(0),
                    "authorization" => authorization = Some(value),
                    _ => {}
                }
            }
        }
        let mut body = vec![0; length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }

        self.requests.lock().expect("request log").push(Request {
            method: method.to_owned(),
            path: path.to_owned(),
            authorization: authorization.clone(),
        });
        let allowed = self
            .rules
            .private_token
            .as_ref()
            .is_none_or(|token| authorization.as_deref() == Some(&format!("Bearer {token}")));
        let artifactory = self.rules.flavor == Flavor::Artifactory;
        let file = self.dir.join(path.trim_start_matches('/'));
        let redirect =
            self.rules.redirect.as_ref().filter(|(prefix, _)| path.starts_with(prefix.as_str()));
        let location = redirect
            .map_or_else(String::new, |(_, origin)| format!("Location: {origin}{path}\r\n"));
        let (status, content) = match method {
            _ if !allowed && artifactory => {
                ("401 Unauthorized", ARTIFACTORY_401.as_bytes().to_vec())
            }
            _ if !allowed => ("404 Not Found", b"Not found.".to_vec()),
            _ if redirect.is_some() => ("302 Found", Vec::new()),
            _ if artifactory && path.split('/').any(|segment| matches!(segment, "." | "..")) => {
                ("404 Not Found", b"{}".to_vec())
            }
            "GET" => match fs::read(&file) {
                Ok(content) => ("200 OK", content),
                Err(_) => ("404 Not Found", b"Not found.".to_vec()),
            },
            "PUT"
                if artifactory
                    || self.rules.writable.as_ref().is_some_and(|dir| path.starts_with(dir)) =>
            {
                fs::create_dir_all(file.parent().expect("uploaded file has a parent"))
                    .expect("create upload directory");
                fs::write(&file, &body).expect("store upload");
                ("201 Created", Vec::new())
            }
            _ => ("405 Method Not Allowed", Vec::new()),
        };
        let mut stream = stream;
        let head = format!(
            "HTTP/1.1 {status}\r\n{location}Content-Length: {}\r\nConnection: close\r\n\r\n",
            content.len()
        );
        let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&content));
    }
}
