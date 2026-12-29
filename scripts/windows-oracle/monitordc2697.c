/* #2697: what CreateDC and CreateIC (A and W) answer for a monitor's device
 * name in each position, and what such a DC says of itself.
 * #2647: what ImmGetDefaultIMEWnd answers.
 *
 *   cl /nologo /W3 monitordc2697.c gdi32.lib user32.lib imm32.lib
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <imm.h>
#include <stdio.h>
#include <string.h>

static const char *NAMES[] = {
    NULL, "", "DISPLAY", "display", "\\\\.\\DISPLAY1", "\\\\.\\display1",
    "\\\\.\\DISPLAY1\\Monitor0", "\\\\.\\DISPLAY9", "\\\\.\\DISPLAY0",
    "\\\\.\\DISPLAY", "DISPLAY1", "\\\\.\\DISPLAY1\\", "nothing",
};
#define COUNT ((int)(sizeof NAMES / sizeof NAMES[0]))

static const char *shown(const char *s) { return s ? (s[0] ? s : "\"\"") : "NULL"; }

static const WCHAR *wide(const char *s, WCHAR *out) {
    if (!s) return NULL;
    MultiByteToWideChar(CP_ACP, 0, s, -1, out, 128);
    return out;
}

static BOOL CALLBACK monitor(HMONITOR m, HDC dc, LPRECT r, LPARAM p) {
    (void)m;
    printf(" monitor{dc=%d rect=%ld,%ld,%ld,%ld}", dc != NULL, r->left, r->top, r->right, r->bottom);
    ++*(int *)p;
    return TRUE;
}

static void describe(HDC dc) {
    static const int caps[] = { TECHNOLOGY, HORZRES, VERTRES, HORZSIZE, VERTSIZE, LOGPIXELSX,
        LOGPIXELSY, BITSPIXEL, PLANES, NUMCOLORS, RASTERCAPS, DESKTOPHORZRES, DESKTOPVERTRES,
        VREFRESH, PHYSICALWIDTH };
    RECT clip = { 0 };
    POINT org = { -1, -1 };
    DWORD type = GetObjectType(dc);
    int i, box, seen = 0;
    printf(" type=%lu caps=", type);
    for (i = 0; i < (int)(sizeof caps / sizeof caps[0]); i++)
        printf("%s%d", i ? "," : "", GetDeviceCaps(dc, caps[i]));
    box = GetClipBox(dc, &clip);
    GetDCOrgEx(dc, &org);
    printf(" clip=%d:%ld,%ld,%ld,%ld org=%ld,%ld window=%d", box, clip.left, clip.top, clip.right,
        clip.bottom, org.x, org.y, WindowFromDC(dc) != NULL);
    EnumDisplayMonitors(dc, NULL, monitor, (LPARAM)&seen);
    printf(" monitors=%d", seen);
}

static void one(const char *fn, const char *driver, const char *device, const char *port) {
    WCHAR a[128], b[128], c[128];
    HDC dc;
    DWORD error;
    int ic = fn[6] == 'I', w = fn[strlen(fn) - 1] == 'W';
    SetLastError(0xDEADBEEF);
    if (w)
        dc = (ic ? CreateICW : CreateDCW)(wide(driver, a), wide(device, b), wide(port, c), NULL);
    else
        dc = (ic ? CreateICA : CreateDCA)(driver, device, port, NULL);
    error = GetLastError();
    printf("%s driver=%s device=%s", fn, shown(driver), shown(device));
    if (port) printf(" port=%s", port);
    printf(" -> %d error=%lu", dc != NULL, error);
    if (dc) {
        describe(dc);
        DeleteDC(dc);
    }
    printf("\n");
}

static void dcs(void) {
    static const char *fns[] = { "CreateDCA", "CreateDCW", "CreateICA", "CreateICW" };
    DISPLAY_DEVICEA d;
    MONITORINFOEXA mi;
    POINT zero = { 0, 0 };
    HMONITOR m = MonitorFromPoint(zero, MONITOR_DEFAULTTOPRIMARY);
    HDC screen = GetDC(NULL);
    int f, i;
    memset(&mi, 0, sizeof mi);
    mi.cbSize = sizeof mi;
    GetMonitorInfoA(m, (MONITORINFO *)&mi);
    printf("primary device=%s rect=%ld,%ld,%ld,%ld work=%ld,%ld,%ld,%ld flags=%lu\n", mi.szDevice,
        mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom,
        mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom, mi.dwFlags);
    for (i = 0;; i++) {
        d.cb = sizeof d;
        if (!EnumDisplayDevicesA(NULL, i, &d, 0)) break;
        printf("adapter %d name=%s state=0x%lx\n", i, d.DeviceName, d.StateFlags);
    }
    printf("GetDC(NULL)");
    describe(screen);
    printf("\n");
    ReleaseDC(NULL, screen);
    for (f = 0; f < 4; f++) {
        for (i = 0; i < COUNT; i++) {
            const char *x = NAMES[i];
            one(fns[f], x, NULL, NULL);
            if (!x) continue;
            one(fns[f], NULL, x, NULL);
            one(fns[f], x, x, NULL);
            one(fns[f], "DISPLAY", x, NULL);
            one(fns[f], x, "DISPLAY", NULL);
        }
        one(fns[f], "\\\\.\\DISPLAY1", "nothing", NULL);
        one(fns[f], "nothing", "\\\\.\\DISPLAY1", NULL);
        one(fns[f], "WINSPOOL", "\\\\.\\DISPLAY1", NULL);
        one(fns[f], "\\\\.\\DISPLAY1", "\\\\.\\DISPLAY9", NULL);
        one(fns[f], "\\\\.\\DISPLAY9", "\\\\.\\DISPLAY1", NULL);
        one(fns[f], "\\\\.\\DISPLAY1", NULL, "nothing");
        one(fns[f], "DISPLAY", NULL, "nothing");
    }
}

/* ── ImmGetDefaultIMEWnd ── */

