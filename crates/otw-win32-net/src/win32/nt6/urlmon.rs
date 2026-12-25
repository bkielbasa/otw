//! URLMON's MIME type detection (`FindMimeFromData`) and its feature
//! controls.
//!
//! The feature controls: the switches of Internet Explorer's engine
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

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_FAIL: u64 = 0x8000_4005;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;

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

/// The MIME type of a file by its extension, as Windows' registry
/// (HKCR\.ext Content Type) has the usual ones.
fn mime_of_extension(url: &str) -> Option<&'static str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (_, extension) = name.rsplit_once('.')?;
    Some(match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" | "dib" => "image/bmp",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        "wdp" | "jxr" => "image/vnd.ms-photo",
        "htm" | "html" => "text/html",
        "txt" => "text/plain",
        "xml" => "text/xml",
        "css" => "text/css",
        "js" => "application/javascript",
        "json" => "application/json",
        "xaml" => "application/xaml+xml",
        "pdf" => "application/pdf",
        "zip" => "application/x-zip-compressed",
        "exe" | "dll" => "application/x-msdownload",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "ttf" => "application/x-font-ttf",
        _ => return None,
    })
}

/// The MIME type of data by its first bytes (urlmon's sniffing of the
/// kinds it knows).
fn mime_of_data(data: &[u8]) -> Option<&'static str> {
    let starts = |magic: &[u8]| data.starts_with(magic);
    Some(if starts(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        "image/gif"
    } else if starts(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if starts(b"BM") && data.len() >= 14 {
        "image/bmp"
    } else if starts(b"%PDF") {
        "application/pdf"
    } else if starts(b"PK\x03\x04") {
        "application/x-zip-compressed"
    } else if starts(b"MZ") {
        "application/x-msdownload"
    } else {
        return None;
    })
}

/// What `FindMimeFromData` finds: the data's own kind first, then the
/// URL's extension, then the type the caller proposed; with nothing to
/// go on, None (E_FAIL).
pub fn find_mime(url: Option<&str>, data: &[u8], proposed: Option<&str>) -> Option<String> {
    mime_of_data(data)
        .or_else(|| url.and_then(mime_of_extension))
        .map(str::to_string)
        .or_else(|| proposed.filter(|p| !p.is_empty()).map(str::to_string))
        .or_else(|| (!data.is_empty()).then(|| "application/octet-stream".to_string()))
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CoInternetSetFeatureEnabled" => 3,
        "CoInternetIsFeatureEnabled" => 2,
        "FindMimeFromData" => 8,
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
        // (bind context, URL, buffer, size, proposed type, flags, &type,
        // reserved): the type in a CoTaskMemAlloc'd string. WPF asks for
        // a resource's type by its pack URI when it opens one (ILSpy's
        // images, #58). The URL, the buffer, the proposed type and the out
        // whole: a 64-bit .NET program's are in its GC heap above 4 GiB,
        // whose low half may be 0 (#2047).
        "FindMimeFromData" => {
            let w = |i: usize| a[i];
            let text = |memory: &mut dyn GuestMemory, at: u64| (at != 0).then(|| String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, at)));
            let url = text(memory, w(1));
            let proposed = text(memory, w(4));
            let data = if w(2) != 0 && p(3) != 0 { memory.read_bytes_at(w(2), p(3).min(256) as usize).unwrap_or_default() } else { Vec::new() };
            if w(6) == 0 {
                return Some(E_INVALIDARG);
            }
            let Some(mime) = find_mime(url.as_deref(), &data, proposed.as_deref()) else {
                let _ = memory.write_ptr_at(w(6), 0);
                return Some(E_FAIL);
            };
            let units: Vec<u16> = mime.encode_utf16().collect();
            let at = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 * 2 + 2).unwrap_or(0);
            if at == 0 {
                return Some(E_OUTOFMEMORY);
            }
            crate::win32::unicode::write_wide(memory, at, &units, true);
            let _ = memory.write_ptr_at(w(6), u64::from(at));
            S_OK
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "urlmon_high_tests.rs"]
mod high_tests;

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

    #[test]
    fn find_mime_from_data_goes_by_the_data_then_the_extension() {
        // WPF opens ILSpy's images by pack URI and asks for their type
        // (#58): by the URL's extension, with no data.
        let (ctx, mut m) = x86();
        let url: Vec<u8> = "pack://application:,,,/ILSpy;component/Images/Assembly.PNG".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x1000, &url).unwrap();
        assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, 0x1000, 0, 0, 0, 0, 0x100, 0]), S_OK);
        let out = m.read_u32(0x100).unwrap();
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut m, out)), "image/png");
        // The data's own kind wins over the extension.
        m.write_bytes(0x2000, b"GIF89a\x01\x00").unwrap();
        assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, 0x1000, 0x2000, 8, 0, 0, 0x100, 0]), S_OK);
        let out = m.read_u32(0x100).unwrap();
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut m, out)), "image/gif");
        // Nothing to go on: E_FAIL (WPF then takes no type); no out pointer.
        assert_eq!(find_mime(Some("pack://application:,,,/x.unknownext"), &[], None), None);
        assert_eq!(find_mime(None, &[], Some("text/plain")).as_deref(), Some("text/plain"));
        assert_eq!(find_mime(Some("file:///C:/a/b.xaml?x=1"), &[], None).as_deref(), Some("application/xaml+xml"));
        assert_eq!(find_mime(None, &[1, 2, 3], None).as_deref(), Some("application/octet-stream"));
        assert_eq!(call(&ctx, &mut m, "FindMimeFromData", &[0, 0x1000, 0, 0, 0, 0, 0, 0]), E_INVALIDARG);
    }

    /// 32-bit programs reach them through URLMON by name.
    #[test]
    fn urlmon_has_them_for_32_bit_programs() {
        use crate::kernel::pe::ImportName;
        assert_eq!(crate::win32::arg_count("urlmon.dll", &ImportName::ByName("CoInternetSetFeatureEnabled".into())), Some(3));
        assert_eq!(crate::win32::arg_count("URLMON.DLL", &ImportName::ByName("CoInternetIsFeatureEnabled".into())), Some(2));
    }
}
