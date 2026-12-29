//! Raw input as `raw1612.c` measured it on Windows Server 2025 (runs
//! 51596692433, 51597695332; Server 2022 answered the same), replayed in
//! a 64-bit process and a 32-bit one under WOW64
//! (`testdata/raw1612-x64-windows.txt`, `raw1612-x86-windows.txt`,
//! `raw1612-r3-*-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::inputhook::Injected;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestMemory;

const X64: &str = include_str!("../testdata/raw1612-x64-windows.txt");
const X86: &str = include_str!("../testdata/raw1612-x86-windows.txt");
const R3_X64: &str = include_str!("../testdata/raw1612-r3-x64-windows.txt");
const R3_X86: &str = include_str!("../testdata/raw1612-r3-x86-windows.txt");

/// The test's window, at (100, 100), 400 by 300, as the probe's.
pub(crate) const WIN: u32 = 0x0001_0040;
/// Scratch memory.
const BUF: u32 = 0x4000;
const SIZE: u32 = 0x3F00;
const COUNT: u32 = 0x3E00;

pub(crate) struct Process {
    pub ctx: ApiContext,
    pub m: Sparse,
    pub x64: bool,
}

impl Process {
    /// A 64-bit process, or a 32-bit one on (OTW's) 64-bit Windows, with
    /// the window WIN and no raw input registered anywhere yet.
    pub fn new(x64: bool) -> Self {
        registry::reset_for_test();
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.needs_nt = true;
            shared.gui.screen = (1024, 768);
        }
        let mut p = Process { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64 };
        p.window(WIN, 0x9000_0000, 0);
        p
    }

    pub fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "USER32.dll", &import, &args, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.map_or(outcome.value, |w| w as u32)
    }

    pub fn error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    /// SetLastError(0) (it is in the thread's TEB, #2494).
    pub fn clear_error(&mut self) {
        self.ctx.set_thread_error(&mut self.m, self.x64, 0);
    }

    pub fn window(&mut self, hwnd: u32, style: u32, parent: u32) -> u32 {
        let thread = self.m.current_thread();
        let (x, y) = if parent == 0 { (100, 100) } else { (0, 0) };
        let window = crate::win32::GuestWindow { hwnd, thread, parent, style, visible: true, x, y, width: 400, height: 300, ..Default::default() };
        self.ctx.shared.borrow_mut().gui.windows.push(window);
        hwnd
    }

    /// RegisterRawInputDevices of one RAWINPUTDEVICE: (ok, error).
    pub fn register(&mut self, page: u16, usage: u16, flags: u32, hwnd: u32, size: u32) -> (u32, u32) {
        self.clear_error();
        let _ = self.m.write_u32(BUF, u32::from(page) | u32::from(usage) << 16);
        let _ = self.m.write_u32(BUF + 4, flags);
        let _ = self.m.write_u64(BUF + 8, u64::from(hwnd));
        let ok = self.call("RegisterRawInputDevices", &[BUF, 1, size]);
        (ok, self.error())
    }

    fn device_size(&self) -> u32 {
        if self.x64 { 16 } else { 12 }
    }

    fn header(&self) -> u32 {
        if self.x64 { 24 } else { 16 }
    }

    /// The WM_INPUT messages delivered to the process since it last
    /// looked, taken off its queue.
    pub fn inputs(&mut self) -> Vec<GuestMessage> {
        take_delivered(&self.ctx);
        let mut shared = self.ctx.shared.borrow_mut();
        let all: Vec<GuestMessage> = shared.gui.posted.iter().copied().collect();
        shared.gui.posted.retain(|m| m.message != WM_INPUT);
        all.into_iter().filter(|m| m.message == WM_INPUT).collect()
    }
}

/// A field's number in a probe line ("dx=-3", "flags=0x1", "size=48").
fn field(line: &str, name: &str) -> i64 {
    let at = line.find(&format!(" {name}=")).unwrap_or_else(|| panic!("{name} in {line}")) + name.len() + 2;
    let text: String = line[at..].chars().take_while(|c| !c.is_whitespace() && *c != ',' && *c != ')').collect();
    match text.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).unwrap(),
        None => text.parse().unwrap_or_else(|_| panic!("{name}={text}")),
    }
}

