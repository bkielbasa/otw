//! HTTP/1.1 as a WinINet request speaks it: the request's headers (as
//! `HttpAddRequestHeaders` edits them), the request it sends, the
//! response's head and the body's framing (a length, chunks, or up to the
//! connection's end), and the headers `HttpQueryInfo` names by number.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

/// HTTP_ADDREQ_FLAG_*.
pub const ADD_IF_NEW: u32 = 0x1000_0000;
pub const ADD: u32 = 0x2000_0000;
pub const COALESCE_WITH_COMMA: u32 = 0x4000_0000;
pub const COALESCE_WITH_SEMICOLON: u32 = 0x0100_0000;
pub const REPLACE: u32 = 0x8000_0000;

/// Why headers could not be added.
#[derive(Debug, PartialEq, Eq)]
pub enum HeaderError {
    /// ERROR_HTTP_HEADER_ALREADY_EXISTS (ADD_IF_NEW).
    Exists,
    /// ERROR_HTTP_HEADER_NOT_FOUND (REPLACE of one not there).
    NotFound,
    /// ERROR_INVALID_PARAMETER: a line without a name.
    Invalid,
}

/// Headers in order, names as given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Headers(pub Vec<(String, String)>);

impl Headers {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// The `index`th header named `name`.
    pub fn nth(&self, name: &str, index: usize) -> Option<&str> {
        self.0.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).nth(index).map(|(_, v)| v.as_str())
    }

    pub fn count(&self, name: &str) -> usize {
        self.0.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).count()
    }

    pub fn remove(&mut self, name: &str) {
        self.0.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
    }

    pub fn set(&mut self, name: &str, value: &str) {
        self.remove(name);
        self.0.push((name.to_string(), value.to_string()));
    }

    /// Add the header lines in `text` (CRLF- or LF-separated) as
    /// `HttpAddRequestHeaders` does with `flags`.
    pub fn add_lines(&mut self, text: &str, flags: u32) -> Result<(), HeaderError> {
        for line in text.split('\n').map(|l| l.trim_end_matches('\r')).filter(|l| !l.trim().is_empty()) {
            let Some((name, value)) = line.split_once(':') else {
                return Err(HeaderError::Invalid);
            };
            let (name, value) = (name.trim(), value.trim());
            if name.is_empty() {
                return Err(HeaderError::Invalid);
            }
            self.add(name, value, flags)?;
        }
        Ok(())
    }

    fn add(&mut self, name: &str, value: &str, flags: u32) -> Result<(), HeaderError> {
        let existing = self.0.iter().position(|(n, _)| n.eq_ignore_ascii_case(name));
        if flags & REPLACE != 0 {
            match existing {
                Some(i) if value.is_empty() => {
                    self.0.remove(i);
                }
                Some(i) => self.0[i].1 = value.to_string(),
                None if flags & ADD != 0 && !value.is_empty() => self.0.push((name.to_string(), value.to_string())),
                None => return Err(HeaderError::NotFound),
            }
            return Ok(());
        }
        if flags & ADD_IF_NEW != 0 && existing.is_some() {
            return Err(HeaderError::Exists);
        }
        if flags & (COALESCE_WITH_COMMA | COALESCE_WITH_SEMICOLON) != 0 {
            if let Some(i) = existing {
                let separator = if flags & COALESCE_WITH_SEMICOLON != 0 { "; " } else { ", " };
                let old = core::mem::take(&mut self.0[i].1);
                self.0[i].1 = format!("{old}{separator}{value}");
                return Ok(());
            }
        }
        self.0.push((name.to_string(), value.to_string()));
        Ok(())
    }

    /// `Name: value\r\n` lines.
    pub fn text(&self) -> String {
        self.0.iter().map(|(n, v)| format!("{n}: {v}\r\n")).collect()
    }
}

/// The bytes of a request: its line, its headers, the blank line, and the
/// body.
pub fn request_bytes(verb: &str, target: &str, version: &str, headers: &Headers, body: &[u8]) -> Vec<u8> {
    let mut out = format!("{verb} {target} {version}\r\n{}\r\n", headers.text()).into_bytes();
    out.extend_from_slice(body);
    out
}

/// A response's head: its status line and headers, and the raw text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResponseHead {
    pub version: String,
    pub status: u16,
    pub reason: String,
    pub headers: Headers,
    /// The status line and header lines, as received (without the blank
    /// line).
    pub raw: Vec<String>,
}

