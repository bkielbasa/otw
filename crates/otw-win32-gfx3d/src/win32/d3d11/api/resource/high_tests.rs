//! What every device child answers takes a 64-bit program's pointers
//! whole (#2028): the methods cut their whole arguments (`p(N)`), so the
//! IID and the out of GetDevice and GetParent, a resource's DXGI side's
//! outs, a description's out, a class's name and an instance's outs above
//! 4 GiB were read and written at their low halves. Each method is called
//! as the program calls it, every pointer at 0x8_0000_0000 and up; an
//! object's out and a SIZE_T are 8 bytes; nothing is written in the low
//! 64 KiB.
//!
//! The SDK's layouts relied on: D3D11_BUFFER_DESC six UINTs;
//! D3D11_CLASS_INSTANCE_DESC eight UINTs and BOOLs; GetInstanceName's
//! and GetTypeName's length a SIZE_T.

use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;
/// Below 4 GiB, for what is not this file's (the buffer's description).
const LOW: u64 = 0x5000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn invoke(ctx: &ApiContext, m: &mut High, kind: Kind, this: u32, method: &str, args: &[u64]) -> u64 {
    let mut all = vec![u64::from(this)];
    all.extend(args);
    let outcome = super::super::call(ctx, m, &format!("{}{method}", com::prefix(kind)), &all).unwrap();
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// An object written 8 bytes at `at`.
fn object_at(m: &mut High, at: u64) -> u32 {
    let va = m.read_u64_at(at).unwrap();
    assert!(va != 0 && va < 1 << 32, "an object, written whole at {at:#x}: {va:#x}");
    va as u32
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A device and a 16-byte buffer it made.
fn buffer() -> (ApiContext, High, u32, u32) {
    let (ctx, mut m) = x64();
    let (device, _) = super::super::create_device(&ctx, &mut m, 0);
    m.write_bytes_at(LOW, &words(&[16, 0, 1, 0, 0, 0])).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::Device, device, "CreateBuffer", &[LOW, 0, LOW + 0x100]), S_OK);
    let buffer = m.read_u64_at(LOW + 0x100).unwrap() as u32;
    (ctx, m, device, buffer)
}

#[test]
fn a_childs_device_type_and_description_are_written_whole() {
    let (ctx, mut m, device, buffer) = buffer();
    m.write_bytes_at(HEAP, &[0xEE; 0x40]).unwrap();
    invoke(&ctx, &mut m, Kind::Buffer, buffer, "GetDevice", &[HEAP]);
    assert_eq!(object_at(&mut m, HEAP), device);
    invoke(&ctx, &mut m, Kind::Buffer, buffer, "GetType", &[HEAP + 8]);
    assert_eq!(m.read_u32_at(HEAP + 8), Some(1));
    invoke(&ctx, &mut m, Kind::Buffer, buffer, "GetDesc", &[HEAP + 0x10]);
    assert_eq!(m.read_bytes_at(HEAP + 0x10, 24).unwrap(), words(&[16, 0, 1, 0, 0, 0]));
    // A view's resource.
    assert_eq!(invoke(&ctx, &mut m, Kind::Device, device, "CreateShaderResourceView", &[buffer.into(), 0, LOW + 0x108]), S_OK);
    let view = m.read_u64_at(LOW + 0x108).unwrap() as u32;
    m.write_bytes_at(HEAP + 0x100, &[0xEE; 8]).unwrap();
    invoke(&ctx, &mut m, Kind::ShaderResourceView, view, "GetResource", &[HEAP + 0x100]);
    assert_eq!(object_at(&mut m, HEAP + 0x100), buffer);
    low_half_untouched(&m);
}

