//! IPropertyStore of the shell link (#2868), called as Inno Setup calls it,
//! by a 32-bit program and by a 64-bit one with every pointer above 4 GiB.
//! The statuses are Windows' (testdata/lnk2868-windows-x64.txt).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::{create, dispatch, IID_IPERSIST_FILE, IID_IPROPERTY_STORE, IID_ISHELL_LINK_W};
use crate::win32::lnk::props::APP_USER_MODEL;
use crate::win32::nt6::testing::High;
use crate::win32::nt6::typeinfo::{read_ptr, wide_at};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("../testdata/lnk2868-windows-x64.txt");

/// The status Windows gave on the first line starting with `start`.
fn windows(start: &str) -> u32 {
    let line = WINDOWS.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("{start}"));
    u32::from_str_radix(line.split("hr=").nth(1).unwrap().split_whitespace().next().unwrap(), 16).unwrap()
}

/// The shortcut the test below saves, as scripts/windows-oracle/lnk2868.yml
/// gave it to Windows.
const GIVEN_TO_WINDOWS: &str = "4c0000000114020000000000c00000000000004602000000200000000000000000000000000000000000000000000000000000000000000000000000010000000000000000000000000000003c0000001c000000010000001c0000002d000000000000003b0000001100000003000000000000001000000000433a5c417070735c612e6578650000a5000000090000a0990000003153505355284c9f799f394ba8d0e1d42de1d5f31100000009000000000b000000ffff00002d0000000500000000080000001a000000560065006e0064006f0072002e004100700070002e003100000000001d0000001a0000000048000000d4c3b2a11111222233445566778899aa1100000008000000000b000000ffff0000110000000c000000001300000001000000000000000000000000000000";

const OUT: u64 = 0x100;
const IID: u64 = 0x140;
const KEY: u64 = 0x180;
const VARIANT: u64 = 0x200;
const TEXT: u64 = 0x300;
const CLSID: u64 = 0x600;

struct Program {
    ctx: ApiContext,
    m: High,
    base: u64,
}

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Program { ctx, m: High::new(), base: if x64 { 0x2_0000_0000 } else { 0x10_0000 } }
    }

    fn at(&self, offset: u64) -> u64 {
        self.base + offset
    }

    fn put(&mut self, offset: u64, bytes: &[u8]) {
        let at = self.at(offset);
        self.m.write_bytes_at(at, bytes).unwrap();
    }

    fn wide(&mut self, offset: u64, text: &str) -> u64 {
        let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.put(offset, &bytes);
        self.at(offset)
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let narrow: Vec<u32> = args.iter().map(|&v| v as u32).collect();
        let (ctx, m) = (&self.ctx, &mut self.m);
        crate::win32::x64::with_whole(ctx, args, || dispatch(ctx, m, name, &narrow)).unwrap().value
    }

    fn pointer(&mut self, offset: u64) -> u64 {
        let at = self.at(offset);
        if self.ctx.shared.borrow().x64 {
            read_ptr(&mut self.m, at)
        } else {
            u64::from(self.dword(offset))
        }
    }

    fn dword(&mut self, offset: u64) -> u32 {
        let at = self.at(offset);
        u32::from_le_bytes(self.m.read_bytes_at(at, 4).unwrap().try_into().unwrap())
    }

    /// A new link, at `iid`.
    fn link(&mut self) -> u64 {
        // (The object is made at a 32-bit out in this test.)
        assert_eq!(create(&self.ctx, &mut self.m, &IID_ISHELL_LINK_W, 0x500), 0);
        u64::from(u32::from_le_bytes(self.m.read_bytes_at(0x500, 4).unwrap().try_into().unwrap()))
    }

    fn query(&mut self, this: u64, method: &str, iid: &[u8; 16]) -> u64 {
        self.put(IID, iid);
        let (iid, out) = (self.at(IID), self.at(OUT));
        assert_eq!(self.call(method, &[this, iid, out]), 0);
        self.pointer(OUT)
    }

    fn key(&mut self, pid: u32) -> u64 {
        self.put(KEY, &[&APP_USER_MODEL[..], &pid.to_le_bytes()].concat());
        self.at(KEY)
    }

    /// SetValue of a PROPVARIANT: `vt` and the union's eight bytes.
    fn set(&mut self, store: u64, pid: u32, vt: u16, value: u64) -> u32 {
        let key = self.key(pid);
        let variant = [&vt.to_le_bytes()[..], &[0; 6], &value.to_le_bytes()].concat();
        self.put(VARIANT, &variant);
        let at = self.at(VARIANT);
        self.call("LinkStore_SetValue", &[store, key, at])
    }

    /// GetValue: the type, the union, and the status.
    fn get(&mut self, store: u64, pid: u32) -> (u32, u16, u64) {
        let key = self.key(pid);
        self.put(VARIANT, &[0x5A; 24]);
        let at = self.at(VARIANT);
        let status = self.call("LinkStore_GetValue", &[store, key, at]);
        let vt = self.dword(VARIANT) as u16;
        (status, vt, self.pointer(VARIANT + 8))
    }

    fn count(&mut self, store: u64) -> u32 {
        let out = self.at(OUT);
        assert_eq!(self.call("LinkStore_GetCount", &[store, out]), 0);
        self.dword(OUT)
    }
}

