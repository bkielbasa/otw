/* What a themed (comctl32 version 6) status bar leaves at its right for the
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

int main(void) {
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
