/* What makes IsAppThemed 1 (#1082). theme1080b saw 0 before a program's
 * first window and 1 after it, with or without comctl32 6 in the manifest;
 * this asks which step flips it, each in a fresh process (the answer is per
 * process): nothing, a GUI thread (PeekMessage), GetDC, RegisterClass,
 * OpenThemeData with no window, a message-only window, a hidden and then
 * shown top-level window, a hidden popup and a STATIC control, a window made
 * on another thread, SetThemeAppProperties before and after the first
 * window, and IsAppThemed inside the first window's WM_NCCREATE/WM_CREATE.
 * Each line prints IsThemeActive, IsAppThemed and GetThemeAppProperties.
 * Round 2 (theme1082 times/spin/late/uxonly): when IsAppThemed flips in a
 * process that makes no GUI call at all: never by time; IsThemeActive
 * flips it. Round 3: every mode again asking IsAppThemed alone, and
 * IsThemeActive, GetThemeAppProperties, SetThemeAppProperties, IsThemeActive
 * on another thread, composition and LoadLibrary(comctl32) by themselves.
 *
 * cl /nologo /W3 theme1082.c uxtheme.lib user32.lib gdi32.lib
 * cl /nologo /W3 /DV6 /Fetheme1082m.exe theme1082.c uxtheme.lib user32.lib gdi32.lib
 * cl /nologo /W3 /Fetheme1082w.exe theme1082.c uxtheme.lib user32.lib gdi32.lib /link /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup
 * cl /nologo /W3 /DV6 /Fetheme1082wm.exe theme1082.c uxtheme.lib user32.lib gdi32.lib /link /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup
 *
 * theme1082.exe run EXE  runs EXE once per mode, its output to this one's. */
#ifdef V6
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif
#include <windows.h>
#include <uxtheme.h>
#include <stdio.h>
#include <string.h>

/* Round 3: IsAppThemed alone (round 1 printed IsThemeActive with it, and
 * MSVC evaluates printf's arguments right to left: IsThemeActive itself
 * flipped IsAppThemed for the lines after "at start"). */
static void state(const char *when) {
    int themed = IsAppThemed();
    printf("  %-34s IsAppThemed %d\n", when, themed);
    fflush(stdout);
}

static int log_create;

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (log_create && msg == WM_NCCREATE) state("in WM_NCCREATE");
    if (log_create && msg == WM_CREATE) state("in WM_CREATE");
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void reg(void) {
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.lpszClassName = L"theme1082";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassW(&wc);
}

