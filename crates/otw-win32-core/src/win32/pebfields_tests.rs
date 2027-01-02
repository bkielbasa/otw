//! The PEB's fields a program reads itself (#2908: System Informer's own
//! GetProcessHeap is the PEB's ProcessHeap).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
#[allow(unused_imports)]
use crate::win32::GuestMemory as _;

const PEB: u32 = 0x7FFD_E000;

/// A starting process of either width, its PEB at PEB in the TEB.
fn process(x64: bool, nt: bool) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().needs_nt = nt;
    let mut memory = Sparse::new(if x64 { 8 } else { 4 });
    let tib = memory.current_tib();
    if x64 {
        memory.write_u64(tib + 0x60, u64::from(PEB)).unwrap();
    } else {
        memory.write_u32(tib + 0x30, PEB).unwrap();
    }
    (ctx, memory)
}

fn get_process_heap(ctx: &ApiContext, memory: &mut Sparse, x64: bool) -> u64 {
    let import = crate::kernel::pe::ImportName::ByName("GetProcessHeap".into());
    let args = if x64 { Args::new(Vec::new(), true) } else { Args::narrow(&[]) };
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &args, 0).expect("GetProcessHeap").value.into()
}

#[test]
fn the_pebs_process_heap_is_the_one_get_process_heap_names() {
    for x64 in [false, true] {
        let (ctx, mut memory) = process(x64, true);
        install(&ctx, &mut memory);
        let heap = memory.read_ptr(PEB + process_heap_offset(x64)).unwrap();
        assert_ne!(heap, 0, "x64 {x64}");
        assert_eq!(heap, get_process_heap(&ctx, &mut memory, x64), "x64 {x64}");
        assert_eq!(heap, u64::from(PROCESS_HEAP));
    }
    assert_eq!((process_heap_offset(false), process_heap_offset(true)), (0x18, 0x30));
}

/// What System Informer checks before it takes its processors from the
/// basic system information: one group, 1..=64 processors.
#[test]
fn the_shared_page_says_one_group_of_the_processors_the_process_is_told() {
    let page = crate::kernel::memory::SHARED_USER_DATA;
    for (x64, machine, told) in [(true, 8, 8), (true, 200, 64), (false, 48, 32), (true, 0, 1)] {
        let (ctx, mut memory) = process(x64, true);
        ctx.shared.borrow_mut().processors = machine;
        install(&ctx, &mut memory);
        assert_eq!(memory.read_u32(page + ACTIVE_PROCESSOR_COUNT), Some(told), "x64 {x64}, {machine} processors");
        assert_eq!(told, crate::win32::processors::processor_count(&ctx, x64));
        assert_eq!(memory.read_bytes(page + ACTIVE_GROUP_COUNT, 2).as_deref(), Some(&[1u8, 0][..]));
    }
    assert_eq!((ACTIVE_PROCESSOR_COUNT, ACTIVE_GROUP_COUNT), (0x3C0, 0x3C4));
}

#[test]
fn a_windows_95_program_has_no_nt_peb_to_fill() {
    let (ctx, mut memory) = process(false, false);
    memory.write_u32(PEB + 0x18, 0x1234_5678).unwrap();
    install(&ctx, &mut memory);
    assert_eq!(memory.read_u32(PEB + 0x18), Some(0x1234_5678));
}

struct TempDrive(std::path::PathBuf);

impl TempDrive {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("otw-kuser-clock-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        Self(root)
    }
}

impl Drop for TempDrive {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn call_win32(ctx: &ApiContext, memory: &mut Sparse, x64: bool, name: &str, args: &[u64]) -> crate::win32::ApiOutcome {
    let import = crate::kernel::pe::ImportName::ByName(name.into());
    let packed = Args::from_wide(args, x64);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &packed, 0)
        .unwrap_or_else(|| panic!("{name} dispatched"))
}

