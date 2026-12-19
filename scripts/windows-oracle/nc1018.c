/* A window narrower or lower than its frame (#1018), a toolbar's divider
 * (#1027) and a TBSTYLE_LIST toolbar's button size before it has labels
 * (#1028).
 *
 * nc: child windows of eleven styles, 0 to 16 wide (50 high) and 0 to 40
 * high (100 wide): GetClientRect, where the client area starts in the
 * window, and what DefWindowProc's WM_NCCALCSIZE (wParam 0) makes of the
 * window's rectangle.
 *
 * divider: toolbars with and without CCS_NODIVIDER and TBSTYLE_FLAT, laid
 * out by the parent (TB_AUTOSIZE) and of a size given: the window, its
 * client area and where it starts, a button's TB_GETITEMRECT, WM_NCCALCSIZE
 * sent to it, and the screen's colours down its first rows.
 *
 * list: TBSTYLE_LIST toolbars' TB_GETBUTTONSIZE as made, after
 * TB_SETBITMAPSIZE of several sizes, fonts, paddings, button sizes and
 * styles, before any button has a label.
 *
 *   cl /nologo /W3 nc1018.c user32.lib gdi32.lib comctl32.lib
 *   cl /nologo /W3 /DNC_V6 /Fenc1018v6.exe nc1018.c user32.lib gdi32.lib comctl32.lib
 *
 * Without NC_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef NC_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static HWND top;

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    return DefWindowProcW(hwnd, msg, wp, lp);
}

/* ── nc ─────────────────────────────────────────────────────────────── */

static void nc_one(HWND w, int cx, int cy) {
    SetWindowPos(w, 0, 0, 0, cx, cy, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE);
    RECT wr, cr, calc;
    GetWindowRect(w, &wr);
    GetClientRect(w, &cr);
    POINT o = {0, 0};
    ClientToScreen(w, &o);
    calc.left = 0;
    calc.top = 0;
    calc.right = cx;
    calc.bottom = cy;
    DefWindowProcW(w, WM_NCCALCSIZE, 0, (LPARAM)&calc);
    printf("    %ld x %ld: client %ld x %ld at %ld,%ld; WM_NCCALCSIZE %ld %ld %ld %ld\n", wr.right - wr.left, wr.bottom - wr.top, cr.right, cr.bottom, o.x - wr.left, o.y - wr.top, calc.left, calc.top, calc.right, calc.bottom);
}

static void nc_case(const char *what, DWORD style, DWORD ex) {
    HWND w = CreateWindowExW(ex, L"Nc1018", L"x", WS_CHILD | WS_VISIBLE | style, 5, 5, 100, 50, top, 0, 0, 0);
    printf("  %s: style %08lx ex %08lx\n", what, (unsigned long)GetWindowLongW(w, GWL_STYLE), (unsigned long)GetWindowLongW(w, GWL_EXSTYLE));
    printf("   widths (50 high)\n");
    for (int cx = 0; cx <= 16; cx++)
        nc_one(w, cx, 50);
    printf("   heights (100 wide)\n");
    for (int cy = 0; cy <= 40; cy++)
        nc_one(w, 100, cy);
    printf("   both\n");
    for (int s = 0; s <= 8; s++)
        nc_one(w, s, s);
    DestroyWindow(w);
}

static void nc(void) {
    printf("nc (child windows of a WS_OVERLAPPEDWINDOW, class proc DefWindowProc)\n");
    nc_case("WS_EX_CLIENTEDGE", 0, WS_EX_CLIENTEDGE);
    nc_case("WS_EX_STATICEDGE", 0, WS_EX_STATICEDGE);
    nc_case("WS_BORDER", WS_BORDER, 0);
    nc_case("WS_BORDER | WS_EX_CLIENTEDGE", WS_BORDER, WS_EX_CLIENTEDGE);
    nc_case("WS_DLGFRAME", WS_DLGFRAME, 0);
    nc_case("WS_THICKFRAME", WS_THICKFRAME, 0);
    nc_case("WS_THICKFRAME | WS_EX_CLIENTEDGE", WS_THICKFRAME, WS_EX_CLIENTEDGE);
    nc_case("WS_CAPTION", WS_CAPTION, 0);
    nc_case("WS_CAPTION | WS_THICKFRAME", WS_CAPTION | WS_THICKFRAME, 0);
    nc_case("WS_CAPTION | WS_EX_CLIENTEDGE", WS_CAPTION, WS_EX_CLIENTEDGE);
    nc_case("WS_VSCROLL | WS_HSCROLL", WS_VSCROLL | WS_HSCROLL, 0);
    nc_case("WS_BORDER | WS_VSCROLL | WS_HSCROLL", WS_BORDER | WS_VSCROLL | WS_HSCROLL, 0);
    nc_case("WS_EX_CLIENTEDGE | WS_VSCROLL", WS_VSCROLL, WS_EX_CLIENTEDGE);
}

