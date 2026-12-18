/* TRAYW.EXE (64-bit) and TRAYW32.EXE (32-bit): a program with a
 * notification-area icon, as real ones make it (#556).
 *
 * It adds its icon with Shell_NotifyIconW (NOTIFYICON_VERSION_4, the
 * standard tip asked for with NIF_SHOWTIP), shows a balloon (NIF_INFO),
 * and logs in its window every callback message it gets: NIN_SELECT
 * (a left click), NIN_KEYSELECT (Enter after Win+B), WM_CONTEXTMENU
 * (with the point in wParam), the balloon's messages. On a left click it
 * counts the clicks in its tip; on WM_CONTEXTMENU it calls
 * SetForegroundWindow on its window and shows a menu with TrackPopupMenu
 * at the point, as Windows' documentation says to: "Say hello" changes
 * the tip, "Exit" ends the process WITHOUT NIM_DELETE, so the icon has
 * to go with the process. It re-adds the icon on TaskbarCreated, and
 * writes where Shell_NotifyIconGetRect says the icon is.
 *
 * "TRAYW.EXE v0": the old way instead (version 0, no NIF_SHOWTIP):
 * WM_LBUTTONUP / WM_RBUTTONUP with the id in wParam.
 *
 * "TRAYW.EXE id3": icon uID 3 instead of 1, its tip "OTW tray test 3"
 * and another stock icon, so several copies of the program have icons
 * the shell tells apart and the user can choose between (#500).
 *
 * "TRAYW.EXE burst": four more icons (the ids after the icon's own: 2 to
 * 5 by default), each with a balloon of its own at once: a burst of
 * notices (#499).
 *
 * "TRAYW.EXE polish": its window titled and a balloon written in Polish
 * letters and an emoji ("Żółw ąę.txt", "Zażółć gęślą jaźń 😀"), set with
 * SetWindowTextW and Shell_NotifyIconW: the shell's taskbar and notices
 * draw text the ANSI code page lacks (#686).
 *
 * "TRAYW.EXE dpi144" (any number): first sets the user's scale
 * (HKCU\Control Panel\Desktop LogPixels, as Windows keeps it), to try the
 * notices and panels at another scale (#499). */
#include "win.h"

typedef unsigned short WCHAR;
typedef struct { DWORD Data1; WORD Data2, Data3; BYTE Data4[8]; } GUID;

typedef struct {
    DWORD cbSize;
    HWND hWnd;
    UINT uID, uFlags, uCallbackMessage;
    HICON hIcon;
    WCHAR szTip[128];
    DWORD dwState, dwStateMask;
    WCHAR szInfo[256];
    UINT uVersion;
    WCHAR szInfoTitle[64];
    DWORD dwInfoFlags;
    GUID guidItem;
    HICON hBalloonIcon;
} NOTIFYICONDATAW;

typedef struct {
    DWORD cbSize;
    HWND hWnd;
    UINT uID;
    GUID guidItem;
} NOTIFYICONIDENTIFIER;

typedef struct { HDC hdc; BOOL fErase; RECT rcPaint; BOOL fRestore, fIncUpdate; BYTE rgbReserved[32]; } PAINTSTRUCT;

IMPORT BOOL WINAPI Shell_NotifyIconW(DWORD, NOTIFYICONDATAW *);
IMPORT LONG WINAPI Shell_NotifyIconGetRect(const NOTIFYICONIDENTIFIER *, RECT *);
IMPORT UINT WINAPI RegisterWindowMessageA(LPCSTR);
IMPORT HICON WINAPI LoadIconA(HINSTANCE, LPCSTR);
IMPORT HMENU WINAPI CreatePopupMenu(void);
IMPORT BOOL WINAPI AppendMenuA(HMENU, UINT, UINT_PTR, LPCSTR);
IMPORT BOOL WINAPI TrackPopupMenu(HMENU, UINT, int, int, int, HWND, const RECT *);
IMPORT BOOL WINAPI DestroyMenu(HMENU);
IMPORT BOOL WINAPI SetForegroundWindow(HWND);
IMPORT BOOL WINAPI PostMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI InvalidateRect(HWND, const RECT *, BOOL);
IMPORT HDC WINAPI BeginPaint(HWND, PAINTSTRUCT *);
IMPORT BOOL WINAPI EndPaint(HWND, const PAINTSTRUCT *);
IMPORT BOOL WINAPI TextOutA(HDC, int, int, LPCSTR, int);
IMPORT LPCSTR WINAPI GetCommandLineA(void);
IMPORT BOOL WINAPI SetWindowTextW(HWND, const WCHAR *);
IMPORT void WINAPI OutputDebugStringA(LPCSTR);
IMPORT LONG WINAPI RegCreateKeyExA(HANDLE, LPCSTR, DWORD, LPCSTR, DWORD, DWORD, void *, HANDLE *, DWORD *);
IMPORT LONG WINAPI RegSetValueExA(HANDLE, LPCSTR, DWORD, DWORD, const BYTE *, DWORD);
IMPORT LONG WINAPI RegCloseKey(HANDLE);
#define HKEY_CURRENT_USER ((HANDLE)(UINT_PTR)0x80000001)
#define KEY_SET_VALUE 2
#define REG_DWORD 4

