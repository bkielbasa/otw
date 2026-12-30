//! UISettings and KeyCredentialManager in a 64-bit program whose IIDs,
//! outs and completion handler are above 4 GiB (#2028): each out written
//! at its whole address, one at a multiple of 4 GiB not taken for NULL,
//! the handler's methods read from its whole vtable, and nothing written
//! in the low 64 KiB.
//!
//! Sizes (Windows.UI.ViewManagement, Windows.Foundation): a Color is 4
//! bytes (A, R, G, B), a double and an EventRegistrationToken 8, the
//! enums and UINT32s 4, a boolean 1; an IUnknown vtable's AddRef is its
//! second entry, an IAsyncOperationCompletedHandler's Invoke its fourth.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;
/// Where an activation factory's IID and out are staged below 4 GiB
/// (`registry::activation_factory` does that for the program).
const STAGE: u32 = 0x7000_0000;
const ADD_REF: u64 = 0x6000_0010;
const INVOKE: u64 = 0x6000_0030;

fn x64() -> (ApiContext, High) {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().needs_nt = true;
    let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
    ctx.builtin = std::rc::Rc::new(procs);
    (ctx, High::new())
}

/// `method` of interface pointer `this` (a 64-bit caller: the interface
/// in the name only tells a 32-bit one's argument count).
fn method(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    call(ctx, m, &format!("WR_X_{name}"), args).unwrap().wide.unwrap()
}

fn factory(ctx: &ApiContext, m: &mut High, class: &str, iid: &str) -> u64 {
    let _ = m.write_bytes(STAGE, &guid_bytes(iid));
    assert_eq!(activation_factory(ctx, m, class, STAGE, STAGE + 16), S_OK, "{class}");
    m.read_ptr(STAGE + 16).unwrap()
}