/// Where a response's head ends in `bytes` (after the blank line), once
/// it is all there.
pub fn head_end(bytes: &[u8]) -> Option<usize> {
    let crlf = bytes.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4);
    let lf = bytes.windows(2).position(|w| w == b"\n\n").map(|i| i + 2);
    match (crlf, lf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Parse a response head (the bytes up to and with the blank line).
pub fn parse_head(bytes: &[u8]) -> Option<ResponseHead> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.split('\n').map(|l| l.trim_end_matches('\r'));
    let status_line = lines.next()?;
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next()?.to_string();
    if !version.starts_with("HTTP/") {
        return None;
    }
    let status = parts.next()?.trim().parse().ok()?;
    let reason = parts.next().unwrap_or("").to_string();
    let mut head = ResponseHead { version, status, reason, raw: vec![status_line.to_string()], ..ResponseHead::default() };
    for line in lines {
        if line.is_empty() {
            break;
        }
        // A folded line continues the header before it.
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = head.headers.0.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            head.headers.0.push((name.trim().to_string(), value.trim().to_string()));
            head.raw.push(line.to_string());
        }
    }
    Some(head)
}

/// How a response's body is delimited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Framing {
    /// So many bytes left.
    Length(u64),
    /// Chunks: the decoder's state.
    Chunked(Chunked),
    /// Up to the connection's end.
    UntilClose,
}

impl Framing {
    /// The framing of a response to `verb`.
    pub fn of(verb: &str, head: &ResponseHead) -> Framing {
        if verb.eq_ignore_ascii_case("HEAD") || head.status / 100 == 1 || head.status == 204 || head.status == 304 {
            return Framing::Length(0);
        }
        if head.headers.get("Transfer-Encoding").is_some_and(|t| t.to_ascii_lowercase().contains("chunked")) {
            return Framing::Chunked(Chunked::default());
        }
        match head.headers.get("Content-Length").and_then(|l| l.trim().parse().ok()) {
            Some(length) => Framing::Length(length),
            None => Framing::UntilClose,
        }
    }
}

/// The chunked transfer coding, decoded as bytes arrive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chunked {
    state: ChunkState,
    /// The size line read so far.
    line: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum ChunkState {
    /// Reading a chunk's size line.
    #[default]
    Size,
    /// So many bytes of the chunk left.
    Data(u64),
    /// The CRLF after a chunk's data.
    DataEnd,
    /// The trailer lines after the last chunk.
    Trailer,
    Done,
}

impl Chunked {
    /// Decode what `input` has, appending the body's bytes to `out`;
    /// how many bytes of `input` were used. Errors on a bad size line.
    pub fn feed(&mut self, input: &[u8], out: &mut VecDeque<u8>) -> Result<usize, ()> {
        let mut used = 0;
        while used < input.len() {
            match self.state {
                ChunkState::Done => break,
                ChunkState::Size | ChunkState::Trailer | ChunkState::DataEnd => {
                    let byte = input[used];
                    used += 1;
                    if byte != b'\n' {
                        self.line.push(byte);
                        if self.line.len() > 4096 {
                            return Err(());
                        }
                        continue;
                    }
                    let line = core::mem::take(&mut self.line);
                    let line = String::from_utf8_lossy(&line);
                    let line = line.trim();
                    self.state = match self.state {
                        ChunkState::DataEnd if line.is_empty() => ChunkState::Size,
                        ChunkState::DataEnd => return Err(()),
                        ChunkState::Trailer if line.is_empty() => ChunkState::Done,
                        ChunkState::Trailer => ChunkState::Trailer,
                        _ => {
                            let size = line.split(';').next().unwrap_or("").trim();
                            match u64::from_str_radix(size, 16) {
                                Ok(0) => ChunkState::Trailer,
                                Ok(size) => ChunkState::Data(size),
                                Err(_) => return Err(()),
                            }
                        }
                    };
                }
                ChunkState::Data(left) => {
                    let take = (left as usize).min(input.len() - used);
                    out.extend(&input[used..used + take]);
                    used += take;
                    let left = left - take as u64;
                    self.state = if left == 0 { ChunkState::DataEnd } else { ChunkState::Data(left) };
                }
            }
        }
        Ok(used)
    }

    pub fn done(&self) -> bool {
        self.state == ChunkState::Done
    }
}

