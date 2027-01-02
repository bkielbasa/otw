//! Unreadable and partially unreadable hash inputs (#2992): replayed
//! against `scripts/windows-oracle/hash2992.c` (`testdata/hash2992-windows.txt`,
//! Server 2025 and 2022, x86 and x64) and above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::kernel::memory::{FullRegisters, Registers, Resume};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("testdata/hash2992-windows.txt");
const PAGE: u64 = 0x1000;
const SENTINEL: u32 = 0x1234;
const NOWHERE: u64 = 0x77;

const TIB: u32 = 0x7FF0_0000;
const STACK_BASE: u64 = 0x0010_0000;
const STACK_TOP: u64 = 0x0011_0000;
const SP: u32 = 0x0010_FF00;
const BACK: u64 = 0x0040_1000;
const DISPATCHER32: u32 = 0x7700_0010;
const VEH: u64 = 0x0040_7000;

const WORK: u64 = 0x0020_0000;
const PAIR_RES: u64 = 0x0030_0000;
const PAIR_NA: u64 = 0x0032_0000;
const UNMAPPED_RES: u64 = 0x0050_0000;
const UNMAPPED_NA: u64 = 0x0052_0000;

const KEY16: [u8; 16] = [
    0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6,
    0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f, 0x3c,
];
const IV12: [u8; 12] = [
    0xe0, 0xe0, 0x0f, 0x19, 0xfe, 0xd7, 0xba, 0x01,
    0x36, 0xa7, 0x97, 0xf3,
];
const MSG_ABC: &[u8] = b"abc";
const MAC_KEY: &[u8] = b"key";
const MSG_PRE: &[u8] = b"X";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Raised {
    code: u32,
    op: u64,
    addr: u64,
}

/// Guest memory with explicit 4 KiB page mappings: any unmapped page
/// fails `read_bytes` / `read_bytes_at` with `None` (including a read
/// that starts in a mapped page and crosses into an unmapped one).
struct Mapped {
    pages: BTreeMap<u64, Box<[u8; PAGE as usize]>>,
    x64: bool,
    sp: u32,
    next_region: u32,
    resume: Option<Resume>,
    raised: Option<Raised>,
}

impl Mapped {
    fn new(x64: bool) -> Self {
        let mut m = Self {
            pages: BTreeMap::new(),
            x64,
            sp: SP,
            next_region: 0x3000_0000,
            resume: None,
            raised: None,
        };
        m.map_page(u64::from(TIB), 0);
        for p in (STACK_BASE..STACK_TOP).step_by(PAGE as usize) {
            m.map_page(p, 0);
        }
        m.map_page(WORK, 0);
        m.map_page(WORK + PAGE, 0);
        // Only the first page of each pair is mapped; +0x1000 is not.
        m.map_page(PAIR_RES, b'a');
        m.map_page(PAIR_NA, b'a');

        if !x64 {
            let _ = m.write_u32(TIB, u32::MAX);
            let _ = m.write_u32(TIB + 4, STACK_TOP as u32);
            let _ = m.write_u32(TIB + 8, STACK_BASE as u32);
            let _ = m.write_u32(TIB + 0x18, TIB);
        }
        m
    }

    fn map_page(&mut self, base: u64, fill: u8) {
        assert_eq!(base % PAGE, 0);
        self.pages.insert(base, Box::new([fill; PAGE as usize]));
    }
}

impl GuestMemory for Mapped {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }

    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(u64::from(va), bytes)
    }

    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }

    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        if len == 0 {
            return Some(Vec::new());
        }
        let end = va.checked_add(len as u64)?;
        let mut out = Vec::with_capacity(len);
        let mut cur = va;
        while cur < end {
            let page_base = cur & !(PAGE - 1);
            let offset = (cur - page_base) as usize;
            let take = ((PAGE as usize) - offset).min((end - cur) as usize);
            let page = self.pages.get(&page_base)?;
            out.extend_from_slice(&page[offset..offset + take]);
            cur += take as u64;
        }
        Some(out)
    }

    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        if bytes.is_empty() {
            return Some(());
        }
        let end = va.checked_add(bytes.len() as u64)?;
        // Verify every page is mapped before writing.
        let mut check = va & !(PAGE - 1);
        while check < end {
            if !self.pages.contains_key(&check) {
                return None;
            }
            check = check.checked_add(PAGE)?;
        }
        let mut cur = va;
        let mut done = 0;
        while cur < end {
            let page_base = cur & !(PAGE - 1);
            let offset = (cur - page_base) as usize;
            let take = ((PAGE as usize) - offset).min(bytes.len() - done);
            let page = self.pages.get_mut(&page_base)?;
            page[offset..offset + take].copy_from_slice(&bytes[done..done + take]);
            cur += take as u64;
            done += take;
        }
        Some(())
    }

    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let at = self.next_region;
        let aligned = (size + 0xFFF) & !0xFFF;
        for off in (0..u64::from(aligned)).step_by(PAGE as usize) {
            self.map_page(u64::from(at) + off, 0);
        }
        self.next_region = self.next_region.checked_add((aligned + 0xFFFF) & !0xFFFF)?;
        Some(at)
    }

    fn current_tib(&self) -> u32 {
        TIB
    }

    fn exception_dispatcher(&self) -> Option<u32> {
        (!self.x64).then_some(DISPATCHER32)
    }

    fn registers(&mut self) -> Option<Registers> {
        Some(Registers {
            esp: self.sp,
            ebp: self.sp.wrapping_add(0x20),
            ..Registers::default()
        })
    }

    fn full_registers(&mut self) -> Option<FullRegisters> {
        let mut full = FullRegisters::default();
        full.gpr[4] = u64::from(self.sp);
        full.gpr[5] = u64::from(self.sp.wrapping_add(0x20));
        full.rip = BACK;
        full.eflags = 0x202;
        Some(full)
    }

    fn request_resume(&mut self, resume: Resume) {
        self.resume = Some(resume);
    }

    fn resume_pending(&self) -> bool {
        self.resume.is_some()
    }

    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        if func == VEH {
            let pointers = args.first().copied().unwrap_or(0);
            if self.x64 {
                let record = self.read_u64_at(pointers)?;
                let code = self.read_u32_at(record)?;
                let count = self.read_u32_at(record + 0x18)?;
                let op = if count >= 1 { self.read_u64_at(record + 0x20)? } else { 99 };
                let addr = if count >= 2 { self.read_u64_at(record + 0x28)? } else { 0 };
                self.raised = Some(Raised { code, op, addr });
            } else {
                let record = u64::from(self.read_u32_at(pointers)?);
                let code = self.read_u32_at(record)?;
                let count = self.read_u32_at(record + 0x10)?;
                let op = if count >= 1 { u64::from(self.read_u32_at(record + 0x14)?) } else { 99 };
                let addr = if count >= 2 { u64::from(self.read_u32_at(record + 0x18)?) } else { 0 };
                self.raised = Some(Raised { code, op, addr });
            }
        }
        Some(0)
    }

    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(u64::from(func), args)
    }

    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.call_guest_at(u64::from(func), &wide).map(|v| v as u32)
    }
}