#[test]
fn a_resources_dxgi_side_and_keyed_mutex_answer_into_outs_above_4_gib() {
    let (ctx, mut m, device, buffer) = buffer();
    let side = new_object(&ctx, &mut m, Object::DxgiResource { resource: buffer });
    // The device through the IID at the heap's start.
    m.write_bytes_at(HEAP, &com::guid_bytes(com::IUNKNOWN)).unwrap();
    m.write_bytes_at(HEAP + 0x100, &[0xEE; 0x40]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiResource, side, "GetDevice", &[HEAP, HEAP + 0x100]), S_OK);
    assert_eq!(object_at(&mut m, HEAP + 0x100), device);
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiResource, side, "GetSharedHandle", &[HEAP + 0x108]), S_OK);
    assert_eq!(object_at(&mut m, HEAP + 0x108), buffer);
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiResource, side, "GetUsage", &[HEAP + 0x110]), S_OK);
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiResource, side, "GetEvictionPriority", &[HEAP + 0x114]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x110, 8).unwrap(), words(&[0x30, 0x5000_0000]));
    assert_eq!(invoke(&ctx, &mut m, Kind::DxgiResource, side, "CreateSharedHandle", &[0, 0, 0, HEAP + 0x118]), S_OK);
    let handle = m.read_u64_at(HEAP + 0x118).unwrap();
    assert!(handle != 0 && handle < 1 << 32, "a handle, 8 bytes: {handle:#x}");
    // The keyed mutex's device.
    let mutex = new_object(&ctx, &mut m, Object::KeyedMutex { resource: buffer });
    assert_eq!(invoke(&ctx, &mut m, Kind::KeyedMutex, mutex, "GetParent", &[HEAP, HEAP + 0x120]), S_OK);
    assert_eq!(object_at(&mut m, HEAP + 0x120), device);
    low_half_untouched(&m);
}

#[test]
fn class_instances_take_their_names_and_answer_into_outs_above_4_gib() {
    let (ctx, mut m, device, _) = buffer();
    assert_eq!(invoke(&ctx, &mut m, Kind::Device, device, "CreateClassLinkage", &[LOW + 0x200]), S_OK);
    let linkage = m.read_u64_at(LOW + 0x200).unwrap() as u32;
    // A class type's name at the heap's start, its data, the out up there.
    m.write_bytes_at(HEAP, b"Light\0").unwrap();
    m.write_bytes_at(HEAP + 0x100, &[0xEE; 8]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::ClassLinkage, linkage, "CreateClassInstance", &[HEAP, 1, 2, 3, 4, HEAP + 0x100]), S_OK);
    let instance = object_at(&mut m, HEAP + 0x100);
    assert!(matches!(object(&ctx, instance), Some(Object::ClassInstance(i)) if i.type_name == "Light" && i.data == [1, 2, 3, 4]));
    // No such instance in the linkage's shaders: refused, 0 in 8 bytes.
    m.write_bytes_at(HEAP + 0x108, &[0xEE; 8]).unwrap();
    assert_eq!(invoke(&ctx, &mut m, Kind::ClassLinkage, linkage, "GetClassInstance", &[HEAP, 0, HEAP + 0x108]), E_INVALIDARG);
    assert_eq!(m.read_u64_at(HEAP + 0x108), Some(0));
    // D3D11_CLASS_INSTANCE_DESC.
    invoke(&ctx, &mut m, Kind::ClassInstance, instance, "GetDesc", &[HEAP + 0x200]);
    assert_eq!(m.read_bytes_at(HEAP + 0x200, 32).unwrap(), words(&[0, 0, 0, 1, 2, 3, 4, 1]));
    // The type's name: the length needed (a SIZE_T, 8 bytes), then the name.
    m.write_bytes_at(HEAP + 0x300, &[0xEE; 8]).unwrap();
    invoke(&ctx, &mut m, Kind::ClassInstance, instance, "GetTypeName", &[0, HEAP + 0x300]);
    assert_eq!(m.read_u64_at(HEAP + 0x300), Some(6));
    invoke(&ctx, &mut m, Kind::ClassInstance, instance, "GetTypeName", &[HEAP + 0x400, HEAP + 0x300]);
    assert_eq!(m.read_bytes_at(HEAP + 0x400, 6).unwrap(), b"Light\0");
    m.write_bytes_at(HEAP + 0x500, &[0xEE; 8]).unwrap();
    invoke(&ctx, &mut m, Kind::ClassInstance, instance, "GetClassLinkage", &[HEAP + 0x500]);
    assert_eq!(object_at(&mut m, HEAP + 0x500), linkage);
    low_half_untouched(&m);
}