#define WM_COMMAND 0x0111
#define WM_CONTEXTMENU 0x007B
#define WM_LBUTTONUP 0x0202
#define WM_RBUTTONUP 0x0205
#define WM_LBUTTONDBLCLK 0x0203
#define WM_APP 0x8000
#define NIM_ADD 0
#define NIM_MODIFY 1
#define NIM_DELETE 2
#define NIM_SETVERSION 4
#define NIF_MESSAGE 1
#define NIF_ICON 2
#define NIF_TIP 4
#define NIF_INFO 0x10
#define NIF_SHOWTIP 0x80
#define NIN_SELECT 0x400
#define NIN_KEYSELECT 0x401
#define NIN_BALLOONSHOW 0x402
#define NIN_BALLOONHIDE 0x403
#define NIN_BALLOONTIMEOUT 0x404
#define NIN_BALLOONUSERCLICK 0x405
#define NIN_POPUPOPEN 0x406
#define NIN_POPUPCLOSE 0x407
#define MF_STRING 0
#define TPM_RIGHTBUTTON 2
#define TPM_BOTTOMALIGN 0x20
#define CMD_HELLO 1
#define CMD_EXIT 2
#define CALLBACK (WM_APP + 1)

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

static HWND window;
static int old_way, burst, polish, clicks;
/* The icon's uID ("idN" on the command line), and its tip. */
static UINT icon_id = 1;
static char first_tip[32] = "OTW tray test";
static UINT taskbar_created;
static char lines[12][64];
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

static char *number(char *to, int value) {
    char digits[12];
    int n = 0;
    if (value < 0) {
        *to++ = '-';
        value = -value;
    }
    do digits[n++] = (char)('0' + value % 10), value /= 10;
    while (value);
    while (n) *to++ = digits[--n];
    *to = 0;
    return to;
}

static void wide(WCHAR *to, const char *s) {
    while ((*to++ = (BYTE)*s++)) {}
}

/* A line in the window (the oldest goes), and to the debugger. */
static void say(const char *text) {
    if (line_count == 12) {
        for (int i = 1; i < 12; i++) memcpy(lines[i - 1], lines[i], 64);
        line_count = 11;
    }
    int n = length(text);
    if (n > 63) n = 63;
    memcpy(lines[line_count], text, n);
    lines[line_count][n] = 0;
    line_count++;
    OutputDebugStringA(text);
    InvalidateRect(window, 0, 1);
}

static void notify(DWORD message, UINT flags, const char *tip, const char *info) {
    NOTIFYICONDATAW data;
    memset(&data, 0, sizeof data);
    data.cbSize = sizeof data;
    data.hWnd = window;
    data.uID = icon_id;
    data.uFlags = flags | (old_way ? 0 : NIF_SHOWTIP);
    data.uCallbackMessage = CALLBACK;
    /* IDI_INFORMATION; a numbered copy's from IDI_APPLICATION on. */
    data.hIcon = LoadIconA(0, (LPCSTR)(UINT_PTR)(icon_id == 1 ? 32516 : 32512 + icon_id % 7));
    if (tip) wide(data.szTip, tip);
    if (info) {
        wide(data.szInfo, info);
        wide(data.szInfoTitle, "TRAYW");
    }
    BOOL ok = Shell_NotifyIconW(message, &data);
    char text[64], *p = put(text, message == NIM_ADD ? "NIM_ADD " : message == NIM_MODIFY ? "NIM_MODIFY " : "NIM_DELETE ");
    put(p, ok ? "ok" : "FAILED");
    say(text);
}

