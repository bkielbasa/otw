/* mnemonic2880.c: which control IsDialogMessageW gives Alt+I to (#2880:
   Alt+I did not press the "Install" button of an NSIS installer, which had
   the focus).

   A wizard as NSIS makes it: a top dialog with the buttons 3 "< &Back",
   1 "&Install" (the default) and 2 "Cancel", and a page, a child dialog
   made after them, with the controls of the case. The focus is put on one
   control and a WM_SYSCHAR 'i' for it is handed to IsDialogMessageW of the
   top dialog, twice. For each press it prints the WM_COMMANDs the dialogs
   got (id/code), the window with the focus afterwards, and IsDialogMessage's
   answer. Numbers only. */
#include <windows.h>
#include <stdio.h>

#define HIDDEN 1
#define DISABLED 2
#define OUTER 4 /* a control of the top dialog, not of the page */

typedef struct {
    int id;
    const wchar_t *cls;
    DWORD style;
    const wchar_t *text;
    int flags;
} Control;

typedef struct {
    const char *name;
    Control extra[4];
    int focus;          /* the control the focus is put on */
    int page_style;     /* 0 DS_CONTROL, 1 none, 2 WS_EX_CONTROLPARENT; 3 a
                           box that is no dialog, 4 it with that style */
    int page_flags;     /* HIDDEN, DISABLED */
    int key;            /* the letter pressed, 'i' when 0 */
    int plain;          /* the top window is no dialog and has no page */
} Case;

#define BUTTON L"Button"
#define STATIC L"Static"
#define EDIT L"Edit"
#define CHECK (BS_AUTOCHECKBOX | WS_TABSTOP)
#define PUSH (BS_PUSHBUTTON | WS_TABSTOP)

