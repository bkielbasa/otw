//! What SHLWAPI's URL functions make of a URL's text: UrlCanonicalize,
//! UrlEscape, UrlUnescape, UrlCombine and UrlGetPart, on UTF-16 units
//! (`url_calls` has the calls). Measured (`urla2455.c`,
//! testdata/urla2455-windows.txt, #2455, #2454). Windows works in two
//! ways, and they differ:
//!
//! - **Taken apart and put together** ([`Url`]): UrlEscape, and
//!   UrlCanonicalize and UrlCombine of a URL whose scheme SHLWAPI does not
//!   know or that has none. A `#` before the `?` ends up behind it
//!   (`a#b?c` is `a?c#b`), a `..` above the root stays.
//! - **Changed where it is**: UrlCanonicalize and UrlCombine of the
//!   schemes it knows (and, with URL_PLUGGABLE_PROTOCOL, UrlCanonicalize
//!   of an unknown scheme, without working out its segments). Nothing
//!   moves; `..` above the root is dropped, unless the path starts with
//!   one, when no segment is worked out.
//!
//! A `file:` URL's `#` starts a fragment only after a page's name
//! ([`file_url::page_fragment`]); elsewhere it is escaped.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::file_url::{self, before_server, is_drive, is_slash, page_fragment, same, url_from_path};

pub const URL_UNESCAPE: u32 = 0x1000_0000;
pub const URL_ESCAPE_UNSAFE: u32 = 0x2000_0000;
pub const URL_PLUGGABLE_PROTOCOL: u32 = 0x4000_0000;
pub const URL_WININET_COMPATIBILITY: u32 = 0x8000_0000;
pub const URL_DONT_SIMPLIFY: u32 = 0x0800_0000;
pub const URL_ESCAPE_SPACES_ONLY: u32 = 0x0400_0000;
/// (URL_DONT_UNESCAPE_EXTRA_INFO is the same bit.)
pub const URL_DONT_ESCAPE_EXTRA_INFO: u32 = 0x0200_0000;
pub const URL_UNESCAPE_INPLACE: u32 = 0x0010_0000;
pub const URL_ESCAPE_ASCII_URI_COMPONENT: u32 = 0x0008_0000;
/// (URL_UNESCAPE_AS_UTF8 is the same bit.)
pub const URL_ESCAPE_AS_UTF8: u32 = 0x0004_0000;
pub const URL_FILE_USE_PATHURL: u32 = 0x0001_0000;
pub const URL_ESCAPE_SEGMENT_ONLY: u32 = 0x0000_2000;
pub const URL_ESCAPE_PERCENT: u32 = 0x0000_1000;

const ESCAPE_FLAGS: u32 = URL_ESCAPE_PERCENT | URL_ESCAPE_SEGMENT_ONLY | URL_ESCAPE_AS_UTF8 | URL_ESCAPE_ASCII_URI_COMPONENT;

const HASH: u16 = b'#' as u16;
const QUERY: u16 = b'?' as u16;
const COLON: u16 = b':' as u16;
const BAR: u16 = b'|' as u16;
const PERCENT: u16 = b'%' as u16;
const SLASH: u16 = b'/' as u16;
const BACKSLASH: u16 = b'\\' as u16;
const SPACE: u16 = b' ' as u16;
const AT: u16 = b'@' as u16;

/// What SHLWAPI knows of a scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// No scheme.
    None,
    /// A scheme it does not know (`foo`, `ws`, `data`...).
    Unknown,
    /// Everything after the colon is one piece (`mailto`, `about`...).
    Opaque,
    /// `res`, `local`, `mk`: a backslash is no separator, a host is kept
    /// as it is.
    Local,
    /// A host in lower case, `\` as `/`.
    Web,
    File,
}

fn kind_of(scheme: &[u16]) -> Kind {
    match String::from_utf16_lossy(scheme).to_ascii_lowercase().as_str() {
        "http" | "https" | "ftp" | "gopher" | "telnet" | "nntp" | "news" | "snews" => Kind::Web,
        "file" => Kind::File,
        "mailto" | "javascript" | "vbscript" | "about" | "shell" => Kind::Opaque,
        "res" | "local" | "mk" => Kind::Local,
        _ => Kind::Unknown,
    }
}

impl Kind {
    /// The scheme's URLs are changed where they are.
    fn known(self) -> bool {
        matches!(self, Kind::Opaque | Kind::Local | Kind::Web | Kind::File)
    }
}

fn text(ascii: &str) -> Vec<u16> {
    ascii.encode_utf16().collect()
}

/// A URL's kind and the length of its scheme with the colon.
fn scheme(url: &[u16]) -> (Kind, usize) {
    file_url::scheme(url).map_or((Kind::None, 0), |length| (kind_of(&url[..length]), length + 1))
}

fn find(units: &[u16], wanted: &[u16]) -> usize {
    units.iter().position(|u| wanted.contains(u)).unwrap_or(units.len())
}

fn is_dots(segment: &[u16]) -> bool {
    same(segment, ".") || same(segment, "..")
}

