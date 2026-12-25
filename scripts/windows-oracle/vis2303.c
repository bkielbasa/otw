/* vis2303: when a window's style has WS_VISIBLE (#2303).
 *
 * A window procedure prints, for the messages that have to do with
 * showing (WM_NCCREATE, WM_CREATE, WM_SIZE, WM_MOVE, WM_SHOWWINDOW,
 * WM_WINDOWPOSCHANGING, WM_WINDOWPOSCHANGED, WM_STYLECHANGING,
 * WM_STYLECHANGED, WM_SETREDRAW, WM_DESTROY, WM_NCDESTROY), the message's
 * arguments, the window's style as GetWindowLong(GWL_STYLE) gives it at
 * that moment and IsWindowVisible. Each section then prints what the call
 * returned and the same two once it is back:
 *
 *  - a child created with WS_VISIBLE in a shown parent and in a parent not
 *    shown yet, the parent then shown and hidden;
 *  - a child created without it: ShowWindow with every command that
 *    applies to a child, twice each where the second call is a no-op;
 *  - SetWindowPos with SWP_SHOWWINDOW, SWP_HIDEWINDOW and both;
 *  - WM_SETREDRAW FALSE and TRUE to a shown and to a hidden child, and
 *    ShowWindow after each;
 *  - SetWindowLong(GWL_STYLE) taking and giving the bit, and ShowWindow
 *    after each;
 *  - the same for a WS_POPUP window;
 *  - DestroyWindow of a shown child and of a shown parent with a child.
 *
 * `vis2303 controls` prints instead what WM_SETREDRAW does to the bit of
 * a window of each control class (`controls`); built with ctl2222v6.rc's
 * manifest too, for version 6 of the common controls.
 *
 * Build: cl /nologo /W3 /MT vis2303.c user32.lib comctl32.lib
 */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "comctl32.lib")

static HWND named[8];
static const char *names[8];
static int count;
static int quiet;

static const char *name_of(HWND w)
{
    int i;
    for (i = 0; i < count; i++)
        if (named[i] == w)
            return names[i];
    return "?";
}

static void name(HWND w, const char *n)
{
    int i;
    for (i = 0; i < count; i++)
        if (!strcmp(names[i], n)) {
            named[i] = w;
            return;
        }
    named[count] = w;
    names[count++] = n;
}

/* A destroyed window's handle may be the next one's. */
static void forget(const char *n)
{
    int i;
    for (i = 0; i < count; i++)
        if (!strcmp(names[i], n))
            named[i] = NULL;
}

/* The name a window being created is logged under. */
static const char *making;

static void line(HWND w, const char *text)
{
    const char *n = name_of(w);
    if (n[0] == '?' && making)
        n = making;
    printf("    %s %s style=%08lx visible=%d\n", n, text, (unsigned long)GetWindowLongA(w, GWL_STYLE), IsWindowVisible(w) ? 1 : 0);
}

