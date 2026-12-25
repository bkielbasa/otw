#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use std::{net::TcpListener, thread};

use super::*;

#[test]
fn a_name_is_looked_up_without_the_lock() {
    // gethostbyname waited for the name servers with the lock held:
    // Firefox's threads waited up to 400 ms behind it (#90). (From
    // the core's `slow`, whose test it was until WinSock left the
    // core, #405.)
    let ctx = ApiContext::default();
    const PATH: u32 = 0x1000;
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    memory.write_bytes(PATH, b"192.0.2.7\0");
    let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "gethostbyname");
    let hostent = dispatch(&ctx, &mut memory, &ImportName::ByName("gethostbyname".into()), &[PATH]).unwrap().value;
    assert_eq!(crate::win32::slow::take_released(), [true]);
    assert_ne!(hostent, 0);
    // hostent: name, aliases, type 2 (AF_INET) and length 4, list.
    assert_eq!(memory.read_u32(hostent + 8), Some(0x0004_0002));
    let list = memory.read_u32(hostent + 12).unwrap();
    let first = memory.read_u32(list).unwrap();
    assert_eq!(memory.read_bytes(first, 4).unwrap(), [192, 0, 2, 7]);
    // Not a lookup: nothing done without the lock.
    dispatch(&ctx, &mut memory, &ImportName::ByName("WSAGetLastError".into()), &[]);
    assert!(crate::win32::slow::take_released().is_empty());
}

/// A socket binds to a completion port, to a new one too, and not to
/// what is no port, as `eof1191.c bind1247` saw on Windows (#1247):
/// the core refuses the handles no one owns, and asks this leaf.
#[test]
fn a_socket_binds_to_a_completion_port_as_on_windows() {
    use crate::win32::nt6::testing::{call32, x86};
    const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/eof1191-bind-windows.txt");
    let windows = |what: &str| {
        let line = WINDOWS.lines().filter_map(|line| line.strip_prefix("bind  ")).find(|line| line.get(..44).map(str::trim_end) == Some(what)).unwrap();
        line[44..].trim().to_string()
    };
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "ws2_32.dll", "WSAStartup", &[0x0202, 0x500]), 0);
    let port = call32(&ctx, &mut m, "KERNEL32.dll", "CreateIoCompletionPort", &[u32::MAX, 0, 0, 1]) as u32;
    let event = call32(&ctx, &mut m, "KERNEL32.dll", "CreateEventA", &[0, 1, 0, 0]) as u32;
    let mut bind = |what: &str, kind: u32, to: u32| {
        let s = call32(&ctx, &mut m, "ws2_32.dll", "socket", &[2, kind, 0]) as u32;
        assert_ne!(s, INVALID_SOCKET);
        let got = call32(&ctx, &mut m, "KERNEL32.dll", "CreateIoCompletionPort", &[s, to, 0x1238, 0]) as u32;
        let ours = match got {
            0 => format!("err {}", ctx.shared.borrow().last_error),
            _ if to == 0 => "ok, a new port".into(),
            _ if got == to => "ok, the port".into(),
            _ => "ok, another handle".into(),
        };
        assert_eq!(ours, windows(what), "{what}");
        call32(&ctx, &mut m, "ws2_32.dll", "closesocket", &[s]);
    };
    bind("a socket (socket())", 1, port);
    bind("a UDP socket (WSA_FLAG_OVERLAPPED)", 2, port);
    bind("a socket, to an event", 1, event);
    bind("a socket, no port", 1, 0);
}