fn slashes_forward(units: &mut [u16]) {
    units.iter_mut().filter(|u| **u == BACKSLASH).for_each(|u| *u = SLASH);
}

/// Which characters are escaped beside the ones no URL may hold (those of
/// a path's segment that is not split at a backslash).
#[derive(Clone, Copy, Default)]
struct Escaping {
    percent: bool,
    /// The ones that mean something in a URL: `!$%'()*+,:;=@`.
    component: bool,
    /// A character beyond ASCII as its UTF-8 bytes; else one up to U+00FF
    /// as its number, the rest as they are.
    utf8: bool,
    hash: bool,
    query: bool,
    slash: bool,
}

impl Escaping {
    fn of(flags: u32, kind: Kind) -> Self {
        Escaping {
            percent: flags & (URL_ESCAPE_PERCENT | URL_ESCAPE_ASCII_URI_COMPONENT) != 0,
            component: flags & URL_ESCAPE_ASCII_URI_COMPONENT != 0,
            utf8: flags & URL_ESCAPE_AS_UTF8 != 0,
            hash: matches!(kind, Kind::File | Kind::Opaque),
            query: kind == Kind::Opaque,
            slash: kind == Kind::Opaque,
        }
    }

    fn escapes(&self, unit: u16) -> bool {
        match u8::try_from(unit) {
            Err(_) => self.utf8,
            Ok(0..=0x20 | 0x7F..=0xFF | b'"' | b'&' | b'<' | b'>' | b'[' | b'\\' | b']' | b'^' | b'`' | b'{' | b'|' | b'}') => true,
            Ok(b'%') => self.percent,
            Ok(b'#') => self.hash,
            Ok(b'?') => self.query,
            Ok(b'/') => self.slash,
            Ok(b'!' | b'$' | b'\''..=b',' | b':' | b';' | b'=' | b'@') => self.component,
            Ok(_) => false,
        }
    }

    fn add(&self, out: &mut Vec<u16>, units: &[u16]) {
        for decoded in char::decode_utf16(units.iter().copied()) {
            let mut pair = [0; 2];
            let units: &[u16] = match &decoded {
                Ok(c) => c.encode_utf16(&mut pair),
                Err(e) => {
                    pair[0] = e.unpaired_surrogate();
                    &pair[..1]
                }
            };
            if !self.escapes(units[0]) {
                out.extend_from_slice(units);
            } else if self.utf8 && units[0] >= 0x80 {
                let c = decoded.unwrap_or(char::REPLACEMENT_CHARACTER);
                c.encode_utf8(&mut [0; 4]).bytes().for_each(|byte| out.extend(format!("%{byte:02X}").encode_utf16()));
            } else {
                out.extend(format!("%{:02X}", units[0]).encode_utf16());
            }
        }
    }

    fn escaped(&self, units: &[u16]) -> Vec<u16> {
        let mut out = Vec::with_capacity(units.len());
        self.add(&mut out, units);
        out
    }
}

/// A URL taken apart.
struct Url {
    kind: Kind,
    /// In lower case, without the colon.
    scheme: Vec<u16>,
    authority: Option<Vec<u16>>,
    /// The path starts at the root.
    rooted: bool,
    /// The path between its slashes, never empty; a path that is not
    /// split (`foo:a/b`) is one.
    segments: Vec<Vec<u16>>,
    query: Option<Vec<u16>>,
    fragment: Option<Vec<u16>>,
}

/// The path, query and fragment of what follows a scheme. (Their marks
/// come in any order.)
fn apart(kind: Kind, rest: &[u16]) -> (&[u16], Option<&[u16]>, Option<&[u16]>) {
    let query = rest.iter().position(|&u| u == QUERY);
    let before = &rest[..query.unwrap_or(rest.len())];
    let hash = if kind == Kind::File { page_fragment(before) } else { before.iter().position(|&u| u == HASH) };
    match (hash, query) {
        (Some(hash), _) => (&rest[..hash], query.map(|q| &rest[q + 1..]), Some(&before[hash + 1..])),
        (None, Some(query)) => {
            let after = &rest[query + 1..];
            let hash = find(after, &[HASH]);
            (before, Some(&after[..hash]), after.get(hash + 1..))
        }
        (None, None) => (rest, None, None),
    }
}

fn split(path: &[u16], separator: fn(u16) -> bool) -> Vec<Vec<u16>> {
    path.split(|&u| separator(u)).map(<[u16]>::to_vec).collect()
}

