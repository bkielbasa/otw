//! The calls `scripts/windows-oracle/pfx2634.c` made made again (#2634)
//! and compared with what Windows printed (`testdata/pfx2634-windows.txt`),
//! for 32- and 64-bit programs, on files of the same make
//! (`trust::pkcs12`'s tests'). One difference: a certificate whose key
//! Windows put in a key container (its property 2, or 5) comes without it,
//! as OTW keeps no private keys (#1762).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{x64, x86, Sparse};
use crate::win32::cng_kdf::HashAlg;
use crate::win32::trust::pkcs12::tests::{Make, Scheme};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("testdata/pfx2634-windows.txt");
const LEAF: &[u8] = include_bytes!("testdata/chain1610/server.der");
const CA: &[u8] = include_bytes!("testdata/chain1610/ca.der");

const BLOB: u32 = 0x1000;
const PASSWORD: u32 = 0x1100;
const SIZE: u32 = 0x1200;
const OUT: u32 = 0x1300;
const FILE: u32 = 0x4000;
const UNI: &str = "za\u{17C}\u{F3}\u{142}\u{107}";

/// The last place `needle` is at.
fn last(bytes: &[u8], needle: &[u8]) -> usize {
    bytes.windows(needle.len()).rposition(|w| w == needle).unwrap()
}

/// The probe's file `name`, made as `pfx2634-make.sh` makes it.
fn made(name: &str) -> Vec<u8> {
    let (name, mac) = name.strip_suffix(" without its MAC").map_or((name, true), |n| (n, false));
    let (aes, des) = (Scheme::Aes(42, 9), Scheme::Pbe(3));
    let mut make = Make { password: Some("otw"), certificates: vec![(LEAF, None, true)], key: true, certificate_scheme: des, key_scheme: des, mac: Some(HashAlg::Sha1) };
    match name {
        "des" => make.certificates[0].1 = Some("OTW 2634"),
        "aes" => {
            make.certificates[0].1 = Some("OTW 2634");
            (make.certificate_scheme, make.key_scheme, make.mac) = (aes, aes, Some(HashAlg::Sha256));
        }
        "sha512" => (make.certificate_scheme, make.mac) = (aes, Some(HashAlg::Sha512)),
        "rc2" => make.certificate_scheme = Scheme::Pbe(6),
        "rc4" => make.certificate_scheme = Scheme::Pbe(1),
        "chain" => make.certificates = vec![(LEAF, Some("leafname"), true), (CA, Some("caname"), false)],
        "certonly" => {
            make.certificates[0].2 = false;
            make.key = false;
        }
        "keyonly" => make.certificates.clear(),
        "plaincert" => make.certificate_scheme = Scheme::Plain,
        "nomacplain" => (make.certificate_scheme, make.key_scheme, make.mac) = (Scheme::Plain, Scheme::Plain, None),
        "empty" => make.password = Some(""),
        "emptyaes" => (make.password, make.certificate_scheme, make.mac) = (Some(""), aes, Some(HashAlg::Sha256)),
        "unides" => make.password = Some(UNI),
        "uniaes" => (make.password, make.certificate_scheme, make.mac) = (Some(UNI), aes, Some(HashAlg::Sha256)),
        _ => panic!("no file {name}"),
    }
    if !mac {
        make.mac = None;
    }
    make.bytes()
}

/// `bytes` with the byte at `at` made `value`.
fn with(mut bytes: Vec<u8>, at: usize, value: u8) -> Vec<u8> {
    bytes[at] = value;
    bytes
}

