//! BuildCommDCB's texts against what Windows made of them
//! (`testdata/kern2260-windows.txt`, `conf2255`'s lines, #2260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, put, Sparse};
use crate::win32::ntdll_more::testing::{answer, both};
use crate::win32::{ApiContext, GuestMemory};

const K32: &str = "KERNEL32.dll";
const WINDOWS: &str = include_str!("../testdata/kern2260-windows.txt");
const TEXT: u32 = 0x1000;
const DCB: u32 = 0x2000;
const TIMEOUTS: u32 = 0x3000;

/// A DCB as the probe sets it up: baud 1, 1 bit, parity and stop 9.
fn dcb(m: &mut Sparse, flags: u32) {
    m.write_bytes(DCB, &[0xFF; 28]).unwrap();
    m.write_u32(DCB, 28).unwrap();
    m.write_u32(DCB + 4, 1).unwrap();
    m.write_u32(DCB + 8, flags).unwrap();
    m.write_bytes(DCB + 18, &[1, 9, 9]).unwrap();
}

fn build(ctx: &ApiContext, m: &mut Sparse, name: &str, text: &str, more: &[u32]) -> String {
    put(m, TEXT, text, name.ends_with('W'));
    ctx.shared.borrow_mut().last_error = 0xBEEF;
    let mut args = vec![TEXT, DCB];
    args.extend(more);
    let value = api(ctx, m, K32, name, &args);
    let bytes = m.read_bytes(DCB + 18, 3).unwrap();
    format!("{value} error {} baud {} size {} parity {} stop {}", ctx.shared.borrow().last_error, m.read_u32(DCB + 4).unwrap(), bytes[0], bytes[1], bytes[2])
}

#[test]
fn every_text_gives_windows_settings() {
    let lines: Vec<&str> = WINDOWS.lines().filter_map(|line| line.strip_prefix("comm [")).collect();
    assert!(lines.len() > 30);
    for (ctx, mut m, _) in both() {
        for line in &lines {
            let (text, wanted) = line.split_once("]: ").unwrap();
            // (Once with no flag set before, and once with all.)
            dcb(&mut m, u32::MAX);
            build(&ctx, &mut m, "BuildCommDCBA", text, &[]);
            let ones = m.read_u32(DCB + 8).unwrap();
            dcb(&mut m, 0);
            let got = build(&ctx, &mut m, "BuildCommDCBA", text, &[]);
            let got = format!("{got} flags {:08X} ones {ones:08X} xon FF", m.read_u32(DCB + 8).unwrap());
            assert!(wanted.starts_with(&got), "[{text}]\n{got}\n{wanted}");
            assert_eq!(m.read_u32(DCB), Some(28), "DCBlength is the program's");
        }
    }
}

#[test]
fn the_first_probes_texts_too_and_the_timeouts() {
    let texts = [
        "baud=9600 parity=N data=8 stop=1", "COM1:9600,n,8,1", "bogus", "baud=1200 parity=E data=7 stop=2 xon=on odsr=on octs=on dtr=hs rts=tg idsr=on",
        "96,o,7,1.5", "baud=115200", "", "COM1: baud=300", "9600,n,8,1,x", "9600,n,8,1,p", "baud=19200 parity=M stop=1.5", "data=9",
    ];
    for (ctx, mut m, windows) in both() {
        for (index, text) in texts.iter().enumerate() {
            dcb(&mut m, 0);
            let got = build(&ctx, &mut m, "BuildCommDCBA", text, &[]);
            let wanted = answer(windows, &format!("k32 BuildCommDCBA {index}"));
            assert_eq!(format!("{got} flags {:08X} xon 0 xoff 0", m.read_u32(DCB + 8).unwrap()), wanted, "{text}");
        }
        for (index, text) in ["baud=1200 to=on", "baud=1200 to=off", "baud=1200"].iter().enumerate() {
            dcb(&mut m, 0);
            m.write_bytes(TIMEOUTS, &[0x11; 20]).unwrap();
            let got = build(&ctx, &mut m, "BuildCommDCBAndTimeoutsA", text, &[TIMEOUTS]);
            let shown: Vec<String> = (0..5).map(|i| format!("{:X}", m.read_u32(TIMEOUTS + 4 * i).unwrap())).collect();
            let got = format!("{} timeouts {}", got.split(" size").next().unwrap(), shown.join(" "));
            assert_eq!(got, answer(windows, &format!("k32 BuildCommDCBAndTimeoutsA {index}")));
        }
        dcb(&mut m, 0);
        let got = build(&ctx, &mut m, "BuildCommDCBW", "baud=2400 parity=O data=5 stop=1", &[]);
        assert_eq!(format!("{got} length 0"), answer(windows, "k32 BuildCommDCBW"));
        assert!(build(&ctx, &mut m, "BuildCommDCBAndTimeoutsW", "baud=2400 to=x", &[TIMEOUTS]).starts_with("0 error 87"));
    }
}
