//! WM_DROPFILES posted between two processes (#1565), against
//! `testdata/xmsg1565-windows.txt` (scripts/windows-oracle/xmsg1537.c round
//! 1565, Windows Server 2022, run 51291369301): a 64-bit sender and child,
//! a 64-bit sender and a 32-bit child, and a 32-bit sender and a 64-bit
//! child. The probe's blocks are made again, posted, taken by the child's
//! thread and read with DragQueryFile and DragQueryPoint, and what each
//! side saw compared with the line Windows printed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::win32::clipboard::{drag_query_file, drag_query_point, global_bytes};
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const ORACLE: &str = include_str!("../testdata/xmsg1565-windows.txt");
const OUT: u32 = 0x5_0000;

struct Program {
    ctx: ApiContext,
    memory: Sparse,
    windows: Vec<(u32, &'static str)>,
}

impl Program {
    fn new(x64: bool, windows: &[&'static str]) -> Self {
        let pid = kobj::with(|k| k.new_pid(1, false));
        let ctx = ApiContext::default();
        let memory = Sparse::new(if x64 { 8 } else { 4 });
        let thread = memory.current_thread();
        let mut names = Vec::new();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.pid = pid;
            shared.main_thread = thread;
            for (n, &name) in windows.iter().enumerate() {
                let hwnd = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | (0x1000 + 0x10 * n as u32);
                shared.gui.windows.push(GuestWindow { hwnd, thread, class: name.into(), ..Default::default() });
                kobj::with(|k| k.add_window(hwnd, pid));
                names.push((hwnd, name));
            }
        }
        Program { ctx, memory, windows: names }
    }

    fn hwnd(&self, name: &str) -> u32 {
        self.windows.iter().find(|w| w.1 == name).unwrap().0
    }

    /// A USER32 call: its value and the last error.
    fn api(&mut self, name: &'static str, args: &[u32]) -> (u32, u32) {
        let ctx = self.ctx.clone();
        ctx.shared.borrow_mut().last_error = 0;
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let outcome = crate::win32::x64::with_whole(&ctx, &wide, || crate::win32::dispatch_forwarded(&ctx, &mut self.memory, "USER32.dll", ImportName::named(name), args, 0));
        let value = outcome.unwrap_or_else(|| panic!("{name} not handled")).value;
        let error = ctx.shared.borrow().last_error;
        (value, error)
    }

    /// GlobalAlloc(flags, bytes.len()) holding `bytes`.
    fn block(&mut self, flags: u32, bytes: &[u8]) -> u32 {
        let handle = crate::win32::kernel32::global_alloc(&self.ctx, &mut self.memory, true, flags, bytes.len() as u32);
        let (data, _) = self.ctx.shared.borrow().heap.global_data(handle).unwrap();
        self.memory.write_bytes(data, bytes).unwrap();
        handle
    }

    /// GlobalSize: 0 for what is no block.
    fn size(&self, handle: u32) -> u32 {
        self.ctx.shared.borrow().heap.global_data(handle).map_or(0, |(_, size)| size)
    }

    /// The thread takes what other processes posted, and its next message.
    fn next(&mut self) -> Option<crate::win32::GuestMessage> {
        crate::win32::xmsg::take(&self.ctx);
        crate::win32::user::fetch_message(&self.ctx, &mut self.memory, 0, 0, 0, true, false)
    }

