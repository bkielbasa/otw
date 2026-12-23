//! The test bridge's protocol (#1787): plain HTTP/1.1 framing, one request
//! per connection, every request and every answer to one carrying an
//! HMAC-SHA256 under the machine's secret (`\EFI\OTW\BRIDGE.TXT`). Pure
//! code: the request parser (bounded, never panicking on any input), the
//! MACs, the replay guard and the routes. `scripts/otw-remote.py` speaks
//! the other side; `docs/test-bridge.md` says what it means.
//!
//! A request:
//!
//! ```text
//! POST /type HTTP/1.1
//! X-OTW-Boot: 0123456789abcdef      ("-" for /hello)
//! X-OTW-Counter: 42                 (0 for /hello)
//! X-OTW-MAC: <64 hex digits>
//! Content-Length: 5
//!
//! hello
//! ```
//!
//! Its MAC is over `otw-bridge-1 request\n{method}\n{path}\n{boot}\n
//! {counter}\n{sha256 of the body, hex}`. The kernel takes a counter only
//! if it is above the last it took this boot, and only with this boot's
//! nonce (a request seen before, or recorded at an earlier boot, is
//! refused). `/hello?c=<challenge>` tells the nonce and the last counter.
//! An answer's MAC is over `otw-bridge-1 response\n{status}\n{method}\n
//! {path}\n{boot}\n{counter}\n{sha256 of the body, hex}`: bound to the
//! request it answers (its counter, or hello's challenge).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use otw_vm::win32::security::sha256::{equal, Hmac, Sha256};

/// The port the bridge listens on.
pub const PORT: u16 = 7787;
/// The protocol's name, in every MAC'd message.
pub const VERSION: &str = "otw-bridge-1";
/// The most a request's head (request line and headers) may be.
pub const MAX_HEAD: usize = 8192;
/// The most a request's body may be.
pub const MAX_BODY: usize = 64 * 1024;
/// The most a request's path may be.
pub const MAX_PATH: usize = 1024;

/// The secret `BRIDGE.TXT` holds: its first line that is neither empty
/// nor a `#` comment, 64 hex digits (32 bytes). Anything else (a short or
/// long line, other characters, all zero bytes): none, the bridge stays
/// off.
pub fn parse_secret(text: &[u8]) -> Option<[u8; 32]> {
    let text = core::str::from_utf8(text).ok()?;
    let line = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    let secret = hex32(line)?;
    (secret.iter().any(|&b| b != secret[0])).then_some(secret)
}

fn hex_value(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// 32 bytes written as exactly 64 hex digits.
pub fn hex32(text: &str) -> Option<[u8; 32]> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in bytes.chunks(2).enumerate() {
        out[i] = hex_value(pair[0])? << 4 | hex_value(pair[1])?;
    }
    Some(out)
}

/// Bytes as lower-case hex.
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

/// A whole request, as received (not yet checked).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub boot: String,
    pub counter: u64,
    pub mac: [u8; 32],
    pub body: Vec<u8>,
}

