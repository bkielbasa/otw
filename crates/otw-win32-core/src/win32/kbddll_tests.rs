//! The keyboard layout DLLs (#2164) against Windows' answers
//! (`reg2162.c`, `testdata/reg2162-windows.txt`) and as GTK's GDK reads
//! them (gdk/win32/gdkkeys-win32.c, gdkkeys-win32-impl.c): the registry
//! values, the tables' shape, every key's characters, and GDK's calls
//! from GetKeyboardLayoutList to KbdLayerDescriptor in a 64-bit process
//! with its buffers above 4 GiB and in a 32-bit one under WOW64.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::kbdlayout::{Level, Typed, LAYOUTS};
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/reg2162-windows.txt");

/// The x64 run's lines starting with `prefix`, the prefix taken off.
fn measured(prefix: &str) -> Vec<&'static str> {
    WINDOWS.lines().filter_map(|line| line.strip_prefix(prefix)).collect()
}

// ── GDK's reading of the tables ─────────────────────────────────────────

/// A layout's tables as GDK reads them: through KBD_LONG_POINTERs of
/// `ptr` bytes, in guest memory.
struct Gdk<'m> {
    memory: &'m mut dyn GuestMemory,
    ptr: u32,
    tables: u32,
    /// Level → modifier bits (`level_to_modbits`).
    level_bits: [u8; 16],
    /// Virtual key → (table, entry), the first entry of each.
    lookup: Vec<Option<(u32, u32)>>,
}

impl<'m> Gdk<'m> {
    fn new(memory: &'m mut dyn GuestMemory, tables: u32, ptr: u32) -> Self {
        let mut gdk = Self { memory, ptr, tables, level_bits: [0; 16], lookup: vec![None; 256] };
        gdk.init();
        gdk
    }

    fn pointer(&mut self, at: u32) -> u32 {
        if self.ptr == 8 {
            assert_eq!(self.memory.read_u32(at + 4), Some(0), "a long pointer's high half is 0 (OTW's tables are below 4 GiB)");
        }
        self.memory.read_u32(at).unwrap()
    }

    fn byte(&mut self, at: u32) -> u8 {
        self.memory.read_bytes(at, 1).unwrap()[0]
    }

    fn word(&mut self, at: u32) -> u16 {
        u16::from_le_bytes(self.memory.read_bytes(at, 2).unwrap().try_into().unwrap())
    }

    fn modifiers(&mut self) -> (Vec<(u8, u8)>, u16, Vec<u8>) {
        let modifiers = self.pointer(self.tables);
        let bits = self.pointer(modifiers);
        let mut vk_to_bit = Vec::new();
        for i in 0.. {
            let (vk, bit) = (self.byte(bits + 2 * i), self.byte(bits + 2 * i + 1));
            if vk == 0 {
                break;
            }
            vk_to_bit.push((vk, bit));
        }
        let max = self.word(modifiers + self.ptr);
        let numbers = (0..=u32::from(max)).map(|i| self.byte(modifiers + self.ptr + 2 + i)).collect();
        (vk_to_bit, max, numbers)
    }

    /// (entries, levels, entry size) of character table `index`, None past
    /// the last.
    fn table(&mut self, index: u32) -> Option<(u32, u32, u32)> {
        let list = self.pointer(self.tables + self.ptr);
        let row = list + index * 2 * self.ptr;
        let entries = self.pointer(row);
        (entries != 0).then(|| (entries, u32::from(self.byte(row + self.ptr)), u32::from(self.byte(row + self.ptr + 1))))
    }

    /// GDK's `init_vk_lookup_table`.
    fn init(&mut self) {
        let (_, max, numbers) = self.modifiers();
        for (bits, &number) in numbers.iter().enumerate().take(usize::from(max) + 1) {
            if number != 0x0F && number != 0 {
                self.level_bits[usize::from(number)] = bits as u8;
            }
        }
        for index in 0.. {
            let Some((entries, _, size)) = self.table(index) else { break };
            for entry in 0.. {
                let vk = self.byte(entries + size * entry);
                if vk == 0 {
                    break;
                }
                if self.lookup[usize::from(vk)].is_none() {
                    self.lookup[usize::from(vk)] = Some((index, entry));
                }
            }
        }
    }

