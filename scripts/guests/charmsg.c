/* CHARMSG.EXE (64-bit) and CHARMSG32.EXE (32-bit): what a message loop
 * gets for a typed character, as GetMessageA, GetMessageW, PeekMessageA
 * and PeekMessageW give it, and what an ANSI and a Unicode window
 * procedure get when it is dispatched (#691).
 *
 * Two windows: "CHARA" (RegisterClassA: an ANSI procedure) and "CHARW"
 * (RegisterClassW: a Unicode one). Typed characters are taken in rounds
 * of three ("’éż" is typed in each), the loop changing as it goes:
 *   1. GetMessageA, DispatchMessageA, CHARA focused
 *   2. GetMessageW, DispatchMessageW, CHARA focused
 *   3. GetMessageA, DispatchMessageA, CHARW focused
 *   4. PeekMessageW, DispatchMessageW, CHARW focused
 * Then posted characters: PostMessageA(CHARW, WM_CHAR, 0x92) fetched with
 * GetMessageW, PostMessageW(CHARA, WM_CHAR, U+017C) with PeekMessageA.
 *
 * It writes a line for each: "ROUND get X" (the MSG's wParam, in hex, as
 * the loop got it) and "ROUND procA X" or "ROUND procW X" (the wParam the
 * window procedure got); for the posted ones "postA-getW X" and
 * "postW-peekA X". At the end "done".
 *
 * OTW's unit test of the same lines, without the program:
 * `charmsg_guest_lines_typed_and_posted_characters` in
 * crates/otw-win32-core/src/win32/unicode.rs. Keep the two alike. */
#include "win.h"

typedef unsigned short WCHAR;
typedef const WCHAR *LPCWSTR;
typedef struct {
    UINT style;
    WNDPROC lpfnWndProc;
    int cbClsExtra, cbWndExtra;
    HINSTANCE hInstance;
    HICON hIcon;
    HCURSOR hCursor;
    HBRUSH hbrBackground;
    LPCWSTR lpszMenuName, lpszClassName;
} WNDCLASSW;

IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT WORD WINAPI RegisterClassW(const WNDCLASSW *);
IMPORT HWND WINAPI CreateWindowExW(DWORD, LPCWSTR, LPCWSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, void *);
IMPORT BOOL WINAPI GetMessageW(MSG *, HWND, UINT, UINT);
IMPORT BOOL WINAPI PeekMessageA(MSG *, HWND, UINT, UINT, UINT);
IMPORT BOOL WINAPI PeekMessageW(MSG *, HWND, UINT, UINT, UINT);
IMPORT LRESULT WINAPI DispatchMessageW(const MSG *);
IMPORT LRESULT WINAPI DefWindowProcW(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI PostMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI PostMessageW(HWND, UINT, WPARAM, LPARAM);
IMPORT HWND WINAPI SetFocus(HWND);
IMPORT BOOL WINAPI WaitMessage(void);

#define WM_CHAR 0x0102
#define WS_POPUP 0x80000000
#define PM_REMOVE 1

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

static char round_name[16] = "1";

/* "WORD X": X in hex. */
static void say(const char *word, UINT_PTR value) {
    char line[64];
    int used = 0;
    for (const char *r = round_name; *r; r++) line[used++] = *r;
    line[used++] = ' ';
    while (*word) line[used++] = *word++;
    line[used++] = ' ';
    char digits[16];
    int n = 0;
    do {
        digits[n++] = "0123456789abcdef"[value & 0xF];
        value >>= 4;
    } while (value);
    while (n) line[used++] = digits[--n];
    line[used++] = '\n';
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), line, (DWORD)used, &written, 0);
}

static LRESULT WINAPI proc_a(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_CHAR) {
        say("procA", wparam);
        return 0;
    }
    if (msg == WM_DESTROY) return 0;
    return DefWindowProcA(hwnd, msg, wparam, lparam);
}

static LRESULT WINAPI proc_w(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_CHAR) {
        say("procW", wparam);
        return 0;
    }
    if (msg == WM_DESTROY) return 0;
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

/* One message by the round's loop: whether it was a character. */
static int pump(int round) {
    MSG msg;
    switch (round) {
    case 1:
    case 3:
        if (GetMessageA(&msg, 0, 0, 0) <= 0) ExitProcess(1);
        break;
    case 2:
        if (GetMessageW(&msg, 0, 0, 0) <= 0) ExitProcess(1);
        break;
    default:
        while (!PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) WaitMessage();
        break;
    }
    int is_char = msg.message == WM_CHAR;
    if (is_char) say("get", msg.wParam);
    TranslateMessage(&msg);
    if (round == 1 || round == 3) DispatchMessageA(&msg);
    else DispatchMessageW(&msg);
    return is_char;
}

void start(void) {
    HINSTANCE instance = GetModuleHandleA(0);
    WNDCLASSA wca;
    memset(&wca, 0, sizeof wca);
    wca.lpfnWndProc = proc_a;
    wca.hInstance = instance;
    wca.lpszClassName = "OtwCharA";
    RegisterClassA(&wca);
    WNDCLASSW wcw;
    memset(&wcw, 0, sizeof wcw);
    wcw.lpfnWndProc = proc_w;
    wcw.hInstance = instance;
    wcw.lpszClassName = L"OtwCharW";
    RegisterClassW(&wcw);
    HWND wide = CreateWindowExW(0, L"OtwCharW", L"CHARW", WS_POPUP | WS_VISIBLE, 300, 40, 200, 100, 0, 0, instance, 0);
    HWND ansi = CreateWindowExA(0, "OtwCharA", "CHARA", WS_POPUP | WS_VISIBLE, 40, 40, 200, 100, 0, 0, instance, 0);
    SetFocus(ansi);
    for (int round = 1; round <= 4; round++) {
        round_name[0] = (char)('0' + round);
        if (round == 3) SetFocus(wide);
        for (int chars = 0; chars < 3;) chars += pump(round);
    }
    MSG msg;
    round_name[0] = 'p';
    PostMessageA(wide, WM_CHAR, 0x92, 0);
    while (GetMessageW(&msg, 0, 0, 0) > 0 && msg.message != WM_CHAR) DispatchMessageW(&msg);
    say("postA-getW", msg.wParam);
    PostMessageW(ansi, WM_CHAR, 0x17C, 0);
    while (!PeekMessageA(&msg, 0, WM_CHAR, WM_CHAR, PM_REMOVE)) WaitMessage();
    say("postW-peekA", msg.wParam);
    DispatchMessageA(&msg);
    round_name[0] = 'e';
    say("done", 0);
    ExitProcess(0);
}
