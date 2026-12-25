//! WinHTTP's asynchronous proxy resolver (#639), as Chromium-based
//! programs ask it: `WinHttpCreateProxyResolver` on a session opened with
//! WINHTTP_FLAG_ASYNC, `WinHttpGetProxyForUrlEx` (ERROR_IO_PENDING, then
//! GETPROXYFORURL_COMPLETE on the resolver's status callback, or
//! REQUEST_ERROR with API_GET_PROXY_FOR_URL), `WinHttpGetProxyResult`
//! (WINHTTP_PROXY_RESULT: one entry per way the script lists, DIRECT
//! included) and `WinHttpFreeProxyResult`. The question is
//! WinHttpGetProxyForUrl's (`winhttp::ProxyQuery`), answered on the
//! resolver's callback thread.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::winhttp::ProxyQuery;

const ERROR_IO_PENDING: u32 = 997;
/// WinHTTP's INTERNET_SCHEME_* of a proxy.
const SCHEME_HTTP: u32 = 1;
const SCHEME_HTTPS: u32 = 2;
const SCHEME_SOCKS: u32 = 4;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WinHttpFreeProxyResult" => 1,
        "WinHttpCreateProxyResolver" | "WinHttpGetProxyResult" => 2,
        "WinHttpGetProxyForUrlEx" => 4,
        _ => return None,
    })
}

/// A resolver handle.
pub struct Resolver {
    pub session: u32,
    /// The script's answer to the last question, once it came.
    pub answer: Option<String>,
    /// A question under way.
    pub busy: bool,
}

/// One entry of WINHTTP_PROXY_RESULT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyEntry {
    /// None: DIRECT.
    pub proxy: Option<(u32, String, u16)>,
}

/// The entries of a script's answer, in its order; ways WinHTTP does not
/// know left out.
pub fn entries(answer: &str) -> Vec<ProxyEntry> {
    let mut all = Vec::new();
    for entry in answer.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let (kind, rest) = entry.split_once(char::is_whitespace).map_or((entry, ""), |(k, r)| (k, r.trim()));
        let scheme = match kind.to_ascii_uppercase().as_str() {
            "DIRECT" => {
                all.push(ProxyEntry { proxy: None });
                continue;
            }
            "PROXY" | "HTTP" => SCHEME_HTTP,
            "HTTPS" => SCHEME_HTTPS,
            "SOCKS" | "SOCKS4" | "SOCKS5" => SCHEME_SOCKS,
            _ => continue,
        };
        let Some((host, port)) = crate::win32::pac::host_port(rest) else { continue };
        // host_port's default is http's; a SOCKS proxy's is 1080.
        let port = if scheme == SCHEME_SOCKS && !rest.contains(':') { 1080 } else { port };
        all.push(ProxyEntry { proxy: Some((scheme, host, port)) });
    }
    if all.is_empty() {
        all.push(ProxyEntry { proxy: None });
    }
    all
}

/// The resolver's work: the script asked, its answer kept.
pub(super) fn resolve_work(ctx: &ApiContext, handle: u32, query: ProxyQuery) -> Result<(), u32> {
    let result = crate::win32::slow::blocking(ctx, move || query.answer());
    with_handles(ctx, |handles| {
        if let Some(Item::Resolver(resolver)) = handles.entries.get_mut(&handle).map(|e| &mut e.item) {
            resolver.busy = false;
            if let Ok(answer) = &result {
                resolver.answer = Some(answer.clone());
            }
        }
    });
    result.map(|_| ())
}

