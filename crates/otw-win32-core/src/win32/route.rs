//! The parts of the subsystem that say by a call's DLL and name alone
//! whether it may be theirs: the stages of a call's route (#2888,
//! `kernel::routes`).
//!
//! A call goes past the parts in one order, with or without a route
//! (`ApiContext::call_subsystem`, `x64::dispatch`, `dispatch_program`).
//! Where a part's first question is one of the DLL and the name alone,
//! the call asks it through [`open`]: the question is the stage's
//! [`Stage::serves`], asked of what the part itself is given there (the
//! DLL as resolved, the name as aliased). An import's call that hears no
//! keeps it, and the import's next call goes on to the next part
//! without asking. So a call with a route and one without go the same
//! way: the route only leaves out questions whose answer is known.
//!
//! What may be a stage: a question that reads nothing but the DLL and
//! the name (`serves` gets nothing else). A part that looks at the
//! arguments, at a handle, at what another process asked or at any
//! state of the process before it says no (the standard handles, the
//! stand-ins, what confines the process, the console's pending events,
//! the drawing interceptors) is no stage: it is asked on every call. A
//! part added to the walk is asked on every call until it is given a
//! stage here, and then by its own question.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub(crate) use crate::kernel::routes::Route;

use crate::kernel::pe::ImportName;
use crate::win32::dlls::registry;

/// A part of the subsystem asked by the DLL and the name alone, in the
/// order of the walk (a 64-bit call's parts, a 32-bit call's, then those
/// both come to).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Stage {
    // ── `ApiContext::call_subsystem` ──
    /// A function Windows exports from this DLL too (`also_exported`).
    AlsoExported,
    /// The file calls whose disk work runs without the lock (`slow`).
    FileCalls,
    /// A DLL's COM entry points and the class objects.
    ClassObjects,
    /// A window station's or a desktop's handle given to a handle call.
    DesktopHandles,
    /// The module calls of a data file and the resource lookups.
    DataFiles,
    // ── `x64::dispatch` ──
    Ucrt,
    Msvcrt,
    NtdllCrt64,
    Mscoree64,
    /// The leaves' 64-bit calls (`Dll::call64`).
    Leaves64,
    /// The console's functions and the handle calls it may answer.
    Console,
    Procs,
    Seh64,
    Nt,
    Nt6,
    // ── A 32-bit call in `ApiContext::call_subsystem` ──
    NtdllCrt32,
    /// The leaves whose 32-bit calls run their 64-bit code.
    LeavesWide32,
    Nt32,
    LeavesLate32,
    Nt632,
    /// What only the 64-bit path's modules have.
    X86,
    // ── `dispatch_program` ──
    Mscoree,
    Ole,
    Resources,
    Clock,
    Power,
    Sync,
    Security,
    Lsa,
    NetApi,
    Authz,
    Services,
    Apps,
    Netsh,
    SystemPrograms,
    ProcTools,
    /// The leaves' DLLs served by name (`Dll::call32`).
    Leaves32,
    Rpcrt4,
    Jobs,
    Ktm,
    RestartManager,
    KeyboardLayouts,
    Version,
    Shell,
    Registry,
    EmfDc,
    Wmf,
    TtFont,
    GdiPath,
    /// The leaves' functions by name from any DLL (`Dll::named32_call`).
    LeavesNamed32,
    KbdApi,
    XpUser,
    Profile,
    Unicode,
    Seh32,
    Xp,
    Comm,
    Misc,
    UxTheme,
    Modern,
    SmallApi,
    /// The leaves' DLLs served last (`Dll::fallback32_call`).
    LeavesFallback32,
}

