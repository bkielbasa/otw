//! Win32 API layers.
//!
//! The genuine Win95 Notepad imports 127 functions from five DLLs. Every one
//! of them gets an implementation here: the ones that matter for startup and
//! the message loop have real behaviour, the rest return safe defaults. The
//! handles and window records live in [`SharedState`] so a host GUI backend can
//! observe what the guest asked for and render it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub mod adapter;
pub mod caret;
pub mod assoc;
pub mod userchoice;
pub mod apc;
pub mod embed;
pub mod gpu;
pub use otw_shader::raster;
pub mod fontlink;
pub mod fonts;
pub mod fontvar;
pub mod explorer;
pub mod foreground;
pub mod seh64;
pub mod env;
pub mod vmem;
pub mod nt;
pub mod ucrt;
pub mod theme;
pub mod access;
pub mod remote;
pub mod ntfile;
pub mod ntnative;
pub mod own_code;
pub mod keyed;
pub mod ktm;
pub mod waits;
pub mod workers;
pub mod modern;
pub mod uxtheme;
pub mod native;
pub mod x64;
pub mod x86;
pub mod clock;
pub mod collate;
pub mod netcfg;
pub mod netfs;
pub mod notifyicon;
pub mod toasts;
pub mod jobs;
pub mod cfb;
pub mod clipboard;
pub mod dragdrop;
pub mod cmd;
pub mod com;
pub mod console;
pub mod controls;
pub mod filedlg;
pub mod fileattr;
pub mod crt;
pub mod cursor;
pub mod cxx;
pub mod gdi;
pub mod gdipath;
pub mod gdipen;
pub mod emf;
pub mod emfdc;
pub mod wmf;
pub mod ttfont;
pub mod tthint;
pub mod ttscan;
pub mod gfx;
pub mod hash;
pub mod see_through;
pub mod gradient;
pub mod icon;
pub mod gif;
pub mod jpeg;
pub mod png;
pub mod kernel32;
pub mod kbdapi;
pub mod kbdlayout;
pub mod keystate;
pub mod inputhook;
pub mod llhook;
pub mod kobj;
/// Windows shell links (`.LNK`): MSI's shortcuts and the shell's.
pub mod lnk;
pub mod lpk;
pub mod lockless;
pub mod locks;
pub mod shares;
pub mod slow;
pub mod ipc;
pub mod menu;
pub mod misc;
pub mod pending_moves;
pub mod msvcrt;
pub mod msvcrt64;
pub mod module;
pub mod mscoree;
pub mod dlls;
pub mod ole;
pub mod once;
pub mod stubs;
pub mod sync;
pub mod tid;
pub mod unicode;
pub mod version;
pub mod user;
pub mod wallpaper;
pub mod werfault;
pub mod nt6;
pub mod endsession;
pub mod power;
pub mod procs;
pub mod prompt;
pub mod security;
pub mod profile;
pub mod registry;
pub mod rpcrt4;
pub mod regsvr32;
pub mod services;
pub mod sandbox;
pub mod shell;
pub mod shellpath;
pub mod shellfolder;
pub mod spawn;
pub mod xp;
pub mod xp_user;
pub mod xmsg;
pub mod published;

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

use crate::{
    kernel::{
        image::Image,
        pe::{ImportName, PeImage},
        syscall::{ImportPolicy, SystemCalls},
    },
};

pub use crate::kernel::memory::{
    read_cstr, write_cstr, ApiOutcome, GuestMemory, Registers, Resume, ThreadRun, HEAP_BASE,
    HEAP_SIZE,
};

/// Starts the programs a program creates (`CreateProcess`). The layer that
/// runs programs provides it.
pub trait Launcher {
    /// Start `path` (on drive C:) with `command_line` in `directory`, with
    /// what else `CreateProcess` asked for, to run alongside its parent
    /// (see `spawn`). Returns its process ID at once.
    fn start(&self, parent: &ApiContext, path: &[u8], command_line: &[u8], directory: &[u8], options: LaunchOptions) -> Result<u32, String>;
    /// The exit code of a started program, once it has ended.
    fn exit_code(&self, pid: u32) -> Option<u32> {
        crate::win32::kobj::exit_code(pid)
    }
}

/// What else `CreateProcess` asks for.
#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    /// Its environment (`name=value` strings), instead of the defaults.
    pub environment: Option<Vec<String>>,
    /// The handles it inherits: `None` for all inheritable ones (when it
    /// inherits at all, see `inherit`).
    pub handles: Option<Vec<u32>>,
    pub inherit: bool,
    /// Created suspended (its main thread waits for `ResumeThread`).
    pub suspended: bool,
    /// Started by the shell for the program, not as its child (Explorer
    /// asked to open it): it runs on its own, as a program started from
    /// the desktop, and the caller goes on at once.
    pub detached: bool,
    /// A program in its own right, never its parent's helper (see
    /// `spawn::is_helper`): ShellExecute's.
    pub standalone: bool,
    /// Its standard input, output and error (STARTUPINFO's, with
    /// `STARTF_USESTDHANDLES`): `None` for its parent's.
    pub std_handles: Option<[u32; 3]>,
    /// CreateProcess's flags (what it gets of a console: `console`).
    pub creation_flags: u32,
    /// Its window is to be hidden (STARTUPINFO's `SW_HIDE`).
    pub hidden: bool,
    /// The title of the console window it gets (STARTUPINFO's lpTitle).
    pub title: Option<String>,
    /// Its jobs, desktop and mitigations (`sandbox`).
    pub sandbox: sandbox::Launch,
    /// Whether it is a 64-bit program, when CreateProcess read its file
    /// already (without the lock: `spawn::probe`); `None` for the launcher
    /// to read it.
    pub image64: Option<bool>,
    /// A service's process, started by the service control manager
    /// (`services`): nobody's child, in no job, with no scripted input.
    pub service: bool,
}

/// A program's [`Launcher`], if it may start others.
#[derive(Clone, Default)]
pub struct LauncherSlot(pub Option<Rc<dyn Launcher>>);

impl std::fmt::Debug for LauncherSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "Launcher" } else { "None" })
    }
}

/// First-fit guest heap with coalescing free blocks. Block bookkeeping lives
/// on the host, so guest overruns cannot corrupt the allocator itself.
///
/// It has a lock of its own, as a heap does on Windows (`HeapAlloc`
/// serialises on the heap, not on the process): the bare-metal kernel
/// answers the C runtime's `malloc` and `free` with it, without the
/// process's lock (`lockless::heap_call`, #203). Under the process's lock
/// the subsystem uses it as before; [`GuestHeap::same`] gives the kernel
/// the same heap, a clone a copy of it.
pub struct GuestHeap(std::sync::Arc<std::sync::Mutex<HeapBlocks>>);

#[derive(Clone, Debug)]
struct HeapBlocks {
    free: std::collections::BTreeMap<u32, u32>,
    /// Each block in use: how much of the heap it takes (its size rounded
    /// up to 16 bytes) and the size the program asked for, which is what
    /// `HeapSize`, `GlobalSize` and `_msize` answer (#656).
    used: HashMap<u32, (u32, u32)>,
    /// What the C runtime keeps of its heap, with the heap's lock, so that
    /// its calls can be answered without the process's (#213):
    /// `_aligned_malloc`'s blocks (the address it gave, the block's own),
    aligned: HashMap<u32, u32>,
    /// each thread's `errno` and `_doserrno` (`ucrt::errno_block`),
    errno: HashMap<u32, u32>,
    /// what `getenv` answered for a name (upper case; 0: not set),
    /// until the environment changes (`forget_getenv`),
    getenv: HashMap<Vec<u8>, u32>,
    /// and the stream (`FILE`) whose characters go to the kernel's log as
    /// they are (stderr, without a console; 0: none known), until its
    /// descriptor, the standard handles or the console change (#220).
    log_stream: u32,
    /// `GMEM_MOVEABLE`/`LMEM_MOVEABLE` blocks, by their handle (#661).
    moveable: HashMap<u32, Moveable>,
    /// Their data blocks: the handle each belongs to (`GlobalHandle`).
    moveable_data: HashMap<u32, u32>,
}

/// A moveable block's handle: its data block (0 while it is discarded),
/// how often it is locked and whether it may be discarded. As on Windows
/// NT, the handle is the address of a slot in the heap, 8-aligned plus 4,
/// whose 32 bits are the data's address and the 32 before them its flags
/// and lock count (Wine's `struct mem_entry`): code that reads the pointer
/// through the handle (`*(void **)hMem`) finds it there (#661).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Moveable {
    pub data: u32,
    pub lock: u8,
    pub discardable: bool,
    pub ddeshare: bool,
}

impl Default for HeapBlocks {
    fn default() -> Self {
        let mut free = std::collections::BTreeMap::new();
        // Keep the first page unused so a null-adjacent pointer never aliases.
        free.insert(HEAP_BASE + 0x1000, HEAP_SIZE - 0x1000);
        Self {
            free,
            used: HashMap::new(),
            aligned: HashMap::new(),
            errno: HashMap::new(),
            getenv: HashMap::new(),
            log_stream: 0,
            moveable: HashMap::new(),
            moveable_data: HashMap::new(),
        }
    }
}

impl Default for GuestHeap {
    fn default() -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(HeapBlocks::default())))
    }
}

/// A copy, with blocks of its own.
impl Clone for GuestHeap {
    fn clone(&self) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(self.blocks_now().clone())))
    }
}

impl core::fmt::Debug for GuestHeap {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.blocks_now().fmt(f)
    }
}

impl GuestHeap {
    fn blocks_now(&self) -> std::sync::MutexGuard<'_, HeapBlocks> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The same heap (not a copy): for answering calls without the
    /// process's lock.
    pub fn same(&self) -> Self {
        Self(self.0.clone())
    }

    /// Empty again, as a new process's (the same heap: whoever has it
    /// through `same` sees the new one).
    pub fn reset(&self) {
        *self.blocks_now() = HeapBlocks::default();
    }

    /// A block of `size` bytes (0 too: a block of its own, as Windows
    /// gives), taking `size` rounded up to 16 bytes of the heap.
    pub fn alloc(&self, size: u32) -> Option<u32> {
        let extent = size.max(1).checked_add(15)? & !15;
        let mut blocks = self.blocks_now();
        let (&start, &length) = blocks.free.iter().find(|(_, length)| **length >= extent)?;
        blocks.free.remove(&start);
        if length > extent {
            blocks.free.insert(start + extent, length - extent);
        }
        blocks.used.insert(start, (extent, size));
        Some(start)
    }

    /// The blocks in use: address and how much of the heap each takes.
    pub fn blocks(&self) -> Vec<(u32, u32)> {
        let mut blocks: Vec<(u32, u32)> = self.blocks_now().used.iter().map(|(&a, &(extent, _))| (a, extent)).collect();
        blocks.sort_unstable();
        blocks
    }

    pub fn free(&self, address: u32) -> bool {
        let mut blocks = self.blocks_now();
        let Some((size, _)) = blocks.used.remove(&address) else {
            return false;
        };
        let mut start = address;
        let mut length = size;
        if let Some((&prev, &prev_len)) = blocks.free.range(..start).next_back() {
            if prev + prev_len == start {
                blocks.free.remove(&prev);
                start = prev;
                length += prev_len;
            }
        }
        if let Some(&next_len) = blocks.free.get(&(start + length)) {
            blocks.free.remove(&(start + length));
            length += next_len;
        }
        blocks.free.insert(start, length);
        true
    }

    /// Take `[start, end)` out of the free space (a program image mapped
    /// inside the heap's range).
    pub fn reserve(&self, start: u32, end: u32) {
        let mut blocks = self.blocks_now();
        let overlapping: Vec<(u32, u32)> = blocks
            .free
            .iter()
            .filter(|(&block, &length)| block < end && block + length > start)
            .map(|(&block, &length)| (block, length))
            .collect();
        for (block, length) in overlapping {
            blocks.free.remove(&block);
            if block < start {
                blocks.free.insert(block, start - block);
            }
            if block + length > end {
                blocks.free.insert(end, block + length - end);
            }
        }
    }

    /// More free space (a region the CPU has mapped).
    pub fn add_range(&self, start: u32, length: u32) {
        self.blocks_now().free.insert(start, length);
    }

    /// The size a block was asked for (`HeapSize`, `GlobalSize`,
    /// `_msize`: 42 for a block of 42 bytes, not the 48 it takes).
    pub fn size_of(&self, address: u32) -> Option<u32> {
        self.blocks_now().used.get(&address).map(|&(_, size)| size)
    }

    /// How much of the heap a block takes: its size rounded up to 16
    /// bytes, what it can grow to where it is.
    pub fn extent_of(&self, address: u32) -> Option<u32> {
        self.blocks_now().used.get(&address).map(|&(extent, _)| extent)
    }

    /// A block's new size, where it is (`HeapReAlloc`, `realloc`), if it
    /// fits in the heap the block takes: false (nothing done) if it does
    /// not, or `address` is no block.
    pub fn resize_in_place(&self, address: u32, size: u32) -> bool {
        match self.blocks_now().used.get_mut(&address) {
            Some((extent, requested)) if size <= *extent => {
                *requested = size;
                true
            }
            _ => false,
        }
    }

    /// `_aligned_malloc(size, alignment)` (and `_aligned_offset_malloc`:
    /// `offset` bytes into the block aligned): a block `alignment` (a
    /// power of two, at least 16) larger, kept for `aligned_free`.
    pub fn aligned_alloc(&self, size: u32, alignment: u32, offset: u32) -> Option<u32> {
        let alignment = alignment.max(16).checked_next_power_of_two()?;
        let base = self.alloc(size.checked_add(alignment)?.checked_add(offset)?)?;
        let aligned = ((u64::from(base) + u64::from(offset) + u64::from(alignment) - 1) & !(u64::from(alignment) - 1)) - u64::from(offset);
        self.blocks_now().aligned.insert(aligned as u32, base);
        Some(aligned as u32)
    }

    /// The block `aligned_alloc` gave `aligned` from, and how many bytes
    /// are left in it from there.
    pub fn aligned_block(&self, aligned: u32) -> Option<(u32, u32)> {
        let blocks = self.blocks_now();
        let base = *blocks.aligned.get(&aligned)?;
        Some((base, blocks.used.get(&base)?.0.saturating_sub(aligned - base)))
    }

    /// `_aligned_free`: false for an address `aligned_alloc` did not give.
    pub fn aligned_free(&self, aligned: u32) -> bool {
        let base = self.blocks_now().aligned.remove(&aligned);
        base.is_some_and(|base| self.free(base))
    }

    /// A thread's `errno` block, if it has one.
    pub fn errno_of(&self, thread: u32) -> Option<u32> {
        self.blocks_now().errno.get(&thread).copied()
    }

    /// Give a thread its `errno` block (None: the thread ended; the block
    /// it had, returned, is the caller's to free).
    pub fn set_errno_of(&self, thread: u32, block: Option<u32>) -> Option<u32> {
        let mut blocks = self.blocks_now();
        match block {
            Some(block) => blocks.errno.insert(thread, block),
            None => blocks.errno.remove(&thread),
        }
    }

    /// What `getenv` answered for `name` (upper case) last.
    pub fn getenv_answer(&self, name: &[u8]) -> Option<u32> {
        self.blocks_now().getenv.get(name).copied()
    }

    /// Note what `getenv` answered for `name` (upper case).
    pub fn note_getenv(&self, name: Vec<u8>, value: u32) {
        let mut blocks = self.blocks_now();
        // (A program asking for ever new names must not fill memory.)
        if blocks.getenv.len() >= 256 {
            blocks.getenv.clear();
        }
        blocks.getenv.insert(name, value);
    }

    /// The environment changed: `getenv` must look again.
    pub fn forget_getenv(&self) {
        self.blocks_now().getenv.clear();
    }

    /// The stream whose `fputc` goes to the kernel's log as it is
    /// (stderr, while the process has no console; 0: none known).
    pub fn log_stream(&self) -> u32 {
        self.blocks_now().log_stream
    }

    /// Note it (0: none, or no longer).
    pub fn set_log_stream(&self, file: u32) {
        self.blocks_now().log_stream = file;
    }

    /// A new moveable block's handle (`GlobalAlloc(GMEM_MOVEABLE)`), with
    /// `data` (0: discarded, as one of 0 bytes is): its slot is a block of
    /// the heap, the handle 4 bytes into it. The slot's bytes are the
    /// caller's to write (`kernel32::write_handle_slot`).
    pub fn new_moveable(&self, data: u32, discardable: bool, ddeshare: bool) -> Option<u32> {
        let slot = self.alloc(8)?;
        let handle = slot + 4;
        let mut blocks = self.blocks_now();
        blocks.moveable.insert(handle, Moveable { data, lock: 0, discardable, ddeshare });
        if data != 0 {
            blocks.moveable_data.insert(data, handle);
        }
        Some(handle)
    }

    /// The moveable block `handle` is, if it is one.
    pub fn moveable(&self, handle: u32) -> Option<Moveable> {
        self.blocks_now().moveable.get(&handle).copied()
    }

    /// Change a moveable block (its data moved, discarded or revived, its
    /// lock count): false if `handle` is none.
    pub fn set_moveable(&self, handle: u32, moveable: Moveable) -> bool {
        let mut blocks = self.blocks_now();
        let Some(old) = blocks.moveable.get_mut(&handle) else { return false };
        let old_data = std::mem::replace(old, moveable).data;
        if old_data != moveable.data {
            if old_data != 0 {
                blocks.moveable_data.remove(&old_data);
            }
            if moveable.data != 0 {
                blocks.moveable_data.insert(moveable.data, handle);
            }
        }
        true
    }

    /// The moveable block whose data is at `data`, if one's is.
    pub fn moveable_of_data(&self, data: u32) -> Option<u32> {
        self.blocks_now().moveable_data.get(&data).copied()
    }

    /// Free a moveable block, its data and its handle's slot: false if
    /// `handle` is none.
    pub fn free_moveable(&self, handle: u32) -> bool {
        let Some(moveable) = self.blocks_now().moveable.remove(&handle) else { return false };
        if moveable.data != 0 {
            self.blocks_now().moveable_data.remove(&moveable.data);
            self.free(moveable.data);
        }
        self.free(handle - 4);
        true
    }

    /// An HGLOBAL's (or HLOCAL's) data, where the subsystem reads or
    /// frees one a program gave it (the clipboard, a stream on it, an
    /// edit control's buffer): its address and size. A fixed block is
    /// its own data; a moveable one's is where its handle says (none
    /// while discarded). None for what is no block.
    pub fn global_data(&self, handle: u32) -> Option<(u32, u32)> {
        let blocks = self.blocks_now();
        if let Some(moveable) = blocks.moveable.get(&handle) {
            let size = blocks.used.get(&moveable.data).map_or(0, |&(_, size)| size);
            return (moveable.data != 0).then_some((moveable.data, size));
        }
        if blocks.moveable_data.contains_key(&handle) {
            return None;
        }
        blocks.used.get(&handle).map(|&(_, size)| (handle, size))
    }

    /// `GlobalFree` of an HGLOBAL the subsystem was given: a moveable
    /// block with its handle, a fixed one as it is. False for what is no
    /// block (a moveable block's data is not one: Windows refuses it).
    pub fn global_free(&self, handle: u32) -> bool {
        if self.free_moveable(handle) {
            return true;
        }
        if self.moveable_of_data(handle).is_some() {
            return false;
        }
        self.free(handle)
    }

    /// Find the allocation containing `address`, for GlobalHandle.
    pub fn block_containing(&self, address: u32) -> Option<u32> {
        self.blocks_now()
            .used
            .iter()
            .find(|(start, (extent, _))| address >= **start && address < **start + *extent)
            .map(|(start, _)| *start)
    }
}

struct NoGuestMemory;

impl GuestMemory for NoGuestMemory {
    fn read_bytes(&mut self, _va: u32, _len: usize) -> Option<Vec<u8>> {
        None
    }
    fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
        None
    }
    fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
        None
    }
}

/// A window created by the guest with `CreateWindowExA`.
///
/// Top-level windows store their position in screen coordinates; child
/// windows store it relative to their parent's client area. `width` and
/// `height` always describe the full window rectangle, including frame.
#[derive(Clone, Debug, Default)]
pub struct GuestWindow {
    pub hwnd: u32,
    /// The thread that created it, whose message loop gets its messages
    /// (0: any thread).
    pub thread: u32,
    pub class: String,
    /// A combo box: of the ComboBox class, or of one a program made from
    /// it (WinForms' `WindowsForms10.COMBOBOX.app...` superclass, whose
    /// window procedure is the built-in combo's, #557, #558).
    pub combo: bool,
    pub title: String,
    pub parent: u32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub style: u32,
    pub wndproc: u32,
    pub text: Vec<u8>,
    pub visible: bool,
    pub ex_style: u32,
    pub owner: u32,
    /// Control id for child windows.
    pub id: u32,
    /// Menu bar for top-level windows.
    pub menu: u32,
    pub instance: u32,
    /// GWLP_USERDATA: pointer-sized (#283).
    pub user_data: u64,
    /// `cbWndExtra` bytes reachable through Get/SetWindowLongA.
    pub extra: Vec<u8>,
    pub disabled: bool,
    /// Pending update region in client coordinates.
    pub update: crate::win32::gfx::Region,
    /// The update region needs WM_ERASEBKGND before WM_PAINT.
    pub erase: bool,
    /// Non-client area must be redrawn.
    pub nc_dirty: bool,
    /// The last WM_SIZE DefWindowProc sent it (wParam, lParam): a frame
    /// change that leaves the client area as it was says no other (#1080).
    pub size_told: Option<(u32, u32)>,
    /// The frame's insets (`nc_insets`) as the last SetWindowPos left
    /// them: a SWP_FRAMECHANGED that keeps them repaints no client area.
    pub frame_placed: Option<(i32, i32, i32, i32)>,
    /// The non-client insets (left, top, right, bottom) the program chose
    /// in WM_NCCALCSIZE, when not the standard frame: a program that draws
    /// its own title bar (Firefox) makes its client area cover the caption.
    pub nc_override: Option<(i32, i32, i32, i32)>,
    /// Rows a control's own WM_NCCALCSIZE takes from the top of its
    /// client area inside the standard frame: a toolbar's divider, 2
    /// without CCS_NODIVIDER (#1027).
    pub nc_extra_top: i32,
    pub props: Vec<(String, u32)>,
    /// The whole values of the properties a 64-bit program set that do not
    /// fit 32 bits (#283).
    pub wide_props: Vec<(String, u64)>,
    /// Horizontal and vertical scroll bar state: (min, max, pos, page).
    pub scroll: [(i32, i32, i32, u32); 2],
    /// The arrows EnableScrollBar disabled, of the horizontal and the
    /// vertical bar (a scroll bar control's in the first): ESB_DISABLE_LTUP
    /// 1, ESB_DISABLE_RTDN 2 (#859).
    pub scroll_disabled: [u8; 2],
    /// Where the thumb of the horizontal and the vertical bar is while it
    /// is dragged: GetScrollInfo's nTrackPos (the position itself stays
    /// until the window sets it), which a list view scrolls to (#898).
    /// None: not dragged, nTrackPos is the position.
    pub scroll_track: [Option<i32>; 2],
    /// The rows of its menu bar beyond the first: a bar too narrow for
    /// its items wraps (#897). Laid out when the window is sized, its
    /// menu is set and at DrawMenuBar (`menu::sync_bar_rows`).
    pub menu_rows: i32,
    pub font: u32,
    pub maximized: bool,
    pub minimized: bool,
    /// Built-in control state (EDIT text lives in `text`).
    pub control: ControlState,
    /// Made by a W function (CreateWindowExW, a dialog whose procedure is
    /// Unicode): a built-in control's IsWindowUnicode, and the form of an
    /// EDIT's EM_GETHANDLE buffer (UTF-16), #675, #678.
    pub wide_created: bool,
    /// Dialog procedure for dialog windows.
    pub dlg_proc: u32,
    pub dlg_result: Option<u32>,
    pub dlg_lparam: u32,
    /// A dialog's base units (horizontal, vertical): its template's
    /// font's, which MapDialogRect scales by. None: not a dialog.
    pub dlg_base_units: Option<(i32, i32)>,
    /// Its window region (`SetWindowRgn`), relative to the window's
    /// top-left corner (not the client area's): outside it the window
    /// neither shows nor takes the mouse. None: the whole rectangle.
    pub region: Option<crate::win32::gfx::Region>,
    /// What SetLayeredWindowAttributes or UpdateLayeredWindow last asked:
    /// in effect while the window is WS_EX_LAYERED (#288).
    pub layering: Option<see_through::Layering>,
    /// DwmExtendFrameIntoClientArea's margins: its client area (or bands
    /// of it) is glass, composed with its pixels' alpha (#288, #338).
    pub glass: Option<see_through::Glass>,
    /// Where a layered window lets the mouse through (its key colour,
    /// alpha 0 per pixel), found when it is painted or updated (#337).
    pub holes: Option<std::sync::Arc<see_through::Holes>>,
    /// The icons WM_SETICON gave it (ICON_SMALL's, ICON_BIG's; 0: none,
    /// its class's): what its caption, the taskbar and Alt+Tab's switcher
    /// show it by (`icon::of_window`, #870, #875).
    pub icon_small: u32,
    pub icon_big: u32,
}

/// State kept by the built-in control classes.
#[derive(Clone, Debug, Default)]
pub struct ControlState {
    /// Button check state (BST_*), static icon handle, etc.
    pub check: u32,
    pub pressed: bool,
    /// BUTTON in a themed program: the pointer is over it (PBS_HOT,
    /// CBS_*HOT) until WM_MOUSELEAVE.
    pub hot: bool,
    /// EDIT: caret byte offset and selection anchor.
    pub caret: usize,
    pub anchor: usize,
    pub scroll_line: i32,
    /// EDIT: how far a single-line edit's text is scrolled sideways, in
    /// pixels (`controls::edit_scroll_to_caret`, #965).
    pub scroll_x: i32,
    /// EDIT: its left and right margins (EM_SETMARGINS, or a TrueType
    /// WM_SETFONT font's); None: none.
    pub margins: Option<(i32, i32)>,
    /// EDIT: the client area's width at its last WM_SIZE that gave it
    /// one; a single-line edit whose client area is empty keeps its
    /// formatting rectangle that wide (#1000). None: never had one.
    pub format_width: Option<i32>,
    /// EDIT: made with WS_BORDER (and no WS_EX_CLIENTEDGE), it dropped
    /// the style and draws the border itself, inside its client area
    /// (#862).
    pub border: bool,
    /// LISTBOX / COMBOBOX items with their item data, and their text as
    /// UTF-16 when it says more than its ANSI form (a unit for each of
    /// its bytes; empty: the ANSI text is all), #677.
    pub items: Vec<(Vec<u8>, u32, Vec<u16>)>,
    pub selected: i32,
    /// LISTBOX with LBS_MULTIPLESEL or LBS_EXTENDEDSEL: the items
    /// selected, in order (`selected` is then the caret item).
    pub marked: Vec<usize>,
    /// LISTBOX of single selection: its caret item while none is
    /// selected (LB_GETCARETINDEX; the selected item is the caret), #939.
    pub caret_item: i32,
    pub top: i32,
    pub limit: u32,
    pub modified: bool,
    pub dropped: bool,
    /// LISTBOX: its items' height (LB_SETITEMHEIGHT; 0: the font's), and
    /// whether it was made with a vertical scroll bar, which it shows only
    /// while its items do not fit.
    pub item_height: i32,
    /// LISTBOX with LBS_OWNERDRAWVARIABLE: each item's height, as its
    /// parent answered WM_MEASUREITEM or LB_SETITEMHEIGHT set it, by the
    /// items' order (0, or none: `item_height`), #997.
    pub row_heights: Vec<i32>,
    pub wants_vscroll: bool,
    /// COMBOBOX: its field's height (CB_SETITEMHEIGHT -1; 0: its font's,
    /// #569).
    pub field_height: i32,
    /// COMBOBOX: its rows' height (CB_SETITEMHEIGHT 0, or what an
    /// owner-drawn combo's parent answered WM_MEASUREITEM; 0: its
    /// font's), #941.
    pub row_height: i32,
    /// COMBOBOX: its list window (class ComboLBox, GetComboBoxInfo's
    /// hwndList), which holds its items and selection, and its edit
    /// control (hwndItem; 0: a CBS_DROPDOWNLIST has none), made with the
    /// combo's first message (`combo_parts`), #861.
    pub combo_list: u32,
    pub combo_edit: u32,
    pub combo_parts: bool,
    /// A combo box's ComboLBox and Edit: the combo box (0: a window of
    /// its own).
    pub combo_of: u32,
    /// COMBOBOX: the height its list may take, what it was made or last
    /// sized with less its closed height then (#861).
    pub drop_height: i32,
    /// A combo box's list: the selection it had as the combo dropped
    /// it, which it has again when the drop is cancelled (#861).
    pub drop_selected: i32,
    /// COMBOBOX with comctl32 6: the rows its list drops at most
    /// (CB_SETMINVISIBLE; 0: 30), #938.
    pub min_visible: i32,
    /// EDIT and COMBOBOX: its text as UTF-16, one unit for each byte of
    /// the window's ANSI `text` (which holds '?' where the code page lacks
    /// the character), #668, #677. Stale (and not used) once `text` was
    /// changed without it: `controls::edit_units`.
    pub wide: Vec<u16>,
    /// EDIT made by an ANSI function: the code page of its ANSI `text`
    /// (the input code page it was last typed in; 0: the ANSI code page),
    /// #696.
    pub code_page: u32,
    /// BUTTON: what comctl32 version 6's button keeps beside its label
    /// (#959).
    pub button: ButtonExtras,
}

