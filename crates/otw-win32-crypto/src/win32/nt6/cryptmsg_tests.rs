//! CryptMsgOpenToDecode, CryptMsgUpdate and CryptMsgGetParam replayed
//! against what Windows answered (chain1610 round r1718, run 51380707289,
//! `testdata/chain1610-r1718-windows.txt` and its 32-bit twin, the msg
//! cases): a PE's signature (`trust/testdata/signed32.exe`), whole, in two
//! updates, with a type given, cut short; a certificates-only PKCS #7;
//! bytes that are none. Left out, not answered as Windows does yet: a
//! decoded SignedData's signer structures and hashes (CMSG_SIGNER_INFO_PARAM
//! and the others the skipped lines name) and CertOpenStore of a message.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{call, last_error, x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("testdata/chain1610-r1718-windows.txt");
const X86: &str = include_str!("testdata/chain1610-r1718-x86-windows.txt");
const SIGNED_PE: &[u8] = include_bytes!("../trust/testdata/signed32.exe");

/// The parameters a decoded SignedData does not answer as Windows yet.
const NOT_YET: [&str; 6] = ["signer-info", "signer-cert-info", "computed-hash", "encrypted-digest", "signer-hash-alg", "cms-signer-info"];

/// The PE's PKCS #7 as the probe takes it: the certificate table's first
/// entry, its DER's own length.
fn pe_signature() -> &'static [u8] {
    let word = |at: usize| u32::from_le_bytes(SIGNED_PE[at..at + 4].try_into().unwrap()) as usize;
    let lfanew = word(0x3C);
    let magic = u16::from_le_bytes([SIGNED_PE[lfanew + 24], SIGNED_PE[lfanew + 25]]);
    let dir = lfanew + 24 + if magic == 0x20B { 112 } else { 96 } + 4 * 8;
    let p = &SIGNED_PE[word(dir) + 8..];
    let length = if p[1] & 0x80 != 0 {
        let k = (p[1] & 0x7F) as usize;
        p[2..2 + k].iter().fold(0usize, |a, &b| a << 8 | b as usize) + 2 + k
    } else {
        p[1] as usize + 2
    };
    &p[..length]
}

struct Probe {
    ctx: ApiContext,
    m: Sparse,
    next: u32,
    lines: Vec<String>,
}

impl Probe {
    fn put(&mut self, bytes: &[u8]) -> u32 {
        let at = self.next;
        self.m.write_bytes(at, bytes).unwrap();
        self.next += (bytes.len() as u32 + 15) & !15;
        at
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.ctx.shared.borrow_mut().last_error = 0xDEAD;
        call(&self.ctx, &mut self.m, name, args)
    }

    fn last(&self, ok: u64) -> u32 {
        if ok != 0 { 0 } else { last_error(&self.ctx) }
    }

    /// The probe's msg_param.
    fn param(&mut self, message: u32, what: &str, parameter: u32, index: u32) {
        let size = self.put(&[0; 4]);
        let ok = self.call("CryptMsgGetParam", &[u64::from(message), u64::from(parameter), u64::from(index), 0, u64::from(size)]);
        let n = self.m.read_u32(size).unwrap();
        let mut line = format!(" param {what} ret={ok} size={n} last=0x{:x}", self.last(ok));
        if ok != 0 && n != 0 {
            let out = self.put(&vec![0; n as usize]);
            self.call("CryptMsgGetParam", &[u64::from(message), u64::from(parameter), u64::from(index), u64::from(out), u64::from(size)]);
            let data = self.m.read_bytes(out, n as usize).unwrap();
            if n == 4 {
                line += &format!(" dword={}", u32::from_le_bytes(data[..4].try_into().unwrap()));
            } else if parameter == 4 {
                let text = data.split(|&b| b == 0).next().unwrap_or_default();
                line += &format!(" text={}", String::from_utf8_lossy(text));
            }
        }
        self.lines.push(line);
    }

