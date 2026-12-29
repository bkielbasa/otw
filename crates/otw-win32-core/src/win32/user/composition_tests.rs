//! SetWindowCompositionAttribute (#2911) against what Windows answered to
//! scripts/windows-oracle/start2911.c, for 32- and 64-bit callers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::screen_tests::process_with_window;
use super::*;
use crate::win32::nt6::testing::Sparse;

const MEASURED: &str = include_str!("testdata/start2911-wca-windows.txt");
const CLASS: &str = "OTW_Start2911";
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const DATA: u32 = 0x6000;
const VALUE: u32 = 0x6100;

fn make(ctx: &ApiContext, m: &mut Sparse, style: u32, parent: u32) -> u32 {
    let params = CreateParams { class: CLASS.into(), style, parent, width: 50, height: 50, ..CreateParams::default() };
    create_window(ctx, m, params)
}

fn user(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    dispatch(ctx, m, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

#[test]
fn each_attribute_and_window_answers_as_on_windows() {
    for x64 in [false, true] {
        let (ctx, top) = process_with_window(CLASS, WS_OVERLAPPEDWINDOW, 0, "top");
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        let child = make(&ctx, &mut m, WS_CHILD, top);
        let message = make(&ctx, &mut m, 0, HWND_MESSAGE);
        let gone = make(&ctx, &mut m, WS_OVERLAPPEDWINDOW, 0);
        user(&ctx, &mut m, "DestroyWindow", &[gone]);
        let mut calls = 0;
        for line in MEASURED.lines().filter(|line| !line.starts_with('#')) {
            calls += 1;
            let (call, answer) = line.split_once(": ").unwrap();
            let words: Vec<&str> = call.split(' ').collect();
            let window = match words[1] {
                "child" => child,
                "message" => message,
                "gone" => gone,
                "none" => 0,
                "desktop" => DESKTOP_HWND,
                _ => top,
            };
            // `dark WHAT: HRESULT value`: DwmGetWindowAttribute's.
            if words[0] == "dark" {
                m.write_u32(VALUE, 0x55).unwrap();
                let hr = crate::win32::modern::dispatch(&ctx, &mut m, "DwmGetWindowAttribute", &[window, 20, VALUE, 4]).unwrap().value;
                assert_eq!(format!("{hr:08X} {:X}", m.read_u32(VALUE).unwrap()), answer, "x64 {x64}: {line}");
                continue;
            }
            // `wca WHAT ATTRIBUTE size N: returned err E`.
            let data = if words[1] == "nostruct" { 0 } else { DATA };
            if data != 0 {
                let value = match words[1] {
                    "zero" | "off" => 0,
                    "two" => 2,
                    _ => 1,
                };
                m.write_u32(VALUE, value).unwrap();
                let pointer = if x64 { 8 } else { 4 };
                m.write_u32(DATA, words[2].parse().unwrap()).unwrap();
                m.write_ptr(DATA + pointer, if words[1] == "nodata" { 0 } else { VALUE.into() }).unwrap();
                m.write_ptr(DATA + 2 * pointer, words[4].parse().unwrap()).unwrap();
            }
            ctx.shared.borrow_mut().last_error = 48879;
            let returned = user(&ctx, &mut m, "SetWindowCompositionAttribute", &[window, data]);
            assert_eq!(format!("{returned} err {}", ctx.shared.borrow().last_error), answer, "x64 {x64}: {line}");
        }
        assert_eq!(calls, 57);
    }
}
