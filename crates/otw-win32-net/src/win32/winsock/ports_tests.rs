//! WinSock's sockets bound to a completion port: what `eof1191.c
//! bind1247` saw on Windows (#1251) of sockets made without overlapped I/O,
//! bound already, or accepted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{invoke, last_error, outbound_sockets_permitted, put_sockaddr, started};
use super::*;

/// What `eof1191.c bind1247` printed on Windows for `what`.
fn bind_line(what: &str) -> String {
    const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/eof1191-bind-windows.txt");
    let line = WINDOWS.lines().filter_map(|line| line.strip_prefix("bind  ")).find(|line| line.get(..44).map(str::trim_end) == Some(what)).unwrap();
    line[44..].trim().to_string()
}

/// A WSASocket made without WSA_FLAG_OVERLAPPED and a socket bound
/// already are refused a completion port with ERROR_INVALID_PARAMETER,
/// to an event and without a port too (the port is looked at after),
/// as `eof1191.c bind1247` saw on Windows (#1251).
#[test]
fn a_synchronous_or_bound_socket_is_refused_a_completion_port_as_on_windows() {
    use crate::win32::nt6::testing::{call32, x86, Sparse};
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "ws2_32.dll", "WSAStartup", &[0x0202, 0x500]), 0);
    let port = call32(&ctx, &mut m, "KERNEL32.dll", "CreateIoCompletionPort", &[u32::MAX, 0, 0, 1]) as u32;
    let event = call32(&ctx, &mut m, "KERNEL32.dll", "CreateEventA", &[0, 1, 0, 0]) as u32;
    let bind = |m: &mut Sparse, what: &str, s: u32, to: u32| {
        let got = call32(&ctx, m, "KERNEL32.dll", "CreateIoCompletionPort", &[s, to, 0x1238, 0]) as u32;
        let ours = match got {
            0 => format!("err {}", ctx.shared.borrow().last_error),
            _ if to == 0 => "ok, a new port".into(),
            _ if got == to => "ok, the port".into(),
            _ => "ok, another handle".into(),
        };
        assert_eq!(ours, bind_line(what), "{what}");
    };
    // WSASocketW(AF_INET, type, protocol, NULL, 0, flags).
    let wsa = |m: &mut Sparse, kind: u32, flags: u32| call32(&ctx, m, "ws2_32.dll", "WSASocketW", &[2, kind, 0, 0, 0, flags]) as u32;
    let close = |m: &mut Sparse, s: u32| call32(&ctx, m, "ws2_32.dll", "closesocket", &[s]);
    let s = wsa(&mut m, 2, 1);
    bind(&mut m, "a UDP socket (WSA_FLAG_OVERLAPPED)", s, port);
    close(&mut m, s);
    let s = wsa(&mut m, 1, 0);
    bind(&mut m, "a socket without WSA_FLAG_OVERLAPPED", s, port);
    close(&mut m, s);
    let s = wsa(&mut m, 1, 0);
    bind(&mut m, "a socket without the flag, to an event", s, event);
    close(&mut m, s);
    let s = call32(&ctx, &mut m, "ws2_32.dll", "socket", &[2, 1, 0]) as u32;
    bind(&mut m, "a socket, to an event", s, event);
    bind(&mut m, "a socket, no port", s, 0);
    bind(&mut m, "the socket again, the port", s, port);
    bind(&mut m, "the socket again, to an event", s, event);
    bind(&mut m, "the socket again, no port", s, 0);
    close(&mut m, s);
}

/// BindIoCompletionCallback of sockets, as `bind1246.c` saw on Windows
/// (#1246): a WSASocket with WSA_FLAG_OVERLAPPED binds, once; one without
/// is refused with ERROR_INVALID_PARAMETER. (What its I/O calls back
/// with: `overlapped_tests`, #1517.)
#[test]
fn bind_io_completion_callback_binds_an_overlapped_socket_once_as_on_windows() {
    use crate::win32::nt6::testing::{call32, x86, Sparse};
    const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/bind1246-windows.txt");
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "ws2_32.dll", "WSAStartup", &[0x0202, 0x500]), 0);
    let mut lines = Vec::new();
    let mut bind = |m: &mut Sparse, label: &str, s: u32| {
        ctx.shared.borrow_mut().last_error = 0xdead;
        let ret = call32(&ctx, m, "KERNEL32.dll", "BindIoCompletionCallback", &[s, 0x0040_1000, 0]);
        let error = if ret != 0 { 0 } else { ctx.shared.borrow().last_error };
        lines.push(format!("{label} ret={ret} gle={error}"));
    };
    let s = call32(&ctx, &mut m, "ws2_32.dll", "WSASocketA", &[2, 1, 6, 0, 0, 1]) as u32;
    bind(&mut m, "socket-bind", s);
    bind(&mut m, "socket-bind-again", s);
    call32(&ctx, &mut m, "ws2_32.dll", "closesocket", &[s]);
    let t = call32(&ctx, &mut m, "ws2_32.dll", "WSASocketA", &[2, 1, 6, 0, 0, 0]) as u32;
    bind(&mut m, "socket-bind-plain", t);
    let windows: Vec<&str> = WINDOWS.lines().filter(|line| line.starts_with("socket-")).collect();
    assert_eq!(lines, windows);
}

