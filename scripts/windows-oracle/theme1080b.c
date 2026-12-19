/* SetWindowTheme in a program WITHOUT comctl32 6 in its manifest (#1080:
 * LibreOffice calls it while it paints, in dark mode): IsAppThemed before
 * and after the first window, and the messages a top-level window gets
 * (sent, then posted) for SetWindowTheme with a sub-application, the same
 * again, "CFD", NULL names and empty names.
 *
 * cl /nologo /W3 theme1080b.c uxtheme.lib user32.lib gdi32.lib
 * cl /nologo /W3 /DV6 /Fetheme1080bm.exe theme1080b.c uxtheme.lib user32.lib gdi32.lib */
#ifdef V6
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif
#include <windows.h>
#include <uxtheme.h>
#include <stdio.h>

static int logging;
static const char *phase = "";

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (logging && msg != WM_GETICON && msg != WM_NCHITTEST && msg != WM_SETCURSOR && msg != WM_MOUSEMOVE && msg != WM_GETOBJECT)
        printf("  [%s] msg %#x wp=%#Ix lp=%#Ix\n", phase, msg, wp, lp);
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void pump(void) {
    MSG m;
    DWORD end = GetTickCount() + 150;
    while (GetTickCount() < end) {
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        Sleep(5);
    }
}

static void set(HWND w, const char *what, const wchar_t *sub, const wchar_t *ids) {
    phase = what;
    logging = 1;
    HRESULT hr = SetWindowTheme(w, sub, ids);
    printf("SetWindowTheme %s = %#lx\n", what, (unsigned long)hr);
    phase = "posted";
    pump();
    logging = 0;
    printf("  GetWindowTheme %s\n", GetWindowTheme(w) ? "set" : "NULL");
}

int main(void) {
#ifdef V6
    printf("with comctl32 6\n");
#else
    printf("without comctl32 6\n");
#endif
    printf("before any window: IsThemeActive %d IsAppThemed %d\n", IsThemeActive(), IsAppThemed());
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.lpszClassName = L"theme1080b";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassW(&wc);
    HWND w = CreateWindowExW(0, L"theme1080b", L"theme1080b", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 50, 50, 300, 200, NULL, NULL, NULL, NULL);
    pump();
    printf("after a window: IsThemeActive %d IsAppThemed %d GetWindowTheme %s\n", IsThemeActive(), IsAppThemed(), GetWindowTheme(w) ? "set" : "NULL");
    HTHEME t = OpenThemeData(w, L"Button");
    printf("OpenThemeData(window, Button) %s, GetWindowTheme %s\n", t ? "opened" : "NULL", GetWindowTheme(w) ? "set" : "NULL");
    set(w, "Explorer", L"Explorer", NULL);
    set(w, "Explorer again", L"Explorer", NULL);
    set(w, "CFD", L"CFD", NULL);
    set(w, "NULL NULL", NULL, NULL);
    set(w, "NULL NULL again", NULL, NULL);
    set(w, "empty", L"", L"");
    DestroyWindow(w);
    return 0;
}
