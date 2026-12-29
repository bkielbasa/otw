/* bmclick2723.c: what BM_CLICK, a press and Space do to a button when
   something comes between (#2723): the button disabled, hidden or in a
   window that is not active; the parent letting the mouse go, disabling
   or destroying the button, or showing a message box, while the focus
   moves; BM_CLICK sent again from inside the click; a split button's
   drop-down part at the left, where BM_CLICK's (0, 0) is.

   Every round makes the window's controls anew with the focus on the edit
   field 101 (100: the window itself), and prints in the order they come:

     get ID MSG WPARAM   a message a button got
     tell ID CODE        the parent's WM_COMMAND (notify: its WM_NOTIFY)
     at NAME ...         where things stand: the focus, the capture (as
                         IDs), whether the window is the active one, and
                         the state of the button

   Built with a comctl32 6 manifest and without (-DNOMANIFEST). */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>

#ifndef NOMANIFEST
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

enum { EDIT = 101, PUSH = 103, CHECK = 104, GROUP = 105, SPLIT = 106, AUTO1 = 201, PLAIN = 202, AUTO2 = 203, BOXED = 204 };
enum { NOTHING, RELEASE, CAPTURE, DISABLE, HIDE, FOCUS, DESTROY, BOX, AGAIN, OTHER };

static HWND top, other;
static WNDPROC button_proc;
static int quiet = 1, eat, on_kill, on_down, on_click, target, boxes;

static int id_of(HWND h) {
    if (!h) return 0;
    if (h == top) return 100;
    return IsChild(top, h) ? GetDlgCtrlID(h) : -1;
}

static HWND item(int id) { return GetDlgItem(top, id); }

static void at(const char *name) {
    HWND h = item(target);
    int was = quiet;
    quiet = 1;
    printf("  at %s focus=%d capture=%d active=%d state=%d check=%d\n", name, id_of(GetFocus()), id_of(GetCapture()),
           GetActiveWindow() == top, h ? (int)(SendMessageA(h, BM_GETSTATE, 0, 0) & ~0x200) : -1, h ? (int)SendMessageA(h, BM_GETCHECK, 0, 0) : -1);
    quiet = was;
}

/* What the round asked for at this place, once. */
static void act(int *what) {
    int now = *what;
    *what = NOTHING;
    switch (now) {
    case RELEASE: ReleaseCapture(); break;
    case CAPTURE: SetCapture(top); break;
    case DISABLE: EnableWindow(item(target), FALSE); break;
    case HIDE: ShowWindow(item(target), SW_HIDE); break;
    case FOCUS: SetFocus(item(CHECK)); break;
    case DESTROY: DestroyWindow(item(target)); break;
    case BOX:
        boxes = 1;
        SetTimer(top, 1, 300, NULL);
        MessageBoxA(top, "box", "bmclick2723 box", MB_OK);
        at("box-closed");
        break;
    case AGAIN: SendMessageA(item(target), BM_CLICK, 0, 0); break;
    case OTHER: SendMessageA(item(CHECK), BM_CLICK, 0, 0); break;
    }
}

static LRESULT CALLBACK sub(HWND h, UINT m, WPARAM w, LPARAM l) {
    const char *name = NULL;
    switch (m) {
    case WM_SETFOCUS: name = "SETFOCUS"; w = 0; break;
    case WM_KILLFOCUS: name = "KILLFOCUS"; w = 0; break;
    case WM_ENABLE: name = "ENABLE"; break;
    case WM_CANCELMODE: name = "CANCELMODE"; break;
    case WM_CAPTURECHANGED: name = "CAPTURECHANGED"; break;
    case WM_LBUTTONDOWN: name = "LBUTTONDOWN"; break;
    case WM_LBUTTONUP: name = "LBUTTONUP"; break;
    case WM_KEYDOWN: name = "KEYDOWN"; break;
    case WM_KEYUP: name = "KEYUP"; break;
    case WM_GETDLGCODE: name = "GETDLGCODE"; break;
    case BM_CLICK: name = "CLICK"; break;
    case BM_GETCHECK: name = "GETCHECK"; break;
    case BM_SETCHECK: name = "SETCHECK"; break;
    case BM_SETSTATE: name = "SETSTATE"; break;
    }
    if (name && !quiet) printf("  get %d %s %d\n", id_of(h), name, (int)w);
    if (!quiet && eat && m == (UINT)eat) return 0;
    if (!quiet && m == WM_LBUTTONDOWN) act(&on_down);
    return CallWindowProcA(button_proc, h, m, w, l);
}

