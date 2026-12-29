/* hit2710.c: which window is under the pointer when child windows overlap
 * (#2710).
 *
 * A popup P (400 x 300, topmost) gets the children of each case, the first
 * listed on top, all of them over P's client point 100,60 unless the case
 * says otherwise. Every window logs its hit tests and mouse messages.
 * Printed per case:
 *
 *   case NAME
 *     wfp       WindowFromPoint, and the WM_NCHITTESTs it sent
 *     cwfp      ChildWindowFromPoint(P), ChildWindowFromPointEx(P) with the
 *               flags 0 to 7, RealChildWindowFromPoint(P)
 *     move, down, up, wheel
 *               the messages after SendInput of each: window:message, with
 *               the hit test's answer or the message's hit code
 *
 * Then "hits": what each kind of standard control answers to WM_NCHITTEST
 * along its height.
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

#ifdef V6 /* the controls of comctl32 6 */
#include <commctrl.h>
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#define NONE 99

typedef struct {
    const char *name;
    const wchar_t *class_name; /* 0: the probe's own class */
    DWORD style, ex;
    int parent;                /* -1 P, -2 a popup over P, else an index */
    int answer;                /* what it answers to WM_NCHITTEST, or NONE */
    int flags;                 /* 1 disabled, 2 hidden, 4 a region without
                                  the point, 8 another thread's */
    int inset;                 /* 0: 20,20 160 x 90; 1: all of its parent */
} Spec;

typedef struct {
    const char *name;
    Spec w[4];
} Case;

#define GROUP L"BUTTON", BS_GROUPBOX
#define PUSH L"BUTTON", BS_PUSHBUTTON
#define UNDER {"under", PUSH, 0, -1, NONE, 0, 0}

