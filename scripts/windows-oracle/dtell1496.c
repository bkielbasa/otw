/* dtell1496.c: DrawText's ellipses, DT_MODIFYSTRING and tab stops
 * (#1496, #1497).
 *
 *     cl /nologo /W3 /MT dtell1496.c gdi32.lib user32.lib
 *     dtell1496.exe > dtell1496.txt
 *
 * In FONTS (Tahoma -11, Segoe UI -12, MS Sans Serif -11 and, for a few
 * flags, MS Sans Serif -11 bold italic), on a 32-bit DIB section, black
 * text on white, TRANSPARENT, the rectangle's top left at (10, 10):
 *
 *   font F tm H ASC AVE OVH dots W
 *       (TEXTMETRIC's height, ascent, tmAveCharWidth and tmOverhang;
 *        DrawText's DT_CALCRECT width of "...")
 *   str S W "TEXT"
 *       (string S of the list, W its DT_CALCRECT | DT_EXPANDTABS width)
 *   dt F S MODE FLAGS W H: ret R rect L T R B ink X0 Y0 X1 Y1 out "TEXT" nul N w K
 *       DrawTextW(MODE | FLAGS | DT_MODIFYSTRING) of string S in a
 *       rectangle W wide, H high (from (0, 0) here: 10 taken off). MODE
 *       is end (DT_END_ELLIPSIS), path (DT_PATH_ELLIPSIS) or word
 *       (DT_WORD_ELLIPSIS). The rectangle after the call, the ink's box
 *       (right and bottom exclusive, "ink none" when none), the buffer
 *       after the call up to its NUL (N its place; \uXXXX for what is not
 *       printable ASCII) and K one past the last unit the call changed
 *       (the buffer is 0xAAAA past the string's NUL beforehand).
 *   dta F S MODE W: ret R out "TEXT" nul N w K
 *       The same with DrawTextA, DT_SINGLELINE, of the string as ANSI.
 *   tab F S FLAGS: ret R rect L T R B ink X0 Y0 X1 Y1
 *       DrawTextW of a tab string in a rectangle 400 wide, FLAGS among
 *       DT_EXPANDTABS, DT_TABSTOP with a count in bits 8-15 (TSn: the
 *       count n, whose bits are DT_NOCLIP 0x100, DT_CALCRECT 0x400,
 *       DT_NOPREFIX 0x800 and DT_INTERNAL 0x1000 without DT_TABSTOP),
 *       DT_CALCRECT (CR).
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define DW 640
#define DH 160
#define OX 10
#define OY 10
#define BUF 160

typedef struct {
    const char *name;
    const wchar_t *face;
    int height, weight, italic, partial;
} FONT;

static const FONT FONTS[] = {
    {"tahoma", L"Tahoma", -11, 400, 0, 0},
    {"segoe", L"Segoe UI", -12, 400, 0, 0},
    {"mssans", L"MS Sans Serif", -11, 400, 0, 0},
    {"mssansbi", L"MS Sans Serif", -11, 700, 1, 1},
};

static const wchar_t *STRINGS[] = {
    L"Hello World",
    L"Supercalifragilistic",
    L"C:\\Program Files\\Some Folder\\file name.txt",
    L"C:/Program Files/Some Folder/file name.txt",
    L"averyverylongfilename.txt",
    L"\\\\server\\share\\folder\\document.doc",
    L"&File &Open && Save",
    L"Name:\tValue here",
    L"First line here\nSecond line here",
    L"",
    L"W",
    L"The quick brown fox jumps over",
    L"a\\b",
    L"folder\\averyverylongfilenamethatdoesnotfit.txt",
    L"Hello World\\",
};
#define NSTR (sizeof(STRINGS) / sizeof(STRINGS[0]))

typedef struct {
    const char *name;
    UINT flags;
    int high; /* 1: the rectangle a line and a half high */
} COMBO;

static const COMBO COMBOS[] = {
    {"0", 0, 0},
    {"SL", DT_SINGLELINE, 0},
    {"WB", DT_WORDBREAK, 0},
    {"WBH", DT_WORDBREAK, 1},
    {"WBEH", DT_WORDBREAK | DT_EDITCONTROL, 1},
    {"CR", DT_CALCRECT, 0},
    {"CRSL", DT_CALCRECT | DT_SINGLELINE, 0},
    {"CRWB", DT_CALCRECT | DT_WORDBREAK, 0},
    {"NP", DT_NOPREFIX, 0},
    {"RSL", DT_RIGHT | DT_SINGLELINE, 0},
    {"CSL", DT_CENTER | DT_SINGLELINE, 0},
    {"R", DT_RIGHT, 0},
    {"ET", DT_EXPANDTABS, 0},
};
#define NCOMBO (sizeof(COMBOS) / sizeof(COMBOS[0]))

