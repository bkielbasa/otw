//! `afunix2290.c`'s lines (`testdata/afunix2290-windows.txt`): a send to a
//! peer that shut or closed, with and without bytes unread; AcceptExes
//! under way; getpeername of an accepted socket; CancelIo with nothing
//! under way. Windows printed the same in a 32-bit and a 64-bit process.

use super::*;

const WINDOWS: &str = include_str!("../testdata/afunix2290-windows.txt");
const HOW: [&str; 5] = ["close", "send-close", "both-close", "recv-close", "send-only"];
const VIA: [&str; 5] = ["send", "wsasend", "wsasend-ov", "writefile", "writefile-ov"];

fn lines(of: &str) -> impl Iterator<Item = &'static str> + '_ {
    WINDOWS.lines().filter(move |line| line.split(' ').next() == Some(of))
}

/// The value of `name=` in `line`.
fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let at = line.find(&format!(" {name}=")).unwrap_or_else(|| panic!("{name}: {line}"));
    line[at + name.len() + 2..].split(' ').next().unwrap()
}

/// A pair through `l` whose connecting socket is made without overlapped
/// I/O where `sync`.
fn pair_of(p: &mut P, l: u32, sync: bool) -> (u32, u32) {
    if !sync {
        return p.pair(l, b"h");
    }
    let c = p.ws2("WSASocketW", &[1, 1, 0, 0, 0, 0]);
    assert_eq!(p.connect(c, b"h"), (0, 0));
    (c, p.accept(l))
}

/// The probe's `one_send`.
fn one_send(p: &mut P, s: u32, via: usize) -> String {
    let ov = if via == 2 || via == 4 { p.fresh(1, true) } else { 0 };
    p.m.write_bytes(TEXT, b"s").unwrap();
    let (r, e) = match via {
        0 => p.ret("send", &[s, TEXT, 1, 0]),
        1 | 2 => p.wsasend(s, TEXT, 1, ov, 0),
        _ => {
            let (ok, e) = p.ok("WriteFile", &[u64::from(s), u64::from(TEXT), 1, u64::from(N), u64::from(ov)]);
            (ok as i32, e)
        }
    };
    format!("{r}/{e}")
}

/// The accepted side does `how`, the connecting one reads as `read` says
/// and sends twice by `via`: what follows `via=` in a `half` line.
fn half(p: &mut P, l: u32, line: &str, via: usize) -> String {
    let how = HOW.iter().position(|&h| h == field(line, "how")).unwrap();
    let read = field(line, "read");
    let (y, x) = pair_of(p, l, field(line, "sync") == "1");
    let pending = (read == "pend").then(|| {
        let ov = p.fresh(0, true);
        assert_eq!(p.wsarecv(y, BUF, 16, ov, 0), (-1, 997));
        ov
    });
    if field(line, "cun") == "1" {
        assert_eq!(p.send(y, b"u"), (1, 0));
    }
    if field(line, "sun") == "1" {
        assert_eq!(p.send(x, b"xy"), (2, 0));
    }
    if how != 0 {
        let shut = [1, 2, 0, 1][how - 1];
        assert_eq!(p.ret("shutdown", &[x, shut]), (0, 0));
    }
    let drain = |p: &mut P| loop {
        let (r, e, _) = p.recv(y, 16);
        if r <= 0 {
            break e as i32;
        }
    };
    let mut seen = -1;
    if read == "before" {
        seen = drain(p);
    }
    if how != 4 {
        p.close(x);
    }
    if read == "after" {
        seen = drain(p);
    }
    if let Some(ov) = pending {
        p.settle();
        let (ok, e) = p.ret("WSAGetOverlappedResult", &[y, ov, N, 0, FLAGS]);
        seen = if ok != 0 { 0 } else { e.max(p.error()) as i32 };
    }
    let first = one_send(p, y, via);
    let second = one_send(p, y, via);
    let (r, e, _) = p.recv(y, 16);
    p.m.write_u32(OUT, DEAD).unwrap();
    p.m.write_u32(LEN, 4).unwrap();
    assert_eq!(p.ret("getsockopt", &[y, SOL_SOCKET, 0x1007, OUT, LEN]), (0, 0));
    let so_error = p.m.read_u32(OUT).unwrap();
    p.close(y);
    if how == 4 {
        p.close(x);
    }
    format!("{first},{second},r{r}/{e},o{so_error},e{seen}")
}