impl Stage {
    /// Every stage, each at its own number.
    pub const ALL: &'static [Stage] = &[
        Stage::AlsoExported,
        Stage::FileCalls,
        Stage::ClassObjects,
        Stage::DesktopHandles,
        Stage::DataFiles,
        Stage::Ucrt,
        Stage::Msvcrt,
        Stage::NtdllCrt64,
        Stage::Mscoree64,
        Stage::Leaves64,
        Stage::Console,
        Stage::Procs,
        Stage::Seh64,
        Stage::Nt,
        Stage::Nt6,
        Stage::NtdllCrt32,
        Stage::LeavesWide32,
        Stage::Nt32,
        Stage::LeavesLate32,
        Stage::Nt632,
        Stage::X86,
        Stage::Mscoree,
        Stage::Ole,
        Stage::Resources,
        Stage::Clock,
        Stage::Power,
        Stage::Sync,
        Stage::Security,
        Stage::Lsa,
        Stage::NetApi,
        Stage::Authz,
        Stage::Services,
        Stage::Apps,
        Stage::Netsh,
        Stage::SystemPrograms,
        Stage::ProcTools,
        Stage::Leaves32,
        Stage::Rpcrt4,
        Stage::Jobs,
        Stage::Ktm,
        Stage::RestartManager,
        Stage::KeyboardLayouts,
        Stage::Version,
        Stage::Shell,
        Stage::Registry,
        Stage::EmfDc,
        Stage::Wmf,
        Stage::TtFont,
        Stage::GdiPath,
        Stage::LeavesNamed32,
        Stage::KbdApi,
        Stage::XpUser,
        Stage::Profile,
        Stage::Unicode,
        Stage::Seh32,
        Stage::Xp,
        Stage::Comm,
        Stage::Misc,
        Stage::UxTheme,
        Stage::Modern,
        Stage::SmallApi,
        Stage::LeavesFallback32,
    ];

    /// Whether the stage may have `dll!name`, by them alone: the part's
    /// own first question, of the DLL and the name the walk gives the
    /// part. (No process, no arguments: nothing here can read them.)
    pub fn serves(self, dll: &str, name: &ImportName) -> bool {
        use crate::win32 as w;
        let is = |other: &str| dll.eq_ignore_ascii_case(other);
        // The parts asked by the DLL alone, or by the import (an ordinal
        // too).
        match self {
            Stage::Ucrt => return w::is_ucrt(w::api_set_host(dll).unwrap_or(dll)),
            Stage::Msvcrt => return w::crt_base::is_msvcrt(dll),
            Stage::Mscoree64 | Stage::Mscoree => return w::mscoree::is_mscoree(dll),
            Stage::Leaves64 => return registry::arg_count64(dll, name).is_some(),
            Stage::LeavesWide32 => return registry::wide32_arg_count(dll, name).is_some(),
            Stage::LeavesLate32 => return registry::late32_arg_count(dll, name).is_some(),
            Stage::Ole => return w::ole::arg_count(dll, name).is_some(),
            _ => {}
        }
        // The others are asked by the function's name: an ordinal is
        // none of theirs.
        let Some(text) = name.as_str() else { return false };
        match self {
            Stage::Ucrt | Stage::Msvcrt | Stage::Mscoree64 | Stage::Mscoree | Stage::Leaves64 | Stage::LeavesWide32 | Stage::LeavesLate32 | Stage::Ole => false,
            Stage::AlsoExported => w::also_exported::owner(dll, text).is_some(),
            Stage::FileCalls => w::slow::is_file_call(text),
            Stage::ClassObjects => w::nt6::classobj::arg_count(dll, text, false).is_some(),
            Stage::DesktopHandles => w::sandbox::desktop_handles::serves(text),
            Stage::DataFiles => w::datafile::answers(text) || w::resenum::answers(text),
            Stage::NtdllCrt64 => registry::ntdll_crt_serves64(dll, text),
            Stage::Console => crate::win32::dlls::registry::console_intercepts(text),
            Stage::Procs => w::procs::api::arg_count(text).is_some(),
            Stage::Seh64 => w::seh64::arg_count(text).is_some(),
            Stage::Nt => w::nt::serves(text),
            Stage::Nt6 => w::nt6::arg_count(text).is_some(),
            Stage::NtdllCrt32 => registry::ntdll_crt_serves32(dll, text),
            Stage::Nt32 => w::NT_FOR_32_BIT.contains(&text),
            Stage::Nt632 => w::NT6_FOR_32_BIT.contains(&text) || registry::nt6_for_32_bit(text),
            Stage::X86 => w::x86::serves(dll, text) && w::own_arg_count(dll, name).is_none(),
            Stage::Resources => w::resenum::arg_count(text).is_some(),
            Stage::Clock => w::clock::api::arg_count(text).is_some(),
            Stage::Power => w::power::arg_count(text).is_some(),
            Stage::Sync => w::sync::arg_count(text).is_some(),
            Stage::Security => w::security::api::arg_count(text).is_some(),
            Stage::Lsa => w::security::lsa::arg_count(text).is_some(),
            Stage::NetApi => w::security::netapi::arg_count(text).is_some(),
            Stage::Authz => w::security::api::authz::arg_count(text).is_some(),
            Stage::Services => w::services::api::arg_count(text).is_some(),
            Stage::Apps => registry::apps_arg_count(text).is_some(),
            Stage::Netsh => w::netcfg::doh::netsh::arg_count(text).is_some(),
            Stage::SystemPrograms => w::system_programs::arg_count(text).is_some(),
            Stage::ProcTools => w::proctools::api::arg_count(text).is_some(),
            Stage::Leaves32 => registry::arg_count32(dll, text).is_some(),
            Stage::Rpcrt4 => is("rpcrt4.dll"),
            Stage::Jobs => is(w::jobs::DLL),
            Stage::Ktm => is(w::ktm::DLL),
            Stage::RestartManager => is(w::rstrtmgr::DLL),
            Stage::KeyboardLayouts => w::kbddll::is_layout_dll(dll),
            Stage::Version => is("version.dll") || w::version::kernel32_own(dll, text),
            Stage::Shell => is("shell32.dll") && w::shell::arg_count(text).is_some(),
            Stage::Registry => is("advapi32.dll") && w::registry::arg_count(text).is_some(),
            Stage::EmfDc => is("gdi32.dll") && w::emfdc::arg_count(text).is_some(),
            Stage::Wmf => is("gdi32.dll") && w::wmf::arg_count(text).is_some(),
            Stage::TtFont => is("gdi32.dll") && w::ttfont::arg_count(text).is_some(),
            Stage::GdiPath => is("gdi32.dll") && w::gdipath::arg_count(text).is_some(),
            Stage::LeavesNamed32 => registry::named32_arg_count(dll, text).is_some(),
            Stage::KbdApi => w::kbdapi::arg_count(text).is_some(),
            Stage::XpUser => w::xp_user::arg_count(text).is_some(),
            Stage::Profile => w::profile::arg_count(text).is_some(),
            Stage::Unicode => w::unicode::arg_count(dll, text).is_some(),
            Stage::Seh32 => w::seh32::arg_count(text).is_some(),
            Stage::Xp => w::xp::arg_count(text).is_some(),
            Stage::Comm => w::comm::arg_count(text).is_some(),
            Stage::Misc => w::misc::arg_count(text).is_some(),
            Stage::UxTheme => registry::uxtheme_arg_count(text).is_some(),
            Stage::Modern => w::modern::arg_count(text).is_some(),
            Stage::SmallApi => w::smallapi::arg_count(text).is_some(),
            Stage::LeavesFallback32 => registry::fallback32_arg_count(dll, text).is_some(),
        }
    }
}

