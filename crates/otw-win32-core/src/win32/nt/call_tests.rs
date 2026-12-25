//! Tests of the NT layer's functions as programs call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::x64;
use crate::win32::GuestMemory;
use super::exports_tests::{module_handle, proc_address, with_thunks};

/// #522: SpiderMonkey keeps its JIT code above 4 GiB, makes it
/// writable, rewrites it (any thread, for any thread) and makes it
/// executable again. Memory there keeps no protection of its own, but
/// the CPU back end must hear of each change (every CPU drops what it
/// translated of the old code): committing, VirtualProtect and
/// decommitting, as below 4 GiB.
#[test]
fn protection_changes_above_4_gib_reach_the_cpu_back_end() {
    #[derive(Default)]
    struct Space {
        next: u32,
        changed: Vec<(u64, u64)>,
    }
    impl GuestMemory for Space {
        fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
            Some(vec![0; len])
        }
        fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
            Some(())
        }
        fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
            Some(())
        }
        fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
            let at = self.next.max(preferred);
            self.next = at + size;
            Some(at)
        }
        fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
            true
        }
        fn map_shared(&mut self, _va: u64, _size: u64, _alias: Option<u32>) -> bool {
            true
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn protection_changed(&mut self, va: u64, size: u64) {
            self.changed.push((va, size));
        }
    }
    let ctx = crate::win32::ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut space = Space::default();
    let call = |space: &mut Space, name: &str, args: &[u64]| super::call(&ctx, space, name, args).unwrap().wide.unwrap();
    const BASE: u64 = 0x2f2_b000_0000;
    // SpiderMonkey's reservation (MEM_RESERVE, PAGE_NOACCESS).
    assert_eq!(call(&mut space, "VirtualAlloc", &[BASE, 0x8000_0000, 0x2000, 0x01]), BASE);
    assert!(space.changed.is_empty(), "nothing committed yet");
    // Code pages committed read-write, then made executable.
    assert_eq!(call(&mut space, "VirtualAlloc", &[BASE + 0x1_0000, 0x2000, 0x1000, 0x04]), BASE + 0x1_0000);
    assert_eq!(space.changed.last(), Some(&(BASE + 0x1_0000, 0x2000)));
    assert_eq!(call(&mut space, "VirtualProtect", &[BASE + 0x1_0010, 0x1800, 0x20, 0x100]), 1);
    assert_eq!(space.changed.last(), Some(&(BASE + 0x1_0000, 0x2000)), "whole pages");
    assert_eq!(call(&mut space, "VirtualProtect", &[BASE + 0x1_1000, 0x10, 0x04, 0x100]), 1);
    assert_eq!(space.changed.last(), Some(&(BASE + 0x1_1000, 0x1000)));
    // Given back (MEM_DECOMMIT): no code runs there any more.
    assert_eq!(call(&mut space, "VirtualFree", &[BASE + 0x1_0000, 0x2000, 0x4000]), 1);
    assert_eq!(space.changed.last(), Some(&(BASE + 0x1_0000, 0x2000)));
    assert_eq!(space.changed.len(), 4);
}

#[test]
fn nt_write_file_at_all_ones_writes_at_the_end_of_the_file() {
    // #580: a ByteOffset of 0xFFFFFFFF:FFFFFFFF (FILE_WRITE_TO_END_OF_FILE)
    // is the end of the file; -2 (FILE_USE_FILE_POINTER_POSITION) and
    // none are where the file's position is.
    let root = crate::win32::crt::TestDir::drive("nt-write-end").kept();
    std::fs::create_dir_all(&root).unwrap();
    let (ctx, mut memory) = x64();
    memory.write_bytes(0x2000, b"C:\\log.txt\0").unwrap();
    let kernel32 = |memory: &mut crate::win32::nt6::testing::Sparse, name: &'static str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", crate::win32::ImportName::named(name), args, 0).unwrap().value
    };
    // CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL)
    let file = kernel32(&mut memory, "CreateFileA", &[0x2000, 0xC000_0000, 0, 0, 2, 0, 0]);
    assert_ne!(file, u32::MAX);
    let write = |memory: &mut crate::win32::nt6::testing::Sparse, text: &[u8], offset: Option<u64>| {
        memory.write_bytes(0x2100, text).unwrap();
        let at = match offset {
            Some(offset) => {
                memory.write_bytes(0x2200, &offset.to_le_bytes()).unwrap();
                0x2200
            }
            None => 0,
        };
        let status = super::call(&ctx, memory, "NtWriteFile", &[u64::from(file), 0, 0, 0, 0x2300, 0x2100, text.len() as u64, at, 0]).unwrap().wide.unwrap();
        assert_eq!(status as u32, 0, "STATUS_SUCCESS");
    };
    write(&mut memory, b"abc", None);
    write(&mut memory, b"Z", Some(0));
    write(&mut memory, b"def", Some(u64::MAX));
    assert_eq!(kernel32(&mut memory, "SetFilePointer", &[file, 1, 0, 0]), 1);
    write(&mut memory, b"Y", Some(u64::MAX - 1));
    kernel32(&mut memory, "CloseHandle", &[file]);
    assert_eq!(std::fs::read(root.join("log.txt")).unwrap(), b"ZYcdef");
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}