static const Case CASES[] = {
    {"group over button", {{"group", GROUP, 0, -1, NONE, 0, 0}, UNDER}},
    {"button over group", {{"push", PUSH, 0, -1, NONE, 0, 0}, {"group", GROUP, 0, -1, NONE, 0, 0}}},
    {"group alone", {{"group", GROUP, 0, -1, NONE, 0, 0}}},
    {"disabled group over button", {{"group", GROUP, 0, -1, NONE, 1, 0}, UNDER}},
    {"hidden group over button", {{"group", GROUP, 0, -1, NONE, 2, 0}, UNDER}},
    {"static over button", {{"static", L"STATIC", SS_LEFT, 0, -1, NONE, 0, 0}, UNDER}},
    {"static alone", {{"static", L"STATIC", SS_LEFT, 0, -1, NONE, 0, 0}}},
    {"notify static over button", {{"static", L"STATIC", SS_LEFT | SS_NOTIFY, 0, -1, NONE, 0, 0}, UNDER}},
    {"disabled static over button", {{"static", L"STATIC", SS_LEFT, 0, -1, NONE, 1, 0}, UNDER}},
    {"own transparent over button", {{"own", 0, 0, 0, -1, HTTRANSPARENT, 0, 0}, UNDER}},
    {"own transparent alone", {{"own", 0, 0, 0, -1, HTTRANSPARENT, 0, 0}}},
    {"two transparent over button", {{"own", 0, 0, 0, -1, HTTRANSPARENT, 0, 0}, {"group", GROUP, 0, -1, NONE, 0, 0}, UNDER}},
    {"own nowhere over button", {{"own", 0, 0, 0, -1, HTNOWHERE, 0, 0}, UNDER}},
    {"own error over button", {{"own", 0, 0, 0, -1, HTERROR, 0, 0}, UNDER}},
    {"ws_ex_transparent over button", {{"own", 0, 0, WS_EX_TRANSPARENT, -1, NONE, 0, 0}, UNDER}},
    {"ws_ex_transparent group over button", {{"group", GROUP, WS_EX_TRANSPARENT, -1, NONE, 0, 0}, UNDER}},
    {"disabled own over button", {{"own", 0, 0, 0, -1, NONE, 1, 0}, UNDER}},
    {"disabled own alone", {{"own", 0, 0, 0, -1, NONE, 1, 0}}},
    {"hidden own over button", {{"own", 0, 0, 0, -1, NONE, 2, 0}, UNDER}},
    {"disabled hidden own over button", {{"own", 0, 0, 0, -1, NONE, 3, 0}, UNDER}},
    {"region without the point over button", {{"own", 0, 0, 0, -1, NONE, 4, 0}, UNDER}},
    {"group over disabled button", {{"group", GROUP, 0, -1, NONE, 0, 0}, {"under", PUSH, 0, -1, NONE, 1, 0}}},
    {"group over disabled button over own", {{"group", GROUP, 0, -1, NONE, 0, 0}, {"under", PUSH, 0, -1, NONE, 1, 0}, {"own", 0, 0, 0, -1, NONE, 0, 0}}},
    {"group over hidden button", {{"group", GROUP, 0, -1, NONE, 0, 0}, {"under", PUSH, 0, -1, NONE, 2, 0}}},
    {"group over panel with button", {{"group", GROUP, 0, -1, NONE, 0, 0}, {"panel", 0, 0, 0, -1, NONE, 0, 0}, {"under", PUSH, 0, 1, NONE, 0, 1}}},
    {"group over disabled panel with button", {{"group", GROUP, 0, -1, NONE, 0, 0}, {"panel", 0, 0, 0, -1, NONE, 1, 0}, {"under", PUSH, 0, 1, NONE, 0, 1}}},
    {"group in panel over button", {{"panel", 0, 0, 0, -1, NONE, 0, 0}, {"group", GROUP, 0, 0, NONE, 0, 1}, UNDER}},
    {"group in transparent panel over button", {{"panel", 0, 0, 0, -1, HTTRANSPARENT, 0, 0}, {"group", GROUP, 0, 0, NONE, 0, 1}, UNDER}},
    {"button in transparent panel over own", {{"panel", 0, 0, 0, -1, HTTRANSPARENT, 0, 0}, {"inside", PUSH, 0, 0, NONE, 0, 1}, {"own", 0, 0, 0, -1, NONE, 0, 0}}},
    {"button in disabled panel over own", {{"panel", 0, 0, 0, -1, NONE, 1, 0}, {"inside", PUSH, 0, 0, NONE, 0, 1}, {"own", 0, 0, 0, -1, NONE, 0, 0}}},
    {"disabled button in panel over own", {{"panel", 0, 0, 0, -1, NONE, 0, 0}, {"inside", PUSH, 0, 0, NONE, 1, 1}, {"own", 0, 0, 0, -1, NONE, 0, 0}}},
    {"group with button inside", {{"group", GROUP, 0, -1, NONE, 0, 0}, {"inside", PUSH, 0, 0, NONE, 0, 1}, {"own", 0, 0, 0, -1, NONE, 0, 0}}},
    {"another thread's transparent over button", {{"other", 0, 0, 0, -1, HTTRANSPARENT, 8, 0}, UNDER}},
    {"group over another thread's own", {{"group", GROUP, 0, -1, NONE, 0, 0}, {"other", 0, 0, 0, -1, NONE, 8, 0}}},
    {"transparent popup over button", {{"popup", 0, 0, 0, -2, HTTRANSPARENT, 0, 0}, UNDER}},
    {"disabled popup over button", {{"popup", 0, 0, 0, -2, NONE, 1, 0}, UNDER}},
    {"group in a popup over button", {{"popup", 0, 0, 0, -2, NONE, 0, 0}, {"group", GROUP, 0, 0, NONE, 0, 1}, UNDER}},
    {"group in a transparent popup over button", {{"popup", 0, 0, 0, -2, HTTRANSPARENT, 0, 0}, {"group", GROUP, 0, 0, NONE, 0, 1}, UNDER}},
};

static CRITICAL_SECTION lock;
static HWND P, made[4];
static WNDPROC before[4];
static const Case *now;
static char lines[8192];
static char last[128];

static const char *name_of(HWND w) {
    if (!w) return "0";
    if (w == P) return "P";
    for (int i = 0; i < 4; i++)
        if (made[i] == w) return now->w[i].name;
    return "?";
}

static void note(const char *text) {
    EnterCriticalSection(&lock);
    if (strcmp(last, text)) {
        strcpy(last, text);
        if (strlen(lines) + strlen(text) + 2 < sizeof lines) {
            strcat(lines, " ");
            strcat(lines, text);
        }
    }
    LeaveCriticalSection(&lock);
}

static void show(const char *what) {
    EnterCriticalSection(&lock);
    printf("  %s:%s\n", what, lines);
    lines[0] = last[0] = 0;
    LeaveCriticalSection(&lock);
}