static LRESULT CALLBACK proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    char text[160];
    if (quiet)
        return DefWindowProcA(w, msg, wp, lp);
    switch (msg) {
    case WM_NCCREATE:
        sprintf(text, "WM_NCCREATE cs=%08lx", (unsigned long)((CREATESTRUCTA *)lp)->style);
        line(w, text);
        break;
    case WM_CREATE:
        sprintf(text, "WM_CREATE cs=%08lx", (unsigned long)((CREATESTRUCTA *)lp)->style);
        line(w, text);
        break;
    case WM_SIZE:
        sprintf(text, "WM_SIZE %u", (unsigned)wp);
        line(w, text);
        break;
    case WM_MOVE:
        line(w, "WM_MOVE");
        break;
    case WM_SHOWWINDOW:
        sprintf(text, "WM_SHOWWINDOW %u %u", (unsigned)wp, (unsigned)lp);
        line(w, text);
        break;
    case WM_WINDOWPOSCHANGING:
        sprintf(text, "WM_WINDOWPOSCHANGING flags=%04x", ((WINDOWPOS *)lp)->flags);
        line(w, text);
        break;
    case WM_WINDOWPOSCHANGED:
        sprintf(text, "WM_WINDOWPOSCHANGED flags=%04x", ((WINDOWPOS *)lp)->flags);
        line(w, text);
        break;
    case WM_STYLECHANGING:
        sprintf(text, "WM_STYLECHANGING %d old=%08lx new=%08lx", (int)wp, (unsigned long)((STYLESTRUCT *)lp)->styleOld,
                (unsigned long)((STYLESTRUCT *)lp)->styleNew);
        line(w, text);
        break;
    case WM_STYLECHANGED:
        sprintf(text, "WM_STYLECHANGED %d old=%08lx new=%08lx", (int)wp, (unsigned long)((STYLESTRUCT *)lp)->styleOld,
                (unsigned long)((STYLESTRUCT *)lp)->styleNew);
        line(w, text);
        break;
    case WM_SETREDRAW:
        sprintf(text, "WM_SETREDRAW %u", (unsigned)wp);
        line(w, text);
        break;
    case WM_DESTROY:
        line(w, "WM_DESTROY");
        break;
    case WM_NCDESTROY:
        line(w, "WM_NCDESTROY");
        break;
    }
    return DefWindowProcA(w, msg, wp, lp);
}

static void pump(void)
{
    MSG msg;
    while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE))
        DispatchMessageA(&msg);
}

static void after(const char *what, HWND w, long result)
{
    pump();
    printf("  %s -> %ld: %s style=%08lx visible=%d\n", what, result, name_of(w), (unsigned long)GetWindowLongA(w, GWL_STYLE),
           IsWindowVisible(w) ? 1 : 0);
}

static HWND make(const char *n, DWORD style, HWND parent)
{
    HWND w;
    printf("  create %s %08lx\n", n, (unsigned long)style);
    forget(n);
    making = n;
    w = CreateWindowExA(0, "vis2303", n, style, 10, 10, 100, 60, parent, NULL, GetModuleHandleA(NULL), NULL);
    making = NULL;
    name(w, n);
    after("created", w, w != NULL);
    return w;
}

static void show(HWND w, int cmd, const char *what)
{
    char text[64];
    sprintf(text, "ShowWindow %s", what);
    after(text, w, ShowWindow(w, cmd));
}

static void pos(HWND w, UINT flags, const char *what)
{
    char text[64];
    sprintf(text, "SetWindowPos %s", what);
    after(text, w, SetWindowPos(w, NULL, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | flags));
}

static void redraw(HWND w, int on)
{
    after(on ? "WM_SETREDRAW 1" : "WM_SETREDRAW 0", w, (long)SendMessageA(w, WM_SETREDRAW, on, 0));
}

static void restyle(HWND w, int visible)
{
    LONG style = GetWindowLongA(w, GWL_STYLE);
    LONG to = visible ? (style | WS_VISIBLE) : (style & ~WS_VISIBLE);
    LONG old;
    SetLastError(0);
    old = SetWindowLongA(w, GWL_STYLE, to);
    printf("  SetWindowLong %08lx -> %08lx\n", (unsigned long)to, (unsigned long)old);
    after(visible ? "styled visible" : "styled hidden", w, 0);
}