#[test]
fn the_network_reaches_it_through_the_dll_registry() {
    // WinSock and the network functions register with the core
    // (#401): WSOCK32 by name and by ordinal (served last, as before),
    // `nt6`'s WinINet, WinHTTP, IP Helper and URLMON functions for
    // 32-bit programs; the sockets in the leaf's state, gone with the
    // program.
    use crate::win32::nt6::testing::{call32, x86};
    let (ctx, mut m) = x86();
    assert_eq!(crate::win32::arg_count("WSOCK32.dll", &ImportName::Ordinal(115)), Some(2));
    assert_eq!(crate::win32::arg_count("ws2_32.dll", &ImportName::ByName("WSAGetLastError".into())), Some(0));
    assert_eq!(call32(&ctx, &mut m, "WSOCK32.dll", "WSAStartup", &[0x0101, 0x500]), 0);
    assert_ne!(call32(&ctx, &mut m, "WSOCK32.dll", "socket", &[2, 1, 0]) as u32, INVALID_SOCKET, "a socket's handle");
    assert_eq!(ctx.shared.borrow().ext.find::<WinSockState>().map(|state| state.sockets.len()), Some(1));
    ctx.shared.borrow_mut().reset_for_process();
    assert_eq!(ctx.shared.borrow().ext.find::<WinSockState>().map(|state| state.sockets.len()), Some(0));
    // A thread in no `select`: not the leaf's.
    assert_eq!(crate::win32::dlls::registry::wait_ready(&mut ctx.shared.borrow_mut(), 1), None);
    for name in ["InternetOpenW", "WinHttpGetIEProxyConfigForCurrentUser", "CoInternetSetFeatureEnabled"] {
        assert!(crate::win32::dlls::registry::nt6_arg_count(name).is_some(), "{name}");
    }
    assert!(crate::win32::dlls::registry::nt6_for_32_bit("InternetOpenW"));
    assert!(!crate::win32::dlls::registry::nt6_for_32_bit("GetTickCount"));
    // FEATURE_ZONE_ELEVATION, on the process: kept in the leaf's state.
    assert_eq!(call32(&ctx, &mut m, "urlmon.dll", "CoInternetSetFeatureEnabled", &[1, 2, 1]), 0);
    assert_eq!(call32(&ctx, &mut m, "urlmon.dll", "CoInternetIsFeatureEnabled", &[1, 2]), 0);
}

#[derive(Default)]
pub(super) struct TestMemory(HashMap<u32, u8>);

impl GuestMemory for TestMemory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some(
            (0..len)
                .map(|offset| {
                    self.0
                        .get(&va.wrapping_add(offset as u32))
                        .copied()
                        .unwrap_or(0)
                })
                .collect(),
        )
    }

    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (offset, byte) in bytes.iter().enumerate() {
            self.0.insert(va.wrapping_add(offset as u32), *byte);
        }
        Some(())
    }

    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
}

pub(super) fn invoke(ctx: &ApiContext, memory: &mut TestMemory, name: &str, args: &[u32]) -> ApiOutcome {
    dispatch(ctx, memory, &ImportName::ByName(name.to_owned()), args)
        .expect("winsock import should be handled")
}

fn call(name: &str, args: &[u32], memory: &mut TestMemory) -> (ApiOutcome, u32) {
    let ctx = ApiContext::default();
    let outcome = dispatch(&ctx, memory, &ImportName::ByName(name.to_owned()), args)
        .expect("winsock import should be handled");
    let error = ctx.shared.borrow().ext.get::<WinSockState>().last_error;
    (outcome, error)
}

fn cstr(memory: &mut TestMemory, va: u32) -> String {
    let bytes = read_cstr_limited(memory, u64::from(va), 64);
    String::from_utf8(bytes).expect("guest string must be ASCII")
}

/// Whether the host environment permits outbound loopback sockets (macOS
/// Seatbelt with network access disabled denies `connect`/`send_to` with
/// `PermissionDenied` even on `127.0.0.1`, which would leave blocking
/// `accept` tests waiting forever).
pub(super) fn outbound_sockets_permitted() -> bool {
    let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
        return false;
    };
    let Ok(addr) = listener.local_addr() else {
        return false;
    };
    !matches!(std::net::TcpStream::connect(addr), Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied)
}

