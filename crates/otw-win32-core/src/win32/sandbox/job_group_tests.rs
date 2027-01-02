//! JobObjectGroupInformation (11) and JobObjectGroupInformationEx (14) across
//! QueryInformationJobObject, NtQueryInformationJobObject,
//! SetInformationJobObject and NtSetInformationJobObject, replayed against
//! Windows Server 2025 and 2022 (`job2945.c`, #2945).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::job::{self, Limits};
use super::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{processor_mask, GuestMemoryAt};

const WIN_X64: &str = include_str!("../testdata/job2945-windows-x64.txt");
const WIN_X86: &str = include_str!("../testdata/job2945-windows-x86.txt");

const BUF: u64 = 0x4000;
const RET: u64 = 0x4200;
const SENTINEL_RET: u32 = 0xDEAD_BEF0;

fn make_process(x64: bool, processors: u32) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    let pid = kobj::with(|k| k.new_pid(0, false));
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.pid = pid;
        shared.x64 = x64;
        shared.processors = processors;
    }
    (ctx, Sparse::new(if x64 { 8 } else { 4 }))
}

fn k32(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    super::call(ctx, m, "KERNEL32.dll", name, args)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .wide
        .unwrap_or(0)
}

fn nt(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u32 {
    crate::win32::ntdll_more::call(ctx, m, name, args)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .wide
        .unwrap_or(0) as u32
}

fn fmt_mask(mask: u64, sys_mask: u64, x64: bool) -> String {
    let all = if x64 { u64::MAX } else { u32::MAX as u64 };
    if mask == 0 {
        "ZERO".into()
    } else if mask == sys_mask {
        "SYS".into()
    } else if mask == all {
        "ALL".into()
    } else {
        format!("0x{mask:X}")
    }
}

fn fmt_ret(val: u32) -> String {
    if val == SENTINEL_RET {
        "unchanged".into()
    } else {
        val.to_string()
    }
}

fn fmt_buf(m: &mut Sparse, cls: u32, sys_mask: u64, x64: bool) -> String {
    let bytes = m.read_bytes_at(BUF, 64).unwrap();
    let touched = bytes.iter().rposition(|&b| b != 0xCC).map_or(0, |i| i + 1);
    if touched == 0 {
        return "untouched".into();
    }
    match cls {
        11 => match touched {
            2 => {
                let g0 = u16::from_le_bytes([bytes[0], bytes[1]]);
                format!("touched=2 g0={g0}")
            }
            4 => {
                let g0 = u16::from_le_bytes([bytes[0], bytes[1]]);
                let g1 = u16::from_le_bytes([bytes[2], bytes[3]]);
                format!("touched=4 g0={g0} g1={g1}")
            }
            _ => format!("touched={touched} b0={:02X} b1={:02X}", bytes[0], bytes[1]),
        },
        14 => {
            let ga_size = if x64 { 16 } else { 12 };
            if touched <= ga_size {
                let mask = m.read_ptr_at(BUF).unwrap();
                let ptr = u64::from(m.ptr_size());
                let grp = m.read_u16_at(BUF + ptr).unwrap();
                let r0 = m.read_u16_at(BUF + ptr + 2).unwrap();
                let r1 = m.read_u16_at(BUF + ptr + 4).unwrap();
                let r2 = m.read_u16_at(BUF + ptr + 6).unwrap();
                format!("1ga(mask={},grp={grp},res={r0}/{r1}/{r2})", fmt_mask(mask, sys_mask, x64))
            } else {
                format!("touched={touched}")
            }
        }
        _ => "written".into(),
    }
}

fn probe_query_pair(ctx: &ApiContext, m: &mut Sparse, tag: &str, job: u64, cls: u32, null_buf: bool, len: u32, pass_ret: bool) -> String {
    let x64 = m.ptr_size() == 8;
    let sys_mask = processor_mask(crate::win32::processor_count(ctx, x64));
    let ptr = if null_buf { 0 } else { BUF };
    let ret_ptr = if pass_ret { RET } else { 0 };

    m.write_bytes_at(BUF, &[0xCC; 64]).unwrap();
    m.write_u32_at(RET, SENTINEL_RET).unwrap();
    ctx.shared.borrow_mut().last_error = 0x1111_1111;
    let ok = k32(ctx, m, "QueryInformationJobObject", &[job, u64::from(cls), ptr, u64::from(len), ret_ptr]);
    let gle = if ok != 0 { 0 } else { ctx.shared.borrow().last_error };
    let r1 = if pass_ret { fmt_ret(m.read_u32_at(RET).unwrap()) } else { "-".into() };
    let b1 = fmt_buf(m, cls, sys_mask, x64);

    m.write_bytes_at(BUF, &[0xCC; 64]).unwrap();
    m.write_u32_at(RET, SENTINEL_RET).unwrap();
    let st = nt(ctx, m, "NtQueryInformationJobObject", &[job, u64::from(cls), ptr, u64::from(len), ret_ptr]);
    let r2 = if pass_ret { fmt_ret(m.read_u32_at(RET).unwrap()) } else { "-".into() };
    let b2 = fmt_buf(m, cls, sys_mask, x64);

    format!(
        "{tag} cls={cls} buf={} len={len} retp={} | k32={ok} err={gle} ret={r1} {b1} | nt=0x{st:08X} ret={r2} {b2}",
        if null_buf { "NULL" } else { "ptr" },
        u8::from(pass_ret),
    )
}

fn dump_job_state(ctx: &ApiContext, m: &mut Sparse, tag: &str, job: u64) -> String {
    let x64 = m.ptr_size() == 8;
    let sys_mask = processor_mask(crate::win32::processor_count(ctx, x64));
    let basic_sz = if x64 { 64u64 } else { 48u64 };
    let ga_sz = if x64 { 16u32 } else { 12u32 };

    let (b_at, g_at, x_at) = (0x5000u64, 0x5100u64, 0x5200u64);
    m.write_bytes_at(b_at, &vec![0; basic_sz as usize]).unwrap();
    m.write_bytes_at(g_at, &[0xCC; 8]).unwrap();
    m.write_bytes_at(x_at, &[0xCC; 32]).unwrap();
    m.write_u32_at(RET, 0).unwrap();
    let ok_b = k32(ctx, m, "QueryInformationJobObject", &[job, 2, b_at, basic_sz, RET]);
    let limits = job::read_limits(m, b_at, false);

    m.write_u32_at(RET, 0).unwrap();
    let ok_g = k32(ctx, m, "QueryInformationJobObject", &[job, 11, g_at, 8, RET]);
    let r_grp = m.read_u32_at(RET).unwrap();
    let g0 = if ok_g != 0 && r_grp >= 2 { u32::from(m.read_u16_at(g_at).unwrap()) } else { 999 };

    m.write_u32_at(RET, 0).unwrap();
    let ok_x = k32(ctx, m, "QueryInformationJobObject", &[job, 14, x_at, u64::from(2 * ga_sz), RET]);
    let r_ga = m.read_u32_at(RET).unwrap();
    let ptr = u64::from(m.ptr_size());
    let (m_ga, grp, r0, r1, r2) = if ok_x != 0 && r_ga >= ga_sz {
        (
            fmt_mask(m.read_ptr_at(x_at).unwrap(), sys_mask, x64),
            u32::from(m.read_u16_at(x_at + ptr).unwrap()),
            u32::from(m.read_u16_at(x_at + ptr + 2).unwrap()),
            u32::from(m.read_u16_at(x_at + ptr + 4).unwrap()),
            u32::from(m.read_u16_at(x_at + ptr + 6).unwrap()),
        )
    } else {
        ("?".into(), 999, 999, 999, 999)
    };

    format!(
        "state {tag} | basic={ok_b}(flags=0x{:X},aff={}) | grp11={ok_g}(ret={r_grp},g0={g0}) | ga14={ok_x}(ret={r_ga},mask={m_ga},grp={grp},res={r0}/{r1}/{r2})",
        limits.flags,
        fmt_mask(limits.affinity, sys_mask, x64),
    )
}

fn set_pair(ctx: &ApiContext, m: &mut Sparse, label: &str, job: u64, cls: u32, ptr: u64, len: u32) -> String {
    ctx.shared.borrow_mut().last_error = 0x1111_1111;
    let ok = k32(ctx, m, "SetInformationJobObject", &[job, u64::from(cls), ptr, u64::from(len)]);
    let gle = if ok != 0 { 0 } else { ctx.shared.borrow().last_error };
    let st = nt(ctx, m, "NtSetInformationJobObject", &[job, u64::from(cls), ptr, u64::from(len)]);
    format!("{label} | k32={ok} err={gle} | nt=0x{st:08X}")
}

fn write_ga(m: &mut Sparse, at: u64, mask: u64, grp: u16, res0: u16) {
    let sz = if m.ptr_size() == 8 { 16 } else { 12 };
    m.write_bytes_at(at, &vec![0; sz]).unwrap();
    m.write_ptr_at(at, mask).unwrap();
    let ptr = u64::from(m.ptr_size());
    m.write_bytes_at(at + ptr, &grp.to_le_bytes()).unwrap();
    m.write_bytes_at(at + ptr + 2, &res0.to_le_bytes()).unwrap();
}

fn generate_probe_lines(x64: bool) -> Vec<String> {
    let mut out = Vec::new();
    let (ctx, mut m) = make_process(x64, 4);
    let ga_sz = if x64 { 16u32 } else { 12u32 };
    let basic_sz = if x64 { 64u32 } else { 48u32 };

    // 1. Invalid handle checks
    let bad = 0xDEAD_BEEFu64;
    out.push(probe_query_pair(&ctx, &mut m, "bad_handle", bad, 11, true, 0, true));
    out.push(probe_query_pair(&ctx, &mut m, "bad_handle", bad, 11, false, 8, true));
    out.push(probe_query_pair(&ctx, &mut m, "bad_handle", bad, 14, true, 0, true));
    out.push(probe_query_pair(&ctx, &mut m, "bad_handle", bad, 14, false, 32, true));
    out.push(probe_query_pair(&ctx, &mut m, "bad_handle", bad, 0, true, 0, true));
    out.push(probe_query_pair(&ctx, &mut m, "bad_handle", bad, 999, true, 0, true));

    // 2. Fresh explicit job
    let job = k32(&ctx, &mut m, "CreateJobObjectW", &[0, 0]);
    out.push(dump_job_state(&ctx, &mut m, "fresh", job));
    out.push(probe_query_pair(&ctx, &mut m, "explicit_ref", job, 2, true, 0, true));
    out.push(probe_query_pair(&ctx, &mut m, "explicit_ref", job, 2, false, 4, true));
    out.push(probe_query_pair(&ctx, &mut m, "explicit_ref", job, 4, true, 0, true));
    out.push(probe_query_pair(&ctx, &mut m, "explicit_ref", job, 4, false, 2, true));

    out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 11, true, 0, true));
    out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 11, true, 0, false));
    out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 11, true, 2, true));
    out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 11, true, 4, true));
    for len in [0, 1, 2, 3, 4, 8] {
        out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 11, false, len, true));
        out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 11, false, len, false));
    }

    out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 14, true, 0, true));
    out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 14, true, 0, false));
    out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 14, true, ga_sz, true));
    for len in [0, 1, 2, 4, 8, 11, 12, 15, 16, 17, 24, 32, 48] {
        out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 14, false, len, true));
        out.push(probe_query_pair(&ctx, &mut m, "explicit", job, 14, false, len, false));
    }

    // 3a: BasicLimit with JOB_OBJECT_LIMIT_AFFINITY = 1
    let job_a = k32(&ctx, &mut m, "CreateJobObjectW", &[0, 0]);
    job::write_limits(&mut m, 0x6000, &Limits { flags: 0x10, affinity: 1, ..Limits::default() }, false);
    let ok = k32(&ctx, &mut m, "SetInformationJobObject", &[job_a, 2, 0x6000, u64::from(basic_sz)]);
    let gle = if ok != 0 { 0 } else { ctx.shared.borrow().last_error };
    out.push(format!("set_basic_aff1 k32={ok} err={gle}"));
    out.push(dump_job_state(&ctx, &mut m, "after_basic_aff1", job_a));

    // 3b: Set class 11
    let job_b = k32(&ctx, &mut m, "CreateJobObjectW", &[0, 0]);
    m.write_bytes_at(0x6100, &[0; 4]).unwrap();
    out.push(set_pair(&ctx, &mut m, "set11 len=0 NULL", job_b, 11, 0, 0));
    out.push(set_pair(&ctx, &mut m, "set11 len=1", job_b, 11, 0x6100, 1));
    out.push(set_pair(&ctx, &mut m, "set11 len=3", job_b, 11, 0x6100, 3));
    m.write_bytes_at(0x6100, &99u16.to_le_bytes()).unwrap();
    out.push(set_pair(&ctx, &mut m, "set11 grp=99", job_b, 11, 0x6100, 2));
    m.write_bytes_at(0x6100, &[0; 4]).unwrap();
    out.push(set_pair(&ctx, &mut m, "set11 dup00", job_b, 11, 0x6100, 4));
    let ok = k32(&ctx, &mut m, "SetInformationJobObject", &[job_b, 11, 0x6100, 2]);
    let gle = if ok != 0 { 0 } else { ctx.shared.borrow().last_error };
    out.push(format!("set11 grp=0 | k32={ok} err={gle}"));
    out.push(dump_job_state(&ctx, &mut m, "after_set11_grp0", job_b));

    // 3c: Set class 14
    let job_c = k32(&ctx, &mut m, "CreateJobObjectW", &[0, 0]);
    write_ga(&mut m, 0x6200, 0, 0, 0);
    write_ga(&mut m, 0x6200 + u64::from(ga_sz), 0, 0, 0);
    out.push(set_pair(&ctx, &mut m, "set14 len=0 NULL", job_c, 14, 0, 0));
    out.push(set_pair(&ctx, &mut m, "set14 len=sz-1", job_c, 14, 0x6200, ga_sz - 1));
    out.push(set_pair(&ctx, &mut m, "set14 len=sz+1", job_c, 14, 0x6200, ga_sz + 1));
    write_ga(&mut m, 0x6200, 0, 0, 0);
    out.push(set_pair(&ctx, &mut m, "set14 mask=0", job_c, 14, 0x6200, ga_sz));
    write_ga(&mut m, 0x6200, 1, 99, 0);
    out.push(set_pair(&ctx, &mut m, "set14 grp=99", job_c, 14, 0x6200, ga_sz));
    write_ga(&mut m, 0x6200, 1, 0, 1);
    out.push(set_pair(&ctx, &mut m, "set14 res0=1", job_c, 14, 0x6200, ga_sz));
    let all = if x64 { u64::MAX } else { u32::MAX as u64 };
    write_ga(&mut m, 0x6200, all, 0, 0);
    out.push(set_pair(&ctx, &mut m, "set14 mask=ALL", job_c, 14, 0x6200, ga_sz));
    write_ga(&mut m, 0x6200, 1, 0, 0);
    write_ga(&mut m, 0x6200 + u64::from(ga_sz), 1, 0, 0);
    out.push(set_pair(&ctx, &mut m, "set14 dup00", job_c, 14, 0x6200, 2 * ga_sz));
    write_ga(&mut m, 0x6200, 1, 0, 0);
    let ok = k32(&ctx, &mut m, "SetInformationJobObject", &[job_c, 14, 0x6200, u64::from(ga_sz)]);
    let gle = if ok != 0 { 0 } else { ctx.shared.borrow().last_error };
    out.push(format!("set14 mask=1,grp=0 | k32={ok} err={gle}"));
    out.push(dump_job_state(&ctx, &mut m, "after_set14_mask1", job_c));
    job::write_limits(&mut m, 0x6000, &Limits { flags: job::LIMIT_ACTIVE_PROCESS, active_processes: 5, ..Limits::default() }, false);
    let ok = k32(&ctx, &mut m, "SetInformationJobObject", &[job_c, 2, 0x6000, u64::from(basic_sz)]);
    let gle = if ok != 0 { 0 } else { ctx.shared.borrow().last_error };
    out.push(format!("set_basic_noaff_after_set14 | k32={ok} err={gle}"));
    out.push(dump_job_state(&ctx, &mut m, "after_basic_noaff", job_c));

    // 4. NULL handle outside and inside a job
    let (nctx, mut nm) = make_process(x64, 4);
    let me_handle = if x64 { u64::MAX } else { 0xFFFF_FFFF };
    nm.write_u32_at(0x7000, 1).unwrap();
    let ok_ij = k32(&nctx, &mut nm, "IsProcessInJob", &[me_handle, 0, 0x7000]);
    let in_job = nm.read_u32_at(0x7000).unwrap();
    let nt_in = nt(&nctx, &mut nm, "NtIsProcessInJob", &[me_handle, 0]);
    out.push(format!("null_phase start ok={ok_ij} in_job={in_job} nt=0x{nt_in:08X}"));

    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 2, true, 0, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 2, false, basic_sz, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 4, false, 4, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 11, true, 0, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 11, true, 0, false));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 11, false, 1, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 11, false, 2, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 11, false, 8, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 14, true, 0, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 14, true, 0, false));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 14, false, 4, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 14, false, ga_sz, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 14, false, 48, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 0, true, 0, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 999, true, 0, true));
    out.push(probe_query_pair(&nctx, &mut nm, "nojob_null", 0, 999, false, 48, true));
    write_ga(&mut nm, 0x7100, 1, 0, 0);
    out.push(set_pair(&nctx, &mut nm, "nojob_set_null14", 0, 14, 0x7100, ga_sz));

    let outer = k32(&nctx, &mut nm, "CreateJobObjectW", &[0, 0]);
    let assigned = k32(&nctx, &mut nm, "AssignProcessToJobObject", &[outer, me_handle]);
    nm.write_u32_at(0x7000, 0).unwrap();
    k32(&nctx, &mut nm, "IsProcessInJob", &[me_handle, 0, 0x7000]);
    let in_job = nm.read_u32_at(0x7000).unwrap();
    let nt_in = nt(&nctx, &mut nm, "NtIsProcessInJob", &[me_handle, 0]);
    out.push(format!("injob1 assigned={assigned} in_job={in_job} nt=0x{nt_in:08X}"));

    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 11, true, 0, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 11, true, 0, false));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 11, false, 1, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 11, false, 2, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 11, false, 8, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 14, true, 0, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 14, true, 0, false));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 14, false, 4, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 14, false, ga_sz - 1, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 14, false, ga_sz, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 14, false, ga_sz, false));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 14, false, 48, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 0, true, 0, true));
    out.push(probe_query_pair(&nctx, &mut nm, "injob_null", 0, 999, true, 0, true));
    out.push(set_pair(&nctx, &mut nm, "injob_set_null14", 0, 14, 0x7100, ga_sz));

    out
}