/// What a comctl32 version 6 button keeps beside its label (#959).
#[derive(Clone, Debug, Default)]
pub struct ButtonExtras {
    /// BM_SETIMAGE's image: IMAGE_BITMAP (0) or IMAGE_ICON (1), and its
    /// handle (0: none).
    pub image: (u32, u32),
    /// BCM_SETIMAGELIST's list.
    pub list: Option<ButtonImageList>,
    /// A command link's note (BCM_SETNOTE).
    pub note: Vec<u16>,
    /// BCM_SETSHIELD: the shield shown.
    pub shield: bool,
    /// A command link drawn without its arrow: a task dialog's with
    /// TDF_USE_COMMAND_LINKS_NO_ICON.
    pub no_glyph: bool,
}

/// BCM_SETIMAGELIST's BUTTON_IMAGELIST, with the size of the list's
/// images when it was given.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ButtonImageList {
    pub list: u32,
    pub size: (i32, i32),
    /// Left, top, right, bottom.
    pub margins: [i32; 4],
    /// BUTTON_IMAGELIST_ALIGN_*: left, right, top, bottom, centre.
    pub align: u32,
}

/// A classic Win32 `MSG` structure as the guest sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuestMessage {
    pub hwnd: u32,
    pub message: u32,
    pub wparam: u32,
    pub lparam: u32,
}

/// A message one thread sent to a window of another (SendMessage across
/// threads): the receiving thread's message loop delivers it, while the
/// sender waits for the result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SentMessage {
    /// Which one it is (`GuiState::next_sent`): the sender may take it
    /// away, and the receiver answer it, while it is being carried out.
    pub id: u64,
    /// The sending thread.
    pub from: u32,
    /// The window's thread when it was sent (0: another process sent it).
    pub to: u32,
    pub hwnd: u32,
    pub message: u32,
    pub wparam: u32,
    pub lparam: u32,
    /// Sent with SendMessageW.
    pub wide: bool,
    /// The receiving thread is delivering it.
    pub taken: bool,
    /// What the window procedure returned, once delivered.
    pub result: Option<u32>,
    /// A 64-bit program's wParam and lParam and, once delivered, its
    /// result, whole (#839): the values above are their low halves.
    pub whole: (u64, u64, u64),
    /// When it was sent (ticks).
    pub since: u64,
    /// Sent by another process: its id there (see `xmsg`), 0 otherwise.
    pub remote: u64,
    /// Sent with SendMessageCallback: the callback (as the subsystem keeps
    /// code) and its data, whole. The sender does not wait; it is called
    /// back with the result on its next message retrieval (#309).
    pub callback: Option<(u32, u64)>,
    /// Sent with SendNotifyMessage: nobody waits for its result (#847).
    pub notify: bool,
    /// The WM_NCDESTROY of a window whose parent's thread ended (#856):
    /// the window is gone once its own thread has carried it out.
    pub destroys: bool,
}

/// A SendMessage or SendMessageTimeout to HWND_BROADCAST in progress
/// (#871): the windows it has still to go to, one after another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Broadcast {
    /// The thread that sends it.
    pub thread: u32,
    pub message: u32,
    /// Each window still to get it, with its process (0: this one); the
    /// first is the one the thread waits for.
    pub targets: VecDeque<(u32, u32)>,
    /// What the last window so far answered (0: nothing in time).
    pub result: u64,
}

/// A message from another thread (or process) that a thread is carrying
/// out (#847): what InSendMessageEx tells of and ReplyMessage answers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Receiving {
    /// The thread carrying it out.
    pub thread: u32,
    /// The message (`SentMessage::id`; 0 for another process's).
    pub id: u64,
    /// Another process's message (`SentMessage::remote`), 0 otherwise.
    pub remote: u64,
    /// InSendMessageEx's answer: ISMEX_SEND, ISMEX_NOTIFY or
    /// ISMEX_CALLBACK, with ISMEX_REPLIED once the sender has its result
    /// (ReplyMessage) or has stopped waiting (SendMessageTimeout).
    pub flags: u32,
}

pub use notifyicon::TrayIcon;

impl GuiState {
    /// The small image of an icon handle.
    pub fn small_icon(&self, handle: u32) -> Option<&icon::IconImage> {
        self.icons.get(&handle).map(|icon| &icon.small)
    }
}

/// A registered window class.
#[derive(Clone, Debug, Default)]
pub struct GuestClass {
    pub name: String,
    pub wndproc: u32,
    pub style: u32,
    pub cls_extra: u32,
    pub wnd_extra: u32,
    pub instance: u32,
    /// `hIcon`.
    pub icon: u32,
    /// `hIconSm` (RegisterClassEx's, or SetClassLongPtr(GCLP_HICONSM)'s;
    /// 0: none given, #875).
    pub icon_small: u32,
    pub cursor: u32,
    pub background: u32,
    pub menu_name: u32,
    pub atom: u32,
    /// The class's extra bytes (`cbClsExtra` of them, zeroed), read and
    /// written by Get/SetClassLong(Ptr) at a non-negative index (#308).
    pub extra: Vec<u8>,
}

impl GuestClass {
    /// The class's small icon, as GetClassLongPtr(GCLP_HICONSM) and
    /// GetClassInfoEx answer it (#875): `hIconSm`, else the one Windows
    /// makes of `hIcon` when none was given (here `hIcon`'s own handle:
    /// an icon keeps its small image with its large one).
    pub fn small_icon(&self) -> u32 {
        if self.icon_small != 0 { self.icon_small } else { self.icon }
    }
}

/// One raw host input event, in desktop (screen) coordinates. USER converts
/// these into window messages when the guest reads its queue, the same way
/// the Windows raw input thread feeds application queues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawInput {
    Move {
        x: i32,
        y: i32,
    },
    /// `button`: 0 left, 1 right, 2 middle.
    Button {
        x: i32,
        y: i32,
        button: u8,
        down: bool,
    },
    /// Virtual key transition plus an optional translated character.
    /// `origin`: the key and the layout the desktop translated it in, for
    /// a program whose layout is another one by the time it takes it
    /// (#702).
    Key {
        vk: u32,
        down: bool,
        ch: Option<u32>,
        origin: Option<KeyOrigin>,
        /// The scan code (wScan's low byte, 0 when it gave none) and
        /// KEYEVENTF_EXTENDEDKEY a program typed it with (SendInput,
        /// keybd_event): its key message's lParam has those, not the
        /// key's own in the layout, and GetKeyState tells the left key
        /// from the right by that flag (#848). None: the keyboard's.
        given: Option<(u8, bool)>,
    },
    /// The mouse wheel turned with the pointer at (x, y): `delta` in
    /// WHEEL_DELTA (120) units a notch, positive away from the user (or to
    /// the right, `horizontal`).
    Wheel {
        x: i32,
        y: i32,
        delta: i32,
        horizontal: bool,
    },
    /// The user switched the keyboard layout (#505): the window with the
    /// keyboard gets WM_INPUTLANGCHANGEREQUEST (`flags`, the HKL). `from`
    /// is the layout the desktop typed in for the program until then (0:
    /// unknown, the system's): the one it keeps if it refuses (#692).
    Layout {
        hkl: u32,
        flags: u32,
        from: u32,
    },
}

/// `TrackMouseEvent` TME_HOVER: once the pointer rests on the window
/// (within the hover rectangle of where it was) for the hover time, it
/// gets WM_MOUSEHOVER (WM_NCMOUSEHOVER for its non-client area) once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseHover {
    pub hwnd: u32,
    pub nonclient: bool,
    /// The hover time (ms).
    pub time: u32,
    /// Where the pointer rests (screen), and the hit-test code there.
    pub at: (i32, i32),
    pub hit: i32,
    /// When the message is due (ticks).
    pub due: u64,
}

/// A key message in the input queue with what its lParam does not say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueuedKey {
    pub message: GuestMessage,
    /// The left or right Shift, Ctrl or Alt GetKeyState takes it for
    /// (VK_LSHIFT ... VK_RMENU), where a program gave the key's lParam.
    pub side: Option<u32>,
    /// A key-down's key press (`GuiState::key_presses` then); 0: none.
    pub press: u32,
}

/// A character a key typed, waiting for TranslateMessage of its
/// key-down (WM_CHAR, WM_DEADCHAR and their SYS forms), and which key
/// press typed it (`GuiState::key_presses` then): the characters of one
/// key go together, and two keys' are told apart by it, not by the scan
/// code in their lParam, which a program's SendInput may give both the
/// same (0 when it gives none, #848).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingChar {
    pub msg: GuestMessage,
    pub key: u32,
}

impl core::ops::Deref for PendingChar {
    type Target = GuestMessage;
    fn deref(&self) -> &GuestMessage {
        &self.msg
    }
}

impl From<GuestMessage> for PendingChar {
    /// (A character queued without its key: the tests'.)
    fn from(msg: GuestMessage) -> Self {
        Self { msg, key: 0 }
    }
}

/// Where a typed key's virtual key and character came from (#702): the
/// key (a set 1 scan code of the main block or the keypad, not extended),
/// the modifiers that chose its character, and the layout the desktop
/// translated it in. The desktop types ahead in the layout the user
/// switched to; a program that refused the switch has its own layout when
/// it takes the key, and the key is translated again in that one, as
/// Windows translates each key on the program's thread with its layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyOrigin {
    pub hkl: u32,
    pub scan: u8,
    pub shift: bool,
    pub ctrl: bool,
    /// AltGr (or Ctrl+Alt) in a layout that has it.
    pub altgr: bool,
    pub caps: bool,
}

/// A `SetWindowsHookExA` registration.
#[derive(Clone, Copy, Debug)]
pub struct GuestHook {
    pub handle: u32,
    pub kind: i32,
    /// Its procedure (0: unhooked while it runs, kept until it returns so
    /// the chain goes on past it, #793).
    pub proc_va: u32,
    /// The thread it hooks (0: every thread of the program).
    pub thread: u32,
    /// The thread that set it: where a low-level hook is called (#801).
    pub owner: u32,
}

/// A hook being called (#793): CallNextHookEx goes on from the calling
/// thread's innermost one, as Windows' does (its hook handle argument is
/// ignored), with the structure the chain was started with when the hook
/// hands on the copy it was given in its own form (A or W).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunningHook {
    pub thread: u32,
    pub handle: u32,
    pub kind: i32,
    /// The lParam the hook was given, and the one the chain started with.
    pub handed: u32,
    pub original: u32,
}

/// A `SetTimer` registration.
#[derive(Clone, Copy, Debug)]
pub struct GuestTimer {
    pub hwnd: u32,
    /// The thread that set it (0: any).
    pub thread: u32,
    /// Its id, a UINT_PTR: a 64-bit program's whole (#307).
    pub id: u64,
    pub interval: u32,
    pub proc_va: u32,
    pub due: u64,
}

/// One menu item.
#[derive(Clone, Debug, Default)]
pub struct MenuItem {
    pub flags: u32,
    pub id: u32,
    /// The item's text, UTF-16 (#771).
    pub text: Vec<u16>,
    pub submenu: u32,
}

/// A menu bar or popup menu.
#[derive(Clone, Debug, Default)]
pub struct GuestMenu {
    pub items: Vec<MenuItem>,
    pub popup: bool,
}

/// Persistent addresses behind the MSVC runtime's pointer-returning globals.
#[derive(Clone, Copy, Debug, Default)]
pub struct CrtGlobals {
    pub initialized: bool,
    pub argc: u32,
    pub argv_slot: u32,
    pub argv: u32,
    pub command_line: u32,
    pub commode: u32,
    pub fmode: u32,
    pub rand_state: u32,
}

/// Observable state of the emulated window system.
#[derive(Debug)]
pub struct GuiState {
    /// The thread `user::made_call` last made a GUI thread (0: none): it
    /// need not be told again.
    pub gui_thread_seen: u32,
    pub windows: Vec<GuestWindow>,
    pub classes: Vec<GuestClass>,
    pub queue: VecDeque<GuestMessage>,
    /// What the key messages in `queue` do not say themselves, in the
    /// queue's order (`keystate::queued`, `taken`): which key press a
    /// WM_KEYDOWN is (its characters wait in `pending_chars` under it),
    /// and for a key a program typed which Shift, Ctrl or Alt
    /// GetKeyState takes it for (#848).
    pub queued_keys: VecDeque<QueuedKey>,
    /// The key-downs taken from the queue whose characters were not
    /// asked for yet (TranslateMessage), the latest last, each with its
    /// key press.
    pub taken_presses: VecDeque<(GuestMessage, u32)>,
    pub next_hwnd: u32,
    /// The high bits of this process's window handles (its slot among the
    /// processes, so that a window handle names one window of one process
    /// across the system): found on the first window.
    pub hwnd_high: Option<u32>,
    pub quit: bool,
    pub quit_code: u32,
    /// The thread that posted the quit (0: any).
    pub quit_thread: u32,
    /// What the desktop reads without the lock (#270): whether something
    /// changed that it should draw again (`mark_dirty`), and the pointer
    /// SetCursor and ShowCursor asked for.
    pub shown: published::Published,
    pub main_hwnd: u32,
    pub edit_hwnd: u32,
    /// Top-level window currently activated by the host window manager.
    pub active_hwnd: u32,
    /// Window currently receiving keyboard input (usually an EDIT child).
    pub focus_hwnd: u32,
    /// Messages posted with PostMessageA that the guest has not fetched yet.
    pub posted: VecDeque<GuestMessage>,
    /// Messages posted to a thread (PostThreadMessage): the thread and the
    /// message, for that thread's loop only.
    pub thread_posted: VecDeque<(u32, GuestMessage)>,
    /// Messages sent to windows of another thread, not yet answered.
    pub sent: Vec<SentMessage>,
    /// The last `SentMessage::id` given.
    pub next_sent: u64,
    /// The messages of other threads being carried out, innermost last.
    pub receiving: Vec<Receiving>,
    /// What this process keeps about messages other processes sent it,
    /// by id (`SentMessage::remote`).
    pub remote: HashMap<u64, crate::win32::xmsg::Incoming>,
    /// Messages this process's threads sent to other processes and wait
    /// for.
    pub remote_sends: Vec<crate::win32::xmsg::Pending>,
    /// The broadcasts this process's threads are waiting in (#871).
    pub broadcasts: Vec<Broadcast>,
    /// Hooks other threads set for a thread that ended since (#856):
    /// UnhookWindowsHookEx refuses each once, without an error code, as
    /// measured on Windows (threadend.c).
    pub dead_hooks: Vec<u32>,
    /// Raw host input waiting to be turned into messages.
    pub input: VecDeque<RawInput>,
    /// When `input` last went from empty to not (how long input waits
    /// for the program, `input_delay_take`).
    pub input_since: Option<std::time::Instant>,
    /// Input held while the low-level hooks are asked about it (#803):
    /// the script's and SendInput's, without a desktop to hold it.
    pub held: VecDeque<(RawInput, crate::win32::llhook::Info)>,
    /// The asking about `held`'s first.
    pub held_asking: Option<crate::win32::llhook::Asking>,
    /// When the last input came (GetTickCount's milliseconds).
    pub last_input: u64,
    /// Last known cursor position in screen coordinates.
    pub cursor: (i32, i32),
    /// Virtual key state as GetKeyState gives it (as of the key messages
    /// taken from the queue), bit 0x80 = down, bit 0x01 = toggled.
    pub keys: Vec<u8>,
    /// The keyboard's state as its keys went down and up
    /// (GetAsyncKeyState; `keystate`).
    pub async_keys: Vec<u8>,
    pub capture: u32,
    /// The window ShowWindow is maximizing (#954): once its
    /// WM_WINDOWPOSCHANGING is answered, a rectangle from the screen's
    /// corner or above and as large as the screen becomes the work area
    /// and its frame.
    pub fit_maximized: u32,
    /// SPI_SETDRAGFULLWINDOWS FALSE: the move/size loop places the
    /// window once, at its end, and not with each move (#994). Off: the
    /// window follows the pointer, as on a Windows desktop.
    pub drag_outline: bool,
    pub hooks: Vec<GuestHook>,
    /// The hooks being called now, innermost last (#793).
    pub running_hooks: Vec<RunningHook>,
    /// The thread delivering a message another thread (or process) sent
    /// it: the WH_CALLWNDPROC hooks of the SendMessage it makes are told
    /// the message is not the thread's own (#793).
    pub foreign_send: u32,
    pub timers: Vec<GuestTimer>,
    pub menus: std::collections::HashMap<u32, GuestMenu>,
    pub next_menu: u32,
    pub atoms: Vec<String>,
    /// Screen position and time stamp of the message last retrieved.
    pub message_pos: (i32, i32),
    pub message_time: u32,
    /// Window and point of the last button press, for double-click detection.
    pub last_click: (u32, u32, i32, i32, u64),
    /// The window `TrackMouseEvent` (TME_LEAVE) watches: it gets
    /// WM_MOUSELEAVE when the pointer moves to another window (0: none).
    pub mouse_leave: u32,
    /// The window whose non-client area `TrackMouseEvent` (TME_LEAVE |
    /// TME_NONCLIENT) watches: it gets WM_NCMOUSELEAVE when the pointer
    /// moves off its frame (0: none).
    pub mouse_leave_nc: u32,
    /// Hover tracking (`TrackMouseEvent` TME_HOVER), if asked for.
    pub mouse_hover: Option<MouseHover>,
    /// The window and hit-test code the pointer was last routed to (0: the
    /// pointer is over none of this program's windows: it went to the
    /// shell or another program); `None` before the first.
    pub pointer_over: Option<(u32, i32)>,
    /// Desktop size reported to the guest (the host window's size).
    pub screen: (i32, i32),
    /// Set while a modal loop (menu tracking, window move) owns input.
    pub modal: u32,
    /// Open popup menus while a menu loop runs: (menu, popup hwnd, hot item).
    pub open_menus: Vec<(u32, u32, i32)>,
    /// Menu bar item highlighted during menu tracking.
    pub menu_bar_hot: Option<(u32, i32)>,
    /// A menu loop runs (`menu::run_loop`).
    pub menu_tracking: bool,
    /// EndMenu was called: the menu loop ends when it next looks.
    pub menu_end: bool,
    /// The system caret (CreateCaret): its window, its place in that
    /// window's client area, its size, and whether it shows (ShowCaret as
    /// often as HideCaret, and once after CreateCaret).
    pub caret: (u32, i32, i32, i32, i32, bool),
    /// HideCaret's count: the caret shows when it is 0.
    pub caret_hides: u32,
    /// What CreateCaret's bitmap made the caret (#630).
    pub caret_look: caret::Look,
    /// When its blink last began (created, moved or shown: on for a
    /// period from then), on `caret::now_us`'s clock.
    pub caret_since: u64,
    /// GetCaretBlinkTime (SetCaretBlinkTime): its blink's half period.
    pub caret_blink: u32,
    /// The window whose BeginPaint hid the caret, which its EndPaint
    /// shows again (Windows hides the caret while its window paints).
    pub caret_paint: u32,
    /// WM_CHAR messages waiting for TranslateMessage of their key-down.
    pub pending_chars: VecDeque<PendingChar>,
    /// The key presses that became messages so far (`PendingChar::key`).
    pub key_presses: u32,
    /// Activation requested by the host shell (taskbar click), or by
    /// another process (`SetForegroundWindow`).
    pub pending_activate: Option<u32>,
    /// Whether that activation brings the window back if it is minimized:
    /// only the taskbar's does (#698); activating a minimized window
    /// otherwise leaves it minimized, as on Windows.
    pub pending_restore: bool,
    /// Another program became the foreground: deactivate this one.
    pub pending_deactivate: bool,
    /// Top-level windows whose taskbar buttons flash (`FlashWindowEx`, a
    /// `SetForegroundWindow` the foreground rules refused) until they are
    /// activated.
    pub flashing: Vec<u32>,
    /// The screen changed size (`user::screen_changed`): these top-level
    /// windows are yet to hear of it, each from its own thread.
    pub display_pending: Vec<u32>,
    /// Images behind icon handles (`LoadIconA`).
    pub icons: HashMap<u32, icon::Icon>,
    /// This program's icons in the taskbar notification area
    /// (`Shell_NotifyIconA`/`W`), in the order they were added.
    pub tray: Vec<TrayIcon>,
    /// Balloons and `NIM_SETFOCUS` for the desktop (`notifyicon`).
    pub tray_requests: notifyicon::Requests,
    /// WinRT toasts shown and taken back, for the desktop, and what
    /// became of them, for the program (`toasts`, #584).
    pub toast_requests: Vec<toasts::Request>,
    pub toast_events: Vec<toasts::Event>,
    /// Window and dialog procedures that expect UTF-16 messages.
    pub unicode_procs: std::collections::HashSet<u32>,
    /// The UTF-16 text behind an ANSI string a W function or message is
    /// passing on to an ANSI one (its ANSI form, the text), while the call
    /// lasts: an EDIT control keeps the characters the code page lacks
    /// (#668). `unicode::wide_arg`.
    pub wide_arg: Option<(Vec<u8>, Vec<u16>)>,
    /// The UTF-16 text behind the ANSI text a window just answered
    /// WM_GETTEXT or EM_GETLINE with, for the W caller it goes back to
    /// (#668). `unicode::wide_reply`.
    pub wide_reply: Option<(Vec<u8>, Vec<u16>)>,
    /// CreateWindowExW is calling CreateWindowExA: the window it makes is
    /// a Unicode one (#675). Taken as CreateWindowExA starts.
    pub creating_wide: bool,
    /// GetMessageW or PeekMessageW is calling the A function: a character
    /// message comes out as UTF-16, not in the code page (#691). Taken as
    /// GetMessageA or PeekMessageA starts.
    pub fetching_wide: bool,
    /// HPROPSHEETPAGEs made by CreatePropertySheetPageW.
    pub unicode_pages: std::collections::HashSet<u32>,
    /// The leaves' state that goes with the windows (the common
    /// controls', `comctl32::Controls`).
    pub ext: dlls::Ext,
    /// BeginDeferWindowPos batches.
    pub deferred: std::collections::HashMap<u32, Vec<[u32; 7]>>,
    /// Accelerator tables: (fVirt flags, key, command).
    pub accelerators: std::collections::HashMap<u32, Vec<(u32, u32, u32)>>,
    pub idle_exits: u32,
    /// Rounds a headless 64-bit thread has sat in an endless wait for its
    /// messages (`MsgWaitForMultipleObjectsEx`) with nothing to do since
    /// the last input, counted across calls: its own timers end such a
    /// wait every so often (Qt's caret blinks every 500 ms), yet it is
    /// idle (#412). `user::idle_wait_round`.
    pub wait_idle_rounds: u32,
    /// `OTW_IDLE_EXIT` as `user::idle_limit` read it (None: not read yet).
    pub idle_limit: Option<Option<u32>>,
    /// Scripted headless input (OTW_INPUT), parsed on first use.
    pub script: Option<VecDeque<String>>,
    pub script_wait: u32,
    /// The end of a scripted wait in seconds (`t n`): the script goes on
    /// then even while the program is busy.
    pub script_until: Option<std::time::Instant>,
    /// The screen as the script's last `s` step saw it: what its `c` step
    /// (wait until a part of the screen changes) compares with (#476).
    pub script_mark: Option<crate::win32::gfx::Surface>,
    /// The script is lent to a program this one started, until it ends
    /// (see `spawn`): meanwhile this one has no input and does not exit
    /// for being idle.
    pub script_lent: bool,
    /// Alt (or F10) was pressed with no other key since: its release
    /// activates the menu bar.
    pub alt_alone: bool,
    /// The program's keyboard layout (an HKL; 0: the system's), as it
    /// took it (`kbdapi`).
    pub keyboard_layout: u32,
    /// The accent of a dead key `ToUnicode`/`ToAscii` was last given,
    /// waiting for the next key (0: none), as Windows keeps it for a
    /// thread (#694).
    pub dead_key: u16,
    /// The accent of a dead key the desktop typed ahead in a layout the
    /// program refused, typed again in its own (`kbdapi::retype`),
    /// waiting for its next key (0: none), #715.
    pub retyped_dead: u16,
    /// The windows' geometry as last published for other processes
    /// (`embed::publish`).
    pub published: Vec<(u32, embed::Geometry)>,
}

impl Default for GuiState {
    fn default() -> Self {
        Self {
            gui_thread_seen: 0,
            windows: Vec::new(),
            classes: Vec::new(),
            queue: VecDeque::new(),
            queued_keys: VecDeque::new(),
            taken_presses: VecDeque::new(),
            next_hwnd: 0x1000,
            hwnd_high: None,
            quit: false,
            quit_thread: 0,
            quit_code: 0,
            shown: published::Published::default(),
            main_hwnd: 0,
            edit_hwnd: 0,
            active_hwnd: 0,
            focus_hwnd: 0,
            posted: VecDeque::new(),
            thread_posted: VecDeque::new(),
            sent: Vec::new(),
            next_sent: 0,
            receiving: Vec::new(),
            remote: HashMap::new(),
            remote_sends: Vec::new(),
            broadcasts: Vec::new(),
            dead_hooks: Vec::new(),
            input: VecDeque::new(),
            input_since: None,
            held: VecDeque::new(),
            held_asking: None,
            last_input: 0,
            cursor: (0, 0),
            keys: vec![0; 256],
            async_keys: vec![0; 256],
            capture: 0,
            fit_maximized: 0,
            drag_outline: false,
            hooks: Vec::new(),
            running_hooks: Vec::new(),
            foreign_send: 0,
            timers: Vec::new(),
            menus: std::collections::HashMap::new(),
            next_menu: 0x0000_6000,
            atoms: Vec::new(),
            message_pos: (0, 0),
            message_time: 0,
            last_click: (0, 0, 0, 0, 0),
            mouse_leave: 0,
            mouse_leave_nc: 0,
            mouse_hover: None,
            pointer_over: None,
            screen: (1024, 700),
            modal: 0,
            open_menus: Vec::new(),
            menu_bar_hot: None,
            menu_tracking: false,
            menu_end: false,
            caret: (0, 0, 0, 0, 0, false),
            caret_hides: 0,
            caret_look: caret::Look::Solid,
            caret_since: 0,
            caret_blink: caret::BLINK_MS,
            caret_paint: 0,
            pending_chars: VecDeque::new(),
            key_presses: 0,
            pending_activate: None,
            pending_restore: false,
            display_pending: Vec::new(),
            pending_deactivate: false,
            flashing: Vec::new(),
            icons: HashMap::new(),
            tray: Vec::new(),
            tray_requests: Default::default(),
            toast_requests: Vec::new(),
            toast_events: Vec::new(),
            unicode_procs: std::collections::HashSet::new(),
            wide_arg: None,
            wide_reply: None,
            creating_wide: false,
            fetching_wide: false,
            unicode_pages: std::collections::HashSet::new(),
            ext: dlls::Ext::default(),
            deferred: std::collections::HashMap::new(),
            accelerators: std::collections::HashMap::new(),
            idle_exits: 0,
            wait_idle_rounds: 0,
            idle_limit: None,
            script: None,
            script_wait: 0,
            script_until: None,
            script_mark: None,
            script_lent: false,
            alt_alone: false,
            keyboard_layout: 0,
            dead_key: 0,
            retyped_dead: 0,
            published: Vec::new(),
        }
    }
}

impl GuiState {
    /// Something changed that the desktop should draw again (it sees it
    /// without taking the program's lock, `shown`).
    pub fn mark_dirty(&self) {
        self.shown.mark_changed();
    }

    /// Only a layer over a window changed (a GL frame, another process's
    /// frame): the desktop draws again, its copies of the windows'
    /// surfaces still good (#277).
    pub fn mark_layer_dirty(&self) {
        self.shown.mark_layer_changed();
    }

    /// Counts what may have changed a window surface's pixels: the
    /// desktop's copy of one is good while this stays the same (#277).
    pub fn drawn(&self) -> u64 {
        self.shown.drawn()
    }

    /// The program's notification-area icons changed (`notifyicon`).
    pub fn mark_tray_changed(&self) {
        self.shown.mark_tray_changed();
    }

    /// See [`published::Shown::tray`].
    pub fn tray_generation(&self) -> u64 {
        self.shown.share().tray()
    }

    pub fn is_dirty(&self) -> bool {
        self.shown.changed()
    }

    /// Whether something changed since the last call (and no longer).
    pub fn take_dirty(&self) -> bool {
        self.shown.take_changed()
    }

    pub fn window(&self, hwnd: u32) -> Option<&GuestWindow> {
        self.windows.iter().find(|window| window.hwnd == hwnd)
    }

    pub fn window_mut(&mut self, hwnd: u32) -> Option<&mut GuestWindow> {
        self.windows.iter_mut().find(|window| window.hwnd == hwnd)
    }