/// The bytes of a "bytes len=N: 01000000 ..." line.
fn hex_bytes(line: &str) -> Vec<u8> {
    let words = line.split(": ").nth(1).unwrap();
    words.split_whitespace().flat_map(|w| (0..w.len()).step_by(2).map(move |i| u8::from_str_radix(&w[i..i + 2], 16).unwrap())).collect()
}

fn line<'a>(text: &'a str, start: &str) -> &'a str {
    text.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no line {start:?}"))
}

/// The SendInput lines of the probe's `events` up to GetRawInputBuffer,
/// each as an INPUT, and the WM_INPUT records Windows wrote for them.
fn measured_events(text: &str) -> (Vec<Injected>, Vec<Vec<u8>>) {
    let start = text.find("== mouse moves").unwrap();
    let end = text.find("== GetRawInputBuffer").unwrap();
    let (mut inputs, mut records) = (Vec::new(), Vec::new());
    for l in text[start..end].lines() {
        if l.starts_with("SendInput mouse") {
            inputs.push(Injected::Mouse { dx: field(l, "dx") as i32, dy: field(l, "dy") as i32, data: field(l, "data") as u32, flags: field(l, "flags") as u32 });
        } else if l.starts_with("SendInput key") {
            inputs.push(Injected::Key { vk: field(l, "vk") as u16, scan: field(l, "scan") as u16, flags: field(l, "flags") as u32 });
        } else if l.starts_with("  bytes len=") {
            records.push(hex_bytes(l));
        }
    }
    (inputs, records)
}

fn extra(input: &Injected) -> u64 {
    match input {
        Injected::Mouse { .. } => 0x1234,
        Injected::Key { .. } => 0x5678,
    }
}

#[test]
fn send_input_makes_the_records_windows_wrote() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        assert_eq!(p.register(1, 2, 0, WIN, p.device_size()), (1, 0));
        assert_eq!(p.register(1, 6, 0, WIN, p.device_size()), (1, 0));
        let (inputs, measured) = measured_events(text);
        let mut made = Vec::new();
        for input in &inputs {
            crate::win32::inputhook::inject(&p.ctx, &[(*input, 0, extra(input))]);
            for message in p.inputs() {
                assert_eq!((message.hwnd, message.wparam), (WIN, RIM_INPUT));
                let bytes = p.ctx.shared.borrow().rawinput.record(message.lparam).unwrap().bytes(x64);
                made.push(bytes);
            }
        }
        // (KEYEVENTF_UNICODE made none: 17 mouse records, 12 keys.)
        assert_eq!(made.len(), measured.len(), "x64={x64}");
        for (i, (made, measured)) in made.iter().zip(&measured).enumerate() {
            assert_eq!(made, measured, "record {i} x64={x64}");
        }
    }
}

