//! ScriptFreeCache and ScriptStringFree of a 64-bit program whose
//! SCRIPT_CACHE or SCRIPT_STRING_ANALYSIS above 4 GiB has a low half that
//! is one of OTW's (Round 19 of #2028): it is none of OTW's, so the cache
//! and the analysis at its low half are neither freed nor used, and the
//! calls write nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::gdi_support::*;
use super::*;
use crate::win32::nt6::testing::High;
use crate::win32::GuestMemoryAt;

const H: u64 = 0x8_0000_0000;

#[test]
fn a_cache_or_analysis_above_4_gib_is_none_of_otws() {
    let ctx = ApiContext::default();
    let mut m = High::new();
    // (OTW's cache and analysis, made by a 32-bit caller's calls.)
    let Some(hdc) = dc_with(&ctx, &mut m.low.memory, "Arial", 16) else { return };
    let (psc, height) = (0x3000u32, 0x3010u32);
    assert_eq!(usp(&ctx, &mut m.low.memory, "ScriptCacheGetHeight", &[hdc, psc, height]), S_OK);
    let token = m.low.memory.read_u32(psc).unwrap();
    let len = put(&mut m.low.memory, 0x1000, "Ab cd");
    let ssa = analysed(&ctx, &mut m.low.memory, hdc, len, 0);
    assert!(token != 0 && ssa != 0);
    let before = m.low.memory.read_bytes(0, 0x1_0000);
    // The 64-bit program's, above 4 GiB, their low halves OTW's.
    let (cache_at, ssa_at) = (H, H + 8);
    m.write_u64_at(cache_at, (1 << 32) | u64::from(token)).unwrap();
    m.write_u64_at(ssa_at, (1 << 32) | u64::from(ssa)).unwrap();
    let hr = |outcome: Option<ApiOutcome>| outcome.map(|o| o.value);
    assert_eq!(hr(call(&ctx, &mut m, "ScriptFreeCache", &[cache_at])), Some(S_OK));
    assert_eq!(m.read_u64_at(cache_at), Some(0), "the program's cache emptied");
    assert_eq!(hr(call(&ctx, &mut m, "ScriptStringFree", &[ssa_at])), Some(E_INVALIDARG), "none of OTW's analyses");
    assert_eq!(m.low.memory.read_bytes(0, 0x1_0000), before, "nothing written in the low 64 KiB");
    {
        let shared = ctx.shared.borrow();
        let state = shared.ext.get::<State>();
        assert!(state.caches.contains_key(&token), "OTW's cache is still there");
        assert!(state.strings.contains_key(&ssa), "OTW's analysis is still there");
    }
    // Both are still OTW's to use and free.
    assert_eq!(usp(&ctx, &mut m.low.memory, "ScriptCacheGetHeight", &[hdc, psc, height]), S_OK);
    assert_ne!(usp(&ctx, &mut m.low.memory, "ScriptString_pSize", &[ssa]), 0);
    let _ = m.low.memory.write_u32(0x3020, ssa);
    assert_eq!(usp(&ctx, &mut m.low.memory, "ScriptStringFree", &[0x3020]), S_OK);
    assert_eq!(usp(&ctx, &mut m.low.memory, "ScriptFreeCache", &[psc]), S_OK);
    assert!(!ctx.shared.borrow().ext.get::<State>().caches.contains_key(&token), "freed");
}