#[test]
fn no_win_event_hook_is_installed_for_any_event() {
    // WPF's Popup.CreateWindow asks for EVENT_SYSTEM_MENUPOPUPSTART
    // (6) and more; ILSpy's File menu ended the program with
    // EntryPointNotFoundException without it (#58).
    let (ctx, mut memory) = x64();
    assert_eq!(super::arg_count("IsWinEventHookInstalled"), Some(1));
    for event in [3u64, 6, 0x8005] {
        assert_eq!(super::call(&ctx, &mut memory, "IsWinEventHookInstalled", &[event]).unwrap().wide.unwrap_or(0) as u32, 0);
    }
}

#[test]
fn create_mutex_ex_makes_a_named_mutex_owned_as_its_flags_say() {
    // .NET's Mutex calls CreateMutexExW (ILSpy's settings lock, #58):
    // (security, name, flags, access); CREATE_MUTEX_INITIAL_OWNER (1)
    // gives it to the caller, so it can release it.
    let (ctx, mut memory) = x64();
    for (at, text) in [(0x2000u32, "otw-nt-mutex-ex-owned"), (0x2100, "otw-nt-mutex-ex-free")] {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(at, &units).unwrap();
    }
    let create = |memory: &mut crate::win32::nt6::testing::Sparse, name: u64, flags: u64| {
        super::call(&ctx, memory, "CreateMutexExW", &[0, name, flags, 0x1F_0001]).unwrap().wide.unwrap()
    };
    assert!(super::arg_count("CreateMutexExW").is_some() && super::arg_count("CreateMutexExA").is_some());
    let owned = create(&mut memory, 0x2000, 1);
    let free = create(&mut memory, 0x2100, 0);
    assert!(owned != 0 && free != 0 && owned != free);
    let release = |memory: &mut crate::win32::nt6::testing::Sparse, handle: u64| {
        crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", crate::win32::ImportName::named("ReleaseMutex"), &[handle as u32], 0).unwrap().value
    };
    assert_eq!(release(&mut memory, owned), 1, "owned by its creator");
    assert_eq!(release(&mut memory, free), 0, "not owned");
    // The same name again opens the same mutex.
    assert_ne!(create(&mut memory, 0x2000, 0), 0);
    assert_eq!(ctx.shared.borrow().last_error, 183, "ERROR_ALREADY_EXISTS");
}

#[test]
fn nt_query_virtual_memory_answers_about_the_process_its_handle_names() {
    // #247: it answered about the caller's own memory whatever the
    // handle; Firefox's launcher walks its suspended child's address
    // space with it. Another process is asked, as for VirtualQueryEx.
    use std::sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc};
    const REGION: u32 = 0x5000_0000;
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let serving = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            // The child: a region of its own, then it serves requests
            // (as one created suspended does, before it runs).
            let (ctx, sparse) = x64();
            let mut memory = Mapping(sparse, Vec::new());
            let pid = crate::win32::kobj::with(|k| k.new_pid(0, true));
            ctx.shared.borrow_mut().pid = pid;
            let at = super::call(&ctx, &mut memory, "VirtualAlloc", &[u64::from(REGION), 0x1_0000, 0x3000, 4]).unwrap().wide;
            assert_eq!(at, Some(u64::from(REGION)));
            crate::win32::remote::open(pid);
            tx.send(pid).unwrap();
            while !stop.load(Ordering::SeqCst) {
                crate::win32::remote::serve(&ctx, &mut memory);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            crate::win32::remote::close(pid);
        })
    };
    let child = rx.recv().unwrap();
    let (ctx, mut memory) = x64();
    ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, true));
    let process = crate::win32::sync::open_process(&ctx, child);
    let query = |memory: &mut crate::win32::nt6::testing::Sparse, process: u64, class: u64, length: u64| {
        let _ = memory.write_bytes(0x3000, &[0xEE; 0x40]);
        let _ = memory.write_u64(0x2000, 0);
        super::call(&ctx, memory, "NtQueryVirtualMemory", &[process, u64::from(REGION), class, 0x3000, length, 0x2000]).unwrap().wide.unwrap()
    };
    // The child's committed region (MEMORY_BASIC_INFORMATION64).
    assert_eq!(query(&mut memory, u64::from(process), 0, 0x30), super::STATUS_SUCCESS);
    assert_eq!(memory.read_u64(0x2000), Some(0x30), "the length returned");
    assert_eq!(memory.read_u64(0x3000), Some(u64::from(REGION)), "BaseAddress");
    assert_eq!(memory.read_u64(0x3000 + 24), Some(0x1_0000), "RegionSize");
    assert_eq!(memory.read_u32(0x3000 + 32), Some(0x1000), "State: MEM_COMMIT");
    // The caller has nothing there.
    assert_eq!(query(&mut memory, u64::MAX, 0, 0x30), super::STATUS_SUCCESS);
    assert_eq!(memory.read_u32(0x3000 + 32), Some(0x1_0000), "State: MEM_FREE, here");
    // Too short a buffer; another class.
    assert_eq!(query(&mut memory, u64::from(process), 0, 0x20), super::STATUS_INFO_LENGTH_MISMATCH);
    assert_eq!(query(&mut memory, u64::from(process), 3, 0x30), super::STATUS_INVALID_INFO_CLASS);
    // The name of what is mapped there: the child's private memory is
    // no file's (#1410).
    assert_eq!(query(&mut memory, u64::from(process), 2, 0x30), 0xC000_0141, "STATUS_INVALID_ADDRESS");
    stop.store(true, Ordering::SeqCst);
    serving.join().unwrap();
}