#[test]
fn get_raw_input_data_answers_as_windows_did() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        p.register(1, 2, 0, WIN, p.device_size());
        crate::win32::inputhook::inject(&p.ctx, &[(Injected::Mouse { dx: 5, dy: -3, data: 0, flags: 1 }, 0, 0x1234)]);
        let handle = p.inputs()[0].lparam;
        let header = p.header();
        // (The first WM_INPUT's; the device section has a "badcmd" too.)
        let section = &text[text.find("WM_INPUT wparam").unwrap()..];
        let get = |p: &mut Process, command: u32, at: u32, size: u32, header: u32| {
            let _ = p.m.write_u32(SIZE, size);
            p.clear_error();
            let ret = p.call("GetRawInputData", &[handle, command, at, SIZE, header]);
            (ret as i32 as i64, i64::from(p.m.read_u32(SIZE).unwrap()), i64::from(p.error()))
        };
        let want = |label: &str| {
            let l = line(section, &format!("  {label} ret="));
            let err = if l.contains(" err=") { field(l, "err") } else { 0 };
            (field(l, "ret"), field(l, "size"), err)
        };
        let text = section;
        assert_eq!(get(&mut p, RID_INPUT, 0, 0, header), want("query input"), "x64={x64}");
        assert_eq!(get(&mut p, RID_HEADER, 0, 0, header), want("query header"));
        // (WOW64: a buffer too small is told the 64-bit size, 48.)
        assert_eq!(get(&mut p, RID_INPUT, BUF, 4, header), want("small"));
        assert_eq!(get(&mut p, RID_INPUT, BUF, 256, header + 1), want("badhdr"));
        assert_eq!(get(&mut p, 0x1234, BUF, 256, header), want("badcmd"));
        assert_eq!(get(&mut p, RID_INPUT, BUF, 256, header), want("read"));
        let l = line(text, "  header ret=");
        let (ret, ..) = get(&mut p, RID_HEADER, BUF, 256, header);
        assert_eq!((ret, i64::from(p.m.read_u32(BUF + 4).unwrap())), (field(l, "ret"), field(l, "dwsize")));
        // No such record: ERROR_INVALID_HANDLE (r3: a made-up one, NULL).
        let r3 = if x64 { R3_X64 } else { R3_X86 };
        for (label, bad) in [("r3 data badhandle", 0x1234), ("r3 data null", 0)] {
            let _ = p.m.write_u32(SIZE, 256);
            let ret = p.call("GetRawInputData", &[bad, RID_INPUT, BUF, SIZE, header]);
            assert_eq!((ret as i32 as i64, i64::from(p.error())), (field(line(r3, label), "ret"), field(line(r3, label), "err")), "{label}");
        }
    }
}

#[test]
fn a_record_lasts_until_the_thread_takes_the_next() {
    // r3: GetRawInputData still reads a WM_INPUT's record after
    // DefWindowProc, and not once the thread took a later one.
    let mut p = Process::new(true);
    p.register(1, 6, 0, WIN, 16);
    let thread = p.m.current_thread();
    let key = |p: &mut Process, flags: u32| {
        crate::win32::inputhook::inject(&p.ctx, &[(Injected::Key { vk: 0x48, scan: 0, flags }, 0, 0)]);
        p.inputs()[0]
    };
    let first = key(&mut p, 0);
    taken(&p.ctx, thread, &first);
    let read = |p: &mut Process, handle: u32| {
        let _ = p.m.write_u32(SIZE, 256);
        p.call("GetRawInputData", &[handle, RID_INPUT, BUF, SIZE, 24]) as i32
    };
    assert_eq!(read(&mut p, first.lparam) as i64, field(line(R3_X64, "r3 data after DefWindowProc"), "ret"));
    let second = key(&mut p, 2);
    taken(&p.ctx, thread, &second);
    assert_eq!(read(&mut p, first.lparam) as i64, field(line(R3_X64, "r3 data after more input"), "ret"));
    assert_eq!(p.error() as i64, field(line(R3_X64, "r3 data after more input"), "err"));
}

