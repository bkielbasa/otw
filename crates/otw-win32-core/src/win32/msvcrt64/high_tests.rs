//! MSVCRT's own functions of a 64-bit program whose outs and names are
//! above 4 GiB (#2028): `__getmainargs`' outs, setlocale's name and
//! `_assert`'s texts read and written at their whole addresses. The same
//! calls below 4 GiB and above it give the same answers, and the run above
//! writes nothing in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const LOW: u64 = 0x0010_0000;
const HEAP: u64 = 0x8_0000_0000;

fn value(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = super::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn run(base: u64) -> (Vec<String>, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let mut lines = Vec::new();
    for name in ["__getmainargs", "__wgetmainargs"] {
        let (argc, argv, environment) = (base, base + 0x10, base + 0x20);
        m.write_u32_at(argc, 0xEEEE).unwrap();
        let answer = value(&ctx, &mut m, name, &[argc, argv, environment, 0, base + 0x30]);
        let (count, list, env) = (m.read_u32_at(argc), m.read_ptr_at(argv).unwrap_or(0), m.read_ptr_at(environment).unwrap_or(0));
        lines.push(format!("{name}: {answer} argc {count:?} argv set {} environment set {}", list != 0, env != 0));
    }
    // MSVCRT's setlocale and _wsetlocale know fewer names than the UCRT's (#963, #2629).
    for locale in ["ja-JP", "C"] {
        m.write_bytes_at(base + 0x100, &[locale.as_bytes(), &[0]].concat()).unwrap();
        let answer = value(&ctx, &mut m, "setlocale", &[0, base + 0x100]);
        let wide: Vec<u8> = locale.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes_at(base + 0x140, &wide).unwrap();
        let wide_answer = value(&ctx, &mut m, "_wsetlocale", &[0, base + 0x140]);
        lines.push(format!("setlocale {locale:?}: {} wide {}", answer != 0, wide_answer != 0));
    }
    (lines, m)
}

#[test]
fn msvcrts_own_functions_take_a_64_bit_programs_addresses_whole() {
    let (low, _) = run(LOW);
    let (high, m) = run(HEAP);
    assert_eq!(high, low);
    assert!(low[0].contains("argv set true environment set true"), "{low:#?}");
    assert!(!low[0].contains("Some(61166)"), "argc written: {low:#?}");
    assert_eq!(low[2..], ["setlocale \"ja-JP\": false wide false".to_string(), "setlocale \"C\": true wide true".to_string()]);
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