/// What the probe calls `what`: a file, whole or broken as it breaks it.
fn file(what: &str) -> Vec<u8> {
    const SHA1: &[u8] = &[0x2B, 0x0E, 0x03, 0x02, 0x1A];
    const TRIPLE_DES: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x01, 0x03];
    const X509: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x16, 0x01];
    const BAG: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x0C, 0x0A, 0x01];
    let first = |bytes: &[u8]| bytes.windows(TRIPLE_DES.len()).position(|w| w == TRIPLE_DES).unwrap();
    let flipped = |bytes: Vec<u8>, at: usize| {
        let value = bytes[at] ^ 1;
        with(bytes, at, value)
    };
    let des = made("des");
    let n = des.len();
    let digest = last(&des, SHA1) + 9;
    let clear = made("nomacplain");
    let certificate = last(&clear, X509);
    match what {
        "no bytes, null" | "no bytes" => Vec::new(),
        "one byte" => des[..1].to_vec(),
        "an empty sequence" => vec![0x30, 0],
        "text" => b"not a PKCS #12 file at all".to_vec(),
        "half" => des[..n / 2].to_vec(),
        "one byte short" => des[..n - 1].to_vec(),
        "16 bytes after it" => [des, vec![0; 16]].concat(),
        "version 2" => with(des, 6, 2),
        "version 4" => with(des, 6, 4),
        "a bit of the content" => flipped(des, n / 2),
        "a bit of the MAC" => flipped(des, digest),
        "a MAC of an unknown hash" => with(des, digest - 5, 0x7A),
        "another count" => flipped(des, n - 1),
        "des without its MAC, the certificates' cipher unknown" => {
            let bytes = made("des without its MAC");
            let at = first(&bytes) + 9;
            with(bytes, at, 0x77)
        }
        "des without its MAC, the cipher's parameters wrong" => {
            let bytes = made("des without its MAC");
            let at = first(&bytes) + 10;
            with(bytes, at, 0x31)
        }
        "in the clear, the certificate no SEQUENCE" => with(clear, certificate + 18, 0x31),
        "in the clear, a certificate of another kind" => with(clear, certificate + 9, 2),
        "in the clear, the certificate no OCTET STRING" => with(clear, certificate + 14, 5),
        "in the clear, the key's bag of another kind" => {
            let at = last(&clear, BAG) + 10;
            with(clear, at, 9)
        }
        "in the clear, the safe no SEQUENCE" => with(clear, 30, 0x31),
        name => made(name),
    }
}

struct Process {
    ctx: ApiContext,
    m: Sparse,
}

