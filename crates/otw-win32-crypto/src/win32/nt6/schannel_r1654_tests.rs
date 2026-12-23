//! Round 1654 of `schan1626.c` (#1654; run 51446414211, Windows Server
//! 2025, kept as `testdata/schan1626-r1654-windows.txt` and
//! `-x86-windows.txt`, the 64-bit one ending with the Finished messages
//! the servers' `openssl s_server -msg` printed): SECPKG_ATTR_UNIQUE_BINDINGS
//! is the handshake's first Finished message, and a handshake failing on
//! SChannel's own check of the certificate gives the alert it sends in
//! SECBUFFER_ALERT, with or without ISC_REQ_EXTENDED_ERROR, nowhere
//! without that buffer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use rustls::AlertDescription;

use super::*;

const R1654: &str = include_str!("testdata/schan1626-r1654-windows.txt");
const R1654_X86: &str = include_str!("testdata/schan1626-r1654-x86-windows.txt");

fn unhex(text: &str) -> Vec<u8> {
    text.split_whitespace().map(|b| u8::from_str_radix(b, 16).unwrap()).collect()
}

/// The bytes the probe printed after `label (N): ` in `lines`.
fn printed(lines: &[&str], label: &str) -> Vec<u8> {
    let line = lines.iter().find(|l| l.trim_start().starts_with(label)).unwrap_or_else(|| panic!("no {label}"));
    unhex(line.split_once("): ").unwrap().1)
}

/// The first Finished message's verify_data openssl printed for the
/// server on `port`, sent (`>>>`) or received (`<<<`).
fn openssl_finished(port: u32, sent: bool) -> Vec<u8> {
    let mut lines = R1654.lines().skip_while(|l| *l != format!("server {port}")).skip(1);
    let arrow = if sent { ">>>" } else { "<<<" };
    let mut lines = lines.by_ref().skip_while(|l| !(l.starts_with(arrow) && l.ends_with("Finished")));
    lines.next().expect("a Finished");
    let bytes: Vec<u8> = lines.take_while(|l| l.starts_with("    ")).flat_map(unhex).collect();
    assert_eq!(bytes[0], 20);
    bytes[4..].to_vec()
}

#[test]
fn windows_tls_unique_is_the_first_finished_message() {
    // TLS 1.3: the server's Finished (it comes first); TLS 1.2: the
    // client's (a full handshake).
    for (name, port, sent) in [("r1654-unique13", 44343, true), ("r1654-unique12", 44344, false), ("r1654-unique12-aes128", 44345, false)] {
        let bindings = printed(&section(R1654, name), "bindings (");
        let data = &bindings[32..];
        assert_eq!(&data[..11], b"tls-unique:");
        assert_eq!(data[11..], openssl_finished(port, sent)[..], "{name}");
    }
}

#[test]
fn the_unique_binding_is_tls_unique_in_windows_layout() {
    for (wide, text) in [(true, R1654), (false, R1654_X86)] {
        for (name, server) in [("r1654-unique13", ECDSA13), ("r1654-unique12", ECDSA12)] {
            let measured = printed(&section(text, name), "bindings (");
            let mut p = Probe::new(wide);
            handshake(&mut p, server, true, NET_FLAGS, ISC_NET, false, Some("localhost")).unwrap();
            let (status, out) = p.query(attr::UNIQUE_BINDINGS, 16);
            assert_eq!(status, 0, "{name}");
            let size = u32_at(&out, 0) as usize;
            let at = if wide { u32_at(&out, 8) } else { u32_at(&out, 4) };
            let ours = p.bytes(at, size);
            // The same structure and prefix, a Finished of the same size.
            assert_eq!(ours.len(), measured.len(), "{name}");
            assert_eq!(ours[..43], measured[..43], "{name}");
            assert_eq!(p.call("FreeContextBuffer", &[u64::from(at)]), 0);
            // Each handshake's own.
            let mut q = Probe::new(wide);
            handshake(&mut q, server, true, NET_FLAGS, ISC_NET, false, Some("localhost")).unwrap();
            let (_, other) = q.query(attr::UNIQUE_BINDINGS, 16);
            let other_at = if wide { u32_at(&other, 8) } else { u32_at(&other, 4) };
            assert_ne!(q.bytes(other_at, size), ours);
        }
    }
}