impl Url {
    fn parse(url: &[u16]) -> Self {
        let (kind, after) = scheme(url);
        let scheme = String::from_utf16_lossy(&url[..after.saturating_sub(1)]).to_ascii_lowercase();
        let rest = &url[after..];
        let mut parsed = Url { kind, scheme: text(&scheme), authority: None, rooted: false, segments: vec![rest.to_vec()], query: None, fragment: None };
        if kind == Kind::Opaque {
            return parsed;
        }
        let (path, query, fragment) = apart(kind, rest);
        (parsed.query, parsed.fragment) = (query.map(<[u16]>::to_vec), fragment.map(<[u16]>::to_vec));
        if kind == Kind::File {
            parsed.parse_file(path);
            return parsed;
        }
        let mut path = path.to_vec();
        match kind {
            Kind::Web => slashes_forward(&mut path),
            Kind::None => slashes_forward(path.get_mut(..1).unwrap_or_default()),
            _ => {}
        }
        let mut path = &path[..];
        if let Some(server) = path.strip_prefix(&[SLASH; 2]) {
            let end = find(server, &[SLASH]);
            parsed.authority = Some(server[..end].to_vec());
            path = &server[end..];
        }
        parsed.rooted = parsed.authority.is_some() || path.first() == Some(&SLASH);
        let path = path.strip_prefix(&[SLASH]).unwrap_or(path);
        parsed.segments = if parsed.rooted || kind == Kind::None || scheme == "mk" { split(path, |u| u == SLASH) } else { vec![path.to_vec()] };
        parsed
    }

    /// How many slashes follow `file:` says what the first name is.
    fn parse_file(&mut self, path: &[u16]) {
        let slashes = path.iter().take_while(|&&u| is_slash(u)).count();
        let mut path = &path[slashes..];
        self.rooted = slashes > 0 || is_drive(path);
        if before_server(slashes) && !is_drive(path) && !path.is_empty() {
            let (server, after) = path.split_at(path.iter().position(|&u| is_slash(u)).unwrap_or(path.len()));
            path = after.get(1..).unwrap_or_default();
            if !same(server, "localhost") {
                self.authority = Some(server.to_vec());
            }
        }
        self.segments = split(path, is_slash);
    }

    /// `.` and `..` worked out. One above the root stays, or is dropped
    /// (`drop`, as a combined URL's).
    fn simplify(&mut self, drop: bool) {
        let mut out: Vec<Vec<u16>> = Vec::new();
        let count = self.segments.len();
        let had_path = count > 1 || !self.segments[0].is_empty();
        for (at, segment) in core::mem::take(&mut self.segments).into_iter().enumerate() {
            let mut worked_out = same(&segment, ".");
            if same(&segment, "..") {
                let drive = self.kind == Kind::File && out.len() == 1 && is_drive(&out[0]);
                if out.last().is_some_and(|before| !same(before, "..")) && !drive {
                    out.pop();
                    worked_out = true;
                } else {
                    worked_out = drop;
                }
            }
            if !worked_out {
                out.push(segment);
            } else if at + 1 == count {
                out.push(Vec::new());
            }
        }
        if out.is_empty() {
            out.push(Vec::new());
        }
        // (Nothing left of a path is the root.)
        self.rooted |= had_path && out.len() == 1 && out[0].is_empty();
        self.segments = out;
    }

    fn path(&self, separator: u16) -> Vec<u16> {
        let mut path = self.segments.join(&separator);
        if self.segments.last().is_some_and(|last| is_dots(last)) {
            path.push(separator);
        }
        path
    }

    /// The path starts with a drive that is written `C:`.
    fn drive(&self) -> bool {
        self.authority.is_none() && self.segments[0].get(1) == Some(&COLON) && is_drive(&self.segments[0])
    }

    fn escape_path(&mut self, flags: u32) {
        let split = self.rooted || matches!(self.kind, Kind::None | Kind::File) || same(&self.scheme, "mk");
        let mut escaping = Escaping::of(flags, self.kind);
        escaping.slash |= !split;
        self.segments.iter_mut().for_each(|segment| *segment = escaping.escaped(segment));
    }

    fn add_extra(&self, out: &mut Vec<u16>) {
        for (mark, extra) in [(QUERY, &self.query), (HASH, &self.fragment)] {
            if let Some(extra) = extra {
                out.push(mark);
                out.extend_from_slice(extra);
            }
        }
    }

    /// Put together; with `path_url` a file's as `file://C:/a` and
    /// `file:////server/a`.
    fn joined(&self, path_url: bool) -> Vec<u16> {
        let mut out = self.scheme.clone();
        if self.kind != Kind::None {
            out.push(COLON);
        }
        let file = self.kind == Kind::File;
        if let Some(authority) = &self.authority {
            out.extend(core::iter::repeat_n(SLASH, if file && path_url { 4 } else { 2 }));
            out.extend_from_slice(authority);
            out.push(SLASH);
        } else if self.rooted {
            out.extend(core::iter::repeat_n(SLASH, if !file { 1 } else if path_url && self.drive() { 2 } else { 3 }));
        }
        out.extend(self.path(SLASH));
        self.add_extra(&mut out);
        out
    }
}

