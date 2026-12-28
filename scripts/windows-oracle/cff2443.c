/* What GDI and DirectWrite answer for an OpenType font with CFF outlines
 * (#2443). The font is OTW's own: the sample that
 * crates/otw-win32-core/src/win32/fonts/cff/build.rs makes in memory
 * (`sample()`: eight glyphs, one per charstring operator group), here as
 * the same bytes (a unit test compares the two). No font file is read.
 *
 * Built as C++ (cl /TP: dwrite.h is C++ only). Prints numbers only:
 *
 *   mem ADDED COUNT / file ADDED         AddFontMemResourceEx, and the same
 *                                        bytes as a private file
 *   enum WHERE N                         EnumFontFamiliesExW for the family
 *   enumface FONTTYPE NTMFLAGS LFPITCH TMPITCH HEIGHT WEIGHT CHARSET
 *   font H FACE                          CreateFontW(H); FACE: GetTextFace
 *                                        is the family (1)
 *   tm H 20 numbers                      TEXTMETRICW in its order
 *   otm H SIZE then its numbers          OUTLINETEXTMETRICW (strings as
 *                                        their lengths)
 *   data H TABLE SIZE SUM                GetFontData (TABLE 0: the file)
 *   info H LANGINFO RANGES KERN
 *   char H CODE GLYPH W32 A B C FA FB FC EXTENTX EXTENTY
 *   ggo H GLYPH FORMAT RESULT BBX BBY OX OY INCX INCY
 *   poly CB TYPE X Y                     a TTPOLYGONHEADER (FIXED as 16.16)
 *   curve TYPE N X Y ...                 a TTPOLYCURVE
 *   row HEX                              a bitmap's row
 *   ink H QUALITY CODE LEFT TOP RIGHT BOTTOM COUNT   TextOutW at (20, 20)
 *   dw ...                               DirectWrite: see each line below
 */
#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <stdio.h>
#include <string.h>

