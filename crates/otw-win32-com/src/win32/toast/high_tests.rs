//! Toast notifications and their XML DOM in a 64-bit program whose
//! strings, IIDs and outs are above 4 GiB (#2028): each out written at its
//! whole address (the first at the heap's start, whose low half 0 was
//! NULL), the program's own HSTRING reference read whole, and nothing
//! written in the low 64 KiB.
//!
//! An HSTRING's header (OTW's and a reference's alike, as WinRT's
//! WindowsCreateStringReference lays it out in a 64-bit process): flags
//! at 0, the length in UTF-16 units at 4, the text's pointer at 16.
//! A DateTime and an EventRegistrationToken are 8 bytes; a boolean 1.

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

fn x64() -> (ApiContext, High) {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().needs_nt = true;
    let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
    ctx.builtin = std::rc::Rc::new(procs);
    (ctx, High::new())
}

fn method(ctx: &ApiContext, m: &mut High, this: u64, name: &str, args: &[u64]) -> u64 {
    let face = ctx.shared.borrow().ext.get::<State>().objects[&(this as u32)].1;
    let all: Vec<u64> = core::iter::once(this).chain(args.iter().copied()).collect();
    call(ctx, m, &format!("{}{name}", prefix(face)), &all).unwrap().wide.unwrap()
}

fn factory(ctx: &ApiContext, m: &mut High, class: &str, iid: &str) -> u64 {
    let _ = m.write_bytes(STAGE, &guid_bytes(iid));
    assert_eq!(activation_factory(ctx, m, class, STAGE, STAGE + 16), S_OK, "{class}");
    m.read_ptr(STAGE + 16).unwrap()
}

/// `this`'s interface `iid`, the IID and the out above 4 GiB.
fn qi(ctx: &ApiContext, m: &mut High, this: u64, iid: &str) -> u64 {
    let (wanted, out) = (HEAP + 0xF000, HEAP + 0xF100);
    m.write_bytes_at(wanted, &guid_bytes(iid)).unwrap();
    m.write_u64_at(out, u64::MAX).unwrap();
    assert_eq!(method(ctx, m, this, "QueryInterface", &[wanted, out]), S_OK, "{iid}");
    m.read_u64_at(out).unwrap()
}

/// The program's own HSTRING reference of `text` at `at`.
fn reference(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    m.write_u32_at(at, 1).unwrap();
    m.write_u32_at(at + 4, units.len() as u32).unwrap();
    m.write_u64_at(at + 16, at + 0x40).unwrap();
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    m.write_bytes_at(at + 0x40, &bytes).unwrap();
    at
}

/// A pointer out at `at`, first set to a value no answer writes.
fn out(m: &mut High, at: u64) -> u64 {
    m.write_u64_at(at, u64::MAX).unwrap();
    at
}

