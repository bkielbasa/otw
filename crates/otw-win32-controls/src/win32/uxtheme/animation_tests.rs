//! Buffered animations replayed from Windows (#2831, `bufanim2831.c`): a
//! 32-bit program's calls and a 64-bit one's with its rectangle, its
//! parameters and its outs above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::gfx::Rect;
use crate::win32::{gdi, nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../testdata/bufanim2831-windows.txt");
/// Where the calls' blocks go: a 32-bit program's, a 64-bit one's.
const LOW: u64 = 0x2_0000;
const HIGH: u64 = 0x8_0000_0000;
const S_OK: u32 = 0;
const E_INVALIDARG: u32 = 0x8007_0057;
const WHITE: u32 = 0xFF_FFFF;
/// A COLORREF's blue.
const BLUE: u32 = 0xFF_0000;
/// BPBF_TOPDOWNDIB.
const FORMAT: u64 = 2;

struct Program {
    ctx: ApiContext,
    m: High,
    x64: bool,
    base: u64,
    /// The DC painted on, its 64 by 64 bitmap white.
    target: u64,
}

impl Program {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut program = Self { ctx, m: High::new(), x64, base: if x64 { HIGH } else { LOW }, target: 0 };
        program.target = program.call("GDI32.dll", "CreateCompatibleDC", &[0]);
        let bitmap = program.call("GDI32.dll", "CreateBitmap", &[64, 64, 1, 32, 0]);
        program.call("GDI32.dll", "SelectObject", &[program.target, bitmap]);
        program
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let args = Args::new(args.to_vec(), self.x64);
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &ImportName::ByName(name.into()), &args, 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    }

    fn ux(&mut self, name: &str, args: &[u64]) -> u32 {
        self.call("UxTheme.dll", name, args) as u32
    }

    fn pixel(&mut self, dc: u64) -> u32 {
        self.call("GDI32.dll", "GetPixel", &[dc, 12, 12]) as u32
    }

    fn paint(&mut self, dc: u64, colour: u32) {
        self.call("GDI32.dll", "SetPixelV", &[dc, 12, 12, u64::from(colour)]);
    }

    fn pointer(&mut self, at: u64) -> u64 {
        if self.x64 {
            self.m.read_u64_at(at).unwrap()
        } else {
            u64::from(self.m.read_u32_at(at).unwrap())
        }
    }

    /// Where the outs for the two DCs are.
    fn outs(&self) -> (u64, u64) {
        (self.base + 0x300, self.base + 0x308)
    }

    /// BeginBufferedAnimation with what `change` changes of a good call's
    /// arguments: (the handle, the outs' values; 1: not written).
    fn begin(&mut self, rect: Rect, cb_size: u32, change: impl FnOnce(&mut [u64; 8])) -> (u64, u64, u64) {
        let (area, params) = (self.base + 0x100, self.base + 0x200);
        let (from, to) = self.outs();
        gdi::write_rect_at(&mut self.m, area, rect).unwrap();
        // BP_ANIMATIONPARAMS { cbSize, 0, BPAS_LINEAR, 200 ms }.
        for (i, value) in [cb_size, 0, 1, 200].into_iter().enumerate() {
            self.m.write_u32_at(params + 4 * i as u64, value).unwrap();
        }
        for at in [from, to] {
            self.m.write_bytes_at(at, &1u64.to_le_bytes()[..if self.x64 { 8 } else { 4 }]).unwrap();
        }
        let mut args = [0, self.target, area, FORMAT, 0, params, from, to];
        change(&mut args);
        let handle = u64::from(self.ux("BeginBufferedAnimation", &args));
        (handle, self.pointer(from), self.pointer(to))
    }
}

fn expected(line: &str) {
    assert!(WINDOWS.lines().any(|l| l == line), "Windows did not say {line:?}");
}