    pub fn wndproc_for(&self, hwnd: u32) -> Option<u32> {
        let window = self.window(hwnd)?;
        if window.wndproc != 0 {
            return Some(window.wndproc);
        }
        self.classes
            .iter()
            .find(|class| class.name.eq_ignore_ascii_case(&window.class))
            .map(|class| class.wndproc)
            .filter(|wndproc| *wndproc != 0)
    }

    pub fn is_edit_control(&self, hwnd: u32) -> bool {
        self.window(hwnd)
            .map(|window| window.class.eq_ignore_ascii_case("edit"))
            .unwrap_or(false)
    }

    /// Walk up the parent chain to find the top-level owner of `hwnd`.
    pub fn top_level_for(&self, hwnd: u32) -> Option<u32> {
        let mut current = self.window(hwnd)?;
        for _ in 0..16 {
            if current.parent == 0 {
                return Some(current.hwnd);
            }
            current = self.window(current.parent)?;
        }
        None
    }

    /// Find the EDIT control that belongs to a top-level window.
    pub fn child_edit_for(&self, hwnd: u32) -> Option<u32> {
        self.find_edit_child(hwnd, 8)
    }

    /// Text rendered in a top-level window's client area.
    pub fn client_text_for(&self, hwnd: u32) -> Option<&[u8]> {
        let edit = self.child_edit_for(hwnd)?;
        self.window(edit).map(|window| window.text.as_slice())
    }

    fn find_edit_child(&self, parent: u32, depth: usize) -> Option<u32> {
        if depth == 0 {
            return None;
        }
        for window in &self.windows {
            if window.parent == parent && window.class.eq_ignore_ascii_case("edit") {
                return Some(window.hwnd);
            }
        }
        for window in &self.windows {
            if window.parent == parent {
                if let Some(hwnd) = self.find_edit_child(window.hwnd, depth - 1) {
                    return Some(hwnd);
                }
            }
        }
        None
    }

    /// The window Windows activates when the foreground window's program
    /// ends: the top one in the z-order (the last) of the visible
    /// top-level windows that are not minimized. A minimized one is never
    /// brought back by it (#698).
    pub fn window_to_activate_next(&self) -> Option<u32> {
        self.windows
            .iter()
            .rev()
            .find(|w| w.parent == 0 && w.style & 0x4000_0000 == 0 && w.visible && !w.minimized && w.width > 0 && w.height > 0)
            .map(|w| w.hwnd)
    }

    pub fn first_visible_top_level(&self) -> Option<u32> {
        self.windows
            .iter()
            .find(|window| window.parent == 0 && window.visible)
            .map(|window| window.hwnd)
    }

    /// Change keyboard focus, notifying both the old and new focus windows.
    pub fn set_focus(&mut self, hwnd: u32) {
        if self.focus_hwnd == hwnd {
            return;
        }
        let previous = self.focus_hwnd;
        self.focus_hwnd = hwnd;
        if previous != 0 {
            self.enqueue(GuestMessage {
                hwnd: previous,
                message: 0x0008, // WM_KILLFOCUS
                wparam: hwnd,
                lparam: 0,
            });
        }
        if hwnd != 0 {
            self.enqueue(GuestMessage {
                hwnd,
                message: 0x0007, // WM_SETFOCUS
                wparam: previous,
                lparam: 0,
            });
        }
        self.mark_dirty();
    }

    /// Activate a top-level window, update z-order, and move focus to its EDIT
    /// child when it has one.
    pub fn activate_window(&mut self, hwnd: u32) {
        let Some(top) = self.top_level_for(hwnd) else {
            return;
        };
        if self.active_hwnd == top {
            return;
        }
        let previous = self.active_hwnd;
        if previous != 0 {
            self.enqueue(GuestMessage {
                hwnd: previous,
                message: 0x0006, // WM_ACTIVATE
                wparam: 0,       // WA_INACTIVE
                lparam: 0,
            });
            if self.top_level_for(self.focus_hwnd) == Some(previous) {
                self.set_focus(0);
            }
        }
        self.active_hwnd = top;
        if let Some(index) = self.windows.iter().position(|window| window.hwnd == top) {
            let window = self.windows.remove(index);
            self.windows.push(window);
        }
        self.enqueue(GuestMessage {
            hwnd: top,
            message: 0x0006, // WM_ACTIVATE
            wparam: 1,       // WA_ACTIVE
            lparam: 0,
        });
        let focus = self.child_edit_for(top).unwrap_or(top);
        self.set_focus(focus);
        self.mark_dirty();
    }

    pub fn enqueue(&mut self, message: GuestMessage) {
        self.queue.push_back(message);
    }
}

/// A FindFirstFile search: the folder's matching entries, listed once
/// when it starts (listing again for each FindNextFile made a big folder
/// on an NTFS drive take minutes), and how far the program got.
#[derive(Clone, Debug)]
pub struct FindSearch {
    pub entries: Vec<(Vec<u8>, std::fs::Metadata)>,
    pub next: usize,
    /// Each entry's FILE_ATTRIBUTE_* flags and 8.3 name (empty: none
    /// other than its name), as far as they were found (#772, #773).
    pub details: Vec<(u32, String)>,
}

/// State shared between API handlers, the CPU backend and the host GUI.
#[derive(Debug)]
pub struct SharedState {
    pub gui: GuiState,
    /// The state of the DLL families outside the core, by type
    /// (`dlls::Ext`, #401).
    pub ext: dlls::Ext,
    /// A 64-bit process (see [`x64`]).
    pub x64: bool,
    /// An ARM64 (`0xAA64`) 64-bit process.
    pub arm64: bool,
    /// A 32-bit process whose image is large address aware: 4 GiB, as
    /// under WOW64, with its system DLLs' handles below 2 GiB (#250).
    pub large_address_aware: bool,
    /// A 32-bit program that needs Windows NT: told Windows 10
    /// (`unicode::needs_nt`).
    pub needs_nt: bool,
    /// Started by a program for Windows NT (a 64-bit one, or a 32-bit one
    /// under WOW64): a built-in program it runs as from `SYSTEM` (the 64-bit
    /// System32) is the x86-64 kind (`spawn::builtin_program_for`, #535).
    pub started_by_nt: bool,
    /// How many processors run the process's threads at the same time
    /// (see [`processor_count`]): 1 where they take turns, the machine's
    /// on the bare-metal kernel, which gives each thread a task of its own
    /// (#468), and the host's (at most 8) under the runner with
    /// `OTW_PARALLEL_THREADS` (#435); [`machine_processors`] to start with.
    pub processors: u32,
    /// The newest Windows the program's manifest says it supports
    /// (`<supportedOS>`): what GetVersionEx and VerifyVersionInfo tell it
    /// (`unicode::compat_version`).
    pub supported_os: Option<crate::kernel::resources::SupportedOs>,
    /// Visual styles: whether the program uses comctl32 6 and sees OTW's
    /// built-in theme (`uxtheme`).
    pub uxtheme: uxtheme::State,
    pub heap_next: u32,
    pub next_handle: u32,
    pub registered_messages: u32,
    pub last_error: u32,
    /// Win95 offers 64 per-process thread-local storage slots. `None` means
    /// the slot has not been allocated by `TlsAlloc`.
    pub tls_slots: Vec<Option<u32>>,
    pub crt: CrtGlobals,
    /// MSVCRT's wide start-up variables (made when first asked for).
    pub msvcrt: msvcrt::WideGlobals,
    pub heap: GuestHeap,
    pub gdi: crate::win32::gdi::GdiState,
    /// Host files opened by CreateFileA/_lopen/fopen, keyed by guest handle.
    pub files: HashMap<u32, std::fs::File>,
    /// This process's own handles (files, processes, threads: not `kobj`'s,
    /// whose marks `kobj` keeps) marked inheritable: by SECURITY_ATTRIBUTES,
    /// an Open call's or DuplicateHandle's bInheritHandle, or
    /// SetHandleInformation. A child started with bInheritHandles gets
    /// these, at their numbers, and no others of its own (#298, #299).
    pub own_inheritable: std::collections::HashSet<u32>,
    /// Process start (GetProcessTimes' creation time).
    pub started: std::time::Instant,
    pub crt_tables: crate::win32::crt::CrtTables,
    pub ucrt: ucrt::State,
    pub nt: nt::State,
    /// NT keyed events and the releases kept for their keys.
    pub keyed: keyed::State,
    pub nt6: nt6::State,
    pub seh: seh64::State,
    /// Fonts the program added (AddFontResourceEx, AddFontMemResourceEx).
    pub ttfont: ttfont::State,
    /// Each DC's path (BeginPath).
    pub gdipath: gdipath::State,
    pub vmem: vmem::State,
    pub env: env::State,
    /// A floating-point result the CPU backend must load into ST(0).
    pub fpu_result: Option<f64>,
    /// Global atoms (GlobalAddAtomA).
    pub global_atoms: Vec<String>,
    /// Paths of open file handles, for GetFileTime and friends.
    pub file_paths: HashMap<u32, Vec<u8>>,
    /// Open files given a time of -1 (SetFileTime, FILE_BASIC_INFORMATION):
    /// the times this handle's own writes leave as they are (#752).
    pub kept_times: HashMap<u32, crate::win32::kernel32::KeptTimes>,
    /// Sizes of resources located by FindResourceA.
    pub resource_sizes: HashMap<u32, u32>,
    /// Open FindFirstFileA searches: (directory, pattern, next index).
    pub finds: HashMap<u32, FindSearch>,
    /// Guest address of the IMalloc object returned by CoGetMalloc.
    pub imalloc: u32,
    /// UIAutomationCore's two reserved values, once asked for: the mixed
    /// attribute value and the not-supported value (#457).
    pub uia_reserved: [u32; 2],
    /// Guest address of the running object table object.
    pub rot: u32,
    /// C++ exceptions whose catch block is running: (object, ThrowInfo),
    /// innermost last. `throw;` rethrows the top entry.
    pub eh_current: Vec<(u32, u32)>,
    /// The IDataObject returned by OleGetClipboard in this process.
    pub clipboard_object: u32,
    /// System clipboard contents (kept across process launches).
    pub clipboard: crate::win32::clipboard::Clipboard,
    /// Functions handed out by GetProcAddress for Rust-backed DLLs, indexed
    /// by dynamic thunk slot: (dll, name).
    pub dynamic_imports: Vec<(String, String)>,
    /// The same, as calls resolve them (`ApiContext::resolve`): the DLL
    /// (a system service's as NTDLL's) and the function's import name,
    /// made once per slot rather than copied on every call (#394).
    pub dynamic_resolved: Vec<std::rc::Rc<(String, ImportName)>>,
    /// `dynamic_imports` by (lower-case DLL, name).
    pub dynamic_index: HashMap<(String, String), usize>,
    /// UTF-16 strings handed out once per process (GetCommandLineW).
    pub wide_strings: HashMap<String, u32>,
    /// The process's command line whole (GetCommandLineW's, #726); the
    /// code page's form of it is at `ApiContext::command_line_va`. Empty
    /// for code run without an image (that form is then all there is).
    pub command_line: String,
    /// The program's SetUnhandledExceptionFilter function.
    pub unhandled_filter: u64,
    /// The process's error mode (SetErrorMode): SEM_NOGPFAULTERRORBOX
    /// keeps UnhandledExceptionFilter from reporting a crash (#310).
    pub error_mode: u32,
    /// The program's own guest path (GetModuleFileName), when known.
    pub program_path: Vec<u8>,
    /// Its AppUserModelID (`SetCurrentProcessExplicitAppUserModelID`).
    pub app_user_model_id: Option<String>,
    /// File mapping objects: handle to (file handle or 0, size).
    pub file_mappings: HashMap<u32, (u32, u32)>,
    /// The file mappings made with SEC_IMAGE: their views show the file
    /// as an executable image (sections at their addresses), not as it is
    /// on disk.
    pub image_mappings: std::collections::HashSet<u32>,
    /// Mapped views: address to (mapping handle, offset, size).
    pub mapped_views: HashMap<u32, (u32, u32, u32)>,
    /// The contents of mappings backed by the paging file (no file),
    /// as of the last view unmapped or synchronised.
    pub section_bytes: HashMap<u32, Vec<u8>>,
    /// The large and small system image lists (SHGetFileInfo).
    pub system_image_lists: [u32; 2],
    /// Class objects registered with CoRegisterClassObject.
    pub class_objects: Vec<crate::win32::com::ClassObject>,
    /// The objects CoSetState keeps, by thread.
    pub com_state: HashMap<u32, u32>,
    /// Each thread's DPI awareness context (a pseudo-handle, -1 to -5)
    /// SetThreadDpiAwarenessContext gave it; a thread not here has the
    /// process's, per monitor v2 (-4).
    pub dpi_contexts: HashMap<u32, i32>,
    /// Shell folder and item enumeration objects, by guest address.
    pub shell_folders: HashMap<u32, shellfolder::Folder>,
    pub shell_enumerations: HashMap<u32, shellfolder::Enumeration>,
    pub desktop_folder: u32,
    /// System calls run as jobs (see `jobs`).
    pub jobs: jobs::JobState,
    /// Threads and synchronisation objects.
    pub sync: sync::SyncState,
    /// Starts programs for CreateProcess.
    pub launcher: LauncherSlot,
    /// The process id (1 for the first program; processes started to run
    /// alongside it get their own). In OTW's unit tests each new state
    /// is a process of its own ([`test_process`]).
    pub pid: u32,
    /// The process a unit test's new state was made as ([`test_process`]),
    /// ended with it; 0 outside the unit tests.
    #[cfg(any(test, feature = "testing"))]
    test_process: u32,
    /// Its parent's helper (`spawn::is_helper`): headless input scripts
    /// and idle exits are not its own.
    pub helper: bool,
    /// Its standard input, output and error handles (0: the console's).
    pub std_handles: [u32; 3],
    /// The token for the program being started instead of this process's
    /// (ShellExecute after the user agreed to elevate it).
    pub pending_token: Option<security::Token>,
    /// The thread making the current call (whose impersonation token
    /// access checks use).
    pub current_thread: u32,
    /// The threads of a 32-bit process that turned the file system
    /// redirector off (Wow64DisableWow64FsRedirection, `crt::wow64_path`).
    pub fs_redirection_off: std::collections::BTreeSet<u32>,
    /// The threads whose current call is OTW's own (not the program's):
    /// an A function such a call reaches takes and gives paths in UTF-8,
    /// OTW's own form, not in the code page (`crt::PathText`, #706).
    pub utf8_paths: Vec<u32>,
    /// The id of the process's first thread: system-wide, as every thread
    /// id (`tid`), set as the process starts (1 for code run without a
    /// runner, such as unit tests).
    pub main_thread: u32,
    /// The functions OTW lacks that the process called, stubbed
    /// (`OTW_STUB_MISSING`), with how often: told as it ends (`stubs`).
    pub stubbed: std::collections::BTreeMap<String, u64>,
    /// Low jumps to a 64-bit program's code above 4 GiB, which the 32-bit
    /// subsystem keeps and calls in their place (`x64::code`, #280).
    pub code_thunks: x64::Thunks,
    /// The upper halves of a 64-bit program's data values on their way
    /// through the subsystem (`x64::whole`, #283).
    pub wide_data: x64::WideData,
    /// The waits (RegisterWaitForSingleObject) and timers registered (`waits`, `workers`).
    pub waits: std::collections::HashSet<u32>,
    /// Waits UnregisterWaitEx(INVALID_HANDLE_VALUE) has stopped and still
    /// waits for the thread of (a call made again after the caller came
    /// off the CPU goes on waiting: #124).
    pub waits_stopping: std::collections::HashSet<u32>,
    /// Timer queues and their timers (`workers`, #309).
    pub timer_queues: workers::Queues,
    /// Pipes, sections and completion ports of this process.
    pub ipc: ipc::State,
    /// What confines this process (jobs, desktop, mitigations), as last
    /// looked up (`sandbox`).
    pub sandbox: sandbox::Local,
    /// What the process tells the others of itself, its heartbeat and
    /// toolhelp snapshots (`procs`).
    pub procs: procs::Local,
    /// The program asked Windows to restart (ExitWindowsEx).
    pub restart_requested: bool,
    /// The current directory (a guest path such as `C:\\WINDOWS`).
    pub current_dir: Vec<u8>,
    /// Who the process runs as (`security`): its parent's, or the
    /// logged-on user's for a program the shell starts.
    pub token: security::Token,
}

/// The process a unit test's new state is: one of its own, which the
/// kernel knows and runs, and which ends when the state goes (None
/// outside the unit tests: process 1, the first program).
///
/// The tests run side by side in one host process, and the kernel's
/// tables are one for all of them: open files' share modes and locks,
/// objects shared by handle, scripted input, windows, all keyed by
/// process. As process 1, every test's state was the same process, and
/// one test's CloseHandle let go of another's share mode and lock of the
/// same handle number, one test's script was another's, and a test
/// ending process 1 ended them all (#1096).
#[cfg(any(test, feature = "testing"))]
fn test_process() -> Option<u32> {
    crate::unit_tests().then(|| crate::win32::kobj::with(|k| k.new_pid(0, false)))
}

/// A unit test's state ends its process with it ([`test_process`]): its
/// windows, files, locks and sounds go, and its window handles' slot is
/// free again.
#[cfg(any(test, feature = "testing"))]
impl Drop for SharedState {
    fn drop(&mut self) {
        if self.test_process != 0 {
            let pid = self.test_process;
            crate::win32::kobj::with(|k| k.end(pid, 0));
        }
    }
}

impl Default for SharedState {
    fn default() -> Self {
        #[cfg(any(test, feature = "testing"))]
        let test_process = test_process();
        #[cfg(not(any(test, feature = "testing")))]
        let test_process: Option<u32> = None;
        Self {
            gui: GuiState::default(),
            ext: dlls::Ext::default(),
            x64: false,
            arm64: false,
            large_address_aware: false,
            needs_nt: false,
            started_by_nt: false,
            processors: machine_processors(),
            supported_os: None,
            uxtheme: uxtheme::State::default(),
            heap_next: HEAP_BASE,
            next_handle: 0x200,
            registered_messages: 0xC000,
            last_error: 0,
            tls_slots: vec![None; 64],
            crt: CrtGlobals::default(),
            msvcrt: msvcrt::WideGlobals::default(),
            heap: GuestHeap::default(),
            gdi: crate::win32::gdi::GdiState::default(),
            files: HashMap::new(),
            own_inheritable: std::collections::HashSet::new(),
            started: std::time::Instant::now(),
            crt_tables: crate::win32::crt::CrtTables::default(),
            ucrt: ucrt::State::default(),
            nt: nt::State::default(),
            keyed: keyed::State::default(),
            nt6: nt6::State::default(),
            seh: seh64::State::default(),
            ttfont: ttfont::State::default(),
            gdipath: gdipath::State::default(),
            vmem: vmem::State::default(),
            env: env::State::default(),
            fpu_result: None,
            global_atoms: Vec::new(),
            file_paths: HashMap::new(),
            kept_times: HashMap::new(),
            resource_sizes: HashMap::new(),
            finds: HashMap::new(),
            imalloc: 0,
            uia_reserved: [0; 2],
            rot: 0,
            clipboard: crate::win32::clipboard::Clipboard::default(),
            clipboard_object: 0,
            eh_current: Vec::new(),
            dynamic_imports: Vec::new(),
            dynamic_resolved: Vec::new(),
            dynamic_index: HashMap::new(),
            wide_strings: HashMap::new(),
            unhandled_filter: 0,
            error_mode: 0,
            current_dir: b"C:\\".to_vec(),
            shell_folders: HashMap::new(),
            shell_enumerations: HashMap::new(),
            desktop_folder: 0,
            jobs: jobs::JobState::default(),
            sync: sync::SyncState::default(),
            launcher: LauncherSlot::default(),
            pid: test_process.unwrap_or(1),
            #[cfg(any(test, feature = "testing"))]
            test_process: test_process.unwrap_or(0),
            helper: false,
            std_handles: [0; 3],
            pending_token: None,
            current_thread: 1,
            fs_redirection_off: Default::default(),
            utf8_paths: Vec::new(),
            command_line: String::new(),
            main_thread: 1,
            stubbed: Default::default(),
            code_thunks: Default::default(),
            wide_data: Default::default(),
            waits: Default::default(),
            waits_stopping: Default::default(),
            timer_queues: Default::default(),
            ipc: ipc::State::default(),
            sandbox: sandbox::Local::default(),
            procs: procs::Local::default(),
            restart_requested: false,
            system_image_lists: [0; 2],
            class_objects: Vec::new(),
            com_state: HashMap::new(),
            dpi_contexts: HashMap::new(),
            program_path: Vec::new(),
            app_user_model_id: None,
            file_mappings: HashMap::new(),
            image_mappings: Default::default(),
            mapped_views: HashMap::new(),
            section_bytes: HashMap::new(),
            token: security::store::default_token(),
        }
    }
}

impl SharedState {
    /// A handle for a new window, unique across the processes running: the
    /// process's slot in the high bits (see `kobj::window_process`).
    pub fn new_hwnd(&mut self) -> u32 {
        let pid = self.pid;
        let high = *self.gui.hwnd_high.get_or_insert_with(|| crate::win32::kobj::window_slot(pid) << crate::win32::kobj::HWND_SLOT_SHIFT);
        let low = self.gui.next_hwnd;
        self.gui.next_hwnd = if low + 2 >= 1 << crate::win32::kobj::HWND_SLOT_SHIFT { 0x1000 } else { low + 2 };
        let hwnd = high | low;
        crate::win32::kobj::with(|k| k.add_window(hwnd, pid));
        hwnd
    }

    /// Clear all per-process state before another desktop shortcut starts.
    /// The `Rc` itself is preserved so the host GUI keeps observing it.
    pub fn reset_for_process(&mut self) {
        self.gui = GuiState::default();
        self.arm64 = false;
        self.heap_next = HEAP_BASE;
        self.next_handle = 0x200;
        self.registered_messages = 0xC000;
        self.last_error = 0;
        // The leaves' state that goes with the program (WinSock's).
        dlls::registry::reset_for_process(self);
        self.ext.reset::<netcfg::watch::Watch>();
        self.tls_slots = vec![None; 64];
        self.crt = CrtGlobals::default();
        self.heap.reset();
        self.gdi = crate::win32::gdi::GdiState::default();
        self.files.clear();
        self.started = std::time::Instant::now();
        self.crt_tables = crate::win32::crt::CrtTables::default();
        self.fpu_result = None;
        self.global_atoms.clear();
        self.file_paths.clear();
        self.resource_sizes.clear();
        self.finds.clear();
        self.imalloc = 0;
        self.rot = 0;
        // Clipboard data outlives the process; its handles do not.
        self.clipboard.reset_process();
        self.clipboard_object = 0;
        self.eh_current.clear();
        self.dynamic_imports.clear();
        self.dynamic_resolved.clear();
        self.dynamic_index.clear();
        self.sync = sync::SyncState::default();
    }

    /// Milliseconds since the machine started (GetTickCount): one clock for
    /// every process, as on Windows (see `clock::boot`).
    pub fn ticks(&self) -> u64 {
        crate::win32::clock::uptime_ms()
    }

    /// A handle for a kernel object (an event, a mutex, a thread...): a
    /// multiple of 4, as Windows' are. Programs use the low two bits: an
    /// OVERLAPPED's hEvent with bit 0 set asks for no completion-port
    /// packet, and Qt's QLocalServer gave ConnectNamedPipe its event
    /// 0x20d, read as 0x20c with the bit set, so the event was never
    /// signalled and a second NotepadNext's connection was never seen
    /// (#35).
    pub fn alloc_kernel_handle(&mut self) -> u32 {
        self.next_handle = self.next_handle.wrapping_add(4) & !3;
        if self.next_handle < 0x200 {
            self.next_handle = 0x200;
        }
        self.next_handle
    }

    pub fn alloc_handle(&mut self) -> u32 {
        self.next_handle = self.next_handle.wrapping_add(1);
        if self.next_handle < 0x200 {
            self.next_handle = 0x200;
        }
        self.next_handle
    }

    /// Allocate guest heap memory. The name is historical: allocations are
    /// now freeable through [`GuestHeap::free`].
    pub fn bump_alloc(&mut self, size: u32) -> u32 {
        self.heap.alloc(size).unwrap_or(0)
    }
}

/// Export facts for a genuine PE module mapped into guest memory.
#[derive(Clone, Debug, Default)]
pub struct LoadedModule {
    pub name: String,
    pub image_base: u32,
    pub size: u32,
    pub exports_by_name: HashMap<String, u32>,
    pub exports_by_ordinal: HashMap<u16, u32>,
    /// Exports that forward to another DLL (`DLL.Name` or `DLL.#ordinal`).
    pub forwards_by_name: HashMap<String, String>,
    pub forwards_by_ordinal: HashMap<u16, String>,
    /// Where it was loaded from (`C:\\...`), for modules loaded at run time.
    pub path: Vec<u8>,
    /// Its entry point (DllMain), if any.
    pub entry: u32,
}

impl LoadedModule {
    pub fn from_image(name: String, image: &PeImage) -> Self {
        Self::at(name, image, image.image_base)
    }

    /// A module mapped at `base` (its preferred base unless relocated).
    pub fn at(name: String, image: &PeImage, base: u32) -> Self {
        let mut module = Self {
            name,
            image_base: base,
            size: image.size_of_image,
            entry: if image.entry_rva == 0 { 0 } else { base.wrapping_add(image.entry_rva) },
            ..Self::default()
        };
        let Some(exports) = &image.export_directory else {
            return module;
        };
        let ordinal_of = |index: usize| {
            exports
                .ordinal_base
                .checked_add(index as u32)
                .and_then(|value| u16::try_from(value).ok())
        };
        for (index, rva) in exports.addresses.iter().enumerate() {
            if *rva == 0 {
                continue;
            }
            let Some(ordinal) = ordinal_of(index) else {
                continue;
            };
            match exports.forwarders.get(&index) {
                Some(target) => {
                    module.forwards_by_ordinal.insert(ordinal, target.clone());
                }
                None => {
                    module.exports_by_ordinal.insert(ordinal, base.wrapping_add(*rva));
                }
            }
        }
        for (name, index) in &exports.names {
            let Some(rva) = exports.addresses.get(*index).filter(|rva| **rva != 0) else {
                continue;
            };
            match exports.forwarders.get(index) {
                Some(target) => {
                    module.forwards_by_name.insert(name.clone(), target.clone());
                }
                None => {
                    module.exports_by_name.insert(name.clone(), base.wrapping_add(*rva));
                }
            }
        }
        module
    }
}

/// Context shared by API handlers.
#[derive(Clone, Debug)]
pub struct ApiContext {
    pub image_base: u32,
    pub command_line_va: u32,
    /// Genuine modules available to `LoadLibraryA`/`GetProcAddress`: those
    /// mapped at start, then those loaded at run time.
    pub modules: Rc<RefCell<Vec<LoadedModule>>>,
    pub shared: Rc<RefCell<SharedState>>,
    /// Guest-callable addresses of Rust-backed USER32 window procedures,
    /// keyed by address (for direct dispatch) and by name.
    pub procs: Rc<HashMap<u32, String>>,
    pub builtin: Rc<HashMap<String, u32>>,
}

impl Default for ApiContext {
    fn default() -> Self {
        Self {
            image_base: 0,
            command_line_va: 0,
            modules: Rc::new(RefCell::new(Vec::new())),
            shared: Rc::new(RefCell::new(SharedState::default())),
            procs: Rc::new(HashMap::new()),
            builtin: Rc::new(HashMap::new()),
        }
    }
}

impl ApiContext {
    /// Address of a built-in window procedure such as `DefWindowProcA`.
    pub fn builtin_proc(&self, name: &str) -> u32 {
        self.builtin.get(name).copied().unwrap_or(0)
    }