struct Harness {
    ctx: ApiContext,
    m: Mapped,
    x64: bool,
    next: u64,
    abc: u64,
    mac_key: u64,
    key16: u64,
    iv12: u64,
    pre: u64,
    bogus: u64,
    opened_sha256: u64,
}

#[derive(Debug)]
struct CallResult {
    value: u64,
    err: u32,
    raised: Option<Raised>,
    exit_code: Option<u32>,
}

impl Harness {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Mapped::new(x64);
        let heap_page = u64::from(ctx.shared.borrow_mut().heap.alloc(16).unwrap()) & !(PAGE - 1);
        for off in 0..4 {
            m.map_page(heap_page + off * PAGE, 0);
        }
        let mut h = Self {
            ctx,
            m,
            x64,
            next: WORK,
            abc: 0,
            mac_key: 0,
            key16: 0,
            iv12: 0,
            pre: 0,
            bogus: 0,
            opened_sha256: 0,
        };
        assert_ne!(h.invoke("KERNEL32.dll", "AddVectoredExceptionHandler", &[1, VEH]).value, 0);
        h.abc = h.put(MSG_ABC);
        h.mac_key = h.put(MAC_KEY);
        h.key16 = h.put(&KEY16);
        h.iv12 = h.put(&IV12);
        h.pre = h.put(MSG_PRE);
        h.bogus = h.put(&[0; 64]);

