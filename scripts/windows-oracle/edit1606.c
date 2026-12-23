/* What EM_SETSEL selects and answers in an EDIT control (#1606): a start
 * of -1 (and other negative ones), an end of -1, a start past the end,
 * positions past the text's end; where the caret goes, and how far the
 * control scrolls, in a single-line and a multiline EDIT, focused and
 * not. Built x64 and x86 by edit1606.yml:
 *
 *     cl /nologo /W3 edit1606.c user32.lib gdi32.lib
 *     edit1606.exe > edit1606.txt
 *
 * Lines, for each KIND (single, multi), FOCUS (1 focused, 0 not) and
 * pair of a selection set before (PA,PB) and the one asked (WP,LP):
 *   KIND f=FOCUS pre=PA,PB WP,LP: res=R sel=S..E first=F0>F1>F2 caret=X,Y
 *       at=I dsel=D
 * R      what EM_SETSEL answered
 * S..E   EM_GETSEL after it
 * F0     EM_GETFIRSTVISIBLELINE after the selection set before (the
 *        control scrolled back to its start first), F1 after the one
 *        asked, F2 after EM_SCROLLCARET then
 * X,Y    GetCaretPos after the one asked (before EM_SCROLLCARET)
 * I      the character whose EM_POSFROMCHAR is the caret's position
 *        (-1 none of 0..len)
 * D      EM_GETSEL after a further EM_SETSEL(-1, 0): where the caret
 *        was left, if -1 leaves the caret where it is
 */
#include <windows.h>
#include <stdio.h>

static HWND top, button;
static HINSTANCE inst;

static void spin(int ms) {
    DWORD until = GetTickCount() + ms;
    MSG msg;
    do {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(5);
    } while ((int)(until - GetTickCount()) > 0);
}

static void getsel(HWND edit, DWORD *s, DWORD *e) {
    *s = *e = 0xDEAD;
    SendMessageW(edit, EM_GETSEL, (WPARAM)s, (LPARAM)e);
}

/* The character 0..len at the caret's position, else -1. */
static int caret_char(HWND edit, int len, POINT pt) {
    for (int i = 0; i <= len; i++) {
        LRESULT p = SendMessageW(edit, EM_POSFROMCHAR, i, 0);
        if (p == -1) continue;
        if ((short)LOWORD(p) == pt.x && (short)HIWORD(p) == pt.y) return i;
    }
    /* The end of the text has no position of its own in some
     * versions: past the last character, on its line. */
    return -1;
}

struct pair { LONG_PTR a, b; };

static void run(const char *kind, DWORD style, const wchar_t *text, int focus) {
    HWND edit = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", text,
        WS_CHILD | WS_VISIBLE | style, 10, 10, 120, 60, top, 0, inst, 0);
    int len = (int)SendMessageW(edit, WM_GETTEXTLENGTH, 0, 0);
    printf("%s style=%lx len=%d\n", kind, style, len);
    struct pair pre[] = { {2, 5}, {5, 2}, {0, 0}, {40, 50}, {50, 40}, {len, len} };
    struct pair set[] = {
        {-1, 0}, {-1, -1}, {-1, 3}, {-1, 100}, {-1, 60}, {0, -1}, {3, -1},
        {5, 2}, {2, 100}, {100, 200}, {60, 60}, {-2, 3}, {-2, -2},
        {(LONG_PTR)(DWORD)0xFFFFFFFF, 0}, {(LONG_PTR)(DWORD)0x80000000, 4},
        {-100, 4}, {4, -100}, {1, 1},
    };
    for (int i = 0; i < sizeof pre / sizeof pre[0]; i++) {
        for (int j = 0; j < sizeof set / sizeof set[0]; j++) {
            if (focus) SetFocus(edit); else SetFocus(button);
            SendMessageW(edit, EM_SETSEL, 0, 0);
            SendMessageW(edit, EM_SCROLLCARET, 0, 0);
            SendMessageW(edit, WM_HSCROLL, SB_LEFT, 0);
            SendMessageW(edit, WM_VSCROLL, SB_TOP, 0);
            spin(10);
            SendMessageW(edit, EM_SETSEL, pre[i].a, pre[i].b);
            spin(10);
            LRESULT f0 = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            LRESULT r = SendMessageW(edit, EM_SETSEL, set[j].a, set[j].b);
            spin(10);
            LRESULT f1 = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            DWORD s, e;
            getsel(edit, &s, &e);
            POINT pt = { -9999, -9999 };
            GetCaretPos(&pt);
            int at = focus ? caret_char(edit, len, pt) : -2;
            SendMessageW(edit, EM_SCROLLCARET, 0, 0);
            spin(10);
            LRESULT f2 = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            SendMessageW(edit, EM_SETSEL, (WPARAM)-1, 0);
            DWORD ds, de;
            getsel(edit, &ds, &de);
            printf("%s f=%d pre=%Id,%Id %Id,%Id: res=%Id sel=%lu..%lu first=%Id>%Id>%Id caret=%ld,%ld at=%d dsel=%lu..%lu\n",
                kind, focus, pre[i].a, pre[i].b, set[j].a, set[j].b, r, s, e, f0, f1, f2,
                pt.x, pt.y, at, ds, de);
        }
    }
    DestroyWindow(edit);
}

int main(void) {
    inst = GetModuleHandleW(0);
    setvbuf(stdout, 0, _IONBF, 0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.lpszClassName = L"Edit1606Top";
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Edit1606Top", L"edit1606", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 400, 300, 0, 0, inst, 0);
    button = CreateWindowExW(0, L"BUTTON", L"b", WS_CHILD | WS_VISIBLE, 200, 10, 40, 20, top, 0, inst, 0);
    SetForegroundWindow(top);
    spin(200);
    printf("foreground=%d\n", GetForegroundWindow() == top);
    static wchar_t single[128], multi[1024];
    for (int i = 0; i < 72; i++) single[i] = L"abcdefghijklmnopqrstuvwxyz0123456789"[i % 36];
    wchar_t *p = multi;
    for (int i = 0; i < 30; i++) p += swprintf(p, 32, L"line %02d\r\n", i);
    p[-2] = 0;
    for (int focus = 1; focus >= 0; focus--) {
        run("single", ES_AUTOHSCROLL, single, focus);
        run("multi", ES_MULTILINE | ES_AUTOVSCROLL | ES_AUTOHSCROLL, multi, focus);
        run("multinoscroll", ES_MULTILINE, multi, focus);
    }
    printf("done\n");
    return 0;
}
