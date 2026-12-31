//! `GetFileType`, `FlushFileBuffers` and `_open_osfhandle` across OTW's
//! file-like handles and objects that are no file (#2594).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{guest_string, Calls, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const OUT: u64 = 0x2000;
const TEXT: u64 = 0x3000;
const FIND_DATA: u64 = 0x4000;
const OA: u64 = 0x5000;
const USTR: u64 = 0x5100;
const UBUF: u64 = 0x5200;
const IOSB: u64 = 0x5300;
const WORKER: u32 = 0x40_2000;
const SENTINEL: u32 = 0xDEAD;
const ERROR_INVALID_HANDLE: u32 = 6;

fn image(m: &mut dyn GuestMemory) {
    const PEB: u32 = 0x5000;
    const IMAGE: u32 = 0x40_0000;
    const ENTRY: u32 = 0x1234;
    let teb = m.current_tib();
    if m.ptr_size() == 8 {
        m.write_bytes(teb + 0x60, &u64::from(PEB).to_le_bytes()).unwrap();
        m.write_bytes(PEB + 0x10, &u64::from(IMAGE).to_le_bytes()).unwrap();
    } else {
        m.write_u32(teb + 0x30, PEB).unwrap();
        m.write_u32(PEB + 8, IMAGE).unwrap();
    }
    m.write_u32(IMAGE + 0x3C, 0x80).unwrap();
    m.write_u32(IMAGE + 0x80 + 0x28, ENTRY).unwrap();
}

struct Probe {
    ctx: ApiContext,
    m: Calls,
    x64: bool,
}