    /// GDK's `vk_to_char_fuzzy`: the character (None for WCH_NONE) and
    /// whether it is a dead key's.
    fn char(&mut self, vk: u8, mut mod_bits: u8, caps: bool) -> (Option<u16>, bool) {
        let Some((index, at)) = self.lookup[usize::from(vk)] else { return (None, false) };
        let (entries, levels, size) = self.table(index).unwrap();
        let entry = entries + size * at;
        assert_eq!(self.byte(entry), vk);
        let attributes = self.byte(entry + 1);
        if attributes & 1 != 0 && mod_bits & !1 == 0 && caps {
            mod_bits ^= 1;
        }
        if attributes & 4 != 0 && mod_bits & 6 == 6 && caps {
            mod_bits ^= 1;
        }
        let sgcaps = attributes & 2 != 0 && caps;
        let (mut best, mut best_score, mut best_dead) = (None, -1, false);
        for level in 0..levels {
            let bits = self.level_bits[level as usize];
            if bits & !mod_bits != 0 || (bits & 2 != 0 && bits & 4 == 0) {
                continue;
            }
            let mut c = self.word(entry + 2 + 2 * level);
            let mut dead = false;
            if c == 0xF001 || sgcaps {
                c = self.word(entry + size + 2 + 2 * level);
                dead = true;
            }
            if matches!(c, 0xF000..=0xF002) {
                continue;
            }
            let score = (bits & mod_bits).count_ones() as i32;
            if score > best_score {
                (best, best_score, best_dead) = (Some(c), score, dead);
            }
        }
        (best, best_dead)
    }
}

/// The tables of `layout` at 0x10000 in memory of a process with `ptr`-byte
/// pointers.
fn placed(layout: &Layout, ptr: u32) -> Sparse {
    let mut memory = Sparse::new(if ptr == 8 { 8 } else { 4 });
    memory.write_bytes(0x10000, &tables(layout, ptr, 0x10000)).unwrap();
    memory
}

#[test]
fn every_key_types_through_gdks_reading_what_the_layout_types() {
    // Shift 1, AltGr (Ctrl+Alt) 6; with and without Caps Lock; 64-bit
    // pointers (WOW64 and x64) and 32-bit Windows' 4-byte ones.
    for ptr in [8, 4] {
        for layout in LAYOUTS {
            let mut memory = placed(layout, ptr);
            let mut gdk = Gdk::new(&mut memory, 0x10000, ptr);
            let mut checked = 0;
            for key in layout.table.keys {
                for (shift, altgr) in [(false, false), (true, false), (false, true), (true, true)] {
                    for caps in [false, true] {
                        let Some(typed) = layout.typed(key.scan, Level { shift, altgr, caps }) else { continue };
                        let bits = u8::from(shift) | if altgr { 6 } else { 0 };
                        let (c, dead) = gdk.char(key.vk, bits, caps);
                        assert_eq!(c, Some(u32::from(typed.char()) as u16), "{} vk {:#x} shift {shift} altgr {altgr} caps {caps}", layout.name, key.vk);
                        // (GDK takes every character of an SGCAPS key's
                        // Caps Lock entry for a dead key's.)
                        if !(caps && key.caps & 2 != 0) {
                            assert_eq!(dead, matches!(typed, Typed::Dead(_)), "{} vk {:#x}", layout.name, key.vk);
                        }
                        checked += 1;
                    }
                }
            }
            assert!(checked >= layout.table.keys.len() * 2, "{}: {checked}", layout.name);
        }
    }
}

