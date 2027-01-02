//! The `_l` forms (#2256, #2257): a function of the runtime with a
//! `_locale_t` as its last argument, as documented and as Windows
//! answered `crt2256.c` (testdata/crt2256-windows.txt).
//!
//! - A number's and a string's form is the function itself: OTW's
//!   runtime has the "C" locale's order and letters whatever `setlocale`
//!   named, and so have these whatever locale they are given (#1898).
//!   The forms that read a double take the given locale's decimal point
//!   (#2924). (A character's class is in `chartypes`.)
//! - A multibyte form (`_mbs*_l`, `_mbc*_l`, `_mbb*_l`, `_ismb*_l`) reads
//!   the characters of the locale's code page in place of the one
//!   `_setmbcp` set; NULL is that one.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_atoi_l" | "_atol_l" | "_atoi64_l" | "_atoll_l" | "_wtoi_l" | "_wtol_l" | "_wtoi64_l" | "_wtoll_l" | "_wtof_l" => 2,
        "_strtold_l" | "_wcstold_l" => 3,
        "_strtol_l" | "_strtoul_l" | "_strtoi64_l" | "_strtoui64_l" | "_strtoll_l" | "_strtoull_l" | "_strtoimax_l"
        | "_strtoumax_l" | "_wcstol_l" | "_wcstoul_l" | "_wcstoi64_l" | "_wcstoui64_l" | "_wcstoll_l" | "_wcstoull_l"
        | "_wcstoimax_l" | "_wcstoumax_l" => 4,
        "_strlwr_l" | "_strupr_l" | "_wcslwr_l" | "_wcsupr_l" => 2,
        "_stricmp_l" | "_strlwr_s_l" | "_strupr_s_l" | "_wcslwr_s_l" | "_wcsupr_s_l" => 3,
        "_wcsnicmp_l" | "_strxfrm_l" | "_wcsxfrm_l" => 4,
        "_strftime_l" | "_wcsftime_l" => 5,
        "_ismbcalnum_l" | "_ismbcalpha_l" | "_ismbcblank_l" | "_ismbcdigit_l" | "_ismbcgraph_l" | "_ismbclower_l"
        | "_ismbcprint_l" | "_ismbcpunct_l" | "_ismbcspace_l" | "_ismbcsymbol_l" | "_ismbcupper_l" => 2,
        "_ismbblead_l" | "_ismbbtrail_l" | "_ismbbalnum_l" | "_ismbbalpha_l" | "_ismbbblank_l" | "_ismbbgraph_l"
        | "_ismbbkalnum_l" | "_ismbbkana_l" | "_ismbbkprint_l" | "_ismbbkpunct_l" | "_ismbbprint_l" | "_ismbbpunct_l" => 2,
        "_ismbcl0_l" | "_ismbcl1_l" | "_ismbcl2_l" | "_ismbclegal_l" | "_ismbckata_l" | "_ismbchira_l" => 2,
        "_mbbtombc_l" | "_mbctombb_l" | "_mbcjistojms_l" | "_mbcjmstojis_l" | "_mbctohira_l" | "_mbctokata_l"
        | "_mbctolower_l" | "_mbctoupper_l" | "_mbclen_l" | "_mbslen_l" | "_mbsrev_l" | "_mbsinc_l" | "_mbslwr_l"
        | "_mbsupr_l" => 2,
        "_ismbslead_l" | "_ismbstrail_l" | "_mbccpy_l" | "_mbsbtype_l" | "_mbsninc_l" | "_mbsspn_l" | "_mbsspnp_l"
        | "_mbschr_l" | "_mbsrchr_l" | "_mbsstr_l" | "_mbscspn_l" | "_mbspbrk_l" | "_mbsdec_l" | "_mbsicmp_l" | "_mbsicoll_l"
        | "_mbscoll_l" | "_mbslwr_s_l" | "_mbsupr_s_l" | "_mbsset_l" | "_mbsnccnt_l" | "_mbsnbcnt_l" => 3,
        "_mbsncmp_l" | "_mbsnbcmp_l" | "_mbsnicmp_l" | "_mbsnbicmp_l" | "_mbsncoll_l" | "_mbsnicoll_l" | "_mbsnbcoll_l"
        | "_mbsnbicoll_l" | "_mbsncat_l" | "_mbsnbcat_l" | "_mbsnbcpy_l" | "_mbsnset_l" | "_mbsnbset_l" | "_mbsset_s_l"
        | "_mbscpy_s_l" | "_mbscat_s_l" => 4,
        "_mbsncat_s_l" | "_mbsnbcat_s_l" | "_mbsnbcpy_s_l" | "_mbsnset_s_l" | "_mbsnbset_s_l" => 5,
        _ => return None,
    })
}