        let alg_out = h.alloc(8);
        let sha_name = h.put_wide("SHA256");
        assert_eq!(h.invoke("bcrypt.dll", "BCryptOpenAlgorithmProvider", &[alg_out, sha_name, 0, 0]).value, 0);
        h.opened_sha256 = h.read_ptr(alg_out);
        h
    }

    fn alloc(&mut self, n: usize) -> u64 {
        let at = self.next;
        self.next = (self.next + (n.max(1) as u64) + 15) & !15;
        at
    }

    fn put(&mut self, bytes: &[u8]) -> u64 {
        let at = self.alloc(bytes.len());
        self.m.write_bytes_at(at, bytes).unwrap();
        at
    }

    fn put_wide(&mut self, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.put(&bytes)
    }

    fn read_ptr(&mut self, at: u64) -> u64 {
        if self.x64 {
            self.m.read_u64_at(at).unwrap()
        } else {
            u64::from(self.m.read_u32_at(at).unwrap())
        }
    }

    fn invoke(&mut self, dll: &str, name: &str, args: &[u64]) -> CallResult {
        self.ctx.shared.borrow_mut().last_error = SENTINEL;
        self.m.write_u32(TIB + crate::win32::native::TEB_LAST_ERROR, SENTINEL).unwrap();
        self.m.sp = SP;
        self.m.resume = None;
        self.m.raised = None;
        if self.x64 {
            self.m.write_u64_at(u64::from(SP), BACK).unwrap();
        } else {
            self.m.write_u32(SP, BACK as u32).unwrap();
        }
        let import = ImportName::ByName(name.into());
        let mut outcome: ApiOutcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0)
            .unwrap_or_else(|| panic!("{dll}!{name} not handled"));
        if !self.x64 {
            if let Some(resume) = self.m.resume.take() {
                if resume.eip == DISPATCHER32 {
                    let at_record = self.m.read_u32(resume.esp + 4).unwrap();
                    let at_context = self.m.read_u32(resume.esp + 8).unwrap();
                    self.m.sp = resume.esp;
                    let handlers = SystemCalls::exception_handlers(&self.ctx);
                    outcome = crate::kernel::eh::dispatcher_with(&mut self.m, at_record, at_context, &handlers);
                }
            }
        }
        let value = if self.x64 {
            outcome.wide.unwrap_or(u64::from(outcome.value))
        } else {
            u64::from(outcome.value)
        };
        CallResult {
            value,
            err: self.ctx.shared.borrow().last_error,
            raised: self.m.raised.take(),
            exit_code: outcome.exit_code,
        }
    }

    fn format_addr(&self, addr: u64) -> String {
        if addr == 0 {
            "0".into()
        } else if addr == NOWHERE {
            "0x77".into()
        } else if (UNMAPPED_RES..UNMAPPED_RES + 0x2000).contains(&addr) {
            format!("unmapped_res+{}", addr - UNMAPPED_RES)
        } else if (UNMAPPED_NA..UNMAPPED_NA + 0x1000).contains(&addr) {
            format!("unmapped_na+{}", addr - UNMAPPED_NA)
        } else if (PAIR_RES..PAIR_RES + 0x2000).contains(&addr) {
            format!("pair_res+{}", addr - PAIR_RES)
        } else if (PAIR_NA..PAIR_NA + 0x2000).contains(&addr) {
            format!("pair_na+{}", addr - PAIR_NA)
        } else {
            format!("other({addr:#x})")
        }
    }

    fn make_bcrypt_hash(&mut self, kind: &str, out_slot: u64, iv_name: u64) -> u64 {
        self.m.write_u64_at(out_slot, 0).unwrap();
        let st = match kind {
            "plain" => self.invoke("bcrypt.dll", "BCryptCreateHash", &[self.opened_sha256, out_slot, 0, 0, 0, 0, 0]).value as u32,
            "pseudo" => self.invoke("bcrypt.dll", "BCryptCreateHash", &[0x41, out_slot, 0, 0, 0, 0, 0]).value as u32,
            "reusable" => self.invoke("bcrypt.dll", "BCryptCreateHash", &[0x41, out_slot, 0, 0, 0, 0, 0x20]).value as u32,
            "hmac" => self.invoke("bcrypt.dll", "BCryptCreateHash", &[0xB1, out_slot, 0, 0, self.mac_key, 3, 0]).value as u32,
            "cmac" => self.invoke("bcrypt.dll", "BCryptCreateHash", &[0x101, out_slot, 0, 0, self.key16, 16, 0]).value as u32,
            "gmac_iv" => {
                let s = self.invoke("bcrypt.dll", "BCryptCreateHash", &[0x111, out_slot, 0, 0, self.key16, 16, 0]).value as u32;
                let h = self.read_ptr(out_slot);
                assert_eq!(s, 0);
                assert_eq!(self.invoke("bcrypt.dll", "BCryptSetProperty", &[h, iv_name, self.iv12, 12, 0]).value as u32, 0);
                0
            }
            "gmac_noiv" => self.invoke("bcrypt.dll", "BCryptCreateHash", &[0x111, out_slot, 0, 0, self.key16, 16, 0]).value as u32,
            other => panic!("unknown kind {other}"),
        };
        assert_eq!(st, 0);
        self.read_ptr(out_slot)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn replay_windows(x64: bool) {
    let mut h = Harness::new(x64);
    let slot = h.alloc(8);
    let out = h.alloc(64);
    let len_slot = h.alloc(8);
    let iv_name = h.put_wide("IV");

    let mut actual = Vec::new();

    for kind in ["plain", "pseudo", "reusable", "hmac", "cmac", "gmac_iv", "gmac_noiv"] {
        let dlen: usize = if matches!(kind, "cmac" | "gmac_iv" | "gmac_noiv") { 16 } else { 32 };
        let ref_pre = if kind != "gmac_noiv" {
            let hr = h.make_bcrypt_hash(kind, slot, iv_name);
            assert_eq!(h.invoke("bcrypt.dll", "BCryptHashData", &[hr, h.pre, 1, 0]).value, 0);
            assert_eq!(h.invoke("bcrypt.dll", "BCryptFinishHash", &[hr, out, dlen as u64, 0]).value, 0);
            let digest = h.m.read_bytes_at(out, dlen).unwrap();
            let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[hr]);
            Some(digest)
        } else {
            None
        };

        let cases: [(&str, u64, u64, u64); 16] = [
            ("valid_abc", h.abc, 3, 0),
            ("valid_zero", h.abc, 0, 0),
            ("null_zero", 0, 0, 0),
            ("null_len3", 0, 3, 0),
            ("nowhere_zero", NOWHERE, 0, 0),
            ("nowhere_len3", NOWHERE, 3, 0),
            ("res_zero", UNMAPPED_RES, 0, 0),
            ("res_len3", UNMAPPED_RES, 3, 0),
            ("na_zero", UNMAPPED_NA, 0, 0),
            ("na_len3", UNMAPPED_NA, 3, 0),
            ("cross_res_short", PAIR_RES + PAGE - 3, 6, 0),
            ("cross_na_short", PAIR_NA + PAGE - 3, 6, 0),
            ("cross_res_block", PAIR_RES + PAGE - 80, 100, 0),
            ("bad_flags_valid", h.abc, 3, 1),
            ("bad_flags_null3", 0, 3, 1),
            ("bad_flags_res3", UNMAPPED_RES, 3, 1),
        ];

        for (tag, ptr, len, flags) in cases {
            let hh = h.make_bcrypt_hash(kind, slot, iv_name);
            if ref_pre.is_some() {
                assert_eq!(h.invoke("bcrypt.dll", "BCryptHashData", &[hh, h.pre, 1, 0]).value, 0);
            }
            let res = h.invoke("bcrypt.dll", "BCryptHashData", &[hh, ptr, len, flags]);
            h.m.write_bytes_at(out, &[0xCC; 32]).unwrap();
            let fin = h.invoke("bcrypt.dll", "BCryptFinishHash", &[hh, out, dlen as u64, 0]);
            let fin_text = if let Some(r) = fin.raised {
                format!("fin=raised:{:08x}", r.code)
            } else if fin.value as u32 != 0 {
                format!("fin=st:{:08x}", fin.value as u32)
            } else if ref_pre.as_deref() == Some(h.m.read_bytes_at(out, dlen).unwrap().as_slice()) {
                "fin=unchanged".into()
            } else {
                format!("fin={}", hex(&h.m.read_bytes_at(out, dlen).unwrap()))
            };
            let line = if let Some(r) = res.raised {
                assert_eq!(res.exit_code, Some(r.code));
                // OTW validates the whole buffer before absorbing bytes, so a
                // faulting read leaves the hash unchanged rather than half-fed.
                assert_eq!(fin_text, "fin=unchanged", "bhd {kind} {tag} mutated hash on fault");
                format!("bhd {kind} {tag}: raised {:08x} op={} at={} err={}", r.code, r.op, h.format_addr(r.addr), res.err)
            } else {
                assert_eq!(res.exit_code, None);
                format!("bhd {kind} {tag}: st={:08x} err={} {fin_text}", res.value as u32, res.err)
            };
            let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[hh]);
            actual.push(line);
        }
    }

    // Precedence on BCryptHashData.
    let raw_bhd = |h: &mut Harness, tag: &str, hh: u64, ptr: u64, len: u64, flags: u64| -> String {
        let res = h.invoke("bcrypt.dll", "BCryptHashData", &[hh, ptr, len, flags]);
        if let Some(r) = res.raised {
            format!("bhd_prec {tag}: raised {:08x} op={} at={} err={}", r.code, r.op, h.format_addr(r.addr), res.err)
        } else {
            format!("bhd_prec {tag}: st={:08x} err={}", res.value as u32, res.err)
        }
    };
    let abc = h.abc;
    let bogus = h.bogus;
    actual.push(raw_bhd(&mut h, "nullh_valid", 0, abc, 3, 0));
    actual.push(raw_bhd(&mut h, "nullh_null0", 0, 0, 0, 0));
    actual.push(raw_bhd(&mut h, "nullh_null3", 0, 0, 3, 0));
    actual.push(raw_bhd(&mut h, "nullh_res0", 0, UNMAPPED_RES, 0, 0));
    actual.push(raw_bhd(&mut h, "nullh_res3", 0, UNMAPPED_RES, 3, 0));
    actual.push(raw_bhd(&mut h, "nullh_flags", 0, abc, 3, 1));
    actual.push(raw_bhd(&mut h, "bogush_valid", bogus, abc, 3, 0));
    actual.push(raw_bhd(&mut h, "bogush_null3", bogus, 0, 3, 0));
    actual.push(raw_bhd(&mut h, "bogush_res3", bogus, UNMAPPED_RES, 3, 0));

    let fin_h = h.make_bcrypt_hash("plain", slot, iv_name);
    assert_eq!(h.invoke("bcrypt.dll", "BCryptFinishHash", &[fin_h, out, 32, 0]).value, 0);
    actual.push(raw_bhd(&mut h, "finished_valid3", fin_h, abc, 3, 0));
    actual.push(raw_bhd(&mut h, "finished_valid0", fin_h, abc, 0, 0));
    actual.push(raw_bhd(&mut h, "finished_null0", fin_h, 0, 0, 0));
    actual.push(raw_bhd(&mut h, "finished_null3", fin_h, 0, 3, 0));
    actual.push(raw_bhd(&mut h, "finished_res0", fin_h, UNMAPPED_RES, 0, 0));
    actual.push(raw_bhd(&mut h, "finished_res3", fin_h, UNMAPPED_RES, 3, 0));
    actual.push(raw_bhd(&mut h, "finished_flags", fin_h, abc, 3, 1));
    let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[fin_h]);

    // BCryptHash one-shot.
    let mac_key = h.mac_key;
    let key16 = h.key16;
    let bhash_cases: [(&str, u64, u64, u64, u64, u64, u64, u64, usize); 43] = [
        ("plain_valid", 0x41, 0, 0, abc, 3, out, 32, 32),
        ("plain_valid0", 0x41, 0, 0, abc, 0, out, 32, 32),
        ("plain_null0", 0x41, 0, 0, 0, 0, out, 32, 32),
        ("plain_null3", 0x41, 0, 0, 0, 3, out, 32, 32),
        ("plain_nowhere0", 0x41, 0, 0, NOWHERE, 0, out, 32, 32),
        ("plain_nowhere3", 0x41, 0, 0, NOWHERE, 3, out, 32, 32),
        ("plain_res0", 0x41, 0, 0, UNMAPPED_RES, 0, out, 32, 32),
        ("plain_res3", 0x41, 0, 0, UNMAPPED_RES, 3, out, 32, 32),
        ("plain_na0", 0x41, 0, 0, UNMAPPED_NA, 0, out, 32, 32),
        ("plain_na3", 0x41, 0, 0, UNMAPPED_NA, 3, out, 32, 32),
        ("plain_cross", 0x41, 0, 0, PAIR_RES + PAGE - 3, 6, out, 32, 32),
        ("plain_badlen_res3", 0x41, 0, 0, UNMAPPED_RES, 3, out, 20, 32),
        ("plain_nullout_res3", 0x41, 0, 0, UNMAPPED_RES, 3, 0, 32, 0),
        ("plain_nullout_valid", 0x41, 0, 0, abc, 3, 0, 32, 0),
        ("plain_sec_res3", 0x41, mac_key, 3, UNMAPPED_RES, 3, out, 32, 32),
        ("plain_nullalg_res3", 0, 0, 0, UNMAPPED_RES, 3, out, 32, 32),
        ("plain_bogusalg_res3", bogus, 0, 0, UNMAPPED_RES, 3, out, 32, 32),
        ("hmac_valid", 0xB1, mac_key, 3, abc, 3, out, 32, 32),
        ("hmac_in_null0", 0xB1, mac_key, 3, 0, 0, out, 32, 32),
        ("hmac_in_null3", 0xB1, mac_key, 3, 0, 3, out, 32, 32),
        ("hmac_in_res0", 0xB1, mac_key, 3, UNMAPPED_RES, 0, out, 32, 32),
        ("hmac_in_res3", 0xB1, mac_key, 3, UNMAPPED_RES, 3, out, 32, 32),
        ("hmac_in_cross", 0xB1, mac_key, 3, PAIR_RES + PAGE - 3, 6, out, 32, 32),
        ("hmac_sec_null0", 0xB1, 0, 0, abc, 3, out, 32, 32),
        ("hmac_sec_null3", 0xB1, 0, 3, abc, 3, out, 32, 32),
        ("hmac_sec_res0", 0xB1, UNMAPPED_RES, 0, abc, 3, out, 32, 32),
        ("hmac_sec_res3", 0xB1, UNMAPPED_RES, 3, abc, 3, out, 32, 32),
        ("hmac_sec_cross", 0xB1, PAIR_RES + PAGE - 3, 6, abc, 3, out, 32, 32),
        ("hmac_badlen_res3", 0xB1, mac_key, 3, UNMAPPED_RES, 3, out, 20, 32),
        ("hmac_nullout_res3", 0xB1, mac_key, 3, UNMAPPED_RES, 3, 0, 32, 0),
        ("cmac_valid", 0x101, key16, 16, abc, 3, out, 16, 16),
        ("cmac_in_null0", 0x101, key16, 16, 0, 0, out, 16, 16),
        ("cmac_in_null3", 0x101, key16, 16, 0, 3, out, 16, 16),
        ("cmac_in_res0", 0x101, key16, 16, UNMAPPED_RES, 0, out, 16, 16),
        ("cmac_in_res3", 0x101, key16, 16, UNMAPPED_RES, 3, out, 16, 16),
        ("cmac_in_cross", 0x101, key16, 16, PAIR_RES + PAGE - 3, 6, out, 16, 16),
        ("cmac_sec_null0", 0x101, 0, 0, abc, 3, out, 16, 16),
        ("cmac_sec_null16", 0x101, 0, 16, abc, 3, out, 16, 16),
        ("cmac_sec_res16", 0x101, UNMAPPED_RES, 16, abc, 3, out, 16, 16),
        ("cmac_sec_cross", 0x101, PAIR_RES + PAGE - 8, 16, abc, 3, out, 16, 16),
        ("cmac_badlen_res3", 0x101, key16, 16, UNMAPPED_RES, 3, out, 8, 16),
        ("gmac_in_null3", 0x111, key16, 16, 0, 3, out, 16, 16),
        ("gmac_in_res3", 0x111, key16, 16, UNMAPPED_RES, 3, out, 16, 16),
    ];
    for (tag, alg, sec, slen, inp, ilen, obuf, olen, clen) in bhash_cases {
        h.m.write_bytes_at(out, &[0xCC; 64]).unwrap();
        let res = h.invoke("bcrypt.dll", "BCryptHash", &[alg, sec, slen, inp, ilen, obuf, olen]);
        let mut line = if let Some(r) = res.raised {
            assert_eq!(res.exit_code, Some(r.code));
            format!("bhash {tag}: raised {:08x} op={} at={} err={}", r.code, r.op, h.format_addr(r.addr), res.err)
        } else {
            assert_eq!(res.exit_code, None);
            format!("bhash {tag}: st={:08x} err={}", res.value as u32, res.err)
        };
        if obuf != 0 && clen > 0 {
            let written = h.m.read_bytes_at(obuf, clen).unwrap();
            if written.iter().all(|&b| b == 0xCC) {
                line += " out=unwritten";
            } else {
                line += &format!(" out={}", hex(&written));
            }
        }
        actual.push(line);
    }

    // CryptHashData (ADVAPI32.dll).
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptAcquireContextW", &[slot, 0, 0, 24, 0xF000_0000]).value, 1);
    let prov = h.read_ptr(slot);
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptCreateHash", &[prov, 0x800C, 0, 0, slot]).value, 1);
    let href = h.read_ptr(slot);
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptHashData", &[href, h.pre, 1, 0]).value, 1);
    h.m.write_u32_at(len_slot, 32).unwrap();
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptGetHashParam", &[href, 2, out, len_slot, 0]).value, 1);
    let chd_ref = h.m.read_bytes_at(out, 32).unwrap();
    let _ = h.invoke("ADVAPI32.dll", "CryptDestroyHash", &[href]);

    let chd_cases: [(&str, u64, u64, u64); 17] = [
        ("valid_abc", abc, 3, 0),
        ("valid_zero", abc, 0, 0),
        ("null_zero", 0, 0, 0),
        ("null_len3", 0, 3, 0),
        ("nowhere_zero", NOWHERE, 0, 0),
        ("nowhere_len3", NOWHERE, 3, 0),
        ("res_zero", UNMAPPED_RES, 0, 0),
        ("res_len3", UNMAPPED_RES, 3, 0),
        ("na_zero", UNMAPPED_NA, 0, 0),
        ("na_len3", UNMAPPED_NA, 3, 0),
        ("cross_res_short", PAIR_RES + PAGE - 3, 6, 0),
        ("cross_na_short", PAIR_NA + PAGE - 3, 6, 0),
        ("cross_res_block", PAIR_RES + PAGE - 80, 100, 0),
        ("userdata_flag", abc, 3, 1),
        ("bad_flags_valid", abc, 3, 0x100),
        ("bad_flags_null3", 0, 3, 0x100),
        ("bad_flags_res3", UNMAPPED_RES, 3, 0x100),
    ];
    for (tag, ptr, len, flags) in chd_cases {
        assert_eq!(h.invoke("ADVAPI32.dll", "CryptCreateHash", &[prov, 0x800C, 0, 0, slot]).value, 1);
        let hh = h.read_ptr(slot);
        assert_eq!(h.invoke("ADVAPI32.dll", "CryptHashData", &[hh, h.pre, 1, 0]).value, 1);
        let res = h.invoke("ADVAPI32.dll", "CryptHashData", &[hh, ptr, len, flags]);
        assert_eq!(res.raised, None, "CryptHashData never raises an exception ({tag})");
        assert_eq!(res.exit_code, None);
        h.m.write_bytes_at(out, &[0xCC; 32]).unwrap();
        h.m.write_u32_at(len_slot, 32).unwrap();
        let fok = h.invoke("ADVAPI32.dll", "CryptGetHashParam", &[hh, 2, out, len_slot, 0]).value;
        assert_eq!(fok, 1);
        let got = h.m.read_bytes_at(out, 32).unwrap();
        let fin_text = if got == chd_ref { "fin=unchanged".into() } else { format!("fin={}", hex(&got)) };
        if res.value == 0 {
            assert_eq!(fin_text, "fin=unchanged", "chd {tag} mutated hash on failure");
            actual.push(format!("chd {tag}: ok={} err={:08x}", res.value, res.err));
        } else {
            actual.push(format!("chd {tag}: ok={} err={:08x} {fin_text}", res.value, res.err));
        }
        let _ = h.invoke("ADVAPI32.dll", "CryptDestroyHash", &[hh]);
    }

    // CryptHashData handle/state precedence.
    for (tag, hh, ptr, len, flags) in [
        ("nullh_valid", 0, abc, 3, 0),
        ("nullh_null0", 0, 0, 0, 0),
        ("nullh_null3", 0, 0, 3, 0),
        ("nullh_res0", 0, UNMAPPED_RES, 0, 0),
        ("nullh_res3", 0, UNMAPPED_RES, 3, 0),
        ("bogush_valid", 0xDEAD, abc, 3, 0),
        ("bogush_null3", 0xDEAD, 0, 3, 0),
        ("bogush_res3", 0xDEAD, UNMAPPED_RES, 3, 0),
    ] {
        let res = h.invoke("ADVAPI32.dll", "CryptHashData", &[hh, ptr, len, flags]);
        assert_eq!(res.raised, None, "chd_prec {tag}");
        assert_eq!(res.value, 0, "chd_prec {tag}");
        assert_eq!(res.err, 6, "OTW's ERROR_INVALID_HANDLE on unknown handle ({tag})");
    }

    assert_eq!(h.invoke("ADVAPI32.dll", "CryptCreateHash", &[prov, 0x800C, 0, 0, slot]).value, 1);
    let chd_fin = h.read_ptr(slot);
    h.m.write_u32_at(len_slot, 32).unwrap();
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptGetHashParam", &[chd_fin, 2, out, len_slot, 0]).value, 1);
    for (tag, ptr, len, flags) in [
        ("finished_valid3", abc, 3, 0),
        ("finished_valid0", abc, 0, 0),
        ("finished_null0", 0, 0, 0),
        ("finished_null3", 0, 3, 0),
        ("finished_res0", UNMAPPED_RES, 0, 0),
        ("finished_res3", UNMAPPED_RES, 3, 0),
        ("finished_flags", abc, 3, 0x100),
    ] {
        let res = h.invoke("ADVAPI32.dll", "CryptHashData", &[chd_fin, ptr, len, flags]);
        assert_eq!(res.raised, None, "chd_prec {tag}");
        actual.push(format!("chd_prec {tag}: ok={} err={:08x}", res.value, res.err));
    }
    let _ = h.invoke("ADVAPI32.dll", "CryptDestroyHash", &[chd_fin]);
    let _ = h.invoke("ADVAPI32.dll", "CryptReleaseContext", &[prov, 0]);

    // Compare every emitted line against Windows' kept output (stripping
    // Windows' mid-memcpy `fin=...` suffix on lines where BCryptHashData or
    // CryptHashData failed/faulted, since OTW validates before mutating).
    let windows_lines: Vec<String> = WINDOWS
        .lines()
        .filter(|l| *l != "done" && !l.starts_with("chd_prec nullh_") && !l.starts_with("chd_prec bogush_"))
        .map(|l| {
            if (l.starts_with("bhd ") && l.contains(": raised "))
                || (l.starts_with("chd ") && l.contains(": ok=0 "))
            {
                l.rsplit_once(" fin=").map_or(l, |(head, _)| head).to_string()
            } else {
                l.to_string()
            }
        })
        .collect();
    assert_eq!(actual.len(), windows_lines.len(), "x64={x64}");
    for (got, want) in actual.iter().zip(windows_lines.iter()) {
        assert_eq!(got, want, "x64={x64}");
    }
}