static const unsigned char FONT[] = {
/* FONT BEGIN */
0x4f,0x54,0x54,0x4f,0x00,0x09,0x00,0x80,0x00,0x03,0x00,0x10,0x43,0x46,0x46,0x20,0x5e,0x7a,0x0e,0x08,
0x00,0x00,0x00,0x9c,0x00,0x00,0x01,0x5a,0x4f,0x53,0x2f,0x32,0x67,0x47,0x5b,0xe0,0x00,0x00,0x01,0xf8,
0x00,0x00,0x00,0x60,0x63,0x6d,0x61,0x70,0x01,0x64,0x01,0xe2,0x00,0x00,0x02,0x58,0x00,0x00,0x00,0x5c,
0x68,0x65,0x61,0x64,0x62,0xff,0x43,0x6f,0x00,0x00,0x02,0xb4,0x00,0x00,0x00,0x36,0x68,0x68,0x65,0x61,
0x06,0x38,0x01,0xfd,0x00,0x00,0x02,0xec,0x00,0x00,0x00,0x24,0x68,0x6d,0x74,0x78,0x10,0x68,0x02,0x6c,
0x00,0x00,0x03,0x10,0x00,0x00,0x00,0x20,0x6d,0x61,0x78,0x70,0x00,0x08,0x50,0x00,0x00,0x00,0x03,0x30,
0x00,0x00,0x00,0x06,0x6e,0x61,0x6d,0x65,0x0f,0x55,0x25,0xe7,0x00,0x00,0x03,0x38,0x00,0x00,0x00,0xea,
0x70,0x6f,0x73,0x74,0xff,0x9f,0x00,0x32,0x00,0x00,0x04,0x24,0x00,0x00,0x00,0x20,0x01,0x00,0x04,0x02,
0x00,0x01,0x02,0x00,0x01,0x00,0x0d,0x4f,0x54,0x57,0x43,0x66,0x66,0x53,0x61,0x6d,0x70,0x6c,0x65,0x00,
0x01,0x02,0x00,0x01,0x00,0x20,0x8b,0xfb,0x8e,0xfa,0x7c,0xfa,0x18,0x05,0x1d,0x00,0x00,0x00,0x52,0x0f,
0x1d,0x00,0x00,0x00,0x61,0x11,0x1d,0x00,0x00,0x00,0x12,0x1d,0x00,0x00,0x01,0x3d,0x12,0x00,0x00,0x00,
0x02,0x02,0x00,0x01,0x00,0x07,0x00,0x0b,0xf7,0xc0,0x07,0x21,0x1d,0x0b,0xfb,0x5c,0x06,0x0b,0x00,0x00,
0x22,0x00,0x23,0x00,0x24,0x00,0x25,0x00,0xab,0x00,0x7d,0x00,0x01,0x00,0x08,0x02,0x00,0x01,0x00,0x17,
0x00,0x2f,0x00,0x62,0x00,0xa0,0x00,0xb3,0x00,0xba,0x00,0xc5,0x00,0xc8,0xef,0x8b,0x15,0xf7,0xc0,0xf9,
0x50,0xfb,0xc0,0x06,0xbd,0xfd,0x1e,0x15,0xf8,0xec,0xf7,0x5c,0xfc,0xec,0x07,0x0e,0xef,0x8b,0x8b,0x15,
0xef,0x06,0xf7,0x5c,0xf8,0x88,0x05,0xf7,0x5c,0xfc,0x88,0x05,0xef,0x06,0xfb,0xc0,0xf9,0x50,0x05,0x0e,
0xbd,0x8b,0x15,0xef,0x8b,0xef,0xbd,0xbd,0xef,0x08,0xbd,0xa9,0xc7,0xdb,0x1f,0xd1,0x63,0xc7,0x4f,0x1e,
0x4f,0x63,0x9f,0x59,0x1b,0xc7,0x6d,0xb3,0xbd,0x1a,0x77,0xa9,0x6d,0x9f,0x77,0x81,0x81,0x27,0x18,0x95,
0xfb,0x5c,0x90,0x27,0x95,0x27,0x90,0xfb,0x16,0x19,0x0e,0x59,0xef,0x16,0xbd,0xbd,0x9f,0xbd,0xbd,0xbd,
0xbd,0x0c,0x22,0x8b,0xef,0x05,0x77,0xa9,0x6d,0x9f,0x59,0x8b,0x59,0x8b,0x6d,0x77,0x77,0x6d,0xbd,0x0c,
0x23,0x8b,0xef,0x05,0xa9,0x9f,0xa9,0x95,0xb3,0xb3,0xa9,0x81,0xa9,0x0c,0x24,0x8b,0xef,0x05,0x6d,0x9f,
0x6d,0x95,0x63,0x8b,0x63,0x8b,0x6d,0x81,0xfb,0x16,0x0c,0x25,0x0e,0x8b,0xbd,0x12,0xef,0xbd,0x13,0xc0,
0x14,0x80,0xef,0x8b,0x15,0x20,0x0a,0x13,0x40,0x20,0x1d,0x0e,0xef,0x8b,0xef,0xcc,0xf7,0x56,0x0e,0xf7,
0xc0,0xf8,0xec,0x15,0xef,0x06,0x59,0xef,0x05,0x0e,0xfb,0xf2,0x0e,0x1d,0x00,0x00,0x01,0xf4,0x14,0x1d,
0x00,0x00,0x02,0x58,0x15,0x1d,0x00,0x00,0x00,0x12,0x13,0x00,0x01,0x02,0x00,0x01,0x00,0x05,0xf7,0x5c,
0x06,0x0b,0x00,0x00,0x00,0x03,0x01,0xf4,0x01,0x90,0x00,0x05,0x00,0x00,0x02,0x8a,0x02,0x58,0x00,0x00,
0x00,0x4b,0x02,0x8a,0x02,0x58,0x00,0x00,0x01,0x5e,0x00,0x32,0x00,0xfa,0x00,0x00,0x00,0x00,0x00,0x00,
0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x01,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
0x00,0x00,0x4f,0x54,0x57,0x20,0x00,0x40,0x00,0x20,0x00,0xc1,0x03,0x20,0xff,0x38,0x00,0x5a,0x03,0x20,
0x00,0xc8,0x00,0x00,0x00,0x01,0x00,0x00,0x00,0x00,0x01,0xf4,0x02,0xbc,0x00,0x00,0x00,0x20,0x00,0x00,
0x00,0x00,0x00,0x01,0x00,0x03,0x00,0x01,0x00,0x00,0x00,0x0c,0x00,0x04,0x00,0x50,0x00,0x00,0x00,0x10,
0x00,0x10,0x00,0x03,0x00,0x00,0x00,0x20,0x00,0x41,0x00,0x42,0x00,0x43,0x00,0x44,0x00,0xb4,0x00,0xc1,
0xff,0xff,0x00,0x00,0x00,0x20,0x00,0x41,0x00,0x42,0x00,0x43,0x00,0x44,0x00,0xb4,0x00,0xc1,0xff,0xff,
0xff,0xe7,0xff,0xc0,0xff,0xc0,0xff,0xc0,0xff,0xc0,0xff,0x52,0xff,0x44,0x00,0x01,0x00,0x00,0x00,0x00,
0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x01,0x00,0x00,0x00,0x01,0x00,0x00,
0x47,0x59,0x80,0x55,0x5f,0x0f,0x3c,0xf5,0x00,0x03,0x03,0xe8,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0xff,0x06,0x03,0xe8,0x03,0x84,0x00,0x00,0x00,0x08,
0x00,0x02,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x01,0x00,0x00,0x03,0x20,0xff,0x38,0x00,0x5a,0x02,0xbc,
0x00,0x00,0x00,0x00,0x02,0xbc,0x00,0x01,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
0x00,0x00,0x00,0x08,0x01,0xf4,0x00,0x64,0x02,0xbc,0x00,0x00,0x01,0xf4,0x00,0x14,0x02,0x26,0x00,0x64,
0x01,0xf4,0x00,0x64,0x02,0xbc,0x00,0x00,0x01,0xf4,0x01,0x2c,0x00,0xfa,0x00,0x00,0x00,0x00,0x50,0x00,
0x00,0x08,0x00,0x00,0x00,0x00,0x00,0x06,0x00,0x4e,0x00,0x03,0x00,0x01,0x04,0x09,0x00,0x01,0x00,0x1c,
0x00,0x00,0x00,0x03,0x00,0x01,0x04,0x09,0x00,0x02,0x00,0x0e,0x00,0x1c,0x00,0x03,0x00,0x01,0x04,0x09,
0x00,0x03,0x00,0x24,0x00,0x2a,0x00,0x03,0x00,0x01,0x04,0x09,0x00,0x04,0x00,0x1c,0x00,0x4e,0x00,0x03,
0x00,0x01,0x04,0x09,0x00,0x05,0x00,0x1a,0x00,0x6a,0x00,0x03,0x00,0x01,0x04,0x09,0x00,0x06,0x00,0x18,
0x00,0x84,0x00,0x4f,0x00,0x54,0x00,0x57,0x00,0x20,0x00,0x43,0x00,0x66,0x00,0x66,0x00,0x20,0x00,0x53,
0x00,0x61,0x00,0x6d,0x00,0x70,0x00,0x6c,0x00,0x65,0x00,0x52,0x00,0x65,0x00,0x67,0x00,0x75,0x00,0x6c,
0x00,0x61,0x00,0x72,0x00,0x4f,0x00,0x54,0x00,0x57,0x00,0x3a,0x00,0x4f,0x00,0x54,0x00,0x57,0x00,0x20,
0x00,0x43,0x00,0x66,0x00,0x66,0x00,0x20,0x00,0x53,0x00,0x61,0x00,0x6d,0x00,0x70,0x00,0x6c,0x00,0x65,
0x00,0x4f,0x00,0x54,0x00,0x57,0x00,0x20,0x00,0x43,0x00,0x66,0x00,0x66,0x00,0x20,0x00,0x53,0x00,0x61,
0x00,0x6d,0x00,0x70,0x00,0x6c,0x00,0x65,0x00,0x56,0x00,0x65,0x00,0x72,0x00,0x73,0x00,0x69,0x00,0x6f,
0x00,0x6e,0x00,0x20,0x00,0x31,0x00,0x2e,0x00,0x30,0x00,0x30,0x00,0x30,0x00,0x4f,0x00,0x54,0x00,0x57,
0x00,0x43,0x00,0x66,0x00,0x66,0x00,0x53,0x00,0x61,0x00,0x6d,0x00,0x70,0x00,0x6c,0x00,0x65,0x00,0x00,
0x00,0x03,0x00,0x00,0x00,0x00,0x00,0x00,0xff,0x9c,0x00,0x32,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
/* FONT END */
};