#[test]
fn shortcut_properties_for_32_bit_installers() {
    // Firefox's installer's ApplicationID plug-in (32-bit): SHStrDupW
    // copies, a file's property store is not to be had.
    use crate::kernel::pe::ImportName;
    use crate::win32::{nt6::testing::Sparse, GuestMemory};
    let ctx = crate::win32::ApiContext::default();
    let mut m = Sparse::new(4);
    let call = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| {
        crate::kernel::syscall::SystemCalls::call(&ctx, m, dll, &ImportName::ByName(name.into()), &crate::kernel::syscall::Args::narrow(args), 0).unwrap().value
    };
    let text: Vec<u8> = "Mozilla.Firefox".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x1000, &text);
    assert_eq!(call(&mut m, "SHLWAPI.dll", "SHStrDupW", &[0x1000, 0x2000]), 0);
    let copy = m.read_u32(0x2000).unwrap();
    assert_ne!(copy, 0x1000);
    assert_eq!(crate::win32::unicode::read_wstr(&mut m, copy), "Mozilla.Firefox".encode_utf16().collect::<Vec<_>>());
    let _ = m.write_u32(0x3000, 0xDEAD);
    assert_eq!(call(&mut m, "SHELL32.dll", "SHGetPropertyStoreFromParsingName", &[0x1000, 0, 2, 0x4000, 0x3000]), 0x8000_4001);
    assert_eq!(m.read_u32(0x3000), Some(0), "no store");
    // Firefox's uninstall task (64-bit) asks for its own application
    // user model ID: not a packaged app, it has none.
    let (ctx64, mut m64) = x64();
    let got = super::call(&ctx64, &mut m64, "GetCurrentApplicationUserModelId", &[0x1000, 0x2000]).unwrap();
    assert_eq!(got.wide, Some(15703), "APPMODEL_ERROR_NO_APPLICATION");
}

#[test]
fn the_explicit_app_user_model_id_is_kept_for_the_process() {
    // #584 (measured): none set, E_FAIL and null; set, a copy of it.
    let (ctx, mut m) = x64();
    let _ = m.write_u64(0x2000, 1);
    assert_eq!(super::call(&ctx, &mut m, "GetCurrentProcessExplicitAppUserModelID", &[0x2000]).unwrap().wide, Some(0x8000_4005));
    assert_eq!(m.read_u64(0x2000), Some(0));
    assert_eq!(super::call(&ctx, &mut m, "SetCurrentProcessExplicitAppUserModelID", &[0]).unwrap().wide, Some(0x8007_0057));
    let text: Vec<u8> = "OTW.Probe".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes(0x1000, &text);
    assert_eq!(super::call(&ctx, &mut m, "SetCurrentProcessExplicitAppUserModelID", &[0x1000]).unwrap().wide, Some(0));
    assert_eq!(ctx.shared.borrow().app_user_model_id.as_deref(), Some("OTW.Probe"));
    assert_eq!(super::call(&ctx, &mut m, "GetCurrentProcessExplicitAppUserModelID", &[0x2000]).unwrap().wide, Some(0));
    let copy = m.read_u64(0x2000).unwrap() as u32;
    assert_ne!(copy, 0x1000);
    assert_eq!(crate::win32::unicode::read_wstr(&mut m, copy), "OTW.Probe".encode_utf16().collect::<Vec<_>>());
    // An HSTRING made for a result.
    let string = super::new_hstring(&ctx, &mut m, "Tag");
    assert_eq!(super::hstring_text(&mut m, string), "Tag");
    assert_eq!(super::new_hstring(&ctx, &mut m, ""), 0, "empty: null");
}

