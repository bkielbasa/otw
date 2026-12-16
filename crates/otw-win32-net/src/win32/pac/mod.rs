//! Proxy auto-config (#42): a script's `FindProxyForURL(url, host)` run
//! for a URL, and its answer ("PROXY a:8080; PROXY b:80; DIRECT") read
//! as WinHTTP and WinINet use it; and Web Proxy Auto-Discovery by DNS
//! (`wpad.<domain>`).
//!
//! - [`js`]: the JavaScript interpreter the scripts run on;
//! - [`regex`]: the regular expressions they write;
//! - [`helpers`]: the functions they call (`isInNet`, `shExpMatch`, ...).
//!
//! Fetching a script and keeping it is the client's (`inet::autoproxy`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

pub mod helpers;
pub mod js;
pub mod regex;

pub use helpers::{Host, Time};
use js::{Interpreter, Value};

/// Run `script`'s FindProxyForURL (or Microsoft's FindProxyForURLEx,
/// which a script for IPv6-aware clients defines) for `url`, whose host
/// is `host`: its answer.
pub fn find_proxy(script: &str, url: &str, host: &str, system: &dyn Host) -> Result<String, js::Error> {
    let helpers = helpers::Helpers { host: system };
    let interpreter = Interpreter::new(script, &helpers)?;
    let function = ["FindProxyForURLEx", "FindProxyForURL"]
        .into_iter()
        .find(|name| matches!(interpreter.global(name), Some(Value::Func(_))))
        .ok_or_else(|| js::Error::Thrown("the script has no FindProxyForURL".into()))?;
    match interpreter.call_global(function, vec![Value::from(url), Value::from(host)])? {
        Value::Str(answer) => Ok(answer.to_string()),
        other => Err(js::Error::Thrown(format!("FindProxyForURL gave {} and not a string", other.to_text()))),
    }
}

/// One way to go a script's answer lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    /// An HTTP proxy ("PROXY host:port", or "HTTP host:port").
    Proxy(String),
    /// Another kind ("SOCKS host:port", "HTTPS host:port"), which
    /// WinHTTP and WinINet skip.
    Other(String),
}

/// The routes of an answer, in order. An empty answer is DIRECT.
pub fn routes(answer: &str) -> Vec<Route> {
    let mut all = Vec::new();
    for entry in answer.split(';').map(str::trim).filter(|e| !e.is_empty()) {
        let (kind, rest) = entry.split_once(char::is_whitespace).map_or((entry, ""), |(k, r)| (k, r.trim()));
        let kind = kind.to_ascii_uppercase();
        all.push(match kind.as_str() {
            "DIRECT" => Route::Direct,
            "PROXY" | "HTTP" if !rest.is_empty() => Route::Proxy(rest.to_string()),
            _ => Route::Other(entry.to_string()),
        });
    }
    if all.is_empty() {
        all.push(Route::Direct);
    }
    all
}

/// The answer as WinHTTP gives it (WinHttpGetProxyForUrl's
/// WINHTTP_PROXY_INFO): the HTTP proxies up to the first DIRECT, joined
/// with semicolons; None when there are none, for a direct connection.
/// (Chromium's WinHTTP resolver documents the same: other proxy kinds
/// stripped, the list stopped at DIRECT.)
pub fn proxy_list(answer: &str) -> Option<String> {
    let proxies: Vec<String> = routes(answer)
        .into_iter()
        .take_while(|route| *route != Route::Direct)
        .filter_map(|route| match route {
            Route::Proxy(server) => Some(server),
            _ => None,
        })
        .collect();
    (!proxies.is_empty()).then(|| proxies.join(";"))
}

/// A proxy's host and port ("proxy.lan:3128"; port 80 when none is
/// given; "[::1]:8080").
pub fn host_port(server: &str) -> Option<(String, u16)> {
    let server = server.trim();
    let server = server.split_once("://").map_or(server, |(_, rest)| rest).trim_end_matches('/');
    if let Some(rest) = server.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(port) => port.parse().ok()?,
            None if after.is_empty() => 80,
            None => return None,
        };
        return Some((host.to_string(), port));
    }
    match server.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() => Some((host.to_string(), port.parse().ok().filter(|&p| p != 0)?)),
        Some(_) => None,
        None if !server.is_empty() => Some((server.to_string(), 80)),
        None => None,
    }
}

/// The host part of a URL, as FindProxyForURL gets it: without user,
/// port or IPv6 brackets.
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_string())
}

/// The names WPAD tries for a machine whose DNS suffix is `suffix`:
/// `wpad.` and the suffix, then the suffix with its first label gone,
/// down to two labels ("wpad.example.com", never "wpad.com").
pub fn wpad_names(suffix: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut domain = suffix.trim().trim_matches('.');
    while domain.contains('.') {
        names.push(format!("wpad.{domain}"));
        domain = domain.split_once('.').map_or("", |(_, rest)| rest);
    }
    names
}