/// The function `name` is a form of: the name without its `_l`, and
/// without the underscore before it where the function is the standard's
/// (`_strtol_l` is `strtol`, `_strtoi64_l` `_strtoi64`).
pub(super) fn base(name: &str) -> &str {
    let whole = name.strip_suffix("_l").unwrap_or(name);
    if super::arg_count(whole).is_some() { whole } else { whole.strip_prefix('_').unwrap_or(whole) }
}

/// Whether `name` is a form that reads a double, and from wide text.
fn reads_a_double(name: &str) -> Option<bool> {
    match name {
        "_strtold_l" => Some(false),
        "_wcstold_l" | "_wtof_l" => Some(true),
        _ => None,
    }
}

/// The multibyte code page a `_locale_t` has: 0 for one with none, and
/// `_setmbcp`'s for a NULL one.
pub(super) fn page_of(ctx: &ApiContext, locale: u64) -> u32 {
    match localedata::ctype_at(ctx, locale) {
        Some(locale::Ctype::CodePage(page)) if matches!(page, 932 | 936 | 949 | 950) => page,
        Some(_) => 0,
        None => mbcs::current(ctx),
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let base = base(name);
    let own = &a[..a.len().min(count - 1)];
    let multibyte = ["_mbs", "_mbc", "_mbb", "_ismb"].iter().any(|start| name.starts_with(start));
    let outcome = if multibyte {
        // The locale's code page for the call.
        let page = page_of(ctx, a.get(count - 1).copied().unwrap_or(0));
        let before = state(ctx, |s| core::mem::replace(&mut s.mbcp, page));
        let mut outcome = super::call(ctx, memory, base, own);
        state(ctx, |s| s.mbcp = before);
        if let ("_ismbblead" | "_ismbbtrail", Some(outcome)) = (base, &mut outcome) {
            // (1, not the table's bit.)
            let bit = outcome.wide.unwrap_or(outcome.value.into());
            *outcome = ApiOutcome::wide(u64::from(bit != 0), count);
        }
        outcome
    } else if let Some(refusal) = invalid::is_msvcrt(ctx, memory).then(|| invalid_rules::refusal(ctx, memory, base, own)).flatten() {
        // (MSVCRT's forms refuse what the UCRT's functions do.)
        return Some(ApiOutcome::wide(invalid_rules::refuse(ctx, memory, &refusal, own), count));
    } else if matches!(name, "_strftime_l" | "_wcsftime_l") {
        if let Some(refusal) = invalid_rules::refusal(ctx, memory, base, own) {
            return Some(ApiOutcome::wide(invalid_rules::refuse(ctx, memory, &refusal, own), count));
        }
        return timetext::call(ctx, memory, name, a);
    } else if let Some(wide) = reads_a_double(name).filter(|_| locale::comma_chosen() && a.first().is_some_and(|&text| text != 0)) {
        // In the decimal point of the locale given (#2924).
        let point = numtext::point_of(ctx, memory, a.get(count - 1).copied().unwrap_or(0));
        let end = if count == 3 { a.get(1).copied().unwrap_or(0) } else { 0 };
        numtext::read(ctx, memory, numtext::Read { wide, float: false, atof: count == 2 }, a[0], end, point);
        return Some(ApiOutcome::wide(0, count));
    } else {
        super::call(ctx, memory, base, own)
    };
    outcome.map(|outcome| ApiOutcome { arg_count: count, ..outcome })
}
