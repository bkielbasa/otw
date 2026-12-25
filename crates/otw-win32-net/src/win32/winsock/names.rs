//! Name resolution: protocols, services, hosts (gethostbyname,
//! getaddrinfo) and the structures WinSock writes of them (#1560: moved
//! out of `winsock.rs`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn protocol_number(name: &[u8]) -> Option<u16> {
    let name = std::str::from_utf8(name).ok()?;
    Some(match name.to_ascii_lowercase().as_str() {
        "ip" => 0,
        "icmp" => 1,
        "tcp" => 6,
        "udp" => 17,
        "ipv6" => 41,
        _ => return None,
    })
}

pub(super) fn protocol_name(number: u16) -> Option<&'static str> {
    Some(match number {
        0 => "ip",
        1 => "icmp",
        6 => "tcp",
        17 => "udp",
        41 => "ipv6",
        _ => return None,
    })
}

pub(crate) fn service_port(name: &[u8], protocol: &[u8]) -> Option<(u16, &'static str)> {
    let name = std::str::from_utf8(name).ok()?.to_ascii_lowercase();
    let protocol = std::str::from_utf8(protocol).ok()?.to_ascii_lowercase();
    let (port, canonical) = match name.as_str() {
        "http" | "www" => (80, "tcp"),
        "https" => (443, "tcp"),
        "ftp" => (21, "tcp"),
        "telnet" => (23, "tcp"),
        "smtp" => (25, "tcp"),
        "domain" => (53, "udp"),
        "gopher" => (70, "tcp"),
        "pop3" => (110, "tcp"),
        "nntp" => (119, "tcp"),
        _ => return None,
    };
    if !protocol.is_empty() && protocol != canonical {
        return None;
    }
    Some((port, canonical))
}

pub(crate) fn service_name(port: u16, protocol: &[u8]) -> Option<(&'static str, &'static str)> {
    let protocol = std::str::from_utf8(protocol).ok()?.to_ascii_lowercase();
    let (name, canonical) = match port {
        21 => ("ftp", "tcp"),
        23 => ("telnet", "tcp"),
        25 => ("smtp", "tcp"),
        53 => ("domain", "udp"),
        70 => ("gopher", "tcp"),
        80 => ("http", "tcp"),
        110 => ("pop3", "tcp"),
        119 => ("nntp", "tcp"),
        443 => ("https", "tcp"),
        _ => return None,
    };
    if !protocol.is_empty() && protocol != canonical {
        return None;
    }
    Some((name, canonical))
}

pub(super) fn write_protoent(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    name: &str,
    number: u16,
) -> Option<u32> {
    let size = memory.ptr_size();
    let name_va = shared.bump_alloc((name.len() + 1) as u32);
    let aliases_va = shared.bump_alloc(size);
    let entry_va = shared.bump_alloc(3 * size);
    memory.write_bytes(name_va, format!("{name}\0").as_bytes())?;
    memory.write_ptr(aliases_va, 0)?;
    memory.write_ptr(entry_va, name_va as u64)?;
    memory.write_ptr(entry_va.wrapping_add(size), aliases_va as u64)?;
    memory.write_bytes(entry_va.wrapping_add(2 * size), &number.to_le_bytes())?;
    Some(entry_va)
}

pub(super) fn write_servent(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    name: &str,
    port: u16,
    protocol: &str,
) -> Option<u32> {
    let size = memory.ptr_size();
    let name_va = shared.bump_alloc((name.len() + 1) as u32);
    let aliases_va = shared.bump_alloc(size);
    let protocol_va = shared.bump_alloc((protocol.len() + 1) as u32);
    let entry_va = shared.bump_alloc(4 * size);
    memory.write_bytes(name_va, format!("{name}\0").as_bytes())?;
    memory.write_ptr(aliases_va, 0)?;
    memory.write_bytes(protocol_va, format!("{protocol}\0").as_bytes())?;
    memory.write_ptr(entry_va, name_va as u64)?;
    memory.write_ptr(entry_va.wrapping_add(size), aliases_va as u64)?;
    // s_port in network byte order; in a 64-bit process s_proto comes
    // before it.
    if size == 8 {
        memory.write_ptr(entry_va + 16, protocol_va as u64)?;
        memory.write_bytes(entry_va + 24, &port.to_be_bytes())?;
    } else {
        memory.write_bytes(entry_va.wrapping_add(8), &port.to_be_bytes())?;
        memory.write_u32(entry_va.wrapping_add(12), protocol_va)?;
    }
    Some(entry_va)
}

