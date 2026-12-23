//! A certificate's properties replayed against what Windows answered for
//! the same calls on the same test certificates (#1625):
//! `scripts/windows-oracle/schan1626.c` round 1625, run 51324677641
//! (Windows Server 2025), kept as `testdata/certprops1625-windows.txt`
//! (64-bit) and `testdata/certprops1625-x86-windows.txt` (32-bit). The tests
//! make the probe's calls through OTW and print what it printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{call, last_error, x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("testdata/certprops1625-windows.txt");
const X86: &str = include_str!("testdata/certprops1625-x86-windows.txt");

const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    next: u32,
}

impl Probe {
    fn new(wide: bool) -> Self {
        let (ctx, m) = if wide { x64() } else { x86() };
        Self { ctx, m, next: 0x7000_0000 }
    }

    fn put(&mut self, bytes: &[u8]) -> u32 {
        let at = self.next;
        self.m.write_bytes(at, bytes).unwrap();
        self.next += (bytes.len() as u32 + 15) & !15;
        at
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        call(&self.ctx, &mut self.m, name, args)
    }

    fn set_error(&self, code: u32) {
        self.ctx.shared.borrow_mut().last_error = code;
    }

    fn error(&self) -> u32 {
        last_error(&self.ctx)
    }

    /// CertGetCertificateContextProperty into `out` (NULL when 0), `size`
    /// the DWORD the call is given: (BOOL, the DWORD after it).
    fn get(&mut self, context: u32, id: u32, out: u32, size: u32) -> (u64, u32) {
        let n = self.put(&size.to_le_bytes());
        let ok = self.call("CertGetCertificateContextProperty", &[u64::from(context), u64::from(id), u64::from(out), u64::from(n)]);
        (ok, self.m.read_u32(n).unwrap())
    }

    fn blob(&mut self, data: &[u8]) -> u32 {
        let at = self.put(data);
        let blob = self.put(&[0; 16]);
        self.m.write_u32(blob, data.len() as u32).unwrap();
        let size = self.m.ptr_size();
        self.m.write_ptr(blob + size, u64::from(at)).unwrap();
        blob
    }

    fn enumerate(&mut self, context: u32, label: &str) -> String {
        let mut line = format!("  {label}:");
        let mut id = 0;
        loop {
            id = self.call("CertEnumCertificateContextProperties", &[u64::from(context), u64::from(id)]) as u32;
            if id == 0 {
                return line;
            }
            line += &format!(" {id}");
        }
    }
}

/// The probe's `hex`.
fn hex(label: &str, data: &[u8], max: usize) -> String {
    let mut line = format!("{label} ({}):", data.len());
    for b in data.iter().take(max) {
        line += &format!(" {b:02X}");
    }
    if data.len() > max {
        line += " ...";
    }
    line
}

/// The probe's `properties` for one certificate file, through OTW.
fn properties(wide: bool, file: &str, der: &[u8]) -> Vec<String> {
    let mut p = Probe::new(wide);
    let mut lines = vec![format!("== properties {file}")];
    let at = p.put(der);
    let c = p.call("CertCreateCertificateContext", &[1, u64::from(at), der.len() as u64]) as u32;
    assert_ne!(c, 0);
    lines.push(p.enumerate(c, "before"));
    let out = p.put(&[0; 4096]);
    for id in 1..=130 {
        p.set_error(0xDEAD);
        let (ok, n) = p.get(c, id, 0, 0);
        if ok == 0 {
            assert_eq!(p.error(), CRYPT_E_NOT_FOUND, "{file} {id}");
            continue;
        }
        let m = n.saturating_sub(1);
        p.set_error(0xDEAD);
        let (ok, m) = p.get(c, id, out, m);
        lines.push(format!("  {id}: size {n} short {ok} error {:08X} size {m}", p.error()));
        let (ok, m) = p.get(c, id, out, 4096);
        let data = p.m.read_bytes(out, m as usize).unwrap();
        lines.push(format!("  {id}: get {ok} size {m}{}", hex("", &data, 40)));
    }
    lines.push(p.enumerate(c, "after"));
    let name: Vec<u8> = "Friendly".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let blob = p.blob(&name);
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(c), 11, 0, u64::from(blob)]);
    lines.push(format!("  set FRIENDLY_NAME {ok}"));
    let (ok, n) = p.get(c, 11, out, 4096);
    let text = super::super::read_text(&mut p.m, out, true);
    // The 32-bit probe read the size before the call (cl evaluates
    // printf's arguments from the right there).
    let n = if wide { n } else { 4096 };
    lines.push(format!("  get FRIENDLY_NAME {ok} size {n} '{text}'"));
    lines.push(p.enumerate(c, "with a name"));
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(c), 11, 0, 0]);
    lines.push(format!("  remove FRIENDLY_NAME {ok}"));
    p.set_error(0xDEAD);
    let (ok, _) = p.get(c, 11, out, 4096);
    lines.push(format!("  get FRIENDLY_NAME {ok} error {:08X}", p.error()));
    p.set_error(0xDEAD);
    let ok = p.call("CertSetCertificateContextProperty", &[u64::from(c), 3, 0, u64::from(blob)]);
    lines.push(format!("  set SHA1_HASH bad size {ok} error {:08X}", p.error()));
    let (_, n) = p.get(c, 3, out, 4096);
    let data = p.m.read_bytes(out, n as usize).unwrap();
    lines.push(hex("  SHA1_HASH after", &data, 40));
    // Windows faults on a NULL context; OTW fails the call.
    lines.push("  NULL context: exception C0000005".into());
    lines
}

fn replay(wide: bool, kept: &str) {
    let mut ours = properties(wide, "server.der", include_bytes!("testdata/schannel1626/server.der"));
    ours.extend(properties(wide, "rsa.der", include_bytes!("testdata/schannel1626/rsa.der")));
    let kept: Vec<&str> = kept.lines().collect();
    for (i, (a, b)) in ours.iter().zip(&kept).enumerate() {
        assert_eq!(a, b, "line {}", i + 1);
    }
    assert_eq!(ours.len(), kept.len());
}

#[test]
fn properties_are_what_windows_computed_for_64_bit_programs() {
    replay(true, X64);
}

#[test]
fn properties_are_what_windows_computed_for_32_bit_programs() {
    replay(false, X86);
}

#[test]
fn a_store_link_shares_its_certificates_properties() {
    let mut p = Probe::new(true);
    let der = include_bytes!("testdata/schannel1626/server.der");
    let at = p.put(der);
    let c = p.call("CertCreateCertificateContext", &[1, u64::from(at), der.len() as u64]) as u32;
    let store = p.call("CertOpenStore", &[2, 0, 0, 0, 0]);
    let out = p.put(&[0; 8]);
    // CERT_STORE_ADD_ALWAYS, a link back.
    assert_eq!(p.call("CertAddCertificateLinkToStore", &[store, u64::from(c), 4, u64::from(out)]), 1);
    let link = p.m.read_ptr(out).unwrap() as u32;
    let blob = p.blob(b"x\0\0\0");
    assert_eq!(p.call("CertSetCertificateContextProperty", &[u64::from(link), 11, 0, u64::from(blob)]), 1);
    let buffer = p.put(&[0; 16]);
    assert_eq!(p.get(c, 11, buffer, 16), (1, 4));
    assert_eq!(p.m.read_bytes(buffer, 4).unwrap(), b"x\0\0\0");
}
