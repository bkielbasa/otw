//! WCTOMB.EXE's conversions line by line, as Windows prints them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};
use super::{compose, composed, decomposed, nonspacing, wide_to_multibyte};

const CP_UTF8: u32 = 65001;
const WC_DISCARDNS: u32 = 0x10;
const WC_SEPCHARS: u32 = 0x20;
const WC_DEFAULTCHAR: u32 = 0x40;
const WC_ERR_INVALID_CHARS: u32 = 0x80;
const WC_COMPOSITECHECK: u32 = 0x200;
const WC_NO_BEST_FIT_CHARS: u32 = 0x400;

/// The guest's calls, in its order.
enum Step {
    /// convert(name, code page, flags, text, units, room, default
    /// character, whether lpUsedDefaultChar is asked for).
    Convert(&'static str, u32, u32, &'static [u16], i32, u32, Option<u8>, bool),
    /// composite(name, code page, text, units): WC_COMPOSITECHECK with
    /// each way of treating a pair it cannot compose, without best
    /// fits and with them, the default character '#'.
    Composite(&'static str, u32, &'static [u16], i32),
}
use Step::{Composite, Convert};

const POLISH: &[u16] = &[0x5A, 0x61, 0x17C, 0xF3, 0x142, 0x107, 0];
const FITS: &[u16] = &[0x105, 0x221E, 0xFF02, 0x440, 0x4E2D, 0];
const INVERTED: &[u16] = &[0xBF, 0];
const QUESTION: &[u16] = &[b'?' as u16, 0];
const UMLAUT: &[u16] = &[0xE4, 0x440, 0];
const E_ACUTE: &[u16] = &[b'e' as u16, 0x301, 0];
const Z_DOT: &[u16] = &[b'z' as u16, 0x307, b'x' as u16, 0];
const LONE: &[u16] = &[b'a' as u16, 0xD800, b'b' as u16, 0];
const EMOJI: &[u16] = &[0xD83D, 0xDE00, 0];
const I_BREVE: &[u16] = &[0x438, 0x306, b'x' as u16, 0];
const Q_ACUTE: &[u16] = &[b'q' as u16, 0x301, b'x' as u16, 0];
const TWO_MARKS: &[u16] = &[b'e' as u16, 0x301, 0x302, b'x' as u16, 0];
const LONE_MARK: &[u16] = &[0x301, b'x' as u16, 0];
const E_ACUTE_X: &[u16] = &[b'e' as u16, 0x301, b'x' as u16, 0];
const A_TWO: &[u16] = &[b'a' as u16, 0x302, 0x301, b'x' as u16, 0];
const TWO_LONE: &[u16] = &[0x301, 0x302, b'x' as u16, 0];
const DIGIT_MARK: &[u16] = &[b'1' as u16, 0x301, 0x301, b'x' as u16, 0];
const BOX: &[u16] = &[0xE9, 0x2554, 0x2550, 0x2557, 0];
const O_SLASH: &[u16] = &[0xD8, 0];
const TURTLE_W: &[u16] = &[0x17B, 0xF3, 0x142, b'w' as u16, 0];
const HAN: &[u16] = &[0x4E2D, 0];
const FITS_850: &[u16] = &[0x221E, 0x263A, 0x2018, 0];
const OEM_W: &[u16] = &[0x17B, 0x20AC, 0x4E2D, b'?' as u16, 0];
const STEPS: &[Step] = &[
    Convert("acp", 0, 0, POLISH, -1, 64, None, true),
    Convert("1252", 1252, 0, FITS, -1, 64, None, true),
    Convert("1252-nobestfit", 1252, WC_NO_BEST_FIT_CHARS, FITS, -1, 64, None, true),
    Convert("1252-default", 1252, WC_NO_BEST_FIT_CHARS, FITS, -1, 64, Some(b'*'), true),
    Convert("1252-fit-default", 1252, 0, FITS, -1, 64, Some(b'*'), true),
    Convert("1252-fit-only", 1252, 0, POLISH, 6, 64, None, true),
    Convert("1252-question", 1252, 0, QUESTION, 1, 64, None, true),
    Convert("1250", 1250, 0, POLISH, -1, 64, None, true),
    Convert("1250-inverted", 1250, 0, INVERTED, 1, 64, None, true),
    Convert("1250-inverted-default", 1250, 0, INVERTED, 1, 64, Some(b'#'), true),
    Convert("1251", 1251, 0, UMLAUT, 2, 64, None, true),
    Convert("1252-sep", 1252, 0, E_ACUTE, 2, 64, None, true),
    Convert("1252-composite", 1252, WC_COMPOSITECHECK, E_ACUTE, 2, 64, None, true),
    Convert("1252-composite-fit", 1252, WC_COMPOSITECHECK, Z_DOT, 3, 64, None, true),
    Convert("1252-composite-sepchars", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_SEPCHARS, Z_DOT, 3, 64, None, true),
    Convert("1252-composite-discardns", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_DISCARDNS, Z_DOT, 3, 64, None, true),
    Convert("1252-composite-defaultchar", 1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | WC_DEFAULTCHAR, Z_DOT, 3, 64, Some(b'#'), true),
    Convert("1252-surrogates", 1252, 0, EMOJI, 2, 64, None, true),
    Convert("1252-size", 1252, 0, POLISH, -1, 0, None, true),
    Convert("1252-small", 1252, 0, POLISH, -1, 3, None, true),
    Convert("1252-badflag", 1252, 0x100, POLISH, -1, 64, None, false),
    Convert("1252-errinvalid", 1252, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
    Convert("utf8", CP_UTF8, 0, POLISH, -1, 64, None, false),
    Convert("utf8-lone", CP_UTF8, 0, LONE, 3, 64, None, false),
    Convert("utf8-lone-err", CP_UTF8, WC_ERR_INVALID_CHARS, LONE, 3, 64, None, false),
    Convert("utf8-nobestfit", CP_UTF8, WC_NO_BEST_FIT_CHARS, POLISH, -1, 64, None, false),
    Convert("utf8-used", CP_UTF8, 0, LONE, 3, 64, None, true),
    Convert("utf8-small", CP_UTF8, 0, POLISH, -1, 3, None, false),
    Composite("eacute", 1252, E_ACUTE_X, 3),
    Composite("zdot", 1252, Z_DOT, 3),
    Composite("ibreve", 1252, I_BREVE, 3),
    Composite("qacute", 1252, Q_ACUTE, 3),
    Composite("two", 1252, TWO_MARKS, 4),
    Composite("lone", 1252, LONE_MARK, 2),
    Composite("ibreve-1251", 1251, I_BREVE, 3),
    Composite("zdot-437", 437, Z_DOT, 3),
    Composite("atwo", 1252, A_TWO, 4),
    Composite("twolone", 1252, TWO_LONE, 3),
    Composite("digit", 1252, DIGIT_MARK, 4),
    Convert("1252-sepchars-alone", 1252, WC_SEPCHARS, Z_DOT, 3, 64, Some(b'#'), true),
    Convert("1252-discardns-alone", 1252, WC_DISCARDNS, Z_DOT, 3, 64, Some(b'#'), true),
    Convert("1252-defaultchar-alone", 1252, WC_DEFAULTCHAR, Z_DOT, 3, 64, Some(b'#'), true),
    Convert("1252-sep-discard", 1252, WC_COMPOSITECHECK | WC_SEPCHARS | WC_DISCARDNS, Z_DOT, 3, 64, Some(b'#'), true),
    Convert("437-errinvalid", 437, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
    Convert("1250-errinvalid", 1250, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
    Convert("acp-errinvalid", 0, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
    Convert("oemcp-errinvalid", 1, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
    Convert("1252-errinvalid-nobestfit", 1252, WC_ERR_INVALID_CHARS | WC_NO_BEST_FIT_CHARS, POLISH, -1, 64, None, false),
    Convert("utf8-errinvalid", CP_UTF8, WC_ERR_INVALID_CHARS, POLISH, -1, 64, None, false),
    Convert("utf8-composite", CP_UTF8, WC_COMPOSITECHECK, E_ACUTE, 2, 64, None, false),
    Convert("utf8-sepchars", CP_UTF8, WC_SEPCHARS, E_ACUTE, 2, 64, None, false),
    Convert("utf8-discardns", CP_UTF8, WC_DISCARDNS, E_ACUTE, 2, 64, None, false),
    Convert("utf8-defaultchar", CP_UTF8, WC_DEFAULTCHAR, E_ACUTE, 2, 64, None, false),
    Convert("utf8-composite-discardns", CP_UTF8, WC_COMPOSITECHECK | WC_DISCARDNS, E_ACUTE, 2, 64, None, false),
    Convert("utf8-badflag", CP_UTF8, 0x100, POLISH, -1, 64, None, false),
    Convert("utf8-nobestfit-lone", CP_UTF8, WC_NO_BEST_FIT_CHARS, LONE, 3, 64, None, false),
    Convert("utf8-nobestfit-lone-err", CP_UTF8, WC_NO_BEST_FIT_CHARS | WC_ERR_INVALID_CHARS, LONE, 3, 64, None, false),
    Convert("utf8-default", CP_UTF8, 0, LONE, 3, 64, Some(b'#'), true),
    Convert("437", 437, 0, BOX, 4, 64, None, true),
    Convert("oemcp", 1, 0, BOX, 4, 64, None, true),
    Convert("850", 850, 0, O_SLASH, 1, 64, None, true),
    Convert("852", 852, 0, TURTLE_W, 4, 64, None, true),
    Convert("437-missing", 437, 0, HAN, 1, 64, None, true),
    Convert("437-fit", 437, 0, TURTLE_W, 4, 64, None, true),
    Convert("866-fit", 866, 0, TURTLE_W, 4, 64, None, true),
    Convert("850-fit", 850, 0, FITS_850, 3, 64, None, true),
    Convert("437-nobestfit", 437, WC_NO_BEST_FIT_CHARS, TURTLE_W, 4, 64, None, true),
];
const EXPECTED: &[&str] = &[
    "acp ret=7 err=0 used=0 bytes=5a 61 7a f3 6c 63 00",
    "1252 ret=6 err=0 used=1 bytes=61 38 22 3f 3f 00",
    "1252-nobestfit ret=6 err=0 used=1 bytes=3f 3f 3f 3f 3f 00",
    "1252-default ret=6 err=0 used=1 bytes=2a 2a 2a 2a 2a 00",
    "1252-fit-default ret=6 err=0 used=1 bytes=61 38 22 2a 2a 00",
    "1252-fit-only ret=6 err=0 used=0 bytes=5a 61 7a f3 6c 63",
    "1252-question ret=1 err=0 used=0 bytes=3f",
    "1250 ret=7 err=0 used=0 bytes=5a 61 bf f3 b3 e6 00",
    "1250-inverted ret=1 err=0 used=1 bytes=3f",
    "1250-inverted-default ret=1 err=0 used=1 bytes=23",
    "1251 ret=2 err=0 used=0 bytes=61 f0",
    "1252-sep ret=2 err=0 used=0 bytes=65 b4",
    "1252-composite ret=1 err=0 used=0 bytes=e9",
    "1252-composite-fit ret=2 err=0 used=0 bytes=7a 78",
    "1252-composite-sepchars ret=2 err=0 used=1 bytes=3f 78",
    "1252-composite-discardns ret=2 err=0 used=1 bytes=3f 78",
    "1252-composite-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "1252-surrogates ret=2 err=0 used=1 bytes=3f 3f",
    "1252-size ret=7 err=0 used=0 bytes=",
    "1252-small ret=0 err=122 used=0 bytes=5a 61 7a",
    "1252-badflag ret=0 err=1004 used=- bytes=",
    "1252-errinvalid ret=0 err=1004 used=- bytes=",
    "utf8 ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
    "utf8-lone ret=5 err=0 used=- bytes=61 ef bf bd 62",
    "utf8-lone-err ret=0 err=1113 used=- bytes=",
    "utf8-nobestfit ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
    "utf8-used ret=5 err=0 used=1 bytes=61 ef bf bd 62",
    "utf8-small ret=0 err=122 used=- bytes=5a 61 00",
    "cc-eacute-nobestfit ret=2 err=0 used=0 bytes=e9 78",
    "cc-eacute-nobestfit-sepchars ret=2 err=0 used=0 bytes=e9 78",
    "cc-eacute-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
    "cc-eacute-nobestfit-defaultchar ret=2 err=0 used=0 bytes=e9 78",
    "cc-eacute ret=2 err=0 used=0 bytes=e9 78",
    "cc-eacute-sepchars ret=2 err=0 used=0 bytes=e9 78",
    "cc-eacute-discardns ret=2 err=0 used=0 bytes=e9 78",
    "cc-eacute-defaultchar ret=2 err=0 used=0 bytes=e9 78",
    "cc-zdot-nobestfit ret=2 err=0 used=1 bytes=23 78",
    "cc-zdot-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
    "cc-zdot-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
    "cc-zdot-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-zdot ret=2 err=0 used=0 bytes=7a 78",
    "cc-zdot-sepchars ret=2 err=0 used=0 bytes=7a 78",
    "cc-zdot-discardns ret=2 err=0 used=0 bytes=7a 78",
    "cc-zdot-defaultchar ret=2 err=0 used=0 bytes=7a 78",
    "cc-ibreve-nobestfit ret=2 err=0 used=1 bytes=23 78",
    "cc-ibreve-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
    "cc-ibreve-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
    "cc-ibreve-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-ibreve ret=2 err=0 used=1 bytes=23 78",
    "cc-ibreve-sepchars ret=2 err=0 used=1 bytes=23 78",
    "cc-ibreve-discardns ret=2 err=0 used=1 bytes=23 78",
    "cc-ibreve-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-qacute-nobestfit ret=3 err=0 used=1 bytes=71 23 78",
    "cc-qacute-nobestfit-sepchars ret=3 err=0 used=1 bytes=71 23 78",
    "cc-qacute-nobestfit-discardns ret=2 err=0 used=0 bytes=71 78",
    "cc-qacute-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-qacute ret=3 err=0 used=0 bytes=71 b4 78",
    "cc-qacute-sepchars ret=3 err=0 used=0 bytes=71 b4 78",
    "cc-qacute-discardns ret=2 err=0 used=0 bytes=71 78",
    "cc-qacute-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-two-nobestfit ret=3 err=0 used=1 bytes=e9 23 78",
    "cc-two-nobestfit-sepchars ret=3 err=0 used=1 bytes=e9 23 78",
    "cc-two-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
    "cc-two-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-two ret=3 err=0 used=0 bytes=e9 5e 78",
    "cc-two-sepchars ret=3 err=0 used=0 bytes=e9 5e 78",
    "cc-two-discardns ret=2 err=0 used=0 bytes=e9 78",
    "cc-two-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-lone-nobestfit ret=2 err=0 used=1 bytes=23 78",
    "cc-lone-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
    "cc-lone-nobestfit-discardns ret=1 err=0 used=0 bytes=78",
    "cc-lone-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-lone ret=2 err=0 used=0 bytes=b4 78",
    "cc-lone-sepchars ret=2 err=0 used=0 bytes=b4 78",
    "cc-lone-discardns ret=1 err=0 used=0 bytes=78",
    "cc-lone-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-ibreve-1251-nobestfit ret=2 err=0 used=0 bytes=e9 78",
    "cc-ibreve-1251-nobestfit-sepchars ret=2 err=0 used=0 bytes=e9 78",
    "cc-ibreve-1251-nobestfit-discardns ret=2 err=0 used=0 bytes=e9 78",
    "cc-ibreve-1251-nobestfit-defaultchar ret=2 err=0 used=0 bytes=e9 78",
    "cc-ibreve-1251 ret=2 err=0 used=0 bytes=e9 78",
    "cc-ibreve-1251-sepchars ret=2 err=0 used=0 bytes=e9 78",
    "cc-ibreve-1251-discardns ret=2 err=0 used=0 bytes=e9 78",
    "cc-ibreve-1251-defaultchar ret=2 err=0 used=0 bytes=e9 78",
    "cc-zdot-437-nobestfit ret=2 err=0 used=1 bytes=23 78",
    "cc-zdot-437-nobestfit-sepchars ret=2 err=0 used=1 bytes=23 78",
    "cc-zdot-437-nobestfit-discardns ret=2 err=0 used=1 bytes=23 78",
    "cc-zdot-437-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-zdot-437 ret=2 err=0 used=0 bytes=7a 78",
    "cc-zdot-437-sepchars ret=2 err=0 used=0 bytes=7a 78",
    "cc-zdot-437-discardns ret=2 err=0 used=0 bytes=7a 78",
    "cc-zdot-437-defaultchar ret=2 err=0 used=0 bytes=7a 78",
    "cc-atwo-nobestfit ret=3 err=0 used=1 bytes=e2 23 78",
    "cc-atwo-nobestfit-sepchars ret=3 err=0 used=1 bytes=e2 23 78",
    "cc-atwo-nobestfit-discardns ret=2 err=0 used=0 bytes=e2 78",
    "cc-atwo-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-atwo ret=3 err=0 used=0 bytes=e2 b4 78",
    "cc-atwo-sepchars ret=3 err=0 used=0 bytes=e2 b4 78",
    "cc-atwo-discardns ret=2 err=0 used=0 bytes=e2 78",
    "cc-atwo-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-twolone-nobestfit ret=3 err=0 used=1 bytes=23 23 78",
    "cc-twolone-nobestfit-sepchars ret=3 err=0 used=1 bytes=23 23 78",
    "cc-twolone-nobestfit-discardns ret=1 err=0 used=0 bytes=78",
    "cc-twolone-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-twolone ret=3 err=0 used=0 bytes=b4 5e 78",
    "cc-twolone-sepchars ret=3 err=0 used=0 bytes=b4 5e 78",
    "cc-twolone-discardns ret=1 err=0 used=0 bytes=78",
    "cc-twolone-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-digit-nobestfit ret=4 err=0 used=1 bytes=31 23 23 78",
    "cc-digit-nobestfit-sepchars ret=4 err=0 used=1 bytes=31 23 23 78",
    "cc-digit-nobestfit-discardns ret=2 err=0 used=0 bytes=31 78",
    "cc-digit-nobestfit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "cc-digit ret=4 err=0 used=0 bytes=31 b4 b4 78",
    "cc-digit-sepchars ret=4 err=0 used=0 bytes=31 b4 b4 78",
    "cc-digit-discardns ret=2 err=0 used=0 bytes=31 78",
    "cc-digit-defaultchar ret=2 err=0 used=1 bytes=23 78",
    "1252-sepchars-alone ret=0 err=1004 used=7 bytes=",
    "1252-discardns-alone ret=0 err=1004 used=7 bytes=",
    "1252-defaultchar-alone ret=0 err=1004 used=7 bytes=",
    "1252-sep-discard ret=2 err=0 used=0 bytes=7a 78",
    "437-errinvalid ret=0 err=1004 used=- bytes=",
    "1250-errinvalid ret=0 err=1004 used=- bytes=",
    "acp-errinvalid ret=0 err=1004 used=- bytes=",
    "oemcp-errinvalid ret=0 err=1004 used=- bytes=",
    "1252-errinvalid-nobestfit ret=0 err=1004 used=- bytes=",
    "utf8-errinvalid ret=11 err=0 used=- bytes=5a 61 c5 bc c3 b3 c5 82 c4 87 00",
    "utf8-composite ret=3 err=0 used=- bytes=65 cc 81",
    "utf8-sepchars ret=3 err=0 used=- bytes=65 cc 81",
    "utf8-discardns ret=3 err=0 used=- bytes=65 cc 81",
    "utf8-defaultchar ret=3 err=0 used=- bytes=65 cc 81",
    "utf8-composite-discardns ret=3 err=0 used=- bytes=65 cc 81",
    "utf8-badflag ret=0 err=1004 used=- bytes=",
    "utf8-nobestfit-lone ret=5 err=0 used=- bytes=61 ef bf bd 62",
    "utf8-nobestfit-lone-err ret=0 err=1113 used=- bytes=",
    "utf8-default ret=5 err=0 used=1 bytes=61 ef bf bd 62",
    "437 ret=4 err=0 used=0 bytes=82 c9 cd bb",
    "oemcp ret=4 err=0 used=0 bytes=82 c9 cd bb",
    "850 ret=1 err=0 used=0 bytes=9d",
    "852 ret=4 err=0 used=0 bytes=bd a2 88 77",
    "437-missing ret=1 err=0 used=1 bytes=3f",
    "437-fit ret=4 err=0 used=0 bytes=5a a2 6c 77",
    "866-fit ret=4 err=0 used=0 bytes=5a 6f 6c 77",
    "850-fit ret=3 err=0 used=0 bytes=38 01 27",
    "437-nobestfit ret=4 err=0 used=1 bytes=3f a2 3f 77",
    "mb-oemcp ret=4 err=0 used=- bytes=e9 00 54 25 50 25 57 25",
    "mb-437 ret=4 err=0 used=- bytes=a5 00 61 25 02 25 88 25",
    "mb-850 ret=4 err=0 used=- bytes=d8 00 c1 00 02 25 88 25",
    "mb-852 ret=3 err=0 used=- bytes=7b 01 f3 00 42 01",
    "mb-866 ret=3 err=0 used=- bytes=1f 04 40 04 38 04",
    "getoemcp ret=437 err=0 used=- bytes=",
    "chartooem ret=4 err=0 used=- bytes=63 61 66 82",
    "oemtochar ret=4 err=0 used=- bytes=63 61 66 e9",
    "chartooem-fit ret=3 err=0 used=- bytes=5f 73 a8",
    "chartooemw ret=4 err=0 used=- bytes=5a 5f 5f 3f",
    "oemtochar-glyphs ret=8 err=0 used=- bytes=01 07 a4 b6 a7 1f 7f c7",
    "oemtocharw-glyphs ret=8 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23 c7 00",
    "chartooem-controls ret=8 err=0 used=- bytes=01 07 0f 14 15 1f 7f 5f",
    "mb-437-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
    "mb-oemcp-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
    "mb-850-glyphs ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
    "mb-1252-glyphs ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    "mb-437-glyphs-precomposed ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
    "mb-437-glyphs-errinvalid ret=7 err=0 used=- bytes=3a 26 22 20 3c 26 b6 00 a7 00 bc 25 02 23",
    "mb-utf8-glyphs ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    "mb-utf8-precomposed ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    "mb-utf8-composite ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    "mb-utf8-both ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    "mb-utf8-badflag ret=0 err=1004 used=- bytes=",
    "mb-utf8-errinvalid ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    "mb-1252-precomposed ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    "mb-1252-composite ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
    "mb-1252-both ret=0 err=1004 used=- bytes=",
    "mb-1252-badflag ret=0 err=1004 used=- bytes=",
    "mb-1252-errinvalid ret=7 err=0 used=- bytes=01 00 07 00 0f 00 14 00 15 00 1f 00 7f 00",
];

const TEXT: u32 = 0x1000;
const DEFAULT: u32 = 0x1800;
const USED: u32 = 0x1900;
const OUT: u32 = 0x2000;

struct Guest {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    lines: Vec<String>,
}

impl Guest {
    fn call(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.iter().map(|&a| u64::from(a)).collect(), true) } else { Args::narrow(args) };
        SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    /// SetLastError(0), a call, GetLastError: as the guest does.
    fn call_clean(&mut self, dll: &str, name: &str, args: &[u32]) -> (u32, u32) {
        self.call("KERNEL32.dll", "SetLastError", &[0]);
        let value = self.call(dll, name, args);
        (value, self.call("KERNEL32.dll", "GetLastError", &[]))
    }

    fn report(&mut self, name: &str, ret: i32, err: u32, used: Option<u32>, bytes: &[u8]) {
        let used = used.map_or("-".to_string(), |used| used.to_string());
        let bytes: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.lines.push(format!("{name} ret={ret} err={err} used={used} bytes={}", bytes.join(" ")));
    }

    /// `count` bytes of the output, zeroed first by `clear`.
    fn out(&mut self, count: usize) -> Vec<u8> {
        self.m.read_bytes(OUT, count).unwrap()
    }

    fn clear(&mut self) {
        self.m.write_bytes(OUT, &[0; 64]).unwrap();
    }

    fn convert(&mut self, name: &str, cp: u32, flags: u32, text: &[u16], units: i32, size: u32, default: Option<u8>, ask_used: bool) {
        let wide: Vec<u8> = text.iter().flat_map(|u| u.to_le_bytes()).collect();
        self.m.write_bytes(TEXT, &wide).unwrap();
        self.clear();
        self.m.write_u32(USED, 7).unwrap();
        if let Some(default) = default {
            self.m.write_bytes(DEFAULT, &[default, 0]).unwrap();
        }
        let args = [cp, flags, TEXT, units as u32, if size != 0 { OUT } else { 0 }, size, if default.is_some() { DEFAULT } else { 0 }, if ask_used { USED } else { 0 }];
        let (ret, err) = self.call_clean("KERNEL32.dll", "WideCharToMultiByte", &args);
        let ret = ret as i32;
        let used = ask_used.then(|| self.m.read_u32(USED).unwrap());
        let count = if ret != 0 { if size != 0 { ret as usize } else { 0 } } else if size <= 8 { size as usize } else { 0 };
        let bytes = self.out(count);
        self.report(name, ret, err, used, &bytes);
    }

    fn multi_byte(&mut self, name: &str, cp: u32, flags: u32, bytes: &[u8]) {
        self.m.write_bytes(TEXT, &[bytes, &[0]].concat()).unwrap();
        self.clear();
        let (got, err) = self.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[cp, flags, TEXT, bytes.len() as u32, OUT, 16]);
        let got = got as i32;
        let units = self.out(2 * got as usize);
        self.report(name, got, err, None, &units);
    }

    /// CharToOemA, OemToCharA, CharToOemW or OemToCharW of `source`
    /// (its bytes, a NUL after them): `count` bytes of what it gave.
    fn oem(&mut self, name: &str, function: &str, source: &[u8], ret: i32, count: usize) {
        self.m.write_bytes(TEXT, &[source, &[0, 0]].concat()).unwrap();
        self.clear();
        self.call("USER32.dll", function, &[TEXT, OUT]);
        let bytes = self.out(count);
        self.report(name, ret, 0, None, &bytes);
    }
}

#[test]
fn wctomb_guest_lines_conversions() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut guest = Guest { ctx, m: Sparse::new(if x64 { 8 } else { 4 }), x64, lines: Vec::new() };
        for step in STEPS {
            match *step {
                Convert(name, cp, flags, text, units, size, default, ask_used) => guest.convert(name, cp, flags, text, units, size, default, ask_used),
                Composite(name, cp, text, units) => {
                    for fit in [false, true] {
                        for (mode, way) in [("", 0), ("-sepchars", WC_SEPCHARS), ("-discardns", WC_DISCARDNS), ("-defaultchar", WC_DEFAULTCHAR)] {
                            let name = format!("cc-{name}{}{mode}", if fit { "" } else { "-nobestfit" });
                            let flags = WC_COMPOSITECHECK | way | if fit { 0 } else { WC_NO_BEST_FIT_CHARS };
                            guest.convert(&name, cp, flags, text, units, 64, Some(b'#'), true);
                        }
                    }
                }
            }
        }
        // é ╔ ═ ╗; ¥ ╡ │ █ in 437, Ø Á │ █ in 850; Żół; При.
        for (name, cp, bytes) in [
            ("mb-oemcp", 1, &b"\x82\xC9\xCD\xBB"[..]),
            ("mb-437", 437, b"\x9D\xB5\xB3\xDB"),
            ("mb-850", 850, b"\x9D\xB5\xB3\xDB"),
            ("mb-852", 852, b"\xBD\xA2\x88"),
            ("mb-866", 866, b"\x8F\xE0\xA8"),
        ] {
            guest.multi_byte(name, cp, 0, bytes);
        }
        let oemcp = guest.call("KERNEL32.dll", "GetOEMCP", &[]) as i32;
        guest.report("getoemcp", oemcp, 0, None, &[]);
        guest.oem("chartooem", "CharToOemA", b"caf\xE9", 4, 4);
        guest.oem("oemtochar", "OemToCharA", b"caf\x82", 4, 4);
        // € š ¿ and Ż € 中 ?: best fits, '_' where none.
        guest.oem("chartooem-fit", "CharToOemA", b"\x80\x9A\xBF", 3, 3);
        let wide: Vec<u8> = OEM_W.iter().flat_map(|u| u.to_le_bytes()).collect();
        guest.oem("chartooemw", "CharToOemW", &wide[..wide.len() - 2], 4, 4);
        // #826: the bytes with glyphs (☺ • ☼ ¶ § ▼ ⌂) and Ç.
        const GLYPHS: &[u8] = b"\x01\x07\x0F\x14\x15\x1F\x7F\x80";
        guest.oem("oemtochar-glyphs", "OemToCharA", GLYPHS, 8, 8);
        guest.oem("oemtocharw-glyphs", "OemToCharW", GLYPHS, 8, 16);
        guest.oem("chartooem-controls", "CharToOemA", GLYPHS, 8, 8);
        for (name, cp, flags) in [
            ("mb-437-glyphs", 437, 4),
            ("mb-oemcp-glyphs", 1, 4),
            ("mb-850-glyphs", 850, 4),
            ("mb-1252-glyphs", 1252, 4),
            ("mb-437-glyphs-precomposed", 437, 5),
            ("mb-437-glyphs-errinvalid", 437, 12),
            ("mb-utf8-glyphs", CP_UTF8, 4),
            // MultiByteToWideChar's other flags, in UTF-8 and in 1252:
            // MB_PRECOMPOSED, MB_COMPOSITE, both, one there is not.
            ("mb-utf8-precomposed", CP_UTF8, 1),
            ("mb-utf8-composite", CP_UTF8, 2),
            ("mb-utf8-both", CP_UTF8, 3),
            ("mb-utf8-badflag", CP_UTF8, 0x10),
            ("mb-utf8-errinvalid", CP_UTF8, 8),
            ("mb-1252-precomposed", 1252, 1),
            ("mb-1252-composite", 1252, 2),
            ("mb-1252-both", 1252, 3),
            ("mb-1252-badflag", 1252, 0x10),
            ("mb-1252-errinvalid", 1252, 8),
        ] {
            guest.multi_byte(name, cp, flags, &GLYPHS[..7]);
        }
        for (got, expected) in guest.lines.iter().zip(EXPECTED) {
            assert_eq!(got, expected, "x64 {x64}");
        }
        assert_eq!(guest.lines.len(), EXPECTED.len(), "x64 {x64}");
    }
}

/// #838, #935: what compose.py measured on Windows Server 2025
/// (10.0.26100.34034, windows-oracle runs 50469959640, 50470889578,
/// 50471739821 and 50482772179; the file's first lines say which is
/// kept).
const COMPOSE_WINDOWS: &str = include_str!("testdata/compose-windows.txt");
/// The code pages OTW has, in the order of the file's B lines.
const MEASURED_PAGES: [u32; 7] = [1250, 1251, 1252, 437, 850, 852, 866];

fn hex_units(text: &str) -> Vec<u16> {
    text.split_whitespace().map(|unit| u16::from_str_radix(unit, 16).unwrap()).collect()
}

fn hex_bytes(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

/// #838: the tables are what Windows answered: its nonspacing marks
/// (the N lines: every BMP unit), the pairs it composes (the C
/// lines: every BMP base with every mark) and what it takes apart
/// (the D lines).
#[test]
fn the_composition_tables_are_what_windows_measured() {
    let (mut marks, mut pairs, mut apart) = (0, 0, 0);
    for line in COMPOSE_WINDOWS.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.first().copied() {
            Some("N") => {
                marks += 1;
                assert!(nonspacing(hex_units(fields[1])[0]), "{line}");
            }
            Some("C") => {
                pairs += 1;
                let (base, mark) = (hex_units(fields[1])[0], hex_units(fields[2])[0]);
                let character = composed(base, mark).unwrap_or_else(|| panic!("{line}"));
                if fields[3] != "----" {
                    assert_eq!(character, hex_units(fields[3])[0], "{line}");
                }
            }
            Some("D") => {
                apart += 1;
                let units = hex_units(&fields[3..fields.len() - 1].join(" "));
                assert_eq!(decomposed(hex_units(fields[1])[0]), Some(&units[..]), "{line}");
            }
            _ => {}
        }
    }
    assert_eq!((marks, pairs, apart), (767, 598, 236));
    assert_eq!(compose::NONSPACING.iter().map(|&(first, last)| usize::from(last - first) + 1).sum::<usize>(), marks);
    assert_eq!((compose::COMPOSE.len(), compose::DECOMPOSE.len()), (pairs, apart));
    assert!(compose::NONSPACING.windows(2).all(|pair| pair[0].1 < pair[1].0));
    assert!(compose::COMPOSE.windows(2).all(|pair| (pair[0].0, pair[0].1) < (pair[1].0, pair[1].1)));
    assert!(compose::DECOMPOSE.windows(2).all(|pair| pair[0].0 < pair[1].0));
    // Windows' own, not Unicode's: the marks of other scripts and the
    // variation selectors are nonspacing, later Unicode marks are not.
    for mark in [0x0300, 0x036F, 0x0483, 0x05BC, 0x0653, 0x093C, 0x0E31, 0x20D0, 0x20F0, 0x3099, 0x309A, 0xFE00, 0xFE20] {
        assert!(nonspacing(mark), "U+{mark:04X}");
    }
    for other in [0x41, 0xB4, 0x02C7, 0x0370, 0x1AB0, 0x1DE7, 0x20F1, 0x309B, 0xFF9E, 0xFE27, 0xD800, 0xFFFF] {
        assert!(!nonspacing(other), "U+{other:04X}");
    }
    // o and U+0338 are ø, the tonos is U+030D (not U+0301), か and
    // U+3099 are が; Unicode's ǹ, ȧ and ά (with U+0301) are not there.
    assert_eq!(composed(0x6F, 0x0338), Some(0xF8));
    assert_eq!(composed(0x03B1, 0x030D), Some(0x03AC));
    assert_eq!(composed(0x304B, 0x3099), Some(0x304C));
    assert_eq!((composed(0x6E, 0x0300), composed(0x61, 0x0307), composed(0x03B1, 0x0301)), (None, None, None));
    assert_eq!((compose(0x6E, 0x0300), compose(0x6F, 0x0338)), (Some(0x01F9), None), "Unicode's own pairs stay for shaping");
    // が comes apart with the halfwidth mark, Ơ with the horn.
    assert_eq!(decomposed(0x304C), Some(&[0x304B, 0xFF9E][..]));
    assert_eq!(decomposed(0x01A0), Some(&[0x4F, 0x031B][..]));
    assert_eq!((decomposed(0x41), decomposed(0xB4), decomposed(0x2554)), (None, None, None));
}

/// #838: WideCharToMultiByte with WC_COMPOSITECHECK answers as
/// Windows did: every pair Windows composes in every code page OTW
/// has, with best fits and without (the B lines: 598 pairs, 7 code
/// pages), and the texts of the F lines with each combination of
/// WC_SEPCHARS, WC_DISCARDNS and WC_DEFAULTCHAR (marks of other
/// scripts, a mark after a surrogate pair, after a control character
/// and a space, two marks that would compose in turn, a mark that
/// composes after one that does not).
#[test]
fn wide_char_to_multi_byte_composes_every_pair_as_windows_does() {
    let mut texts: std::collections::HashMap<&str, Vec<u16>> = std::collections::HashMap::new();
    let (mut pairs, mut calls) = (0, 0);
    for line in COMPOSE_WINDOWS.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.first().copied() {
            Some("T") => {
                texts.insert(fields[1], hex_units(&fields[3..].join(" ")));
            }
            Some("B") => {
                pairs += 1;
                let pair = [hex_units(fields[1])[0], hex_units(fields[2])[0]];
                for (code_page, got) in MEASURED_PAGES.into_iter().zip(&fields[3..]) {
                    let (fit, exact) = got.split_once('/').unwrap();
                    for (flags, expected) in [(WC_COMPOSITECHECK, fit), (WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS, exact)] {
                        let bytes = hex_bytes(expected.trim_end_matches('!'));
                        assert_eq!(wide_to_multibyte(code_page, flags, &pair, Some(b'#')), Ok((bytes, expected.ends_with('!'))), "{line}: code page {code_page}, flags {flags:#x}");
                    }
                }
            }
            Some("F") if fields[1].starts_with("wc-") => {
                let code_page: u32 = fields[2].parse().unwrap();
                if !MEASURED_PAGES.contains(&code_page) && crate::win32::unicode::dbcs(code_page).is_none() {
                    continue;
                }
                let name = fields[1].trim_start_matches("wc-");
                let name = name.strip_suffix("-nobestfit").or(name.strip_suffix("-plain")).unwrap_or(name);
                let text = texts.get(name).unwrap_or_else(|| panic!("{line}: no text"));
                let flags = u32::from_str_radix(fields[3], 16).unwrap();
                let expected = match fields[5].strip_prefix('!') {
                    Some(error) => Err(error.parse().unwrap()),
                    None => Ok((hex_bytes(fields[5]), fields[6] == "used=1")),
                };
                assert_eq!(wide_to_multibyte(code_page, flags, text, Some(b'#')), expected, "{line}");
                calls += 1;
            }
            _ => {}
        }
    }
    assert_eq!(pairs, 598);
    assert!(calls > 600, "{calls}");
    // What the flags do together (the F lines of q and an acute, '#'
    // the default character): WC_DISCARDNS wins, then WC_DEFAULTCHAR.
    let q_acute = [0x71, 0x301, 0x78];
    let got = |flags: u32| wide_to_multibyte(1252, WC_COMPOSITECHECK | WC_NO_BEST_FIT_CHARS | flags, &q_acute, Some(b'#')).unwrap().0;
    assert_eq!(got(WC_DISCARDNS | WC_DEFAULTCHAR), b"qx");
    assert_eq!(got(WC_SEPCHARS | WC_DEFAULTCHAR), b"#x");
    assert_eq!(got(WC_SEPCHARS | WC_DISCARDNS | WC_DEFAULTCHAR), b"qx");
    assert_eq!(got(WC_SEPCHARS), b"q#x");
}

