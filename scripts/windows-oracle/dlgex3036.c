/* Which extended styles a dialog made from a template has (#3036): wxWidgets
 * asks IsDialogMessageW only for a window that has WS_EX_CONTROLPARENT, and
 * its own dialog templates do not ask for it. */
#include <windows.h>
#include <stdio.h>

static DWORD at_init;

static INT_PTR CALLBACK proc(HWND dlg, UINT msg, WPARAM wp, LPARAM lp)
{
    (void)wp;
    (void)lp;
    if (msg == WM_INITDIALOG) {
        at_init = (DWORD)GetWindowLongW(dlg, GWL_EXSTYLE);
        return TRUE;
    }
    return FALSE;
}

/* A template: DLGTEMPLATE or DLGTEMPLATEEX, no menu, class or title, with
 * `items` push buttons. */
static void build(WORD *w, int extended, DWORD style, DWORD ex, int items)
{
    int i, n = 0;
#define D(v) do { DWORD d = (v); w[n++] = LOWORD(d); w[n++] = HIWORD(d); } while (0)
    if (extended) {
        w[n++] = 1;
        w[n++] = 0xffff;
        D(0);
        D(ex);
        D(style);
    } else {
        D(style);
        D(ex);
    }
    w[n++] = (WORD)items;
    w[n++] = 10; w[n++] = 10; w[n++] = 200; w[n++] = 80;
    w[n++] = 0; w[n++] = 0; w[n++] = 0;
    for (i = 0; i < items; i++) {
        if (n & 1) w[n++] = 0;
        if (extended) {
            D(0);
            D(0);
            D(WS_CHILD | WS_VISIBLE | WS_TABSTOP);
        } else {
            D(WS_CHILD | WS_VISIBLE | WS_TABSTOP);
            D(0);
        }
        w[n++] = 5; w[n++] = (WORD)(5 + 20 * i); w[n++] = 50; w[n++] = 14;
        w[n++] = (WORD)(100 + i);
        if (extended) w[n++] = 0;
        w[n++] = 0xffff; w[n++] = 0x0080;
        w[n++] = 'b'; w[n++] = 0;
        w[n++] = 0;
    }
#undef D
}

static HWND button(HWND parent, int id)
{
    return CreateWindowExW(0, L"BUTTON", L"b", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 5, 40 + 25 * (id - 200), 60, 20,
                           parent, (HMENU)(INT_PTR)id, GetModuleHandleW(NULL), NULL);
}

/* Tab from the first button, as a program's loop would give it: the id
 * with the focus after. */
static int tab(HWND dlg, HWND first)
{
    MSG msg;
    SetFocus(first);
    ZeroMemory(&msg, sizeof msg);
    msg.hwnd = first;
    msg.message = WM_KEYDOWN;
    msg.wParam = VK_TAB;
    msg.lParam = 0x000f0001;
    IsDialogMessageW(dlg, &msg);
    return GetFocus() ? GetDlgCtrlID(GetFocus()) : -1;
}

static DWORD exstyle(HWND w)
{
    return (DWORD)GetWindowLongW(w, GWL_EXSTYLE);
}

static void run(const char *name, HWND dlg)
{
    HWND one, two;
    DWORD made, child, shown, cleared, again;
    int with, without;
    if (!dlg) {
        printf("case %s failed error=%lu\n", name, GetLastError());
        return;
    }
    made = exstyle(dlg);
    one = button(dlg, 200);
    two = button(dlg, 201);
    child = exstyle(dlg);
    ShowWindow(dlg, SW_SHOW);
    shown = exstyle(dlg);
    with = tab(dlg, one);
    SetWindowLongW(dlg, GWL_EXSTYLE, (LONG)(shown & ~WS_EX_CONTROLPARENT));
    cleared = exstyle(dlg);
    without = tab(dlg, one);
    button(dlg, 202);
    again = exstyle(dlg);
    printf("case %s style=%08lx init=%08lx made=%08lx child=%08lx shown=%08lx cleared=%08lx again=%08lx tab=%d tab-cleared=%d\n",
           name, (DWORD)GetWindowLongW(dlg, GWL_STYLE), at_init, made, child, shown, cleared, again, with, without);
    (void)two;
    DestroyWindow(dlg);
}

static void template_case(const char *name, int extended, DWORD style, DWORD ex, int items, HWND parent)
{
    static DWORD buffer[256];
    WORD *w = (WORD *)buffer;
    ZeroMemory(buffer, sizeof buffer);
    build(w, extended, style, ex, items);
    at_init = 0xffffffff;
    run(name, CreateDialogIndirectParamW(GetModuleHandleW(NULL), (LPCDLGTEMPLATEW)buffer, parent, proc, 0));
}

int main(void)
{
    HWND owner = CreateWindowExW(0, L"STATIC", L"owner", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 400, 300, NULL, NULL,
                                 GetModuleHandleW(NULL), NULL);
    DWORD frame = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN | DS_MODALFRAME;
    template_case("wx", 0, frame, 0, 0, owner);
    template_case("wx-unowned", 0, frame, 0, 0, NULL);
    template_case("wx-items", 0, frame, 0, 2, owner);
    template_case("wxex", 1, frame, 0, 0, owner);
    template_case("caption", 0, WS_POPUP | WS_CAPTION, 0, 0, owner);
    template_case("popup", 0, WS_POPUP, 0, 0, owner);
    template_case("overlapped", 0, WS_OVERLAPPEDWINDOW, 0, 0, NULL);
    template_case("toolwindow", 0, frame, WS_EX_TOOLWINDOW, 0, owner);
    template_case("child", 0, WS_CHILD, 0, 0, owner);
    template_case("child-caption", 0, WS_CHILD | WS_CAPTION, 0, 0, owner);
    template_case("child-control", 0, WS_CHILD | DS_CONTROL, 0, 0, owner);
    template_case("popup-control", 0, frame | DS_CONTROL, 0, 0, owner);
    at_init = 0xffffffff;
    run("window-32770", CreateWindowExW(0, L"#32770", L"", WS_POPUP | WS_CAPTION, 10, 10, 300, 200, owner, NULL,
                                        GetModuleHandleW(NULL), NULL));
    return 0;
}
