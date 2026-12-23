//! A 64-bit program's strings, out pointers and VARIANTs above 4 GiB reach MSXML's DOM whole (#1689).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::Args;
use crate::win32::nt6::testing::{wide, High};
use crate::win32::nt6::typeinfo::{read_ptr, wide_at};

/// The program's heap above 4 GiB; the low half of its addresses is
/// nothing of OTW's (and must stay untouched).
const H: u64 = 0x2_F000_0000;
const OUT: u64 = H + 0x100;
const TEXT: u64 = H + 0x1000;
const NAME: u64 = H + 0x3000;
const VALUE: u64 = H + 0x3100;
const VARIANT: u64 = H + 0x4000;
const ARRAY: u64 = H + 0x5000;
const BYTES: u64 = H + 0x6000;
/// What a 64-bit call's stack slots past its arguments hold.
const JUNK: u64 = 0xDEAD_0000_0000_BEEF;

/// `name` called as a 64-bit program makes the call, `args` padded with
/// what the stack holds past them to the count the subsystem reads.
fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u32 {
    let mut all = args.to_vec();
    all.resize(arg_count(name).unwrap(), JUNK);
    let outcome = crate::win32::x64::call(ctx, m, "ole32.dll", &ImportName::ByName(name.into()), &Args::new(all, true), 0);
    outcome.unwrap_or_else(|| panic!("{name}: not handled")).value
}

/// A BSTR of the program's at `at`: its length, then its units.
fn put_bstr(m: &mut High, at: u64, text: &str) -> u64 {
    let units = wide(text);
    let _ = m.write_bytes_at(at - 4, &((units.len() as u32 - 2).to_le_bytes()));
    let _ = m.write_bytes_at(at, &units);
    at
}

/// A VARIANT of the program's at `at`: `vt` and an 8-byte value.
fn put_variant(m: &mut High, at: u64, vt: u16, value: u64) -> u64 {
    let _ = m.write_bytes_at(at, &[0; 16]);
    let _ = m.write_bytes_at(at, &vt.to_le_bytes());
    let _ = m.write_bytes_at(at + 8, &value.to_le_bytes());
    at
}