static LRESULT CALLBACK top_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_COMMAND && !quiet) {
        printf("  tell %d %d\n", LOWORD(w), HIWORD(w));
        if (LOWORD(w) == EDIT && HIWORD(w) == EN_KILLFOCUS) act(&on_kill);
        if (LOWORD(w) == target && HIWORD(w) == BN_CLICKED) act(&on_click);
        return 0;
    }
    if (m == WM_NOTIFY && !quiet) {
        NMHDR *n = (NMHDR *)l;
        if (n->code == (UINT)BCN_DROPDOWN) printf("  notify %d dropdown\n", (int)n->idFrom);
        return 0;
    }
    if (m == WM_TIMER && w == 1) {
        HWND box = FindWindowA("#32770", "bmclick2723 box");
        KillTimer(h, 1);
        at("box-up");
        if (boxes == 1) {
            boxes = 2;
            SendMessageA(item(target), BM_CLICK, 0, 0);
            at("box-up-clicked");
        }
        PostMessageA(box, WM_CLOSE, 0, 0);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

static void pump(void) {
    MSG msg;
    while (MsgWaitForMultipleObjects(0, NULL, FALSE, 100, QS_ALLINPUT) != WAIT_TIMEOUT) {
        while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageA(&msg);
        }
    }
}

static void make(const char *class, DWORD style, int id, int y) {
    HWND h = CreateWindowExA(0, class, "text", WS_CHILD | WS_VISIBLE | style, 10, y, 120, 24, top, (HMENU)(INT_PTR)id, GetModuleHandleA(NULL), NULL);
    if (h && id != EDIT) button_proc = (WNDPROC)SetWindowLongPtrA(h, GWLP_WNDPROC, (LONG_PTR)sub);
}

static void start(const char *name, int id) {
    quiet = 1;
    ReleaseCapture();
    for (int i = EDIT; i <= BOXED; i++) if (item(i)) DestroyWindow(item(i));
    make("EDIT", WS_TABSTOP, EDIT, 10);
    make("BUTTON", BS_PUSHBUTTON | WS_GROUP, PUSH, 40);
    make("BUTTON", BS_AUTOCHECKBOX, CHECK, 70);
    make("BUTTON", BS_GROUPBOX, GROUP, 100);
    make("BUTTON", BS_SPLITBUTTON, SPLIT, 130);
    make("BUTTON", BS_AUTORADIOBUTTON | WS_GROUP, AUTO1, 160);
    make("BUTTON", BS_RADIOBUTTON, PLAIN, 190);
    make("BUTTON", BS_AUTORADIOBUTTON, AUTO2, 220);
    make("BUTTON", BS_AUTOCHECKBOX, BOXED, 250);
    SetForegroundWindow(top);
    SetActiveWindow(top);
    SetFocus(item(EDIT));
    pump();
    target = id;
    eat = on_kill = on_down = on_click = NOTHING;
    printf(" round %s\n", name);
    quiet = 0;
}

static void end(void) {
    at("end");
    quiet = 1;
    ReleaseCapture();
}

static void click(void) {
    SendMessageA(item(target), BM_CLICK, 0, 0);
    end();
}

static void split_style(UINT style) {
    BUTTON_SPLITINFO info = {0};
    info.mask = BCSIF_STYLE;
    info.uSplitStyle = style;
    printf("  set %d\n", (int)SendMessageA(item(SPLIT), BCM_SETSPLITINFO, 0, (LPARAM)&info));
}

