/* Three questions left open by reviews: scroll bars shown and hidden,
 * very small push buttons, and a key that waits for a busy window.
 *
 * show    (#2012) ShowScrollBar FALSE, then TRUE, for SB_HORZ, SB_VERT
 *         and SB_BOTH of a plain window with and without scroll bar
 *         styles: the style bits, and each bar's range, page, position,
 *         GetScrollBarInfo's states after each call; the same with the
 *         arrows disabled before.
 * edit    (#2012) both bars of multi-line edits with WS_HSCROLL and
 * list    WS_VSCROLL, of short and long text, and of list boxes, with
 *         LB_SETHORIZONTALEXTENT too.
 * button  (#2560) push buttons of 20x13 and 24x16 (and a taller one)
 *         labelled "..." and "HHH": the pixels the label changes against
 *         the same button without one.
 * keys    (#2577) a key pressed while the window that has just been given
 *         the foreground is busy: GetKeyState as it is activated and as
 *         it takes the key messages, and their lParams.
 *
 *   cl /nologo /W3 [/DBARS_V6] bars2012.c user32.lib gdi32.lib comctl32.lib
 *   bars2012.exe ..\..\fonts\DejaVuSans.ttf
 *
 * Without BARS_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef BARS_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top;

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(90000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

/* Both bars of `hwnd`, on one line. */
static void state(const char *what, HWND hwnd) {
    LONG style = GetWindowLongW(hwnd, GWL_STYLE);
    printf("  %s: style %c%c", what, style & WS_HSCROLL ? 'H' : '-', style & WS_VSCROLL ? 'V' : '-');
    for (int bar = 0; bar < 2; bar++) {
        SCROLLINFO info;
        memset(&info, 0, sizeof info);
        info.cbSize = sizeof info;
        info.fMask = SIF_ALL;
        SetLastError(0);
        BOOL ok = GetScrollInfo(hwnd, bar, &info);
        DWORD error = GetLastError();
        printf(" | %s", bar ? "vert" : "horz");
        if (ok) printf(" %d..%d page %u pos %d track %d", info.nMin, info.nMax, info.nPage, info.nPos, info.nTrackPos);
        else printf(" none %lu", error);
        SCROLLBARINFO shown;
        memset(&shown, 0, sizeof shown);
        shown.cbSize = sizeof shown;
        if (GetScrollBarInfo(hwnd, bar ? OBJID_VSCROLL : OBJID_HSCROLL, &shown)) {
            printf(" states");
            for (int i = 0; i < 6; i++) printf(" %lx", shown.rgstate[i]);
        }
    }
    printf("\n");
}

static void set(HWND hwnd, int bar, int min, int max, UINT page, int pos) {
    SCROLLINFO info = {sizeof info, SIF_RANGE | SIF_PAGE | SIF_POS, min, max, page, pos, 0};
    SetScrollInfo(hwnd, bar, &info, TRUE);
}

static void show(void) {
    static const struct { const char *name; DWORD style; } styles[] = {{"none", 0}, {"H", WS_HSCROLL}, {"V", WS_VSCROLL}, {"HV", WS_HSCROLL | WS_VSCROLL}};
    static const struct { const char *name; int bar; } bars[] = {{"SB_HORZ", SB_HORZ}, {"SB_VERT", SB_VERT}, {"SB_BOTH", SB_BOTH}};
    for (int s = 0; s < 4; s++)
        for (int values = 0; values < 3; values++)
            for (int b = 0; b < 3; b++) {
                HWND hwnd = CreateWindowExW(0, L"Bars2012", L"", WS_CHILD | WS_VISIBLE | styles[s].style, 10, 10, 200, 150, top, 0, 0, 0);
                printf("show %s %s %s\n", styles[s].name, values == 0 ? "as made" : values == 1 ? "ranges set" : "ranges set, arrows disabled", bars[b].name);
                if (values) {
                    set(hwnd, SB_HORZ, 3, 70, 5, 20);
                    set(hwnd, SB_VERT, 2, 50, 4, 11);
                }
                if (values == 2) printf("  EnableScrollBar %d\n", EnableScrollBar(hwnd, SB_BOTH, ESB_DISABLE_BOTH));
                state("before", hwnd);
                static const BOOL calls[] = {FALSE, FALSE, TRUE, TRUE};
                for (int c = 0; c < 4; c++) {
                    if (c == 1 || c == 3) continue;
                    SetLastError(0);
                    BOOL answer = ShowScrollBar(hwnd, bars[b].bar, calls[c]);
                    printf("  ShowScrollBar %d: %d error %lu\n", calls[c], answer, GetLastError());
                    state(calls[c] ? "shown" : "hidden", hwnd);
                }
                DestroyWindow(hwnd);
            }
    /* One bar after the other, and SB_BOTH shown again after it. */
    HWND hwnd = CreateWindowExW(0, L"Bars2012", L"", WS_CHILD | WS_VISIBLE | WS_HSCROLL | WS_VSCROLL, 10, 10, 200, 150, top, 0, 0, 0);
    printf("show one after the other\n");
    set(hwnd, SB_HORZ, 3, 70, 5, 20);
    set(hwnd, SB_VERT, 2, 50, 4, 11);
    ShowScrollBar(hwnd, SB_HORZ, FALSE);
    state("SB_HORZ hidden", hwnd);
    ShowScrollBar(hwnd, SB_VERT, FALSE);
    state("SB_VERT hidden", hwnd);
    ShowScrollBar(hwnd, SB_BOTH, FALSE);
    state("SB_BOTH hidden", hwnd);
    ShowScrollBar(hwnd, SB_BOTH, TRUE);
    state("SB_BOTH shown", hwnd);
    DestroyWindow(hwnd);
}