#[test]
fn shared_page_clocks_agree_with_win32_apis_and_move_without_sleeping() {
    use crate::kernel::memory::SHARED_USER_DATA;
    use crate::kernel::shared_clock::{
        read_ksystem_time, INTERRUPT_TIME_OFFSET, SYSTEM_TIME_OFFSET, TICK_COUNT_MULTIPLIER,
        TICK_COUNT_MULTIPLIER_OFFSET, TICK_COUNT_OFFSET, TIME_ZONE_BIAS_OFFSET,
    };
    use crate::win32::clock::{self, zone, SystemTime};

    let _drive = TempDrive::new("agree");
    clock::stop();
    clock::hold_uptime();
    clock::pass(5_432);
    let summer = SystemTime { year: 2026, month: 7, weekday: 3, day: 1, hour: 16, minute: 0, second: 0, millis: 125 };
    assert!(clock::set_now_us(summer.to_us().unwrap()));
    zone::save(&zone::find("Eastern Standard Time").unwrap());

    for x64 in [false, true] {
        let (ctx, mut memory) = process(x64, true);
        install(&ctx, &mut memory);

        let raw = memory.read_bytes(SHARED_USER_DATA, 0x330).unwrap();
        let mult = u32::from_le_bytes(raw[TICK_COUNT_MULTIPLIER_OFFSET..TICK_COUNT_MULTIPLIER_OFFSET + 4].try_into().unwrap());
        assert_eq!(mult, TICK_COUNT_MULTIPLIER, "x64 {x64}");

        let (intr, intr_h1, intr_h2) = read_ksystem_time(&raw, INTERRUPT_TIME_OFFSET).unwrap();
        let (sys, sys_h1, sys_h2) = read_ksystem_time(&raw, SYSTEM_TIME_OFFSET).unwrap();
        let (bias, bias_h1, bias_h2) = read_ksystem_time(&raw, TIME_ZONE_BIAS_OFFSET).unwrap();
        let (ticks, tick_h1, tick_h2) = read_ksystem_time(&raw, TICK_COUNT_OFFSET).unwrap();
        assert_eq!((intr_h1, sys_h1, bias_h1, tick_h1), (intr_h2, sys_h2, bias_h2, tick_h2));

        let scratch = 0x2000u64;
        call_win32(&ctx, &mut memory, x64, "GetSystemTimeAsFileTime", &[scratch]);
        let api_sys = memory.read_u64(scratch as u32).unwrap();
        call_win32(&ctx, &mut memory, x64, "QueryInterruptTime", &[scratch + 8]);
        let api_intr = memory.read_u64((scratch + 8) as u32).unwrap();
        let ticks64_out = call_win32(&ctx, &mut memory, x64, "GetTickCount64", &[]);
        let api_ticks64 = ticks64_out.wide.unwrap_or(u64::from(ticks64_out.value));
        let api_ticks32 = call_win32(&ctx, &mut memory, x64, "GetTickCount", &[]).value;
        call_win32(&ctx, &mut memory, x64, "FileTimeToLocalFileTime", &[scratch, scratch + 16]);
        let api_local = memory.read_u64((scratch + 16) as u32).unwrap();

        assert_eq!(sys, api_sys, "x64 {x64}");
        assert_eq!(intr, api_intr, "x64 {x64}");
        assert_eq!(ticks, api_ticks64, "x64 {x64}");
        let scaled32 = ((u64::from(ticks as u32) * u64::from(mult)) >> 24) as u32;
        assert_eq!(scaled32, api_ticks32, "x64 {x64}");
        // EDT is UTC-4 (+240 minutes): LocalTime = SystemTime - TimeZoneBias.
        assert_eq!(bias as i64, 240 * 60 * 10_000_000, "x64 {x64}");
        assert_eq!(sys.wrapping_sub(bias), api_local, "x64 {x64}");
    }
}