/// UrlEscape.
pub fn escape(url: &[u16], flags: u32) -> Vec<u16> {
    if flags & URL_ESCAPE_SPACES_ONLY != 0 {
        return spaces_escaped_up_to_extra(url, flags);
    }
    let (kind, after) = scheme(url);
    if flags & URL_ESCAPE_SEGMENT_ONLY != 0 && kind != Kind::Opaque {
        let escaping = Escaping { hash: true, query: true, slash: true, ..Escaping::of(flags, kind) };
        return [url[..after].to_vec(), escaping.escaped(&url[after..])].concat();
    }
    let mut parsed = Url::parse(url);
    parsed.escape_path(flags);
    parsed.joined(flags & (URL_FILE_USE_PATHURL | URL_WININET_COMPATIBILITY) != 0)
}

fn spaces_escaped(url: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(url.len());
    for &unit in url {
        if unit == SPACE { out.extend(text("%20")) } else { out.push(unit) }
    }
    out
}

/// The spaces escaped; with URL_DONT_ESCAPE_EXTRA_INFO not those of the
/// query and fragment.
fn spaces_escaped_up_to_extra(url: &[u16], flags: u32) -> Vec<u16> {
    let end = if flags & URL_DONT_ESCAPE_EXTRA_INFO != 0 { find(url, &[QUERY, HASH]) } else { url.len() };
    [spaces_escaped(&url[..end]), url[end..].to_vec()].concat()
}

/// The `%XX` at `at`.
fn byte_at(url: &[u16], at: usize) -> Option<u8> {
    let digit = |at: usize| url.get(at).and_then(|&u| char::from_u32(u32::from(u))).and_then(|c| c.to_digit(16));
    (url[at] == PERCENT).then_some(())?;
    Some((digit(at + 1)? * 16 + digit(at + 2)?) as u8)
}

/// UrlUnescape: each `%XX` as the character it is the number of (`%E9` is
/// é, `%C3%A9` two characters), or with URL_UNESCAPE_AS_UTF8 a run of them
/// as UTF-8; with URL_DONT_UNESCAPE_EXTRA_INFO not in the query and
/// fragment. A `%00` comes out as a zero.
pub fn unescape(url: &[u16], flags: u32) -> Vec<u16> {
    let end = if flags & URL_DONT_ESCAPE_EXTRA_INFO != 0 { find(url, &[QUERY, HASH]) } else { url.len() };
    let mut out = Vec::with_capacity(url.len());
    let mut run = Vec::new();
    let mut at = 0;
    while at < end {
        match byte_at(&url[..end], at) {
            Some(byte) if flags & URL_ESCAPE_AS_UTF8 != 0 => {
                run.push(byte);
                at += 3;
                if at < end && byte_at(&url[..end], at).is_some() {
                    continue;
                }
                out.extend(String::from_utf8_lossy(&core::mem::take(&mut run)).encode_utf16());
            }
            Some(byte) => {
                out.push(byte.into());
                at += 3;
            }
            None => {
                out.push(url[at]);
                at += 1;
            }
        }
    }
    out.extend_from_slice(&url[end..]);
    out
}

/// A URL without the blanks around it and the line ends and tabs in it.
fn cleaned(url: &[u16]) -> Vec<u16> {
    let start = url.iter().position(|&u| u > SPACE).unwrap_or(url.len());
    let end = url.iter().rposition(|&u| u > SPACE).map_or(start, |last| last + 1);
    url[start..end].iter().copied().filter(|u| !matches!(u, 9 | 10 | 13)).collect()
}

fn is_path(url: &[u16]) -> bool {
    is_drive(url) || url.starts_with(&[BACKSLASH; 2])
}

/// The segments of a known scheme's path worked out where they are.
/// `rooted_only`: not when the path starts with `/.` or `/..`; else (a
/// relative URL's) what is above the root is dropped, and with
/// `no_authority` the root with it.
fn simplify_path(path: &[u16], rooted_only: bool, no_authority: bool) -> Vec<u16> {
    let rooted = path.first() == Some(&SLASH);
    let segments: Vec<&[u16]> = path.split(|&u| u == SLASH).collect();
    if rooted_only && rooted && is_dots(segments[1]) {
        return path.to_vec();
    }
    let mut out: Vec<&[u16]> = Vec::new();
    let mut root = usize::from(rooted);
    for (at, segment) in segments.iter().enumerate() {
        if !is_dots(segment) {
            out.push(segment);
            continue;
        }
        if same(segment, "..") {
            if out.len() > root {
                out.pop();
            } else if no_authority {
                out.clear();
                root = 0;
            }
        }
        if at + 1 == segments.len() {
            out.push(&[]);
        }
    }
    out.join(&SLASH)
}

/// Where the path of a known scheme's canonical URL starts and ends: after
/// the authority (and a file's drive), before the query and fragment.
fn path_range(url: &[u16]) -> (usize, usize) {
    let (kind, after) = scheme(url);
    let file = kind == Kind::File;
    let mut start = after;
    if url[start..].starts_with(&[SLASH; 2]) {
        start += 2 + find(&url[after + 2..], if file { &[SLASH] } else { &[SLASH, QUERY, HASH] });
        if file && url.get(start + 1..).is_some_and(is_drive) {
            start += 3;
        }
    } else if kind == Kind::Local && url.get(start) == Some(&AT) {
        // (`mk:@MSITStore:file::/page`: the store.)
        start += find(&url[start..], &[SLASH, QUERY, HASH]);
    }
    let rest = &url[start..];
    let end = if file { file_extra(rest) } else { find(rest, &[QUERY, HASH]) };
    (start, start + end)
}

