/* gdi2210.c: what GDI's character width functions give for a font
 * selected into a DC (#2210). mintty (Git for Windows' terminal) sets
 * its cell width from GetCharWidthFloatW of 'A' times 16: OTW's answer
 * made its cells sixteen times too wide. Per font and character:
 * GetCharWidthFloatW/A, GetCharWidth32W, GetCharWidthW,
 * GetCharABCWidthsFloatW, GetCharABCWidthsW, and the font's
 * tmAveCharWidth, tmMaxCharWidth and tmHeight; in a memory DC and a
 * screen DC, at two sizes, and under MM_LOENGLISH.
 *
 * cl /nologo /W3 gdi2210.c gdi32.lib user32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "user32.lib")

static const WCHAR *FACES[] = { L"Lucida Console", L"Consolas", L"Courier New", L"Arial", L"Tahoma" };
static const UINT CHARS[] = { 'A', 'i', 'W', ' ', 0x3B1, 0x2500, 0x4E00 };

static void one(const char *dcname, HDC dc, const WCHAR *face, int height)
{
    HFONT font = CreateFontW(height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS, DEFAULT_QUALITY, FIXED_PITCH | FF_DONTCARE, face);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    WCHAR got[64] = L"";
    GetTextFaceW(dc, 64, got);
    printf("font %s %ls %d face=%ls tmHeight=%ld tmAveCharWidth=%ld tmMaxCharWidth=%ld\n", dcname, face, height, got,
        tm.tmHeight, tm.tmAveCharWidth, tm.tmMaxCharWidth);
    for (size_t i = 0; i < sizeof CHARS / sizeof CHARS[0]; i++) {
        UINT c = CHARS[i];
        float fw = -1, fa = -1;
        INT iw = -1, iw16 = -1;
        ABCFLOAT abcf = { -1, -1, -1 };
        ABC abc = { -1, 0, -1 };
        BOOL r1 = GetCharWidthFloatW(dc, c, c, &fw);
        BOOL r2 = c < 0x80 ? GetCharWidthFloatA(dc, c, c, &fa) : 0;
        BOOL r3 = GetCharWidth32W(dc, c, c, &iw);
        BOOL r4 = GetCharWidthW(dc, c, c, &iw16);
        BOOL r5 = GetCharABCWidthsFloatW(dc, c, c, &abcf);
        BOOL r6 = GetCharABCWidthsW(dc, c, c, &abc);
        printf("char %s %ls %d U+%04X floatW=%d:%.4f floatA=%d:%.4f width32=%d:%d width=%d:%d abcfloat=%d:%.4f,%.4f,%.4f abc=%d:%d,%u,%d\n",
            dcname, face, height, c, r1, fw, r2, fa, r3, iw, r4, iw16, r5, abcf.abcfA, abcf.abcfB, abcf.abcfC, r6,
            abc.abcA, abc.abcB, abc.abcC);
    }
    /* A range: the widths of 'A'..'D' in one call. */
    float range[4] = { -1, -1, -1, -1 };
    BOOL rr = GetCharWidthFloatW(dc, 'A', 'D', range);
    printf("range %s %ls %d ret=%d %.4f %.4f %.4f %.4f\n", dcname, face, height, rr, range[0], range[1], range[2], range[3]);
    SelectObject(dc, old);
    DeleteObject(font);
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    HDC mem = CreateCompatibleDC(NULL);
    HDC screen = GetDC(NULL);
    for (size_t f = 0; f < sizeof FACES / sizeof FACES[0]; f++) {
        one("mem", mem, FACES[f], -16);
        one("mem", mem, FACES[f], -32);
        one("screen", screen, FACES[f], -16);
    }
    /* The default font, nothing selected. */
    float fw = -1;
    INT iw = -1;
    BOOL r1 = GetCharWidthFloatW(mem, 'A', 'A', &fw);
    BOOL r2 = GetCharWidth32W(mem, 'A', 'A', &iw);
    printf("default floatW=%d:%.4f width32=%d:%d\n", r1, fw, r2, iw);
    /* A mapping mode other than MM_TEXT. */
    SetMapMode(mem, MM_LOENGLISH);
    one("loenglish", mem, L"Arial", -100);
    /* Bad calls. */
    SetLastError(0xDEADBEEF);
    BOOL r = GetCharWidthFloatW(mem, 'B', 'A', &fw);
    printf("bad reversed ret=%d last=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xDEADBEEF);
    r = GetCharWidthFloatW(mem, 'A', 'A', NULL);
    printf("bad nullbuffer ret=%d last=%lu\n", r, r ? 0 : GetLastError());
    SetLastError(0xDEADBEEF);
    r = GetCharWidthFloatW(NULL, 'A', 'A', &fw);
    printf("bad nulldc ret=%d last=%lu\n", r, r ? 0 : GetLastError());
    ReleaseDC(NULL, screen);
    DeleteDC(mem);
    printf("done\n");
    return 0;
}