#[test]
fn get_raw_input_buffer_gives_64_bit_headers_under_wow64() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        p.register(1, 2, 0, WIN, p.device_size());
        p.register(1, 6, 0, WIN, p.device_size());
        let header = p.header();
        let buffer = |p: &mut Process, at: u32, size: u32, header: u32| {
            let _ = p.m.write_u32(SIZE, size);
            p.clear_error();
            let ret = p.call("GetRawInputBuffer", &[at, SIZE, header]);
            (ret as i32 as i64, i64::from(p.m.read_u32(SIZE).unwrap()), i64::from(p.error()))
        };
        let want = |text: &str, label: &str| {
            let l = line(text, label);
            (field(l, "ret"), field(l, "size"), field(l, "err"))
        };
        // Nothing waiting (r3): 0 and a size of 0.
        let r3 = if x64 { R3_X64 } else { R3_X86 };
        assert_eq!(buffer(&mut p, 0, 0, header), want(r3, "r3-empty buffer query"));
        assert_eq!(buffer(&mut p, BUF, 8, header), want(r3, "r3-empty buffer small"));
        assert_eq!(buffer(&mut p, BUF, 4096, header), want(r3, "r3-empty buffer ret"));
        crate::win32::inputhook::inject(
            &p.ctx,
            &[
                (Injected::Mouse { dx: 1, dy: 1, data: 0, flags: 1 }, 0, 0x1234),
                (Injected::Mouse { dx: 2, dy: 2, data: 0, flags: 1 }, 0, 0x1234),
                (Injected::Key { vk: 0x43, scan: 0, flags: 0 }, 0, 0x5678),
            ],
        );
        take_delivered(&p.ctx);
        assert_eq!(buffer(&mut p, 0, 0, header), want(text, "buf buffer query"), "x64={x64}");
        assert_eq!(buffer(&mut p, BUF, 8, header), want(text, "buf buffer small"));
        assert_eq!(buffer(&mut p, BUF, 4096, header + 1), want(text, "buf buffer badhdr"));
        assert_eq!(buffer(&mut p, BUF, 4096, header), want(text, "buf buffer ret="));
        let start = text.find("buf buffer ret=").unwrap();
        let mut offsets = Vec::new();
        for l in text[start..].lines().take_while(|l| !l.starts_with("buf DefRawInputProc")) {
            if l.starts_with("  rec ") && l.contains(" offset=") {
                offsets.push(field(l, "offset") as u32);
            } else if l.starts_with("  rec len=") {
                let measured = hex_bytes(l);
                let at = *offsets.last().unwrap();
                assert_eq!(p.m.read_bytes(BUF + at, measured.len()).unwrap(), measured, "record at {at} x64={x64}");
            }
        }
        assert_eq!(offsets, [0, 48, 96]);
        // Taken with their WM_INPUT messages.
        assert!(p.ctx.shared.borrow().gui.posted.iter().all(|m| m.message != WM_INPUT));
        for (label, records, size) in [("DefRawInputProc(0)", 0, header), ("DefRawInputProc(1)", 1, header), ("DefRawInputProc(badhdr)", 1, header - 1)] {
            let ret = p.call("DefRawInputProc", &[BUF, records, size]) as i32;
            assert_eq!(i64::from(ret), field(line(text, &format!("buf {label}")), "ret"), "{label}");
        }
    }
}

#[test]
fn a_32_bit_windows_writes_32_bit_headers() {
    let mut p = Process::new(false);
    p.ctx.shared.borrow_mut().needs_nt = false;
    p.register(1, 2, 0, WIN, 12);
    crate::win32::inputhook::inject(&p.ctx, &[(Injected::Mouse { dx: 1, dy: 1, data: 0, flags: 1 }, 0, 0)]);
    take_delivered(&p.ctx);
    let _ = p.m.write_u32(SIZE, 256);
    assert_eq!(p.call("GetRawInputBuffer", &[BUF, SIZE, 16]), 1);
    assert_eq!(p.m.read_u32(BUF + 4), Some(40));
}