/// The sizes of WINHTTP_PROXY_RESULT_ENTRY in a layout, and the offsets
/// of its proxy's text and port.
fn entry_layout(size: u32) -> (u32, u32, u32) {
    if size == 8 { (32, 16, 24) } else { (20, 12, 16) }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    // (The session and the resolver whole: one above 4 GiB is none of
    // OTW's, #2028.)
    let h = |i: usize| super::handle_arg(a[i]);
    let size = memory.ptr_size();
    Some(match name {
        // (session, &resolver): returns an error code.
        "WinHttpCreateProxyResolver" => {
            // (The outs and WINHTTP_PROXY_RESULT whole: a 64-bit program's
            // may be above 4 GiB, #2028.)
            if a[1] == 0 {
                return Some(u64::from(ERROR_INVALID_PARAMETER));
            }
            let session = h(0);
            let created = with_handles(ctx, |handles| {
                let usable = match handles.get(session) {
                    Some(entry) => matches!(entry.item, Item::Session(_)) && entry.asynchronous,
                    None => return Err(ERROR_INVALID_HANDLE),
                };
                if !usable {
                    return Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
                }
                Ok(handles.add(Item::Resolver(Resolver { session, answer: None, busy: false }), Some(session)))
            });
            match created {
                Ok(handle) => {
                    let _ = memory.write_ptr_at(a[1], u64::from(handle));
                    0
                }
                Err(code) => u64::from(code),
            }
        }
        // (resolver, url, WINHTTP_AUTOPROXY_OPTIONS, context):
        // ERROR_IO_PENDING, the answer to come on the callback.
        "WinHttpGetProxyForUrlEx" => {
            let handle = h(0);
            let session = with_handles(ctx, |handles| match handles.get(handle).map(|e| &e.item) {
                Some(Item::Resolver(resolver)) if resolver.busy => Err(ERROR_WINHTTP_INCORRECT_HANDLE_STATE),
                Some(Item::Resolver(resolver)) => Ok(resolver.session),
                Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            let session = match session {
                Ok(session) => session,
                Err(code) => return Some(u64::from(code)),
            };
            let query = match ProxyQuery::read(ctx, memory, session, a[1], a[2]) {
                Ok(query) => query,
                Err(code) => return Some(u64::from(code)),
            };
            with_handles(ctx, |handles| {
                if let Some(entry) = handles.get_mut(handle) {
                    entry.context = a[3];
                    if let Item::Resolver(resolver) = &mut entry.item {
                        resolver.busy = true;
                        resolver.answer = None;
                    }
                }
            });
            queue(ctx, memory, handle, Op::Resolve(query));
            u64::from(ERROR_IO_PENDING)
        }
        // (resolver, &WINHTTP_PROXY_RESULT): an error code.
        "WinHttpGetProxyResult" => {
            if a[1] == 0 {
                return Some(u64::from(ERROR_INVALID_PARAMETER));
            }
            let answer = with_handles(ctx, |handles| match handles.get(h(0)).map(|e| &e.item) {
                Some(Item::Resolver(resolver)) => resolver.answer.clone().ok_or(ERROR_WINHTTP_INCORRECT_HANDLE_STATE),
                Some(_) => Err(ERROR_WINHTTP_INCORRECT_HANDLE_TYPE),
                None => Err(ERROR_INVALID_HANDLE),
            });
            let answer = match answer {
                Ok(answer) => answer,
                Err(code) => return Some(u64::from(code)),
            };
            let entries = entries(&answer);
            let (entry_size, text_at, port_at) = entry_layout(size);
            let block = super::super::alloc(ctx, entry_size * entries.len() as u32);
            if block == 0 {
                return Some(8); // ERROR_NOT_ENOUGH_MEMORY
            }
            let _ = memory.write_bytes(block, &vec![0u8; (entry_size * entries.len() as u32) as usize]);
            for (i, entry) in entries.iter().enumerate() {
                let at = block + i as u32 * entry_size;
                let Some((scheme, host, port)) = &entry.proxy else { continue };
                let text = super::super::alloc(ctx, (host.encode_utf16().count() as u32 + 1) * 2);
                if text != 0 {
                    super::super::write_text(memory, text, host, true);
                }
                let _ = memory.write_u32(at, 1); // fProxy
                let _ = memory.write_u32(at + 8, *scheme);
                let _ = memory.write_ptr(at + text_at, u64::from(text));
                let _ = memory.write_bytes(at + port_at, &port.to_le_bytes());
            }
            let _ = memory.write_u32_at(a[1], entries.len() as u32);
            let _ = memory.write_ptr_at(a[1] + u64::from(size), u64::from(block));
            0
        }
        // (&WINHTTP_PROXY_RESULT): its entries and their texts freed (the
        // entries OTW's own, below 4 GiB).
        "WinHttpFreeProxyResult" => {
            if a[0] == 0 {
                return Some(0);
            }
            let count = memory.read_u32_at(a[0]).unwrap_or(0).min(4096);
            // (OTW's entries and texts are below 4 GiB: a pointer above
            // is none of them, though its low half may be one, which
            // stays, #2028.)
            let block = u32::try_from(memory.read_ptr_at(a[0] + u64::from(size)).unwrap_or(0)).unwrap_or(0);
            let (entry_size, text_at, _) = entry_layout(size);
            if block != 0 {
                for i in 0..count {
                    let text = u32::try_from(memory.read_ptr(block + i * entry_size + text_at).unwrap_or(0)).unwrap_or(0);
                    if text != 0 {
                        ctx.shared.borrow_mut().heap.free(text);
                    }
                }
                ctx.shared.borrow_mut().heap.free(block);
            }
            let _ = memory.write_u32_at(a[0], 0);
            let _ = memory.write_ptr_at(a[0] + u64::from(size), 0);
            0
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scripts_answer_is_one_entry_per_way() {
        let proxy = |scheme, host: &str, port| ProxyEntry { proxy: Some((scheme, host.to_string(), port)) };
        assert_eq!(
            entries("PROXY a.example:8080; HTTPS b.example:443; SOCKS5 c.example; DIRECT; QUIC d:1"),
            [proxy(SCHEME_HTTP, "a.example", 8080), proxy(SCHEME_HTTPS, "b.example", 443), proxy(SCHEME_SOCKS, "c.example", 1080), ProxyEntry { proxy: None }]
        );
        assert_eq!(entries(""), [ProxyEntry { proxy: None }]);
        assert_eq!(entries("PROXY p"), [proxy(SCHEME_HTTP, "p", 80)]);
    }
}