static const Case cases[] = {
    { "alone", { { 0 } }, 1 },
    { "alone-from-back", { { 0 } }, 3 },
    { "check", { { 10, BUTTON, CHECK, L"Show &installation details", 0 } }, 1 },
    { "check-from-back", { { 10, BUTTON, CHECK, L"Show &installation details", 0 } }, 3 },
    { "check-focused", { { 10, BUTTON, CHECK, L"Show &installation details", 0 } }, 10 },
    { "check-hidden", { { 10, BUTTON, CHECK, L"Show &installation details", HIDDEN } }, 1 },
    { "check-disabled", { { 10, BUTTON, CHECK, L"Show &installation details", DISABLED } }, 1 },
    { "two-checks", { { 10, BUTTON, CHECK, L"&Icons", 0 }, { 11, BUTTON, CHECK, L"&Items", 0 } }, 1 },
    { "label-edit", { { 10, STATIC, SS_LEFT, L"&Items:", 0 }, { 11, EDIT, WS_TABSTOP, L"", 0 } }, 1 },
    { "label-alone", { { 10, STATIC, SS_LEFT, L"&Items:", 0 } }, 1 },
    { "label-alone-from-back", { { 10, STATIC, SS_LEFT, L"&Items:", 0 } }, 3 },
    { "label-noprefix", { { 10, STATIC, SS_LEFT | SS_NOPREFIX, L"&Items:", 0 } }, 1 },
    { "label-noprefix-edit", { { 10, STATIC, SS_LEFT | SS_NOPREFIX, L"&Items:", 0 }, { 11, EDIT, WS_TABSTOP, L"", 0 } }, 1 },
    { "label-hidden", { { 10, STATIC, SS_LEFT, L"&Items:", HIDDEN }, { 11, EDIT, WS_TABSTOP, L"", 0 } }, 1 },
    { "label-disabled", { { 10, STATIC, SS_LEFT, L"&Items:", DISABLED }, { 11, EDIT, WS_TABSTOP, L"", 0 } }, 1 },
    { "group", { { 10, BUTTON, BS_GROUPBOX, L"&Info", 0 } }, 1 },
    { "group-check", { { 10, BUTTON, BS_GROUPBOX, L"&Info", 0 }, { 11, BUTTON, CHECK, L"Other", 0 } }, 1 },
    { "edit-text", { { 10, EDIT, WS_TABSTOP, L"&Install", 0 } }, 1 },
    { "outer-button-before", { { 10, BUTTON, PUSH, L"&Ignore", OUTER } }, 1 },
    { "outer-button-hidden", { { 10, BUTTON, PUSH, L"&Ignore", OUTER | HIDDEN } }, 1 },
    { "outer-button-disabled", { { 10, BUTTON, PUSH, L"&Ignore", OUTER | DISABLED } }, 1 },
    { "outer-label", { { 10, STATIC, SS_LEFT, L"&Items:", OUTER } }, 1 },
    { "page-hidden", { { 10, BUTTON, CHECK, L"Show &installation details", 0 } }, 1, 0, HIDDEN },
    { "page-disabled", { { 10, BUTTON, CHECK, L"Show &installation details", 0 } }, 1, 0, DISABLED },
    { "page-plain", { { 10, BUTTON, CHECK, L"Show &installation details", 0 } }, 1, 1, 0 },
    { "page-controlparent", { { 10, BUTTON, CHECK, L"Show &installation details", 0 } }, 1, 2, 0 },
    /* A letter only one control has, and more arrangements. */
    { "x-push-outer", { { 10, BUTTON, PUSH, L"&Xtra", OUTER } }, 1, 0, 0, 'x' },
    { "x-push-page", { { 10, BUTTON, PUSH, L"&Xtra", 0 } }, 1, 0, 0, 'x' },
    { "x-push-focused", { { 10, BUTTON, PUSH, L"&Xtra", 0 } }, 10, 0, 0, 'x' },
    { "x-push-hidden", { { 10, BUTTON, PUSH, L"&Xtra", HIDDEN } }, 1, 0, 0, 'x' },
    { "x-check", { { 10, BUTTON, CHECK, L"&Xtra", 0 } }, 1, 0, 0, 'x' },
    { "x-check-focused", { { 10, BUTTON, CHECK, L"&Xtra", 0 } }, 10, 0, 0, 'x' },
    { "x-check-hidden", { { 10, BUTTON, CHECK, L"&Xtra", HIDDEN } }, 1, 0, 0, 'x' },
    { "x-radio", { { 10, BUTTON, BS_AUTORADIOBUTTON | WS_TABSTOP, L"&Xtra", 0 } }, 1, 0, 0, 'x' },
    { "x-3state", { { 10, BUTTON, BS_AUTO3STATE | WS_TABSTOP, L"&Xtra", 0 } }, 1, 0, 0, 'x' },
    { "x-owner", { { 10, BUTTON, BS_OWNERDRAW | WS_TABSTOP, L"&Xtra", 0 } }, 1, 0, 0, 'x' },
    { "x-label-check", { { 10, STATIC, SS_LEFT, L"&Xtra", 0 }, { 11, BUTTON, CHECK, L"Other", 0 } }, 1, 0, 0, 'x' },
    { "x-label-push", { { 10, STATIC, SS_LEFT, L"&Xtra", 0 }, { 11, BUTTON, PUSH, L"Other", 0 } }, 1, 0, 0, 'x' },
    { "x-label-disabled-next", { { 10, STATIC, SS_LEFT, L"&Xtra", 0 }, { 11, BUTTON, CHECK, L"Other", DISABLED }, { 12, EDIT, WS_TABSTOP, L"", 0 } }, 1, 0, 0, 'x' },
    { "x-label-hidden-next", { { 10, STATIC, SS_LEFT, L"&Xtra", 0 }, { 11, EDIT, WS_TABSTOP, L"", HIDDEN }, { 12, EDIT, WS_TABSTOP, L"", 0 } }, 1, 0, 0, 'x' },
    { "x-label-no-tabstop-next", { { 10, STATIC, SS_LEFT, L"&Xtra", 0 }, { 11, BUTTON, BS_AUTOCHECKBOX, L"Other", 0 }, { 12, EDIT, WS_TABSTOP, L"", 0 } }, 1, 0, 0, 'x' },
    { "x-two-push", { { 10, BUTTON, PUSH, L"&Xa", 0 }, { 11, BUTTON, PUSH, L"&Xb", 0 } }, 1, 0, 0, 'x' },
    { "x-two-check", { { 10, BUTTON, CHECK, L"&Xa", 0 }, { 11, BUTTON, CHECK, L"&Xb", 0 } }, 1, 0, 0, 'x' },
    { "x-check-push", { { 10, BUTTON, CHECK, L"&Xa", 0 }, { 11, BUTTON, PUSH, L"&Xb", 0 } }, 1, 0, 0, 'x' },
    { "x-owner-check", { { 10, BUTTON, BS_OWNERDRAW | WS_TABSTOP, L"&Xa", 0 }, { 11, BUTTON, CHECK, L"&Xb", 0 } }, 1, 0, 0, 'x' },
    { "x-none", { { 0 } }, 1, 0, 0, 'x' },
    { "x-box", { { 10, BUTTON, CHECK, L"&Xtra", 0 } }, 1, 3, 0, 'x' },
    { "x-box-controlparent", { { 10, BUTTON, CHECK, L"&Xtra", 0 } }, 1, 4, 0, 'x' },
    /* A plain window, not a dialog, hiding some of its controls. */
    { "plain-alone", { { 0 } }, 1, 0, 0, 'i', 1 },
    { "plain-push", { { 10, BUTTON, PUSH, L"&Xtra", OUTER } }, 1, 0, 0, 'x', 1 },
    { "plain-push-hidden", { { 10, BUTTON, PUSH, L"&Xtra", OUTER | HIDDEN } }, 1, 0, 0, 'x', 1 },
    { "plain-hidden-first", { { 10, BUTTON, PUSH, L"&Xa", OUTER | HIDDEN }, { 11, BUTTON, PUSH, L"&Xb", OUTER } }, 1, 0, 0, 'x', 1 },
    { "plain-check", { { 10, BUTTON, CHECK, L"&Xtra", OUTER } }, 1, 0, 0, 'x', 1 },
};