#[test]
fn a_64_bit_programs_strings_outs_and_variants_above_4_gib_are_used_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    assert_eq!(create(&ctx, &mut m, &msxml_guid(0x2933_BF81), 0x100), S_OK);
    let document = read_ptr(&mut m, 0x100);
    // loadXML(BSTR, &success): the text and the VARIANT_BOOL whole.
    let text = put_bstr(&mut m, TEXT, "<root><item name=\"a\"/></root>");
    assert_eq!(call(&ctx, &mut m, "XmlDoc_loadXML", &[document, text, OUT]), S_OK);
    assert_eq!(m.read_bytes_at(OUT, 2), Some(vec![0xFF, 0xFF]));
    let _ = m.write_bytes_at(OUT + 8, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, "XmlDoc_get_documentElement", &[document, OUT + 8]), S_OK);
    let root = read_ptr(&mut m, OUT + 8);
    assert!(root != 0 && root < 1 << 32, "the element, 8 bytes: {root:#x}");
    let path = put_bstr(&mut m, NAME, "item");
    assert_eq!(call(&ctx, &mut m, "XmlNode_selectSingleNode", &[root, path, OUT + 16]), S_OK);
    let item = read_ptr(&mut m, OUT + 16);
    // getAttribute(name, &VARIANT): the VARIANT written whole, its BSTR
    // an 8-byte pointer.
    let attribute = put_bstr(&mut m, NAME + 0x80, "name");
    assert_eq!(call(&ctx, &mut m, "XmlElem_getAttribute", &[item, attribute, VARIANT]), S_OK);
    assert_eq!(m.read_bytes_at(VARIANT, 2), Some(VT_BSTR.to_le_bytes().to_vec()));
    let value = read_ptr(&mut m, VARIANT + 8);
    assert_eq!(wide_at(&mut m, value), "a");
    // setAttribute(name, VARIANT): on x64 a pointer to the program's
    // VARIANT, its BSTR above 4 GiB.
    let new = put_bstr(&mut m, VALUE, "b");
    let variant = put_variant(&mut m, VARIANT + 0x20, VT_BSTR, new);
    assert_eq!(call(&ctx, &mut m, "XmlElem_setAttribute", &[item, attribute, variant]), S_OK);
    // createNode(VARIANT type, name, namespace, &node) and
    // insertBefore(child, VARIANT reference, &result): the arguments
    // after the VARIANT one for one.
    let kind = put_variant(&mut m, VARIANT + 0x40, VT_I4, 1);
    let made = put_bstr(&mut m, NAME + 0x100, "made");
    let _ = m.write_bytes_at(OUT + 24, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, "XmlDoc_createNode", &[document, kind, made, 0, OUT + 24]), S_OK);
    let element = read_ptr(&mut m, OUT + 24);
    assert!(element != 0 && element < 1 << 32, "{element:#x}");
    let empty = put_variant(&mut m, VARIANT + 0x60, 0, 0);
    assert_eq!(call(&ctx, &mut m, "XmlNode_insertBefore", &[root, element, empty, OUT + 32]), S_OK);
    assert_eq!(read_ptr(&mut m, OUT + 32) >> 32, 0, "the result, 8 bytes");
    let _ = m.write_bytes_at(OUT + 40, &[0xAA; 8]);
    assert_eq!(call(&ctx, &mut m, "XmlNode_get_xml", &[root, OUT + 40]), S_OK);
    let xml = read_ptr(&mut m, OUT + 40);
    assert_eq!(wide_at(&mut m, xml), "<root><item name=\"b\"/><made/></root>");
    // A list's length at a whole address.
    assert_eq!(call(&ctx, &mut m, "XmlNode_get_childNodes", &[root, OUT + 48]), S_OK);
    let children = read_ptr(&mut m, OUT + 48);
    assert_eq!(call(&ctx, &mut m, "XmlList_get_length", &[children, OUT + 56]), S_OK);
    assert_eq!(m.read_bytes_at(OUT + 56, 4), Some(2u32.to_le_bytes().to_vec()));
    // load(VARIANT holding a SAFEARRAY of bytes, &success): the array's
    // 64-bit layout (its data pointer at +16, its count at +24), whole.
    let bytes = b"<other/>";
    let _ = m.write_bytes_at(BYTES, bytes);
    let _ = m.write_bytes_at(ARRAY + 16, &BYTES.to_le_bytes());
    let _ = m.write_bytes_at(ARRAY + 24, &(bytes.len() as u32).to_le_bytes());
    let source = put_variant(&mut m, VARIANT + 0x80, VT_ARRAY | VT_UI1, ARRAY);
    let _ = m.write_bytes_at(OUT + 64, &[0; 2]);
    assert_eq!(call(&ctx, &mut m, "XmlDoc_load", &[document, source, OUT + 64]), S_OK);
    assert_eq!(m.read_bytes_at(OUT + 64, 2), Some(vec![0xFF, 0xFF]));
    assert_eq!(call(&ctx, &mut m, "XmlNode_get_xml", &[document, OUT + 40]), S_OK);
    let xml = read_ptr(&mut m, OUT + 40);
    assert_eq!(wide_at(&mut m, xml), "<other/>\r\n");
    assert_eq!(m.read_bytes(H as u32, 0x7000), Some(vec![0; 0x7000]), "nothing at the low halves");
}

/// A 32-bit program's VARIANT by value is four stack slots: an
/// attribute's put_value takes all five (`this` and the VARIANT), as
/// stdcall pops them, and reads its string from the third.
#[test]
fn a_32_bit_programs_attribute_value_is_a_variant_of_four_slots() {
    use crate::win32::nt6::testing::Sparse;
    assert_eq!(arg_count("XmlAttr_put_value"), Some(5));
    assert_eq!(arg_count("XmlDoc_put_onreadystatechange"), Some(5));
    let (ctx, mut m) = (ApiContext::default(), Sparse::new(4));
    assert_eq!(create(&ctx, &mut m, &msxml_guid(0x2933_BF81), 0x100), S_OK);
    let document = m.read_u32(0x100).unwrap();
    let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
    m.write_bytes(0x1000, &wide("<root a=\"1\"/>")).unwrap();
    assert_eq!(call(&mut m, "XmlDoc_loadXML", &[document, 0x1000, 0x200]), S_OK);
    assert_eq!(call(&mut m, "XmlDoc_get_documentElement", &[document, 0x200]), S_OK);
    let root = m.read_u32(0x200).unwrap();
    m.write_bytes(0x1100, &wide("a")).unwrap();
    assert_eq!(call(&mut m, "XmlElem_getAttributeNode", &[root, 0x1100, 0x200]), S_OK);
    let attribute = m.read_u32(0x200).unwrap();
    m.write_bytes(0x1200, &wide("2")).unwrap();
    assert_eq!(call(&mut m, "XmlAttr_put_value", &[attribute, u32::from(VT_BSTR), 0, 0x1200, 0]), S_OK);
    assert_eq!(call(&mut m, "XmlNode_get_xml", &[root, 0x200]), S_OK);
    let xml = m.read_u32(0x200).unwrap();
    assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, xml), "<root a=\"2\"/>");
}
