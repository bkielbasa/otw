/* DELAYCB.EXE: clipboard delayed rendering between processes (#519).
 *
 * The owner promises Unicode text and a format of its own with
 * SetClipboardData(format, NULL), as Excel, Word, Paint and every MFC/OLE
 * clipboard do, and starts itself again as a second process ("paste"):
 * that one's GetClipboardData sends the owner WM_RENDERFORMAT and waits
 * while the owner renders (the owner pumps messages while it waits for
 * the child). Only what was asked for is rendered. Then the owner
 * destroys its window: WM_RENDERALLFORMATS comes before WM_DESTROY, it
 * renders the rest, and a third process ("after") finds it there with
 * nobody owning the clipboard. Exit code: the number of failed checks.
 * "DELAYCB.EXE hold" promises the text and keeps its window up, its title
 * counting the owner's WM_RENDERFORMATs: clipboard history's asks (#670),
 * on the desktop.
 *
 * OTW's unit test of the same steps, without the program:
 * `delaycb_guest_steps_promise_paste_elsewhere_and_the_owner_going` in
 * crates/otw-win32-core/src/win32/clipboard.rs. Keep the two alike. */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

static HWND window;
static UINT custom;
static int asked_text, asked_custom, asked_other, asked_all, failed;
static const WCHAR text[] = L"Za\x017C\x00F3\x0142\x0107 \xD83D\xDE00 delayed";
static const char at_the_end[] = "rendered at the end";

#define CHECK(cond, ...)                                    \
    do {                                                    \
        if (!(cond)) {                                      \
            printf("FAILED (line %d): ", __LINE__);         \
            printf(__VA_ARGS__);                            \
            printf("\n");                                   \
            failed++;                                       \
        }                                                   \
    } while (0)

static HANDLE block(const void *data, SIZE_T size) {
    HANDLE h = GlobalAlloc(GMEM_MOVEABLE, size);
    memcpy(GlobalLock(h), data, size);
    GlobalUnlock(h);
    return h;
}

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_RENDERFORMAT:
        if (wparam == CF_UNICODETEXT) {
            asked_text++;
            SetClipboardData(CF_UNICODETEXT, block(text, sizeof text));
        } else if (wparam == custom) {
            asked_custom++;
            SetClipboardData(custom, block("custom data", 12));
        } else {
            asked_other++;
        }
        return 0;
    case WM_RENDERALLFORMATS:
        asked_all++;
        /* As Microsoft's sample does: open, check it is still ours,
         * render what nobody asked for yet, close. */
        if (OpenClipboard(hwnd)) {
            if (GetClipboardOwner() == hwnd) SetClipboardData(custom, block(at_the_end, sizeof at_the_end));
            CloseClipboard();
        }
        return 0;
    case WM_DESTROY:
        printf("WM_DESTROY: WM_RENDERALLFORMATS came first: %s\n", asked_all ? "yes" : "no");
        if (strstr(GetCommandLineA(), " hold")) PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

/* This program again, as `mode`, while this one answers its messages.
 * Its exit code (the failed checks there). */
