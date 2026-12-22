//! Length-prefixed LSP messages over a byte stream.
use std::collections::HashSet;
use std::io::{self, BufRead, Read, Write};

const MAX_HEADER_BYTES: usize = 8 * 1024;
const MAX_CONTENT_BYTES: usize = 16 * 1024 * 1024;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn header_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn check_content_type(value: &str) -> io::Result<()> {
    let mut parts = value.split(';');
    let mime = parts.next().unwrap().trim();
    let (kind, subtype) = mime
        .split_once('/')
        .ok_or_else(|| invalid("invalid Content-Type"))?;
    if !header_token(kind) || !header_token(subtype) {
        return Err(invalid("invalid Content-Type"));
    }

    let mut charset_seen = false;
    for parameter in parts {
        let (key, value) = parameter
            .split_once('=')
            .ok_or_else(|| invalid("invalid Content-Type parameter"))?;
        let key = key.trim();
        let value = value.trim();
        if !header_token(key) || value.is_empty() {
            return Err(invalid("invalid Content-Type parameter"));
        }
        let value = value
            .strip_prefix('"')
            .and_then(|quoted| quoted.strip_suffix('"'))
            .unwrap_or(value);
        if key.eq_ignore_ascii_case("charset") {
            if charset_seen {
                return Err(invalid("duplicate Content-Type charset"));
            }
            if !value.eq_ignore_ascii_case("utf-8") && !value.eq_ignore_ascii_case("utf8") {
                return Err(invalid("LSP only supports UTF-8 content"));
            }
            charset_seen = true;
        }
    }
    Ok(())
}

/// Read a complete frame. Only EOF before the first header byte returns None.
pub fn read_frame(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut remaining = MAX_HEADER_BYTES;
    let mut seen = HashSet::new();
    let mut content_length = None;
    loop {
        let mut line = Vec::new();
        let count = (&mut *reader)
            .take((remaining + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if count == 0 && remaining == MAX_HEADER_BYTES {
            return Ok(None);
        }
        if count > remaining {
            return Err(invalid("LSP headers exceed the byte limit"));
        }
        remaining -= count;
        if !line.ends_with(b"\n") {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "incomplete LSP header",
            ));
        }
        let line = line
            .strip_suffix(b"\r\n")
            .ok_or_else(|| invalid("LSP headers require CRLF"))?;
        if line.is_empty() {
            break;
        }
        if !line
            .iter()
            .all(|byte| byte.is_ascii_graphic() || matches!(*byte, b' ' | b'\t'))
        {
            return Err(invalid("LSP headers require printable ASCII"));
        }
        let line = std::str::from_utf8(line).expect("ASCII header");
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| invalid("malformed LSP header"))?;
        if !header_token(name) {
            return Err(invalid("invalid LSP header name"));
        }
        let name = name.to_ascii_lowercase();
        if !seen.insert(name.clone()) {
            return Err(invalid("duplicate LSP header"));
        }
        let value = value.trim();
        if name == "content-length" {
            if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(invalid("invalid Content-Length"));
            }
            let length = value
                .parse::<usize>()
                .map_err(|_| invalid("invalid Content-Length"))?;
            if length > MAX_CONTENT_BYTES {
                return Err(invalid("LSP content exceeds the byte limit"));
            }
            content_length = Some(length);
        } else if name == "content-type" {
            check_content_type(value)?;
        }
    }

    let length = content_length.ok_or_else(|| invalid("missing Content-Length"))?;
    let mut content = vec![0; length];
    reader.read_exact(&mut content)?;
    Ok(Some(content))
}