impl Probe {
    fn new(x64: bool) -> Self {
        let ctx = ApiContext::default();
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = x64;
            shared.needs_nt = true;
            shared.pid = pid;
        }
        let mut m = Calls::new(Sparse::new(if x64 { 8 } else { 4 }));
        image(&mut m);
        Self { ctx, m, x64 }
    }

    fn set_error(&mut self, error: u32) {
        self.ctx.set_thread_error(&mut self.m, self.x64, error);
    }

    fn last_error(&mut self) -> u32 {
        self.call_raw("KERNEL32.dll", "GetLastError", &[]) as u32
    }

    fn call_raw(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = self.ctx.call(&mut self.m, dll, &import, &Args::from_wide(args, self.x64), 0).unwrap_or_else(|| panic!("{dll}!{name}"));
        if self.x64 { outcome.wide.unwrap_or(u64::from(outcome.value)) } else { u64::from(outcome.value) }
    }

    fn call(&mut self, dll: &str, name: &str, args: &[u64], before: u32) -> (u64, u32) {
        self.set_error(before);
        let v = self.call_raw(dll, name, args);
        let e = self.last_error();
        (v, e)
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        self.call_raw("KERNEL32.dll", name, args)
    }

    fn value(&self, v: i64) -> u64 {
        if self.x64 { v as u64 } else { u64::from(v as u32) }
    }

    fn out(&mut self, offset: u64) -> u64 {
        self.m.read_ptr_at(OUT + offset).unwrap()
    }

    fn text_a(&mut self, at: u64, s: &str) -> u64 {
        self.m.write_bytes_at(at, &guest_string("CreateFileA", s)).unwrap();
        at
    }

    fn text_w(&mut self, at: u64, s: &str) -> u64 {
        self.m.write_bytes_at(at, &guest_string("CreateFileW", s)).unwrap();
        at
    }

    fn oa(&mut self, root: u64, path: &str) -> u64 {
        let ptr = u64::from(self.m.ptr_size());
        let units: Vec<u16> = path.encode_utf16().collect();
        let bytes: Vec<u8> = units.iter().copied().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes_at(UBUF, &bytes).unwrap();
        let len = (units.len() * 2) as u32;
        self.m.write_u32_at(USTR, len | ((len + 2) << 16)).unwrap();
        self.m.write_ptr_at(USTR + ptr, UBUF).unwrap();
        self.m.write_bytes_at(OA, &[0; 0x30]).unwrap();
        self.m.write_u32_at(OA, 6 * ptr as u32).unwrap();
        self.m.write_ptr_at(OA + ptr, root).unwrap();
        self.m.write_ptr_at(OA + 2 * ptr, USTR).unwrap();
        OA
    }

    fn open(&mut self, path: &str, access: u64, flags: u64) -> u64 {
        let p = self.text_a(TEXT, path);
        self.k32("CreateFileA", &[p, access, 3, 0, 3, flags, 0])
    }

    fn duplicate(&mut self, handle: u64) -> u64 {
        let me = self.value(-1);
        assert_ne!(self.k32("DuplicateHandle", &[me, handle, me, OUT, 0, 0, 2]), 0);
        self.out(0)
    }

    /// Check `GetFileType` (via KERNEL32 and KERNELBASE, with last error 0
    /// and `SENTINEL` beforehand) and `_open_osfhandle` for a valid file-like
    /// handle of `want_type` (1, 2 or 3).
    fn check_file(&mut self, label: &str, handle: u64, want_type: u64) {
        for dll in ["KERNEL32.dll", "KERNELBASE.dll"] {
            assert_eq!(
                self.call(dll, "GetFileType", &[handle], 0),
                (want_type, 0),
                "x64 {} {dll} GetFileType({label}, {handle:#x}) after SetLastError(0)",
                self.x64
            );
            assert_eq!(
                self.call(dll, "GetFileType", &[handle], SENTINEL),
                (want_type, SENTINEL),
                "x64 {} {dll} GetFileType({label}, {handle:#x}) keeps last error",
                self.x64
            );
        }
        for crt in ["msvcrt.dll", "ucrtbase.dll"] {
            let fd = self.call_raw(crt, "_open_osfhandle", &[handle, 0]) as u32 as i32;
            assert!(fd >= 0, "x64 {} {crt} _open_osfhandle({label}, {handle:#x}) => {fd}", self.x64);
        }
    }

    /// Check `GetFileType`, `FlushFileBuffers`, `GetCommState` and
    /// `_open_osfhandle` for an object that is no file or no handle: all fail
    /// with `ERROR_INVALID_HANDLE`.
    fn check_no_file(&mut self, label: &str, handle: u64) {
        for dll in ["KERNEL32.dll", "KERNELBASE.dll"] {
            for before in [0, SENTINEL] {
                assert_eq!(
                    self.call(dll, "GetFileType", &[handle], before),
                    (0, ERROR_INVALID_HANDLE),
                    "x64 {} {dll} GetFileType({label}, {handle:#x}) before={before:#x}",
                    self.x64
                );
            }
        }
        assert_eq!(
            self.call("KERNEL32.dll", "FlushFileBuffers", &[handle], SENTINEL),
            (0, ERROR_INVALID_HANDLE),
            "x64 {} FlushFileBuffers({label}, {handle:#x})",
            self.x64
        );
        assert_eq!(
            self.call("KERNEL32.dll", "GetCommState", &[handle, OUT + 0x100], SENTINEL),
            (0, ERROR_INVALID_HANDLE),
            "x64 {} GetCommState({label}, {handle:#x})",
            self.x64
        );
        for crt in ["msvcrt.dll", "ucrtbase.dll"] {
            let errno_at = self.call_raw(crt, "_errno", &[]);
            let dos_at = self.call_raw(crt, "__doserrno", &[]);
            self.m.write_u32_at(errno_at, 0).unwrap();
            self.m.write_u32_at(dos_at, 0).unwrap();
            self.set_error(0);
            let fd = self.call_raw(crt, "_open_osfhandle", &[handle, 0]) as u32 as i32;
            let errno = self.m.read_u32_at(errno_at).unwrap();
            let dos = self.m.read_u32_at(dos_at).unwrap();
            let last = self.last_error();
            assert_eq!(
                (fd, errno, dos, last),
                (-1, 9, ERROR_INVALID_HANDLE, ERROR_INVALID_HANDLE),
                "x64 {} {crt} _open_osfhandle({label}, {handle:#x})",
                self.x64
            );
        }
    }
}

