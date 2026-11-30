//! WININET's view of the network: the connection state and the proxy
//! settings programs read (Firefox's system proxy service). The settings
//! are the user's, in `HKCU\Software\Microsoft\Windows\CurrentVersion\
//! Internet Settings`; OTW has no WinINet sessions, so only the global
//! options (a NULL handle) are there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, win32};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INTERNET_INCORRECT_HANDLE_TYPE: u32 = 12018;

pub use crate::win32::netcfg::proxy::ProxySettings;

/// An INTERNET_PER_CONN_OPTION's value.
#[derive(Debug, PartialEq, Eq)]
pub enum OptionValue {
    Number(u32),
    Text(Option<String>),
    Time(u64),
}

/// A per-connection option (INTERNET_PER_CONN_*), or None for one that is
/// not.
pub fn per_connection(settings: &ProxySettings, option: u32) -> Option<OptionValue> {
    Some(match option {
        1 | 10 => OptionValue::Number(settings.flags()), // FLAGS, FLAGS_UI
        2 => OptionValue::Text(settings.server.clone()),
        3 => OptionValue::Text(settings.bypass.clone()),
        4 => OptionValue::Text(settings.autoconfig.clone()),
        5 => OptionValue::Number(0), // AUTODISCOVERY_FLAGS
        6 => OptionValue::Text(None), // AUTOCONFIG_SECONDARY_URL
        7 => OptionValue::Number(0),  // AUTOCONFIG_RELOAD_DELAY_MINS
        8 => OptionValue::Time(0),    // AUTOCONFIG_LAST_DETECT_TIME
        9 => OptionValue::Text(None), // AUTOCONFIG_LAST_DETECT_URL
        _ => return None,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "InternetQueryOptionW" | "InternetQueryOptionA" | "InternetGetConnectedStateExW" | "InternetGetConnectedStateExA" => 4,
        "InternetGetConnectedState" => 2,
        "InternetOpenW" | "InternetOpenA" | "HttpSendRequestW" | "HttpSendRequestA" | "HttpQueryInfoW" | "HttpQueryInfoA" => 5,
        "InternetConnectW" | "InternetConnectA" | "HttpOpenRequestW" | "HttpOpenRequestA" => 8,
        "HttpAddRequestHeadersW" | "HttpAddRequestHeadersA" | "InternetReadFile" | "InternetQueryDataAvailable" | "InternetSetOptionW"
        | "InternetSetOptionA" => 4,
        "InternetCloseHandle" => 1,
        _ => return None,
    })
}

