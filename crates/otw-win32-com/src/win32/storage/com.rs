//! The `com` leaf's registration with the core: OLE32's methods, classes and activation factories outside it (#401).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::classobj::Class;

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
        entries.extend(crate::win32::streams::entry_names().into_iter().map(|name| ("combase.dll".to_owned(), name)));
        entries.extend(taskschd::entry_names().into_iter().map(|name| ("taskschd.dll".to_owned(), name)));
        entries.extend(crate::win32::netlistmgr::entry_names().into_iter().map(|name| ("netprofm.dll".to_owned(), name)));
        entries.extend(crate::win32::devenum::entry_names().into_iter().map(|name| ("devenum.dll".to_owned(), name)));
        entries.extend(crate::win32::quartz::entry_names().into_iter().map(|name| ("quartz.dll".to_owned(), name)));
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

    // OTW's storages and streams (their vtables' methods, in
    // STORAGE_METHODS' order) as OTW's OLE functions call them (#1624:
    // ReadClassStg's IStorage::Stat, WriteClassStm's IStream::Write, ...):
    // served here, whole, not through the program's processor. The
    // methods with a 64-bit value in two halves (Seek, SetSize, CopyTo,
    // LockRegion) are left to the vtable.
    fn own_method(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> Option<u64> {
        let this = u32::try_from(object).ok()?;
        let prefix = if storage_node(ctx, this).is_some() {
            "Stg_"
        } else if own_stream(ctx, this).is_some() {
            "Stm_"
        } else if filestream::file_stream(ctx, this).is_some() {
            "Fst_"
        } else {
            return None;
        };
        let name = STORAGE_METHODS.iter().filter(|name| name.starts_with(prefix)).nth(slot as usize)?;
        if prefix != "Stg_" && matches!(&name[4..], "Seek" | "SetSize" | "CopyTo" | "LockRegion" | "UnlockRegion") {
            return None;
        }
        let count = method_args(name)?;
        let mut whole = vec![object];
        whole.extend_from_slice(args);
        whole.resize(count, 0);
        let narrow: Vec<u32> = whole.iter().map(|&value| value as u32).collect();
        // The arguments whole as `whole_args` finds them: these, not the
        // ones of the OLE function that called.
        let outcome = crate::win32::x64::as_call(ctx, &whole, || dispatch(ctx, memory, name, &narrow, count));
        outcome.map(|outcome| u64::from(outcome.value))
    }

    // OLE pictures (`picture`): OleCreatePictureIndirect,
    // OleLoadPicturePath and the IPicture and IPictureDisp methods, with
    // whole arguments (a 64-bit DLL's IID may be above 4 GiB), for 32-bit
    // programs too. And SHLWAPI's streams on files (`filestream`).
    fn nt6_arg_count(&self, name: &str) -> Option<usize> {
        crate::win32::picture::arg_count(name).or_else(|| filestream::arg_count(name))
    }

    fn nt6_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
        crate::win32::picture::call(ctx, memory, name, a).or_else(|| filestream::call(ctx, memory, name, a))
    }

    fn nt6_for_32_bit(&self, name: &str) -> bool {
        self.nt6_arg_count(name).is_some()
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

    fn classes(&self) -> Vec<Class> {
        use crate::win32::{catmgr, com::guid, devenum, msxml, netlistmgr, taskschd};
        // DOMDocument60 is MSXML 6's, DOMDocument40 MSXML 4's (which is no
        // part of Windows).
        let document = |clsid: &str| match clsid.get(1..9) {
            Some("88D96A05") => "msxml6.dll",
            Some("88D969C0") => "msxml4.dll",
            _ => "msxml3.dll",
        };
        let mut classes = vec![
            Class::new(catmgr::CLSID_CATMGR, "combase.dll"),
            Class::new(msxml::CLSID_DOMDOCUMENT, "msxml3.dll"),
            Class::new(guid(taskschd::CLSID), "taskschd.dll"),
            Class::new(guid(netlistmgr::CLSID), "netprofm.dll"),
            Class::new(guid(devenum::CLSID), "devenum.dll"),
        ];
        classes.extend(msxml::OTHER_CLSIDS.iter().map(|clsid| Class::new(guid(clsid), document(clsid))));
        classes.extend(crate::win32::quartz::classes());
        classes
    }

    fn create_instance(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, clsid: &[u8], outer: u64, iid: u32, out: u32) -> Option<u32> {
        use crate::win32::{catmgr, msxml, quartz, taskschd};
        if quartz::is_class(clsid) {
            let iid = memory.read_bytes(iid, 16).unwrap_or_default();
            return quartz::create(ctx, memory, clsid, outer, &iid, u64::from(out));
        }
        let iid = |memory: &mut dyn GuestMemory| memory.read_bytes(iid, 16).unwrap_or_default();
        if clsid == catmgr::CLSID_CATMGR {
            let iid = iid(memory);
            return Some(catmgr::create(ctx, memory, outer, &iid, out));
        }
        if crate::win32::netlistmgr::is_class(clsid) {
            let iid = iid(memory);
            return Some(crate::win32::netlistmgr::create(ctx, memory, outer, &iid, out));
        }
        if !msxml::is_document_class(clsid) && !taskschd::is_class(clsid) && !crate::win32::devenum::is_class(clsid) {
            return None;
        }
        if outer != 0 {
            if out != 0 {
                let _ = memory.write_ptr(out, 0);
            }
            return Some(0x8004_0110); // CLASS_E_NOAGGREGATION
        }
        let iid = iid(memory);
        if msxml::is_document_class(clsid) {
            return Some(msxml::create(ctx, memory, &iid, out));
        }
        if taskschd::is_class(clsid) {
            return Some(taskschd::create(ctx, memory, &iid, out));
        }
        Some(crate::win32::devenum::create(ctx, memory, &iid, out))
    }

    fn class_of_progid(&self, progid: &str) -> Option<[u8; 16]> {
        crate::win32::msxml::class_of_progid(progid)
    }

    fn activation_factory(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, iid: u32, out: u32) -> Option<u64> {
        use crate::win32::{streams, toast, winrt};
        if toast::is_class(class) {
            return Some(toast::activation_factory(ctx, memory, class, iid, out));
        }
        if streams::is_class(class) {
            return streams::activation_factory(ctx, memory, class, iid, out);
        }
        winrt::is_class(class).then(|| winrt::activation_factory(ctx, memory, class, iid, out))
    }

    fn late32_arg_count(&self, _dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        Some(Some(taskschd::arg_count32(text).or_else(|| crate::win32::toast::arg_count32(text)).or_else(|| winrt::arg_count32(text)).or_else(|| crate::win32::netlistmgr::arg_count32(text)).or_else(|| crate::win32::devenum::arg_count32(text)).or_else(|| crate::win32::quartz::arg_count32(text)).or_else(|| crate::win32::streams::arg_count32(text))?))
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
        if let Some(count) = crate::win32::devenum::arg_count32(text) {
            return Some(crate::win32::devenum::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        if let Some(count) = crate::win32::quartz::arg_count32(text) {
            return Some(crate::win32::quartz::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        if let Some(count) = crate::win32::toast::arg_count32(text) {
            return Some(crate::win32::toast::call(ctx, memory, text, &wide(args)).map(|outcome| ApiOutcome { arg_count: count, ..outcome }));
        }
        if text.starts_with("RS_") {
            return Some(crate::win32::streams::call(ctx, memory, text, &wide(args)));
        }
        let count = winrt::arg_count32(text)?;
        let outcome = if text.starts_with("WR_") { winrt::call(ctx, memory, text, &wide(args)) } else { nt::call(ctx, memory, text, &wide(args)) };
        Some(outcome.map(|outcome| ApiOutcome { arg_count: count, ..outcome }))
    }

    fn arg_count64(&self, _dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        use crate::win32::{taskschd, winrt};
        let text = name.as_str()?;
        Some(Some(taskschd::arg_count(text).or_else(|| crate::win32::toast::arg_count(text)).or_else(|| winrt::arg_count(text)).or_else(|| crate::win32::netlistmgr::arg_count(text)).or_else(|| crate::win32::devenum::arg_count(text)).or_else(|| crate::win32::quartz::arg_count(text)).or_else(|| crate::win32::streams::arg_count(text))?))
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
        if text.starts_with("DE_") {
            return Some(crate::win32::devenum::call(ctx, memory, text, args));
        }
        if crate::win32::quartz::arg_count(text).is_some() {
            return Some(crate::win32::quartz::call(ctx, memory, text, args));
        }
        if text.starts_with("WT_") {
            return Some(crate::win32::toast::call(ctx, memory, text, args));
        }
        if text.starts_with("RS_") {
            return Some(crate::win32::streams::call(ctx, memory, text, args));
        }
        // A Windows Runtime function by name (RoGetActivationFactory, ...)
        // is the core's: only the objects' methods are here.
        text.starts_with("WR_").then(|| winrt::call(ctx, memory, text, args))
    }

    fn reset_for_process(&self, shared: &mut crate::win32::SharedState) {
        shared.ext.reset::<StorageState>();
        shared.ext.reset::<crate::win32::netlistmgr::State>();
        shared.ext.reset::<crate::win32::devenum::State>();
        shared.ext.reset::<crate::win32::quartz::State>();
        shared.ext.reset::<crate::win32::toast::State>();
        shared.ext.reset::<crate::win32::streams::State>();
    }

    // What became of the process's toasts: their handlers called (#584).
    fn poll(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory) {
        crate::win32::toast::poll(ctx, memory);
    }
}
