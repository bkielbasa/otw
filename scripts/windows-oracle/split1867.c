/* Split buttons (BS_SPLITBUTTON, BS_DEFSPLITBUTTON) in common controls 6
 * (#1867; WinSCP's Login dialog's Login, Save and Advanced... buttons):
 * BCM_GETSPLITINFO's defaults, BCM_GETIDEALSIZE, the pixels each draws
 * (WM_PRINTCLIENT into a 32-bit DIB: a palette of its colours and a row
 * of letters a pixel row), the messages its parent gets while it paints,
 * and what a press on its two parts and the keys send (WM_NOTIFY
 * BCN_DROPDOWN with its NMBCDROPDOWN, WM_COMMAND), with BCSS_NOSPLIT,
 * BCSS_ALIGNLEFT, an image list, disabled, BCM_SETDROPDOWNSTATE and in the
 * classic look (SetWindowTheme L"").
 *
 *   cl /nologo /W3 /MT split1867.c comctl32.lib user32.lib gdi32.lib uxtheme.lib
 */
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <stdio.h>

#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static HWND g_button;
static int g_log;

static LRESULT CALLBACK parent_proc(HWND w, UINT m, WPARAM wp, LPARAM lp) {
    if (g_log) {
        if (m == WM_NOTIFY) {
            NMHDR *h = (NMHDR *)lp;
            printf("  parent WM_NOTIFY id=%u code=%d", (unsigned)h->idFrom, (int)h->code);
            if (h->code == BCN_DROPDOWN) {
                NMBCDROPDOWN *d = (NMBCDROPDOWN *)lp;
                printf(" rcButton=(%ld,%ld,%ld,%ld) state=%#lx capture=%s", d->rcButton.left, d->rcButton.top, d->rcButton.right, d->rcButton.bottom,
                       (long)SendMessageW(g_button, BM_GETSTATE, 0, 0), GetCapture() == g_button ? "button" : GetCapture() ? "other" : "none");
            } else if (h->code == NM_CUSTOMDRAW) {
                NMCUSTOMDRAW *c = (NMCUSTOMDRAW *)lp;
                printf(" stage=%#lx rc=(%ld,%ld,%ld,%ld) state=%#x", c->dwDrawStage, c->rc.left, c->rc.top, c->rc.right, c->rc.bottom, c->uItemState);
            } else if (h->code == BCN_HOTITEMCHANGE) {
                printf(" flags=%#lx", ((NMBCHOTITEM *)lp)->dwFlags);
            }
            printf("\n");
        } else if (m == WM_COMMAND) {
            printf("  parent WM_COMMAND id=%u code=%u state=%#lx\n", LOWORD(wp), HIWORD(wp), (long)SendMessageW(g_button, BM_GETSTATE, 0, 0));
        } else if (m == WM_CTLCOLORBTN) {
            printf("  parent WM_CTLCOLORBTN\n");
        } else if (m == WM_DRAWITEM) {
            printf("  parent WM_DRAWITEM\n");
        }
    }
    return DefWindowProcW(w, m, wp, lp);
}

static void pixels(HWND b) {
    RECT r;
    BITMAPINFO bi = {0};
    void *bits;
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bmp, old;
    DWORD palette[64];
    int count = 0, x, y;
    GetClientRect(b, &r);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = r.right;
    bi.bmiHeader.biHeight = -r.bottom;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &bits, NULL, 0);
    old = SelectObject(dc, bmp);
    PatBlt(dc, 0, 0, r.right, r.bottom, BLACKNESS);
    g_log = 1;
    SendMessageW(b, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
    g_log = 0;
    GdiFlush();
    for (y = 0; y < r.bottom; y++) {
        char row[512];
        for (x = 0; x < r.right && x < 500; x++) {
            DWORD c = ((DWORD *)bits)[y * r.right + x] & 0xFFFFFF;
            int i;
            for (i = 0; i < count && palette[i] != c; i++) {}
            if (i == count && count < 62) palette[count++] = c;
            row[x] = i < 26 ? 'a' + i : i < 52 ? 'A' + i - 26 : i < 62 ? '0' + i - 52 : '?';
        }
        row[x] = 0;
        printf("  row %2d %s\n", y, row);
    }
    printf("  palette");
    for (x = 0; x < count; x++) printf(" %c=%06lx", x < 26 ? 'a' + x : x < 52 ? 'A' + x - 26 : '0' + x - 52, palette[x]);
    printf("\n");
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
}