#[test]
fn gdk_finds_us_letters_german_altgr_and_dead_keys_and_czech_caps_lock() {
    let mut memory = placed(&kbdlayout::US, 8);
    let mut gdk = Gdk::new(&mut memory, 0x10000, 8);
    assert_eq!(gdk.char(0x41, 0, false), (Some(u16::from(b'a')), false));
    assert_eq!(gdk.char(0x41, 1, false), (Some(u16::from(b'A')), false));
    assert_eq!(gdk.char(0x41, 0, true), (Some(u16::from(b'A')), false));
    assert_eq!(gdk.char(0x41, 1, true), (Some(u16::from(b'a')), false));
    // Ctrl alone is no level GDK takes: the letter.
    assert_eq!(gdk.char(0x41, 2, false), (Some(u16::from(b'a')), false));
    assert_eq!(gdk.char(0x20, 0, false), (Some(0x20), false));
    // No table entry for keys GDK names by their virtual key.
    assert_eq!(gdk.char(0x0D, 0, false), (None, false));

    let mut memory = placed(&kbdlayout::GERMAN, 8);
    let mut gdk = Gdk::new(&mut memory, 0x10000, 8);
    assert_eq!(gdk.char(0x51, 6, false), (Some(u16::from(b'@')), false), "AltGr+Q");
    assert_eq!(gdk.char(0x51, 7, false), (Some(u16::from(b'@')), false), "Shift+AltGr+Q: the best fit");
    assert_eq!(gdk.char(0xDC, 0, false), (Some(u16::from(b'^')), true), "^ is a dead key");
    assert_eq!(gdk.char(0x5A, 0, false), (Some(u16::from(b'z')), false), "VK_Z is where German has Z");

    let mut memory = placed(&kbdlayout::CZECH, 8);
    let mut gdk = Gdk::new(&mut memory, 0x10000, 8);
    assert_eq!(gdk.char(0x33, 0, false), (Some(0x161), false), "š");
    assert_eq!(gdk.char(0x33, 0, true).0, Some(0x160), "Caps Lock: Š");
    assert_eq!(gdk.char(0x33, 1, true).0, Some(u16::from(b'3')), "Caps Lock with Shift: 3");
    assert_eq!(gdk.char(0x33, 6, false), (Some(u16::from(b'^')), true), "AltGr+3: dead ^");
}

#[test]
fn the_tables_have_windows_shape() {
    // Measured (x64 and x86 under WOW64: pointers of 8 bytes, the x86
    // ones' high halves 0).
    assert!(WINDOWS.contains("\nkbd wow64=0\n") && WINDOWS.contains("\nx86 kbd wow64=1\n"));
    for klid in ["00000409", "00000407", "00000405", "00000807", "00000415"] {
        assert_eq!(measured(&format!("kbdtab {klid} ptr=")), ["8 first-high=set"], "{klid}");
        assert_eq!(measured(&format!("x86 kbdtab {klid} ptr=")), ["8 first-high=0"], "{klid}");
        assert_eq!(measured(&format!("kbdtab {klid} vktobit ")), ["10:1 11:2 12:4"], "{klid}");
    }
    for (layout, klid) in [(&kbdlayout::US, "00000409"), (&kbdlayout::GERMAN, "00000407")] {
        for ptr in [8, 4] {
            let mut memory = placed(layout, ptr);
            let mut gdk = Gdk::new(&mut memory, 0x10000, ptr);
            let (vk_to_bit, max, numbers) = gdk.modifiers();
            assert_eq!(vk_to_bit, [(0x10, 1), (0x11, 2), (0x12, 4)]);
            let ours = format!("{max} modnumber {}", numbers.iter().map(|n| format!("{n:X}")).collect::<Vec<_>>().join(" "));
            assert_eq!(measured(&format!("kbdtab {klid} maxmodbits=")), [ours.as_str()], "{klid}");
        }
    }
    // fLocaleFlags: KBD_VERSION, KLLF_ALTGR where the right Alt is AltGr.
    for (layout, klid) in [(&kbdlayout::US, "00000409"), (&kbdlayout::GERMAN, "00000407"), (&kbdlayout::CZECH, "00000405"), (&kbdlayout::SWISS_GERMAN, "00000807"), (&kbdlayout::POLISH, "00000415")] {
        let flags = measured(&format!("kbdtab {klid} flags="))[0].split(' ').next().unwrap();
        for ptr in [8u32, 4] {
            let bytes = tables(layout, ptr, 0x10000);
            let at = if ptr == 8 { 80 } else { 40 };
            assert_eq!(format!("{:08X}", u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())), flags, "{klid}");
        }
        // Dead keys where Windows' layout has them.
        let deads = measured(&format!("kbdtab {klid} deadkeys="))[0];
        let mut memory = placed(layout, 8);
        let dead_keys = memory.read_u32(0x10000 + 16).unwrap();
        assert_eq!(deads.starts_with("0 "), dead_keys == 0, "{klid}: {deads}");
    }
}