/// Where a file URL's query, or its fragment after a page's name, starts.
fn file_extra(rest: &[u16]) -> usize {
    let query = find(rest, &[QUERY]);
    page_fragment(&rest[..query]).unwrap_or(query)
}

/// A path's `file:` URL, escaped but for `.` and `..`.
fn url_of_path(path: &[u16]) -> Vec<u16> {
    // (`\\?\C:\a`: the `?` is a server's name.)
    let device = path.starts_with(&text("\\\\?\\"));
    url_from_path(path, !device)
}

/// A `file:` URL in its canonical form, and whether it was read as a path:
/// what follows the scheme then is escaped whole, its `%` too.
fn canonical_file(rest: &[u16]) -> (Vec<u16>, bool) {
    let slashes = rest.iter().take_while(|&&u| is_slash(u)).count();
    let body = &rest[slashes..];
    if body.is_empty() {
        return (text(if slashes == 0 { "file:" } else { "file:///" }), false);
    }
    let drive = is_drive(body);
    if slashes == 4 || (drive && matches!(slashes, 0 | 2)) {
        if !drive {
            return (url_of_path(&[&[BACKSLASH; 2], body].concat()), true);
        }
        // (A `|` stays.)
        let mut path = body.to_vec();
        path[1] = COLON;
        let mut url = url_of_path(&path);
        url[text("file:///C").len()] = body[1];
        return (url, true);
    }
    let mut body = body.to_vec();
    let fragment = page_fragment(&body[..find(&body, &[QUERY])]).unwrap_or(body.len());
    slashes_forward(&mut body[..fragment]);
    let server = before_server(slashes) && !drive;
    if server && !body.contains(&SLASH) {
        body.push(SLASH);
    }
    (([text(if slashes == 0 { "file:" } else if server { "file://" } else { "file:///" }), body]).concat(), false)
}

/// `file://C:\a` and `file://\\server\a`, as URL_FILE_USE_PATHURL makes
/// them (the path itself: unescaped, without query and fragment) and
/// URL_WININET_COMPATIBILITY (as given but for the slashes). `None`: the
/// latter leaves the URL as it is without the flag.
fn path_url(url: &[u16], flags: u32) -> Option<Vec<u16>> {
    let itself = flags & URL_FILE_USE_PATHURL != 0;
    let mut parsed = Url::parse(url);
    if !parsed.rooted {
        let path = apart(Kind::File, &url[scheme(url).1..]).0;
        return itself.then(|| [text("file://"), unescape(path, 0)].concat());
    }
    let bare = parsed.segments.len() == 1 && parsed.segments[0].is_empty();
    if itself {
        let slashes = url[scheme(url).1..].iter().take_while(|&&u| is_slash(u)).count();
        let first = &parsed.segments[0];
        if !(is_drive(first) && (slashes == 4 || first[1] == BAR)) {
            parsed.segments.iter_mut().for_each(|segment| *segment = unescape(segment, 0));
        }
        (parsed.query, parsed.fragment) = (None, None);
    }
    if flags & URL_DONT_SIMPLIFY == 0 {
        parsed.simplify(false);
    }
    // (With URL_UNESCAPE unescaped first; with URL_ESCAPE_SPACES_ONLY
    // [`finished`] does the escaping. #2642, #2664.)
    if !itself && flags & (URL_ESCAPE_UNSAFE | URL_ESCAPE_SPACES_ONLY) == URL_ESCAPE_UNSAFE {
        if flags & URL_UNESCAPE != 0 {
            parsed.segments.iter_mut().for_each(|segment| *segment = unescape(segment, 0));
        }
        let how = flags & ESCAPE_FLAGS;
        if how & URL_ESCAPE_SEGMENT_ONLY != 0 {
            return Some(escape(&parsed.joined(true), how));
        }
        parsed.escape_path(how);
    }
    let mut out = text("file://");
    if let Some(server) = &parsed.authority {
        out.extend([BACKSLASH; 2]);
        out.extend_from_slice(server);
    }
    if !(itself && bare) {
        if parsed.authority.is_some() || !is_drive(&parsed.segments[0]) {
            out.push(BACKSLASH);
        }
        out.extend(parsed.path(BACKSLASH));
    }
    parsed.add_extra(&mut out);
    Some(out)
}

