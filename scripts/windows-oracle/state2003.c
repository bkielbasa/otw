/* DrawStateW of text (#2003): what Lazarus's TBitBtn draws its caption
 * with (DST_PREFIXTEXT, no brush, no output function, wData 0, cx and cy
 * 0, DSS_DISABLED for a disabled button, DSS_HIDEPREFIX without
 * keyboard cues).
 *
 * On a 32-bit DIB of 120x40 filled grey C8C8C8 (no system colour, so
 * the white highlight of a disabled text shows), in DEFAULT_GUI_FONT, text colour
 * blue, a red background colour, for each case: what DrawStateW returns,
 * the box of the pixels it changed, how many it changed, the colours it
 * left (up to 4, with counts), whether the picture is DrawTextW's at the
 * same point with DT_NOCLIP (plus DT_NOPREFIX for DST_TEXT, DT_HIDEPREFIX
 * for DSS_HIDEPREFIX), in both background modes; and the text colour,
 * background colour and mode the DC holds afterwards.
 *
 *   cl /nologo /W3 state2003.c user32.lib gdi32.lib
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define W 120
#define H 40
#define FILL 0x00C8C8C8

static HDC dc;
static DWORD *bits;
static DWORD saved[W * H];

static void clear(void) {
    int i;
    for (i = 0; i < W * H; i++)
        bits[i] = FILL;
    SetTextColor(dc, RGB(0, 0, 255));
    SetBkColor(dc, RGB(255, 0, 0));
}

static void report(const char *name, BOOL ret) {
    int x, y, l = W, t = H, r = -1, b = -1, changed = 0, n = 0, i;
    DWORD colours[4];
    int counts[4];
    for (y = 0; y < H; y++)
        for (x = 0; x < W; x++) {
            DWORD c = bits[y * W + x] & 0xFFFFFF;
            if (c == FILL)
                continue;
            changed++;
            if (x < l) l = x;
            if (y < t) t = y;
            if (x > r) r = x;
            if (y > b) b = y;
            for (i = 0; i < n && colours[i] != c; i++)
                ;
            if (i == n && n < 4) {
                colours[n] = c;
                counts[n++] = 0;
            }
            if (i < n)
                counts[i]++;
        }
    printf("%s: ret=%d box=(%d,%d)-(%d,%d) changed=%d colours=", name, ret, l, t, r + 1, b + 1, changed);
    for (i = 0; i < n; i++)
        printf("%s%06lX:%d", i ? "," : "", (unsigned long)colours[i], counts[i]);
    printf("\n");
}

/* Whether DrawTextW at (x, y) with `flags` gives the picture saved. */
static int same_as_drawtext(const wchar_t *text, int len, int x, int y, UINT flags, int mode) {
    RECT rc = {x, y, x, y};
    clear();
    SetBkMode(dc, mode);
    DrawTextW(dc, text, len, &rc, flags | DT_NOCLIP);
    GdiFlush();
    return memcmp(saved, bits, sizeof saved) == 0;
}

static void one(const char *name, const wchar_t *text, WPARAM wdata, int cx, int cy, UINT flags, int mode, int dtlen, UINT dtflags) {
    BOOL ret;
    char line[96];
    clear();
    SetBkMode(dc, mode);
    ret = DrawStateW(dc, 0, NULL, (LPARAM)text, wdata, 4, 6, cx, cy, flags);
    GdiFlush();
    sprintf(line, "%s %s", name, mode == OPAQUE ? "opaque" : "transparent");
    report(line, ret);
    printf("  after: text=%06lX bk=%06lX mode=%d\n", (unsigned long)GetTextColor(dc), (unsigned long)GetBkColor(dc), GetBkMode(dc));
    memcpy(saved, bits, sizeof saved);
    if (dtlen != -2)
        printf("  same as DrawTextW(len %d, flags %#x): %d\n", dtlen, dtflags | DT_NOCLIP, same_as_drawtext(text, dtlen, 4, 6, dtflags, mode));
}