static HWND other_window;
static HWND other_ime_seen_here;
static HANDLE made, done;

static void about(const char *what, HWND of) {
    HWND ime;
    DWORD error;
    char cls[64] = "", title[64] = "";
    RECT r = { 0 };
    SetLastError(0xDEADBEEF);
    ime = ImmGetDefaultIMEWnd(of);
    error = GetLastError();
    printf("ime %s -> %d error=%lu", what, ime != NULL, error);
    if (ime) {
        HWND parent = GetAncestor(ime, GA_PARENT), owner = GetWindow(ime, GW_OWNER);
        GetClassNameA(ime, cls, sizeof cls);
        GetWindowTextA(ime, title, sizeof title);
        GetWindowRect(ime, &r);
        printf(" window=%d class=%s title=%s style=0x%lx ex=0x%lx parent=%s owner=%s visible=%d"
               " rect=%ld,%ld,%ld,%ld samethread=%d unicode=%d same_as_window=%d",
            IsWindow(ime) != 0, cls, title, (DWORD)GetWindowLongA(ime, GWL_STYLE),
            (DWORD)GetWindowLongA(ime, GWL_EXSTYLE),
            parent == GetDesktopWindow() ? "desktop" : parent ? "other" : "none",
            !owner ? "none" : owner == of ? "the-window" : "another",
            IsWindowVisible(ime) != 0, r.left, r.top, r.right, r.bottom,
            of && GetWindowThreadProcessId(ime, NULL) == GetWindowThreadProcessId(of, NULL),
            IsWindowUnicode(ime) != 0, ime == of);
    }
    printf("\n");
}

static BOOL CALLBACK thread_window(HWND w, LPARAM p) {
    char cls[64] = "", title[64] = "";
    (void)p;
    GetClassNameA(w, cls, sizeof cls);
    GetWindowTextA(w, title, sizeof title);
    printf(" [%s|%s]", cls, title);
    return TRUE;
}

static void list(const char *what) {
    printf("thread windows %s:", what);
    EnumThreadWindows(GetCurrentThreadId(), thread_window, 0);
    printf("\n");
}

