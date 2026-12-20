//! What the clipboard's tests share: processes' memories with guest code, windows, owners and OLE data objects.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

// ── Several processes, windows and guest code ───────────────────────

/// A process's memory, as bytes.
#[derive(Default)]
pub(super) struct Bytes(pub(super) std::collections::BTreeMap<u32, u8>, pub(super) u32);

impl GuestMemory for Bytes {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.0.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        self.1
    }
}

type Code = Box<dyn FnMut(&mut Bytes, u64, &[u64]) -> u64>;

/// A process's memory whose guest code is `code`: called with the
/// function's address and arguments (a window procedure, a COM
/// method).
pub(super) struct Guest {
    pub(super) bytes: Bytes,
    pub(super) code: Code,
}

impl Guest {
    pub(super) fn new(ptr_size: u32, code: impl FnMut(&mut Bytes, u64, &[u64]) -> u64 + 'static) -> Self {
        Guest { bytes: Bytes(Default::default(), ptr_size), code: Box::new(code) }
    }
}

impl GuestMemory for Guest {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.bytes.1
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        Some((self.code)(&mut self.bytes, u64::from(func), &wide) as u32)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        Some((self.code)(&mut self.bytes, func, args))
    }
}

/// A window procedure's address in these tests.
pub(super) const PROC: u32 = 0x7000;

/// A 32-bit process with a window `hwnd` whose procedure is `PROC`.
pub(super) fn process_with(hwnd: u32) -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, wndproc: PROC, ..Default::default() });
    ctx
}

pub(super) fn user32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let count = arg_count(name).unwrap_or_else(|| panic!("{name}"));
    assert_eq!(count, args.len(), "{name}'s arguments");
    dispatch(ctx, memory, name, args, count).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// A global memory block holding `bytes`.
pub(super) fn global(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let handle = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap();
    memory.write_bytes(handle, bytes).unwrap();
    handle
}

pub(super) fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect()
}

pub(super) fn wide_at(memory: &mut dyn GuestMemory, handle: u32) -> String {
    let mut units = Vec::new();
    while let Some(unit) = memory.read_bytes(handle + 2 * units.len() as u32, 2).map(|b| u16::from_le_bytes([b[0], b[1]])) {
        if unit == 0 || units.len() > 4096 {
            break;
        }
        units.push(unit);
    }
    String::from_utf16_lossy(&units)
}

/// What window `hwnd` of `ctx` was posted, by message number.
pub(super) fn posted(ctx: &ApiContext, hwnd: u32, message: u32) -> usize {
    ctx.shared.borrow().gui.posted.iter().filter(|m| m.hwnd == hwnd && m.message == message).count()
}

/// A process's memory whose thread comes off the CPU when it waits
/// (another thread is under it): the call is made again.
pub(super) struct OffCpu(pub(super) Bytes);

impl GuestMemory for OffCpu {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.0 .1
    }
    fn suspend_thread(&mut self) -> bool {
        true
    }
}

/// Two processes of one session: the owner (its window `hwnd`, known
/// to the kernel) and another.
pub(super) fn owner_and_other() -> (ApiContext, ApiContext, u32) {
    use crate::win32::kobj;
    let (owner_pid, other_pid) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let hwnd = kobj::window_slot(owner_pid) << kobj::HWND_SLOT_SHIFT | 0x1000;
    let owner = process_with(hwnd);
    owner.shared.borrow_mut().pid = owner_pid;
    // (Its first thread's window: that thread delivers what is sent.)
    owner.shared.borrow_mut().gui.windows[0].thread = 1;
    kobj::with(|k| k.add_window(hwnd, owner_pid));
    let other = ApiContext::default();
    other.shared.borrow_mut().pid = other_pid;
    other.shared.borrow_mut().clipboard.system = owner.shared.borrow().clipboard.system.clone();
    (owner, other, hwnd)
}

pub(super) fn end(ctx: &ApiContext) {
    let pid = ctx.shared.borrow().pid;
    crate::win32::kobj::with(|k| k.end(pid, 0));
}

/// The owner promises Unicode text and a format of its own, and
/// renders what it is asked for (`log`) from its window procedure.
pub(super) fn promising_owner(owner: &ApiContext, hwnd: u32, log: std::rc::Rc<std::cell::RefCell<Vec<u64>>>) -> (Guest, u32) {
    let me = owner.clone();
    let mut memory = Guest::new(4, move |bytes, _, args| {
        if args[1] == u64::from(WM_RENDERFORMAT) || args[1] == u64::from(WM_RENDERALLFORMATS) {
            log.borrow_mut().push(args[1] << 16 | args[2]);
        }
        if args[1] == u64::from(WM_RENDERFORMAT) && args[2] == u64::from(CF_UNICODETEXT) {
            let handle = global(&me, bytes, &wide("from the owner ż"));
            user32(&me, bytes, "SetClipboardData", &[CF_UNICODETEXT, handle]);
        }
        0
    });
    let custom = id_of(owner, &ClipFormat::Named("otw custom".into()));
    user32(owner, &mut memory, "OpenClipboard", &[hwnd]);
    user32(owner, &mut memory, "EmptyClipboard", &[]);
    user32(owner, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, 0]);
    user32(owner, &mut memory, "SetClipboardData", &[custom, 0]);
    user32(owner, &mut memory, "CloseClipboard", &[]);
    (memory, custom)
}

