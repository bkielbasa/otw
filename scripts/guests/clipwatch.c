/* CLIPWATCH.EXE: a clipboard viewer and listener, as clipboard managers,
 * password managers and Paint's Edit menu watch the clipboard (#614).
 *
 * It puts "owned by CLIPWATCH" on the clipboard (it owns it then), joins
 * the viewer chain (SetClipboardViewer) and listens
 * (AddClipboardFormatListener), and logs in its window and to the
 * debugger every clipboard message it gets, with
 * GetClipboardSequenceNumber and the text now there:
 *   WM_CLIPBOARDUPDATE, WM_DRAWCLIPBOARD (passed on down the chain),
 *   WM_DESTROYCLIPBOARD (its contents went), WM_CHANGECBCHAIN.
 * The shell's own copies (a screenshot, Copy path, a clipboard history
 * paste, the launcher's Copy) must reach it as another program's do. */
#include "win.h"

typedef struct { HDC hdc; BOOL fErase; RECT rcPaint; BOOL fRestore, fIncUpdate; BYTE rgbReserved[32]; } PAINTSTRUCT;

IMPORT BOOL WINAPI InvalidateRect(HWND, const RECT *, BOOL);
IMPORT HDC WINAPI BeginPaint(HWND, PAINTSTRUCT *);
IMPORT BOOL WINAPI EndPaint(HWND, const PAINTSTRUCT *);
IMPORT BOOL WINAPI TextOutA(HDC, int, int, LPCSTR, int);
IMPORT void WINAPI OutputDebugStringA(LPCSTR);
IMPORT BOOL WINAPI OpenClipboard(HWND);
IMPORT BOOL WINAPI CloseClipboard(void);
IMPORT BOOL WINAPI EmptyClipboard(void);
IMPORT HANDLE WINAPI SetClipboardData(UINT, HANDLE);
IMPORT HANDLE WINAPI GetClipboardData(UINT);
IMPORT DWORD WINAPI GetClipboardSequenceNumber(void);
IMPORT HWND WINAPI GetClipboardOwner(void);
IMPORT BOOL WINAPI AddClipboardFormatListener(HWND);
IMPORT HWND WINAPI SetClipboardViewer(HWND);
IMPORT BOOL WINAPI ChangeClipboardChain(HWND, HWND);
IMPORT LRESULT WINAPI SendMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT HANDLE WINAPI GlobalAlloc(UINT, UINT_PTR);
IMPORT void *WINAPI GlobalLock(HANDLE);
IMPORT BOOL WINAPI GlobalUnlock(HANDLE);

#define CF_TEXT 1
#define GMEM_MOVEABLE 2
#define WM_DESTROYCLIPBOARD 0x0307
#define WM_DRAWCLIPBOARD 0x0308
#define WM_CHANGECBCHAIN 0x030D
#define WM_CLIPBOARDUPDATE 0x031D

void *memset(void *d, int c, UINT_PTR n) {
    BYTE *p = d;
    while (n--) *p++ = (BYTE)c;
    return d;
}
void *memcpy(void *d, const void *s, UINT_PTR n) {
    BYTE *p = d;
    const BYTE *q = s;
    while (n--) *p++ = *q++;
    return d;
}

#define LINES 14
static HWND window, next_viewer;
static char lines[LINES][80];
static int line_count;

static int length(const char *s) {
    int n = 0;
    while (s[n]) n++;
    return n;
}

static char *put(char *to, const char *s) {
    while (*s) *to++ = *s++;
    *to = 0;
    return to;
}

static char *number(char *to, unsigned value) {
    char digits[12];
    int n = 0;
    do digits[n++] = (char)('0' + value % 10), value /= 10;
    while (value);
    while (n) *to++ = digits[--n];
    *to = 0;
    return to;
}

/* A line in the window (the oldest goes), and to the debugger. */
static void say(const char *text) {
    if (line_count == LINES) {
        for (int i = 1; i < LINES; i++) memcpy(lines[i - 1], lines[i], 80);
        line_count = LINES - 1;
    }
    int n = length(text);
    if (n > 79) n = 79;
    memcpy(lines[line_count], text, n);
    lines[line_count][n] = 0;
    line_count++;
    OutputDebugStringA(text);
    InvalidateRect(window, 0, 1);
}

/* "NAME #sequence: text" (the text cut to fit). */
static void heard(const char *name) {
    char text[96], *p = put(text, name);
    p = put(p, " #");
    p = number(p, GetClipboardSequenceNumber());
    p = put(p, GetClipboardOwner() == window ? " (mine)" : "");
    if (OpenClipboard(window)) {
        HANDLE data = GetClipboardData(CF_TEXT);
        const char *s = data ? GlobalLock(data) : 0;
        if (s) {
            p = put(p, ": ");
            for (int i = 0; s[i] && i < 40; i++) *p++ = s[i] == '\r' || s[i] == '\n' ? ' ' : s[i];
            *p = 0;
            GlobalUnlock(data);
        }
        CloseClipboard();
    }
    say(text);
}

static LRESULT WINAPI proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_CLIPBOARDUPDATE:
        heard("WM_CLIPBOARDUPDATE");
        return 0;
    case WM_DRAWCLIPBOARD:
        heard("WM_DRAWCLIPBOARD");
        if (next_viewer) SendMessageA(next_viewer, message, wparam, lparam);
        return 0;
    case WM_DESTROYCLIPBOARD:
        say("WM_DESTROYCLIPBOARD: my text went");
        return 0;
    case WM_CHANGECBCHAIN:
        if ((HWND)wparam == next_viewer) next_viewer = (HWND)lparam;
        else if (next_viewer) SendMessageA(next_viewer, message, wparam, lparam);
        say("WM_CHANGECBCHAIN");
        return 0;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        for (int i = 0; i < line_count; i++) TextOutA(dc, 8, 6 + i * 18, lines[i], length(lines[i]));
        EndPaint(hwnd, &ps);
        return 0;
    }
    case WM_DESTROY:
        ChangeClipboardChain(hwnd, next_viewer);
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, message, wparam, lparam);
}

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "ClipWatch";
    wc.hbrBackground = (HBRUSH)(UINT_PTR)6; /* COLOR_WINDOW + 1 */
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "ClipWatch", "CLIPWATCH", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 40, 40, 560, 300, 0, 0, wc.hInstance, 0);
    /* Its own text first: it owns the clipboard. */
    static const char mine[] = "owned by CLIPWATCH";
    HANDLE block = GlobalAlloc(GMEM_MOVEABLE, sizeof mine);
    memcpy(GlobalLock(block), mine, sizeof mine);
    GlobalUnlock(block);
    if (OpenClipboard(window)) {
        EmptyClipboard();
        SetClipboardData(CF_TEXT, block);
        CloseClipboard();
    }
    next_viewer = SetClipboardViewer(window);
    say(AddClipboardFormatListener(window) ? "listening" : "AddClipboardFormatListener failed");
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess(0);
}
