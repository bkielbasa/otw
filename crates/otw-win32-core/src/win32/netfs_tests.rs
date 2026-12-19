//! UNC paths as the file functions take them apart (the redirector's
//! own tests, against a server, are `otw-win32-net`'s `smb::tests`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn a_unc_path_splits_at_its_share() {
    let split = |p: &str| split_unc(p).map(|(s, r)| (s, r));
    assert_eq!(split("\\\\srv\\data"), Some(("\\\\srv\\data".into(), String::new())));
    assert_eq!(split("\\\\srv\\data\\"), Some(("\\\\srv\\data".into(), String::new())));
    assert_eq!(split("//srv/data/a/b.txt"), Some(("\\\\srv\\data".into(), "a\\b.txt".into())));
    assert_eq!(split("\\\\?\\UNC\\srv\\data\\a"), Some(("\\\\srv\\data".into(), "a".into())));
    // `..` stops at the share (measured: GetFullPathName of
    // `..\..\..\x.txt` from a share's folder is at the share's root).
    assert_eq!(split("\\\\srv\\data\\a\\..\\..\\..\\x.txt"), Some(("\\\\srv\\data".into(), "x.txt".into())));
    for none in ["\\\\srv", "\\\\srv\\", "\\\\.\\pipe\\x", "\\\\?\\C:\\x", "C:\\x", "\\x"] {
        assert_eq!(split(none), None, "{none}");
    }
    assert_eq!(join("\\\\srv\\data", ""), "\\\\srv\\data");
    assert_eq!(join("\\\\srv\\data", "a\\b"), "\\\\srv\\data\\a\\b");
}

#[test]
fn a_path_against_a_unc_current_directory_stays_on_its_share() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().current_dir = b"\\\\srv\\data\\sub".to_vec();
    assert_eq!(crate::win32::crt::absolute(&ctx, b"x.txt"), b"\\\\srv\\data\\sub\\x.txt");
    assert_eq!(crate::win32::crt::absolute(&ctx, b"\\x.txt"), b"\\\\srv\\data\\x.txt");
    assert_eq!(crate::win32::crt::absolute(&ctx, b"\\\\other\\s\\y"), b"\\\\other\\s\\y");
    assert_eq!(crate::win32::crt::absolute(&ctx, b"D:\\y"), b"D:\\y");
}

#[test]
fn with_no_redirector_no_path_is_remote() {
    use_for_tests(None);
    let ctx = ApiContext::default();
    assert_eq!(remote_path(&ctx, b"\\\\srv\\data\\x"), None);
    assert!(!mapped(b'Z'));
    assert_eq!(mapped_letters(), 0);
}
