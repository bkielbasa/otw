//! URLMON's feature controls: the switches of Internet Explorer's engine
//! (`INTERNETFEATURELIST`) that a program hosting the WebBrowser control
//! turns on or off for its own process. Mozilla's NSIS WebBrowser plug-in
//! (Firefox's stub installer) sets 27 of them in its DllMain, before it
//! makes the control.
//!
//! OTW has no Internet Explorer engine, so the switches change nothing;
//! they are kept as Windows keeps them, per process (and per thread for
//! `SET_FEATURE_ON_THREAD`), and read back with the defaults Internet
//! Explorer has for a process that set nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_FAIL: u64 = 0x8000_4005;

/// `FEATURE_ENTRY_COUNT`: features are numbered below it.
pub const FEATURE_ENTRY_COUNT: u32 = 28;
/// `FEATURE_LOCALMACHINE_LOCKDOWN`, which a process cannot set for itself.
const FEATURE_LOCALMACHINE_LOCKDOWN: u32 = 8;

/// `SET_FEATURE_ON_THREAD` / `GET_FEATURE_FROM_THREAD`.
const ON_THREAD: u32 = 0x01;
/// `SET_FEATURE_ON_PROCESS` / `GET_FEATURE_FROM_PROCESS`.
const ON_PROCESS: u32 = 0x02;

/// Enabled by default (no setting, no registry value): object caching,
/// behaviors, the mk: protocol disabled, unencoded file paths in the DOM,
/// legacy compression disabled and XMLHTTP.
const ON_BY_DEFAULT: &[u32] = &[0, 6, 7, 18, 22, 24];

/// What a process set.
#[derive(Debug, Default)]
pub struct Features {
    process: HashMap<u32, bool>,
    threads: HashMap<(u32, u32), bool>,
}

impl Features {
    /// `CoInternetSetFeatureEnabled`.
    pub fn set(&mut self, thread: u32, feature: u32, flags: u32, enable: bool) -> u64 {
        if feature >= FEATURE_ENTRY_COUNT {
            return E_FAIL;
        }
        if flags & ON_PROCESS != 0 {
            if feature == FEATURE_LOCALMACHINE_LOCKDOWN {
                return E_FAIL;
            }
            self.process.insert(feature, enable);
        }
        if flags & ON_THREAD != 0 {
            self.threads.insert((thread, feature), enable);
        }
        // SET_FEATURE_IN_REGISTRY and the per-zone thread settings: there
        // is no engine to read them, so they are accepted and dropped.
        S_OK
    }

    /// `CoInternetIsFeatureEnabled`: S_OK when on, S_FALSE when off.
    pub fn is_enabled(&self, thread: u32, feature: u32, flags: u32) -> u64 {
        if feature >= FEATURE_ENTRY_COUNT {
            return E_FAIL;
        }
        let thread_setting = (flags & ON_THREAD != 0).then(|| self.threads.get(&(thread, feature)).copied()).flatten();
        let enabled = thread_setting
            .or_else(|| self.process.get(&feature).copied())
            .unwrap_or_else(|| ON_BY_DEFAULT.contains(&feature));
        if enabled {
            S_OK
        } else {
            S_FALSE
        }
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CoInternetSetFeatureEnabled" => 3,
        "CoInternetIsFeatureEnabled" => 2,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (feature, flags, enable)
        "CoInternetSetFeatureEnabled" => {
            let thread = memory.current_thread();
            ctx.shared.borrow_mut().ext.get_mut::<Features>().set(thread, p(0), p(1), p(2) != 0)
        }
        // (feature, flags)
        "CoInternetIsFeatureEnabled" => {
            let thread = memory.current_thread();
            ctx.shared.borrow().ext.get::<Features>().is_enabled(thread, p(0), p(1))
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;
    use crate::win32::nt6::testing::{call, Sparse};

    const FEATURE_ZONE_ELEVATION: u64 = 1;
    const FEATURE_BEHAVIORS: u64 = 6;
    const FEATURE_MIME_SNIFFING: u64 = 3;

    fn x86() -> (ApiContext, Sparse) {
        (ApiContext::default(), Sparse::new(4))
    }

    /// The WebBrowser plug-in's DllMain: every feature set on the process
    /// succeeds, and reads back as set.
    #[test]
    fn a_process_sets_its_features_and_reads_them_back() {
        let (ctx, mut m) = x86();
        assert_eq!(call(&ctx, &mut m, "CoInternetSetFeatureEnabled", &[FEATURE_ZONE_ELEVATION, 2, 1]), S_OK);
        assert_eq!(call(&ctx, &mut m, "CoInternetSetFeatureEnabled", &[FEATURE_BEHAVIORS, 2, 0]), S_OK);
        assert_eq!(call(&ctx, &mut m, "CoInternetIsFeatureEnabled", &[FEATURE_ZONE_ELEVATION, 2]), S_OK);
        assert_eq!(call(&ctx, &mut m, "CoInternetIsFeatureEnabled", &[FEATURE_BEHAVIORS, 2]), S_FALSE);
    }

    #[test]
    fn unset_features_have_internet_explorers_defaults() {
        let (ctx, mut m) = x86();
        assert_eq!(call(&ctx, &mut m, "CoInternetIsFeatureEnabled", &[FEATURE_BEHAVIORS, 2]), S_OK);
        assert_eq!(call(&ctx, &mut m, "CoInternetIsFeatureEnabled", &[FEATURE_MIME_SNIFFING, 2]), S_FALSE);
    }

    #[test]
    fn features_past_the_list_and_lockdown_on_the_process_fail() {
        let (ctx, mut m) = x86();
        assert_eq!(call(&ctx, &mut m, "CoInternetSetFeatureEnabled", &[28, 2, 1]), E_FAIL);
        assert_eq!(call(&ctx, &mut m, "CoInternetIsFeatureEnabled", &[28, 2]), E_FAIL);
        assert_eq!(call(&ctx, &mut m, "CoInternetSetFeatureEnabled", &[8, 2, 1]), E_FAIL);
    }

    #[test]
    fn a_threads_setting_overrides_the_process_for_that_thread_only() {
        let mut features = Features::default();
        assert_eq!(features.set(1, 3, ON_PROCESS, false), S_OK);
        assert_eq!(features.set(1, 3, ON_THREAD, true), S_OK);
        assert_eq!(features.is_enabled(1, 3, ON_THREAD), S_OK);
        assert_eq!(features.is_enabled(2, 3, ON_THREAD), S_FALSE);
        assert_eq!(features.is_enabled(1, 3, ON_PROCESS), S_FALSE);
    }

    /// 32-bit programs reach them through URLMON by name.
    #[test]
    fn urlmon_has_them_for_32_bit_programs() {
        use crate::kernel::pe::ImportName;
        assert_eq!(crate::win32::arg_count("urlmon.dll", &ImportName::ByName("CoInternetSetFeatureEnabled".into())), Some(3));
        assert_eq!(crate::win32::arg_count("URLMON.DLL", &ImportName::ByName("CoInternetIsFeatureEnabled".into())), Some(2));
    }
}