    /// The Win32 side of a new process whose image the kernel loaded with
    /// [`entry_points`].
    pub fn for_image(image: &Image, shared: Rc<RefCell<SharedState>>) -> Self {
        let procs: HashMap<u32, String> = image
            .iat
            .entries
            .iter()
            .filter(|entry| entry.dll.eq_ignore_ascii_case("user32.dll"))
            .filter_map(|entry| {
                let name = entry.name.as_str()?;
                (name.starts_with("Def") || name.starts_with("OTW_"))
                    .then(|| (entry.thunk_va, name.to_owned()))
            })
            .collect();
        let mut builtin = HashMap::new();
        for (dll, name) in entry_points() {
            if dll != DYNAMIC_DLL {
                builtin.insert(name.clone(), image.entry_point(&dll, &name).unwrap_or(0));
            }
        }
        for module in &image.modules {
            let start = module.image.image_base & !0xFFF;
            let end = (module.image.image_base + module.memory.len() as u32 + 0xFFF) & !0xFFF;
            shared.borrow_mut().heap.reserve(start, end);
        }
        shared.borrow_mut().x64 = image.main().is64;
        shared.borrow_mut().command_line = image.command_line.clone();
        shared.borrow_mut().arm64 = image.main().is_arm64();
        shared.borrow_mut().large_address_aware = !image.main().is64 && image.main().large_address_aware();
        shared.borrow_mut().needs_nt = !image.main().is64 && unicode::needs_nt(image.main());
        shared.borrow_mut().supported_os = image.main().supported_os().into_iter().max();
        shared.borrow_mut().uxtheme.themed = crate::kernel::resources::manifest(image.main()).is_some_and(|text| uxtheme::manifest_uses_common_controls_6(&text));
        {
            // UAC virtualization: an old 32-bit program, unelevated, that
            // does not say what it needs (no requestedExecutionLevel).
            let mut state = shared.borrow_mut();
            let token = &mut state.token;
            token.virtualized = !image.main().is64 && !token.elevated && !token.is_legacy() && !image.main().requests_execution_level();
        }
        if image.main().is64 {
            shared.borrow_mut().heap.add_range(crate::kernel::memory::HEAP64_EXTRA_BASE, crate::kernel::memory::HEAP64_EXTRA_SIZE);
        }
        // MSVCRT's program path variables, for its start-up to fill in
        // once the path is known (`msvcrt64`).
        for entry in image.iat.entries.iter().filter(|e| e.slot_va != 0 && msvcrt::is_msvcrt(&e.dll)) {
            if let Some(name @ ("_pgmptr" | "_wpgmptr")) = entry.name.as_str() {
                if let Some(variable) = image.read_u32(entry.slot_va) {
                    builtin.insert(format!("__variable_{name}"), variable);
                }
            }
        }
        builtin.insert(
            "__dynamic_base".to_owned(),
            image.entry_point(DYNAMIC_DLL, "slot0").unwrap_or(0),
        );
        Self {
            image_base: image.main().image_base,
            command_line_va: image.command_line_va,
            modules: Rc::new(RefCell::new(
                image
                    .modules
                    .iter()
                    .map(|module| LoadedModule::from_image(module.name.clone(), &module.image))
                    .collect(),
            )),
            shared,
            procs: Rc::new(procs),
            builtin: Rc::new(builtin),
        }
    }

    /// Whether a call is a system service: a `syscall` of NTDLL's stubs
    /// (`nt::service_thunk`).
    /// Whether a call came through the thunk of a system service
    /// (`nt::SERVICE_DLL`).
    fn is_service(&self, dll: &str, name: &ImportName) -> bool {
        if dll != DYNAMIC_DLL {
            return false;
        }
        let Some(slot) = name.as_str().and_then(|n| n.strip_prefix("slot")).and_then(|n| n.parse::<usize>().ok()) else {
            return false;
        };
        self.shared.borrow().dynamic_imports.get(slot).is_some_and(|(dll, _)| dll == nt::SERVICE_DLL)
    }

    /// The function behind a call: `GetProcAddress` results for Rust-backed
    /// DLLs are handed out as numbered dynamic thunks. Nothing is copied
    /// (#394: the slot's DLL and function name were, twice per call: for
    /// its argument count, then for the call).
    fn resolve<'a>(&self, dll: &'a str, name: &'a ImportName) -> Option<Resolved<'a>> {
        if dll != DYNAMIC_DLL {
            return Some(Resolved::Direct(dll, name));
        }
        let slot = name.as_str()?.strip_prefix("slot")?.parse::<usize>().ok()?;
        self.shared.borrow().dynamic_resolved.get(slot).cloned().map(Resolved::Dynamic)
    }
}

/// A call's DLL and function after `ApiContext::resolve`.
enum Resolved<'a> {
    /// As the call named them.
    Direct(&'a str, &'a ImportName),
    /// A dynamic thunk's (`GetProcAddress`).
    Dynamic(std::rc::Rc<(String, ImportName)>),
}

impl Resolved<'_> {
    fn dll(&self) -> &str {
        match self {
            Resolved::Direct(dll, _) => dll,
            Resolved::Dynamic(target) => &target.0,
        }
    }

    fn name(&self) -> &ImportName {
        match self {
            Resolved::Direct(_, name) => name,
            Resolved::Dynamic(target) => &target.1,
        }
    }
}

/// A dynamic thunk's target as `ApiContext::resolve` hands it out: a
/// system service is NTDLL's function (see `is_service`), `#n` an
/// ordinal.
pub(crate) fn dynamic_target(dll: &str, name: &str) -> std::rc::Rc<(String, ImportName)> {
    let dll = if dll == nt::SERVICE_DLL { "ntdll.dll".to_string() } else { dll.to_string() };
    let import = match name.strip_prefix('#').and_then(|n| n.parse::<u16>().ok()) {
        Some(ordinal) => ImportName::Ordinal(ordinal),
        None => ImportName::ByName(name.to_string()),
    };
    std::rc::Rc::new((dll, import))
}

/// Pseudo-DLL of the thunks handed out by `GetProcAddress`.
const DYNAMIC_DLL: &str = "OTW_DYNAMIC";

/// Guest-callable entry points Win32 needs besides imports: built-in window
/// procedures, COM methods, and `GetProcAddress` slots.
/// How long raw input waited in programs' queues: count, total and
/// longest microseconds since the last `input_delay_take`.
static INPUT_DELAY: [std::sync::atomic::AtomicU64; 3] = [const { std::sync::atomic::AtomicU64::new(0) }; 3];

impl GuiState {
    /// Give the program an input event (the desktop, the window system).
    pub fn push_input(&mut self, event: RawInput) {
        if self.input.is_empty() {
            self.input_since = Some(std::time::Instant::now());
        }
        self.input.push_back(event);
    }

    /// The next input event, noting how long the queue waited for it.
    pub fn pop_input(&mut self) -> Option<RawInput> {
        let event = self.input.pop_front()?;
        if let Some(since) = self.input_since.take() {
            use std::sync::atomic::Ordering::Relaxed;
            let us = since.elapsed().as_micros() as u64;
            INPUT_DELAY[0].fetch_add(1, Relaxed);
            INPUT_DELAY[1].fetch_add(us, Relaxed);
            INPUT_DELAY[2].fetch_max(us, Relaxed);
        }
        if !self.input.is_empty() {
            self.input_since = Some(std::time::Instant::now());
        }
        Some(event)
    }
}

/// How long raw input waited for programs since the last call: count,
/// total and longest microseconds.
pub fn input_delay_take() -> (u64, u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (INPUT_DELAY[0].swap(0, Relaxed), INPUT_DELAY[1].swap(0, Relaxed), INPUT_DELAY[2].swap(0, Relaxed))
}

pub fn entry_points() -> Vec<(String, String)> {
    let mut entries: Vec<(String, String)> = BUILTIN_PROCS
        .iter()
        .map(|name| ("USER32.dll".to_owned(), (*name).to_owned()))
        .collect();
    entries.extend(
        BUILTIN_COM
            .iter()
            .chain(shellfolder::METHODS)
            .chain(dragdrop::DATA_METHODS)
            .chain(dragdrop::HELPER_METHODS)
            .map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())),
    );
    // The leaves' COM methods (DirectWrite's, Direct3D 11's, sound's, the
    // shell's, OLE's objects', the Windows Runtime's, the Task
    // Scheduler's).
    dlls::registry::entry_points(&mut entries);
    entries.extend(nt6::objctx::methods().map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    entries.extend(nt6::typelib::METHODS.iter().map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    entries.extend(nt6::typeinfo::METHODS.iter().chain(nt6::typeinfo::STD_DISPATCH_METHODS).chain(nt6::typecomp::METHODS).map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
    entries.extend(xp_user::UIA_RESERVED_METHODS.iter().map(|name| ("UIAutomationCore.dll".to_owned(), (*name).to_owned())));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_ThreadStart".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_ServiceMainStart".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_WaveCallbacks".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_IpChangeCallbacks".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), netcfg::watch::THREAD.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), "OTW_CtrlRoutine".to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), workers::TIMER_THREAD.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), workers::POOL_CALL.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), workers::WAIT_THREAD.to_owned()));
    entries.push(("KERNEL32.dll".to_owned(), apc::APC_RETURN.to_owned()));
    // The Windows Runtime's metadata builder (RoGetParameterizedTypeInstanceIID).
    entries.extend(nt6::roiid::entry_names().into_iter().map(|name| ("KERNEL32.dll".to_owned(), name)));
    entries.extend(
        (0..kernel32::DYNAMIC_SLOTS).map(|slot| (DYNAMIC_DLL.to_owned(), format!("slot{slot}"))),
    );
    entries
}

/// A 32-bit thread's own last error, made the process's for a call while
/// other threads of the process run on CPUs of their own (#395): its
/// thread, to keep what the call leaves when it ends. Taking turns, the
/// threads keep theirs as they come off the CPU (`sync::run_ready_threads`);
/// a 64-bit thread keeps it in its TEB. With one last error for every
/// thread at once, a thread's ReadFile left ERROR_IO_PENDING and another's
/// call cleared it before the first asked GetLastError: 32-bit Firefox
/// read 0, took its IPC pipe for broken and closed it.
fn own_last_error(ctx: &ApiContext, memory: &dyn GuestMemory, x64: bool) -> Option<u32> {
    if x64 || !(memory.is_worker() || memory.others_running()) {
        return None;
    }
    let thread = memory.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.last_error = shared.sync.last_error_of(thread);
    Some(thread)
}

/// The subsystem's entry point (`SystemCalls::call`), before what is done
/// on the way out of a call.
impl ApiContext {
    fn call_subsystem(
        &self,
        memory: &mut dyn GuestMemory,
        dll: &str,
        name: &ImportName,
        args: &crate::kernel::syscall::Args,
        caller: u32,
    ) -> Option<ApiOutcome> {
        let (dll_in, name_in) = (dll, name);
        let resolved = self.resolve(dll, name)?;
        let (dll, name) = (resolved.dll(), resolved.name());
        // OLEAUT32's functions OTW has by name, imported by ordinal (#681).
        let name = ole::import_as_named(dll, name);
        // Its first call into USER or GDI makes the thread a GUI thread (#879).
        user::made_call(self, memory.current_thread(), dll, name);
        // A file call's disk work may run without the process's lock (`slow`).
        let _file_call = name.as_str().and_then(slow::file_call);
        // Now and then the process tells the others about itself (`procs`).
        procs::tick(self, memory);
        // What its sound has done since (buffers played, events due): the
        // leaves' polls.
        dlls::registry::poll(self, memory);
        self.shared.borrow_mut().current_thread = memory.current_thread();
        // What other processes asked of this one's memory.
        remote::serve(self, memory);
        // A system service (a `syscall` of a 64-bit NTDLL's stubs, a
        // 32-bit one's `call edx` through its service table): marked while
        // it runs, so that what it does is not handed to a sandbox's
        // interception again (#360: a 32-bit process's denied CreateFile
        // went back into the interception it came from, 48 levels deep).
        let _service = self.is_service(dll_in, name_in).then(|| ServiceMark::enter(self));
        if args.x64() {
            // Each thread has its own last error, in its TEB (where the
            // program's own GetLastError and SetLastError read and write
            // it, see native.rs).
            let thread = memory.current_thread();
            let teb = memory.current_tib();
            {
                let own = memory.read_u32(teb + native::TEB_LAST_ERROR).unwrap_or(0);
                let mut shared = self.shared.borrow_mut();
                shared.last_error = own;
                shared.sync.tebs.insert(thread, teb);
            }
            let outcome = match name.as_str().and_then(|text| sync::tls64(self, memory, teb, text, args)) {
                Some(outcome) => Some(outcome),
                None => x64::call(self, memory, &dll, &name, args, caller),
            };
            let error = self.shared.borrow().last_error;
            let _ = memory.write_u32(memory.current_tib() + native::TEB_LAST_ERROR, error);
            return outcome;
        }
        if let Some(text) = name.as_str().filter(|text| sandbox::wants(text)) {
            // What confines the process (`sandbox`).
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            if let Some(outcome) = sandbox::call(self, memory, &dll, text, &wide) {
                return Some(outcome);
            }
        }
        if let Some(outcome) = name.as_str().and_then(|text| console::call32(self, memory, text, args)) {
            return Some(outcome);
        }
        if msvcrt::is_msvcrt(&dll) {
            return msvcrt::call(self, memory, &name, args);
        }
        // The Universal C Runtime (ucrtbase, the api-ms-win-crt-* sets):
        // the 64-bit code, through the 32-bit convention (#153).
        if is_ucrt(api_set_host(dll).unwrap_or(dll)) {
            return ucrt::x86::call(self, memory, name.as_str()?, args);
        }
        // The leaves whose 32-bit calls run their 64-bit code: OpenGL, WGL
        // and GLU (floats and doubles on the stack), Direct3D 11 and DXGI
        // (#66) and DirectWrite (#207), whose COM methods pop their own
        // stack slots.
        if let Some(outcome) = dlls::registry::wide32_call(self, memory, &dll, &name, args) {
            return outcome;
        }
        // The processes running (toolhelp, PSAPI, NtQuerySystemInformation).
        if let Some(text) = name.as_str().filter(|text| procs::api::arg_count(text).is_some()) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            if let Some(outcome) = procs::api::call(self, memory, text, &wide) {
                return Some(outcome);
            }
        }
        if let Some(text) = name.as_str().filter(|text| NT_FOR_32_BIT.contains(text)) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            return nt::call(self, memory, text, &wide);
        }
        // The leaves whose 32-bit calls run the 64-bit code after the NT
        // functions: the Task Scheduler's objects (#73) and the Windows
        // Runtime (#133), each method popping its own stack slots.
        if let Some(outcome) = dlls::registry::late32_call(self, memory, &dll, &name, args) {
            return outcome;
        }
        if let Some(text) = name.as_str().filter(|text| NT6_FOR_32_BIT.contains(text) || dlls::registry::nt6_for_32_bit(text)) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            return nt6::call(self, memory, text, &wide);
        }
        if let Some(text) = name.as_str().filter(|text| IPC_FOR_32_BIT.contains(text) || ipc_for_32_bit(text, args)) {
            let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
            // A file another process passed on (a standard handle).
            ipc::adopt_files(self, &wide);
            if let Some(outcome) = ipc::call(self, memory, text, &wide) {
                return Some(outcome);
            }
            // This process's own handles (files, its own objects).
            match text {
                "SetHandleInformation" => return Some(ApiOutcome::new(1, 3)),
                "GetHandleInformation" => {
                    let _ = memory.write_u32(args[1], 0);
                    return Some(ApiOutcome::new(1, 2));
                }
                "PeekNamedPipe" => {
                    self.shared.borrow_mut().last_error = 6; // ERROR_INVALID_HANDLE
                    return Some(ApiOutcome::new(0, 6));
                }
                _ => {}
            }
        }
        // What only the 64-bit path's modules have: the same code, the
        // 32-bit stack (#166).
        if let Some(text) = name.as_str().filter(|text| x86::serves(&dll, text) && own_arg_count(&dll, &name).is_none()) {
            return x86::call(self, memory, &dll, text, args);
        }
        dispatch_forwarded(self, memory, &dll, &name, args, caller)
    }
}

/// Win32 is the environment subsystem of its processes.
impl SystemCalls for ApiContext {
    fn windows_version(&self) -> (u32, u32, u32) {
        let version = unicode::os_version(self);
        (version.major, version.minor, version.build)
    }

    fn interrupted(&self, memory: &mut dyn GuestMemory) -> Option<u32> {
        self.shared.borrow_mut().current_thread = memory.current_thread();
        // Another process ended this one while it ran its own code (#770).
        if let Some(code) = sync::ended_by_another(self) {
            return Some(code);
        }
        console::poll(self, memory)
    }

    fn slice_ended(&self, memory: &mut dyn GuestMemory) {
        // The thread was stopped in its own code, perhaps in a callback
        // made with the process's state in use: then it just goes on
        // (nobody else may get at that state; its next slice asks again).
        if self.shared.try_borrow_mut().is_err() || self.modules.try_borrow_mut().is_err() {
            return;
        }
        self.shared.borrow_mut().current_thread = memory.current_thread();
        sync::slice_ended(self, memory);
    }

    fn starting(&self, memory: &mut dyn GuestMemory) -> Option<u32> {
        // The PEB names the program's image (a broker reads it there).
        let teb = memory.current_tib();
        if memory.ptr_size() == 8 {
            if let Some(peb) = memory.read_u64(teb + 0x60).filter(|&p| p != 0 && p >> 32 == 0) {
                let _ = memory.write_u64(peb as u32 + 0x10, u64::from(self.image_base));
            }
        } else if let Some(peb) = memory.read_u32(teb + 0x30).filter(|&p| p != 0 && self.shared.borrow().needs_nt) {
            // ImageBaseAddress at 8 in a 32-bit NT program's PEB: Firefox's
            // launcher and sandbox broker read it in their child and check
            // `MZ` there (#194). (Win95's KERNEL32 does not look there.)
            let _ = memory.write_u32(peb + 8, self.image_base);
        }
        // NTDLL's exports and their stubs, before anything runs (they are
        // at the same places in every process, as Windows' are: a broker
        // reads its target's stubs at its own NTDLL's addresses).
        nt::ntdll_exports(self, memory);
        // The program's own imports from NTDLL, bound to those exports
        // (Firefox's launcher checks they lie in NTDLL's image, #208).
        nt::bind_ntdll_imports(self, memory);
        let pid = self.shared.borrow().pid;
        remote::open(pid);
        // Created suspended: it waits here to be resumed, doing what
        // others ask of its memory meanwhile.
        loop {
            let generation = kobj::generation();
            remote::serve(self, memory);
            if !spawn::suspended(pid) {
                break;
            }
            crate::kernel::lock::unlocked(|| kobj::wait_change(generation, std::time::Duration::from_millis(50)));
        }
        // Ended while it waited (TerminateProcess: a broker that could not
        // set it up): it does not run.
        kobj::exit_code(pid).filter(|_| kobj::terminated(pid))
    }

    fn exception_handlers(&self) -> crate::kernel::eh::Vectored {
        nt::exception_handlers(self)
    }

    fn unhandled_exception(&self, memory: &mut dyn GuestMemory, record: u64, context: u64) {
        werfault::report(self, memory, record, context);
    }

    fn service_thunk(&self, service: u32) -> Option<u64> {
        nt::service_thunk(self, service).map(u64::from)
    }

    fn thread_start(&self, memory: &mut dyn GuestMemory) -> Option<u64> {
        native::thread_start(self, memory).map(u64::from)
    }

    fn arg_count(&self, dll: &str, name: &ImportName) -> Option<usize> {
        let resolved = self.resolve(dll, name)?;
        arg_count(resolved.dll(), resolved.name())
    }

    fn call(
        &self,
        memory: &mut dyn GuestMemory,
        dll: &str,
        name: &ImportName,
        args: &crate::kernel::syscall::Args,
        caller: u32,
    ) -> Option<ApiOutcome> {
        let own = own_last_error(self, memory, args.x64());
        // The program's call: its A functions' paths are in the code page
        // (a call back into it from OTW's own call too, #706).
        let _code_page = crt::PathText::code_page(self, memory.current_thread());
        let outcome = self.call_subsystem(memory, dll, name, args, caller);
        // Another process ended this one meanwhile: it ends as the call
        // returns, as with ExitProcess, its program code run no more
        // (#770).
        if sync::end_if_ended_by_another(self, memory) {
            return outcome;
        }
        // An alertable wait that ended for calls has them made on its way
        // out (#314).
        if let Some(outcome) = &outcome {
            apc::deliver(self, memory, outcome);
        }
        if let Some(thread) = own {
            let mut shared = self.shared.borrow_mut();
            let error = shared.last_error;
            shared.sync.set_last_error_of(thread, error);
        }
        outcome
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> Option<usize> {
        let resolved = self.resolve(dll, name)?;
        x64::arg_count(self, resolved.dll(), resolved.name())
    }

    fn thread_suspended(&self, id: u32) -> bool {
        sync::thread_suspended(self, id)
    }

    fn process_id(&self) -> u32 {
        self.shared.borrow().pid
    }

    fn first_thread_id(&self) -> u32 {
        let pid = self.shared.borrow().pid;
        // Process 1 is every program the headless runner runs at the top,
        // and each has a first thread of its own (#594).
        let id = if pid == 1 { tid::first_thread_anew(pid) } else { tid::first_thread(pid) };
        self.shared.borrow_mut().main_thread = id;
        id
    }

    fn new_thread_id(&self, _local: u32) -> u32 {
        tid::new_thread(self.shared.borrow().pid)
    }

    fn missing(&self, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName) -> Option<u64> {
        if !stub_missing() {
            return None;
        }
        // (Named as the log names it: an API set as the DLL behind it.)
        let (dll, name) = match self.resolve(dll, name) {
            Some(resolved) => (resolved.dll().to_string(), resolved.name().display()),
            None => (dll.to_string(), name.display()),
        };
        Some(stubs::stub(self, memory, &dll, &name))
    }

    fn ended(&self) {
        stubs::ended(self);
        // Its thread handles go from the list read without its lock (#595).
        crate::kernel::terminate::forget_process(self.shared.borrow().pid);
    }

    fn thread_exited(&self, _memory: &mut dyn GuestMemory, id: u32, code: u32) {
        sync::thread_exited(self, id, code);
        ucrt::thread_exited(self, id);
    }

    fn first_thread_ended(&self, memory: &mut dyn GuestMemory, code: u32) -> u32 {
        sync::first_thread_ends(self, memory, code)
    }

    fn native_x64(&self, dll: &str, name: &ImportName) -> Option<crate::kernel::syscall::Native> {
        if self.shared.borrow().arm64 {
            return None;
        }
        let resolved = self.resolve(dll, name)?;
        let (dll, name) = (resolved.dll(), resolved.name());
        let text = name.as_str()?;
        if is_ucrt(api_set_host(dll).unwrap_or(dll)) {
            return ucrt::native_x64(text).map(|code| crate::kernel::syscall::Native { code, slow: ucrt::native_x64_slow(text) });
        }
        if msvcrt::is_msvcrt(&dll) {
            return msvcrt64::native_x64(text).map(|code| crate::kernel::syscall::Native { code, slow: ucrt::native_x64_slow(text) });
        }
        // KERNEL32's own, when the subsystem has the function (the slow
        // path is its system call).
        if native::is_kernel_dll(&dll) && x64::arg_count(self, &dll, &name).is_some() {
            return native::kernel_native(text);
        }
        None
    }

    fn native_placed(&self, native: crate::kernel::syscall::Native, at: u64) {
        native::placed_at(self, native, at);
    }

    fn native_x86(&self, dll: &str, name: &ImportName) -> Option<crate::kernel::syscall::Native> {
        let resolved = self.resolve(dll, name)?;
        let (dll, name) = (resolved.dll(), resolved.name());
        if is_ucrt(api_set_host(dll).unwrap_or(dll)) {
            return ucrt::x86::native(name.as_str()?);
        }
        match &*name {
            // An ordinal as GetProcAddress names it (`#17`).
            ImportName::Ordinal(ordinal) => native::x86_native(&dll, &format!("#{ordinal}")),
            ImportName::ByName(text) => native::x86_native(&dll, text),
        }
    }

    fn page_executable(&self, memory: &mut dyn GuestMemory, va: u64) -> Option<bool> {
        vmem::executable(self, memory, va)
    }

    fn describe(&self, dll: &str, name: &ImportName) -> String {
        match self.resolve(dll, name) {
            Some(resolved) => format!("{}!{}", resolved.dll(), resolved.name().display()),
            None => format!("{dll}!{}", name.display()),
        }
    }
}

/// The processors a program is told it has (GetSystemInfo, its affinity
/// masks, GetActiveProcessorCount, GetLogicalProcessorInformation...):
/// those its threads really run on at once, in one processor group (at
/// most 64; 32 for a 32-bit process, whose masks are 32 bits).
///
/// Never more than there are: software decides by it whether it may skip
/// what only several processors need. .NET's CoreCLR, told of one, gives
/// all threads one allocation context guarded by `inc [lock]` without a
/// `lock` prefix (its single-processor allocation helpers); run on eight
/// processors two threads took the same memory for two objects, and the
/// GC heap was corrupt (#468). Never fewer either, for the same reason.
pub fn processor_count(ctx: &ApiContext, wide: bool) -> u32 {
    ctx.shared.borrow().processors.clamp(1, if wide { 64 } else { 32 })
}

/// A mask of the first `count` processors (an affinity mask).
pub fn processor_mask(count: u32) -> u64 {
    if count >= 64 {
        u64::MAX
    } else {
        (1u64 << count) - 1
    }
}

/// The processors a new process is told of ([`SharedState::processors`]),
/// as the system that runs it sets it with [`set_machine_processors`]; 0:
/// not set, see [`default_processors`].
static MACHINE_PROCESSORS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The processors every new process is told of from now on (the
/// bare-metal kernel's, `thread_tasks::processors`), and that the
/// registry's `NUMBER_OF_PROCESSORS` gives.
pub fn set_machine_processors(processors: u32) {
    MACHINE_PROCESSORS.store(processors.max(1), core::sync::atomic::Ordering::Relaxed);
}

/// The processors a new process is told of: as set
/// ([`set_machine_processors`]), else [`default_processors`].
pub fn machine_processors() -> u32 {
    match MACHINE_PROCESSORS.load(core::sync::atomic::Ordering::Relaxed) {
        0 => default_processors(),
        set => set,
    }
}

/// Without a system that says otherwise: under the headless runner (std),
/// [`runner_processors`] for `OTW_PARALLEL_THREADS` and the host's CPUs;
/// one otherwise (the bare-metal kernel sets its own).
fn default_processors() -> u32 {
    #[cfg(feature = "std")]
    {
        static CPUS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
        let mut cpus = CPUS.load(core::sync::atomic::Ordering::Relaxed);
        if cpus == 0 {
            cpus = crate::platform::load::cpu_count();
            CPUS.store(cpus, core::sync::atomic::Ordering::Relaxed);
        }
        runner_processors(std::env::var("OTW_PARALLEL_THREADS").ok().as_deref(), cpus)
    }
    #[cfg(not(feature = "std"))]
    1
}

/// The most processors the headless runner tells a program of.
///
/// Each guest thread there is a host thread running a CPU emulator of its
/// own, with its own translation cache (the same decoder code translated
/// once per thread), and the build hosts that run it share their CPUs
/// between several jobs. A program's pools grow with the count (VLC's
/// H.264 decoder makes a frame thread per processor and one more, six at
/// most, #435: with six it shows 178 of a 1080p clip's 180 pictures, with
/// one 2).
pub const RUNNER_MOST_PROCESSORS: u32 = 8;

/// The processors a program under the headless runner is told of:
/// `setting` is `OTW_PARALLEL_THREADS`, `cpus` the host's. With it on
/// (not "0"), each guest thread runs on a host thread of its own, at the
/// same time as the others: the host's processors, at most
/// [`RUNNER_MOST_PROCESSORS`]. Off, the threads take turns on one host
/// thread: one. A program sizes its thread pools by it (VLC's decoder
/// makes one frame thread per processor, #435), and must never be told of
/// fewer than run its threads (CoreCLR's single-processor allocation, #468).
pub fn runner_processors(setting: Option<&str>, cpus: usize) -> u32 {
    if setting.is_some_and(|v| v != "0") {
        (cpus.max(1) as u32).min(RUNNER_MOST_PROCESSORS)
    } else {
        1
    }
}

/// The size of a pointer in the process: 8 in a 64-bit one.
pub fn ptr_size(ctx: &ApiContext) -> u32 {
    if ctx.shared.borrow().x64 { 8 } else { 4 }
}

/// Point the COM interface pointer at `slot` at a new vtable of the
/// subsystem's `names` methods: pointer-sized slot and entries (8 bytes in
/// a 64-bit process).
pub fn set_vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, slot: u32, names: &[&str]) {
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    let _ = memory.write_ptr(slot, u64::from(table));
}

/// Imports Win32 implements itself even when a genuine DLL is mapped.
pub struct Win32Imports;

impl ImportPolicy for Win32Imports {
    fn prefers_subsystem(&self, dll: &str, name: &ImportName) -> bool {
        prefer_rust_handler(dll, name)
    }

    fn data_import(&self, dll: &str, name: &ImportName) -> Option<crate::kernel::syscall::DataImport> {
        msvcrt::is_msvcrt(dll).then(|| msvcrt::data_import(name.as_str()?)).flatten()
    }