/// Whether the machine has a network connection: an address of its own
/// to reach the internet from.
fn connected() -> bool {
    crate::win32::winsock::local_ipv4().is_some()
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (&flags, name, name length, reserved): INTERNET_CONNECTION_LAN 2,
        // or INTERNET_CONNECTION_OFFLINE 0x20 without a network.
        "InternetGetConnectedState" | "InternetGetConnectedStateExW" | "InternetGetConnectedStateExA" => {
            let online = connected();
            if p(0) != 0 {
                let _ = memory.write_u32(p(0), if online { 2 } else { 0x20 });
            }
            if name != "InternetGetConnectedState" && p(1) != 0 && p(2) != 0 {
                let wide = name.ends_with('W');
                let text = "LAN Connection";
                let room = p(2).saturating_sub(1).min(super::text_units(text, wide)) as usize;
                let truncated: String = text.chars().take(room).collect();
                super::write_text(memory, p(1), &truncated, wide);
            }
            u64::from(online)
        }
        // A session (agent, access type, proxy, bypass, flags): OTW has
        // no WinINet client, so none is opened; callers go on without
        // (Firefox's installer then sends no ping).
        "InternetOpenW" | "InternetOpenA" => fail(ctx, ERROR_NOT_SUPPORTED),
        // Everything else takes a handle InternetOpen gave, and it gives
        // none.
        "InternetConnectW" | "InternetConnectA" | "HttpOpenRequestW" | "HttpOpenRequestA" | "HttpSendRequestW" | "HttpSendRequestA"
        | "HttpQueryInfoW" | "HttpQueryInfoA" | "HttpAddRequestHeadersW" | "HttpAddRequestHeadersA" | "InternetReadFile"
        | "InternetQueryDataAvailable" | "InternetCloseHandle" => fail(ctx, ERROR_INVALID_HANDLE),
        // (handle, option, buffer, length): the global options (a NULL
        // handle, such as INTERNET_OPTION_SETTINGS_CHANGED after a proxy
        // change) are taken; there are no others.
        "InternetSetOptionW" | "InternetSetOptionA" => {
            if p(0) != 0 {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            }
            1
        }
        // (handle, option, buffer, &length)
        "InternetQueryOptionW" | "InternetQueryOptionA" => {
            let wide = name.ends_with('W');
            if p(0) != 0 {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            }
            if p(3) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let room = memory.read_u32(p(3)).unwrap_or(0);
            let size = memory.ptr_size();
            match p(1) {
                // INTERNET_OPTION_PER_CONNECTION_OPTION: a list of options.
                75 => {
                    let list_size = if size == 8 { 32 } else { 20 };
                    if room < list_size || p(2) == 0 {
                        let _ = memory.write_u32(p(3), list_size);
                        return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
                    }
                    let settings = ProxySettings::load();
                    match fill_option_list(ctx, memory, p(2), &settings, wide) {
                        Ok(()) => 1,
                        Err(code) => fail(ctx, code),
                    }
                }
                // INTERNET_OPTION_CONNECTED_STATE: INTERNET_STATE_CONNECTED 1
                // or INTERNET_STATE_DISCONNECTED 2.
                50 => write_option(ctx, memory, p(2), p(3), &(if connected() { 1u32 } else { 2 }).to_le_bytes()),
                // INTERNET_OPTION_VERSION: 1.2.
                40 => write_option(ctx, memory, p(2), p(3), &[1, 0, 0, 0, 2, 0, 0, 0]),
                // INTERNET_OPTION_PROXY: INTERNET_PROXY_INFO and its strings.
                38 => {
                    let settings = ProxySettings::load();
                    let (access, proxy) = match (&settings.server, settings.enabled) {
                        (Some(server), true) => (3u32, server.clone()), // INTERNET_OPEN_TYPE_PROXY
                        _ => (1, String::new()),                       // INTERNET_OPEN_TYPE_DIRECT
                    };
                    let bypass = settings.bypass.clone().unwrap_or_default();
                    let unit = if wide { 2 } else { 1 };
                    let header = if size == 8 { 24 } else { 12 };
                    let proxy_at = header;
                    let bypass_at = proxy_at + (super::text_units(&proxy, wide) + 1) * unit;
                    let needed = bypass_at + (super::text_units(&bypass, wide) + 1) * unit;
                    if room < needed || p(2) == 0 {
                        let _ = memory.write_u32(p(3), needed);
                        return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
                    }
                    let _ = memory.write_u32(p(2), access);
                    let _ = memory.write_ptr(p(2) + size, (p(2) + proxy_at) as u64);
                    let _ = memory.write_ptr(p(2) + 2 * size, (p(2) + bypass_at) as u64);
                    super::write_text(memory, p(2) + proxy_at, &proxy, wide);
                    super::write_text(memory, p(2) + bypass_at, &bypass, wide);
                    let _ = memory.write_u32(p(3), needed);
                    1
                }
                // The rest are options of sessions and requests, which need
                // a handle.
                _ => fail(ctx, ERROR_INTERNET_INCORRECT_HANDLE_TYPE),
            }
        }
        _ => return None,
    })
}

fn write_option(ctx: &ApiContext, memory: &mut dyn GuestMemory, buffer: u32, length: u32, bytes: &[u8]) -> u64 {
    let room = memory.read_u32(length).unwrap_or(0);
    let _ = memory.write_u32(length, bytes.len() as u32);
    if buffer == 0 || (room as usize) < bytes.len() {
        return fail(ctx, ERROR_INSUFFICIENT_BUFFER);
    }
    let _ = memory.write_bytes(buffer, bytes);
    1
}