#[test]
fn non_file_objects_and_invalid_handles_answer_unknown_with_invalid_handle() {
    let drive = crate::win32::crt::TestDir::drive("nohandle2594");
    std::fs::create_dir_all(drive.join("sub")).unwrap();
    std::fs::write(drive.join("f.txt"), b"hello").unwrap();

    for x64 in [false, true] {
        let mut p = Probe::new(x64);
        let me = p.value(-1);
        let cur_thread = p.value(-2);

        // Paging-file mapping (`kobj::Object::Section` / `file_mappings`) and
        // file-backed mapping (`shared.file_mappings`), plus tagged low bits.
        let page_map = p.k32("CreateFileMappingA", &[me, 0, 4, 0, 4096, 0]);
        assert_ne!(page_map, 0);
        p.check_no_file("paging-file mapping", page_map);
        p.check_no_file("paging-file mapping+1", page_map | 1);

        let backing = p.open(r"C:\f.txt", 0xC000_0000, 0);
        assert_ne!(backing as u32, u32::MAX);
        let file_map = p.k32("CreateFileMappingA", &[backing, 0, 4, 0, 4, 0]);
        assert_ne!(file_map, 0);
        p.check_no_file("file-backed mapping", file_map);
        p.check_no_file("file-backed mapping+3", file_map | 3);

        // Process and thread handles (duplicated pseudo handles, OpenProcess, CreateThread).
        let proc_dup = p.duplicate(me);
        p.check_no_file("duplicated process", proc_dup);
        let pid = p.k32("GetCurrentProcessId", &[]);
        let proc_open = p.k32("OpenProcess", &[0x1000, 0, pid]);
        assert_ne!(proc_open, 0);
        p.check_no_file("OpenProcess", proc_open);

        let thread_dup = p.duplicate(cur_thread);
        p.check_no_file("duplicated thread", thread_dup);
        let thread_made = p.k32("CreateThread", &[0, 0, u64::from(WORKER), 0, 4, 0]);
        assert_ne!(thread_made, 0);
        p.check_no_file("CreateThread", thread_made);

        // Shared process and thread handles in `kobj` (from another process).
        let my_pid = p.ctx.shared.borrow().pid;
        let kobj_proc = crate::win32::kobj::with(|k| {
            let other = k.new_pid(0, false);
            u64::from(k.create(my_pid, crate::win32::kobj::Object::Process { pid: other }).unwrap())
        });
        p.check_no_file("kobj process handle", kobj_proc);
        let kobj_thread = crate::win32::kobj::with(|k| {
            u64::from(k.create(my_pid, crate::win32::kobj::Object::Thread { id: 999, pid: my_pid }).unwrap())
        });
        p.check_no_file("kobj thread handle", kobj_thread);

        // Tokens: OpenProcessToken, DuplicateToken, DuplicateTokenEx, pseudo tokens (-4..-6).
        assert_eq!(p.call_raw("ADVAPI32.dll", "OpenProcessToken", &[me, 0xA, OUT]), 1);
        let proc_tok = p.out(0);
        p.check_no_file("process token", proc_tok);
        assert_eq!(p.call_raw("ADVAPI32.dll", "DuplicateToken", &[proc_tok, 2, OUT]), 1);
        let dup_tok = p.out(0);
        p.check_no_file("duplicated token", dup_tok);

        // Synchronisation objects: unnamed and named event, mutex, semaphore, waitable timer.
        let event = p.k32("CreateEventA", &[0, 1, 0, 0]);
        p.check_no_file("event", event);
        p.check_no_file("event+2", event | 2);
        let name = p.text_a(TEXT, if x64 { "ev2594w" } else { "ev2594n" });
        let shared_ev = p.k32("CreateEventA", &[0, 1, 0, name]);
        p.check_no_file("named event", shared_ev);

        let mutex = p.k32("CreateMutexA", &[0, 0, 0]);
        p.check_no_file("mutex", mutex);
        let sem = p.k32("CreateSemaphoreA", &[0, 0, 1, 0]);
        p.check_no_file("semaphore", sem);
        let timer = p.k32("CreateWaitableTimerA", &[0, 1, 0]);
        p.check_no_file("waitable timer", timer);

        // Keyed event (`NtCreateKeyedEvent`), job (`CreateJobObjectA`), completion port.
        assert_eq!(p.call_raw("ntdll.dll", "NtCreateKeyedEvent", &[OUT, 0xC000_0000, 0, 0]), 0);
        let keyed = p.out(0);
        p.check_no_file("keyed event", keyed);

        let job = p.k32("CreateJobObjectA", &[0, 0]);
        assert_ne!(job, 0);
        p.check_no_file("job object", job);

        let iocp = p.k32("CreateIoCompletionPort", &[me, 0, 0, 0]);
        assert_ne!(iocp, 0);
        p.check_no_file("completion port", iocp);

        // Open registry key, predefined keys, and KTM registry transaction.
        let subkey = p.text_a(TEXT, "Software");
        assert_eq!(p.call_raw("ADVAPI32.dll", "RegCreateKeyExA", &[0x8000_0001, subkey, 0, 0, 0, 0x2_0019, 0, OUT, 0]), 0);
        let reg_key = p.out(0);
        p.check_no_file("open registry key", reg_key);
        for (kname, root) in [("HKEY_CLASSES_ROOT", 0x8000_0000u64), ("HKEY_CURRENT_USER", 0x8000_0001), ("HKEY_LOCAL_MACHINE", 0x8000_0002), ("HKEY_USERS", 0x8000_0003)] {
            p.check_no_file(kname, root);
        }
        let tx = p.call_raw("KTMW32.dll", "CreateTransaction", &[0, 0, 0, 0, 0, 0, 0]);
        assert!(tx != 0 && tx as u32 != u32::MAX);
        p.check_no_file("KTM transaction", tx);

        // Toolhelp snapshot, power request, window station, desktop.
        let snap = p.k32("CreateToolhelp32Snapshot", &[2, 0]);
        assert_ne!(snap as u32, u32::MAX);
        p.check_no_file("toolhelp snapshot", snap);

        let power = p.k32("PowerCreateRequest", &[0]);
        assert_ne!(power as u32, u32::MAX);
        p.check_no_file("power request", power);

        let winsta = p.call_raw("USER32.dll", "GetProcessWindowStation", &[]);
        assert_ne!(winsta, 0);
        p.check_no_file("window station", winsta);
        let tid = u64::from(p.m.current_thread());
        let desktop = p.call_raw("USER32.dll", "GetThreadDesktop", &[tid]);
        assert_ne!(desktop, 0);
        p.check_no_file("desktop", desktop);

        // NT object directory (`NtOpenDirectoryObject`).
        let oa = p.oa(0, r"\KnownDlls");
        assert_eq!(p.call_raw("ntdll.dll", "NtOpenDirectoryObject", &[OUT, 1, oa]), 0);
        let obj_dir = p.out(0);
        p.check_no_file("object directory", obj_dir);

        // Find-file handle (`FindFirstFileA`) and folder watch (`FindFirstChangeNotificationA`).
        let pat = p.text_a(TEXT, r"C:\*");
        let find = p.k32("FindFirstFileA", &[pat, FIND_DATA]);
        assert_ne!(find as u32, u32::MAX);
        p.check_no_file("FindFirstFile handle", find);
        assert_ne!(p.k32("FindClose", &[find]), 0);

        let root_dir = p.text_a(TEXT, r"C:\sub");
        let notify = p.k32("FindFirstChangeNotificationA", &[root_dir, 0, 1]);
        assert_ne!(notify as u32, u32::MAX);
        p.check_no_file("FindFirstChangeNotification handle", notify);
        assert_ne!(p.k32("FindCloseChangeNotification", &[notify]), 0);

        // Heap, module, GDI and HWND values.
        let heap = p.k32("GetProcessHeap", &[]);
        p.check_no_file("process heap", heap);
        let made_heap = p.k32("HeapCreate", &[0, 0, 0]);
        p.check_no_file("created heap", made_heap);
        p.check_no_file("module base", if x64 { 0x1_4000_0000 } else { 0x40_0000 });
        let brush = p.call_raw("GDI32.dll", "CreateSolidBrush", &[0x0011_2233]);
        p.check_no_file("GDI brush", brush);
        let hwnd = u64::from(p.ctx.shared.borrow_mut().new_hwnd());
        p.check_no_file("HWND", hwnd);

        // Closed file and closed pipe handles.
        assert_ne!(p.k32("CloseHandle", &[backing]), 0);
        p.check_no_file("closed file", backing);
        p.check_no_file("closed file+1", backing | 1);

        // Pseudo handles, NULL, garbage, negative values (-1..-9, -13..-16), and 64-bit high bits.
        p.check_no_file("NULL", 0);
        p.check_no_file("INVALID_HANDLE_VALUE / -1", me);
        p.check_no_file("current thread / -2", cur_thread);
        for neg in (-16..=-3).filter(|n| !(-12..=-10).contains(n)) {
            let v = p.value(neg);
            p.check_no_file(&format!("pseudo {neg}"), v);
        }
        p.check_no_file("garbage 0x12345678", 0x1234_5678);
        if x64 {
            let open_f = p.open(r"C:\f.txt", 0x8000_0000, 0);
            p.check_no_file("zero-extended -1", u64::from(u32::MAX));
            p.check_no_file("zero-extended -2", u64::from(0xFFFF_FFFEu32));
            p.check_no_file("high bit 32 set on valid handle", open_f | (1 << 32));
            p.check_no_file("high sign bit only on valid handle", open_f | (1 << 63));
            p.check_no_file("0xDEADBEEF upper half", open_f | 0xDEAD_BEEF_0000_0000);
            assert_ne!(p.k32("CloseHandle", &[open_f]), 0);
        }
    }
}

