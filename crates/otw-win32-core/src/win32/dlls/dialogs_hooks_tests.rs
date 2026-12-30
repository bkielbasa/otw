//! Unit tests for the dialogs & built-in programs hooks on `dlls::Dll` (#2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::dlls::Dll;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

struct DummyDialogs(core::sync::atomic::AtomicUsize);

impl Dll for DummyDialogs {
    fn name(&self) -> &'static str {
        "dummy-dialogs"
    }

    fn apps_arg_count(&self, name: &str) -> Option<usize> {
        (name == "OTW_NotepadTest").then_some(1)
    }

    fn apps_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        (name == "OTW_NotepadTest").then(|| ApiOutcome::new(args[0] + 7, 1))
    }

    fn comdlg_arg_count(&self, name: &str) -> Option<usize> {
        (name == "CommDlgExtendedError").then_some(0)
    }

    fn comdlg_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, name: &ImportName, _args: &[u32]) -> Option<ApiOutcome> {
        (name.as_str() == Some("CommDlgExtendedError")).then(|| ApiOutcome::new(0x3002, 0))
    }

    fn xp_dialog_arg_count(&self, name: &str) -> Option<usize> {
        (name == "ChooseFontW").then_some(1)
    }

    fn xp_dialog_call(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
        (name == "ChooseFontW").then(|| ApiOutcome::new(args[0], 1))
    }

    fn def_dlg_message(&self, _ctx: &ApiContext, _memory: &mut dyn GuestMemory, dialog: u32, msg: u32, _wparam: u32, _lparam: u32) -> Option<u32> {
        (dialog == 0x1234 && msg == 0x0005).then_some(99)
    }

    fn install_drive(&self, root: &std::path::Path) {
        self.0.fetch_add(root.as_os_str().len(), core::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn default_dll_claims_no_dialog_or_app_hooks() {
    struct Empty;
    impl Dll for Empty {
        fn name(&self) -> &'static str { "empty" }
    }
    let empty = Empty;
    let ctx = ApiContext::default();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    assert_eq!(empty.apps_arg_count("OTW_NotepadMain"), None);
    assert!(empty.apps_call(&ctx, &mut mem, "OTW_NotepadMain", &[0]).is_none());
    assert_eq!(empty.comdlg_arg_count("GetOpenFileNameA"), None);
    assert!(empty.comdlg_call(&ctx, &mut mem, &ImportName::named("GetOpenFileNameA"), &[0]).is_none());
    assert_eq!(empty.xp_dialog_arg_count("GetOpenFileNameW"), None);
    assert!(empty.xp_dialog_call(&ctx, &mut mem, "GetOpenFileNameW", &[0]).is_none());
    assert_eq!(empty.def_dlg_message(&ctx, &mut mem, 1, 5, 0, 0), None);
    empty.install_drive(std::path::Path::new("/tmp/otw-drive"));
}

#[test]
fn custom_dll_serves_dialog_and_app_hooks() {
    let d = DummyDialogs(core::sync::atomic::AtomicUsize::new(0));
    let ctx = ApiContext::default();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    assert_eq!(d.apps_arg_count("OTW_NotepadTest"), Some(1));
    assert_eq!(d.apps_call(&ctx, &mut mem, "OTW_NotepadTest", &[35]).unwrap().value, 42);
    assert_eq!(d.comdlg_arg_count("CommDlgExtendedError"), Some(0));
    assert_eq!(d.comdlg_call(&ctx, &mut mem, &ImportName::named("CommDlgExtendedError"), &[]).unwrap().value, 0x3002);
    assert_eq!(d.xp_dialog_arg_count("ChooseFontW"), Some(1));
    assert_eq!(d.xp_dialog_call(&ctx, &mut mem, "ChooseFontW", &[12]).unwrap().value, 12);
    assert_eq!(d.def_dlg_message(&ctx, &mut mem, 0x1234, 0x0005, 0, 0), Some(99));
    d.install_drive(std::path::Path::new("/tmp/otw-drive"));
    assert_eq!(d.0.load(core::sync::atomic::Ordering::SeqCst), "/tmp/otw-drive".len());
}
