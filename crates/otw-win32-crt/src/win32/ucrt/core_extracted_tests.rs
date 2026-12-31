//! CRT-dependent unit tests extracted from `otw-win32-core` so the core builds
//! and passes its unit tests standalone with `NoCrtHooks`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

// ── Extracted from `crt::fonts_folder_tests` ───────────────────────────────

mod fonts_folder {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{crt::TestDir, nt6::testing::Sparse, ApiContext};

    const ARG: u32 = 0x0001_0000;
    const OUT: u32 = 0x0002_0000;

    fn own_set() -> Vec<String> {
        let mut names: Vec<String> = crate::win32::fonts::db().files.iter().filter(|f| f.embedded.is_none()).map(|f| f.guest_name.clone()).collect();
        names.sort();
        names
    }

    #[test]
    fn findfirst_lists_the_fonts_folder() {
        use crate::win32::GuestMemory;
        for x64 in [false, true] {
            let _root = TestDir::drive(&format!("fontsdir-findfirst-{}", if x64 { 64 } else { 32 })).kept();
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            let mut memory = Sparse::new(if x64 { 8 } else { 4 });
            let _ = memory.write_bytes(ARG, b"C:/WINDOWS/fonts/*\0");
            let call = |memory: &mut Sparse, name: &str, args: &[u32]| {
                let import = ImportName::ByName(name.into());
                let args = if x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
                SystemCalls::call(&ctx, memory, "api-ms-win-crt-filesystem-l1-1-0.dll", &import, &args, 0).unwrap().value
            };
            let handle = call(&mut memory, "_findfirst64i32", &[ARG, OUT]);
            assert_ne!(handle, u32::MAX);
            let mut count = 1;
            while call(&mut memory, "_findnext64i32", &[handle, OUT]) == 0 {
                count += 1;
            }
            assert_eq!(count, own_set().len() + 2, "the fonts, \".\" and \"..\"");
        }
    }
}

// ── Extracted from `crt::unicode_paths` ────────────────────────────────────

mod unicode_paths {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    use crate::win32::{crt::TestDir, nt6::testing::Sparse, security::{Sid, Token}, unicode, ApiContext, GuestMemory};

    const TURTLE: &str = "Żółw ąę 🐢 漢字.txt";
    const ARG: u32 = 0x0001_0000;
    const ARG2: u32 = 0x0001_4000;

    struct Program {
        ctx: ApiContext,
        memory: Sparse,
        x64: bool,
        root: ::std::path::PathBuf,
    }

    impl Program {
        fn new(tag: &str, x64: bool) -> Self {
            let root = TestDir::drive(&format!("unipath-crt-{tag}-{}", if x64 { 64 } else { 32 })).kept();
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            Self { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), x64, root }
        }

        fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
            let import = ImportName::ByName(name.into());
            let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
            SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
        }

        fn wide(&mut self, va: u32, text: &str) -> u32 {
            unicode::write_wide(&mut self.memory, va, &text.encode_utf16().collect::<Vec<_>>(), true);
            va
        }

        fn ansi(&mut self, va: u32, bytes: &[u8]) -> u32 {
            let _ = self.memory.write_bytes(va, &[bytes, &[0]].concat());
            va
        }

        fn read_wide(&mut self, va: u32) -> String {
            String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, va))
        }
    }

    #[test]
    fn getenv_gives_the_code_page_and_wgetenv_the_whole_value() {
        for x64 in [false, true] {
            let mut p = Program::new("env", x64);
            p.ctx.shared.borrow_mut().token = Token::user("Łukasz Żółw", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\Łukasz Żółw", false);
            let dll = if p.x64 { "ucrtbase.dll" } else { "msvcrt.dll" };
            let name = p.ansi(ARG, b"USERPROFILE");
            let value = p.call(dll, "getenv", &[name]);
            assert_eq!(crate::win32::read_cstr(&mut p.memory, value), b"C:\\Users\\Lukasz Z\xF3lw");
            let wide_name = p.wide(ARG2, "USERPROFILE");
            let value = p.call(dll, "_wgetenv", &[wide_name]);
            assert_eq!(p.read_wide(value), "C:\\Users\\Łukasz Żółw");
            let (name, both) = (p.ansi(ARG, b"X\xC9"), p.ansi(ARG2, b"X\xC9=caf\xE9"));
            assert_eq!(p.call(dll, "_putenv", &[both]), 0);
            let value = p.call(dll, "getenv", &[name]);
            assert_eq!(crate::win32::read_cstr(&mut p.memory, value), b"caf\xE9");
        }
    }

    #[test]
    fn the_c_library_s_wide_functions_take_any_name_and_narrow_ones_the_code_page() {
        for x64 in [false, true] {
            let mut p = Program::new("open", x64);
            let dll = if p.x64 { "ucrtbase.dll" } else { "msvcrt.dll" };
            let (path, mode) = (p.wide(ARG, &format!("C:\\{TURTLE}")), p.wide(ARG2, "w"));
            let stream = p.call(dll, "_wfopen", &[path, mode]);
            assert_ne!(stream, 0, "_wfopen");
            p.call(dll, "fclose", &[stream]);
            assert!(p.root.join(TURTLE).is_file());
            let (path, mode) = (p.ansi(ARG, b"C:\\na\xefve.txt"), p.ansi(ARG2, b"w"));
            let stream = p.call(dll, "fopen", &[path, mode]);
            assert_ne!(stream, 0, "fopen");
            p.call(dll, "fclose", &[stream]);
            assert!(p.root.join("naïve.txt").is_file());
        }
    }
}

// ── Extracted from `dll_notices_tests` ─────────────────────────────────────

mod dll_notices {
    use ::std::sync::atomic::{AtomicU32, Ordering};
    use crate::kernel::memory::ThreadRun;
    use crate::kernel::pe::ImportName;
    use crate::kernel::syscall::{Args, SystemCalls};
    use crate::win32::dll_notices::{attach, initialised, process_ended, DLL_PROCESS_DETACH};
    use crate::win32::nt6::testing::Sparse;
    use crate::win32::{sync, ApiContext, GuestMemory, LoadedModule};

