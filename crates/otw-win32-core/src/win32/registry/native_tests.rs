use super::*;

#[test]
fn a_keys_native_name_is_under_registry() {
    let path = |text: &str| split(text);
    assert_eq!(native_name(&path("HKEY_USERS\\S-1-5-21-1-2-3-1001\\Software\\otw1955")), "\\REGISTRY\\USER\\S-1-5-21-1-2-3-1001\\Software\\otw1955");
    assert_eq!(native_name(&path("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes")), "\\REGISTRY\\MACHINE\\SOFTWARE\\Classes");
    assert_eq!(native_name(&path("HKEY_LOCAL_MACHINE")), "\\REGISTRY\\MACHINE");
}

#[test]
fn strings_are_kept_in_utf16_and_other_data_as_it_is() {
    assert_eq!(native_data(REG_SZ, b"ab\0"), [b'a', 0, b'b', 0, 0, 0]);
    assert_eq!(native_data(REG_DWORD, &[1, 2, 3, 4]), [1, 2, 3, 4]);
    assert_eq!(native_data(3, &[]), Vec::<u8>::new());
}

#[test]
fn a_predefined_key_is_no_handle() {
    let ctx = ApiContext::default();
    assert_eq!(open_key(&ctx, 0x8000_0001, false), Err(STATUS_INVALID_HANDLE));
    assert_eq!(open_key(&ctx, 0x1234, false), Err(STATUS_INVALID_HANDLE));
}