#[test]
fn getaddrinfo_gives_ipv4_addresses() {
    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    let _ = memory.write_bytes(0x1000, b"127.0.0.1\0");
    let _ = memory.write_bytes(0x1100, b"https\0");
    // hints: flags, AF_INET, SOCK_STREAM, IPPROTO_TCP.
    for (i, value) in [0u32, 2, 1, 6].into_iter().enumerate() {
        let _ = memory.write_u32(0x1200 + 4 * i as u32, value);
    }
    let outcome = dispatch(&ctx, &mut memory, &ImportName::ByName("getaddrinfo".into()), &[0x1000, 0x1100, 0x1200, 0x1300]).unwrap();
    assert_eq!(outcome.value, 0);
    let info = memory.read_u32(0x1300).unwrap();
    assert_ne!(info, 0);
    assert_eq!(memory.read_u32(info + 4), Some(2)); // AF_INET
    assert_eq!(memory.read_u32(info + 8), Some(1)); // SOCK_STREAM
    assert_eq!(memory.read_u32(info + 16), Some(16)); // ai_addrlen
    assert_eq!(memory.read_u32(info + 28), Some(0)); // the only one
    let addr = memory.read_u32(info + 24).unwrap();
    assert_eq!(memory.read_bytes(addr, 8), Some(vec![2, 0, 1, 187, 127, 0, 0, 1]));
    let freed = dispatch(&ctx, &mut memory, &ImportName::ByName("freeaddrinfo".into()), &[info]).unwrap();
    assert_eq!(freed.value, 0);
    // Sockets as Rust's std makes them.
    dispatch(&ctx, &mut memory, &ImportName::ByName("WSAStartup".into()), &[0x0202, 0x1400]).unwrap();
    let socket = dispatch(&ctx, &mut memory, &ImportName::ByName("WSASocketW".into()), &[2, 1, 0, 0, 0, 0x81]).unwrap();
    assert!(ctx.shared.borrow().ext.get::<WinSockState>().sockets.contains_key(&socket.value));
    // An unknown service.
    let _ = memory.write_bytes(0x1100, b"no-such-service\0");
    let outcome = dispatch(&ctx, &mut memory, &ImportName::ByName("getaddrinfo".into()), &[0x1000, 0x1100, 0x1200, 0x1300]).unwrap();
    assert_eq!(outcome.value, WSATYPE_NOT_FOUND);
}

#[test]
fn select_without_sockets_fails_at_once() {
    // (nfds, read, write, except, timeout): no sets, then empty ones,
    // with a timeout of a minute or none.
    let mut memory = TestMemory::default();
    memory.write_u32(0x1000, 0).unwrap();
    memory.write_u32(0x1100, 0).unwrap();
    memory.write_u32(0x1200, 60).unwrap();
    for args in [[0, 0, 0, 0, 0x1200], [0, 0x1000, 0, 0x1100, 0x1200], [0, 0x1000, 0x1100, 0, 0]] {
        let (outcome, error) = call("select", &args, &mut memory);
        assert_eq!((outcome.value, error), (SOCKET_ERROR, WSAEINVAL), "{args:x?}");
    }
}

#[test]
fn startup_writes_wsadata_and_byteswap_helpers_work() {
    let mut memory = TestMemory::default();
    let (outcome, error) = call("WSAStartup", &[0x0101, 0x1000], &mut memory);
    assert_eq!(outcome.value, 0);
    assert_eq!(error, 0);
    assert_eq!(memory.read_bytes(0x1000, 2), Some(vec![1, 1]));
    assert_eq!(memory.read_bytes(0x1002, 2), Some(vec![1, 1]));

    // Winsock 2 asked for (as Rust's std asks): 2.2.
    let (outcome, _) = call("WSAStartup", &[0x0202, 0x1000], &mut memory);
    assert_eq!(outcome.value, 0);
    assert_eq!(memory.read_bytes(0x1000, 4), Some(vec![2, 2, 2, 2]));
    let (outcome, _) = call("WSAStartup", &[0x0303, 0x1000], &mut memory);
    assert_eq!(outcome.value, 0);
    assert_eq!(memory.read_bytes(0x1000, 2), Some(vec![2, 2]));
    let (outcome, _) = call("WSAStartup", &[0, 0x1000], &mut memory);
    assert_eq!(outcome.value, WSAVERNOTSUPPORTED);

    let (outcome, _) = call("htonl", &[0x0102_0304], &mut memory);
    assert_eq!(outcome.value, 0x0403_0201);
    let (outcome, _) = call("htons", &[0x0102], &mut memory);
    assert_eq!(outcome.value, 0x0201);
}