/* ── divider ────────────────────────────────────────────────────────── */

static void add_buttons(HWND tb, int std, int labels) {
    if (std) {
        TBADDBITMAP ab = {HINST_COMMCTRL, IDB_STD_SMALL_COLOR};
        SendMessageW(tb, TB_ADDBITMAP, 0, (LPARAM)&ab);
    }
    TBBUTTON buttons[3];
    memset(buttons, 0, sizeof buttons);
    static const WCHAR *const texts[] = {L"First", L"Second", L"Ab"};
    for (int i = 0; i < 3; i++) {
        buttons[i].iBitmap = std ? i : I_IMAGENONE;
        buttons[i].idCommand = 1 + i;
        buttons[i].fsState = TBSTATE_ENABLED;
        buttons[i].fsStyle = BTNS_BUTTON;
        buttons[i].iString = labels ? (INT_PTR)texts[i] : 0;
    }
    SendMessageW(tb, TB_ADDBUTTONSW, 3, (LPARAM)buttons);
}

static void colour_name(COLORREF c, char *out) {
    static const int indices[] = {COLOR_3DSHADOW, COLOR_3DHILIGHT, COLOR_3DFACE, COLOR_3DDKSHADOW, COLOR_3DLIGHT, COLOR_WINDOW};
    static const char *const names[] = {"shadow", "hilight", "face", "dkshadow", "light", "window"};
    for (int i = 0; i < 6; i++)
        if (GetSysColor(indices[i]) == c) {
            strcpy(out, names[i]);
            return;
        }
    sprintf(out, "%06lx", (unsigned long)c);
}

static void describe_toolbar(HWND tb) {
    RECT wr, cr, pr, item = {0}, calc = {0, 0, 300, 40};
    GetWindowRect(tb, &wr);
    GetClientRect(tb, &cr);
    POINT o = {0, 0};
    ClientToScreen(tb, &o);
    POINT p = {0, 0};
    ClientToScreen(top, &p);
    GetClientRect(top, &pr);
    SendMessageW(tb, TB_GETITEMRECT, 0, (LPARAM)&item);
    SendMessageW(tb, WM_NCCALCSIZE, 0, (LPARAM)&calc);
    DWORD size = (DWORD)SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0);
    printf("    window %ld,%ld..%ld,%ld client %ld x %ld at %ld,%ld; TB_GETBUTTONSIZE %u x %u; button 0 %ld,%ld..%ld,%ld; WM_NCCALCSIZE 0 0 300 40 -> %ld %ld %ld %ld\n",
           wr.left - p.x, wr.top - p.y, wr.right - p.x, wr.bottom - p.y, cr.right, cr.bottom, o.x - wr.left, o.y - wr.top,
           LOWORD(size), HIWORD(size), item.left, item.top, item.right, item.bottom, calc.left, calc.top, calc.right, calc.bottom);
    RECT small = {0, 0, 300, 1};
    SendMessageW(tb, WM_NCCALCSIZE, 0, (LPARAM)&small);
    printf("    WM_NCCALCSIZE 0 0 300 1 -> %ld %ld %ld %ld\n", small.left, small.top, small.right, small.bottom);
    /* The screen down the toolbar, right of its buttons. */
    SetForegroundWindow(top);
    RedrawWindow(top, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW);
    GdiFlush();
    Sleep(150);
    HDC screen = GetDC(0);
    printf("    rows at x %ld:", wr.right - 20 - p.x);
    for (int y = 0; y < 5 && wr.top + y < wr.bottom; y++) {
        char name[16];
        colour_name(GetPixel(screen, wr.right - 20, wr.top + y), name);
        printf(" %d %s", y, name);
    }
    printf("; last row %s", "");
    {
        char name[16];
        colour_name(GetPixel(screen, wr.right - 20, wr.bottom - 1), name);
        printf("%s", name);
    }
    printf("; left column at y %ld:", (wr.top + wr.bottom) / 2 - p.y);
    for (int x = 0; x < 3; x++) {
        char name[16];
        colour_name(GetPixel(screen, wr.left + x, (wr.top + wr.bottom) / 2), name);
        printf(" %d %s", x, name);
    }
    printf("\n");
    ReleaseDC(0, screen);
}