    const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/exit2620-windows.txt");
    const TEXT: u32 = 0x12_1000;
    const TABLE: u32 = 0x12_2200;
    const ONE: u32 = 0x1000_0000;
    const TWO: u32 = 0x1100_0000;
    const THREE: u32 = 0x1200_0000;
    const MAIN: u32 = 0x10;
    const TLS: u32 = 0x20;
    const AT_EXIT: u32 = 0x40_1000;
    const EXITS: u32 = 0x40_2000;

    static NEXT: AtomicU32 = AtomicU32::new(0x2621_0000);
    fn id() -> u32 {
        NEXT.fetch_add(4, Ordering::Relaxed)
    }

    struct Process {
        memory: Sparse,
        ctx: ApiContext,
        wide: bool,
        acts: Option<(u32, u32, &'static str)>,
        first: u32,
        thread: u32,
        depth: u32,
        ended: Option<u32>,
        lines: Vec<String>,
    }

    impl GuestMemory for Process {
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
            if self.stopping() {
                return None;
            }
            self.depth += 1;
            let value = self.code(func, args);
            self.depth -= 1;
            (!self.stopping()).then_some(value)
        }
        fn callback_levels(&self) -> Vec<u64> {
            vec![0; self.depth as usize]
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            let args: Vec<u64> = args.iter().map(|&arg| arg.into()).collect();
            self.call_guest_wide(func, &args).map(|value| value as u32)
        }
        fn current_thread(&self) -> u32 {
            self.thread
        }
        fn run_thread(&mut self, _id: u32) -> Option<ThreadRun> {
            None
        }
        fn end_process(&mut self, code: u32) -> bool {
            self.ended.get_or_insert(code);
            true
        }
        fn stopping(&self) -> bool {
            self.ended.is_some() || sync::leaving(self)
        }
    }

    impl Process {
        fn new(wide: bool, acts: Option<(u32, u32, &'static str)>) -> Self {
            let ctx = ApiContext::default();
            let first = id();
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.x64 = wide;
                shared.main_thread = first;
            }
            let mut process = Process {
                memory: Sparse::new(if wide { 8 } else { 4 }),
                ctx,
                wide,
                acts,
                first,
                thread: first,
                depth: 0,
                ended: None,
                lines: Vec::new(),
            };
            for (base, name, tls) in [(ONE, "one.dll", true), (TWO, "two.dll", true), (THREE, "three.dll", false)] {
                process.ctx.modules.borrow_mut().push(LoadedModule {
                    name: name.into(),
                    image_base: base,
                    size: 0x1000,
                    entry: base + MAIN,
                    tls_callbacks: if tls { vec![base + TLS] } else { Vec::new() },
                    thread_local: tls,
                    ..Default::default()
                });
                let ctx = process.ctx.clone();
                if attach(&ctx, &mut process, base).is_some() {
                    initialised(&ctx, base);
                }
            }
            process.lines.clear();
            process
        }

        fn say(&mut self, line: impl Into<String>) {
            self.lines.push(line.into());
        }

        fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
            let (ctx, wide) = (self.ctx.clone(), self.wide);
            ctx.set_thread_error(self, wide, 1234);
            sync::whole_slice(&ctx);
            let outcome = SystemCalls::call(&ctx, self, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap_or_else(|| panic!("{name}"));
            if let Some(code) = outcome.exit_code {
                self.ended.get_or_insert(code);
            }
            let error = ctx.shared.borrow().last_error;
            (outcome.wide.unwrap_or(outcome.value.into()), error)
        }

        fn text(&mut self, at: u32, text: &str) -> u64 {
            self.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
            at.into()
        }

        fn code(&mut self, func: u32, args: &[u64]) -> u64 {
            match func {
                AT_EXIT => {
                    self.say("atexit");
                    return 0;
                }
                EXITS => return self.call("KERNEL32.dll", "ExitProcess", &[12]).0,
                _ => {}
            }
            let (base, reason) = (args[0] as u32, args[1] as u32);
            let name = self.ctx.modules.borrow().iter().find(|m| m.image_base == base).unwrap().name.trim_end_matches(".dll").to_owned();
            let main = func == base + MAIN;
            let told = ["PD", "PA", "TA", "TD"][reason as usize];
            let other = if self.thread == self.first { "" } else { "o" };
            self.say(format!("{name}.{}:{told}{}{other}", if main { "main" } else { "tls" }, u32::from(args[2] != 0)));
            if let Some((_, _, "file")) = self.acts.filter(|&(of, at, _)| main && of == base && at == reason) {
                self.say("does file");
                let size = ::std::fs::metadata(crate::win32::crt::drive_root().join("s.txt")).unwrap().len();
                self.say(format!("its size {size}"));
                self.say("done file");
            }
            1
        }