    /// The probe's msg_case, without the parameters not answered yet once
    /// decoded and without its store of the message.
    fn case(&mut self, what: &str, data: &[u8], kind: u32, pieces: u32) {
        let ok = self.call("CryptMsgOpenToDecode", &[0x1_0001, 0, u64::from(kind), 0, 0, 0]);
        self.lines.push(format!("msg {what} size={} type={kind} open={} last=0x{:x}", data.len(), (ok != 0) as u32, self.last(ok)));
        let message = ok as u32;
        let at = self.put(data);
        let size = data.len() as u64;
        self.param(message, "type-before", 1, 0);
        let ok = if pieces > 1 {
            let ok = self.call("CryptMsgUpdate", &[u64::from(message), u64::from(at), size / 2, 0]);
            let line = format!(" update first ret={ok} last=0x{:x}", self.last(ok));
            self.lines.push(line);
            self.param(message, "type-half", 1, 0);
            self.param(message, "signers-half", 5, 0);
            self.call("CryptMsgUpdate", &[u64::from(message), u64::from(at) + size / 2, size - size / 2, 1])
        } else {
            self.call("CryptMsgUpdate", &[u64::from(message), u64::from(at), size, 1])
        };
        let line = format!(" update ret={ok} last=0x{:x}", self.last(ok));
        self.lines.push(line);
        let decoded = ok != 0;
        let again = self.call("CryptMsgUpdate", &[u64::from(message), u64::from(at), size, 1]);
        let line = format!(" update-again ret={again} last=0x{:x}", self.last(again));
        self.lines.push(line);
        let params: [(&str, u32, u32); 16] = [
            ("type", 1, 0),
            ("content", 2, 0),
            ("inner-type", 4, 0),
            ("signers", 5, 0),
            ("signer-info", 6, 0),
            ("signer-info-1", 6, 1),
            ("signer-cert-info", 7, 0),
            ("certs", 11, 0),
            ("cert-0", 12, 0),
            ("cert-9", 12, 9),
            ("crls", 13, 0),
            ("version", 30, 0),
            ("computed-hash", 22, 0),
            ("encrypted-digest", 27, 0),
            ("signer-hash-alg", 8, 0),
            ("cms-signer-info", 39, 0),
        ];
        for (name, parameter, index) in params {
            if !(decoded && NOT_YET.contains(&name)) {
                self.param(message, name, parameter, index);
            }
        }
        let ok = self.call("CryptMsgClose", &[u64::from(message)]);
        self.lines.push(format!(" close ret={ok} last=0x{:x}", last_error(&self.ctx)));
    }
}

/// The kept msg cases, without what `case` leaves out.
fn kept(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut decoded = false;
    let lines = text.lines().skip_while(|l| !l.starts_with("msg pe size=")).take_while(|l| !l.starts_with("msg open-"));
    for line in lines {
        if line.starts_with("msg ") {
            decoded = false;
        } else if line.starts_with(" update ret=1") {
            decoded = true;
        }
        let name = line.strip_prefix(" param ").and_then(|l| l.split(' ').next()).unwrap_or("");
        if line.starts_with(" msg-store ") || (decoded && NOT_YET.contains(&name)) {
            continue;
        }
        out.push(line.to_string());
    }
    out
}

fn replay(text: &str, wide: bool) {
    let (ctx, m) = if wide { x64() } else { x86() };
    let mut p = Probe { ctx, m, next: 0x7000_0000, lines: Vec::new() };
    let signature = pe_signature();
    let saved = super::super::certstore::pkcs7(&[include_bytes!("testdata/chain1610/root.der"), include_bytes!("testdata/chain1610/ca.der")]);
    let junk = [0x30, 0x03, 0x02, 0x01];
    p.case("pe", signature, 0, 1);
    p.case("pe-pieces", signature, 0, 2);
    p.case("pe-signed", signature, 2, 1);
    p.case("pe-data", signature, 1, 1);
    p.case("pe-truncated", &signature[..signature.len() / 2], 0, 1);
    p.case("pkcs7-store", &saved, 0, 1);
    p.case("junk", &junk, 0, 1);
    p.case("empty", &[], 0, 1);
    let windows = kept(text);
    for (index, (ours, windows)) in p.lines.iter().zip(&windows).enumerate() {
        assert_eq!(ours, windows, "{}-bit, line {}", if wide { 64 } else { 32 }, index + 1);
    }
    assert_eq!(p.lines.len(), windows.len());
    // Without PKCS_7_ASN_ENCODING: E_INVALIDARG.
    for (what, encoding) in [("encoding0", 0), ("x509-only", 1)] {
        let ok = p.call("CryptMsgOpenToDecode", &[encoding, 0, 0, 0, 0, 0]);
        let line = format!("msg open-{what} ret={ok} last=0x{:x}", last_error(&p.ctx));
        assert!(text.lines().any(|l| l == line), "{line}");
    }
}

#[test]
fn messages_decode_as_windows_decoded_them_64_bit() {
    replay(X64, true);
}

#[test]
fn messages_decode_as_windows_decoded_them_32_bit() {
    replay(X86, false);
}