#[test]
fn a_dead_keys_entry_composes_as_the_layout_does() {
    let mut memory = placed(&kbdlayout::GERMAN, 8);
    let list = memory.read_u32(0x10000 + 16).unwrap();
    let mut found = 0;
    for i in 0.. {
        let both = memory.read_u32(list + 8 * i).unwrap();
        if both == 0 {
            break;
        }
        let composed = u16::from_le_bytes(memory.read_bytes(list + 8 * i + 4, 2).unwrap().try_into().unwrap());
        let (base, accent) = (char::from_u32(both & 0xFFFF).unwrap(), char::from_u32(both >> 16).unwrap());
        assert_eq!(kbdlayout::GERMAN.compose(accent, base).map(|c| u32::from(c) as u16), Some(composed));
        found += 1;
    }
    assert!(found > 10, "{found}");
    // ^ with a: â.
    assert_eq!(kbdlayout::GERMAN.compose('^', 'a'), Some('â'));
}

// ── The registry ────────────────────────────────────────────────────────

#[test]
fn each_layouts_registry_values_are_windows() {
    for layout in LAYOUTS {
        let klid = kbdlayout::klid_text(layout.klid);
        let prefix = format!("kbd-hklm {klid} ");
        assert_eq!(measured(&prefix).first().copied(), Some("open=0"), "{klid}");
        let windows: Vec<(String, String)> = measured(&format!("{prefix}value "))
            .iter()
            .filter(|line| !line.starts_with("\"Layout Display Name\""))
            .map(|line| {
                let (name, rest) = line[1..].split_once("\" SZ len=").unwrap();
                let (_, text) = rest.split_once(' ').unwrap();
                (name.to_owned(), text.trim_matches('"').to_owned())
            })
            .collect();
        let mut ours: Vec<(String, String)> = registry_values(layout).into_iter().map(|(n, v)| (n.to_owned(), v)).collect();
        ours.sort();
        assert_eq!(ours, windows, "{klid}");
        // RegQueryValueExA's size of `Layout File`, its terminator in.
        let size = measured(&format!("{prefix}query-size \"Layout File\" ret=0 type=SZ len="));
        assert_eq!(size, [(file_of(layout).len() + 1).to_string().as_str()], "{klid}");
    }
}

#[test]
fn the_users_keys_name_the_sessions_layouts() {
    // Windows: Preload "1" = "00000409" for a US session; Substitutes and
    // Toggle there, empty.
    assert_eq!(measured("kbd-hkcu \"Keyboard Layout\\Preload\" value "), ["\"1\" SZ len=9 \"00000409\""]);
    assert_eq!(measured("kbd-hkcu \"Keyboard Layout\\Substitutes\" "), ["open=0", "end=259 count=0", "subkeys end=259 count=0"]);
    assert_eq!(measured("kbd-hkcu \"Keyboard Layout\\Toggle\" ")[0], "open=0");
    assert_eq!(preload(&[kbdlayout::HKL_US]), (vec![("1".to_owned(), "00000409".to_owned())], vec![]));
    // A language's further layout: its language in Preload, the layout a
    // substitute; with the first one there too, its own KLID.
    let p214 = kbdlayout::POLISH_214.hkl();
    assert_eq!(
        preload(&[kbdlayout::HKL_US, p214]),
        (vec![("1".to_owned(), "00000409".to_owned()), ("2".to_owned(), "00000415".to_owned())], vec![("00000415".to_owned(), "00010415".to_owned())])
    );
    assert_eq!(preload(&[kbdlayout::POLISH.hkl(), p214]).0, [("1".to_owned(), "00000415".to_owned()), ("2".to_owned(), "00010415".to_owned())]);
}