    /// The command line's narrow form: the ANSI code page's, a best fit or
    /// '?' for what it lacks, as GetCommandLineA gives it on Windows (#726,
    /// #707).
    fn narrow(&self, text: &str) -> Vec<u8> {
        unicode::string_to_cp(text)
    }
}

/// The process's command line whole (UTF-16 on Windows, GetCommandLineW's):
/// as it was started with, or, without one (code run without an image),
/// the code page's form at `command_line_va` (#726).
pub fn command_line_text(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> String {
    let whole = ctx.shared.borrow().command_line.clone();
    if !whole.is_empty() || ctx.command_line_va == 0 {
        return whole;
    }
    unicode::ansi_to_string(&read_cstr(memory, ctx.command_line_va))
}

/// [`command_line_text`] in UTF-16.
pub fn command_line_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    command_line_text(ctx, memory).encode_utf16().collect()
}

/// Rust-backed window procedures that get guest-callable thunk addresses.
pub const BUILTIN_PROCS: &[&str] = &[
    "DefWindowProcA",
    "OTW_ConsoleProc",
    "DefDlgProcA",
    "OTW_ButtonProc",
    "OTW_EditProc",
    "OTW_RichEditProc",
    "OTW_StaticProc",
    "OTW_ListBoxProc",
    "OTW_ComboBoxProc",
    "OTW_ScrollBarProc",
    "OTW_MDIClientProc",
    "OTW_MenuProc",
    "OTW_ColorPanelProc",
    "OTW_PropSheetProc",
    "OTW_TabProc",
    "OTW_ListViewProc",
    "OTW_ComboBoxExProc",
    "OTW_ProgressProc",
    "OTW_TreeViewProc",
    "OTW_TooltipProc",
    "OTW_RebarProc",
    "OTW_SubclassProc",
    "OTW_ToolbarProc",
    "OTW_StatusProc",
    // COMCTL32's header control (#534) and a list view's label edit (#532).
    "OTW_HeaderProc",
    "OTW_LabelEditProc",
    // The date and time picker and its month calendar (#626).
    "OTW_DateTimeProc",
    "OTW_MonthCalProc",
    // The up-down control and its buddy's subclass (#635).
    "OTW_UpDownProc",
    "OTW_UpDownBuddyProc",
    // The trackbar (#916).
    "OTW_TrackbarProc",
    // The SysLink control (#960).
    "OTW_SysLinkProc",
    // A tooltip's subclass of its tools' windows (TTF_SUBCLASS, #729).
    "OTW_TooltipSubclassProc",
    // OLE's clipboard window (#669).
    "OTW_OleClipboardProc",
    // COMCTL32's task dialog (#887).
    "OTW_TaskDialogProc",
];

/// Rust-backed COM methods (stdcall, `this` first) exposed through vtables.
pub const BUILTIN_COM: &[&str] = &[
    "IMalloc_QueryInterface",
    "IMalloc_AddRef",
    "IMalloc_Release",
    "IMalloc_Alloc",
    "IMalloc_Realloc",
    "IMalloc_Free",
    "IMalloc_GetSize",
    "IMalloc_DidAlloc",
    "IMalloc_HeapMinimize",
    // IMoniker (file moniker): IUnknown, IPersist, IPersistStream, IMoniker.
    "Moniker_QueryInterface",
    "Moniker_AddRef",
    "Moniker_Release",
    "Moniker_GetClassID",
    "Moniker_IsDirty",
    "Moniker_Load",
    "Moniker_Save",
    "Moniker_GetSizeMax",
    "Moniker_BindToObject",
    "Moniker_BindToStorage",
    "Moniker_Reduce",
    "Moniker_ComposeWith",
    "Moniker_Enum",
    "Moniker_IsEqual",
    "Moniker_Hash",
    "Moniker_IsRunning",
    "Moniker_GetTimeOfLastChange",
    "Moniker_Inverse",
    "Moniker_CommonPrefixWith",
    "Moniker_RelativePathTo",
    "Moniker_GetDisplayName",
    "Moniker_ParseDisplayName",
    "Moniker_IsSystemMoniker",
    // IRunningObjectTable.
    "Rot_QueryInterface",
    "Rot_AddRef",
    "Rot_Release",
    "Rot_Register",
    "Rot_Revoke",
    "Rot_IsRunning",
    "Rot_GetObject",
    "Rot_NoteChangeTime",
    "Rot_GetTimeOfLastChange",
    "Rot_EnumRunning",
    // IDataObject over the clipboard.
    "DataObj_QueryInterface",
    "DataObj_AddRef",
    "DataObj_Release",
    "DataObj_GetData",
    "DataObj_GetDataHere",
    "DataObj_QueryGetData",
    "DataObj_GetCanonicalFormatEtc",
    "DataObj_SetData",
    "DataObj_EnumFormatEtc",
    "DataObj_DAdvise",
    "DataObj_DUnadvise",
    "DataObj_EnumDAdvise",
    // IEnumFORMATETC.
    "EnumFmt_QueryInterface",
    "EnumFmt_AddRef",
    "EnumFmt_Release",
    "EnumFmt_Next",
    "EnumFmt_Skip",
    "EnumFmt_Reset",
    "EnumFmt_Clone",
    // IOleAdviseHolder (CreateOleAdviseHolder).
    "OleAdv_QueryInterface",
    "OleAdv_AddRef",
    "OleAdv_Release",
    "OleAdv_Advise",
    "OleAdv_Unadvise",
    "OleAdv_EnumAdvise",
    "OleAdv_SendOnRename",
    "OleAdv_SendOnSave",
    "OleAdv_SendOnClose",
    // IDataAdviseHolder (CreateDataAdviseHolder).
    "DataAdv_QueryInterface",
    "DataAdv_AddRef",
    "DataAdv_Release",
    "DataAdv_Advise",
    "DataAdv_Unadvise",
    "DataAdv_EnumAdvise",
    "DataAdv_SendOnDataChange",
];

/// Number of stack arguments an API reads. For `wsprintfA` this is a fixed
/// upper bound; the handler pops zero words because it is cdecl.
/// A DLL's name in lower case, on the stack up to `AsciiLower::INLINE`
/// bytes (the heap past that). The dispatch of every system call looks a
/// DLL's name up several times, and a `to_ascii_lowercase` each time was
/// a heap allocation, one call of the kernel heap's lock, per lookup
/// (#390).
pub struct AsciiLower {
    inline: [u8; AsciiLower::INLINE],
    len: usize,
    heap: Option<String>,
}

impl AsciiLower {
    pub const INLINE: usize = 64;

    pub fn new(text: &str) -> Self {
        let mut lower = AsciiLower { inline: [0; Self::INLINE], len: text.len(), heap: None };
        if text.len() <= Self::INLINE {
            for (to, from) in lower.inline.iter_mut().zip(text.bytes()) {
                *to = from.to_ascii_lowercase();
            }
        } else {
            lower.heap = Some(text.to_ascii_lowercase());
        }
        lower
    }

    pub fn as_str(&self) -> &str {
        match &self.heap {
            Some(text) => text,
            // ASCII letters lowered in valid UTF-8 stay valid UTF-8.
            None => core::str::from_utf8(&self.inline[..self.len]).unwrap_or(""),
        }
    }
}

impl core::ops::Deref for AsciiLower {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

/// The DLL behind a Windows 7+ API set name (`api-ms-win-core-*`,
/// `ext-ms-win-*`): KERNEL32 for the core, ADVAPI32 for security and the
/// registry, the universal C runtime for `api-ms-win-crt-*`.
pub fn is_ucrt(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("ucrtbase.dll") || dll.eq_ignore_ascii_case("ucrtbase")
}

pub fn api_set_host(dll: &str) -> Option<&'static str> {
    let lower = AsciiLower::new(dll);
    // DLLs of later Windows whose functions Windows 95 kept elsewhere.
    match lower.as_str() {
        "combase.dll" | "combase" => return Some("OLE32.dll"),
        "kernelbase.dll" | "kernelbase" => return Some("KERNEL32.dll"),
        "ucrtbase.dll" | "ucrtbase" | "msvcp_win.dll" => return Some("ucrtbase.dll"),
        _ => {}
    }
    if !(lower.starts_with("api-ms-win-") || lower.starts_with("ext-ms-win-")) {
        return None;
    }
    let set = &lower[11..];
    if let Some(rest) = set.strip_prefix("downlevel-") {
        let dll = rest.split('-').next().unwrap_or("");
        return Some(match dll {
            "shell32" => "SHELL32.dll",
            "shlwapi" => "SHLWAPI.dll",
            "advapi32" => "ADVAPI32.dll",
            "user32" => "USER32.dll",
            "ole32" => "OLE32.dll",
            "version" => "VERSION.dll",
            _ => "KERNEL32.dll",
        });
    }
    Some(if set.starts_with("crt-") {
        "ucrtbase.dll"
    } else if set.starts_with("security-")
        || set.starts_with("eventing-")
        || set.starts_with("service-")
        || set.starts_with("core-registry-")
    {
        "ADVAPI32.dll"
    } else if set.starts_with("core-version-") {
        "VERSION.dll"
    } else if set.starts_with("core-com-") {
        "OLE32.dll"
    } else if set.starts_with("shcore-") || set.starts_with("shell-") {
        "SHELL32.dll"
    } else if set.starts_with("ntuser-") || set.starts_with("rtcore-ntuser") {
        "USER32.dll"
    } else if set.starts_with("gdi-") {
        "GDI32.dll"
    } else {
        "KERNEL32.dll"
    })
}

/// Functions of the NT layer (`nt`, written for 64-bit programs) that
/// 32-bit programs call too: their arguments are all one slot wide.
/// (Answered before the 32-bit handlers; whatever else `nt`, `nt6` and
/// `ipc` have, and no 32-bit handler does, comes through `x86` last.)
const NT_FOR_32_BIT: &[&str] = &[
    // Waitable timers (with completion routines, `apc`).
    "CreateWaitableTimerW", "CreateWaitableTimerA", "SetWaitableTimer", "CancelWaitableTimer",
    "OpenWaitableTimerW", "OpenWaitableTimerA",
    // .NET's thread pool asks it of its workers.
    "GetThreadIOPendingFlag",
    "GetFileInformationByHandle", "CreateHardLinkW", "GlobalMemoryStatusEx", "IsWow64Process", "HeapSetInformation",
    "CommandLineToArgvW", "InterlockedFlushSList", "InitializeAcl", "SetSecurityDescriptorOwner",
    "SetSecurityDescriptorGroup", "GetUserPreferredUILanguages", "GetThreadPreferredUILanguages",
    "GetUserDefaultPreferredUILanguages", "LCIDToLocaleName", "LocaleNameToLCID",
    "SHGetPropertyStoreFromParsingName", "SHStrDupW", "SHStrDupA",
    // Another process's memory (`remote`; misc's Win95-era answer, "no
    // other process", failed it with ERROR_NO_MORE_FILES): 32-bit
    // Firefox's broker reads its child's PEB and headers (#194).
    "ReadProcessMemory",
    // Their DBG_PRINTEXCEPTION_C for the vectored handlers (#263).
    "OutputDebugStringA", "OutputDebugStringW",
];

/// NT 6 functions (`nt6`) for 32-bit programs too.
const NT6_FOR_32_BIT: &[&str] = &[
    "GetVolumePathNameW", "CoInitializeSecurity", "IsValidLocaleName",
    // URLMON's feature controls (the WebBrowser control's host sets them).
    "CoInternetSetFeatureEnabled", "CoInternetIsFeatureEnabled",
    // Windows 8 and 10 functions programs look up at start (#108, #116):
    // packaged apps, API sets, DEP (SetProcessDEPPolicy is for 32-bit
    // processes only), CET, the interrupt clock, memory, the stack,
    // process information; pointer input, window arrangement, input
    // scopes, the graphics kernel's statistics, the MTA's usage; dumps.
    // Where threads start (its x86 code, `native`, #133) and WinRT
    // activation (`winrt`'s objects in the process's pointer size).
    "BaseThreadInitThunk", "DllGetActivationFactory",
    "GetCurrentPackageId", "GetCurrentPackageFamilyName", "GetCurrentPackagePath", "GetCurrentPackageInfo",
    "ApiSetQueryApiSetPresence", "ApiSetQueryApiSetPresenceEx", "IsApiSetImplemented",
    "SetProcessDEPPolicy", "GetProcessDEPPolicy", "GetSystemDEPPolicy", "IsUserCetAvailableInEnvironment",
    "QueryInterruptTime", "QueryInterruptTimePrecise", "PrefetchVirtualMemory", "VirtualAlloc2",
    "GetCurrentThreadStackLimits", "SetProcessInformation", "GetProcessInformation",
    "GetPointerInfo", "GetPointerPenInfo", "GetPointerTouchInfo", "GetPointerType", "IsWindowArranged",
    "SetInputScope", "SetInputScopes", "D3DKMTQueryStatistics", "CoIncrementMTAUsage", "CoDecrementMTAUsage",
    "MiniDumpWriteDump",
];

/// Shared memory between processes (`ipc`: named sections in the paging
/// file) for 32-bit programs too: 7-Zip's File Manager hands 7zG.exe the
/// files to compress that way. `ipc` answers for its own sections and
/// handles; the rest goes on as before.
const IPC_FOR_32_BIT: &[&str] = &["CreateFileMappingW", "OpenFileMappingW", "MapViewOfFile", "MapViewOfFileEx", "UnmapViewOfFile", "CloseHandle", "DuplicateHandle", "OpenProcess", "GetProcessId", "CreateFileW"];

/// Anonymous pipes, process handles and handles other processes passed
/// on, for 32-bit programs too (a program reading the output of one it
/// started, through a pipe that program has as its standard output).
const PIPES_FOR_32_BIT: &[&str] = &[
    "CreatePipe", "PeekNamedPipe", "GetHandleInformation", "SetHandleInformation", "TerminateProcess",
    // Named pipes (WiX's Burn talks to its elevated copy through them).
    "CreateNamedPipeW", "CreateNamedPipeA", "ConnectNamedPipe", "DisconnectNamedPipe", "SetNamedPipeHandleState",
    "WaitNamedPipeW", "WaitNamedPipeA", "GetNamedPipeInfo", "GetProcessId",
];
/// The same that take a handle first: `ipc` answers only for its own
/// (numbered from `kobj::FIRST_HANDLE`), the rest goes on as before.
const HANDLES_FOR_32_BIT: &[&str] = &["ReadFile", "WriteFile", "GetFileType"];

/// Whether a 32-bit program's call goes to `ipc` (see `PIPES_FOR_32_BIT`).
fn ipc_for_32_bit(name: &str, args: &[u32]) -> bool {
    PIPES_FOR_32_BIT.contains(&name) || (HANDLES_FOR_32_BIT.contains(&name) && args.first().is_some_and(|&h| h >= kobj::FIRST_HANDLE && h < kobj::FIRST_HANDLE + 0x100_0000))
}

/// A 32-bit import's stack slots: its own 32-bit handlers', else the
/// functions written for the 64-bit path (`x86`, #166).
pub fn arg_count(dll: &str, name: &ImportName) -> Option<usize> {
    // OLEAUT32's functions OTW has by name, imported by ordinal (#681).
    let name = ole::import_as_named(dll, name);
    own_arg_count(dll, name).or_else(|| name.as_str().and_then(|text| x86::arg_count(dll, text)))
}

/// [`arg_count`] of the 32-bit handlers alone.
fn own_arg_count(dll: &str, name: &ImportName) -> Option<usize> {
    // The leaves whose 32-bit calls run their 64-bit code (OpenGL,
    // Direct3D 11, DirectWrite).
    if let Some(count) = dlls::registry::wide32_arg_count(dll, name) {
        return count;
    }
    if let Some(count) = name.as_str().and_then(sandbox::arg_count) {
        return Some(count);
    }
    if let Some(count) = name.as_str().and_then(console::arg_count) {
        return Some(count);
    }
    if let Some(count) = name.as_str().and_then(procs::api::arg_count) {
        return Some(count);
    }
    if msvcrt::is_msvcrt(dll) {
        return msvcrt::arg_count(name.as_str()?);
    }
    // MSCOREE's `_CorExeMain`, which a 32-bit .NET program's entry stub
    // jumps to (#444).
    if mscoree::is_mscoree(dll) {
        return mscoree::arg_count(name);
    }
    if let Some(text) = name.as_str().filter(|text| NT_FOR_32_BIT.contains(text)) {
        return nt::arg_count(text);
    }
    // The leaves after the NT functions (the Task Scheduler, the Windows
    // Runtime).
    if let Some(count) = dlls::registry::late32_arg_count(dll, name) {
        return count;
    }
    if let Some(text) = name.as_str().filter(|text| NT6_FOR_32_BIT.contains(text) || dlls::registry::nt6_for_32_bit(text)) {
        return nt6::arg_count(text);
    }
    if let Some(text) = name.as_str().filter(|&text| text == "OpenFileMappingW" || PIPES_FOR_32_BIT.contains(&text)) {
        return ipc::arg_count(text);
    }
    let dll = api_set_host(dll).unwrap_or(dll);
    if is_ucrt(dll) {
        return ucrt::x86::arg_count(name.as_str()?);
    }
    if let Some(count) = name.as_str().and_then(clock::api::arg_count) {
        return Some(count);
    }
    if let ImportName::Ordinal(ordinal) = name {
        // The leaves' DLLs' ordinals (WinSock's, COMCTL32's, CABINET's,
        // MSI's): each keyed by its own DLL's name.
        if let Some(count) = dlls::registry::ordinal_arg_count(dll, *ordinal) {
            return count;
        }
        if let Some(named) = modern::comctl32_ordinal(*ordinal).filter(|_| dll.eq_ignore_ascii_case("comctl32.dll")) {
            return modern::arg_count(named);
        }
        if let Some(named) = modern::shlwapi_ordinal(*ordinal).filter(|_| dll.eq_ignore_ascii_case("shlwapi.dll")) {
            return modern::arg_count(named);
        }
        if let Some(named) = uxtheme::ordinal_name(dll, *ordinal) {
            return uxtheme::ordinal_arg_count(named);
        }
        if let Some(named) = shell::ordinal_name(dll, *ordinal) {
            return shell::arg_count(named);
        }
        if dll.eq_ignore_ascii_case("shell32.dll") && *ordinal == 680 {
            return Some(0);
        }
        // Windows 95 KERNEL32 ordinal 18 is the private, ordinal-only
        // GetProcessDword(process, index) export.
        if dll.eq_ignore_ascii_case("kernel32.dll") && *ordinal == 18 {
            return Some(2);
        }
        // Ordinal 17: CommonUnimpStub, register-based; its machine code
        // (`native::x86_native`) calls on with one argument, the stub's code.
        if dll.eq_ignore_ascii_case("kernel32.dll") && *ordinal == 17 {
            return Some(1);
        }
        // Ordinals 1-9: VxDCall0..VxDCall8 (service and 0-8 arguments).
        if dll.eq_ignore_ascii_case("kernel32.dll") && (1..=9).contains(ordinal) {
            return Some(*ordinal as usize);
        }
        if let Some(count) = crate::win32::ole::arg_count(dll, name) {
            return Some(count);
        }
        return mfc::arg_count(dll, *ordinal);
    }
    if let Some(count) = crate::win32::ole::arg_count(dll, name) {
        return Some(count);
    }
    let name = match name {
        ImportName::ByName(name) => name.as_str(),
        ImportName::Ordinal(_) => unreachable!(),
    };
    if let Some(count) = power::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = sync::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = security::api::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = services::api::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = netcfg::doh::netsh::arg_count(name) {
        return Some(count);
    }
    if let Some(count) = dlls::registry::arg_count32(dll, name) {
        return count;
    }
    if dll.eq_ignore_ascii_case("advapi32.dll") {
        if let Some(count) = registry::arg_count(name) {
            return Some(count);
        }
    }
    if dll.eq_ignore_ascii_case("rpcrt4.dll") {
        return rpcrt4::arg_count(name);
    }
    if dll.eq_ignore_ascii_case(jobs::DLL) {
        return jobs::arg_count(name);
    }
    if dll.eq_ignore_ascii_case(ktm::DLL) {
        return ktm::arg_count(name);
    }
    if dll.eq_ignore_ascii_case("version.dll") || version::kernel32_own(dll, name) {
        if let Some(count) = version::arg_count(name) {
            return Some(count);
        }
    }
    if dll.eq_ignore_ascii_case("shell32.dll") {
        if let Some(count) = shell::arg_count(name) {
            return Some(count);
        }
    }
    if dll.eq_ignore_ascii_case("gdi32.dll") {
        if let Some(count) = ttfont::arg_count(name).or_else(|| gdipath::arg_count(name)) {
            return Some(count);
        }
    }
    // The leaves' functions by name from any DLL (the common controls').
    if let Some(count) = dlls::registry::named32_arg_count(dll, name)
        .flatten()
        .or_else(|| kbdapi::arg_count(name))
        .or_else(|| xp_user::arg_count(name))
        .or_else(|| profile::arg_count(name))
        .or_else(|| unicode::arg_count(dll, name))
        .or_else(|| xp::arg_count(name))
        .or_else(|| misc::arg_count(name))
        .or_else(|| uxtheme::arg_count(name))
        .or_else(|| modern::arg_count(name))
    {
        return Some(count);
    }
    // The leaves' DLLs served last (WinSock's).
    if let Some(count) = dlls::registry::fallback32_arg_count(dll, name) {
        count
    } else if dll.eq_ignore_ascii_case("msvcrt20.dll") {
        msvcrt20::arg_count(name)
    } else if dll.eq_ignore_ascii_case("kernel32.dll") {
        kernel32_base::arg_count(name)
    } else if dll.eq_ignore_ascii_case("user32.dll") {
        crate::win32::user::arg_count(name)
    } else if dll.eq_ignore_ascii_case("gdi32.dll") {
        // (Metafiles' functions are their modules' own.)
        crate::win32::gdi::arg_count(name).or_else(|| wmf::arg_count(name)).or_else(|| emfdc::arg_count(name))
    } else if dll.eq_ignore_ascii_case("shell32.dll") {
        shell32::arg_count(name)
    } else if dll.eq_ignore_ascii_case("shlwapi.dll") {
        shlwapi::arg_count(name)
    } else if dll.eq_ignore_ascii_case("comdlg32.dll") {
        comdlg32::arg_count(name)
    } else {
        None
    }
}

/// Whether an API has an implementation, without calling it.
pub fn has_implementation(dll: &str, name: &ImportName) -> bool {
    arg_count(dll, name).is_some()
        || name.as_str().is_some_and(|text| {
            nt::arg_count(text).is_some()
                || nt6::arg_count(text).is_some()
                || ipc::arg_count(text).is_some()
                || seh64::arg_count(text).is_some()
                || x64::x64_only(text).is_some()
                // 64-bit functions served under their 32-bit names
                // (SetWindowLongPtrW by SetWindowLongW, #768).
                || x64::aliased(text).is_some_and(|served| has_implementation(dll, &ImportName::named(served)))
                || (mscoree::is_mscoree(dll) && mscoree::arg_count(name).is_some())
                || (msvcrt::is_msvcrt(dll) && (msvcrt64::arg_count(text).is_some() || msvcrt::data_import(text).is_some()))
        })
}

pub use crate::kernel::stub_missing;

/// DLLs that must keep Rust handlers even when a genuine copy is next to the
/// guest. Genuine Winsock files are useful as artifacts, but mapping them would
/// bypass the host-backed Rust socket layer. The same applies to the CRT: real
/// MSVCRT20 code is not ready to run in the guest yet.
pub fn is_rust_backed_dll(name: &str) -> bool {
    name.eq_ignore_ascii_case("wsock32.dll")
        || name.eq_ignore_ascii_case("winsock.dll")
        || name.eq_ignore_ascii_case("msvcrt20.dll")
}

/// APIs whose genuine Win95 implementations jump through KERNEL32's 16-bit
/// thunk generator. That path requires the real 16-bit kernel and VxD services,
/// so these APIs stay Rust-backed even when genuine KERNEL32 is mapped.
pub fn prefer_rust_handler(dll: &str, name: &ImportName) -> bool {
    if dll.eq_ignore_ascii_case("kernel32.dll") && matches!(name, ImportName::Ordinal(18)) {
        return true;
    }
    let ImportName::ByName(name) = name else {
        return false;
    };
    // Genuine ADVAPI32 registry code calls private KERNEL32 VxD services that
    // need the real Windows 95 kernel. Keep registry imports Rust-backed.
    if dll.eq_ignore_ascii_case("advapi32.dll") {
        return name.as_str().starts_with("Reg");
    }
    // Genuine USER32's resource loader enters KERNEL32's private module
    // database and 16-bit thunk generator before reaching the string table.
    // The Rust handler reads the same string blocks from the genuine module's
    // mapped image, avoiding that unsupported private path.
    if dll.eq_ignore_ascii_case("user32.dll") {
        // USER32's Win95 implementation repeatedly enters KERNEL32's private
        // module database and 16-bit thunk generator. The VM models windows,
        // classes, DCs and resources in Rust, so every implemented USER32
        // import stays Rust-backed rather than running that private path with
        // synthetic state.
        return crate::win32::user::arg_count(name).is_some();
    }
    // Genuine GDI32 validates HDCs against its private handle table. The Rust
    // GetDC handler issues synthetic handles, so GDI queries must stay Rust too.
    if dll.eq_ignore_ascii_case("gdi32.dll") {
        // The Rust handlers issue synthetic HDC/HBITMAP/HFONT/HRGN handles.
        // Genuine Win95 GDI32 validates every handle against its private table,
        // so running genuine GDI code with synthetic handles is unsafe. Keep
        // every implemented GDI import Rust-backed.
        return crate::win32::gdi::arg_count(name).is_some();
    }
    if !dll.eq_ignore_ascii_case("kernel32.dll") {
        return false;
    }
    matches!(
        name.as_str(),
        "SetErrorMode"
            | "GetVersion"
            | "LocalAlloc"
            | "LocalFree"
            | "LocalLock"
            | "LocalUnlock"
            | "LocalReAlloc"
            | "GlobalAlloc"
            | "GlobalFree"
            | "GlobalLock"
            | "GlobalUnlock"
            // Genuine KERNEL32's DBCS-aware lstrlen wrappers enter the private
            // module-database/VxD path before doing the actual length walk.
            // The Rust handlers are observationally equivalent for 8/16-bit
            // strings used by IE4's import thunks.
            | "lstrlenA"
            | "lstrlenW"
            // Process termination must be observed by the VM, not performed
            // by genuine KERNEL32's private VMM teardown path.
            | "ExitProcess"
            | "ExitThread"
            // Genuine KERNEL32's loader expects a real Win95 module database.
            // Rust resolution over the mapped genuine modules is faithful here:
            // it returns addresses of genuine exports, not substitute code.
            | "LoadLibraryA"
            | "GetProcAddress"
            // Skipping loader-private DllMains leaves guest critical sections
            // uninitialised; genuine EnterCriticalSection raises an exception
            // that requires the real 16-bit VMM. Rust no-ops are equivalent in
            // the VM's single-threaded execution.
            | "EnterCriticalSection"
            | "LeaveCriticalSection"
            | "InitializeCriticalSection"
            | "DeleteCriticalSection"
            // Win95's directory and profile APIs validate their buffers and
            // tail-jump into the same private 16-bit thunk generator. The Rust
            // handlers return the synthetic Win95 paths and profile defaults.
            | "GetWindowsDirectoryA"
            | "GetSystemDirectoryA"
            | "GetDriveTypeA"
            | "GetVolumeInformationA"
            | "GetFileAttributesA"
            | "GetProfileStringA"
            | "GetProfileIntA"
            | "GetPrivateProfileStringA"
            | "GetPrivateProfileIntA"
            | "GetPrivateProfileStructA"
            | "WritePrivateProfileStringA"
            | "WritePrivateProfileStructA"
            | "WriteProfileStringA"
    )
}

/// Fault injection for testing error paths: `OTW_FAIL_API=Name=value` makes
/// every call to `Name` return `value` (decimal or `0x` hex) without running
/// it. The environment is read once, at the first call: reading it on every
/// call showed up in profiles (#173), so set it before the program starts.
mod fail_api {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::ImportName;

    /// The API to fail and the value it returns.
    pub type Spec = (String, u32);

    /// `Name=value`, or `None` when it is not one.
    pub fn parse(spec: &str) -> Option<Spec> {
        let (target, value) = spec.split_once('=')?;
        let value = match value.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => value.parse().ok()?,
        };
        Some((target.to_string(), value))
    }

    /// `OTW_FAIL_API`, parsed at the first call and kept.
    pub fn from_env() -> Option<&'static Spec> {
        static SPEC: std::sync::OnceLock<Option<Spec>> = std::sync::OnceLock::new();
        SPEC.get_or_init(|| std::env::var("OTW_FAIL_API").ok().and_then(|spec| parse(&spec))).as_ref()
    }

    /// The value a call to `name` returns instead of running, if any.
    pub fn injected(spec: Option<&Spec>, name: &ImportName) -> Option<u32> {
        match (spec, name) {
            (Some((target, value)), ImportName::ByName(import)) if target == import => Some(*value),
            _ => None,
        }
    }
}

/// Dispatch one import call using a no-op memory view.
pub fn dispatch(ctx: &ApiContext, dll: &str, name: &ImportName, args: &[u32]) -> Option<u32> {
    dispatch_with_memory(ctx, &mut NoGuestMemory, dll, name, args, 0).map(|outcome| outcome.value)
}

/// The system folder a process is told (GetSystemDirectory): for a
/// 32-bit program under WOW64 (one that needs Windows NT, told it runs on
/// 64-bit Windows 10) `C:\WINDOWS\SYSTEM32`, which its file system
/// redirector shows as SysWOW64 (`crt::wow64_path`), as 64-bit Windows
/// does: an installer that turns the redirector off reaches the 64-bit
/// system folder through the same path (#37). `C:\WINDOWS\SYSTEM` for
/// 64-bit programs and Windows 95 ones.
pub fn system_directory(ctx: &ApiContext) -> &'static str {
    if wow64(ctx) { "C:\\WINDOWS\\SYSTEM32" } else { "C:\\WINDOWS\\SYSTEM" }
}

