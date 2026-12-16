//! The functions a proxy auto-config script may call (Netscape's list,
//! as browsers and Windows give it: `isPlainHostName`, `dnsDomainIs`,
//! `localHostOrDomainIs`, `isResolvable`, `isInNet`, `dnsResolve`,
//! `convert_addr`, `myIpAddress`, `dnsDomainLevels`, `shExpMatch`,
//! `weekdayRange`, `dateRange`, `timeRange`, `alert`; and Microsoft's
//! IPv6-aware `...Ex` ones). Their edge cases follow the reference
//! implementations browsers ship as JavaScript (Mozilla's `ascii_pac_utils`
//! and Chromium's copy of it): `isInNet` resolves a name first and is
//! false for one that does not resolve, `dnsDomainIs` compares the end of
//! the name as it is, `timeRange` with two hours does not wrap around
//! midnight while the other ranges do.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::net::Ipv4Addr;

use super::js::{Natives, Value};

/// A date and time of day (month 1..=12, weekday 0 Sunday).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// What the helpers need from the system: names resolved, the machine's
/// addresses, the time.
pub trait Host {
    fn resolve(&self, name: &str) -> Vec<Ipv4Addr>;
    fn my_addresses(&self) -> Vec<Ipv4Addr>;
    /// Now, local (or `gmt`).
    fn now(&self, gmt: bool) -> Time;
    fn alert(&self, _message: &str) {}
}

pub const NAMES: &[&str] = &[
    "isPlainHostName",
    "dnsDomainIs",
    "localHostOrDomainIs",
    "isResolvable",
    "isInNet",
    "dnsResolve",
    "convert_addr",
    "myIpAddress",
    "dnsDomainLevels",
    "shExpMatch",
    "weekdayRange",
    "dateRange",
    "timeRange",
    "alert",
    "isResolvableEx",
    "isInNetEx",
    "dnsResolveEx",
    "myIpAddressEx",
    "sortIpAddressList",
    "getClientVersion",
];

const DAYS: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
const MONTHS: [&str; 12] = ["JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"];

/// A dotted quad, each part one to three digits up to 255 (the
/// reference's `isValidIpAddress`).
pub fn ip_address(text: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut bytes = [0u8; 4];
    for (byte, part) in bytes.iter_mut().zip(parts) {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *byte = part.parse::<u16>().ok().filter(|&n| n <= 255)? as u8;
    }
    Some(Ipv4Addr::from(bytes))
}

/// `shExpMatch`: a shell pattern, `*` any run of characters and `?` one,
/// over the whole text.
pub fn shell_match(text: &str, pattern: &str) -> bool {
    let text: Vec<char> = text.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    // The usual two-pointer match with a backtrack point for the last `*`.
    let (mut t, mut p) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            t += 1;
            p += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((sp, st)) = star {
            p = sp + 1;
            t = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// A network prefix ("10.0.0.0/8"): its address and length.
fn prefix(text: &str) -> Option<(Ipv4Addr, u32)> {
    let (address, length) = text.split_once('/')?;
    let length: u32 = length.trim().parse().ok().filter(|&n| n <= 32)?;
    Some((ip_address(address.trim())?, length))
}

fn in_prefix(address: Ipv4Addr, network: Ipv4Addr, length: u32) -> bool {
    let mask = if length == 0 { 0 } else { u32::MAX << (32 - length) };
    u32::from(address) & mask == u32::from(network) & mask
}

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Undefined)
}

fn text(args: &[Value], i: usize) -> String {
    arg(args, i).to_text()
}

/// The functions, over `host`.
pub struct Helpers<'h> {
    pub host: &'h dyn Host,
}

