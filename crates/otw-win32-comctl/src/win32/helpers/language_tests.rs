//! `scripts/windows-oracle/muilang2911.c` (#2911) replayed: every line kept
//! from Windows is what the same calls give here, in both widths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::{helpers, nt6::testing::Sparse, ApiContext};

const MEASURED: &str = include_str!("../testdata/muilang2911-windows.txt");

/// A call through a program's import; the last error stays the 0xBEEF set
/// before it.
fn call(ctx: &ApiContext, x64: bool, name: &str, args: &[u64]) -> u64 {
    let mut memory = Sparse::new(if x64 { 8 } else { 4 });
    ctx.shared.borrow_mut().last_error = 0xBEEF;
    let name = ImportName::ByName(name.into());
    assert_eq!(helpers::count("COMCTL32.dll", &name), Some(args.len()));
    let outcome = helpers::call(ctx, &mut memory, "comctl32.dll", &name, args).unwrap();
    assert_eq!((outcome.arg_count, ctx.shared.borrow().last_error), (args.len(), 0xBEEF));
    outcome.value.into()
}

#[test]
fn the_controls_language_is_the_processs_and_is_kept_as_it_was_named() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut steps = 0;
        for line in MEASURED.lines().filter(|line| !line.starts_with('#')) {
            let (what, got) = line.split_once(": get ").expect("a line");
            let expected = u64::from_str_radix(got.strip_suffix(" err BEEF").unwrap(), 16).unwrap();
            // (`init XXXX err BEEF`; anything else only asks.)
            if let Some(language) = what.strip_prefix("init ") {
                let language = u64::from_str_radix(language.strip_suffix(" err BEEF").unwrap(), 16).unwrap();
                call(&ctx, x64, "InitMUILanguage", &[language]);
            }
            assert_eq!(call(&ctx, x64, "GetMUILanguage", &[]), expected, "x64 {x64}: {line}");
            steps += 1;
        }
        assert_eq!(steps, 13);
        // A new program in the process's place has named none.
        call(&ctx, x64, "InitMUILanguage", &[0x0407]);
        helpers::reset_for_process(&mut ctx.shared.borrow_mut());
        assert_eq!(call(&ctx, x64, "GetMUILanguage", &[]), 0);
    }
}
