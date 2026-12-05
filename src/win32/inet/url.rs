//! URLs as WinINet takes them apart (`InternetCrackUrl`) and follows them
//! (`InternetOpenUrl`, redirects): scheme, user and password, host, port,
//! path and the extra part (`?query#fragment`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// INTERNET_SCHEME values.
pub const SCHEME_UNKNOWN: i32 = -1;
pub const SCHEME_FTP: i32 = 1;
pub const SCHEME_GOPHER: i32 = 2;
pub const SCHEME_HTTP: i32 = 3;
pub const SCHEME_HTTPS: i32 = 4;
pub const SCHEME_FILE: i32 = 5;
pub const SCHEME_NEWS: i32 = 6;
pub const SCHEME_MAILTO: i32 = 7;
pub const SCHEME_SOCKS: i32 = 8;
pub const SCHEME_JAVASCRIPT: i32 = 9;
pub const SCHEME_VBSCRIPT: i32 = 10;
pub const SCHEME_RES: i32 = 11;

/// A part of a URL: where it starts in the URL's characters, and how many
/// it has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub len: usize,
}

/// A URL taken apart. The spans count characters (UTF-16 units for the
/// W functions, bytes for the A ones: the caller's units) of the text
/// given, so the parts can be pointed at in place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cracked {
    pub scheme: Span,
    pub scheme_number: i32,
    pub user: Span,
    pub password: Span,
    pub host: Span,
    /// The port given, or the scheme's.
    pub port: u16,
    pub path: Span,
    pub extra: Span,
}

/// The scheme's INTERNET_SCHEME number and default port.
pub fn scheme_info(scheme: &str) -> (i32, u16) {
    match scheme.to_ascii_lowercase().as_str() {
        "http" => (SCHEME_HTTP, 80),
        "https" => (SCHEME_HTTPS, 443),
        "ftp" => (SCHEME_FTP, 21),
        "gopher" => (SCHEME_GOPHER, 70),
        "file" => (SCHEME_FILE, 0),
        "news" => (SCHEME_NEWS, 119),
        "mailto" => (SCHEME_MAILTO, 0),
        "socks" => (SCHEME_SOCKS, 1080),
        "javascript" => (SCHEME_JAVASCRIPT, 0),
        "vbscript" => (SCHEME_VBSCRIPT, 0),
        "res" => (SCHEME_RES, 0),
        _ => (SCHEME_UNKNOWN, 0),
    }
}

/// Take `url` (as units: chars of the caller's encoding) apart; `None` for
/// what is no URL (no scheme).
pub fn crack(url: &[u16]) -> Option<Cracked> {
    let colon = url.iter().position(|&c| c == u16::from(b':'))?;
    let scheme_text = String::from_utf16_lossy(&url[..colon]);
    if colon == 0 || !scheme_text.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
        return None;
    }
    let (scheme_number, default_port) = scheme_info(&scheme_text);
    let mut out = Cracked { scheme: Span { start: 0, len: colon }, scheme_number, port: default_port, ..Cracked::default() };
    let rest = colon + 1;
    let has_authority = url.len() >= rest + 2 && url[rest] == u16::from(b'/') && url[rest + 1] == u16::from(b'/');
    let mut at = rest;
    if has_authority {
        at = rest + 2;
        let end = url[at..].iter().position(|&c| c == u16::from(b'/') || c == u16::from(b'?') || c == u16::from(b'#')).map_or(url.len(), |i| at + i);
        let authority = &url[at..end];
        let (userinfo, hostport, host_at) = match authority.iter().rposition(|&c| c == u16::from(b'@')) {
            Some(i) => (Some(&authority[..i]), &authority[i + 1..], at + i + 1),
            None => (None, authority, at),
        };
        if let Some(userinfo) = userinfo {
            match userinfo.iter().position(|&c| c == u16::from(b':')) {
                Some(i) => {
                    out.user = Span { start: at, len: i };
                    out.password = Span { start: at + i + 1, len: userinfo.len() - i - 1 };
                }
                None => out.user = Span { start: at, len: userinfo.len() },
            }
        }
        // [v6]:port or host:port.
        let port_colon = if hostport.first() == Some(&u16::from(b'[')) {
            hostport.iter().position(|&c| c == u16::from(b']')).and_then(|close| (hostport.get(close + 1) == Some(&u16::from(b':'))).then_some(close + 1))
        } else {
            hostport.iter().position(|&c| c == u16::from(b':'))
        };
        match port_colon {
            Some(i) => {
                out.host = Span { start: host_at, len: i };
                let digits = String::from_utf16_lossy(&hostport[i + 1..]);
                if !digits.is_empty() {
                    out.port = digits.parse().ok()?;
                }
            }
            None => out.host = Span { start: host_at, len: hostport.len() },
        }
        at = end;
    }
    let extra_at = url[at..].iter().position(|&c| c == u16::from(b'?') || c == u16::from(b'#')).map_or(url.len(), |i| at + i);
    out.path = Span { start: at, len: extra_at - at };
    out.extra = Span { start: extra_at, len: url.len() - extra_at };
    Some(out)
}