/// What the bytes received so far make.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    /// Not all of the request yet.
    More,
    Done(Request),
    /// Not a request the bridge takes: the status to answer and why.
    Bad(u16, &'static str),
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// A decimal number of at most 20 digits that fits 64 bits.
fn decimal(text: &str) -> Option<u64> {
    if text.is_empty() || text.len() > 20 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.bytes().try_fold(0u64, |n, b| n.checked_mul(10)?.checked_add(u64::from(b - b'0')))
}

/// Parse the bytes received so far. Bounded: a head longer than
/// [`MAX_HEAD`], a body longer than [`MAX_BODY`] or bytes after the body
/// are refused, so the caller never keeps more than those.
pub fn parse(buffer: &[u8]) -> Parsed {
    let Some(end) = find(&buffer[..buffer.len().min(MAX_HEAD)], b"\r\n\r\n") else {
        return if buffer.len() >= MAX_HEAD { Parsed::Bad(431, "the request's head is too long") } else { Parsed::More };
    };
    let head = &buffer[..end];
    if !head.iter().all(|&b| b == b'\r' || b == b'\n' || (b' '..=b'~').contains(&b)) {
        return Parsed::Bad(400, "the request's head is not plain ASCII");
    }
    // (ASCII: one byte a character.)
    let Ok(head) = core::str::from_utf8(head) else {
        return Parsed::Bad(400, "the request's head is not plain ASCII");
    };
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let (Some(method), Some(path), Some(version), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Parsed::Bad(400, "the request line is not METHOD PATH HTTP/1.x");
    };
    if method != "GET" && method != "POST" {
        return Parsed::Bad(405, "only GET and POST");
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Parsed::Bad(400, "the request line is not METHOD PATH HTTP/1.x");
    }
    if !path.starts_with('/') || path.len() > MAX_PATH {
        return Parsed::Bad(400, "the path must start with / and be at most 1024 characters");
    }
    let (mut boot, mut counter, mut mac, mut length) = (None, None, None, None);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Parsed::Bad(400, "a header line is not NAME: VALUE");
        };
        let value = value.trim();
        let slot = if name.eq_ignore_ascii_case("X-OTW-Boot") {
            &mut boot
        } else if name.eq_ignore_ascii_case("X-OTW-Counter") {
            &mut counter
        } else if name.eq_ignore_ascii_case("X-OTW-MAC") {
            &mut mac
        } else if name.eq_ignore_ascii_case("Content-Length") {
            &mut length
        } else if name.eq_ignore_ascii_case("Transfer-Encoding") {
            return Parsed::Bad(400, "no transfer encodings: send Content-Length");
        } else {
            continue;
        };
        if slot.replace(value).is_some() {
            return Parsed::Bad(400, "a header is there twice");
        }
    }
    let (Some(boot), Some(counter), Some(mac)) = (boot, counter, mac) else {
        return Parsed::Bad(401, "the request is not signed (X-OTW-Boot, X-OTW-Counter, X-OTW-MAC)");
    };
    if boot != "-" && (boot.len() != 16 || !boot.bytes().all(|b| hex_value(b).is_some())) {
        return Parsed::Bad(400, "X-OTW-Boot is not 16 hex digits");
    }
    let Some(counter) = decimal(counter) else {
        return Parsed::Bad(400, "X-OTW-Counter is not a number");
    };
    let Some(mac) = hex32(mac) else {
        return Parsed::Bad(400, "X-OTW-MAC is not 64 hex digits");
    };
    let length = match length {
        None => 0,
        Some(text) => match decimal(text) {
            Some(n) if n <= MAX_BODY as u64 => n as usize,
            Some(_) => return Parsed::Bad(413, "the body is too long (64 KiB at most)"),
            None => return Parsed::Bad(400, "Content-Length is not a number"),
        },
    };
    let start = end + 4;
    let have = buffer.len() - start;
    if have < length {
        return Parsed::More;
    }
    if have > length {
        return Parsed::Bad(400, "bytes after the body (one request a connection)");
    }
    Parsed::Done(Request {
        method: String::from(method),
        path: String::from(path),
        boot: String::from(boot),
        counter,
        mac,
        body: buffer[start..].to_vec(),
    })
}

fn body_hash(body: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(body);
    hex(&hash.finish())
}

/// The MAC a request must carry.
pub fn request_mac(key: &Hmac, method: &str, path: &str, boot: &str, counter: u64, body: &[u8]) -> [u8; 32] {
    let message = format!("{VERSION} request\n{method}\n{path}\n{boot}\n{counter}\n{}", body_hash(body));
    key.mac(message.as_bytes())
}

/// The MAC of the answer `status`, `body` to `request`.
pub fn response_mac(key: &Hmac, status: u16, request: &Request, body: &[u8]) -> [u8; 32] {
    let message = format!(
        "{VERSION} response\n{status}\n{}\n{}\n{}\n{}\n{}",
        request.method,
        request.path,
        request.boot,
        request.counter,
        body_hash(body)
    );
    key.mac(message.as_bytes())
}

