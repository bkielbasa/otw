//! Window properties enumerated (EnumProps, #1913), replayed against what
//! Windows Server 2025 answered (`scripts/windows-oracle/dc1913.c`, run
//! 51602372777, `testdata/dc1913-windows.txt`; x86 and x64 the same).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory, GuestWindow};

const MEASURED: &str = include_str!("../testdata/dc1913-windows.txt");
const HWND: u32 = 0x0001_0040;
const CALLBACK: u32 = 0x0040_1000;

/// A process's memory whose callback prints what the probe's printed and
/// answers 7, or FALSE once `stop_after` properties were seen.
struct Probe {
    memory: Sparse,
    printed: Vec<String>,
    seen: usize,
    stop_after: usize,
}

impl GuestMemory for Probe {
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
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        assert_eq!((func, args[0]), (CALLBACK, u64::from(HWND)));
        self.seen += 1;
        let (name, data) = (args[1] as u32, args[2]);
        self.printed.push(if name < 0x10000 {
            format!("prop atom={name} data={data}")
        } else {
            let bytes = crate::kernel::memory::read_cstr(&mut self.memory, name);
            format!("prop string={} data={data}", String::from_utf8_lossy(&bytes))
        });
        Some(if self.stop_after == 0 || self.seen < self.stop_after { 7 } else { 0 })
    }
}

fn user(ctx: &ApiContext, p: &mut Probe, name: &str, args: &[u32]) -> u32 {
    let dll = if name == "GlobalAddAtomA" { "KERNEL32.dll" } else { "USER32.dll" };
    crate::win32::dispatch_with_memory(ctx, p, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap_or_else(|| panic!("{name}"))
}

fn text(p: &mut Probe, at: u32, s: &str) -> u32 {
    p.memory.write_bytes(at, &[s.as_bytes(), &[0]].concat()).unwrap();
    at
}

/// The probe's `props()` made through OTW, printed as it printed it: the
/// order the properties were set (one set again keeps its place, the last
/// takes the place of one removed), string names in their first spelling,
/// an integer atom as the atom; the callback's last answer, -1 with no
/// property or no window.
#[test]
fn enum_props_lists_a_windows_properties_as_windows_does() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: HWND, class: "Static".into(), ..Default::default() });
    let mut p = Probe { memory: Sparse::new(4), printed: Vec::new(), seen: 0, stop_after: 0 };
    let mut out = Vec::new();
    let enumerate = |p: &mut Probe, case: &str, hwnd: u32, stop_after: usize, ctx: &ApiContext| {
        p.seen = 0;
        p.stop_after = stop_after;
        let ret = user(ctx, p, "EnumPropsA", &[hwnd, CALLBACK]) as i32;
        let mut lines: Vec<String> = p.printed.drain(..).collect();
        lines.push(format!("enum {case} -> ret={ret}"));
        lines
    };
    out.extend(enumerate(&mut p, "none", HWND, 0, &ctx));
    // (Above 64 KiB: lower, a name is an integer atom.)
    let gamma_name = text(&mut p, 0x2_2000, "GammaAtom");
    let gamma = user(&ctx, &mut p, "GlobalAddAtomA", &[gamma_name]);
    for (name, data) in [(text(&mut p, 0x2_2100, "Alpha"), 1), (text(&mut p, 0x2_2200, "beta"), 2), (gamma, 3), (5, 4), (text(&mut p, 0x2_2300, "ALPHA"), 5)] {
        assert_eq!(user(&ctx, &mut p, "SetPropA", &[HWND, name, data]), 1);
    }
    out.push(format!("gamma atom={gamma}"));
    out.extend(enumerate(&mut p, "all", HWND, 0, &ctx));
    out.extend(enumerate(&mut p, "stop2", HWND, 2, &ctx));
    let beta = text(&mut p, 0x2_2400, "beta");
    let props = || format!("{:?} {:?}", ctx.shared.borrow().gui.window(HWND).map(|w| w.props.clone()), out);
    assert_eq!(user(&ctx, &mut p, "RemovePropA", &[HWND, beta]), 2, "{}", props());
    out.extend(enumerate(&mut p, "removed", HWND, 0, &ctx));
    ctx.shared.borrow_mut().last_error = 0;
    let bad = enumerate(&mut p, "badwindow", 0x0123_4560, 0, &ctx);
    out.push(format!("{} err={}", bad[0], ctx.shared.borrow().last_error));
    let windows: Vec<&str> = MEASURED.lines().skip_while(|l| !l.starts_with("enum none")).collect();
    let ours: Vec<String> = out.iter().map(|l| if l.starts_with("gamma atom=") { "gamma atom=*".into() } else { l.clone() }).collect();
    let windows: Vec<String> = windows.iter().map(|l| if l.starts_with("gamma atom=") { "gamma atom=*".into() } else { (*l).to_owned() }).collect();
    assert_eq!(ours, windows);
}
