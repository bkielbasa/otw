//! IDXGIOutputDuplication against what Windows answered to
//! scripts/windows-oracle/dda2754.c (testdata/dda2754-windows.txt), for 64-
//! and 32-bit programs: each call's answer is put as the probe prints it,
//! and must be a line of that file. The screen is the test's own
//! ([`Painted`]), as the kernel's desktop gives its.

#[allow(unused_imports)]
use crate::platform as std;

use super::*;
use crate::win32::cursor::{Pointer, PointerImage, Shape};
use crate::win32::gdi::duplicate::{set_host, Changed, Feed, Screen};
use crate::win32::gfx::Region;
use crate::win32::nt6::testing::Sparse;
use std::cell::RefCell;

const ORACLE: &str = include_str!("testdata/dda2754-windows.txt");
/// Where the calls' outs are, and an IID.
const OUT: u32 = 0x5000;
const INFO: u32 = 0x5100;
const NEED: u32 = 0x5200;
const IID: u32 = 0x5300;
const FORMATS: u32 = 0x5400;
const BUFFER: u32 = 0x6000;
const FILL: u8 = 0x5A;

/// Windows printed this line.
#[track_caller]
fn windows_said(line: &str) {
    assert!(ORACLE.lines().any(|l| l == line), "Windows did not say: {line}");
}

/// The screen the test paints.
struct Painted {
    feed: Feed,
    size: (usize, usize),
    pixels: Vec<u32>,
}

::std::thread_local! {
    static PAINTED: RefCell<Painted> = const { RefCell::new(Painted { feed: Feed::new(), size: (0, 0), pixels: Vec::new() }) };
}

