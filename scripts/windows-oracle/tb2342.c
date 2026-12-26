/* tb2342: when a toolbar's style gets TBSTYLE_TRANSPARENT (#2342).
 *
 * A class made over ToolbarWindow32 logs what creation does to the style:
 *
 *  - "create": for each creation style, the style GetWindowLong gives
 *    before and after WM_NCCREATE, after WM_CREATE, and what GetWindowLong
 *    and TB_GETSTYLE answer once the window is made; any WM_STYLECHANGING
 *    or WM_STYLECHANGED on the way;
 *  - "set": toolbars whose style is then set by TB_SETSTYLE and by
 *    SetWindowLong(GWL_STYLE), giving and taking TBSTYLE_FLAT and
 *    TBSTYLE_TRANSPARENT, with the style after each, and after
 *    TB_ADDBUTTONS and TB_AUTOSIZE;
 *  - "erase": whether a repaint asks the parent for its background
 *    (WM_ERASEBKGND and WM_PRINTCLIENT on the toolbar's DC);
 *  - "show": TB_GETSTYLE after ShowWindow, WM_SETREDRAW and a
 *    TB_SETSTYLE without the high word.
 *
 * Built with ctl2222v6.rc's manifest too, for version 6.
 *
 * Build: cl /nologo /W3 /MT tb2342.c user32.lib gdi32.lib comctl32.lib
 */
#include <windows.h>
#include <commctrl.h>
#include <shlwapi.h>
#include <stdio.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "comctl32.lib")

static WNDPROC toolbar;
static HWND parent;
static int logging;
static int erases, prints;

static unsigned long style_of(HWND w)
{
    return (unsigned long)GetWindowLongA(w, GWL_STYLE);
}

static LRESULT CALLBACK over(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    LRESULT r;
    unsigned long before;
    if (!logging)
        return CallWindowProcA(toolbar, w, msg, wp, lp);
    switch (msg) {
    case WM_NCCREATE:
    case WM_CREATE:
        before = style_of(w);
        r = CallWindowProcA(toolbar, w, msg, wp, lp);
        printf("    %s %08lx -> %08lx\n", msg == WM_CREATE ? "WM_CREATE" : "WM_NCCREATE", before, style_of(w));
        return r;
    case WM_STYLECHANGING:
    case WM_STYLECHANGED:
        printf("    %s %d old %08lx new %08lx\n", msg == WM_STYLECHANGING ? "WM_STYLECHANGING" : "WM_STYLECHANGED", (int)wp,
               (unsigned long)((STYLESTRUCT *)lp)->styleOld, (unsigned long)((STYLESTRUCT *)lp)->styleNew);
        break;
    }
    return CallWindowProcA(toolbar, w, msg, wp, lp);
}

static LRESULT CALLBACK parent_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp)
{
    if (msg == WM_ERASEBKGND)
        erases++;
    if (msg == WM_PRINTCLIENT)
        prints++;
    return DefWindowProcA(w, msg, wp, lp);
}

static HWND make(DWORD style)
{
    return CreateWindowExA(0, "tb2342", "", WS_CHILD | style, 0, 0, 200, 30, parent, (HMENU)300, GetModuleHandleA(NULL), NULL);
}

static void state(const char *what, HWND w)
{
    printf("  %s: style %08lx TB_GETSTYLE %08lx\n", what, style_of(w), (unsigned long)SendMessageA(w, TB_GETSTYLE, 0, 0));
}

static void create(DWORD style)
{
    HWND w;
    printf("  create %08lx\n", (unsigned long)(WS_CHILD | style));
    logging = 1;
    w = make(style);
    logging = 0;
    state("created", w);
    DestroyWindow(w);
}

/* TB_SETSTYLE (`message`) or SetWindowLong with the style's low word. */
static void set(HWND w, int message, DWORD low)
{
    DWORD style = (style_of(w) & 0xffff0000) | low;
    char what[64];
    logging = 1;
    if (message)
        SendMessageA(w, TB_SETSTYLE, 0, style);
    else
        SetWindowLongA(w, GWL_STYLE, style);
    logging = 0;
    sprintf(what, "%s %04lx", message ? "TB_SETSTYLE" : "SetWindowLong", (unsigned long)low);
    state(what, w);
}

static void sets(DWORD style, int message)
{
    static const DWORD low[] = {
        0x0801, 0x0001, 0x8001, 0x0001, 0x8801, 0x0801, 0x1801, 0x0800, 0x0000, 0x0804, 0x0802, 0x0803, 0x0801,
    };
    TBBUTTON b;
    int i;
    HWND w;
    printf("  from %08lx\n", (unsigned long)(WS_CHILD | style));
    w = make(style);
    state("made", w);
    for (i = 0; i < (int)(sizeof low / sizeof low[0]); i++)
        set(w, message, low[i]);
    ZeroMemory(&b, sizeof b);
    b.iBitmap = I_IMAGENONE;
    b.idCommand = 10;
    b.fsState = TBSTATE_ENABLED;
    SendMessageA(w, TB_BUTTONSTRUCTSIZE, sizeof b, 0);
    SendMessageA(w, TB_ADDBUTTONSA, 1, (LPARAM)&b);
    state("a button added", w);
    SendMessageA(w, TB_AUTOSIZE, 0, 0);
    state("TB_AUTOSIZE", w);
    DestroyWindow(w);
}

static void erase(DWORD style, int cleared)
{
    MSG msg;
    HWND w = make(WS_VISIBLE | style);
    if (cleared)
        SendMessageA(w, TB_SETSTYLE, 0, style_of(w) & ~TBSTYLE_TRANSPARENT);
    UpdateWindow(parent);
    while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE))
        DispatchMessageA(&msg);
    UpdateWindow(w);
    erases = prints = 0;
    RedrawWindow(w, NULL, NULL, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
    printf("  %04lx%s: style %08lx parent WM_ERASEBKGND %s WM_PRINTCLIENT %s\n", (unsigned long)style, cleared ? " cleared" : "", style_of(w),
           erases ? "yes" : "no", prints ? "yes" : "no");
    DestroyWindow(w);
}