/// A URL of a known scheme other than `file` in its canonical form.
fn canonical_known(kind: Kind, url: &[u16], after: usize) -> Vec<u16> {
    let mut out = text(&String::from_utf16_lossy(&url[..after]).to_ascii_lowercase());
    out.extend_from_slice(&url[after..]);
    if kind == Kind::Opaque {
        return out;
    }
    if kind == Kind::Web {
        let end = after + find(&out[after..], &[QUERY, HASH]);
        slashes_forward(&mut out[after..end]);
        if out[after..].starts_with(&[SLASH; 2]) {
            canonical_host(&mut out, after + 2);
        }
    }
    let (start, end) = path_range(&out);
    if start == end && start > after {
        out.insert(start, SLASH);
    }
    // (A second `#` after a query goes.)
    let query = find(&out, &[QUERY, HASH]);
    if out.get(query) == Some(&QUERY) {
        let first = query + find(&out[query..], &[HASH]);
        let mut at = 0;
        out.retain(|&unit| {
            at += 1;
            unit != HASH || at - 1 <= first
        });
    }
    out
}

/// The host at `start` in lower case, without the scheme's own port.
fn canonical_host(url: &mut Vec<u16>, start: usize) {
    let end = start + find(&url[start..], &[SLASH, QUERY, HASH]);
    let host = start + url[start..end].iter().position(|&u| u == AT).map_or(0, |at| at + 1);
    let port = host + find(&url[host..end], &[COLON]);
    url[host..port].iter_mut().for_each(|u| *u = u8::try_from(*u).map_or(*u, |b| b.to_ascii_lowercase().into()));
    let own = [("http", ":80"), ("https", ":443"), ("ftp", ":21"), ("gopher", ":70")];
    let scheme = String::from_utf16_lossy(&url[..start - 3]);
    if own.iter().any(|&(of, own)| of == scheme && same(&url[port..end], own)) {
        url.drain(port..end);
    }
}

/// The unsafe characters of a known scheme's canonical URL escaped where
/// they are: up to the query and fragment, a file's query too.
fn escaped_in_place(url: &[u16], flags: u32) -> Vec<u16> {
    let (kind, after) = scheme(url);
    let escaping = Escaping { slash: false, ..Escaping::of(flags & URL_ESCAPE_PERCENT, kind) };
    let rest = &url[after..];
    let mut out = url[..after].to_vec();
    let end = match kind {
        Kind::File => {
            // (A server's name goes up to its slash, a `?` in it too.)
            let server = rest.strip_prefix(&[SLASH; 2]).map_or(0, |server| 2 + find(server, &[SLASH]));
            Escaping { query: true, ..escaping }.add(&mut out, &rest[..server]);
            let end = server + page_fragment(&rest[server..][..find(&rest[server..], &[QUERY])]).unwrap_or(rest.len() - server);
            escaping.add(&mut out, &rest[server..end]);
            end
        }
        Kind::Opaque => {
            escaping.add(&mut out, rest);
            rest.len()
        }
        _ => {
            let end = find(rest, &[QUERY, HASH]);
            escaping.add(&mut out, &rest[..end]);
            end
        }
    };
    out.extend_from_slice(&rest[end..]);
    out
}

/// What the escaping and unescaping flags make of a canonical URL.
/// `of_path`: it is escaped already.
fn finished(url: Vec<u16>, flags: u32, of_path: bool) -> Vec<u16> {
    let (kind, _) = scheme(&url);
    let in_place = kind.known() || (kind == Kind::Unknown && flags & URL_PLUGGABLE_PROTOCOL != 0);
    let how = flags & ESCAPE_FLAGS;
    let spaces = flags & URL_ESCAPE_SPACES_ONLY != 0;
    if flags & URL_UNESCAPE != 0 {
        // (A path is not escaped first: its own `%41` is unescaped.)
        let url = if of_path {
            let (path, fragment) = url.split_at(find(&url, &[HASH]));
            [&unescape(path, 0), fragment].concat()
        } else {
            url
        };
        // A known scheme's URL ends before a `%` with less than two
        // characters after it.
        let extra = if flags & URL_DONT_ESCAPE_EXTRA_INFO != 0 { find(&url, &[QUERY, HASH]) } else { url.len() };
        let last = url.len().saturating_sub(2);
        let cut = last + find(&url[last..], &[PERCENT]);
        let end = if in_place && cut < extra { cut } else { url.len() };
        let mut plain = unescape(&url[..end], flags & URL_DONT_ESCAPE_EXTRA_INFO);
        // (And without the spaces that come out at its end.)
        while in_place && plain.last() == Some(&SPACE) {
            plain.pop();
        }
        return if spaces {
            spaces_escaped_up_to_extra(&plain, flags)
        } else if flags & URL_ESCAPE_UNSAFE != 0 {
            escape(&plain[..find(&plain, &[0])], if in_place { how & URL_ESCAPE_PERCENT } else { how })
        } else {
            plain
        };
    }
    if spaces {
        return if of_path || kind == Kind::Opaque { url } else { spaces_escaped_up_to_extra(&url, flags) };
    }
    if flags & URL_ESCAPE_UNSAFE == 0 {
        return url;
    }
    if in_place { escaped_in_place(&url, if of_path { 0 } else { how }) } else { escape(&url, how) }
}