#[test]
fn registration_is_checked_as_windows_checks_it() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        let s = p.device_size();
        // The probe's `registration`, in its order.
        let cases: [(&str, u16, u16, u32, u32, u32); 26] = [
            ("badsize", 1, 2, 0, WIN, s + 1),
            ("remove-hwnd", 1, 2, RIDEV_REMOVE, WIN, s),
            ("remove-unreg", 1, 2, RIDEV_REMOVE, 0, s),
            ("sink-null", 1, 2, RIDEV_INPUTSINK, 0, s),
            ("exinputsink-null", 1, 2, RIDEV_EXINPUTSINK, 0, s),
            ("pageonly-usage", 1, 2, RIDEV_PAGEONLY, WIN, s),
            ("pageonly", 1, 0, RIDEV_PAGEONLY, WIN, s),
            ("remove-pageonly", 1, 0, RIDEV_REMOVE | RIDEV_PAGEONLY, 0, s),
            ("excludeonly", 1, 2, RIDEV_EXCLUDE, 0, s),
            ("remove-exclude", 1, 2, RIDEV_REMOVE, 0, s),
            ("badflag", 1, 2, 0x8000_0000, WIN, s),
            // (RIDEV_NOHOTKEYS, a keyboard's 0x200.)
            ("nolegacy-kbd-hotkeys", 1, 6, RIDEV_CAPTUREMOUSE, WIN, s),
            ("capture-without-nolegacy", 1, 2, RIDEV_CAPTUREMOUSE, WIN, s),
            ("capture-mouse", 1, 2, RIDEV_CAPTUREMOUSE | RIDEV_NOLEGACY, WIN, s),
            ("nolegacy-hid", 1, 4, RIDEV_NOLEGACY, WIN, s),
            ("badhwnd", 1, 2, 0, 0x0123_4560, s),
            ("null-target", 1, 2, 0, 0, s),
            ("mouse", 1, 2, 0, WIN, s),
            ("mouse-again", 1, 2, RIDEV_DEVNOTIFY, WIN, s),
            // (A keyboard and its removal in one call: "pair-same".)
            ("pair-same", 1, 6, 0, WIN, s),
            ("pair-same", 1, 6, RIDEV_REMOVE, 0, s),
            // `== remove`, after the input sections registered the keyboard.
            ("kbd", 1, 6, 0, WIN, s),
            ("remove-mouse", 1, 2, RIDEV_REMOVE, 0, s),
            ("remove-kbd", 1, 6, RIDEV_REMOVE, 0, s),
            ("devnotify", 1, 2, RIDEV_DEVNOTIFY, WIN, s),
            ("devnotify-kbd", 1, 6, RIDEV_DEVNOTIFY, WIN, s),
        ];
        for (label, page, usage, flags, hwnd, size) in cases {
            let l = line(text, &format!("reg {label} ok="));
            assert_eq!(p.register(page, usage, flags, hwnd, size), (field(l, "ok") as u32, field(l, "err") as u32), "{label} x64={x64}");
            // What GetRegisteredRawInputDevices gave after some of them
            // (RIDEV_DEVNOTIFY is not given back).
            let listing = match label {
                "pageonly" => Some("pageonly"),
                "excludeonly" => Some("exclude"),
                "null-target" => Some("null-target"),
                "remove-kbd" => Some("removed"),
                "devnotify-kbd" => Some("devnotify"),
                _ if label == "pair-same" && flags != 0 => Some("mouse"),
                _ => None,
            };
            if let Some(tag) = listing {
                let _ = p.m.write_u32(COUNT, 8);
                let n = p.call("GetRegisteredRawInputDevices", &[BUF + 0x100, COUNT, s]);
                let regs: Vec<(u16, u32, bool)> = (0..n)
                    .map(|i| {
                        let at = BUF + 0x100 + i * s;
                        let (usage, flags, hwnd) = (p.m.read_u32(at).unwrap() >> 16, p.m.read_u32(at + 4).unwrap(), p.m.read_u32(at + 8).unwrap());
                        (usage as u16, flags, hwnd == WIN)
                    })
                    .collect();
                let start = text.find(&format!("{tag} registered ret=")).unwrap();
                let measured: Vec<(u16, u32, bool)> = text[start..]
                    .lines()
                    .skip(1)
                    .take_while(|l| l.starts_with("  page="))
                    .map(|l| (field(l, "usage") as u16, field(l, "flags") as u32, l.ends_with("target=win")))
                    .collect();
                assert_eq!(regs, measured, "{tag} x64={x64}");
            }
        }
        // RIDEV_DEVNOTIFY: GIDC_ARRIVAL for the device, to the window
        // (`mouse-again`'s, then `devnotify`'s and `devnotify-kbd`'s).
        let posted: Vec<(u32, u32)> = p.ctx.shared.borrow().gui.posted.iter().filter(|m| m.message == WM_INPUT_DEVICE_CHANGE).map(|m| (m.wparam, m.lparam)).collect();
        assert_eq!(posted, [(GIDC_ARRIVAL, devices::MOUSE), (GIDC_ARRIVAL, devices::MOUSE), (GIDC_ARRIVAL, devices::KEYBOARD)]);
        // No devices: FALSE, no error.
        for (label, count) in [("reg zero", 0), ("reg null1", 1)] {
            p.clear_error();
            let l = line(text, label);
            assert_eq!((i64::from(p.call("RegisterRawInputDevices", &[0, count, s])), i64::from(p.error())), (field(l, "ok"), field(l, "err")), "{label}");
        }
    }
}

