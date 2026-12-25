//! ADVPACK's calls of a 64-bit program whose strings, structures and outs
//! are above 4 GiB (#2080): read and written at their whole addresses,
//! RegInstall's STRTABLE and ExecuteCab's CABINFO at their 64-bit offsets
//! (the table's pointer at 8 and 16-byte entries; three 8-byte pointers,
//! the path at 24 and the flags at 284), RunSetupCommand's process out 8
//! bytes, and nothing written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::{msi::testing::cabinet, nt6::testing::High, registry, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

struct Program {
    ctx: ApiContext,
    memory: High,
    next: u64,
}

impl Program {
    fn new() -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        Self { ctx, memory: High::new(), next: HEAP }
    }
    /// An ANSI string at the next address whose low half is a multiple
    /// of 64 KiB (the first one 0, which was NULL).
    fn text(&mut self, text: &str) -> u64 {
        let at = self.next;
        self.memory.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        self.next += 0x1_0000;
        at
    }
    fn room(&mut self) -> u64 {
        self.text("")
    }
    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let (ctx, memory) = (&self.ctx, &mut self.memory);
        crate::win32::x64::as_call(ctx, args, || dispatch(ctx, memory, name, &narrow)).unwrap().value
    }
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A 64-bit module at `base` (below 4 GiB, as OTW loads them) whose only
/// resource is `REGINST`/`REGINST` holding `inf`.
fn reginst_module(memory: &mut High, base: u32, inf: &[u8]) {
    let (root, data) = (base + 0x1000, base + 0x2000);
    let _ = memory.write_u32(base + 0x3c, 0x80);
    let _ = memory.write_bytes(base + 0x80, b"PE\0\0");
    let _ = memory.write_bytes(base + 0x98, &0x20bu16.to_le_bytes()); // PE32+
    let _ = memory.write_u32(base + 0x98 + 108, 16); // data directories
    let _ = memory.write_u32(base + 0x98 + 112 + 16, 0x1000); // resources
    let name: Vec<u8> = [7u16].into_iter().chain("REGINST".encode_utf16()).flat_map(u16::to_le_bytes).collect();
    let _ = memory.write_bytes(root + 0x100, &name);
    for (directory, next) in [(0u32, 0x8000_0020u32), (0x20, 0x8000_0040)] {
        let _ = memory.write_bytes(root + directory + 12, &[1, 0, 0, 0]);
        let _ = memory.write_u32(root + directory + 16, 0x8000_0100);
        let _ = memory.write_u32(root + directory + 20, next);
    }
    let _ = memory.write_bytes(root + 0x40 + 12, &[0, 0, 1, 0]);
    let _ = memory.write_u32(root + 0x40 + 16, 0);
    let _ = memory.write_u32(root + 0x40 + 20, 0x60);
    let _ = memory.write_u32(root + 0x60, 0x2000);
    let _ = memory.write_u32(root + 0x64, inf.len() as u32);
    let _ = memory.write_bytes(data, inf);
}

const INF: &str = "[Version]\r\nSignature=\"$CHICAGO$\"\r\n\
    [Install]\r\nCopyFiles=Sys.Files\r\nAddReg=Reg\r\n\
    [DestinationDirs]\r\nSys.Files=11\r\n\
    [Sys.Files]\r\nhigh.dll\r\n\
    [Reg]\r\nHKLM,\"Software\\High2080\",\"%WHO%\",,\"%WHAT%\"\r\n\
    [Names]\r\nTitle=\"%NAME% 5\"\r\n[Strings]\r\nNAME=\"Explorer\"\r\nWHO=\"Who\"\r\nWHAT=\"What\"\r\n";