/// A socket accept() makes does overlapped I/O as its listener does,
/// as `eof1191.c bind1247` saw on Windows (#1251): of a `socket()`
/// listener it binds, of a WSASocket's without WSA_FLAG_OVERLAPPED it
/// is refused.
#[test]
fn an_accepted_socket_binds_as_its_listener_does() {
    if !outbound_sockets_permitted() {
        return;
    }
    let (ctx, mut memory) = started();
    put_sockaddr(&mut memory, 0x2000, "127.0.0.1:0");
    for (what, listener) in [
        ("accept()ed, of a socket() listener", invoke(&ctx, &mut memory, "socket", &[2, 1, 0]).value),
        ("accept()ed, of a listener without the flag", invoke(&ctx, &mut memory, "WSASocketW", &[2, 1, 0, 0, 0, 0]).value),
    ] {
        assert_eq!(invoke(&ctx, &mut memory, "bind", &[listener, 0x2000, 16]).value, 0);
        assert_eq!(invoke(&ctx, &mut memory, "listen", &[listener, 5]).value, 0);
        let port = ctx.shared.borrow().ext.get::<WinSockState>().sockets[&listener].local_addr.unwrap().port();
        let client = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let accepted = invoke(&ctx, &mut memory, "accept", &[listener, 0, 0]).value;
        assert_ne!(accepted, SOCKET_ERROR, "error {}", last_error(&ctx));
        // (The core's CreateIoCompletionPort asks the leaf so, a port
        // given that is one.)
        let ours = match crate::win32::dlls::bind_to_port(&ctx, accepted, true) {
            Some(Ok(())) => "ok, the port".to_string(),
            Some(Err(error)) => format!("err {error}"),
            None => "not a socket".into(),
        };
        assert_eq!(ours, bind_line(what), "{what}");
        drop(client);
        invoke(&ctx, &mut memory, "closesocket", &[accepted]);
        invoke(&ctx, &mut memory, "closesocket", &[listener]);
    }
}

/// A socket's value is not another handle's while it is open (#1466);
/// closesocket gives it back, and so does CloseHandle, which closes the
/// socket as on Windows (`bind1246.c sock1529`, #1529), after which
/// closesocket of it answers 0 once.
#[test]
fn a_sockets_value_is_handed_out_again_only_once_it_is_closed() {
    use crate::win32::nt6::testing::{call32, x86};
    let (ctx, mut m) = x86();
    assert_eq!(call32(&ctx, &mut m, "ws2_32.dll", "WSAStartup", &[0x0202, 0x500]), 0);
    let socket = call32(&ctx, &mut m, "ws2_32.dll", "socket", &[2, 1, 0]) as u32;
    assert_ne!(socket, INVALID_SOCKET);
    assert!(!ctx.shared.borrow().kernel_handles.is_back(socket), "the socket is open");
    assert_eq!(call32(&ctx, &mut m, "ws2_32.dll", "closesocket", &[socket]), 0);
    assert!(ctx.shared.borrow().kernel_handles.is_back(socket), "closed");
    let socket = call32(&ctx, &mut m, "ws2_32.dll", "socket", &[2, 1, 0]) as u32;
    assert!(!ctx.shared.borrow().kernel_handles.is_back(socket), "the socket is open");
    assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "CloseHandle", &[socket]), 1);
    assert!(ctx.shared.borrow().kernel_handles.is_back(socket), "closed by CloseHandle");
    assert_eq!(call32(&ctx, &mut m, "ws2_32.dll", "closesocket", &[socket]), 0);
    assert_eq!(call32(&ctx, &mut m, "ws2_32.dll", "closesocket", &[socket]), u64::from(u32::MAX));
}

mod codes_tests;
