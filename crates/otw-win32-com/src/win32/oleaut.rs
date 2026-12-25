//! OLEAUT32's SAFEARRAYs (`safearray`), error objects (`errorinfo`),
//! VARIANTs (`variant`) and the conversions between VARIANT types
//! (`convert`, `number`, `date`): the SafeArray* family, CreateErrorInfo
//! with SetErrorInfo and GetErrorInfo, VariantClear, VariantCopy,
//! VariantCopyInd, VariantChangeType(Ex) and the Var*From* functions, by
//! name and by ordinal (`ordinals`), for 32- and 64-bit programs (#1609);
//! DECIMAL, CURRENCY and DOUBLE arithmetic with VarBstrCat and VarBstrCmp
//! (`arith`, `ops`, #1633) and an object's value for Var*FromDisp and
//! VariantChangeType (`fromdisp`, #1634).
//!
//! What each does is Windows' as `scripts/windows-oracle/sa1609.c`
//! measured it; its kept output is replayed by `replay_tests`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

pub mod abi;
pub mod arith;
pub mod convert;
pub mod date;
pub mod errorinfo;
pub mod fromdisp;
pub mod hash;
mod hashtables;
pub mod misc;
pub mod number;
pub mod ops;
pub mod ordinals;
pub mod pinning;
pub mod recordinfo;
pub mod recordtype;
pub mod safearray;
pub mod value;
pub mod variant;
pub mod wide;
// What a run of the conformance tests found missing (#2229).
pub mod vartime;

#[cfg(test)]
mod arith_replay_tests;
#[cfg(test)]
mod fromdisp_tests;
#[cfg(test)]
mod replay_tests;
#[cfg(test)]
mod scenario_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;

use abi::{Mem, Raw};

/// The type names of the Var*From* functions, and the VARTYPE of each.
const TYPE_NAMES: &[(&str, u16)] = &[
    ("UI1", value::VT_UI1),
    ("I2", value::VT_I2),
    ("I4", value::VT_I4),
    ("R4", value::VT_R4),
    ("R8", value::VT_R8),
    ("Cy", value::VT_CY),
    ("Date", value::VT_DATE),
    ("Bstr", value::VT_BSTR),
    ("Str", value::VT_BSTR),
    ("Bool", value::VT_BOOL),
    ("I1", value::VT_I1),
    ("UI2", value::VT_UI2),
    ("UI4", value::VT_UI4),
    ("Dec", value::VT_DECIMAL),
    ("I8", value::VT_I8),
    ("UI8", value::VT_UI8),
];

fn type_named(name: &str) -> Option<u16> {
    TYPE_NAMES.iter().find(|(n, _)| *n == name).map(|&(_, vt)| vt)
}

/// A Var{To}From{From} function's two types.
pub fn conversion(name: &str) -> Option<(u16, u16)> {
    let rest = name.strip_prefix("Var")?;
    let (to, from) = rest.split_once("From")?;
    let (to_vt, from_vt) = (type_named(to)?, type_named(from)?);
    if to == "Str" || from == "Bstr" || to_vt == from_vt {
        return None;
    }
    Some((to_vt, from_vt))
}

/// How a value of type `vt` is passed by value: `p` a pointer (a string,
/// a DECIMAL's address), `u` 32 bits, `q` 64 bits, `f` a FLOAT, `d` a
/// DOUBLE.
fn by_value(vt: u16) -> char {
    match vt {
        value::VT_R4 => 'f',
        value::VT_R8 | value::VT_DATE => 'd',
        value::VT_CY | value::VT_I8 | value::VT_UI8 => 'q',
        value::VT_BSTR | value::VT_DECIMAL => 'p',
        _ => 'u',
    }
}

/// The signature of an export here (its arguments' kinds, see
/// `abi::kinds`).
pub fn signature(name: &str) -> Option<String> {
    if let Some((to, from)) = conversion(name) {
        let mut s = String::new();
        s.push(by_value(from));
        if from == value::VT_BSTR || to == value::VT_BSTR {
            s.push_str("uu");
        }
        s.push('p');
        return Some(s);
    }
    if let Some(sig) = errorinfo::signature(name).or_else(|| recordinfo::signature(name)).or_else(|| pinning::signature(name)).or_else(|| misc::signature(name)).or_else(|| ops::signature(name)).or_else(|| fromdisp::signature(name)).or_else(|| vartime::signature(name)) {
        return Some(sig.into());
    }
    Some(
        match name {
            "SafeArrayCreate" => "uup",
            "SafeArrayCreateEx" => "uupp",
            "SafeArrayCreateVector" => "uuu",
            "SafeArrayCreateVectorEx" => "uuup",
            "SafeArrayAllocDescriptor" => "up",
            "SafeArrayAllocDescriptorEx" => "uup",
            "SafeArrayAllocData" | "SafeArrayDestroy" | "SafeArrayDestroyData" | "SafeArrayDestroyDescriptor" | "SafeArrayGetDim"
            | "SafeArrayGetElemsize" | "SafeArrayLock" | "SafeArrayUnlock" | "SafeArrayUnaccessData" => "p",
            "SafeArrayCopy" | "SafeArrayCopyData" | "SafeArrayRedim" | "SafeArrayAccessData" | "SafeArrayGetVartype" | "SafeArraySetIID"
            | "SafeArrayGetIID" | "SafeArraySetRecordInfo" | "SafeArrayGetRecordInfo" => "pp",
            "SafeArrayGetUBound" | "SafeArrayGetLBound" => "pup",
            "SafeArrayGetElement" | "SafeArrayPutElement" | "SafeArrayPtrOfIndex" => "ppp",
            "CreateErrorInfo" => "p",
            "GetErrorInfo" | "SetErrorInfo" => "up",
            "VariantInit" | "VariantClear" => "p",
            "VariantCopy" | "VariantCopyInd" => "pp",
            "VariantChangeType" => "ppuu",
            "VariantChangeTypeEx" => "ppuuu",
            _ => return None,
        }
        .into(),
    )
}