static HWND top, page;
static int logging;

/* A plain window: the top one of the last cases, or a box of controls. */
static LRESULT CALLBACK box_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_COMMAND && HIWORD(w) == BN_CLICKED) {
        printf(" command=%d/%d@%d", LOWORD(w), HIWORD(w), h == top ? 0 : 1);
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

/* What a control got while a press was handled. */
static LRESULT CALLBACK sub(HWND h, UINT m, WPARAM w, LPARAM l) {
    WNDPROC old = (WNDPROC)GetPropW(h, L"old");
    const char *name = NULL;
    switch (m) {
    case WM_SETFOCUS: name = "setfocus"; break;
    case WM_KILLFOCUS: name = "killfocus"; break;
    case BM_CLICK: name = "click"; break;
    case BM_SETCHECK: name = "setcheck"; break;
    case BM_SETSTATE: name = "setstate"; break;
    case BM_SETSTYLE: name = "setstyle"; break;
    case WM_LBUTTONDOWN: name = "down"; break;
    case WM_LBUTTONUP: name = "up"; break;
    }
    if (name && logging) printf(" %d:%s", GetDlgCtrlID(h), name);
    return CallWindowProcW(old, h, m, w, l);
}

static INT_PTR CALLBACK dlg_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    (void)l;
    if (m == WM_COMMAND && (HIWORD(w) == BN_CLICKED)) {
        printf(" command=%d/%d@%d", LOWORD(w), HIWORD(w), h == top ? 0 : 1);
        return TRUE;
    }
    return FALSE;
}

static HWND dialog(HWND parent, DWORD style) {
    static DWORD buffer[64];
    DLGTEMPLATE *t = (DLGTEMPLATE *)buffer;
    ZeroMemory(buffer, sizeof buffer);
    t->style = style;
    t->cx = 250;
    t->cy = parent ? 100 : 160;
    return CreateDialogIndirectParamW(GetModuleHandleW(NULL), t, parent, dlg_proc, 0);
}

static HWND control(HWND parent, const Control *c, int x, int y) {
    HWND h = CreateWindowExW(0, c->cls, c->text, WS_CHILD | c->style | (c->flags & HIDDEN ? 0 : WS_VISIBLE) | (c->flags & DISABLED ? WS_DISABLED : 0),
                             x, y, 180, 20, parent, (HMENU)(INT_PTR)c->id, GetModuleHandleW(NULL), NULL);
    if (!h) printf(" no control %d", c->id);
    else SetPropW(h, L"old", (HANDLE)SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)sub));
    return h;
}

static int id_of(HWND h) { return h ? GetDlgCtrlID(h) : 0; }

static int sent_input, answers;