/// Fill an INTERNET_PER_CONN_OPTION_LIST's options (dwSize, pszConnection,
/// dwOptionCount, dwOptionError, pOptions). Strings are GlobalAlloc'd, for
/// the program to free.
fn fill_option_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: u32, settings: &ProxySettings, wide: bool) -> Result<(), u32> {
    let size = memory.ptr_size();
    let count = memory.read_u32(list + 2 * size).unwrap_or(0);
    let options = memory.read_ptr(list + 2 * size + 8).unwrap_or(0) as u32;
    if count == 0 || options == 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // INTERNET_PER_CONN_OPTION: dwOption, then the value union (aligned
    // as a pointer in a 64-bit process; FILETIME-sized in a 32-bit one).
    let entry = if size == 8 { 16 } else { 12 };
    let value_at = if size == 8 { 8 } else { 4 };
    for index in 0..count.min(64) {
        let at = options + index * entry;
        let option = memory.read_u32(at).unwrap_or(0);
        let Some(value) = per_connection(settings, option) else {
            let _ = memory.write_u32(list + 2 * size + 4, index);
            return Err(ERROR_INVALID_PARAMETER);
        };
        match value {
            OptionValue::Number(number) => {
                let _ = memory.write_u64(at + value_at, number as u64);
            }
            OptionValue::Time(time) => {
                let _ = memory.write_u64(at + value_at, time);
            }
            OptionValue::Text(text) => {
                let pointer = match text {
                    Some(text) => {
                        let bytes = (super::text_units(&text, wide) + 1) * if wide { 2 } else { 1 };
                        let block = win32(ctx, memory, "KERNEL32.dll", "GlobalAlloc", &[0, bytes]);
                        super::write_text(memory, block, &text, wide);
                        block as u64
                    }
                    None => 0,
                };
                let _ = memory.write_ptr(at + value_at, pointer);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, last_error, x64};
    use super::*;

    #[test]
    fn flags_follow_the_settings() {
        let mut settings = ProxySettings::default();
        assert_eq!(settings.flags(), 1);
        settings.server = Some("proxy:8080".into());
        assert_eq!(settings.flags(), 1, "a server not enabled is not used");
        settings.enabled = true;
        settings.autoconfig = Some("http://wpad/wpad.dat".into());
        assert_eq!(settings.flags(), 7);
        assert_eq!(per_connection(&settings, 2), Some(OptionValue::Text(Some("proxy:8080".into()))));
        assert_eq!(per_connection(&settings, 11), None);
    }

    #[test]
    fn no_sessions_are_opened_for_32_bit_programs_either() {
        // Firefox's installer (32-bit) sends its ping through WinINet:
        // without a session it goes on, rather than stopping on a
        // function that is not there.
        use crate::kernel::pe::ImportName;
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let mut call = |name: &str, args: &[u32]| {
            let outcome = crate::kernel::syscall::SystemCalls::call(&ctx, &mut memory, "WININET.dll", &ImportName::ByName(name.into()), &crate::kernel::syscall::Args::narrow(args), 0).unwrap();
            (outcome.value, ctx.shared.borrow().last_error)
        };
        assert_eq!(call("InternetOpenW", &[0x100, 0, 0, 0, 0]), (0, ERROR_NOT_SUPPORTED));
        assert_eq!(call("InternetConnectW", &[0, 0x100, 443, 0, 0, 3, 0, 0]).0, 0);
        assert_eq!(call("InternetCloseHandle", &[0]), (0, ERROR_INVALID_HANDLE));
        // Global options are taken (a proxy change announced).
        assert_eq!(call("InternetSetOptionW", &[0, 39, 0, 0]).0, 1);
        assert_eq!(call("InternetSetOptionW", &[0x55, 39, 0, 0]), (0, ERROR_INVALID_HANDLE));
    }

    #[test]
    fn option_list_is_filled_in_place() {
        let (ctx, mut memory) = x64();
        // The list: dwSize, pszConnection, count 2, error, pOptions.
        let (list, options) = (0x1000u32, 0x1100u32);
        let _ = memory.write_u32(list, 32);
        let _ = memory.write_u32(list + 16, 2);
        let _ = memory.write_ptr(list + 24, options as u64);
        let _ = memory.write_u32(options, 1); // INTERNET_PER_CONN_FLAGS
        let _ = memory.write_u32(options + 16, 9); // AUTOCONFIG_LAST_DETECT_URL
        let _ = memory.write_ptr(options + 24, 0xDEAD);
        fill_option_list(&ctx, &mut memory, list, &ProxySettings::default(), true).unwrap();
        assert_eq!(memory.read_u32(options + 8), Some(1)); // PROXY_TYPE_DIRECT
        assert_eq!(memory.read_ptr(options + 24), Some(0));
        // An option that is not one.
        let _ = memory.write_u32(options + 16, 77);
        assert_eq!(fill_option_list(&ctx, &mut memory, list, &ProxySettings::default(), true), Err(ERROR_INVALID_PARAMETER));
        assert_eq!(memory.read_u32(list + 20), Some(1));
    }

    #[test]
    fn options_need_room_and_no_handle() {
        let (ctx, mut memory) = x64();
        let _ = memory.write_u32(0x100, 4);
        assert_eq!(call(&ctx, &mut memory, "InternetQueryOptionW", &[0, 40, 0x200, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INSUFFICIENT_BUFFER);
        assert_eq!(memory.read_u32(0x100), Some(8));
        assert_eq!(call(&ctx, &mut memory, "InternetQueryOptionW", &[0, 40, 0x200, 0x100]), 1);
        assert_eq!(memory.read_u32(0x200), Some(1));
        assert_eq!(call(&ctx, &mut memory, "InternetQueryOptionW", &[0x55, 40, 0x200, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
        let _ = memory.write_u32(0x100, 64);
        assert_eq!(call(&ctx, &mut memory, "InternetQueryOptionW", &[0, 31, 0x200, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INTERNET_INCORRECT_HANDLE_TYPE);
    }
}
