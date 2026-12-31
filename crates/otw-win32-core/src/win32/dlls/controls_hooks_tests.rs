//! Unit tests for controls, menu, and uxtheme hooks on `dlls::Dll` and `MenuHooks` (#2821).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::dlls::{Dll, MenuHooks, NoMenuHooks};
use crate::win32::{ApiContext, GuestWindow, SharedState};

#[test]
fn unregistered_menu_hooks_return_safe_empty_defaults() {
    let hooks = NoMenuHooks;
    let mut shared = SharedState::default();
    let ctx = ApiContext::default();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    let win = GuestWindow::default();
    assert_eq!(hooks.load_menu(&ctx, &mut mem, 0, 0), 0);
    assert!(hooks.bar_lines(&shared, &[]).is_empty());
    assert_eq!(hooks.bar_item_rects(&shared, &win), (Vec::new(), 0));
    assert!(!hooks.keeps_capture(&ctx, 1));
    assert_eq!(hooks.item_from_point(&shared, 0, 0, 0, 0), -1);
    hooks.sync_bar_rows(&mut shared, 0);
}

#[test]
fn default_dll_claims_no_controls_or_uxtheme_hooks() {
    struct Empty;
    impl Dll for Empty {
        fn name(&self) -> &'static str { "empty" }
    }
    let empty = Empty;
    let ctx = ApiContext::default();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    assert_eq!(empty.uxtheme_arg_count("OpenThemeData"), None);
    assert!(empty.uxtheme_call(&ctx, &mut mem, "OpenThemeData", &[0, 0]).is_none());
    assert_eq!(empty.uxtheme_ordinal_name("uxtheme.dll", 135), None);
    assert_eq!(empty.uxtheme_ordinal_arg_count("#135 SetPreferredAppMode"), None);
    assert!(empty.uxtheme_ordinal_call(&ctx, "#135 SetPreferredAppMode", &[1]).is_none());
    assert_eq!(empty.named_ordinal("uxtheme.dll", 47), None);
    assert_eq!(empty.user_arg_count("CreateMenu"), None);
    assert!(empty.user_call(&ctx, &mut mem, "CreateMenu", &[], 0, 0).is_none());
    assert_eq!(empty.message_box(&ctx, &mut mem, 0, &[], &[], 0, true), None);
    assert!(!empty.mdi_more_windows(&ctx, &mut mem, 0, 0));
}

#[test]
fn unregistered_message_box_defaults_to_idok() {
    let ctx = ApiContext::default();
    let mut mem = crate::win32::nt6::testing::Sparse::new(4);
    assert_eq!(
        crate::win32::dlls::registry::message_box_wide(&ctx, &mut mem, 0, &[b'O' as u16, b'K' as u16], &[], 0, true),
        1
    );
    assert_eq!(crate::win32::dlls::registry::message_box_ansi(&ctx, &mut mem, 0, b"OK", b"", 0), 1);
    assert_eq!(crate::win32::dlls::registry::message_box_text(&ctx, &mut mem, 0, "OK", "", 0), 1);
}