        fn plays(&mut self, case: &str) {
            match case {
                "ucrt-exit" | "ucrt-_exit" | "ucrt-quick_exit" => {
                    self.call("ucrtbase.dll", "_crt_atexit", &[AT_EXIT.into()]);
                    self.call("ucrtbase.dll", &case[5..], &[19]);
                }
                "msvcrt-_exit" => drop(self.call("msvcrt.dll", "_exit", &[19])),
                "msvcrt-abort" => drop(self.call("msvcrt.dll", "abort", &[])),
                "stream" => {
                    let (name, mode, text) = (self.text(TEXT, "C:\\s.txt"), self.text(TEXT + 0x100, "w"), self.text(TEXT + 0x200, "kept"));
                    let file = self.call("ucrtbase.dll", "fopen", &[name, mode]).0;
                    assert_ne!(file, 0);
                    self.call("ucrtbase.dll", "fputs", &[text, file]);
                    self.call("KERNEL32.dll", "ExitProcess", &[5]);
                    assert_eq!(::std::fs::read(crate::win32::crt::drive_root().join("s.txt")).unwrap(), b"kept");
                }
                "onexit-table" => {
                    let width = self.ptr_size();
                    let block = self.call("msvcrt.dll", "malloc", &[u64::from(2 * width)]).0;
                    self.write_ptr(TABLE, block).unwrap();
                    self.write_ptr(TABLE + 8, block).unwrap();
                    for i in 0..5 {
                        let function = u64::from(if i & 1 == 0 { AT_EXIT } else { EXITS });
                        let given = self.call("msvcrt.dll", "__dllonexit", &[function, TABLE.into(), u64::from(TABLE + 8)]).0;
                        let (begin, end) = (self.read_ptr(TABLE).unwrap() as u32, self.read_ptr(TABLE + 8).unwrap() as u32);
                        let last = self.read_ptr(end - width).unwrap();
                        let room = self.ctx.shared.borrow().heap.size_of(begin).unwrap();
                        self.say(format!(
                            "added {}, {} in it, last is it {}, room for them {}",
                            u32::from(given == function),
                            (end - begin) / width,
                            u32::from(last == function),
                            u32::from(room >= end - begin)
                        ));
                    }
                    let begin = self.read_ptr(TABLE).unwrap() as u32;
                    let there = (self.read_ptr(begin), self.read_ptr(begin + width)) == (Some(AT_EXIT.into()), Some(EXITS.into()));
                    self.say(format!("the first is there {}", u32::from(there)));
                }
                _ => panic!("{case}"),
            }
        }
    }

    fn replay(wide: bool) {
        let mut cases = 0;
        for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
            let (case, lines) = line.split_once(": ").unwrap();
            if !matches!(case, "ucrt-exit" | "ucrt-_exit" | "ucrt-quick_exit" | "msvcrt-_exit" | "msvcrt-abort" | "stream" | "onexit-table") {
                continue;
            }
            let _drive = crate::win32::crt::TestDir::drive(&format!("exit2620-crt-{case}-{}", if wide { 64 } else { 32 }));
            let acts = (case == "stream").then_some((THREE, DLL_PROCESS_DETACH, "file"));
            let mut process = Process::new(wide, acts);
            process.plays(case);
            if let Some(code) = process.ended {
                process.say(format!("exit code {code:x}"));
                process_ended(&process.ctx);
            }
            assert_eq!(process.lines.join(" | "), lines, "{case}, 64-bit {wide}");
            cases += 1;
        }
        assert_eq!(cases, 7);
    }

    #[test]
    fn crt_exits_and_onexit_tables_tell_dlls_as_on_windows() {
        replay(true);
        replay(false);
    }
}

// ── Extracted from `image2451_tests` ───────────────────────────────────────

mod image2451 {
    use crate::kernel::memory::GuestMemory;
    use crate::kernel::pe::testing::pe;
    use crate::win32::shares::loaded;
    use crate::win32::xview_support::Proc;

    const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/image2451-windows.txt");
    const NAMES: u32 = 0x11_0000;
    const TARGET: &str = "C:\\w\\target.dll";
    const KINDS: [&str; 5] = ["none", "exe", "dll", "image", "data"];

    fn windows(case: &str, kind: &str) -> &'static str {
        let mut lines = WINDOWS.lines().skip_while(|line| *line != case);
        lines.next().unwrap();
        lines
            .take_while(|line| line.starts_with("    "))
            .filter(|line| !line.starts_with("    2022 "))
            .find_map(|line| line.trim_start().split_once(" => ").filter(|(kinds, _)| kinds.split(',').any(|k| k == kind)))
            .unwrap()
            .1
    }

    fn host(guest: &str) -> ::std::path::PathBuf {
        crate::win32::crt::drive_root().join(guest[3..].replace('\\', "/"))
    }

    fn fresh(wide: bool) {
        let folder = host("C:\\w");
        let _ = ::std::fs::remove_dir_all(&folder);
        ::std::fs::create_dir_all(&folder).unwrap();
        ::std::fs::write(host(TARGET), pe(wide, true, &[], &["otw_probe_2451"])).unwrap();
    }

    fn name(proc: &mut Proc, index: u32, text: &str) -> u64 {
        let at = NAMES + index * 0x400;
        let units: Vec<u8> = text.encode_utf16().chain([0, 0]).flat_map(u16::to_le_bytes).collect();
        proc.m.write_bytes(at, &units).unwrap();
        u64::from(at)
    }

    fn errno(proc: &mut Proc, which: &str) -> u32 {
        let at = proc.call("msvcrt.dll", which, &[]).0 as u32;
        proc.m.read_u32(at).unwrap()
    }

    struct Holder {
        process: Proc,
        module: u64,
    }

    impl Holder {
        fn new(wide: bool, kind: &'static str) -> Holder {
            let mut process = Proc::new(wide);
            let mut module = 0;
            let flags = match kind {
                "none" => None,
                "exe" => {
                    let (pid, token) = (process.pid(), process.ctx.shared.borrow().token.clone());
                    loaded::runs(pid, &token, TARGET.as_bytes());
                    None
                }
                "dll" => Some(0),
                "image" => Some(0x20),
                _ => Some(2),
            };
            if let Some(flags) = flags {
                let path = name(&mut process, 0, TARGET);
                module = process.k32("LoadLibraryExW", &[path, 0, flags]);
                assert_ne!(module, 0);
            }
            Holder { process, module }
        }

        fn let_go(mut self) {
            if self.module != 0 {
                assert_eq!(self.process.k32("FreeLibrary", &[self.module]), 1);
            }
            self.process.end();
        }
    }

    #[test]
    fn the_c_library_says_a_loaded_file_is_in_use() {
        for wide in [true, false] {
            let _drive = crate::win32::crt::TestDir::drive(&format!("image2451-crt-{}", if wide { 64 } else { 32 }));
            crate::win32::ntfile::rename::test_ntfs(true);
            let mut actor = Proc::new(wide);
            for kind in KINDS {
                for mode in ["rb", "r+b", "ab", "wb", "w+b"] {
                    fresh(wide);
                    let holder = Holder::new(wide, kind);
                    let (path, how) = (name(&mut actor, 0, TARGET), name(&mut actor, 1, mode));
                    let file = actor.call("msvcrt.dll", "_wfopen", &[path, how]).0;
                    let said = if file != 0 {
                        actor.call("msvcrt.dll", "fclose", &[file]);
                        "ok errno 0 dos 0".into()
                    } else {
                        format!("NULL errno {} dos {}", errno(&mut actor, "_errno"), errno(&mut actor, "__doserrno"))
                    };
                    assert_eq!(said, windows(&format!("_wfopen {mode}"), kind), "{kind} _wfopen {mode}");
                    holder.let_go();
                }
                fresh(wide);
                let holder = Holder::new(wide, kind);
                let path = name(&mut actor, 0, TARGET);
                let removed = actor.call("msvcrt.dll", "_wremove", &[path]).0 as i32;
                let said = if removed == 0 {
                    "0 errno 0 dos 0".into()
                } else {
                    format!("{removed} errno {} dos {}", errno(&mut actor, "_errno"), errno(&mut actor, "__doserrno"))
                };
                assert_eq!(said, windows("_wremove", kind), "{kind} _wremove");
                holder.let_go();
            }
            actor.end();
        }
    }
}