#[test]
fn replay_windows_hash2992_32_bit() {
    replay_windows(false);
}

#[test]
fn replay_windows_hash2992_64_bit() {
    replay_windows(true);
}

#[test]
fn empty_hash_never_succeeds_with_empty_digest_on_unreadable_input() {
    for x64 in [false, true] {
        let mut h = Harness::new(x64);
        let slot = h.alloc(8);
        let out = h.alloc(64);
        let len_slot = h.alloc(8);
        let iv_name = h.put_wide("IV");

        // Fresh plain SHA-256, HMAC-SHA256, and CryptoAPI SHA-256 with no
        // prior bytes: an unmapped or page-crossing buffer must not succeed.
        for kind in ["plain", "reusable", "hmac", "cmac", "gmac_iv"] {
            for (ptr, len, want_addr) in [
                (0, 4, 0),
                (UNMAPPED_RES, 4, UNMAPPED_RES),
                (PAIR_RES + PAGE - 2, 4, PAIR_RES + PAGE),
            ] {
                let hh = h.make_bcrypt_hash(kind, slot, iv_name);
                let res = h.invoke("bcrypt.dll", "BCryptHashData", &[hh, ptr, len, 0]);
                assert_eq!(
                    res.raised,
                    Some(Raised { code: 0xC000_0005, op: 0, addr: want_addr }),
                    "x64={x64} kind={kind} ptr={ptr:#x}"
                );
                let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[hh]);
            }
        }

        // One-shot BCryptHash on unmapped and page-crossing input: faults, out untouched.
        for (alg, sec, slen, olen) in [(0x41u64, 0u64, 0u64, 32u64), (0xB1, h.mac_key, 3, 32), (0x101, h.key16, 16, 16)] {
            for (ptr, len, want_addr) in [
                (0, 4, 0),
                (UNMAPPED_RES, 4, UNMAPPED_RES),
                (PAIR_RES + PAGE - 2, 4, PAIR_RES + PAGE),
            ] {
                h.m.write_bytes_at(out, &[0xCC; 64]).unwrap();
                let res = h.invoke("bcrypt.dll", "BCryptHash", &[alg, sec, slen, ptr, len, out, olen]);
                assert_eq!(res.raised, Some(Raised { code: 0xC000_0005, op: 0, addr: want_addr }));
                assert_eq!(h.m.read_bytes_at(out, olen as usize).unwrap(), vec![0xCC; olen as usize]);
            }
        }

        // CryptHashData on a brand-new hash: fails (NTE_BAD_DATA for NULL,
        // ERROR_INVALID_PARAMETER for unmapped/crossing), never succeeds.
        assert_eq!(h.invoke("ADVAPI32.dll", "CryptAcquireContextW", &[slot, 0, 0, 24, 0xF000_0000]).value, 1);
        let prov = h.read_ptr(slot);
        for (ptr, len, want_err) in [
            (0, 4, 0x8009_0005),
            (UNMAPPED_RES, 4, 87),
            (PAIR_RES + PAGE - 2, 4, 87),
        ] {
            assert_eq!(h.invoke("ADVAPI32.dll", "CryptCreateHash", &[prov, 0x800C, 0, 0, slot]).value, 1);
            let hh = h.read_ptr(slot);
            let res = h.invoke("ADVAPI32.dll", "CryptHashData", &[hh, ptr, len, 0]);
            assert_eq!((res.value, res.err, res.raised), (0, want_err, None));
            let _ = h.invoke("ADVAPI32.dll", "CryptDestroyHash", &[hh]);
        }
        let _ = h.invoke("ADVAPI32.dll", "CryptReleaseContext", &[prov, 0]);
        let _ = len_slot;
    }
}

