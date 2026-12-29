/* radio2717.c: what a radio button does when the keyboard focus reaches it
   (#2717): Alt+A on an installer's licence page moved the focus to "I
   accept the agreement" and did not choose it.

   One window with two radio buttons (101 "I &accept", 102 "I &decline"), a
   push button (103 "&Next") and an auto check box (104 "&Check"), made anew
   for BS_RADIOBUTTON (4) and BS_AUTORADIOBUTTON (9), each without and with
   BS_NOTIFY. Each round starts with 102 checked and the focus on 103, does
   one thing, and prints in the order they come:

     get ID MSG       a message a control got (the focus, BM_CLICK,
                      BM_SETCHECK, BM_SETSTATE, the mouse buttons)
     tell ID CODE     the parent's WM_COMMAND, with the checks of 101, 102
                      and 104 as it came and the control with the focus
     end              the same checks, the focus, and 101's BM_GETSTATE

   Built with a comctl32 6 manifest and without (-DNOMANIFEST). */
#include <windows.h>
#include <stdio.h>

#ifndef NOMANIFEST
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#ifndef BM_SETDONTCLICK
#define BM_SETDONTCLICK 0x00F8
#endif

static HWND top, other, items[4];
static WNDPROC button_proc;
static int quiet = 1;

static int id_of(HWND h) { return h ? GetDlgCtrlID(h) : 0; }

static int checked(HWND parent, int id) {
    HWND h = GetDlgItem(parent, id);
    return h ? (int)SendMessageA(h, BM_GETCHECK, 0, 0) : 0;
}

static void checks(HWND parent) {
    printf(" checks=%d,%d,%d focus=%d", checked(parent, 101), checked(parent, 102), checked(parent, 104), id_of(GetFocus()));
}

static LRESULT CALLBACK sub(HWND h, UINT m, WPARAM w, LPARAM l) {
    const char *name = NULL;
    switch (m) {
    case WM_SETFOCUS: name = "SETFOCUS"; break;
    case WM_KILLFOCUS: name = "KILLFOCUS"; break;
    case BM_CLICK: name = "CLICK"; break;
    case BM_SETCHECK: name = "SETCHECK"; break;
    case BM_SETSTATE: name = "SETSTATE"; break;
    case WM_LBUTTONDOWN: name = "LBUTTONDOWN"; break;
    case WM_LBUTTONUP: name = "LBUTTONUP"; break;
    }
    if (name && !quiet) {
        if (m == BM_SETCHECK || m == BM_SETSTATE) printf("  get %d %s %d\n", id_of(h), name, (int)w);
        else printf("  get %d %s\n", id_of(h), name);
    }
    return CallWindowProcA(button_proc, h, m, w, l);
}

static void told(HWND parent, WPARAM w) {
    if (quiet) return;
    printf("  tell %d %d", LOWORD(w), HIWORD(w));
    checks(parent);
    printf("\n");
}

static LRESULT CALLBACK top_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_COMMAND) {
        told(h, w);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

static INT_PTR CALLBACK dlg_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    (void)l;
    if (m == WM_COMMAND) {
        told(h, w);
        return TRUE;
    }
    if (m == WM_INITDIALOG) {
        printf("  init");
        checks(h);
        printf("\n");
        return TRUE;
    }
    return FALSE;
}

static void pump(int dialog) {
    MSG msg;
    while (MsgWaitForMultipleObjects(0, NULL, FALSE, 300, QS_ALLINPUT) != WAIT_TIMEOUT) {
        while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
            if (dialog && IsDialogMessageA(top, &msg)) continue;
            TranslateMessage(&msg);
            DispatchMessageA(&msg);
        }
    }
}