/// A URL for an HTTP request: the parts a connection and a request need.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpUrl {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    /// Path and query, as sent in the request line ("/" at least).
    pub object: String,
}

impl HttpUrl {
    /// An http or https URL; `Err(scheme number)` for another scheme,
    /// `Err(SCHEME_UNKNOWN)` for none at all.
    pub fn parse(url: &str) -> Result<Self, i32> {
        let units: Vec<u16> = url.trim().encode_utf16().collect();
        let cracked = crack(&units).ok_or(SCHEME_UNKNOWN)?;
        let part = |span: Span| String::from_utf16_lossy(&units[span.start..span.start + span.len]);
        let secure = match cracked.scheme_number {
            SCHEME_HTTP => false,
            SCHEME_HTTPS => true,
            other => return Err(other),
        };
        let host = part(cracked.host);
        if host.is_empty() {
            return Err(SCHEME_UNKNOWN);
        }
        let mut object = part(cracked.path);
        if object.is_empty() {
            object.push('/');
        }
        // The fragment stays with the client.
        let extra = part(cracked.extra);
        object.push_str(extra.split('#').next().unwrap_or(""));
        Ok(Self { secure, host, port: cracked.port, user: part(cracked.user), password: part(cracked.password), object: escape_spaces(&object) })
    }

    pub fn default_port(&self) -> bool {
        self.port == if self.secure { 443 } else { 80 }
    }

    /// The Host header's value.
    pub fn host_header(&self) -> String {
        if self.default_port() { self.host.clone() } else { format!("{}:{}", self.host, self.port) }
    }

    pub fn text(&self) -> String {
        format!("{}://{}{}", if self.secure { "https" } else { "http" }, self.host_header(), self.object)
    }

    /// Where a redirect's `Location` leads from here: absolute, or
    /// relative to this URL.
    pub fn join(&self, location: &str) -> Result<HttpUrl, i32> {
        let location = location.trim();
        if location.contains("://") {
            return HttpUrl::parse(location);
        }
        let scheme = if self.secure { "https" } else { "http" };
        if let Some(rest) = location.strip_prefix("//") {
            return HttpUrl::parse(&format!("{scheme}://{rest}"));
        }
        let object = if location.starts_with('/') {
            location.to_string()
        } else {
            let base = self.object.split(['?', '#']).next().unwrap_or("/");
            let dir = &base[..base.rfind('/').map_or(0, |i| i + 1)];
            format!("{}{location}", if dir.is_empty() { "/" } else { dir })
        };
        Ok(HttpUrl { object: escape_spaces(&object), ..self.clone() })
    }
}