static const struct {
    const char *name;
    UINT flag;
} MODES[] = {{"end", DT_END_ELLIPSIS}, {"path", DT_PATH_ELLIPSIS}, {"word", DT_WORD_ELLIPSIS}};

static const wchar_t *TABS[] = {L"X", L"\tX", L"\t\tX", L"ab\tX", L"ab\t\tX", L"abcdefghijklmnop\tX", L"a\tb\tc", L"ab\tHello"};
#define NTAB (sizeof(TABS) / sizeof(TABS[0]))

static HDC dc;
static DWORD *bits;

static void clear(void) {
    int i;
    for (i = 0; i < DW * DH; i++) bits[i] = 0x00FFFFFF;
}

static void ink(void) {
    int x, y, x0 = DW, y0 = DH, x1 = -1, y1 = -1;
    GdiFlush();
    for (y = 0; y < DH; y++)
        for (x = 0; x < DW; x++)
            if ((bits[y * DW + x] & 0x00FFFFFF) != 0x00FFFFFF) {
                if (x < x0) x0 = x;
                if (x > x1) x1 = x;
                if (y < y0) y0 = y;
                if (y > y1) y1 = y;
            }
    if (x1 < 0)
        printf(" ink none");
    else
        printf(" ink %d %d %d %d", x0 - OX, y0 - OY, x1 + 1 - OX, y1 + 1 - OY);
}

static void quote(const wchar_t *s, int n) {
    int i;
    putchar('"');
    for (i = 0; i < n; i++) {
        if (s[i] >= 0x20 && s[i] < 0x7F && s[i] != '"' && s[i] != '\\')
            putchar((char)s[i]);
        else if (s[i] == '\\')
            printf("\\\\");
        else
            printf("\\u%04X", s[i]);
    }
    putchar('"');
}

static void quote_a(const char *s, int n) {
    int i;
    putchar('"');
    for (i = 0; i < n; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c >= 0x20 && c < 0x7F && c != '"' && c != '\\')
            putchar(c);
        else if (c == '\\')
            printf("\\\\");
        else
            printf("\\u%04X", c);
    }
    putchar('"');
}

static int calc_width(const wchar_t *s, UINT flags) {
    RECT r = {0, 0, 2000, 0};
    DrawTextW(dc, s, -1, &r, flags | DT_CALCRECT);
    return r.right;
}

static void one(const FONT *f, int si, int mi, const COMBO *c, int w, int line) {
    wchar_t buf[BUF], before[BUF];
    RECT r;
    int i, ret, n = (int)wcslen(STRINGS[si]), nul = -1, k = 0, h = c->high ? line * 3 / 2 : 100;
    for (i = 0; i < BUF; i++) buf[i] = 0xAAAA;
    memcpy(buf, STRINGS[si], (n + 1) * sizeof(wchar_t));
    memcpy(before, buf, sizeof(buf));
    SetRect(&r, OX, OY, OX + w, OY + h);
    clear();
    ret = DrawTextW(dc, buf, -1, &r, MODES[mi].flag | c->flags | DT_MODIFYSTRING);
    printf("dt %s %d %s %s %d %d: ret %d rect %ld %ld %ld %ld", f->name, si, MODES[mi].name, c->name, w, h, ret, r.left - OX, r.top - OY, r.right - OX, r.bottom - OY);
    ink();
    for (i = 0; i < BUF; i++) {
        if (nul < 0 && buf[i] == 0) nul = i;
        if (buf[i] != before[i]) k = i + 1;
    }
    printf(" out ");
    quote(buf, nul < 0 ? BUF : nul);
    printf(" nul %d w %d\n", nul, k);
}

static void one_a(const FONT *f, int si, int mi, int w) {
    char buf[BUF], before[BUF];
    RECT r;
    int i, ret, n, nul = -1, k = 0;
    memset(buf, 0xAA, sizeof(buf));
    n = WideCharToMultiByte(CP_ACP, 0, STRINGS[si], -1, buf, BUF, NULL, NULL);
    (void)n;
    memcpy(before, buf, sizeof(buf));
    SetRect(&r, OX, OY, OX + w, OY + 100);
    clear();
    ret = DrawTextA(dc, buf, -1, &r, MODES[mi].flag | DT_SINGLELINE | DT_MODIFYSTRING);
    printf("dta %s %d %s %d: ret %d", f->name, si, MODES[mi].name, w, ret);
    for (i = 0; i < BUF; i++) {
        if (nul < 0 && buf[i] == 0) nul = i;
        if (buf[i] != before[i]) k = i + 1;
    }
    printf(" out ");
    quote_a(buf, nul < 0 ? BUF : nul);
    printf(" nul %d w %d\n", nul, k);
}

