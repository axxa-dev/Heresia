//! Minimal HTTP/1.1 over a local Unix socket or Windows named pipe, for engine APIs.
//! One request per connection (`Connection: close`); bodies may be chunked.
use std::io::{Read, Write};
#[cfg(unix)]
use std::time::Duration;

pub const MAX_BODY: usize = 2 * 1024 * 1024;
const MAX_HEAD: usize = 64 * 1024;
#[cfg(unix)]
const TIMEOUT: Duration = Duration::from_secs(8);

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Could not connect, write or read: the outcome of a write request is unknown.
    Transport,
    TooLarge,
    Malformed,
}

pub fn request(endpoint: &str, method: &str, path: &str) -> Result<Response, Error> {
    let mut stream = connect(endpoint).map_err(|_| Error::Transport)?;
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nAccept: application/json\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    stream
        .write_all(head.as_bytes())
        .map_err(|_| Error::Transport)?;
    stream.flush().map_err(|_| Error::Transport)?;
    let mut raw = Vec::new();
    let read = stream
        .take((MAX_HEAD + MAX_BODY + 1) as u64)
        .read_to_end(&mut raw)
        .map_err(|_| Error::Transport)?;
    if read > MAX_HEAD + MAX_BODY {
        return Err(Error::TooLarge);
    }
    parse(&raw)
}

#[cfg(unix)]
fn connect(endpoint: &str) -> std::io::Result<Box<dyn ReadWrite>> {
    let stream = std::os::unix::net::UnixStream::connect(endpoint)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    Ok(Box::new(stream))
}

#[cfg(windows)]
fn connect(endpoint: &str) -> std::io::Result<Box<dyn ReadWrite>> {
    if !super::valid_endpoint(endpoint) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok(Box::new(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(endpoint)?,
    ))
}

/// True when this user can open the endpoint (exists, is a socket, and is permitted).
pub fn reachable(endpoint: &str) -> bool {
    connect(endpoint).is_ok()
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

fn parse(raw: &[u8]) -> Result<Response, Error> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or(Error::Malformed)?;
    if split > MAX_HEAD {
        return Err(Error::TooLarge);
    }
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| Error::Malformed)?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.strip_prefix("HTTP/1."))
        .and_then(|rest| rest.split(' ').nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .filter(|code| (100..600).contains(code))
        .ok_or(Error::Malformed)?;
    let mut chunked = false;
    let mut length = None;
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(Error::Malformed)?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.eq_ignore_ascii_case("chunked");
        } else if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.parse::<usize>().map_err(|_| Error::Malformed)?);
        }
    }
    let rest = &raw[split + 4..];
    let body = if chunked {
        dechunk(rest)?
    } else if let Some(length) = length {
        if length > MAX_BODY {
            return Err(Error::TooLarge);
        }
        rest.get(..length).ok_or(Error::Malformed)?.to_vec()
    } else {
        rest.to_vec()
    };
    if body.len() > MAX_BODY {
        return Err(Error::TooLarge);
    }
    Ok(Response { status, body })
}

fn dechunk(mut rest: &[u8]) -> Result<Vec<u8>, Error> {
    let mut body = Vec::new();
    loop {
        let line_end = rest
            .windows(2)
            .position(|window| window == b"\r\n")
            .ok_or(Error::Malformed)?;
        let size_text = std::str::from_utf8(&rest[..line_end]).map_err(|_| Error::Malformed)?;
        let size_text = size_text.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_text, 16).map_err(|_| Error::Malformed)?;
        rest = &rest[line_end + 2..];
        if size == 0 {
            return Ok(body);
        }
        if size > MAX_BODY - body.len().min(MAX_BODY) {
            return Err(Error::TooLarge);
        }
        let chunk = rest.get(..size).ok_or(Error::Malformed)?;
        body.extend_from_slice(chunk);
        rest = rest.get(size + 2..).ok_or(Error::Malformed)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunked_and_sized_bodies_decode_and_limits_hold() {
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n[1,2\r\n2;x=y\r\n,3\r\n1\r\n]\r\n0\r\n\r\n";
        let response = parse(chunked).unwrap();
        assert_eq!(
            (response.status, response.body.as_slice()),
            (200, b"[1,2,3]".as_slice())
        );
        let sized = b"HTTP/1.0 404 Not Found\r\ncontent-length: 2\r\n\r\n{}trailing";
        assert_eq!(parse(sized).unwrap().body, b"{}");
        assert_eq!(
            parse(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap().status,
            204
        );
        assert_eq!(parse(b"garbage").err(), Some(Error::Malformed));
        let huge = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY + 1
        );
        assert_eq!(parse(huge.as_bytes()).err(), Some(Error::TooLarge));
        assert_eq!(
            parse(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nab").err(),
            Some(Error::Malformed)
        );
    }
}