static void add_icon(void) {
    notify(NIM_ADD, NIF_MESSAGE | NIF_ICON | NIF_TIP, first_tip, 0);
    if (!old_way) {
        NOTIFYICONDATAW data;
        memset(&data, 0, sizeof data);
        data.cbSize = sizeof data;
        data.hWnd = window;
        data.uID = icon_id;
        data.uVersion = 4;
        say(Shell_NotifyIconW(NIM_SETVERSION, &data) ? "NIM_SETVERSION 4 ok" : "NIM_SETVERSION FAILED");
    }
}

static void show_menu(int x, int y) {
    char text[64], *p = put(text, "menu at ");
    p = number(p, x);
    p = put(p, ",");
    number(p, y);
    say(text);
    HMENU menu = CreatePopupMenu();
    AppendMenuA(menu, MF_STRING, CMD_HELLO, "Say hello");
    AppendMenuA(menu, MF_STRING, CMD_EXIT, "Exit");
    say(SetForegroundWindow(window) ? "SetForegroundWindow ok" : "SetForegroundWindow refused");
    TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, x, y, 0, window, 0);
    PostMessageA(window, 0, 0, 0);
    DestroyMenu(menu);
}

static void where(void) {
    NOTIFYICONIDENTIFIER id;
    RECT rect;
    memset(&id, 0, sizeof id);
    id.cbSize = sizeof id;
    id.hWnd = window;
    id.uID = icon_id;
    char text[64], *p = put(text, "GetRect ");
    if (Shell_NotifyIconGetRect(&id, &rect) == 0) {
        p = number(p, rect.left);
        p = put(p, ",");
        p = number(p, rect.top);
        p = put(p, " ");
        p = number(p, rect.right - rect.left);
        p = put(p, "x");
        number(p, rect.bottom - rect.top);
    } else {
        put(p, "failed");
    }
    say(text);
}

static void callback(WPARAM wparam, LPARAM lparam) {
    UINT message = old_way ? (UINT)lparam : (UINT)(lparam & 0xFFFF);
    int x = (short)(wparam & 0xFFFF), y = (short)((wparam >> 16) & 0xFFFF);
    const char *name = 0;
    char text[64], *p;
    switch (message) {
    case NIN_SELECT: name = "NIN_SELECT"; break;
    case NIN_KEYSELECT: name = "NIN_KEYSELECT"; break;
    case NIN_BALLOONSHOW: name = "NIN_BALLOONSHOW"; break;
    case NIN_BALLOONHIDE: name = "NIN_BALLOONHIDE"; break;
    case NIN_BALLOONTIMEOUT: name = "NIN_BALLOONTIMEOUT"; break;
    case NIN_BALLOONUSERCLICK: name = "NIN_BALLOONUSERCLICK"; break;
    case NIN_POPUPOPEN: name = "NIN_POPUPOPEN"; break;
    case NIN_POPUPCLOSE: name = "NIN_POPUPCLOSE"; break;
    case WM_CONTEXTMENU: name = "WM_CONTEXTMENU"; break;
    case WM_LBUTTONUP: name = "WM_LBUTTONUP"; break;
    case WM_RBUTTONUP: name = "WM_RBUTTONUP"; break;
    case WM_LBUTTONDBLCLK: name = "WM_LBUTTONDBLCLK"; break;
    default: return; /* moves, downs */
    }
    p = put(text, name);
    if (!old_way) {
        p = put(p, " at ");
        p = number(p, x);
        p = put(p, ",");
        p = number(p, y);
    }
    say(text);
    if (message == NIN_SELECT || message == NIN_KEYSELECT || (old_way && message == WM_LBUTTONUP)) {
        clicks++;
        p = put(text, "Clicked ");
        p = number(p, clicks);
        put(p, clicks == 1 ? " time" : " times");
        notify(NIM_MODIFY, NIF_TIP, text, 0);
        where();
    }
    if (message == WM_CONTEXTMENU)
        show_menu(x, y);
    if (old_way && message == WM_RBUTTONUP)
        show_menu(900, 700);
}