#[test]
fn wsasend_and_wsarecv_move_buffers() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 16];
        let mut got = 0;
        while got < 8 {
            got += stream.read(&mut buffer[got..]).unwrap();
        }
        stream.write_all(&buffer[..got]).unwrap();
    });
    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    invoke(&ctx, &mut memory, "WSAStartup", &[0x0202, 0x1000]);
    let address = [2, 0, (port >> 8) as u8, port as u8, 127, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0];
    memory.write_bytes(0x2000, &address);
    let socket = invoke(&ctx, &mut memory, "WSASocketW", &[2, 1, 0, 0, 0, 0x81]).value;
    assert_eq!(invoke(&ctx, &mut memory, "connect", &[socket, 0x2000, 16]).value, 0);
    // Two WSABUFs (32-bit layout: length, pointer).
    memory.write_bytes(0x3000, b"pingpong");
    for (at, value) in [(0x4000, 4), (0x4004, 0x3000), (0x4008, 4), (0x400C, 0x3004)] {
        memory.write_u32(at, value);
    }
    assert_eq!(invoke(&ctx, &mut memory, "WSASend", &[socket, 0x4000, 2, 0x4100, 0, 0, 0]).value, 0);
    assert_eq!(memory.read_u32(0x4100), Some(8));
    memory.write_u32(0x4200, 16);
    memory.write_u32(0x4204, 0x5000);
    let mut got = Vec::new();
    while got.len() < 8 {
        assert_eq!(invoke(&ctx, &mut memory, "WSARecv", &[socket, 0x4200, 1, 0x4300, 0x4304, 0, 0]).value, 0);
        let n = memory.read_u32(0x4300).unwrap() as usize;
        assert!(n > 0);
        got.extend(memory.read_bytes(0x5000, n).unwrap());
    }
    assert_eq!(got, b"pingpong");
    server.join().unwrap();
}