pub(super) fn write_hostent_into_buffer(
    memory: &mut dyn GuestMemory,
    buffer: u32,
    capacity: usize,
    name: &str,
    addresses: &[Ipv4Addr],
) -> Option<()> {
    if buffer == 0 || addresses.is_empty() {
        return None;
    }
    let align4 = |value: usize| (value + 3) & !3;
    let name_off = 16;
    let aliases_off = align4(name_off + name.len() + 1);
    let address_list_off = aliases_off + 4;
    let address_data_off = address_list_off + (addresses.len() + 1) * 4;
    let total = address_data_off + addresses.len() * 4;
    if total > capacity {
        return None;
    }

    let hostent = buffer;
    memory.write_u32(hostent, buffer.wrapping_add(name_off as u32))?;
    memory.write_u32(
        hostent.wrapping_add(4),
        buffer.wrapping_add(aliases_off as u32),
    )?;
    memory.write_bytes(hostent.wrapping_add(8), &AF_INET.to_le_bytes())?;
    memory.write_bytes(hostent.wrapping_add(10), &4u16.to_le_bytes())?;
    memory.write_u32(
        hostent.wrapping_add(12),
        buffer.wrapping_add(address_list_off as u32),
    )?;

    memory.write_bytes(
        buffer.wrapping_add(name_off as u32),
        format!("{name}\0").as_bytes(),
    )?;
    memory.write_u32(buffer.wrapping_add(aliases_off as u32), 0)?;
    for (index, address) in addresses.iter().enumerate() {
        let entry_va = buffer.wrapping_add((address_data_off + index * 4) as u32);
        memory.write_bytes(entry_va, &address.octets())?;
        memory.write_u32(
            buffer.wrapping_add((address_list_off + index * 4) as u32),
            entry_va,
        )?;
    }
    memory.write_u32(
        buffer.wrapping_add((address_list_off + addresses.len() * 4) as u32),
        0,
    )?;
    Some(())
}


/// The host name a lookup call asks for (None: not a lookup, or none).
pub(super) fn looked_up(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<String> {
    // (The names whole: a 64-bit program's may be above 4 GiB, #2055.)
    let host = match name {
        "gethostbyname" => ansi_name(memory, crate::win32::x64::whole_arg(ctx, args, 0)),
        "getaddrinfo" if args[0] != 0 => ansi_name(memory, crate::win32::x64::whole_arg(ctx, args, 0)),
        // (GetAddrInfoEx's name whole: a 64-bit program's may be above
        // 4 GiB, #2024.)
        "GetAddrInfoExA" if args[0] != 0 => {
            let mut bytes = crate::win32::read_cstr_at(memory, crate::win32::x64::whole_arg(ctx, args, 0));
            bytes.truncate(256);
            String::from_utf8_lossy(&bytes).into_owned()
        }
        "GetAddrInfoW" if args[0] != 0 => String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, crate::win32::x64::whole_arg(ctx, args, 0))),
        "GetAddrInfoExW" if args[0] != 0 => String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, crate::win32::x64::whole_arg(ctx, args, 0))),
        "WSAAsyncGetHostByName" => ansi_name(memory, crate::win32::x64::whole_arg(ctx, args, 2)),
        _ => return None,
    };
    (!host.is_empty()).then_some(host)
}