#[test]
fn registered_devices_are_listed_as_windows_lists_them() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        let s = p.device_size();
        p.register(1, 2, 0, 0, s);
        p.register(1, 6, RIDEV_CAPTUREMOUSE, WIN, s);
        let list = |p: &mut Process, at: u32, count: u32, size: u32| {
            let _ = p.m.write_u32(COUNT, count);
            let ret = p.call("GetRegisteredRawInputDevices", &[at, COUNT, size]) as i32;
            (i64::from(ret), i64::from(p.m.read_u32(COUNT).unwrap()), i64::from(p.error()))
        };
        let want = |label: &str| {
            let l = line(text, label);
            (field(l, "ret"), field(l, "n"), if l.contains(" err=") { field(l, "err") } else { 0 })
        };
        p.clear_error();
        assert_eq!(list(&mut p, 0, 0, s), want("null-target registered count"));
        assert_eq!(list(&mut p, BUF, 1, s), want("null-target registered small"));
        let (ret, ..) = list(&mut p, BUF, 8, s);
        assert_eq!(ret, field(line(text, "null-target registered ret="), "ret"));
        assert_eq!(list(&mut p, 0, 8, s + 1).0, field(line(text, "registered badsize"), "ret"));
        assert_eq!(p.error() as i64, field(line(text, "registered badsize"), "err"));
    }
}

#[test]
fn the_devices_are_a_mouse_and_a_keyboard() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        let size = if x64 { 16 } else { 8 };
        let measured = |label: &str| {
            let l = line(text, label);
            (field(l, "ret") as i32, if l.contains(" n=") { field(l, "n") as u32 } else { 0 }, field(l, "err") as u32)
        };
        let list = |p: &mut Process, at: u32, count_at: u32, size: u32| {
            let _ = p.m.write_u32(COUNT, 32);
            if at != 0 {
                let _ = p.m.write_u32(COUNT, 1);
            }
            p.clear_error();
            let ret = p.call("GetRawInputDeviceList", &[at, count_at, size]) as i32;
            (ret, if count_at == 0 { 0 } else { p.m.read_u32(COUNT).unwrap() }, p.error())
        };
        assert_eq!(list(&mut p, 0, COUNT, size), measured("list count"), "x64={x64}");
        assert_eq!(list(&mut p, 0, COUNT, size + 1).0 as u32, u32::MAX);
        assert_eq!(p.error(), measured("list badsize").2);
        assert_eq!(list(&mut p, BUF, COUNT, size), measured("list small"));
        assert_eq!((list(&mut p, 0, 0, size).0, p.error()), (-1, measured("list nullcount").2));
        let _ = p.m.write_u32(COUNT, 32);
        assert_eq!(p.call("GetRawInputDeviceList", &[BUF, COUNT, size]), 2);
        let device = |p: &mut Process, i: u32| p.m.read_u32(BUF + i * size).unwrap();
        let kinds: Vec<u32> = (0..2).map(|i| p.m.read_u32(BUF + i * size + size / 2).unwrap()).collect();
        assert_eq!(kinds, [RIM_TYPEMOUSE, RIM_TYPEKEYBOARD]);
        let (mouse, keyboard) = (device(&mut p, 0), device(&mut p, 1));
        let info = |p: &mut Process, device: u32, command: u32, at: u32, size: u32, w: bool| {
            let _ = p.m.write_u32(SIZE, size);
            p.clear_error();
            let ret = p.call(if w { "GetRawInputDeviceInfoW" } else { "GetRawInputDeviceInfoA" }, &[device, command, at, SIZE]) as i32;
            (ret, p.m.read_u32(SIZE).unwrap(), p.error())
        };
        for device in [mouse, keyboard] {
            // RIDI_DEVICENAME: two past the name, twice that for the A
            // form's question.
            let units = devices::name(device).len() as u32 + 2;
            assert_eq!(info(&mut p, device, devices::RIDI_DEVICENAME, 0, 0, true), (0, units, 0));
            assert_eq!(info(&mut p, device, devices::RIDI_DEVICENAME, 0, 0, false), (0, units * 2, 0));
            assert_eq!(info(&mut p, device, devices::RIDI_DEVICENAME, BUF, 3, true), (-1, units, 122));
            assert_eq!(info(&mut p, device, devices::RIDI_DEVICENAME, BUF, 512, true).0 as u32, units);
            assert_eq!(info(&mut p, device, devices::RIDI_DEVICENAME, BUF, 512, false).0 as u32, units);
            assert_eq!(p.m.read_bytes(BUF, 4).unwrap(), br"\\?\");
            assert_eq!(info(&mut p, device, devices::RIDI_DEVICEINFO, 0, 0, true), (0, 32, 0));
            assert_eq!(info(&mut p, device, devices::RIDI_DEVICEINFO, BUF, 8, true), (-1, 32, 122));
            let _ = p.m.write_u32(BUF, 0);
            assert_eq!(info(&mut p, device, devices::RIDI_DEVICEINFO, BUF, 32, true).0, 32, "cbSize 0 is answered too");
            assert_eq!(info(&mut p, device, devices::RIDI_PREPARSEDDATA, 0, 0, true), (0, 0, 0));
            assert_eq!(info(&mut p, device, 0x12345, 0, 0, true), (-1, 0, 87));
        }
        // The keyboard's RID_DEVICE_INFO is Windows'; the mouse's but for
        // its 3 buttons (Windows' had 5).
        let _ = info(&mut p, keyboard, devices::RIDI_DEVICEINFO, BUF, 32, true);
        let start = text.find("dev 1 type=1").unwrap();
        let measured_info = hex_bytes(text[start..].lines().find(|l| l.starts_with("  info len=")).unwrap());
        assert_eq!(p.m.read_bytes(BUF, 32).unwrap(), measured_info);
        let _ = info(&mut p, mouse, devices::RIDI_DEVICEINFO, BUF, 32, true);
        let mut measured_mouse = hex_bytes(text.lines().find(|l| l.starts_with("  info len=")).unwrap());
        measured_mouse[12] = 3;
        assert_eq!(p.m.read_bytes(BUF, 32).unwrap(), measured_mouse);
        for (label, device) in [("info nullhandle", 0), ("info badhandle", 0x12345)] {
            let (ret, _, err) = info(&mut p, device, devices::RIDI_DEVICEINFO, BUF, 32, true);
            assert_eq!((ret as i64, err as i64), (field(line(text, label), "ret"), field(line(text, label), "err")), "{label}");
        }
    }
}