/// No old state's DC, a buffer for the new one, shown at once by End
/// (TRUE) and not at all by End(FALSE); no animation to render.
#[test]
fn a_buffered_animation_shows_its_new_state_at_once() {
    for x64 in [false, true] {
        let mut p = Program::new(x64);
        let target = p.target;
        let rect = Rect::new(10, 10, 30, 26);
        let drawn = p.ux("BufferedPaintRenderAnimation", &[0, target]);
        expected(&format!("render-none window={drawn}"));
        for (label, update) in [("on/linear200", 1), ("on/linear200-noupdate", 0)] {
            p.paint(target, WHITE);
            let (handle, from, to) = p.begin(rect, 16, |_| {});
            assert!(handle != 0 && to > 1, "x64={x64} {label}: {handle:#x} {to:#x}");
            let (h, f, same) = (u8::from(handle != 0), u8::from(from != 0), u8::from(from == to));
            let under = p.pixel(target);
            expected(&format!("{label} begin h={h} from={f} to=1 same={same} error=0 target={under:06x}"));
            p.paint(to, BLUE);
            assert_eq!(p.pixel(target), WHITE, "nothing before End");
            // A buffered paint's End does not end an animation.
            assert_eq!(p.ux("EndBufferedPaint", &[handle, 1]), E_INVALIDARG);
            let hr = p.ux("EndBufferedAnimation", &[handle, update]);
            let shown = p.pixel(target);
            expected(&format!("{label} end hr={hr:08x} target={shown:06x}"));
            assert_eq!(p.ux("EndBufferedAnimation", &[handle, 1]), E_INVALIDARG, "ended");
        }
        p.paint(target, WHITE);
        let render = p.ux("BufferedPaintRenderAnimation", &[0, target]);
        let shown = p.pixel(target);
        expected(&format!("on/linear200 render={render} target={shown:06x}"));
        let stop = p.ux("BufferedPaintStopAllAnimations", &[0]);
        assert_eq!(stop, S_OK);
        expected(&format!("on/linear200 stop hr={stop:08x}"));
        expected(&format!("end-null update hr={:08x}", p.ux("EndBufferedAnimation", &[0, 1])));
        expected(&format!("end-null hr={:08x}", p.ux("EndBufferedAnimation", &[0, 0])));
    }
}

/// No DC, an empty rectangle, no parameters or a wrong size, or an out
/// not given: no animation, and NULL in the outs given.
#[test]
fn a_buffered_animation_not_begun_gives_null_outs() {
    for x64 in [false, true] {
        let mut p = Program::new(x64);
        let rect = Rect::new(10, 10, 30, 26);
        let empty = Rect::new(10, 10, 10, 26);
        p.paint(p.target, WHITE);
        for (label, area) in [("on/nulldc", rect), ("on/emptyrect", empty)] {
            let (h, from, to) = p.begin(area, 16, |args| {
                if label == "on/nulldc" {
                    args[1] = 0;
                }
            });
            let under = p.pixel(p.target);
            expected(&format!("{label} begin h={h} from={from} to={to} same={} error=0 target={under:06x}", u8::from(from == to)));
        }
        let (h, from, to) = p.begin(rect, 16, |args| args[5] = 0);
        expected(&format!("noparams h={h} from={from} to={to} error=0"));
        let (h, from, to) = p.begin(rect, 4, |_| {});
        assert_eq!((from, to), (0, 0));
        expected(&format!("badsize h={h} error=0"));
        let (h, from, to) = p.begin(rect, 16, |args| args[6] = 0);
        assert_eq!(from, 1, "not written");
        expected(&format!("nofrom h={h} to={to} error=0"));
        let (h, from, to) = p.begin(rect, 16, |args| args[7] = 0);
        assert_eq!(to, 1, "not written");
        expected(&format!("noto h={h} from={from} error=0"));
        assert!(p.ctx.shared.borrow().ext.get::<super::UxThemeExt>().buffered.is_empty());
    }
}
