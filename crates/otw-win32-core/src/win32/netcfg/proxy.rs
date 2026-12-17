//! The proxy settings: the user's, in `HKCU\Software\Microsoft\Windows\
//! CurrentVersion\Internet Settings` (`ProxyEnable`, `ProxyServer`,
//! `ProxyOverride`, `AutoConfigURL`), which WinINet, WinHTTP's
//! WinHttpGetIEProxyConfigForCurrentUser and Firefox's "use system proxy"
//! read, and "Automatically detect settings" (WPAD), which Windows keeps
//! only in the flags of the `Connections\DefaultConnectionSettings` blob
//! beside them; and the machine's default for WinHTTP (`WinHttpSettings` under
//! `HKLM\...\Internet Settings\Connections`, as `netsh winhttp set proxy`
//! writes it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::registry;

pub const USER: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
pub const MACHINE_CONNECTIONS: &str = r"HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Internet Settings\Connections";

/// Proxy settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxySettings {
    pub enabled: bool,
    /// "host:port" (or WinINet's "http=host:port;https=...").
    pub server: Option<String>,
    /// Names reached directly, separated by semicolons ("<local>": names
    /// without dots).
    pub bypass: Option<String>,
    /// A proxy auto-config script's address.
    pub autoconfig: Option<String>,
    /// "Automatically detect settings": WPAD finds a script (#528).
    pub auto_detect: bool,
}

/// `Connections\DefaultConnectionSettings`, under the user's Internet
/// Settings: INTERNET_PER_CONN's blob, whose flags are where Windows keeps
/// PROXY_TYPE_AUTO_DETECT.
pub const CONNECTIONS: &str = "Connections";
pub const DEFAULT_CONNECTION: &str = "DefaultConnectionSettings";
/// PROXY_TYPE_DIRECT, _PROXY, _AUTO_PROXY_URL, _AUTO_DETECT.
pub const PROXY_TYPE_DIRECT: u32 = 1;
pub const PROXY_TYPE_PROXY: u32 = 2;
pub const PROXY_TYPE_AUTO_PROXY_URL: u32 = 4;
pub const PROXY_TYPE_AUTO_DETECT: u32 = 8;

/// The blob's flags (its third DWORD), if it has them.
pub fn connection_flags(blob: &[u8]) -> Option<u32> {
    blob.get(8..12).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}

/// The blob as Internet Explorer and Settings write it: version 0x46, a
/// counter bumped at each change, the flags, then the proxy, the bypass
/// list and the script's address (each a DWORD length and its bytes, no
/// NUL), then 32 bytes of detection state (none yet).
pub fn connection_blob(counter: u32, flags: u32, proxy: &str, bypass: &str, script: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [0x46, counter, flags] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for text in [proxy, bypass, script] {
        out.extend_from_slice(&(text.len() as u32).to_le_bytes());
        out.extend_from_slice(text.as_bytes());
    }
    out.extend_from_slice(&[0; 32]);
    out
}

fn user_key(hkcu: &str) -> String {
    format!("{hkcu}\\{USER}")
}

impl ProxySettings {
    /// The settings of the user whose key is `hkcu` (`HKEY_CURRENT_USER`
    /// for the process asking).
    pub fn load_user(hkcu: &str) -> Self {
        let key = user_key(hkcu);
        let text = |value: &str| {
            registry::query(&key, value)
                .filter(|(kind, _)| matches!(kind, 1 | 2))
                .map(|(_, data)| String::from_utf8_lossy(&data).trim_end_matches('\0').trim().to_owned())
                .filter(|text| !text.is_empty())
        };
        let enabled = registry::query(&key, "ProxyEnable").is_some_and(|(_, data)| data.iter().any(|&b| b != 0));
        // No blob (a profile Settings never saved): off. A fresh Windows
        // profile has it on; OTW does not look for a WPAD server unasked.
        let auto_detect = registry::query(&format!("{key}\\{CONNECTIONS}"), DEFAULT_CONNECTION)
            .and_then(|(_, blob)| connection_flags(&blob))
            .is_some_and(|flags| flags & PROXY_TYPE_AUTO_DETECT != 0);
        Self { enabled, server: text("ProxyServer"), bypass: text("ProxyOverride"), autoconfig: text("AutoConfigURL"), auto_detect }
    }

    /// The process's user's (`HKEY_CURRENT_USER`).
    pub fn load() -> Self {
        Self::load_user("HKEY_CURRENT_USER")
    }