static const WCHAR FAMILY[] = L"OTW Cff Sample";
static const WCHAR CHARS[] = {0x41, 0x42, 0x43, 0x44, 0xC1, 0xB4, 0x20, 0x5A};
#define GLYPHS 8

static int enumerated;

static int CALLBACK each_face(const LOGFONTW *lf, const TEXTMETRICW *tm, DWORD type, LPARAM param)
{
    const NEWTEXTMETRICEXW *ntm = (const NEWTEXTMETRICEXW *)tm;
    (void)param;
    enumerated++;
    printf("enumface %lu %08lx %u %u %ld %ld %u\n", (unsigned long)type, (unsigned long)ntm->ntmTm.ntmFlags, lf->lfPitchAndFamily,
           tm->tmPitchAndFamily, (long)lf->lfHeight, (long)lf->lfWeight, lf->lfCharSet);
    return 1;
}

static void enumerate(HDC dc, int where)
{
    LOGFONTW lf;
    memset(&lf, 0, sizeof lf);
    lf.lfCharSet = DEFAULT_CHARSET;
    lstrcpyW(lf.lfFaceName, FAMILY);
    enumerated = 0;
    EnumFontFamiliesExW(dc, &lf, each_face, 0, 0);
    printf("enum %d %d\n", where, enumerated);
}

