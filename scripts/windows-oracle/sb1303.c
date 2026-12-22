/* Round 1316 (`sb1303.exe 1316`, #1316 and #1342), built x64: an owner-drawn
 * part's SB_SETTEXT value above 4 GB (WM_DRAWITEM's itemData, what
 * SB_GETTEXT and SB_GETTEXTLENGTH answer and write, A and W), WM_NCHITTEST
 * across a bar's window (every row's runs of answers) for each bar kind
 * and parent state, and the bar's height and SB_GETBORDERS through
 * SetWindowTheme(L"", L"") and back in three fonts.
 *
 * What a themed (comctl32 version 6) status bar leaves at its right for the
 * size grip (#1303): SB_GETRECT of the last part (to the end, -1) in
 * parents with and without WS_THICKFRAME, CCS_TOP, a maximized parent, a
 * parent made sizable afterwards, in client widths 200, 404 and 1000,
 * with SBARS_SIZEGRIP or not, themed and after SetWindowTheme(L"", L"").
 * sb1291.c measured only 784 wide with the grip, non-maximized.
 *
 *   cl /nologo /W3 sb1303.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *   cl /nologo /W3 /DTB_V6 /Fesb1303v6.exe sb1303.c user32.lib gdi32.lib comctl32.lib uxtheme.lib
 *
 * TB_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <stdio.h>
#include <string.h>
#ifdef TB_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top;

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void show(const char *when, HWND sb) {
    RECT cr, pr, a, b;
    GetClientRect(sb, &cr);
    GetClientRect(GetParent(sb), &pr);
    SendMessageW(sb, SB_GETRECT, 2, (LPARAM)&a);
    SendMessageW(sb, SB_GETRECT, 1, (LPARAM)&b);
    printf("    %s: style %08lx; bar client %ld x %ld, parent client %ld x %ld; SB_GETRECT 2 (%ld, %ld, %ld, %ld), 1 (%ld, %ld, %ld, %ld)\n", when,
        (unsigned long)GetWindowLongW(sb, GWL_STYLE), cr.right, cr.bottom, pr.right, pr.bottom, a.left, a.top, a.right, a.bottom, b.left, b.top, b.right, b.bottom);
}

/* A bar of `style` in `parent`, parts (100, 200, -1); the parent's width
 * as it is. */
static void bar_case(const char *what, HWND parent, DWORD style) {
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    int parts[3] = {100, 200, -1};
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    printf("  %s\n", what);
    show("themed", sb);
#ifdef TB_V6
    SetWindowTheme(sb, L"", L"");
    show("theme off", sb);
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    show("theme off, SB_SETPARTS again", sb);
    SetWindowTheme(sb, NULL, NULL);
    show("theme back", sb);
#endif
    SendMessageW(sb, WM_SIZE, 0, 0);
    show("after WM_SIZE", sb);
    DestroyWindow(sb);
}

static void sized(int w) {
    /* The top window's client `w` wide. */
    RECT r = {0, 0, w, 300};
    AdjustWindowRect(&r, WS_OVERLAPPEDWINDOW, FALSE);
    SetWindowPos(top, 0, 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER);
}