static LRESULT heard(HWND w, UINT msg, WPARAM wp, LPARAM lp, LRESULT result) {
    char text[128];
    const char *who = name_of(w);
    const char *what = 0;
    int code = NONE;
    switch (msg) {
    case WM_NCHITTEST: what = "hit"; code = (int)result; break;
    case WM_SETCURSOR: what = "cursor"; code = (short)LOWORD(lp); break;
    case WM_MOUSEACTIVATE: what = "activate"; code = (short)LOWORD(lp); break;
    case WM_PARENTNOTIFY: if (LOWORD(wp) == WM_LBUTTONDOWN) what = "parentnotify"; break;
    case WM_MOUSEMOVE: what = "move"; break;
    case WM_LBUTTONDOWN: what = "down"; break;
    case WM_LBUTTONUP: what = "up"; break;
    case WM_NCMOUSEMOVE: what = "ncmove"; code = (int)wp; break;
    case WM_NCLBUTTONDOWN: what = "ncdown"; code = (int)wp; break;
    case WM_NCLBUTTONUP: what = "ncup"; code = (int)wp; break;
    case WM_MOUSEWHEEL: what = "wheel"; break;
    case WM_COMMAND: what = "command"; code = HIWORD(wp); break;
    }
    if (what) {
        if (code == NONE) sprintf(text, "%s:%s", who, what);
        else sprintf(text, "%s:%s=%d", who, what, code);
        note(text);
    }
    return result;
}

static int answer_of(HWND w) {
    for (int i = 0; now && i < 4; i++)
        if (made[i] == w) return now->w[i].answer;
    return NONE;
}

static LRESULT CALLBACK own(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    LRESULT result;
    if (msg != WM_NCHITTEST) heard(w, msg, wp, lp, 0);
    result = DefWindowProcW(w, msg, wp, lp);
    if (msg == WM_NCHITTEST) {
        int answer = answer_of(w);
        if (answer != NONE) result = answer;
        heard(w, msg, wp, lp, result);
    }
    return result;
}

/* A standard control, listened to. */
static LRESULT CALLBACK control(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    WNDPROC proc = DefWindowProcW;
    LRESULT result;
    for (int i = 0; i < 4; i++)
        if (made[i] == w) proc = before[i];
    if (msg != WM_NCHITTEST) heard(w, msg, wp, lp, 0);
    result = CallWindowProcW(proc, w, msg, wp, lp);
    if (msg == WM_NCHITTEST) heard(w, msg, wp, lp, result);
    return result;
}

static void pump(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG m;
    do {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        Sleep(5);
    } while ((int)(end - GetTickCount()) > 0);
}

static void make(int i) {
    const Spec *s = &now->w[i];
    HWND parent = s->parent == -1 ? P : s->parent == -2 ? 0 : made[s->parent];
    int x = 20, y = 20, cx = 160, cy = 90;
    DWORD style = s->style | (s->parent == -2 ? WS_POPUP : WS_CHILD);
    if (s->inset) x = y = 0;
    if (s->parent == -2) {
        POINT at = {20, 20};
        ClientToScreen(P, &at);
        x = at.x;
        y = at.y;
    }
    made[i] = CreateWindowExW(s->ex | (s->parent == -2 ? WS_EX_TOPMOST | WS_EX_NOACTIVATE : 0), s->class_name ? s->class_name : L"hit2710", L"", style, x, y, cx, cy, parent, 0, GetModuleHandleW(0), 0);
    if (s->class_name) before[i] = (WNDPROC)SetWindowLongPtrW(made[i], GWLP_WNDPROC, (LONG_PTR)control);
    if (s->parent != -2) SetWindowPos(made[i], HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    if (s->flags & 1) EnableWindow(made[i], FALSE);
    if (s->flags & 4) SetWindowRgn(made[i], CreateRectRgn(0, 0, 10, 10), FALSE);
    if (!(s->flags & 2)) ShowWindow(made[i], SW_SHOWNOACTIVATE);
}

static HANDLE ready, leave;

static DWORD WINAPI other(void *arg) {
    make((int)(INT_PTR)arg);
    SetEvent(ready);
    while (WaitForSingleObject(leave, 0) != WAIT_OBJECT_0) pump(10);
    DestroyWindow(made[(INT_PTR)arg]);
    return 0;
}

static void type(DWORD flags, DWORD data) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_MOUSE;
    in.mi.dwFlags = flags;
    in.mi.mouseData = data;
    SendInput(1, &in, sizeof in);
}