static void info(HWND b) {
    BUTTON_SPLITINFO s = {0};
    SIZE ideal = {0};
    BOOL ok;
    s.mask = BCSIF_GLYPH | BCSIF_IMAGE | BCSIF_STYLE | BCSIF_SIZE;
    ok = (BOOL)SendMessageW(b, BCM_GETSPLITINFO, 0, (LPARAM)&s);
    printf("  splitinfo ok=%d mask=%#x glyph=%s style=%#x size=%ldx%ld", ok, s.mask, s.himlGlyph ? "list" : "null", s.uSplitStyle, s.size.cx, s.size.cy);
    if (s.himlGlyph) {
        int cx = 0, cy = 0;
        ImageList_GetIconSize(s.himlGlyph, &cx, &cy);
        printf(" glyph-count=%d glyph-size=%dx%d", ImageList_GetImageCount(s.himlGlyph), cx, cy);
    }
    ok = (BOOL)SendMessageW(b, BCM_GETIDEALSIZE, 0, (LPARAM)&ideal);
    printf(" ideal ok=%d %ldx%ld\n", ok, ideal.cx, ideal.cy);
}

static void press(HWND b, const char *what, int x, int y) {
    printf(" press %s at %d,%d\n", what, x, y);
    g_log = 1;
    SendMessageW(b, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
    printf("  after down: state=%#lx capture=%s\n", (long)SendMessageW(b, BM_GETSTATE, 0, 0), GetCapture() == b ? "button" : GetCapture() ? "other" : "none");
    SendMessageW(b, WM_LBUTTONUP, 0, MAKELPARAM(x, y));
    printf("  after up: state=%#lx capture=%s\n", (long)SendMessageW(b, BM_GETSTATE, 0, 0), GetCapture() == b ? "button" : GetCapture() ? "other" : "none");
    g_log = 0;
    ReleaseCapture();
    SendMessageW(b, BCM_SETDROPDOWNSTATE, FALSE, 0);
}

static void key(HWND b, const char *what, UINT m, WPARAM vk, LPARAM lp) {
    printf(" key %s\n", what);
    g_log = 1;
    SendMessageW(b, m, vk, lp);
    printf("  after down: state=%#lx\n", (long)SendMessageW(b, BM_GETSTATE, 0, 0));
    SendMessageW(b, m == WM_SYSKEYDOWN ? WM_SYSKEYUP : WM_KEYUP, vk, lp | 0xC0000000);
    printf("  after up: state=%#lx\n", (long)SendMessageW(b, BM_GETSTATE, 0, 0));
    g_log = 0;
    SendMessageW(b, BCM_SETDROPDOWNSTATE, FALSE, 0);
}

/* An image list of one image, a red square `size` wide. */
static HIMAGELIST red_list(int size) {
    HIMAGELIST list = ImageList_Create(size, size, ILC_COLOR32, 1, 1);
    HDC screen = GetDC(NULL);
    HDC mem = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, size, size);
    HBITMAP old = SelectObject(mem, bmp);
    RECT all = {0, 0, size, size};
    HBRUSH red = CreateSolidBrush(RGB(255, 0, 0));
    FillRect(mem, &all, red);
    SelectObject(mem, old);
    ImageList_Add(list, bmp, NULL);
    DeleteObject(red);
    DeleteObject(bmp);
    DeleteDC(mem);
    ReleaseDC(NULL, screen);
    return list;
}

/* An image list of `count` images `size` wide (round 3, #1907): image N
 * filled with colour N (red, green, blue, yellow, cyan, magenta) and a
 * middle square of black (the first: blue), to see greying. */
static HIMAGELIST colour_list(int size, int count) {
    static const COLORREF fill[] = {RGB(255, 0, 0), RGB(0, 255, 0), RGB(0, 0, 255), RGB(255, 255, 0), RGB(0, 255, 255), RGB(255, 0, 255)};
    HIMAGELIST list = ImageList_Create(size, size, ILC_COLOR32, count, 1);
    HDC screen = GetDC(NULL);
    HDC mem = CreateCompatibleDC(screen);
    int n;
    for (n = 0; n < count; n++) {
        HBITMAP bmp = CreateCompatibleBitmap(screen, size, size);
        HBITMAP old = SelectObject(mem, bmp);
        RECT all = {0, 0, size, size}, mid = {size / 4, size / 4, size - size / 4, size - size / 4};
        HBRUSH outer = CreateSolidBrush(fill[n]), inner = CreateSolidBrush(n == 0 ? RGB(0, 0, 255) : RGB(0, 0, 0));
        FillRect(mem, &all, outer);
        FillRect(mem, &mid, inner);
        SelectObject(mem, old);
        ImageList_Add(list, bmp, NULL);
        DeleteObject(outer);
        DeleteObject(inner);
        DeleteObject(bmp);
    }
    DeleteDC(mem);
    ReleaseDC(NULL, screen);
    return list;
}