#[test]
fn loopback_connect_send_recv_round_trip() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = [0u8; 16];
        let length = stream.read(&mut buffer).unwrap();
        stream.write_all(&buffer[..length]).unwrap();
    });

    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    assert_eq!(
        invoke(&ctx, &mut memory, "WSAStartup", &[0x0101, 0x1000]).value,
        0
    );

    // sockaddr_in for 127.0.0.1:<port>
    memory.write_bytes(
        0x2000,
        &[
            2,
            0,
            (port >> 8) as u8,
            port as u8,
            127,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    let socket = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_ne!(socket, INVALID_SOCKET);
    assert_eq!(
        invoke(&ctx, &mut memory, "connect", &[socket, 0x2000, 16]).value,
        0
    );
    memory.write_bytes(0x3000, b"ping");
    assert_eq!(
        invoke(&ctx, &mut memory, "send", &[socket, 0x3000, 4, 0]).value,
        4
    );
    assert_eq!(
        invoke(&ctx, &mut memory, "recv", &[socket, 0x4000, 16, 0]).value,
        4
    );
    assert_eq!(memory.read_bytes(0x4000, 4), Some(b"ping".to_vec()));

    assert_eq!(
        invoke(&ctx, &mut memory, "getpeername", &[socket, 0x5000, 0x5010]).value,
        0
    );
    let length = memory.read_u32(0x5010).unwrap();
    assert_eq!(length, 16);
    assert_eq!(memory.read_bytes(0x5004, 4), Some(vec![127, 0, 0, 1]));
    assert_eq!(
        invoke(&ctx, &mut memory, "getsockname", &[socket, 0x5100, 0x5110]).value,
        0
    );
    assert_eq!(memory.read_u32(0x5110), Some(16));

    assert_eq!(invoke(&ctx, &mut memory, "closesocket", &[socket]).value, 0);
    server.join().unwrap();
}

#[test]
fn protocol_and_service_lookups_return_guest_structures() {
    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    memory.write_bytes(0x1000, b"tcp\0");
    memory.write_bytes(0x1010, b"http\0");
    memory.write_bytes(0x1020, b"tcp\0");

    let protoent = invoke(&ctx, &mut memory, "getprotobyname", &[0x1000]).value;
    assert_ne!(protoent, 0);
    let name = memory.read_u32(protoent).unwrap();
    assert_eq!(cstr(&mut memory, name), "tcp");
    assert_eq!(
        memory.read_bytes(protoent.wrapping_add(8), 2),
        Some(6u16.to_le_bytes().to_vec())
    );

    let servent = invoke(&ctx, &mut memory, "getservbyname", &[0x1010, 0x1020]).value;
    assert_ne!(servent, 0);
    let name = memory.read_u32(servent).unwrap();
    assert_eq!(cstr(&mut memory, name), "http");
    assert_eq!(
        memory.read_bytes(servent.wrapping_add(8), 2),
        Some(80u16.to_be_bytes().to_vec())
    );
    let protocol = memory.read_u32(servent.wrapping_add(12)).unwrap();
    assert_eq!(cstr(&mut memory, protocol), "tcp");
}

#[test]
fn async_select_posts_connect_and_write_notifications() {
    if !outbound_sockets_permitted() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        let (_stream, _) = listener.accept().unwrap();
        crate::kernel::lock::unlocked(|| std::thread::sleep(Duration::from_millis(20)));
    });

    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    invoke(&ctx, &mut memory, "WSAStartup", &[0x0101, 0x1000]);
    memory.write_bytes(
        0x2000,
        &[
            2,
            0,
            (port >> 8) as u8,
            port as u8,
            127,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    let socket = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(
        invoke(
            &ctx,
            &mut memory,
            "WSAAsyncSelect",
            &[socket, 0x3000, 0x0400, FD_CONNECT as u32 | FD_WRITE as u32],
        )
        .value,
        0
    );
    // A selected socket is non-blocking: its connect would block, as on
    // Windows (`nb2045.c`, #2045), and FD_CONNECT says it is made.
    assert_eq!(
        invoke(&ctx, &mut memory, "connect", &[socket, 0x2000, 16]).value,
        u32::MAX
    );
    assert_eq!(ctx.shared.borrow().ext.get::<WinSockState>().last_error, 10035);

    let messages: Vec<_> = ctx.shared.borrow().gui.posted.iter().copied().collect();
    assert!(messages.iter().any(|message| {
        message.message == 0x0400
            && message.wparam == socket
            && message.lparam & 0xffff == FD_CONNECT as u32
    }));
    assert!(messages.iter().any(|message| {
        message.message == 0x0400
            && message.wparam == socket
            && message.lparam & 0xffff == FD_WRITE as u32
    }));
    server.join().unwrap();
}

#[test]
fn async_get_host_by_name_fills_the_guest_buffer() {
    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    memory.write_bytes(0x1000, b"127.0.0.1\0");

    assert_eq!(
        invoke(
            &ctx,
            &mut memory,
            "WSAAsyncGetHostByName",
            &[0x3000, 0x0400, 0x1000, 0x4000, 256],
        )
        .value,
        1
    );
    assert_eq!(ctx.shared.borrow().gui.posted.len(), 1);

    let name = memory.read_u32(0x4000).unwrap();
    assert_eq!(cstr(&mut memory, name), "127.0.0.1");
    assert_eq!(
        memory.read_bytes(0x4000 + 10, 2),
        Some(4u16.to_le_bytes().to_vec())
    );
    let list = memory.read_u32(0x4000 + 12).unwrap();
    let address = memory.read_u32(list).unwrap();
    assert_eq!(memory.read_bytes(address, 4), Some(vec![127, 0, 0, 1]));
}

#[test]
fn uninitialised_calls_report_expected_error() {
    let mut memory = TestMemory::default();
    let (outcome, error) = call("socket", &[2, 1, 0], &mut memory);
    assert_eq!(outcome.value, SOCKET_ERROR);
    assert_eq!(error, WSANOTINITIALISED);
}

/// A sockaddr_in at `va`.
pub(super) fn put_sockaddr(memory: &mut TestMemory, va: u32, address: &str) {
    let address: SocketAddrV4 = address.parse().unwrap();
    let mut bytes = vec![2, 0];
    bytes.extend(address.port().to_be_bytes());
    bytes.extend(address.ip().octets());
    bytes.extend([0; 8]);
    memory.write_bytes(va, &bytes);
}

pub(super) fn started() -> (ApiContext, TestMemory) {
    let ctx = ApiContext::default();
    let mut memory = TestMemory::default();
    assert_eq!(invoke(&ctx, &mut memory, "WSAStartup", &[0x0101, 0x1000]).value, 0);
    (ctx, memory)
}

pub(super) fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().ext.get::<WinSockState>().last_error
}