static void controls(void) {
    static const struct { const char *name; DWORD style; } styles[] = {{"H", WS_HSCROLL}, {"V", WS_VSCROLL}, {"HV", WS_HSCROLL | WS_VSCROLL}, {"HV auto", WS_HSCROLL | WS_VSCROLL | ES_AUTOHSCROLL | ES_AUTOVSCROLL}};
    WCHAR wide[400];
    for (int i = 0; i < 399; i++) wide[i] = i % 8 == 7 ? L' ' : L'W';
    wide[399] = 0;
    for (int s = 0; s < 4; s++) {
        HWND edit = CreateWindowExW(0, L"EDIT", L"", WS_CHILD | WS_VISIBLE | ES_MULTILINE | styles[s].style, 10, 10, 200, 150, top, 0, 0, 0);
        printf("edit %s\n", styles[s].name);
        state("made", edit);
        SetWindowTextW(edit, L"one\r\ntwo");
        state("two short lines", edit);
        SetWindowTextW(edit, wide);
        state("one wide line", edit);
        DestroyWindow(edit);
    }
    static const struct { const char *name; DWORD style; } lists[] = {{"H", WS_HSCROLL}, {"V", WS_VSCROLL}, {"HV", WS_HSCROLL | WS_VSCROLL}, {"HV always", WS_HSCROLL | WS_VSCROLL | LBS_DISABLENOSCROLL}, {"H always", WS_HSCROLL | LBS_DISABLENOSCROLL}};
    for (int s = 0; s < 5; s++) {
        HWND list = CreateWindowExW(0, L"LISTBOX", L"", WS_CHILD | WS_VISIBLE | lists[s].style, 10, 10, 200, 150, top, 0, 0, 0);
        printf("list %s\n", lists[s].name);
        state("made", list);
        SendMessageW(list, LB_ADDSTRING, 0, (LPARAM)L"one");
        state("one item", list);
        for (int i = 0; i < 40; i++) SendMessageW(list, LB_ADDSTRING, 0, (LPARAM)L"more");
        state("41 items", list);
        SendMessageW(list, LB_SETHORIZONTALEXTENT, 500, 0);
        state("extent 500", list);
        SendMessageW(list, LB_SETHORIZONTALEXTENT, 0, 0);
        state("extent 0", list);
        DestroyWindow(list);
    }
}

#define LARGEST 64
static void render(HWND button, int w, int h, DWORD *kept) {
    BITMAPINFO info;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    DWORD *pixels;
    HDC dc = CreateCompatibleDC(0);
    HBITMAP bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&pixels, 0, 0);
    HGDIOBJ old = SelectObject(dc, bitmap);
    for (int i = 0; i < w * h; i++) pixels[i] = 0xFFFFFF;
    SendMessageW(button, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT | PRF_ERASEBKGND);
    GdiFlush();
    memcpy(kept, pixels, (size_t)w * h * 4);
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}

static void small_buttons(void) {
    static const SIZE sizes[] = {{20, 13}, {24, 16}, {20, 20}};
    static const int faces[] = {-11, -13, -16};
    static const struct { const char *name; DWORD style; } styles[] = {{"single", 0}, {"multi", BS_MULTILINE}, {"left-top", BS_LEFT | BS_TOP}, {"right-bottom", BS_RIGHT | BS_BOTTOM}};
    static const WCHAR *const texts[] = {L"...", L"HHH"};
    static DWORD empty[LARGEST * LARGEST], labelled[LARGEST * LARGEST];
    for (int f = 0; f < 3; f++) {
        HFONT font = CreateFontW(faces[f], 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, L"DejaVu Sans");
        for (int z = 0; z < 3; z++)
            for (int s = 0; s < 4; s++)
                for (int t = 0; t < 2; t++) {
                    int w = sizes[z].cx, h = sizes[z].cy, changed = 0;
                    HWND button = CreateWindowExW(0, L"BUTTON", L"", WS_CHILD | WS_VISIBLE | styles[s].style, 10, 10, w, h, top, (HMENU)103, 0, 0);
                    SendMessageW(button, WM_SETFONT, (WPARAM)font, 0);
                    render(button, w, h, empty);
                    DestroyWindow(button);
                    button = CreateWindowExW(0, L"BUTTON", texts[t], WS_CHILD | WS_VISIBLE | styles[s].style, 10, 10, w, h, top, (HMENU)103, 0, 0);
                    SendMessageW(button, WM_SETFONT, (WPARAM)font, 0);
                    render(button, w, h, labelled);
                    DestroyWindow(button);
                    printf("button %s font %d %dx%d %ls:", styles[s].name, faces[f], w, h, texts[t]);
                    for (int y = 0; y < h; y++) {
                        printf(" ");
                        for (int x = 0; x < w; x++) {
                            BOOL differs = empty[y * w + x] != labelled[y * w + x];
                            changed += differs;
                            printf("%c", differs ? '#' : '.');
                        }
                    }
                    printf(" = %d\n", changed);
                }
        DeleteObject(font);
    }
}