/// Emit JSON with its exact byte length and flush it for delivery over stdio.
pub fn write_frame(writer: &mut impl Write, message: &serde_json::Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(message).map_err(io::Error::other)?;
    if bytes.len() > MAX_CONTENT_BYTES {
        return Err(invalid("LSP content exceeds the byte limit"));
    }
    write!(writer, "Content-Length: {}\r\n\r\n", bytes.len())?;
    writer.write_all(&bytes)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufReader, BufWriter, Cursor, ErrorKind};

    #[test]
    fn writes_the_byte_count_and_flushes() {
        let mut writer = BufWriter::new(Vec::new());
        write_frame(&mut writer, &json!("ž")).unwrap();
        assert_eq!(
            writer.get_ref(),
            "Content-Length: 4\r\n\r\n\"ž\"".as_bytes()
        );
        assert!(writer.buffer().is_empty());
    }

    #[test]
    fn frames_preserve_utf8_bytes_and_following_messages() {
        let first = json!({"method": "test", "value": "ž😀"});
        let second = json!({"id": 2, "result": null});
        let mut stream = Vec::new();
        write_frame(&mut stream, &first).unwrap();
        write_frame(&mut stream, &second).unwrap();
        let mut reader = BufReader::with_capacity(2, Cursor::new(stream));
        assert_eq!(
            read_frame(&mut reader).unwrap().unwrap(),
            serde_json::to_vec(&first).unwrap()
        );
        assert_eq!(
            read_frame(&mut reader).unwrap().unwrap(),
            serde_json::to_vec(&second).unwrap()
        );
        assert_eq!(read_frame(&mut reader).unwrap(), None);
    }

    #[test]
    fn accepts_case_insensitive_headers_and_compatible_charset_names() {
        for charset in ["utf-8", "UTF8", "\"UTF-8\""] {
            let input = format!(
                "content-length: 2\r\nCONTENT-TYPE: application/vscode-jsonrpc; charset={charset}\r\nX-Client: active\r\n\r\n{{}}"
            );
            assert_eq!(
                read_frame(&mut input.as_bytes()).unwrap(),
                Some(b"{}".to_vec())
            );
        }
        // JSON parsing remains the caller's job.
        assert_eq!(
            read_frame(&mut b"Content-Length: 1\r\n\r\n?".as_slice()).unwrap(),
            Some(b"?".to_vec())
        );
        assert_eq!(
            read_frame(&mut b"Content-Length: 0\r\n\r\n".as_slice()).unwrap(),
            Some(Vec::new())
        );
    }

    #[test]
    fn rejects_invalid_and_ambiguous_headers() {
        for mut bytes in [
            b"\r\n".as_slice(),
            b"Content-Length: 2\n\n{}",
            b"Content-Length: 2\r\ncontent-length: 2\r\n\r\n{}",
            b"Content-Length: -2\r\n\r\n{}",
            b"Content-Length: +2\r\n\r\n{}",
            b"Content-Length: two\r\n\r\n{}",
            b"Content-Length: 18446744073709551616\r\n\r\n",
            b"Content-Length: 2\r\nContent-Type: application/json; charset=utf-16\r\n\r\n{}",
            b"Content-Length: 2\r\nContent-Type: application/json; charset=utf8; charset=utf8\r\n\r\n{}",
            b"Content-Length: 2\r\nContent-Type: \r\n\r\n{}",
            b"Content-Length: 2\r\nX: \xff\r\n\r\n{}",
            b"Content-Length : 2\r\n\r\n{}",
        ] {
            assert_eq!(
                read_frame(&mut bytes).unwrap_err().kind(),
                ErrorKind::InvalidData,
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn rejects_truncated_and_oversized_messages() {
        for mut bytes in [
            b"Content-Length: 2".as_slice(),
            b"Content-Length: 2\r\n",
            b"Content-Length: 2\r\n\r\n{",
        ] {
            assert_eq!(
                read_frame(&mut bytes).unwrap_err().kind(),
                ErrorKind::UnexpectedEof
            );
        }
        let oversized = format!("Content-Length: {}\r\n\r\n", MAX_CONTENT_BYTES + 1);
        assert_eq!(
            read_frame(&mut oversized.as_bytes()).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        let mut reader = Cursor::new(vec![b'x'; MAX_HEADER_BYTES * 10]);
        assert_eq!(
            read_frame(&mut reader).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(reader.position() as usize, MAX_HEADER_BYTES + 1);
    }
}
