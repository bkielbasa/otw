#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

/// DirectShow's categories: video input, audio input, audio renderers.
const VIDEO_INPUT: &str = "860BB310-5D01-11D0-BD3B-00A0C911CE86";
const AUDIO_INPUT: &str = "33D9A762-90C8-11D0-BD43-00A0C911CE86";
const AUDIO_RENDERER: &str = "E0F158E1-CB04-11D0-BD4E-00A0C911CE86";
const ICLASS_FACTORY: &str = "00000001-0000-0000-C000-000000000046";

fn process(ptr_size: u32) -> (ApiContext, Sparse) {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
    ctx.builtin = std::rc::Rc::new(procs);
    (ctx, Sparse::new(ptr_size))
}

fn guid_at(m: &mut Sparse, at: u32, text: &str) -> u64 {
    let _ = m.write_bytes(at, &guid_bytes(text));
    u64::from(at)
}

fn method(ctx: &ApiContext, m: &mut Sparse, object: u32, name: &str, args: &[u64]) -> u64 {
    let all: Vec<u64> = core::iter::once(u64::from(object)).chain(args.iter().copied()).collect();
    call(ctx, m, &entry_name(name), &all).unwrap().wide.unwrap()
}

fn ptr_at(m: &mut Sparse, at: u32) -> u64 {
    crate::win32::nt6::typeinfo::read_ptr(m, u64::from(at))
}

fn created(ctx: &ApiContext, m: &mut Sparse) -> u32 {
    assert_eq!(create(ctx, m, &guid_bytes(ICREATE_DEV_ENUM), 0x9000), 0);
    ptr_at(m, 0x9000) as u32
}

#[test]
fn the_class_is_the_system_device_enumerator() {
    let mut clsid = [0u8; 16];
    clsid.copy_from_slice(&guid_bytes("62be5d10-60eb-11d0-bd3b-00a0c911ce86"));
    assert!(is_class(&clsid));
    assert!(!is_class(&guid_bytes(ICREATE_DEV_ENUM)));
}

#[test]
fn every_category_is_empty_s_false_and_a_null_enumerator() {
    // Windows with no camera (loop1966 dshow, both runners): the video
    // input category S_FALSE, the enumerator NULL; so are a category no
    // one registered and GUID_NULL.
    for ptr_size in [4, 8] {
        let (ctx, mut m) = process(ptr_size);
        let object = created(&ctx, &mut m);
        assert_ne!(object, 0);
        for category in [VIDEO_INPUT, AUDIO_INPUT, AUDIO_RENDERER, "1966ABCD-1971-4D2E-9A01-020304050607", "00000000-0000-0000-0000-000000000000"] {
            let at = guid_at(&mut m, 0x9100, category);
            let _ = m.write_ptr(0x9200, 0xDEAD_BEEF);
            assert_eq!(method(&ctx, &mut m, object, "CreateClassEnumerator", &[at, 0x9200, 0]), S_FALSE, "{category} ({ptr_size})");
            assert_eq!(ptr_at(&mut m, 0x9200), 0, "{category}: the enumerator NULL");
        }
    }
}

#[test]
fn a_null_out_pointer_is_e_pointer() {
    let (ctx, mut m) = process(8);
    let object = created(&ctx, &mut m);
    let at = guid_at(&mut m, 0x9100, VIDEO_INPUT);
    assert_eq!(method(&ctx, &mut m, object, "CreateClassEnumerator", &[at, 0, 0]), E_POINTER);
}

#[test]
fn it_answers_icreatedevenum_and_iunknown_only() {
    for ptr_size in [4, 8] {
        let (ctx, mut m) = process(ptr_size);
        let object = created(&ctx, &mut m);
        for (iid, ok) in [(IUNKNOWN, true), (ICREATE_DEV_ENUM, true), (ICLASS_FACTORY, false), ("00020400-0000-0000-C000-000000000046", false)] {
            let at = guid_at(&mut m, 0x9100, iid);
            let _ = m.write_ptr(0x9200, 0xDEAD_BEEF);
            let hr = method(&ctx, &mut m, object, "QueryInterface", &[at, 0x9200]);
            if ok {
                assert_eq!((hr, ptr_at(&mut m, 0x9200)), (S_OK, u64::from(object)), "{iid}");
            } else {
                assert_eq!((hr, ptr_at(&mut m, 0x9200)), (E_NOINTERFACE, 0), "{iid}");
            }
        }
        // CoCreateInstance for another interface: E_NOINTERFACE, NULL.
        let _ = m.write_ptr(0x9300, 0xDEAD_BEEF);
        assert_eq!(create(&ctx, &mut m, &guid_bytes(ICLASS_FACTORY), 0x9300), E_NOINTERFACE as u32);
        assert_eq!(ptr_at(&mut m, 0x9300), 0);
    }
}