static void keys(WORD mod, WORD key) {
    INPUT in[4];
    int n = 0;
    ZeroMemory(in, sizeof in);
    if (mod) in[n].ki.wVk = mod, n++;
    in[n].ki.wVk = key, n++;
    in[n].ki.wVk = key, in[n].ki.dwFlags = KEYEVENTF_KEYUP, n++;
    if (mod) in[n].ki.wVk = mod, in[n].ki.dwFlags = KEYEVENTF_KEYUP, n++;
    for (int i = 0; i < n; i++) in[i].type = INPUT_KEYBOARD;
    if ((int)SendInput(n, in, sizeof in[0]) != n) printf("  SendInput failed %lu\n", GetLastError());
}

static void left_button(int down) {
    BYTE ks[256];
    GetKeyboardState(ks);
    ks[VK_LBUTTON] = down ? 0x80 : 0;
    SetKeyboardState(ks);
}

static void dont_click(int on) {
    SendMessageA(items[0], BM_SETDONTCLICK, on, 0);
    SendMessageA(items[1], BM_SETDONTCLICK, on, 0);
}

/* The round's start: 102 checked, the focus on `focus`, nothing told. */
static void start(const char *name, HWND focus) {
    quiet = 1;
    SetForegroundWindow(top);
    dont_click(1);
    SetFocus(focus);
    pump(0);
    dont_click(0);
    SendMessageA(items[0], BM_SETCHECK, 0, 0);
    SendMessageA(items[1], BM_SETCHECK, 1, 0);
    SendMessageA(items[3], BM_SETCHECK, 0, 0);
    printf(" round %s\n", name);
    quiet = 0;
}

static void end(void) {
    int was = quiet;
    quiet = 1;
    printf("  end");
    checks(top);
    printf(" state=%d\n", (int)SendMessageA(items[0], BM_GETSTATE, 0, 0));
    quiet = was;
}

static HWND item(const char *text, DWORD style, int id, int y) {
    HWND h = CreateWindowExA(0, "BUTTON", text, WS_CHILD | WS_VISIBLE | style, 10, y, 200, 24, top, (HMENU)(INT_PTR)id, GetModuleHandleA(NULL), NULL);
    button_proc = (WNDPROC)SetWindowLongPtrA(h, GWLP_WNDPROC, (LONG_PTR)sub);
    return h;
}

static WORD *words(WORD *p, const WCHAR *text) {
    do *p++ = *text; while (*text++);
    return p;
}

/* A dialog whose first tab stop is radio button 101. */
static void dialog_round(DWORD kind) {
    static DWORD room[256];
    DLGTEMPLATE *t = (DLGTEMPLATE *)room;
    WORD *p;
    HWND dlg;
    ZeroMemory(room, sizeof room);
    t->style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
    t->cdit = 2;
    t->cx = 150;
    t->cy = 60;
    p = (WORD *)(t + 1);
    *p++ = 0;
    *p++ = 0;
    p = words(p, L"radio2717 dialog");
    for (int i = 0; i < 2; i++) {
        DLGITEMTEMPLATE *d;
        p = (WORD *)(((ULONG_PTR)p + 3) & ~(ULONG_PTR)3);
        d = (DLGITEMTEMPLATE *)p;
        d->style = WS_CHILD | WS_VISIBLE | kind | (i ? 0 : WS_GROUP | WS_TABSTOP);
        d->x = 5;
        d->y = (short)(5 + 15 * i);
        d->cx = 100;
        d->cy = 12;
        d->id = (WORD)(101 + i);
        p = (WORD *)(d + 1);
        *p++ = 0xFFFF;
        *p++ = 0x0080;
        p = words(p, i ? L"I &decline" : L"I &accept");
        *p++ = 0;
    }
    quiet = 0;
    printf(" round dialog\n");
    dlg = CreateDialogIndirectParamA(GetModuleHandleA(NULL), t, top, dlg_proc, 0);
    printf("  made");
    checks(dlg);
    printf("\n");
    ShowWindow(dlg, SW_SHOW);
    pump(0);
    printf("  shown");
    checks(dlg);
    printf("\n");
    quiet = 1;
    DestroyWindow(dlg);
}

