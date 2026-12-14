//! WinHTTP's proxy configuration: the user's Internet settings
//! (WinHttpGetIEProxyConfigForCurrentUser) and the machine's default
//! (WinHttp{Get,Set}DefaultProxyConfiguration), as Settings keeps them
//! (`netcfg::proxy`). Qt's system proxy and others ask these. Strings are
//! given in GlobalAlloc'd memory, for the caller's GlobalFree.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::fail;
use crate::win32::netcfg::proxy::{ProxySettings, WinHttpDefault};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_WINHTTP_AUTODETECTION_FAILED: u32 = 12180;
/// WINHTTP_ACCESS_TYPE_NO_PROXY, _NAMED_PROXY.
const NO_PROXY: u32 = 1;
const NAMED_PROXY: u32 = 3;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "WinHttpGetIEProxyConfigForCurrentUser" | "WinHttpGetDefaultProxyConfiguration" | "WinHttpSetDefaultProxyConfiguration" => 1,
        "WinHttpDetectAutoProxyConfigUrl" => 2,
        _ => return None,
    })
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

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    let size = memory.ptr_size();
    Some(match name {
        // WINHTTP_CURRENT_USER_IE_PROXY_CONFIG: fAutoDetect, then the
        // script's address, the proxy and the bypass list.
        "WinHttpGetIEProxyConfigForCurrentUser" => {
            if p(0) == 0 {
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
            let _ = memory.write_u32(p(0), 0);
            for (i, va) in fields.into_iter().enumerate() {
                let _ = memory.write_ptr(p(0) + size + i as u32 * size, va);
            }
            1
        }
        // WINHTTP_PROXY_INFO: dwAccessType, lpszProxy, lpszProxyBypass.
        "WinHttpGetDefaultProxyConfiguration" => {
            if p(0) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let default = WinHttpDefault::load();
            let access = if default.proxy.is_some() { NAMED_PROXY } else { NO_PROXY };
            let proxy = global_text(ctx, memory, default.proxy.as_deref());
            let bypass = global_text(ctx, memory, default.bypass.as_deref().filter(|_| default.proxy.is_some()));
            let _ = memory.write_u32(p(0), access);
            let _ = memory.write_ptr(p(0) + size, proxy);
            let _ = memory.write_ptr(p(0) + 2 * size, bypass);
            1
        }
        "WinHttpSetDefaultProxyConfiguration" => {
            if p(0) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let allowed = {
                let shared = ctx.shared.borrow();
                shared.token.is_admin() || shared.token.is_legacy()
            };
            if !allowed {
                return Some(fail(ctx, ERROR_ACCESS_DENIED));
            }
            let access = memory.read_u32(p(0)).unwrap_or(0);
            let text = |memory: &mut dyn GuestMemory, at: u32| {
                let va = memory.read_ptr(at).unwrap_or(0) as u32;
                Some(super::read_text(memory, va, true)).filter(|t| !t.is_empty())
            };
            let proxy = if access == NAMED_PROXY { text(memory, p(0) + size) } else { None };
            let bypass = if access == NAMED_PROXY { text(memory, p(0) + 2 * size) } else { None };
            WinHttpDefault { proxy, bypass }.save();
            1
        }
        // (flags, &url): there is no WPAD to find one.
        "WinHttpDetectAutoProxyConfigUrl" => {
            if p(1) != 0 {
                let _ = memory.write_ptr(p(1), 0);
            }
            fail(ctx, ERROR_WINHTTP_AUTODETECTION_FAILED)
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
        ProxySettings { enabled: true, server: Some("10.0.2.2:3128".into()), bypass: Some("<local>".into()), autoconfig: None }.save_user("HKEY_CURRENT_USER");
        assert_eq!(call(&ctx, &mut m, "WinHttpGetIEProxyConfigForCurrentUser", &[0x100]), 1);
        assert_eq!(m.read_u64(0x108), Some(0), "no script");
        let proxy = m.read_u64(0x110).unwrap() as u32;
        assert_eq!(read_wide(&mut m, proxy), "10.0.2.2:3128");
        let bypass = m.read_u64(0x118).unwrap() as u32;
        assert_eq!(read_wide(&mut m, bypass), "<local>");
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
}
