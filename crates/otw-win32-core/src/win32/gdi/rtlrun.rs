//! Text on a mirrored DC is a right-to-left paragraph (#843).
//!
//! Windows lays TextOut's, ExtTextOut's and DrawText's text on a
//! mirrored DC (SetLayout's LAYOUT_RTL, a WS_EX_LAYOUTRTL window's) out
//! as a right-to-left paragraph, the Unicode bidirectional algorithm
//! with the paragraph's level 1: exactly what an unmirrored DC draws
//! with TA_RTLREADING. Latin letters and the digits after them still
//! read left to right, but what has no direction of its own takes the
//! paragraph's: a trailing colon, full stop, question mark or space
//! goes to the run's left ("Hi:" is drawn ":Hi", "L..." is "...L"), a
//! leading one to its right ("-5" is "5-"), numbers apart swap ("1 2"
//! is "2 1"), and a bracket pair around the whole run is swapped and
//! mirrored, so it looks the same. "Hi1", "Hi: Lb", "Hi (L)", "a/b",
//! "1+2", "1,2", "$5", "5%" and "H-i" are drawn as they are. On a
//! mirrored DC ETO_RTLREADING, TA_RTLREADING and DT_RTLREADING turn it
//! back: the paragraph is left to right again.
//!
//! Measured on Windows Server 2022 and 2025 with the MIRROR guest, in
//! Arial and in the System font alike (GitHub Actions run 50324295889
//! of bkielbasa/otw).
//!
//! Only text with no right-to-left or complex-script characters is
//! reordered here (everything below U+0590): the rest is the language
//! pack's (`lpk`), which has its own paragraph direction.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory};

/// A character's class in the bidirectional algorithm, of those text
/// below U+0590 has.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    /// A letter: left to right.
    L,
    /// Right to left: what a neutral resolved to, and the paragraph's
    /// two ends.
    R,
    /// A European digit.
    En,
    /// + and -.
    Es,
    /// # $ % and the like.
    Et,
    /// , . / : and the no-break space.
    Cs,
    /// A combining mark.
    Nsm,
    /// Spaces, separators, punctuation and symbols: neutral.
    On,
}

fn class(unit: u16) -> Class {
    use Class::*;
    match unit {
        0x30..=0x39 | 0xB2 | 0xB3 | 0xB9 => En,
        0x2B | 0x2D => Es,
        0x23..=0x25 | 0xA2..=0xA5 | 0xB0 | 0xB1 | 0x58F => Et,
        0x2C | 0x2E | 0x2F | 0x3A | 0xA0 => Cs,
        0x300..=0x36F | 0x483..=0x489 => Nsm,
        0x00..=0x22 | 0x26..=0x2A | 0x3B..=0x40 | 0x5B..=0x60 | 0x7B..=0xA1 | 0xA6..=0xA9 | 0xAB..=0xAF | 0xB4 | 0xB6..=0xB8 | 0xBB..=0xBF | 0xD7 | 0xF7 => On,
        0x2B9 | 0x2BA | 0x2C2..=0x2CF | 0x2D2..=0x2DF | 0x2E5..=0x2ED | 0x2EF..=0x2FF | 0x374 | 0x375 | 0x37E | 0x384 | 0x385 | 0x387 | 0x3F6 | 0x58A | 0x58D | 0x58E => On,
        _ => L,
    }
}

/// The character drawn for `unit` in a right-to-left run: a bracket's
/// mirror image.
fn mirrored(unit: u16) -> u16 {
    match unit {
        0x28 => 0x29,
        0x29 => 0x28,
        0x3C => 0x3E,
        0x3E => 0x3C,
        0x5B => 0x5D,
        0x5D => 0x5B,
        0x7B => 0x7D,
        0x7D => 0x7B,
        0xAB => 0xBB,
        0xBB => 0xAB,
        other => other,
    }
}

/// The closing bracket of an opening one.
fn closing(unit: u16) -> Option<u16> {
    match unit {
        0x28 => Some(0x29),
        0x5B => Some(0x5D),
        0x7B => Some(0x7D),
        _ => None,
    }
}

/// Whether the text is this module's: no character from U+0590 on.
pub fn simple(units: &[u16]) -> bool {
    units.iter().all(|&u| u < 0x590)
}

