/* What a themed up-down's arrows look like (#1080 wave, the up-down of
 * #488): the visual style's SPIN parts SPNP_UP (1), SPNP_DOWN (2),
 * SPNP_UPHORZ (3), SPNP_DOWNHORZ (4) in UPS_NORMAL, HOT, PRESSED, DISABLED
 * drawn with DrawThemeBackground over white into 16 x 11 (one half of an
 * up-down 18 x 24 beside its buddy) and 17 x 12; each pixel printed, then
 * the face (centre of the left column + 2), the darkest pixel and how many
 * pixels are darker than 0x60 in every channel. Last a themed
 * msctls_updown32 beside an edit (comctl32 6, from the manifest), printed
 * with WM_PRINTCLIENT, enabled and disabled.
 *
 * cl /nologo /W3 spin1080.c uxtheme.lib user32.lib gdi32.lib comctl32.lib */
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <vssym32.h>
#include <stdio.h>

#define W 40
static HDC dc;
static DWORD *bits;

static void dump(int w, int h, const char *what) {
    DWORD darkest = 0xFFFFFF;
    int dark = 0, sum_best = 3 * 255;
    printf("%s %dx%d\n", what, w, h);
    for (int y = 0; y < h; y++) {
        printf("  ");
        for (int x = 0; x < w; x++) {
            DWORD p = bits[y * W + x] & 0xFFFFFF;
            int r = (p >> 16) & 0xFF, g = (p >> 8) & 0xFF, b = p & 0xFF;
            printf("%06lX ", p);
            if (r < 0x60 && g < 0x60 && b < 0x60)
                dark++;
            if (r + g + b < sum_best) {
                sum_best = r + g + b;
                darkest = p;
            }
        }
        printf("\n");
    }
    printf("  face %06lX darkest %06lX dark %d\n", bits[(h / 2) * W + 2] & 0xFFFFFF, darkest, dark);
}

static void clear(void) {
    GdiFlush();
    for (int k = 0; k < W * W; k++)
        bits[k] = 0xFFFFFF;
}

int main(void) {
    InitCommonControls();
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -W;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    dc = CreateCompatibleDC(NULL);
    HBITMAP bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    SelectObject(dc, bmp);
    HTHEME theme = OpenThemeData(NULL, L"SPIN");
    printf("theme %p active %d\n", theme, IsThemeActive());
    int sizes[2][2] = {{16, 11}, {17, 12}};
    for (int part = 1; part <= 4; part++)
        for (int state = 1; state <= 4; state++)
            for (int s = 0; s < 2; s++) {
                clear();
                RECT r = {0, 0, sizes[s][0], sizes[s][1]};
                HRESULT hr = DrawThemeBackground(theme, dc, part, state, &r, NULL);
                GdiFlush();
                char what[64];
                _snprintf(what, sizeof what, "part %d state %d hr %08lX", part, state, (unsigned long)hr);
                dump(sizes[s][0], sizes[s][1], what);
            }
    /* A real up-down beside an edit (UDS_ALIGNRIGHT | UDS_AUTOBUDDY |
     * UDS_SETBUDDYINT), printed into the bitmap with WM_PRINTCLIENT. */
    HWND top = CreateWindowExW(0, L"STATIC", L"", WS_POPUP | WS_VISIBLE, 100, 100, 200, 100, NULL, NULL, NULL, NULL);
    HWND edit = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", L"5", WS_CHILD | WS_VISIBLE, 10, 10, 80, 24, top, NULL, NULL, NULL);
    HWND ud = CreateWindowExW(0, UPDOWN_CLASSW, NULL, WS_CHILD | WS_VISIBLE | UDS_ALIGNRIGHT | UDS_AUTOBUDDY | UDS_SETBUDDYINT, 0, 0, 0, 0, top, NULL, NULL, NULL);
    (void)edit;
    RECT rc;
    GetClientRect(ud, &rc);
    UpdateWindow(top);
    clear();
    SendMessageW(ud, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    GdiFlush();
    char what[64];
    _snprintf(what, sizeof what, "updown printclient");
    dump(rc.right, rc.bottom, what);
    EnableWindow(ud, FALSE);
    clear();
    SendMessageW(ud, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    GdiFlush();
    dump(rc.right, rc.bottom, "updown disabled printclient");
    return 0;
}