static void run(const Case *c) {
    POINT client = {100, 60}, at = client;
    HANDLE thread = 0;
    now = c;
    memset(made, 0, sizeof made);
    ClientToScreen(P, &at);
    SetCursorPos(at.x + 350, at.y + 250);
    for (int i = 0; i < 4 && c->w[i].name; i++) {
        if (c->w[i].flags & 8) {
            ResetEvent(leave);
            thread = CreateThread(0, 0, other, (void *)(INT_PTR)i, 0, 0);
            while (MsgWaitForMultipleObjects(1, &ready, FALSE, INFINITE, QS_ALLINPUT) != WAIT_OBJECT_0) pump(1);
        } else {
            make(i);
        }
    }
    SetForegroundWindow(P);
    pump(120);
    printf("case %s\n", c->name);
    lines[0] = last[0] = 0;
    {
        HWND got = WindowFromPoint(at);
        char what[64];
        sprintf(what, "wfp %s", name_of(got));
        show(what);
    }
    printf("  cwfp %s", name_of(ChildWindowFromPoint(P, client)));
    for (UINT flags = 0; flags < 8; flags++) printf(" %u=%s", flags, name_of(ChildWindowFromPointEx(P, client, flags)));
    printf(" real %s", name_of(RealChildWindowFromPoint(P, client)));
    show("");
    SetCursorPos(at.x, at.y);
    type(MOUSEEVENTF_MOVE, 0);
    pump(80);
    show("move");
    type(MOUSEEVENTF_LEFTDOWN, 0);
    pump(80);
    show("down");
    type(MOUSEEVENTF_LEFTUP, 0);
    pump(80);
    show("up");
    type(MOUSEEVENTF_WHEEL, 120);
    pump(80);
    show("wheel");
    ReleaseCapture();
    if (thread) {
        SetEvent(leave);
        while (MsgWaitForMultipleObjects(1, &thread, FALSE, INFINITE, QS_ALLINPUT) != WAIT_OBJECT_0) pump(1);
        CloseHandle(thread);
    }
    for (int i = 3; i >= 0; i--)
        if (made[i] && IsWindow(made[i])) DestroyWindow(made[i]);
    pump(20);
}

static void hits(const wchar_t *name, DWORD style, const char *what) {
    HWND w = CreateWindowExW(0, name, L"Text", WS_CHILD | WS_VISIBLE | style, 20, 20, 160, 90, P, 0, 0, 0);
    RECT r;
    int previous = NONE;
    GetWindowRect(w, &r);
    printf("hits %s:", what);
    for (int y = -1; y <= 90; y++) {
        int hit = (int)SendMessageW(w, WM_NCHITTEST, 0, MAKELPARAM(r.left + 80, r.top + y));
        if (hit != previous) printf(" %d:%d", y, hit);
        previous = hit;
    }
    printf("\n");
    DestroyWindow(w);
}

int main(void) {
    static const struct { DWORD style; const char *name; } BUTTONS[] = {
        {BS_PUSHBUTTON, "push"}, {BS_AUTOCHECKBOX, "check"}, {BS_AUTORADIOBUTTON, "radio"}, {BS_GROUPBOX, "group"},
        {BS_GROUPBOX | BS_NOTIFY, "group notify"}, {BS_USERBUTTON, "user"}, {BS_PUSHBOX, "pushbox"}, {BS_OWNERDRAW, "ownerdraw"},
        {BS_GROUPBOX | WS_DISABLED, "disabled group"}, {BS_GROUPBOX | WS_BORDER, "bordered group"}, {BS_GROUPBOX | WS_TABSTOP, "tabstop group"},
    };
    static const struct { DWORD style; const char *name; } STATICS[] = {
        {SS_LEFT, "left"}, {SS_ICON, "icon"}, {SS_BITMAP, "bitmap"}, {SS_OWNERDRAW, "ownerdraw"}, {SS_ETCHEDFRAME, "etched"},
        {SS_LEFT | SS_NOTIFY, "left notify"}, {SS_LEFT | WS_BORDER, "bordered"}, {SS_LEFT | WS_DISABLED, "disabled"},
    };
    WNDCLASSW wc;
    char what[64];
    setvbuf(stdout, 0, _IONBF, 0);
#ifdef V6
    InitCommonControls();
#endif
    InitializeCriticalSection(&lock);
    ready = CreateEventW(0, FALSE, FALSE, 0);
    leave = CreateEventW(0, TRUE, FALSE, 0);
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = own;
    wc.hInstance = GetModuleHandleW(0);
    wc.hCursor = LoadCursorW(0, (LPCWSTR)IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"hit2710";
    RegisterClassW(&wc);
    P = CreateWindowExW(WS_EX_TOPMOST, L"hit2710", L"P", WS_POPUP | WS_VISIBLE, 100, 100, 400, 300, 0, 0, wc.hInstance, 0);
    SetForegroundWindow(P);
    pump(300);
    for (int i = 0; i < (int)(sizeof CASES / sizeof *CASES); i++) run(&CASES[i]);
    now = 0;
    memset(made, 0, sizeof made);
    for (int i = 0; i < (int)(sizeof BUTTONS / sizeof *BUTTONS); i++) {
        sprintf(what, "button %s", BUTTONS[i].name);
        hits(L"BUTTON", BUTTONS[i].style, what);
    }
    for (int i = 0; i < (int)(sizeof STATICS / sizeof *STATICS); i++) {
        sprintf(what, "static %s", STATICS[i].name);
        hits(L"STATIC", STATICS[i].style, what);
    }
    return 0;
}