static int round1303(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Sb1303";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Sb1303", L"Sb1303", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, 0, 0);
    HWND thick = CreateWindowExW(0, L"Sb1303", L"thick", WS_POPUP | WS_THICKFRAME | WS_VISIBLE, 150, 150, 300, 200, 0, 0, 0, 0);
    HWND caption = CreateWindowExW(0, L"Sb1303", L"caption", WS_POPUP | WS_CAPTION | WS_VISIBLE, 150, 150, 300, 200, 0, 0, 0, 0);
    HWND child = CreateWindowExW(0, L"Sb1303", L"child", WS_CHILD | WS_VISIBLE, 0, 0, 300, 200, top, 0, 0, 0);
    printf("sb1303: comctl32 %s, SM_CXVSCROLL %d, SM_CXSIZEFRAME %d\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", GetSystemMetrics(SM_CXVSCROLL), GetSystemMetrics(SM_CXSIZEFRAME));
    static const int widths[] = {200, 404, 1000};
    for (int i = 0; i < 3; i++) {
        char buf[100];
        sized(widths[i]);
        sprintf(buf, "WS_OVERLAPPEDWINDOW, client %d, SBARS_SIZEGRIP", widths[i]);
        bar_case(buf, top, SBARS_SIZEGRIP);
        sprintf(buf, "WS_OVERLAPPEDWINDOW, client %d, no grip", widths[i]);
        bar_case(buf, top, 0);
    }
    sized(404);
    bar_case("CCS_TOP, no grip", top, CCS_TOP);
    bar_case("CCS_TOP | SBARS_SIZEGRIP", top, CCS_TOP | SBARS_SIZEGRIP);
    bar_case("CCS_NOPARENTALIGN, no grip", top, CCS_NOPARENTALIGN);
    bar_case("WS_POPUP | WS_THICKFRAME, no grip", thick, 0);
    bar_case("WS_POPUP | WS_THICKFRAME, SBARS_SIZEGRIP", thick, SBARS_SIZEGRIP);
    bar_case("WS_POPUP | WS_CAPTION, no grip", caption, 0);
    bar_case("WS_POPUP | WS_CAPTION, SBARS_SIZEGRIP", caption, SBARS_SIZEGRIP);
    bar_case("WS_CHILD of a sizable window, no grip", child, 0);
    bar_case("WS_CHILD of a sizable window, SBARS_SIZEGRIP", child, SBARS_SIZEGRIP);
    SetWindowLongW(top, GWL_STYLE, GetWindowLongW(top, GWL_STYLE) & ~WS_THICKFRAME);
    bar_case("no WS_THICKFRAME, no grip", top, 0);
    bar_case("no WS_THICKFRAME, SBARS_SIZEGRIP", top, SBARS_SIZEGRIP);
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, top, (HMENU)104, 0, 0);
    int parts[3] = {100, 200, -1};
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    SetWindowLongW(top, GWL_STYLE, GetWindowLongW(top, GWL_STYLE) | WS_THICKFRAME);
    SendMessageW(sb, WM_SIZE, 0, 0);
    printf("  made without WS_THICKFRAME, the parent sizable afterwards\n");
    show("themed", sb);
    DestroyWindow(sb);
    /* Maximized: made before, and after. */
    sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | SBARS_SIZEGRIP, 0, 0, 0, 0, top, (HMENU)104, 0, 0);
    HWND sb2 = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, top, (HMENU)105, 0, 0);
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    SendMessageW(sb2, SB_SETPARTS, 3, (LPARAM)parts);
    ShowWindow(top, SW_MAXIMIZE);
    printf("  bars made before the parent was maximized (SBARS_SIZEGRIP, then none)\n");
    show("grip, as maximized", sb);
    show("no grip, as maximized", sb2);
    SendMessageW(sb, WM_SIZE, 0, 0);
    SendMessageW(sb2, WM_SIZE, 0, 0);
    show("grip, after WM_SIZE", sb);
    show("no grip, after WM_SIZE", sb2);
    DestroyWindow(sb2);
    DestroyWindow(sb);
    bar_case("made in the maximized parent, SBARS_SIZEGRIP", top, SBARS_SIZEGRIP);
    bar_case("made in the maximized parent, no grip", top, 0);
    ShowWindow(top, SW_RESTORE);
    bar_case("restored again, SBARS_SIZEGRIP", top, SBARS_SIZEGRIP);
    DestroyWindow(top);
    return 0;
}

