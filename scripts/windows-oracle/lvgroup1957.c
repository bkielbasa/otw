/* What the list view's group header (LVP_GROUPHEADER, part 6) looks like
 * in each state (#1957): Total Commander draws its file panels' cursor as
 * DrawThemeBackground(LISTVIEW, LVP_GROUPHEADER, state) over the row.
 *
 * For each state 1..16, the part drawn on white into a 32-bit DIB 120 x 17
 * (the size of Total Commander's row): the pixels at the corners, one in
 * from them, the middle of each edge, two in from the top and left edges,
 * and the centre, as RRGGBB. Then LVP_LISTITEM (part 1) states 1..6 the
 * same, for comparison.
 *
 * cl /nologo /W3 lvgroup1957.c uxtheme.lib user32.lib gdi32.lib
 */
#define UNICODE
#define _UNICODE
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <uxtheme.h>

#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

#define W 120
#define H 17

static DWORD *bits;

static unsigned px(int x, int y) {
    return (unsigned)(bits[y * W + x] & 0xFFFFFF);
}

static void part(HTHEME theme, HDC dc, int partid, int state) {
    for (int i = 0; i < W * H; i++) bits[i] = 0xFFFFFF;
    RECT r = {0, 0, W, H};
    HRESULT hr = DrawThemeBackground(theme, dc, partid, state, &r, NULL);
    printf("part=%d state=%d hr=%#lx defined=%d corner=%06x in1=%06x top=%06x top2=%06x left=%06x left2=%06x center=%06x right=%06x bottom=%06x "
           "corner-br=%06x in1-br=%06x\n",
        partid, state, (unsigned long)hr, IsThemePartDefined(theme, partid, state), px(0, 0), px(1, 1), px(W / 2, 0), px(W / 2, 2), px(0, H / 2),
        px(2, H / 2), px(W / 2, H / 2), px(W - 1, H / 2), px(W / 2, H - 1), px(W - 1, H - 1), px(W - 2, H - 2));
}

int main(void) {
    HWND hwnd = CreateWindowExW(0, L"STATIC", L"", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    HTHEME theme = OpenThemeData(hwnd, L"LISTVIEW");
    printf("theme=%d\n", theme != NULL);
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP dib = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    SelectObject(dc, dib);
    for (int s = 1; s <= 16; s++) part(theme, dc, 6, s);
    for (int s = 1; s <= 6; s++) part(theme, dc, 1, s);
    CloseThemeData(theme);
    DeleteDC(dc);
    DeleteObject(dib);
    DestroyWindow(hwnd);
    printf("done\n");
    return 0;
}
