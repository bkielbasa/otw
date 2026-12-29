//! Raw input, the pointer API and gestures with a 64-bit program's
//! structures, counts and outs above 4 GiB (#2246): the answers are those
//! below 4 GiB, and nothing is read or written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::inputhook::Injected;
use crate::win32::nt6::testing::High;

const LOW: u64 = 0x0050_0000;
const HIGH: u64 = 0x8_0001_0000;
const WIN: u32 = 0x0001_0040;

struct Program {
    ctx: ApiContext,
    m: High,
}

impl Program {
    /// A 64-bit process with a window at (100, 100).
    fn new() -> Self {
        registry::reset_for_test();
        let ctx = ApiContext::default();
        let m = High::new();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = true;
            shared.gui.screen = (1024, 768);
            let window = crate::win32::GuestWindow { hwnd: WIN, thread: m.current_thread(), style: 0x9000_0000, visible: true, x: 100, y: 100, width: 400, height: 300, ..Default::default() };
            shared.gui.windows.push(window);
        }
        Self { ctx, m }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> i32 {
        let import = crate::win32::ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "USER32.dll", &import, &Args::new(args.to_vec(), true), 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(u64::from(outcome.value)) as i32
    }

    fn ints(&mut self, at: u64, values: &[u32]) -> u64 {
        for (i, &value) in values.iter().enumerate() {
            self.m.write_u32_at(at + 4 * i as u64, value).unwrap();
        }
        at
    }

    fn read(&mut self, at: u64, len: usize) -> Vec<u8> {
        self.m.read_bytes_at(at, len).unwrap()
    }

    /// RegisterRawInputDevices: the mouse and the keyboard, to WIN.
    fn register(&mut self, base: u64) {
        let devices = self.ints(base, &[1 | 2 << 16, 0, WIN, 0, 1 | 6 << 16, 0, WIN, 0]);
        assert_eq!(self.call("RegisterRawInputDevices", &[devices, 2, 16]), 1);
    }
}

