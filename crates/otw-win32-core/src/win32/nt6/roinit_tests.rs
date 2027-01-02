//! Apartments made by RoInitialize and ended by RoUninitialize, beside
//! CoInitializeEx, OleInitialize, CoIncrementMTAUsage, CoGetApartmentType,
//! CoGetContextToken, RoGetActivationFactory, RoActivateInstance, the
//! thread's error and inter-apartment proxies (#2721), step by step as
//! Windows answered (`scripts/windows-oracle/roinit2721.cpp`, run
//! 53296173010, Server 2025 and 2022, x64 and x86, all four alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::apartment_world::{iid, World, OUT, PERSIST};
use crate::win32::nt6::git;
use crate::win32::nt6::rterror::IID_ERROR_INFO;
use crate::win32::nt6::testing::High;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("testdata/roinit2721-windows.txt");

const AT: u64 = 0x2_0000;
const TEXT_AT: u64 = 0x3_0000;
const COOKIE_AT: u64 = 0x4_0000;
const IID_ACTIVATION_FACTORY: [u8; 16] = [0x35, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_PERSIST: [u8; 16] = [0x0C, 0x01, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

fn own_has(w: &mut World, kind: u64, slot: u64, args: &[u64]) -> Option<u64> {
    (kind == PERSIST && slot == 0 && git::guid_at(w, args[1]) == IID_ERROR_INFO).then(|| {
        w.objects.get_mut(&args[0]).unwrap().refs += 1;
        w.put(args[2], args[0]);
        0
    })
}

struct Process {
    w: World,
    own: u64,
    cookie: u64,
    stream: u64,
    proxy: u64,
}

impl Process {
    fn new(ptr_size: u32) -> Self {
        let mut w = World::new(ptr_size);
        w.ctx.shared.borrow_mut().main_thread = 1;
        w.thread = 1;
        w.hook = Some(own_has);
        let own = w.object();
        Self { w, own, cookie: 0, stream: 0, proxy: 0 }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let wide = self.w.ptr_size() == 8;
        let ctx = self.w.ctx.clone();
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&ctx, &mut self.w, dll, &import, &Args::from_wide(args, wide), 0)
            .unwrap_or_else(|| panic!("{dll}!{name}"));
        assert_eq!(outcome.arg_count, args.len(), "{dll}!{name}");
        if wide { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn hstring(&mut self, token: &str) -> u64 {
        if token == "-" {
            return 0;
        }
        let mut bytes: Vec<u8> = token.encode_utf16().flat_map(u16::to_le_bytes).collect();
        bytes.extend([0, 0]);
        self.w.write_bytes(TEXT_AT as u32, &bytes).unwrap();
        self.w.put(OUT, 0);
        assert_eq!(self.call("combase.dll", "WindowsCreateString", &[TEXT_AT, token.len() as u64, OUT]), 0);
        self.w.get(OUT)
    }

    fn shape(&mut self, at: u64) -> &'static str {
        match self.w.get(at) {
            0x77 => "unwritten",
            0 => "null",
            _ => "some",
        }
    }

    fn bstr_tag(&mut self, at: u64) -> String {
        let bstr = self.w.get(at);
        if bstr == 0 {
            return String::new();
        }
        let length = self.w.read_u32(bstr as u32 - 4).unwrap();
        let bytes = self.w.read_bytes(bstr as u32, length as usize).unwrap();
        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let text = String::from_utf16(&units).unwrap();
        let ctx = self.w.ctx.clone();
        crate::win32::ole::free_bstr(&ctx, bstr);
        if text.starts_with("my") { text } else { "other".into() }
    }

    fn step(&mut self, words: &[&str]) -> String {
        let hex = |i: usize| u64::from_str_radix(words[i], 16).unwrap();
        match words[0] {
            "roinit" => format!("{:08x}", self.call("combase.dll", "RoInitialize", &[hex(1)])),
            "rouninit" => {
                self.call("combase.dll", "RoUninitialize", &[]);
                "done".into()
            }
            "coinit" => format!("{:08x}", self.call("OLE32.dll", "CoInitializeEx", &[0, hex(1)])),
            "couninit" => {
                self.call("OLE32.dll", "CoUninitialize", &[]);
                "done".into()
            }
            "oleinit" => format!("{:08x}", self.call("OLE32.dll", "OleInitialize", &[0])),
            "oleuninit" => {
                self.call("OLE32.dll", "OleUninitialize", &[]);
                "done".into()
            }
            "inc" => {
                self.w.put(COOKIE_AT, 0);
                let hr = self.call("OLE32.dll", "CoIncrementMTAUsage", &[COOKIE_AT]);
                self.cookie = self.w.get(COOKIE_AT);
                format!("{hr:08x} {}", if self.cookie != 0 { "set" } else { "null" })
            }
            "dec" => format!("{:08x}", self.call("OLE32.dll", "CoDecrementMTAUsage", &[self.cookie])),
            "apt" => {
                self.w.write_u32(AT as u32, u32::MAX).unwrap();
                self.w.write_u32(AT as u32 + 4, 77).unwrap();
                let hr = self.call("OLE32.dll", "CoGetApartmentType", &[AT, AT + 4]);
                let kind = self.w.read_u32(AT as u32).unwrap() as i32;
                let qualifier = self.w.read_u32(AT as u32 + 4).unwrap() as i32;
                format!("{hr:08x}/{kind}/{qualifier}")
            }
            "ctxtoken" => {
                self.w.put(OUT, 0x77);
                let hr = self.call("OLE32.dll", "CoGetContextToken", &[OUT]);
                format!("{hr:08x} {}", self.shape(OUT))
            }
            "factory" | "wrongiid" => {
                let hs = self.hstring(words[1]);
                let wanted = if words[0] == "factory" { &IID_ACTIVATION_FACTORY } else { &IID_PERSIST };
                self.w.write_bytes(AT as u32, wanted).unwrap();
                self.w.put(OUT, 0x77);
                let hr = self.call("combase.dll", "RoGetActivationFactory", &[hs, AT, OUT]);
                self.call("combase.dll", "WindowsDeleteString", &[hs]);
                format!("{hr:08x} {}", self.shape(OUT))
            }
            "activate" => {
                let hs = self.hstring(words[1]);
                self.w.put(OUT, 0x77);
                let hr = self.call("combase.dll", "RoActivateInstance", &[hs, OUT]);
                self.call("combase.dll", "WindowsDeleteString", &[hs]);
                format!("{hr:08x} {}", self.shape(OUT))
            }
            "originate" => {
                let hs = self.hstring(words[2]);
                let ok = self.call("combase.dll", "RoOriginateError", &[hex(1), hs]);
                self.call("combase.dll", "WindowsDeleteString", &[hs]);
                format!("{ok}")
            }
            "restricted" => {
                self.w.put(OUT, 0x77);
                let hr = self.call("combase.dll", "GetRestrictedErrorInfo", &[OUT]);
                let info = self.w.get(OUT);
                if info == 0 || info == 0x77 {
                    return format!("{hr:08x} {}", self.shape(OUT));
                }
                for i in 0..4 {
                    self.w.put(AT + 8 * i, 0);
                }
                self.w.api("RtError_GetErrorDetails", &[info, AT, AT + 8, AT + 16, AT + 24]);
                let err = self.w.read_u32(AT as u32 + 8).unwrap();
                let _ = self.bstr_tag(AT);
                let tag = self.bstr_tag(AT + 16);
                let _ = self.bstr_tag(AT + 24);
                let left = self.w.api("RtError_Release", &[info]);
                format!("{hr:08x} {err:08x} {tag} left {left}")
            }
            "putinfo" => {
                let info = if words[1] == "own" { self.own } else { 0 };
                format!("{:08x}", self.call("OLEAUT32.dll", "SetErrorInfo", &[0, info]))
            }
            "errorinfo" => {
                self.w.put(OUT, 0x77);
                let hr = self.call("OLEAUT32.dll", "GetErrorInfo", &[0, OUT]);
                let shape = self.shape(OUT);
                let got = self.w.get(OUT);
                if got != 0 && got != 0x77 {
                    let ctx = self.w.ctx.clone();
                    crate::win32::nt6::com::reference(&ctx, &mut self.w, got, -1);
                }
                format!("{hr:08x} {shape}")
            }
            "own" => self.w.refs(self.own).to_string(),
            "marshal" => {
                let stream = self.w.stream();
                let hr = self.w.api("CoMarshalInterface", &[stream, iid("unknown"), self.own, 3, 0, 0]);
                self.w.rewind(stream);
                self.stream = stream;
                format!("{hr:08x} {}", if hr == 0 { "some" } else { "null" })
            }
            "unmarshal" => {
                self.w.put(OUT, 0);
                let hr = self.w.api("CoUnmarshalInterface", &[self.stream, iid("unknown"), OUT]);
                self.proxy = self.w.get(OUT);
                self.stream = 0;
                let kind = if self.proxy == 0 { "null" } else if self.proxy == self.own { "direct" } else { "proxy" };
                format!("{hr:08x} {kind}")
            }
            "callproxy" => {
                self.w.write_bytes(AT as u32, &IID_ERROR_INFO).unwrap();
                self.w.put(OUT, 0);
                let hr = self.w.api("OleProxy_0", &[self.proxy, AT, OUT]);
                let got = self.w.get(OUT);
                format!("{hr:08x} {}", if got != 0 { "some" } else { "null" })
            }
            "releaseproxy" => {
                let left = self.w.api("OleProxy_2", &[self.proxy]);
                self.proxy = 0;
                left.to_string()
            }
            other => panic!("{other}"),
        }
    }
}

#[test]
fn ro_initialize_and_uninitialize_manage_apartments_and_errors_as_on_windows() {
    for ptr_size in [8, 4] {
        let mut process = Process::new(ptr_size);
        let (mut scenario, mut steps) = ("", 0);
        for line in WINDOWS.lines() {
            if line.starts_with('#') {
                process = Process::new(ptr_size);
                scenario = line;
                continue;
            }
            let (step, answer) = line.split_once(" = ").unwrap();
            let mut words: Vec<&str> = step.split(' ').collect();
            process.w.thread = match words[0] {
                "other" => {
                    words.remove(0);
                    2
                }
                "third" => {
                    words.remove(0);
                    3
                }
                _ => 1,
            };
            assert_eq!(process.step(&words), answer, "{scenario}: {step} ({ptr_size})");
            steps += 1;
        }
        assert!(steps > 300, "{steps}");
    }
}

#[test]
fn both_widths_have_ro_initialize_and_uninitialize_in_combase_and_winrt_apiset() {
    for (name, count) in [
        ("RoInitialize", 1),
        ("RoUninitialize", 0),
        ("RoGetActivationFactory", 3),
        ("RoActivateInstance", 2),
    ] {
        let import = ImportName::ByName(name.into());
        for dll in ["combase.dll", "api-ms-win-core-winrt-l1-1-0.dll"] {
            assert_eq!(crate::win32::arg_count(dll, &import), Some(count), "32-bit {dll}!{name}");
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            assert_eq!(crate::win32::x64::arg_count(&ctx, dll, &import), Some(count), "64-bit {dll}!{name}");
        }
    }
}

#[test]
fn empty_class_missing_out_and_implicit_mta_match_windows() {
    // Scenarios 47, 48, 53-56 of roinit2721.cpp (run 53296173010).
    const E_POINTER: u64 = 0x8000_4003;
    for ptr_size in [8, 4] {
        let mut p = Process::new(ptr_size);
        // Without an apartment: NULL out is checked first (Windows faults;
        // OTW answers E_POINTER), empty class is CO_E_NOTINITIALIZED, and
        // the thread's error stays.
        assert_eq!(p.step(&["originate", "80004005", "my-err"]), "1");
        let hs = p.hstring("My.Class2721");
        p.w.write_bytes(AT as u32, &IID_ACTIVATION_FACTORY).unwrap();
        assert_eq!(p.call("combase.dll", "RoGetActivationFactory", &[hs, AT, 0]), E_POINTER);
        assert_eq!(p.call("combase.dll", "RoActivateInstance", &[hs, 0]), E_POINTER);
        assert_eq!(p.step(&["factory", "-"]), "800401f0 null");
        assert_eq!(p.step(&["activate", "-"]), "800401f0 null");
        assert_eq!(p.step(&["restricted"]), "00000000 80004005 my-err left 0");

        // Another thread in STA alone gives no implicit MTA.
        p.w.thread = 2;
        assert_eq!(p.step(&["roinit", "0"]), "00000000");
        p.w.thread = 1;
        assert_eq!(p.step(&["factory", "My.Class2721"]), "800401f0 null");
        assert_eq!(p.step(&["activate", "My.Class2721"]), "800401f0 null");
        p.w.thread = 2;
        assert_eq!(p.step(&["factory", "My.Class2721"]), "80040154 null");
        assert_eq!(p.step(&["rouninit"]), "done");

        // Another thread in MTA (or CoIncrementMTAUsage) gives the implicit
        // MTA: unregistered class is REGDB_E_CLASSNOTREG, empty class is
        // E_INVALIDARG, NULL out is E_POINTER, and the error stays.
        p.w.thread = 2;
        assert_eq!(p.step(&["roinit", "1"]), "00000000");
        p.w.thread = 1;
        assert_eq!(p.step(&["apt"]), "00000000/1/1");
        assert_eq!(p.step(&["originate", "80004005", "my-err"]), "1");
        assert_eq!(p.step(&["factory", "My.Class2721"]), "80040154 null");
        assert_eq!(p.step(&["activate", "My.Class2721"]), "80040154 null");
        assert_eq!(p.step(&["factory", "-"]), "80070057 null");
        assert_eq!(p.step(&["activate", "-"]), "80070057 null");
        assert_eq!(p.call("combase.dll", "RoGetActivationFactory", &[hs, AT, 0]), E_POINTER);
        assert_eq!(p.call("combase.dll", "RoActivateInstance", &[hs, 0]), E_POINTER);
        assert_eq!(p.step(&["restricted"]), "00000000 80004005 my-err left 0");
        p.w.thread = 2;
        assert_eq!(p.step(&["rouninit"]), "done");
        p.w.thread = 1;
        assert_eq!(p.step(&["factory", "My.Class2721"]), "800401f0 null");

        // CoIncrementMTAUsage keeps the implicit MTA until CoDecrementMTAUsage.
        assert_eq!(p.step(&["inc"]), "00000000 set");
        assert_eq!(p.step(&["factory", "My.Class2721"]), "80040154 null");
        assert_eq!(p.step(&["activate", "My.Class2721"]), "80040154 null");
        assert_eq!(p.step(&["dec"]), "00000000");
        assert_eq!(p.step(&["factory", "My.Class2721"]), "800401f0 null");
        assert_eq!(p.step(&["activate", "My.Class2721"]), "800401f0 null");
    }
}

#[test]
fn high_out_pointers_above_4_gib_are_written_whole_and_low_zero_is_not_null() {
    // An out pointer at 0x8_0000_0000 has low 32 bits == 0, which must not
    // be mistaken for NULL on CO_E_NOTINITIALIZED, E_INVALIDARG or
    // REGDB_E_CLASSNOTREG; high 32 bits in RoInitialize's 32-bit initType
    // register are ignored as on x64 Windows.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let call = |m: &mut High, name: &str, args: &[u64]| {
        SystemCalls::call(&ctx, m, "combase.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0)
            .unwrap()
            .wide
            .unwrap()
    };
    let out = 0x8_0000_0000u64;
    let iid_at = 0x8_0000_0100u64;
    m.write_bytes_at(iid_at, &IID_ACTIVATION_FACTORY).unwrap();

    // Uninitialized: writes 0 to 0x8_0000_0000, answers CO_E_NOTINITIALIZED.
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(call(&mut m, "RoGetActivationFactory", &[0, iid_at, out]), 0x8004_01F0);
    assert_eq!(m.read_u64_at(out), Some(0));
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(call(&mut m, "RoActivateInstance", &[0, out]), 0x8004_01F0);
    assert_eq!(m.read_u64_at(out), Some(0));

    // Upper 32 bits of RCX ignored for 32-bit enum RO_INIT_TYPE.
    assert_eq!(call(&mut m, "RoInitialize", &[(0xDEAD_BEEFu64 << 32) | 1]), 0);
    assert_eq!(call(&mut m, "RoInitialize", &[(0x1234_5678u64 << 32) | 1]), 1);
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(call(&mut m, "RoGetActivationFactory", &[0, iid_at, out]), 0x8007_0057);
    assert_eq!(m.read_u64_at(out), Some(0));
    call(&mut m, "RoUninitialize", &[]);
    call(&mut m, "RoUninitialize", &[]);

    let low_touched: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(low_touched.is_empty(), "low 64 KiB touched: {low_touched:x?}");
}