/// UrlCanonicalize.
pub fn canonicalize(url: &[u16], flags: u32) -> Vec<u16> {
    let blank_before = url.first().is_some_and(|&u| u <= SPACE);
    let mut url = cleaned(url);
    if url.is_empty() || url[0] == HASH {
        return url;
    }
    let wants_path = flags & (URL_FILE_USE_PATHURL | URL_WININET_COMPATIBILITY) != 0;
    let mut path = is_path(&url);
    if path && wants_path {
        // (Not seen as a path after a blank, nor `C|` with the first flag.)
        path = !blank_before && !(flags & URL_FILE_USE_PATHURL != 0 && url[1] == BAR);
        if path {
            url = [text(if is_drive(&url) { "file:///" } else { "file:" }), url].concat();
        }
    }
    let (kind, after) = scheme(&url);
    if path && !wants_path {
        let mut canonical = url_of_path(&url);
        simplify_in_place(&mut canonical, flags);
        return finished(canonical, flags, true);
    }
    if kind == Kind::File {
        if let Some(canonical) = wants_path.then(|| path_url(&url, flags)).flatten() {
            // (Only the first flag's is escaped as a URL of its own.)
            let itself = flags & URL_FILE_USE_PATHURL != 0;
            return match flags & (URL_ESCAPE_UNSAFE | URL_ESCAPE_SPACES_ONLY) {
                URL_ESCAPE_UNSAFE if itself => escape(&canonical, URL_FILE_USE_PATHURL | (flags & ESCAPE_FLAGS)),
                URL_ESCAPE_UNSAFE => canonical,
                0 if itself => canonical,
                _ => finished(canonical, flags, false),
            };
        }
        let (mut canonical, of_path) = canonical_file(&url[after..]);
        simplify_in_place(&mut canonical, flags);
        return finished(canonical, flags, of_path);
    }
    if kind.known() || (kind == Kind::Unknown && flags & URL_PLUGGABLE_PROTOCOL != 0) {
        let mut canonical = canonical_known(kind, &url, after);
        if kind.known() {
            simplify_in_place(&mut canonical, flags);
        }
        return finished(canonical, flags, false);
    }
    let mut parsed = Url::parse(&url);
    if flags & URL_DONT_SIMPLIFY == 0 {
        parsed.simplify(false);
    }
    finished(parsed.joined(false), flags, false)
}

fn simplify_in_place(url: &mut Vec<u16>, flags: u32) {
    if flags & URL_DONT_SIMPLIFY == 0 && scheme(url).0 != Kind::Opaque {
        let (start, end) = path_range(url);
        let path = simplify_path(&url[start..end], true, false);
        url.splice(start..end, path);
    }
}

/// The path of a known scheme's URL up to its last slash.
fn folder(path: &[u16]) -> &[u16] {
    &path[..path.iter().rposition(|&u| u == SLASH).map_or(0, |at| at + 1)]
}

/// UrlCombine: `relative` seen from `base`.
pub fn combine(base: &[u16], relative: &[u16], flags: u32) -> Vec<u16> {
    let base = canonicalize(base, flags & URL_DONT_SIMPLIFY);
    let mut relative = cleaned(relative);
    if base.is_empty() || is_path(&relative) {
        return canonicalize(&relative, flags);
    }
    let (kind, after) = scheme(&base);
    let (own, own_after) = scheme(&relative);
    if own != Kind::None {
        let rest = &relative[own_after..];
        let same_scheme = String::from_utf16_lossy(&relative[..own_after]).eq_ignore_ascii_case(&String::from_utf16_lossy(&base[..after]));
        if same_scheme && matches!(kind, Kind::Web | Kind::Local | Kind::Unknown) && !rest.starts_with(&[SLASH; 2]) {
            relative.drain(..own_after);
        } else if kind == Kind::None && matches!(own, Kind::Web | Kind::Local) && !rest.first().is_some_and(|&u| is_slash(u)) {
            // A known scheme's of a base without one: the base's folder.
            let path = apart(kind, &base).0;
            return canonicalize(&[&relative[..own_after], folder(path), rest].concat(), flags);
        } else {
            return canonicalize(&relative, flags);
        }
    }
    let done = flags | URL_DONT_SIMPLIFY;
    match kind {
        Kind::Opaque => canonicalize(&[base, relative].concat(), done),
        Kind::Web | Kind::Local | Kind::File => combine_known(kind, &base, &relative, flags),
        Kind::None | Kind::Unknown => finished(combine_parsed(&base, &relative, flags), flags, false),
    }
}