int main(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_STANDARD_CLASSES};
    WNDCLASSW wc = {0};
    NONCLIENTMETRICSW ncm = {sizeof ncm};
    HFONT font;
    HWND top;
    HIMAGELIST list, list20;
    int i;
    struct { const char *name; DWORD style; const wchar_t *text; int w, h; int kind; } cases[] = {
        {"split", BS_SPLITBUTTON, L"&Save", 108, 25, 0},
        {"defsplit", BS_DEFSPLITBUTTON, L"Login", 108, 25, 0},
        {"defsplit-spaces", BS_DEFSPLITBUTTON, L"       Login", 108, 25, 0},
        {"defsplit-imagelist", BS_DEFSPLITBUTTON, L"Login", 108, 25, 1},
        {"split-nosplit", BS_SPLITBUTTON, L"&Save", 108, 25, 2},
        {"split-alignleft", BS_SPLITBUTTON, L"&Save", 108, 25, 3},
        {"split-disabled", BS_SPLITBUTTON, L"&Save", 108, 25, 4},
        {"split-dropdownstate", BS_SPLITBUTTON, L"&Save", 108, 25, 5},
        {"split-classic", BS_SPLITBUTTON, L"&Save", 108, 25, 6},
        {"defsplit-classic", BS_DEFSPLITBUTTON, L"Login", 108, 25, 6},
        {"split-wide", BS_SPLITBUTTON, L"Advanced...", 160, 30, 0},
        {"split-size", BS_SPLITBUTTON, L"&Save", 108, 25, 7},
        {"push", BS_PUSHBUTTON, L"Close", 80, 25, 0},
        /* Round 2 (#1867): WinSCP's Login button, a 20 x 20 image list
         * centred with a left margin of -35 (-42 first) and its label
         * led by seven blanks. */
        {"defsplit-center-m35", BS_DEFSPLITBUTTON, L"       Login", 108, 25, 8},
        {"defsplit-center", BS_DEFSPLITBUTTON, L"Login", 108, 25, 9},
        {"push-center-m35", BS_PUSHBUTTON, L"       Login", 108, 25, 10},
        {"push-left-m0-1", BS_PUSHBUTTON, L"Login", 108, 25, 11},
        {"defsplit-center-m42", BS_DEFSPLITBUTTON, L"       Login", 108, 25, 12},
        /* Round 3 (#1907): disabled with an image list: WinSCP's Login
         * button (one image, a red square with a blue middle), and lists
         * of 2, 4, 5 and 6 images (image N filled with colour N: red,
         * green, blue, yellow, cyan, magenta, each with a black middle). */
        {"defsplit-center-m35-disabled", BS_DEFSPLITBUTTON, L"       Login", 108, 25, 13},
        {"push-left-one-disabled", BS_PUSHBUTTON, L"Login", 108, 25, 14},
        {"push-left-one-enabled", BS_PUSHBUTTON, L"Login", 108, 25, 15},
        {"push-left-two-disabled", BS_PUSHBUTTON, L"Login", 108, 25, 16},
        {"push-left-four-disabled", BS_PUSHBUTTON, L"Login", 108, 25, 17},
        {"push-left-five-disabled", BS_PUSHBUTTON, L"Login", 108, 25, 18},
        {"push-left-six-disabled", BS_PUSHBUTTON, L"Login", 108, 25, 19},
        {"push-left-six-enabled", BS_PUSHBUTTON, L"Login", 108, 25, 20},
    };
    InitCommonControlsEx(&icc);
    SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof ncm, &ncm, 0);
    font = CreateFontIndirectW(&ncm.lfMessageFont);
    printf("font %ls %ld\n", ncm.lfMessageFont.lfFaceName, ncm.lfMessageFont.lfHeight);
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"split1867";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"split1867", L"split1867", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 50, 50, 400, 200, NULL, NULL, NULL, NULL);
    list = red_list(16);
    list20 = red_list(20);
    for (i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        HWND b = CreateWindowExW(0, L"BUTTON", cases[i].text, WS_CHILD | WS_VISIBLE | WS_TABSTOP | cases[i].style, 10, 10, cases[i].w, cases[i].h, top, (HMENU)(INT_PTR)(100 + i), NULL, NULL);
        g_button = b;
        SendMessageW(b, WM_SETFONT, (WPARAM)font, FALSE);
        printf("case %s style=%#lx %dx%d\n", cases[i].name, GetWindowLongW(b, GWL_STYLE) & 0xFFFF, cases[i].w, cases[i].h);
        if (cases[i].kind >= 13) {
            static const int count[] = {1, 1, 1, 2, 4, 5, 6, 6};
            int k = cases[i].kind - 13;
            BUTTON_IMAGELIST bil = {colour_list(20, count[k]), {k == 0 ? -35 : 0, k == 0 ? 1 : 0, 0, 0}, k == 0 ? BUTTON_IMAGELIST_ALIGN_CENTER : BUTTON_IMAGELIST_ALIGN_LEFT};
            printf("  setimagelist=%ld images=%d\n", (long)SendMessageW(b, BCM_SETIMAGELIST, 0, (LPARAM)&bil), count[k]);
            if (cases[i].kind != 15 && cases[i].kind != 20) {
                EnableWindow(b, FALSE);
            }
        } else if (cases[i].kind >= 8) {
            static const int left[] = {-35, 0, -35, 0, -42};
            BUTTON_IMAGELIST bil = {list20, {left[cases[i].kind - 8], cases[i].kind == 9 ? 0 : 1, 0, 0}, cases[i].kind == 11 ? BUTTON_IMAGELIST_ALIGN_LEFT : BUTTON_IMAGELIST_ALIGN_CENTER};
            printf("  setimagelist=%ld margins=%ld,%ld align=%u\n", (long)SendMessageW(b, BCM_SETIMAGELIST, 0, (LPARAM)&bil), bil.margin.left, bil.margin.top, bil.uAlign);
        } else if (cases[i].kind == 1) {
            BUTTON_IMAGELIST bil = {list, {0, 0, 0, 0}, BUTTON_IMAGELIST_ALIGN_LEFT};
            printf("  setimagelist=%ld\n", (long)SendMessageW(b, BCM_SETIMAGELIST, 0, (LPARAM)&bil));
        } else if (cases[i].kind == 2 || cases[i].kind == 3) {
            BUTTON_SPLITINFO s = {0};
            s.mask = BCSIF_STYLE;
            s.uSplitStyle = cases[i].kind == 2 ? BCSS_NOSPLIT : BCSS_ALIGNLEFT;
            printf("  setsplitinfo=%ld\n", (long)SendMessageW(b, BCM_SETSPLITINFO, 0, (LPARAM)&s));
        } else if (cases[i].kind == 4) {
            EnableWindow(b, FALSE);
        } else if (cases[i].kind == 5) {
            printf("  setdropdownstate=%ld state=%#lx\n", (long)SendMessageW(b, BCM_SETDROPDOWNSTATE, TRUE, 0), (long)SendMessageW(b, BM_GETSTATE, 0, 0));
        } else if (cases[i].kind == 6) {
            SetWindowTheme(b, L"", L"");
        } else if (cases[i].kind == 7) {
            BUTTON_SPLITINFO s = {0};
            s.mask = BCSIF_SIZE;
            s.size.cx = 30;
            s.size.cy = 0;
            printf("  setsplitinfo=%ld\n", (long)SendMessageW(b, BCM_SETSPLITINFO, 0, (LPARAM)&s));
        }
        info(b);
        printf("  dlgcode=%#lx\n", (long)SendMessageW(b, WM_GETDLGCODE, 0, 0));
        pixels(b);
        if (cases[i].kind == 0 && cases[i].style != BS_PUSHBUTTON && cases[i].w == 108 && cases[i].style == BS_SPLITBUTTON) {
            int x;
            for (x = 80; x <= 107; x += 1) {
                char what[32];
                sprintf(what, "x%d", x);
                press(b, what, x, 12);
            }
            press(b, "left", 20, 12);
            press(b, "top-edge-right", 100, 0);
            key(b, "VK_DOWN", WM_KEYDOWN, VK_DOWN, 0x00500001);
            key(b, "alt-VK_DOWN", WM_SYSKEYDOWN, VK_DOWN, 0x20500001);
            key(b, "VK_F4", WM_KEYDOWN, VK_F4, 0x003E0001);
            key(b, "VK_SPACE", WM_KEYDOWN, VK_SPACE, 0x00390001);
            {
                BUTTON_SPLITINFO s = {0};
                s.mask = BCSIF_STYLE;
                s.uSplitStyle = BCSS_NOSPLIT;
                SendMessageW(b, BCM_SETSPLITINFO, 0, (LPARAM)&s);
                press(b, "nosplit-right", 100, 12);
            }
        }
        if (cases[i].kind == 0 && cases[i].style == BS_DEFSPLITBUTTON) {
            press(b, "defsplit-right", 100, 12);
            press(b, "defsplit-left", 20, 12);
        }
        DestroyWindow(b);
    }
    DestroyWindow(top);
    return 0;
}
