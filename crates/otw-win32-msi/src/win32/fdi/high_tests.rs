//! FDI of a 64-bit program whose ERF and FDICABINETINFO are above 4 GiB
//! (Round 18 of #2028): FDICreate kept the ERF's low half and
//! FDIIsCabinet wrote its answer there, and FDIDestroy of a value above
//! 4 GiB destroyed the context at its low half. Nothing lands in the low
//! 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

fn call(ctx: &ApiContext, m: &mut High, name: &str, whole: &[u64]) -> u32 {
    let narrow: Vec<u32> = whole.iter().map(|&v| v as u32).collect();
    crate::win32::x64::as_call(ctx, whole, || dispatch(ctx, m, name, &narrow)).unwrap_or_else(|| panic!("{name} not handled")).value
}

#[test]
fn an_erf_above_4_gib_is_written_whole_and_a_high_value_is_no_context() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let erf = HEAP + 0x100;
    m.write_bytes_at(erf, &[0xAA; 12]).unwrap();
    // (alloc, free, open, read, write, close, seek, cpu, &erf): the read
    // callback gives 0 bytes, so no cabinet.
    let context = call(&ctx, &mut m, "FDICreate", &[0x7100_0000, 0x7100_0010, 0x7100_0020, 0x7100_0030, 0x7100_0040, 0x7100_0050, 0x7100_0060, 0, erf]);
    assert_ne!(context, 0);
    let info = HEAP + 0x200;
    assert_eq!(call(&ctx, &mut m, "FDIIsCabinet", &[u64::from(context), 7, info]), 0);
    assert_eq!(m.read_bytes_at(erf, 12).unwrap(), [2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0], "FDIERROR_NOT_A_CABINET, fError");
    // A value above 4 GiB is none of OTW's contexts: FDIDestroy fails and
    // the context stays.
    assert_eq!(call(&ctx, &mut m, "FDIDestroy", &[(1 << 32) | u64::from(context)]), 0);
    assert_eq!(call(&ctx, &mut m, "FDIIsCabinet", &[(1 << 32) | u64::from(context), 7, info]), 0);
    assert_eq!(call(&ctx, &mut m, "FDIDestroy", &[u64::from(context)]), 1);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// FDICopy's cabinet name and folder above 4 GiB (#2375): its job is
/// given the call's whole list and read both at their low halves (no
/// name, so the program's open callback was asked for an empty path).
/// The first step asks the callback to open the folder and the name.
#[test]
fn fdi_copy_reads_its_cabinet_and_folder_above_4_gib() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let context = call(&ctx, &mut m, "FDICreate", &[0x7100_0000, 0x7100_0010, 0x7100_0020, 0x7100_0030, 0x7100_0040, 0x7100_0050, 0x7100_0060, 0, HEAP + 0x100]);
    assert_ne!(context, 0);
    let (cabinet, folder) = (HEAP, HEAP + 0x200);
    m.write_bytes_at(cabinet, b"a.cab\0").unwrap();
    m.write_bytes_at(folder, b"C:\\cabs\\\0").unwrap();
    let whole = [u64::from(context), cabinet, folder, 0, 0x7100_0070, 0, 0];
    let narrow: Vec<u32> = whole.iter().map(|&v| v as u32).collect();
    let (job, action) = crate::win32::x64::as_call(&ctx, &whole, || start(&ctx, &mut m, &narrow));
    assert!(job.is_some());
    let Action::Call(open, arguments) = action else { panic!("the open callback is called") };
    assert_eq!(open, 0x7100_0020);
    assert_eq!(crate::win32::read_cstr_at(&mut m, u64::from(arguments[0])), b"C:\\cabs\\a.cab");
}