#[test]
fn high_64_bit_pointers_above_4_gib_read_and_fault_at_whole_addresses() {
    let mut h = Harness::new(true);
    // 0x8_0000_0000 has low 32-bit half 0: mapped and readable, never NULL.
    // 0x9_0000_0000 is mapped, 0x9_0000_1000 is unmapped (page crossing).
    // 0xA_0000_0000 has low 32-bit half 0 and is unmapped!
    const HIGH_OK: u64 = 0x8_0000_0000;
    const HIGH_PAIR: u64 = 0x9_0000_0000;
    const HIGH_UNMAPPED: u64 = 0xA_0000_0000;

    h.m.map_page(HIGH_OK, 0);
    h.m.write_bytes_at(HIGH_OK, b"abc").unwrap();
    h.m.map_page(HIGH_PAIR, b'z');

    let slot = h.alloc(8);
    let out = h.alloc(64);
    let len_slot = h.alloc(8);
    let iv_name = h.put_wide("IV");

    // 1. Mapped pointer at 0x8_0000_0000 (low half 0) hashes "abc", not NULL.
    for kind in ["plain", "hmac"] {
        let hh = h.make_bcrypt_hash(kind, slot, iv_name);
        let res = h.invoke("bcrypt.dll", "BCryptHashData", &[hh, HIGH_OK, 3, 0]);
        assert_eq!((res.value, res.raised), (0, None));
        assert_eq!(h.invoke("bcrypt.dll", "BCryptFinishHash", &[hh, out, 32, 0]).value, 0);
        let got = hex(&h.m.read_bytes_at(out, 32).unwrap());
        if kind == "plain" {
            assert_eq!(got, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        } else {
            assert_eq!(got, "9c196e32dc0175f86f4b1cb89289d6619de6bee699e4c378e68309ed97a1a6ab");
        }
        let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[hh]);
    }

    // 2. Unmapped 0xA_0000_0000 and page-crossing 0x9_0000_0FFD report the
    //    full 64-bit faulting address in ExceptionInformation[1].
    for kind in ["plain", "hmac", "cmac"] {
        for (ptr, len, want_addr) in [
            (HIGH_UNMAPPED, 3, HIGH_UNMAPPED),
            (HIGH_PAIR + PAGE - 3, 6, HIGH_PAIR + PAGE),
        ] {
            let hh = h.make_bcrypt_hash(kind, slot, iv_name);
            assert_eq!(h.invoke("bcrypt.dll", "BCryptHashData", &[hh, HIGH_UNMAPPED, 0, 0]).value, 0);
            let res = h.invoke("bcrypt.dll", "BCryptHashData", &[hh, ptr, len, 0]);
            assert_eq!(
                res.raised,
                Some(Raised { code: 0xC000_0005, op: 0, addr: want_addr }),
                "kind={kind} ptr={ptr:#x}"
            );
            let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[hh]);
        }
    }

    // 3. BCryptHash with high unmapped and page-crossing input and secret.
    for (alg, sec, slen, inp, ilen, olen, want_addr) in [
        (0x41u64, 0, 0, HIGH_UNMAPPED, 3, 32, HIGH_UNMAPPED),
        (0x41, 0, 0, HIGH_PAIR + PAGE - 3, 6, 32, HIGH_PAIR + PAGE),
        (0xB1, h.mac_key, 3, HIGH_UNMAPPED, 3, 32, HIGH_UNMAPPED),
        (0xB1, HIGH_UNMAPPED, 3, HIGH_OK, 3, 32, HIGH_UNMAPPED),
        (0x101, HIGH_PAIR + PAGE - 8, 16, HIGH_OK, 3, 16, HIGH_PAIR + PAGE),
    ] {
        let res = h.invoke("bcrypt.dll", "BCryptHash", &[alg, sec, slen, inp, ilen, out, olen]);
        assert_eq!(res.raised, Some(Raised { code: 0xC000_0005, op: 0, addr: want_addr }));
    }

    // 4. CryptHashData at 0x8_0000_0000 succeeds ("abc"); at 0xA_0000_0000
    //    (low half 0, non-NULL!) fails with ERROR_INVALID_PARAMETER (87),
    //    not NTE_BAD_DATA; page-crossing at 0x9_0000_0FFD also fails with 87.
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptAcquireContextW", &[slot, 0, 0, 24, 0xF000_0000]).value, 1);
    let prov = h.read_ptr(slot);
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptCreateHash", &[prov, 0x800C, 0, 0, slot]).value, 1);
    let hh = h.read_ptr(slot);
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptHashData", &[hh, HIGH_OK, 3, 0]).value, 1);
    let res_unmapped = h.invoke("ADVAPI32.dll", "CryptHashData", &[hh, HIGH_UNMAPPED, 3, 0]);
    assert_eq!((res_unmapped.value, res_unmapped.err, res_unmapped.raised), (0, 87, None));
    let res_cross = h.invoke("ADVAPI32.dll", "CryptHashData", &[hh, HIGH_PAIR + PAGE - 3, 6, 0]);
    assert_eq!((res_cross.value, res_cross.err, res_cross.raised), (0, 87, None));
    h.m.write_u32_at(len_slot, 32).unwrap();
    assert_eq!(h.invoke("ADVAPI32.dll", "CryptGetHashParam", &[hh, 2, out, len_slot, 0]).value, 1);
    assert_eq!(hex(&h.m.read_bytes_at(out, 32).unwrap()), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let _ = h.invoke("ADVAPI32.dll", "CryptDestroyHash", &[hh]);
    let _ = h.invoke("ADVAPI32.dll", "CryptReleaseContext", &[prov, 0]);
}

