/* The font GDI makes of a LOGFONT with no face name, or a name no font has
 * (#1252): for each lfPitchAndFamily (the families, fixed and variable
 * pitch) and each charset, the face GetTextFace answers and TEXTMETRIC at
 * lfHeight 0, -11, -16 and 13; then MS Shell Dlg and the vector fonts
 * (Modern, Roman, Script) with each charset at those heights. Only
 * Windows' own fonts: none is added.
 *
 *     cl /nologo /W3 hfont1252.c gdi32.lib
 *     hfont1252.exe > hfont1252.txt
 *
 * Lines:
 *   dpi N
 *   "FACE" pf PITCHANDFAMILY cs CHARSET h HEIGHT: face "GOT" tm HEIGHT
 *       ASCENT DESCENT INTERNAL EXTERNAL AVERAGE MAX PITCH CHARSET
 */
#include <windows.h>
#include <stdio.h>

static const wchar_t *NAMES[] = {L"", L"No Such Font 1252"};
static const wchar_t *NAMED[] = {L"MS Shell Dlg", L"Modern", L"Roman", L"Script"};
static const int PITCHES[] = {
    DEFAULT_PITCH | FF_DONTCARE, FF_ROMAN, FF_SWISS, FF_MODERN, FF_SCRIPT, FF_DECORATIVE,
    FIXED_PITCH, VARIABLE_PITCH, FIXED_PITCH | FF_ROMAN, FIXED_PITCH | FF_SWISS, VARIABLE_PITCH | FF_MODERN, VARIABLE_PITCH | FF_ROMAN,
};
static const int CHARSETS[] = {
    ANSI_CHARSET, DEFAULT_CHARSET, SYMBOL_CHARSET, MAC_CHARSET, SHIFTJIS_CHARSET, HANGEUL_CHARSET, JOHAB_CHARSET, GB2312_CHARSET,
    CHINESEBIG5_CHARSET, GREEK_CHARSET, TURKISH_CHARSET, VIETNAMESE_CHARSET, HEBREW_CHARSET, ARABIC_CHARSET, BALTIC_CHARSET,
    RUSSIAN_CHARSET, THAI_CHARSET, EASTEUROPE_CHARSET, OEM_CHARSET,
};
static const int HEIGHTS[] = {0, -11, -16, 13};

static void line(HDC dc, const wchar_t *name, int pitch, int charset, int height) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = FW_NORMAL;
    lf.lfCharSet = (BYTE)charset;
    lf.lfPitchAndFamily = (BYTE)pitch;
    wcscpy(lf.lfFaceName, name);
    HGDIOBJ old = SelectObject(dc, CreateFontIndirectW(&lf));
    wchar_t got[LF_FACESIZE] = L"";
    TEXTMETRICW tm;
    GetTextFaceW(dc, LF_FACESIZE, got);
    GetTextMetricsW(dc, &tm);
    printf("\"%ls\" pf %d cs %d h %d: face \"%ls\" tm %ld %ld %ld %ld %ld %ld %ld %d %d\n", name, pitch, charset, height, got, tm.tmHeight, tm.tmAscent,
           tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth, tm.tmMaxCharWidth, tm.tmPitchAndFamily, tm.tmCharSet);
    DeleteObject(SelectObject(dc, old));
}

int main(void) {
    HDC screen = GetDC(NULL);
    HDC dc = CreateCompatibleDC(screen);
    printf("dpi %d\n", GetDeviceCaps(dc, LOGPIXELSY));
    for (int n = 0; n < (int)(sizeof NAMES / sizeof NAMES[0]); n++)
        for (int p = 0; p < (int)(sizeof PITCHES / sizeof PITCHES[0]); p++)
            for (int c = 0; c < (int)(sizeof CHARSETS / sizeof CHARSETS[0]); c++)
                for (int h = 0; h < (int)(sizeof HEIGHTS / sizeof HEIGHTS[0]); h++)
                    line(dc, NAMES[n], PITCHES[p], CHARSETS[c], HEIGHTS[h]);
    for (int n = 0; n < (int)(sizeof NAMED / sizeof NAMED[0]); n++)
        for (int c = 0; c < (int)(sizeof CHARSETS / sizeof CHARSETS[0]); c++)
            for (int h = 0; h < (int)(sizeof HEIGHTS / sizeof HEIGHTS[0]); h++)
                line(dc, NAMED[n], 0, CHARSETS[c], HEIGHTS[h]);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
