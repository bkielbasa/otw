//! A 64-bit program's store names, certificates, blobs, structures and
//! outs above 4 GiB (#2157): CertOpenStore read its provider's name at the
//! low half of the pointer, and the store functions read and wrote their
//! pointers so. Each case runs twice, the program's memory below 4 GiB and
//! above it: the same answers, and nothing written in the low 64 KiB.
//!
//! [`Twin`] and [`both`] are the other crypto modules' high tests' too.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::wintrust::{layout, F};
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::crt::TestDir;
use crate::win32::nt6::testing::{Calls, High, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// Where the program's memory is in the run above 4 GiB, and below.
pub(crate) const HIGH_BASE: u64 = 0x8_0000_0000;
const LOW_BASE: u64 = 0x7000_0000;

pub(crate) const ROOT: &[u8] = include_bytes!("testdata/chain1610/root.der");
pub(crate) const CA: &[u8] = include_bytes!("testdata/chain1610/ca.der");
pub(crate) const SERVER: &[u8] = include_bytes!("testdata/chain1610/server.der");

enum Mem {
    Low(Calls),
    High(High),
}

/// A 64-bit process whose own memory (what [`Twin::put`] gives) is below
/// 4 GiB or above it; OTW's blocks are below it in both.
pub(crate) struct Twin {
    pub ctx: ApiContext,
    mem: Mem,
    next: u64,
    pub base: u64,
}

impl Twin {
    pub fn new(high: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let (mem, base) = if high { (Mem::High(High::new()), HIGH_BASE) } else { (Mem::Low(Calls::new(Sparse::new(8))), LOW_BASE) };
        Self { ctx, mem, next: base, base }
    }

    pub fn m(&mut self) -> &mut dyn GuestMemory {
        match &mut self.mem {
            Mem::Low(m) => m,
            Mem::High(m) => m,
        }
    }

    /// `bytes` in the program's memory.
    pub fn put(&mut self, bytes: &[u8]) -> u64 {
        let at = self.next;
        self.m().write_bytes_at(at, bytes).unwrap();
        self.next += (bytes.len().max(1) as u64 + 15) & !15;
        at
    }

    pub fn room(&mut self, size: usize) -> u64 {
        self.put(&vec![0; size])
    }

    pub fn text(&mut self, text: &str) -> u64 {
        self.put(&[text.as_bytes(), &[0]].concat())
    }

    pub fn wide(&mut self, text: &str) -> u64 {
        self.put(&crate::win32::nt6::testing::wide(text))
    }

    pub fn pointers(&mut self, values: &[u64]) -> u64 {
        self.put(&values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>())
    }

    /// A blob {cbData, pbData} of `bytes` (none: NULL and 0).
    pub fn blob(&mut self, bytes: Option<&[u8]>) -> u64 {
        let (size, at) = match bytes {
            Some(bytes) => (bytes.len() as u64, self.put(bytes)),
            None => (0, 0),
        };
        self.pointers(&[size, at])
    }

    /// A structure of `fields` (64-bit layout) with `values` by field.
    pub fn structure(&mut self, fields: &[F], values: &[(usize, u64)]) -> u64 {
        let (offsets, size) = layout(fields, true);
        let at = self.room(size);
        let kinds: Vec<&F> = fields.iter().filter(|f| !matches!(f, F::Align)).collect();
        for &(index, value) in values {
            let field = at + offsets[index] as u64;
            match kinds[index] {
                F::P | F::T => self.m().write_u64_at(field, value).unwrap(),
                _ => self.m().write_u32_at(field, value as u32).unwrap(),
            }
        }
        at
    }

    pub fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let memory: &mut dyn GuestMemory = match &mut self.mem {
            Mem::Low(m) => m,
            Mem::High(m) => m,
        };
        let outcome = SystemCalls::call(&self.ctx, memory, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    pub fn crypt32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call("CRYPT32.dll", name, args)
    }

    pub fn u32_at(&mut self, at: u64) -> u32 {
        self.m().read_u32_at(at).unwrap()
    }

    pub fn ptr_at(&mut self, at: u64) -> u64 {
        self.m().read_u64_at(at).unwrap()
    }

    pub fn bytes_at(&mut self, at: u64, size: usize) -> Vec<u8> {
        self.m().read_bytes_at(at, size).unwrap()
    }

    pub fn text_at(&mut self, at: u64, wide: bool) -> String {
        crate::win32::nt6::read_text_at(self.m(), at, wide)
    }

    pub fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    pub fn dead(&self) {
        self.ctx.shared.borrow_mut().last_error = 0xDEAD;
    }

    /// Where `at` is in the program's memory: its offset there, or "otw"
    /// for one of OTW's blocks (below 4 GiB in both runs), "null" for 0.
    pub fn place(&self, at: u64) -> String {
        match at {
            0 => "null".into(),
            at if at >= self.base && at < self.base + 0x1000_0000 => format!("+{:#x}", at - self.base),
            at if at < 1 << 32 => "otw".into(),
            at => format!("cut? {at:#x}"),
        }
    }

    /// The program's callbacks give `result`; the calls made since the
    /// last look, each its whole address and arguments.
    pub fn answer(&mut self, result: u64) {
        match &mut self.mem {
            Mem::Low(m) => m.result = result,
            Mem::High(m) => m.low.result = result,
        }
    }

    pub fn take_calls(&mut self) -> Vec<(u64, Vec<u64>)> {
        match &mut self.mem {
            Mem::Low(m) => core::mem::take(&mut m.calls),
            Mem::High(m) => m.take_calls(),
        }
    }

    fn low_half_untouched(&self) {
        if let Mem::High(m) = &self.mem {
            let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
            assert!(written.is_empty(), "written at the low halves: {written:x?}");
        }
    }
}

/// `scenario` run with the program's memory below 4 GiB and above it: the
/// same lines, and nothing written in the low 64 KiB in the run above.
pub(crate) fn both(scenario: impl Fn(&mut Twin) -> Vec<String>) -> Vec<String> {
    let low = scenario(&mut Twin::new(false));
    let mut high = Twin::new(true);
    let lines = scenario(&mut high);
    assert_eq!(lines, low, "above 4 GiB as below it");
    high.low_half_untouched();
    lines
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// CERT_CONTEXT's (64-bit) pbCertEncoded, cbCertEncoded, pCertInfo and
/// hCertStore.
pub(crate) fn context_fields(t: &mut Twin, context: u64) -> (u64, u32, u64, u64) {
    (t.ptr_at(context + 8), t.u32_at(context + 16), t.ptr_at(context + 24), t.ptr_at(context + 32))
}

/// A memory store holding `der` (from the program's memory): the store
/// and the context in it.
pub(crate) fn store_with(t: &mut Twin, der: &[u8]) -> (u64, u64) {
    let store = t.crypt32("CertOpenStore", &[2, 0, 0, 0, 0]);
    let (at, out) = (t.put(der), t.room(8));
    assert_eq!(t.crypt32("CertAddEncodedCertificateToStore", &[store, 1, at, der.len() as u64, 4, out]), 1);
    let context = t.ptr_at(out);
    (store, context)
}

/// The certificates a store enumerates.
fn count(t: &mut Twin, store: u64) -> u32 {
    let (mut n, mut previous) = (0, 0);
    loop {
        previous = t.crypt32("CertEnumCertificatesInStore", &[store, previous]);
        if previous == 0 {
            return n;
        }
        n += 1;
    }
}

#[test]
fn stores_opened_by_names_above_4_gib_are_the_ones_named() {
    let _drive = TestDir::drive("certstore-high2157");
    both(|t| {
        let mut lines = Vec::new();
        // The provider by its name, the name above 4 GiB: its low half
        // was read before.
        let name = t.text("Memory");
        let store = t.crypt32("CertOpenStore", &[name, 0, 0, 0, 0]);
        lines.push(format!("memory-by-name {} count={}", t.place(store), count(t, store)));
        // A system store by number and by name, its store's name above.
        let (root, root_a) = (t.wide("ROOT"), t.text("ROOT"));
        let flags = 1 << 16 | 0xC000;
        let by_number = t.crypt32("CertOpenStore", &[10, 0, 0, flags, root]);
        let provider = t.text("System");
        let by_name = t.crypt32("CertOpenStore", &[provider, 0, 0, flags, root]);
        let w = t.crypt32("CertOpenSystemStoreW", &[0, root]);
        let a = t.crypt32("CertOpenSystemStoreA", &[0, root_a]);
        for (what, store) in [("system-10", by_number), ("system-name", by_name), ("system-w", w), ("system-a", a)] {
            lines.push(format!("{what} {} count={}", t.place(store), if store == 0 { 0 } else { count(t, store) }));
        }
        assert!(by_number != 0 && by_name != 0 && w != 0 && a != 0, "{lines:?}");
        assert_eq!(t.crypt32("CertCloseStore", &[by_name, 0]), 1);
        // I_CertProtectFunction's outs: NULL and 0, written whole.
        let (data, size) = (t.put(&[0xEE; 8]), t.put(&[0xEE; 4]));
        assert_eq!(t.crypt32("I_CertProtectFunction", &[1, 0, 0, 0, 0, data, size]), 1);
        lines.push(format!("protect data={:#x} size={:#x}", t.ptr_at(data), t.u32_at(size)));
        lines
    });
}

#[test]
fn certificates_blobs_and_outs_above_4_gib_are_whole() {
    let lines = both(|t| {
        let mut lines = Vec::new();
        let (store, context) = store_with(t, SERVER);
        let (encoded, size, info, held_in) = context_fields(t, context);
        lines.push(format!("added {} encoded={} size={size} store-same={}", t.place(context), t.place(encoded), (held_in == store) as u32));
        assert_eq!(t.bytes_at(encoded, size as usize), SERVER);
        // Into a second store, the out above.
        let other = t.crypt32("CertOpenStore", &[2, 0, 0, 0, 0]);
        let out = t.room(8);
        assert_eq!(t.crypt32("CertAddCertificateContextToStore", &[other, context, 4, out]), 1);
        let copy = t.ptr_at(out);
        lines.push(format!("copied {} count={}", t.place(copy), count(t, other)));
        // Found by a subject's text and by a SHA-1 blob above.
        let subject = t.wide("server");
        let found = t.crypt32("CertFindCertificateInStore", &[store, 1, 0, 0x8_0007, subject, 0]);
        let hash = crate::win32::cryptapi::sha1(SERVER);
        let blob = t.blob(Some(&hash));
        let by_hash = t.crypt32("CertFindCertificateInStore", &[store, 1, 0, 0x1_0000, blob, 0]);
        lines.push(format!("found subject={} hash={}", t.place(found), t.place(by_hash)));
        assert!(found != 0 && by_hash != 0);
        // Saved to memory: the blob and its bytes above.
        let blob = t.blob(None);
        assert_eq!(t.crypt32("CertSaveStore", &[store, 0x1_0001, 2, 2, blob, 0]), 1);
        let needed = t.u32_at(blob);
        let room = t.room(needed as usize);
        t.m().write_u64_at(blob + 8, room).unwrap();
        assert_eq!(t.crypt32("CertSaveStore", &[store, 0x1_0001, 2, 2, blob, 0]), 1);
        let saved = t.u32_at(blob);
        let bytes = t.bytes_at(room, saved as usize);
        lines.push(format!("saved {needed} {saved} {}", hex(&bytes[..8])));
        assert!(bytes.windows(SERVER.len()).any(|w| w == SERVER), "the certificate in the PKCS #7");
        // The public key's hash, its CERT_PUBLIC_KEY_INFO and what it
        // points to copied above (CERT_INFO's at 96 in a 64-bit process).
        let oid = { let at = t.ptr_at(info + 96); t.text_at(at, false) };
        let parameters = { let (n, at) = (t.u32_at(info + 104), t.ptr_at(info + 112)); t.bytes_at(at, n as usize) };
        let key = { let (n, at) = (t.u32_at(info + 120), t.ptr_at(info + 128)); t.bytes_at(at, n as usize) };
        let (oid_at, parameters_at, key_at) = (t.text(&oid), t.put(&parameters), t.put(&key));
        let public = t.pointers(&[oid_at, parameters.len() as u64, parameters_at, key.len() as u64, key_at, 0]);
        let (hash_at, size_at) = (t.room(20), t.put(&20u32.to_le_bytes()));
        assert_eq!(t.crypt32("CryptHashPublicKeyInfo", &[0, 0x8004, 0, 1, public, hash_at, size_at]), 1);
        lines.push(format!("key-hash {} {}", t.u32_at(size_at), hex(&t.bytes_at(hash_at, 20))));
        // The subject's key identifier is the same hash.
        let identifier = { let (n, at) = (t.room(4), t.room(64)); t.m().write_u32_at(n, 64).unwrap(); (t.crypt32("CertGetCertificateContextProperty", &[context, 20, at, n]), at, n) };
        if identifier.0 == 1 {
            let n = t.u32_at(identifier.2) as usize;
            lines.push(format!("key-identifier {}", hex(&t.bytes_at(identifier.1, n))));
        }
        assert_eq!(t.crypt32("CertDeleteCertificateFromStore", &[copy]), 1);
        lines.push(format!("deleted count={}", count(t, other)));
        assert_eq!(t.crypt32("CertCloseStore", &[store, 0]), 1);
        lines
    });
    assert!(lines.iter().any(|l| l.starts_with("key-hash 20 ")), "{lines:?}");
}
