//! An import's kept route against the whole walk (#2888): for every
//! function OTW's files of the system DLLs export and every entry point
//! OTW binds, for a 32-bit and for a 64-bit program, the route leaves
//! out only parts that say no to the import, the part that answers is
//! the same one, and the parts asked through a stage answer nothing
//! their stage says no to. A part given a stage it does not keep to (a
//! function it answers and does not count, a stage asked of another DLL
//! or name than the part gets) fails here. This crate has the test
//! because only here every leaf is registered. No clock.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::cell::Cell;

use crate::kernel::pe::{ImportName, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_I386};
use crate::kernel::routes::{Route, Routes};
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::{last_error, x64, x86, Sparse};
use crate::win32::route::{part_answers, Stage};
use crate::win32::{api_set_host, entry_points, system_exports, ApiContext, ApiOutcome};

/// Every import a program can have of OTW: (pe32, DLL, import), from
/// the export lists of both widths and the entry points OTW binds
/// itself.
fn imports() -> Vec<(bool, String, ImportName)> {
    crate::leaves::register();
    let mut found = Vec::new();
    for dll in system_exports::dlls() {
        for (pe32, machine) in [(false, IMAGE_FILE_MACHINE_AMD64), (true, IMAGE_FILE_MACHINE_I386)] {
            for export in system_exports::of_machine(dll, machine) {
                // By name and by ordinal: a program may import either.
                if let Some(name) = export.name {
                    found.push((pe32, dll.to_string(), ImportName::ByName(name.to_string())));
                }
                found.push((pe32, dll.to_string(), ImportName::Ordinal(export.ordinal)));
            }
        }
    }
    for (dll, name) in entry_points() {
        for pe32 in [false, true] {
            found.push((pe32, dll.clone(), ImportName::ByName(name.clone())));
        }
    }
    assert!(found.len() > 10_000, "the export lists: {} imports", found.len());
    found
}

/// The DLLs the walk gives its parts for an import of `dll`: the DLL
/// itself and its API set's host.
fn as_given(dll: &str) -> Vec<&str> {
    let mut given = vec![dll];
    given.extend(api_set_host(dll).filter(|host| !host.eq_ignore_ascii_case(dll)));
    given
}

/// What a walk past every stage hears for `dll!name` with `route`: each
/// stage's answer, and how many of them were asked.
fn walk(route: &Route, dll: &str, name: &ImportName) -> (Vec<bool>, usize) {
    let asked = Cell::new(0);
    let heard = Stage::ALL
        .iter()
        .map(|&stage| {
            route.open(stage as u8, || {
                asked.set(asked.get() + 1);
                stage.serves(dll, name)
            })
        })
        .collect();
    (heard, asked.get())
}

#[test]
fn each_stage_has_its_own_number_and_a_route_has_room_for_all() {
    for (number, &stage) in Stage::ALL.iter().enumerate() {
        assert_eq!(stage as usize, number, "{stage:?}");
    }
    assert_eq!(Stage::ALL.len(), Stage::LeavesFallback32 as usize + 1, "every stage is listed");
    assert!(Stage::ALL.len() <= usize::from(Route::STAGES), "{} stages", Stage::ALL.len());
}

#[test]
fn the_kept_route_and_the_whole_walk_pick_the_same_parts() {
    let imports = imports();
    let mut left_out = 0;
    for (_, dll, name) in &imports {
        for dll in as_given(dll) {
            // The whole walk: a call without a route asks every stage.
            let (whole, asked) = walk(&Route::default(), dll, name);
            assert_eq!(asked, Stage::ALL.len());
            // The import's first call hears the same and keeps the noes;
            // its later calls ask only the stages that said yes, and go
            // the same way.
            let routes = Routes::new();
            let first = routes.of(0, 1);
            assert_eq!(walk(&first, dll, name), (whole.clone(), Stage::ALL.len()), "{dll}!{name:?}: the first call");
            routes.keep(0, &first);
            let yes = whole.iter().filter(|&&open| open).count();
            let later = routes.of(0, 1);
            let (heard, asked) = walk(&later, dll, name);
            assert_eq!((&heard, asked), (&whole, yes), "{dll}!{name:?}: a call with the kept route");
            routes.keep(0, &later);
            assert_eq!(routes.of(0, 1).no(), first.no(), "{dll}!{name:?}: nothing more to keep");
            // The part that answers is the first that says yes: the same.
            let picked = |heard: &[bool]| heard.iter().position(|&open| open);
            assert_eq!(picked(&heard), picked(&whole), "{dll}!{name:?}");
            left_out += Stage::ALL.len() - yes;
        }
    }
    assert!(left_out > imports.len() * 40, "the routes leave out {left_out} questions of {} imports", imports.len());
}