fn shown(f: &mut dyn FnMut(Screen<'_>)) {
    PAINTED.with(|p| {
        let p = p.borrow();
        f(Screen { feed: &p.feed, width: p.size.0, height: p.size.1, bgr: true, pixels: &p.pixels });
    });
}

/// The screen has another mode.
fn mode(width: usize, height: usize) {
    PAINTED.with(|p| {
        let mut p = p.borrow_mut();
        p.size = (width, height);
        p.pixels = vec![0x0010_2030; width * height];
        p.feed.restart();
    });
}

/// `rect` of the screen becomes `colour`, `masked` left out of captures.
fn paint(rect: (i32, i32, i32, i32), colour: u32, masked: Region) {
    PAINTED.with(|p| {
        let mut p = p.borrow_mut();
        let rect = Rect::new(rect.0, rect.1, rect.2, rect.3);
        let width = p.size.0;
        for y in rect.top..rect.bottom {
            p.pixels[y as usize * width..][rect.left as usize..rect.right as usize].fill(colour);
        }
        let mut changed = Changed::new();
        changed.rect(rect);
        p.feed.frame(changed, masked, false, 7_000_000);
    });
}

fn draw(rect: (i32, i32, i32, i32), colour: u32) {
    paint(rect, colour, Region::empty());
}

/// A program's memory; its thread can come off the CPU in a wait.
struct Program {
    memory: Sparse,
    comes_off: bool,
    off: bool,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn suspend_thread(&mut self) -> bool {
        assert!(!self.off, "the call went on after its thread had come off the CPU");
        self.off = self.comes_off;
        self.comes_off
    }
}

/// A program with a device on the display adapter, its thread aware of
/// each monitor's DPI, and the calls it makes.
struct Caller {
    ctx: ApiContext,
    m: Program,
    output: u32,
    device: u32,
}

impl Caller {
    fn new(ptr_size: u32) -> Self {
        set_host(shown);
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr_size == 8;
        let mut m = Program { memory: Sparse::new(ptr_size), comes_off: false, off: false };
        ctx.shared.borrow_mut().dpi_contexts.insert(m.current_thread(), crate::win32::dpi::PER_MONITOR_V2);
        let output = singleton(&ctx, &mut m, Kind::Output);
        let (device, _) = create_device_on(&ctx, &mut m, 0, 0);
        Self { ctx, m, output, device }
    }

    fn call(&mut self, kind: Kind, this: u32, method: &str, args: &[u32]) -> u32 {
        let mut all = vec![u64::from(this)];
        all.extend(args.iter().map(|&a| u64::from(a)));
        super::super::call(&self.ctx, &mut self.m, &format!("{}{method}", com::prefix(kind)), &all).unwrap().value
    }

    fn on(&mut self, duplication: u32, method: &str, args: &[u32]) -> u32 {
        self.call(Kind::Duplication, duplication, method, args)
    }

    fn fill(&mut self, at: u32, len: usize) {
        self.m.write_bytes(at, &vec![FILL; len]).unwrap();
    }

    fn word(&mut self, at: u32) -> u32 {
        self.m.read_u32(at).unwrap()
    }

    /// What the pointer at OUT is after a call that answered `hr`.
    fn made(&mut self, hr: u32) -> String {
        let what = match self.word(OUT) {
            0 => "null",
            0x5A5A_5A5A => "untouched",
            _ => "set",
        };
        format!("{hr:08x} {what}")
    }

    fn duplicate(&mut self, device: u32) -> String {
        self.fill(OUT, 8);
        let hr = self.call(Kind::Output, self.output, "DuplicateOutput", &[device, OUT]);
        self.made(hr)
    }

    fn by_formats(&mut self, device: u32, flags: u32, count: u32, formats: &[u32]) -> String {
        for (i, f) in formats.iter().enumerate() {
            self.m.write_u32(FORMATS + 4 * i as u32, *f).unwrap();
        }
        self.fill(OUT, 8);
        let list = if formats.is_empty() { 0 } else { FORMATS };
        let hr = self.call(Kind::Output, self.output, "DuplicateOutput1", &[device, flags, count, list, OUT]);
        self.made(hr)
    }

    /// A duplication for the program's device.
    fn duplication(&mut self) -> u32 {
        assert_eq!(self.duplicate(self.device), "00000000 set");
        self.word(OUT)
    }

    fn release(&mut self, duplication: u32) -> u32 {
        self.on(duplication, "Release", &[])
    }

    /// AcquireNextFrame: the answer as the probe prints it, but for the
    /// time it took.
    fn acquire(&mut self, duplication: u32, timeout: u32) -> String {
        self.fill(INFO, 48);
        self.fill(OUT, 8);
        let hr = self.on(duplication, "AcquireNextFrame", &[timeout, INFO, OUT]);
        let made = self.made(hr);
        let v: Vec<u32> = (0..12).map(|i| self.word(INFO + 4 * i)).collect();
        let time = |i: usize| u32::from(v[i] != 0 || v[i + 1] != 0);
        format!(
            "{made} present {} mouse {} frames {} coalesced {} protected {} pointer {},{} visible {} metadata {} shape {}",
            time(0),
            time(2),
            v[4],
            v[5],
            v[6],
            v[7] as i32,
            v[8] as i32,
            v[9],
            v[10],
            v[11]
        )
    }

    fn rects(&mut self, duplication: u32, what: &str, size: u32) -> String {
        self.fill(NEED, 4);
        let hr = self.on(duplication, what, &[size, BUFFER, NEED]);
        let need = self.word(NEED);
        let mut line = format!("{hr:08x} need {need}");
        if hr == 0 && what == "GetFrameDirtyRects" {
            for i in 0..need / 16 {
                let r: Vec<u32> = (0..4).map(|k| self.word(BUFFER + 16 * i + 4 * k)).collect();
                line += &format!(" [{},{},{},{}]", r[0], r[1], r[2], r[3]);
            }
        }
        line
    }

    fn shape(&mut self, duplication: u32, size: u32) -> String {
        self.fill(NEED, 4);
        self.fill(INFO, 24);
        let hr = self.on(duplication, "GetFramePointerShape", &[size, BUFFER, NEED, INFO]);
        let v: Vec<u32> = (0..6).map(|i| self.word(INFO + 4 * i)).collect();
        format!("{hr:08x} need {} type {} {}x{} pitch {} hot {},{} written 0", self.word(NEED), v[0], v[1], v[2], v[3], v[4], v[5])
    }

    fn desc(&mut self, duplication: u32) -> String {
        self.fill(INFO, 40);
        assert_eq!(self.on(duplication, "GetDesc", &[INFO]), 0);
        let v: Vec<u32> = (0..9).map(|i| self.word(INFO + 4 * i)).collect();
        assert_eq!(self.word(INFO + 36), 0x5A5A_5A5A, "36 bytes");
        assert_eq!((v[2], v[3]), (60, 1), "OTW's own refresh rate");
        format!("size 36 mode {}x{} refresh 4294967294/4294967294 format {} scan {} scaling {} rotation {} memory {}", v[0], v[1], v[4], v[5], v[6], v[7], v[8])
    }

    /// The picture's pixel at (x, y), 0xAARRGGBB.
    fn pixel(&mut self, duplication: u32, x: usize, y: usize) -> u32 {
        let of = found(&self.ctx, duplication).unwrap();
        let width = of.shown.lock().unwrap().size().0 as usize;
        with_picture(&self.ctx, of.texture, |p| u32::from_le_bytes(p[(y * width + x) * 4..][..4].try_into().unwrap())).unwrap()
    }

    fn iid(&mut self, iid: &str) {
        self.m.write_bytes(IID, &com::guid_bytes(iid)).unwrap();
    }
}

/// Without "took": how long the probe's call waited.
#[track_caller]
fn windows_said_of_a_frame(line: &str) {
    windows_said(&format!("{line} took none"));
}

#[test]
fn a_duplication_is_made_for_a_device_of_the_display_adapter() {
    for ptr_size in [8, 4] {
        mode(1024, 768);
        let mut c = Caller::new(ptr_size);
        let device = c.device;
        windows_said(&format!("create first: {}", c.duplicate(device)));
        let first = c.word(OUT);
        windows_said(&format!("create first desc: {}", c.desc(first)));
        for (name, iid) in [
            ("IUnknown", com::IUNKNOWN),
            ("IDXGIObject", com::IDXGIOBJECT),
            ("IDXGIDeviceSubObject", com::IDXGIDEVICESUBOBJECT),
            ("IDXGIOutputDuplication", com::IDXGIOUTPUTDUPLICATION),
            ("ID3D11Device", com::ID3D11DEVICE),
            ("IDXGIOutput", com::IDXGIOUTPUTS[0]),
        ] {
            c.iid(iid);
            let hr = c.on(first, "QueryInterface", &[IID, OUT]);
            let same = u32::from(c.word(OUT) == first);
            windows_said(&format!("create query {name}: {hr:08x} same {same}"));
            if hr == 0 {
                c.release(first);
            }
        }
        for (name, iid) in [("IDXGIOutput", com::IDXGIOUTPUTS[0]), ("IDXGIAdapter", com::IDXGIADAPTER), ("IDXGIDevice", com::IDXGIDEVICE)] {
            c.iid(iid);
            c.fill(OUT, 8);
            let hr = c.on(first, "GetParent", &[IID, OUT]);
            let (made, output) = (c.made(hr), u32::from(c.word(OUT) == c.output));
            windows_said(&format!("create parent {name}: {made} output {output}"));
        }
        // One for the process while it lives.
        windows_said(&format!("create second, same device: {}", c.duplicate(device)));
        let (another, context) = create_device_on(&c.ctx, &mut c.m, 0, 0);
        windows_said(&format!("create second, another device: {}", c.duplicate(another)));
        windows_said(&format!("create release first: {}", c.release(first)));
        // The device by its DXGI side; not its context, not the output.
        c.iid(com::IDXGIDEVICE);
        assert_eq!(c.call(Kind::Device, device, "QueryInterface", &[IID, OUT]), 0);
        let side = c.word(OUT);
        windows_said(&format!("create IDXGIDevice: {}", c.duplicate(side)));
        let made = c.word(OUT);
        assert_eq!(c.release(made), 0);
        windows_said(&format!("create the context: {}", c.duplicate(context)));
        windows_said(&format!("create the output as device: {}", c.duplicate(c.output)));
        windows_said(&format!("create no device: {}", c.duplicate(0)));
        let hr = c.call(Kind::Output, c.output, "DuplicateOutput", &[device, 0]);
        windows_said(&format!("create nowhere to write: {hr:08x}"));
        let (warp, _) = create_device_on(&c.ctx, &mut c.m, 0, 1);
        windows_said(&format!("create WARP device: {}", c.duplicate(warp)));
        // Released with a frame held: the frame lives on by itself.
        windows_said(&format!("create again: {}", c.duplicate(device)));
        let again = c.word(OUT);
        assert!(c.acquire(again, 0).starts_with("00000000 set"));
        let frame = c.word(OUT);
        windows_said(&format!("create release with a frame held: {}", c.release(again)));
        c.call(Kind::DxgiResource, frame, "AddRef", &[]);
        windows_said(&format!("create the frame's refs after: {}", c.call(Kind::DxgiResource, frame, "Release", &[])));
        windows_said(&format!("create after that: {}", c.duplicate(device)));
    }
}

#[test]
fn duplicate_output1_wants_an_aware_thread_and_a_format_it_knows() {
    const LISTS: [(&str, u32, &[u32]); 14] = [
        ("BGRA8", 0, &[87]),
        ("RGBA8", 0, &[28]),
        ("RGBA16F", 0, &[10]),
        ("RGB10A2", 0, &[24]),
        ("BGRA8 sRGB", 0, &[91]),
        ("RGBA16F BGRA8", 0, &[10, 87]),
        ("BGRA8 RGBA16F", 0, &[87, 10]),
        ("RGB10A2 RGBA16F BGRA8", 0, &[24, 10, 87]),
        ("BGRX8", 0, &[88]),
        ("unknown", 0, &[0]),
        ("R8", 0, &[61]),
        ("BC1", 0, &[71]),
        ("unknown BGRA8", 0, &[0, 87]),
        ("BGRA8 flags 1", 1, &[87]),
    ];
    use crate::win32::dpi::{PER_MONITOR, PER_MONITOR_V2, SYSTEM_AWARE, UNAWARE};
    for ptr_size in [8, 4] {
        mode(1024, 768);
        let mut c = Caller::new(ptr_size);
        let device = c.device;
        let thread = c.m.current_thread();
        let aware =|c: &mut Caller, context: i32| c.ctx.shared.borrow_mut().dpi_contexts.insert(thread, context);
        for (name, context) in [("as started", UNAWARE), ("system aware", SYSTEM_AWARE), ("per monitor v2", PER_MONITOR_V2)] {
            aware(&mut c, context);
            for (list, flags, formats) in LISTS {
                let made = c.by_formats(device, flags, formats.len() as u32, formats);
                windows_said(&format!("formats {name}, {list}: {made}"));
                if made == "00000000 set" {
                    let duplication = c.word(OUT);
                    windows_said(&format!("formats {list} desc: {}", c.desc(duplication)));
                    c.release(duplication);
                }
            }
            windows_said(&format!("formats {name}, no formats: {}", c.by_formats(device, 0, 0, &[87])));
            windows_said(&format!("formats {name}, a count and no array: {}", c.by_formats(device, 0, 1, &[])));
            windows_said(&format!("formats {name}, no device: {}", c.by_formats(0, 0, 1, &[87])));
            let living = c.duplication();
            windows_said(&format!("formats {name}, over a living one: {}", c.by_formats(device, 0, 1, &[87])));
            c.release(living);
        }
        aware(&mut c, PER_MONITOR);
        windows_said(&format!("more per monitor v1: {}", c.by_formats(device, 0, 1, &[87])));
        let made = c.word(OUT);
        c.release(made);
        aware(&mut c, PER_MONITOR_V2);
        for (name, format) in [("RGBA8 sRGB", 29), ("RGB10 XR", 89), ("BGRA8 typeless", 90), ("RGBA8 typeless", 27), ("BGRX8 sRGB", 93), ("RGBA32F", 2), ("RGBA16", 11), ("NV12", 103)] {
            let made = c.by_formats(device, 0, 1, &[format]);
            windows_said(&format!("more {name}: {made}"));
            if made == "00000000 set" {
                let duplication = c.word(OUT);
                c.release(duplication);
            }
        }
    }
}

#[test]
fn a_frame_comes_when_the_screen_changed_and_is_given_back() {
    for ptr_size in [8, 4] {
        mode(1024, 768);
        draw((0, 0, 1024, 768), 0x000A_C81E);
        let mut c = Caller::new(ptr_size);
        let d = c.duplication();
        let without = |c: &mut Caller, when: &str| {
            windows_said(&format!("frames {when} dirty: {}", c.rects(d, "GetFrameDirtyRects", 65536)));
            windows_said(&format!("frames {when} moves: {}", c.rects(d, "GetFrameMoveRects", 65536)));
            windows_said(&format!("frames {when} shape 65536: {}", c.shape(d, 65536)));
        };
        windows_said(&format!("frames release before any: {:08x}", c.on(d, "ReleaseFrame", &[])));
        without(&mut c, "before any");
        windows_said_of_a_frame(&format!("frames first waited: {}", c.acquire(d, 0)));
        let side = c.word(OUT);
        without(&mut c, "first");
        assert_eq!(c.pixel(d, 200, 200), 0xFF0A_C81E);
        // The texture is the program's device's.
        c.iid(com::ID3D11TEXTURE2D);
        assert_eq!(c.call(Kind::DxgiResource, side, "QueryInterface", &[IID, OUT]), 0);
        let texture = c.word(OUT);
        c.call(Kind::Texture2D, texture, "GetDesc", &[INFO]);
        let t: Vec<u32> = (0..11).map(|i| c.word(INFO + 4 * i)).collect();
        c.call(Kind::Texture2D, texture, "GetDevice", &[OUT]);
        windows_said(&format!(
            "frames texture: {}x{} mips {} array {} format {} samples {},{} usage {} bind {:x} cpu {:x} misc {:x} device {}",
            t[0],
            t[1],
            t[2],
            t[3],
            t[4],
            t[5],
            t[6],
            t[7],
            t[8],
            t[9],
            t[10],
            u32::from(c.word(OUT) == c.device)
        ));
        let hr = c.call(Kind::DxgiResource, side, "GetUsage", &[OUT]);
        windows_said(&format!("frames its usage: {hr:08x} {:x}", c.word(OUT)));
        let hr = c.call(Kind::DxgiResource, side, "GetSharedHandle", &[OUT]);
        windows_said(&format!("frames its shared handle: {hr:08x} {}", c.word(OUT)));
        // One at a time.
        windows_said_of_a_frame(&format!("frames a second before the release: {}", c.acquire(d, 0)));
        windows_said(&format!("frames release: {:08x}", c.on(d, "ReleaseFrame", &[])));
        windows_said(&format!("frames release again: {:08x}", c.on(d, "ReleaseFrame", &[])));
        without(&mut c, "after the release");
        // Nothing new; then a window draws, once and twice.
        windows_said_of_a_frame(&format!("frames still, at once: {}", c.acquire(d, 0)));
        draw((100, 100, 400, 300), 0x00C8_1E0A);
        windows_said_of_a_frame(&format!("frames a window drew: {}", c.acquire(d, 0)));
        windows_said(&format!("frames a window drew dirty: {}", c.rects(d, "GetFrameDirtyRects", 65536)));
        assert_eq!((c.pixel(d, 100, 100), c.pixel(d, 399, 299), c.pixel(d, 400, 299)), (0xFFC8_1E0A, 0xFFC8_1E0A, 0xFF0A_C81E));
        c.on(d, "ReleaseFrame", &[]);
        draw((100, 100, 400, 300), 1);
        draw((100, 100, 400, 300), 2);
        windows_said_of_a_frame(&format!("frames two drawings: {}", c.acquire(d, 0)));
        windows_said(&format!("frames two drawings dirty: {}", c.rects(d, "GetFrameDirtyRects", 65536)));
        // What is drawn while a frame is held is not in it.
        draw((100, 100, 400, 300), 0x0046_505A);
        assert_eq!(c.pixel(d, 200, 200), 0xFF00_0002);
        c.on(d, "ReleaseFrame", &[]);
        windows_said_of_a_frame(&format!("frames after held: {}", c.acquire(d, 0)));
        windows_said(&format!("frames after held: {:08x}", c.pixel(d, 200, 200)));
    }
}

#[test]
fn wrong_arguments_and_the_mapped_picture() {
    for ptr_size in [8, 4] {
        mode(1024, 768);
        draw((0, 0, 1024, 768), 0x0064_6464);
        let mut c = Caller::new(ptr_size);
        let d = c.duplication();
        windows_said(&format!("frames acquire without info: {:08x}", c.on(d, "AcquireNextFrame", &[0, 0, OUT])));
        windows_said(&format!("frames acquire without resource: {:08x}", c.on(d, "AcquireNextFrame", &[0, INFO, 0])));
        windows_said(&format!("frames map without a frame: {:08x}", c.on(d, "MapDesktopSurface", &[OUT])));
        assert!(c.acquire(d, 0).starts_with("00000000 set"));
        windows_said(&format!("frames dirty with 0 bytes: {}", c.rects(d, "GetFrameDirtyRects", 0)));
        windows_said(&format!("frames dirty with 15 bytes: {}", c.rects(d, "GetFrameDirtyRects", 15)));
        windows_said(&format!("frames dirty without the need: {:08x}", c.on(d, "GetFrameDirtyRects", &[64, BUFFER, 0])));
        c.fill(NEED, 4);
        let hr = c.on(d, "GetFrameDirtyRects", &[64, 0, NEED]);
        windows_said(&format!("frames dirty without a buffer: {hr:08x} need {}", c.word(NEED)));
        windows_said(&format!("frames moves with 0 bytes: {}", c.rects(d, "GetFrameMoveRects", 0)));
        // DXGI_MAPPED_RECT: the pitch, then the pointer, as wide as the
        // program's are.
        c.fill(OUT, 16);
        let hr = c.on(d, "MapDesktopSurface", &[OUT]);
        let at = c.word(OUT + ptr_size);
        windows_said(&format!("frames map: {hr:08x} pitch {} {}", c.word(OUT), if at == 0 { "null" } else { "set" }));
        windows_said(&format!("frames mapped pixel {:08x}", c.word(at + 4096 * 200 + 4 * 200)));
        windows_said(&format!("frames map again: {:08x}", c.on(d, "MapDesktopSurface", &[OUT])));
        windows_said(&format!("frames unmap: {:08x}", c.on(d, "UnMapDesktopSurface", &[])));
        windows_said(&format!("frames unmap again: {:08x}", c.on(d, "UnMapDesktopSurface", &[])));
        // Released while mapped, its memory goes with it.
        c.on(d, "MapDesktopSurface", &[OUT]);
        let at = c.word(OUT + ptr_size);
        c.release(d);
        assert!(!c.ctx.shared.borrow_mut().heap.free(at), "freed already");
    }
}

#[test]
fn a_mode_change_takes_the_screen_away() {
    for ptr_size in [8, 4] {
        // No frame held.
        mode(1024, 768);
        let mut c = Caller::new(ptr_size);
        let device = c.device;
        let d = c.duplication();
        mode(800, 600);
        for _ in 0..2 {
            windows_said_of_a_frame(&format!("mode after the change: {}", c.acquire(d, 0)));
        }
        windows_said(&format!("mode after the change release: {:08x}", c.on(d, "ReleaseFrame", &[])));
        windows_said(&format!("mode after the change dirty: {}", c.rects(d, "GetFrameDirtyRects", 65536)));
        windows_said(&format!("mode after the change moves: {}", c.rects(d, "GetFrameMoveRects", 65536)));
        windows_said(&format!("mode after the change shape 65536: {}", c.shape(d, 65536)));
        windows_said(&format!("mode after the change map: {:08x}", c.on(d, "MapDesktopSurface", &[OUT])));
        windows_said(&format!("mode after the change unmap: {:08x}", c.on(d, "UnMapDesktopSurface", &[])));
        windows_said(&format!("mode after the change desc: {}", c.desc(d)));
        // A new one may be made beside the lost one.
        windows_said(&format!("mode a new one beside it: {}", c.duplicate(device)));
        let new = c.word(OUT);
        windows_said(&format!("mode after the release desc: {}", c.desc(new)));
        windows_said(&format!("mode release the lost one: {}", c.release(d)));
        // A frame held over the change.
        assert!(c.acquire(new, 0).starts_with("00000000 set"));
        mode(1024, 768);
        windows_said(&format!("more held and lost dirty: {}", c.rects(new, "GetFrameDirtyRects", 65536)));
        windows_said(&format!("more held and lost moves: {}", c.rects(new, "GetFrameMoveRects", 65536)));
        windows_said(&format!("mode after the way back shape 65536: {}", c.shape(new, 65536)));
        windows_said(&format!("more held and lost map: {:08x}", c.on(new, "MapDesktopSurface", &[OUT])));
        windows_said(&format!("more held and lost unmap: {:08x}", c.on(new, "UnMapDesktopSurface", &[])));
        windows_said_of_a_frame(&format!("more held and lost: {}", c.acquire(new, 0)));
        windows_said(&format!("more held and lost release: {:08x}", c.on(new, "ReleaseFrame", &[])));
        windows_said(&format!("more held and lost release again: {:08x}", c.on(new, "ReleaseFrame", &[])));
        windows_said_of_a_frame(&format!("more released and lost: {}", c.acquire(new, 0)));
        c.release(new);
    }
}

#[test]
fn four_programs_duplicate_the_screen_at_once() {
    mode(64, 48);
    let mut programs: Vec<Caller> = (0..5).map(|i| Caller::new(if i % 2 == 0 { 8 } else { 4 })).collect();
    let mut made = Vec::new();
    for (i, c) in programs.iter_mut().enumerate() {
        let answer = c.duplicate(c.device);
        made.push(c.word(OUT));
        windows_said(&match i {
            0 => format!("more the parent's: {answer}"),
            i => format!("child process {i}: {answer}"),
        });
    }
    // One of them ends its: another may have one.
    programs[1].release(made[1]);
    programs[4].duplication();
}

#[test]
fn what_captures_leave_out_is_black_and_told() {
    mode(1024, 768);
    draw((0, 0, 1024, 768), 0x000A_C81E);
    let mut c = Caller::new(8);
    let d = c.duplication();
    c.acquire(d, 0);
    c.on(d, "ReleaseFrame", &[]);
    // Nothing is drawn anew: the picture differs only by the mask.
    let hidden = Region::from_rect(Rect::new(211, 234, 495, 395));
    paint((0, 0, 0, 0), 0, hidden);
    windows_said_of_a_frame(&format!("affinity affinity 11: {}", c.acquire(d, 0)));
    windows_said(&format!("affinity affinity 11 dirty: {}", c.rects(d, "GetFrameDirtyRects", 65536)));
    assert_eq!((c.pixel(d, 211, 234), c.pixel(d, 494, 394), c.pixel(d, 210, 234)), (0xFF00_0000, 0xFF00_0000, 0xFF0A_C81E));
    c.on(d, "ReleaseFrame", &[]);
    draw((0, 0, 0, 0), 0);
    windows_said_of_a_frame(&format!("frames a window drew: {}", c.acquire(d, 0)));
    assert_eq!(c.pixel(d, 211, 234), 0xFF0A_C81E);
}

#[test]
fn the_pointer_is_told_of_beside_the_picture() {
    // (The documentation's hardware pointer: that machine had none.)
    for ptr_size in [8, 4] {
        mode(64, 48);
        let pointer = |pointer: &Pointer, at: (i32, i32)| PAINTED.with(|p| p.borrow_mut().feed.pointer(pointer, at, 9_000_000));
        let image = PointerImage { width: 2, height: 1, hot: (1, 0), pixels: vec![0xFF11_2233, 0x8000_00FF] };
        let own = Pointer { shape: Shape::Arrow, image: Some(Arc::new(image)), drag: None };
        pointer(&own, (10, 20));
        let mut c = Caller::new(ptr_size);
        let d = c.duplication();
        assert_eq!(c.acquire(d, 0), "00000000 set present 1 mouse 1 frames 1 coalesced 0 protected 0 pointer 9,20 visible 1 metadata 16 shape 8");
        assert_eq!(c.shape(d, 7), format!("887a0003 need 8 type {0} {0}x{0} pitch {0} hot {0},{0} written 0", 0x5A5A_5A5A));
        assert_eq!(c.shape(d, 8), "00000000 need 8 type 2 2x1 pitch 8 hot 1,0 written 0");
        assert_eq!(c.m.read_bytes(BUFFER, 8).unwrap(), [0x33, 0x22, 0x11, 0xFF, 0xFF, 0, 0, 0x80]);
        c.on(d, "ReleaseFrame", &[]);
        // Only moved: no new picture, no new image.
        pointer(&own, (11, 21));
        assert_eq!(c.acquire(d, 0), "00000000 set present 0 mouse 1 frames 0 coalesced 0 protected 0 pointer 10,21 visible 1 metadata 0 shape 0");
        assert_eq!(c.shape(d, 64), "00000000 need 0 type 0 0x0 pitch 0 hot 0,0 written 0");
        c.on(d, "ReleaseFrame", &[]);
        pointer(&Shape::Hidden.into(), (11, 21));
        assert_eq!(c.acquire(d, 0), "00000000 set present 0 mouse 1 frames 0 coalesced 0 protected 0 pointer 0,0 visible 0 metadata 0 shape 0");
        PAINTED.with(|p| p.borrow_mut().feed = Feed::new());
    }
}

#[test]
fn a_wait_sleeps_until_the_screen_changes() {
    for ptr_size in [8, 4] {
        mode(64, 48);
        let mut c = Caller::new(ptr_size);
        let d = c.duplication();
        c.acquire(d, 0);
        c.on(d, "ReleaseFrame", &[]);
        // Its thread comes off the CPU at the first look. (When it goes on
        // is `gdi::duplicate`'s test.)
        c.m.comes_off = true;
        c.acquire(d, u32::MAX);
        assert!(c.m.off, "it sleeps");
        draw((1, 2, 3, 4), 5);
        c.m.off = false;
        assert_eq!(c.acquire(d, u32::MAX), "00000000 set present 1 mouse 0 frames 1 coalesced 0 protected 0 pointer 0,0 visible 0 metadata 16 shape 0");
        assert!(!c.m.off);
        assert_eq!(c.rects(d, "GetFrameDirtyRects", 64), "00000000 need 16 [1,2,3,4]");
        // A mode change ends it too.
        c.on(d, "ReleaseFrame", &[]);
        c.acquire(d, u32::MAX);
        assert!(c.m.off);
        mode(32, 24);
        c.m.off = false;
        assert!(c.acquire(d, u32::MAX).starts_with("887a0026 untouched"));
    }
}

#[test]
fn nobody_duplicates_the_secure_screen() {
    let secure = |on: bool| PAINTED.with(|p| p.borrow_mut().feed.frame(Changed::new(), Region::empty(), on, 1));
    mode(64, 48);
    let mut c = Caller::new(8);
    let device = c.device;
    let d = c.duplication();
    secure(true);
    // The documentation's answers (E_ACCESSDENIED, DXGI_ERROR_ACCESS_LOST).
    assert!(c.acquire(d, 0).starts_with("887a0026 untouched"));
    assert_eq!(c.duplicate(device), "80070005 null");
    // Lost for good, also once the desktop is back.
    secure(false);
    assert!(c.acquire(d, 0).starts_with("887a0026 untouched"));
    assert_eq!(c.duplicate(device), "00000000 set");
}