/// A base of a known scheme, canonical, changed where it is.
fn combine_known(kind: Kind, base: &[u16], relative: &[u16], flags: u32) -> Vec<u16> {
    let (_, after) = scheme(base);
    let (start, end) = path_range(base);
    let path = &base[start..end];
    let store = base.get(after) == Some(&AT);
    let has_root = kind == Kind::File || start > after;
    let simplify = flags & URL_DONT_SIMPLIFY == 0;
    let done = flags | URL_DONT_SIMPLIFY;
    let fragment = if kind == Kind::File {
        if base.get(end) == Some(&HASH) { end } else { base.len() }
    } else {
        find(base, &[HASH])
    };
    let mut own_path = find(relative, &[QUERY, HASH]);
    let mut relative = relative.to_vec();
    if kind != Kind::Local || relative.first() == Some(&BACKSLASH) {
        slashes_forward(&mut relative[..own_path]);
    }
    let joined = match relative.first() {
        // (The base's folder; the whole base when it is a root already.)
        None if has_root && path.len() <= 1 && kind != Kind::File => base.to_vec(),
        None => [&base[..start], folder(path)].concat(),
        // (A page's fragment stays; another scheme's is no fragment then.)
        Some(&QUERY) if kind == Kind::File => [&base[..end], &relative, &base[fragment..]].concat(),
        Some(&QUERY) => [&base[..find(base, &[QUERY])], &relative].concat(),
        Some(&HASH) => [&base[..fragment], &relative].concat(),
        Some(&SLASH) if relative.starts_with(&[SLASH; 2]) && !store => return canonicalize(&[&base[..after], &relative].concat(), flags),
        first => {
            let mut head = &base[..start];
            let rooted = first == Some(&SLASH);
            if !(rooted && has_root) {
                let folder = folder(path);
                relative.splice(..0, folder.iter().copied());
                own_path += folder.len();
            } else if kind == Kind::File && relative.get(1..).is_some_and(is_drive) {
                // (From one drive's root to another drive.)
                let drive = start.checked_sub(3).filter(|&at| base.get(at + 1..start).is_some_and(is_drive));
                head = &base[..drive.unwrap_or(start)];
            }
            if simplify {
                let path = simplify_path(&relative[..own_path], rooted && has_root, !has_root);
                relative.splice(..own_path, path);
            }
            [head, &relative].concat()
        }
    };
    canonicalize(&joined, done)
}

/// A base of an unknown scheme or none, canonical, taken apart.
fn combine_parsed(base: &[u16], relative: &[u16], flags: u32) -> Vec<u16> {
    let (mut url, other) = (Url::parse(base), Url::parse(relative));
    let empty = !other.rooted && other.segments.len() == 1 && other.segments[0].is_empty();
    let from_root = url.rooted;
    if empty && (other.query.is_some() || other.fragment.is_some()) {
        if other.query.is_some() {
            url.query = other.query;
        }
        url.fragment = other.fragment;
        return url.joined(false);
    }
    if other.rooted {
        if other.authority.is_some() {
            url.authority = other.authority;
        }
        (url.rooted, url.segments) = (true, other.segments);
    } else if url.rooted {
        url.segments.pop();
        url.segments.extend(other.segments);
    } else if !empty {
        url.segments = other.segments;
    }
    if !empty {
        (url.query, url.fragment) = (other.query, other.fragment);
    }
    if flags & URL_DONT_SIMPLIFY == 0 {
        url.simplify(from_root);
    }
    url.joined(false)
}

/// Why a URL's part is not given.
#[derive(Debug, PartialEq, Eq)]
pub enum NoPart {
    /// The URL could have it (E_INVALIDARG).
    Missing,
    /// Its scheme has no such part (E_FAIL).
    NotOfScheme,
    /// There is no such part (E_UNEXPECTED).
    Unknown,
}

/// UrlGetPart: 1 the scheme, 2 the host, 3 the user, 4 the password, 5 the
/// port, 6 the query (empty when there is none). `keep_scheme`
/// (URL_PARTFLAG_KEEPSCHEME): 2 to 5 after `scheme:`, not a file's.
pub fn get_part(url: &[u16], part: u32, keep_scheme: bool) -> Result<Vec<u16>, NoPart> {
    let parsed = Url::parse(url);
    match part {
        0 => return Err(NoPart::Missing),
        1 => return Ok(parsed.scheme),
        2..=5 => {}
        6 => return Ok(parsed.query.unwrap_or_default()),
        _ => return Err(NoPart::Unknown),
    }
    if parsed.kind == Kind::File && part == 2 {
        return Ok(parsed.authority.unwrap_or_default());
    }
    let authority = parsed.authority.filter(|_| parsed.kind == Kind::Web).ok_or(NoPart::NotOfScheme)?;
    let (user, host) = match authority.iter().position(|&u| u == AT) {
        Some(at) => (Some(&authority[..at]), &authority[at + 1..]),
        None => (None, &authority[..]),
    };
    // (An IPv6 address's colons are its own.)
    let address = if host.first() == Some(&(b'[' as u16)) { find(host, &[b']' as u16]) } else { 0 };
    let port = address + find(&host[address..], &[COLON]);
    let found = match part {
        2 => Some(&host[..port]),
        3 => user.map(|user| &user[..find(user, &[COLON])]),
        4 => user.and_then(|user| user.get(find(user, &[COLON]) + 1..)),
        _ => host.get(port + 1..),
    };
    let found = found.ok_or(NoPart::Missing)?;
    Ok(if keep_scheme { [&parsed.scheme[..], &[COLON], found].concat() } else { found.to_vec() })
}

#[cfg(test)]
#[path = "url_text_tests.rs"]
mod tests;
