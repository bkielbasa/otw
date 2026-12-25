//! WinHTTP's proxy configuration: the user's Internet settings
//! (WinHttpGetIEProxyConfigForCurrentUser) and the machine's default
//! (WinHttp{Get,Set}DefaultProxyConfiguration), as Settings keeps them
//! (`netcfg::proxy`); and proxy auto-config (#42): sessions
//! (WinHttpOpen, WinHttpSetTimeouts, WinHttpCloseHandle) to ask
//! WinHttpGetProxyForUrl which proxy a script picks for a URL, the script
//! found by WPAD (WinHttpDetectAutoProxyConfigUrl) or named. Qt's system
//! proxy and others ask these. Strings are given in GlobalAlloc'd memory,
//! for the caller's GlobalFree. Sessions and their requests are
//! `winhttp_requests`' (#527).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::time::Duration;

use super::fail;
use crate::win32::inet::autoproxy::{self, ERROR_AUTODETECTION_FAILED as ERROR_WINHTTP_AUTODETECTION_FAILED};
use crate::win32::netcfg::proxy::{ProxySettings, WinHttpDefault};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_WINHTTP_INVALID_URL: u32 = 12005;
const ERROR_WINHTTP_UNRECOGNIZED_SCHEME: u32 = 12006;
/// WINHTTP_ACCESS_TYPE_NO_PROXY, _NAMED_PROXY.
const NO_PROXY: u32 = 1;
const NAMED_PROXY: u32 = 3;
/// WINHTTP_AUTOPROXY_AUTO_DETECT, _CONFIG_URL, _HOST_LOWERCASE.
const AUTOPROXY_AUTO_DETECT: u32 = 1;
const AUTOPROXY_CONFIG_URL: u32 = 2;
const AUTOPROXY_HOST_LOWERCASE: u32 = 8;
/// WINHTTP_AUTO_DETECT_TYPE_DHCP, _DNS_A.
const DETECT_DHCP: u32 = 1;
const DETECT_DNS_A: u32 = 2;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WinHttpCheckPlatform" => 0,
        "WinHttpGetIEProxyConfigForCurrentUser" | "WinHttpGetDefaultProxyConfiguration" | "WinHttpSetDefaultProxyConfiguration" => 1,
        "WinHttpDetectAutoProxyConfigUrl" | "WinHttpResetAutoProxy" => 2,
        "WinHttpGetProxyForUrl" => 4,
        _ => return None,
    })
}

fn program(ctx: &ApiContext) -> String {
    let shared = ctx.shared.borrow();
    if !shared.program_path.is_empty() {
        return crate::win32::unicode::ansi_to_string(&shared.program_path);
    }
    drop(shared);
    ctx.modules.borrow().first().map(|m| m.name.clone()).unwrap_or_default()
}

/// A timeout in milliseconds (0 and -1: a long wait).
fn timeout(ms: u32) -> Duration {
    match ms {
        0 | u32::MAX => Duration::from_secs(600),
        ms => Duration::from_millis(u64::from(ms)),
    }
}

/// A string for the caller to free with GlobalFree (0 for none).
fn global_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: Option<&str>) -> u64 {
    let Some(text) = text else {
        return 0;
    };
    let va = super::alloc(ctx, (text.encode_utf16().count() as u32 + 1) * 2);
    if va != 0 {
        super::write_text(memory, va, text, true);
    }
    va as u64
}

/// A question for a proxy auto-config script: which proxy for a URL
/// (WinHttpGetProxyForUrl, and the resolver's WinHttpGetProxyForUrlEx,
/// #639), as WINHTTP_AUTOPROXY_OPTIONS asks it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProxyQuery {
    pub url: String,
    /// WPAD's ways (DHCP, DNS), when the script is to be detected.
    pub detect: Option<(bool, bool)>,
    /// The script named.
    pub named: Option<String>,
    pub lowercase: bool,
    pub program: String,
    pub wait_ms: u32,
}