/// Whether the process is a 32-bit program under WOW64 as OTW runs one:
/// it needs Windows NT and is told it runs on 64-bit Windows 10 (a
/// Windows 95 program is told it runs on Windows 95, with no WOW64).
pub fn wow64(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    !shared.x64 && shared.needs_nt
}

/// 64-bit Windows' program files folder for 32-bit programs.
pub const PROGRAM_FILES_X86: &str = "C:\\Program Files (x86)";
/// The program files folder of 64-bit programs (and of every program
/// on Windows 95).
pub const PROGRAM_FILES: &str = "C:\\Program Files";

/// The program files folder a process is told (`%ProgramFiles%`,
/// `CSIDL_PROGRAM_FILES`, its registry view's `ProgramFilesDir`):
/// `C:\Program Files (x86)` for a 32-bit program under WOW64, as 64-bit
/// Windows tells it, so a 32-bit and a 64-bit install of one product
/// keep their folders apart (#483); `C:\Program Files` for the others.
pub fn program_files(ctx: &ApiContext) -> &'static str {
    if wow64(ctx) { PROGRAM_FILES_X86 } else { PROGRAM_FILES }
}

/// Dispatch one import call. `args` are the raw stack arguments in order and
/// `caller` is the guest return address, used to identify the importing module
/// for resource lookups with a null instance handle.
///
/// This is how OTW's own code calls a function: the paths it gives an A
/// function, and those it gets back, are UTF-8 (`crt::PathText`, #706).
/// A program's own call comes through [`dispatch_forwarded`].
pub fn dispatch_with_memory(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    let _utf8 = crt::PathText::utf8(ctx, memory.current_thread());
    dispatch_forwarded(ctx, memory, dll, name, args, caller)
}