/// What Inno Setup sets comes back with the types set, is saved into the
/// file by IPersistFile (Commit or not) and read by another link, which
/// refuses changes when it loaded the file for reading only.
#[test]
fn inno_setups_properties_are_set_saved_and_read_back() {
    for (x64, commit) in [(false, true), (true, true), (false, false), (true, false)] {
        let drive = crate::win32::crt::TestDir::drive(&format!("linkstore-{x64}-{commit}")).kept();
        let mut p = Program::new(x64);
        let link = p.link();
        let store = p.query(link, "ShellLinkW_QueryInterface", &IID_IPROPERTY_STORE);
        let file = p.query(store, "LinkStore_QueryInterface", &IID_IPERSIST_FILE);
        assert_ne!(store, link);
        assert_eq!(p.count(store), 0);
        assert_eq!(p.get(store, 5), (0, 0, 0), "not there: VT_EMPTY");
        assert_eq!(p.call("LinkStore_Commit", &[store]), windows("new commit"));
        assert_eq!(p.call("PersistFile_IsDirty", &[file]), 1);

        let exe = p.wide(TEXT, "C:\\Apps\\a.exe");
        assert_eq!(p.call("ShellLinkW_SetPath", &[link, exe]), 0);
        assert_eq!(p.set(store, 9, 11, 0xFFFF), 0);
        let id = p.wide(TEXT, "Vendor.App.1");
        assert_eq!(p.set(store, 5, 8, id), 0, "VT_BSTR");
        let toast: [u8; 16] = [0xD4, 0xC3, 0xB2, 0xA1, 0x11, 0x11, 0x22, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA];
        p.put(CLSID, &toast);
        let at = p.at(CLSID);
        assert_eq!(p.set(store, 26, 72, at), 0, "VT_CLSID");
        assert_eq!(p.set(store, 8, 11, 0xFFFF), 0);
        assert_eq!(p.set(store, 12, 19, 1), 0, "VT_UI4");
        assert_eq!(p.count(store), 5);
        if commit {
            assert_eq!(p.call("LinkStore_Commit", &[store]), 0);
        }
        assert_eq!(p.call("PersistFile_IsDirty", &[file]), 0);
        let path = p.wide(TEXT, "C:\\App.lnk");
        assert_eq!(p.call("PersistFile_Save", &[file, path, 1]), 0);
        assert_eq!(p.call("PersistFile_IsDirty", &[file]), 1);
        if !x64 && commit {
            // The very file Windows read all five properties of (the
            // probe's `otw` lines).
            let bytes = std::fs::read(crate::win32::crt::host_path_in(&p.ctx, b"C:\\App.lnk").unwrap()).unwrap();
            assert_eq!(bytes.iter().map(|b| format!("{b:02x}")).collect::<String>(), GIVEN_TO_WINDOWS);
        }
        let out = p.at(OUT);
        assert_eq!(p.call("PersistFile_GetCurFile", &[file, out]), windows("s commit"), "S_OK");
        let current = p.pointer(OUT);
        assert_eq!(wide_at(&mut p.m, current), "C:\\App.lnk");

        for (mode, writes) in [(0u64, false), (2, true)] {
            let second = p.link();
            let file = p.query(second, "ShellLinkW_QueryInterface", &IID_IPERSIST_FILE);
            let path = p.wide(TEXT, "C:\\App.lnk");
            assert_eq!(p.call("PersistFile_Load", &[file, path, mode]), 0);
            let store = p.query(file, "PersistFile_QueryInterface", &IID_IPROPERTY_STORE);
            assert_eq!(p.count(store), 5, "{mode}");
            let (status, vt, text) = p.get(store, 5);
            assert_eq!((status, vt), (0, 8));
            assert_eq!(wide_at(&mut p.m, text), "Vendor.App.1");
            // (A BSTR: its length in bytes before it.)
            assert_eq!(p.m.read_bytes_at(text - 4, 4), Some(24u32.to_le_bytes().to_vec()));
            let (_, vt, clsid) = p.get(store, 26);
            assert_eq!((vt, p.m.read_bytes_at(clsid, 16)), (72, Some(toast.to_vec())));
            for (pid, vt, value) in [(9, 11, 0xFFFF), (8, 11, 0xFFFF), (12, 19, 1)] {
                let got = p.get(store, pid);
                assert_eq!((got.1, got.2 & 0xFFFF_FFFF), (vt, value), "{pid}");
            }
            let refused = windows("props set");
            assert_eq!(p.set(store, 12, 19, 7), if writes { 0 } else { refused });
            assert_eq!(p.call("LinkStore_Commit", &[store]), if writes { 0 } else { windows("props commit") });
        }
        drop(drive);
    }
}