/// HTTP_QUERY_* numbers and the headers they name.
pub const QUERY_MIME_VERSION: u32 = 0;
pub const QUERY_CONTENT_TYPE: u32 = 1;
pub const QUERY_CONTENT_LENGTH: u32 = 5;
pub const QUERY_DATE: u32 = 9;
pub const QUERY_LAST_MODIFIED: u32 = 11;
pub const QUERY_VERSION: u32 = 18;
pub const QUERY_STATUS_CODE: u32 = 19;
pub const QUERY_STATUS_TEXT: u32 = 20;
pub const QUERY_RAW_HEADERS: u32 = 21;
pub const QUERY_RAW_HEADERS_CRLF: u32 = 22;
pub const QUERY_REQUEST_METHOD: u32 = 45;
pub const QUERY_CUSTOM: u32 = 65535;

/// The header an HTTP_QUERY_* number names (None for the ones that are
/// not headers, or not known).
pub fn query_header(level: u32) -> Option<&'static str> {
    const NAMES: [&str; 79] = [
        "Mime-Version",
        "Content-Type",
        "Content-Transfer-Encoding",
        "Content-ID",
        "Content-Description",
        "Content-Length",
        "Content-Language",
        "Allow",
        "Public",
        "Date",
        "Expires",
        "Last-Modified",
        "Message-ID",
        "URI",
        "Derived-From",
        "Cost",
        "Link",
        "Pragma",
        "",
        "",
        "",
        "",
        "",
        "Connection",
        "Accept",
        "Accept-Charset",
        "Accept-Encoding",
        "Accept-Language",
        "Authorization",
        "Content-Encoding",
        "Forwarded",
        "From",
        "If-Modified-Since",
        "Location",
        "Orig-URI",
        "Referer",
        "Retry-After",
        "Server",
        "Title",
        "User-Agent",
        "WWW-Authenticate",
        "Proxy-Authenticate",
        "Accept-Ranges",
        "Set-Cookie",
        "Cookie",
        "",
        "Refresh",
        "Content-Disposition",
        "Age",
        "Cache-Control",
        "Content-Base",
        "Content-Location",
        "Content-MD5",
        "Content-Range",
        "ETag",
        "Host",
        "If-Match",
        "If-None-Match",
        "If-Range",
        "If-Unmodified-Since",
        "Max-Forwards",
        "Proxy-Authorization",
        "Range",
        "Transfer-Encoding",
        "Upgrade",
        "Vary",
        "Via",
        "Warning",
        "Expect",
        "Proxy-Connection",
        "Unless-Modified-Since",
        "",
        "",
        "",
        "",
        "Proxy-Support",
        "Authentication-Info",
        "PassportURLs",
        "PassportConfig",
    ];
    NAMES.get(level as usize).copied().filter(|n| !n.is_empty())
}

