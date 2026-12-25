//! A list view as the three-way comparison of #2222 found Windows' (and
//! OTW's differed): `scripts/windows-oracle/lv2222.c`, Windows' lines
//! kept from its x64 builds (version 5 without a manifest, version 6
//! with one); see `notes/lv2222.md`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const V5: &str = include_str!("../../testdata/lv2222-windows.txt");
const V6: &str = include_str!("../../testdata/lv2222v6-windows.txt");

/// Windows' lines after the first `step` line of `section`, as far as the
/// next step (a line indented by two).
pub(super) fn after<'a>(oracle: &'a str, section: &str, step: &str) -> Vec<&'a str> {
    oracle
        .lines()
        .skip_while(|line| *line != section)
        .skip_while(|line| *line != step)
        .skip(1)
        .take_while(|line| line.starts_with("    "))
        .collect()
}

/// The notifications of those lines: "notify list CODE ...".
fn told<'a>(lines: &[&'a str]) -> Vec<&'a str> {
    lines.iter().filter_map(|line| line.strip_prefix("    notify list ")).collect()
}

/// "focus list": NM_SETFOCUS; "destroy list" (the list had the focus):
/// NM_KILLFOCUS first (then LVN_DELETEALLITEMS), in both versions.
#[test]
fn a_list_tells_its_parent_of_the_focus_as_on_windows() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        assert_eq!(told(&after(oracle, "report:", "  focus list")), ["NM_SETFOCUS"]);
        assert_eq!(told(&after(oracle, "report:", "  destroy list")).first(), Some(&"NM_KILLFOCUS"));
        for ptr_size in [4, 8] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            ctx.shared.borrow_mut().uxtheme.themed = v6;
            program.seen.clear();
            user::set_focus(&ctx, &mut program, list);
            assert_eq!(program.take(), vec![Seen(-7, 0, 0, None)], "{ptr_size} {v6}: NM_SETFOCUS");
            user::set_focus(&ctx, &mut program, list);
            assert_eq!(program.take(), vec![], "{ptr_size} {v6}: the focus it has");
            user::destroy_window(&ctx, &mut program, list);
            assert!(program.seen.iter().any(|s| s.0 == -8), "{ptr_size} {v6}: NM_KILLFOCUS: {:?}", program.seen);
        }
    }
}