#[test]
fn live_guest_reads_updated_shared_clocks_after_time_and_zone_change() {
    use crate::kernel::iat::{Iat, IatEntry, THUNK_BASE, THUNK_STRIDE};
    use crate::kernel::image::{Image, KERNEL_DLL, THREAD_RETURN};
    use crate::kernel::loader::MappedModule;
    use crate::kernel::memory::SHARED_USER_DATA;
    use crate::kernel::pe::{ImportName, PeImage, IMAGE_FILE_MACHINE_AMD64};
    use crate::kernel::shared_clock::TICK_COUNT_MULTIPLIER;
    use crate::win32::clock::{self, zone, SystemTime};

    let _drive = TempDrive::new("live");
    clock::stop();
    clock::hold_uptime();
    clock::pass(9_000);
    let t1 = SystemTime { year: 2026, month: 1, weekday: 4, day: 15, hour: 12, minute: 0, second: 0, millis: 0 };
    let t2 = SystemTime { year: 2026, month: 8, weekday: 6, day: 20, hour: 18, minute: 30, second: 0, millis: 0 };
    assert!(clock::set_now_us(t1.to_us().unwrap()));
    zone::save(&zone::find("Pacific Standard Time").unwrap());

    const BASE: u32 = 0x0040_0000;
    const ENTRY_RVA: u32 = 0x1000;
    const DATA: u32 = BASE + 0x2000;
    const SET_SYS_THUNK: u32 = THUNK_BASE;
    const SET_TZ_THUNK: u32 = THUNK_BASE + THUNK_STRIDE;
    const EXIT_THUNK: u32 = THUNK_BASE + 2 * THUNK_STRIDE;
    const RET_THUNK: u32 = THUNK_BASE + 3 * THUNK_STRIDE;

    let mut mem = vec![0u8; 0x3000];
    mem[0x2100..0x2110].copy_from_slice(&t2.to_bytes());
    let tokyo = clock::api::tzi_bytes(&zone::find("Tokyo Standard Time").unwrap());
    mem[0x2200..0x2200 + tokyo.len()].copy_from_slice(&tokyo);

    // x64 guest:
    // 1. Read Multiplier, SystemTime, TimeZoneBias, TickCountQuad before calls into DATA..DATA+0x20
    // 2. Call SetSystemTime(DATA + 0x100) and SetTimeZoneInformation(DATA + 0x200)
    // 3. Read SystemTime, TimeZoneBias, TickCountQuad after calls into DATA+0x20..DATA+0x38
    // 4. Call ExitProcess(0) (putting results in registers/checking via hook or reading before exit)
    // Wait: let's return the delta in ExitProcess exit code or check via a 2-step read!
    // Even better: check every value by packing comparisons or reading via a custom check:
    // ExitProcess(code) where code encodes bitmask of checks passed!
    let mut code = Vec::new();
    code.extend([0x48, 0x83, 0xEC, 0x28]); // sub rsp, 0x28
    // r12 = [0x7FFE0014] (SystemTime 1), r13 = [0x7FFE0020] (TimeZoneBias 1), r14 = [0x7FFE0320] (TickCount 1)
    code.extend([0x8B, 0x1C, 0x25]); code.extend((SHARED_USER_DATA + 0x04).to_le_bytes()); // mov ebx, [0x7FFE0004]
    code.extend([0x4C, 0x8B, 0x24, 0x25]); code.extend((SHARED_USER_DATA + 0x14).to_le_bytes()); // mov r12, [0x7FFE0014]
    code.extend([0x4C, 0x8B, 0x2C, 0x25]); code.extend((SHARED_USER_DATA + 0x20).to_le_bytes()); // mov r13, [0x7FFE0020]
    code.extend([0x4C, 0x8B, 0x34, 0x25]); code.extend((SHARED_USER_DATA + 0x320).to_le_bytes()); // mov r14, [0x7FFE0320]
    // SetSystemTime(DATA + 0x100)
    code.extend([0xB9]); code.extend((DATA + 0x100).to_le_bytes()); // mov ecx, DATA+0x100
    code.extend([0xB8]); code.extend(SET_SYS_THUNK.to_le_bytes());
    code.extend([0xFF, 0xD0]);
    // SetTimeZoneInformation(DATA + 0x200)
    code.extend([0xB9]); code.extend((DATA + 0x200).to_le_bytes()); // mov ecx, DATA+0x200
    code.extend([0xB8]); code.extend(SET_TZ_THUNK.to_le_bytes());
    code.extend([0xFF, 0xD0]);
    // Read new SystemTime into r8, new TimeZoneBias into r9
    code.extend([0x4C, 0x8B, 0x04, 0x25]); code.extend((SHARED_USER_DATA + 0x14).to_le_bytes()); // mov r8, [0x7FFE0014]
    code.extend([0x4C, 0x8B, 0x0C, 0x25]); code.extend((SHARED_USER_DATA + 0x20).to_le_bytes()); // mov r9, [0x7FFE0020]
    // Build bitmask in ecx:
    // bit 0: ebx == TICK_COUNT_MULTIPLIER
    // bit 1: r12 == t1 filetime
    // bit 2: r13 == +480 min in 100ns (PST)
    // bit 3: r14 >= 9000 (uptime_ms)
    // bit 4: r8 == t2 filetime (updated right after SetSystemTime!)
    // bit 5: r9 == -540 min in 100ns (Tokyo, updated right after SetTimeZoneInformation!)
    let check = |reg_op: &[u8], expected: u64, bit: u8| {
        let mut s = Vec::new();
        s.extend([0x48, 0xB8]); s.extend(expected.to_le_bytes()); // mov rax, expected
        s.extend(reg_op); // cmp <reg>, rax
        s.extend([0x75, 0x03]); // jne +3
        s.extend([0x83, 0xCF, 1 << bit]); // or edi, 1 << bit
        s
    };
    code.extend([0x31, 0xFF]); // xor edi, edi
    code.extend(check(&[0x48, 0x39, 0xC3], u64::from(TICK_COUNT_MULTIPLIER), 0)); // cmp rbx, rax
    code.extend(check(&[0x49, 0x39, 0xC4], clock::filetime_of_us(t1.to_us().unwrap()), 1)); // cmp r12, rax
    code.extend(check(&[0x49, 0x39, 0xC5], (480i64 * 60 * 10_000_000) as u64, 2)); // cmp r13, rax
    // bit 3: r14 >= 9000
    code.extend([0x49, 0x81, 0xFE]); code.extend(9_000u32.to_le_bytes()); // cmp r14, 9000
    code.extend([0x72, 0x03, 0x83, 0xCF, 1 << 3]); // jb +3; or edi, 8
    code.extend(check(&[0x49, 0x39, 0xC0], clock::filetime_of_us(t2.to_us().unwrap()), 4)); // cmp r8, rax
    code.extend(check(&[0x49, 0x39, 0xC1], (-540i64 * 60 * 10_000_000) as u64, 5)); // cmp r9, rax
    code.extend([0x89, 0xF9]); // mov ecx, edi
    code.extend([0xB8]); code.extend(EXIT_THUNK.to_le_bytes());
    code.extend([0xFF, 0xD0]);

    mem[ENTRY_RVA as usize..ENTRY_RVA as usize + code.len()].copy_from_slice(&code);
    let pe = PeImage {
        bytes: Vec::<u8>::new().into(),
        machine: IMAGE_FILE_MACHINE_AMD64,
        image_base: BASE,
        entry_rva: ENTRY_RVA,
        size_of_image: 0x3000,
        size_of_headers: 0x200,
        sections: Vec::new(),
        imports: Vec::new(),
        export_directory: None,
        relocations: Some((0, 0)),
        is64: true,
        preferred_base: u64::from(BASE),
        parts: None,
    };
    let iat = Iat::from_entries(vec![
        IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName("SetSystemTime".into()), slot_va: 0, thunk_va: SET_SYS_THUNK },
        IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName("SetTimeZoneInformation".into()), slot_va: 0, thunk_va: SET_TZ_THUNK },
        IatEntry { dll: "KERNEL32.dll".into(), name: ImportName::ByName("ExitProcess".into()), slot_va: 0, thunk_va: EXIT_THUNK },
        IatEntry { dll: KERNEL_DLL.into(), name: ImportName::ByName(THREAD_RETURN.into()), slot_va: 0, thunk_va: RET_THUNK },
    ]);
    let image = Image {
        modules: vec![MappedModule { name: "test.exe".into(), image: pe, memory: mem.into() }],
        iat,
        command_line_va: BASE + 0x2F00,
        command_line: "test.exe".into(),
    };
    let ctx = std::rc::Rc::new(ApiContext::default());
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().needs_nt = true;
    ctx.shared.borrow_mut().token = crate::win32::security::Token::legacy();

    let res = crate::kernel::cpu::run(&image, ctx.clone(), None).unwrap();
    assert_eq!(res.exit_code, 0b11_1111, "bitmask of checks passed: {:#08b}", res.exit_code);

    // Cached `shared_clock()` reads no environment variables and allocates nothing.
    let _ = SystemCalls::shared_clock(&*ctx);
    let env_before = std::env::reads();
    let (_, allocs) = crate::kernel::sized::TestHeap::counted(|| SystemCalls::shared_clock(&*ctx));
    assert_eq!(std::env::reads() - env_before, 0);
    assert_eq!(allocs, 0);
}
