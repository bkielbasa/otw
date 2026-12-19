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
/// The longest an answer with a TTL of its own is kept (the DNS Client's
/// MaxCacheTtl and MaxNegativeCacheTtl).
pub const MAX_KEEP_SECS: i64 = 86400;
pub const MAX_KEEP_MISSING_SECS: i64 = 900;

/// What the name servers said of a name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Asked {
    pub addresses: Vec<Ipv4Addr>,
    /// How long the answer may be kept, when it said (DoH's records).
    pub ttl: Option<u32>,
    /// No answer at all (DoH required and not reached): nothing kept.
    pub failed: bool,
}

impl From<Vec<Ipv4Addr>> for Asked {
    fn from(addresses: Vec<Ipv4Addr>) -> Self {
        Asked { addresses, ..Asked::default() }
    }
}

/// The servers could not be asked: DoH required and not reached (#526).
/// Measured: DnsQuery fails with DNS_ERROR_RCODE_SERVER_FAILURE (9002),
/// getaddrinfo with WSATRY_AGAIN (11002), not "no such host".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerFailure;

/// How long a failure is remembered: a lookup call asks once without the
/// process's lock and again with it (`winsock`), which must not wait for
/// the DoH server twice.
pub const KEEP_FAILURE_SECS: i64 = 2;

/// A kept answer: the addresses (none: no such name), until when, and
/// whether it is a failure.
type Answers = BTreeMap<String, (Vec<Ipv4Addr>, i64, bool)>;

/// Answers: name to (addresses, until when, failed).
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
        let count = cache.values().filter(|(_, _, failed)| !failed).count();
        cache.clear();
        count
    })
}

/// Until when the answer for `name` is kept, if it is (tests).
#[cfg(any(test, feature = "testing"))]
pub fn kept_until(name: &str) -> Option<i64> {
    with_cache(|cache| cache.get(&name.to_ascii_lowercase()).map(|(_, until, _)| *until))
}

/// How many answers are kept now.
pub fn cached() -> usize {
    let now = crate::win32::clock::now_secs();
    with_cache(|cache| cache.values().filter(|(_, until, failed)| *until > now && !failed).count())
}

/// The host's resolver, or smoltcp's DNS socket on bare metal: plain DNS.
fn ask_plain(name: &str) -> Vec<Ipv4Addr> {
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

/// Ask the name servers for `name`: over DNS over HTTPS where they are
/// set to it (`doh`), else (or falling back) in plain text.
pub fn ask_servers(name: &str) -> Asked {
    ask_through(name, &super::doh::servers(), super::doh::transport(), &ask_plain)
}

/// `ask_servers` with the servers, the HTTPS client and the plain lookup
/// given.
pub fn ask_through(name: &str, servers: &[super::doh::Server], transport: Option<&dyn super::doh::Transport>, plain: &dyn Fn(&str) -> Vec<Ipv4Addr>) -> Asked {
    use super::doh::Decision;
    let mut notes = Vec::new();
    let decision = super::doh::ask(name, servers, transport, super::doh::TIMEOUT, &mut notes);
    if std::env::var_os("OTW_TRACE_NET").is_some() {
        for note in &notes {
            eprintln!("[dns] {name}: {note}");
        }
    }
    match decision {
        Decision::Plain | Decision::Fallback => plain(name).into(),
        Decision::Answered { addresses, ttl } => Asked { addresses, ttl: Some(ttl), failed: false },
        Decision::Failed => Asked { failed: true, ..Asked::default() },
    }
}

/// The addresses of `name`, asking `servers` for it when neither the
/// hosts file nor the cache has it.
pub fn resolve_with(name: &str, servers: &dyn Fn(&str) -> Vec<Ipv4Addr>) -> Vec<Ipv4Addr> {
    resolve_asking(name, &|name| servers(name).into())
}

/// `resolve_with`, the servers' answers saying how long they may be kept.
pub fn resolve_asking(name: &str, servers: &dyn Fn(&str) -> Asked) -> Vec<Ipv4Addr> {
    lookup_asking(name, servers).unwrap_or_default()
}

/// `resolve_asking`, a failure to ask told from an answer.
pub fn lookup_asking(name: &str, servers: &dyn Fn(&str) -> Asked) -> Result<Vec<Ipv4Addr>, ServerFailure> {
    let name = name.trim().trim_end_matches('.');
    if let Ok(address) = name.parse::<Ipv4Addr>() {
        return Ok(vec![address]);
    }
    if name.is_empty() {
        return Ok(Vec::new());
    }
    if name.eq_ignore_ascii_case("localhost") {
        return Ok(vec![Ipv4Addr::LOCALHOST]);
    }
    let found = super::hosts::lookup(&super::hosts::entries(), name);
    if !found.is_empty() {
        return Ok(found);
    }
    let key = name.to_ascii_lowercase();
    let now = crate::win32::clock::now_secs();
    if let Some((addresses, failed)) = with_cache(|cache| cache.get(&key).filter(|(_, until, _)| *until > now).map(|(addresses, _, failed)| (addresses.clone(), *failed))) {
        return if failed { Err(ServerFailure) } else { Ok(addresses) };
    }
    let mut asked = servers(name);
    if asked.addresses.is_empty() && !name.contains('.') {
        let suffix = super::dns_suffix();
        if !suffix.is_empty() {
            asked = servers(&format!("{name}.{suffix}"));
        }
    }
    if asked.failed {
        with_cache(|cache| cache.insert(key, (Vec::new(), now + KEEP_FAILURE_SECS, true)));
        return Err(ServerFailure);
    }
    let keep = match (asked.ttl, asked.addresses.is_empty()) {
        (Some(ttl), false) => (ttl as i64).min(MAX_KEEP_SECS),
        (Some(ttl), true) if ttl > 0 => (ttl as i64).min(MAX_KEEP_MISSING_SECS),
        (_, true) => KEEP_MISSING_SECS,
        (None, false) => KEEP_SECS,
    };
    if keep > 0 {
        with_cache(|cache| cache.insert(key, (asked.addresses.clone(), now + keep, false)));
    }
    Ok(asked.addresses)
}

/// The addresses of `name`.
pub fn resolve(name: &str) -> Vec<Ipv4Addr> {
    resolve_asking(name, &ask_servers)
}

/// The addresses of `name` (none: no such name), or why the name servers
/// gave no answer.
pub fn lookup(name: &str) -> Result<Vec<Ipv4Addr>, ServerFailure> {
    lookup_asking(name, &ask_servers)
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
    ask_servers(name).addresses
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