fn text_at(m: &mut High, out: u64) -> String {
    let string = m.read_u64_at(out).unwrap();
    crate::win32::nt::hstring_text(m, string)
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn a_toast_notifier_and_schedule_answer_into_outs_above_4_gib() {
    let (ctx, mut m) = x64();
    let manager = factory(&ctx, &mut m, MANAGER, iid(Face::Statics));
    let id = reference(&mut m, HEAP + 0x1_0000, "OTW.Test.2028");
    let o = out(&mut m, HEAP);
    assert_eq!(method(&ctx, &mut m, manager, "CreateToastNotifierWithId", &[id, o]), S_OK);
    let notifier = m.read_u64_at(HEAP).unwrap();
    assert!(notifier != 0 && notifier < 1 << 32, "{notifier:#x}");
    let o = out(&mut m, HEAP + 8);
    assert_eq!(method(&ctx, &mut m, manager, "GetTemplateContent", &[1, o]), S_OK);
    let doc = m.read_u64_at(HEAP + 8).unwrap();
    let o = out(&mut m, HEAP + 0x10);
    assert_eq!(method(&ctx, &mut m, manager, "get_History", &[o]), S_OK);
    assert_ne!(m.read_u64_at(HEAP + 0x10), Some(u64::MAX));
    let o = out(&mut m, HEAP + 0x18);
    assert_eq!(method(&ctx, &mut m, notifier, "get_Setting", &[o]), NOT_FOUND);
    assert_eq!(m.read_u64_at(HEAP + 0x18), Some(0xFFFF_FFFF_0000_0000), "a 4-byte setting");
    // A toast of the template, its content, tag and popup.
    let toasts = factory(&ctx, &mut m, NOTIFICATION, iid(Face::NotificationFactory));
    let o = out(&mut m, HEAP + 0x20);
    assert_eq!(method(&ctx, &mut m, toasts, "CreateToastNotification", &[doc, o]), S_OK);
    let toast = m.read_u64_at(HEAP + 0x20).unwrap();
    let o = out(&mut m, HEAP + 0x28);
    assert_eq!(method(&ctx, &mut m, toast, "get_Content", &[o]), S_OK);
    assert_ne!(m.read_u64_at(HEAP + 0x28), Some(u64::MAX));
    let tag = reference(&mut m, HEAP + 0x2_0000, "tag2028");
    assert_eq!(method(&ctx, &mut m, toast, "put_Tag", &[tag]), S_OK);
    let o = out(&mut m, HEAP + 0x30);
    assert_eq!(method(&ctx, &mut m, toast, "get_Tag", &[o]), S_OK);
    assert_eq!(text_at(&mut m, HEAP + 0x30), "tag2028");
    let o = out(&mut m, HEAP + 0x38);
    assert_eq!(method(&ctx, &mut m, toast, "get_SuppressPopup", &[o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x38), Some(0xFFFF_FFFF_FFFF_FF00), "a 1-byte boolean");
    let o = out(&mut m, HEAP + 0x40);
    assert_eq!(method(&ctx, &mut m, toast, "get_ExpirationTime", &[o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x40), Some(0));
    // A handler: the token's 8 bytes.
    let handler = HEAP + 0x3_0000;
    m.write_u64_at(handler, handler + 0x100).unwrap();
    let o = out(&mut m, HEAP + 0x48);
    assert_eq!(method(&ctx, &mut m, toast, "add_Dismissed", &[handler, o]), S_OK);
    assert!(m.read_u64_at(HEAP + 0x48).unwrap() < 1 << 32);
    // A scheduled toast (due far ahead), its time and id, and the list.
    let when = i64::MAX / 2;
    let scheduled_factory = factory(&ctx, &mut m, SCHEDULED, iid(Face::ScheduledFactory));
    let o = out(&mut m, HEAP + 0x50);
    assert_eq!(method(&ctx, &mut m, scheduled_factory, "CreateScheduledToastNotification", &[doc, when as u64, o]), S_OK);
    let scheduled = m.read_u64_at(HEAP + 0x50).unwrap();
    let o = out(&mut m, HEAP + 0x58);
    assert_eq!(method(&ctx, &mut m, scheduled, "get_DeliveryTime", &[o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x58), Some(when as u64));
    let scheduled_id = reference(&mut m, HEAP + 0x4_0000, "s2028");
    assert_eq!(method(&ctx, &mut m, scheduled, "put_Id", &[scheduled_id]), S_OK);
    let o = out(&mut m, HEAP + 0x60);
    assert_eq!(method(&ctx, &mut m, scheduled, "get_Id", &[o]), S_OK);
    assert_eq!(text_at(&mut m, HEAP + 0x60), "s2028");
    let o = out(&mut m, HEAP + 0x68);
    assert_eq!(method(&ctx, &mut m, scheduled, "get_MaximumSnoozeCount", &[o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x68), Some(0xFFFF_FFFF_0000_0000));
    assert_eq!(method(&ctx, &mut m, notifier, "AddToSchedule", &[scheduled]), S_OK);
    let o = out(&mut m, HEAP + 0x70);
    assert_eq!(method(&ctx, &mut m, notifier, "GetScheduledToastNotifications", &[o]), S_OK);
    let list = m.read_u64_at(HEAP + 0x70).unwrap();
    let o = out(&mut m, HEAP + 0x78);
    assert_eq!(method(&ctx, &mut m, list, "get_Size", &[o]), S_OK);
    assert_eq!(m.read_u32_at(HEAP + 0x78), Some(1));
    let o = out(&mut m, HEAP + 0x80);
    assert_eq!(method(&ctx, &mut m, list, "GetAt", &[0, o]), S_OK);
    let item = m.read_u64_at(HEAP + 0x80).unwrap();
    assert!(item != 0 && item < 1 << 32);
    let (index, found) = (out(&mut m, HEAP + 0x88), out(&mut m, HEAP + 0x90));
    assert_eq!(method(&ctx, &mut m, list, "IndexOf", &[scheduled, index, found]), S_OK);
    assert_eq!((m.read_u32_at(index), m.read_bytes_at(found, 1)), (Some(0), Some(vec![1])));
    let (array, taken) = (out(&mut m, HEAP + 0x98), out(&mut m, HEAP + 0xA0));
    assert_eq!(method(&ctx, &mut m, list, "GetMany", &[0, 4, array, taken]), S_OK);
    assert_eq!((m.read_u64_at(array), m.read_u32_at(taken)), (Some(item), Some(1)));
    low_half_untouched(&m);
}

#[test]
fn a_toasts_document_answers_into_outs_above_4_gib() {
    let (ctx, mut m) = x64();
    let docs = factory(&ctx, &mut m, XML_DOCUMENT, "00000035-0000-0000-c000-000000000046");
    let o = out(&mut m, HEAP);
    assert_eq!(method(&ctx, &mut m, docs, "ActivateInstance", &[o]), S_OK);
    let instance = m.read_u64_at(HEAP).unwrap();
    let io = qi(&ctx, &mut m, instance, iid(Face::DocumentIO));
    let xml = reference(&mut m, HEAP + 0x1_0000, "<toast><visual><binding template=\"ToastGeneric\"><text a=\"1\">One</text><text>Two</text></binding></visual></toast>");
    assert_eq!(method(&ctx, &mut m, io, "LoadXml", &[xml]), S_OK);
    let doc = qi(&ctx, &mut m, instance, iid(Face::Document));
    let tag = reference(&mut m, HEAP + 0x2_0000, "text");
    let o = out(&mut m, HEAP + 8);
    assert_eq!(method(&ctx, &mut m, doc, "GetElementsByTagName", &[tag, o]), S_OK);
    let texts = m.read_u64_at(HEAP + 8).unwrap();
    let o = out(&mut m, HEAP + 0x10);
    assert_eq!(method(&ctx, &mut m, texts, "get_Length", &[o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x10), Some(0xFFFF_FFFF_0000_0002));
    let o = out(&mut m, HEAP + 0x18);
    assert_eq!(method(&ctx, &mut m, texts, "Item", &[0, o]), S_OK);
    let first = m.read_u64_at(HEAP + 0x18).unwrap();
    assert!(first != 0 && first < 1 << 32, "{first:#x}");
    let (array, taken) = (out(&mut m, HEAP + 0x20), out(&mut m, HEAP + 0x30));
    let _ = out(&mut m, HEAP + 0x28);
    assert_eq!(method(&ctx, &mut m, texts, "GetMany", &[0, 2, array, taken]), S_OK);
    assert_eq!(m.read_u32_at(taken), Some(2));
    assert!(m.read_u64_at(HEAP + 0x28).unwrap() < 1 << 32);
    // The node's name, type, children and text.
    let o = out(&mut m, HEAP + 0x38);
    assert_eq!(method(&ctx, &mut m, first, "get_NodeName", &[o]), S_OK);
    assert_eq!(text_at(&mut m, HEAP + 0x38), "text");
    let o = out(&mut m, HEAP + 0x40);
    assert_eq!(method(&ctx, &mut m, first, "get_NodeType", &[o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x40), Some(0xFFFF_FFFF_0000_0001), "NodeType_ElementNode, 4 bytes");
    let o = out(&mut m, HEAP + 0x48);
    assert_eq!(method(&ctx, &mut m, first, "HasChildNodes", &[o]), S_OK);
    assert_eq!(m.read_u64_at(HEAP + 0x48), Some(0xFFFF_FFFF_FFFF_FF01));
    let serializer = qi(&ctx, &mut m, first, iid(Face::Serializer));
    let o = out(&mut m, HEAP + 0x50);
    assert_eq!(method(&ctx, &mut m, serializer, "get_InnerText", &[o]), S_OK);
    assert_eq!(text_at(&mut m, HEAP + 0x50), "One");
    let element = qi(&ctx, &mut m, first, iid(Face::Element));
    let name = reference(&mut m, HEAP + 0x3_0000, "a");
    let o = out(&mut m, HEAP + 0x58);
    assert_eq!(method(&ctx, &mut m, element, "GetAttribute", &[name, o]), S_OK);
    assert_eq!(text_at(&mut m, HEAP + 0x58), "1");
    // Walking the list with an iterator.
    let iterable = qi(&ctx, &mut m, texts, iid(Face::Iterable));
    let o = out(&mut m, HEAP + 0x60);
    assert_eq!(method(&ctx, &mut m, iterable, "First", &[o]), S_OK);
    let iterator = m.read_u64_at(HEAP + 0x60).unwrap();
    let o = out(&mut m, HEAP + 0x68);
    assert_eq!(method(&ctx, &mut m, iterator, "get_HasCurrent", &[o]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x68, 2), Some(vec![1, 0xFF]));
    let o = out(&mut m, HEAP + 0x70);
    assert_eq!(method(&ctx, &mut m, iterator, "get_Current", &[o]), S_OK);
    assert!(m.read_u64_at(HEAP + 0x70).unwrap() < 1 << 32);
    let o = out(&mut m, HEAP + 0x78);
    assert_eq!(method(&ctx, &mut m, iterator, "MoveNext", &[o]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x78, 1), Some(vec![1]));
    low_half_untouched(&m);
}