fn rule(program: Option<&str>, direction: firewall::Direction, action: firewall::Action) -> firewall::Rule {
    let mut rule = firewall::Rule::for_program("{T}", "test", program.unwrap_or(""), direction, action);
    rule.program = program.map(String::from);
    rule
}

fn with_rules(rules: Vec<firewall::Rule>) {
    firewall::set_test_policy(Some(firewall::Policy { settings: firewall::Settings::default(), rules }));
}

#[test]
fn the_firewall_refuses_blocked_connections_with_wsaeacces() {
    let mut blocked = rule(None, firewall::Direction::Out, firewall::Action::Block);
    blocked.remote_addresses = vec![firewall::Addresses::Subnet("192.0.2.0".parse().unwrap(), 24)];
    with_rules(vec![blocked]);
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, 0x2000, "192.0.2.1:80");
    let socket = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "connect", &[socket, 0x2000, 16]).value, SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAEACCES);
    // Datagrams there are refused too, by sendto and by connect + send.
    let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
    memory.write_bytes(0x3000, b"ping");
    assert_eq!(invoke(&ctx, &mut memory, "sendto", &[udp, 0x3000, 4, 0, 0x2000, 16]).value, SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAEACCES);
    assert_eq!(invoke(&ctx, &mut memory, "connect", &[udp, 0x2000, 16]).value, SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAEACCES);
    // Loopback is never stopped.
    if outbound_sockets_permitted() {
        let local = UdpSocket::bind("127.0.0.1:0").unwrap();
        put_sockaddr(&mut memory, 0x2100, &local.local_addr().unwrap().to_string());
        assert_eq!(invoke(&ctx, &mut memory, "sendto", &[udp, 0x3000, 4, 0, 0x2100, 16]).value, 4);
    }
    firewall::set_test_policy(None);
}

#[test]
fn rules_are_about_the_running_program() {
    with_rules(vec![rule(Some("C:\\Games\\Cheat.exe"), firewall::Direction::Out, firewall::Action::Block)]);
    let (ctx, mut memory) = started();
    ctx.shared.borrow_mut().program_path = b"C:\\GAMES\\CHEAT.EXE".to_vec();
    put_sockaddr(&mut memory, 0x2000, "192.0.2.1:80");
    memory.write_bytes(0x3000, b"ping");
    let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "sendto", &[udp, 0x3000, 4, 0, 0x2000, 16]).value, SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAEACCES);
    assert_eq!(ctx.shared.borrow().ext.get::<WinSockState>().program, "C:\\GAMES\\CHEAT.EXE");
    // Another program's datagram is let out (it may not arrive: TEST-NET).
    if outbound_sockets_permitted() {
        let (other, mut memory) = started();
        other.shared.borrow_mut().program_path = b"C:\\WINDOWS\\NOTEPAD.EXE".to_vec();
        put_sockaddr(&mut memory, 0x2000, "192.0.2.1:80");
        memory.write_bytes(0x3000, b"ping");
        let udp = invoke(&other, &mut memory, "socket", &[2, 2, 0]).value;
        invoke(&other, &mut memory, "sendto", &[udp, 0x3000, 4, 0, 0x2000, 16]);
        assert_ne!(last_error(&other), WSAEACCES);
    }
    firewall::set_test_policy(None);
}