#[test]
fn a_send_to_a_peer_that_closed_is_taken_once_unless_the_close_reset_it() {
    for x64 in [false, true] {
        let _drive = TestDir::drive(if x64 { "afunix2290-half-x64" } else { "afunix2290-half-x86" });
        let mut p = P::new(x64);
        let l = p.listener(b"h");
        for line in lines("half") {
            let head = &line[..line.find(" send=").unwrap()];
            let got: Vec<String> = (0..VIA.len()).map(|via| format!("{}={}", VIA[via], half(&mut p, l, line, via))).collect();
            assert_eq!(format!("{head} {}", got.join(" ")), line, "x64={x64}");
        }
        p.close(l);
    }
}

/// The packets there now, as the probe's `packets`: letter, ok, error and
/// bytes of each.
fn packets(p: &mut P, port: u64, ovs: &[u32]) -> String {
    let mut line = String::new();
    loop {
        p.settle();
        p.m.write_ptr(DONE, 0).unwrap();
        let (ok, e) = p.ok("GetQueuedCompletionStatus", &[port, u64::from(N), u64::from(KEY), u64::from(DONE), 0]);
        let done = p.m.read_ptr(DONE).unwrap() as u32;
        if done == 0 {
            return line;
        }
        let at = ovs.iter().position(|&ov| ov == done).unwrap();
        line += &format!(" {}/{ok}/{e}/{}", (b'A' + at as u8) as char, p.m.read_u32(N).unwrap());
    }
}

#[test]
fn accept_exes_under_way_take_a_connection_newest_first() {
    for x64 in [false, true] {
        let _drive = TestDir::drive(if x64 { "afunix2290-accepts-x64" } else { "afunix2290-accepts-x86" });
        let mut p = P::new(x64);
        for (n, rooms) in ["ff", "fff", "fs", "sf", "fsf", "ss"].into_iter().enumerate() {
            let path = [b'a' + n as u8];
            let l = p.listener(&path);
            let port = p.port(l, 0, 11);
            let mut ovs = Vec::new();
            let accepted: Vec<u32> = rooms
                .bytes()
                .enumerate()
                .map(|(i, room)| {
                    let s = p.socket();
                    ovs.push(p.fresh(i, false));
                    p.accept_ex(l, s, 0x200 * i as u32, 0, if room == b'f' { ROOM } else { 16 }, ovs[i]);
                    s
                })
                .collect();
            let mut expected = lines("accepts").filter(|line| field(line, "rooms") == rooms);
            let mut clients = Vec::new();
            for i in 1..=rooms.len() {
                let c = p.socket();
                assert_eq!(p.connect(c, &path), (0, 0));
                clients.push(c);
                let got = packets(&mut p, port, &ovs);
                assert_eq!(Some(format!("accepts rooms={rooms} connect={i}{got}").as_str()), expected.next(), "x64={x64}");
            }
            p.close(l);
            let got = packets(&mut p, port, &ovs);
            assert_eq!(Some(format!("accepts rooms={rooms} listener-closed{got}").as_str()), expected.next(), "x64={x64}");
            for s in accepted.into_iter().chain(clients) {
                p.close(s);
            }
        }
    }
}

/// `len110/fam1/b0` of the SOCKADDR_UN at ADDR.
fn named(p: &mut P) -> String {
    let len = p.m.read_u32(LEN).unwrap();
    let bytes = p.m.read_bytes(ADDR, 3).unwrap();
    format!("len{len}/fam{}/b{}", u16::from_le_bytes([bytes[0], bytes[1]]), bytes[2])
}