static long fx(FIXED f)
{
    return (long)f.value * 65536 + f.fract;
}

static void outline(HDC dc, int height, int glyph, UINT format)
{
    static unsigned char buffer[1 << 16];
    GLYPHMETRICS gm;
    MAT2 mat = {{0, 1}, {0, 0}, {0, 0}, {0, 1}};
    DWORD size, at;
    UINT kind = format & 0xFF;
    memset(&gm, 0, sizeof gm);
    size = GetGlyphOutlineW(dc, glyph, format | GGO_GLYPH_INDEX, &gm, sizeof buffer, kind == GGO_METRICS ? NULL : buffer, &mat);
    printf("ggo %d %d %u %ld %u %u %ld %ld %d %d\n", height, glyph, format, (long)size, gm.gmBlackBoxX, gm.gmBlackBoxY, (long)gm.gmptGlyphOrigin.x,
           (long)gm.gmptGlyphOrigin.y, gm.gmCellIncX, gm.gmCellIncY);
    if (size == GDI_ERROR || size > sizeof buffer)
        return;
    if (kind == GGO_NATIVE || kind == GGO_BEZIER) {
        for (at = 0; at + sizeof(TTPOLYGONHEADER) <= size;) {
            TTPOLYGONHEADER *poly = (TTPOLYGONHEADER *)(buffer + at);
            DWORD end = at + poly->cb, p = at + sizeof(TTPOLYGONHEADER);
            printf("poly %lu %lu %ld %ld\n", (unsigned long)poly->cb, (unsigned long)poly->dwType, fx(poly->pfxStart.x), fx(poly->pfxStart.y));
            if (poly->cb < sizeof(TTPOLYGONHEADER) || end > size)
                break;
            while (p + 4 <= end) {
                TTPOLYCURVE *curve = (TTPOLYCURVE *)(buffer + p);
                int i;
                printf("curve %u %u", curve->wType, curve->cpfx);
                for (i = 0; i < curve->cpfx; i++)
                    printf(" %ld %ld", fx(curve->apfx[i].x), fx(curve->apfx[i].y));
                printf("\n");
                p += 4 + curve->cpfx * sizeof(POINTFX);
            }
            at = end;
        }
    } else if ((kind == GGO_BITMAP || kind == GGO_GRAY8_BITMAP) && height > -200 && gm.gmBlackBoxY) {
        DWORD pitch = size / gm.gmBlackBoxY, y, x;
        for (y = 0; y < gm.gmBlackBoxY && pitch <= 64; y++) {
            printf("row ");
            for (x = 0; x < pitch; x++)
                printf("%02x", buffer[y * pitch + x]);
            printf("\n");
        }
    }
}

static void ink(int height, int quality)
{
    BITMAPINFO bi;
    void *bits = NULL;
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bitmap;
    HFONT font;
    int k, x, y;
    const int side = 200;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = side;
    bi.bmiHeader.biHeight = -side;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bitmap = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &bits, NULL, 0);
    SelectObject(dc, bitmap);
    font = CreateFontW(height, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, (DWORD)quality, 0, FAMILY);
    SelectObject(dc, font);
    for (k = 0; k < 6; k++) {
        RECT all = {0, 0, side, side};
        int left = side, top = side, right = -1, bottom = -1, count = 0;
        FillRect(dc, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
        TextOutW(dc, 20, 20, &CHARS[k], 1);
        GdiFlush();
        for (y = 0; y < side; y++)
            for (x = 0; x < side; x++)
                if ((((DWORD *)bits)[y * side + x] & 0xFFFFFF) != 0xFFFFFF) {
                    count++;
                    if (x < left) left = x;
                    if (x > right) right = x;
                    if (y < top) top = y;
                    if (y > bottom) bottom = y;
                }
        printf("ink %d %d %u %d %d %d %d %d\n", height, quality, CHARS[k], left, top, right, bottom, count);
    }
    DeleteObject(font);
    DeleteDC(dc);
    DeleteObject(bitmap);
}