#[test]
fn blocked_programs_listen_but_nothing_gets_in() {
    // As on Windows: a program blocked by a rule (or by a port rule)
    // still listens (a server does not fail to start), and connections
    // and datagrams from other computers are dropped when they come.
    with_rules(vec![rule(None, firewall::Direction::In, firewall::Action::Block)]);
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, 0x2000, "0.0.0.0:0");
    let tcp = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "bind", &[tcp, 0x2000, 16]).value, 0);
    assert_eq!(invoke(&ctx, &mut memory, "listen", &[tcp, 5]).value, 0);
    let port = UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port();
    put_sockaddr(&mut memory, 0x2100, &format!("0.0.0.0:{port}"));
    let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "bind", &[udp, 0x2100, 16]).value, 0);
    let from = SocketAddr::V4("10.0.0.9:9".parse().unwrap());
    assert!(!connection_allowed("C:\\APP.EXE", None, from));
    let filter = firewall::inbound_filter("C:\\APP.EXE", Transport::Tcp, "0.0.0.0:80".parse().unwrap());
    assert!(!filter(from));
    // On loopback only, listening is fine.
    put_sockaddr(&mut memory, 0x2200, "127.0.0.1:0");
    let local = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "bind", &[local, 0x2200, 16]).value, 0);
    assert_eq!(invoke(&ctx, &mut memory, "listen", &[local, 5]).value, 0);
    firewall::set_test_policy(None);
}

#[test]
fn programs_with_no_rule_listen_and_loopback_connections_get_through() {
    if !outbound_sockets_permitted() {
        return;
    }
    with_rules(Vec::new());
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, 0x2000, "0.0.0.0:0");
    let tcp = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "bind", &[tcp, 0x2000, 16]).value, 0);
    assert_eq!(invoke(&ctx, &mut memory, "listen", &[tcp, 5]).value, 0);
    let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&tcp].local_addr.unwrap().port();
    let client = thread::spawn(move || std::net::TcpStream::connect(("127.0.0.1", port)).unwrap());
    let stream = client.join().unwrap();
    let mut accepted = SOCKET_ERROR;
    for _ in 0..200 {
        accepted = invoke(&ctx, &mut memory, "accept", &[tcp, 0, 0]).value;
        if accepted != SOCKET_ERROR {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert_ne!(accepted, SOCKET_ERROR, "a connection from this computer is accepted");
    drop(stream);
    firewall::set_test_policy(None);
}

#[test]
fn datagrams_from_other_computers_get_in_only_as_replies_or_by_rule() {
    let program = "C:\\APP.EXE";
    let filter = Filter {
        local: "0.0.0.0:5000".parse().unwrap(),
        remote: None,
        peers: vec!["8.8.8.8:53".parse().unwrap()],
        listening: true,
    };
    let from = |text: &str| SocketAddr::V4(text.parse().unwrap());
    with_rules(Vec::new());
    assert!(datagram_allowed(program, &filter, from("8.8.8.8:53")), "a reply");
    assert!(datagram_allowed(program, &filter, from("127.0.0.1:9")), "loopback");
    assert!(datagram_allowed(program, &filter, from("0.0.0.0:0")), "the platform's unknown peer");
    assert!(!datagram_allowed(program, &filter, from("8.8.8.8:54")));
    assert!(!datagram_allowed(program, &Filter { listening: false, ..filter }, from("10.0.0.9:9")));
    let filter = Filter { local: "0.0.0.0:5000".parse().unwrap(), remote: Some("1.1.1.1:53".parse().unwrap()), peers: Vec::new(), listening: false };
    assert!(datagram_allowed(program, &filter, from("1.1.1.1:53")), "the connected peer");
    with_rules(vec![rule(Some(program), firewall::Direction::In, firewall::Action::Allow)]);
    assert!(datagram_allowed(program, &filter, from("10.0.0.9:9")));
    assert!(connection_allowed(program, None, from("10.0.0.9:9")));
    with_rules(vec![rule(Some(program), firewall::Direction::In, firewall::Action::Block)]);
    assert!(!connection_allowed(program, None, from("10.0.0.9:9")));
    assert!(connection_allowed(program, None, from("127.0.0.1:9")));
    firewall::set_test_policy(None);
}

#[test]
fn blocking_accept_and_recv_wait_for_the_other_end() {
    if !outbound_sockets_permitted() {
        return;
    }
    // A blocking accept waited for nothing before: it failed at once
    // with WSAEWOULDBLOCK. Now both wait (off the process's lock).
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, 0x2000, "127.0.0.1:0");
    let server = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "bind", &[server, 0x2000, 16]).value, 0);
    assert_eq!(invoke(&ctx, &mut memory, "listen", &[server, 5]).value, 0);
    let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&server].local_addr.unwrap().port();
    let client = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        thread::sleep(Duration::from_millis(100));
        stream.write_all(b"late").unwrap();
        stream
    });
    let accepted = invoke(&ctx, &mut memory, "accept", &[server, 0, 0]).value;
    assert_ne!(accepted, SOCKET_ERROR, "error {}", last_error(&ctx));
    assert_eq!(invoke(&ctx, &mut memory, "recv", &[accepted, 0x3000, 16, 0]).value, 4);
    assert_eq!(memory.read_bytes(0x3000, 4).unwrap(), b"late");
    drop(client.join().unwrap());
    // A non-blocking socket still does not wait.
    memory.write_bytes(0x2100, &1u32.to_le_bytes());
    assert_eq!(invoke(&ctx, &mut memory, "ioctlsocket", &[server, FIONBIO, 0x2100]).value, 0);
    assert_eq!(invoke(&ctx, &mut memory, "accept", &[server, 0, 0]).value, SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAEWOULDBLOCK);
}