#[test]
fn the_dll_names_and_module_handles_go_both_ways() {
    for layout in LAYOUTS {
        let file = file_of(layout);
        assert_eq!(layout_of_dll(file).map(|l| l.klid), Some(layout.klid));
        assert_eq!(layout_of_dll(&format!("C:\\WINDOWS\\system32\\{}", file.to_ascii_lowercase())).map(|l| l.klid), Some(layout.klid));
        let handle = crate::win32::kernel32::system_module_handle(file).unwrap();
        assert_eq!(crate::win32::kernel32::system_module_name(handle), Some(file));
        assert!(crate::win32::dlls::builtin_dll(file), "{file}");
    }
    assert!(layout_of_dll("kbdxx.dll").is_none() && layout_of_dll("kernel32.dll").is_none());
    assert_eq!(module_name(HANDLES + 0x8000), None);
}

// ── GDK's calls ─────────────────────────────────────────────────────────

/// A process (64- or 32-bit under WOW64) whose dynamic thunks start at
/// 0x7000_0000.
fn process(x64: bool) -> ApiContext {
    let (mut ctx, _) = crate::win32::nt6::testing::x64();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = x64;
        shared.needs_nt = true;
    }
    ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
    ctx
}

#[test]
fn a_32_bit_program_under_wow64_loads_the_layout_dll_and_gets_long_pointers() {
    let ctx = process(false);
    let mut m = Sparse::new(4);
    let call = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, m, dll, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    };
    // GetSystemDirectoryA(NULL, 0): its length and terminator; then the
    // path GDK makes of it and `Layout File`.
    let size = call(&mut m, "KERNEL32.dll", "GetSystemDirectoryA", &[0, 0]);
    let folder = crate::win32::system_directory(&ctx);
    assert_eq!(size as usize, folder.len() + 1);
    m.write_bytes(0x2000, format!("{folder}\\KBDUS.DLL\0").as_bytes()).unwrap();
    let module = call(&mut m, "KERNEL32.dll", "LoadLibraryA", &[0x2000]);
    assert_eq!(Some(module), crate::win32::kernel32::system_module_handle("kbdus"));
    assert_eq!(crate::win32::kernel32::process_module_name(&ctx, module), Some("KBDUS.DLL"));
    assert_eq!(crate::win32::arg_count("KBDUS.DLL", &ImportName::ByName(DESCRIPTOR.into())), Some(0));
    assert!(crate::win32::kernel32::dynamic_thunk(&ctx, "KBDUS.DLL", DESCRIPTOR).is_some());
    // (A name above 64 KiB: one below is an ordinal.)
    m.write_bytes(0x0040_2100, b"KbdLayerDescriptor\0").unwrap();
    let function = call(&mut m, "KERNEL32.dll", "GetProcAddress", &[module, 0x0040_2100]);
    assert_ne!(function, 0);
    let named = ctx.shared.borrow().dynamic_imports.iter().find(|(_, name)| name == DESCRIPTOR).cloned();
    assert_eq!(named, Some(("KBDUS.DLL".to_owned(), DESCRIPTOR.to_owned())));
    let tables = call(&mut m, "KBDUS.DLL", DESCRIPTOR, &[]);
    assert_ne!(tables, 0);
    assert_eq!(call(&mut m, "KBDUS.DLL", DESCRIPTOR, &[]), tables, "the same tables each time");
    let mut gdk = Gdk::new(&mut m, tables, 8);
    assert_eq!(gdk.char(0x41, 1, false), (Some(u16::from(b'A')), false));
}