fn low_and_high<T: PartialEq + ::core::fmt::Debug>(run: impl Fn(&mut Program, u64) -> T) -> T {
    let low = run(&mut Program::new(), LOW);
    let mut program = Program::new();
    let high = run(&mut program, HIGH);
    assert_eq!(high, low, "above 4 GiB (left) as below (right)");
    let written: Vec<u32> = (0..0x3_0000u32).filter(|a| program.m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
    low
}

#[test]
fn raw_input_devices_are_registered_and_listed_above_4_gib() {
    let (registered, list, names) = low_and_high(|p, base| {
        p.register(base);
        let (count, out) = (base + 0x100, base + 0x200);
        p.ints(count, &[8]);
        assert_eq!(p.call("GetRegisteredRawInputDevices", &[out, count, 16]), 2);
        let registered = p.read(out, 32);
        assert_eq!(p.call("GetRawInputDeviceList", &[0, count, 16]), 0);
        assert_eq!(p.m.read_u32_at(count), Some(devices::DEVICES.len() as u32));
        assert_eq!(p.call("GetRawInputDeviceList", &[out, count, 16]), devices::DEVICES.len() as i32);
        let list = p.read(out, 16 * devices::DEVICES.len());
        let mut names = Vec::new();
        for name in ["GetRawInputDeviceInfoA", "GetRawInputDeviceInfoW"] {
            let device = u64::from(devices::DEVICES[0].0);
            p.ints(count, &[256]);
            let units = p.call(name, &[device, u64::from(devices::RIDI_DEVICENAME), out, count]);
            assert!(units > 0, "{name}");
            names.push((units, p.read(out, 16)));
        }
        (registered, list, names)
    });
    assert_eq!(registered[8..12], WIN.to_le_bytes(), "hwndTarget");
    assert_eq!(list[..4], devices::DEVICES[0].0.to_le_bytes());
    assert!(names[0].1.starts_with(b"\\\\?\\") && names[1].1.starts_with(b"\\\0\\\0?\0"), "{names:x?}");
}

#[test]
fn raw_input_is_read_above_4_gib() {
    let (data, buffer) = low_and_high(|p, base| {
        p.register(base);
        let moved = || (Injected::Mouse { dx: 5, dy: -3, data: 0, flags: 1 }, 0, 0x1234);
        crate::win32::inputhook::inject(&p.ctx, &[moved()]);
        take_delivered(&p.ctx);
        let handle = p.ctx.shared.borrow_mut().gui.posted.drain(..).find(|m| m.message == WM_INPUT).expect("a WM_INPUT").lparam;
        let (size, out) = (base + 0x100, base + 0x200);
        p.ints(size, &[256]);
        assert_eq!(p.call("GetRawInputData", &[u64::from(handle), u64::from(RID_INPUT), out, size, 24]), 48);
        let data = p.read(out, 48);
        crate::win32::inputhook::inject(&p.ctx, &[moved()]);
        take_delivered(&p.ctx);
        p.ints(size, &[256]);
        assert_eq!(p.call("GetRawInputBuffer", &[out + 0x100, size, 24]), 1);
        (data, p.read(out + 0x100, 48))
    });
    // RAWMOUSE's lLastX and lLastY after the 24-byte header.
    for record in [data, buffer] {
        assert_eq!(record[36..44], [5i32.to_le_bytes(), (-3i32).to_le_bytes()].concat(), "{record:x?}");
    }
}

#[test]
fn pointer_frames_are_written_above_4_gib() {
    let infos = low_and_high(|p, base| {
        assert_eq!(p.call("EnableMouseInPointer", &[1]), 1);
        let thread = p.m.current_thread();
        // WM_MOUSEMOVE at (20, 30) of the window.
        let legacy = GuestMessage { hwnd: WIN, message: 0x200, wparam: 0, lparam: 30 << 16 | 20 };
        let made = pointer::messages(&mut p.ctx.shared.borrow_mut(), legacy, (120, 130), true);
        pointer::taken(&p.ctx, thread, made.last().unwrap());
        let (one, two, out) = (base, base + 0x10, base + 0x100);
        assert_eq!(p.call("GetPointerType", &[1, one]), 1);
        assert_eq!(p.m.read_u32_at(one), Some(4), "PT_MOUSE");
        let mut infos = Vec::new();
        for name in ["GetPointerInfo", "GetPointerPenInfo", "GetPointerTouchInfo"] {
            p.m.write_bytes_at(out, &[0xAA; 160]).unwrap();
            assert_eq!(p.call(name, &[1, out]), 1, "{name}");
            infos.push(p.read(out, 160));
        }
        for name in ["GetPointerFrameInfo", "GetPointerInfoHistory", "GetPointerFrameTouchInfo", "GetPointerFramePenInfo", "GetPointerTouchInfoHistory", "GetPointerPenInfoHistory"] {
            p.m.write_bytes_at(out, &[0xAA; 160]).unwrap();
            p.ints(one, &[4]);
            assert_eq!(p.call(name, &[1, one, out]), 1, "{name}");
            assert_eq!(p.m.read_u32_at(one), Some(1), "{name}");
            infos.push(p.read(out, 160));
        }
        for name in ["GetPointerFrameInfoHistory", "GetPointerFrameTouchInfoHistory", "GetPointerFramePenInfoHistory"] {
            p.m.write_bytes_at(out, &[0xAA; 160]).unwrap();
            p.ints(one, &[4]);
            p.ints(two, &[4]);
            assert_eq!(p.call(name, &[1, one, two, out]), 1, "{name}");
            assert_eq!((p.m.read_u32_at(one), p.m.read_u32_at(two)), (Some(1), Some(1)), "{name}");
            infos.push(p.read(out, 160));
        }
        assert_eq!(p.call("GetPointerDeviceRects", &[u64::from(pointer::MOUSE_SOURCE), out, out + 0x20]), 1);
        infos.push(p.read(out, 0x30));
        p.ints(one, &[7]);
        assert_eq!(p.call("GetPointerDevices", &[one, 0]), 1);
        assert_eq!(p.m.read_u32_at(one), Some(0));
        // (When the frame came: dwTime, PerformanceCount.)
        for info in &mut infos[..12] {
            info[64..68].fill(0);
            info[80..88].fill(0);
        }
        infos
    });
    for info in &infos[..12] {
        assert_eq!(info[..8], [4, 0, 0, 0, 1, 0, 0, 0], "a mouse, pointer 1");
    }
}

#[test]
fn gesture_configurations_are_read_and_written_above_4_gib() {
    let kept = low_and_high(|p, base| {
        let (count, configs) = (base, base + 0x100);
        let window = u64::from(WIN);
        // GID_ROTATE wanted, GID_PRESSANDTAP blocked.
        p.ints(configs, &[5, 1, 0, 7, 0, 1]);
        assert_eq!(p.call("SetGestureConfig", &[window, 0, 2, configs, 12]), 1);
        p.ints(configs, &[5, 0xCC, 0xCC, 7, 0xCC, 0xCC]);
        p.ints(count, &[2]);
        assert_eq!(p.call("GetGestureConfig", &[window, 0, 0, count, configs, 12]), 1);
        p.read(configs, 24)
    });
    let kept: Vec<u32> = kept.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    assert_eq!(kept, [5, 1, 0, 7, 0, 1]);
}
