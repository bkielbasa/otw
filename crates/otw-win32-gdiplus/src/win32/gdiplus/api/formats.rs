//! String formats.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── String formats ───────────────────────────────────────────────────────

fn edit_format(ctx: &ApiContext, h: u32, change: impl FnOnce(&mut StringFormat)) -> u32 {
    edit(ctx, h, |o| match o {
        Object::Format(f) => {
            change(f);
            Some(OK)
        }
        _ => None,
    })
}

pub(super) fn formats(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &Args) -> Option<u32> {
    let h = a.u(0);
    Some(match name {
        // (flags, language, &format)
        "GdipCreateStringFormat" => {
            let handle = add(ctx, Object::Format(StringFormat { flags: a.u(0), language: a.u(1), ..StringFormat::default() }));
            write_handle(memory, a.p(2), handle)
        }
        "GdipStringFormatGetGenericDefault" | "GdipStringFormatGetGenericTypographic" => {
            let handle = generic_format(ctx, usize::from(name.ends_with("Typographic")));
            write_handle(memory, a.p(0), handle)
        }
        "GdipCloneStringFormat" => match get(ctx, h) {
            Some(Object::Format(f)) => {
                let handle = add(ctx, Object::Format(f));
                write_handle(memory, a.p(1), handle)
            }
            _ => INVALID_PARAMETER,
        },
        "GdipDeleteStringFormat" => {
            if ctx.shared.borrow().ext.get::<super::super::State>().generic.contains(&h) {
                return Some(OK);
            }
            status(matches!(remove(ctx, h), Some(Object::Format(_))))
        }
        "GdipSetStringFormatFlags" | "GdipSetStringFormatAlign" | "GdipSetStringFormatLineAlign" | "GdipSetStringFormatTrimming"
        | "GdipSetStringFormatHotkeyPrefix" => {
            let v = a.u(1);
            if (name.ends_with("Align") && v > 2) || (name.ends_with("Trimming") && v > 5) {
                return Some(INVALID_PARAMETER);
            }
            edit_format(ctx, h, |f| match name {
                "GdipSetStringFormatFlags" => f.flags = v,
                "GdipSetStringFormatAlign" => f.align = v,
                "GdipSetStringFormatLineAlign" => f.line_align = v,
                "GdipSetStringFormatTrimming" => f.trimming = v,
                _ => f.hotkey = v,
            })
        }
        "GdipGetStringFormatFlags" | "GdipGetStringFormatAlign" | "GdipGetStringFormatLineAlign" | "GdipGetStringFormatTrimming"
        | "GdipGetStringFormatHotkeyPrefix" | "GdipGetStringFormatTabStopCount" | "GdipGetStringFormatMeasurableCharacterRangeCount" => {
            match get(ctx, h) {
                Some(Object::Format(f)) => {
                    write_u32(
                        memory,
                        a.p(1),
                        match name {
                            "GdipGetStringFormatFlags" => f.flags,
                            "GdipGetStringFormatAlign" => f.align,
                            "GdipGetStringFormatLineAlign" => f.line_align,
                            "GdipGetStringFormatTrimming" => f.trimming,
                            "GdipGetStringFormatHotkeyPrefix" => f.hotkey,
                            "GdipGetStringFormatTabStopCount" => f.tabs.len() as u32,
                            _ => f.ranges.len() as u32,
                        },
                    );
                    OK
                }
                _ => INVALID_PARAMETER,
            }
        }
        // (format, first offset, count, stops)
        "GdipSetStringFormatTabStops" => {
            let stops = read_floats(memory, a.p(3), a.u(2));
            let first = a.f(1);
            edit_format(ctx, h, |f| {
                f.tab_first = first;
                f.tabs = stops;
            })
        }
        // (format, count, &first offset, stops)
        "GdipGetStringFormatTabStops" => match get(ctx, h) {
            Some(Object::Format(f)) => {
                write_f32(memory, a.p(2), f.tab_first);
                for (i, s) in f.tabs.iter().take(a.u(1) as usize).enumerate() {
                    write_f32(memory, a.p(3) + 4 * i as u64, *s);
                }
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (format, language, substitute)
        "GdipSetStringFormatDigitSubstitution" => edit_format(ctx, h, |f| f.digits = a.u(2)),
        "GdipGetStringFormatDigitSubstitution" => match get(ctx, h) {
            Some(Object::Format(f)) => {
                write_u32(memory, a.p(1), f.language);
                write_u32(memory, a.p(2), f.digits);
                OK
            }
            _ => INVALID_PARAMETER,
        },
        // (format, count, CharacterRange*: first, length)
        "GdipSetStringFormatMeasurableCharacterRanges" => {
            if a.u(1) > 32 {
                return Some(9); // ValueOverflow
            }
            let values = read_u32s(memory, a.p(2), a.u(1) * 2);
            let ranges = values.chunks_exact(2).map(|c| (c[0] as i32, c[1] as i32)).collect();
            edit_format(ctx, h, |f| f.ranges = ranges)
        }
        _ => return None,
    })
}