/// WPAD by DNS: the script's address on the first `wpad.` name that
/// resolves.
pub fn detect(suffix: &str, resolve: &dyn Fn(&str) -> Vec<Ipv4Addr>) -> Option<String> {
    wpad_names(suffix).into_iter().find(|name| !resolve(name).is_empty()).map(|name| format!("http://{name}/wpad.dat"))
}

/// The system the scripts ask: OTW's resolver (the hosts file, the
/// cache, the name servers), the machine's address, its clock and time
/// zone.
pub struct System;

impl Host for System {
    fn resolve(&self, name: &str) -> Vec<Ipv4Addr> {
        crate::win32::netcfg::resolver::resolve(name)
    }

    fn my_addresses(&self) -> Vec<Ipv4Addr> {
        crate::win32::netcfg::local_ipv4().into_iter().collect()
    }

    fn now(&self, gmt: bool) -> Time {
        use crate::win32::clock;
        let time = if gmt { clock::SystemTime::of_us(clock::now_us()) } else { clock::local_now() };
        Time {
            year: i64::from(time.year),
            month: u32::from(time.month),
            day: u32::from(time.day),
            weekday: u32::from(time.weekday),
            hour: u32::from(time.hour),
            minute: u32::from(time.minute),
            second: u32::from(time.second),
        }
    }