#[test]
fn a_part_answers_no_call_its_stage_says_no_to() {
    // Asked itself, past its stage, with nothing and with ones for
    // arguments: a part that answers a function its stage does not know
    // would be left out by the function's route, and by the whole walk.
    let (ctx64, mut memory64) = x64();
    let (ctx32, mut memory32) = x86();
    let mut asked = 0;
    let mut wrong = Vec::new();
    for (pe32, dll, name) in imports() {
        let (ctx, memory) = if pe32 { (&ctx32, &mut memory32) } else { (&ctx64, &mut memory64) };
        for dll in as_given(&dll) {
            for &stage in Stage::ALL {
                if stage.serves(dll, &name) {
                    continue;
                }
                for args in [[0u64; 16], [1; 16]] {
                    match part_answers(stage, ctx, memory, dll, &name, &args) {
                        Some(true) => wrong.push(format!("{stage:?} answers {dll}!{name:?} ({})", if pe32 { "32-bit" } else { "64-bit" })),
                        Some(false) => asked += 1,
                        None => {}
                    }
                }
            }
        }
    }
    assert!(asked > 100_000, "{asked} asks");
    wrong.dedup();
    assert!(wrong.is_empty(), "{} parts answer calls their stages say no to:\n{}", wrong.len(), wrong.join("\n"));
}

/// A process of each width, twice: one whose calls keep their routes
/// and one whose calls go the whole walk.
struct Twins {
    wide: bool,
    kept: (ApiContext, Sparse),
    whole: (ApiContext, Sparse),
    routes: Routes,
}

/// The imports of the processes below, by their index (their thunks').
const SLOTS: usize = 64;

impl Twins {
    fn new(wide: bool) -> Self {
        crate::leaves::register();
        let process = || if wide { x64() } else { x86() };
        Twins { wide, kept: process(), whole: process(), routes: Routes::new() }
    }

    /// A GetProcAddress thunk for `dll!name` in both: its import.
    fn thunk(&self, dll: &str, name: &str) -> ImportName {
        let mut slot = 0;
        for ctx in [&self.kept.0, &self.whole.0] {
            let mut shared = ctx.shared.borrow_mut();
            slot = shared.dynamic_imports.len();
            shared.dynamic_imports.push((dll.to_string(), name.to_string()));
            shared.dynamic_resolved.push(std::rc::Rc::new((dll.to_string(), ImportName::ByName(name.to_string()))));
        }
        ImportName::ByName(format!("slot{slot}"))
    }

    /// The import at `index` called in both: what each answered.
    fn call(&mut self, index: usize, dll: &str, name: &ImportName, args: &[u64]) -> [(Option<(u32, Option<u64>, usize)>, u32); 2] {
        let seen = |outcome: Option<ApiOutcome>, ctx: &ApiContext| (outcome.map(|o| (o.value, o.wide, o.arg_count)), last_error(ctx));
        let routed = Args::from_wide(args, self.wide).routed(self.routes.of(index, SLOTS));
        let kept = SystemCalls::call(&self.kept.0, &mut self.kept.1, dll, name, &routed, 0);
        self.routes.keep(index, routed.route());
        let whole = SystemCalls::call(&self.whole.0, &mut self.whole.1, dll, name, &Args::from_wide(args, self.wide), 0);
        [seen(kept, &self.kept.0), seen(whole, &self.whole.0)]
    }
}