static DWORD WINAPI other(LPVOID p) {
    MSG msg;
    (void)p;
    other_window = CreateWindowExA(0, "STATIC", "other", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, 0, 0, 0, 0);
    about("own window on a second thread", other_window);
    other_ime_seen_here = ImmGetDefaultIMEWnd(other_window);
    SetEvent(made);
    while (MsgWaitForMultipleObjects(1, &done, FALSE, 10000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
        while (PeekMessageA(&msg, 0, 0, 0, PM_REMOVE)) DispatchMessageA(&msg);
    DestroyWindow(other_window);
    return 0;
}

static void imes(void) {
    HWND a, b, child, message, popup, first, shell, found;
    HANDLE thread;
    MSG msg;
    list("before any window");
    about("NULL before any window", NULL);
    a = CreateWindowExA(0, "STATIC", "first", WS_OVERLAPPEDWINDOW, 0, 0, 200, 200, 0, 0, 0, 0);
    list("after the first window");
    about("hidden window", a);
    ShowWindow(a, SW_SHOW);
    SetFocus(a);
    printf("focus on first=%d\n", GetFocus() == a);
    about("window with the focus", a);
    b = CreateWindowExA(0, "STATIC", "second", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 10, 10, 200, 200, 0, 0, 0, 0);
    SetFocus(a);
    about("window without the focus", b);
    first = ImmGetDefaultIMEWnd(a);
    printf("two windows of a thread share it=%d\n", first == ImmGetDefaultIMEWnd(b));
    child = CreateWindowExA(0, "STATIC", "child", WS_CHILD | WS_VISIBLE, 0, 0, 50, 50, a, 0, 0, 0);
    about("child window", child);
    printf("child shares it=%d\n", first == ImmGetDefaultIMEWnd(child));
    popup = CreateWindowExA(0, "STATIC", "popup", WS_POPUP, 0, 0, 50, 50, a, 0, 0, 0);
    about("owned popup", popup);
    message = CreateWindowExA(0, "STATIC", "message", 0, 0, 0, 0, 0, HWND_MESSAGE, 0, 0, 0);
    about("message-only window", message);
    printf("message-only shares it=%d\n", first == ImmGetDefaultIMEWnd(message));
    about("NULL with windows", NULL);
    about("a handle that is no window", (HWND)(INT_PTR)0x7ffe);
    about("the desktop window", GetDesktopWindow());
    about("the IME window itself", first);
    shell = FindWindowA("Shell_TrayWnd", NULL);
    printf("another process's window found=%d\n", shell != NULL);
    if (shell) about("another process's window", shell);
    found = FindWindowExA(NULL, NULL, "IME", NULL);
    printf("FindWindowEx class IME finds one=%d\n", found != NULL);
    printf("IMC_GETOPENSTATUS=%ld IMC_GETCONVERSIONMODE=%ld WM_NULL=%ld\n",
        (long)SendMessageA(first, WM_IME_CONTROL, 5 /* IMC_GETOPENSTATUS */, 0),
        (long)SendMessageA(first, WM_IME_CONTROL, 1 /* IMC_GETCONVERSIONMODE */, 0),
        (long)SendMessageA(first, WM_NULL, 0, 0));
    made = CreateEventA(NULL, TRUE, FALSE, NULL);
    done = CreateEventA(NULL, TRUE, FALSE, NULL);
    thread = CreateThread(NULL, 0, other, NULL, 0, NULL);
    while (MsgWaitForMultipleObjects(1, &made, FALSE, 10000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
        while (PeekMessageA(&msg, 0, 0, 0, PM_REMOVE)) DispatchMessageA(&msg);
    about("another thread's window", other_window);
    printf("the other thread has its own=%d same answer from here=%d\n",
        ImmGetDefaultIMEWnd(other_window) != first, ImmGetDefaultIMEWnd(other_window) == other_ime_seen_here);
    SetEvent(done);
    WaitForSingleObject(thread, 10000);
    DestroyWindow(popup);
    DestroyWindow(message);
    DestroyWindow(b);
    DestroyWindow(a);
    list("after every window is destroyed");
    printf("kept after the windows=%d\n", IsWindow(first) != 0);
    about("a destroyed window", a);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("width=%d\n", (int)sizeof(void *) * 8);
    imes();
    dcs();
    return 0;
}