#[test]
fn file_like_handles_std_handles_and_mailslots_keep_windows_types_and_errors() {
    let drive = crate::win32::crt::TestDir::drive("filelike2594");
    std::fs::create_dir_all(drive.join("folder")).unwrap();
    std::fs::write(drive.join("data.txt"), b"xyz").unwrap();

    for x64 in [false, true] {
        let mut p = Probe::new(x64);

        // Regular file (and low tag bits) and directory -> FILE_TYPE_DISK (1).
        let file = p.open(r"C:\data.txt", 0xC000_0000, 0);
        p.check_file("file", file, 1);
        for tag in 1..=3 {
            assert_eq!(p.call("KERNEL32.dll", "GetFileType", &[file | tag], SENTINEL), (1, SENTINEL));
        }
        let folder = p.open(r"C:\folder", 0x8000_0000, 0x0200_0000);
        p.check_file("folder", folder, 1);

        // Anonymous pipe ends, named pipe, `\Device\NamedPipe\`, sockets -> FILE_TYPE_PIPE (3).
        assert_ne!(p.k32("CreatePipe", &[OUT, OUT + 8, 0, 0]), 0);
        let (pread, pwrite) = (p.out(0), p.out(8));
        p.check_file("pipe read", pread, 3);
        p.check_file("pipe write", pwrite, 3);

        let pname = p.text_a(TEXT, if x64 { r"\\.\pipe\ft2594w" } else { r"\\.\pipe\ft2594n" });
        let npipe = p.k32("CreateNamedPipeA", &[pname, 3, 0, 1, 512, 512, 0, 0]);
        assert_ne!(npipe as u32, u32::MAX);
        p.check_file("named pipe server", npipe, 3);

        let oa = p.oa(0, r"\Device\NamedPipe\");
        assert_eq!(p.call_raw("ntdll.dll", "NtOpenFile", &[OUT, 0x8010_0000, oa, IOSB, 3, 0x20]), 0);
        let pipe_fs = p.out(0);
        p.check_file("pipe file system", pipe_fs, 3);

        let sock = u64::from(p.ctx.shared.borrow_mut().pinned_stand_in("socket").unwrap());
        p.check_file("socket stand-in", sock, 3);
        let afd = u64::from(p.ctx.shared.borrow_mut().pinned_stand_in("afd").unwrap());
        p.check_file("afd stand-in", afd, 3);

        // NUL -> FILE_TYPE_CHAR (2).
        let nul = p.open("NUL", 0xC000_0000, 0);
        p.check_file("NUL", nul, 2);

        // Standard handles: headless default -> CHAR (2); redirected to file -> DISK (1),
        // pipe -> PIPE (3), NUL -> CHAR (2), non-file -> UNKNOWN (0) + err 6, closed -> UNKNOWN (0) + err 6.
        let std_out = p.value(-11);
        assert_eq!(p.call("KERNEL32.dll", "GetFileType", &[std_out], SENTINEL), (2, SENTINEL));

        assert_ne!(p.k32("SetStdHandle", &[std_out, file]), 0);
        assert_eq!(p.call("KERNEL32.dll", "GetFileType", &[std_out], SENTINEL), (1, SENTINEL));

        assert_ne!(p.k32("SetStdHandle", &[std_out, pwrite]), 0);
        assert_eq!(p.call("KERNEL32.dll", "GetFileType", &[std_out], SENTINEL), (3, SENTINEL));

        assert_ne!(p.k32("SetStdHandle", &[std_out, nul]), 0);
        assert_eq!(p.call("KERNEL32.dll", "GetFileType", &[std_out], SENTINEL), (2, SENTINEL));

        let ev = p.k32("CreateEventA", &[0, 1, 0, 0]);
        assert_ne!(p.k32("SetStdHandle", &[std_out, ev]), 0);
        assert_eq!(p.call("KERNEL32.dll", "GetFileType", &[std_out], SENTINEL), (0, ERROR_INVALID_HANDLE));

        assert_ne!(p.k32("SetStdHandle", &[std_out, 0]), 0);
        assert_eq!(p.call("KERNEL32.dll", "GetFileType", &[std_out], SENTINEL), (0, ERROR_INVALID_HANDLE));

        // Console handles (`AllocConsole`, `CONIN$`, `CONOUT$`, `CreateConsoleScreenBuffer`, `GetStdHandle`).
        assert_ne!(p.k32("AllocConsole", &[]), 0);
        let conin = p.open("CONIN$", 0xC000_0000, 0);
        let conout = p.open("CONOUT$", 0xC000_0000, 0);
        let screen = p.k32("CreateConsoleScreenBuffer", &[0xC000_0000, 3, 0, 1, 0]);
        let con_std = p.k32("GetStdHandle", &[p.value(-10)]);
        p.check_file("CONIN$", conin, 2);
        p.check_file("CONOUT$", conout, 2);
        p.check_file("CreateConsoleScreenBuffer", screen, 2);
        p.check_file("console GetStdHandle(-10)", con_std, 2);
        assert_eq!(p.call("KERNEL32.dll", "GetCommState", &[con_std, OUT + 0x100], SENTINEL), (0, 1));

        // Mailslot (`CreateMailslotW` and writer `CreateFileW`): FILE_TYPE_UNKNOWN (0)
        // with NO_ERROR (0) even after SetLastError(SENTINEL), and refused by _open_osfhandle.
        let mname = p.text_w(TEXT, if x64 { r"\\.\mailslot\ft2594w" } else { r"\\.\mailslot\ft2594n" });
        let slot = p.k32("CreateMailslotW", &[mname, 0, 0, 0]);
        assert_ne!(slot as u32, u32::MAX);
        let mwriter = p.k32("CreateFileW", &[mname, 0x4000_0000, 1, 0, 3, 0, 0]);
        assert_ne!(mwriter as u32, u32::MAX);
        for (mlabel, mh) in [("mailslot", slot), ("mailslot writer", mwriter)] {
            assert_eq!(p.call("KERNEL32.dll", "GetFileType", &[mh], SENTINEL), (0, 0), "x64 {x64} {mlabel}");
            let fd = p.call_raw("ucrtbase.dll", "_open_osfhandle", &[mh, 0]) as u32 as i32;
            assert_eq!(fd, -1, "x64 {x64} _open_osfhandle({mlabel})");
        }

        for h in [mwriter, slot, screen, conout, conin, nul, pipe_fs, npipe, pwrite, pread, folder, file, ev] {
            let _ = p.k32("CloseHandle", &[h]);
        }
    }
}
