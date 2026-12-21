//! The subset of HTTP/1.1 the registry speaks: one request per connection,
//! bodies framed by `Content-Length`. Parsing and printing work on plain
//! readers and writers; sockets and timeouts are the server's business.

use std::fs::File;
use std::io::{self, BufRead, Read, Write};

/// Bounds the memory a client can claim before it has said anything useful.
pub const MAX_HEAD_BYTES: u64 = 16 * 1024;

pub const TEXT: &str = "text/plain; charset=utf-8";
pub const JSON: &str = "application/json";
pub const BINARY: &str = "application/octet-stream";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Put,
    Delete,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestHead {
    pub method: Method,
    /// Path and query as the client sent them, still percent-encoded.
    pub target: String,
    pub authorization: Option<String>,
    pub content_length: Option<u64>,
    /// The client waits for `100 Continue` before it sends the body.
    pub expects_continue: bool,
}

impl RequestHead {
    pub fn new(method: Method, target: impl Into<String>) -> Self {
        Self {
            method,
            target: target.into(),
            authorization: None,
            content_length: None,
            expects_continue: false,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HeadError {
    #[error("the connection closed before a request arrived")]
    Closed,
    #[error("cannot read the request: {0}")]
    Io(#[from] io::Error),
    #[error("the request line and headers are larger than {MAX_HEAD_BYTES} bytes")]
    TooLarge,
    #[error("the request is malformed: {0}")]
    Malformed(&'static str),
    #[error("only HTTP/1.0 and HTTP/1.1 are supported")]
    UnsupportedVersion,
    #[error("Transfer-Encoding is not supported; send the body with Content-Length")]
    UnsupportedTransferEncoding,
}

impl HeadError {
    /// What to tell the client, if it is still there to be told.
    pub fn response(&self) -> Option<Response> {
        let status = match self {
            Self::Closed | Self::Io(_) => return None,
            Self::TooLarge => 431,
            Self::Malformed(_) => 400,
            Self::UnsupportedVersion => 505,
            Self::UnsupportedTransferEncoding => 501,
        };
        Some(Response::text(status, self.to_string()))
    }
}

pub fn read_head(reader: &mut impl BufRead) -> Result<RequestHead, HeadError> {
    let mut reader = reader.take(MAX_HEAD_BYTES);

    let request_line = read_line(&mut reader)?.ok_or(HeadError::Closed)?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(HeadError::Malformed("the request line is not `METHOD target HTTP/1.1`"));
    };
    match version {
        "HTTP/1.0" | "HTTP/1.1" => {}
        _ if version.starts_with("HTTP/") => return Err(HeadError::UnsupportedVersion),
        _ => return Err(HeadError::Malformed("the request line names no HTTP version")),
    }
    let method = match method {
        "GET" => Method::Get,
        "HEAD" => Method::Head,
        "PUT" => Method::Put,
        "DELETE" => Method::Delete,
        _ => Method::Other,
    };
    let mut head = RequestHead::new(method, target);

    loop {
        let line =
            read_line(&mut reader)?.ok_or(HeadError::Io(io::ErrorKind::UnexpectedEof.into()))?;
        if line.is_empty() {
            return Ok(head);
        }
        let (name, value) =
            line.split_once(':').ok_or(HeadError::Malformed("a header line has no colon"))?;
        if name.is_empty() || name.contains(|c: char| !c.is_ascii_graphic()) {
            return Err(HeadError::Malformed("a header name is empty or contains a space"));
        }
        let value = value.trim();

        if name.eq_ignore_ascii_case("Authorization") {
            // Two credentials leave open which one a proxy in front has checked.
            if head.authorization.replace(value.to_owned()).is_some() {
                return Err(HeadError::Malformed("Authorization is given twice"));
            }
        } else if name.eq_ignore_ascii_case("Content-Length") {
            let valid = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
            let length = value.parse().ok().filter(|_| valid);
            let length = length.ok_or(HeadError::Malformed("Content-Length is not a number"))?;
            if head.content_length.replace(length).is_some() {
                return Err(HeadError::Malformed("Content-Length is given twice"));
            }
        } else if name.eq_ignore_ascii_case("Transfer-Encoding") {
            return Err(HeadError::UnsupportedTransferEncoding);
        } else if name.eq_ignore_ascii_case("Expect") {
            head.expects_continue = value.eq_ignore_ascii_case("100-continue");
        }
    }
}

/// `None` means the stream ended before the line began.
fn read_line<R: BufRead>(reader: &mut io::Take<R>) -> Result<Option<String>, HeadError> {
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line)?;
    if line.pop() != Some(b'\n') {
        return if reader.limit() == 0 {
            Err(HeadError::TooLarge)
        } else if line.is_empty() {
            Ok(None)
        } else {
            Err(HeadError::Io(io::ErrorKind::UnexpectedEof.into()))
        };
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    String::from_utf8(line).map(Some).map_err(|_| HeadError::Malformed("it is not UTF-8"))
}

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub headers: Vec<(&'static str, &'static str)>,
    pub body: Body,
    /// What went wrong inside the server. For the operator's log, never sent:
    /// it names the server's files.
    pub failure: Option<String>,
}

#[derive(Debug)]
pub enum Body {
    Bytes(Vec<u8>),
    /// Sent from disk, so a download does not hold the whole file in memory.
    File {
        file: File,
        len: u64,
    },
}

impl Response {
    pub fn new(status: u16, content_type: &'static str, body: Body) -> Self {
        Self { status, content_type, headers: Vec::new(), body, failure: None }
    }

    /// A plain-text message on one line.
    pub fn text(status: u16, message: impl Into<String>) -> Self {
        let mut message = message.into();
        if !message.ends_with('\n') {
            message.push('\n');
        }
        Self::new(status, TEXT, Body::Bytes(message.into_bytes()))
    }

    pub fn with_header(mut self, name: &'static str, value: &'static str) -> Self {
        self.headers.push((name, value));
        self
    }
}

impl Body {
    pub fn len(&self) -> u64 {
        match self {
            Self::Bytes(bytes) => bytes.len() as u64,
            Self::File { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Prints the response. A `HEAD` request gets the headers without the body.
pub fn write_response(
    writer: &mut impl Write,
    response: Response,
    include_body: bool,
) -> io::Result<()> {
    let Response { status, content_type, headers, body, failure: _ } = response;
    write!(writer, "HTTP/1.1 {status} {}\r\n", reason(status))?;
    write!(writer, "Content-Type: {content_type}\r\n")?;
    write!(writer, "Content-Length: {}\r\n", body.len())?;
    for (name, value) in headers {
        write!(writer, "{name}: {value}\r\n")?;
    }
    writer.write_all(b"Connection: close\r\n\r\n")?;
    if include_body {
        match body {
            Body::Bytes(bytes) => writer.write_all(&bytes)?,
            Body::File { file, len } => {
                io::copy(&mut file.take(len), writer)?;
            }
        }
    }
    writer.flush()
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        411 => "Length Required",
        413 => "Content Too Large",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        505 => "HTTP Version Not Supported",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(request: &str) -> Result<RequestHead, HeadError> {
        read_head(&mut request.as_bytes())
    }

    #[test]
    fn request_with_headers_is_parsed_and_the_body_is_left_unread() {
        let request = "PUT /api/v1/packages/fmt/1.0.0 HTTP/1.1\r\nHost: x\r\n\
                       authorization:  Bearer abc \r\nContent-Length: 4\r\n\
                       Expect: 100-continue\r\n\r\nbody";
        let mut reader = request.as_bytes();
        let head = read_head(&mut reader).unwrap();
        assert_eq!(head.method, Method::Put);
        assert_eq!(head.target, "/api/v1/packages/fmt/1.0.0");
        assert_eq!(head.authorization.as_deref(), Some("Bearer abc"));
        assert_eq!(head.content_length, Some(4));
        assert!(head.expects_continue);
        assert_eq!(reader, b"body");
    }

    #[test]
    fn bare_line_feeds_and_unknown_methods_are_tolerated() {
        let head = head("PATCH /x HTTP/1.0\n\n").unwrap();
        assert_eq!(head, RequestHead::new(Method::Other, "/x"));
    }

    #[test]
    fn silent_connection_is_told_apart_from_a_cut_off_request() {
        assert!(matches!(head(""), Err(HeadError::Closed)));
        assert!(matches!(head("GET / HT"), Err(HeadError::Io(_))));
        assert!(matches!(head("GET / HTTP/1.1\r\nHost: x\r\n"), Err(HeadError::Io(_))));
    }

    #[test]
    fn malformed_requests_are_refused() {
        for request in [
            "GET /\r\n\r\n",
            "GET / extra HTTP/1.1\r\n\r\n",
            "GET / FTP/1.1\r\n\r\n",
            "GET / HTTP/1.1\r\nno colon\r\n\r\n",
            "GET / HTTP/1.1\r\n folded: x\r\n\r\n",
            "GET / HTTP/1.1\r\nContent-Length: +4\r\n\r\n",
            "GET / HTTP/1.1\r\nContent-Length: 4\r\nContent-Length: 4\r\n\r\n",
            "GET / HTTP/1.1\r\nContent-Length: 99999999999999999999999\r\n\r\n",
            "GET / HTTP/1.1\r\nAuthorization: a\r\nAuthorization: b\r\n\r\n",
        ] {
            let error = head(request).unwrap_err();
            assert!(matches!(error, HeadError::Malformed(_)), "{request:?}: {error}");
            assert_eq!(error.response().unwrap().status, 400);
        }
    }

    #[test]
    fn invalid_utf8_is_malformed() {
        let error = read_head(&mut &b"GET /\xff HTTP/1.1\r\n\r\n"[..]).unwrap_err();
        assert!(matches!(error, HeadError::Malformed(_)), "{error}");
    }

    #[test]
    fn unsupported_protocol_features_get_their_own_status() {
        let error = head("GET / HTTP/2.0\r\n\r\n").unwrap_err();
        assert_eq!(error.response().unwrap().status, 505);
        let error = head("PUT / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap_err();
        assert_eq!(error.response().unwrap().status, 501);
    }

    #[test]
    fn oversized_head_is_cut_off_at_the_limit() {
        let padding = "x".repeat(MAX_HEAD_BYTES as usize);
        let error = head(&format!("GET / HTTP/1.1\r\nX-Padding: {padding}\r\n\r\n")).unwrap_err();
        assert!(matches!(error, HeadError::TooLarge), "{error}");
        assert_eq!(error.response().unwrap().status, 431);
    }

    #[test]
    fn response_is_printed_with_length_and_close() {
        let response = Response::text(401, "no token").with_header("WWW-Authenticate", "Bearer");
        let mut printed = Vec::new();
        write_response(&mut printed, response, true).unwrap();
        assert_eq!(
            String::from_utf8(printed).unwrap(),
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: text/plain; charset=utf-8\r\n\
             Content-Length: 9\r\nWWW-Authenticate: Bearer\r\nConnection: close\r\n\r\nno token\n"
        );
    }

    #[test]
    fn head_response_announces_the_length_but_has_no_body() {
        let mut printed = Vec::new();
        write_response(&mut printed, Response::text(200, "hello"), false).unwrap();
        let printed = String::from_utf8(printed).unwrap();
        assert!(printed.contains("Content-Length: 6\r\n"), "{printed}");
        assert!(printed.ends_with("\r\n\r\n"), "{printed}");
    }
}