/// A handshake under automatic validation (the test root trusted by
/// nobody) with the whole flights given; the last call's lines (status,
/// attributes and expiry; the output buffers), the alert given and the
/// server.
fn failing(p: &mut Probe, s: Server, isc: u32, alert_buffer: bool) -> (Vec<String>, Vec<u8>, rustls::ServerConnection) {
    assert_eq!(p.acquire(true, 0x10, 2).0, 0);
    let mut server = server(s);
    let output = |p: &mut Probe| if alert_buffer { p.output() } else { p.desc(&[(buffer::TOKEN, 0, 0)]) };
    let out = output(p);
    let (status, _, _) = p.initialize(true, Some("localhost"), isc, 0, out);
    assert_eq!(status, schannel::SEC_I_CONTINUE_NEEDED);
    let hello = p.token(out);
    let mut flight = exchange(&mut server, &hello);
    for _ in 0..8 {
        let data = p.put(&flight);
        let input = p.desc(&[(buffer::TOKEN, flight.len() as u32, data), (buffer::EMPTY, 0, 0)]);
        let out = output(p);
        let (status, attrs, expiry) = p.initialize(false, Some("localhost"), isc, input, out);
        let shown = p.show("out", out, None);
        let token = p.token(out);
        if status == schannel::SEC_I_CONTINUE_NEEDED {
            let extra = p.read_desc(input)[1];
            let left = if extra.0 == buffer::EXTRA { extra.1 as usize } else { 0 };
            flight = [&flight[flight.len() - left..], &exchange(&mut server, &token)[..]].concat();
            continue;
        }
        let mut alert = Vec::new();
        if alert_buffer {
            let (_, size, at) = p.read_desc(out)[1];
            if at != 0 {
                alert = p.bytes(at, size as usize);
                assert_eq!(p.call("FreeContextBuffer", &[u64::from(at)]), 0);
            }
        }
        return (vec![format!("{status:08X} attrs {attrs:08X} expiry {expiry:016X}"), shown], alert, server);
    }
    panic!("the handshake ends");
}

/// The measured section's last call: its status line's tail and the
/// output buffers after it, and the alert line.
fn measured_failure(text: &'static str, name: &str) -> (Vec<String>, Option<&'static str>) {
    let lines = section(text, name);
    let last = lines.iter().rposition(|l| l.starts_with("  ISC ")).unwrap();
    let status = lines[last].split_once(": ").unwrap().1.to_string();
    let out = lines[last + 1..].iter().find(|l| l.starts_with("  out:")).unwrap().to_string();
    (vec![status, out], lines.iter().find(|l| l.starts_with("  alert (")).copied())
}

#[test]
fn a_failed_check_gives_its_alert_in_the_alert_buffer_as_windows_does() {
    for (wide, text) in [(true, R1654), (false, R1654_X86)] {
        for (name, s, isc, alert_buffer) in [
            ("r1654-auto12-noext", ECDSA12, 0x811C, true),
            ("r1654-auto13-noext", ECDSA13, 0x811C, true),
            ("r1654-auto12-noalert", ECDSA12, ISC_NET, false),
            ("r1654-auto13-noalert", ECDSA13, ISC_NET, false),
            ("r1654-auto12-noext-noalert", ECDSA12, 0x811C, false),
        ] {
            let mut p = Probe::new(wide);
            let (lines, alert, mut server) = failing(&mut p, s, isc, alert_buffer);
            let (want, alert_line) = measured_failure(text, name);
            assert_eq!(lines, want, "{name}");
            match alert_line {
                None => assert!(alert.is_empty(), "{name}"),
                Some(line) => {
                    // TLS 1.2's in the clear (fatal, unknown_ca) whole;
                    // TLS 1.3's encrypted: its header.
                    let shown: Vec<String> = alert.iter().take(16).map(|b| format!("{b:02X}")).collect();
                    let ours = format!("  alert ({}): {}{}", alert.len(), shown.join(" "), if alert.len() > 16 { " ..." } else { "" });
                    if s.tls13 {
                        assert_eq!(ours[..28], line[..28], "{name}");
                    } else {
                        assert_eq!(ours, line, "{name}");
                    }
                    // The server reads it as unknown_ca.
                    let _ = server.read_tls(&mut &alert[..]);
                    assert_eq!(server.process_new_packets().err(), Some(rustls::Error::AlertReceived(AlertDescription::UnknownCA)), "{name}");
                }
            }
        }
    }
    // With ISC_REQ_EXTENDED_ERROR as .NET asks (round 1626's auto cases).
    for (name, s) in [("auto12", ECDSA12), ("auto13", ECDSA13)] {
        let mut p = Probe::new(true);
        let (lines, alert, _) = failing(&mut p, s, ISC_NET, true);
        let (want, line) = measured_failure(X64, name);
        assert_eq!(lines, want, "{name}");
        assert_eq!(alert.len().to_string(), line.unwrap()[9..].split(')').next().unwrap(), "{name}");
    }
}