/// The data object of the tests' 64-bit programs.
pub(super) const OBJECT: u32 = 0x1000;
pub(super) const ENUMERATOR: u32 = 0x1100;
/// OLE's clipboard window's procedure in these tests.
const OLE_PROC: u32 = 0x7F00;

/// A process (`pid`) whose OLE clipboard window's procedure is known.
pub(super) fn ole_process(pid: u32) -> ApiContext {
    let mut ctx = ApiContext::default();
    ctx.procs = std::rc::Rc::new([(OLE_PROC, "OTW_OleClipboardProc".to_string())].into_iter().collect());
    ctx.builtin = std::rc::Rc::new([("OTW_OleClipboardProc".to_string(), OLE_PROC)].into_iter().collect());
    ctx.shared.borrow_mut().pid = pid;
    ctx
}

/// A browser (64-bit, OLE) and a viewer process sharing a clipboard.
pub(super) fn browser_and_viewer() -> (ApiContext, ApiContext) {
    use crate::win32::kobj;
    let (browser_pid, viewer_pid) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let browser = ole_process(browser_pid);
    let viewer = ApiContext::default();
    viewer.shared.borrow_mut().pid = viewer_pid;
    // (Its numbers for registered formats are not the browser's.)
    id_of(&viewer, &ClipFormat::Named("the viewer's own".into()));
    viewer.shared.borrow_mut().clipboard.system = browser.shared.borrow().clipboard.system.clone();
    (browser, viewer)
}

/// A 64-bit program's IDataObject at OBJECT offering `offered`
/// (format, bytes) in memory; `asked` gets each format GetData gives.
pub(super) fn data_object(ctx: &ApiContext, offered: Vec<(u32, Vec<u8>)>, asked: std::rc::Rc<std::cell::RefCell<Vec<u32>>>) -> Guest {
    let layout = OleLayout { x64: true };
    let handles: Vec<(u32, u32)> = offered.iter().map(|(cf, bytes)| (*cf, ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap())).collect();
    let served = handles.clone();
    let mut memory = Guest::new(8, move |bytes, func, args| match func {
        0x9000..=0x9002 | 0x9100..=0x9102 => 1,
        0x9003 => {
            let (cf, tymed) = layout.read_formatetc(bytes, args[1] as u32);
            match served.iter().find(|(c, _)| *c == cf) {
                Some(&(_, handle)) if tymed & 1 != 0 => {
                    asked.borrow_mut().push(cf);
                    layout.write_medium(bytes, args[2] as u32, 1, handle);
                    0
                }
                _ => 0x8004_0064,
            }
        }
        0x9008 => {
            bytes.write_ptr(args[2] as u32, u64::from(ENUMERATOR));
            bytes.write_u32(0x3000, 0);
            0
        }
        0x9103 => {
            let next = bytes.read_u32(0x3000).unwrap();
            bytes.write_u32(0x3000, next + 1);
            let Some(&(cf, _)) = served.get(next as usize) else {
                bytes.write_u32(args[3] as u32, 0);
                return 1;
            };
            bytes.write_bytes(args[2] as u32, &layout.formatetc(cf, 1));
            bytes.write_u32(args[3] as u32, 1);
            0
        }
        _ => 0x8000_4001,
    });
    for ((_, bytes), (_, handle)) in offered.iter().zip(&handles) {
        memory.write_bytes(*handle, bytes).unwrap();
    }
    for (object, base) in [(OBJECT, 0x9000u64), (ENUMERATOR, 0x9100)] {
        memory.write_ptr(object, u64::from(object + 0x80)).unwrap();
        for index in 0..18 {
            memory.write_ptr(object + 0x80 + 8 * index, base + u64::from(index)).unwrap();
        }
    }
    memory
}

pub(super) fn ole(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::pe::ImportName;
    crate::win32::ole::dispatch(ctx, memory, "ole32.dll", &ImportName::ByName(name.into()), args).unwrap().value
}

/// GetClipboardData of a format the owner (another process) only
/// promised: asked, the owner's thread renders it as it looks for
/// messages, the call made again gets it.
pub(super) fn paste(viewer: &ApiContext, theirs: &mut OffCpu, owner: &ApiContext, owner_memory: &mut Guest, cf: u32) -> u32 {
    assert_eq!(user32(viewer, theirs, "GetClipboardData", &[cf]), 0, "asked, the thread off the CPU");
    assert!(crate::win32::user::deliver_sent(owner, owner_memory));
    user32(viewer, theirs, "GetClipboardData", &[cf])
}