    pub fn save_user(&self, hkcu: &str) {
        let key = user_key(hkcu);
        registry::set(&key, "ProxyEnable", 4, &u32::from(self.enabled).to_le_bytes());
        for (name, value) in [("ProxyServer", &self.server), ("ProxyOverride", &self.bypass), ("AutoConfigURL", &self.autoconfig)] {
            match value {
                Some(text) => registry::set(&key, name, 1, text.as_bytes()),
                None => registry::delete_value(&key, name),
            }
        }
        let connections = format!("{key}\\{CONNECTIONS}");
        let counter = registry::query(&connections, DEFAULT_CONNECTION).and_then(|(_, d)| d.get(4..8).map(|b| u32::from_le_bytes(b.try_into().unwrap()))).unwrap_or(0);
        let blob = connection_blob(
            counter.wrapping_add(1),
            self.flags(),
            self.server.as_deref().unwrap_or(""),
            self.bypass.as_deref().unwrap_or(""),
            self.autoconfig.as_deref().unwrap_or(""),
        );
        registry::set(&connections, DEFAULT_CONNECTION, 3, &blob);
        registry::flush();
    }

    /// INTERNET_PER_CONN_FLAGS: PROXY_TYPE_DIRECT 1, PROXY_TYPE_PROXY 2,
    /// PROXY_TYPE_AUTO_PROXY_URL 4, PROXY_TYPE_AUTO_DETECT 8.
    pub fn flags(&self) -> u32 {
        let mut flags = PROXY_TYPE_DIRECT;
        if self.enabled && self.server.is_some() {
            flags |= PROXY_TYPE_PROXY;
        }
        if self.autoconfig.is_some() {
            flags |= PROXY_TYPE_AUTO_PROXY_URL;
        }
        if self.auto_detect {
            flags |= PROXY_TYPE_AUTO_DETECT;
        }
        flags
    }

    /// INTERNET_PER_CONN_AUTODISCOVERY_FLAGS: AUTO_PROXY_FLAG_USER_SET 1
    /// and AUTO_PROXY_FLAG_ALWAYS_DETECT 2 while detection is on.
    pub fn autodiscovery_flags(&self) -> u32 {
        if self.auto_detect {
            3
        } else {
            0
        }
    }

    /// What is wrong with the settings, if anything.
    pub fn check(&self) -> Result<(), String> {
        if self.enabled {
            let Some(server) = &self.server else {
                return Err("Type the proxy server, as host:port.".into());
            };
            let plain = !server.contains('=');
            if plain {
                let (host, port) = server.rsplit_once(':').ok_or("Type the proxy server as host:port (a port too).")?;
                if host.is_empty() || host.contains(char::is_whitespace) || port.parse::<u16>().map_or(true, |p| p == 0) {
                    return Err("Type the proxy server as host:port, the port a number.".into());
                }
            }
        }
        if let Some(url) = &self.autoconfig {
            if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("file://")) {
                return Err("A setup script's address starts with http://, https:// or file://.".into());
            }
        }
        Ok(())
    }
}

// ── WinHTTP's default ────────────────────────────────────────────────────

/// The machine's WinHTTP default proxy (None: direct).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WinHttpDefault {
    pub proxy: Option<String>,
    pub bypass: Option<String>,
}

impl WinHttpDefault {
    /// The `WinHttpSettings` value: 0x18, a counter, the flags (1 direct,
    /// 3 with a proxy), then the proxy and the bypass list, each its length
    /// and its bytes.
    pub fn to_bytes(&self, counter: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0x18u32.to_le_bytes());
        out.extend_from_slice(&counter.to_le_bytes());
        out.extend_from_slice(&(if self.proxy.is_some() { 3u32 } else { 1 }).to_le_bytes());
        for text in [&self.proxy, &self.bypass] {
            let bytes = text.as_deref().unwrap_or("").as_bytes();
            out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            out.extend_from_slice(bytes);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        let u32_at = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
        let flags = u32_at(8);
        let mut at = 12;
        let mut texts = Vec::new();
        for _ in 0..2 {
            let length = u32_at(at) as usize;
            at += 4;
            let text = bytes.get(at..at + length).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
            at += length;
            texts.push(Some(text).filter(|t| !t.is_empty()));
        }
        let bypass = texts.pop().flatten();
        let proxy = texts.pop().flatten().filter(|_| flags & 2 != 0);
        Self { proxy, bypass }
    }