/// Each character's level in a right-to-left paragraph: 1 right to
/// left, 2 left to right (letters, numbers).
pub fn levels(units: &[u16]) -> Vec<u8> {
    use Class::*;
    let n = units.len();
    let mut types: Vec<Class> = units.iter().map(|&u| class(u)).collect();
    // W1: a combining mark is what it follows.
    for i in 0..n {
        if types[i] == Nsm {
            types[i] = if i == 0 { R } else { types[i - 1] };
        }
    }
    // W4: one separator between two numbers is part of the number.
    for i in 1..n.saturating_sub(1) {
        if matches!(types[i], Es | Cs) && types[i - 1] == En && types[i + 1] == En {
            types[i] = En;
        }
    }
    // W5: terminators beside a number are part of it.
    let mut i = 0;
    while i < n {
        if types[i] != Et {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && types[i] == Et {
            i += 1;
        }
        if (start > 0 && types[start - 1] == En) || (i < n && types[i] == En) {
            types[start..i].fill(En);
        }
    }
    // W6: the rest of them are neutral.
    for t in types.iter_mut() {
        if matches!(*t, Es | Et | Cs) {
            *t = On;
        }
    }
    // W7: a number after a letter reads with it.
    let mut strong = R;
    for t in types.iter_mut() {
        match *t {
            L | R => strong = *t,
            En if strong == L => *t = L,
            _ => {}
        }
    }
    // N0: a bracket pair takes one direction: the paragraph's with
    // something of it inside, or with nothing left to right before a
    // pair that holds left-to-right text; that text's otherwise.
    let side = |t: Class| match t {
        L => Some(L),
        R | En => Some(R),
        _ => None,
    };
    let mut open: Vec<usize> = Vec::new();
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for i in 0..n {
        if types[i] != On {
            continue;
        }
        if closing(units[i]).is_some() {
            open.push(i);
        } else if let Some(at) = open.iter().rposition(|&o| closing(units[o]) == Some(units[i])) {
            pairs.push((open[at], i));
            open.truncate(at);
        }
    }
    pairs.sort();
    for (from, to) in pairs {
        let inside: Vec<Class> = types[from + 1..to].iter().filter_map(|&t| side(t)).collect();
        let direction = if inside.contains(&R) {
            Some(R)
        } else if inside.contains(&L) {
            let before = types[..from].iter().rev().find_map(|&t| side(t)).unwrap_or(R);
            Some(if before == L { L } else { R })
        } else {
            None
        };
        if let Some(direction) = direction {
            types[from] = direction;
            types[to] = direction;
        }
    }
    // N1, N2: neutrals between two of one direction take it (a number
    // counts as right to left), the paragraph's otherwise.
    let mut i = 0;
    while i < n {
        if types[i] != On {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && types[i] == On {
            i += 1;
        }
        let before = if start == 0 { Some(R) } else { side(types[start - 1]) };
        let after = if i == n { Some(R) } else { side(types[i]) };
        types[start..i].fill(if before == after && before == Some(L) { L } else { R });
    }
    types.iter().map(|&t| if t == R { 1 } else { 2 }).collect()
}

/// The text as a right-to-left paragraph shows it, left to right: each
/// place's character (a bracket in a right-to-left run mirrored) and
/// the index it came from. None when it is shown as it is.
pub fn visual(units: &[u16]) -> Option<Vec<(usize, u16)>> {
    if units.is_empty() || !simple(units) {
        return None;
    }
    let levels = levels(units);
    if levels.iter().all(|&l| l == 2) {
        return None;
    }
    // The runs of level 2 turned round, then the whole line.
    let mut order: Vec<usize> = (0..units.len()).collect();
    let mut i = 0;
    while i < order.len() {
        let start = i;
        while i < order.len() && levels[i] == 2 {
            i += 1;
        }
        order[start..i].reverse();
        i = i.max(start + 1);
    }
    order.reverse();
    Some(order.into_iter().map(|at| (at, if levels[at] == 1 { mirrored(units[at]) } else { units[at] })).collect())
}

/// The paragraph is right to left: a mirrored DC's, unless the call or
/// the DC's alignment says right-to-left reading, which turns it back.
pub fn right_to_left(mirrored: bool, rtl_reading: bool) -> bool {
    mirrored && !rtl_reading
}

/// Right-to-left reading (ETO_RTLREADING, TA_RTLREADING, DT_RTLREADING)
/// as the language pack is to see it for this text. On an unmirrored DC
/// it orders plain text as a right-to-left paragraph there (`lpk`,
/// #817). On a mirrored DC plain text's paragraph is this module's:
/// right to left without the flag and left to right with it, so the
/// language pack must not order that text again. Text with a character
/// from U+0590 on keeps the flag as it is.
pub fn reading(mirrored: bool, rtl_reading: bool, units: &[u16]) -> bool {
    rtl_reading && !(mirrored && simple(units))
}

/// Whether a whole line's paragraph is right to left, for a line
/// shaped in one go (DrawText's in a TrueType font, Uniscribe's: #853):
/// plain text's when exactly one of "the DC is mirrored" and
/// right-to-left reading holds (`right_to_left`; #817 on an unmirrored
/// DC); text with a character from U+0590 on by the flag alone, as the
/// language pack has it.
pub fn paragraph(mirrored: bool, rtl_reading: bool, units: &[u16]) -> bool {
    if mirrored && simple(units) {
        !rtl_reading
    } else {
        rtl_reading
    }
}

/// lpDx's cells in visual order (`per` bytes each: the advance, and
/// with ETO_PDY a dy after it), changed so that a character placed
/// right to left (`widths`: its advance; None for one placed left to
/// right) is drawn at the right end of its cell, not the left: its cell
/// becomes its advance and the cell before it takes the rest. What the
/// first cell gave up is returned: the run is that much shorter at its
/// left on the screen.
///
/// Windows Server 2022 and 2025 (the MIRROR guest, run 50324295889,
/// #843): "Hi:" with cells of 20 at 10 on a mirrored DC 200 wide has
/// its colon, 4 wide, at 146 of the cell 130..150, then H at 150 and i
/// at 170.
fn right_align_cells(cells: &mut [u8], per: usize, widths: &[Option<i32>]) -> i32 {
    let get = |cells: &[u8], k: usize| i32::from_le_bytes(cells[k * per..k * per + 4].try_into().unwrap());
    let set = |cells: &mut [u8], k: usize, value: i32| cells[k * per..k * per + 4].copy_from_slice(&value.to_le_bytes());
    let mut moved = 0;
    for (k, width) in widths.iter().enumerate() {
        let Some(width) = *width else { continue };
        let extra = get(cells, k) - width;
        set(cells, k, width);
        if k == 0 {
            moved = extra;
        } else {
            let before = get(cells, k - 1);
            set(cells, k - 1, before + extra);
        }
    }
    moved
}

const TA_UPDATECP: u32 = 0x1;
const ETO_GLYPH_INDEX: u32 = 0x10;
const ETO_RTLREADING: u32 = 0x80;
const ETO_IGNORELANGUAGE: u32 = 0x1000;
const ETO_PDY: u32 = 0x2000;
const TA_RTLREADING: u32 = 0x100;

/// A text call's arguments with its text (and lpDx) in visual order,
/// in memory of ours until it is dropped.
pub struct Rewritten<'a> {
    pub args: Vec<u32>,
    ctx: &'a ApiContext,
    scratch: u32,
}

impl Drop for Rewritten<'_> {
    fn drop(&mut self) {
        crate::win32::user::free_scratch(self.ctx, self.scratch);
    }
}