/// Plain functions of the core's DLLs, a leaf's, the C runtime's and
/// NTDLL's, with handle calls among them (the parts that look at the
/// arguments are asked on every call).
const CALLS: &[(&str, &str, &[u64])] = &[
    ("KERNEL32.dll", "GetVersion", &[]),
    ("KERNEL32.dll", "GetACP", &[]),
    ("api-ms-win-core-sysinfo-l1-1-0.dll", "GetVersion", &[]),
    ("KERNEL32.dll", "SetLastError", &[5]),
    ("KERNEL32.dll", "GetLastError", &[]),
    ("KERNEL32.dll", "MulDiv", &[6, 7, 2]),
    ("KERNEL32.dll", "lstrlenA", &[0]),
    ("KERNEL32.dll", "IsValidCodePage", &[1252]),
    ("KERNEL32.dll", "GetFileType", &[0x1234]),
    ("KERNEL32.dll", "CloseHandle", &[0]),
    ("KERNEL32.dll", "CloseHandle", &[0x1234]),
    ("KERNELBASE.dll", "GetFileSizeEx", &[0x1234, 0]),
    ("USER32.dll", "IsWindow", &[0]),
    ("USER32.dll", "IsWindow", &[0x1_0000]),
    ("USER32.dll", "GetSubMenu", &[0, 0]),
    ("USER32.dll", "GetSysColor", &[5]),
    ("USER32.dll", "GetSystemMetrics", &[0]),
    ("GDI32.dll", "SelectObject", &[0, 0]),
    ("GDI32.dll", "GetStockObject", &[0]),
    ("ADVAPI32.dll", "RegCloseKey", &[0]),
    ("SHELL32.dll", "IsUserAnAdmin", &[]),
    ("ntdll.dll", "RtlNtStatusToDosError", &[0xC000_0008]),
    ("ntdll.dll", "NtClose", &[0]),
    ("ole32.dll", "CoGetCurrentProcess", &[]),
    ("WS2_32.dll", "htons", &[0x1234]),
    ("VERSION.dll", "GetFileVersionInfoSizeW", &[0, 0]),
];

#[test]
fn calls_with_a_kept_route_answer_as_the_whole_walk_does() {
    for wide in [true, false] {
        let mut twins = Twins::new(wide);
        let width = if wide { "64-bit" } else { "32-bit" };
        // Each import by its DLL and name, and the same function again
        // as a GetProcAddress thunk: imports of their own.
        let mut imports: Vec<(String, ImportName, &[u64], String)> = Vec::new();
        for &(dll, name, args) in CALLS {
            imports.push((dll.to_string(), ImportName::ByName(name.to_string()), args, format!("{width} {dll}!{name}{args:x?}")));
        }
        for &(dll, name, args) in CALLS {
            imports.push(("OTW_DYNAMIC".to_string(), twins.thunk(dll, name), args, format!("{width} GetProcAddress({dll}, {name}){args:x?}")));
        }
        assert!(imports.len() <= SLOTS);
        let mut answered = 0;
        for round in 0..4 {
            for (index, (dll, name, args, shown)) in imports.iter().enumerate() {
                let [kept, whole] = twins.call(index, dll, name, args);
                assert_eq!(kept, whole, "{shown}, call {round}");
                answered += usize::from(kept.0.is_some());
            }
        }
        assert!(answered >= imports.len() * 3, "{width}: {answered} calls answered");
        // And the routes were kept: each import's later calls left out
        // the stages it came past (few for a call a part before the
        // walk refuses for its handle, most of them for a plain one).
        let mut most = 0;
        for (index, (.., shown)) in imports.iter().enumerate() {
            let no = twins.routes.of(index, SLOTS).no();
            assert_ne!(no, 0, "{shown}: no stage said no");
            most += usize::from(no.count_ones() >= 30);
        }
        assert!(most >= imports.len() / 2, "{width}: {most} imports of {} leave out most stages", imports.len());
    }
}

#[test]
fn a_call_whose_standard_handle_is_redirected_keeps_its_route() {
    // GetFileType(STD_OUTPUT_HANDLE) goes on with the handle the value
    // stands for (`no_handle::standard`): other arguments, the same
    // import, the same route.
    let mut twins = Twins::new(true);
    for ctx in [&twins.kept.0, &twins.whole.0] {
        ctx.shared.borrow_mut().std_handles[1] = 0x1234;
    }
    let name = ImportName::ByName("GetFileType".to_string());
    for round in 0..3 {
        let [kept, whole] = twins.call(0, "KERNEL32.dll", &name, &[u64::from(-11i32 as u32)]);
        assert_eq!(kept, whole, "call {round}");
    }
    assert_ne!(twins.routes.of(0, SLOTS).no(), 0);
}