    pub fn load() -> Self {
        registry::query(MACHINE_CONNECTIONS, "WinHttpSettings").map(|(_, data)| Self::from_bytes(&data)).unwrap_or_default()
    }

    pub fn save(&self) {
        let counter = registry::query(MACHINE_CONNECTIONS, "WinHttpSettings").and_then(|(_, d)| d.get(4..8).map(|b| u32::from_le_bytes(b.try_into().unwrap()))).unwrap_or(0);
        registry::set(MACHINE_CONNECTIONS, "WinHttpSettings", 3, &self.to_bytes(counter.wrapping_add(1)));
        registry::flush();
    }

    /// The user's settings as the machine's default (a script is not
    /// something WinHTTP's default can be).
    pub fn of(settings: &ProxySettings) -> Self {
        Self { proxy: settings.server.clone().filter(|_| settings.enabled), bypass: settings.bypass.clone().filter(|_| settings.enabled) }
    }
}

/// The proxy (host, port) a request for `host` goes through, as WinINet
/// picks it from a proxy list ("host:port", "http://host:port", or per
/// scheme "http=a:80;https=b:443") and a bypass list ("<local>" for names
/// without dots, `*` patterns; the machine itself is always reached
/// directly). `None`: directly.
pub fn proxy_for(list: &str, bypass: &str, secure: bool, host: &str) -> Option<(String, u16)> {
    if bypassed(bypass, host) {
        return None;
    }
    let wanted = if secure { "https" } else { "http" };
    let entries: Vec<&str> = list.split([';', ' ', '\t']).filter(|e| !e.is_empty()).collect();
    let mut generic = None;
    let mut chosen = None;
    for entry in entries {
        match entry.split_once('=') {
            Some((scheme, server)) if scheme.trim().eq_ignore_ascii_case(wanted) => chosen = chosen.or(Some(server.trim())),
            Some(_) => {}
            None => generic = generic.or(Some(entry.trim())),
        }
    }
    let server = chosen.or(generic)?;
    let server = server.split_once("://").map_or(server, |(_, rest)| rest).trim_end_matches('/');
    match server.rsplit_once(':') {
        Some((name, port)) if !name.is_empty() => Some((name.to_string(), port.parse().ok()?)),
        _ if !server.is_empty() => Some((server.to_string(), 80)),
        _ => None,
    }
}

/// Whether `host` is reached without the proxy.
pub fn bypassed(bypass: &str, host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if host == "localhost" || host.starts_with("127.") || host == "::1" {
        return true;
    }
    bypass.split([';', ',', ' ', '\t']).map(str::trim).filter(|p| !p.is_empty()).any(|pattern| {
        let pattern = pattern.to_ascii_lowercase();
        if pattern == "<local>" {
            return !host.contains('.') && !host.contains(':');
        }
        let pattern = pattern.split_once("://").map_or(pattern.as_str(), |(_, rest)| rest);
        wildcard(pattern.as_bytes(), host.as_bytes())
    })
}