#[test]
fn group_and_group_ex_match_windows_across_handles_buffers_and_ntdll() {
    for (x64, oracle) in [(true, WIN_X64), (false, WIN_X86)] {
        let expected: Vec<&str> = oracle
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with("nested") && !line.starts_with("state nested_"))
            .collect();
        let actual = generate_probe_lines(x64);
        assert_eq!(actual.len(), expected.len(), "x64={x64} line count");
        let mut wrong = Vec::new();
        for (got, &want) in actual.iter().zip(&expected) {
            // On 32-bit WOW64, failed class-2 NtQueryInformationJobObject
            // subtracts 16 from an uninitialized 0 ReturnLength (4294967280).
            let normalized = if !x64 && want.contains("cls=2 ") {
                want.replace("ret=4294967280", "ret=unchanged")
            } else {
                want.to_string()
            };
            if got != &normalized {
                wrong.push(format!("x64={x64}:\n  got:  {got}\n  want: {normalized}"));
            }
        }
        assert!(wrong.is_empty(), "{} mismatches:\n{}", wrong.len(), wrong.join("\n"));
    }
}

#[test]
fn java_25_queries_its_jobs_processor_groups_for_every_processor_count() {
    for (x64, counts, ga_size) in [(true, &[1u32, 4, 8, 64][..], 16u32), (false, &[1u32, 4, 8, 32][..], 12u32)] {
        for &processors in counts {
            let (ctx, mut m) = make_process(x64, processors);
            let me_handle = if x64 { u64::MAX } else { 0xFFFF_FFFF };
            // Not in a job: OpenJDK 25 expects ERROR_ACCESS_DENIED (5),
            // never ERROR_INVALID_PARAMETER or ERROR_INVALID_HANDLE.
            m.write_u32_at(RET, SENTINEL_RET).unwrap();
            assert_eq!(k32(&ctx, &mut m, "QueryInformationJobObject", &[0, 14, 0, 0, RET]), 0);
            assert_eq!(ctx.shared.borrow().last_error, ERROR_ACCESS_DENIED);
            assert_eq!(m.read_u32_at(RET), Some(SENTINEL_RET));

            // Put in a job: size probe gives ERROR_INSUFFICIENT_BUFFER (122)
            // and sizeof(GROUP_AFFINITY), then the second call writes the
            // process's active processor mask in group 0.
            let job = k32(&ctx, &mut m, "CreateJobObjectW", &[0, 0]);
            assert_eq!(k32(&ctx, &mut m, "AssignProcessToJobObject", &[job, me_handle]), 1);
            assert_eq!(k32(&ctx, &mut m, "QueryInformationJobObject", &[0, 14, 0, 0, RET]), 0);
            assert_eq!(ctx.shared.borrow().last_error, ERROR_INSUFFICIENT_BUFFER);
            let needed = m.read_u32_at(RET).unwrap();
            assert_eq!(needed, ga_size);

            assert_eq!(k32(&ctx, &mut m, "QueryInformationJobObject", &[0, 14, BUF, u64::from(needed), RET]), 1);
            assert_eq!(m.read_u32_at(RET), Some(ga_size));
            assert_eq!(m.read_ptr_at(BUF), Some(processor_mask(processors)));
            let ptr = u64::from(m.ptr_size());
            assert_eq!(m.read_bytes_at(BUF + ptr, 8), Some(vec![0; 8]));
        }
    }
}