int main(void) {
    static const struct { const char *name; int what; } kills[] = {
        {"kill-release", RELEASE}, {"kill-capture", CAPTURE}, {"kill-disable", DISABLE}, {"kill-hide", HIDE},
        {"kill-focus", FOCUS}, {"kill-destroy", DESTROY}, {"kill-box", BOX}, {"kill-again", AGAIN}, {"kill-other", OTHER}};
    WNDCLASSA wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_STANDARD_CLASSES};
    setvbuf(stdout, NULL, _IONBF, 0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "bmclick2723";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    RegisterClassA(&wc);
    top = CreateWindowExA(0, "bmclick2723", "top", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 300, 400, NULL, NULL, wc.hInstance, NULL);
    other = CreateWindowExA(0, "bmclick2723", "other", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 520, 100, 200, 200, NULL, NULL, wc.hInstance, NULL);
    pump();

    start("plain", PUSH);
    click();
    start("disabled", PUSH);
    quiet = 1, EnableWindow(item(PUSH), FALSE), quiet = 0;
    click();
    start("hidden", PUSH);
    quiet = 1, ShowWindow(item(PUSH), SW_HIDE), quiet = 0;
    click();
    start("inactive", PUSH);
    quiet = 1, SetActiveWindow(other), pump(), quiet = 0;
    at("before");
    click();
    start("window-disabled", PUSH);
    quiet = 1, EnableWindow(top, FALSE), quiet = 0;
    at("before");
    click();
    EnableWindow(top, TRUE);
    start("held", PUSH);
    SetCapture(top);
    click();
    start("pushed", PUSH);
    SendMessageA(item(PUSH), BM_SETSTATE, 1, 0);
    click();

    for (int i = 0; i < (int)(sizeof kills / sizeof kills[0]); i++) {
        start(kills[i].name, PUSH);
        on_kill = kills[i].what;
        click();
    }
    start("eat-down", PUSH);
    eat = WM_LBUTTONDOWN;
    click();
    start("eat-setstate", PUSH);
    eat = BM_SETSTATE;
    click();
    start("eat-getcheck", CHECK);
    eat = BM_GETCHECK;
    click();
    start("down-again", PUSH);
    on_down = AGAIN;
    click();
    start("click-again", PUSH);
    on_click = AGAIN;
    click();
    start("click-other", PUSH);
    on_click = OTHER;
    click();
    start("click-box", PUSH);
    on_click = BOX;
    click();
    start("click-destroy", PUSH);
    on_click = DESTROY;
    click();

    start("group", GROUP);
    click();
    start("radio", AUTO2);
    quiet = 1, SendMessageA(item(AUTO1), BM_SETCHECK, 1, 0), SendMessageA(item(PLAIN), BM_SETCHECK, 1, 0), SendMessageA(item(BOXED), BM_SETCHECK, 1, 0), quiet = 0;
    click();
    for (int id = AUTO1; id <= BOXED; id++) printf("  check %d %d\n", id, (int)SendMessageA(item(id), BM_GETCHECK, 0, 0));

    start("split", SPLIT);
    click();
    start("split-left", SPLIT);
    split_style(BCSS_ALIGNLEFT);
    click();
    start("split-none", SPLIT);
    split_style(BCSS_NOSPLIT);
    click();
    start("split-left-mouse", SPLIT);
    split_style(BCSS_ALIGNLEFT);
    SendMessageA(item(SPLIT), WM_LBUTTONDOWN, MK_LBUTTON, 0);
    at("down");
    SendMessageA(item(SPLIT), WM_LBUTTONUP, 0, 0);
    end();

    start("space", PUSH);
    SetFocus(item(PUSH));
    SendMessageA(item(PUSH), WM_KEYDOWN, VK_SPACE, 1);
    at("down");
    SendMessageA(item(PUSH), WM_KEYDOWN, VK_SPACE, 1);
    SendMessageA(item(PUSH), WM_KEYUP, VK_SPACE, 1);
    end();
    start("space-up", PUSH);
    SetFocus(item(PUSH));
    SendMessageA(item(PUSH), WM_KEYUP, VK_SPACE, 1);
    end();
    start("space-pushed", PUSH);
    SetFocus(item(PUSH));
    SendMessageA(item(PUSH), BM_SETSTATE, 1, 0);
    SendMessageA(item(PUSH), WM_KEYDOWN, VK_SPACE, 1);
    SendMessageA(item(PUSH), WM_KEYUP, VK_SPACE, 1);
    end();
    start("space-leaves", PUSH);
    SetFocus(item(PUSH));
    SendMessageA(item(PUSH), WM_KEYDOWN, VK_SPACE, 1);
    SetFocus(item(EDIT));
    at("left");
    SendMessageA(item(PUSH), WM_KEYUP, VK_SPACE, 1);
    end();

    start("mouse-release", PUSH);
    SendMessageA(item(PUSH), WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(5, 5));
    at("down");
    ReleaseCapture();
    at("released");
    SendMessageA(item(PUSH), WM_LBUTTONUP, 0, MAKELPARAM(5, 5));
    end();
    start("mouse-leaves", PUSH);
    SendMessageA(item(PUSH), WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(5, 5));
    SetFocus(item(EDIT));
    at("left");
    SendMessageA(item(PUSH), WM_LBUTTONUP, 0, MAKELPARAM(5, 5));
    end();
    start("mouse-disable", PUSH);
    SendMessageA(item(PUSH), WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(5, 5));
    EnableWindow(item(PUSH), FALSE);
    at("disabled");
    SendMessageA(item(PUSH), WM_LBUTTONUP, 0, MAKELPARAM(5, 5));
    end();
    start("mouse-up", PUSH);
    SendMessageA(item(PUSH), BM_SETSTATE, 1, 0);
    SendMessageA(item(PUSH), WM_LBUTTONUP, 0, MAKELPARAM(5, 5));
    end();

    DestroyWindow(other);
    DestroyWindow(top);
    printf("done\n");
    return 0;
}