/// What the guard makes of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// A signed `/hello`: answered (it changes nothing).
    Hello,
    /// Signed, this boot's, a counter not seen: carried out.
    Fresh,
    /// Not signed with the secret.
    BadMac,
    /// Signed, but for another boot (recorded earlier).
    OtherBoot,
    /// Signed, this boot's, but its counter is not above the last taken
    /// (seen before).
    Replayed,
}

/// The replay guard: this boot's nonce and the last counter taken.
pub struct Guard {
    boot: String,
    last: u64,
}

impl Guard {
    pub fn new(boot: [u8; 8]) -> Self {
        Self { boot: hex(&boot), last: 0 }
    }

    #[cfg(test)]
    pub fn boot(&self) -> &str {
        &self.boot
    }

    #[cfg(test)]
    pub fn last(&self) -> u64 {
        self.last
    }

    /// Check `request` (the MAC first, compared in constant time; only a
    /// signed request moves the counter).
    pub fn check(&mut self, key: &Hmac, request: &Request) -> Verdict {
        let wanted = request_mac(key, &request.method, &request.path, &request.boot, request.counter, &request.body);
        if !equal(&wanted, &request.mac) {
            return Verdict::BadMac;
        }
        if request.boot == "-" {
            let hello = request.method == "GET" && matches!(route(&request.method, &request.path), Some(Route::Hello { .. }));
            return if hello && request.counter == 0 { Verdict::Hello } else { Verdict::OtherBoot };
        }
        if request.boot != self.boot {
            return Verdict::OtherBoot;
        }
        if request.counter <= self.last {
            return Verdict::Replayed;
        }
        self.last = request.counter;
        Verdict::Fresh
    }

    /// `/hello`'s answer.
    pub fn hello(&self, kernel: &str) -> String {
        format!("{VERSION}\nboot {}\ncounter {}\nkernel {kernel}\n", self.boot, self.last)
    }
}

/// What a request asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// GET /hello?c=<16..64 hex digits>: the boot's nonce, the last
    /// counter.
    Hello { challenge: String },
    /// GET /log?since=<offset>: the log from that byte on.
    Log { since: u64 },
    /// GET /stats: the counters, the processes.
    Stats,
    /// GET /shot: the screen.
    Shot,
    /// POST /key: key names (`enter`, `ctrl+alt+del`).
    Key,
    /// POST /type: text typed.
    Type,
    /// POST /move: "dx dy".
    Move,
    /// POST /moveto: "x y" (screen pixels).
    MoveTo,
    /// POST /click: "left", "right", "middle", with "double".
    Click,
    /// POST /run: a command line, as typed into Run.
    Run,
    /// POST /get: a file's path.
    Get,
}

/// The route of `method` `path`; None: there is none (404).
pub fn route(method: &str, path: &str) -> Option<Route> {
    let (place, query) = path.split_once('?').unwrap_or((path, ""));
    let mut params = query.split('&').filter(|p| !p.is_empty()).map(|p| p.split_once('=').unwrap_or((p, "")));
    let one = |params: &mut dyn Iterator<Item = (&str, &str)>, name: &str| -> Option<String> {
        let (key, value) = params.next()?;
        (key == name && params.next().is_none()).then(|| String::from(value))
    };
    match (method, place) {
        ("GET", "/hello") => {
            let challenge = one(&mut params, "c")?;
            (challenge.len() >= 16 && challenge.len() <= 64 && challenge.bytes().all(|b| hex_value(b).is_some())).then_some(Route::Hello { challenge })
        }
        ("GET", "/log") if query.is_empty() => Some(Route::Log { since: 0 }),
        ("GET", "/log") => Some(Route::Log { since: decimal(&one(&mut params, "since")?)? }),
        _ if !query.is_empty() => None,
        ("GET", "/stats") => Some(Route::Stats),
        ("GET", "/shot") => Some(Route::Shot),
        ("POST", "/key") => Some(Route::Key),
        ("POST", "/type") => Some(Route::Type),
        ("POST", "/move") => Some(Route::Move),
        ("POST", "/moveto") => Some(Route::MoveTo),
        ("POST", "/click") => Some(Route::Click),
        ("POST", "/run") => Some(Route::Run),
        ("POST", "/get") => Some(Route::Get),
        _ => None,
    }
}