/// #838: MultiByteToWideChar with MB_COMPOSITE answers as Windows did
/// (the F lines' "mb-" calls in the code pages OTW has and UTF-8): a
/// character taken apart as its letter and marks, with the other
/// flags too, UTF-8 not at all; the size asked for; through a
/// terminator; and each buffer too small: ERROR_INSUFFICIENT_BUFFER
/// with what fits written, but for a buffer that ends among the
/// units of the text's last character, which is no error.
#[test]
fn multi_byte_to_wide_char_decomposes_as_windows_does() {
    let ctx = ApiContext::default();
    let mut guest = Guest { ctx, m: Sparse::new(4), x64: false, lines: Vec::new() };
    let mut texts: std::collections::HashMap<&str, Vec<u8>> = std::collections::HashMap::new();
    let mut sizes: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let (mut calls, mut small) = (0, 0);
    for line in COMPOSE_WINDOWS.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.first().copied() {
            Some("M") => {
                texts.insert(fields[1], hex_bytes(fields[4]));
            }
            Some("F") if fields[1].starts_with("mb-") => {
                let code_page: u32 = fields[2].parse().unwrap();
                if !MEASURED_PAGES.contains(&code_page) && code_page != CP_UTF8 && crate::win32::unicode::dbcs(code_page).is_none() {
                    continue;
                }
                let name = fields[1].trim_start_matches("mb-");
                let (name, kind) = match name.rsplit_once('-') {
                    Some((text, kind)) if kind == "size" || kind == "small" || kind == "nul" || kind.starts_with("room") || kind.starts_with("plainroom") => (text, kind),
                    _ => (name, ""),
                };
                let bytes = texts.get(name).unwrap_or_else(|| panic!("{line}: no text")).clone();
                let flags = u32::from_str_radix(fields[3], 16).unwrap();
                guest.m.write_bytes(TEXT, &[&bytes[..], &[0]].concat()).unwrap();
                guest.clear();
                let rest = &fields[5..];
                let buffer = |guest: &mut Guest, units: usize| -> Vec<u16> { guest.out(2 * units).chunks_exact(2).map(|u| u16::from_le_bytes([u[0], u[1]])).collect() };
                match kind {
                    "" => {
                        let (got, error) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, bytes.len() as u32, OUT, 32]);
                        match rest[0].strip_prefix('!') {
                            Some(expected) => assert_eq!((got, error), (0, expected.parse().unwrap()), "{line}"),
                            None => assert_eq!(buffer(&mut guest, got as usize), hex_units(&rest.join(" ")), "{line}"),
                        }
                    }
                    "size" => {
                        let (got, _) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, bytes.len() as u32, 0, 0]);
                        assert_eq!(got, rest[0].parse::<u32>().unwrap(), "{line}");
                        sizes.insert(name, got as usize);
                    }
                    "nul" => {
                        let (got, _) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, u32::MAX, OUT, 32]);
                        assert_eq!(got, rest[0].parse::<u32>().unwrap(), "{line}");
                        assert_eq!(buffer(&mut guest, got as usize), hex_units(&rest[2..].join(" ")), "{line}");
                    }
                    _ if kind.starts_with("plainroom") => {
                        // #935: "ret 0 error 122 : the buffer" (CCCC
                        // before the call), with room for N units,
                        // fewer than the text has, and no
                        // MB_COMPOSITE: what fits is written.
                        let room: usize = kind["plainroom".len()..].parse().unwrap();
                        let expected = hex_units(&rest[5..].join(" "));
                        guest.m.write_bytes(OUT, &vec![0xCC; 2 * expected.len()]).unwrap();
                        let (got, error) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, bytes.len() as u32, OUT, room as u32]);
                        assert_eq!((got, error), (rest[1].parse().unwrap(), rest[3].parse().unwrap()), "{line}");
                        assert_eq!(buffer(&mut guest, expected.len()), expected, "{line}");
                        small += 1;
                    }
                    _ => {
                        // "ret R error E : the buffer", with room for
                        // one unit less than needed or for N units.
                        let size = sizes[name];
                        let room = kind.strip_prefix("room").map_or(size - 1, |n| n.parse().unwrap());
                        let (got, error) = guest.call_clean("KERNEL32.dll", "MultiByteToWideChar", &[code_page, flags, TEXT, bytes.len() as u32, OUT, room as u32]);
                        assert_eq!((got, error), (rest[1].parse().unwrap(), rest[3].parse().unwrap()), "{line}");
                        assert_eq!(buffer(&mut guest, size), hex_units(&rest[5..].join(" ")), "{line}");
                    }
                }
                calls += 1;
            }
            _ => {}
        }
    }
    assert!(calls > 150, "{calls}");
    assert!(small > 40, "{small}");
}
