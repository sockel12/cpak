//! The base protocol: messages of JSON-RPC 2.0, each after a
//! `Content-Length` header.

use std::io::{self, BufRead, Write};

use serde_json::{Value, json};

/// Larger messages are refused rather than read into memory.
const MAX_LENGTH: u64 = 64 << 20;

#[derive(Debug, thiserror::Error)]
pub enum FramingError {
    #[error("cannot read from the client: {0}")]
    Read(#[from] io::Error),
    #[error("the client sent a header line that is not `Name: value`: {0:?}")]
    Header(String),
    #[error("the client sent a message without a valid `Content-Length` header")]
    NoLength,
    #[error("the client sent a message of {0} bytes; at most {MAX_LENGTH} are accepted")]
    TooLong(u64),
    #[error("the client closed the connection in the middle of a message")]
    Truncated,
}

/// The body of the next message, or `None` once the client has closed the
/// connection between messages.
pub fn read(input: &mut impl BufRead) -> Result<Option<Vec<u8>>, FramingError> {
    let mut length = None;
    let mut first = true;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return if first { Ok(None) } else { Err(FramingError::Truncated) };
        }
        first = false;
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        let (name, value) =
            line.split_once(':').ok_or_else(|| FramingError::Header(line.to_owned()))?;
        if name.trim().eq_ignore_ascii_case("content-length") {
            length = Some(value.trim().parse::<u64>().map_err(|_| FramingError::NoLength)?);
        }
    }
    let length = length.ok_or(FramingError::NoLength)?;
    if length > MAX_LENGTH {
        return Err(FramingError::TooLong(length));
    }
    let length = usize::try_from(length).map_err(|_| FramingError::TooLong(length))?;
    let mut body = vec![0; length];
    input.read_exact(&mut body).map_err(|error| match error.kind() {
        io::ErrorKind::UnexpectedEof => FramingError::Truncated,
        _ => FramingError::Read(error),
    })?;
    Ok(Some(body))
}

pub fn write(output: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = message.to_string();
    write!(output, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    output.flush()
}

pub fn response(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub fn notification(method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const SERVER_NOT_INITIALIZED: i64 = -32002;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_framed_by_their_length() {
        let mut input =
            &b"Content-Length: 2\r\nContent-Type: x\r\n\r\n{}content-length:4\r\n\r\nnull"[..];
        assert_eq!(read(&mut input).unwrap().unwrap(), b"{}");
        assert_eq!(read(&mut input).unwrap().unwrap(), b"null");
        assert!(read(&mut input).unwrap().is_none());
        for (bad, expected) in [
            (&b"Content-Type: x\r\n\r\n{}"[..], "without a valid `Content-Length`"),
            (b"Content-Length: two\r\n\r\n", "without a valid `Content-Length`"),
            (b"Content-Length: 9\r\n\r\n{}", "in the middle of a message"),
            (b"Content-Length: 2\r\n", "in the middle of a message"),
            (b"hello\r\n\r\n", "not `Name: value`"),
            (b"Content-Length: 99999999999\r\n\r\n", "at most"),
        ] {
            let mut input = bad;
            let error = read(&mut input).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
        let mut output = Vec::new();
        write(&mut output, &json!({"a": "ä"})).unwrap();
        assert_eq!(output, "Content-Length: 10\r\n\r\n{\"a\":\"ä\"}".as_bytes());
    }
}