/* ---- round 1316 ---- */
static LRESULT CALLBACK proc1316(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        printf("      WM_DRAWITEM: wParam %llx, itemID %u, itemData %016llx\n", (unsigned long long)wp, d->itemID, (unsigned long long)d->itemData);
        return 1;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void data_case(HWND sb, int part, const char *label, ULONG_PTR value) {
    wchar_t w[8];
    char a[16];
    int i;
    LRESULT r;
    printf("    part %d, %s: value %016llx\n", part, label, (unsigned long long)value);
    r = SendMessageW(sb, SB_SETTEXTW, part | SBT_OWNERDRAW, (LPARAM)value);
    printf("      SB_SETTEXTW -> %llx\n", (unsigned long long)r);
    for (i = 0; i < 8; i++) w[i] = 0xAAAA;
    r = SendMessageW(sb, SB_GETTEXTW, part, (LPARAM)w);
    printf("      SB_GETTEXTW -> %016llx; buffer %04x %04x %04x\n", (unsigned long long)r, w[0], w[1], w[2]);
    memset(a, 0xAA, sizeof a);
    r = SendMessageW(sb, SB_GETTEXTA, part, (LPARAM)a);
    printf("      SB_GETTEXTA -> %016llx; buffer %02x %02x %02x\n", (unsigned long long)r, (unsigned char)a[0], (unsigned char)a[1], (unsigned char)a[2]);
    r = SendMessageW(sb, SB_GETTEXTW, part, 0);
    printf("      SB_GETTEXTW (no buffer) -> %016llx\n", (unsigned long long)r);
    r = SendMessageW(sb, SB_GETTEXTLENGTHW, part, 0);
    printf("      SB_GETTEXTLENGTHW -> %016llx\n", (unsigned long long)r);
    r = SendMessageW(sb, SB_GETTEXTLENGTHA, part, 0);
    printf("      SB_GETTEXTLENGTHA -> %016llx\n", (unsigned long long)r);
}

static void round_data(HWND parent) {
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    int parts[3] = {100, 200, -1};
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    printf("  owner-drawn values (%d-bit program)\n", (int)(8 * sizeof(void *)));
    data_case(sb, 0, "above 4 GB", (ULONG_PTR)0x123456789ABCDEF0ULL);
    data_case(sb, 0, "low half 0", (ULONG_PTR)0x100000000ULL);
    data_case(sb, 0, "high half 0, low half all ones", (ULONG_PTR)0xFFFFFFFFULL);
    data_case(sb, 0, "-1", (ULONG_PTR)-1);
    data_case(sb, 0, "-2147483648", (ULONG_PTR)(LONG_PTR)-2147483647L - 1);
    data_case(sb, 0, "0x80000000", (ULONG_PTR)0x80000000ULL);
    data_case(sb, 0, "0", 0);
    data_case(sb, 1, "above 4 GB, the other part", (ULONG_PTR)0xAAAAAAAABBBBBBBBULL);
    data_case(sb, 0, "above 4 GB again", (ULONG_PTR)0x123456789ABCDEF0ULL);
    {
        LRESULT r = SendMessageW(sb, SB_GETTEXTW, 1, 0);
        printf("    part 1 after: SB_GETTEXTW (no buffer) -> %016llx\n", (unsigned long long)r);
        r = SendMessageW(sb, SB_SETTEXTW, 0, (LPARAM)L"Plain");
        printf("    part 0 plain text: SB_SETTEXTW -> %llx\n", (unsigned long long)r);
        r = SendMessageW(sb, SB_GETTEXTW, 0, 0);
        printf("      SB_GETTEXTW (no buffer) -> %016llx\n", (unsigned long long)r);
    }
    DestroyWindow(sb);
}

static void hit_case(const char *what, HWND sb) {
    RECT w;
    int ys[5], k;
    GetWindowRect(sb, &w);
    ys[0] = w.top; ys[1] = (w.top + w.bottom) / 2; ys[2] = w.bottom - 1; ys[3] = w.bottom; ys[4] = w.top - 1;
    printf("    %s: style %08lx ex %08lx, window %ld x %ld\n", what, (unsigned long)GetWindowLongW(sb, GWL_STYLE), (unsigned long)GetWindowLongW(sb, GWL_EXSTYLE), w.right - w.left, w.bottom - w.top);
    for (k = 0; k < 5; k++) {
        long x, start = w.left - 2, last = 0x7fffffff;
        printf("      row %ld:", ys[k] - w.top);
        for (x = w.left - 2; x <= w.right + 1; x++) {
            LRESULT r = SendMessageW(sb, WM_NCHITTEST, 0, (LPARAM)(DWORD)(((WORD)x) | ((DWORD)(WORD)ys[k] << 16)));
            long v = (long)r;
            if (v != last) {
                if (last != 0x7fffffff) printf(" [%ld..%ld]=%ld", start - w.left, x - 1 - w.left, last);
                start = x;
                last = v;
            }
        }
        printf(" [%ld..%ld]=%ld\n", start - w.left, x - 1 - w.left, last);
    }
}

static void hit_bar(const char *what, HWND parent, DWORD style, DWORD ex, int themes) {
    int parts[3] = {100, 200, -1};
    HWND sb = CreateWindowExW(ex, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    SendMessageW(sb, WM_SIZE, 0, 0);
    printf("  %s\n", what);
    hit_case("themed", sb);
#ifdef TB_V6
    if (themes) {
        SetWindowTheme(sb, L"", L"");
        hit_case("theme off", sb);
        SendMessageW(sb, WM_SIZE, 0, 0);
        hit_case("theme off, after WM_SIZE", sb);
        SetWindowTheme(sb, NULL, NULL);
        hit_case("theme back", sb);
    }
#endif
    DestroyWindow(sb);
}

static void hshow(const char *when, HWND sb) {
    RECT w, c;
    int b[3] = {-1, -1, -1};
    GetWindowRect(sb, &w);
    GetClientRect(sb, &c);
    SendMessageW(sb, SB_GETBORDERS, 0, (LPARAM)b);
    printf("    %s: window %ld high, client %ld high, SB_GETBORDERS %d %d %d\n", when, w.bottom - w.top, c.bottom, b[0], b[1], b[2]);
}

static void height_case(HWND parent, const char *name, int height) {
    int parts[3] = {100, 200, -1};
    HFONT f = height ? CreateFontW(height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0, L"Segoe UI") : NULL;
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    if (f) SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    SendMessageW(sb, WM_SIZE, 0, 0);
    printf("  %s\n", name);
    hshow("themed", sb);
#ifdef TB_V6
    SetWindowTheme(sb, L"", L"");
    hshow("theme off", sb);
    SendMessageW(sb, WM_SIZE, 0, 0);
    hshow("theme off, WM_SIZE", sb);
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    hshow("theme off, SB_SETPARTS", sb);
    if (f) SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    hshow("theme off, WM_SETFONT", sb);
    SetWindowTheme(sb, NULL, NULL);
    hshow("theme back", sb);
    SendMessageW(sb, WM_SIZE, 0, 0);
    hshow("theme back, WM_SIZE", sb);
#endif
    DestroyWindow(sb);
    if (f) DeleteObject(f);
}


/* The bar's height step by step (round 1316's second look): its font's
 * metrics, WM_SETFONT in each theme state, WM_SIZE with the parent's real
 * size, and the parent resized. */
static void height_steps(HWND parent, const char *name, int height) {
    int parts[3] = {100, 200, -1};
    HFONT f = height ? CreateFontW(height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0, L"Segoe UI") : NULL;
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    RECT pr;
    TEXTMETRICW tm;
    HDC dc = GetDC(sb);
    HFONT old = (HFONT)SelectObject(dc, f ? f : (HFONT)GetStockObject(DEFAULT_GUI_FONT));
    GetTextMetricsW(dc, &tm);
    SelectObject(dc, old);
    ReleaseDC(sb, dc);
    printf("  %s: tmHeight %ld, tmExternalLeading %ld, tmAscent %ld\n", name, tm.tmHeight, tm.tmExternalLeading, tm.tmAscent);
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    hshow("made", sb);
    if (f) SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    hshow("WM_SETFONT", sb);
    if (f) SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    hshow("WM_SETFONT again", sb);
    GetClientRect(parent, &pr);
    SendMessageW(sb, WM_SIZE, SIZE_RESTORED, MAKELPARAM(pr.right, pr.bottom));
    hshow("WM_SIZE with the parent's size", sb);
    SetWindowPos(parent, 0, 0, 0, pr.right + 40, pr.bottom + 40, SWP_NOMOVE | SWP_NOZORDER);
    GetClientRect(parent, &pr);
    SendMessageW(sb, WM_SIZE, SIZE_RESTORED, MAKELPARAM(pr.right, pr.bottom));
    hshow("parent made 40 larger, WM_SIZE", sb);
    sized(404);
#ifdef TB_V6
    SetWindowTheme(sb, L"", L"");
    if (f) SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    hshow("theme off, WM_SETFONT", sb);
    SetWindowTheme(sb, NULL, NULL);
    if (f) SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    hshow("theme back, WM_SETFONT", sb);
    GetClientRect(parent, &pr);
    SendMessageW(sb, WM_SIZE, SIZE_RESTORED, MAKELPARAM(pr.right, pr.bottom));
    hshow("theme back, WM_SIZE", sb);
    SendMessageW(sb, SB_SETMINHEIGHT, 40, 0);
    SendMessageW(sb, WM_SIZE, SIZE_RESTORED, MAKELPARAM(pr.right, pr.bottom));
    hshow("SB_SETMINHEIGHT 40, WM_SIZE", sb);
#endif
    DestroyWindow(sb);
    if (f) DeleteObject(f);
}

static int round1316(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc1316;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Sb1316";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Sb1316", L"Sb1316", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, 0, 0);
    HWND plain = CreateWindowExW(0, L"Sb1316", L"plain", WS_POPUP | WS_CAPTION | WS_VISIBLE, 150, 150, 300, 200, 0, 0, 0, 0);
    printf("sb1316: comctl32 %s, %d-bit\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", (int)(8 * sizeof(void *)));
    printf("round data\n");
    round_data(top);
    printf("round hit\n");
    sized(404);
    hit_bar("WS_OVERLAPPEDWINDOW, client 404, SBARS_SIZEGRIP", top, SBARS_SIZEGRIP, 0, 1);
    hit_bar("WS_OVERLAPPEDWINDOW, client 404, no grip", top, 0, 0, 1);
    hit_bar("WS_OVERLAPPEDWINDOW, client 404, SBARS_SIZEGRIP, WS_EX_LAYOUTRTL", top, SBARS_SIZEGRIP, WS_EX_LAYOUTRTL, 1);
    hit_bar("WS_OVERLAPPEDWINDOW, client 404, CCS_TOP | SBARS_SIZEGRIP", top, CCS_TOP | SBARS_SIZEGRIP, 0, 0);
    hit_bar("WS_POPUP | WS_CAPTION, SBARS_SIZEGRIP", plain, SBARS_SIZEGRIP, 0, 0);
    ShowWindow(top, SW_MAXIMIZE);
    hit_bar("maximized parent, SBARS_SIZEGRIP", top, SBARS_SIZEGRIP, 0, 1);
    hit_bar("maximized parent, no grip", top, 0, 0, 0);
    hit_bar("maximized parent, SBARS_SIZEGRIP, WS_EX_LAYOUTRTL", top, SBARS_SIZEGRIP, WS_EX_LAYOUTRTL, 0);
    ShowWindow(top, SW_RESTORE);
    sized(404);
    printf("round height\n");
    height_case(top, "the default font", 0);
    height_case(top, "Segoe UI -12", -12);
    height_case(top, "Segoe UI -20", -20);
    height_case(top, "Segoe UI -32", -32);
    printf("round height steps\n");
    height_steps(top, "the default font", 0);
    height_steps(top, "Segoe UI -12", -12);
    height_steps(top, "Segoe UI -16", -16);
    height_steps(top, "Segoe UI -20", -20);
    height_steps(top, "Segoe UI -32", -32);
    DestroyWindow(plain);
    DestroyWindow(top);
    return 0;
}


/* ---- round 1343 (#1343, #1344) ---- */
static HDC owner_dc;
static RECT owner_rc;
static int owner_calls;
static COLORREF owner_paint = RGB(255, 0, 0);
static LRESULT CALLBACK proc1343(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DRAWITEM) {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)lp;
        HBRUSH b = CreateSolidBrush(owner_paint);
        owner_dc = d->hDC;
        owner_rc = d->rcItem;
        owner_calls++;
        FillRect(d->hDC, &d->rcItem, b);
        DeleteObject(b);
        return 1;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void font_line(HWND parent, const wchar_t *face, int weight, int height, int stock) {
    HFONT f = stock ? (HFONT)GetStockObject(stock) : CreateFontW(height, 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0, face);
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    TEXTMETRICW tm;
    HDC dc = GetDC(sb);
    HFONT old = (HFONT)SelectObject(dc, f);
    RECT w;
    int b[3] = {-1, -1, -1};
    long h1;
    GetTextMetricsW(dc, &tm);
    SelectObject(dc, old);
    ReleaseDC(sb, dc);
    SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    GetWindowRect(sb, &w);
    h1 = w.bottom - w.top;
    SendMessageW(sb, SB_GETBORDERS, 0, (LPARAM)b);
    printf("  %ls w%d h%d s%d: tmHeight %ld asc %ld desc %ld intlead %ld extlead %ld avgw %ld: bar %ld, borders %d %d %d",
           face, weight, height, stock, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading, tm.tmAveCharWidth, h1, b[0], b[1], b[2]);
#ifdef TB_V6
    SetWindowTheme(sb, L"", L"");
    SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    GetWindowRect(sb, &w);
    printf(", theme off %ld", (long)(w.bottom - w.top));
#endif
    printf("\n");
    DestroyWindow(sb);
    if (!stock) DeleteObject(f);
}

static void min_line(HWND parent, const char *what, int height, int minh, int borders) {
    (void)borders;
    HFONT f = height ? CreateFontW(height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, CLEARTYPE_QUALITY, 0, L"Segoe UI") : NULL;
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    RECT w, pr;
    int b[3] = {-1, -1, -1};
    LRESULT r1 = 0;
#ifdef TB_V6
    SetWindowTheme(sb, L"", L"");
#endif
    if (f) SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    GetClientRect(parent, &pr);
    if (minh >= 0) r1 = SendMessageW(sb, SB_SETMINHEIGHT, minh, 0);
    GetWindowRect(sb, &w);
    printf("  %s: SB_SETMINHEIGHT -> %lld, immediately %ld", what, (long long)r1, w.bottom - w.top);
    SendMessageW(sb, WM_SIZE, SIZE_RESTORED, MAKELPARAM(pr.right, pr.bottom));
    GetWindowRect(sb, &w);
    SendMessageW(sb, SB_GETBORDERS, 0, (LPARAM)b);
    printf(", after WM_SIZE %ld, SB_GETBORDERS %d %d %d", w.bottom - w.top, b[0], b[1], b[2]);
    if (f) SendMessageW(sb, WM_SETFONT, (WPARAM)f, TRUE);
    GetWindowRect(sb, &w);
    printf(", after WM_SETFONT %ld\n", w.bottom - w.top);
    DestroyWindow(sb);
    if (f) DeleteObject(f);
}

static void print_case(HWND parent, const char *what, UINT msg, LPARAM lp, int stock_dc) {
    HWND sb = CreateWindowExW(0, STATUSCLASSNAMEW, L"Ready", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, (HMENU)104, 0, 0);
    int parts[3] = {100, 200, -1};
    HDC wdc = GetDC(0);
    HDC mem = CreateCompatibleDC(wdc);
    HBITMAP bm = CreateCompatibleBitmap(wdc, 404, 60);
    HBITMAP ob = (HBITMAP)SelectObject(mem, bm);
    RECT all = {0, 0, 404, 60};
    HBRUSH white = (HBRUSH)GetStockObject(WHITE_BRUSH);
    COLORREF px;
    LRESULT r;
    SetWindowPos(sb, 0, 0, 0, 404, 22, SWP_NOZORDER);
    SendMessageW(sb, SB_SETPARTS, 3, (LPARAM)parts);
    SendMessageW(sb, SB_SETTEXTW, 0 | SBT_OWNERDRAW, 0x1234);
    FillRect(mem, &all, white);
    owner_dc = (HDC)0;
    owner_calls = 0;
    r = SendMessageW(sb, msg, (WPARAM)mem, lp);
    (void)stock_dc;
    px = GetPixel(mem, 50, 10);
    printf("  %s: -> %lld, WM_DRAWITEM calls %d, hDC is the caller's %d, rcItem %ld %ld %ld %ld, caller's bitmap pixel (50,10) %06lx\n",
           what, (long long)r, owner_calls, owner_dc == mem, owner_rc.left, owner_rc.top, owner_rc.right, owner_rc.bottom, (unsigned long)px);
    SelectObject(mem, ob);
    DeleteObject(bm);
    DeleteDC(mem);
    ReleaseDC(0, wdc);
    DestroyWindow(sb);
}

static int round1343(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES};
    static const wchar_t *faces[] = {L"Segoe UI", L"Arial", L"Tahoma", L"Courier New", L"Times New Roman", L"Verdana", L"Consolas", L"Microsoft Sans Serif"};
    static const int stocks[] = {SYSTEM_FONT, SYSTEM_FIXED_FONT, DEFAULT_GUI_FONT, OEM_FIXED_FONT, ANSI_FIXED_FONT, ANSI_VAR_FONT};
    int i, h;
    WNDCLASSW wc;
    InitCommonControlsEx(&icc);
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc1343;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Sb1343";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Sb1343", L"Sb1343", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, 0, 0);
    printf("sb1343: comctl32 %s, %d-bit\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", (int)(8 * sizeof(void *)));
    printf("round metrics\n");
    printf("  SM_CYBORDER %d, SM_CYEDGE %d, SM_CYFIXEDFRAME %d, SM_CYSIZEFRAME %d, SM_CXBORDER %d, SM_CXEDGE %d\n",
           GetSystemMetrics(SM_CYBORDER), GetSystemMetrics(SM_CYEDGE), GetSystemMetrics(SM_CYFIXEDFRAME), GetSystemMetrics(SM_CYSIZEFRAME), GetSystemMetrics(SM_CXBORDER), GetSystemMetrics(SM_CXEDGE));
    printf("round fonts\n");
    for (i = 0; i < (int)(sizeof stocks / sizeof stocks[0]); i++) font_line(top, L"stock", 0, 0, stocks[i]);
    for (i = 0; i < (int)(sizeof faces / sizeof faces[0]); i++)
        for (h = 6; h <= 60; h += (h < 24 ? 1 : 4)) font_line(top, faces[i], FW_NORMAL, -h, 0);
    font_line(top, L"Segoe UI", FW_BOLD, -16, 0);
    font_line(top, L"Segoe UI", FW_BOLD, -32, 0);
    font_line(top, L"Segoe UI", FW_NORMAL, 16, 0);
    font_line(top, L"Segoe UI", FW_NORMAL, 32, 0);
    printf("round min height and borders\n");
    min_line(top, "default font, nothing", 0, -1, 0);
    min_line(top, "default font, min 0", 0, 0, 0);
    min_line(top, "default font, min 10", 0, 10, 0);
    min_line(top, "default font, min 30", 0, 30, 0);
    min_line(top, "default font, min 50", 0, 50, 0);
    min_line(top, "default font, borders 3 4 5", 0, -1, 1);
    min_line(top, "default font, min 30, borders 3 4 5", 0, 30, 1);
    min_line(top, "Segoe UI -20, nothing", -20, -1, 0);
    min_line(top, "Segoe UI -20, min 30", -20, 30, 0);
    min_line(top, "Segoe UI -20, min 60", -20, 60, 0);
    min_line(top, "Segoe UI -20, borders 3 4 5", -20, -1, 1);
    min_line(top, "Segoe UI -32, min 30", -32, 30, 0);
    printf("round print\n");
    print_case(top, "WM_PRINTCLIENT PRF_CLIENT", WM_PRINTCLIENT, PRF_CLIENT, 0);
    print_case(top, "WM_PRINTCLIENT PRF_CLIENT | PRF_ERASEBKGND", WM_PRINTCLIENT, PRF_CLIENT | PRF_ERASEBKGND, 0);
    print_case(top, "WM_PRINTCLIENT 0", WM_PRINTCLIENT, 0, 0);
    print_case(top, "WM_PAINT with a DC", WM_PAINT, 0, 0);
    DestroyWindow(top);
    return 0;
}

int main(int argc, char **argv) {
    if (argc > 1 && !strcmp(argv[1], "1316")) return round1316();
    if (argc > 1 && !strcmp(argv[1], "1343")) return round1343();
    return round1303();
}
