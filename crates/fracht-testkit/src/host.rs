//! A plain file host over HTTP. By default it behaves like a git forge
//! serving raw files: it accepts uploads only below one path, refuses writes
//! elsewhere with 405, and can hide everything from requests without the
//! right token by answering 404, as Gitea does for private repositories.
//! As [`Flavor::Artifactory`] it behaves like a generic repository of JFrog
//! Artifactory instead. It can honor conditional writes, and it can play
//! another writer that changes a file at a chosen moment of a client's work.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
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
    /// Redirects with 303 See Other instead of 302.
    pub see_other: bool,
    /// Sends an `ETag` and refuses a `PUT` with 412 whose `If-Match` or
    /// `If-None-Match: *` does not hold.
    pub conditional: bool,
    pub interference: Option<Interference>,
}

/// Another writer that replaces one file once, at a moment counted in the
/// requests for that file.
pub struct Interference {
    /// The URL path of the file.
    pub path: String,
    pub moment: Moment,
    pub contents: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// After the n-th `GET` of the file has been answered.
    AfterGet(usize),
    /// Before the n-th `PUT` of the file is handled.
    BeforePut(usize),
    /// After the n-th `PUT` of the file has been handled.
    AfterPut(usize),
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
        let served = Arc::new(Served {
            dir: dir.to_owned(),
            rules,
            requests: Arc::clone(&requests),
            counts: Mutex::default(),
        });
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
    /// Requests for the file of the interference so far, by method.
    counts: Mutex<HashMap<String, usize>>,
}

fn etag(content: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    format!("\"{:016x}\"", hasher.finish())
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
        let (mut if_match, mut if_none_match) = (None, None);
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
                    "if-match" => if_match = Some(value),
                    "if-none-match" => if_none_match = Some(value),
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
        let interfering = self.rules.interference.as_ref().filter(|rule| rule.path == path);
        let count = interfering.map_or(0, |_| {
            let mut requests = self.counts.lock().expect("request counts");
            let count = requests.entry(method.to_owned()).or_default();
            *count += 1;
            *count
        });
        let interfere = |moment: Moment| {
            if let Some(rule) = interfering.filter(|rule| rule.moment == moment) {
                fs::create_dir_all(file.parent().expect("hosted file has a parent"))
                    .expect("create hosted directory");
                fs::write(&file, &rule.contents).expect("interfere");
            }
        };
        if method == "PUT" {
            interfere(Moment::BeforePut(count));
        }
        let current = fs::read(&file).ok();
        let condition_holds = match (&if_match, &if_none_match, &current) {
            _ if !self.rules.conditional => true,
            (Some(tag), _, Some(content)) => *tag == etag(content),
            (Some(_), _, None) => false,
            (None, Some(star), Some(_)) => star != "*",
            _ => true,
        };
        let mut tag = String::new();
        let (status, content) = match method {
            _ if !allowed && artifactory => {
                ("401 Unauthorized", ARTIFACTORY_401.as_bytes().to_vec())
            }
            _ if !allowed => ("404 Not Found", b"Not found.".to_vec()),
            _ if redirect.is_some() && self.rules.see_other => ("303 See Other", Vec::new()),
            _ if redirect.is_some() => ("302 Found", Vec::new()),
            _ if artifactory && path.split('/').any(|segment| matches!(segment, "." | "..")) => {
                ("404 Not Found", b"{}".to_vec())
            }
            "GET" => match current {
                Some(content) => {
                    if self.rules.conditional {
                        tag = format!("ETag: {}\r\n", etag(&content));
                    }
                    ("200 OK", content)
                }
                None => ("404 Not Found", b"Not found.".to_vec()),
            },
            "PUT" if !condition_holds => ("412 Precondition Failed", Vec::new()),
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
        match method {
            "GET" => interfere(Moment::AfterGet(count)),
            "PUT" => interfere(Moment::AfterPut(count)),
            _ => {}
        }
        let mut stream = stream;
        let head = format!(
            "HTTP/1.1 {status}\r\n{location}{tag}Content-Length: {}\r\nConnection: close\r\n\r\n",
            content.len()
        );
        let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&content));
    }
}