/* TB_SETSTYLE without the high word, and what TB_GETSTYLE says of a
 * toolbar shown and hidden after it was made. */
static void shows(void)
{
    HWND w = make(TBSTYLE_FLAT | CCS_TOP);
    state("made", w);
    ShowWindow(w, SW_SHOW);
    state("SW_SHOW", w);
    SendMessageA(w, TB_SETSTYLE, 0, 0x0801);
    state("TB_SETSTYLE 00000801", w);
    ShowWindow(w, SW_HIDE);
    state("SW_HIDE", w);
    ShowWindow(w, SW_SHOW);
    state("SW_SHOW", w);
    SetWindowLongA(w, GWL_STYLE, style_of(w));
    state("SetWindowLong of its own style", w);
    SendMessageA(w, WM_SETREDRAW, 0, 0);
    state("WM_SETREDRAW 0", w);
    SendMessageA(w, WM_SETREDRAW, 1, 0);
    state("WM_SETREDRAW 1", w);
    DestroyWindow(w);
}

/* The common controls' version, and whether a toolbar has a theme. */
static void version(void)
{
    typedef HRESULT(CALLBACK * get_version)(DLLVERSIONINFO *);
    typedef HANDLE(WINAPI * window_theme)(HWND);
    DLLVERSIONINFO v;
    get_version f = (get_version)(void *)GetProcAddress(GetModuleHandleA("comctl32.dll"), "DllGetVersion");
    window_theme t = (window_theme)(void *)GetProcAddress(LoadLibraryA("uxtheme.dll"), "GetWindowTheme");
    HWND w = make(TBSTYLE_FLAT);
    ZeroMemory(&v, sizeof v);
    v.cbSize = sizeof v;
    if (f)
        f(&v);
    printf("comctl32 %lu.%lu, a theme %s\n", v.dwMajorVersion, v.dwMinorVersion, t && t(w) ? "yes" : "no");
    DestroyWindow(w);
}

int main(void)
{
    static const DWORD styles[] = {
        0,
        TBSTYLE_FLAT,
        TBSTYLE_LIST,
        TBSTYLE_FLAT | TBSTYLE_LIST,
        TBSTYLE_TRANSPARENT,
        TBSTYLE_CUSTOMERASE,
        TBSTYLE_FLAT | TBSTYLE_CUSTOMERASE,
        TBSTYLE_FLAT | TBSTYLE_TOOLTIPS,
        CCS_TOP,
        CCS_NOMOVEY,
        CCS_BOTTOM,
        TBSTYLE_FLAT | CCS_TOP,
        TBSTYLE_FLAT | CCS_NOMOVEY,
        TBSTYLE_FLAT | CCS_BOTTOM,
        TBSTYLE_FLAT | CCS_NORESIZE,
        TBSTYLE_FLAT | CCS_NOPARENTALIGN,
        TBSTYLE_FLAT | CCS_NODIVIDER,
        TBSTYLE_FLAT | CCS_NORESIZE | CCS_NOPARENTALIGN | CCS_NODIVIDER,
        CCS_VERT,
        CCS_LEFT,
        CCS_RIGHT,
        TBSTYLE_FLAT | CCS_VERT,
        TBSTYLE_FLAT | CCS_LEFT,
        TBSTYLE_FLAT | CCS_NOMOVEX,
        TBSTYLE_FLAT | CCS_RIGHT,
        TBSTYLE_FLAT | WS_VISIBLE,
        TBSTYLE_FLAT | WS_VISIBLE | CCS_TOP | WS_BORDER,
    };
    WNDCLASSA wc;
    INITCOMMONCONTROLSEX icc;
    int i;
    setvbuf(stdout, NULL, _IONBF, 0);
    icc.dwSize = sizeof icc;
    icc.dwICC = ICC_BAR_CLASSES;
    InitCommonControlsEx(&icc);
    printf("tb2342 sizeof(void*)=%u\n", (unsigned)sizeof(void *));

    ZeroMemory(&wc, sizeof wc);
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "tb2342parent";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassA(&wc);
    if (!GetClassInfoA(NULL, TOOLBARCLASSNAMEA, &wc)) {
        printf("no toolbar class\n");
        return 1;
    }
    toolbar = wc.lpfnWndProc;
    wc.lpfnWndProc = over;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpszClassName = "tb2342";
    wc.style &= ~CS_GLOBALCLASS;
    RegisterClassA(&wc);
    parent = CreateWindowExA(0, "tb2342parent", "", WS_OVERLAPPEDWINDOW, 40, 40, 400, 300, NULL, NULL, wc.hInstance, NULL);
    ShowWindow(parent, SW_SHOW);

    version();
    printf("create\n");
    for (i = 0; i < (int)(sizeof styles / sizeof styles[0]); i++)
        create(styles[i]);
    printf("set\n");
    for (i = 0; i < 2; i++) {
        sets(CCS_TOP, i);
        sets(TBSTYLE_FLAT | CCS_TOP, i);
    }
    printf("erase\n");
    erase(CCS_TOP, 0);
    erase(TBSTYLE_FLAT | CCS_TOP, 0);
    erase(TBSTYLE_FLAT | CCS_TOP, 1);
    erase(TBSTYLE_TRANSPARENT | CCS_TOP, 0);
    printf("show\n");
    shows();
    DestroyWindow(parent);
    printf("done\n");
    return 0;
}