static DWORD run_child(const char *mode) {
    char exe[MAX_PATH], line[MAX_PATH + 32];
    GetModuleFileNameA(0, exe, MAX_PATH);
    snprintf(line, sizeof line, "\"%s\" %s", exe, mode);
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (!CreateProcessA(exe, line, 0, 0, FALSE, 0, 0, 0, &si, &pi)) {
        printf("CreateProcess: error %lu\n", GetLastError());
        return 99;
    }
    for (;;) {
        DWORD r = MsgWaitForMultipleObjects(1, &pi.hProcess, FALSE, 30000, QS_ALLINPUT);
        if (r == WAIT_OBJECT_0) break;
        if (r == WAIT_TIMEOUT) {
            printf("%s: timed out\n", mode);
            TerminateProcess(pi.hProcess, 98);
            break;
        }
        MSG msg;
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    DWORD code = 97;
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    return code;
}

/* The second process: the promised formats are there, and the text comes
 * from the owner when asked for. Bits of what failed. */
static int paste(void) {
    int fails = 0;
    if (!IsClipboardFormatAvailable(CF_UNICODETEXT)) fails |= 1;
    if (!IsClipboardFormatAvailable(CF_TEXT)) fails |= 2;
    if (!IsClipboardFormatAvailable(custom)) fails |= 4;
    if (!OpenClipboard(0)) return fails | 8;
    HANDLE h = GetClipboardData(CF_UNICODETEXT);
    const WCHAR *s = h ? GlobalLock(h) : 0;
    if (!s || wcscmp(s, text) != 0) fails |= 16;
    if (s) GlobalUnlock(h);
    h = GetClipboardData(CF_TEXT);
    const char *a = h ? GlobalLock(h) : 0;
    if (!a || strncmp(a, "Za", 2) != 0 || !strstr(a, " delayed")) fails |= 32;
    if (a) GlobalUnlock(h);
    CloseClipboard();
    return fails;
}

/* The third: the owner's window is gone; what it rendered as it went is
 * there, nobody owns the clipboard. */
static int after(void) {
    int fails = 0;
    if (GetClipboardOwner() != 0) fails |= 1;
    if (!OpenClipboard(0)) return fails | 2;
    HANDLE h = GetClipboardData(custom);
    const char *s = h ? GlobalLock(h) : 0;
    if (!s || strcmp(s, at_the_end) != 0) fails |= 4;
    if (s) GlobalUnlock(h);
    h = GetClipboardData(CF_UNICODETEXT);
    const WCHAR *w = h ? GlobalLock(h) : 0;
    if (!w || wcscmp(w, text) != 0) fails |= 8;
    if (w) GlobalUnlock(h);
    CloseClipboard();
    return fails;
}

/* "hold": promise the text and keep the window up, its title saying how
 * often the owner was asked for it (clipboard history asks, #670), until
 * it is closed. */
static int hold(void) {
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"DelayCbHold";
    RegisterClassW(&wc);
    window = CreateWindowExW(0, L"DelayCbHold", L"DELAYCB hold: promised", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 520, 160, 0, 0,
                             wc.hInstance, 0);
    if (!window || !OpenClipboard(window)) return 1;
    EmptyClipboard();
    SetClipboardData(CF_UNICODETEXT, 0);
    CloseClipboard();
    int shown = -1;
    MSG msg;
    while (GetMessageW(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
        if (shown != asked_text && IsWindow(window)) {
            WCHAR title[96];
            shown = asked_text;
            swprintf(title, 96, L"DELAYCB hold: asked for the text %d time(s)", asked_text);
            SetWindowTextW(window, title);
        }
    }
    printf("hold: asked for the text %d time(s)\n", asked_text);
    return 0;
}

int main(void) {
    custom = RegisterClipboardFormatA("DELAYCB custom");
    const char *line = GetCommandLineA();
    if (strstr(line, " paste")) return paste();
    if (strstr(line, " after")) return after();
    if (strstr(line, " hold")) return hold();
    printf("pointer size %d\n", (int)sizeof(void *));

    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"DelayCb";
    RegisterClassW(&wc);
    window = CreateWindowExW(0, L"DelayCb", L"DELAYCB", WS_OVERLAPPEDWINDOW, 40, 40, 300, 200, 0, 0, wc.hInstance, 0);
    CHECK(window != 0, "CreateWindowEx");

    CHECK(OpenClipboard(window), "OpenClipboard");
    EmptyClipboard();
    SetClipboardData(CF_UNICODETEXT, 0);
    SetClipboardData(custom, 0);
    CloseClipboard();
    printf("promised: %d %d, owner mine: %s, rendered so far: %d\n", IsClipboardFormatAvailable(CF_UNICODETEXT),
           IsClipboardFormatAvailable(custom), GetClipboardOwner() == window ? "yes" : "no", asked_text + asked_custom);
    CHECK(asked_text + asked_custom == 0, "rendered before anyone asked");

    DWORD code = run_child("paste");
    printf("paste in another process: %lu; asked for the text %d time(s), the custom format %d, others %d\n", code,
           asked_text, asked_custom, asked_other);
    CHECK(code == 0, "the second process's checks: %#lx", code);
    CHECK(asked_text == 1 && asked_custom == 0 && asked_other == 0, "only the text, once");

    DestroyWindow(window);
    printf("WM_RENDERALLFORMATS: %d\n", asked_all);
    CHECK(asked_all == 1, "WM_RENDERALLFORMATS once");
    code = run_child("after");
    printf("after the owner went: %lu\n", code);
    CHECK(code == 0, "the third process's checks: %#lx", code);
    printf("result: %d failed\n", failed);
    return failed;
}