    fn alert(&self, message: &str) {
        if std::env::var_os("OTW_TRACE_NET").is_some() {
            eprintln!("[pac] alert: {message}");
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::helpers::tests::Fixed;
    use super::*;

    fn answer(script: &str, url: &str) -> Result<String, js::Error> {
        find_proxy(script, url, &url_host(url).unwrap(), &Fixed)
    }

    /// A corporate script of the kind found in the wild: plain names and
    /// the intranet direct, some sites by pattern, a network by address,
    /// a load-spread pair for the rest.
    const CORPORATE: &str = r#"
        // Proxy auto-config for example corp.
        var proxies = "PROXY proxy1.corp.example:8080; PROXY proxy2.corp.example:8080; DIRECT";
        var direct = ["*.corp.example", "*.internal", "localhost"];

        function FindProxyForURL(url, host) {
            host = host.toLowerCase();
            if (isPlainHostName(host) ||
                dnsDomainIs(host, ".corp.example") ||
                localHostOrDomainIs(host, "intranet.corp.example"))
                return "DIRECT";
            for (var i = 0; i < direct.length; i++) {
                if (shExpMatch(host, direct[i])) return "DIRECT";
            }
            if (isInNet(dnsResolve(host), "10.0.0.0", "255.0.0.0") ||
                isInNet(host, "192.168.0.0", "255.255.0.0"))
                return "DIRECT";
            if (url.substring(0, 6) == "https:" && /\.bank\.example$/.test(host))
                return "PROXY secure.corp.example:3128";
            if (shExpMatch(url, "http://*.video.example/*"))
                return "PROXY media.corp.example:8000; DIRECT";
            if (myIpAddress().indexOf("10.0.2.") == 0)
                return proxies;
            return "DIRECT";
        }
    "#;

    #[test]
    fn a_corporate_script_picks_each_urls_proxy() {
        let cases = [
            ("http://wiki/", "DIRECT"),
            ("http://build.corp.example/x", "DIRECT"),
            ("http://dual.example/", "PROXY proxy1.corp.example:8080; PROXY proxy2.corp.example:8080; DIRECT"),
            ("http://192.168.7.7/", "DIRECT"),
            ("https://www.bank.example/login", "PROXY secure.corp.example:3128"),
            ("http://www.bank.example/", "PROXY proxy1.corp.example:8080; PROXY proxy2.corp.example:8080; DIRECT"),
            ("http://cdn.video.example/v.mp4", "PROXY media.corp.example:8000; DIRECT"),
            ("http://WIKI.Internal/", "DIRECT"),
        ];
        for (url, expected) in cases {
            assert_eq!(answer(CORPORATE, url).unwrap(), expected, "{url}");
        }
    }

    #[test]
    fn the_answer_is_read_as_winhttp_reads_it() {
        assert_eq!(proxy_list("DIRECT"), None);
        assert_eq!(proxy_list(""), None);
        assert_eq!(proxy_list("PROXY a:8080"), Some("a:8080".into()));
        assert_eq!(proxy_list("PROXY a:8080; PROXY b:80; DIRECT"), Some("a:8080;b:80".into()));
        assert_eq!(proxy_list("PROXY a:8080;DIRECT;PROXY b:80"), Some("a:8080".into()), "the list ends at DIRECT");
        assert_eq!(proxy_list("SOCKS s:1080; PROXY a:1"), Some("a:1".into()), "other kinds are skipped");
        assert_eq!(proxy_list("SOCKS s:1080"), None);
        assert_eq!(proxy_list("proxy a:1 ;  http b:2"), Some("a:1;b:2".into()), "keywords in any case");
        assert_eq!(routes("PROXY"), vec![Route::Other("PROXY".into())]);
        assert_eq!(host_port("a:8080"), Some(("a".into(), 8080)));
        assert_eq!(host_port("a"), Some(("a".into(), 80)));
        assert_eq!(host_port("http://a:81/"), Some(("a".into(), 81)));
        assert_eq!(host_port("[::1]:3128"), Some(("::1".into(), 3128)));
        assert_eq!(host_port("a:0"), None);
        assert_eq!(host_port(":80"), None);
        assert_eq!(url_host("http://user:pw@Host.Example:8080/p?q#f"), Some("Host.Example".into()));
        assert_eq!(url_host("https://[2001:db8::1]:443/"), Some("2001:db8::1".into()));
        assert_eq!(url_host("nothing"), None);
    }

    #[test]
    fn scripts_written_for_ipv6_clients_and_odd_ones() {
        let ex = r#"
            function FindProxyForURL(url, host) { return "PROXY old:1"; }
            function FindProxyForURLEx(url, host) {
                if (isInNetEx(myIpAddressEx(), "10.0.2.0/24")) return "PROXY new:2";
                return "DIRECT";
            }
        "#;
        assert_eq!(answer(ex, "http://a.example/").unwrap(), "PROXY new:2", "the Ex function wins");
        assert!(matches!(answer("var x = 1;", "http://a/"), Err(js::Error::Thrown(m)) if m.contains("no FindProxyForURL")));
        assert!(answer("function FindProxyForURL(u, h) { return 5; }", "http://a/").is_err());
        assert!(matches!(answer("function FindProxyForURL(u, h) { return 'DIRECT' ", "http://a/"), Err(js::Error::Syntax(_))));
        // A byte-order mark and Windows line ends, as files saved on
        // Windows have.
        let bom = "\u{feff}function FindProxyForURL(url, host)\r\n{\r\n  return \"PROXY bom:1\";\r\n}\r\n";
        assert_eq!(answer(bom, "http://a/").unwrap(), "PROXY bom:1");
        // The date helpers, and a script that keeps state between calls.
        let timed = "var n = 0; function FindProxyForURL(u, h) { n++; if (weekdayRange('MON', 'FRI') && timeRange(9, 17)) return 'PROXY work:1'; return 'DIRECT'; }";
        assert_eq!(answer(timed, "http://a/").unwrap(), "PROXY work:1");
    }

    #[test]
    fn long_scripts_of_many_names_run_in_bounded_stack() {
        // Real scripts list hundreds of sites in one condition or in a
        // chain of else-ifs.
        let names: Vec<String> = (0..600).map(|i| format!("shExpMatch(host, \"*.site{i}.example\")")).collect();
        let ors = format!("function FindProxyForURL(url, host) {{ if ({}) return \"DIRECT\"; return \"PROXY p:1\"; }}", names.join(" ||\n "));
        assert_eq!(answer(&ors, "http://www.site599.example/").unwrap(), "DIRECT");
        assert_eq!(answer(&ors, "http://www.other.example/").unwrap(), "PROXY p:1");
        let chain: Vec<String> = (0..600).map(|i| format!("if (dnsDomainIs(host, \".site{i}.example\")) return \"PROXY p{i}:1\";")).collect();
        let elses = format!("function FindProxyForURL(url, host) {{ {} else return \"DIRECT\"; }}", chain.join("\n else "));
        assert_eq!(answer(&elses, "http://www.site599.example/").unwrap(), "PROXY p599:1");
        assert_eq!(answer(&elses, "http://www.other.example/").unwrap(), "DIRECT");
    }

    #[test]
    fn wpad_tries_the_domain_and_its_parents() {
        assert_eq!(wpad_names("eng.corp.example.com"), ["wpad.eng.corp.example.com", "wpad.corp.example.com", "wpad.example.com"]);
        assert_eq!(wpad_names("example.com."), ["wpad.example.com"]);
        assert!(wpad_names("lan").is_empty(), "never wpad.<top-level domain>");
        assert!(wpad_names("").is_empty());
        let resolve = |name: &str| if name == "wpad.corp.example.com" { vec![Ipv4Addr::new(10, 0, 0, 5)] } else { Vec::new() };
        assert_eq!(detect("eng.corp.example.com", &resolve), Some("http://wpad.corp.example.com/wpad.dat".into()));
        assert_eq!(detect("other.org", &resolve), None);
    }
}