/* The calls every kind of window goes through, from hidden. */
static void rounds(HWND w)
{
    printf(" show\n");
    show(w, SW_SHOW, "SW_SHOW");
    show(w, SW_SHOW, "SW_SHOW");
    show(w, SW_HIDE, "SW_HIDE");
    show(w, SW_HIDE, "SW_HIDE");
    show(w, SW_SHOWNA, "SW_SHOWNA");
    show(w, SW_SHOWNA, "SW_SHOWNA");
    show(w, SW_HIDE, "SW_HIDE");
    show(w, SW_SHOWNORMAL, "SW_SHOWNORMAL");
    show(w, SW_SHOWNORMAL, "SW_SHOWNORMAL");
    show(w, SW_HIDE, "SW_HIDE");
    show(w, SW_SHOWNOACTIVATE, "SW_SHOWNOACTIVATE");
    show(w, SW_HIDE, "SW_HIDE");
    printf(" setwindowpos\n");
    pos(w, SWP_SHOWWINDOW, "SWP_SHOWWINDOW");
    pos(w, SWP_SHOWWINDOW, "SWP_SHOWWINDOW");
    pos(w, SWP_HIDEWINDOW, "SWP_HIDEWINDOW");
    pos(w, SWP_HIDEWINDOW, "SWP_HIDEWINDOW");
    pos(w, SWP_SHOWWINDOW | SWP_HIDEWINDOW, "SWP_SHOWWINDOW|SWP_HIDEWINDOW");
    pos(w, SWP_SHOWWINDOW, "SWP_SHOWWINDOW");
    pos(w, SWP_SHOWWINDOW | SWP_HIDEWINDOW, "SWP_SHOWWINDOW|SWP_HIDEWINDOW");
    pos(w, SWP_HIDEWINDOW, "SWP_HIDEWINDOW");
    printf(" setredraw hidden\n");
    redraw(w, 0);
    redraw(w, 1);
    show(w, SW_SHOW, "SW_SHOW");
    show(w, SW_HIDE, "SW_HIDE");
    printf(" setredraw shown\n");
    show(w, SW_SHOW, "SW_SHOW");
    redraw(w, 1);
    redraw(w, 0);
    redraw(w, 0);
    show(w, SW_SHOW, "SW_SHOW");
    redraw(w, 0);
    show(w, SW_HIDE, "SW_HIDE");
    redraw(w, 1);
    show(w, SW_HIDE, "SW_HIDE");
    printf(" setwindowlong\n");
    restyle(w, 1);
    restyle(w, 1);
    show(w, SW_SHOW, "SW_SHOW");
    restyle(w, 0);
    restyle(w, 0);
    show(w, SW_HIDE, "SW_HIDE");
    restyle(w, 1);
    show(w, SW_HIDE, "SW_HIDE");
    restyle(w, 1);
    pos(w, SWP_HIDEWINDOW, "SWP_HIDEWINDOW");
}

static void bits(HWND w, const char *when)
{
    printf(" %s %d/%d", when, (GetWindowLongA(w, GWL_STYLE) & WS_VISIBLE) ? 1 : 0, IsWindowVisible(w) ? 1 : 0);
}

/* `vis2303 controls`: what WM_SETREDRAW does to the WS_VISIBLE bit of a
 * window of each control class (the bit / IsWindowVisible): made with
 * WS_VISIBLE, after WM_SETREDRAW FALSE, after TRUE, hidden by ShowWindow,
 * after TRUE again and after FALSE. */
static void controls(HWND parent)
{
    static const char *classes[] = {
        "vis2303", "#32770", "BUTTON", "STATIC", "EDIT", "LISTBOX", "COMBOBOX", "SCROLLBAR",
        "SysListView32", "SysTreeView32", "SysTabControl32", "ToolbarWindow32", "msctls_statusbar32",
        "SysHeader32", "ReBarWindow32", "msctls_progress32", "msctls_trackbar32", "msctls_updown32",
        "ComboBoxEx32", "SysAnimate32", "SysMonthCal32", "SysDateTimePick32", "SysIPAddress32", "SysPager",
        "SysLink", "msctls_hotkey32",
    };
    int i;
    INITCOMMONCONTROLSEX icc;
    icc.dwSize = sizeof icc;
    icc.dwICC = 0xffff;
    printf("InitCommonControlsEx -> %d\n", InitCommonControlsEx(&icc) ? 1 : 0);
    quiet = 1;
    for (i = 0; i < (int)(sizeof classes / sizeof classes[0]); i++) {
        HWND w = CreateWindowExA(0, classes[i], "", WS_CHILD | WS_VISIBLE, 10, 10, 100, 60, parent, NULL, GetModuleHandleA(NULL), NULL);
        printf("  %s:", classes[i]);
        if (!w) {
            printf(" not made\n");
            continue;
        }
        bits(w, "made");
        SendMessageA(w, WM_SETREDRAW, 0, 0);
        bits(w, "off");
        SendMessageA(w, WM_SETREDRAW, 1, 0);
        bits(w, "on");
        ShowWindow(w, SW_HIDE);
        bits(w, "hidden");
        SendMessageA(w, WM_SETREDRAW, 1, 0);
        bits(w, "on");
        SendMessageA(w, WM_SETREDRAW, 0, 0);
        bits(w, "off");
        printf("\n");
        DestroyWindow(w);
    }
}