/// TextOutA/W or ExtTextOutA/W (`name`) on a mirrored DC: the call that
/// draws what Windows draws, its text in visual order. None when the
/// call is drawn as it is: an unmirrored DC, right-to-left reading
/// asked for, glyph indices, text that reads the same, or text that is
/// not `simple` (an A call's with bytes past ASCII too).
pub fn rewrite<'a>(ctx: &'a ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<Rewritten<'a>> {
    let ext = name.starts_with("Ext");
    let wide = name.ends_with('W');
    if args.len() < if ext { 8 } else { 5 } {
        return None;
    }
    let (options, text_va, length, dx_va) = if ext { (args[3], args[5], args[6], args[7]) } else { (0, args[3], args[4], 0) };
    let (mirrored, align, font) = {
        let shared = ctx.shared.borrow();
        let dc = shared.gdi.dcs.get(&args[0])?;
        (dc.attrs.mirrored(), dc.attrs.text_align, dc.attrs.font)
    };
    let reading = options & ETO_RTLREADING != 0 || align & TA_RTLREADING != 0;
    if !right_to_left(mirrored, reading) || options & (ETO_GLYPH_INDEX | ETO_IGNORELANGUAGE) != 0 || length == 0 || length > 8192 {
        return None;
    }
    let length = length as usize;
    let units: Vec<u16> = if wide {
        memory.read_bytes(text_va, length * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
    } else {
        let bytes = memory.read_bytes(text_va, length)?;
        if bytes.iter().any(|&b| b >= 0x80) {
            return None;
        }
        bytes.iter().map(|&b| u16::from(b)).collect()
    };
    // TextOutW in a bitmap font, of text the font has, is passed on as
    // TextOutA: that call is the one rewritten.
    if name == "TextOutW" && !crate::win32::ttfont::is_truetype(ctx, args[0]) && !crate::win32::ttfont::beyond_bitmap(&units) {
        return None;
    }
    let order = visual(&units)?;
    let mut text: Vec<u8> = Vec::with_capacity(length * 2);
    for &(_, unit) in &order {
        if wide {
            text.extend_from_slice(&unit.to_le_bytes());
        } else {
            text.push(unit as u8);
        }
    }
    // lpDx: each character's cell goes with it (ETO_PDY's pairs too).
    let per = if options & ETO_PDY != 0 { 8 } else { 4 };
    let mut moved = 0;
    let dx = if dx_va != 0 {
        let cells = memory.read_bytes(dx_va, length * per)?;
        let mut cells: Vec<u8> = order.iter().flat_map(|&(at, _)| cells[at * per..(at + 1) * per].to_vec()).collect();
        // (With TA_UPDATECP the position moves by the cells as given.)
        if align & TA_UPDATECP == 0 {
            let levels = levels(&units);
            let widths: Vec<Option<i32>> = order.iter().map(|&(at, unit)| (levels[at] == 1).then(|| crate::win32::ttfont::font_text_width(ctx, font, &[unit]))).collect();
            moved = right_align_cells(&mut cells, per, &widths);
        }
        cells
    } else {
        Vec::new()
    };
    let text_size = (text.len() as u32 + 3) & !3;
    let scratch = crate::win32::user::scratch(ctx, text_size + dx.len() as u32 + 4);
    if scratch == 0 {
        return None;
    }
    let rewritten = Rewritten { args: args.to_vec(), ctx, scratch };
    memory.write_bytes(scratch, &text)?;
    if !dx.is_empty() {
        memory.write_bytes(scratch + text_size, &dx)?;
    }
    let mut rewritten = rewritten;
    if ext {
        rewritten.args[5] = scratch;
        if dx_va != 0 {
            rewritten.args[7] = scratch + text_size;
        }
        // The run is `moved` shorter at its left on the screen: with
        // TA_LEFT that is where it ends anyway; a right-aligned or
        // centred run is put back.
        match align & 6 {
            2 => rewritten.args[1] = rewritten.args[1].wrapping_sub(moved as u32),
            6 => rewritten.args[1] = rewritten.args[1].wrapping_sub((moved / 2) as u32),
            _ => {}
        }
    } else {
        rewritten.args[3] = scratch;
    }
    Some(rewritten)
}

