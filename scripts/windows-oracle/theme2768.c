/* theme2768.c: which colour properties besides the border, fill and text
 * colours Windows' visual style has, and what colour DrawThemeTextEx takes
 * for DTT_COLORPROP (#2768).
 *
 *   theme2768 < CLASSES
 *
 * CLASSES: one class list per line (theme2768.yml takes them from the kept
 * theme488 files). For each one that opens for no window, parts 0 to 45 in
 * states 0 to 20: every colour property from 3801 (TMT_BORDERCOLOR) to 3830
 * that GetThemeColor answers, but 3801 to 3803, which theme488.c and
 * theme488b.c have. "CLASS part.state 3821=rrggbb ...", a line only where it
 * is not the line of the part's state before; "CLASS none" for a class with
 * none of them. Then "colorprop CLASS part.state PROPERTY": the text colour,
 * the property's, and the pixel furthest from the grey 808080 a text was
 * drawn on with DTT_COLORPROP.
 */
#include <windows.h>
#include <uxtheme.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static void colour(HTHEME t, int part, int state, int prop) {
    COLORREF c = 0;
    if (GetThemeColor(t, part, state, prop, &c) == S_OK) printf(" %02x%02x%02x", GetRValue(c), GetGValue(c), GetBValue(c));
    else printf(" -");
}

static void colorprop(const wchar_t *cls, int part, int state, int prop) {
    HTHEME t = OpenThemeData(0, cls);
    BITMAPINFO bi = {{sizeof(BITMAPINFOHEADER), 80, -30, 1, 32, BI_RGB}};
    DWORD *bits = 0;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, 0, 0);
    HGDIOBJ old = SelectObject(dc, bmp);
    DTTOPTS o = {sizeof o};
    RECT r = {4, 4, 76, 28};
    int i, best = 0;
    DWORD found = 0x808080;
    HRESULT hr;
    for (i = 0; i < 80 * 30; i++) bits[i] = 0x808080;
    SetBkMode(dc, TRANSPARENT);
    o.dwFlags = DTT_COLORPROP;
    o.iColorPropId = prop;
    hr = DrawThemeTextEx(t, dc, part, state, L"HHHH", -1, DT_LEFT | DT_SINGLELINE, &r, &o);
    GdiFlush();
    for (i = 0; i < 80 * 30; i++) {
        DWORD p = bits[i] & 0xFFFFFF;
        int away = abs((int)(p >> 16) - 0x80) + abs((int)(p >> 8 & 0xFF) - 0x80) + abs((int)(p & 0xFF) - 0x80);
        if (away > best) best = away, found = p;
    }
    printf("colorprop %ls %d.%d %d:", cls, part, state, prop);
    colour(t, part, state, 3803);
    colour(t, part, state, prop);
    printf(" drawn %08lx %06lx\n", hr, found);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    if (t) CloseThemeData(t);
}

int main(void) {
    char name[128];
    setvbuf(stdout, 0, _IOFBF, 65536);
    while (fgets(name, sizeof name, stdin)) {
        wchar_t wide[128];
        HTHEME t;
        int part, state, prop, any = 0;
        name[strcspn(name, "\r\n")] = 0;
        if (!name[0]) continue;
        MultiByteToWideChar(CP_ACP, 0, name, -1, wide, 128);
        t = OpenThemeData(0, wide);
        if (!t) {
            printf("%s not opened\n", name);
            continue;
        }
        for (part = 0; part <= 45; part++) {
            char last[512] = "";
            for (state = 0; state <= 20; state++) {
                char now[512] = "";
                for (prop = 3804; prop <= 3830; prop++) {
                    COLORREF c = 0;
                    if (GetThemeColor(t, part, state, prop, &c) == S_OK)
                        sprintf(now + strlen(now), " %d=%02x%02x%02x", prop, GetRValue(c), GetGValue(c), GetBValue(c));
                }
                if (strcmp(now, last)) printf("%s %d.%d%s\n", name, part, state, now[0] ? now : " -");
                any |= now[0] != 0;
                strcpy(last, now);
            }
        }
        if (!any) printf("%s none\n", name);
        CloseThemeData(t);
    }
    colorprop(L"BUTTON", 1, 1, 3802);
    colorprop(L"BUTTON", 1, 1, 3801);
    colorprop(L"TASKDIALOG", 1, 0, 3802);
    colorprop(L"ITEMSVIEW", 1, 1, 3802);
    colorprop(L"TOOLBAR", 1, 1, 3802);
    colorprop(L"TOOLBAR", 1, 1, 3801);
    colorprop(L"TOOLBAR", 1, 1, 3804);
    colorprop(L"DATEPICKER", 1, 1, 3801);
    colorprop(L"COMBOBOX", 9, 2, 3802);
    colorprop(L"TAB", 1, 1, 3821);
    fflush(stdout);
    return 0;
}