static void rounds(DWORD kind, DWORD notify) {
    RECT r;
    printf("style %u notify %d\n", (unsigned)kind, notify != 0);
    items[0] = item("I &accept", kind | notify | WS_GROUP | WS_TABSTOP, 101, 10);
    items[1] = item("I &decline", kind | notify, 102, 40);
    items[2] = item("&Next", BS_PUSHBUTTON | notify | WS_GROUP | WS_TABSTOP, 103, 70);
    items[3] = item("&Check", BS_AUTOCHECKBOX | notify | WS_GROUP | WS_TABSTOP, 104, 100);
    pump(0);

    start("focus", items[2]);
    SetFocus(items[0]);
    end();
    start("focus-checked", items[2]);
    SetFocus(items[1]);
    end();
    start("focus-away", items[0]);
    SetFocus(items[2]);
    end();
    start("focus-checkbox", items[2]);
    SetFocus(items[3]);
    end();
    start("focus-lbutton", items[2]);
    left_button(1);
    SetFocus(items[0]);
    left_button(0);
    end();
    start("dontclick", items[2]);
    printf("  answer %d\n", (int)SendMessageA(items[0], BM_SETDONTCLICK, 1, 0));
    SetFocus(items[0]);
    printf("  answer %d\n", (int)SendMessageA(items[0], BM_SETDONTCLICK, 0, 0));
    end();
    start("sent-setfocus", items[2]);
    SendMessageA(items[0], WM_SETFOCUS, 0, 0);
    end();
    SendMessageA(items[0], WM_KILLFOCUS, 0, 0);
    start("alt-a", items[2]);
    keys(VK_MENU, 'A');
    pump(1);
    end();
    start("alt-a-again", items[0]);
    keys(VK_MENU, 'A');
    pump(1);
    end();
    start("alt-c", items[2]);
    keys(VK_MENU, 'C');
    pump(1);
    end();
    start("a", items[2]);
    keys(0, 'A');
    pump(1);
    end();
    start("alt-a-no-dialog", items[2]);
    keys(VK_MENU, 'A');
    pump(0);
    end();
    start("up", items[1]);
    keys(0, VK_UP);
    pump(1);
    end();
    start("tab", items[3]);
    keys(0, VK_TAB);
    pump(1);
    end();
    start("space", items[0]);
    keys(0, VK_SPACE);
    pump(1);
    end();
    start("click", items[2]);
    SendMessageA(items[0], BM_CLICK, 0, 0);
    end();
    start("sent-mouse", items[2]);
    SendMessageA(items[0], WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(8, 10));
    SendMessageA(items[0], WM_LBUTTONUP, 0, MAKELPARAM(8, 10));
    end();
    start("mouse", items[2]);
    GetWindowRect(items[0], &r);
    SetCursorPos(r.left + 8, r.top + 10);
    mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
    mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    pump(1);
    end();
    start("activate", items[0]);
    SetForegroundWindow(other);
    pump(0);
    printf("  back\n");
    SetForegroundWindow(top);
    pump(0);
    end();
    dialog_round(kind | notify);
    for (int i = 0; i < 4; i++) DestroyWindow(items[i]);
}

int main(void) {
    static const DWORD kinds[2] = {BS_RADIOBUTTON, BS_AUTORADIOBUTTON};
    WNDCLASSA wc = {0};
    setvbuf(stdout, NULL, _IONBF, 0);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "radio2717";
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    RegisterClassA(&wc);
    top = CreateWindowExA(0, "radio2717", "radio2717", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    other = CreateWindowExA(0, "radio2717", "other", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 520, 100, 200, 200, NULL, NULL, wc.hInstance, NULL);
    pump(0);
    for (int k = 0; k < 2; k++) {
        rounds(kinds[k], 0);
        rounds(kinds[k], BS_NOTIFY);
    }
    DestroyWindow(other);
    DestroyWindow(top);
    return 0;
}