int main(int argc, char **argv)
{
    WNDCLASSA wc;
    HWND shown, hidden, c, d, p;
    setvbuf(stdout, NULL, _IONBF, 0);
    ZeroMemory(&wc, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "vis2303";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassA(&wc);
    printf("vis2303 sizeof(void*)=%u\n", (unsigned)sizeof(void *));

    quiet = 1;
    shown = CreateWindowExA(0, "vis2303", "shown", WS_OVERLAPPEDWINDOW, 40, 40, 300, 200, NULL, NULL, wc.hInstance, NULL);
    hidden = CreateWindowExA(0, "vis2303", "hidden", WS_OVERLAPPEDWINDOW, 400, 40, 300, 200, NULL, NULL, wc.hInstance, NULL);
    name(shown, "shown");
    name(hidden, "hidden");
    ShowWindow(shown, SW_SHOW);
    pump();
    quiet = 0;

    if (argc > 1 && !strcmp(argv[1], "controls")) {
        controls(shown);
        DestroyWindow(hidden);
        DestroyWindow(shown);
        printf("done\n");
        return 0;
    }

    printf("child made visible in a shown parent\n");
    c = make("c", WS_CHILD | WS_VISIBLE, shown);
    printf(" destroyed\n");
    after("DestroyWindow", c, DestroyWindow(c));

    printf("child made visible in a hidden parent\n");
    c = make("c", WS_CHILD | WS_VISIBLE, hidden);
    d = make("d", WS_CHILD, hidden);
    quiet = 1;
    ShowWindow(hidden, SW_SHOWNA);
    quiet = 0;
    after("parent shown", c, 0);
    after("parent shown", d, 0);
    show(d, SW_SHOW, "SW_SHOW");
    quiet = 1;
    ShowWindow(hidden, SW_HIDE);
    quiet = 0;
    after("parent hidden", c, 0);
    show(c, SW_HIDE, "SW_HIDE");
    show(c, SW_SHOW, "SW_SHOW");
    show(c, SW_SHOW, "SW_SHOW");
    pos(d, SWP_HIDEWINDOW, "SWP_HIDEWINDOW");
    pos(d, SWP_SHOWWINDOW, "SWP_SHOWWINDOW");
    redraw(d, 0);
    redraw(d, 1);
    printf(" parent destroyed\n");
    after("DestroyWindow", hidden, DestroyWindow(hidden));
    forget("c");
    forget("d");
    forget("hidden");

    printf("child made hidden in a shown parent\n");
    c = make("c", WS_CHILD, shown);
    rounds(c);
    DestroyWindow(c);

    printf("popup made visible\n");
    p = make("p", WS_POPUP | WS_VISIBLE, NULL);
    printf(" destroyed\n");
    after("DestroyWindow", p, DestroyWindow(p));

    printf("popup made hidden\n");
    p = make("p", WS_POPUP, NULL);
    rounds(p);
    DestroyWindow(p);

    printf("overlapped made visible\n");
    p = make("p", WS_OVERLAPPEDWINDOW | WS_VISIBLE, NULL);
    DestroyWindow(p);

    quiet = 1;
    DestroyWindow(shown);
    printf("done\n");
    return 0;
}