// ── Extracted from `lockless`, `nt`, `seh64`, `sync`, `unicode`, `vmem`, `x64` ──

mod misc_crt {
    use ::std::collections::BTreeMap;
    use crate::kernel::memory::NTDLL_HANDLE;
    use crate::kernel::pe::ImportName;
    use crate::kernel::syscall::{Args, SystemCalls};
    use crate::win32::nt6::testing::{x64, Calls, High, Sparse, HIGH};
    use crate::win32::{lockless, ucrt, unicode, ApiContext, GuestMemory};

    struct Stack(BTreeMap<u64, u8>);
    impl lockless::Memory for Stack {
        fn read(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            self.read_present(va, len)
        }
        fn write(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            self.write_present(va, bytes)
        }
        fn read_present(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u64).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_present(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u64, b);
            }
            Some(())
        }
    }

    #[test]
    fn fputc_to_stderr_going_to_the_log_goes_without_the_lock_until_that_changes() {
        assert!(lockless::handles("msvcrt.dll", "fputc") && lockless::handles("ucrtbase.dll", "fputc") && !lockless::handles("libvlccore.dll", "fputc"));
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(8);
        let iob = |m: &mut Sparse, n: u64| ucrt::call(&ctx, m, "__acrt_iob_func", &[n]).unwrap().wide.unwrap();
        let (stdout, stderr) = (iob(&mut memory, 1), iob(&mut memory, 2));
        let kernel = ctx.shared.borrow().heap.same();
        let on = |args: &[u64]| lockless::heap_call("fputc", args, &kernel, 1, &mut Stack(BTreeMap::new()));
        assert_eq!(on(&[u64::from(b'x'), stderr]), None);
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'['), stderr]).unwrap();
        assert_eq!(on(&[u64::from(b'x'), stderr]), None);
        ucrt::call(&ctx, &mut memory, "_lock_file", &[stderr]).unwrap();
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'['), stderr]).unwrap();
        assert_eq!(on(&[u64::from(b'x'), stderr]), Some(u64::from(b'x')));
        assert_eq!(lockless::heap_call("fputc", &[u64::from(b'x'), stderr], &kernel, 2, &mut Stack(BTreeMap::new())), None);
        assert_eq!(on(&[0x141, stderr]), Some(0x41));
        assert_eq!(on(&[u64::from(b'x'), stdout]), None);
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'o'), stdout]).unwrap();
        assert_eq!(on(&[u64::from(b'x'), stdout]), None);
        ucrt::call(&ctx, &mut memory, "_unlock_file", &[stderr]).unwrap();
        assert_eq!(on(&[u64::from(b'x'), stderr]), None);
        let set_std_handle = |m: &mut Sparse| {
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName("SetStdHandle".into()), &[(-12i32) as u32, 0x1234], 0).unwrap()
        };
        let changes: [&dyn Fn(&mut Sparse); 3] = [
            &|m| {
                let _ = set_std_handle(m);
            },
            &|m| {
                let copy = ucrt::call(&ctx, m, "_dup", &[1]).unwrap().wide.unwrap();
                let _ = ucrt::call(&ctx, m, "_close", &[copy]);
            },
            &|m| {
                let _ = ucrt::call(&ctx, m, "fclose", &[stdout]);
            },
        ];
        for (i, change) in changes.iter().enumerate() {
            kernel.set_log_stream(stderr as u32, 1);
            change(&mut memory);
            assert_eq!(on(&[u64::from(b'x'), stderr]), None, "change {i}");
        }
        ucrt::call(&ctx, &mut memory, "_lock_file", &[stderr]);
        ucrt::call(&ctx, &mut memory, "fputc", &[u64::from(b'x'), stderr]);
        assert_eq!(kernel.log_stream(), (0, 0));
    }

    #[test]
    fn wcscpy_s_reaches_strings_above_4_gib() {
        const HEAP: u64 = 0x8_0000_0000;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut m = High::new();
        let a = HEAP + 0x100;
        unicode::write_wide_at(&mut m, a, &"viewModel".encode_utf16().collect::<Vec<_>>(), true);
        let args = Args::new(vec![HEAP + 0x700, 16, a], true);
        let outcome = SystemCalls::call(&ctx, &mut m, "ucrtbase.dll", &ImportName::ByName("wcscpy_s".into()), &args, 0).unwrap();
        assert_eq!(outcome.wide, Some(0));
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr_at(&mut m, HEAP + 0x700)), "viewModel");
    }

    #[test]
    fn a_32_bit_ntdll_exports_crt_string_functions_jumping_to_their_thunks() {
        let mut ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        ctx.builtin = ::std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
        let mut memory = Sparse::new(4);
        let _ = crate::win32::kernel32::dynamic_thunk(&ctx, "KERNEL32.dll", "GetTickCount");
        for (base, _, headers) in crate::kernel::memory::system_images32() {
            let _ = memory.write_bytes(base, &headers);
        }
        crate::win32::nt::ntdll_exports(&ctx, &mut memory);
        let dir = memory.read_u32(NTDLL_HANDLE + 0x98 + 96).unwrap();
        let count = memory.read_u32(NTDLL_HANDLE + dir + 24).unwrap();
        let functions = NTDLL_HANDLE + memory.read_u32(NTDLL_HANDLE + dir + 28).unwrap();
        let names = NTDLL_HANDLE + memory.read_u32(NTDLL_HANDLE + dir + 32).unwrap();
        let ordinals = NTDLL_HANDLE + memory.read_u32(NTDLL_HANDLE + dir + 36).unwrap();
        let export_rva = |memory: &mut Sparse, wanted: &str| -> Option<u32> {
            for i in 0..count {
                let name_rva = memory.read_u32(names + 4 * i)?;
                if crate::win32::read_cstr(memory, NTDLL_HANDLE + name_rva) == wanted.as_bytes() {
                    let ord_bytes = memory.read_bytes(ordinals + 2 * i, 2)?;
                    let ord = u16::from_le_bytes([ord_bytes[0], ord_bytes[1]]) as u32;
                    return memory.read_u32(functions + 4 * ord);
                }
            }
            None
        };
        for name in ["_strnicmp", "strlen", "wcslen"] {
            let rva = export_rva(&mut memory, name).unwrap_or_else(|| panic!("{name} not exported"));
            let at = NTDLL_HANDLE + rva;
            let stub = memory.read_bytes(at, 11).unwrap();
            assert_eq!(&stub[..6], crate::kernel::thunk::Width::X86.prologue(), "{name}");
            assert_eq!(stub[6], 0xE9, "{name}");
        }
    }

    #[test]
    fn the_c_runtimes_32_bit_frame_and_xcpt_filter_reach_the_top_level_filter() {
        use crate::kernel::eh;
        use crate::win32::seh64::test_support::{Recorded, RECORD};

        struct CrtFrame<'a> {
            ctx: &'a ApiContext,
            bytes: BTreeMap<u32, u8>,
            funclet: u64,
            answer: u32,
            calls: Vec<(u64, u64)>,
            answers: Vec<i32>,
        }
        impl GuestMemory for CrtFrame<'_> {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                for (i, &b) in bytes.iter().enumerate() {
                    self.bytes.insert(va + i as u32, b);
                }
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
            fn ptr_size(&self) -> u32 {
                4
            }
            fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
                let pointers = match ebp {
                    Some(ebp) => self.read_u32(ebp - 0x14)? as u64,
                    None => args.first().copied().unwrap_or(0) as u64,
                };
                if u64::from(func) == self.funclet {
                    let verdict = crate::win32::xp::unhandled_exception_filter(self.ctx, self, pointers);
                    self.answers.push(verdict);
                    return Some(verdict as u32);
                }
                self.calls.push((u64::from(func), pointers));
                Some(self.answer)
            }
        }

        const FRAME: u32 = 0x3000;
        const SCOPES: u32 = 0x3100;
        const FILTER: u32 = 0x40_1500;
        fn run<'a>(ctx: &'a ApiContext, answer: u32) -> (u32, CrtFrame<'a>) {
            let mut memory = CrtFrame { ctx, bytes: BTreeMap::new(), funclet: u64::from(FILTER), answer, calls: Vec::new(), answers: Vec::new() };
            memory.write_u32(FRAME + 8, SCOPES).unwrap();
            memory.write_u32(FRAME + 12, 0).unwrap();
            for (i, value) in [u32::MAX, FILTER, 0x40_1600].into_iter().enumerate() {
                memory.write_u32(SCOPES + i as u32 * 4, value).unwrap();
            }
            memory.write_u32(RECORD, 0xC000_0094).unwrap();
            let disposition = crate::win32::cxx::except_handler3(ctx, &mut memory, RECORD, FRAME, 0x5000);
            (disposition, memory)
        }
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().unhandled_filter = 0x40_1000;
        let (disposition, mut memory) = run(&ctx, u32::MAX);
        assert_eq!(disposition, 0);
        assert_eq!(memory.answers, [eh::EXCEPTION_CONTINUE_EXECUTION]);
        assert_eq!(memory.calls.len(), 1);
        let (filter, pointers) = memory.calls[0];
        assert_eq!(filter, 0x40_1000);
        assert_eq!((memory.read_u32(pointers as u32), memory.read_u32(pointers as u32 + 4)), (Some(RECORD), Some(0x5000)));
        let (_, memory) = run(&ctx, 0);
        assert_eq!((memory.answers.as_slice(), memory.calls.len()), ([1].as_slice(), 1));

        let mut rec = Recorded { continuing: vec![0x40_1000], ..Recorded::default() };
        assert_eq!(crate::win32::cxx::xcpt_filter(&ctx, &mut rec, 0xC000_0094, 0x1800), 0xFFFF_FFFF);
        assert_eq!(rec.calls.len(), 1);
    }

    #[test]
    fn ucrt_endthreadex_and_endthread_leave_callbacks_as_on_windows() {
        use ::std::sync::atomic::{AtomicU32, Ordering};
        use crate::kernel::{memory::ThreadRun, terminate};
        use crate::win32::dll_notices::{attach, initialised, thread_begins};
        use crate::win32::{sync, LoadedModule};

        const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/leave2655-windows.txt");
        const ANSWER: u32 = 0x12_0000;
        const CLASS: u32 = 0x12_0200;
        const DLL_BASE: u32 = 0x1000_0000;
        const DLL_MAIN: u32 = DLL_BASE + 0x10;
        const ENUM: u32 = 0x40_1000;
        const PROC: u32 = 0x40_2000;
        const WORK: u32 = 0x40_6000;
        static NEXT: AtomicU32 = AtomicU32::new(0x2656_0000);

        struct Process {
            memory: Sparse,
            ctx: ApiContext,
            wide: bool,
            first: u32,
            worker: u32,
            worker_handle: u64,
            thread: u32,
            depth: u32,
            way: &'static str,
            called: u32,
            detached: u32,
            leaves: Option<u32>,
            lines: Vec<String>,
        }

        impl GuestMemory for Process {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> { self.memory.read_bytes(va, len) }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> { self.memory.write_bytes(va, bytes) }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> { self.memory.write_u32(va, value) }
            fn ptr_size(&self) -> u32 { self.memory.ptr_size() }
            fn current_thread(&self) -> u32 { self.thread }
            fn create_thread(&mut self, _: u32, _: u32, _: u32) -> Option<u32> {
                self.worker = NEXT.fetch_add(4, Ordering::Relaxed);
                Some(self.worker)
            }
            fn run_thread(&mut self, _: u32) -> Option<ThreadRun> { None }
            fn end_thread(&mut self, code: u32) -> bool {
                if self.thread == self.first || self.depth > 0 { return false; }
                self.leaves = Some(code);
                true
            }
            fn stopping(&self) -> bool { sync::leaving(self) }
            fn callback_levels(&self) -> Vec<u64> { vec![0; self.depth as usize] }
            fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
                if self.stopping() { return None; }
                self.depth += 1;
                match func {
                    DLL_MAIN => self.detached += u32::from(args[1] == 3),
                    ENUM => {
                        self.called += 1;
                        match self.way {
                            "ExitThread" => drop(self.call("KERNEL32.dll", "ExitThread", &[4])),
                            "_endthreadex" => drop(self.call("ucrtbase.dll", "_endthreadex", &[5])),
                            "_endthread" => drop(self.call("ucrtbase.dll", "_endthread", &[])),
                            "FreeLibraryAndExitThread" => drop(self.call("KERNEL32.dll", "FreeLibraryAndExitThread", &[0, 6])),
                            "RtlExitUserThread" => drop(self.call("ntdll.dll", "RtlExitUserThread", &[7])),
                            "TerminateThread" => drop(self.call("KERNEL32.dll", "TerminateThread", &[u64::MAX - 1, 8])),
                            "NtTerminateThread" => drop(self.call("ntdll.dll", "NtTerminateThread", &[0, 9])),
                            other => panic!("{other}"),
                        }
                    }
                    PROC => return Some(self.call("USER32.dll", "DefWindowProcA", &args[..4]).0),
                    other => panic!("{other:#x}"),
                }
                self.depth -= 1;
                (!self.stopping()).then_some(1)
            }
            fn call_guest_ex(&mut self, func: u32, args: &[u32], _: Option<u32>, _: Option<u32>) -> Option<u32> {
                let args: Vec<u64> = args.iter().map(|&a| a.into()).collect();
                self.call_guest_wide(func, &args).map(|v| v as u32)
            }
        }

        impl Process {
            fn call(&mut self, dll: &str, name: &str, args: &[u64]) -> (u64, u32) {
                let (ctx, wide) = (self.ctx.clone(), self.wide);
                ctx.set_thread_error(self, wide, 1234);
                sync::whole_slice(&ctx);
                let out = SystemCalls::call(&ctx, self, dll, &ImportName::ByName(name.into()), &Args::from_wide(args, wide), 0).unwrap();
                let error = ctx.shared.borrow().last_error;
                (out.wide.unwrap_or(out.value.into()), error)
            }
            fn starts(&mut self) {
                self.worker_handle = self.call("KERNEL32.dll", "CreateThread", &[0, 0, WORK.into(), 0, 0, 0]).0;
                self.thread = self.worker;
                let ctx = self.ctx.clone();
                thread_begins(&ctx, self);
                self.thread = self.first;
                self.detached = 0;
            }
        }

        let expected = WINDOWS.lines().find_map(|l| l.strip_prefix("ways: ")).unwrap();
        for wide in [true, false] {
            let ctx = ApiContext::default();
            let first = NEXT.fetch_add(4, Ordering::Relaxed);
            {
                let mut s = ctx.shared.borrow_mut();
                s.x64 = wide;
                s.main_thread = first;
            }
            let mut p = Process {
                memory: Sparse::new(if wide { 8 } else { 4 }),
                ctx, wide, first, worker: 0, worker_handle: 0, thread: first,
                depth: 0, way: "", called: 0, detached: 0, leaves: None, lines: Vec::new(),
            };
            p.ctx.modules.borrow_mut().push(LoadedModule { name: "d.dll".into(), image_base: DLL_BASE, size: 0x1000, entry: DLL_MAIN, ..Default::default() });
            let ctx = p.ctx.clone();
            if attach(&ctx, &mut p, DLL_BASE).is_some() { initialised(&ctx, DLL_BASE); }
            p.write_bytes(CLASS, b"LeaveCrt\0").unwrap();
            let wndclass = CLASS + 0x40;
            if wide {
                p.write_u64(wndclass + 8, PROC.into()).unwrap();
                p.write_u64(wndclass + 64, CLASS.into()).unwrap();
            } else {
                p.write_u32(wndclass + 4, PROC).unwrap();
                p.write_u32(wndclass + 36, CLASS).unwrap();
            }
            p.call("USER32.dll", "RegisterClassA", &[wndclass.into()]);
            p.starts();
            p.call("USER32.dll", "CreateWindowExA", &[0, CLASS.into(), CLASS.into(), 0, 0, 0, 10, 10, 0, 0, 0, 0]);
            for way in ["ExitThread", "_endthreadex", "_endthread", "FreeLibraryAndExitThread", "RtlExitUserThread", "TerminateThread", "NtTerminateThread"] {
                p.way = way;
                p.thread = p.worker;
                p.call("USER32.dll", "EnumWindows", &[ENUM.into(), 0]);
                let code = p.leaves.take().or_else(|| terminate::code_of(p.worker)).unwrap();
                terminate::forget(p.worker);
                let ctx = p.ctx.clone();
                sync::thread_exited(&ctx, p.worker, code);
                p.thread = p.first;
                let wh = p.worker_handle;
                let waited = p.call("KERNEL32.dll", "WaitForSingleObject", &[wh, 0]).0;
                p.call("KERNEL32.dll", "GetExitCodeThread", &[wh, ANSWER.into()]);
                let exit = p.read_u32(ANSWER).unwrap();
                p.lines.push(format!("{way}: waited {waited}, code {exit}, detached {}", p.detached));
                p.starts();
            }
            p.lines.push(format!("called {}", p.called));
            assert_eq!(p.lines.join(" | "), expected, "{wide}");
        }
    }

    #[test]
    fn crt_command_lines_and_argv_give_wide_whole_and_narrow_in_code_page() {
        const LINE: &str = "\"C:\\Programy\\Żółw\\app.exe\" \"C:\\Dane\\Zażółć 漢字 🐢.txt\" /D=C:\\Programy\\Żółw";
        const NARROW: u32 = 0x0002_4000;
        const OUT: u32 = 0x0003_0000;

        struct Program {
            ctx: ApiContext,
            memory: Sparse,
            x64: bool,
        }
        impl Program {
            fn started_with(tag: &str, x64: bool) -> Self {
                let _root = crate::win32::crt::TestDir::drive(&format!("unicmd-crt-{tag}-{}", if x64 { 64 } else { 32 })).kept();
                let ctx = ApiContext::default();
                {
                    let mut shared = ctx.shared.borrow_mut();
                    shared.x64 = x64;
                    shared.command_line = LINE.to_string();
                }
                let mut memory = Sparse::new(if x64 { 8 } else { 4 });
                let mut narrow = unicode::string_to_cp(LINE);
                narrow.push(0);
                let _ = memory.write_bytes(NARROW, &narrow);
                let mut p = Self { ctx, memory, x64 };
                p.ctx.command_line_va = NARROW;
                p
            }
            fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
                let import = ImportName::ByName(name.into());
                let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
                SystemCalls::call(&self.ctx, &mut self.memory, dll, &import, &args, 0).unwrap().value
            }
            fn ptr(&mut self, va: u32) -> u32 {
                self.memory.read_ptr(va).unwrap() as u32
            }
            fn wide_list(&mut self, list: u32, count: u32) -> Vec<String> {
                let step = if self.x64 { 8 } else { 4 };
                (0..count).map(|i| {
                    let at = self.ptr(list + i * step);
                    String::from_utf16_lossy(&unicode::read_wstr(&mut self.memory, at))
                }).collect()
            }
            fn narrow_list(&mut self, list: u32, count: u32) -> Vec<Vec<u8>> {
                let step = if self.x64 { 8 } else { 4 };
                (0..count).map(|i| {
                    let at = self.ptr(list + i * step);
                    crate::win32::read_cstr(&mut self.memory, at)
                }).collect()
            }
        }

        let narrow_line = unicode::string_to_cp(LINE);
        for x64 in [false, true] {
            let mut p = Program::started_with("cmdln", x64);
            let w = p.call("msvcrt.dll", "__p__wcmdln", &[]);
            let at = p.ptr(w);
            assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut p.memory, at)), LINE);
            let a = p.call("msvcrt.dll", "__p__acmdln", &[]);
            let at = p.ptr(a);
            assert_eq!(crate::win32::read_cstr(&mut p.memory, at), narrow_line);

            let mut p = Program::started_with("argv", x64);
            let argc = p.call("ucrtbase.dll", "__p___argc", &[]);
            let n = p.memory.read_u32(argc).unwrap();
            assert_eq!(n, 3);
            let wargv = p.call("ucrtbase.dll", "__p___wargv", &[]);
            let wlist = p.ptr(wargv);
            assert_eq!(p.wide_list(wlist, n)[1], "C:\\Dane\\Zażółć 漢字 🐢.txt");
            let argv = p.call("ucrtbase.dll", "__p___argv", &[]);
            let alist = p.ptr(argv);
            assert_eq!(p.narrow_list(alist, n)[1], b"C:\\Dane\\Zaz\xF3lc ?? ??.txt");
            let rest = p.call("ucrtbase.dll", "_get_wide_winmain_command_line", &[]);
            assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut p.memory, rest)), "\"C:\\Dane\\Zażółć 漢字 🐢.txt\" /D=C:\\Programy\\Żółw");
            let rest = p.call("ucrtbase.dll", "_get_narrow_winmain_command_line", &[]);
            assert_eq!(crate::win32::read_cstr(&mut p.memory, rest), b"\"C:\\Dane\\Zaz\xF3lc ?? ??.txt\" /D=C:\\Programy\\Z\xF3lw");
        }

        let mut p64 = Program::started_with("wmain64", true);
        let (argc, argv, env) = (OUT, OUT + 8, OUT + 16);
        assert_eq!(p64.call("msvcrt.dll", "__wgetmainargs", &[argc, argv, env, 0, OUT + 24]), 0);
        let n = p64.memory.read_u32(argc).unwrap();
        let list64 = p64.ptr(argv);
        assert_eq!(p64.wide_list(list64, n), ["C:\\Programy\\Żółw\\app.exe", "C:\\Dane\\Zażółć 漢字 🐢.txt", "/D=C:\\Programy\\Żółw"]);
        assert_eq!(p64.call("msvcrt.dll", "__getmainargs", &[argc, argv, env, 0, OUT + 24]), 0);
        let list64 = p64.ptr(argv);
        assert_eq!(p64.narrow_list(list64, n)[2], unicode::string_to_cp("/D=C:\\Programy\\Żółw"));

        let mut p32 = Program::started_with("wmain32", false);
        let want = ["C:\\Programy\\Żółw\\app.exe", "C:\\Dane\\Zażółć 漢字 🐢.txt", "/D=C:\\Programy\\Żółw"];
        let (argc, argv, env) = (OUT, OUT + 4, OUT + 8);
        assert_eq!(p32.call("msvcrt.dll", "__wgetmainargs", &[argc, argv, env, 0, OUT + 12]), 0);
        let list32 = p32.ptr(argv);
        assert_eq!(p32.wide_list(list32, 3), want);
        let narrow: Vec<Vec<u8>> = want.iter().map(|a| unicode::string_to_cp(a)).collect();
        assert_eq!(p32.call("msvcrt.dll", "__getmainargs", &[argc + 0x40, argv + 0x40, env + 0x40, 0, OUT + 0x50]), 0);
        let list = p32.ptr(argv + 0x40);
        assert_eq!(p32.narrow_list(list, 3), narrow);
        let variable = |p: &mut Program, name: &str| {
            let at = crate::win32::msvcrt::variable(&p.ctx, &mut p.memory, name).unwrap();
            p.ptr(at)
        };
        assert_eq!(variable(&mut p32, "__argc"), 3);
        let argv_var = variable(&mut p32, "__argv");
        assert_eq!(p32.narrow_list(argv_var, 3), narrow);
        let wargv_var = variable(&mut p32, "__wargv");
        assert_eq!(p32.wide_list(wargv_var, 3), want);
    }

    #[test]
    fn collate_guest_c_runtime_collation_is_code_units() {
        let crt = |name: &str, a: &str, b: &str| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            let mut m = Sparse::new(8);
            for (at, text) in [(0x1000u32, a), (0x2000u32, b)] {
                let wide_bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                m.write_bytes(at, &wide_bytes).unwrap();
                let narrow_bytes: Vec<u8> = text.chars().map(|c| c as u32 as u8).chain([0]).collect();
                m.write_bytes(at + 0x800, &narrow_bytes).unwrap();
            }
            let narrow = if name.contains("str") { 0x800 } else { 0 };
            let outcome = ucrt::call(&ctx, &mut m, name, &[0x1000 + narrow, 0x2000 + narrow]).unwrap();
            outcome.wide.unwrap_or(outcome.value as u64) as u32 as i32
        };
        assert!(crt("wcscoll", "a", "B") > 0);
        assert!(crt("strcoll", "a", "B") > 0);
        assert!(crt("_wcsicoll", "a", "B") < 0);
        assert!(crt("_stricoll", "_", "a") < 0);
        assert_eq!(crt("_wcsicoll", "ABC", "abc"), 0);
    }

    #[test]
    fn a_full_32_bit_heap_grows_for_malloc_too() {
        #[derive(Default)]
        struct Space {
            next: u32,
        }
        impl GuestMemory for Space {
            fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> { Some(vec![0; len]) }
            fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> { Some(()) }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> { Some(()) }
            fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
                let at = self.next.max(preferred);
                self.next = at + size;
                Some(at)
            }
            fn map_exact(&mut self, _va: u32, _size: u32) -> bool { true }
        }
        const POOL: u32 = 0x7000_0000;
        const HEAP_GROWTH: u32 = 16 * 1024 * 1024;
        for (dll, name, args) in [
            ("msvcrt.dll", "malloc", vec![8_392_703]),
            ("msvcrt.dll", "calloc", vec![8_392_703, 1]),
            ("msvcrt.dll", "realloc", vec![0, 8_392_703]),
            ("msvcrt.dll", "??2@YAPAXI@Z", vec![8_392_703]),
        ] {
            let ctx = ApiContext::default();
            let mut space = Space { next: POOL };
            let call = |space: &mut Space, dll: &str, name: &str, args: &[u32]| {
                SystemCalls::call(&ctx, space, dll, &ImportName::ByName(name.into()), &Args::narrow(args), 0).unwrap().value
            };
            assert!(ctx.shared.borrow().heap.alloc(crate::kernel::memory::HEAP_SIZE - 0x10_0000).is_some());
            let block = call(&mut space, dll, name, &args);
            assert_eq!((block, space.next), (POOL, POOL + HEAP_GROWTH), "{name}");
            assert_eq!(ctx.shared.borrow().heap.size_of(block), Some(8_392_703), "{name}");
            let moved = call(&mut space, "msvcrt.dll", "realloc", &[block, 20_000_000]);
            assert_eq!(moved, POOL + HEAP_GROWTH, "{name}");
            assert_eq!(ctx.shared.borrow().heap.size_of(block), None, "{name}");
        }
    }

    #[test]
    fn ucrt_beginthreadex_keeps_high_start_and_parameter_and_powf_allocates_at_most_once() {
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        let call64 = |ctx: &ApiContext, memory: &mut Calls, dll: &str, name: &str, args: &[u64]| {
            let outcome = crate::win32::x64::call(ctx, memory, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap();
            outcome.wide.unwrap_or(u64::from(outcome.value))
        };
        const HIGH2: u64 = HIGH + 0x100;
        assert_ne!(call64(&ctx, &mut memory, "ucrtbase.dll", "_beginthreadex", &[0, 0, HIGH2, 0x98, 0, 0]), 0);
        let start = ctx.shared.borrow().sync.starts.values().find(|s| s.1 == 0x98).unwrap().0;
        assert_eq!(crate::win32::x64::code_target(&ctx, start), HIGH2);

        const DATA: u64 = 0x1_0000_0042;
        assert_ne!(call64(&ctx, &mut memory, "ucrtbase.dll", "_beginthreadex", &[0, 0, 0x0040_7000, DATA + 1, 0, 0]), 0);
        let param = ctx.shared.borrow().sync.starts.values().find(|s| s.0 == 0x0040_7000).unwrap().1;
        assert_eq!(param, DATA + 1);

        let import = ImportName::ByName("powf".into());
        let args = Args::from_wide(&[], true);
        SystemCalls::call(&ctx, &mut memory, "api-ms-win-crt-math-l1-1-0.dll", &import, &args, 0);
        let (outcome, made) = crate::kernel::sized::TestHeap::counted(|| {
            SystemCalls::call(&ctx, &mut memory, "api-ms-win-crt-math-l1-1-0.dll", &import, &args, 0)
        });
        assert!(outcome.is_some());
        assert!(made <= 1, "powf: {made} allocations");
        let _ = HIGH;
    }
}