/* ---- keys: window B on a thread of its own, told to be busy. ---- */

#define WM_BUSY (WM_APP + 1)
static HWND other;
static HANDLE is_busy, go_on, ready;

static void key_line(const char *what) {
    printf("  %s: K %04x async %04x\n", what, (WORD)GetKeyState('K'), (WORD)(GetAsyncKeyState('K') & 0x8000));
}

static LRESULT CALLBACK keys_proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_BUSY:
        SetEvent(is_busy);
        WaitForSingleObject(go_on, 10000);
        return 0;
    case WM_ACTIVATE:
        if (hwnd == other && LOWORD(wparam)) key_line("WM_ACTIVATE");
        break;
    case WM_SETFOCUS:
        if (hwnd == other) key_line("WM_SETFOCUS");
        break;
    case WM_KEYDOWN:
    case WM_KEYUP:
        if (hwnd == other) {
            printf("  %s %02x %08lx", message == WM_KEYDOWN ? "WM_KEYDOWN" : "WM_KEYUP", (UINT)wparam, (DWORD)lparam);
            key_line("");
        }
        return 0;
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

static DWORD WINAPI keys_thread(LPVOID arg) {
    (void)arg;
    other = CreateWindowExW(0, L"Keys2012", L"B", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 500, 100, 200, 150, 0, 0, 0, 0);
    SetEvent(ready);
    MSG message;
    while (GetMessageW(&message, 0, 0, 0) > 0) DispatchMessageW(&message);
    return 0;
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    MSG message;
    while ((LONG)(end - GetTickCount()) > 0) {
        while (PeekMessageW(&message, 0, 0, 0, PM_REMOVE)) DispatchMessageW(&message);
        Sleep(5);
    }
}

static void press(BOOL down) {
    INPUT input;
    memset(&input, 0, sizeof input);
    input.type = INPUT_KEYBOARD;
    input.ki.wVk = 'K';
    input.ki.wScan = 0x25;
    input.ki.dwFlags = down ? 0 : KEYEVENTF_KEYUP;
    SendInput(1, &input, sizeof input);
}

/* `before`: typed to A; `during`: typed once B has the foreground and is
 * still busy; `after`: typed once B took its messages. d and u of K. */
static void keys(const char *before, const char *during, const char *after) {
    printf("keys before %s, while busy %s, after %s\n", *before ? before : "-", *during ? during : "-", *after ? after : "-");
    SetForegroundWindow(top);
    pump(300);
    for (; *before; before++) press(*before == 'd');
    pump(200);
    ResetEvent(is_busy);
    ResetEvent(go_on);
    PostMessageW(other, WM_BUSY, 0, 0);
    WaitForSingleObject(is_busy, 5000);
    BOOL given = SetForegroundWindow(other);
    printf("  SetForegroundWindow %d, in front %s\n", given, GetForegroundWindow() == other ? "B" : "another");
    for (; *during; during++) press(*during == 'd');
    pump(200);
    fflush(stdout);
    SetEvent(go_on);
    pump(400);
    for (; *after; after++) press(*after == 'd');
    pump(300);
    fflush(stdout);
}

int wmain(int argc, WCHAR **argv) {
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    int added = argc > 1 ? AddFontResourceExW(argv[1], FR_PRIVATE, 0) : 0;
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES | ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Bars2012";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    RegisterClassW(&wc);
    wc.lpfnWndProc = keys_proc;
    wc.lpszClassName = L"Keys2012";
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Keys2012", L"A", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 50, 100, 400, 300, 0, 0, 0, 0);
    printf("bars2012: comctl32 %s, fonts added %d\n", GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", added);
    show();
    controls();
    small_buttons();
    fflush(stdout);
    is_busy = CreateEventW(0, TRUE, FALSE, 0);
    go_on = CreateEventW(0, TRUE, FALSE, 0);
    ready = CreateEventW(0, TRUE, FALSE, 0);
    CloseHandle(CreateThread(0, 0, keys_thread, 0, 0, 0));
    WaitForSingleObject(ready, 5000);
    pump(300);
    keys("", "d", "u");
    keys("", "du", "");
    keys("d", "", "u");
    keys("d", "d", "u");
    keys("d", "u", "");
    keys("d", "ud", "u");
    keys("", "dd", "u");
    printf("done\n");
    fflush(stdout);
    ExitProcess(0);
}