/// A body of two whole numbers ("dx dy"), each within ±`limit`.
pub fn two_numbers(body: &[u8], limit: i32) -> Option<(i32, i32)> {
    let text = core::str::from_utf8(body).ok()?;
    let mut parts = text.split_whitespace();
    let mut number = || -> Option<i32> {
        let part = parts.next()?;
        let (negative, digits) = match part.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, part),
        };
        let n = i32::try_from(decimal(digits)?).ok()?;
        (n <= limit).then_some(if negative { -n } else { n })
    };
    let pair = (number()?, number()?);
    parts.next().is_none().then_some(pair)
}

/// A click's body: the button (bit 0 left, 1 right, 2 middle) and how
/// many clicks; "" is one left click.
pub fn click(body: &[u8]) -> Option<(u8, u32)> {
    let text = core::str::from_utf8(body).ok()?;
    let (mut button, mut clicks) = (None, None);
    for word in text.split_whitespace() {
        let (slot, value) = match word.to_ascii_lowercase().as_str() {
            "left" => (&mut button, 1),
            "right" => (&mut button, 2),
            "middle" => (&mut button, 4),
            "double" => (&mut clicks, 2),
            _ => return None,
        };
        if slot.replace(value).is_some() {
            return None;
        }
    }
    Some((button.unwrap_or(1) as u8, clicks.unwrap_or(1)))
}

/// An HTTP reason phrase for the statuses the bridge answers with.
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