#[test]
fn firefox_finds_the_graphics_adapter_and_its_driver_key() {
    // GfxInfo::Init (#192): the primary display device's ID and key,
    // then the device set for that ID and the driver key of its one
    // device: the Basic Display Driver, as a Windows machine without a
    // display driver has (#1799), on which Firefox draws with its own
    // software renderer.
    let (ctx, mut m) = x64();
    let _ = m.write_u32(0x1000, 840);
    let got = super::call(&ctx, &mut m, "EnumDisplayDevicesW", &[0, 0, 0x1000, 0]).unwrap();
    assert_eq!(got.wide, Some(1));
    let text = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| String::from_utf16(&crate::win32::unicode::read_wstr(m, at)).unwrap();
    assert_eq!(m.read_u32(0x1000 + 324), Some(5), "attached, primary");
    let id = text(&mut m, 0x1000 + 328);
    assert_eq!(id, r"ROOT\BasicDisplay");
    assert!(text(&mut m, 0x1000 + 584).starts_with(r"\Registry\Machine\System\"));
    assert_eq!(text(&mut m, 0x1000 + 68), "Microsoft Basic Display Driver");
    // No second display device.
    assert_eq!(super::call(&ctx, &mut m, "EnumDisplayDevicesW", &[0, 1, 0x1000, 0]).unwrap().wide, Some(0));

    // SetupDiGetClassDevsW(NULL, id, NULL, PRESENT | ALLCLASSES | PROFILE)
    let units: Vec<u16> = id.encode_utf16().collect();
    crate::win32::unicode::write_wide(&mut m, 0x2000, &units, true);
    let set = super::call(&ctx, &mut m, "SetupDiGetClassDevsW", &[0, 0x2000, 0, 0x2 | 0x4 | 0x8]).unwrap().wide.unwrap();
    assert_eq!(set, u64::from(crate::win32::devinfo::FIRST_SET));
    let _ = m.write_u32(0x3000, 32);
    assert_eq!(super::call(&ctx, &mut m, "SetupDiEnumDeviceInfo", &[set, 0, 0x3000]).unwrap().wide, Some(1));
    assert_eq!(m.read_bytes(0x3004, 16).unwrap(), crate::win32::gpu::class_guid());
    assert_eq!(super::call(&ctx, &mut m, "SetupDiEnumDeviceInfo", &[set, 1, 0x3000]).unwrap().wide, Some(0));
    // SPDRP_DRIVER into a 255-character buffer; too small a one says
    // how much it needs.
    let got = super::call(&ctx, &mut m, "SetupDiGetDeviceRegistryPropertyW", &[set, 0x3000, 9, 0x4000, 0x5000, 510, 0x4008]).unwrap();
    assert_eq!(got.wide, Some(1));
    assert_eq!(m.read_u32(0x4000), Some(1), "REG_SZ");
    assert_eq!(text(&mut m, 0x5000), crate::win32::gpu::DRIVER);
    let needed = (crate::win32::gpu::DRIVER.len() as u32 + 1) * 2;
    assert_eq!(m.read_u32(0x4008), Some(needed));
    let got = super::call(&ctx, &mut m, "SetupDiGetDeviceRegistryPropertyW", &[set, 0x3000, 9, 0, 0x5000, 4, 0x4008]).unwrap();
    assert_eq!(got.wide, Some(0));
    // A property the device does not have.
    let got = super::call(&ctx, &mut m, "SetupDiGetDeviceRegistryPropertyW", &[set, 0x3000, 0x1F, 0, 0x5000, 510, 0]).unwrap();
    assert_eq!(got.wide, Some(0));

    // Its second-GPU search, for display device interfaces of no class:
    // ERROR_INVALID_PARAMETER, as on Windows.
    let none = super::call(&ctx, &mut m, "SetupDiGetClassDevsW", &[0, 0, 0, 0x2 | 0x10]).unwrap().wide.unwrap();
    assert_eq!(none, u64::MAX);
}

#[test]
fn lock_file_ex_refuses_a_lock_another_handle_is_in_the_way_of() {
    use crate::win32::GuestMemory;
    let (ctx, mut memory) = x64();
    {
        let mut shared = ctx.shared.borrow_mut();
        for handle in [0x10, 0x20] {
            shared.file_paths.insert(handle, b"C:\\nt-lock-test\\db.sqlite".to_vec());
        }
    }
    // OVERLAPPED at 0x100: the range starts at 0x4000_0002.
    let _ = memory.write_u32(0x110, 0x4000_0002);
    let lock = |memory: &mut crate::win32::nt6::testing::Sparse, handle: u64, flags: u64| {
        super::call(&ctx, memory, "LockFileEx", &[handle, flags, 0, 510, 0, 0x100]).unwrap().wide.unwrap()
    };
    assert_eq!(lock(&mut memory, 0x10, 1), 1, "shared");
    assert_eq!(lock(&mut memory, 0x20, 3), 0, "exclusive, failing at once");
    assert_eq!(ctx.shared.borrow().last_error, 33);
    assert_eq!(super::call(&ctx, &mut memory, "UnlockFileEx", &[0x10, 0, 510, 0, 0x100]).unwrap().wide, Some(1));
    assert_eq!(lock(&mut memory, 0x20, 3), 1);
    assert_eq!(super::call(&ctx, &mut memory, "UnlockFileEx", &[0x10, 0, 510, 0, 0x100]).unwrap().wide, Some(0));
    assert_eq!(ctx.shared.borrow().last_error, 158);
    crate::win32::locks::with(|locks| locks.release(ctx.shared.borrow().pid, None));
}

/// Memory that maps whatever it is asked to.
struct Mapping(crate::win32::nt6::testing::Sparse, Vec<(u64, u64)>);

impl crate::win32::GuestMemory for Mapping {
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
        8
    }
    fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn map_shared(&mut self, va: u64, size: u64, _alias: Option<u32>) -> bool {
        self.1.push((va, size));
        true
    }
}

#[test]
fn a_reservation_asked_for_above_4_gib_is_made_there() {
    // SpiderMonkey reserves its 2 GiB of JIT code at a random address
    // above 4 GiB; refused, it took half the low 4 GiB, and later
    // workers found no room to start (Firefox's GMP installer hung).
    let (ctx, sparse) = x64();
    let mut memory = Mapping(sparse, Vec::new());
    let base = 0x2eb_9ad6_0000u64;
    let reserve = super::call(&ctx, &mut memory, "VirtualAlloc", &[base, 0x7fc0_1000, 0x2000, 1]).unwrap().wide;
    assert_eq!(reserve, Some(base));
    let commit = super::call(&ctx, &mut memory, "VirtualAlloc", &[base + 0x1_1000, 0x1000, 0x1000, 4]).unwrap().wide;
    assert_eq!(commit, Some(base + 0x1_1000));
    assert_eq!(memory.1, vec![(base + 0x1_1000, 0x1000)], "pages are mapped as they are committed");
    assert!(crate::win32::vmem::owns_high(&ctx, base + 0x7000_0000));
    // Not over a reservation already there.
    let again = super::call(&ctx, &mut memory, "VirtualAlloc", &[base - 0x1_0000, 0x2_0000, 0x2000, 1]).unwrap().wide;
    assert_eq!(again, Some(0));
    assert_eq!(ctx.shared.borrow().last_error, 487);
}

#[test]
fn a_registered_wait_can_be_unregistered() {
    let (ctx, mut memory) = x64();
    assert_eq!(super::arg_count("UnregisterWait"), Some(1));
    assert_eq!(super::arg_count("RegisterWaitForSingleObject"), Some(6));
    // A wait this process does not have (its thread could not be
    // made here, without a CPU) is gone already.
    assert_eq!(super::call(&ctx, &mut memory, "UnregisterWait", &[0x5A17]).unwrap().wide, Some(1));
    assert_eq!(super::call(&ctx, &mut memory, "UnregisterWaitEx", &[0x5A17, 0]).unwrap().wide, Some(1));
}

#[test]
fn dpi_awareness_contexts_are_equal_only_when_they_are_the_same() {
    // WinForms (.NET 8) will not enter a DPI scope for "no context"
    // (0): told 0 equals every context, it threw NotSupportedException
    // making its first window.
    let (ctx, mut memory) = x64();
    fn equal(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, a: i64, b: i64) -> Option<u64> {
        super::call(ctx, memory, "AreDpiAwarenessContextsEqual", &[a as u64, b as u64]).unwrap().wide
    }
    fn awareness(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, a: i64) -> Option<u64> {
        super::call(ctx, memory, "GetAwarenessFromDpiAwarenessContext", &[a as u64]).unwrap().wide
    }
    assert_eq!(equal(&ctx, &mut memory, -4, 0), Some(0));
    assert_eq!(equal(&ctx, &mut memory, 0, 0), Some(0), "no context equals nothing");
    assert_eq!(equal(&ctx, &mut memory, -4, -4), Some(1));
    assert_eq!(equal(&ctx, &mut memory, -3, -4), Some(0));
    assert_eq!(equal(&ctx, &mut memory, 0xFFFF_FFFC, -4), Some(1), "as a 32-bit program passes it");
    assert_eq!(awareness(&ctx, &mut memory, -1), Some(0));
    assert_eq!(awareness(&ctx, &mut memory, -2), Some(1));
    assert_eq!(awareness(&ctx, &mut memory, -4), Some(2));
    assert_eq!(awareness(&ctx, &mut memory, 7), Some(u32::MAX as u64));
    assert_eq!(super::call(&ctx, &mut memory, "GetThreadDpiHostingBehavior", &[]).unwrap().wide, Some(0));
}

#[test]
fn the_monitor_is_named_as_its_display_device() {
    // WPF's render thread (wpfgfx, CDisplaySet) lists the display
    // devices, then finds each one's monitor by the device name
    // GetMonitorInfoW puts in MONITORINFOEXW: a display left without a
    // monitor is taken for a display change, and nothing is drawn
    // (#462).
    use crate::win32::{unicode::read_wstr, GuestMemory, ImportName};
    let (ctx, mut memory) = x64();
    let _ = memory.write_u32(0x1000, 840);
    assert_eq!(super::call(&ctx, &mut memory, "EnumDisplayDevicesW", &[0, 0, 0x1000, 0]).unwrap().wide, Some(1));
    // DISPLAY_DEVICE_ATTACHED_TO_DESKTOP: a display WPF uses.
    assert_eq!(memory.read_u32(0x1000 + 324).unwrap() & 1, 1);
    let device = read_wstr(&mut memory, 0x1004);
    assert!(!device.is_empty());
    assert_eq!(super::call(&ctx, &mut memory, "EnumDisplayDevicesW", &[0, 1, 0x1000, 0]).unwrap().wide, Some(0), "one display");
    let user = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
    let monitor = user(&mut memory, "MonitorFromPoint", &[0, 0, 1]);
    assert_ne!(monitor, 0);
    let _ = memory.write_u32(0x2000, 104); // sizeof(MONITORINFOEXW)
    assert_eq!(user(&mut memory, "GetMonitorInfoW", &[monitor, 0x2000]), 1);
    assert_eq!(read_wstr(&mut memory, 0x2000 + 40), device);
}

#[test]
fn a_thread_reports_the_dpi_awareness_context_it_set() {
    // WPF's render thread enumerates the monitors once in each DPI
    // awareness context (DpiAwarenessScope) and keys each pass's
    // bounds by the context GetThreadDpiAwarenessContext reports: one
    // fixed answer made its second pass look like a display change, and
    // it never rendered (#462).
    let (ctx, mut memory) = x64();
    let mut call = |name: &str, args: &[u64]| super::call(&ctx, &mut memory, name, args).unwrap().wide.unwrap();
    let context = |value: u64| value as u32 as i32;
    // (WPF's manifest makes the process per monitor v2, #23.)
    assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -1, "the process's: unaware");
    assert_eq!(call("SetProcessDpiAwarenessContext", &[-4i64 as u64]), 1);
    assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -4, "the process's: per monitor v2");
    assert_eq!(context(call("SetThreadDpiAwarenessContext", &[-1i64 as u64])), -4, "the previous one");
    assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -1);
    assert_eq!(context(call("SetThreadDpiAwarenessContext", &[0xFFFF_FFFE])), -1, "as a 32-bit program passes it");
    assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -2);
    let current = call("GetThreadDpiAwarenessContext", &[]);
    assert_eq!(call("AreDpiAwarenessContextsEqual", &[current, -2i64 as u64]), 1);
    // No context: refused, the thread's own unchanged.
    assert_eq!(call("SetThreadDpiAwarenessContext", &[0]), 0);
    assert_eq!(call("SetThreadDpiAwarenessContext", &[7]), 0);
    assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -2);
    assert_eq!(context(call("SetThreadDpiAwarenessContext", &[-4i64 as u64])), -2);
    assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -4);
    // Windows keep the process's.
    assert_eq!(context(call("GetWindowDpiAwarenessContext", &[0x1234])), -4);
}