#[test]
fn nolegacy_leaves_only_raw_input() {
    let mut p = Process::new(true);
    p.ctx.shared.borrow_mut().gui.focus_hwnd = WIN;
    // (Its procedure here answers HTNOWHERE, which gets no mouse message,
    // #2710: the window has the capture.)
    p.ctx.shared.borrow_mut().gui.capture = WIN;
    let routed = |p: &mut Process, event: crate::win32::RawInput| {
        p.ctx.shared.borrow_mut().gui.queue.clear();
        crate::win32::user::route_input(&p.ctx, &mut p.m, event);
        p.ctx.shared.borrow().gui.queue.len()
    };
    let moved = crate::win32::RawInput::Move { x: 200, y: 200 };
    let key = crate::win32::RawInput::Key { vk: 0x44, down: true, ch: None, origin: None, given: None };
    assert_ne!(routed(&mut p, moved), 0);
    assert_ne!(routed(&mut p, key), 0);
    // `nolegacy`: WM_INPUT alone, no WM_MOUSEMOVE, no WM_KEYDOWN.
    p.register(1, 2, RIDEV_NOLEGACY, WIN, 16);
    p.register(1, 6, RIDEV_NOLEGACY, WIN, 16);
    assert_eq!(routed(&mut p, crate::win32::RawInput::Move { x: 210, y: 200 }), 0);
    assert_eq!(routed(&mut p, key), 0);
    assert_eq!(routed(&mut p, crate::win32::RawInput::Wheel { x: 210, y: 200, delta: 120, horizontal: false }), 0);
    // Taken back: the legacy messages again.
    p.register(1, 2, 0, WIN, 16);
    assert_ne!(routed(&mut p, crate::win32::RawInput::Move { x: 220, y: 200 }), 0);
}