/// The name of an OLEAUT32 export here by its ordinal (the same in 32-
/// and 64-bit oleaut32.dll).
pub fn ordinal_name(ordinal: u16) -> Option<&'static str> {
    ordinals::ORDINALS.iter().find(|(o, _)| *o == ordinal).map(|&(_, n)| n)
}

/// The name of an export by its ordinal in the 32- or 64-bit DLL.
pub fn ordinal_name_for(ordinal: u16, wide: bool) -> Option<&'static str> {
    ordinal_name(ordinal).or_else(|| ordinals::BY_WIDTH.iter().find(|&&(o32, o64, _)| if wide { o64 } else { o32 } == ordinal).map(|&(_, _, n)| n))
}

/// The function an import of OLEAUT32 names, if it is one of these.
fn named<'a>(dll: &str, name: &'a ImportName, wide: bool) -> Option<&'a str> {
    if !dll.eq_ignore_ascii_case("oleaut32.dll") {
        return None;
    }
    let text = match name {
        ImportName::Ordinal(ordinal) => ordinal_name_for(*ordinal, wide)?,
        ImportName::ByName(text) => text.as_str(),
    };
    signature(text).map(|_| text)
}

/// The function's answer: a HRESULT, a pointer or a count.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, raw: Raw) -> Option<u64> {
    let sig = signature(name)?;
    let a = abi::decode(&sig, raw, memory);
    let mut mem = Mem::new(ctx, memory);
    if let Some((to, from)) = conversion(name) {
        return Some(u64::from(variant::var_from(&mut mem, to, from, &a)));
    }
    if let Some(to) = fromdisp::target(name) {
        return Some(u64::from(fromdisp::var_from_disp(&mut mem, to, &a)));
    }
    if let Some(result) = ops::call(&mut mem, name, &a) {
        return Some(result);
    }
    if let Some(result) = errorinfo::call(&mut mem, name, &a) {
        return Some(result);
    }
    if let Some(result) = recordinfo::call(&mut mem, name, &a) {
        return Some(result);
    }
    if let Some(result) = pinning::call(&mut mem, name, &a).or_else(|| misc::call(&mut mem, name, &a)) {
        return Some(result);
    }
    if let Some(result) = safearray::call(&mut mem, name, &a) {
        return Some(result);
    }
    if let Some(result) = vartime::call(&mut mem, name, &a) {
        return Some(result);
    }
    variant::call(&mut mem, name, &a)
}

/// OLEAUT32 here, registered with the core.
pub struct OleAut;

/// What `leaves` registers.
pub static DLL: OleAut = OleAut;

impl crate::win32::dlls::Dll for OleAut {
    fn name(&self) -> &'static str {
        "oleaut"
    }

    fn order(&self) -> u8 {
        120
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(errorinfo::methods().chain(recordinfo::methods()).map(|name| ("OLEAUT32.dll".to_owned(), name.to_owned())));
    }

    fn late32_arg_count(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        let text = named(dll, name, false)?;
        Some(signature(text).map(|sig| abi::slots32(&sig)))
    }

    fn late32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = named(dll, name, false)?;
        let count = abi::slots32(&signature(text)?);
        Some(call(ctx, memory, text, Raw::Slots(args)).map(|value| ApiOutcome::new(value as u32, count)))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        let text = named(dll, name, true)?;
        Some(signature(text).map(|sig| sig.len()))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = named(dll, name, true)?;
        let count = signature(text)?.len();
        Some(call(ctx, memory, text, Raw::Wide(args)).map(|value| ApiOutcome::wide(value, count)))
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<errorinfo::State>();
        shared.ext.reset::<recordinfo::State>();
        shared.ext.reset::<pinning::State>();
    }
}