fn wildcard(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|i| wildcard(rest, &text[i..])),
        Some((&c, rest)) => text.first() == Some(&c) && wildcard(rest, &text[1..]),
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn winhttps_setting_is_netshs_bytes() {
        // `netsh winhttp reset proxy`: direct.
        let direct = WinHttpDefault::default().to_bytes(0);
        assert_eq!(direct, [0x18, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let set = WinHttpDefault { proxy: Some("proxy.lan:3128".into()), bypass: Some("<local>".into()) };
        let bytes = set.to_bytes(7);
        assert_eq!(&bytes[8..16], &[3, 0, 0, 0, 14, 0, 0, 0]);
        assert_eq!(WinHttpDefault::from_bytes(&bytes), set);
        assert_eq!(WinHttpDefault::from_bytes(&direct), WinHttpDefault::default());
        assert_eq!(WinHttpDefault::from_bytes(&[]), WinHttpDefault::default());
    }

    #[test]
    fn the_users_settings_are_kept_as_internet_explorer_kept_them() {
        let _drive = super::super::tests::Drive::new("proxy");
        let hkcu = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
        assert_eq!(ProxySettings::load_user(hkcu), ProxySettings::default());
        let manual = ProxySettings { enabled: true, server: Some("10.0.2.2:3128".into()), bypass: Some("<local>;*.lan".into()), autoconfig: None, auto_detect: false };
        manual.save_user(hkcu);
        assert_eq!(ProxySettings::load_user(hkcu), manual);
        assert_eq!(manual.flags(), 3);
        let script = ProxySettings { autoconfig: Some("http://wpad/wpad.dat".into()), ..ProxySettings::default() };
        script.save_user(hkcu);
        assert_eq!(ProxySettings::load_user(hkcu), script, "the server's values go");
        WinHttpDefault::of(&manual).save();
        // "Automatically detect settings": the blob's flags, as Windows
        // keeps it, with the rest of the settings in it too.
        let detect = ProxySettings { auto_detect: true, ..manual.clone() };
        detect.save_user(hkcu);
        assert_eq!(ProxySettings::load_user(hkcu), detect);
        assert_eq!(detect.flags(), 1 | 2 | 8);
        assert_eq!(detect.autodiscovery_flags(), 3);
        let blob = registry::query(&format!("{hkcu}\\{USER}\\Connections"), "DefaultConnectionSettings").unwrap().1;
        assert_eq!(&blob[..4], &[0x46, 0, 0, 0]);
        assert_eq!(connection_flags(&blob), Some(11));
        assert_eq!(&blob[12..16], &[13, 0, 0, 0]);
        assert_eq!(&blob[16..29], b"10.0.2.2:3128");
        // Saved again: the counter goes up, the switch goes off.
        manual.save_user(hkcu);
        let again = registry::query(&format!("{hkcu}\\{USER}\\Connections"), "DefaultConnectionSettings").unwrap().1;
        assert_eq!(u32::from_le_bytes(again[4..8].try_into().unwrap()), u32::from_le_bytes(blob[4..8].try_into().unwrap()) + 1);
        assert_eq!(connection_flags(&again), Some(3));
        assert!(!ProxySettings::load_user(hkcu).auto_detect);
        // A blob Windows wrote, with only the flags read.
        registry::set(&format!("{hkcu}\\{USER}\\Connections"), "DefaultConnectionSettings", 3, &connection_blob(7, 9, "", "", ""));
        assert!(ProxySettings::load_user(hkcu).auto_detect);
        assert_eq!(connection_flags(&[0x46, 0, 0, 0]), None);
        assert_eq!(WinHttpDefault::load().proxy.as_deref(), Some("10.0.2.2:3128"));
    }

    #[test]
    fn the_proxy_is_picked_per_scheme_and_bypassed_as_wininet_does() {
        assert_eq!(proxy_for("proxy.lan:3128", "", true, "example.com"), Some(("proxy.lan".into(), 3128)));
        assert_eq!(proxy_for("http=a:80;https=b:443", "", true, "example.com"), Some(("b".into(), 443)));
        assert_eq!(proxy_for("http=a:81;https=b:443", "", false, "example.com"), Some(("a".into(), 81)));
        assert_eq!(proxy_for("ftp=f:21", "", false, "example.com"), None);
        assert_eq!(proxy_for("http://proxy:8080/", "", false, "x.org"), Some(("proxy".into(), 8080)));
        assert_eq!(proxy_for("proxy", "", false, "x.org"), Some(("proxy".into(), 80)));
        assert_eq!(proxy_for("proxy:8080", "<local>", false, "intranet"), None);
        assert_eq!(proxy_for("proxy:8080", "<local>;*.lan", false, "build.LAN"), None);
        assert_eq!(proxy_for("proxy:8080", "*.lan", false, "example.com"), Some(("proxy".into(), 8080)));
        assert_eq!(proxy_for("proxy:8080", "", false, "127.0.0.1"), None);
        assert_eq!(proxy_for("proxy:8080", "10.*", false, "10.0.2.2"), None);
    }

    #[test]
    fn settings_that_cannot_work_are_refused() {
        let with = |server: &str| ProxySettings { enabled: true, server: Some(server.into()), ..ProxySettings::default() };
        assert!(with("proxy:8080").check().is_ok());
        assert!(with("http=a:80;https=b:443").check().is_ok());
        assert!(with("proxy").check().is_err());
        assert!(with("proxy:http").check().is_err());
        assert!(ProxySettings { enabled: true, ..ProxySettings::default() }.check().is_err());
        assert!(ProxySettings { autoconfig: Some("wpad.dat".into()), ..ProxySettings::default() }.check().is_err());
    }
}