fn peer(p: &mut P, s: u32) -> String {
    p.m.write_bytes(ADDR, &[0xCC; 110]).unwrap();
    p.m.write_u32(LEN, 110).unwrap();
    let (r, e) = p.ret("getpeername", &[s, ADDR, LEN]);
    if r != 0 {
        return format!("{r}/{e}");
    }
    format!("{r}/{e}/{}", named(p))
}

#[test]
fn an_accepted_socket_names_its_peer_however_it_was_accepted() {
    for x64 in [false, true] {
        let _drive = TestDir::drive(if x64 { "afunix2290-peer-x64" } else { "afunix2290-peer-x86" });
        let mut p = P::new(x64);
        for (n, line) in lines("peername").enumerate() {
            let (way, client) = (field(line, "way"), field(line, "client"));
            let path = [b'a' + n as u8];
            let l = p.listener(&path);
            let c = p.socket();
            if client != "0" {
                // (To the family alone, or to a path of its own.)
                let file = [b'p', b'0' + n as u8];
                let (own, len): (&[u8], u32) = if client == "1" { (b"", 2) } else { (&file, 110) };
                assert_eq!(p.bind(c, own, len), (0, 0));
            }
            let mut got = format!("peername way={way} client={client}");
            let accepted = if way == "0" {
                assert_eq!(p.connect(c, &path), (0, 0));
                p.m.write_bytes(ADDR, &[0xCC; 110]).unwrap();
                p.m.write_u32(LEN, 110).unwrap();
                let s = p.ws2("accept", &[l, ADDR, LEN]);
                got += &format!(" accept={}", named(&mut p));
                s
            } else {
                let s = p.socket();
                let ov = p.fresh(0, true);
                p.accept_ex(l, s, 0, if way == "2" { 16 } else { 0 }, ROOM, ov);
                assert_eq!(p.connect(c, &path), (0, 0));
                if way == "2" {
                    assert_eq!(p.send(c, b"one"), (3, 0));
                }
                p.settle();
                got += &format!(" before-update={}", peer(&mut p, s));
                assert_eq!(p.update(s, l, p.ptr()), (0, 0));
                s
            };
            got += &format!(" first={}", peer(&mut p, accepted));
            got += &format!(" again={}", peer(&mut p, accepted));
            assert_eq!(got, line, "x64={x64}");
            for s in [accepted, c, l] {
                p.close(s);
            }
        }
    }
}

/// `io=ok/error` of `name` on `s`, the last error 0xBEEF before it.
fn cancel(p: &mut P, name: &str, s: u32) -> String {
    p.k32("SetLastError", &[0xBEEF]);
    let args = [u64::from(s), 0];
    let ok = p.k32(name, if name == "CancelIo" { &args[..1] } else { &args }) as u32;
    let error = p.ctx.shared.borrow().last_error;
    format!("{ok}/{error}")
}

#[test]
fn cancel_io_with_nothing_under_way_leaves_the_last_error_and_cancel_io_ex_does_not() {
    for x64 in [false, true] {
        let _drive = TestDir::drive(if x64 { "afunix2290-cancel-x64" } else { "afunix2290-cancel-x86" });
        let mut p = P::new(x64);
        let fresh = p.socket();
        let l = p.listener(b"h");
        let (c, a) = p.pair(l, b"h");
        let mut got: Vec<String> = [("unix-fresh", fresh), ("unix-listener", l), ("unix-connected", c), ("unix-accepted", a)]
            .into_iter()
            .map(|(label, s)| {
                let io = cancel(&mut p, "CancelIo", s);
                format!("cancel {label} io={io} ioex={}", cancel(&mut p, "CancelIoEx", s))
            })
            .collect();
        let ov = p.fresh(0, true);
        assert_eq!(p.wsarecv(a, BUF, 8, ov, 0), (-1, 997));
        got.push(format!("cancel unix-under-way io={}", cancel(&mut p, "CancelIo", a)));
        assert_eq!(got, lines("cancel").collect::<Vec<_>>(), "x64={x64}");
        for s in [fresh, c, a, l] {
            p.close(s);
        }
    }
}