impl Helpers<'_> {
    fn dns_resolve(&self, name: &str) -> Option<Ipv4Addr> {
        if let Some(address) = ip_address(name) {
            return Some(address);
        }
        self.host.resolve(name).first().copied()
    }

    fn my_ip(&self) -> Ipv4Addr {
        self.host.my_addresses().first().copied().unwrap_or(Ipv4Addr::LOCALHOST)
    }

    /// `weekdayRange(wd1[, wd2][, "GMT"])`.
    fn weekday_range(&self, args: &[Value]) -> bool {
        let (args, gmt) = gmt_split(args);
        if args.is_empty() {
            return false;
        }
        let day = |v: &Value| DAYS.iter().position(|d| *d == v.to_text()).map(|i| i as u32);
        let today = self.host.now(gmt).weekday;
        let (Some(first), Some(last)) = (day(&args[0]), day(args.get(1).unwrap_or(&args[0]))) else {
            return false;
        };
        if first <= last {
            first <= today && today <= last
        } else {
            today <= last || today >= first
        }
    }

    /// `dateRange(...)`: a day, month, year or a range of them, in any
    /// of the forms Netscape listed, with an optional "GMT".
    fn date_range(&self, args: &[Value]) -> bool {
        let (args, gmt) = gmt_split(args);
        let now = self.host.now(gmt);
        let month = |v: &Value| MONTHS.iter().position(|m| *m == v.to_text()).map_or(u32::MAX, |i| i as u32 + 1);
        // A number: a day (under 32) or a year; text: a month.
        enum Part {
            Day(u32),
            Month(u32),
            Year(i64),
        }
        let part = |v: &Value| {
            let n = super::js::text_number(&v.to_text());
            let n = if n.is_nan() { leading_int(&v.to_text()) } else { Some(n as i64) };
            match n {
                None => Part::Month(month(v)),
                Some(n) if n < 32 => Part::Day(n as u32),
                Some(n) => Part::Year(n),
            }
        };
        if args.len() == 1 {
            return match part(&args[0]) {
                Part::Day(d) => now.day == d,
                Part::Month(m) => now.month == m,
                Part::Year(y) => now.year == y,
            };
        }
        if args.is_empty() {
            return false;
        }
        // From the first second of the year to its last, with the
        // arguments' halves set into each end.
        let mut from = (now.year, 1u32, 1u32, 0u32, 0u32, 0u32);
        let mut to = (now.year, 12u32, 31u32, 23u32, 59u32, 59u32);
        let half = args.len() / 2;
        let mut days_only = false;
        for (i, value) in args.iter().enumerate() {
            let end = if i < half { &mut from } else { &mut to };
            match part(value) {
                Part::Day(d) => {
                    end.2 = d;
                    if i < half {
                        days_only = args.len() <= 2;
                    }
                }
                Part::Month(m) => end.1 = m,
                Part::Year(y) => end.0 = y,
            }
        }
        if days_only {
            // Two days: within this month.
            from.1 = now.month;
            to.1 = now.month;
        }
        let now = (now.year, now.month, now.day, now.hour, now.minute, now.second);
        if from <= to {
            from <= now && now <= to
        } else {
            to <= now || now <= from
        }
    }

    /// `timeRange(...)`: an hour, two hours, or (hour, minute[, second])
    /// twice, with an optional "GMT".
    fn time_range(&self, args: &[Value]) -> Result<bool, String> {
        let (args, gmt) = gmt_split(args);
        let now = self.host.now(gmt);
        let n = |i: usize| args[i].to_number();
        let hour = f64::from(now.hour);
        Ok(match args.len() {
            0 => false,
            1 => hour == n(0),
            2 => n(0) <= hour && hour <= n(1),
            4 | 6 => {
                let at = |i: usize| -> f64 { n(i) };
                let (from, to) = if args.len() == 4 {
                    // The reference leaves the first end's seconds at now's
                    // and makes the second end's 59.
                    ((at(0), at(1), f64::from(now.second)), (at(2), at(3), 59.0))
                } else {
                    ((at(0), at(1), at(2)), (at(3), at(4), at(5)))
                };
                let now = (hour, f64::from(now.minute), f64::from(now.second));
                let le = |a: (f64, f64, f64), b: (f64, f64, f64)| a.partial_cmp(&b).is_some_and(|o| o.is_le());
                if le(from, to) {
                    le(from, now) && le(now, to)
                } else {
                    le(to, now) || le(now, from)
                }
            }
            _ => return Err("timeRange: bad number of arguments".into()),
        })
    }
}