/// [`dispatch_with_memory`] for a call made with the caller's own
/// arguments: the program's call (its A functions' paths in the code
/// page), or one OTW passes on for it unchanged. The paths are taken as
/// the call that passes them on takes its own.
pub fn dispatch_forwarded(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    dll: &str,
    name: &ImportName,
    args: &[u32],
    caller: u32,
) -> Option<ApiOutcome> {
    let dll = api_set_host(dll).unwrap_or(dll);
    let name = ole::import_as_named(dll, name);
    // (OTW's own call for the thread counts as the thread's, #879.)
    user::made_call(ctx, memory.current_thread(), dll, name);
    // Fault injection for testing error paths: OTW_FAIL_API=Name=value.
    if let Some(value) = fail_api::injected(fail_api::from_env(), name) {
        if let Some(count) = arg_count(dll, name) {
            return Some(ApiOutcome::new(value, count));
        }
    }
    if let ImportName::Ordinal(ordinal) = name {
        // The leaves' DLLs' ordinals (`registry::ordinal_arg_count`).
        if let Some(outcome) = dlls::registry::ordinal_call(ctx, &mut *memory, dll, *ordinal, args) {
            return outcome;
        }
        if let Some(named) = modern::comctl32_ordinal(*ordinal).filter(|_| dll.eq_ignore_ascii_case("comctl32.dll")) {
            return modern::dispatch(ctx, memory, named, args);
        }
        if let Some(named) = modern::shlwapi_ordinal(*ordinal).filter(|_| dll.eq_ignore_ascii_case("shlwapi.dll")) {
            return modern::dispatch(ctx, memory, named, args);
        }
        // UxTheme's dark mode functions (#1029).
        if let Some(named) = uxtheme::ordinal_name(dll, *ordinal) {
            return uxtheme::dispatch_ordinal(ctx, named, args);
        }
        if let Some(named) = shell::ordinal_name(dll, *ordinal) {
            return shell::dispatch(ctx, memory, named, args);
        }
        // SHELL32's IsUserAnAdmin is exported by ordinal only.
        if dll.eq_ignore_ascii_case("shell32.dll") && *ordinal == 680 {
            return security::api::dispatch(ctx, memory, "IsUserAnAdmin", args);
        }
        if dll.eq_ignore_ascii_case("kernel32.dll") && *ordinal == 18 {
            return args
                .get(1)
                .map(|index| ApiOutcome::new(kernel32_base::get_process_dword(*index), 2));
        }
        if dll.eq_ignore_ascii_case("kernel32.dll") && *ordinal == 17 {
            return args.first().map(|&code| ApiOutcome::new(misc::common_unimp_stub(ctx, code), 1));
        }
        if dll.eq_ignore_ascii_case("kernel32.dll") && (1..=9).contains(ordinal) {
            let value = misc::vxd_call(ctx, memory, args);
            return Some(ApiOutcome::new(value, *ordinal as usize));
        }
        if crate::win32::ole::arg_count(dll, name).is_some() {
            return crate::win32::ole::dispatch(ctx, memory, dll, name, args);
        }
        return mfc::dispatch(ctx, memory, dll, *ordinal, args);
    }
    if mscoree::is_mscoree(dll) {
        let wide: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
        return mscoree::call(ctx, memory, name, &wide);
    }
    if crate::win32::ole::arg_count(dll, name).is_some() {
        return crate::win32::ole::dispatch(ctx, memory, dll, name, args);
    }
    if let ImportName::ByName(text) = name {
        // To HWND_BROADCAST: each top-level window in turn (#871).
        if let Some(outcome) = user::broadcast(ctx, memory, text, args) {
            return Some(outcome);
        }
        // To a window of another process: delivered there.
        if let Some(outcome) = xmsg_dispatch(ctx, memory, text, args) {
            return Some(outcome);
        }
        // To a window of another thread: delivered by that thread.
        if (text == "SendMessageA" || text == "SendMessageW") && args.len() >= 4 {
            if let Some(value) = user::send_across_threads(ctx, memory, text.ends_with('W'), &args[..4]) {
                return Some(ApiOutcome::new(value, 4));
            }
        }
        // The program's own SendMessage to a handle that names no window
        // (#855): 0 and ERROR_INVALID_WINDOW_HANDLE, as measured on
        // Windows (sendmsg.c). A send of OTW's own to a window that went
        // leaves the program's last error alone.
        if matches!(text.as_str(), "SendMessageA" | "SendMessageW" | "SendNotifyMessageA" | "SendNotifyMessageW") && args.len() >= 4 && !crt::paths_utf8(ctx, memory) && user::names_no_window(ctx, args[0]) {
            ctx.shared.borrow_mut().last_error = xmsg::ERROR_INVALID_WINDOW_HANDLE;
            return Some(ApiOutcome::new(0, 4));
        }
        // With a time limit (#846), or without waiting (#847).
        if (text == "SendMessageTimeoutA" || text == "SendMessageTimeoutW") && args.len() >= 7 {
            if let Some(value) = user::send_timeout_across_threads(ctx, memory, text.ends_with('W'), &args[..7]) {
                return Some(ApiOutcome::new(value, 7));
            }
        }
        if (text == "SendNotifyMessageA" || text == "SendNotifyMessageW") && args.len() >= 4 && user::notify_across_threads(ctx, memory, text.ends_with('W'), &args[..4]) {
            return Some(ApiOutcome::new(1, 4));
        }
    }
    // Text on a mirrored DC: its paragraph is right to left (#843).
    let rewritten = name
        .as_str()
        .filter(|text| dll.eq_ignore_ascii_case("gdi32.dll") && matches!(*text, "TextOutA" | "TextOutW" | "ExtTextOutA" | "ExtTextOutW"))
        .and_then(|text| gdi::rtlrun::rewrite(ctx, memory, text, args));
    let args = rewritten.as_ref().map_or(args, |call| call.args.as_slice());
    if let ImportName::ByName(text) = name {
        if clock::api::arg_count(text).is_some() {
            return clock::api::dispatch(ctx, memory, text, args);
        }
        if power::arg_count(text).is_some() {
            return power::dispatch(ctx, memory, text, args);
        }
        if sync::arg_count(text).is_some() {
            return sync::dispatch(ctx, memory, text, args);
        }
        if security::api::arg_count(text).is_some() {
            return security::api::dispatch(ctx, memory, text, args);
        }
        if services::api::arg_count(text).is_some() {
            return services::api::dispatch(ctx, memory, text, args);
        }
        if netcfg::doh::netsh::arg_count(text).is_some() {
            return netcfg::doh::netsh::dispatch(ctx, memory, text, args);
        }
        // The leaves' DLLs served by name (GDI+, CABINET, MSI, ADVPACK,
        // CryptoAPI). Each is keyed by its own DLL's name, as RPCRT4 to
        // VERSION below, so asking them here, before those, answers each
        // call as asking them among them did.
        if let Some(outcome) = dlls::registry::call32(ctx, &mut *memory, dll, text, args, caller) {
            return outcome;
        }
        if dll.eq_ignore_ascii_case("rpcrt4.dll") {
            return rpcrt4::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case(jobs::DLL) {
            return jobs::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case(ktm::DLL) {
            return ktm::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case("version.dll") || version::kernel32_own(dll, text) {
            return version::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case("shell32.dll") && shell::arg_count(text).is_some() {
            return shell::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case("advapi32.dll") && registry::arg_count(text).is_some() {
            return registry::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case("gdi32.dll") || dll.eq_ignore_ascii_case("user32.dll") {
            // Drawing on a metafile DC is recorded.
            if let Some(outcome) = emfdc::intercept(ctx, memory, dll, text, args) {
                return Some(outcome);
            }
            if let Some(outcome) = wmf::intercept(ctx, memory, dll, text, args) {
                return Some(outcome);
            }
        }
        if dll.eq_ignore_ascii_case("user32.dll") {
            // DrawTextW in a TrueType font, by character.
            if let Some(outcome) = ttfont::intercept_user(ctx, memory, text, args) {
                return Some(outcome);
            }
        }
        if dll.eq_ignore_ascii_case("gdi32.dll") && emfdc::arg_count(text).is_some() {
            return emfdc::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case("gdi32.dll") && wmf::arg_count(text).is_some() {
            return wmf::dispatch(ctx, memory, text, args);
        }
        if dll.eq_ignore_ascii_case("gdi32.dll") {
            // Drawing into an open path, and text by glyph index.
            if let Some(outcome) = gdipath::intercept(ctx, memory, text, args).or_else(|| ttfont::intercept(ctx, memory, text, args)) {
                return Some(outcome);
            }
            if ttfont::arg_count(text).is_some() {
                return ttfont::dispatch(ctx, memory, text, args);
            }
            if gdipath::arg_count(text).is_some() {
                return gdipath::dispatch(ctx, memory, text, args);
            }
        }
        // The leaves' functions by name from any DLL (the common
        // controls'), as `own_arg_count` asks them.
        if let Some(outcome) = dlls::registry::named32_call(ctx, &mut *memory, dll, text, args, caller) {
            return outcome;
        }
        if kbdapi::arg_count(text).is_some() {
            return kbdapi::dispatch(ctx, memory, text, args);
        }
        if xp_user::arg_count(text).is_some() {
            return xp_user::dispatch(ctx, memory, text, args);
        }
        if profile::arg_count(text).is_some() {
            return profile::dispatch(ctx, memory, text, args);
        }
        if unicode::arg_count(dll, text).is_some() {
            return unicode::dispatch(ctx, memory, dll, text, args, caller);
        }
        if xp::arg_count(text).is_some() {
            return xp::dispatch(ctx, memory, text, args);
        }
        if misc::arg_count(text).is_some() {
            return misc::dispatch(ctx, memory, text, args);
        }
        if uxtheme::arg_count(text).is_some() {
            return uxtheme::dispatch(ctx, memory, text, args);
        }
        if modern::arg_count(text).is_some() {
            return modern::dispatch(ctx, memory, text, args);
        }
    }
    // The leaves' DLLs served last (`registry::fallback32_arg_count`).
    if let Some(outcome) = name.as_str().and_then(|text| dlls::registry::fallback32_call(ctx, &mut *memory, dll, text, args, caller)) {
        outcome
    } else if dll.eq_ignore_ascii_case("msvcrt20.dll") {
        msvcrt20::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("kernel32.dll") {
        kernel32_base::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("user32.dll") {
        crate::win32::user::dispatch(ctx, memory, name, args, caller)
    } else if dll.eq_ignore_ascii_case("gdi32.dll") {
        crate::win32::gdi::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("shell32.dll") {
        shell32::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("shlwapi.dll") {
        shlwapi::dispatch(ctx, memory, name, args)
    } else if dll.eq_ignore_ascii_case("comdlg32.dll") {
        comdlg32::dispatch(ctx, memory, name, args)
    } else {
        None
    }
}

pub(crate) fn name_of(name: &ImportName) -> Option<&str> {
    match name {
        ImportName::ByName(name) => Some(name.as_str()),
        ImportName::Ordinal(_) => None,
    }
}

/// Copy an ANSI string into a counted caller buffer, following the Win32
/// return convention: success returns the character count without the NUL,
/// while a buffer that is too small returns the required size including it.
pub(crate) fn copy_path(
    memory: &mut dyn GuestMemory,
    buffer: u32,
    size: u32,
    path: &[u8],
) -> u32 {
    let required = path.len() as u32 + 1;
    if buffer == 0 || size < required {
        return required;
    }
    let mut bytes = Vec::with_capacity(required as usize);
    bytes.extend_from_slice(path);
    bytes.push(0);
    if memory.write_bytes(buffer, &bytes).is_some() {
        path.len() as u32
    } else {
        required
    }
}

pub(crate) fn read_ansi(memory: &mut dyn GuestMemory, va: u32, max: usize) -> Vec<u8> {
    if va == 0 {
        return Vec::new();
    }
    let data = memory.read_bytes(va, max.min(65536)).unwrap_or_default();
    match data.iter().position(|byte| *byte == 0) {
        Some(index) => data[..index].to_vec(),
        None => data,
    }
}

pub(crate) fn cstr_cmp(left: &[u8], right: &[u8]) -> i32 {
    for (a, b) in left.iter().zip(right.iter()) {
        if a != b {
            return i32::from(*a) - i32::from(*b);
        }
    }
    left.len() as i32 - right.len() as i32
}

// ── MSVCRT20 ───────────────────────────────────────────────────────────────

mod msvcrt20 {

    #[allow(unused_imports)]

    use crate::platform as std;

    #[allow(unused_imports)]

    use crate::platform::prelude::*;
    use super::*;

    /// All MSVC 2.x runtime exports are `cdecl`: callers pop their own stack.
    /// This count is only how many words the thunk reads for the handler.
    pub(super) fn arg_count(name: &str) -> Option<usize> {
        Some(match name {
            "rand" | "_purecall" | "?terminate@@YAXXZ" | "__p___argc" | "__p___argv"
            | "__p__acmdln" | "_adjust_fdiv" | "__p__commode" | "__p__fmode" => 0,
            "abs" | "free" | "atoi" | "_mkdir" | "_exit" | "exit" | "_onexit" | "??3@YAXPAX@Z"
            | "??2@YAPAXI@Z" => 1,
            "_controlfp" | "_mbscmp" | "_mbsicmp" | "_stat" | "_XcptFilter"
            | "_CxxThrowException" => 2,
            "_getdcwd" | "_itoa" | "_except_handler3" | "__dllonexit" | "memcmp" | "memcpy"
            | "memset" | "strncpy" | "_mbsnbcmp" => 3,
            "__CxxFrameHandler" => 4,
            "__getmainargs" | "_initterm" | "_splitpath" => 5,
            _ => return crate::win32::crt::arg_count(name),
        })
    }

    fn ensure_globals(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> CrtGlobals {
        let current = ctx.shared.borrow().crt;
        if current.initialized {
            return current;
        }

        // The arguments split as the C run-time does (#756), each in the
        // code page.
        let line = crate::win32::command_line_wide(ctx, memory);
        let (globals, count) = {
            let mut shared = ctx.shared.borrow_mut();
            let narrow = |arg: &[u16]| crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, arg).into_iter().chain([0]).collect();
            let (argv, count) = crate::win32::msvcrt::argument_list(&mut shared, memory, &line, narrow);
            let globals = CrtGlobals {
                initialized: true,
                argc: shared.bump_alloc(4),
                argv_slot: shared.bump_alloc(4),
                argv,
                command_line: shared.bump_alloc(4),
                commode: shared.bump_alloc(4),
                fmode: shared.bump_alloc(4),
                rand_state: 1,
            };
            shared.crt = globals;
            (globals, count)
        };

        let _ = memory.write_u32(globals.argc, count);
        let _ = memory.write_u32(globals.argv_slot, globals.argv);
        let _ = memory.write_u32(globals.command_line, ctx.command_line_va);
        let _ = memory.write_u32(globals.commode, 0x4000);
        let _ = memory.write_u32(globals.fmode, 0x4000);
        globals
    }

    fn bounded_len(length: u32) -> usize {
        (length as usize).min(16 * 1024 * 1024)
    }

    fn parse_int(bytes: &[u8]) -> i32 {
        let mut index = 0;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let negative = bytes.get(index) == Some(&b'-');
        if matches!(bytes.get(index), Some(b'+') | Some(b'-')) {
            index += 1;
        }
        let mut value = 0i32;
        let mut digits = 0;
        while let Some(byte) = bytes.get(index) {
            if !byte.is_ascii_digit() {
                break;
            }
            value = value
                .saturating_mul(10)
                .saturating_add(i32::from(byte - b'0'));
            index += 1;
            digits += 1;
        }
        if digits == 0 {
            0
        } else if negative {
            -value
        } else {
            value
        }
    }

    fn split_path(
        ctx: &ApiContext,
        memory: &mut dyn GuestMemory,
        args: &[u32],
    ) -> ApiOutcome {
        let path = read_cstr(memory, args[0]);
        let colon = path.iter().position(|byte| *byte == b':');
        let drive_end = colon.map_or(0, |index| index + 1);
        let drive = if drive_end == 0 {
            &path[..0]
        } else {
            &path[..drive_end]
        };

        let remainder = &path[drive_end..];
        let separator = remainder
            .iter()
            .rposition(|byte| *byte == b'\\' || *byte == b'/');
        let (dir, name_ext) = match separator {
            Some(index) => (&remainder[..=index], &remainder[index + 1..]),
            None => (&remainder[..0], remainder),
        };
        let dot = name_ext.iter().rposition(|byte| *byte == b'.');
        let (name, extension) = match dot {
            Some(index) => (&name_ext[..index], &name_ext[index..]),
            None => (name_ext, &name_ext[..0]),
        };

        if args[1] != 0 {
            let _ = write_cstr(memory, args[1], drive);
        }
        if args[2] != 0 {
            let _ = write_cstr(memory, args[2], dir);
        }
        if args[3] != 0 {
            let _ = write_cstr(memory, args[3], name);
        }
        if args[4] != 0 {
            let _ = write_cstr(memory, args[4], extension);
        }
        let _ = ctx;
        ApiOutcome::cdecl(0)
    }

    pub(super) fn dispatch(
        ctx: &ApiContext,
        memory: &mut dyn GuestMemory,
        name: &ImportName,
        args: &[u32],
    ) -> Option<ApiOutcome> {
        let name = name_of(name)?;
        let count = arg_count(name)?;
        if args.len() < count {
            return None;
        }
        let globals = ensure_globals(ctx, memory);

        let outcome = match name {
            "__p___argc" => ApiOutcome::cdecl(globals.argc),
            "__p___argv" => ApiOutcome::cdecl(globals.argv_slot),
            "__p__acmdln" => ApiOutcome::cdecl(globals.command_line),
            "__p__commode" => ApiOutcome::cdecl(globals.commode),
            "__p__fmode" => ApiOutcome::cdecl(globals.fmode),
            "__getmainargs" => {
                let argc = memory.read_u32(globals.argc).unwrap_or(1);
                let _ = memory.write_u32(args[0], argc);
                let _ = memory.write_u32(args[1], globals.argv);
                let _ = memory.write_u32(args[2], 0);
                ApiOutcome::cdecl(0)
            }
            "_initterm" => {
                // Run C/C++ static initialisers in [begin, end).
                let (begin, end) = (args[0], args[1]);
                let mut slot = begin;
                while slot < end && end - begin < 0x10000 {
                    let function = memory.read_u32(slot).unwrap_or(0);
                    if function != 0 && function != u32::MAX {
                        memory.call_guest(function, &[]);
                        if memory.stopping() {
                            break;
                        }
                    }
                    slot += 4;
                }
                ApiOutcome::cdecl(0)
            }
            "_adjust_fdiv" => ApiOutcome::cdecl(0),
            "_controlfp" => ApiOutcome::cdecl(0x8001_F01F),
            "_onexit" | "__dllonexit" => ApiOutcome::cdecl(args[0]),
            "?terminate@@YAXXZ" | "_purecall" => {
                eprintln!("[crt] {name} called; terminating");
                ApiOutcome {
                    wide: None,
                    value: 0,
                    arg_count: 0,
                    exit_code: Some(3),
                }
            }

            "exit" | "_exit" => {
                // (MSVCRT's streams are the UCRT's: their buffers, #999.)
                ucrt::flush_streams(ctx);
                ApiOutcome { wide: None, value: 0, arg_count: 0, exit_code: Some(args[0]) }
            }

            "abs" => ApiOutcome::cdecl((args[0] as i32).unsigned_abs()),
            "rand" => {
                let value = {
                    let mut shared = ctx.shared.borrow_mut();
                    shared.crt.rand_state = shared
                        .crt
                        .rand_state
                        .wrapping_mul(2_140_131)
                        .wrapping_add(2_531_011);
                    (shared.crt.rand_state >> 16) & 0x7FFF
                };
                ApiOutcome::cdecl(value)
            }
            "atoi" => {
                let text = read_cstr(memory, args[0]);
                ApiOutcome::cdecl(parse_int(&text) as u32)
            }
            "_itoa" => {
                let radix = if args[2] == 0 { 10 } else { args[2] } as u32;
                let value = args[0] as i32;
                let negative = value < 0 && radix == 10;
                let mut magnitude = if negative {
                    -(value as i64)
                } else {
                    i64::from(value)
                } as u64;
                let mut digits = Vec::new();
                if magnitude == 0 {
                    digits.push(b'0');
                }
                while magnitude != 0 {
                    let digit = (magnitude % u64::from(radix)) as u8;
                    digits.push(if digit < 10 {
                        b'0' + digit
                    } else {
                        b'a' + digit - 10
                    });
                    magnitude /= u64::from(radix);
                }
                if negative {
                    digits.push(b'-');
                }
                digits.reverse();
                let _ = write_cstr(memory, args[1], &digits);
                ApiOutcome::cdecl(args[1])
            }

            "memcpy" => {
                let length = bounded_len(args[2]);
                if let Some(bytes) = memory.read_bytes(args[1], length) {
                    let _ = memory.write_bytes(args[0], &bytes);
                }
                ApiOutcome::cdecl(args[0])
            }
            "memset" => {
                let length = bounded_len(args[2]);
                let bytes = vec![args[1] as u8; length];
                let _ = memory.write_bytes(args[0], &bytes);
                ApiOutcome::cdecl(args[0])
            }
            "memcmp" => {
                let length = bounded_len(args[2]);
                let left = memory.read_bytes(args[0], length).unwrap_or_default();
                let right = memory.read_bytes(args[1], length).unwrap_or_default();
                let mut result = 0i32;
                for index in 0..length.max(left.len()).max(right.len()) {
                    let a = left.get(index).copied().unwrap_or(0);
                    let b = right.get(index).copied().unwrap_or(0);
                    if a != b {
                        result = i32::from(a) - i32::from(b);
                        break;
                    }
                }
                ApiOutcome::cdecl(result as u32)
            }
            "strncpy" => {
                let limit = bounded_len(args[2]);
                let source = read_cstr(memory, args[1]);
                let mut copy = source;
                copy.truncate(limit);
                copy.resize(limit, 0);
                let _ = memory.write_bytes(args[0], &copy);
                ApiOutcome::cdecl(args[0])
            }
            "_mbscmp" => {
                let left = read_cstr(memory, args[0]);
                let right = read_cstr(memory, args[1]);
                ApiOutcome::cdecl(cstr_cmp(&left, &right) as u32)
            }
            "_mbsicmp" => {
                let left = read_cstr(memory, args[0]).to_ascii_lowercase();
                let right = read_cstr(memory, args[1]).to_ascii_lowercase();
                ApiOutcome::cdecl(cstr_cmp(&left, &right) as u32)
            }

            "_mkdir" => ApiOutcome::cdecl(0),
            // (path, struct _stat): a 32-bit time and size (#789).
            "_stat" => match crate::win32::ucrt::x86::call(ctx, memory, "_stat32", args) {
                Some(outcome) => ApiOutcome { arg_count: 0, ..outcome },
                None => ApiOutcome::cdecl(u32::MAX),
            },
            "_getdcwd" => {
                let text = b"C:\\";
                let capacity = args[2] as usize;
                let copy = if text.len() + 1 <= capacity {
                    text.to_vec()
                } else {
                    Vec::new()
                };
                let _ = write_cstr(memory, args[1], &copy);
                ApiOutcome::cdecl(args[1])
            }
            "_splitpath" => split_path(ctx, memory, args),

            "??2@YAPAXI@Z" => {
                let address = ctx.shared.borrow_mut().heap.alloc(args[0]).unwrap_or(0);
                ApiOutcome::cdecl(address)
            }
            "??3@YAXPAX@Z" | "free" => {
                if args[0] != 0 {
                    ctx.shared.borrow_mut().heap.free(args[0]);
                }
                ApiOutcome::cdecl(0)
            }

            // __CxxFrameHandler receives the function's FuncInfo in EAX.
            "__CxxFrameHandler" => {
                let funcinfo = memory.registers().map(|r| r.eax).unwrap_or(0);
                ApiOutcome::cdecl(cxx::cxx_frame_handler(
                    ctx, memory, args[0], args[1], args[2], funcinfo,
                ))
            }
            "_except_handler3" => {
                ApiOutcome::cdecl(cxx::except_handler3(ctx, memory, args[0], args[1], args[2]))
            }
            "_XcptFilter" => ApiOutcome::cdecl(cxx::xcpt_filter(ctx, memory, args[0], u64::from(args[1]))),
            "_CxxThrowException" => cxx::throw(ctx, memory, args[0], args[1]),
            _ => return crate::win32::crt::dispatch(ctx, memory, name, args),
        };
        Some(outcome)
    }
}

// ── MFC ordinals ───────────────────────────────────────────────────────────

mod mfc {

    #[allow(unused_imports)]

    use crate::platform as std;

    #[allow(unused_imports)]

    use crate::platform::prelude::*;
    use super::*;

    /// One ordinal-only MFC export. MFC30.DLL has no name table, so the
    /// genuine DLL's export ordinal is the only stable identity available.
    /// `args` is the number of stdcall dwords the epilogue pops; `result` is
    /// the EAX value returned to the guest. Every entry is derived from the
    /// genuine Win95 RTM DLL and the MSPAINT.EXE call site rather than guessed.
    #[derive(Clone, Copy, Debug)]
    struct Entry {
        args: usize,
        result: u32,
    }

    const fn entry(args: usize, result: u32) -> Entry {
        Entry { args, result }
    }

    fn lookup(dll: &str, ordinal: u16) -> Option<Entry> {
        if dll.eq_ignore_ascii_case("mfc30.dll") {
            match ordinal {
                // AfxWinMain(HINSTANCE, HINSTANCE, LPSTR, int). The CRT startup
                // passes its result straight to exit(), so this value becomes
                // the process exit code. Without the real MFC framework there
                // is no app to run; return success so the trace stays honest.
                2146 => Some(entry(4, 0)),
                _ => None,
            }
        } else {
            None
        }
    }

    pub(super) fn arg_count(dll: &str, ordinal: u16) -> Option<usize> {
        lookup(dll, ordinal).map(|entry| entry.args)
    }

    pub(super) fn dispatch(
        ctx: &ApiContext,
        _memory: &mut dyn GuestMemory,
        dll: &str,
        ordinal: u16,
        args: &[u32],
    ) -> Option<ApiOutcome> {
        let entry = lookup(dll, ordinal)?;
        if args.len() < entry.args {
            return None;
        }
        let _ = (ctx, args);
        Some(ApiOutcome::new(entry.result, entry.args))
    }
}

// ── KERNEL32 ───────────────────────────────────────────────────────────────

mod kernel32_base {

    #[allow(unused_imports)]

    use crate::platform as std;

    #[allow(unused_imports)]

    use crate::platform::prelude::*;
    use super::*;

    /// Windows 95 RTM's private GetProcessDword selector values, recovered from
    /// the genuine KERNEL32 dispatch table at RVA 0x4132 and the callers in
    /// GDI32. The negative indexes used by GDI32 are Win16-compatible aliases.
    pub(super) fn get_process_dword(index: u32) -> u32 {
        match index as i32 {
            // GDI32 tests these for the 0x400 and 0x200000 feature groups.
            -44 | 0x400 => 0x400,
            -56 => 0x200000,
            // Common Win95 flags queried through this private export.
            0..=3 => 0,
            _ => 0,
        }
    }

    const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    const STD_OUTPUT_HANDLE: u32 = (-11i32) as u32;
    const STD_ERROR_HANDLE: u32 = (-12i32) as u32;
    const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;

    pub(super) fn arg_count(name: &str) -> Option<usize> {
        if let Some(count) = crate::win32::kernel32::arg_count(name) {
            return Some(count);
        }
        Some(match name {
            "GetCommandLineA" | "GetLastError" | "GetVersion" | "GetCurrentThreadId"
            | "TlsAlloc" => 0,
            "TlsGetValue"
            | "TlsFree"
            | "DisableThreadLibraryCalls"
            | "ExitThread"
            | "SetErrorMode"
            | "CloseHandle"
            | "LoadLibraryA"
            | "GetDriveTypeA"
            | "GetFileAttributesA" => 1,
            "TlsSetValue" | "GetProcAddress" | "WaitForSingleObject" => 2,
            "ExitProcess"
            | "GetModuleHandleA"
            | "GetStartupInfoA"
            | "GetStdHandle"
            | "LocalLock"
            | "LocalUnlock"
            | "LocalFree"
            | "GlobalLock"
            | "GlobalUnlock"
            | "GlobalFree"
            | "FindClose"
            | "_lclose"
            | "DeleteFileA"
            | "EnterCriticalSection"
            | "LeaveCriticalSection"
            | "InitializeCriticalSection"
            | "DeleteCriticalSection" => 1,
            "GetWindowsDirectoryA" | "GetSystemDirectoryA" | "LocalAlloc" | "GlobalAlloc" => 2,
            "lstrlenA" | "lstrlenW" => 1,
            "lstrcmpA" | "lstrcmpiA" | "lstrcatA" | "lstrcpyA" | "_lcreat" | "_lopen" => 2,
            "lstrcpynA" | "LocalReAlloc" | "_lwrite" | "_llseek" | "_lread" | "GetLocaleInfoA" => {
                if name == "GetLocaleInfoA" {
                    4
                } else {
                    3
                }
            }
            "CreateEventA" => 4,
            "CreateFileA" | "FindFirstFileA" => {
                if name == "CreateFileA" {
                    7
                } else {
                    2
                }
            }
            "GetVolumeInformationA" => 8,
            "GetLocalTime" => 1,
            "GetTimeFormatA" | "GetDateFormatA" | "MultiByteToWideChar" => 6,
            "WriteFile" => 5,
            _ => return None,
        })
    }

    pub(super) fn dispatch(
        ctx: &ApiContext,
        memory: &mut dyn GuestMemory,
        name: &ImportName,
        args: &[u32],
    ) -> Option<ApiOutcome> {
        let name = name_of(name)?;
        let count = arg_count(name)?;
        if args.len() < count {
            return None;
        }
        if crate::win32::kernel32::arg_count(name).is_some() {
            return crate::win32::kernel32::dispatch(ctx, memory, name, args);
        }

        let outcome = match name {
            // The guest is single-threaded and loader-private initialization is
            // synthetic. Real Win95 EnterCriticalSection raises 0xC0000005 when
            // it sees an uninitialised section (SHELL32's skipped DllMain would
            // have initialised several); no-op handlers preserve the observable
            // single-threaded behaviour without entering KERNEL32's 16-bit
            // exception-reporting thunk.
            "EnterCriticalSection"
            | "LeaveCriticalSection"
            | "InitializeCriticalSection"
            | "DeleteCriticalSection" => ApiOutcome::new(0, count),
            "GetModuleHandleA" => {
                ApiOutcome::new(if args[0] == 0 { ctx.image_base } else { 0 }, count)
            }
            "GetCommandLineA" => ApiOutcome::new(ctx.command_line_va, count),
            // Windows 95 RTM: major 4, minor 0, build 950.
            // Windows 95 4.00.950: the high bit marks Windows 95, not NT.
            "GetVersion" => {
                let v = crate::win32::unicode::compat_version(ctx);
                // Windows 95 sets the top bit (not NT) and leaves the build high word.
                let value = if v.platform == 2 { v.build << 16 | v.minor << 8 | v.major } else { 0xC3B6_0004 };
                ApiOutcome::new(value, count)
            }
            "GetWindowsDirectoryA" => {
                ApiOutcome::new(copy_path(memory, args[0], args[1], b"C:\\WINDOWS"), count)
            }
            // A 32-bit program told it runs on 64-bit Windows 10 is told
            // System32, which is SysWOW64 for it (its 32-bit DLLs under
            // the same names as the 64-bit ones, #37); 64-bit programs
            // and Windows 95 ones, SYSTEM.
            "GetSystemDirectoryA" => ApiOutcome::new(
                copy_path(memory, args[0], args[1], system_directory(ctx).as_bytes()),
                count,
            ),
            // The guest has one fixed hard disk. Genuine GetDriveTypeA calls a
            // protected-mode IFSMgr VxD service that the VM does not provide.
            "GetDriveTypeA" => {
                let path = read_cstr(memory, args[0]);
                // A share's root, a drive mapped to one (#479).
                if let Some(kind) = crate::win32::netfs::drive_type(ctx, &path) {
                    return Some(ApiOutcome::new(kind, count));
                }
                // C: (and D:, when a program came from elsewhere) are fixed
                // disks; A: and B: floppies; others do not exist.
                let letter = path.first().map(u8::to_ascii_uppercase).unwrap_or(b'C');
                let kind = match letter {
                    b'A' | b'B' => 2,
                    b'C' => 3,
                    b'D'..=b'Z' if crate::win32::crt::drive_letter_root(letter).is_some() => 3,
                    _ if !letter.is_ascii_alphabetic() => 3,
                    _ => 1, // DRIVE_NO_ROOT_DIR
                };
                ApiOutcome::new(kind, count)
            }
            // Genuine GetVolumeInformationA enters the same IFSMgr VxD path.
            // SHELL32 only uses the returned flags to classify the drive, so
            // synthetic FAT32 data is observationally sufficient here.
            "GetVolumeInformationA" => {
                if args[0] != 0 {
                    let path = crate::win32::crt::read_path(ctx, memory, args[0]);
                    if let Some(done) = crate::win32::netfs::volume_information(ctx, memory, &path, args) {
                        return Some(ApiOutcome::new(done, count));
                    }
                }
                // Another drive says what it is (an NTFS disk, say).
                let letter = if args[0] != 0 { read_cstr(memory, args[0]).first().copied().unwrap_or(b'C') } else { b'C' };
                let (system, label) = crate::win32::crt::drive_file_system(letter);
                if args[1] != 0 && args[2] > 0 {
                    let _ = write_cstr(memory, args[1], label.as_bytes());
                }
                if args[3] != 0 {
                    let _ = memory.write_u32(args[3], 0x1234_5678);
                }
                if args[4] != 0 {
                    let _ = memory.write_u32(args[4], 255);
                }
                if args[5] != 0 {
                    let _ = memory.write_u32(args[5], 0x0000_001f);
                }
                if args[6] != 0 && args[7] > 0 {
                    let _ = write_cstr(memory, args[6], system.as_bytes());
                }
                ApiOutcome::new(1, count)
            }
            // There is no host-mounted guest file behind the synthetic drives,
            // so SHELL32's AutoRun.inf probe must observe a missing file.
            "GetFileAttributesA" => ApiOutcome::new(INVALID_FILE_ATTRIBUTES, count),
            "GetStartupInfoA" => {
                // STARTUPINFO, zeroed, in the process's layout.
                crate::win32::x64::write_struct(memory, &crate::win32::x64::STARTUPINFO, args[0], &[]);
                ApiOutcome::new(0, count)
            }
            "GetStdHandle" => {
                // Its own (a pipe or file its parent gave it), else the
                // console's.
                let own = match args[0] {
                    STD_INPUT_HANDLE => ctx.shared.borrow().std_handles[0],
                    STD_OUTPUT_HANDLE => ctx.shared.borrow().std_handles[1],
                    STD_ERROR_HANDLE => ctx.shared.borrow().std_handles[2],
                    _ => 0,
                };
                if own != 0 {
                    return Some(ApiOutcome::new(own, count));
                }
                let handle = match args[0] {
                    STD_INPUT_HANDLE => (-10i32) as u32,
                    STD_OUTPUT_HANDLE => (-11i32) as u32,
                    STD_ERROR_HANDLE => (-12i32) as u32,
                    _ => 0,
                };
                ApiOutcome::new(handle, count)
            }
            "WriteFile" => write_file(memory, args, count),
            "GetLastError" => {
                let error = ctx.shared.borrow().last_error;
                ApiOutcome::new(error, count)
            }
            "TlsAlloc" => {
                let mut shared = ctx.shared.borrow_mut();
                match shared.tls_slots.iter().position(Option::is_none) {
                    Some(index) => {
                        shared.tls_slots[index] = Some(0);
                        shared.last_error = 0;
                        drop(shared);
                        sync::tls32_clear(ctx, memory, index as u32);
                        ApiOutcome::new(index as u32, count)
                    }
                    None => {
                        shared.last_error = 8; // ERROR_NOT_ENOUGH_MEMORY
                        ApiOutcome::new(u32::MAX, count)
                    }
                }
            }
            "TlsSetValue" => {
                let mut shared = ctx.shared.borrow_mut();
                let index = args[0] as usize;
                if let Some(slot) = shared.tls_slots.get_mut(index) {
                    *slot = Some(args[1]);
                    shared.last_error = 0;
                    drop(shared);
                    sync::tls32_mirror(ctx, memory, args[0], args[1]);
                    ApiOutcome::new(1, count)
                } else {
                    shared.last_error = 87; // ERROR_INVALID_PARAMETER
                    ApiOutcome::new(0, count)
                }
            }
            "TlsGetValue" => {
                let mut shared = ctx.shared.borrow_mut();
                let index = args[0] as usize;
                let value = shared
                    .tls_slots
                    .get(index)
                    .and_then(|slot| *slot)
                    .unwrap_or(0);
                // A successful TlsGetValue always clears the last error.
                shared.last_error = 0;
                ApiOutcome::new(value, count)
            }
            "TlsFree" => {
                let mut shared = ctx.shared.borrow_mut();
                let index = args[0] as usize;
                if let Some(slot) = shared.tls_slots.get_mut(index) {
                    *slot = None;
                    shared.last_error = 0;
                    ApiOutcome::new(1, count)
                } else {
                    shared.last_error = 87;
                    ApiOutcome::new(0, count)
                }
            }
            // Single-threaded guest: no per-DLL thread notification is needed.
            "DisableThreadLibraryCalls" => ApiOutcome::new(1, count),
            "ExitProcess" | "ExitThread" => {
                if name == "ExitProcess" {
                    // OLE's clipboard window goes with the process,
                    // rendering what it still promised (#669).
                    crate::win32::clipboard::process_exiting(ctx, memory);
                }
                registry::flush();
                crate::win32::security::object_acl::flush();
                if name == "ExitProcess" {
                    // (The C run-time's stream buffers: written as its
                    // DLL is told the process ends, #999.)
                    ucrt::flush_streams(ctx);
                    ucrt::flush_stderr();
                }
                ApiOutcome {
                    wide: None,
                    value: 0,
                    arg_count: count,
                    exit_code: Some(args[0]),
                }
            }
            "GetProcAddress" => {
                let requested = if args[1] < 0x10000 {
                    None
                } else {
                    Some(String::from_utf8_lossy(&read_cstr(memory, args[1])).into_owned())
                };
                let import = match &requested {
                    Some(name) => ImportName::ByName(name.clone()),
                    None => ImportName::Ordinal(args[1] as u16),
                };
                let address =
                    crate::win32::module::proc_address(ctx, memory, args[0], &import, 0);
                let address = address.or_else(|| {
                    let dll = crate::win32::kernel32::process_module_name(ctx, args[0])?;
                    // Functions of Rust-backed DLLs by name, or "#ordinal".
                    let name = requested.clone().unwrap_or_else(|| format!("#{}", args[1]));
                    if !crate::win32::kernel32::exports(dll, &name) || !crate::win32::module::comctl32_exports(dll, &name, crate::win32::uxtheme::themed(ctx)) {
                        return None;
                    }
                    let dll = api_set_host(dll).unwrap_or(dll);
                    crate::win32::kernel32::dynamic_thunk(ctx, dll, &name).or_else(|| {
                        crate::win32::nt::declared_delay_import(ctx, memory, dll, &name)
                            .then(|| crate::win32::kernel32::import_thunk(ctx, dll, &name))
                            .flatten()
                    })
                });
                match address {
                    Some(address) => ApiOutcome::new(address, count),
                    None => {
                        if std::env::var_os("OTW_TRACE_MODULES").is_some() {
                            eprintln!("[module] GetProcAddress({:#x}, {}) not found", args[0], import.display());
                        }
                        ctx.shared.borrow_mut().last_error = 127; // ERROR_PROC_NOT_FOUND
                        ApiOutcome::new(0, count)
                    }
                }
            }
            "LoadLibraryA" => {
                let name = String::from_utf8_lossy(&crate::win32::crt::read_path(ctx, memory, args[0])).into_owned();
                if let Some(module) = ctx
                    .modules
                    .borrow().iter()
                    .find(|module| module.name.eq_ignore_ascii_case(&name))
                {
                    ApiOutcome::new(module.image_base, count)
                } else {
                    ctx.shared.borrow_mut().last_error = 126; // ERROR_MOD_NOT_FOUND
                    ApiOutcome::new(0, count)
                }
            }
            // The new mode; the old one back (GetErrorMode reads it).
            "SetErrorMode" => ApiOutcome::new(std::mem::replace(&mut ctx.shared.borrow_mut().error_mode, args[0]), count),
            "GetCurrentThreadId" => ApiOutcome::new(memory.current_thread(), count),
            "CloseHandle" | "WaitForSingleObject" => ApiOutcome::new(0, count),
            "CreateEventA" => {
                let handle = ctx.shared.borrow_mut().alloc_handle();
                ApiOutcome::new(handle, count)
            }

            "LocalAlloc" | "GlobalAlloc" => {
                let size = args[1];
                let address = ctx.shared.borrow_mut().bump_alloc(size);
                ApiOutcome::new(address, count)
            }
            "LocalLock" | "GlobalLock" => ApiOutcome::new(args[0], count),
            "LocalUnlock" | "GlobalUnlock" | "LocalFree" | "GlobalFree" => {
                ApiOutcome::new(1, count)
            }
            "LocalReAlloc" => ApiOutcome::new(args[0], count),

            "lstrlenA" => ApiOutcome::new(crate::kernel::memory::read_long_cstr(memory, args[0]).len() as u32, count),
            "lstrlenW" => ApiOutcome::new(wide_len(memory, args[0]), count),
            "MultiByteToWideChar" => {
                // No string, or a length of 0, is an error, not an empty
                // string: cubeb converts the device ID it was given (none
                // for the default device) and takes 0 to mean none.
                // (A 64-bit program's calls of it with plain UTF-8 that
                // fits are answered without the lock, `lockless`, #256:
                // the same conversion, `unicode::utf8_to_wide`.)
                let utf8 = args[0] == crate::win32::unicode::CP_UTF8;
                if args[2] == 0 || args[3] == 0 {
                    ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                    ApiOutcome::new(0, count)
                } else if args[1] & !0xF != 0 || (!utf8 && args[1] & 3 == 3) {
                    // A flag there is not, or MB_PRECOMPOSED together with
                    // MB_COMPOSITE in a code page (UTF-8 takes the four
                    // flags, even those two together), as measured on
                    // Windows (#826): ERROR_INVALID_FLAGS.
                    ctx.shared.borrow_mut().last_error = 1004;
                    ApiOutcome::new(0, count)
                } else {
                    // An explicit length converts exactly that many bytes (any
                    // terminator among them included); -1 converts through the
                    // terminator.
                    let mut source = if (args[3] as i32) < 0 {
                        crate::kernel::memory::read_long_cstr(memory, args[2])
                    } else {
                        memory.read_bytes(args[2], args[3] as usize).unwrap_or_default()
                    };
                    if (args[3] as i32) < 0 {
                        source.push(0);
                    }
                    // UTF-8 (CP_UTF8) or the ANSI code page.
                    let (units, valid) = if utf8 {
                        crate::win32::unicode::utf8_to_wide(&source)
                    } else if let Some(table) = crate::win32::unicode::dbcs(args[0]) {
                        // A double-byte code page (#934): a lead byte
                        // and the byte after it are one character.
                        table.to_wide(&source)
                    } else {
                        // (The code page asked for: Windows-1252's 0x80 is
                        // the euro, #695; 1250 and 1251 as themselves.)
                        let code_page = crate::win32::unicode::named_code_page(args[0]);
                        if args[1] & crate::win32::unicode::MB_USEGLYPHCHARS != 0 {
                            // An OEM code page's control bytes as the
                            // characters they are drawn as (#826).
                            (source.iter().map(|&byte| crate::win32::unicode::cp_glyph_unit(code_page, byte)).collect(), true)
                        } else {
                            // (Bytes that are no character of the code
                            // page, which MB_ERR_INVALID_CHARS refuses:
                            // 1253 has three, #915.)
                            let valid = !source.iter().any(|&byte| crate::win32::unicode::cp_refuses(code_page, byte));
                            (crate::win32::unicode::cp_to_wide(code_page, &source), valid)
                        }
                    };
                    // MB_COMPOSITE in a code page: each character Windows
                    // takes apart as its letter and marks (é as e and
                    // U+0301); UTF-8 takes the flag and heeds it not, as
                    // measured on Windows (#838). A buffer that ends
                    // among the units of the text's last character is no
                    // error there: what fits is written and counted.
                    let (mut units, last) = if !utf8 && args[1] & 2 != 0 { crate::win32::unicode::to_composite(&units) } else { (units, 1) };
                    let capacity = args[5];
                    let destination = args[4];
                    if capacity != 0 && (capacity as usize) < units.len() && capacity as usize + last > units.len() {
                        units.truncate(capacity as usize);
                    }
                    let needed = units.len() as u32;
                    // (In a double-byte code page a buffer that is full
                    // before the bytes that are no character is too
                    // small, not that error: "F mb-lone-lead-plainroom1
                    // 932 8 : ret 0 error 122 : 0041 cccc" of "A" and a
                    // lead byte, beside "F mb-lone-lead 932 a : !1113",
                    // compose-windows.txt, #935. Not measured elsewhere.)
                    let full_first = capacity != 0
                        && args[1] & 2 == 0
                        && crate::win32::unicode::dbcs(args[0]).is_some_and(|table| capacity as usize <= table.valid_before(&source));
                    if !valid && args[1] & crate::win32::unicode::MB_ERR_INVALID_CHARS != 0 && !full_first {
                        ctx.shared.borrow_mut().last_error = 1113; // ERROR_NO_UNICODE_TRANSLATION
                        ApiOutcome::new(0, count)
                    } else if capacity == 0 {
                        ApiOutcome::new(needed, count)
                    } else if capacity < needed || destination == 0 {
                        // What fits is written all the same, with
                        // MB_COMPOSITE (#838) and without it, in UTF-8
                        // too, be it the first half of a surrogate pair:
                        // "F mb-caf-plainroom2 1252 0 : ret 0 error 122 :
                        // 0063 0061 cccc", "F mb-utf8-long-plainroom4
                        // 65001 0 : ... 0061 00e9 4e2d d83d cccc"
                        // (compose-windows.txt, windows-oracle run
                        // 50482772179; #935).
                        if destination != 0 {
                            let wide: Vec<u8> = units[..capacity as usize].iter().flat_map(|u| u.to_le_bytes()).collect();
                            let _ = memory.write_bytes(destination, &wide);
                        }
                        ctx.shared.borrow_mut().last_error = 122; // ERROR_INSUFFICIENT_BUFFER
                        ApiOutcome::new(0, count)
                    } else {
                        let wide: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                        let _ = memory.write_bytes(destination, &wide);
                        ApiOutcome::new(needed, count)
                    }
                }
            }
            "lstrcpyA" => {
                let text = crate::kernel::memory::read_long_cstr(memory, args[1]);
                if write_cstr(memory, args[0], &text).is_some() {
                    ApiOutcome::new(args[0], count)
                } else {
                    ApiOutcome::new(0, count)
                }
            }
            "lstrcatA" => {
                let mut text = crate::kernel::memory::read_long_cstr(memory, args[0]);
                text.extend_from_slice(&crate::kernel::memory::read_long_cstr(memory, args[1]));
                if write_cstr(memory, args[0], &text).is_some() {
                    ApiOutcome::new(args[0], count)
                } else {
                    ApiOutcome::new(0, count)
                }
            }
            "lstrcpynA" => {
                let max = args[2] as usize;
                let mut text = read_ansi(memory, args[1], max);
                if text.len() >= max.saturating_sub(1) {
                    text.truncate(max.saturating_sub(1));
                }
                if write_cstr(memory, args[0], &text).is_some() {
                    ApiOutcome::new(args[0], count)
                } else {
                    ApiOutcome::new(0, count)
                }
            }
            // CompareStringA's order (lstrcmpiA without case), -1 0 1, a
            // NULL before every string (#700).
            "lstrcmpA" | "lstrcmpiA" => {
                let flags = if name == "lstrcmpiA" { collate::nls::NORM_IGNORECASE } else { 0 };
                let read = |va: u32| unicode::ansi_to_wide(&read_cstr(memory, va));
                ApiOutcome::new(unicode::lstrcmp(args[0], args[1], read, flags), count)
            }

            "GetLocaleInfoA" => ApiOutcome::new(modern::get_locale_info(ctx, memory, args[0], args[1], args[2], args[3], false), count),
            "GetTimeFormatA" | "GetDateFormatA" => {
                if args[5] > 0 && args[4] != 0 {
                    let _ = write_cstr(memory, args[4], b"12:00");
                }
                ApiOutcome::new(5, count)
            }
            "GetLocalTime" => {
                // SYSTEMTIME is eight WORDs; Notepad only formats it on print paths.
                if args[0] != 0 {
                    let _ = memory.write_bytes(args[0], &[0u8; 16]);
                }
                ApiOutcome::new(0, count)
            }

            "CreateFileA" => {
                let handle = ctx.shared.borrow_mut().alloc_handle();
                ApiOutcome::new(handle, count)
            }
            "_lcreat" | "_lopen" => {
                let handle = ctx.shared.borrow_mut().alloc_handle();
                ApiOutcome::new(handle, count)
            }
            "_lclose" | "FindClose" | "DeleteFileA" => ApiOutcome::new(0, count),
            "_lwrite" => ApiOutcome::new(args[2], count),
            "_lread" | "_llseek" => ApiOutcome::new(0, count),
            "FindFirstFileA" => {
                ctx.shared.borrow_mut().last_error = 2;
                ApiOutcome::new(u32::MAX, count)
            }
            _ => return None,
        };
        Some(outcome)
    }

    fn wide_len(memory: &mut dyn GuestMemory, va: u32) -> u32 {
        const MAX_WIDE_CHARS: u32 = 1 << 20;
        for index in 0..MAX_WIDE_CHARS {
            let Some(bytes) = memory.read_bytes(va.wrapping_add(index * 2), 2) else {
                return index;
            };
            if bytes.len() < 2 || bytes[0] == 0 && bytes[1] == 0 {
                return index;
            }
        }
        MAX_WIDE_CHARS
    }

    fn write_file(
        memory: &mut dyn GuestMemory,
        args: &[u32],
        count: usize,
    ) -> ApiOutcome {
        let handle = args[0];
        let buffer = args[1];
        let length = args[2];
        let bytes_written = args[3];
        if handle == 0 || length > 16 * 1024 * 1024 {
            return ApiOutcome::new(0, count);
        }
        let Some(bytes) = memory.read_bytes(buffer, length as usize) else {
            return ApiOutcome::new(0, count);
        };
        {
            use std::io::Write;
            let mut stdout = std::io::stdout().lock();
            if stdout
                .write_all(&bytes)
                .and_then(|()| stdout.flush())
                .is_err()
            {
                return ApiOutcome::new(0, count);
            }
        }
        if bytes_written != 0 && memory.write_u32(bytes_written, length).is_none() {
            return ApiOutcome::new(0, count);
        }
        ApiOutcome::new(1, count)
    }
}

// ── SHELL32 ────────────────────────────────────────────────────────────────

mod shell32 {

    #[allow(unused_imports)]

    use crate::platform as std;

    #[allow(unused_imports)]

    use crate::platform::prelude::*;
    use super::*;

    pub(super) fn arg_count(name: &str) -> Option<usize> {
        Some(match name {
            "DragFinish" => 1,
            "DragAcceptFiles" => 2,
            "DragQueryFileA" => 4,
            "ShellAboutA" => 4,
            "ShellExecuteA" => 6,
            "Shell_NotifyIcon" | "Shell_NotifyIconA" => 2,
            _ => return None,
        })
    }

    pub(super) fn dispatch(
        ctx: &ApiContext,
        memory: &mut dyn GuestMemory,
        name: &ImportName,
        args: &[u32],
    ) -> Option<ApiOutcome> {
        let name = name_of(name)?;
        let count = arg_count(name)?;
        if args.len() < count {
            return None;
        }
        let value = match name {
            "Shell_NotifyIcon" | "Shell_NotifyIconA" => crate::win32::notifyicon::shell_notify_icon(ctx, memory, args[0], args[1], false),
            "DragQueryFileA" => crate::win32::clipboard::drag_query_file(ctx, memory, args[0], args[1], args[2], args[3], false),
            "DragAcceptFiles" => {
                crate::win32::clipboard::drag_accept_files(ctx, args[0], args[1] != 0);
                0
            }
            "DragFinish" => {
                if args[0] != 0 {
                    ctx.shared.borrow_mut().heap.global_free(args[0]);
                }
                0
            }
            "ShellAboutA" => 0,
            "ShellExecuteA" => {
                // (hwnd, verb, file, parameters, directory, show): programs
                // start (asking to elevate them when they need it, or the
                // verb is "runas"); other files have nothing to open them.
                let read = |memory: &mut dyn GuestMemory, va: u32| if va == 0 { Vec::new() } else { read_cstr(memory, va) };
                let (verb, file, parameters, directory) = (read(memory, args[1]), read(memory, args[2]), read(memory, args[3]), read(memory, args[4]));
                // (The file and the folder: paths, from the code page, #706.)
                let (file, directory) = (crate::win32::crt::path_in(ctx, memory, file), crate::win32::crt::path_in(ctx, memory, directory));
                // (The parameters as the child's command line is kept: UTF-8, #726.)
                let parameters = crate::win32::crt::path_in(ctx, memory, parameters);
                if crate::win32::explorer::shell_execute(ctx, &verb, &file, &directory) {
                    // A folder: the shell's folder window (#122).
                    return Some(ApiOutcome::new(42, count));
                }
                // A document: the program associated with it opens it.
                let (opened, parameters) = crate::win32::assoc::for_shell_execute(ctx, &verb, &file, &parameters);
                // A picture no program that is there opens: the shell's
                // picture viewer (#1031).
                if crate::win32::explorer::open_picture(ctx, &verb, &file, &directory, &opened) {
                    return Some(ApiOutcome::new(42, count));
                }
                let file = opened;
                let opens = verb.is_empty() || verb.eq_ignore_ascii_case(b"open") || verb.eq_ignore_ascii_case(b"runas");
                if opens && crate::win32::sync::is_program(&file) {
                    let started = crate::win32::sync::shell_start(ctx, memory, &verb, &file, &parameters, &directory);
                    let (value, error) = crate::win32::security::elevation::shell_execute_result(started.map(|_| ()));
                    if error != 0 {
                        ctx.shared.borrow_mut().last_error = error;
                    }
                    value
                } else if crate::win32::explorer::offer_url_choice(ctx, &verb, &file) {
                    // The shell asks which registered program opens it (#593).
                    42
                } else if crate::win32::assoc::unopened_url(&file) {
                    ctx.shared.borrow_mut().last_error = 1155; // ERROR_NO_ASSOCIATION
                    31 // SE_ERR_NOASSOC
                } else {
                    42
                }
            }
            _ => return None,
        };
        Some(ApiOutcome::new(value, count))
    }
}

// ── SHLWAPI ────────────────────────────────────────────────────────────────

mod shlwapi {

    #[allow(unused_imports)]

    use crate::platform as std;

    #[allow(unused_imports)]

    use crate::platform::prelude::*;
    use super::*;

    pub(super) fn arg_count(name: &str) -> Option<usize> {
        Some(match name {
            "SHRegGetBoolUSValueA" => 4,
            "StrStrIA" | "StrStrIW" | "StrStrW" => 2,
            _ => return None,
        })
    }

    pub(super) fn dispatch(
        _ctx: &ApiContext,
        memory: &mut dyn GuestMemory,
        name: &ImportName,
        args: &[u32],
    ) -> Option<ApiOutcome> {
        let name = name_of(name)?;
        let count = arg_count(name)?;
        if args.len() < count {
            return None;
        }

        let outcome = match name {
            "SHRegGetBoolUSValueA" => {
                // IE only reads optional UI flags here. The caller supplies the
                // default, which is the honest result when no registry exists.
                ApiOutcome::new(args[3], count)
            }
            "StrStrIA" => {
                let haystack = read_cstr(memory, args[0]);
                let needle = read_cstr(memory, args[1]);
                if needle.is_empty() {
                    return Some(ApiOutcome::new(args[0], count));
                }
                let found = haystack.windows(needle.len()).position(|window| {
                    window
                        .iter()
                        .zip(needle.iter())
                        .all(|(left, right)| left.eq_ignore_ascii_case(right))
                });
                match found {
                    Some(index) => ApiOutcome::new(args[0].wrapping_add(index as u32), count),
                    None => ApiOutcome::new(0, count),
                }
            }
            // (string, search): where the search first is, or NULL (also for
            // an empty search); StrStrIW ignoring case.
            "StrStrW" | "StrStrIW" => {
                if args[0] == 0 || args[1] == 0 {
                    return Some(ApiOutcome::new(0, count));
                }
                let haystack = crate::win32::unicode::read_wstr(memory, args[0]);
                let needle = crate::win32::unicode::read_wstr(memory, args[1]);
                match find_wide(&haystack, &needle, name == "StrStrIW") {
                    Some(index) => ApiOutcome::new(args[0].wrapping_add(2 * index as u32), count),
                    None => ApiOutcome::new(0, count),
                }
            }
            _ => return None,
        };
        Some(outcome)
    }

    /// Where `needle` first is in `haystack` (UTF-16 units), comparing each
    /// character's case-folded form when `ignore_case`; never for an empty
    /// needle.
    pub(super) fn find_wide(haystack: &[u16], needle: &[u16], ignore_case: bool) -> Option<usize> {
        if needle.is_empty() || needle.len() > haystack.len() {
            return None;
        }
        let fold = |unit: u16| {
            if !ignore_case {
                return unit;
            }
            char::from_u32(unit as u32)
                .map(|c| {
                    let mut lower = c.to_lowercase();
                    match (lower.next(), lower.next()) {
                        (Some(l), None) if (l as u32) < 0x1_0000 => l as u32 as u16,
                        _ => unit,
                    }
                })
                .unwrap_or(unit)
        };
        haystack.windows(needle.len()).position(|window| window.iter().zip(needle).all(|(&a, &b)| fold(a) == fold(b)))
    }
}

// ── COMDLG32 ───────────────────────────────────────────────────────────────

mod comdlg32 {

    #[allow(unused_imports)]

    use crate::platform as std;

    #[allow(unused_imports)]

    use crate::platform::prelude::*;
    use super::*;

    pub(super) fn arg_count(name: &str) -> Option<usize> {
        Some(match name {
            "CommDlgExtendedError" => 0,
            "GetSaveFileNameA" | "PageSetupDlgA" | "FindTextA" | "GetOpenFileNameA" => 1,
            "GetFileTitleA" => 3,
            _ => return None,
        })
    }

    pub(super) fn dispatch(
        _ctx: &ApiContext,
        memory: &mut dyn GuestMemory,
        name: &ImportName,
        args: &[u32],
    ) -> Option<ApiOutcome> {
        let name = name_of(name)?;
        let count = arg_count(name)?;
        if args.len() < count {
            return None;
        }
        let outcome = match name {
            "GetSaveFileNameA" | "GetOpenFileNameA" => ApiOutcome::new(
                crate::win32::filedlg::get_file_name(_ctx, memory, args[0], name == "GetSaveFileNameA", false),
                count,
            ),
            "PageSetupDlgA" | "FindTextA" => ApiOutcome::new(0, count),
            "GetFileTitleA" => {
                let source = read_cstr(memory, args[0]);
                let title = source
                    .rsplit(|byte| *byte == b'\\' || *byte == b'/')
                    .next()
                    .unwrap_or(&source)
                    .to_vec();
                let mut title = title;
                title.truncate(args[2].saturating_sub(1) as usize);
                let _ = write_cstr(memory, args[1], &title);
                ApiOutcome::new(title.len() as u32, count)
            }
            "CommDlgExtendedError" => ApiOutcome::new(crate::win32::filedlg::extended_error(_ctx), count),
            _ => return None,
        };
        Some(outcome)
    }
}

/// The messaging calls that reach a window of another process (see
/// `xmsg`): None for this process's own windows.
fn xmsg_dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    use crate::win32::xmsg::{self, Kind, Sent};
    let (count, wide) = match name {
        "SendMessageA" | "SendMessageW" | "PostMessageA" | "PostMessageW" | "SendNotifyMessageA" | "SendNotifyMessageW" => (4, name.ends_with('W')),
        "SendMessageTimeoutA" | "SendMessageTimeoutW" => (7, name.ends_with('W')),
        _ => return None,
    };
    if args.len() < count {
        return None;
    }
    let hwnd = args[0];
    let message = [args[0], args[1], args[2], args[3]];
    let fail = |code: u32, value: u32| {
        ctx.shared.borrow_mut().last_error = code;
        Some(ApiOutcome::new(value, count))
    };
    if user::is_broadcast(hwnd) {
        // A posted broadcast: into the other processes' queues too; this
        // process's own windows are left to the call. (The ways of
        // sending one: `user::broadcast`, #871.)
        // (PostMessageW comes by here again as PostMessageA.)
        if name == "PostMessageA" {
            let _ = xmsg::post(ctx, memory, None, Kind::Posted, wide, [xmsg::BROADCAST, args[1], args[2], args[3]]);
        }
        return None;
    }
    // (Or the call made again for a message on its way to a window that
    // went meanwhile: its thread ended, #857.)
    let target = match xmsg::other_process(ctx, hwnd) {
        Some(target) => target,
        None if name.starts_with("SendMessage") => xmsg::waited_for(ctx, memory.current_thread(), hwnd, args[1])?,
        None => return None,
    };
    match name {
        "PostMessageA" | "PostMessageW" => match xmsg::post(ctx, memory, Some(target), Kind::Posted, wide, message) {
            Ok(()) => Some(ApiOutcome::new(1, count)),
            Err(code) => fail(code, 0),
        },
        "SendNotifyMessageA" | "SendNotifyMessageW" => match xmsg::post(ctx, memory, Some(target), Kind::Notify, wide, message) {
            Ok(()) => Some(ApiOutcome::new(1, count)),
            Err(code) => fail(code, 0),
        },
        // (As measured on Windows, sendmsg.c `process`, #857: when the
        // window, its thread or its process goes while the sender waits,
        // SendMessage gives 0 and leaves the last error alone.)
        "SendMessageA" | "SendMessageW" => match xmsg::send(ctx, memory, target, wide, message, None) {
            Sent::Answered(whole) => Some(ApiOutcome::new(crate::win32::x64::give_back(ctx, whole), count)),
            Sent::Again | Sent::Gone => Some(ApiOutcome::new(0, count)),
            Sent::NoWindow | Sent::TimedOut | Sent::Hung => fail(xmsg::ERROR_INVALID_WINDOW_HANDLE, 0),
        },
        // SendMessageTimeout(window, message, wParam, lParam, flags,
        // timeout, &result): nonzero when answered in time.
        // (A timeout of 0 is no limit, as measured on Windows: #846.)
        _ => match xmsg::send_with(ctx, memory, target, wide, message, args[4], Some(args[5]).filter(|&ms| ms != 0), None) {
            Sent::Answered(whole) => {
                user::write_send_result(memory, args[6], whole);
                Some(ApiOutcome::new(1, count))
            }
            Sent::Again => Some(ApiOutcome::new(0, count)),
            // The window, its thread or its process went meanwhile: 1
            // with a result of 0; with SMTO_ERRORONEXIT 0 and
            // ERROR_INVALID_WINDOW_HANDLE.
            Sent::Gone if args[4] & user::SMTO_ERRORONEXIT == 0 => {
                user::write_send_result(memory, args[6], 0);
                Some(ApiOutcome::new(1, count))
            }
            // SMTO_ABORTIFHUNG and a thread that is not responding: 0, the
            // last error as it was (#871).
            Sent::Hung => {
                user::write_send_result(memory, args[6], 0);
                Some(ApiOutcome::new(0, count))
            }
            // (The result is 0 when the call fails, as on Windows.)
            Sent::TimedOut => {
                user::write_send_result(memory, args[6], 0);
                fail(xmsg::ERROR_TIMEOUT, 0)
            }
            Sent::NoWindow | Sent::Gone => {
                user::write_send_result(memory, args[6], 0);
                fail(xmsg::ERROR_INVALID_WINDOW_HANDLE, 0)
            }
        },
    }
}

/// A system service running (`nt.in_service`), until dropped: then what
/// was there before (services call services).
struct ServiceMark {
    shared: Rc<RefCell<SharedState>>,
    outer: bool,
}

impl ServiceMark {
    fn enter(ctx: &ApiContext) -> Self {
        let outer = std::mem::replace(&mut ctx.shared.borrow_mut().nt.in_service, true);
        Self { shared: ctx.shared.clone(), outer }
    }
}

impl Drop for ServiceMark {
    fn drop(&mut self) {
        self.shared.borrow_mut().nt.in_service = self.outer;
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::{input_delay_take, is_rust_backed_dll, GuiState, RawInput};

    #[test]
    fn get_command_line_a_gives_best_fits() {
        // #707 (with #726): the command line's narrow form is the code
        // page's with best fits, as WideCharToMultiByte(CP_ACP, 0) gives it.
        use crate::kernel::syscall::ImportPolicy;
        assert_eq!(super::Win32Imports.narrow("a.exe Żółw 漢.txt"), b"a.exe Z\xF3lw ?.txt");
    }

    #[test]
    fn a_heap_block_is_the_size_asked_for_and_takes_16_byte_units() {
        // #656: HeapSize, GlobalSize and _msize give the size asked for;
        // the block takes it rounded up to 16 bytes, room it can grow
        // into where it is.
        let heap = crate::win32::GuestHeap::default();
        let a = heap.alloc(42).unwrap();
        let b = heap.alloc(0).unwrap();
        let c = heap.alloc(1).unwrap();
        assert_eq!((heap.size_of(a), heap.extent_of(a)), (Some(42), Some(48)));
        assert_eq!((heap.size_of(b), heap.extent_of(b)), (Some(0), Some(16)), "0 bytes: a block of its own");
        assert_eq!(b, a + 48);
        assert_eq!(c, b + 16);
        assert_eq!(heap.blocks(), vec![(a, 48), (b, 16), (c, 16)], "what each takes");
        assert_eq!(heap.block_containing(a + 47), Some(a));
        // In place up to what it takes, not past it.
        assert!(heap.resize_in_place(a, 48));
        assert_eq!(heap.size_of(a), Some(48));
        assert!(heap.resize_in_place(a, 3));
        assert_eq!(heap.size_of(a), Some(3));
        assert!(!heap.resize_in_place(a, 49));
        assert_eq!(heap.size_of(a), Some(3), "unchanged");
        assert!(!heap.resize_in_place(a + 16, 1), "no block there");
        // Freed, its whole extent is free again.
        assert!(heap.free(a));
        assert_eq!(heap.size_of(a), None);
        assert_eq!(heap.alloc(48), Some(a));
    }

    #[test]
    fn the_runner_tells_a_program_of_the_host_processors_its_threads_run_on() {
        use super::{runner_processors, RUNNER_MOST_PROCESSORS};
        // OTW_PARALLEL_THREADS=1: each guest thread on a host thread of its
        // own. Told of one, VLC decoded H.264 on one thread (#435).
        assert_eq!(runner_processors(Some("1"), 4), 4);
        assert_eq!(runner_processors(Some("yes"), 2), 2);
        // At most eight, however many the host has.
        assert_eq!(runner_processors(Some("1"), 20), RUNNER_MOST_PROCESSORS);
        assert_eq!(RUNNER_MOST_PROCESSORS, 8);
        // Never none.
        assert_eq!(runner_processors(Some("1"), 0), 1);
        // Taking turns on one host thread (unset or "0"): one, whatever
        // the host has.
        assert_eq!(runner_processors(None, 20), 1);
        assert_eq!(runner_processors(Some("0"), 20), 1);
    }

    #[test]
    fn a_new_process_starts_with_the_machine_s_processors() {
        // (The unit tests run without OTW_PARALLEL_THREADS: one.)
        assert_eq!(super::SharedState::default().processors, super::machine_processors());
        if std::env::var_os("OTW_PARALLEL_THREADS").is_none() {
            assert_eq!(super::machine_processors(), 1);
        }
    }

    #[test]
    fn a_dll_name_is_lowered_without_allocating() {
        use super::{api_set_host, AsciiLower};
        // Every system call's dispatch looks its DLL's name up several
        // times; each `to_ascii_lowercase` was a heap allocation (#390).
        let (found, made) = crate::kernel::sized::TestHeap::counted(|| {
            let lower = AsciiLower::new("API-MS-Win-Core-Synch-L1-2-0.DLL");
            (lower.as_str() == "api-ms-win-core-synch-l1-2-0.dll", api_set_host("KernelBase.dll"), api_set_host("api-ms-win-crt-math-l1-1-0.dll"))
        });
        assert_eq!(found, (true, Some("KERNEL32.dll"), Some("ucrtbase.dll")));
        assert_eq!(made, 0);
        assert_eq!(crate::kernel::sized::TestHeap::counted(|| api_set_host("USER32.dll")), (None, 0));
        assert_eq!(crate::kernel::sized::TestHeap::counted(|| crate::win32::ole::arg_count("KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("GetTickCount".into())).is_none()).0, true);
        // Past the inline buffer: still lowered, on the heap.
        let long = "X".repeat(AsciiLower::INLINE + 1);
        assert_eq!(&*AsciiLower::new(&long), "x".repeat(AsciiLower::INLINE + 1));
        assert_eq!(AsciiLower::new("Ünï.DLL").as_str(), "Ünï.dll", "non-ASCII stays as it is");
    }

    #[test]
    fn otw_fail_api_names_a_function_and_its_value() {
        use super::fail_api::{injected, parse};
        use crate::kernel::pe::ImportName;
        assert_eq!(parse("CreateILockBytesOnHGlobal=0x80004005"), Some(("CreateILockBytesOnHGlobal".into(), 0x8000_4005)));
        assert_eq!(parse("GetVersion=42"), Some(("GetVersion".into(), 42)));
        // Not Name=value, or a value that is no number: nothing fails.
        for bad in ["", "GetVersion", "GetVersion=", "GetVersion=0x", "GetVersion=0xZZ", "GetVersion=-1", "GetVersion=x"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        let spec = parse("GetVersion=7");
        let by_name = |n: &str| ImportName::ByName(n.into());
        assert_eq!(injected(spec.as_ref(), &by_name("GetVersion")), Some(7));
        assert_eq!(injected(spec.as_ref(), &by_name("GetVersionExA")), None);
        assert_eq!(injected(spec.as_ref(), &ImportName::Ordinal(7)), None);
        assert_eq!(injected(None, &by_name("GetVersion")), None);
    }

    #[test]
    fn the_64_bit_unwinder_is_implemented() {
        // NTDLL's export table lists what has an implementation: programs
        // look these up there (and their imports are not missing).
        use crate::kernel::pe::ImportName;
        for name in ["RtlLookupFunctionEntry", "RtlVirtualUnwind", "RtlCaptureContext", "RtlUnwindEx"] {
            assert!(super::has_implementation("ntdll.dll", &ImportName::ByName(name.into())), "{name}");
            assert!(super::has_implementation("KERNEL32.dll", &ImportName::ByName(name.into())), "{name}");
        }
    }

    #[test]
    fn functions_64_bit_programs_call_by_another_name_are_implemented() {
        // x64 serves SetWindowLongPtrW by SetWindowLongW: the runner's
        // "missing implementations" line must not list it (#768).
        use crate::kernel::pe::ImportName;
        for name in [
            "GetWindowLongPtrW", "GetWindowLongPtrA", "SetWindowLongPtrW", "SetWindowLongPtrA",
            "GetClassLongPtrW", "GetClassLongPtrA", "SetClassLongPtrW", "SetClassLongPtrA",
        ] {
            assert!(super::has_implementation("USER32.dll", &ImportName::ByName(name.into())), "{name}");
        }
        assert!(!super::has_implementation("USER32.dll", &ImportName::ByName("SetWindowLongPtrX".into())));
    }

    #[test]
    fn str_str_w_finds_with_and_without_case() {
        let w = |t: &str| t.encode_utf16().collect::<Vec<u16>>();
        let find = super::shlwapi::find_wide;
        assert_eq!(find(&w("Mozilla Firefox"), &w("FIREFOX"), true), Some(8));
        assert_eq!(find(&w("Mozilla Firefox"), &w("FIREFOX"), false), None);
        assert_eq!(find(&w("Mozilla Firefox"), &w("Fire"), false), Some(8));
        assert_eq!(find(&w("ŻÓŁW"), &w("żół"), true), Some(0));
        assert_eq!(find(&w("abc"), &w(""), true), None);
        assert_eq!(find(&w("ab"), &w("abc"), true), None);
    }

    #[test]
    fn nt_programs_run_under_wow64() {
        struct One(std::collections::BTreeMap<u32, u8>);
        impl super::GuestMemory for One {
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
        }
        let ctx = super::ApiContext::default();
        let mut memory = One(Default::default());
        let wow64 = |ctx: &super::ApiContext, memory: &mut One| {
            super::nt::call(ctx, memory, "IsWow64Process", &[u32::MAX as u64, 0x100]);
            super::GuestMemory::read_u32(memory, 0x100)
        };
        // A Windows 95 program: no WOW64.
        assert_eq!(wow64(&ctx, &mut memory), Some(0));
        ctx.shared.borrow_mut().needs_nt = true;
        assert_eq!(wow64(&ctx, &mut memory), Some(1));
        assert_eq!(super::arg_count("KERNEL32.dll", &super::ImportName::ByName("IsWow64Process".into())), Some(2));
    }

    #[test]
    fn nt_functions_32_bit_programs_call() {
        let by_name = |name: &str| super::arg_count("KERNEL32.dll", &super::ImportName::ByName(name.into()));
        assert_eq!(by_name("GetFileInformationByHandle"), Some(2));
        assert_eq!(by_name("CreateHardLinkW"), Some(3));
        assert_eq!(by_name("GlobalMemoryStatusEx"), Some(1));
    }

    /// A 32-bit stdcall function pops its arguments: a wrong count leaves
    /// the caller's stack off by four bytes for each one (Notepad++ lost its
    /// saved ESI after DestroyCaret popped one it was never given).
    #[test]
    fn stdcall_argument_counts_match_windows() {
        let count = |dll: &str, name: &str| super::arg_count(dll, &super::ImportName::ByName(name.into()));
        for (dll, name, expected) in [
            ("USER32.dll", "DestroyCaret", 0),
            ("USER32.dll", "HideCaret", 1),
            ("USER32.dll", "CreateCaret", 4),
            ("KERNEL32.dll", "VirtualQuery", 3),
            ("KERNEL32.dll", "FreeLibraryAndExitThread", 2),
            ("KERNEL32.dll", "UnregisterApplicationRestart", 0),
            ("KERNEL32.dll", "WriteProfileSectionA", 2),
            ("KERNEL32.dll", "WriteProfileSectionW", 2),
            ("KERNEL32.dll", "WritePrivateProfileSectionW", 3),
            // COMCTL32's: `otw-vm`'s `leaves::tests` (#405).
        ] {
            assert_eq!(count(dll, name), Some(expected), "{dll}!{name}");
        }
    }

    /// Win95 Notepad loads a file and calls it binary unless lstrlenA of
    /// the text is the file's size: a 10 KB INF file must measure 10 KB.
    #[test]
    fn ansi_string_functions_take_strings_longer_than_a_page() {
        #[derive(Default)]
        struct Sparse(std::collections::BTreeMap<u32, u8>);
        impl super::GuestMemory for Sparse {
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
        }
        let ctx = super::ApiContext::default();
        let mut memory = Sparse::default();
        let text = vec![b'x'; 10452];
        let _ = super::GuestMemory::write_bytes(&mut memory, 0x0080_2010, &[&text[..], b"\0"].concat());
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
            super::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &super::ImportName::ByName(name.into()), args, 0)
                .expect(name)
                .value
        };
        assert_eq!(call(&mut memory, "lstrlenA", &[0x0080_2010]), 10452);
        call(&mut memory, "lstrcpyA", &[0x0090_0000, 0x0080_2010]);
        assert_eq!(call(&mut memory, "lstrlenA", &[0x0090_0000]), 10452);
        call(&mut memory, "lstrcatA", &[0x0090_0000, 0x0080_2010]);
        assert_eq!(call(&mut memory, "lstrlenA", &[0x0090_0000]), 2 * 10452);
    }

    /// cubeb (Firefox's audio library) turns the device ID it is given into
    /// a wide string, and a null ID (the default device) must come back as
    /// no string: Windows fails a conversion of no string, or of 0 bytes,
    /// with ERROR_INVALID_PARAMETER. An empty string instead made it ask
    /// for the device "" and the page's <audio> stayed silent (#145).
    #[test]
    fn converting_no_string_fails_rather_than_giving_an_empty_one() {
        #[derive(Default)]
        struct Sparse(std::collections::BTreeMap<u32, u8>);
        impl super::GuestMemory for Sparse {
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
        }
        let ctx = super::ApiContext::default();
        let mut memory = Sparse::default();
        let _ = super::GuestMemory::write_bytes(&mut memory, 0x1000, b"{0.0.0}\0");
        let _ = super::GuestMemory::write_bytes(&mut memory, 0x2000, &[b'a', 0, b'b', 0, 0, 0]);
        let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
            super::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &super::ImportName::ByName(name.into()), args, 0)
                .expect(name)
                .value
        };
        let error = || ctx.shared.borrow().last_error;
        const CP_UTF8: u32 = 65001;
        // MultiByteToWideChar(code page, flags, source, bytes, destination, units)
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0, u32::MAX, 0, 0]), 0);
        assert_eq!(error(), 87);
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0x1000, 0, 0, 0]), 0);
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0x1000, u32::MAX, 0, 0]), 8);
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0x1000, u32::MAX, 0x3000, 8]), 8);
        assert_eq!(super::GuestMemory::read_bytes(&mut memory, 0x3000, 4), Some(vec![b'{', 0, b'0', 0]));
        // The flags, as WCTOMB.EXE measured them on Windows Server 2025
        // (10.0.26100.34034, windows-oracle runs 50307884638 and
        // 50309333321: mb-utf8-precomposed, -composite, -both, -glyphs,
        // -errinvalid, -badflag and the mb-1252- ones), #826: UTF-8 takes
        // MB_PRECOMPOSED, MB_COMPOSITE (both together too),
        // MB_USEGLYPHCHARS and MB_ERR_INVALID_CHARS; a flag there is not
        // is ERROR_INVALID_FLAGS.
        const MB_PRECOMPOSED: u32 = 1;
        for flags in [MB_PRECOMPOSED, 2, 3, 4, 8] {
            assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, flags, 0x1000, u32::MAX, 0, 0]), 8, "{flags}");
        }
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0x10, 0x1000, u32::MAX, 0, 0]), 0);
        assert_eq!(error(), 1004, "ERROR_INVALID_FLAGS");
        // A code page takes each of them but not MB_PRECOMPOSED and
        // MB_COMPOSITE together.
        for flags in [MB_PRECOMPOSED, 2, 4, 8] {
            assert_eq!(call(&mut memory, "MultiByteToWideChar", &[1252, flags, 0x1000, u32::MAX, 0, 0]), 8, "{flags}");
        }
        for flags in [3, 0x10] {
            ctx.shared.borrow_mut().last_error = 0;
            assert_eq!(call(&mut memory, "MultiByteToWideChar", &[1252, flags, 0x1000, u32::MAX, 0, 0]), 0, "{flags}");
            assert_eq!(error(), 1004, "{flags}");
        }
        // MB_USEGLYPHCHARS: an OEM code page's control bytes as the
        // characters they are drawn as (mb-437-glyphs, mb-oemcp-glyphs,
        // mb-850-glyphs; with MB_PRECOMPOSED or MB_ERR_INVALID_CHARS
        // too), not Windows-1252's or UTF-8's (mb-1252-glyphs,
        // mb-utf8-glyphs).
        let _ = super::GuestMemory::write_bytes(&mut memory, 0x6000, b"\x01\x07\x0F\x14\x15\x1F\x7F");
        let glyphs: Vec<u8> = [0x263Au16, 0x2022, 0x263C, 0xB6, 0xA7, 0x25BC, 0x2302].iter().flat_map(|u| u.to_le_bytes()).collect();
        let plain: Vec<u8> = [1u16, 7, 0x0F, 0x14, 0x15, 0x1F, 0x7F].iter().flat_map(|u| u.to_le_bytes()).collect();
        for (code_page, flags, expected) in
            [(437, 4, &glyphs), (1, 4, &glyphs), (850, 4, &glyphs), (437, 5, &glyphs), (437, 12, &glyphs), (437, 0, &plain), (1252, 4, &plain), (CP_UTF8, 4, &plain)]
        {
            assert_eq!(call(&mut memory, "MultiByteToWideChar", &[code_page, flags, 0x6000, 7, 0x7000, 16]), 7, "{code_page} {flags}");
            assert_eq!(super::GuestMemory::read_bytes(&mut memory, 0x7000, 14).as_ref(), Some(expected), "{code_page} {flags}");
        }
        // OemToCharW the same (oemtocharw-glyphs).
        let _ = super::GuestMemory::write_bytes(&mut memory, 0x6000, b"\x01\x07\x0F\x14\x15\x1F\x7F\x80\0");
        let user = super::dispatch_with_memory(&ctx, &mut memory, "USER32.dll", &super::ImportName::ByName("OemToCharW".into()), &[0x6000, 0x7000], 0);
        assert_eq!(user.map(|outcome| outcome.value), Some(1));
        assert_eq!(super::GuestMemory::read_bytes(&mut memory, 0x7000, 18), Some([glyphs.as_slice(), &[0xC7, 0, 0, 0]].concat()));
        // An invalid sequence: U+FFFD, or with MB_ERR_INVALID_CHARS an
        // error (ERROR_NO_UNICODE_TRANSLATION).
        let _ = super::GuestMemory::write_bytes(&mut memory, 0x4000, b"a\xC3(b\0");
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 0, 0x4000, u32::MAX, 0x5000, 16]), 5);
        assert_eq!(super::GuestMemory::read_bytes(&mut memory, 0x5000, 4), Some(vec![b'a', 0, 0xFD, 0xFF]));
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[CP_UTF8, 8, 0x4000, u32::MAX, 0x5000, 16]), 0);
        assert_eq!(error(), 1113, "ERROR_NO_UNICODE_TRANSLATION");
        // The ANSI code page takes its flags (MB_PRECOMPOSED).
        assert_eq!(call(&mut memory, "MultiByteToWideChar", &[0, MB_PRECOMPOSED, 0x1000, u32::MAX, 0, 0]), 8);
        // WideCharToMultiByte(code page, flags, source, units, destination, bytes, default, used)
        assert_eq!(call(&mut memory, "WideCharToMultiByte", &[CP_UTF8, 0, 0, u32::MAX, 0, 0, 0, 0]), 0);
        assert_eq!(error(), 87);
        assert_eq!(call(&mut memory, "WideCharToMultiByte", &[CP_UTF8, 0, 0x2000, 0, 0, 0, 0, 0]), 0);
        assert_eq!(call(&mut memory, "WideCharToMultiByte", &[CP_UTF8, 0, 0x2000, u32::MAX, 0, 0, 0, 0]), 3);
    }

    #[test]
    fn free_library_and_exit_thread_ends_the_thread() {
        struct Blank;
        impl super::GuestMemory for Blank {
            fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
                Some(vec![0; len])
            }
            fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
                Some(())
            }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
                Some(())
            }
        }
        let ctx = super::ApiContext::default();
        let name = super::ImportName::ByName("FreeLibraryAndExitThread".into());
        let outcome = super::dispatch_with_memory(&ctx, &mut Blank, "KERNEL32.dll", &name, &[0x1000_0000, 7], 0)
            .expect("FreeLibraryAndExitThread is implemented");
        assert_eq!(outcome.exit_code, Some(7));
        assert_eq!(outcome.arg_count, 2);
    }

    #[test]
    fn rust_backed_dlls_are_excluded_from_companion_mapping() {
        for name in ["WSOCK32.dll", "wsock32.DLL", "WINSOCK.DLL", "MSVCRT20.dll"] {
            assert!(is_rust_backed_dll(name), "{name} must stay Rust-backed");
        }
        for name in ["MFC30.DLL", "MFCO30.DLL", "USER32.dll", "HELLO.EXE"] {
            assert!(!is_rust_backed_dll(name), "{name} is not a Rust-backed DLL");
        }
    }

    #[test]
    fn input_notes_how_long_it_waited_for_the_program() {
        // The profile reports how long keys and clicks wait in a
        // program's queue: from when the queue stopped being empty to when
        // the program took the event.
        let mut gui = GuiState::default();
        gui.push_input(RawInput::Key { vk: 0x41, down: true, ch: Some(0x61), origin: None, given: None });
        gui.push_input(RawInput::Key { vk: 0x41, down: false, ch: None, origin: None, given: None });
        assert!(gui.input_since.is_some());
        let _ = input_delay_take();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(matches!(gui.pop_input(), Some(RawInput::Key { down: true, .. })));
        assert!(gui.input_since.is_some(), "the next one waits from now");
        assert!(matches!(gui.pop_input(), Some(RawInput::Key { down: false, .. })));
        assert!(gui.input_since.is_none());
        assert_eq!(gui.pop_input(), None);
        let (count, total, longest) = input_delay_take();
        // (Other tests' programs may take input meanwhile.)
        assert!(count >= 2 && longest >= 2000 && total >= longest, "{count} {total} {longest}");
    }
}

