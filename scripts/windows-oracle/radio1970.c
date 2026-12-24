/* The visual style's radio button and check box as Qt's windowsvista
 * style draws them (#1970, OBS Studio's wizard): for BUTTON's
 * BP_RADIOBUTTON and BP_CHECKBOX in each of their first eight states,
 * what Qt asks before drawing (IsThemeBackgroundPartiallyTransparent,
 * GetThemePartSize TS_TRUE and TS_DRAW, TMT_BORDERONLY, TMT_TRANSPARENTCOLOR,
 * the property origins of TMT_CAPTIONMARGINS and TMT_GLYPHTYPE,
 * TMT_GLYPHTYPE, TMT_BGTYPE, GetThemeBackgroundRegion), and the pixels
 * DrawThemeBackgroundEx leaves (A R G B, hexadecimal) in a 32-bit top-down
 * DIB section cleared to 0 (Qt's own buffer) and in one filled with opaque
 * 0xFFF0F0F0 (a window's backing store).
 *
 * cl /nologo /W3 radio1970.c uxtheme.lib user32.lib gdi32.lib */
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#include <windows.h>
#include <uxtheme.h>
#include <vssym32.h>
#include <stdio.h>
#include <string.h>

#define SIDE 13

static void pixels(HTHEME theme, HDC screen, int part, int state, DWORD fill, const char *name) {
    BITMAPINFO bmi;
    DWORD *bits = NULL;
    HDC dc = CreateCompatibleDC(screen);
    HBITMAP bitmap, old;
    RECT rect = {0, 0, SIDE, SIDE};
    DTBGOPTS options;
    HRESULT hr;
    int x, y, opaque = 0, clear = 0, partial = 0;
    memset(&bmi, 0, sizeof bmi);
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = SIDE;
    bmi.bmiHeader.biHeight = -SIDE;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    bitmap = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    old = SelectObject(dc, bitmap);
    for (x = 0; x < SIDE * SIDE; x++)
        bits[x] = fill;
    memset(&options, 0, sizeof options);
    options.dwSize = sizeof options;
    options.dwFlags = DTBG_CLIPRECT;
    options.rcClip = rect;
    hr = DrawThemeBackgroundEx(theme, dc, part, state, &rect, &options);
    GdiFlush();
    for (x = 0; x < SIDE * SIDE; x++) {
        unsigned a = bits[x] >> 24;
        if (a == 255)
            opaque++;
        else if (a == 0)
            clear++;
        else
            partial++;
    }
    printf("draw part=%d state=%d on=%s hr=%#lx alpha255=%d alpha0=%d alpha-other=%d\n", part, state, name, hr, opaque, clear, partial);
    for (y = 0; y < SIDE; y++) {
        printf("row part=%d state=%d on=%s y=%2d", part, state, name, y);
        for (x = 0; x < SIDE; x++)
            printf(" %08lx", bits[y * SIDE + x]);
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}

static void region(HTHEME theme, HDC screen, int part, int state) {
    RECT rect = {0, 0, SIDE, SIDE}, box;
    HRGN rgn = NULL;
    HRESULT hr = GetThemeBackgroundRegion(theme, screen, part, state, &rect, &rgn);
    int kind = -1;
    DWORD count = 0;
    if (hr == S_OK && rgn) {
        BYTE buffer[8192];
        RGNDATA *data = (RGNDATA *)buffer;
        kind = GetRgnBox(rgn, &box);
        if (GetRegionData(rgn, sizeof buffer, data))
            count = data->rdh.nCount;
        printf("region part=%d state=%d hr=%#lx kind=%d box=(%ld,%ld,%ld,%ld) rects=%lu\n", part, state, hr, kind, box.left, box.top, box.right,
               box.bottom, count);
        DeleteObject(rgn);
    } else {
        printf("region part=%d state=%d hr=%#lx rgn=%s\n", part, state, hr, rgn ? "set" : "NULL");
    }
}

static void origin(HTHEME theme, int part, int state, int prop, const char *name) {
    int o = 77;
    HRESULT hr = GetThemePropertyOrigin(theme, part, state, prop, (void *)&o);
    printf("origin part=%d state=%d %s hr=%#lx origin=%d\n", part, state, name, hr, o);
}

int main(void) {
    HWND hwnd;
    HTHEME theme;
    HDC screen = GetDC(NULL);
    int parts[2] = {BP_RADIOBUTTON, BP_CHECKBOX};
    int p, s;
    hwnd = CreateWindowExW(0, L"BUTTON", L"radio", WS_OVERLAPPEDWINDOW | BS_AUTORADIOBUTTON, 0, 0, 200, 100, NULL, NULL, NULL, NULL);
    theme = OpenThemeData(hwnd, L"BUTTON");
    printf("open hwnd=%s theme=%s\n", hwnd ? "yes" : "no", theme ? "yes" : "no");
    if (!theme)
        return 1;
    for (p = 0; p < 2; p++) {
        int part = parts[p];
        for (s = 1; s <= 8; s++) {
            SIZE size = {-1, -1}, draw = {-1, -1}, dc = {-1, -1};
            RECT big = {0, 0, 100, 40};
            BOOL b = 77;
            COLORREF c = 0x77777777;
            int e = 77, bg = 77;
            HRESULT hb, hc, he, hg, h1, h2, h3;
            h1 = GetThemePartSize(theme, NULL, part, s, NULL, TS_TRUE, &size);
            h2 = GetThemePartSize(theme, NULL, part, s, &big, TS_DRAW, &draw);
            h3 = GetThemePartSize(theme, screen, part, s, NULL, TS_TRUE, &dc);
            printf("size part=%d state=%d true=%#lx/%ldx%ld draw100x40=%#lx/%ldx%ld true-screen-dc=%#lx/%ldx%ld\n", part, s, h1, size.cx, size.cy,
                   h2, draw.cx, draw.cy, h3, dc.cx, dc.cy);
            printf("transparent part=%d state=%d %d\n", part, s, IsThemeBackgroundPartiallyTransparent(theme, part, s));
            hb = GetThemeBool(theme, part, s, TMT_BORDERONLY, &b);
            hc = GetThemeColor(theme, part, s, TMT_TRANSPARENTCOLOR, &c);
            he = GetThemeEnumValue(theme, part, s, TMT_GLYPHTYPE, &e);
            hg = GetThemeEnumValue(theme, part, s, TMT_BGTYPE, &bg);
            printf("props part=%d state=%d borderonly=%#lx/%d transparentcolor=%#lx/%#lx glyphtype=%#lx/%d bgtype=%#lx/%d\n", part, s, hb, b, hc, c,
                   he, e, hg, bg);
            origin(theme, part, s, TMT_CAPTIONMARGINS, "captionmargins");
            origin(theme, part, s, TMT_GLYPHTYPE, "glyphtype");
            origin(theme, part, s, TMT_BORDERSIZE, "bordersize");
            origin(theme, part, s, TMT_TRANSPARENTCOLOR, "transparentcolor");
            region(theme, screen, part, s);
            pixels(theme, screen, part, s, 0, "clear");
            pixels(theme, screen, part, s, 0xFFF0F0F0, "opaque");
        }
    }
    CloseThemeData(theme);
    DestroyWindow(hwnd);
    ReleaseDC(NULL, screen);
    return 0;
}
