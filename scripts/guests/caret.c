/* CARET.EXE: a window that relies on the system caret and draws none of
 * its own, as terminals, custom text editors and Scintilla do (#630).
 *
 * It paints its client area white with a line of text, and on the focus
 * makes the system caret (CreateCaret, SetCaretPos, ShowCaret): a solid
 * one 2 pixels wide after the text. Keys change it:
 *   G  a grey caret ((HBITMAP)1), 8 by 20
 *   B  a bitmap caret: an 8 by 8 checkerboard
 *   S  the solid one again
 *   Right / Left  move it 10 pixels
 *   H / J  HideCaret / ShowCaret
 *   E  the focus to the EDIT control under the text: the built-in EDIT
 *      shows the system caret, and no second one of its own
 * The window is repainted on each key (InvalidateRect): the caret is
 * hidden while it paints and shows again after, without being drawn into
 * what the window painted. */
#include "win.h"

typedef struct { HDC hdc; BOOL fErase; RECT rcPaint; BOOL fRestore, fIncUpdate; BYTE rgbReserved[32]; } PAINTSTRUCT;
typedef void *HBITMAP;

IMPORT BOOL WINAPI InvalidateRect(HWND, const RECT *, BOOL);
IMPORT HDC WINAPI BeginPaint(HWND, PAINTSTRUCT *);
IMPORT BOOL WINAPI EndPaint(HWND, const PAINTSTRUCT *);
IMPORT BOOL WINAPI TextOutA(HDC, int, int, LPCSTR, int);
IMPORT BOOL WINAPI CreateCaret(HWND, HBITMAP, int, int);
IMPORT BOOL WINAPI DestroyCaret(void);
IMPORT BOOL WINAPI SetCaretPos(int, int);
IMPORT BOOL WINAPI ShowCaret(HWND);
IMPORT BOOL WINAPI HideCaret(HWND);
IMPORT UINT WINAPI GetCaretBlinkTime(void);
IMPORT HBITMAP WINAPI CreateBitmap(int, int, UINT, UINT, const void *);
IMPORT void WINAPI OutputDebugStringA(LPCSTR);
IMPORT HWND WINAPI SetFocus(HWND);

#define WM_SETFOCUS 0x0007
#define WM_KILLFOCUS 0x0008
#define WM_KEYDOWN 0x0100
#define VK_LEFT 0x25
#define VK_RIGHT 0x27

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

static const char text[] = "System caret test: S solid, G grey, B bitmap, arrows move, H hide, J show";
static int caret_x = 20, look; /* 0 solid, 1 grey, 2 bitmap */
static HBITMAP checker;
static HWND edit;

static void make_caret(HWND hwnd) {
    if (look == 1) CreateCaret(hwnd, (HBITMAP)1, 8, 20);
    else if (look == 2) CreateCaret(hwnd, checker, 0, 0);
    else CreateCaret(hwnd, 0, 2, 20);
    SetCaretPos(caret_x, 40);
    ShowCaret(hwnd);
}

static LRESULT WINAPI proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_SETFOCUS:
        make_caret(hwnd);
        return 0;
    case WM_KILLFOCUS:
        DestroyCaret();
        return 0;
    case WM_KEYDOWN:
        switch (wparam) {
        case 'S': look = 0; DestroyCaret(); make_caret(hwnd); break;
        case 'G': look = 1; DestroyCaret(); make_caret(hwnd); break;
        case 'B': look = 2; DestroyCaret(); make_caret(hwnd); break;
        case 'H': HideCaret(hwnd); break;
        case 'J': ShowCaret(hwnd); break;
        case 'E': SetFocus(edit); return 0;
        case VK_RIGHT: caret_x += 10; SetCaretPos(caret_x, 40); break;
        case VK_LEFT: caret_x -= 10; SetCaretPos(caret_x, 40); break;
        }
        InvalidateRect(hwnd, 0, 1);
        return 0;
    case WM_PAINT: {
        PAINTSTRUCT ps;
        HDC dc = BeginPaint(hwnd, &ps);
        TextOutA(dc, 8, 8, text, sizeof text - 1);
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
    /* An 8 by 8 checkerboard, 1 bit a pixel (rows of 2 bytes). */
    static const BYTE bits[16] = {0xAA, 0, 0x55, 0, 0xAA, 0, 0x55, 0, 0xAA, 0, 0x55, 0, 0xAA, 0, 0x55, 0};
    checker = CreateBitmap(8, 8, 1, 1, bits);
    char line[40] = "caret blink time ";
    UINT ms = GetCaretBlinkTime(), n = 17;
    char digits[12];
    int d = 0;
    do digits[d++] = (char)('0' + ms % 10), ms /= 10;
    while (ms);
    while (d) line[n++] = digits[--d];
    line[n] = 0;
    OutputDebugStringA(line);
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "CaretTest";
    wc.hbrBackground = (HBRUSH)(UINT_PTR)6; /* COLOR_WINDOW + 1 */
    RegisterClassA(&wc);
    HWND window = CreateWindowExA(0, "CaretTest", "CARET", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 560, 200, 0, 0, wc.hInstance, 0);
    /* WS_CHILD | WS_VISIBLE | WS_BORDER */
    edit = CreateWindowExA(0, "EDIT", "an EDIT control", 0x40000000 | 0x10000000 | 0x00800000, 8, 90, 300, 24, window, 0, wc.hInstance, 0);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess(0);
}
