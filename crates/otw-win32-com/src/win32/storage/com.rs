//! The `com` leaf's registration with the core: OLE32's methods, classes and activation factories outside it (#401).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// OLE's and COM's objects outside the core (#401): structured storage,
/// bind contexts, pictures, the category manager, MSXML, the Task
/// Scheduler and the Windows Runtime, registered with the core: their
/// methods through OLE32's table (and the Task Scheduler's and the Windows
/// Runtime's own), their classes for CoCreateInstance and
/// RoGetActivationFactory.
pub struct Com;

/// What `leaves` registers.
pub static DLL: Com = Com;

impl crate::win32::dlls::Dll for Com {
    fn name(&self) -> &'static str {
        "com"
    }

    fn order(&self) -> u8 {
        110
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        use crate::win32::{bindctx, catmgr, msxml, picture, taskschd, winrt};
        let methods = STORAGE_METHODS.iter().chain(bindctx::METHODS).chain(picture::METHODS).chain(picture::DISP_METHODS).chain(picture::PERSIST_METHODS).chain(picture::CPC_METHODS).chain(picture::CP_METHODS).chain(catmgr::methods()).chain(msxml::methods());
        entries.extend(methods.map(|name| ("OLE32.dll".to_owned(), (*name).to_owned())));
        entries.extend(winrt::entry_names().into_iter().map(|name| ("combase.dll".to_owned(), name)));
        entries.extend(crate::win32::toast::entry_names().into_iter().map(|name| ("combase.dll".to_owned(), name)));
        entries.extend(taskschd::entry_names().into_iter().map(|name| ("taskschd.dll".to_owned(), name)));
        entries.extend(crate::win32::netlistmgr::entry_names().into_iter().map(|name| ("netprofm.dll".to_owned(), name)));
    }

    fn ole_arg_count(&self, dll: &str, name: &str) -> Option<usize> {
        use crate::win32::{bindctx, catmgr, msxml};
        match dll {
            "ole32.dll" => method_args(name)
                .or_else(|| bindctx::arg_count(name))
                .or_else(|| catmgr::arg_count(name))
                .or_else(|| msxml::arg_count(name))
                .or_else(|| api_args(name))
                .or_else(|| (name == "CreateBindCtx").then_some(2)),
            _ => None,
        }
    }

    fn ole_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], count: usize) -> crate::win32::dlls::Answer<ApiOutcome> {
        use crate::win32::{bindctx, catmgr, msxml};
        match dll {
            "ole32.dll" if method_args(name).is_some() || api_args(name).is_some() => Some(dispatch(ctx, memory, name, args, count)),
            "ole32.dll" if catmgr::arg_count(name).is_some() => Some(catmgr::dispatch(ctx, memory, name, args)),
            "ole32.dll" if msxml::arg_count(name).is_some() => Some(msxml::dispatch(ctx, memory, name, args)),
            "ole32.dll" if bindctx::arg_count(name).is_some() => Some(bindctx::dispatch(ctx, memory, name, args)),
            // CreateBindCtx(reserved, &out).
            "ole32.dll" if name == "CreateBindCtx" => {
                let object = bindctx::create(ctx, memory);
                // (The out pointer whole: a 64-bit program's may be above
                // 4 GiB, #1689.)
                let out = crate::win32::x64::whole_args(ctx, &args[..2.min(args.len())]).get(1).copied().unwrap_or(0);
                if out != 0 {
                    crate::win32::nt6::typeinfo::write_ptr(memory, out, u64::from(object));
                }
                Some(Some(ApiOutcome::new(0, count)))
            }
            _ => None,
        }
    }

    // OLE pictures (`picture`): OleCreatePictureIndirect,
    // OleLoadPicturePath and the IPicture and IPictureDisp methods, with
    // whole arguments (a 64-bit DLL's IID may be above 4 GiB), for 32-bit
    // programs too.
    fn nt6_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::picture::arg_count(name)
    }

    fn nt6_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
        crate::win32::picture::call(ctx, memory, name, a)
    }

    fn nt6_for_32_bit(&self, name: &str) -> bool {
        crate::win32::picture::arg_count(name).is_some()
    }

    fn ordinal_arg_count(&self, dll: &str, ordinal: u16) -> crate::win32::dlls::Answer<usize> {
        let name = crate::win32::picture::ordinal_name(ordinal).filter(|_| dll.eq_ignore_ascii_case("oleaut32.dll"))?;
        Some(crate::win32::picture::arg_count(name))
    }

    fn ordinal_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, ordinal: u16, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let name = crate::win32::picture::ordinal_name(ordinal).filter(|_| dll.eq_ignore_ascii_case("oleaut32.dll"))?;
        let count = crate::win32::picture::arg_count(name)?;
        let wide: Vec<u64> = args.iter().map(|&arg| u64::from(arg)).collect();
        Some(crate::win32::picture::call(ctx, memory, name, &wide).map(|value| ApiOutcome::new(value as u32, count)))
    }

    fn create_instance(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u64, iid: u32, out: u32) -> Option<u32> {
        use crate::win32::{catmgr, msxml, taskschd};
        if outer != 0 {
            return None;
        }
        let iid = |memory: &mut dyn GuestMemory| memory.read_bytes(iid, 16).unwrap_or_default();
        if clsid == catmgr::CLSID_CATMGR {
            let iid = iid(memory);
            return Some(catmgr::create(ctx, memory, &iid, out));
        }
        if msxml::is_document_class(clsid) {
            let iid = iid(memory);
            return Some(msxml::create(ctx, memory, &iid, out));
        }
        if taskschd::is_class(clsid) {
            let iid = iid(memory);
            return Some(taskschd::create(ctx, memory, &iid, out));
        }
        if crate::win32::netlistmgr::is_class(clsid) {
            let iid = iid(memory);
            return Some(crate::win32::netlistmgr::create(ctx, memory, &iid, out));
        }
        None
    }

    fn class_of_progid(&self, progid: &str) -> Option<[u8; 16]> {
        crate::win32::msxml::class_of_progid(progid)
    }

    fn activation_factory(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, iid: u32, out: u32) -> Option<u64> {
        use crate::win32::{toast, winrt};
        if toast::is_class(class) {
            return Some(toast::activation_factory(ctx, memory, class, iid, out));
        }
        (class == winrt::UI_SETTINGS).then(|| winrt::activation_factory(ctx, memory, class, iid, out))
    }

    fn late32_arg_count(&self, _dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        Some(Some(taskschd::arg_count32(text).or_else(|| crate::win32::toast::arg_count32(text)).or_else(|| winrt::arg_count32(text)).or_else(|| crate::win32::netlistmgr::arg_count32(text))?))
    }

    fn late32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        use crate::win32::{nt, taskschd, winrt};
        let text = name.as_str()?;
        let wide = |args: &[u32]| -> Vec<u64> { args.iter().map(|&a| u64::from(a)).collect() };
        if let Some(count) = taskschd::arg_count32(text) {
            return Some(taskschd::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        if let Some(count) = crate::win32::netlistmgr::arg_count32(text) {
            return Some(crate::win32::netlistmgr::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        if let Some(count) = crate::win32::toast::arg_count32(text) {
            return Some(crate::win32::toast::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        let count = winrt::arg_count32(text)?;
        let outcome = if text.starts_with("WR_") { winrt::call(ctx, memory, text, &wide(args)) } else { nt::call(ctx, memory, text, &wide(args)) };
        Some(outcome.map(|outcome| ApiOutcome { arg_count: count, ..outcome }))
    }

    fn arg_count64(&self, _dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        Some(Some(taskschd::arg_count(text).or_else(|| crate::win32::toast::arg_count(text)).or_else(|| winrt::arg_count(text)).or_else(|| crate::win32::netlistmgr::arg_count(text))?))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, _dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        if text.starts_with("TS_") {
            return Some(taskschd::call(ctx, memory, text, args));
        }
        if text.starts_with("NL_") {
            return Some(crate::win32::netlistmgr::call(ctx, memory, text, args));
        }
        if text.starts_with("WT_") {
            return Some(crate::win32::toast::call(ctx, memory, text, args));
        }
        // A Windows Runtime function by name (RoGetActivationFactory, ...)
        // is the core's: only the objects' methods are here.
        text.starts_with("WR_").then(|| winrt::call(ctx, memory, text, args))
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<StorageState>();
        shared.ext.reset::<crate::win32::netlistmgr::State>();
        shared.ext.reset::<crate::win32::toast::State>();
    }

    // What became of the process's toasts: their handlers called (#584).
    fn poll(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        crate::win32::toast::poll(ctx, memory);
    }
}