/// An answer's head; `mac`: none for a request that was not signed.
pub fn response_head(status: u16, length: usize, mac: Option<&[u8; 32]>) -> String {
    let mac = mac.map(|m| format!("X-OTW-MAC: {}\r\n", hex(m))).unwrap_or_default();
    format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {length}\r\n{mac}Connection: close\r\n\r\n",
        reason(status)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    const KEY: [u8; 32] = [7; 32];

    fn signed(method: &str, path: &str, boot: &str, counter: u64, body: &[u8], key: &[u8]) -> Vec<u8> {
        let mac = request_mac(&Hmac::new(key), method, path, boot, counter, body);
        let mut out = format!(
            "{method} {path} HTTP/1.1\r\nHost: otw\r\nX-OTW-Boot: {boot}\r\nX-OTW-Counter: {counter}\r\nX-OTW-MAC: {}\r\nContent-Length: {}\r\n\r\n",
            hex(&mac),
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn done(bytes: &[u8]) -> Request {
        match parse(bytes) {
            Parsed::Done(request) => request,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_secret_is_the_first_line_that_is_not_a_comment_and_must_be_64_hex_digits() {
        let hex64 = "00112233445566778899aabbccddeeff00112233445566778899AABBCCDDEEFF";
        let text = format!("# OTW test bridge\r\n\n  {hex64}  \nmore\n");
        let secret = parse_secret(text.as_bytes()).unwrap();
        assert_eq!(secret[1], 0x11);
        assert_eq!(secret[31], 0xff);
        assert_eq!(parse_secret(b""), None);
        assert_eq!(parse_secret(b"# only a comment\n"), None);
        assert_eq!(parse_secret(&hex64.as_bytes()[..62]), None);
        assert_eq!(parse_secret(format!("{hex64}0").as_bytes()), None);
        assert_eq!(parse_secret(hex64.replace('a', "g").as_bytes()), None);
        // All one byte: not a secret anyone made.
        assert_eq!(parse_secret(&[b'0'; 64]), None);
        assert_eq!(parse_secret(&[0xff, 0xfe, b'a']), None);
    }

    #[test]
    fn a_request_is_parsed_whole_and_only_whole() {
        let bytes = signed("POST", "/type", "0123456789abcdef", 5, b"hello", &KEY);
        for cut in 0..bytes.len() {
            assert_eq!(parse(&bytes[..cut]), Parsed::More, "cut at {cut}");
        }
        let request = done(&bytes);
        assert_eq!((request.method.as_str(), request.path.as_str(), request.boot.as_str()), ("POST", "/type", "0123456789abcdef"));
        assert_eq!((request.counter, request.body.as_slice()), (5, &b"hello"[..]));
        let mut more = bytes.clone();
        more.push(b'x');
        assert!(matches!(parse(&more), Parsed::Bad(400, _)));
    }

    #[test]
    fn requests_out_of_bounds_or_malformed_are_refused() {
        assert!(matches!(parse(&vec![b'a'; MAX_HEAD]), Parsed::Bad(431, _)));
        let long_body = format!("POST /type HTTP/1.1\r\nX-OTW-Boot: -\r\nX-OTW-Counter: 0\r\nX-OTW-MAC: {}\r\nContent-Length: 65537\r\n\r\n", "0".repeat(64));
        assert!(matches!(parse(long_body.as_bytes()), Parsed::Bad(413, _)));
        let unsigned = b"GET /stats HTTP/1.1\r\nHost: x\r\n\r\n";
        assert!(matches!(parse(unsigned), Parsed::Bad(401, _)));
        let mut twice = signed("GET", "/stats", "-", 0, b"", &KEY);
        twice.splice(21..21,b"X-OTW-Counter: 1\r\n".iter().copied());
        assert!(matches!(parse(&twice), Parsed::Bad(400, _)));
        let chunked = format!("POST /type HTTP/1.1\r\nTransfer-Encoding: chunked\r\nX-OTW-Boot: -\r\nX-OTW-Counter: 0\r\nX-OTW-MAC: {}\r\n\r\n", "0".repeat(64));
        assert!(matches!(parse(chunked.as_bytes()), Parsed::Bad(400, _)));
        for line in ["PUT / HTTP/1.1", "GET  / HTTP/1.1", "GET / HTTP/2", "GET stats HTTP/1.1", "GET / HTTP/1.1 x"] {
            let text = format!("{line}\r\nX-OTW-Boot: -\r\nX-OTW-Counter: 0\r\nX-OTW-MAC: {}\r\n\r\n", "0".repeat(64));
            assert!(matches!(parse(text.as_bytes()), Parsed::Bad(_, _)), "{line}");
        }
        let counter = format!("GET / HTTP/1.1\r\nX-OTW-Boot: -\r\nX-OTW-Counter: 99999999999999999999\r\nX-OTW-MAC: {}\r\n\r\n", "0".repeat(64));
        assert!(matches!(parse(counter.as_bytes()), Parsed::Bad(400, _)));
        let boot = format!("GET / HTTP/1.1\r\nX-OTW-Boot: xyz\r\nX-OTW-Counter: 1\r\nX-OTW-MAC: {}\r\n\r\n", "0".repeat(64));
        assert!(matches!(parse(boot.as_bytes()), Parsed::Bad(400, _)));
        assert!(matches!(parse(b"GET / HTTP/1.1\r\n\xff\r\n\r\n"), Parsed::Bad(400, _)));
    }

    /// Fuzz-style: random bytes, random cuts and random changes to a
    /// good request never panic, and what parses has its bounds.
    #[test]
    fn no_input_makes_the_parser_panic() {
        let mut seed = 0x1787_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let good = signed("POST", "/run", "0123456789abcdef", 9, b"C:\\WINDOWS\\NOTEPAD.EXE", &KEY);
        for round in 0..20_000 {
            let mut bytes = if round % 2 == 0 { good.clone() } else { (0..(next() % 300) as usize).map(|_| next() as u8).collect() };
            for _ in 0..(next() % 4) {
                if !bytes.is_empty() {
                    let at = (next() as usize) % bytes.len();
                    bytes[at] = next() as u8;
                }
            }
            let cut = if bytes.is_empty() { 0 } else { (next() as usize) % (bytes.len() + 1) };
            if let Parsed::Done(request) = parse(&bytes[..cut]) {
                assert!(request.body.len() <= MAX_BODY && request.path.len() <= MAX_PATH);
                let _ = route(&request.method, &request.path);
                let _ = Guard::new([1; 8]).check(&Hmac::new(&KEY), &request);
            }
            let _ = two_numbers(&bytes, 10_000);
            let _ = click(&bytes);
            let _ = parse_secret(&bytes);
        }
    }

    #[test]
    fn only_a_request_signed_with_the_secret_is_taken() {
        let key = Hmac::new(&KEY);
        let mut guard = Guard::new([0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        assert_eq!(guard.boot(), "0123456789abcdef");
        let good = done(&signed("POST", "/type", "0123456789abcdef", 1, b"x", &KEY));
        let wrong_key = done(&signed("POST", "/type", "0123456789abcdef", 2, b"x", &[8; 32]));
        assert_eq!(guard.check(&key, &wrong_key), Verdict::BadMac);
        assert_eq!(guard.last(), 0, "an unsigned request moves nothing");
        // Each part is covered: a changed body, path, counter or boot
        // no longer matches the MAC.
        for changed in [
            Request { body: b"y".to_vec(), ..good.clone() },
            Request { path: String::from("/run"), ..good.clone() },
            Request { method: String::from("GET"), ..good.clone() },
            Request { counter: 7, ..good.clone() },
            Request { boot: String::from("0123456789abcdee"), ..good.clone() },
        ] {
            assert_eq!(guard.check(&key, &changed), Verdict::BadMac);
        }
        assert_eq!(guard.check(&key, &good), Verdict::Fresh);
        assert_eq!(guard.last(), 1);
    }

    #[test]
    fn a_request_seen_before_or_from_another_boot_is_refused() {
        let key = Hmac::new(&KEY);
        let mut guard = Guard::new([0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        let boot = "0123456789abcdef";
        let five = done(&signed("GET", "/stats", boot, 5, b"", &KEY));
        assert_eq!(guard.check(&key, &five), Verdict::Fresh);
        assert_eq!(guard.check(&key, &five), Verdict::Replayed);
        assert_eq!(guard.check(&key, &done(&signed("GET", "/stats", boot, 4, b"", &KEY))), Verdict::Replayed);
        assert_eq!(guard.check(&key, &done(&signed("GET", "/stats", boot, 6, b"", &KEY))), Verdict::Fresh);
        // Recorded at an earlier boot (another nonce), or a nonce of "-"
        // on anything but hello.
        assert_eq!(guard.check(&key, &done(&signed("GET", "/stats", "fedcba9876543210", 100, b"", &KEY))), Verdict::OtherBoot);
        assert_eq!(guard.check(&key, &done(&signed("GET", "/stats", "-", 0, b"", &KEY))), Verdict::OtherBoot);
        assert_eq!(guard.check(&key, &done(&signed("GET", "/hello?c=00112233445566778899", "-", 3, b"", &KEY))), Verdict::OtherBoot);
        assert_eq!(guard.last(), 6);
        // Hello changes nothing and says where the counter is.
        let hello = done(&signed("GET", "/hello?c=00112233445566778899", "-", 0, b"", &KEY));
        assert_eq!(guard.check(&key, &hello), Verdict::Hello);
        assert_eq!(guard.hello("0.6.0-dev.1"), "otw-bridge-1\nboot 0123456789abcdef\ncounter 6\nkernel 0.6.0-dev.1\n");
    }

    #[test]
    fn the_answer_is_signed_for_the_request_it_answers() {
        let key = Hmac::new(&KEY);
        let request = done(&signed("GET", "/stats", "0123456789abcdef", 5, b"", &KEY));
        let mac = response_mac(&key, 200, &request, b"text");
        assert_ne!(mac, response_mac(&key, 200, &Request { counter: 6, ..request.clone() }, b"text"));
        assert_ne!(mac, response_mac(&key, 403, &request, b"text"));
        assert_ne!(mac, response_mac(&key, 200, &request, b"texT"));
        assert_ne!(mac, response_mac(&Hmac::new(&[8; 32]), 200, &request, b"text"));
        let head = response_head(200, 4, Some(&mac));
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n") && head.ends_with("\r\n\r\n"));
        assert!(head.contains(&format!("X-OTW-MAC: {}\r\n", hex(&mac))) && head.contains("Content-Length: 4\r\n"));
        assert!(!response_head(401, 0, None).contains("X-OTW-MAC"));
    }

    /// The MAC is HMAC-SHA256 over the message the protocol names: the
    /// script (Python's hmac) computes the same.
    #[test]
    fn the_request_mac_is_hmac_sha256_of_the_named_message() {
        let mac = request_mac(&Hmac::new(b"key"), "GET", "/stats", "0123456789abcdef", 5, b"");
        let message = "otw-bridge-1 request\nGET\n/stats\n0123456789abcdef\n5\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(mac, otw_vm::win32::security::sha256::hmac(b"key", message.as_bytes()));
        // What Python's hmac gives (scripts/otw-remote.py's self-test
        // pins the same two).
        assert_eq!(hex(&mac), "7d85f390176f2704e8433a5e6b67164c2b37ea58245512507d48db94b48e1e9c");
        let request = Request { method: String::from("GET"), path: String::from("/stats"), boot: String::from("0123456789abcdef"), counter: 5, mac, body: Vec::new() };
        assert_eq!(hex(&response_mac(&Hmac::new(b"key"), 200, &request, b"text")), "362ab893a3c5444512a81062ee94612b0a6a98c24c2737eab352a7d57739fc1f");
    }

    #[test]
    fn routes_and_their_parameters() {
        assert_eq!(route("GET", "/hello?c=00112233445566778899aabb"), Some(Route::Hello { challenge: String::from("00112233445566778899aabb") }));
        assert_eq!(route("GET", "/hello"), None);
        assert_eq!(route("GET", "/hello?c=00"), None);
        assert_eq!(route("GET", "/hello?c=00112233445566778899aabb&d=1"), None);
        assert_eq!(route("GET", "/log"), Some(Route::Log { since: 0 }));
        assert_eq!(route("GET", "/log?since=1234"), Some(Route::Log { since: 1234 }));
        assert_eq!(route("GET", "/log?since=x"), None);
        assert_eq!(route("GET", "/log?other=1"), None);
        assert_eq!(route("GET", "/stats"), Some(Route::Stats));
        assert_eq!(route("GET", "/stats?x=1"), None);
        assert_eq!(route("POST", "/stats"), None);
        assert_eq!(route("GET", "/run"), None);
        assert_eq!(route("POST", "/run"), Some(Route::Run));
        assert_eq!(route("POST", "/get"), Some(Route::Get));
        assert_eq!(route("GET", "/"), None);
    }

    #[test]
    fn bodies_of_numbers_and_clicks() {
        assert_eq!(two_numbers(b"10 -20", 10_000), Some((10, -20)));
        assert_eq!(two_numbers(b" 0\t0\n", 10_000), Some((0, 0)));
        assert_eq!(two_numbers(b"10", 10_000), None);
        assert_eq!(two_numbers(b"1 2 3", 10_000), None);
        assert_eq!(two_numbers(b"10001 0", 10_000), None);
        assert_eq!(two_numbers(b"+1 0", 10_000), None);
        assert_eq!(two_numbers(b"99999999999 0", 10_000), None);
        assert_eq!(click(b""), Some((1, 1)));
        assert_eq!(click(b"right"), Some((2, 1)));
        assert_eq!(click(b"double left"), Some((1, 2)));
        assert_eq!(click(b"middle"), Some((4, 1)));
        assert_eq!(click(b"left right"), None);
        assert_eq!(click(b"triple"), None);
    }
}