#[test]
fn the_vtable_holds_the_four_methods_at_the_pointer_size() {
    for ptr_size in [4u32, 8] {
        let (ctx, mut m) = process(ptr_size);
        let object = created(&ctx, &mut m);
        let table = ptr_at(&mut m, object) as u32;
        for (i, (name, _)) in METHODS.iter().enumerate() {
            assert_eq!(ptr_at(&mut m, table + ptr_size * i as u32), u64::from(ctx.builtin_proc(&entry_name(name))), "{name}");
        }
        assert_eq!(arg_count32(&entry_name("CreateClassEnumerator")), Some(4));
    }
}

#[test]
fn references_count_up_and_down() {
    let (ctx, mut m) = process(8);
    let object = created(&ctx, &mut m);
    assert_eq!(method(&ctx, &mut m, object, "AddRef", &[]), 2);
    assert_eq!(method(&ctx, &mut m, object, "Release", &[]), 1);
    assert_eq!(method(&ctx, &mut m, object, "Release", &[]), 0);
}

/// Windows' answers on a machine without a camera or a microphone
/// (`testdata/loop1966-dshow-windows.txt`, Server 2025 before VB-CABLE),
/// line for line: the interfaces, and each category Windows found empty.
/// (Its audio renderers, "Default DirectSound Device" and the like, and
/// GUID_NULL's list are not OTW's: none here.)
#[test]
fn windows_answers_replayed() {
    let text = include_str!("testdata/loop1966-dshow-windows.txt");
    let (ctx, mut m) = process(8);
    let object = created(&ctx, &mut m);
    let category = |name: &str| match name {
        "video-input" => Some(VIDEO_INPUT),
        "audio-input" => Some(AUDIO_INPUT),
        "nobody" => Some("1966ABCD-1971-4D2E-9A01-020304050607"),
        _ => None,
    };
    let interface = |name: &str| match name {
        "IUnknown" => IUNKNOWN,
        "ICreateDevEnum" => ICREATE_DEV_ENUM,
        "IClassFactory" => ICLASS_FACTORY,
        "IDispatch" => "00020400-0000-0000-C000-000000000046",
        _ => "00000102-0000-0000-C000-000000000046",
    };
    let hex = |text: &str| u64::from_str_radix(text.trim_start_matches("hr=").trim_start_matches("0x"), 16).unwrap();
    let mut replayed = 0;
    for line in text.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words.as_slice() {
            ["dshow", "create", hr, "object=yes"] => assert_eq!(hex(hr), 0),
            ["dshow", "qi", name, hr, out] => {
                let at = guid_at(&mut m, 0x9100, interface(name));
                let _ = m.write_ptr(0x9200, 0xDEAD_BEEF);
                assert_eq!(method(&ctx, &mut m, object, "QueryInterface", &[at, 0x9200]), hex(hr), "{line}");
                assert_eq!(ptr_at(&mut m, 0x9200) == 0, *out == "out=NULL", "{line}");
                replayed += 1;
            }
            ["dshow", name, flags, hr, "out=NULL"] => {
                let Some(category) = category(name) else { panic!("{line}") };
                let flags: u64 = flags.trim_start_matches("flags=").parse().unwrap();
                let at = guid_at(&mut m, 0x9100, category);
                let _ = m.write_ptr(0x9200, 0xDEAD_BEEF);
                assert_eq!(method(&ctx, &mut m, object, "CreateClassEnumerator", &[at, 0x9200, flags]), hex(hr), "{line}");
                assert_eq!(ptr_at(&mut m, 0x9200), 0, "{line}");
                replayed += 1;
            }
            ["dshow", "video-input", "null-out", hr] => {
                let at = guid_at(&mut m, 0x9100, VIDEO_INPUT);
                assert_eq!(method(&ctx, &mut m, object, "CreateClassEnumerator", &[at, 0, 0]), hex(hr), "{line}");
                replayed += 1;
            }
            ["dshow", "second-object", "another"] => {
                let second = created(&ctx, &mut m);
                assert_ne!(second, object, "{line}");
            }
            _ => {}
        }
    }
    assert_eq!(replayed, 10);
}
