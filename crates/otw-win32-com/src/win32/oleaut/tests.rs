//! How programs reach the functions here: by name and by ordinal, from
//! 32-bit stack slots and 64-bit registers (x64's by position, ARM64's
//! integers and floats counted apart).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::abi::{decode, slots32, Raw};
use crate::kernel::pe::ImportName;
use crate::win32::dlls::Dll;

#[test]
fn names_of_conversions_give_their_types_and_arguments() {
    use super::value::*;
    assert_eq!(super::conversion("VarI4FromR8"), Some((VT_I4, VT_R8)));
    assert_eq!(super::conversion("VarBstrFromDec"), Some((VT_BSTR, VT_DECIMAL)));
    assert_eq!(super::conversion("VarDateFromStr"), Some((VT_DATE, VT_BSTR)));
    assert_eq!(super::conversion("VarI4FromDisp"), None, "no IDispatch here");
    assert_eq!(super::conversion("VarI4FromI4"), None);
    assert_eq!(super::signature("VarI4FromR8").as_deref(), Some("dp"));
    assert_eq!(super::signature("VarR4FromStr").as_deref(), Some("puup"));
    assert_eq!(super::signature("VarBstrFromCy").as_deref(), Some("quup"));
    assert_eq!(super::signature("VarCyFromR4").as_deref(), Some("fp"));
    assert_eq!(super::signature("VarDecFromI8").as_deref(), Some("qp"));
    // A 32-bit caller pushes a DOUBLE and a CY in two slots each.
    assert_eq!(slots32("dp"), 3);
    assert_eq!(slots32("quup"), 5);
    assert_eq!(slots32("fp"), 2);
}

#[test]
fn imports_by_name_and_ordinal_are_taken_here() {
    let dll = &super::DLL;
    let by_name = |n: &str| ImportName::ByName(n.into());
    assert_eq!(dll.late32_arg_count("OLEAUT32.dll", &by_name("SafeArrayCreateVector")), Some(Some(3)));
    assert_eq!(dll.late32_arg_count("oleaut32.dll", &by_name("VarBstrFromR8")), Some(Some(5)));
    assert_eq!(dll.late32_arg_count("OLEAUT32.dll", &ImportName::Ordinal(411)), Some(Some(3)), "SafeArrayCreateVector");
    assert_eq!(dll.late32_arg_count("OLEAUT32.dll", &ImportName::Ordinal(12)), Some(Some(4)), "VariantChangeType");
    assert_eq!(dll.arg_count64("OLEAUT32.dll", &ImportName::Ordinal(147)), Some(Some(5)), "VariantChangeTypeEx");
    assert_eq!(dll.late32_arg_count("OLEAUT32.dll", &by_name("SysAllocString")), None, "left to ole.rs");
    assert_eq!(dll.late32_arg_count("OLE32.dll", &by_name("SafeArrayCreate")), None);
    assert_eq!(dll.arg_count64("OLEAUT32.dll", &ImportName::Ordinal(2)), None, "SysAllocString");
}

#[test]
fn ordinals_name_the_functions() {
    assert_eq!(super::ordinal_name(8), Some("VariantInit"));
    assert_eq!(super::ordinal_name(202), Some("CreateErrorInfo"));
    assert_eq!(super::ordinal_name(200), Some("GetErrorInfo"));
    assert_eq!(super::ordinal_name(201), Some("SetErrorInfo"));
    assert_eq!(super::ordinal_name(411), Some("SafeArrayCreateVector"));
}

#[test]
fn a_32_bit_callers_slots_are_joined() {
    let mut memory = crate::win32::nt6::testing::Sparse::new(4);
    let bits = 2.5f64.to_bits();
    let slots = [bits as u32, (bits >> 32) as u32, 0x1000];
    assert_eq!(decode("dp", Raw::Slots(&slots), &mut memory), vec![bits, 0x1000]);
    let slots = [0x89AB_CDEF, 0x0123_4567, 0x409, 0, 0x2000];
    assert_eq!(decode("quup", Raw::Slots(&slots), &mut memory), vec![0x0123_4567_89AB_CDEF, 0x409, 0, 0x2000]);
}

#[test]
fn an_x64_callers_floats_are_in_their_positions_xmm() {
    let ctx = super::test_support::context(8);
    let mut probe = super::test_support::Probe::new(&ctx, 8);
    probe.xmm = [0, 2.5f64.to_bits(), 0, 0];
    assert_eq!(decode("udp", Raw::Wide(&[7, 0, 0x3000]), &mut probe), vec![7, 2.5f64.to_bits(), 0x3000]);
    probe.xmm = [1.5f32.to_bits().into(), 0, 0, 0];
    assert_eq!(decode("fp", Raw::Wide(&[0, 0x3000]), &mut probe), vec![u64::from(1.5f32.to_bits()), 0x3000]);
}

#[test]
fn var_i4_from_r8_answers_through_the_dll_in_both_widths() {
    for ptr in [4, 8] {
        let ctx = super::test_support::context(ptr);
        let mut probe = super::test_support::Probe::new(&ctx, ptr);
        let out = probe.mem().alloc(4);
        let hr = super::test_support::call(&mut probe, "VarI4FromR8", &[2.5f64.to_bits(), out]);
        assert_eq!(hr, 0);
        assert_eq!(probe.mem().u32(out), 2, "banker's rounding (ptr {ptr})");
        let hr = super::test_support::call(&mut probe, "VarI4FromR8", &[1e20f64.to_bits(), out]);
        assert_eq!(hr, 0x8002_000A, "DISP_E_OVERFLOW");
    }
}