static HWND top(DWORD style) {
    return CreateWindowExW(0, L"theme1082", L"theme1082", style, 50, 50, 300, 200, NULL, NULL, NULL, NULL);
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

static DWORD WINAPI other_thread(LPVOID unused) {
    (void)unused;
    HWND w = top(WS_OVERLAPPEDWINDOW);
    state("other thread, after its window");
    DestroyWindow(w);
    return 0;
}

static const char *modes[] = {
    "none", "peek", "getdc", "register", "opentheme", "msgonly", "hidden", "popup", "static",
    "thread", "props0", "props0after", "create", "times", "late", "spin", "uxonly",
    "active", "getprops", "setprops", "activethread", "composition", "loadlib", NULL,
};

static int mode(const char *m) {
    printf("%s:\n", m);
    if (strcmp(m, "times") && strcmp(m, "spin") && strcmp(m, "late") && strcmp(m, "uxonly") && strcmp(m, "getprops")) state("at start");
    if (!strcmp(m, "none")) {
        Sleep(200);
        state("200 ms later");
    } else if (!strcmp(m, "peek")) {
        MSG msg;
        PeekMessageW(&msg, NULL, 0, 0, PM_NOREMOVE);
        state("after PeekMessage");
    } else if (!strcmp(m, "getdc")) {
        HDC dc = GetDC(NULL);
        state("after GetDC(NULL)");
        ReleaseDC(NULL, dc);
    } else if (!strcmp(m, "register")) {
        reg();
        state("after RegisterClass");
    } else if (!strcmp(m, "opentheme")) {
        HTHEME t = OpenThemeData(NULL, L"Button");
        state(t ? "after OpenThemeData(NULL) opened" : "after OpenThemeData(NULL) NULL");
        if (t) CloseThemeData(t);
    } else if (!strcmp(m, "msgonly")) {
        reg();
        HWND w = CreateWindowExW(0, L"theme1082", L"m", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
        state(w ? "after a message-only window" : "message-only window failed");
        pump();
        state("message-only, pumped");
        DestroyWindow(w);
        state("message-only destroyed");
    } else if (!strcmp(m, "hidden")) {
        reg();
        HWND w = top(WS_OVERLAPPEDWINDOW);
        state("after a hidden top-level window");
        pump();
        state("hidden, pumped");
        ShowWindow(w, SW_SHOW);
        state("after ShowWindow");
        pump();
        state("shown, pumped");
        DestroyWindow(w);
        state("after DestroyWindow");
    } else if (!strcmp(m, "popup")) {
        reg();
        HWND w = top(WS_POPUP);
        state("after a hidden popup");
        DestroyWindow(w);
        state("popup destroyed");
    } else if (!strcmp(m, "static")) {
        HWND w = CreateWindowExW(0, L"STATIC", L"s", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
        state(w ? "after a STATIC popup" : "STATIC failed");
        DestroyWindow(w);
    } else if (!strcmp(m, "thread")) {
        reg();
        HANDLE t = CreateThread(NULL, 0, other_thread, NULL, 0, NULL);
        WaitForSingleObject(t, INFINITE);
        CloseHandle(t);
        state("main thread, the other's window gone");
    } else if (!strcmp(m, "props0")) {
        SetThemeAppProperties(0);
        state("after SetThemeAppProperties(0)");
        reg();
        HWND w = top(WS_OVERLAPPEDWINDOW | WS_VISIBLE);
        pump();
        state("then a window");
        SetThemeAppProperties(STAP_ALLOW_NONCLIENT | STAP_ALLOW_CONTROLS);
        state("then SetThemeAppProperties(3)");
        SetThemeAppProperties(STAP_ALLOW_NONCLIENT);
        state("then SetThemeAppProperties(1)");
        SetThemeAppProperties(STAP_ALLOW_CONTROLS);
        state("then SetThemeAppProperties(2)");
        DestroyWindow(w);
    } else if (!strcmp(m, "props0after")) {
        reg();
        HWND w = top(WS_OVERLAPPEDWINDOW | WS_VISIBLE);
        pump();
        state("after a shown window");
        SetThemeAppProperties(0);
        state("then SetThemeAppProperties(0)");
        SetThemeAppProperties(STAP_ALLOW_NONCLIENT | STAP_ALLOW_CONTROLS | STAP_ALLOW_WEBCONTENT);
        state("then SetThemeAppProperties(7)");
        DestroyWindow(w);
    } else if (!strcmp(m, "create")) {
        reg();
        log_create = 1;
        HWND w = top(WS_OVERLAPPEDWINDOW);
        log_create = 0;
        state("after CreateWindowEx returned");
        DestroyWindow(w);
    } else if (!strcmp(m, "times") || !strcmp(m, "spin")) {
        /* IsAppThemed only (no printing until the end), every ms (Sleep, or
         * a busy loop that never waits) for 400 ms: when it flips. */
        LARGE_INTEGER f, t0, t;
        QueryPerformanceFrequency(&f);
        QueryPerformanceCounter(&t0);
        int last = IsAppThemed(), flips = 0;
        double at[8];
        int to[8];
        for (;;) {
            QueryPerformanceCounter(&t);
            double ms = (double)(t.QuadPart - t0.QuadPart) * 1000.0 / (double)f.QuadPart;
            if (ms > 400) break;
            int now = IsAppThemed();
            if (now != last && flips < 8) { at[flips] = ms; to[flips++] = now; }
            last = now;
            if (m[0] == 't') Sleep(1);
        }
        printf("  first IsAppThemed then %d flips\n", flips);
        for (int i = 0; i < flips; i++) printf("  to %d at %.1f ms\n", to[i], at[i]);
        state("at the end");
    } else if (!strcmp(m, "late")) {
        /* No uxtheme or user32 call for 300 ms, then the first. */
        Sleep(300);
        int themed = IsAppThemed();
        printf("  IsAppThemed first asked after 300 ms: %d\n", themed);
    } else if (!strcmp(m, "uxonly")) {
        /* Before anything: IsAppThemed asked first, then IsThemeActive,
         * GetThemeAppProperties. */
        int a = IsAppThemed(), b = IsThemeActive(), c = IsAppThemed();
        DWORD d = GetThemeAppProperties();
        int e = IsAppThemed();
        printf("  IsAppThemed %d IsThemeActive %d IsAppThemed %d GetThemeAppProperties %lu IsAppThemed %d\n", a, b, c, (unsigned long)d, e);
    } else if (!strcmp(m, "active")) {
        int a = IsThemeActive();
        state(a ? "after IsThemeActive (1)" : "after IsThemeActive (0)");
    } else if (!strcmp(m, "getprops")) {
        DWORD p = GetThemeAppProperties();
        printf("  GetThemeAppProperties %lu\n", (unsigned long)p);
        state("after GetThemeAppProperties");
    } else if (!strcmp(m, "setprops")) {
        SetThemeAppProperties(STAP_ALLOW_NONCLIENT | STAP_ALLOW_CONTROLS);
        state("after SetThemeAppProperties(3)");
    } else if (!strcmp(m, "activethread")) {
        HANDLE t = CreateThread(NULL, 0, (LPTHREAD_START_ROUTINE)IsThemeActive, NULL, 0, NULL);
        WaitForSingleObject(t, INFINITE);
        CloseHandle(t);
        state("after IsThemeActive on another thread");
    } else if (!strcmp(m, "composition")) {
        BOOL on = FALSE;
        HMODULE dwm = LoadLibraryA("dwmapi.dll");
        typedef HRESULT (WINAPI *Dwm)(BOOL *);
        Dwm f = dwm ? (Dwm)GetProcAddress(dwm, "DwmIsCompositionEnabled") : NULL;
        if (f) f(&on);
        state("after DwmIsCompositionEnabled");
        int c = IsCompositionActive();
        state(c ? "after IsCompositionActive (1)" : "after IsCompositionActive (0)");
    } else if (!strcmp(m, "loadlib")) {
        LoadLibraryA("comctl32.dll");
        state("after LoadLibrary(comctl32)");
    } else {
        printf("  unknown mode\n");
        return 1;
    }
    fflush(stdout);
    return 0;
}

static int run(const char *exe) {
    for (int i = 0; modes[i]; i++) {
        char cmd[512];
        _snprintf(cmd, sizeof cmd, "\"%s\" %s", exe, modes[i]);
        STARTUPINFOA si = {sizeof si};
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        si.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        si.hStdError = GetStdHandle(STD_ERROR_HANDLE);
        PROCESS_INFORMATION pi;
        fflush(stdout);
        if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
            printf("%s: CreateProcess failed %lu\n", modes[i], GetLastError());
            continue;
        }
        if (WaitForSingleObject(pi.hProcess, 20000) != WAIT_OBJECT_0) {
            printf("%s: timed out\n", modes[i]);
            TerminateProcess(pi.hProcess, 1);
        }
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        fflush(stdout);
    }
    return 0;
}

int main(int argc, char **argv) {
    if (argc >= 3 && !strcmp(argv[1], "run")) {
        printf("== %s\n", argv[2]);
        return run(argv[2]);
    }
    if (argc >= 2) return mode(argv[1]);
    printf("theme1082.exe run EXE | theme1082.exe MODE\n");
    return 1;
}