#[test]
fn no_io_is_ever_pending_for_a_thread() {
    // .NET's portable thread pool asks GetThreadIOPendingFlag before
    // an idle worker leaves (GHelper died with EntryPointNotFound).
    let (ctx, mut memory) = with_thunks(true);
    use crate::win32::GuestMemory;
    let _ = memory.write_u32(0x500, 0xAAAA_AAAA);
    let current = u64::MAX - 1; // GetCurrentThread()
    assert_eq!(super::call(&ctx, &mut memory, "GetThreadIOPendingFlag", &[current, 0x500]).unwrap().wide, Some(1));
    assert_eq!(memory.read_u32(0x500), Some(0));
    // Not a thread: ERROR_INVALID_HANDLE.
    assert_eq!(super::call(&ctx, &mut memory, "GetThreadIOPendingFlag", &[0x1234, 0x500]).unwrap().wide, Some(0));
    assert_eq!(ctx.shared.borrow().last_error, 6);
    // GetProcAddress finds it in KERNEL32, in both kinds of process.
    let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
    assert_ne!(proc_address(&ctx, &mut memory, kernel32, "GetThreadIOPendingFlag"), 0);
    let (ctx, mut memory) = with_thunks(false);
    let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
    assert_ne!(proc_address(&ctx, &mut memory, kernel32, "GetThreadIOPendingFlag"), 0);
}