#[test]
fn inf_installs_strings_and_outs_above_4_gib_are_whole() {
    let drive = crate::win32::crt::TestDir::drive("advpack-high");
    let root = drive.to_path_buf();
    std::fs::create_dir_all(root.join("SRC")).unwrap();
    std::fs::create_dir_all(root.join("WINDOWS/SYSTEM")).unwrap();
    std::fs::write(root.join("SRC/H.INF"), INF).unwrap();
    std::fs::write(root.join("SRC/high.dll"), b"MZ high").unwrap();
    let mut p = Program::new();
    let key = "HKEY_LOCAL_MACHINE\\Software\\High2080";

    // LaunchINFSection's command line up there.
    let command = p.text("C:\\SRC\\H.INF,Install,4");
    assert_eq!(p.call("LaunchINFSection", &[0, 0, command, 0]), S_OK);
    assert_eq!(std::fs::read(root.join("WINDOWS/SYSTEM/high.dll")).unwrap(), b"MZ high");
    assert_eq!(registry::query(key, "Who"), Some((1, b"What".to_vec())));
    registry::delete_key(key);

    // RunSetupCommand: its process out a whole HANDLE.
    let (file, section, directory, process) = (p.text("h.inf"), p.text("Install"), p.text("C:\\SRC"), p.room());
    p.memory.write_u64_at(process, u64::MAX).unwrap();
    assert_eq!(p.call("RunSetupCommand", &[0, file, section, directory, 0, process, 1, 0]), S_OK);
    assert_eq!(p.memory.read_u64_at(process), Some(0));
    assert_eq!(registry::query(key, "Who"), Some((1, b"What".to_vec())));
    registry::delete_key(key);

    // TranslateInfString: the size out and the value in buffers up there.
    let (inf, names, title, buffer, needed) = (p.text("C:\\SRC\\H.INF"), p.text("Names"), p.text("Title"), p.room(), p.room());
    assert_eq!(p.call("TranslateInfString", &[inf, 0, names, title, buffer, 260, needed, 0]), S_OK);
    assert_eq!(p.memory.read_u32_at(needed), Some(11));
    assert_eq!(crate::win32::read_cstr_at(&mut p.memory, buffer), b"Explorer 5");

    // ExecuteCab: CABINFO at its 64-bit offsets, the INF still in the
    // cabinet.
    std::fs::create_dir_all(root.join("PACK")).unwrap();
    let packed = INF.replace("\"%WHO%\"", "\"FromCab\"");
    std::fs::write(root.join("PACK/PACK.CAB"), cabinet(&[("PACKED.INF", packed.as_bytes())])).unwrap();
    let (cab, packed_inf, info) = (p.text("C:\\PACK\\PACK.CAB"), p.text("PACKED.INF"), p.room());
    for (index, value) in [cab, packed_inf, section].into_iter().enumerate() {
        p.memory.write_u64_at(info + index as u64 * 8, value).unwrap();
    }
    p.memory.write_bytes_at(info + 24, b"C:\\PACK\0").unwrap();
    p.memory.write_u32_at(info + 284, 4).unwrap(); // ALINF_QUIET
    assert_eq!(p.call("ExecuteCab", &[0, info, 0]), S_OK);
    assert!(root.join("PACK/PACKED.INF").is_file());
    assert_eq!(registry::query(key, "FromCab"), Some((1, b"What".to_vec())));
    registry::delete_key(key);

    // ExtractFiles, GetVersionFromFile's outs and DelNode.
    let (all, major, minor) = (p.text("C:\\OUT"), p.room(), p.room());
    assert_eq!(p.call("ExtractFiles", &[cab, all, 0, 0, 0, 0]), S_OK);
    assert!(root.join("OUT/PACKED.INF").is_file());
    assert_eq!(p.call("GetVersionFromFile", &[cab, major, minor, 0]), S_OK);
    assert_eq!((p.memory.read_u32_at(major), p.memory.read_u32_at(minor)), (Some(0x0409), Some(1252)));
    assert_eq!(p.call("DelNode", &[all, 0]), S_OK);
    assert!(!root.join("OUT").exists());
    low_half_untouched(&p.memory);
}

/// RegInstall's STRTABLE of a 64-bit program: { count, 8-byte STRENTRY* }
/// and 16-byte { name, value } entries, all above 4 GiB.
#[test]
fn a_64_bit_reg_install_takes_its_string_table_whole() {
    let _drive = crate::win32::crt::TestDir::drive("advpack-high-reginst");
    let mut p = Program::new();
    let module = 0x10_0000;
    reginst_module(&mut p.memory, module, b"[Reg]\r\nAddReg=Keys\r\n[Keys]\r\nHKLM,\"Software\\High2080R\",\"%A%\",,\"%B%\"\r\n");
    let section = p.text("Reg");
    let (a, a_value, b, b_value) = (p.text("A"), p.text("First"), p.text("B"), p.text("Second"));
    let (table, entries) = (p.room(), p.room());
    for (index, value) in [a, a_value, b, b_value].into_iter().enumerate() {
        p.memory.write_u64_at(entries + index as u64 * 8, value).unwrap();
    }
    p.memory.write_u32_at(table, 2).unwrap();
    p.memory.write_u64_at(table + 8, entries).unwrap();
    assert_eq!(p.call("RegInstall", &[u64::from(module), section, table]), S_OK);
    let key = "HKEY_LOCAL_MACHINE\\Software\\High2080R";
    assert_eq!(registry::query(key, "First"), Some((1, b"Second".to_vec())));
    registry::delete_key(key);
    low_half_untouched(&p.memory);
}