impl Process {
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        crate::win32::nt6::call(&self.ctx, &mut self.m, name, args).unwrap_or_else(|| panic!("{name} not handled")).wide.unwrap()
    }

    fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// The blob of `bytes`, `password` (by the probe's name for it) and
    /// the last error set as the probe sets it.
    fn hand(&mut self, bytes: &[u8], password: &str) -> [u64; 2] {
        self.m.write_u32(BLOB, bytes.len() as u32).unwrap();
        self.m.write_ptr_at((BLOB + self.m.ptr_size()).into(), if bytes.is_empty() { 0 } else { FILE.into() }).unwrap();
        self.m.write_bytes(FILE, bytes).unwrap();
        let text = match password {
            "wrong" => "nope",
            "empty" | "null" => "",
            "uni" => UNI,
            other => other,
        };
        self.m.write_bytes(PASSWORD, &super::super::testing::wide(text)).unwrap();
        self.ctx.shared.borrow_mut().last_error = 0x1234;
        [BLOB.into(), if password == "null" { 0 } else { PASSWORD.into() }]
    }

    /// The property `id` of `context`, None if it has none.
    fn property(&mut self, context: u64, id: u64) -> Option<Vec<u8>> {
        self.m.write_u32(SIZE, 0x400).unwrap();
        let ok = self.call("CertGetCertificateContextProperty", &[context, id, OUT.into(), SIZE.into()]);
        let size = self.m.read_u32(SIZE).unwrap() as usize;
        (ok != 0).then(|| self.m.read_bytes(OUT, size).unwrap())
    }

    /// The certificates of `store`: each context, in order.
    fn contexts(&mut self, store: u64) -> Vec<u64> {
        let mut out = Vec::new();
        loop {
            let context = self.call("CertEnumCertificatesInStore", &[store, out.last().copied().unwrap_or(0)]);
            if context == 0 {
                return out;
            }
            out.push(context);
        }
    }

    /// The probe's `show`.
    fn show(&mut self, store: u64) -> Vec<String> {
        let contexts = self.contexts(store);
        let end = self.error();
        let mut lines = Vec::new();
        for &context in &contexts {
            let der = super::super::wintrust::context_certificate(&mut self.m, context);
            let mut line = format!("  cert otw2634 {}: properties", if der == LEAF { "leaf" } else { "ca" });
            let mut id = 0;
            loop {
                id = self.call("CertEnumCertificateContextProperties", &[context, id]);
                if id == 0 {
                    break;
                }
                line += &format!(" {id}");
            }
            lines.push(line);
            if let Some(name) = self.property(context, 11) {
                let units: Vec<u16> = name.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                lines.push(format!("    friendly name \"{}\" size {}", String::from_utf16_lossy(&units).trim_end_matches('\0'), name.len()));
            }
        }
        lines.push(format!("  certs {}, then err {end:08x}", contexts.len()));
        lines
    }

    /// The call `line` of the probe made again: its lines.
    fn again(&mut self, line: &str) -> Vec<String> {
        let (call, _) = line.rsplit_once(": ").unwrap();
        if let Some(what) = call.strip_prefix("is ") {
            let [blob, _] = self.hand(&file(what), "null");
            let ret = self.call("PFXIsPFXBlob", &[blob]);
            return vec![format!("{call}: ret {ret} err {:08x}", self.error())];
        }
        let (verb, rest) = call.split_once(' ').unwrap();
        if verb == "marker" {
            return vec![self.marker(call)];
        }
        let (rest, flags) = rest.rsplit_once(" flags ").unwrap();
        let (what, password) = rest.rsplit_once(" pw ").unwrap();
        let flags = u64::from_str_radix(flags, 16).unwrap();
        let [blob, password] = self.hand(&file(what), password);
        if verb == "verify" {
            let ret = self.call("PFXVerifyPassword", &[blob, password, flags]);
            return vec![format!("{call}: ret {ret} err {:08x}", self.error())];
        }
        let store = self.call("PFXImportCertStore", &[blob, password, flags]);
        let mut lines = vec![format!("{call}: ret {} err {:08x}", if store == 0 { "null" } else { "store" }, self.error())];
        if store != 0 {
            lines.extend(self.show(store));
            assert_eq!(self.call("CertCloseStore", &[store, 0]), 1);
        }
        lines
    }

    fn pointer(&mut self, at: u32) -> u64 {
        self.m.read_ptr_at(at.into()).unwrap()
    }

    fn marker(&mut self, call: &str) -> String {
        let [blob, password] = self.hand(&made("des"), "otw");
        let store = self.call("PFXImportCertStore", &[blob, password, 0x400]);
        let context = self.contexts(store)[0];
        self.property(context, 2).unwrap();
        let names = [OUT, OUT + self.m.ptr_size()].map(|at| {
            let at = self.pointer(at);
            super::super::read_text_at(&mut self.m, at, true)
        });
        format!("{call}: \"{}\" \"{}\"", names[0], names[1])
    }

    /// CryptAcquireCertificatePrivateKey as the probe's `acquire`: its
    /// result, last error, handle, key spec and whether to free it.
    fn acquire(&mut self, context: u64, flags: u64) -> (u64, u32, u64, u32, u32) {
        let (handle, spec, frees) = (OUT, OUT + 8, OUT + 12);
        self.m.write_bytes(OUT, &[0x55; 16]).unwrap();
        let ok = self.call("CryptAcquireCertificatePrivateKey", &[context, flags | 0x40, 0, handle.into(), spec.into(), frees.into()]);
        (ok, self.error(), self.pointer(handle), self.m.read_u32(spec).unwrap(), self.m.read_u32(frees).unwrap())
    }
}