fn out(m: &mut High, at: u64) -> u64 {
    m.write_u64_at(at, u64::MAX).unwrap();
    at
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn uisettings_answers_into_outs_above_4_gib() {
    let (ctx, mut m) = x64();
    let factory = factory(&ctx, &mut m, UI_SETTINGS, iid(Kind::Factory));
    let o = out(&mut m, HEAP);
    assert_eq!(method(&ctx, &mut m, "ActivateInstance", &[factory, o]), S_OK);
    let settings = m.read_u64_at(HEAP).unwrap();
    assert!(settings != 0 && settings < 1 << 32, "{settings:#x}");
    // QueryInterface with the IID and the out above 4 GiB.
    let (wanted, o) = (HEAP + 0x1000, out(&mut m, HEAP + 8));
    m.write_bytes_at(wanted, &guid_bytes(iid(Kind::Settings3))).unwrap();
    assert_eq!(method(&ctx, &mut m, "QueryInterface", &[settings, wanted, o]), S_OK);
    let settings3 = m.read_u64_at(HEAP + 8).unwrap();
    assert!(settings3 != 0 && settings3 < 1 << 32);
    let (count, iids) = (out(&mut m, HEAP + 0x10), out(&mut m, HEAP + 0x18));
    assert_eq!(method(&ctx, &mut m, "GetIids", &[settings, count, iids]), S_OK);
    assert_eq!((m.read_u64_at(count), m.read_u64_at(iids)), (Some(0xFFFF_FFFF_0000_0000), Some(0)));
    let o = out(&mut m, HEAP + 0x20);
    assert_eq!(method(&ctx, &mut m, "GetTrustLevel", &[settings, o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x20), Some(0xFFFF_FFFF_0000_0000));
    // A Color: 4 bytes.
    let o = out(&mut m, HEAP + 0x28);
    assert_eq!(method(&ctx, &mut m, "GetColorValue", &[settings3, 5, o]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x28, 5), Some(vec![0xFF, 0x00, 0x78, 0xD7, 0xFF]));
    let o = out(&mut m, HEAP + 0x30);
    assert_eq!(method(&ctx, &mut m, "UIElementColor", &[settings, 0, o]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x30, 5), Some(vec![0xFF, 0, 0, 0, 0xFF]));
    let o = out(&mut m, HEAP + 0x38);
    assert_eq!(method(&ctx, &mut m, "TextScaleFactor", &[settings, o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x38), Some(1.0f64.to_bits()));
    let o = out(&mut m, HEAP + 0x40);
    assert_eq!(method(&ctx, &mut m, "AddColorValuesChanged", &[settings, HEAP + 0x2000, o]), S_OK);
    assert!(m.read_u64_at(HEAP + 0x40).unwrap() < 1 << 32, "an 8-byte token");
    for (i, (name, value)) in [("CaretBlinkRate", 530u32), ("DoubleClickTime", 500), ("MouseHoverTime", 400), ("CaretWidth", 1), ("HandPreference", 1)].into_iter().enumerate() {
        let o = out(&mut m, HEAP + 0x100 + 8 * i as u64);
        assert_eq!(method(&ctx, &mut m, name, &[settings, o]), S_OK);
        assert_eq!(m.read_u64_at(o), Some(0xFFFF_FFFF_0000_0000 | u64::from(value)), "{name}");
    }
    // A size: two floats.
    let o = out(&mut m, HEAP + 0x200);
    assert_eq!(method(&ctx, &mut m, "ScrollBarSize", &[settings, o]), S_OK);
    assert_eq!(m.read_u64_at(o), Some(0));
    low_half_untouched(&m);
}

/// #2961: a WinRT boolean is one byte, and the program's bytes after it
/// stay (fx2961.c, runs 52653372114 and 52654162190: `01cdcdcd...` with
/// animations on, `00cdcdcd...` off). (A 32-bit program's:
/// `a_32_bit_program_activates_uisettings_with_32_bit_objects`.)
#[test]
fn uisettings_booleans_are_one_byte() {
    use crate::win32::access;
    let (ctx, mut m) = x64();
    let factory = factory(&ctx, &mut m, UI_SETTINGS, iid(Kind::Factory));
    let o = out(&mut m, HEAP + 0x40);
    assert_eq!(method(&ctx, &mut m, "ActivateInstance", &[factory, o]), S_OK);
    let settings = m.read_u64_at(o).unwrap();
    let before = access::current();
    for on in [true, false] {
        access::set(access::Settings { animation: on, ..before });
        for (name, value) in [("AnimationsEnabled", u8::from(on)), ("CaretBrowsingEnabled", 0)] {
            let want = Some(vec![value, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD, 0xCD]);
            m.write_bytes_at(HEAP, &[0xCD; 8]).unwrap();
            assert_eq!(method(&ctx, &mut m, name, &[settings, HEAP]), S_OK);
            assert_eq!(m.read_bytes_at(HEAP, 8), want, "{name} {on}");
        }
    }
    access::set(before);
}

#[test]
fn a_key_credential_operation_answers_and_calls_back_above_4_gib() {
    let (ctx, mut m) = x64();
    let statics = factory(&ctx, &mut m, KEY_CREDENTIAL_MANAGER, keycred::STATICS_IID);
    // The operation's out at the heap's start: its low half 0 was taken
    // for NULL (E_POINTER).
    let o = out(&mut m, HEAP);
    assert_eq!(method(&ctx, &mut m, "IsSupportedAsync", &[statics, o]), S_OK);
    let op = m.read_u64_at(HEAP).unwrap();
    assert!(op != 0 && op < 1 << 32, "{op:#x}");
    // The program's completion handler and its vtable above 4 GiB.
    let handler = HEAP + 0x1_0000;
    let vtable = handler + 0x100;
    m.write_u64_at(handler, vtable).unwrap();
    for (i, f) in [0x6000_0000, ADD_REF, 0x6000_0020, INVOKE].into_iter().enumerate() {
        m.write_u64_at(vtable + 8 * i as u64, f).unwrap();
    }
    assert_eq!(method(&ctx, &mut m, "put_Completed", &[op, handler]), S_OK);
    let calls = m.take_calls();
    assert!(calls.iter().any(|c| c.0 == ADD_REF && c.1 == [handler]), "AddRef: {calls:x?}");
    assert!(calls.iter().any(|c| c.0 == INVOKE && c.1[0] == handler && c.1[1] == op), "Invoke: {calls:x?}");
    let o = out(&mut m, HEAP + 8);
    assert_eq!(method(&ctx, &mut m, "get_Completed", &[op, o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 8), Some(handler));
    // The result, a boolean, at a 4 GiB multiple too.
    let result = 0x9_0000_0000;
    m.write_u64_at(result, u64::MAX).unwrap();
    assert_eq!(method(&ctx, &mut m, "GetResults", &[op, result]), S_OK);
    assert_eq!(m.read_u64_at(result), Some(0xFFFF_FFFF_FFFF_FF00), "false, 1 byte");
    let o = out(&mut m, HEAP + 0x10);
    assert_eq!(method(&ctx, &mut m, "OpenAsync", &[statics, HEAP + 0x2_0000, o]), 0x8000_4001, "E_NOTIMPL");
    assert_eq!(m.read_u64_at(HEAP + 0x10), Some(0));
    low_half_untouched(&m);
}