static void pump(void) {
    MSG msg;
    int n = 0;
    while (n++ < 200 && MsgWaitForMultipleObjects(0, NULL, FALSE, 50, QS_ALLINPUT) != WAIT_TIMEOUT && PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
        if (sent_input) {
            if (msg.message == WM_SYSCHAR) answers++;
            if (IsDialogMessageW(top, &msg)) continue;
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

static HWND find(int id) {
    HWND h = GetDlgItem(top, id);
    return h ? h : GetDlgItem(page, id);
}

static void alt_key(WORD key) {
    INPUT in[4];
    int i;
    ZeroMemory(in, sizeof in);
    in[0].ki.wVk = VK_MENU;
    in[1].ki.wVk = key;
    in[2].ki.wVk = key, in[2].ki.dwFlags = KEYEVENTF_KEYUP;
    in[3].ki.wVk = VK_MENU, in[3].ki.dwFlags = KEYEVENTF_KEYUP;
    for (i = 0; i < 4; i++) in[i].type = INPUT_KEYBOARD;
    if (SendInput(4, in, sizeof in[0]) != 4) printf(" SendInput-failed=%lu", GetLastError());
}

static void run(const Case *c, int real) {
    static const Control back = { 3, BUTTON, PUSH, L"< &Back", 0 };
    static const Control install = { 1, BUTTON, BS_DEFPUSHBUTTON | WS_TABSTOP, L"&Install", 0 };
    static const Control cancel = { 2, BUTTON, PUSH, L"Cancel", 0 };
    DWORD page_style = WS_CHILD | (c->page_flags & HIDDEN ? 0 : WS_VISIBLE);
    int i, press;
    int key = c->key ? c->key : 'i';
    if (c->page_style == 0) page_style |= DS_CONTROL;
    if (c->plain)
        top = CreateWindowExW(0, L"Box", L"", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 10, 10, 600, 400, NULL, NULL, GetModuleHandleW(NULL), NULL);
    else
        top = dialog(NULL, WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE);
    for (i = 0; i < 4 && c->extra[i].cls; i++)
        if (c->extra[i].flags & OUTER) control(top, &c->extra[i], 10, 150 + 25 * i);
    control(top, &back, 10, 250);
    control(top, &install, 200, 250);
    control(top, &cancel, 390, 250);
    if (c->plain)
        page = NULL;
    else if (c->page_style >= 3)
        page = CreateWindowExW(c->page_style == 4 ? WS_EX_CONTROLPARENT : 0, L"Box", L"", page_style, 0, 0, 500, 140, top, NULL, GetModuleHandleW(NULL), NULL);
    else
        page = dialog(top, page_style);
    if (c->page_style == 2) SetWindowLongW(page, GWL_EXSTYLE, GetWindowLongW(page, GWL_EXSTYLE) | WS_EX_CONTROLPARENT);
    for (i = 0; page && i < 4 && c->extra[i].cls; i++)
        if (!(c->extra[i].flags & OUTER)) control(page, &c->extra[i], 10, 10 + 25 * i);
    if (c->page_flags & DISABLED) EnableWindow(page, FALSE);
    SetForegroundWindow(top);
    sent_input = 0;
    pump();
    SetFocus(find(c->focus));
    pump();
    printf("case %s %s focus=%d active=%d\n", c->name, real ? "sent" : "made", id_of(GetFocus()), GetActiveWindow() == top && GetForegroundWindow() == top);
    for (press = 1; press <= 2; press++) {
        MSG msg;
        BOOL taken;
        HWND focus = GetFocus();
        ZeroMemory(&msg, sizeof msg);
        msg.hwnd = focus ? focus : top;
        msg.message = WM_SYSCHAR;
        msg.wParam = (WPARAM)key;
        msg.lParam = 0x20000001 | (MapVirtualKeyW((UINT)(key - 'a' + 'A'), MAPVK_VK_TO_VSC) << 16);
        printf(" press%d", press);
        logging = 1;
        if (real) {
            sent_input = 1;
            answers = 0;
            alt_key((WORD)(key - 'a' + 'A'));
            pump();
            sent_input = 0;
            taken = answers;
        } else {
            taken = IsDialogMessageW(top, &msg);
            pump();
        }
        logging = 0;
        printf(" focus=%d taken=%d", id_of(GetFocus()), taken != 0);
        for (i = 10; i <= 12; i++) {
            HWND h = find(i);
            if (h && SendMessageW(h, BM_GETCHECK, 0, 0)) printf(" checked=%d", i);
        }
        printf("\n");
    }
    DestroyWindow(top);
    pump();
}

int main(void) {
    int i;
    WNDCLASSW box;
    ZeroMemory(&box, sizeof box);
    box.lpfnWndProc = box_proc;
    box.hInstance = GetModuleHandleW(NULL);
    box.lpszClassName = L"Box";
    RegisterClassW(&box);
    setvbuf(stdout, NULL, _IONBF, 0);
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        run(&cases[i], 0);
        run(&cases[i], 1);
    }
    return 0;
}