static void divider_case(const char *what, DWORD style, int sized, int std, int labels) {
    DWORD fixed = sized ? CCS_NOPARENTALIGN | CCS_NORESIZE : 0;
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | fixed | style, 10, 150, 300, 40, top, (HMENU)102, 0, 0);
    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    printf("  toolbar, %s: style %08lx\n", what, (unsigned long)GetWindowLongW(tb, GWL_STYLE));
    describe_toolbar(tb);
    add_buttons(tb, std, labels);
    SendMessageW(tb, TB_AUTOSIZE, 0, 0);
    printf("   with three buttons, TB_AUTOSIZE\n");
    describe_toolbar(tb);
    if (!sized) {
        SetWindowPos(tb, 0, 0, 0, 300, 60, SWP_NOZORDER | SWP_NOMOVE);
        printf("   SetWindowPos 300 x 60\n");
        describe_toolbar(tb);
    }
    SetWindowLongW(tb, GWL_STYLE, GetWindowLongW(tb, GWL_STYLE) ^ CCS_NODIVIDER);
    SetWindowPos(tb, 0, 0, 0, 0, 0, SWP_NOZORDER | SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
    printf("   CCS_NODIVIDER toggled (SWP_FRAMECHANGED)\n");
    describe_toolbar(tb);
    DestroyWindow(tb);
}

static void dividers(void) {
    printf("divider (toolbars, three buttons \"First\" \"Second\" \"Ab\" not BTNS_AUTOSIZE)\n");
    divider_case("0, standard images, labels", 0, 0, 1, 1);
    divider_case("CCS_NODIVIDER, standard images, labels", CCS_NODIVIDER, 0, 1, 1);
    divider_case("TBSTYLE_FLAT, standard images, labels", TBSTYLE_FLAT, 0, 1, 1);
    divider_case("TBSTYLE_FLAT | CCS_NODIVIDER, standard images, labels", TBSTYLE_FLAT | CCS_NODIVIDER, 0, 1, 1);
    divider_case("0, standard images", 0, 0, 1, 0);
    divider_case("CCS_NODIVIDER, standard images", CCS_NODIVIDER, 0, 1, 0);
    divider_case("TBSTYLE_FLAT, standard images", TBSTYLE_FLAT, 0, 1, 0);
    divider_case("TBSTYLE_LIST, standard images, labels", TBSTYLE_LIST, 0, 1, 1);
    divider_case("TBSTYLE_LIST | TBSTYLE_FLAT, standard images, labels", TBSTYLE_LIST | TBSTYLE_FLAT, 0, 1, 1);
    divider_case("WS_BORDER, standard images", WS_BORDER, 0, 1, 0);
    divider_case("CCS_NOPARENTALIGN | CCS_NORESIZE, 300 x 40, standard images", 0, 1, 1, 0);
    divider_case("CCS_NOPARENTALIGN | CCS_NORESIZE | TBSTYLE_FLAT, 300 x 40, standard images", TBSTYLE_FLAT, 1, 1, 0);
    divider_case("CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER, 300 x 40, standard images", CCS_NODIVIDER, 1, 1, 0);
    divider_case("CCS_BOTTOM, standard images", CCS_BOTTOM, 0, 1, 0);
}

/* ── list ───────────────────────────────────────────────────────────── */