fn processes() -> [Process; 2] {
    [x64(), x86()].map(|(ctx, m)| Process { ctx, m })
}

/// Windows' line as OTW's: without the property of a key it kept.
fn without_kept_key(line: &str, import: &str) -> String {
    let kept = import.rsplit_once(" flags ").is_some_and(|(_, rest)| u32::from_str_radix(rest.split(':').next().unwrap(), 16).unwrap() & 0xC00 == 0);
    match line.split_once(": properties") {
        Some((name, ids)) if kept => {
            let ids: Vec<&str> = ids.split_whitespace().filter(|id| !matches!(*id, "2" | "5")).collect();
            format!("{name}: properties{}", ids.iter().map(|id| format!(" {id}")).collect::<String>())
        }
        _ => line.into(),
    }
}

#[test]
fn the_calls_answer_as_windows() {
    for mut p in processes() {
        let mut lines = WINDOWS.lines().filter(|l| !l.starts_with('#')).peekable();
        let mut calls = 0;
        while let Some(call) = lines.next() {
            let mut expected = vec![call.to_string()];
            while let Some(line) = lines.next_if(|l| l.starts_with(' ')) {
                expected.push(without_kept_key(line, call));
            }
            assert_eq!(p.again(call), expected);
            calls += 1;
        }
        assert_eq!(calls, 109);
    }
}

/// A certificate whose key OTW could not keep says it has none; one whose
/// key was left in the file names a provider there is not, as on Windows
/// (the probe's `acquire` lines of `flags 400`).
#[test]
fn a_key_not_kept_is_not_named() {
    const NO_KEY: u32 = 0x8009_200B;
    for mut p in processes() {
        for flags in [0, 0x100, 0x8000, 0x8200] {
            let [blob, password] = p.hand(&made("des"), "otw");
            let store = p.call("PFXImportCertStore", &[blob, password, flags]);
            let context = p.contexts(store)[0];
            for id in [1, 2, 5, 6, 78] {
                assert_eq!(p.property(context, id), None, "{flags:#x}: property {id}");
            }
            for acquire in [0, 0x1_0000, 0x2_0001] {
                assert_eq!(p.acquire(context, acquire), (0, NO_KEY, 0, 0, 0));
            }
        }
        let [blob, password] = p.hand(&made("des"), "otw");
        let store = p.call("PFXImportCertStore", &[blob, password, 0x400]);
        let context = p.contexts(store)[0];
        assert_eq!(p.acquire(context, 0), (0, 0x8009_0014, 0, 0, 0));
        assert_eq!(p.acquire(context, 0x1_0000), (0, 0xC000_0225, 0, u32::MAX, 0));
        assert_eq!(p.acquire(context, 0x2_0001), (0, 0xC000_0225, 0, u32::MAX, 0));
    }
}

/// A 64-bit program's blob, file and password above 4 GiB.
#[test]
fn a_file_above_4_gib_is_read_whole() {
    use super::super::certstore::high_tests::both;
    let lines = both(|t| {
        let file = made("des");
        let blob = t.blob(Some(&file));
        let (right, wrong) = (t.wide("otw"), t.wide("nope"));
        let mut lines = vec![format!("is {}", t.crypt32("PFXIsPFXBlob", &[blob]))];
        for password in [right, wrong] {
            lines.push(format!("verify {} {:x}", t.crypt32("PFXVerifyPassword", &[blob, password, 0]), t.error()));
        }
        let store = t.crypt32("PFXImportCertStore", &[blob, right, 0]);
        lines.push(format!("import {}", t.crypt32("CertEnumCertificatesInStore", &[store, 0]) != 0));
        lines
    });
    assert_eq!(lines, ["is 1", "verify 1 0", "verify 0 56", "import true"]);
}
