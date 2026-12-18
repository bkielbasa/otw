//! Names to addresses, as the DNS Client service answers programs: the
//! `hosts` file first, then what was asked lately (kept a few minutes;
//! "Flush DNS cache" forgets it), then the name servers, with the DNS
//! suffix tried for a name without dots.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr, ToSocketAddrs};

/// How long an answer is kept (seconds), and a name that has none.
pub const KEEP_SECS: i64 = 300;
pub const KEEP_MISSING_SECS: i64 = 15;

type Answers = BTreeMap<String, (Vec<Ipv4Addr>, i64)>;

/// Answers: name to (addresses, until when).
static CACHE: std::sync::Mutex<Answers> = std::sync::Mutex::new(BTreeMap::new());
#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// A unit test's own answers (this thread only): another test's flush
    /// (the internet check's, on a change of network) does not empty them.
    static TEST_CACHE: std::cell::RefCell<Answers> = const { std::cell::RefCell::new(BTreeMap::new()) };
}

fn with_cache<R>(f: impl FnOnce(&mut Answers) -> R) -> R {
    #[cfg(any(test, feature = "testing"))]
    if crate::unit_tests() {
        return TEST_CACHE.with(|cache| f(&mut cache.borrow_mut()));
    }
    f(&mut CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// Forget every answer kept (`ipconfig /flushdns`); how many there were.
pub fn flush() -> usize {
    with_cache(|cache| {
        let count = cache.len();
        cache.clear();
        count
    })
}

/// How many answers are kept now.
pub fn cached() -> usize {
    let now = crate::win32::clock::now_secs();
    with_cache(|cache| cache.values().filter(|(_, until)| *until > now).count())
}

fn ask_servers(name: &str) -> Vec<Ipv4Addr> {
    let mut addresses = Vec::new();
    if let Ok(entries) = (name, 0u16).to_socket_addrs() {
        for entry in entries {
            if let SocketAddr::V4(address) = entry {
                if !addresses.contains(address.ip()) {
                    addresses.push(*address.ip());
                }
            }
        }
    }
    addresses
}

/// The addresses of `name`, asking `servers` for it when neither the
/// hosts file nor the cache has it.
pub fn resolve_with(name: &str, servers: &dyn Fn(&str) -> Vec<Ipv4Addr>) -> Vec<Ipv4Addr> {
    let name = name.trim().trim_end_matches('.');
    if let Ok(address) = name.parse::<Ipv4Addr>() {
        return vec![address];
    }
    if name.is_empty() {
        return Vec::new();
    }
    if name.eq_ignore_ascii_case("localhost") {
        return vec![Ipv4Addr::LOCALHOST];
    }
    let found = super::hosts::lookup(&super::hosts::entries(), name);
    if !found.is_empty() {
        return found;
    }
    let key = name.to_ascii_lowercase();
    let now = crate::win32::clock::now_secs();
    if let Some(addresses) = with_cache(|cache| cache.get(&key).filter(|(_, until)| *until > now).map(|(addresses, _)| addresses.clone())) {
        return addresses;
    }
    let mut addresses = servers(name);
    if addresses.is_empty() && !name.contains('.') {
        let suffix = super::dns_suffix();
        if !suffix.is_empty() {
            addresses = servers(&format!("{name}.{suffix}"));
        }
    }
    let keep = if addresses.is_empty() { KEEP_MISSING_SECS } else { KEEP_SECS };
    with_cache(|cache| cache.insert(key, (addresses.clone(), now + keep)));
    addresses
}

/// The addresses of `name`.
pub fn resolve(name: &str) -> Vec<Ipv4Addr> {
    resolve_with(name, &ask_servers)
}

/// The addresses of `name` from the hosts file or, without the cache,
/// from the name servers (the connectivity check's DNS probe, which must
/// hear what the network says now: `ncsi`).
pub fn resolve_fresh(name: &str) -> Vec<Ipv4Addr> {
    let name = name.trim().trim_end_matches('.');
    if let Ok(address) = name.parse::<Ipv4Addr>() {
        return vec![address];
    }
    let found = super::hosts::lookup(&super::hosts::entries(), name);
    if !found.is_empty() {
        return found;
    }
    ask_servers(name)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use std::cell::Cell;

    #[test]
    fn the_hosts_file_comes_first_then_the_cache_then_the_servers() {
        let drive = super::super::tests::Drive::new("resolve");
        let etc = drive.0.join("WINDOWS").join("System32").join("drivers").join("etc");
        std::fs::create_dir_all(&etc).unwrap();
        std::fs::write(etc.join("hosts"), "10.9.8.7 resolver-test-intranet\n").unwrap();
        super::super::hosts::forget();
        let asked = Cell::new(0);
        let servers = |name: &str| {
            asked.set(asked.get() + 1);
            if name == "resolver-test.example" { vec![Ipv4Addr::new(93, 184, 216, 34)] } else { vec![] }
        };
        assert_eq!(resolve_with("RESOLVER-TEST-INTRANET", &servers), vec![Ipv4Addr::new(10, 9, 8, 7)]);
        assert_eq!(asked.get(), 0, "the hosts file answered");
        assert_eq!(resolve_with("192.0.2.1", &servers), vec![Ipv4Addr::new(192, 0, 2, 1)]);
        assert_eq!(resolve_with("resolver-test.example", &servers), vec![Ipv4Addr::new(93, 184, 216, 34)]);
        assert_eq!(resolve_with("resolver-test.example.", &servers), vec![Ipv4Addr::new(93, 184, 216, 34)]);
        assert_eq!(asked.get(), 1, "the second time from the cache");
        assert!(cached() >= 1);
        // A name nobody knows is remembered too, for a moment.
        assert!(resolve_with("resolver-test-missing.example", &servers).is_empty());
        assert!(resolve_with("resolver-test-missing.example", &servers).is_empty());
        assert_eq!(asked.get(), 2);
        // Flushed: the servers are asked again.
        assert!(flush() >= 2);
        resolve_with("resolver-test.example", &servers);
        assert_eq!(asked.get(), 3);
    }

    #[test]
    fn a_short_name_gets_the_suffix() {
        let _drive = super::super::tests::Drive::new("suffix");
        crate::win32::registry::set(super::super::TCPIP, "Domain", 1, b"corp.test");
        let servers = |name: &str| if name == "suffixtest-wiki.corp.test" { vec![Ipv4Addr::new(10, 0, 0, 80)] } else { vec![] };
        assert_eq!(resolve_with("suffixtest-wiki", &servers), vec![Ipv4Addr::new(10, 0, 0, 80)]);
        assert!(resolve_with("suffixtest-wiki.other", &servers).is_empty(), "a name with dots is asked as it is");
    }
}