static HWND list_toolbar(DWORD style) {
    HWND tb = CreateWindowExW(0, TOOLBARCLASSNAMEW, L"", WS_CHILD | WS_VISIBLE | CCS_NOPARENTALIGN | CCS_NORESIZE | CCS_NODIVIDER | style, 10, 150, 300, 60, top, (HMENU)102, 0, 0);
    SendMessageW(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    return tb;
}

static void size_of(HWND tb, const char *when) {
    DWORD size = (DWORD)SendMessageW(tb, TB_GETBUTTONSIZE, 0, 0);
    printf("    %s: TB_GETBUTTONSIZE %u x %u\n", when, LOWORD(size), HIWORD(size));
}

static void bitmap(HWND tb, int w, int h) {
    char when[64];
    SendMessageW(tb, TB_SETBITMAPSIZE, 0, MAKELONG(w, h));
    sprintf(when, "after TB_SETBITMAPSIZE %d x %d", w, h);
    size_of(tb, when);
}

static void lists(void) {
    printf("list (CCS_NODIVIDER | CCS_NOPARENTALIGN | CCS_NORESIZE, no labels)\n");
    static const int sizes[][2] = {{16, 16}, {0, 0}, {1, 1}, {8, 8}, {16, 15}, {24, 24}, {40, 20}, {100, 5}};
    for (int list = 0; list < 2; list++) {
        printf("  %s, TB_SETBITMAPSIZE one after another\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST");
        HWND tb = list_toolbar(list ? TBSTYLE_LIST : 0);
        size_of(tb, "made");
        for (int i = 0; i < 8; i++)
            bitmap(tb, sizes[i][0], sizes[i][1]);
        DestroyWindow(tb);
        for (int i = 0; i < 8; i++) {
            printf("  %s, TB_SETBITMAPSIZE %d x %d alone\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", sizes[i][0], sizes[i][1]);
            tb = list_toolbar(list ? TBSTYLE_LIST : 0);
            bitmap(tb, sizes[i][0], sizes[i][1]);
            DestroyWindow(tb);
        }
    }
    HFONT big = CreateFontW(-30, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, L"Arial");
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    HFONT fonts[] = {gui, big};
    const char *names[] = {"DEFAULT_GUI_FONT", "Arial -30"};
    for (int f = 0; f < 2; f++) {
        printf("  TBSTYLE_LIST, WM_SETFONT %s\n", names[f]);
        HWND tb = list_toolbar(TBSTYLE_LIST);
        SendMessageW(tb, WM_SETFONT, (WPARAM)fonts[f], 0);
        size_of(tb, "after WM_SETFONT");
        bitmap(tb, 16, 16);
        bitmap(tb, 20, 10);
        DestroyWindow(tb);
    }
    printf("  TBSTYLE_LIST, TB_SETPADDING 20 x 10\n");
    HWND tb = list_toolbar(TBSTYLE_LIST);
    SendMessageW(tb, TB_SETPADDING, 0, MAKELONG(20, 10));
    size_of(tb, "after TB_SETPADDING");
    bitmap(tb, 16, 16);
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, TB_SETBUTTONSIZE 50 x 30\n");
    tb = list_toolbar(TBSTYLE_LIST);
    SendMessageW(tb, TB_SETBUTTONSIZE, 0, MAKELONG(50, 30));
    size_of(tb, "after TB_SETBUTTONSIZE");
    bitmap(tb, 16, 16);
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, TB_SETBUTTONWIDTH 60..80\n");
    tb = list_toolbar(TBSTYLE_LIST);
    SendMessageW(tb, TB_SETBUTTONWIDTH, 0, MAKELONG(60, 80));
    size_of(tb, "after TB_SETBUTTONWIDTH");
    bitmap(tb, 16, 16);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST added by TB_SETSTYLE\n");
    tb = list_toolbar(0);
    size_of(tb, "made");
    SendMessageW(tb, TB_SETSTYLE, 0, SendMessageW(tb, TB_GETSTYLE, 0, 0) | TBSTYLE_LIST);
    size_of(tb, "after TB_SETSTYLE");
    bitmap(tb, 16, 16);
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST added by SetWindowLong\n");
    tb = list_toolbar(0);
    SetWindowLongW(tb, GWL_STYLE, GetWindowLongW(tb, GWL_STYLE) | TBSTYLE_LIST);
    size_of(tb, "after SetWindowLong");
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST taken off by TB_SETSTYLE\n");
    tb = list_toolbar(TBSTYLE_LIST);
    SendMessageW(tb, TB_SETSTYLE, 0, SendMessageW(tb, TB_GETSTYLE, 0, 0) & ~TBSTYLE_LIST);
    size_of(tb, "after TB_SETSTYLE");
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST | TBSTYLE_FLAT\n");
    tb = list_toolbar(TBSTYLE_LIST | TBSTYLE_FLAT);
    size_of(tb, "made");
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, TBSTYLE_EX_MIXEDBUTTONS\n");
    tb = list_toolbar(TBSTYLE_LIST);
    SendMessageW(tb, TB_SETEXTENDEDSTYLE, 0, TBSTYLE_EX_MIXEDBUTTONS);
    size_of(tb, "after TB_SETEXTENDEDSTYLE");
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, TB_SETMAXTEXTROWS 0\n");
    tb = list_toolbar(TBSTYLE_LIST);
    SendMessageW(tb, TB_SETMAXTEXTROWS, 0, 0);
    size_of(tb, "after TB_SETMAXTEXTROWS");
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, the standard images, then sizes\n");
    tb = list_toolbar(TBSTYLE_LIST);
    {
        TBADDBITMAP ab = {HINST_COMMCTRL, IDB_STD_SMALL_COLOR};
        SendMessageW(tb, TB_ADDBITMAP, 0, (LPARAM)&ab);
    }
    size_of(tb, "after TB_ADDBITMAP");
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, unlabelled buttons, then sizes\n");
    tb = list_toolbar(TBSTYLE_LIST);
    add_buttons(tb, 0, 0);
    size_of(tb, "after the buttons");
    bitmap(tb, 20, 10);
    {
        RECT r = {0};
        SendMessageW(tb, TB_GETITEMRECT, 1, (LPARAM)&r);
        printf("    button 1: %ld,%ld..%ld,%ld\n", r.left, r.top, r.right, r.bottom);
    }
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, sizes, then unlabelled buttons with images\n");
    tb = list_toolbar(TBSTYLE_LIST);
    bitmap(tb, 20, 10);
    add_buttons(tb, 1, 0);
    size_of(tb, "after the standard images and buttons");
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, TB_ADDSTRING (no buttons), then sizes\n");
    tb = list_toolbar(TBSTYLE_LIST);
    SendMessageW(tb, TB_ADDSTRINGW, 0, (LPARAM)L"First\0Second\0");
    size_of(tb, "after TB_ADDSTRING");
    bitmap(tb, 20, 10);
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, sizes, then labelled buttons, then sizes\n");
    tb = list_toolbar(TBSTYLE_LIST);
    bitmap(tb, 20, 10);
    add_buttons(tb, 0, 1);
    size_of(tb, "after the buttons");
    bitmap(tb, 16, 16);
    DestroyWindow(tb);
    DeleteObject(big);
}

/* ── round 2: scroll bars near their width, recalculations ─────────── */

static void nc_scroll_case(const char *what, DWORD style, DWORD ex) {
    HWND w = CreateWindowExW(ex, L"Nc1018", L"x", WS_CHILD | WS_VISIBLE | style, 5, 5, 100, 50, top, 0, 0, 0);
    printf("  %s: style %08lx ex %08lx\n", what, (unsigned long)GetWindowLongW(w, GWL_STYLE), (unsigned long)GetWindowLongW(w, GWL_EXSTYLE));
    static const int sides[] = {0, 1, 2, 3, 15, 16, 17, 18, 19, 20, 21, 22, 34, 35, 36, 37};
    for (int i = 0; i < 16; i++)
        for (int j = 0; j < 16; j++)
            nc_one(w, sides[i], sides[j]);
    DestroyWindow(w);
}

static void nc_scroll(void) {
    printf("nc scroll (sides 0..3, 15..22, 34..37)\n");
    nc_scroll_case("WS_VSCROLL", WS_VSCROLL, 0);
    nc_scroll_case("WS_HSCROLL", WS_HSCROLL, 0);
    nc_scroll_case("WS_VSCROLL | WS_HSCROLL", WS_VSCROLL | WS_HSCROLL, 0);
    nc_scroll_case("WS_EX_CLIENTEDGE | WS_VSCROLL | WS_HSCROLL", WS_VSCROLL | WS_HSCROLL, WS_EX_CLIENTEDGE);
    nc_scroll_case("WS_EX_LEFTSCROLLBAR | WS_VSCROLL", WS_VSCROLL, WS_EX_LEFTSCROLLBAR);
}

static void list_labels(HWND tb, int std) {
    add_buttons(tb, std, 1);
    size_of(tb, "after labelled buttons");
    RECT r = {0};
    SendMessageW(tb, TB_GETITEMRECT, 1, (LPARAM)&r);
    printf("    button 1: %ld,%ld..%ld,%ld\n", r.left, r.top, r.right, r.bottom);
}

static void lists_more(void) {
    printf("list, round 2\n");
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    static const int alone[][2] = {{20, 10}, {40, 20}, {8, 8}};
    for (int list = 0; list < 2; list++)
        for (int i = 0; i < 3; i++) {
            printf("  %s, TB_SETBITMAPSIZE %d x %d, WM_SETFONT, TB_SETMAXTEXTROWS 1, TB_SETBUTTONWIDTH 0..0\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", alone[i][0], alone[i][1]);
            HWND tb = list_toolbar(list ? TBSTYLE_LIST : 0);
            bitmap(tb, alone[i][0], alone[i][1]);
            SendMessageW(tb, WM_SETFONT, (WPARAM)gui, 0);
            size_of(tb, "after WM_SETFONT");
            SendMessageW(tb, TB_SETMAXTEXTROWS, 1, 0);
            size_of(tb, "after TB_SETMAXTEXTROWS 1");
            SendMessageW(tb, TB_SETBUTTONWIDTH, 0, 0);
            size_of(tb, "after TB_SETBUTTONWIDTH 0..0");
            bitmap(tb, 16, 16);
            SendMessageW(tb, WM_SETFONT, (WPARAM)gui, 0);
            size_of(tb, "after WM_SETFONT");
            list_labels(tb, 0);
            DestroyWindow(tb);
        }
    for (int list = 0; list < 2; list++)
        for (int std = 0; std < 2; std++) {
            printf("  %s, labelled buttons%s, then TB_SETBITMAPSIZE 20 x 10, 8 x 8, 16 x 16, WM_SETFONT\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", std ? " with the standard images" : "");
            HWND tb = list_toolbar(list ? TBSTYLE_LIST : 0);
            list_labels(tb, std);
            bitmap(tb, 20, 10);
            bitmap(tb, 8, 8);
            bitmap(tb, 16, 16);
            RECT r = {0};
            SendMessageW(tb, TB_GETITEMRECT, 1, (LPARAM)&r);
            printf("    button 1: %ld,%ld..%ld,%ld\n", r.left, r.top, r.right, r.bottom);
            SendMessageW(tb, WM_SETFONT, (WPARAM)gui, 0);
            size_of(tb, "after WM_SETFONT");
            DestroyWindow(tb);
        }
    printf("  TBSTYLE_LIST, unlabelled buttons with the standard images, then TB_SETBITMAPSIZE 20 x 10, WM_SETFONT\n");
    HWND tb = list_toolbar(TBSTYLE_LIST);
    add_buttons(tb, 1, 0);
    size_of(tb, "after the buttons");
    bitmap(tb, 20, 10);
    SendMessageW(tb, WM_SETFONT, (WPARAM)gui, 0);
    size_of(tb, "after WM_SETFONT");
    DestroyWindow(tb);
    printf("  TBSTYLE_LIST, TB_SETBITMAPSIZE 20 x 10, TB_ADDSTRING, WM_SETFONT\n");
    tb = list_toolbar(TBSTYLE_LIST);
    bitmap(tb, 20, 10);
    SendMessageW(tb, TB_ADDSTRINGW, 0, (LPARAM)L"First\0Second\0");
    size_of(tb, "after TB_ADDSTRING");
    SendMessageW(tb, WM_SETFONT, (WPARAM)gui, 0);
    size_of(tb, "after WM_SETFONT");
    DestroyWindow(tb);
}

/* ── round 3: TB_SETBUTTONSIZE and then a measuring message ────────── */

static void lists_sized(void) {
    printf("list, round 3 (TB_SETBUTTONSIZE, then a message that measures)\n");
    HFONT gui = (HFONT)GetStockObject(DEFAULT_GUI_FONT);
    static const int given[][2] = {{30, 28}, {50, 30}, {10, 10}};
    for (int list = 0; list < 2; list++)
        for (int i = 0; i < 3; i++)
            for (int m = 0; m < 3; m++) {
                static const char *const what[] = {"TB_SETMAXTEXTROWS 0", "WM_SETFONT", "TB_SETBUTTONWIDTH 0..0"};
                printf("  %s, TB_SETBUTTONSIZE %d x %d, %s\n", list ? "TBSTYLE_LIST" : "not TBSTYLE_LIST", given[i][0], given[i][1], what[m]);
                HWND tb = list_toolbar(list ? TBSTYLE_LIST : 0);
                SendMessageW(tb, TB_SETBUTTONSIZE, 0, MAKELONG(given[i][0], given[i][1]));
                size_of(tb, "after TB_SETBUTTONSIZE");
                if (m == 0)
                    SendMessageW(tb, TB_SETMAXTEXTROWS, 0, 0);
                else if (m == 1)
                    SendMessageW(tb, WM_SETFONT, (WPARAM)gui, 0);
                else
                    SendMessageW(tb, TB_SETBUTTONWIDTH, 0, 0);
                size_of(tb, "after it");
                DestroyWindow(tb);
            }
    printf("  TBSTYLE_LIST, #730's steps\n");
    HWND tb = list_toolbar(TBSTYLE_LIST);
    bitmap(tb, 16, 16);
    SendMessageW(tb, TB_SETBUTTONSIZE, 0, MAKELONG(30, 28));
    size_of(tb, "after TB_SETBUTTONSIZE 30 x 28");
    TBBUTTON b[2];
    memset(b, 0, sizeof b);
    b[0].iBitmap = 0; b[0].idCommand = 1; b[0].fsState = TBSTATE_ENABLED; b[0].fsStyle = BTNS_AUTOSIZE;
    b[1].iBitmap = 1; b[1].idCommand = 2; b[1].fsState = TBSTATE_ENABLED;
    SendMessageW(tb, TB_ADDBUTTONSW, 2, (LPARAM)b);
    size_of(tb, "after two buttons");
    SendMessageW(tb, TB_SETMAXTEXTROWS, 0, 0);
    size_of(tb, "after TB_SETMAXTEXTROWS 0");
    bitmap(tb, 16, 16);
    SendMessageW(tb, TB_SETIMAGELIST, 0, 0);
    size_of(tb, "after TB_SETIMAGELIST 0");
    b[0].iBitmap = 2; b[0].idCommand = 3; b[0].fsStyle = 0;
    SendMessageW(tb, TB_ADDBUTTONSW, 1, (LPARAM)b);
    size_of(tb, "after a button");
    RECT r = {0};
    SendMessageW(tb, TB_GETITEMRECT, 0, (LPARAM)&r);
    printf("    button 0: %ld,%ld..%ld,%ld\n", r.left, r.top, r.right, r.bottom);
    DestroyWindow(tb);
}

int main(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_BAR_CLASSES | ICC_COOL_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Nc1018";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Nc1018", L"Nc1018", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 100, 100, 420, 340, 0, 0, 0, 0);
    RECT r;
    GetClientRect(top, &r);
    OSVERSIONINFOW v = {sizeof v};
#pragma warning(suppress : 4996)
    GetVersionExW(&v);
    printf("nc1018: Windows %lu.%lu.%lu; comctl32 %s; a WS_OVERLAPPEDWINDOW 420 x 340, client %ld x %ld; SM_CXEDGE %d SM_CXBORDER %d SM_CXFRAME %d SM_CXDLGFRAME %d SM_CYCAPTION %d SM_CXVSCROLL %d SM_CYHSCROLL %d SM_CXPADDEDBORDER %d\n",
           v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber, GetProcAddress(GetModuleHandleW(L"comctl32.dll"), "TaskDialog") ? "6" : "5", r.right, r.bottom,
           GetSystemMetrics(SM_CXEDGE), GetSystemMetrics(SM_CXBORDER), GetSystemMetrics(SM_CXFRAME), GetSystemMetrics(SM_CXDLGFRAME), GetSystemMetrics(SM_CYCAPTION),
           GetSystemMetrics(SM_CXVSCROLL), GetSystemMetrics(SM_CYHSCROLL), GetSystemMetrics(SM_CXPADDEDBORDER));
    fflush(stdout);
    nc();
    fflush(stdout);
    dividers();
    fflush(stdout);
    lists();
    fflush(stdout);
    nc_scroll();
    fflush(stdout);
    lists_more();
    fflush(stdout);
    lists_sized();
    DestroyWindow(top);
    return 0;
}