/// The host name (at most 256 bytes) at `at`, whole.
pub(super) fn ansi_name(memory: &mut dyn GuestMemory, at: u64) -> String {
    let mut bytes = crate::win32::read_cstr_at(memory, at);
    bytes.truncate(256);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// What a lookup call's name was found to be, asked without the
/// process's lock before the call and handed to it: the call does not ask
/// again with the lock, also when the answer was not kept (a TTL of 0,
/// #1735).
pub(crate) struct Looked {
    host: String,
    answer: Result<Vec<Ipv4Addr>, crate::win32::netcfg::resolver::ServerFailure>,
}

impl Looked {
    /// Ask for `host` without the process's lock.
    pub(super) fn ask(ctx: &ApiContext, host: String) -> Self {
        let asked = host.clone();
        let answer = crate::win32::slow::blocking(ctx, move || lookup_host(&asked));
        Looked { host, answer }
    }
}

/// `name`'s answer: the one handed to the call when it is for `name`,
/// else asked now.
pub(crate) fn lookup_handed(looked: Option<&Looked>, name: &str) -> Result<Vec<Ipv4Addr>, crate::win32::netcfg::resolver::ServerFailure> {
    match looked {
        Some(looked) if looked.host == name => looked.answer.clone(),
        _ => lookup_host(name),
    }
}

/// `lookup_handed`, a failure to ask as no addresses.
pub(super) fn resolve_handed(looked: Option<&Looked>, name: &str) -> Vec<Ipv4Addr> {
    lookup_handed(looked, name).unwrap_or_default()
}

/// A name's addresses (the hosts file, the DNS cache, the name servers),
/// or that the name servers could not be asked.
pub(crate) fn lookup_host(name: &str) -> Result<Vec<Ipv4Addr>, crate::win32::netcfg::resolver::ServerFailure> {
    #[cfg(test)]
    if let Some(servers) = TEST_SERVERS.with(|servers| servers.borrow().clone()) {
        return crate::win32::netcfg::resolver::lookup_asking(name, &*servers);
    }
    crate::win32::netcfg::resolver::lookup(name)
}

#[cfg(test)]
type TestServers = std::rc::Rc<dyn Fn(&str) -> crate::win32::netcfg::resolver::Asked>;

#[cfg(test)]
thread_local! {
    /// The name servers a unit test's lookups ask (this thread only).
    static TEST_SERVERS: std::cell::RefCell<Option<TestServers>> = const { std::cell::RefCell::new(None) };
}

/// Let this thread's lookups ask `servers` (None: the real ones).
#[cfg(test)]
pub(super) fn set_test_servers(servers: Option<TestServers>) {
    TEST_SERVERS.with(|slot| *slot.borrow_mut() = servers);
}

/// A getaddrinfo service as a port: none, a number, or a service name.
pub(super) fn addrinfo_port(service: &str) -> Option<u16> {
    if service.is_empty() {
        return Some(0);
    }
    service.parse().ok().or_else(|| service_port(service.as_bytes(), b"tcp").map(|(port, _)| port))
}

/// A chain of ADDRINFO, one for each address, each with its sockaddr_in
/// in the same block (ai_flags, family, socktype, protocol, addrlen,
/// canonname, addr, next: 32 bytes, 48 in a 64-bit process).
pub(super) fn build_addrinfo(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    addresses: &[Ipv4Addr],
    port: u16,
    socktype: u32,
    protocol: u32,
) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let (info_size, addrlen_at, addr_at, next_at) = if x64 { (48, 16, 32, 40) } else { (32, 16, 24, 28) };
    let mut next = 0u32;
    for address in addresses.iter().rev() {
        let Some(block) = shared.heap.alloc(info_size + 16) else { break };
        let mut info = vec![0u8; (info_size + 16) as usize];
        info[4..8].copy_from_slice(&(AF_INET as u32).to_le_bytes());
        info[8..12].copy_from_slice(&socktype.to_le_bytes());
        info[12..16].copy_from_slice(&protocol.to_le_bytes());
        info[addrlen_at..addrlen_at + 4].copy_from_slice(&16u32.to_le_bytes());
        let sockaddr = block + info_size;
        info[addr_at..addr_at + 4].copy_from_slice(&sockaddr.to_le_bytes());
        info[next_at..next_at + 4].copy_from_slice(&next.to_le_bytes());
        let at = info_size as usize;
        info[at..at + 2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
        info[at + 2..at + 4].copy_from_slice(&port.to_be_bytes());
        info[at + 4..at + 8].copy_from_slice(&address.octets());
        let _ = memory.write_bytes(block, &info);
        next = block;
    }
    next
}

pub(super) fn build_hostent(
    shared: &mut SharedState,
    memory: &mut dyn GuestMemory,
    name: &str,
    addresses: &[Ipv4Addr],
) -> Option<u32> {
    if addresses.is_empty() {
        return None;
    }
    // hostent: name, aliases, address type and length, address list —
    // pointers of the process's size (the list after 8 bytes of padding in
    // a 64-bit one).
    let size = memory.ptr_size();
    let (name_va, list_va, address_va, hostent_va, aliases_va) = (
        shared.bump_alloc((name.len() + 1) as u32),
        shared.bump_alloc((addresses.len() as u32 + 1) * size),
        shared.bump_alloc((addresses.len() * 4) as u32),
        shared.bump_alloc(4 * size),
        shared.bump_alloc(size),
    );
    memory.write_bytes(name_va, format!("{name}\0").as_bytes())?;
    // No aliases: an empty list, never a null pointer (WinINet walks it).
    memory.write_ptr(aliases_va, 0)?;
    for (index, address) in addresses.iter().enumerate() {
        let entry = address_va.wrapping_add(index as u32 * 4);
        memory.write_bytes(entry, &address.octets())?;
        memory.write_ptr(list_va.wrapping_add(index as u32 * size), entry as u64)?;
    }
    memory.write_ptr(list_va.wrapping_add(addresses.len() as u32 * size), 0)?;
    memory.write_ptr(hostent_va, name_va as u64)?;
    memory.write_ptr(hostent_va + size, aliases_va as u64)?;
    memory.write_bytes(hostent_va + 2 * size, &AF_INET.to_le_bytes())?;
    memory.write_bytes(hostent_va + 2 * size + 2, &4u16.to_le_bytes())?;
    memory.write_ptr(hostent_va + if size == 8 { 24 } else { 12 }, list_va as u64)?;
    Some(hostent_va)
}

pub(super) fn parse_ipv4(text: &[u8]) -> Option<Ipv4Addr> {
    let text = std::str::from_utf8(text).ok()?;
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (index, part) in parts.iter().enumerate() {
        octets[index] = part.parse().ok()?;
    }
    Some(Ipv4Addr::from(octets))
}

pub(super) fn bounded_length(length: u32) -> usize {
    (length as usize).min(16 * 1024 * 1024)
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