static void gdi_font(HDC dc, int height)
{
    static unsigned char buffer[1 << 16];
    static const DWORD tables[] = {0, 0x20464643 /* CFF */, 0x66796c67 /* glyf */, 0x64616568 /* head */, 0x66637474 /* ttcf */};
    HFONT font = CreateFontW(height, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, FAMILY);
    HGDIOBJ old = SelectObject(dc, font);
    WCHAR face[64] = {0};
    TEXTMETRICW tm;
    UINT need, k;
    int g;
    GetTextFaceW(dc, 64, face);
    printf("font %d %d\n", height, lstrcmpW(face, FAMILY) == 0);
    memset(&tm, 0, sizeof tm);
    GetTextMetricsW(dc, &tm);
    printf("tm %d %ld %ld %ld %ld %ld %ld %ld %ld %ld %ld %ld %u %u %u %u %u %u %u %u %u\n", height, (long)tm.tmHeight, (long)tm.tmAscent,
           (long)tm.tmDescent, (long)tm.tmInternalLeading, (long)tm.tmExternalLeading, (long)tm.tmAveCharWidth, (long)tm.tmMaxCharWidth,
           (long)tm.tmWeight, (long)tm.tmOverhang, (long)tm.tmDigitizedAspectX, (long)tm.tmDigitizedAspectY, tm.tmFirstChar, tm.tmLastChar,
           tm.tmDefaultChar, tm.tmBreakChar, tm.tmItalic, tm.tmUnderlined, tm.tmStruckOut, tm.tmPitchAndFamily, tm.tmCharSet);
    need = GetOutlineTextMetricsW(dc, 0, NULL);
    printf("otm %d %u", height, need);
    if (need && need <= sizeof buffer) {
        OUTLINETEXTMETRICW *o = (OUTLINETEXTMETRICW *)buffer;
        const BYTE *panose = (const BYTE *)&o->otmPanoseNumber;
        GetOutlineTextMetricsW(dc, need, o);
        printf(" %u", o->otmSize);
        for (k = 0; k < 10; k++)
            printf(" %u", panose[k]);
        printf(" %u %u %d %d %d %u %d %d %u %u %u", o->otmfsSelection, o->otmfsType, o->otmsCharSlopeRise, o->otmsCharSlopeRun, o->otmItalicAngle,
               o->otmEMSquare, o->otmAscent, o->otmDescent, o->otmLineGap, o->otmsCapEmHeight, o->otmsXHeight);
        printf(" %ld %ld %ld %ld %d %d %u %u", (long)o->otmrcFontBox.left, (long)o->otmrcFontBox.top, (long)o->otmrcFontBox.right,
               (long)o->otmrcFontBox.bottom, o->otmMacAscent, o->otmMacDescent, o->otmMacLineGap, o->otmusMinimumPPEM);
        printf(" %ld %ld %ld %ld %ld %ld %ld %ld %u %d %d %d", (long)o->otmptSubscriptSize.x, (long)o->otmptSubscriptSize.y, (long)o->otmptSubscriptOffset.x,
               (long)o->otmptSubscriptOffset.y, (long)o->otmptSuperscriptSize.x, (long)o->otmptSuperscriptSize.y, (long)o->otmptSuperscriptOffset.x,
               (long)o->otmptSuperscriptOffset.y, o->otmsStrikeoutSize, o->otmsStrikeoutPosition, o->otmsUnderscoreSize, o->otmsUnderscorePosition);
        printf(" %d %d %d %d", lstrlenW((WCHAR *)(buffer + (size_t)o->otmpFamilyName)), lstrlenW((WCHAR *)(buffer + (size_t)o->otmpFaceName)),
               lstrlenW((WCHAR *)(buffer + (size_t)o->otmpStyleName)), lstrlenW((WCHAR *)(buffer + (size_t)o->otmpFullName)));
    }
    printf("\n");
    for (k = 0; k < sizeof tables / sizeof tables[0]; k++) {
        DWORD size = GetFontData(dc, tables[k], 0, NULL, 0), sum = 0, i;
        if (size != GDI_ERROR && size <= sizeof buffer && GetFontData(dc, tables[k], 0, buffer, size) == size)
            for (i = 0; i < size; i++)
                sum += buffer[i];
        printf("data %d %08lx %ld %lu\n", height, (unsigned long)tables[k], (long)size, (unsigned long)sum);
    }
    printf("info %d %08lx %lu %lu\n", height, (unsigned long)GetFontLanguageInfo(dc), (unsigned long)GetFontUnicodeRanges(dc, NULL),
           (unsigned long)GetKerningPairsW(dc, 0, NULL));
    for (k = 0; k < GLYPHS; k++) {
        WORD glyph = 0;
        INT width = 0;
        ABC abc = {0, 0, 0};
        ABCFLOAT abcf = {0, 0, 0};
        SIZE extent = {0, 0};
        GetGlyphIndicesW(dc, &CHARS[k], 1, &glyph, GGI_MARK_NONEXISTING_GLYPHS);
        GetCharWidth32W(dc, CHARS[k], CHARS[k], &width);
        GetCharABCWidthsW(dc, CHARS[k], CHARS[k], &abc);
        GetCharABCWidthsFloatW(dc, CHARS[k], CHARS[k], &abcf);
        GetTextExtentPoint32W(dc, &CHARS[k], 1, &extent);
        printf("char %d %u %u %d %d %u %d %.4f %.4f %.4f %ld %ld\n", height, CHARS[k], glyph, width, abc.abcA, abc.abcB, abc.abcC, abcf.abcfA, abcf.abcfB,
               abcf.abcfC, (long)extent.cx, (long)extent.cy);
    }
    for (g = 0; g < GLYPHS; g++) {
        static const UINT formats[] = {GGO_METRICS,      GGO_METRICS | GGO_UNHINTED, GGO_BITMAP, GGO_GRAY8_BITMAP, GGO_NATIVE,
                                       GGO_NATIVE | GGO_UNHINTED, GGO_BEZIER,                 GGO_BEZIER | GGO_UNHINTED};
        for (k = 0; k < sizeof formats / sizeof formats[0]; k++)
            outline(dc, height, g, formats[k]);
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

/* DirectWrite: the same bytes through a loader of the probe's own. */
struct Stream : IDWriteFontFileStream {
    LONG refs;
    Stream() : refs(1) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out)
    {
        if (iid == __uuidof(IUnknown) || iid == __uuidof(IDWriteFontFileStream)) {
            *out = this;
            AddRef();
            return S_OK;
        }
        *out = NULL;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() { return InterlockedIncrement(&refs); }
    ULONG STDMETHODCALLTYPE Release() { return InterlockedDecrement(&refs); }
    HRESULT STDMETHODCALLTYPE ReadFileFragment(void const **start, UINT64 offset, UINT64 size, void **context)
    {
        *context = NULL;
        if (offset > sizeof FONT || size > sizeof FONT - offset) {
            *start = NULL;
            return E_FAIL;
        }
        *start = FONT + offset;
        return S_OK;
    }
    void STDMETHODCALLTYPE ReleaseFileFragment(void *) {}
    HRESULT STDMETHODCALLTYPE GetFileSize(UINT64 *size)
    {
        *size = sizeof FONT;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE GetLastWriteTime(UINT64 *time)
    {
        *time = 0;
        return S_OK;
    }
};

struct Loader : IDWriteFontFileLoader {
    Stream stream;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out)
    {
        if (iid == __uuidof(IUnknown) || iid == __uuidof(IDWriteFontFileLoader)) {
            *out = this;
            return S_OK;
        }
        *out = NULL;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() { return 2; }
    ULONG STDMETHODCALLTYPE Release() { return 1; }
    HRESULT STDMETHODCALLTYPE CreateStreamFromKey(void const *, UINT32, IDWriteFontFileStream **out)
    {
        stream.AddRef();
        *out = &stream;
        return S_OK;
    }
};

/*   dw fill MODE / dw flags F / dw begin X Y HOLLOW / dw lines N X Y ... /
 *   dw beziers N X1 Y1 X2 Y2 X3 Y3 ... / dw end CLOSED / dw close */
struct Sink : IDWriteGeometrySink {
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out)
    {
        if (iid == __uuidof(IUnknown) || iid == __uuidof(ID2D1SimplifiedGeometrySink)) {
            *out = this;
            return S_OK;
        }
        *out = NULL;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() { return 2; }
    ULONG STDMETHODCALLTYPE Release() { return 1; }
    void STDMETHODCALLTYPE SetFillMode(D2D1_FILL_MODE mode) { printf("dw fill %d\n", (int)mode); }
    void STDMETHODCALLTYPE SetSegmentFlags(D2D1_PATH_SEGMENT flags) { printf("dw flags %d\n", (int)flags); }
    void STDMETHODCALLTYPE BeginFigure(D2D1_POINT_2F at, D2D1_FIGURE_BEGIN begin) { printf("dw begin %.4f %.4f %d\n", at.x, at.y, (int)begin); }
    void STDMETHODCALLTYPE AddLines(const D2D1_POINT_2F *points, UINT32 count)
    {
        UINT32 i;
        printf("dw lines %u", count);
        for (i = 0; i < count; i++)
            printf(" %.4f %.4f", points[i].x, points[i].y);
        printf("\n");
    }
    void STDMETHODCALLTYPE AddBeziers(const D2D1_BEZIER_SEGMENT *beziers, UINT32 count)
    {
        UINT32 i;
        printf("dw beziers %u", count);
        for (i = 0; i < count; i++)
            printf(" %.4f %.4f %.4f %.4f %.4f %.4f", beziers[i].point1.x, beziers[i].point1.y, beziers[i].point2.x, beziers[i].point2.y, beziers[i].point3.x,
                   beziers[i].point3.y);
        printf("\n");
    }
    void STDMETHODCALLTYPE EndFigure(D2D1_FIGURE_END end) { printf("dw end %d\n", (int)end); }
    HRESULT STDMETHODCALLTYPE Close()
    {
        printf("dw close\n");
        return S_OK;
    }
};

static void directwrite(void)
{
    static Loader loader;
    static Sink sink;
    static const UINT32 tags[] = {DWRITE_MAKE_OPENTYPE_TAG('C', 'F', 'F', ' '), DWRITE_MAKE_OPENTYPE_TAG('g', 'l', 'y', 'f'),
                                  DWRITE_MAKE_OPENTYPE_TAG('h', 'e', 'a', 'd')};
    static const FLOAT sizes[] = {1000.0f, 16.0f};
    static const FLOAT modes[] = {8.0f, 12.0f, 16.0f, 20.0f, 100.0f};
    IDWriteFactory *factory = NULL;
    IDWriteFontFile *file = NULL;
    IDWriteFontFace *face = NULL, *other = NULL;
    IDWriteRenderingParams *params = NULL;
    BOOL supported = FALSE;
    DWRITE_FONT_FILE_TYPE file_type = DWRITE_FONT_FILE_TYPE_UNKNOWN;
    DWRITE_FONT_FACE_TYPE face_type = DWRITE_FONT_FACE_TYPE_UNKNOWN;
    UINT32 faces = 0, codes[GLYPHS], k;
    UINT16 glyphs[GLYPHS], all[GLYPHS];
    DWRITE_FONT_METRICS fm;
    DWRITE_GLYPH_METRICS gm[GLYPHS];
    HRESULT hr;
    /* dw factory HR / dw file HR / dw analyze HR SUPPORTED FILETYPE FACETYPE FACES */
    hr = DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED, __uuidof(IDWriteFactory), (IUnknown **)&factory);
    printf("dw factory %08lx\n", (unsigned long)hr);
    if (FAILED(hr))
        return;
    factory->RegisterFontFileLoader(&loader);
    hr = factory->CreateCustomFontFileReference("k", 1, &loader, &file);
    printf("dw file %08lx\n", (unsigned long)hr);
    if (FAILED(hr))
        return;
    hr = file->Analyze(&supported, &file_type, &face_type, &faces);
    printf("dw analyze %08lx %d %d %d %u\n", (unsigned long)hr, supported, (int)file_type, (int)face_type, faces);
    /* dw create TYPE HR: as the type Analyze gave, and as a TrueType face */
    hr = factory->CreateFontFace(DWRITE_FONT_FACE_TYPE_TRUETYPE, 1, &file, 0, DWRITE_FONT_SIMULATIONS_NONE, &other);
    printf("dw create %d %08lx\n", (int)DWRITE_FONT_FACE_TYPE_TRUETYPE, (unsigned long)hr);
    if (SUCCEEDED(hr) && other) {
        printf("dw othertype %d\n", (int)other->GetType());
        other->Release();
    }
    hr = factory->CreateFontFace(face_type, 1, &file, 0, DWRITE_FONT_SIMULATIONS_NONE, &face);
    printf("dw create %d %08lx\n", (int)face_type, (unsigned long)hr);
    if (FAILED(hr) || !face)
        return;
    /* dw face TYPE INDEX SIMULATIONS SYMBOL GLYPHS */
    printf("dw face %d %u %d %d %u\n", (int)face->GetType(), face->GetIndex(), (int)face->GetSimulations(), face->IsSymbolFont(), face->GetGlyphCount());
    /* dw metrics: DWRITE_FONT_METRICS in its order */
    face->GetMetrics(&fm);
    printf("dw metrics %u %u %u %d %u %u %d %d %d %u\n", fm.designUnitsPerEm, fm.ascent, fm.descent, fm.lineGap, fm.capHeight, fm.xHeight, fm.underlinePosition,
           fm.underlineThickness, fm.strikethroughPosition, fm.strikethroughThickness);
    for (k = 0; k < GLYPHS; k++) {
        codes[k] = CHARS[k];
        all[k] = (UINT16)k;
    }
    /* dw glyphs: the glyph of each of CHARS */
    face->GetGlyphIndices(codes, GLYPHS, glyphs);
    printf("dw glyphs");
    for (k = 0; k < GLYPHS; k++)
        printf(" %u", glyphs[k]);
    printf("\n");
    /* dw design GLYPH: DWRITE_GLYPH_METRICS in its order */
    hr = face->GetDesignGlyphMetrics(all, GLYPHS, gm, FALSE);
    for (k = 0; k < GLYPHS && SUCCEEDED(hr); k++)
        printf("dw design %u %d %u %d %d %u %d %d\n", k, gm[k].leftSideBearing, gm[k].advanceWidth, gm[k].rightSideBearing, gm[k].topSideBearing,
               gm[k].advanceHeight, gm[k].bottomSideBearing, gm[k].verticalOriginY);
    /* dw gdi GLYPH: the same at 16 pixels per em, GDI-compatible */
    hr = face->GetGdiCompatibleGlyphMetrics(16.0f, 1.0f, NULL, FALSE, all, GLYPHS, gm, FALSE);
    for (k = 0; k < GLYPHS && SUCCEEDED(hr); k++)
        printf("dw gdi %u %d %u %d %d %u %d %d\n", k, gm[k].leftSideBearing, gm[k].advanceWidth, gm[k].rightSideBearing, gm[k].topSideBearing,
               gm[k].advanceHeight, gm[k].bottomSideBearing, gm[k].verticalOriginY);
    /* dw table TAG HR EXISTS SIZE */
    for (k = 0; k < sizeof tags / sizeof tags[0]; k++) {
        const void *data = NULL;
        UINT32 size = 0;
        void *context = NULL;
        BOOL exists = FALSE;
        hr = face->TryGetFontTable(tags[k], &data, &size, &context, &exists);
        printf("dw table %08lx %08lx %d %u\n", (unsigned long)tags[k], (unsigned long)hr, exists, size);
        if (SUCCEEDED(hr) && exists)
            face->ReleaseFontTable(context);
    }
    /* dw mode EM MODE: GetRecommendedRenderingMode, natural measuring */
    factory->CreateRenderingParams(&params);
    for (k = 0; k < sizeof modes / sizeof modes[0] && params; k++) {
        DWRITE_RENDERING_MODE mode = DWRITE_RENDERING_MODE_DEFAULT;
        hr = face->GetRecommendedRenderingMode(modes[k], 1.0f, DWRITE_MEASURING_MODE_NATURAL, params, &mode);
        printf("dw mode %.0f %08lx %d\n", modes[k], (unsigned long)hr, (int)mode);
    }
    /* dw outline EM GLYPH HR, after the sink's lines for it */
    for (k = 0; k < sizeof sizes / sizeof sizes[0]; k++) {
        UINT16 g;
        for (g = 0; g < GLYPHS; g++) {
            hr = face->GetGlyphRunOutline(sizes[k], &g, NULL, NULL, 1, FALSE, FALSE, &sink);
            printf("dw outline %.0f %u %08lx\n", sizes[k], g, (unsigned long)hr);
        }
    }
    face->Release();
    file->Release();
    factory->Release();
}

int main(void)
{
    static const int heights[] = {-1000, -100, -16, -12, 16, 0};
    HDC dc = CreateCompatibleDC(NULL);
    DWORD count = 0, written = 0;
    HANDLE added = AddFontMemResourceEx((void *)FONT, sizeof FONT, NULL, &count);
    WCHAR folder[MAX_PATH], path[MAX_PATH];
    HANDLE file;
    int k, in_file;
    printf("mem %d %lu\n", added != NULL, (unsigned long)count);
    enumerate(dc, 0);
    for (k = 0; k < (int)(sizeof heights / sizeof heights[0]); k++)
        gdi_font(dc, heights[k]);
    ink(-100, NONANTIALIASED_QUALITY);
    ink(-16, NONANTIALIASED_QUALITY);
    ink(-16, ANTIALIASED_QUALITY);
    if (added)
        RemoveFontMemResourceEx(added);
    /* The same bytes as a file of the process's own: enumerable. */
    GetTempPathW(MAX_PATH, folder);
    wsprintfW(path, L"%scff2443.otf", folder);
    file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(file, FONT, sizeof FONT, &written, NULL);
    CloseHandle(file);
    in_file = AddFontResourceExW(path, FR_PRIVATE, NULL);
    printf("file %d\n", in_file);
    enumerate(dc, 1);
    gdi_font(dc, -16);
    RemoveFontResourceExW(path, FR_PRIVATE, NULL);
    DeleteFileW(path);
    DeleteDC(dc);
    directwrite();
    return 0;
}