static LRESULT WINAPI proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == CALLBACK) {
        callback(wparam, lparam);
        return 0;
    }
    if (taskbar_created && message == taskbar_created) {
        say("TaskbarCreated: adding the icon again");
        add_icon();
        return 0;
    }
    switch (message) {
    case WM_COMMAND:
        if ((wparam & 0xFFFF) == CMD_HELLO) {
            say("menu: Say hello");
            notify(NIM_MODIFY, NIF_TIP | NIF_INFO, "Hello from the menu", "Hello from the menu");
        } else if ((wparam & 0xFFFF) == CMD_EXIT) {
            say("menu: Exit (no NIM_DELETE)");
            ExitProcess(0);
        }
        return 0;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        for (int i = 0; i < line_count; i++) TextOutA(dc, 8, 6 + i * 18, lines[i], length(lines[i]));
        EndPaint(hwnd, &ps);
        return 0;
    }
    case WM_DESTROY:
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, message, wparam, lparam);
}

void start(void) {
    const char *command = GetCommandLineA();
    for (const char *c = command; *c; c++) {
        if (c[0] == 'v' && c[1] == '0') old_way = 1;
        if (c[0] == 'b' && c[1] == 'u' && c[2] == 'r' && c[3] == 's' && c[4] == 't') burst = 1;
        if (c[0] == 'p' && c[1] == 'o' && c[2] == 'l' && c[3] == 'i' && c[4] == 's' && c[5] == 'h') polish = 1;
        if (c[0] == 'd' && c[1] == 'p' && c[2] == 'i' && c[3] >= '0' && c[3] <= '9') {
            DWORD dpi = 0;
            HANDLE key;
            for (const char *d = c + 3; *d >= '0' && *d <= '9'; d++) dpi = dpi * 10 + (DWORD)(*d - '0');
            if (RegCreateKeyExA(HKEY_CURRENT_USER, "Control Panel\\Desktop", 0, 0, 0, KEY_SET_VALUE, 0, &key, 0) == 0) {
                RegSetValueExA(key, "LogPixels", 0, REG_DWORD, (const BYTE *)&dpi, 4);
                RegCloseKey(key);
            }
        }
        if (c[0] == 'i' && c[1] == 'd' && c[2] >= '0' && c[2] <= '9') {
            icon_id = 0;
            for (const char *d = c + 2; *d >= '0' && *d <= '9'; d++) icon_id = icon_id * 10 + (UINT)(*d - '0');
            number(put(first_tip, "OTW tray test "), (int)icon_id);
        }
    }
    taskbar_created = RegisterWindowMessageA("TaskbarCreated");
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "TrayW";
    wc.hbrBackground = (HBRUSH)(UINT_PTR)6; /* COLOR_WINDOW + 1 */
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "TrayW", icon_id != 1 ? first_tip : old_way ? "TRAYW (version 0)" : "TRAYW (version 4)", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60 + 30 * (int)(icon_id - 1), 60 + 30 * (int)(icon_id - 1), 420, 260, 0, 0, wc.hInstance, 0);
    add_icon();
    notify(NIM_MODIFY, NIF_INFO, 0, "The icon is in the notification area");
    where();
    if (polish) {
        static const WCHAR title[] = L"\u017B\u00F3\u0142w \u0105\u0119.txt";
        static const WCHAR info[] = L"Za\u017C\u00F3\u0142\u0107 g\u0119\u015Bl\u0105 ja\u017A\u0144 \U0001F600";
        NOTIFYICONDATAW data;
        memset(&data, 0, sizeof data);
        data.cbSize = sizeof data;
        data.hWnd = window;
        data.uID = icon_id;
        data.uFlags = NIF_INFO | NIF_SHOWTIP;
        memcpy(data.szInfoTitle, title, sizeof title);
        memcpy(data.szInfo, info, sizeof info);
        say(Shell_NotifyIconW(NIM_MODIFY, &data) ? "polish NIM_MODIFY ok" : "polish NIM_MODIFY FAILED");
        SetWindowTextW(window, title);
    }
    if (burst)
        for (UINT id = icon_id + 1; id <= icon_id + 4; id++) {
            NOTIFYICONDATAW data;
            char text[64], *p = put(text, "Burst ");
            memset(&data, 0, sizeof data);
            data.cbSize = sizeof data;
            data.hWnd = window;
            data.uID = id;
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO | NIF_SHOWTIP;
            data.uCallbackMessage = CALLBACK;
            data.hIcon = LoadIconA(0, (LPCSTR)32516);
            p = number(p, (int)(id - icon_id));
            put(p, " of 4");
            wide(data.szTip, text);
            wide(data.szInfoTitle, text);
            wide(data.szInfo, "One of four notices at once");
            say(Shell_NotifyIconW(NIM_ADD, &data) ? text : "burst NIM_ADD FAILED");
        }
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess(0);
}