/// A DrawText line's text as a mirrored DC shows it (`reading`:
/// DT_RTLREADING), or None when it is drawn as it is.
pub fn line(mirrored: bool, reading: bool, units: &[u16]) -> Option<Vec<u16>> {
    if !right_to_left(mirrored, reading) {
        return None;
    }
    Some(visual(units)?.into_iter().map(|(_, unit)| unit).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(text: &str) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        match visual(&units) {
            Some(order) => String::from_utf16_lossy(&order.iter().map(|&(_, u)| u).collect::<Vec<_>>()),
            None => text.into(),
        }
    }

    /// What Windows draws on a mirrored DC (run 50324295889: Arial and
    /// the System font, TextOut, ExtTextOut and DrawText).
    #[test]
    fn a_right_to_left_paragraph_moves_what_has_no_direction() {
        for (text, drawn) in [("Hi:", ":Hi"), ("Hi ", " Hi"), ("12:", ":12"), ("1 2", "2 1"), ("-5", "5-"), ("5-", "-5"), ("Hi?", "?Hi"), ("L...", "...L"), ("Hi Lb:", ":Hi Lb")] {
            assert_eq!(shown(text), drawn, "{text:?}");
        }
    }

    #[test]
    fn letters_numbers_after_them_and_what_is_between_stay() {
        for text in ["Hi", "Hi1", "Hi 1", "(Hi)", "Hi (L)", "Hi: Lb", "5%", "a/b", "1+2", "$5", "5$", "1,2", "1.5", "#1", "H-i", "12"] {
            assert_eq!(shown(text), text, "{text:?}");
        }
        // "(Hi)": the brackets swapped and mirrored, the same picture.
        let units: Vec<u16> = "(Hi)".encode_utf16().collect();
        let order = visual(&units).unwrap();
        assert_eq!(order.iter().map(|&(at, _)| at).collect::<Vec<_>>(), [3, 1, 2, 0]);
        assert_eq!(visual(&"Hi".encode_utf16().collect::<Vec<_>>()), None, "drawn as it is");
    }

    /// #843: a character placed right to left is at the right end of
    /// its lpDx cell. ":Hi" in cells of 20, the colon 4 wide: the colon's
    /// cell is 4 and the run 16 shorter at its left (Windows: the colon
    /// at 146 of 130..150); "...L": each full stop at its cell's right.
    #[test]
    fn a_right_to_left_character_is_at_the_right_of_its_cell() {
        let bytes = |cells: &[i32]| cells.iter().flat_map(|c| c.to_le_bytes()).collect::<Vec<u8>>();
        let mut cells = bytes(&[20, 20, 20]);
        assert_eq!(right_align_cells(&mut cells, 4, &[Some(4), None, None]), 16);
        assert_eq!(cells, bytes(&[4, 20, 20]));
        let mut cells = bytes(&[20, 20, 20, 20]);
        assert_eq!(right_align_cells(&mut cells, 4, &[Some(4), Some(4), Some(4), None]), 16);
        assert_eq!(cells, bytes(&[20, 20, 4, 20]), "each at 16 of its cell: 16, 36, 56, then L at 60");
        // Left-to-right characters alone: as given.
        let mut cells = bytes(&[20, 20]);
        assert_eq!(right_align_cells(&mut cells, 4, &[None, None]), 0);
        assert_eq!(cells, bytes(&[20, 20]));
        // ETO_PDY's pairs: the dy stays.
        let mut cells = bytes(&[20, 7, 20, 9]);
        assert_eq!(right_align_cells(&mut cells, 8, &[None, Some(5)]), 0);
        assert_eq!(cells, bytes(&[35, 7, 5, 9]));
    }

    #[test]
    fn only_a_mirrored_dc_without_rtl_reading_and_plain_text() {
        assert!(right_to_left(true, false));
        assert!(!right_to_left(true, true), "ETO_RTLREADING turns it back");
        assert!(!right_to_left(false, false));
        assert!(!right_to_left(false, true), "an unmirrored DC's is the language pack's");
        assert_eq!(line(true, false, &"Hi:".encode_utf16().collect::<Vec<_>>()), Some(":Hi".encode_utf16().collect()));
        assert_eq!(line(true, true, &"Hi:".encode_utf16().collect::<Vec<_>>()), None);
        // Hebrew: not this module's.
        assert_eq!(visual(&[0x48, 0x5D0, 0x3A]), None);
    }

    /// #843 with #817: the paragraph of plain text is right to left when
    /// exactly one of "the DC is mirrored" and "right-to-left reading"
    /// holds. An unmirrored DC's is the language pack's (it sees the
    /// flag), a mirrored DC's this module's (the language pack sees
    /// none, or it would order the text a second time).
    #[test]
    fn plain_text_on_a_mirrored_dc_is_not_ordered_by_the_language_pack_too() {
        let plain: Vec<u16> = "Hi:".encode_utf16().collect();
        assert!(reading(false, true, &plain), "unmirrored: the language pack's right-to-left paragraph");
        assert!(!reading(false, false, &plain));
        assert!(!reading(true, true, &plain), "mirrored with the flag: left to right, nobody orders it");
        assert!(!reading(true, false, &plain), "mirrored: ordered here alone");
        // A line shaped whole (DrawText's, #853): right to left with
        // exactly one of the two.
        assert!(paragraph(true, false, &plain) && paragraph(false, true, &plain));
        assert!(!paragraph(true, true, &plain) && !paragraph(false, false, &plain));
        assert!(paragraph(true, true, &[0x48, 0x5D0, 0x3A]) && !paragraph(true, false, &[0x48, 0x5D0, 0x3A]), "Hebrew: by the flag");
        // Hebrew keeps its flag on a mirrored DC.
        assert!(reading(true, true, &[0x48, 0x5D0, 0x3A]));
        assert!(!reading(true, false, &[0x48, 0x5D0, 0x3A]));
    }
}