/// Whether `stage` may have the call of `dll!name`: its own answer
/// ([`Stage::serves`]), or the no the import's earlier calls heard.
pub(crate) fn open(route: &Route, stage: Stage, dll: &str, name: &ImportName) -> bool {
    route.open(stage as u8, || stage.serves(dll, name))
}

/// For the test that holds each part to its stage (`otw-vm`'s
/// `leaves::route_tests`, where every leaf is registered): whether the
/// part behind `stage` answers a call of `dll!name` with `args`, asked
/// itself, past its stage. None for a stage whose question is the walk's
/// own condition for the part (there is nothing else to ask).
#[cfg(any(test, feature = "testing"))]
pub fn part_answers(stage: Stage, ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> Option<bool> {
    use crate::win32 as w;
    let narrow: Vec<u32> = args.iter().map(|&value| value as u32).collect();
    let text = name.as_str();
    Some(match stage {
        Stage::ClassObjects => text.and_then(|text| w::nt6::classobj::call(ctx, memory, dll, text, args)).is_some(),
        Stage::Ucrt => {
            w::is_ucrt(w::api_set_host(dll).unwrap_or(dll))
                && text
                    .and_then(|text| {
                        if ctx.shared.borrow().x64 {
                            registry::ucrt_call64(ctx, memory, text, args)
                        } else {
                            registry::ucrt_call32(ctx, memory, text, &narrow)
                        }
                    })
                    .is_some()
        }
        Stage::Msvcrt => {
            w::crt_base::is_msvcrt(dll)
                && if ctx.shared.borrow().x64 {
                    text.and_then(|text| registry::msvcrt_call64(ctx, memory, text, args)).is_some()
                } else {
                    registry::msvcrt_call32(ctx, memory, name, &narrow).is_some()
                }
        }
        Stage::NtdllCrt64 => text
            .filter(|text| registry::ntdll_crt_serves64(dll, text))
            .and_then(|text| registry::ntdll_crt_call64(ctx, memory, text, args))
            .is_some(),
        Stage::Leaves64 => registry::call64(ctx, memory, dll, name, args).is_some(),
        Stage::Procs => text.and_then(|text| w::procs::api::call(ctx, memory, text, args)).is_some(),
        Stage::Seh64 => text.and_then(|text| w::seh64::call(ctx, memory, text, args)).is_some(),
        Stage::Nt => text.and_then(|text| w::nt::call(ctx, memory, text, args)).is_some(),
        Stage::Nt6 => text.and_then(|text| w::nt6::call(ctx, memory, text, args)).is_some(),
        Stage::NtdllCrt32 => text
            .filter(|text| registry::ntdll_crt_serves32(dll, text))
            .and_then(|text| registry::ntdll_crt_call32(ctx, memory, text, &narrow))
            .is_some(),
        Stage::LeavesWide32 => registry::wide32_call(ctx, memory, dll, name, &narrow).is_some(),
        Stage::LeavesLate32 => registry::late32_call(ctx, memory, dll, name, &narrow).is_some(),
        Stage::Apps => text.and_then(|text| registry::apps_call(ctx, memory, text, &narrow)).is_some(),
        Stage::Leaves32 => text.and_then(|text| registry::call32(ctx, memory, dll, text, &narrow, 0)).is_some(),
        Stage::LeavesNamed32 => text.and_then(|text| registry::named32_call(ctx, memory, dll, text, &narrow, 0)).is_some(),
        Stage::UxTheme => text.and_then(|text| registry::uxtheme_call(ctx, memory, text, &narrow)).is_some(),
        Stage::LeavesFallback32 => text.and_then(|text| registry::fallback32_call(ctx, memory, dll, text, &narrow, 0)).is_some(),
        _ => return None,
    })
}