/// Spaces (and other bytes not allowed in a request line) escaped, as
/// WinINet does to the object it sends.
pub fn escape_spaces(object: &str) -> String {
    let mut out = String::with_capacity(object.len());
    for c in object.chars() {
        match c {
            ' ' => out.push_str("%20"),
            c if (c as u32) < 0x20 || c as u32 == 0x7F => out.push_str(&format!("%{:02X}", c as u32)),
            c if !c.is_ascii() => {
                let mut bytes = [0u8; 4];
                for b in c.encode_utf8(&mut bytes).bytes() {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// `%xx` escapes turned back into characters (ICU_DECODE / ICU_ESCAPE).
pub fn unescape(text: &[u16]) -> Vec<u16> {
    let mut bytes = Vec::new();
    let mut out = Vec::new();
    let flush = |bytes: &mut Vec<u8>, out: &mut Vec<u16>| {
        if !bytes.is_empty() {
            out.extend(String::from_utf8_lossy(bytes).encode_utf16());
            bytes.clear();
        }
    };
    let hex = |c: u16| char::from_u32(u32::from(c)).and_then(|c| c.to_digit(16));
    let mut i = 0;
    while i < text.len() {
        if text[i] == u16::from(b'%') && i + 2 < text.len() {
            if let (Some(high), Some(low)) = (hex(text[i + 1]), hex(text[i + 2])) {
                bytes.push((high * 16 + low) as u8);
                i += 3;
                continue;
            }
        }
        flush(&mut bytes, &mut out);
        out.push(text[i]);
        i += 1;
    }
    flush(&mut bytes, &mut out);
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn part(url: &str, span: Span) -> String {
        String::from_utf16_lossy(&units(url)[span.start..span.start + span.len])
    }

    #[test]
    fn a_url_is_taken_apart_in_place() {
        let url = "https://user:pw@download.mozilla.org:8443/a/b.exe?os=win64&lang=en-US#top";
        let c = crack(&units(url)).unwrap();
        assert_eq!(part(url, c.scheme), "https");
        assert_eq!(c.scheme_number, SCHEME_HTTPS);
        assert_eq!(part(url, c.user), "user");
        assert_eq!(part(url, c.password), "pw");
        assert_eq!(part(url, c.host), "download.mozilla.org");
        assert_eq!(c.port, 8443);
        assert_eq!(part(url, c.path), "/a/b.exe");
        assert_eq!(part(url, c.extra), "?os=win64&lang=en-US#top");
        // The stub installer's: no path, a query; the scheme's port.
        let url = "https://download.mozilla.org/?os=win64&lang=en-US&product=firefox-latest";
        let c = crack(&units(url)).unwrap();
        assert_eq!((part(url, c.host).as_str(), c.port, part(url, c.path).as_str()), ("download.mozilla.org", 443, "/"));
        assert_eq!(part(url, c.extra), "?os=win64&lang=en-US&product=firefox-latest");
        let c = crack(&units("http://example.com")).unwrap();
        assert_eq!((c.port, c.path.len, c.extra.len), (80, 0, 0));
        assert_eq!(crack(&units("no scheme here")), None);
        assert_eq!(crack(&units("http://host:99999/")), None);
        assert_eq!(crack(&units("file:///C:/x.txt")).unwrap().scheme_number, SCHEME_FILE);
    }

    #[test]
    fn http_urls_and_redirects() {
        let url = HttpUrl::parse("https://example.com/dir/page?x=1#frag").unwrap();
        assert_eq!((url.secure, url.host.as_str(), url.port, url.object.as_str()), (true, "example.com", 443, "/dir/page?x=1"));
        assert_eq!(url.host_header(), "example.com");
        assert_eq!(url.join("/other").unwrap().text(), "https://example.com/other");
        assert_eq!(url.join("next?y").unwrap().text(), "https://example.com/dir/next?y");
        assert_eq!(url.join("http://cdn.example.net:8080/f.exe").unwrap().text(), "http://cdn.example.net:8080/f.exe");
        assert_eq!(url.join("//mirror.example.org/f").unwrap().text(), "https://mirror.example.org/f");
        assert_eq!(HttpUrl::parse("ftp://example.com/").unwrap_err(), SCHEME_FTP);
        assert_eq!(HttpUrl::parse("http://127.0.0.1:8000").unwrap().object, "/");
        assert_eq!(HttpUrl::parse("http://h/a b").unwrap().object, "/a%20b");
    }

    #[test]
    fn escapes_are_decoded() {
        assert_eq!(String::from_utf16_lossy(&unescape(&units("/a%20b%C3%A9%2"))), "/a bé%2");
    }
}