static void tab(const FONT *f, int ti, const char *name, UINT flags) {
    RECT r;
    int ret;
    SetRect(&r, OX, OY, OX + 400, OY + 100);
    clear();
    ret = DrawTextW(dc, TABS[ti], -1, &r, flags);
    printf("tab %s %d %s: ret %d rect %ld %ld %ld %ld", f->name, ti, name, ret, r.left - OX, r.top - OY, r.right - OX, r.bottom - OY);
    ink();
    printf("\n");
}

int main(void) {
    BITMAPINFO bi;
    HBITMAP bmp;
    int fi, si, mi, ci, k, ti;
    memset(&bi, 0, sizeof(bi));
    bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = DW;
    bi.bmiHeader.biHeight = -DH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    dc = CreateCompatibleDC(NULL);
    bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    SelectObject(dc, bmp);
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, 0);
    for (fi = 0; fi < (int)(sizeof(FONTS) / sizeof(FONTS[0])); fi++) {
        const FONT *f = &FONTS[fi];
        TEXTMETRICW tm;
        HFONT font = CreateFontW(f->height, 0, 0, 0, f->weight, f->italic, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, f->face);
        HGDIOBJ old = SelectObject(dc, font);
        GetTextMetricsW(dc, &tm);
        printf("font %s tm %ld %ld %ld %ld dots %d\n", f->name, tm.tmHeight, tm.tmAscent, tm.tmAveCharWidth, tm.tmOverhang, calc_width(L"...", DT_SINGLELINE));
        for (si = 0; si < (int)NSTR; si++) {
            int width = calc_width(STRINGS[si], DT_EXPANDTABS);
            printf("str %d %d ", si, width);
            quote(STRINGS[si], (int)wcslen(STRINGS[si]));
            printf("\n");
            for (mi = 0; mi < 3; mi++) {
                if (f->partial && mi != 0) continue;
                for (ci = 0; ci < (int)NCOMBO; ci++) {
                    if (f->partial && ci != 0 && ci != 1 && ci != 6) continue;
                    for (k = 0; k <= 11; k++) {
                        int w = k <= 10 ? width * k / 10 : width + 20;
                        one(f, si, mi, &COMBOS[ci], w, tm.tmHeight);
                    }
                }
                if (!f->partial)
                    for (k = 0; k <= 11; k++) one_a(f, si, mi, k <= 10 ? width * k / 10 : width + 20);
            }
        }
        for (ti = 0; ti < (int)NTAB; ti++) {
            tab(f, ti, "ET", DT_EXPANDTABS | DT_SINGLELINE | DT_NOPREFIX);
            tab(f, ti, "none", DT_SINGLELINE | DT_NOPREFIX);
            tab(f, ti, "ETmulti", DT_EXPANDTABS);
            tab(f, ti, "ETCR", DT_EXPANDTABS | DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
            tab(f, ti, "ETCRmulti", DT_EXPANDTABS | DT_CALCRECT);
            tab(f, ti, "TS1", DT_EXPANDTABS | DT_SINGLELINE | DT_TABSTOP | (1 << 8));
            tab(f, ti, "TS2", DT_EXPANDTABS | DT_SINGLELINE | DT_TABSTOP | (2 << 8));
            tab(f, ti, "TS4", DT_EXPANDTABS | DT_SINGLELINE | DT_TABSTOP | (4 << 8));
            tab(f, ti, "TS16", DT_EXPANDTABS | DT_SINGLELINE | DT_TABSTOP | (16 << 8));
            tab(f, ti, "TS0", DT_EXPANDTABS | DT_SINGLELINE | DT_TABSTOP);
            tab(f, ti, "TS4noET", DT_SINGLELINE | DT_TABSTOP | (4 << 8));
            tab(f, ti, "TS8", DT_EXPANDTABS | DT_SINGLELINE | DT_TABSTOP | (8 << 8));
            tab(f, ti, "TS16multi", DT_EXPANDTABS | DT_TABSTOP | (16 << 8));
        }
        SelectObject(dc, old);
        DeleteObject(font);
    }
    return 0;
}