impl ProxyQuery {
    /// Read from the call's (session, url, WINHTTP_AUTOPROXY_OPTIONS);
    /// what is wrong with them as WinHTTP's error.
    /// (The URL, the options and the script's name whole: a 64-bit
    /// program's may be above 4 GiB, #2028.)
    pub fn read(ctx: &ApiContext, memory: &mut dyn GuestMemory, session: u32, url_at: u64, options_at: u64) -> Result<ProxyQuery, u32> {
        let connect_ms = super::winhttp_requests::session_connect_ms(ctx, session).ok_or(ERROR_INVALID_HANDLE)?;
        if url_at == 0 || options_at == 0 {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let url = super::read_text_at(memory, url_at, true);
        // dwFlags, dwAutoDetectFlags, then lpszAutoConfigUrl (at 8 in
        // both layouts).
        let flags = memory.read_u32_at(options_at).unwrap_or(0);
        let detect = memory.read_u32_at(options_at + 4).unwrap_or(0);
        let script_at = memory.read_ptr_at(options_at + 8).unwrap_or(0);
        let named = if flags & AUTOPROXY_CONFIG_URL != 0 { Some(super::read_text_at(memory, script_at, true)) } else { None };
        let detecting = flags & AUTOPROXY_AUTO_DETECT != 0;
        if (!detecting && named.is_none()) || named.as_deref().is_some_and(str::is_empty) || (detecting && detect & (DETECT_DHCP | DETECT_DNS_A) == 0) {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return Err(if url.contains("://") { ERROR_WINHTTP_UNRECOGNIZED_SCHEME } else { ERROR_WINHTTP_INVALID_URL });
        }
        if crate::win32::pac::url_host(&url).is_none() {
            return Err(ERROR_WINHTTP_INVALID_URL);
        }
        Ok(ProxyQuery {
            url,
            detect: detecting.then_some((detect & DETECT_DHCP != 0, detect & DETECT_DNS_A != 0)),
            named,
            lowercase: flags & AUTOPROXY_HOST_LOWERCASE != 0,
            program: program(ctx),
            wait_ms: connect_ms,
        })
    }

    /// The script's answer (WPAD's script first, then the one named), or
    /// the last error. Slow: run it without the process's lock.
    pub fn answer(self) -> Result<String, u32> {
        let found = self.detect.and_then(|(dhcp, dns)| autoproxy::detect_by(dhcp, dns));
        let mut last = ERROR_WINHTTP_AUTODETECTION_FAILED;
        for script in found.into_iter().chain(self.named) {
            match autoproxy::answer_with(&script, &self.url, self.lowercase, &self.program, timeout(self.wait_ms)) {
                Ok(answer) => return Ok(answer),
                Err(code) => last = code,
            }
        }
        Err(last)
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    // (Every structure and out whole, `w`: a 64-bit program's may be above
    // 4 GiB, #2028; the session a handle of OTW's, whole too, `h`: one
    // above 4 GiB is none of them, `handle_arg`.)
    let p = |i: usize| a[i] as u32;
    let w = |i: usize| a[i];
    let h = |i: usize| super::winhttp_requests::handle_arg(a[i]);
    let size = u64::from(memory.ptr_size());
    Some(match name {
        // WINHTTP_CURRENT_USER_IE_PROXY_CONFIG: fAutoDetect, then the
        // script's address, the proxy and the bypass list.
        "WinHttpGetIEProxyConfigForCurrentUser" => {
            if w(0) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let settings = ProxySettings::load();
            let server = settings.server.as_deref().filter(|_| settings.enabled);
            let bypass = settings.bypass.as_deref().filter(|_| settings.enabled);
            let fields = [
                global_text(ctx, memory, settings.autoconfig.as_deref()),
                global_text(ctx, memory, server),
                global_text(ctx, memory, bypass),
            ];
            // fAutoDetect: Settings' "Automatically detect settings" (#528).
            let _ = memory.write_u32_at(w(0), u32::from(settings.auto_detect));
            for (i, va) in fields.into_iter().enumerate() {
                let _ = memory.write_ptr_at(w(0) + size + i as u64 * size, va);
            }
            1
        }
        // WINHTTP_PROXY_INFO: dwAccessType, lpszProxy, lpszProxyBypass.
        "WinHttpGetDefaultProxyConfiguration" => {
            if w(0) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let default = WinHttpDefault::load();
            let access = if default.proxy.is_some() { NAMED_PROXY } else { NO_PROXY };
            let proxy = global_text(ctx, memory, default.proxy.as_deref());
            let bypass = global_text(ctx, memory, default.bypass.as_deref().filter(|_| default.proxy.is_some()));
            let _ = memory.write_u32_at(w(0), access);
            let _ = memory.write_ptr_at(w(0) + size, proxy);
            let _ = memory.write_ptr_at(w(0) + 2 * size, bypass);
            1
        }
        "WinHttpSetDefaultProxyConfiguration" => {
            if w(0) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let allowed = {
                let shared = ctx.shared.borrow();
                shared.token.is_admin() || shared.token.is_legacy()
            };
            if !allowed {
                return Some(fail(ctx, ERROR_ACCESS_DENIED));
            }
            let access = memory.read_u32_at(w(0)).unwrap_or(0);
            let text = |memory: &mut dyn GuestMemory, at: u64| {
                let va = memory.read_ptr_at(at).unwrap_or(0);
                Some(super::read_text_at(memory, va, true)).filter(|t| !t.is_empty())
            };
            let proxy = if access == NAMED_PROXY { text(memory, w(0) + size) } else { None };
            let bypass = if access == NAMED_PROXY { text(memory, w(0) + 2 * size) } else { None };
            WinHttpDefault { proxy, bypass }.save();
            1
        }
        // (flags, &url): WPAD by DHCP (the lease's option 252, #528),
        // then by DNS (`wpad.` and the DNS suffix and its parents).
        "WinHttpDetectAutoProxyConfigUrl" => {
            if p(0) & (DETECT_DHCP | DETECT_DNS_A) == 0 || w(1) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let _ = memory.write_ptr_at(w(1), 0);
            let (dhcp, dns) = (p(0) & DETECT_DHCP != 0, p(0) & DETECT_DNS_A != 0);
            let found = crate::win32::slow::blocking(ctx, move || autoproxy::detect_by(dhcp, dns));
            match found {
                Some(url) => {
                    let va = global_text(ctx, memory, Some(&url));
                    let _ = memory.write_ptr_at(w(1), va);
                    1
                }
                None => fail(ctx, ERROR_WINHTTP_AUTODETECTION_FAILED),
            }
        }
        "WinHttpCheckPlatform" => 1,
        // (session, flags): the scripts kept are fetched again. Returns
        // an error code.
        "WinHttpResetAutoProxy" => {
            if super::winhttp_requests::session_connect_ms(ctx, h(0)).is_some() {
                autoproxy::forget();
                0
            } else {
                u64::from(ERROR_INVALID_HANDLE)
            }
        }
        // (session, url, WINHTTP_AUTOPROXY_OPTIONS, WINHTTP_PROXY_INFO)
        "WinHttpGetProxyForUrl" => {
            let query = match ProxyQuery::read(ctx, memory, h(0), w(1), w(2)) {
                Ok(query) => query,
                Err(code) => return Some(fail(ctx, code)),
            };
            if w(3) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            match crate::win32::slow::blocking(ctx, move || query.answer()) {
                Ok(answer) => {
                    let list = crate::win32::pac::proxy_list(&answer);
                    let access = if list.is_some() { NAMED_PROXY } else { NO_PROXY };
                    let proxy = global_text(ctx, memory, list.as_deref());
                    let _ = memory.write_u32_at(w(3), access);
                    let _ = memory.write_ptr_at(w(3) + size, proxy);
                    let _ = memory.write_ptr_at(w(3) + 2 * size, 0);
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, last_error, read_wide, x64, Sparse};
    use super::*;

    #[test]
    fn the_users_proxy_and_the_machines_default_are_given() {
        let _drive = crate::win32::netcfg::tests::Drive::new("winhttp");
        let (ctx, mut m): (ApiContext, Sparse) = x64();
        // Nothing set: direct.
        assert_eq!(call(&ctx, &mut m, "WinHttpGetIEProxyConfigForCurrentUser", &[0x100]), 1);
        assert_eq!((m.read_u64(0x108), m.read_u64(0x110), m.read_u64(0x118)), (Some(0), Some(0), Some(0)));
        assert_eq!(call(&ctx, &mut m, "WinHttpGetDefaultProxyConfiguration", &[0x200]), 1);
        assert_eq!(m.read_u32(0x200), Some(NO_PROXY));
        // The user's settings, as Settings saves them.
        ProxySettings { enabled: true, server: Some("10.0.2.2:3128".into()), bypass: Some("<local>".into()), autoconfig: None, auto_detect: false }.save_user("HKEY_CURRENT_USER");
        assert_eq!(call(&ctx, &mut m, "WinHttpGetIEProxyConfigForCurrentUser", &[0x100]), 1);
        assert_eq!(m.read_u64(0x108), Some(0), "no script");
        let proxy = m.read_u64(0x110).unwrap() as u32;
        assert_eq!(read_wide(&mut m, proxy), "10.0.2.2:3128");
        let bypass = m.read_u64(0x118).unwrap() as u32;
        assert_eq!(read_wide(&mut m, bypass), "<local>");
        assert_eq!(m.read_u32(0x100), Some(0), "fAutoDetect off");
        // "Automatically detect settings" (#528): fAutoDetect.
        ProxySettings { auto_detect: true, ..ProxySettings::load() }.save_user("HKEY_CURRENT_USER");
        assert_eq!(call(&ctx, &mut m, "WinHttpGetIEProxyConfigForCurrentUser", &[0x100]), 1);
        assert_eq!(m.read_u32(0x100), Some(1));
        // The machine's: an administrator sets it.
        let text = |m: &mut Sparse, at: u32, t: &str| m.write_bytes(at, &super::super::testing::wide(t));
        text(&mut m, 0x1000, "proxy.lan:8080");
        let _ = m.write_u32(0x300, NAMED_PROXY);
        let _ = m.write_u64(0x308, 0x1000);
        let _ = m.write_u64(0x310, 0);
        assert_eq!(call(&ctx, &mut m, "WinHttpSetDefaultProxyConfiguration", &[0x300]), 1);
        assert_eq!(call(&ctx, &mut m, "WinHttpGetDefaultProxyConfiguration", &[0x200]), 1);
        assert_eq!(m.read_u32(0x200), Some(NAMED_PROXY));
        let proxy = m.read_u64(0x208).unwrap() as u32;
        assert_eq!(read_wide(&mut m, proxy), "proxy.lan:8080");
        let sid = crate::win32::security::Sid::parse("S-1-5-21-1-2-3-1001").unwrap();
        ctx.shared.borrow_mut().token = crate::win32::security::Token::user("Bob", sid, false, "C:\\Users\\Bob", false);
        assert_eq!(call(&ctx, &mut m, "WinHttpSetDefaultProxyConfiguration", &[0x300]), 0);
        assert_eq!(last_error(&ctx), ERROR_ACCESS_DENIED);
        assert_eq!(call(&ctx, &mut m, "WinHttpDetectAutoProxyConfigUrl", &[3, 0x400]), 0);
        assert_eq!(last_error(&ctx), ERROR_WINHTTP_AUTODETECTION_FAILED);
    }

    /// A server that answers every request with a proxy auto-config
    /// script.
    pub(super) fn serve_script(script: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{script}", script.len());
            }
        });
        format!("http://127.0.0.1:{port}/proxy.pac")
    }

    pub(super) const SCRIPT: &str = "function FindProxyForURL(url, host) {
        if (isPlainHostName(host) || host == 'lower.example') return 'DIRECT';
        if (shExpMatch(url, 'https://*')) return 'PROXY tls.example:3128; DIRECT';
        return 'PROXY a.example:8080; PROXY b.example:8080';
    }";

    /// WinHttpGetProxyForUrl for `url` with `flags` and `script` (at
    /// 0x2000): its result, and the access type and proxy it gave.
    fn ask(ctx: &ApiContext, m: &mut Sparse, session: u64, url: &str, flags: u32, script: &str) -> (u64, u32, String) {
        let text = |m: &mut Sparse, at: u32, t: &str| m.write_bytes(at, &super::super::testing::wide(t));
        text(m, 0x1000, url);
        text(m, 0x2000, script);
        let _ = m.write_u32(0x500, flags);
        let _ = m.write_u32(0x504, 0);
        let _ = m.write_u64(0x508, 0x2000);
        let _ = m.write_u32(0x600, 0xFFFF);
        let _ = m.write_u64(0x608, 0xDEAD);
        let result = call(ctx, m, "WinHttpGetProxyForUrl", &[session, 0x1000, 0x500, 0x600]);
        let proxy = m.read_u64(0x608).unwrap() as u32;
        let proxy = if proxy == 0 || result == 0 { String::new() } else { read_wide(m, proxy) };
        (result, m.read_u32(0x600).unwrap(), proxy)
    }

    #[test]
    fn a_script_picks_the_proxy_for_each_url() {
        let _drive = crate::win32::netcfg::tests::Drive::new("winhttp-pac");
        let (ctx, mut m): (ApiContext, Sparse) = x64();
        let script = serve_script(SCRIPT);
        assert_eq!(call(&ctx, &mut m, "WinHttpCheckPlatform", &[]), 1);
        let session = call(&ctx, &mut m, "WinHttpOpen", &[0, NO_PROXY as u64, 0, 0, 0]);
        assert_ne!(session, 0);
        assert_eq!(call(&ctx, &mut m, "WinHttpSetTimeouts", &[session, 0, 5000, 5000, 5000]), 1);
        assert_eq!(ask(&ctx, &mut m, session, "http://www.example.com/a", AUTOPROXY_CONFIG_URL, &script), (1, NAMED_PROXY, "a.example:8080;b.example:8080".into()));
        assert_eq!(ask(&ctx, &mut m, session, "https://www.example.com/", AUTOPROXY_CONFIG_URL, &script), (1, NAMED_PROXY, "tls.example:3128".into()));
        assert_eq!(ask(&ctx, &mut m, session, "http://intranet/", AUTOPROXY_CONFIG_URL, &script), (1, NO_PROXY, String::new()));
        // The host as the URL has it, unless the program asks for it in
        // lower case.
        assert_eq!(ask(&ctx, &mut m, session, "http://LOWER.example/", AUTOPROXY_CONFIG_URL, &script).1, NAMED_PROXY);
        assert_eq!(ask(&ctx, &mut m, session, "http://LOWER.example/", AUTOPROXY_CONFIG_URL | AUTOPROXY_HOST_LOWERCASE, &script).1, NO_PROXY);
        // What is wrong with the call.
        assert_eq!(ask(&ctx, &mut m, session, "ftp://x/", AUTOPROXY_CONFIG_URL, &script).0, 0);
        assert_eq!(last_error(&ctx), ERROR_WINHTTP_UNRECOGNIZED_SCHEME);
        assert_eq!(ask(&ctx, &mut m, session, "no url", AUTOPROXY_CONFIG_URL, &script).0, 0);
        assert_eq!(last_error(&ctx), ERROR_WINHTTP_INVALID_URL);
        assert_eq!(ask(&ctx, &mut m, session, "http://x/", 0, &script).0, 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(ask(&ctx, &mut m, session, "http://x/", AUTOPROXY_CONFIG_URL, "").0, 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(ask(&ctx, &mut m, 0x1234, "http://x/", AUTOPROXY_CONFIG_URL, &script).0, 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
        // Detection alone, with no WPAD server to find.
        crate::win32::registry::set(crate::win32::netcfg::TCPIP, "Domain", 1, b"otw-test.invalid");
        let _ = m.write_u32(0x500, AUTOPROXY_AUTO_DETECT);
        let _ = m.write_u32(0x504, DETECT_DNS_A);
        assert_eq!(call(&ctx, &mut m, "WinHttpGetProxyForUrl", &[session, 0x1000, 0x500, 0x600]), 0);
        assert_eq!(last_error(&ctx), ERROR_WINHTTP_AUTODETECTION_FAILED);
        assert_eq!(ask(&ctx, &mut m, session, "http://x/", AUTOPROXY_AUTO_DETECT, &script).0, 0, "no detect flags");
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        // A script that cannot be fetched, one that cannot be run.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert_eq!(ask(&ctx, &mut m, session, "http://x/", AUTOPROXY_CONFIG_URL, &format!("http://127.0.0.1:{closed}/x.pac")).0, 0);
        assert_eq!(last_error(&ctx), autoproxy::ERROR_UNABLE_TO_DOWNLOAD_SCRIPT);
        let broken = serve_script("function FindProxyForURL(url, host) { return isInNet(; }");
        assert_eq!(ask(&ctx, &mut m, session, "http://x/", AUTOPROXY_CONFIG_URL, &broken).0, 0);
        assert_eq!(last_error(&ctx), autoproxy::ERROR_BAD_AUTO_PROXY_SCRIPT);
        assert_eq!(call(&ctx, &mut m, "WinHttpResetAutoProxy", &[session, 0]), 0);
        assert_eq!(call(&ctx, &mut m, "WinHttpCloseHandle", &[session]), 1);
        assert_eq!(call(&ctx, &mut m, "WinHttpCloseHandle", &[session]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
        assert_eq!(call(&ctx, &mut m, "WinHttpOpen", &[0, NAMED_PROXY as u64, 0, 0, 0]), 0, "a named proxy needs its name");
        assert_eq!(call(&ctx, &mut m, "WinHttpOpen", &[0, 2, 0, 0, 0]), 0);
    }

    #[test]
    fn a_32_bit_program_gets_the_proxy_in_its_layout() {
        use super::super::testing::{call32, x86};
        let _drive = crate::win32::netcfg::tests::Drive::new("winhttp-pac32");
        let (ctx, mut m) = x86();
        let script = serve_script(SCRIPT);
        let session = call32(&ctx, &mut m, "winhttp.dll", "WinHttpOpen", &[0, NO_PROXY, 0, 0, 0]) as u32;
        assert_ne!(session, 0);
        m.write_bytes(0x1000, &super::super::testing::wide("http://www.example.com/"));
        m.write_bytes(0x2000, &super::super::testing::wide(&script));
        // WINHTTP_AUTOPROXY_OPTIONS: flags, detect flags, the script's
        // address at 8; WINHTTP_PROXY_INFO: access, proxy at 4, bypass at 8.
        let _ = m.write_u32(0x500, AUTOPROXY_CONFIG_URL);
        let _ = m.write_u32(0x508, 0x2000);
        assert_eq!(call32(&ctx, &mut m, "winhttp.dll", "WinHttpGetProxyForUrl", &[session, 0x1000, 0x500, 0x600]), 1);
        assert_eq!(m.read_u32(0x600), Some(NAMED_PROXY));
        let proxy = m.read_u32(0x604).unwrap();
        assert_eq!(read_wide(&mut m, proxy), "a.example:8080;b.example:8080");
        assert_eq!(m.read_u32(0x608), Some(0));
    }

    #[test]
    fn wpad_finds_the_script_by_the_dns_suffix() {
        // The hosts file names wpad.<suffix>, as a network's DNS would.
        let drive = crate::win32::netcfg::tests::Drive::new("winhttp-wpad");
        let etc = drive.0.join("WINDOWS").join("System32").join("drivers").join("etc");
        std::fs::create_dir_all(&etc).unwrap();
        std::fs::write(etc.join("hosts"), "127.0.0.1 wpad.eng.corp.example\n").unwrap();
        crate::win32::netcfg::hosts::forget();
        crate::win32::registry::set(crate::win32::netcfg::TCPIP, "Domain", 1, b"eng.corp.example");
        let (ctx, mut m): (ApiContext, Sparse) = x64();
        assert_eq!(call(&ctx, &mut m, "WinHttpDetectAutoProxyConfigUrl", &[u64::from(DETECT_DHCP | DETECT_DNS_A), 0x400]), 1);
        let url = m.read_u64(0x400).unwrap() as u32;
        assert_eq!(read_wide(&mut m, url), "http://wpad.eng.corp.example/wpad.dat");
        assert_eq!(call(&ctx, &mut m, "WinHttpDetectAutoProxyConfigUrl", &[u64::from(DETECT_DHCP), 0x400]), 0, "no lease with option 252");
        assert_eq!(last_error(&ctx), ERROR_WINHTTP_AUTODETECTION_FAILED);
        // A lease with option 252 (#528): DHCP's answer, before DNS's.
        let card = crate::win32::netcfg::CardStatus { wpad: Some("http://10.0.2.2:8080/proxy.pac".into()), ..crate::win32::netcfg::tests::qemu_card() };
        crate::win32::netcfg::set_test_cards(Some(vec![card]));
        for flags in [DETECT_DHCP, DETECT_DHCP | DETECT_DNS_A] {
            assert_eq!(call(&ctx, &mut m, "WinHttpDetectAutoProxyConfigUrl", &[u64::from(flags), 0x400]), 1);
            let url = m.read_u64(0x400).unwrap() as u32;
            assert_eq!(read_wide(&mut m, url), "http://10.0.2.2:8080/proxy.pac");
        }
        assert_eq!(call(&ctx, &mut m, "WinHttpDetectAutoProxyConfigUrl", &[u64::from(DETECT_DNS_A), 0x400]), 1, "DNS alone");
        let url = m.read_u64(0x400).unwrap() as u32;
        assert_eq!(read_wide(&mut m, url), "http://wpad.eng.corp.example/wpad.dat");
        assert_eq!(call(&ctx, &mut m, "WinHttpDetectAutoProxyConfigUrl", &[0, 0x400]), 0, "no way to detect");
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "winhttp_high_tests.rs"]
mod high_tests;