/// GetAt names each key, and past the last is E_INVALIDARG with no key; a
/// wide or ANSI string keeps its type, a value set VT_EMPTY is counted and
/// reads empty; a vector is not taken.
#[test]
fn keys_types_and_the_index_past_the_count() {
    for x64 in [false, true] {
        let mut p = Program::new(x64);
        let link = p.link();
        let store = p.query(link, "ShellLinkW_QueryInterface", &IID_IPROPERTY_STORE);
        let key = p.at(KEY);
        p.put(KEY, &[0x5A; 20]);
        assert_eq!(p.call("LinkStore_GetAt", &[store, 0, key]), windows("new at 0"));
        assert_eq!(p.m.read_bytes_at(key, 20), Some(vec![0; 20]));
        let wide = p.wide(TEXT, "Abc");
        assert_eq!(p.set(store, 5, 31, wide), 0);
        let got = p.get(store, 5);
        assert_eq!((got.1, wide_at(&mut p.m, got.2)), (31, "Abc".into()));
        p.put(TEXT, b"Ansi.Id\0");
        let ansi = p.at(TEXT);
        assert_eq!(p.set(store, 5, 30, ansi), 0);
        let got = p.get(store, 5);
        assert_eq!((got.1, p.m.read_bytes_at(got.2, 8)), (30, Some(b"Ansi.Id\0".to_vec())));
        assert_eq!(p.set(store, 5, 0, 0), 0);
        assert_eq!((p.count(store), p.get(store, 5).1), (1, 0));
        assert_eq!(p.set(store, 5, 0x101F, wide), 0x8007_0057, "a vector");
        assert_eq!(p.call("LinkStore_GetAt", &[store, 0, key]), 0);
        assert_eq!(p.m.read_bytes_at(key, 20), Some([&APP_USER_MODEL[..], &5u32.to_le_bytes()].concat()));
        assert_eq!(p.call("LinkStore_GetAt", &[store, 1, key]), windows("s at 7"));
    }
}

/// The store's methods have their argument counts and are in the registry.
#[test]
fn the_stores_methods_are_registered() {
    let entries = crate::win32::entry_points();
    for (method, count) in [("QueryInterface", 3), ("AddRef", 1), ("Release", 1), ("GetCount", 2), ("GetAt", 3), ("GetValue", 3), ("SetValue", 3), ("Commit", 1)] {
        let name = format!("LinkStore_{method}");
        assert_eq!(super::super::arg_count(&name), Some(count), "{name}");
        assert!(entries.contains(&("OLE32.dll".to_owned(), name)));
    }
}