/// An HTTP date (RFC 1123, RFC 850 or asctime) as (year, month, day,
/// weekday, hour, minute, second).
pub fn parse_date(text: &str) -> Option<[u16; 7]> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    const DAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];
    let words: Vec<&str> = text.split(|c: char| c == ' ' || c == ',' || c == '-').filter(|w| !w.is_empty()).collect();
    let weekday = DAYS.iter().position(|d| words.first().is_some_and(|w| w.to_ascii_lowercase().starts_with(d)))? as u16;
    let month_of = |w: &str| MONTHS.iter().position(|m| w.to_ascii_lowercase().starts_with(m)).map(|m| m as u16 + 1);
    let (day, month, year, time) = if let Some(month) = words.get(1).and_then(|w| month_of(w)) {
        // asctime: Sun Nov  6 08:49:37 1994
        (words.get(2)?.parse().ok()?, month, words.get(4)?.parse().ok()?, *words.get(3)?)
    } else {
        (words.get(1)?.parse().ok()?, month_of(words.get(2)?)?, words.get(3)?.parse::<u16>().ok()?, *words.get(4)?)
    };
    let year = if year < 70 { year + 2000 } else if year < 100 { year + 1900 } else { year };
    let mut hms = time.split(':').map(|p| p.parse::<u16>().ok());
    let (hour, minute, second) = (hms.next()??, hms.next()??, hms.next()??);
    Some([year, month, day, weekday, hour, minute, second])
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn headers_are_added_replaced_and_coalesced() {
        let mut h = Headers::default();
        h.add_lines("Content-Type: application/json\r\nX-A: 1\r\n", ADD).unwrap();
        assert_eq!(h.get("content-type"), Some("application/json"));
        assert_eq!(h.add_lines("x-a: 2", ADD_IF_NEW), Err(HeaderError::Exists));
        h.add_lines("X-A: 2", COALESCE_WITH_COMMA).unwrap();
        assert_eq!(h.get("X-A"), Some("1, 2"));
        h.add_lines("X-A: 3", REPLACE).unwrap();
        assert_eq!(h.get("X-A"), Some("3"));
        h.add_lines("X-A:", REPLACE).unwrap();
        assert_eq!(h.get("X-A"), None);
        assert_eq!(h.add_lines("X-B: 1", REPLACE), Err(HeaderError::NotFound));
        h.add_lines("X-B: 1", REPLACE | ADD).unwrap();
        h.add_lines("Cookie: a=1", 0).unwrap();
        h.add_lines("Cookie: b=2", 0).unwrap();
        assert_eq!(h.count("cookie"), 2);
        assert_eq!(h.add_lines("no colon", 0), Err(HeaderError::Invalid));
        assert_eq!(request_bytes("POST", "/p", "HTTP/1.1", &h, b"{}"), b"POST /p HTTP/1.1\r\nContent-Type: application/json\r\nX-B: 1\r\nCookie: a=1\r\nCookie: b=2\r\n\r\n{}".to_vec());
    }

    #[test]
    fn a_response_head_is_parsed() {
        let bytes = b"HTTP/1.1 302 Found\r\nLocation: https://x/\r\nX-Long: a\r\n b\r\nContent-Length: 0\r\n\r\nbody";
        let end = head_end(bytes).unwrap();
        assert_eq!(&bytes[end..], b"body");
        let head = parse_head(&bytes[..end]).unwrap();
        assert_eq!((head.version.as_str(), head.status, head.reason.as_str()), ("HTTP/1.1", 302, "Found"));
        assert_eq!(head.headers.get("location"), Some("https://x/"));
        assert_eq!(head.headers.get("X-Long"), Some("a b"));
        assert_eq!(head.raw[0], "HTTP/1.1 302 Found");
        assert_eq!(Framing::of("GET", &head), Framing::Length(0));
        assert_eq!(parse_head(b"garbage\r\n\r\n"), None);
        let head = parse_head(b"HTTP/1.0 200 OK\r\n\r\n").unwrap();
        assert_eq!(Framing::of("GET", &head), Framing::UntilClose);
        assert_eq!(Framing::of("HEAD", &head), Framing::Length(0));
        let head = parse_head(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
        assert!(matches!(Framing::of("GET", &head), Framing::Chunked(_)));
    }

    #[test]
    fn chunks_are_decoded_however_they_arrive() {
        let body = b"4\r\nWiki\r\n5;ext=1\r\npedia\r\nE\r\n in\r\n\r\nchunks.\r\n0\r\nTrailer: x\r\n\r\n";
        for split in [1, 3, 7, body.len()] {
            let mut decoder = Chunked::default();
            let mut out = VecDeque::new();
            for piece in body.chunks(split) {
                assert_eq!(decoder.feed(piece, &mut out), Ok(piece.len()));
            }
            assert!(decoder.done());
            assert_eq!(out.iter().copied().collect::<Vec<u8>>(), b"Wikipedia in\r\n\r\nchunks.".to_vec());
        }
        let mut decoder = Chunked::default();
        assert_eq!(decoder.feed(b"zz\r\n", &mut VecDeque::new()), Err(()));
    }

    #[test]
    fn query_numbers_name_headers_and_dates_parse() {
        assert_eq!(query_header(QUERY_CONTENT_LENGTH), Some("Content-Length"));
        assert_eq!(query_header(33), Some("Location"));
        assert_eq!(query_header(QUERY_STATUS_CODE), None);
        assert_eq!(parse_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some([1994, 11, 6, 0, 8, 49, 37]));
        assert_eq!(parse_date("Sunday, 06-Nov-94 08:49:37 GMT"), Some([1994, 11, 6, 0, 8, 49, 37]));
        assert_eq!(parse_date("Sun Nov  6 08:49:37 1994"), Some([1994, 11, 6, 0, 8, 49, 37]));
        assert_eq!(parse_date("yesterday"), None);
    }
}