/// The digits a text starts with (`parseInt`).
fn leading_int(text: &str) -> Option<i64> {
    let digits: String = text.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// The arguments without a last "GMT", and whether it was there.
fn gmt_split(args: &[Value]) -> (&[Value], bool) {
    match args.split_last() {
        Some((last, rest)) if last.to_text() == "GMT" => (rest, true),
        _ => (args, false),
    }
}

impl Natives for Helpers<'_> {
    fn names(&self) -> &[&'static str] {
        NAMES
    }

    fn call(&self, name: &str, args: &[Value]) -> Result<Value, String> {
        Ok(match name {
            "isPlainHostName" => {
                let host = text(args, 0);
                Value::Bool(!host.contains('.') && !host.contains(':'))
            }
            "dnsDomainIs" => Value::Bool(text(args, 0).ends_with(&text(args, 1))),
            "localHostOrDomainIs" => {
                let (host, full) = (text(args, 0), text(args, 1));
                Value::Bool(host == full || full.starts_with(&format!("{host}.")))
            }
            "isResolvable" => Value::Bool(self.dns_resolve(&text(args, 0)).is_some()),
            "dnsResolve" => self.dns_resolve(&text(args, 0)).map_or(Value::Null, |a| Value::from(a.to_string())),
            "isInNet" => {
                let (Some(pattern), Some(mask)) = (ip_address(&text(args, 1)), ip_address(&text(args, 2))) else {
                    return Ok(Value::Bool(false));
                };
                let Some(address) = self.dns_resolve(&text(args, 0)) else {
                    return Ok(Value::Bool(false));
                };
                let mask = u32::from(mask);
                Value::Bool(u32::from(address) & mask == u32::from(pattern) & mask)
            }
            "convert_addr" => {
                // As the reference computes it: the parts' low bytes, as
                // a signed 32-bit number (what `&` with it works on).
                let parts: Vec<u32> = text(args, 0).split('.').map(|p| leading_int(p).unwrap_or(0) as u32 & 0xFF).collect();
                let n = (0..4).fold(0u32, |n, i| (n << 8) | parts.get(i).copied().unwrap_or(0));
                Value::Num(f64::from(n as i32))
            }
            "myIpAddress" => Value::from(self.my_ip().to_string()),
            "dnsDomainLevels" => Value::Num(text(args, 0).matches('.').count() as f64),
            "shExpMatch" => Value::Bool(shell_match(&text(args, 0), &text(args, 1))),
            "weekdayRange" => Value::Bool(self.weekday_range(args)),
            "dateRange" => Value::Bool(self.date_range(args)),
            "timeRange" => Value::Bool(self.time_range(args)?),
            "alert" => {
                self.host.alert(&text(args, 0));
                Value::Undefined
            }
            "isResolvableEx" => Value::Bool(!self.host.resolve(&text(args, 0)).is_empty() || ip_address(&text(args, 0)).is_some()),
            "dnsResolveEx" => {
                let name = text(args, 0);
                let found = match ip_address(&name) {
                    Some(address) => vec![address],
                    None => self.host.resolve(&name),
                };
                Value::from(found.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(";"))
            }
            "myIpAddressEx" => {
                let mine = self.host.my_addresses();
                let mine = if mine.is_empty() { vec![Ipv4Addr::LOCALHOST] } else { mine };
                Value::from(mine.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(";"))
            }
            "isInNetEx" => {
                let (Some(address), Some((network, length))) = (ip_address(&text(args, 0)), prefix(&text(args, 1))) else {
                    return Ok(Value::Bool(false));
                };
                Value::Bool(in_prefix(address, network, length))
            }
            "sortIpAddressList" => {
                let list = text(args, 0);
                let mut addresses = Vec::new();
                for item in list.split(';').map(str::trim) {
                    let Some(address) = ip_address(item) else {
                        return Ok(Value::Bool(false));
                    };
                    addresses.push(address);
                }
                addresses.sort();
                Value::from(addresses.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(";"))
            }
            "getClientVersion" => Value::from("1.0"),
            _ => return Err(format!("ReferenceError: {name} is not defined")),
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A host with a few names, one address, and a fixed time:
    /// Wednesday 2026-12-16 14:30:15 local, 13:30:15 GMT.
    pub struct Fixed;

    impl Host for Fixed {
        fn resolve(&self, name: &str) -> Vec<Ipv4Addr> {
            match name {
                "intranet.corp.example" => vec![Ipv4Addr::new(10, 1, 2, 3)],
                "dual.example" => vec![Ipv4Addr::new(192, 0, 2, 1), Ipv4Addr::new(192, 0, 2, 2)],
                _ => Vec::new(),
            }
        }

        fn my_addresses(&self) -> Vec<Ipv4Addr> {
            vec![Ipv4Addr::new(10, 0, 2, 15)]
        }

        fn now(&self, gmt: bool) -> Time {
            Time { year: 2026, month: 12, day: 16, weekday: 3, hour: if gmt { 13 } else { 14 }, minute: 30, second: 15 }
        }
    }

    fn call(name: &str, args: &[&str]) -> String {
        let args: Vec<Value> = args.iter().map(|a| a.parse::<f64>().map_or_else(|_| Value::from(*a), Value::Num)).collect();
        Helpers { host: &Fixed }.call(name, &args).unwrap().to_text()
    }

    #[test]
    fn host_name_tests() {
        assert_eq!(call("isPlainHostName", &["www"]), "true");
        assert_eq!(call("isPlainHostName", &["www.example.com"]), "false");
        assert_eq!(call("isPlainHostName", &["::1"]), "false", "an IPv6 address is not a plain name");
        assert_eq!(call("dnsDomainIs", &["www.example.com", ".example.com"]), "true");
        assert_eq!(call("dnsDomainIs", &["www", ".example.com"]), "false");
        assert_eq!(call("dnsDomainIs", &["badexample.com", "example.com"]), "true", "a suffix as it is, as the reference does");
        assert_eq!(call("dnsDomainIs", &["WWW.EXAMPLE.COM", ".example.com"]), "false", "case is compared");
        assert_eq!(call("localHostOrDomainIs", &["www.example.com", "www.example.com"]), "true");
        assert_eq!(call("localHostOrDomainIs", &["www", "www.example.com"]), "true");
        assert_eq!(call("localHostOrDomainIs", &["www.other.com", "www.example.com"]), "false");
        assert_eq!(call("localHostOrDomainIs", &["home.example.com", "www.example.com"]), "false");
        assert_eq!(call("dnsDomainLevels", &["www"]), "0");
        assert_eq!(call("dnsDomainLevels", &["www.example.com"]), "2");
    }

    #[test]
    fn shell_patterns_match_the_whole_text() {
        for (text, pattern, expected) in [
            ("http://home.example.com/people/index.html", "*/people/*", true),
            ("http://home.example.com/people/index.html", "*/peoplex/*", false),
            ("www.example.com", "*.example.com", true),
            ("example.com", "*.example.com", false),
            ("www.example.com", "www.example.???", true),
            ("www.example.co", "www.example.???", false),
            ("abc", "*", true),
            ("", "*", true),
            ("", "", true),
            ("a.b", "a?b", true),
            ("axb", "a.b", false),
            ("mississippi", "*sip*", true),
            ("mississippi", "m*iss*ppi", true),
            ("mississippi", "m*x*ppi", false),
            ("ABC", "abc", false),
        ] {
            assert_eq!(shell_match(text, pattern), expected, "{text} {pattern}");
        }
    }

    #[test]
    fn addresses_and_networks() {
        assert_eq!(call("isInNet", &["10.1.2.3", "10.0.0.0", "255.0.0.0"]), "true");
        assert_eq!(call("isInNet", &["11.1.2.3", "10.0.0.0", "255.0.0.0"]), "false");
        assert_eq!(call("isInNet", &["intranet.corp.example", "10.1.0.0", "255.255.0.0"]), "true", "a name is resolved first");
        assert_eq!(call("isInNet", &["nowhere.example", "0.0.0.0", "0.0.0.0"]), "false", "a name that does not resolve is in no network");
        assert_eq!(call("isInNet", &["10.1.2.3", "10.0.0", "255.0.0.0"]), "false", "a pattern not an address");
        assert_eq!(call("isInNet", &["10.1.2.3", "10.0.0.0", "255.0.0.256"]), "false");
        assert_eq!(call("isInNet", &["192.168.1.7", "192.168.1.0", "255.255.255.0"]), "true");
        assert_eq!(call("isInNet", &["anything", "0.0.0.0", "0.0.0.0"]), "false");
        assert_eq!(call("isResolvable", &["intranet.corp.example"]), "true");
        assert_eq!(call("isResolvable", &["nowhere.example"]), "false");
        assert_eq!(call("dnsResolve", &["intranet.corp.example"]), "10.1.2.3");
        assert_eq!(call("dnsResolve", &["nowhere.example"]), "null");
        assert_eq!(call("dnsResolve", &["192.0.2.9"]), "192.0.2.9");
        assert_eq!(call("myIpAddress", &[]), "10.0.2.15");
        assert_eq!(call("convert_addr", &["192.168.1.2"]), "-1062731518");
        assert_eq!(call("convert_addr", &["10.0.0.1"]), "167772161");
        assert_eq!(ip_address("1.2.3.04"), Some(Ipv4Addr::new(1, 2, 3, 4)));
        assert_eq!(ip_address("1.2.3.1234"), None);
        assert_eq!(ip_address("1.2.3"), None);
        assert_eq!(ip_address("1.2.3.-4"), None);
        // Microsoft's.
        assert_eq!(call("dnsResolveEx", &["dual.example"]), "192.0.2.1;192.0.2.2");
        assert_eq!(call("dnsResolveEx", &["nowhere.example"]), "");
        assert_eq!(call("isResolvableEx", &["dual.example"]), "true");
        assert_eq!(call("myIpAddressEx", &[]), "10.0.2.15");
        assert_eq!(call("isInNetEx", &["10.1.2.3", "10.0.0.0/8"]), "true");
        assert_eq!(call("isInNetEx", &["10.1.2.3", "10.1.2.0/30"]), "true");
        assert_eq!(call("isInNetEx", &["10.1.2.4", "10.1.2.0/30"]), "false");
        assert_eq!(call("isInNetEx", &["10.1.2.4", "0.0.0.0/0"]), "true");
        assert_eq!(call("isInNetEx", &["10.1.2.4", "10.0.0.0/33"]), "false");
        assert_eq!(call("sortIpAddressList", &["10.0.0.2;10.0.0.10;9.9.9.9"]), "9.9.9.9;10.0.0.2;10.0.0.10");
        assert_eq!(call("sortIpAddressList", &["10.0.0.2;bad"]), "false");
        assert_eq!(call("getClientVersion", &[]), "1.0");
    }

    #[test]
    fn day_date_and_time_ranges() {
        // Wednesday 2026-12-16, 14:30:15 local (13:30:15 GMT).
        for (args, expected) in [
            (&["WED"][..], true),
            (&["MON", "FRI"], true),
            (&["THU", "SAT"], false),
            (&["FRI", "WED"], true),
            (&["FRI", "TUE"], false),
            (&["SAT", "SUN", "GMT"], false),
            (&["wed"], false),
            (&["XYZ"], false),
        ] {
            assert_eq!(call("weekdayRange", args), expected.to_string(), "weekdayRange{args:?}");
        }
        for (args, expected) in [
            (&["16"][..], true),
            (&["15"], false),
            (&["DEC"], true),
            (&["2026"], true),
            (&["2025"], false),
            (&["1", "20"], true),
            (&["17", "31"], false),
            (&["NOV", "DEC"], true),
            (&["DEC", "FEB"], true),
            (&["FEB", "NOV"], false),
            (&["2020", "2030"], true),
            (&["1", "DEC", "31", "DEC"], true),
            (&["17", "DEC", "31", "DEC"], false),
            (&["DEC", "2026", "JAN", "2027"], true),
            (&["1", "JAN", "2026", "15", "DEC", "2026"], false),
            (&["1", "JAN", "2026", "16", "DEC", "2026"], true),
            (&["16", "GMT"], true),
        ] {
            assert_eq!(call("dateRange", args), expected.to_string(), "dateRange{args:?}");
        }
        for (args, expected) in [
            (&["14"][..], true),
            (&["13", "GMT"], true),
            (&["9", "17"], true),
            (&["15", "17"], false),
            (&["22", "6"], false), // two hours do not wrap around midnight
            (&["14", "0", "14", "30"], true),
            (&["14", "31", "15", "0"], false),
            (&["22", "0", "15", "0"], true), // four do
            (&["14", "30", "16", "14", "31", "0"], false),
            (&["14", "30", "15", "14", "30", "15"], true),
        ] {
            assert_eq!(call("timeRange", args), expected.to_string(), "timeRange{args:?}");
        }
        assert!(Helpers { host: &Fixed }.call("timeRange", &[Value::Num(1.0), Value::Num(2.0), Value::Num(3.0)]).is_err());
    }
}