int main(void) {
    BITMAPINFO bi;
    HBITMAP bmp;
    int mode;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    dc = CreateCompatibleDC(0);
    bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    SelectObject(dc, bmp);
    SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
    printf("COLOR_3DHILIGHT=%06lX COLOR_3DSHADOW=%06lX COLOR_GRAYTEXT=%06lX\n", (unsigned long)GetSysColor(COLOR_3DHILIGHT),
           (unsigned long)GetSysColor(COLOR_3DSHADOW), (unsigned long)GetSysColor(COLOR_GRAYTEXT));
    for (mode = TRANSPARENT; mode <= OPAQUE; mode++) {
        one("prefix &Ok wdata=0", L"&Ok", 0, 0, 0, DST_PREFIXTEXT, mode, -1, 0);
        one("prefix &Ok wdata=3", L"&Ok", 3, 0, 0, DST_PREFIXTEXT, mode, 3, 0);
        one("prefix &Ok wdata=2", L"&Ok", 2, 0, 0, DST_PREFIXTEXT, mode, 2, 0);
        one("prefix &Ok wdata=-1", L"&Ok", (WPARAM)-1, 0, 0, DST_PREFIXTEXT, mode, -1, 0);
        one("text &Ok wdata=0", L"&Ok", 0, 0, 0, DST_TEXT, mode, -1, DT_NOPREFIX);
        one("prefix &Ok hideprefix", L"&Ok", 0, 0, 0, DST_PREFIXTEXT | DSS_HIDEPREFIX, mode, -1, DT_HIDEPREFIX);
        one("prefix &Ok prefixonly", L"&Ok", 0, 0, 0, DST_PREFIXTEXT | DSS_PREFIXONLY, mode, -1, DT_PREFIXONLY);
        one("prefix &Ok cx=8 cy=6", L"&Ok", 0, 8, 6, DST_PREFIXTEXT, mode, -1, 0);
        one("prefix &Ok disabled", L"&Ok", 0, 0, 0, DST_PREFIXTEXT | DSS_DISABLED, mode, -2, 0);
        one("prefix &Ok disabled hideprefix", L"&Ok", 0, 0, 0, DST_PREFIXTEXT | DSS_DISABLED | DSS_HIDEPREFIX, mode, -2, 0);
        one("prefix &Ok union", L"&Ok", 0, 0, 0, DST_PREFIXTEXT | DSS_UNION, mode, -2, 0);
        one("prefix empty", L"", 0, 0, 0, DST_PREFIXTEXT, mode, -2, 0);
        one("prefix two lines", L"A\nB", 0, 0, 0, DST_PREFIXTEXT, mode, -1, 0);
    }
    /* The disabled picture, row by row ('.' white, 'h' hilight, 's'
     * shadow, '?' other), transparent. */
    clear();
    SetBkMode(dc, TRANSPARENT);
    DrawStateW(dc, 0, NULL, (LPARAM)L"&Ok", 0, 4, 6, 0, 0, DST_PREFIXTEXT | DSS_DISABLED);
    GdiFlush();
    {
        int x, y;
        DWORD hi = GetSysColor(COLOR_3DHILIGHT), sh = GetSysColor(COLOR_3DSHADOW);
        hi = ((hi & 0xFF) << 16) | (hi & 0xFF00) | ((hi >> 16) & 0xFF);
        sh = ((sh & 0xFF) << 16) | (sh & 0xFF00) | ((sh >> 16) & 0xFF);
        for (y = 4; y < 24; y++) {
            printf("  ");
            for (x = 2; x < 32; x++) {
                DWORD c = bits[y * W + x] & 0xFFFFFF;
                putchar(c == FILL ? '.' : c == hi ? 'h' : c == sh ? 's' : '?');
            }
            printf("\n");
        }
    }
    return 0;
}