#[test]
fn sinks_get_input_only_when_windows_gives_it() {
    let g = |pid: u32, usage: u16, flags: u32| registry::Registration { pid, page: 1, usage, flags, hwnd: 0x10 + pid };
    let key = record::from_key(0, false, false, 0x47, 0x100, 0, 0);
    let mouse = record::from_mouse_input(1, 0, 0, 1, 0).unwrap();
    // The foreground (1) registered the keyboard: a background process
    // without a sink gets nothing, an INPUTSINK one RIM_INPUTSINK, an
    // EXINPUTSINK one nothing (run 51596692433, `another process`).
    for (flags, want) in [(0, None), (RIDEV_INPUTSINK, Some(RIM_INPUTSINK)), (RIDEV_EXINPUTSINK, None)] {
        let regs = [g(1, 6, 0), g(2, 6, flags), g(2, 2, flags)];
        let to = registry::recipients(&regs, 1, &key);
        assert_eq!(to.iter().find(|r| r.0 == 2).map(|r| r.2), want, "flags {flags:#x}");
        assert_eq!(to.iter().find(|r| r.0 == 1).map(|r| r.2), Some(RIM_INPUT));
        // The mouse, which the foreground did not register: an
        // EXINPUTSINK has it.
        let to = registry::recipients(&regs, 1, &mouse);
        let want_mouse = if flags == 0 { None } else { Some(RIM_INPUTSINK) };
        assert_eq!(to.iter().find(|r| r.0 == 2).map(|r| r.2), want_mouse, "mouse, flags {flags:#x}");
    }
    // A page-only registration takes both; an excluded usage none.
    let regs = [g(1, 0, RIDEV_PAGEONLY), g(1, 2, RIDEV_EXCLUDE)];
    assert_eq!(registry::recipients(&regs, 1, &key).len(), 1);
    assert!(registry::recipients(&regs, 1, &mouse).is_empty());
}

#[test]
fn the_kernels_reports_are_the_devices_records() {
    let mut p = Process::new(true);
    // (The desktop's input goes to the foreground process.)
    let pid = p.ctx.shared.borrow().pid;
    crate::win32::foreground::set_by_user(pid, WIN);
    p.register(1, 2, 0, WIN, 16);
    p.register(1, 6, 0, WIN, 16);
    let record = |p: &mut Process| {
        let messages = p.inputs();
        messages.iter().map(|m| p.ctx.shared.borrow().rawinput.record(m.lparam).unwrap()).collect::<Vec<_>>()
    };
    // A relative report: the hardware's motion, even where the pointer
    // stays (a screen edge); a press and the wheel in it are one record.
    mouse_report(Err((5, -3)), (1024, 768), 1, 1, -1, 0);
    let made = record(&mut p);
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].device, devices::MOUSE);
    assert_eq!(made[0].data, Data::Mouse { flags: 0, buttons: 0x1 | 0x400, data: (-120i16) as u16, x: 5, y: -3, extra: 0 });
    // A tablet's point: absolute, 0..65535 across the screen.
    mouse_report(Ok((1023, 0)), (1024, 768), 0, 0, 0, 0);
    assert_eq!(record(&mut p)[0].data, Data::Mouse { flags: record::MOUSE_MOVE_ABSOLUTE, buttons: 0, data: 0, x: 65535, y: 0, extra: 0 });
    // The right Ctrl (E0 1D) released: VK_CONTROL, RI_KEY_E0 | BREAK.
    key_report(0x1D, true, true, Some(0xA3));
    assert_eq!(record(&mut p)[0].data, Data::Keyboard { make: 0x1D, flags: 3, vkey: 0x11, message: 0x101, extra: 0 });
    // Nothing registered: nothing made.
    registry::reset_for_test();
    mouse_report(Err((1, 1)), (1024, 768), 0, 0, 0, 0);
    assert!(p.inputs().is_empty());
}