#[test]
fn gdks_calls_in_a_64_bit_process_with_its_buffers_above_4_gib() {
    use crate::kernel::syscall::{Args, SystemCalls};
    use crate::win32::{nt6::testing::High, GuestMemoryAt};
    const HEAP: u64 = 0x8_0000_0000;
    let root = crate::win32::crt::TestDir::drive("kbd2164").kept();
    std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
    let token = crate::win32::security::Token::user("U", crate::win32::security::Sid::new(5, &[21, 1, 2, 3, 2164]), true, "C:\\Users\\U2164", false);
    crate::win32::registry::set_current_user(&token.hkcu());
    // (The user's hive, made at logon from .DEFAULT.)
    crate::win32::registry::ensure_user_hive(&token.hkcu().join("\\"));
    let ctx = process(true);
    ctx.shared.borrow_mut().token = token;
    let mut m = High::new();
    let call = |m: &mut High, dll: &str, name: &str, args: &[u64]| {
        let outcome = SystemCalls::call(&ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };
    let put = |m: &mut High, at: u64, text: &str| {
        m.write_bytes_at(at, &[text.as_bytes(), b"\0"].concat()).unwrap();
        at
    };
    // update_keymap: the layouts, the current one, each one's name.
    let n = call(&mut m, "USER32.dll", "GetKeyboardLayoutList", &[0, 0]);
    assert!(n >= 1);
    assert_eq!(call(&mut m, "USER32.dll", "GetKeyboardLayoutList", &[n, HEAP + 0x100]), n);
    let hkl = m.read_u64_at(HEAP + 0x100).unwrap();
    assert_eq!(hkl, call(&mut m, "USER32.dll", "GetKeyboardLayout", &[0]));
    call(&mut m, "USER32.dll", "ActivateKeyboardLayout", &[hkl, 0]);
    assert_eq!(call(&mut m, "USER32.dll", "GetKeyboardLayoutNameA", &[HEAP + 0x200]), 1);
    let name = String::from_utf8_lossy(&crate::win32::read_cstr_at(&mut m, HEAP + 0x200)).into_owned();
    let layout = kbdlayout::by_klid(kbdlayout::parse_klid(&name).unwrap()).unwrap();
    assert_eq!(layout.hkl() as u64, hkl);
    // get_keyboard_layout_substituted_name's key is there (GDK warned).
    let (key, kind, size) = (HEAP + 0x300, HEAP + 0x308, HEAP + 0x310);
    let path = put(&mut m, HEAP + 0x400, "Keyboard Layout\\Substitutes");
    assert_eq!(call(&mut m, "ADVAPI32.dll", "RegOpenKeyExA", &[0x8000_0001, path, 0, 1, key]), 0);
    let opened = m.read_u64_at(key).unwrap();
    call(&mut m, "ADVAPI32.dll", "RegCloseKey", &[opened]);
    // _get_keyboard_layout_file.
    let path = put(&mut m, HEAP + 0x400, &format!("SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\{name}"));
    assert_eq!(call(&mut m, "ADVAPI32.dll", "RegOpenKeyExA", &[0x8000_0002, path, 0, 1, key]), 0);
    let key = m.read_u64_at(key).unwrap();
    let value = put(&mut m, HEAP + 0x500, "Layout File");
    m.write_u32_at(size, 0).unwrap();
    assert_eq!(call(&mut m, "ADVAPI32.dll", "RegQueryValueExA", &[key, value, 0, kind, 0, size]), 0);
    let length = m.read_u32_at(size).unwrap();
    assert_eq!(length as usize, file_of(layout).len() + 1);
    let folder = call(&mut m, "KERNEL32.dll", "GetSystemDirectoryA", &[0, 0]);
    let file = HEAP + 0x600;
    assert_eq!(call(&mut m, "KERNEL32.dll", "GetSystemDirectoryA", &[file, folder]), folder - 1);
    m.write_bytes_at(file + folder - 1, b"\\").unwrap();
    assert_eq!(call(&mut m, "ADVAPI32.dll", "RegQueryValueExA", &[key, value, 0, kind, file + folder, size]), 0);
    let path = String::from_utf8_lossy(&crate::win32::read_cstr_at(&mut m, file)).into_owned();
    assert!(path.ends_with(&format!("\\{}", file_of(layout))), "{path}");
    // load_layout_dll.
    let module = call(&mut m, "KERNEL32.dll", "LoadLibraryA", &[file]);
    assert_eq!(module, u64::from(crate::win32::kernel32::system_module_handle(file_of(layout)).unwrap()));
    let descriptor = put(&mut m, HEAP + 0x700, DESCRIPTOR);
    assert_ne!(call(&mut m, "KERNEL32.dll", "GetProcAddress", &[module, descriptor]), 0);
    let tables = call(&mut m, file_of(layout), DESCRIPTOR, &[]);
    assert!(tables != 0 && tables < 1 << 32);
    let mut gdk = Gdk::new(&mut m, tables as u32, 8);
    assert_eq!(gdk.char(0x41, 0, false).0, Some(u16::from(b'a')));
}