#[test]
fn a_sections_basic_information_says_it_may_be_read_and_written_not_run() {
    // #360: Firefox's hook of NtMapViewOfSection asks each section it
    // maps for ObjectBasicInformation, tests SECTION_MAP_EXECUTE in its
    // GrantedAccess, and undoes the mapping if it cannot ask: the
    // sandbox's IPC memory never mapped, the broker never asked.
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let (ctx, mut memory) = with_thunks(false);
    // (An id drawn as a process's: the close_all below ends it in the
    // tables every test shares, and 0x7360 could be another test's
    // process, #1210.)
    let pid = crate::win32::tid::next_id();
    ctx.shared.borrow_mut().pid = pid;
    let import = |memory: &mut crate::win32::nt6::testing::Sparse, dll: &str, name: &str, args: &[u32]| {
        SystemCalls::call(&ctx, memory, dll, &ImportName::ByName(name.into()), &Args::narrow(args), 0).unwrap().value
    };
    // CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x1000, NULL)
    let section = import(&mut memory, "KERNEL32.dll", "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 0x1000, 0]);
    assert_ne!(section, 0);
    let query = |memory: &mut crate::win32::nt6::testing::Sparse, handle: u32, length: u32| {
        let _ = memory.write_u32(0x900, 0);
        let status = super::call(&ctx, memory, "NtQueryObject", &[handle.into(), 0, 0x800, length.into(), 0x900]).unwrap().value;
        (status, memory.read_u32(0x900).unwrap())
    };
    assert_eq!(query(&mut memory, section, 0x10), (0xC000_0004, 0x38), "STATUS_INFO_LENGTH_MISMATCH, and the size wanted");
    assert_eq!(query(&mut memory, section, 0x38), (0, 0x38));
    let access = memory.read_u32(0x804).unwrap();
    assert_eq!(access & 0x7, 0x7, "query, map for writing and reading: {access:#x}");
    assert_eq!(access & 0x8, 0, "not SECTION_MAP_EXECUTE");
    assert_eq!(memory.read_u32(0x808).unwrap(), 1, "one handle");
    assert_eq!(query(&mut memory, 0x7777_0000, 0x38).0, 0xC000_0002, "a handle it does not know");
    import(&mut memory, "KERNEL32.dll", "CloseHandle", &[section]);
    crate::win32::kobj::with(|k| k.close_all(pid));
}

#[test]
fn direct3d_9_is_not_available_and_leaves_no_object() {
    use super::call;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    memory.write_u64(0x5000, 0xDEAD_BEEF).unwrap();
    assert_eq!(call(&ctx, &mut memory, "Direct3DCreate9Ex", &[32, 0x5000]).unwrap().wide, Some(0x8876_086A));
    assert_eq!(memory.read_u64(0x5000), Some(0), "*ppD3D is NULL");
    assert_eq!(call(&ctx, &mut memory, "Direct3DCreate9", &[32]).unwrap().wide, Some(0));
}

#[test]
fn no_trace_session_enables_a_provider_and_luids_are_new_each_time() {
    // wpfgfx_cor3 registers classic trace providers and asks whether a
    // session enabled them before logging (#58).
    use super::call;
    let (ctx, mut memory) = crate::win32::nt6::testing::x64();
    let wide = |ctx: &crate::win32::ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, name: &str, a: &[u64]| call(ctx, memory, name, a).unwrap().wide;
    assert_eq!(wide(&ctx, &mut memory, "GetTraceLoggerHandle", &[0x5000]), Some(u64::MAX), "no session");
    assert_eq!(ctx.shared.borrow().last_error, 6, "ERROR_INVALID_HANDLE");
    assert_eq!(wide(&ctx, &mut memory, "GetTraceEnableFlags", &[0x1234]), Some(0));
    assert_eq!(wide(&ctx, &mut memory, "GetTraceEnableLevel", &[0x1234]), Some(0));
    assert_eq!(wide(&ctx, &mut memory, "TraceEvent", &[0x1234, 0x5000]), Some(0));
    assert_eq!(wide(&ctx, &mut memory, "DbgPrintEx", &[0, 0, 0x5000]), Some(0));
    assert_eq!(wide(&ctx, &mut memory, "AllocateLocallyUniqueId", &[0x6000]), Some(1));
    assert_eq!(wide(&ctx, &mut memory, "AllocateLocallyUniqueId", &[0x6008]), Some(1));
    let (first, second) = (memory.read_u64(0x6000).unwrap(), memory.read_u64(0x6008).unwrap());
    assert!(first != 0 && second != first, "{first:#x} {second:#x}");
    assert!(wide(&ctx, &mut memory, "GetGuiResources", &[u64::MAX, 0]).unwrap() > 0);
}

#[test]
fn flush_instruction_cache_handles_null_and_mapped_ranges_safely() {
    struct FlushRecording {
        inner: crate::win32::nt6::testing::Sparse,
        flushes: Vec<(u64, u64)>,
    }
    impl crate::win32::GuestMemory for FlushRecording {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.inner.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.inner.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.inner.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn flush_instruction_cache(&mut self, va: u64, size: u64) {
            self.flushes.push((va, size));
        }
    }

    let (ctx, sparse) = with_thunks(true);
    let mut memory = FlushRecording { inner: sparse, flushes: Vec::new() };
    let _ = crate::win32::GuestMemory::write_bytes(&mut memory, 0x0040_1000, &[0xC0, 0x03, 0x5F, 0xD6].repeat(16));
    let current_process = u64::MAX;

    assert_eq!(
        super::call(&ctx, &mut memory, "FlushInstructionCache", &[current_process, 0, 0]).unwrap().wide,
        Some(1)
    );
    assert_eq!(
        super::call(&ctx, &mut memory, "FlushInstructionCache", &[current_process, 0x0040_1000, 64]).unwrap().wide,
        Some(1)
    );
    assert_eq!(
        super::call(&ctx, &mut memory, "NtFlushInstructionCache", &[current_process, 0x0040_1000, 64]).unwrap().wide,
        Some(0)
    );
    assert_eq!(memory.flushes, vec![(0, 0), (0x0040_1000, 64), (0x0040_1000, 64)]);
}

#[test]
fn a_run_once_function_above_4_gib_is_called_at_its_whole_address() {
    // #271: RtlRunOnceExecuteOnce called the low 32 bits of it.
    use crate::win32::nt6::testing::{Calls, HIGH};
    let (ctx, sparse) = x64();
    let mut memory = Calls::new(sparse);
    memory.result = 1;
    let outcome = super::call(&ctx, &mut memory, "RtlRunOnceExecuteOnce", &[0x600, HIGH, 0x1_0000_0042, 0]).unwrap();
    assert_eq!(outcome.value, 0, "STATUS_SUCCESS");
    assert_eq!(memory.calls, vec![(HIGH, vec![0x600, 0x1_0000_0042, 0])]);
}

#[test]
fn flush_process_write_buffers_is_a_barrier_on_every_processor() {
    // CoreCLR sets "a collection waits", calls FlushProcessWriteBuffers,
    // then reads each thread's GC mode; the threads set their mode and
    // read the flag with no fence of their own. The call doing nothing
    // let a thread on another processor run on in cooperative mode
    // while the collector moved its objects (#468): it asks the
    // platform for the barrier (on bare metal an interrupt to every
    // other processor, answered).
    use crate::kernel::pe::ImportName;
    use crate::win32::nt6::testing::Sparse;
    let ctx = crate::win32::ApiContext::default();
    let mut m = Sparse::new(8);
    for dll in ["KERNEL32.dll", "api-ms-win-core-processthreads-l1-1-0.dll"] {
        let before = crate::platform::barrier::count();
        crate::kernel::syscall::SystemCalls::call(&ctx, &mut m, dll, &ImportName::ByName("FlushProcessWriteBuffers".into()), &crate::kernel::syscall::Args::from_wide(&[], true), 0).unwrap();
        assert!(crate::platform::barrier::count() > before, "{dll}: the barrier was asked for");
    }
}
