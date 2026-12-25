//! Round 20 of #2028: an HPROPSHEETPAGE or HIMAGELIST above 4 GiB is none
//! of OTW's, whose pages and lists are below. A call given one leaves the
//! page or list at its low half (the decoy) alone.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::{nt6::testing::High, ApiOutcome};

type Dispatch = fn(&ApiContext, &mut dyn GuestMemory, &str, &[u32]) -> Option<ApiOutcome>;

/// A call as a 64-bit program makes it: the cut arguments, the whole ones
/// beside them.
fn call(ctx: &ApiContext, m: &mut High, dispatch: Dispatch, name: &str, args: &[u64]) -> u32 {
    let cut: Vec<u32> = args.iter().map(|&a| a as u32).collect();
    crate::win32::x64::with_whole(ctx, args, || dispatch(ctx, m, name, &cut).unwrap().value)
}

/// `value` as the low half of a pointer above 4 GiB.
fn above(value: u32) -> u64 {
    0x8_0000_0000 | u64::from(value)
}

#[test]
fn a_property_sheet_page_above_4_gib_frees_nothing_of_otws() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let comctl32: Dispatch = crate::win32::comctl32::dispatch;
    let page = ctx.shared.borrow_mut().heap.alloc(64).unwrap();
    assert_eq!(call(&ctx, &mut m, comctl32, "DestroyPropertySheetPage", &[above(page)]), 0, "a page above 4 GiB");
    assert!(ctx.shared.borrow().heap.size_of(page).is_some(), "the page at its low half kept");
    assert_eq!(call(&ctx, &mut m, comctl32, "DestroyPropertySheetPage", &[u64::from(page)]), 1);
    assert!(ctx.shared.borrow().heap.size_of(page).is_none(), "OTW's page destroyed");
}

#[test]
fn an_image_list_above_4_gib_is_none_of_otws() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let commctrl: Dispatch = crate::win32::commctrl::dispatch;
    let list = call(&ctx, &mut m, commctrl, "ImageList_Create", &[16, 16, 0x20, 1, 1]);
    assert_ne!(list, 0);
    assert_eq!(call(&ctx, &mut m, commctrl, "ImageList_SetImageCount", &[u64::from(list), 2]), 1);
    // Each answers as for a list it does not know (0).
    for (name, args) in [
        ("ImageList_GetImageCount", vec![above(list)]),
        ("ImageList_SetImageCount", vec![above(list), 5]),
        ("ImageList_Remove", vec![above(list), u64::from(u32::MAX)]),
        ("ImageList_Duplicate", vec![above(list)]),
        ("ImageList_Destroy", vec![above(list)]),
    ] {
        let mut unknown = args.clone();
        unknown[0] = 0;
        let expected = call(&ctx, &mut m, commctrl, name, &unknown);
        assert_eq!(call(&ctx, &mut m, commctrl, name, &args), expected, "{name} of a list above 4 GiB");
        assert_eq!(call(&ctx, &mut m, commctrl, "ImageList_GetImageCount", &[u64::from(list)]), 2, "{name}: the list at its low half kept");
    }
    assert_eq!(call(&ctx, &mut m, commctrl, "ImageList_Destroy", &[u64::from(list)]), 1);
}