#[test]
fn a_receive_timeout_ends_the_wait_with_wsaetimedout() {
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, 0x2000, "127.0.0.1:0");
    let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "bind", &[udp, 0x2000, 16]).value, 0);
    memory.write_bytes(0x2100, &150u32.to_le_bytes());
    assert_eq!(invoke(&ctx, &mut memory, "setsockopt", &[udp, 0xFFFF, SO_RCVTIMEO, 0x2100, 4]).value, 0);
    let start = Instant::now();
    assert_eq!(invoke(&ctx, &mut memory, "recvfrom", &[udp, 0x3000, 64, 0, 0, 0]).value, SOCKET_ERROR);
    assert_eq!(last_error(&ctx), WSAETIMEDOUT);
    assert!(start.elapsed() >= Duration::from_millis(150));
    // What comes within the time is received.
    if outbound_sockets_permitted() {
        let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&udp].local_addr.unwrap().port();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        sender.send_to(b"ping", ("127.0.0.1", port)).unwrap();
        assert_eq!(invoke(&ctx, &mut memory, "recvfrom", &[udp, 0x3000, 64, 0, 0, 0]).value, 4);
    }
}

#[test]
fn a_receive_timeout_does_not_end_accept() {
    if !outbound_sockets_permitted() {
        return;
    }
    // On Windows SO_RCVTIMEO is for receiving only: accept waits for
    // ever.
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, 0x2000, "127.0.0.1:0");
    let server = invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value;
    assert_eq!(invoke(&ctx, &mut memory, "bind", &[server, 0x2000, 16]).value, 0);
    assert_eq!(invoke(&ctx, &mut memory, "listen", &[server, 5]).value, 0);
    memory.write_bytes(0x2100, &50u32.to_le_bytes());
    assert_eq!(invoke(&ctx, &mut memory, "setsockopt", &[server, 0xFFFF, SO_RCVTIMEO, 0x2100, 4]).value, 0);
    let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&server].local_addr.unwrap().port();
    let client = thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        std::net::TcpStream::connect(("127.0.0.1", port)).unwrap()
    });
    let accepted = invoke(&ctx, &mut memory, "accept", &[server, 0, 0]).value;
    assert_ne!(accepted, SOCKET_ERROR, "error {}", last_error(&ctx));
    drop(client.join().unwrap());
}

#[test]
fn sockets_remember_where_they_sent() {
    let (ctx, mut memory) = started();
    let udp = invoke(&ctx, &mut memory, "socket", &[2, 2, 0]).value;
    let mut shared = ctx.shared.borrow_mut();
    let entry = shared.ext.get_mut::<WinSockState>().entry(udp).unwrap();
    for port in 0..40u16 {
        entry.sent_to(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), port));
    }
    entry.sent_to(SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 39));
    assert_eq!(entry.peers.len(), PEERS);
    let filter = entry_view(entry);
    assert!(filter.is_reply("10.0.0.1:39".parse().unwrap()));
    assert!(!filter.is_reply("10.0.0.1:0".parse().unwrap()), "the oldest are forgotten");
}