#[test]
fn multi_chunk_inputs_past_64_kib_hash_whole_or_fault_at_the_unmapped_page() {
    for x64 in [false, true] {
        let mut h = Harness::new(x64);
        const BIG: u64 = 0x0600_0000;
        // Map 17 pages (68 KiB = 69_632 bytes), leaving page 17 (`+0x11000`) unmapped.
        for i in 0..17 {
            h.m.map_page(BIG + i * PAGE, b'B');
        }
        let slot = h.alloc(8);
        let out = h.alloc(64);
        let iv_name = h.put_wide("IV");

        // 70_000 bytes crosses into the unmapped page at BIG + 0x11000.
        let hh = h.make_bcrypt_hash("plain", slot, iv_name);
        let res = h.invoke("bcrypt.dll", "BCryptHashData", &[hh, BIG, 70_000, 0]);
        assert_eq!(
            res.raised,
            Some(Raised { code: 0xC000_0005, op: 0, addr: BIG + 17 * PAGE }),
            "x64={x64}"
        );
        let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[hh]);

        // Map page 17 too: all 70_000 bytes are now readable and match
        // hashing the same 70_000 'B's in two smaller calls.
        h.m.map_page(BIG + 17 * PAGE, b'B');
        let whole = h.make_bcrypt_hash("plain", slot, iv_name);
        assert_eq!(h.invoke("bcrypt.dll", "BCryptHashData", &[whole, BIG, 70_000, 0]).value, 0);
        assert_eq!(h.invoke("bcrypt.dll", "BCryptFinishHash", &[whole, out, 32, 0]).value, 0);
        let got_whole = h.m.read_bytes_at(out, 32).unwrap();

        let split = h.make_bcrypt_hash("plain", slot, iv_name);
        assert_eq!(h.invoke("bcrypt.dll", "BCryptHashData", &[split, BIG, 35_000, 0]).value, 0);
        assert_eq!(h.invoke("bcrypt.dll", "BCryptHashData", &[split, BIG + 35_000, 35_000, 0]).value, 0);
        assert_eq!(h.invoke("bcrypt.dll", "BCryptFinishHash", &[split, out, 32, 0]).value, 0);
        let got_split = h.m.read_bytes_at(out, 32).unwrap();
        assert_eq!(got_whole, got_split, "x64={x64}");

        let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[whole]);
        let _ = h.invoke("bcrypt.dll", "BCryptDestroyHash", &[split]);
    }
}