    /// DragQueryFileW or A of file `index`: the length asked for, the
    /// length copied and the name as the probe printed it.
    fn file(&mut self, drop: u32, index: u32, wide: bool) -> (u32, u32, String) {
        let ctx = self.ctx.clone();
        let asked = drag_query_file(&ctx, &mut self.memory, drop, index, 0, 0, wide);
        let copied = drag_query_file(&ctx, &mut self.memory, drop, index, OUT, 800, wide);
        let unit = if wide { 2 } else { 1 };
        let bytes = self.memory.read_bytes(OUT, copied as usize * unit).unwrap();
        let units: Vec<u32> = bytes.chunks(unit).map(|c| if wide { u32::from(u16::from_le_bytes([c[0], c[1]])) } else { u32::from(c[0]) }).collect();
        (asked, copied, printed(&units, wide))
    }
}

/// Units as the probe's `units` printed them.
fn printed(units: &[u32], wide: bool) -> String {
    units
        .iter()
        .map(|&u| match u {
            0x20..=0x7E if u != u32::from(b'\\') => char::from(u as u8).to_string(),
            _ if wide => format!("\\u{u:04x}"),
            _ => format!("\\x{u:02x}"),
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// The probe's `make_drop`: the header, filler bytes 0xA0 + k up to
/// `pfiles`, the list, `extra` bytes 0xE0 + k.
fn make_drop(pfiles: u32, point: (i32, i32), nc: bool, wide: bool, list: &[u8], extra: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [pfiles, point.0 as u32, point.1 as u32, nc as u32, wide as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend((20..pfiles).map(|k| (0xA0 + k) as u8));
    out.extend_from_slice(list);
    out.extend((0..extra).map(|k| (0xE0 + k) as u8));
    out
}

const GMEM_FIXED: u32 = 0;
const GMEM_MOVEABLE: u32 = 2;

/// The probe's block for case `name`: GlobalAlloc's flags and its bytes.
fn case(name: &str) -> Option<(u32, Vec<u8>)> {
    let wl = utf16("C:\\dir\\a.txt\0C:\\Za\u{17c}\u{f3}\u{142}\u{107}\\g\u{119}\u{15b}l\u{105}.txt\0D:\\\u{65e5}\u{672c}\\\u{e9}t\u{e9}.doc\0\0");
    let al: &[u8] = b"C:\\caf\xe9.txt\0D:\\b c\\d.txt\0\0";
    let two = utf16("E:\\one.txt\0E:\\two.txt\0\0");
    let long: String = "C:\\".chars().chain((0..290).map(|k| char::from(b'a' + (k % 26) as u8))).chain(".txt\0\0".chars()).collect();
    let block = match name {
        "wide4" => make_drop(20, (11, 22), false, true, &wl, 0),
        "ansi2nc" => make_drop(20, (-5, 300), true, false, al, 0),
        "longw" => make_drop(20, (1, 2), false, true, &utf16(&long), 0),
        "longa" => make_drop(20, (1, 2), false, false, long.as_bytes(), 0),
        "pfiles28extra12" => make_drop(28, (3, 4), false, true, &two, 12),
        "pfiles24" => make_drop(24, (3, 4), false, true, &two, 0),
        "pfiles22" => make_drop(22, (3, 4), false, true, &two, 0),
        "pfiles28ansi" => make_drop(28, (3, 4), false, false, al, 0),
        "ansiextra12" => make_drop(20, (3, 4), false, false, al, 12),
        "fixed" => return Some((GMEM_FIXED, make_drop(20, (5, 6), false, true, &two, 0))),
        "empty" => make_drop(20, (7, 8), false, true, &[0, 0, 0, 0], 0),
        "freednow" => make_drop(20, (9, 10), false, true, &two, 0),
        "notify" => make_drop(20, (12, 13), false, true, &two, 0),
        "short8" => vec![0; 8],
        _ => return None,
    };
    Some((GMEM_MOVEABLE, block))
}

/// `key=value` in a probe line.
fn word<'a>(line: &'a str, key: &str) -> &'a str {
    line.split(' ').find_map(|w| w.strip_prefix(key).and_then(|w| w.strip_prefix('='))).unwrap_or_else(|| panic!("{key} in {line}")).trim_end_matches(':')
}

/// One case as the probe printed it: the child's lines, then the sender's.
struct Printed {
    child: Vec<&'static str>,
    sender: &'static str,
}

/// The cases of the section `pair` ("x64-x64", ...), up to where the
/// probe's child had gone (its lines after give ERROR_INVALID_WINDOW_HANDLE).
fn section(pair: &str) -> Vec<Printed> {
    let mut lines = ORACLE.lines().skip_while(|l| !l.starts_with(&format!("== {pair} "))).skip(2);
    let mut out = Vec::new();
    let mut child = Vec::new();
    for line in lines.by_ref() {
        if line.starts_with("== ") || line.contains("err=1400") {
            break;
        }
        if line.starts_with("drop ") {
            out.push(Printed { child: std::mem::take(&mut child), sender: line });
        } else {
            child.push(line);
        }
    }
    out
}

/// What the sender's post did: its value and error, and its block's size
/// right after it (0: freed).
fn replay(pair: &str, sender_x64: bool, child_x64: bool) {
    let cases = section(pair);
    assert!(cases.len() >= 14, "{pair}: {} cases", cases.len());
    for printed in cases {
        let mut sender = Program::new(sender_x64, &["own"]);
        let mut child = Program::new(child_x64, &["pw", "pa"]);
        one(pair, &printed, &mut sender, &mut child);
        for program in [sender, child] {
            let pid = program.ctx.shared.borrow().pid;
            kobj::with(|k| k.end(pid, 0));
        }
    }
}

/// One case of the probe's, posted and taken.
fn one(pair: &str, printed: &Printed, sender: &mut Program, child: &mut Program) {
    {
        let line = printed.sender;
        let name = line.split(' ').nth(1).unwrap();
        let to = line.split(' ').nth(3).unwrap();
        let how = line.split(' ').nth(5).unwrap().trim_end_matches(':');
        let handle = match (name, case(name)) {
            ("noblock", _) => 0x1234_5678,
            ("zero", _) => 0,
            (_, Some((flags, bytes))) => sender.block(flags, &bytes),
            _ => panic!("{name}"),
        };
        let hwnd = child.hwnd(to);
        let function = match how {
            "PostMessageW" => "PostMessageW",
            "PostMessageA" => "PostMessageA",
            _ => "SendNotifyMessageW",
        };
        let (r, error) = sender.api(function, &[hwnd, WM_DROPFILES, handle, 0]);
        assert_eq!((r.to_string(), error.to_string()), (word(line, "r").to_string(), word(line, "err").to_string()), "{pair} {line}");
        let now = word(line, "sender_now").split('/').next().unwrap();
        if now != "-1" {
            assert_eq!(sender.size(handle).to_string(), now, "{pair} {line}: the sender's block after the post");
        }
        if word(line, "freed") != "-1/0" {
            // GlobalFree right after the post: refused, the block gone.
            assert!(!sender.ctx.shared.borrow().heap.global_free(handle), "{pair} {line}");
        }
        if function == "SendNotifyMessageW" {
            // Not copied: the sender's handle as it is, still the sender's.
            crate::win32::xmsg::take(&child.ctx);
            let sent = child.ctx.shared.borrow().gui.sent.iter().find(|m| m.message == WM_DROPFILES).map(|m| m.wparam);
            assert_eq!(sent, Some(handle), "{pair} {line}");
            assert_eq!(sender.size(handle).to_string(), word(line, "sender_after"), "{pair} {line}");
            return;
        }
        let got = child.next();
        let Some(first) = printed.child.first() else {
            assert!(got.is_none() && r == 0, "{pair} {line}: nothing arrived");
            return;
        };
        let got = got.unwrap_or_else(|| panic!("{pair} {line}: arrived"));
        assert_eq!((got.hwnd, got.message), (hwnd, WM_DROPFILES));
        let drop = got.wparam;
        // A handle of the child's own heap (its number may be the one the
        // sender's heap gave: each process's heap is its own).
        assert_ne!(drop & 0xFFFF_0000, TOKEN, "{pair} {line}: made");
        let size = child.size(drop);
        assert_eq!(size.to_string(), word(first, "size"), "{pair} {first}");
        assert_eq!(child.ctx.shared.borrow().heap.global_data(drop).map(|(data, _)| data != drop), Some(word(first, "fixed") == "0"), "{pair} {first}: moveable");
        let bytes = global_bytes(&child.ctx, &mut child.memory, drop).unwrap();
        assert_eq!(hex(&bytes[..bytes.len().min(40)]), word(first, "head"), "{pair} {first}");
        assert_eq!(hex(&bytes[bytes.len().saturating_sub(24)..]), word(first, "tail"), "{pair} {first}");
        // (A wide list past a header of another size: DragQueryFile reads
        // it as ANSI on Windows, #1585; its copy is what this is about.)
        if !name.starts_with("pfiles2") || name == "pfiles28ansi" {
            let count = drag_query_file(&child.ctx, &mut child.memory, drop, u32::MAX, 0, 0, true);
            assert_eq!(format!("{count}/{count}"), word(first, "files"), "{pair} {first}");
            let ctx = child.ctx.clone();
            let client = drag_query_point(&ctx, &mut child.memory, drop, OUT);
            let (x, y) = (child.memory.read_u32(OUT).unwrap() as i32, child.memory.read_u32(OUT + 4).unwrap() as i32);
            let point = word(first, "point");
            let (px, py) = point.split_once(',').unwrap();
            assert_eq!(x.to_string(), px, "{pair} {first}");
            if py != "~" {
                assert_eq!(y.to_string(), py, "{pair} {first}");
            }
            assert_eq!(client.to_string(), word(first, "client"), "{pair} {first}");
            for file in printed.child.iter().filter(|l| l.starts_with("    file ")) {
                let index: u32 = file.split(' ').nth(5).unwrap().parse().unwrap();
                let quoted: Vec<&str> = file.split('"').collect();
                for (wide, key, text) in [(true, "w", quoted[1]), (false, "a", quoted[3])] {
                    let (asked, copied, read) = child.file(drop, index, wide);
                    assert_eq!(format!("{asked}/{copied}"), word(file, key), "{pair} {file}");
                    assert_eq!(read, text, "{pair} {file}");
                }
            }
        }
        // DragFinish: the child's block gone.
        let ctx = child.ctx.clone();
        let finish = crate::win32::dispatch_forwarded(&ctx, &mut child.memory, "SHELL32.dll", ImportName::named("DragFinish"), &[drop], 0);
        assert!(finish.is_some(), "DragFinish handled");
        assert_eq!(child.size(drop), 0, "{pair} {line}: freed by DragFinish");
    }
}

#[test]
fn a_posted_drop_reaches_a_64_bit_window_of_another_process_as_a_block_of_its_own() {
    replay("x64-x64", true, true);
}

#[test]
fn a_64_bit_programs_posted_drop_reaches_a_32_bit_window() {
    replay("x64-x86", true, false);
}

#[test]
fn a_32_bit_programs_posted_drop_reaches_a_64_bit_window() {
    replay("x86-x64", false, true);
}

#[test]
fn a_drop_posted_within_one_process_keeps_its_handle() {
    let mut program = Program::new(false, &["own"]);
    let (_, bytes) = case("wide4").unwrap();
    let handle = program.block(GMEM_MOVEABLE, &bytes);
    let own = program.hwnd("own");
    assert_eq!(program.api("PostMessageW", &[own, WM_DROPFILES, handle, 0]), (1, 0));
    assert_eq!(program.size(handle), bytes.len() as u32, "not freed");
    let got = program.next().expect("posted");
    assert_eq!((got.message, got.wparam), (WM_DROPFILES, handle), "the same handle");
    // And no handle needed within one process either (as before).
    assert_eq!(program.api("PostMessageW", &[own, WM_DROPFILES, 0, 0]), (1, 0));
    let pid = program.ctx.shared.borrow().pid;
    kobj::with(|k| k.end(pid, 0));
}

#[test]
fn a_drop_to_a_window_destroyed_before_its_thread_looked_leaves_no_block() {
    let mut sender = Program::new(true, &["own"]);
    let mut child = Program::new(false, &["pw"]);
    let (_, bytes) = case("ansi2nc").unwrap();
    let handle = sender.block(GMEM_MOVEABLE, &bytes);
    let pw = child.hwnd("pw");
    assert_eq!(sender.api("PostMessageA", &[pw, WM_DROPFILES, handle, 0]), (1, 0));
    crate::win32::xmsg::take(&child.ctx);
    let used = child.ctx.shared.borrow().heap.blocks().len();
    child.ctx.shared.borrow_mut().gui.posted.retain(|m| m.hwnd != pw);
    assert!(child.next().is_none());
    assert_eq!(child.ctx.shared.borrow().heap.blocks().len(), used, "no block made");
    for program in [sender, child] {
        let pid = program.ctx.shared.borrow().pid;
        kobj::with(|k| k.end(pid, 0));
    }
}
