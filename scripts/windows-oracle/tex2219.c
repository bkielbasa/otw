/* A dialog's tab-page texture (EnableThemeDialogTexture, #2219).
 *
 *   cl /nologo /W3 /MT tex2219.c uxtheme.lib comctl32.lib user32.lib gdi32.lib
 *
 * Built x64 with a comctl32 6 manifest (default) and without one
 * (-DNOMANIFEST). Parts, one per argument:
 *
 *   answers   IsThemeActive, IsAppThemed; EnableThemeDialogTexture's
 *             answer and IsThemeDialogTextureEnabled's after each flag
 *             set on a dialog, on a plain window, on a static, on NULL
 *   ctlcolor  what DefDlgProc answers WM_CTLCOLORDLG / STATIC / BTN /
 *             EDIT / LISTBOX / MSGBOX / SCROLLBAR (the dialog procedure
 *             returns FALSE) with the texture off and on: the brush (a
 *             system or stock brush? its LOGBRUSH, a pattern's size), the
 *             DC's background mode and colours and its brush origin after
 *             the message, for a memory DC and for the control's own DC,
 *             and what the brush paints (a column of a memory bitmap)
 *   erase     WM_ERASEBKGND of the dialog with the texture off and on:
 *             its answer and the pixels it leaves in a memory DC
 *   pixels    the dialog on the screen and by PrintWindow, with the
 *             texture off and on, then with a tab control under its
 *             controls the size of its client area (Notepad++'s Find
 *             dialog): the colour beside the text of a static, a check
 *             box, a radio button, a push button's corner, inside a group
 *             box and of the free dialog
 *   sends     which WM_CTLCOLOR* message each control sends its dialog
 *             as it paints and as it is sent WM_PRINTCLIENT
 *   flags     for each flag value on a fresh dialog: IsThemeDialogTexture-
 *             Enabled, what WM_CTLCOLORSTATIC answers, the colour of
 *             WM_ERASEBKGND
 *   lazy      when WM_CTLCOLORSTATIC starts answering the texture: before
 *             and after an erase, WM_PRINTCLIENT, a resize, WM_CTLCOLORDLG,
 *             a show, a paint; after DISABLE and ENABLETAB again
 *
 * Prints one line per fact.
 */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <stdio.h>
#include <string.h>

#ifndef NOMANIFEST
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#define ID_STATIC 10
#define ID_CHECK 11
#define ID_GROUP 12
#define ID_RADIO 13
#define ID_PUSH 14
#define ID_EDIT 15

static WORD g_buf[1024];
static WORD *g_p;

static void put_str(const wchar_t *s) {
    while ((*g_p++ = *s++) != 0) {
    }
}

static void align4(void) {
    while (((ULONG_PTR)g_p) & 3) {
        *g_p++ = 0;
    }
}

static void item(DWORD style, short x, short y, short cx, short cy, WORD id, WORD cls, const wchar_t *text) {
    align4();
    DLGITEMTEMPLATE *it = (DLGITEMTEMPLATE *)g_p;
    it->style = style | WS_CHILD | WS_VISIBLE;
    it->dwExtendedStyle = 0;
    it->x = x;
    it->y = y;
    it->cx = cx;
    it->cy = cy;
    it->id = id;
    g_p = (WORD *)(it + 1);
    *g_p++ = 0xFFFF;
    *g_p++ = cls;
    put_str(text);
    *g_p++ = 0; /* no creation data */
}

static DLGTEMPLATE *make_template(void) {
    memset(g_buf, 0, sizeof g_buf);
    DLGTEMPLATE *t = (DLGTEMPLATE *)g_buf;
    t->style = WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_SETFONT | DS_MODALFRAME;
    t->dwExtendedStyle = 0;
    t->cdit = 6;
    t->x = 10;
    t->y = 10;
    t->cx = 240;
    t->cy = 120;
    g_p = (WORD *)(t + 1);
    *g_p++ = 0; /* menu */
    *g_p++ = 0; /* class */
    put_str(L"tex2219");
    *g_p++ = 8;
    put_str(L"MS Shell Dlg");
    item(SS_LEFT, 7, 20, 120, 10, ID_STATIC, 0x0082, L"Find what:");
    item(BS_AUTOCHECKBOX | WS_TABSTOP, 7, 34, 120, 10, ID_CHECK, 0x0080, L"Match case");
    item(BS_GROUPBOX, 7, 48, 150, 50, ID_GROUP, 0x0080, L"Group");
    item(BS_AUTORADIOBUTTON | WS_TABSTOP, 14, 62, 120, 10, ID_RADIO, 0x0080, L"Radio");
    item(BS_PUSHBUTTON | WS_TABSTOP, 170, 20, 60, 14, ID_PUSH, 0x0080, L"Push");
    item(ES_LEFT | WS_BORDER | WS_TABSTOP, 170, 40, 60, 12, ID_EDIT, 0x0081, L"edit");
    return t;
}

static int g_log;
static HWND make_dialog(void);
static const char *brush_name(HBRUSH b);

static INT_PTR CALLBACK dlg_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    (void)h;
    (void)wp;
    if (g_log && msg >= WM_CTLCOLORMSGBOX && msg <= WM_CTLCOLORSTATIC) {
        static const char *names[] = {"MSGBOX", "EDIT", "LISTBOX", "BTN", "DLG", "SCROLLBAR", "STATIC"};
        printf("  got WM_CTLCOLOR%s from id %d\n", names[msg - WM_CTLCOLORMSGBOX], lp ? GetDlgCtrlID((HWND)lp) : -1);
    }
    return msg == WM_INITDIALOG;
}

/* For each flag value set on a fresh dialog (and on one never set): what
 * DefDlgProc's WM_CTLCOLORSTATIC answers (a system brush or another), the
 * background mode it leaves and the colour WM_ERASEBKGND paints. */
static void flags(void) {
    static const DWORD values[] = {0xFFFF, 0, ETDT_DISABLE, ETDT_ENABLE, ETDT_USETABTEXTURE, ETDT_ENABLETAB, 8, 10, 3, 7, 0x16, 0x20};
    for (int i = 0; i < (int)(sizeof values / sizeof values[0]); i++) {
        HWND d = make_dialog();
        if (values[i] != 0xFFFF) EnableThemeDialogTexture(d, values[i]);
        HDC screen = GetDC(0);
        HDC m = CreateCompatibleDC(screen);
        HBITMAP bmp = CreateCompatibleBitmap(screen, 16, 16);
        HGDIOBJ old = SelectObject(m, bmp);
        SetBkMode(m, OPAQUE);
        LRESULT r = DefDlgProcW(d, WM_CTLCOLORSTATIC, (WPARAM)m, (LPARAM)GetDlgItem(d, ID_STATIC));
        int mode = GetBkMode(m);
        RECT rc = {0, 0, 16, 16};
        FillRect(m, &rc, (HBRUSH)GetStockObject(BLACK_BRUSH));
        SendMessageW(d, WM_ERASEBKGND, (WPARAM)m, 0);
        COLORREF c = GetPixel(m, 8, 8);
        char name[16];
        if (values[i] == 0xFFFF) strcpy(name, "never");
        else sprintf(name, "%lx", (unsigned long)values[i]);
        printf("flags %s enabled=%d static=%s mode=%d erase=%06lx\n", name, IsThemeDialogTextureEnabled(d), brush_name((HBRUSH)r), mode, (unsigned long)c);
        SelectObject(m, old);
        DeleteObject(bmp);
        DeleteDC(m);
        ReleaseDC(0, screen);
        DestroyWindow(d);
    }
}

/* When WM_CTLCOLORSTATIC starts answering the texture: a fresh dialog
 * (never shown) with ETDT_ENABLETAB, asked before and after each step. */
static void lazy_ask(HWND d, const char *step) {
    HDC m = CreateCompatibleDC(0);
    LRESULT r = DefDlgProcW(d, WM_CTLCOLORSTATIC, (WPARAM)m, (LPARAM)GetDlgItem(d, ID_STATIC));
    printf("lazy %s static=%s\n", step, brush_name((HBRUSH)r));
    DeleteDC(m);
}

static void lazy_paint(HWND d, UINT msg) {
    HDC screen = GetDC(0);
    HDC m = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, 16, 16);
    HGDIOBJ old = SelectObject(m, bmp);
    SendMessageW(d, msg, (WPARAM)m, msg == WM_PRINTCLIENT ? PRF_CLIENT | PRF_ERASEBKGND : 0);
    SelectObject(m, old);
    DeleteObject(bmp);
    DeleteDC(m);
    ReleaseDC(0, screen);
}

static void lazy(void) {
    HWND d = make_dialog();
    EnableThemeDialogTexture(d, ETDT_ENABLETAB);
    lazy_ask(d, "a-fresh");
    lazy_paint(d, WM_ERASEBKGND);
    lazy_ask(d, "a-after-erase");
    EnableThemeDialogTexture(d, ETDT_DISABLE);
    lazy_ask(d, "a-disabled");
    EnableThemeDialogTexture(d, ETDT_ENABLETAB);
    lazy_ask(d, "a-enabled-again");
    DestroyWindow(d);

    d = make_dialog();
    EnableThemeDialogTexture(d, ETDT_ENABLETAB);
    lazy_paint(d, WM_PRINTCLIENT);
    lazy_ask(d, "b-after-printclient");
    DestroyWindow(d);

    d = make_dialog();
    EnableThemeDialogTexture(d, ETDT_ENABLETAB);
    SetWindowPos(d, 0, 0, 0, 300, 200, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    lazy_ask(d, "c-after-resize");
    DestroyWindow(d);

    d = make_dialog();
    EnableThemeDialogTexture(d, ETDT_ENABLETAB);
    HDC screen = GetDC(0);
    HDC m = CreateCompatibleDC(screen);
    LRESULT r = DefDlgProcW(d, WM_CTLCOLORDLG, (WPARAM)m, (LPARAM)d);
    printf("lazy d-ctlcolordlg dlg=%s\n", brush_name((HBRUSH)r));
    DeleteDC(m);
    ReleaseDC(0, screen);
    lazy_ask(d, "d-after-ctlcolordlg");
    DestroyWindow(d);

    d = make_dialog();
    lazy_paint(d, WM_ERASEBKGND);
    EnableThemeDialogTexture(d, ETDT_ENABLETAB);
    lazy_ask(d, "e-erased-before-enable");
    DestroyWindow(d);

    d = make_dialog();
    EnableThemeDialogTexture(d, ETDT_ENABLETAB);
    ShowWindow(d, SW_SHOWNA);
    lazy_ask(d, "f-shown-no-pump");
    UpdateWindow(d);
    lazy_ask(d, "f-updated");
    DestroyWindow(d);
}

/* Which WM_CTLCOLOR* message each control sends its dialog as it paints
 * (and as it is sent WM_PRINTCLIENT). */
static void sends(void) {
    HWND d = make_dialog();
    ShowWindow(d, SW_SHOW);
    UpdateWindow(d);
    static const struct { int id; const char *name; } ids[] = {{ID_STATIC, "static"}, {ID_CHECK, "check"}, {ID_GROUP, "group"}, {ID_RADIO, "radio"}, {ID_PUSH, "push"}, {ID_EDIT, "edit"}};
    for (int on = 0; on < 2; on++) {
        EnableThemeDialogTexture(d, on ? ETDT_ENABLETAB : ETDT_DISABLE);
        for (int i = 0; i < 6; i++) {
            HWND c = GetDlgItem(d, ids[i].id);
            printf("paint %s %s\n", ids[i].name, on ? "ENABLETAB" : "DISABLE");
            g_log = 1;
            RedrawWindow(c, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_UPDATENOW);
            g_log = 0;
            HDC m = CreateCompatibleDC(0);
            HBITMAP bmp = CreateCompatibleBitmap(GetDC(0), 200, 60);
            HGDIOBJ old = SelectObject(m, bmp);
            printf("printclient %s %s\n", ids[i].name, on ? "ENABLETAB" : "DISABLE");
            g_log = 1;
            SendMessageW(c, WM_PRINTCLIENT, (WPARAM)m, PRF_CLIENT | PRF_ERASEBKGND);
            g_log = 0;
            SelectObject(m, old);
            DeleteObject(bmp);
            DeleteDC(m);
        }
    }
    DestroyWindow(d);
}

static HWND make_dialog(void) {
    HWND d = CreateDialogIndirectParamW(GetModuleHandleW(0), make_template(), 0, dlg_proc, 0);
    return d;
}

static void pump(void) {
    MSG m;
    for (int i = 0; i < 20; i++) {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        Sleep(15);
    }
}

static const char *flag_name(DWORD f) {
    switch (f) {
    case ETDT_DISABLE: return "DISABLE";
    case ETDT_ENABLE: return "ENABLE";
    case ETDT_USETABTEXTURE: return "USETABTEXTURE";
    case ETDT_ENABLETAB: return "ENABLETAB";
    case 0: return "0";
    case 8: return "USEAEROWIZARDTABTEXTURE";
    case 10: return "ENABLEAEROWIZARDTAB";
    case 3: return "DISABLE|ENABLE";
    case 7: return "DISABLE|ENABLETAB";
    default: return "?";
    }
}

static void answers(void) {
    BOOL active = IsThemeActive();
    BOOL themed = IsAppThemed();
    printf("IsThemeActive=%d IsAppThemed=%d\n", active, themed);
    HWND d = make_dialog();
    HWND plain = CreateWindowExW(0, L"STATIC", L"plain", WS_POPUP, 0, 0, 50, 50, 0, 0, 0, 0);
    HWND st = GetDlgItem(d, ID_STATIC);
    printf("dialog initial enabled=%d\n", IsThemeDialogTextureEnabled(d));
    static const DWORD flags[] = {ETDT_ENABLETAB, ETDT_DISABLE, ETDT_ENABLE, ETDT_USETABTEXTURE, 0, ETDT_ENABLETAB, 8, 10, 3, 7, ETDT_DISABLE};
    for (int i = 0; i < (int)(sizeof flags / sizeof flags[0]); i++) {
        HRESULT hr = EnableThemeDialogTexture(d, flags[i]);
        printf("dialog %s hr=%08lx enabled=%d\n", flag_name(flags[i]), (unsigned long)hr, IsThemeDialogTextureEnabled(d));
    }
    HRESULT hr = EnableThemeDialogTexture(plain, ETDT_ENABLETAB);
    printf("plain ENABLETAB hr=%08lx enabled=%d\n", (unsigned long)hr, IsThemeDialogTextureEnabled(plain));
    hr = EnableThemeDialogTexture(st, ETDT_ENABLETAB);
    printf("static ENABLETAB hr=%08lx enabled=%d\n", (unsigned long)hr, IsThemeDialogTextureEnabled(st));
    SetLastError(0);
    hr = EnableThemeDialogTexture(0, ETDT_ENABLETAB);
    printf("null ENABLETAB hr=%08lx enabled=%d\n", (unsigned long)hr, IsThemeDialogTextureEnabled(0));
    hr = EnableThemeDialogTexture((HWND)(ULONG_PTR)0x1234, ETDT_ENABLETAB);
    printf("bogus ENABLETAB hr=%08lx\n", (unsigned long)hr);
    /* Which properties the call leaves on the dialog. */
    HWND d2 = make_dialog();
    EnableThemeDialogTexture(d2, ETDT_ENABLETAB);
    DestroyWindow(plain);
    DestroyWindow(d);
    DestroyWindow(d2);
}

static const char *brush_name(HBRUSH b) {
    if (b == 0) return "NULL";
    for (int i = 0; i <= 30; i++) {
        if (b == GetSysColorBrush(i)) {
            static char s[32];
            sprintf(s, "sysbrush(%d)", i);
            return s;
        }
    }
    static const struct { int id; const char *name; } stock[] = {{WHITE_BRUSH, "WHITE_BRUSH"}, {BLACK_BRUSH, "BLACK_BRUSH"}, {NULL_BRUSH, "NULL_BRUSH"}, {DC_BRUSH, "DC_BRUSH"}, {LTGRAY_BRUSH, "LTGRAY_BRUSH"}};
    for (int i = 0; i < 5; i++) {
        if ((HGDIOBJ)b == GetStockObject(stock[i].id)) return stock[i].name;
    }
    return "other";
}

static void describe_brush(HBRUSH b) {
    if (b == 0) {
        printf(" brush=NULL\n");
        return;
    }
    LOGBRUSH lb;
    memset(&lb, 0, sizeof lb);
    int n = GetObjectW(b, sizeof lb, &lb);
    printf(" brush=%s type=%lu getobject=%d style=%u color=%06lx", brush_name(b), (unsigned long)GetObjectType(b), n, lb.lbStyle, (unsigned long)lb.lbColor);
    if (lb.lbStyle == BS_PATTERN) {
        BITMAP bm;
        memset(&bm, 0, sizeof bm);
        int m = GetObjectW((HGDIOBJ)lb.lbHatch, sizeof bm, &bm);
        printf(" pattern=%d %ldx%ld bpp=%u", m, bm.bmWidth, bm.bmHeight, bm.bmBitsPixel);
    }
    printf("\n");
}

/* What `b` paints into a 8 x 400 memory bitmap with the origin 0,0: the
 * colour at x 0 for each row where it changes, and whether x varies. */
static void paint_column(HBRUSH b) {
    if (b == 0) return;
    HDC screen = GetDC(0);
    HDC m = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, 8, 400);
    HGDIOBJ old = SelectObject(m, bmp);
    RECT r = {0, 0, 8, 400};
    FillRect(m, &r, b);
    COLORREF last = 0xFFFFFFFF;
    int changes = 0, xvaries = 0;
    for (int y = 0; y < 400; y++) {
        COLORREF c = GetPixel(m, 0, y);
        for (int x = 1; x < 8; x++) {
            if (GetPixel(m, x, y) != c) xvaries = 1;
        }
        if (c != last) {
            if (changes < 24) printf("  fill y=%d %06lx\n", y, (unsigned long)c);
            changes++;
            last = c;
        }
    }
    printf("  fill changes=%d xvaries=%d\n", changes, xvaries);
    SelectObject(m, old);
    DeleteObject(bmp);
    DeleteDC(m);
    ReleaseDC(0, screen);
}

static void ask(HWND d, UINT msg, const char *name, HWND control, int own_dc) {
    HDC screen = GetDC(0);
    HDC dc = own_dc ? GetDC(control) : CreateCompatibleDC(screen);
    SetBkMode(dc, OPAQUE);
    SetBkColor(dc, RGB(1, 2, 3));
    SetTextColor(dc, RGB(4, 5, 6));
    SetBrushOrgEx(dc, 7, 9, 0);
    LRESULT r = DefDlgProcW(d, msg, (WPARAM)dc, (LPARAM)control);
    POINT org;
    GetBrushOrgEx(dc, &org);
    int mode = GetBkMode(dc);
    COLORREF bk = GetBkColor(dc), text = GetTextColor(dc);
    LRESULT sent = SendMessageW(d, msg, (WPARAM)dc, (LPARAM)control);
    printf("%s %s ret==sent=%d mode=%d bk=%06lx text=%06lx org=%ld,%ld", name, own_dc ? "owndc" : "memdc", r == sent, mode, (unsigned long)bk, (unsigned long)text, org.x, org.y);
    describe_brush((HBRUSH)r);
    if (!own_dc && (msg == WM_CTLCOLORSTATIC || msg == WM_CTLCOLORDLG)) paint_column((HBRUSH)r);
    if (own_dc) ReleaseDC(control, dc);
    else DeleteDC(dc);
    ReleaseDC(0, screen);
}

static void place(HWND d, HWND c, const char *name) {
    RECT r;
    GetWindowRect(c, &r);
    MapWindowPoints(0, d, (POINT *)&r, 2);
    printf("place %s %ld,%ld,%ld,%ld\n", name, r.left, r.top, r.right, r.bottom);
}

static void ctlcolor(void) {
    HWND d = make_dialog();
    ShowWindow(d, SW_SHOW);
    pump();
    HWND st = GetDlgItem(d, ID_STATIC), ck = GetDlgItem(d, ID_CHECK), ed = GetDlgItem(d, ID_EDIT), gp = GetDlgItem(d, ID_GROUP);
    place(d, st, "static");
    place(d, ck, "check");
    place(d, gp, "group");
    for (int on = 0; on < 2; on++) {
        EnableThemeDialogTexture(d, on ? ETDT_ENABLETAB : ETDT_DISABLE);
        printf("texture %s enabled=%d\n", on ? "ENABLETAB" : "DISABLE", IsThemeDialogTextureEnabled(d));
        for (int own = 0; own < 2; own++) {
            ask(d, WM_CTLCOLORDLG, "WM_CTLCOLORDLG", d, own);
            ask(d, WM_CTLCOLORSTATIC, "WM_CTLCOLORSTATIC", st, own);
            ask(d, WM_CTLCOLORSTATIC, "WM_CTLCOLORSTATIC(group)", gp, own);
            ask(d, WM_CTLCOLORBTN, "WM_CTLCOLORBTN", ck, own);
            ask(d, WM_CTLCOLOREDIT, "WM_CTLCOLOREDIT", ed, own);
            ask(d, WM_CTLCOLORLISTBOX, "WM_CTLCOLORLISTBOX", ed, own);
            ask(d, WM_CTLCOLORMSGBOX, "WM_CTLCOLORMSGBOX", d, own);
            ask(d, WM_CTLCOLORSCROLLBAR, "WM_CTLCOLORSCROLLBAR", ed, own);
        }
        /* The same brush for every control and every call? */
        HDC m = CreateCompatibleDC(0);
        LRESULT a = DefDlgProcW(d, WM_CTLCOLORSTATIC, (WPARAM)m, (LPARAM)st);
        LRESULT b = DefDlgProcW(d, WM_CTLCOLORSTATIC, (WPARAM)m, (LPARAM)ck);
        LRESULT c = DefDlgProcW(d, WM_CTLCOLORBTN, (WPARAM)m, (LPARAM)ck);
        LRESULT e = DefDlgProcW(d, WM_CTLCOLORDLG, (WPARAM)m, (LPARAM)d);
        printf("same static/check=%d static/btn=%d static/dlg=%d\n", a == b, a == c, a == e);
        /* A window that is not one of the dialog's children. */
        HWND other = CreateWindowExW(0, L"STATIC", L"o", WS_POPUP, 300, 300, 30, 30, 0, 0, 0, 0);
        SetBrushOrgEx(m, 7, 9, 0);
        LRESULT f = DefDlgProcW(d, WM_CTLCOLORSTATIC, (WPARAM)m, (LPARAM)other);
        POINT org;
        GetBrushOrgEx(m, &org);
        printf("not-a-child ret==static=%d org=%ld,%ld mode=%d\n", f == a, org.x, org.y, GetBkMode(m));
        SetBrushOrgEx(m, 7, 9, 0);
        f = DefDlgProcW(d, WM_CTLCOLORSTATIC, (WPARAM)m, 0);
        GetBrushOrgEx(m, &org);
        printf("null-control ret==static=%d org=%ld,%ld mode=%d\n", f == a, org.x, org.y, GetBkMode(m));
        DestroyWindow(other);
        DeleteDC(m);
    }
    DestroyWindow(d);
}

static void erase(void) {
    HWND d = make_dialog();
    RECT cr;
    GetClientRect(d, &cr);
    for (int on = 0; on < 2; on++) {
        EnableThemeDialogTexture(d, on ? ETDT_ENABLETAB : ETDT_DISABLE);
        HDC screen = GetDC(0);
        HDC m = CreateCompatibleDC(screen);
        HBITMAP bmp = CreateCompatibleBitmap(screen, cr.right, cr.bottom);
        HGDIOBJ old = SelectObject(m, bmp);
        HBRUSH magenta = CreateSolidBrush(RGB(255, 0, 255));
        FillRect(m, &cr, magenta);
        SetBkMode(m, OPAQUE);
        LRESULT r = SendMessageW(d, WM_ERASEBKGND, (WPARAM)m, 0);
        printf("erase %s ret=%lld mode=%d c(5,5)=%06lx c(mid)=%06lx c(end)=%06lx\n", on ? "ENABLETAB" : "DISABLE", (long long)r, GetBkMode(m), (unsigned long)GetPixel(m, 5, 5),
               (unsigned long)GetPixel(m, cr.right / 2, cr.bottom / 2), (unsigned long)GetPixel(m, cr.right - 2, cr.bottom - 2));
        FillRect(m, &cr, magenta);
        r = SendMessageW(d, WM_PRINTCLIENT, (WPARAM)m, PRF_ERASEBKGND | PRF_CLIENT);
        printf("printclient %s ret=%lld c(5,5)=%06lx c(mid)=%06lx\n", on ? "ENABLETAB" : "DISABLE", (long long)r, (unsigned long)GetPixel(m, 5, 5), (unsigned long)GetPixel(m, cr.right / 2, cr.bottom / 2));
        DeleteObject(magenta);
        SelectObject(m, old);
        DeleteObject(bmp);
        DeleteDC(m);
        ReleaseDC(0, screen);
    }
    DestroyWindow(d);
}

/* The colour at a point of the dialog's client area, from the screen and
 * from PrintWindow. */
static void sample(HWND d, HDC shot, int sx, int sy, const char *name, int x, int y) {
    POINT p = {x, y};
    ClientToScreen(d, &p);
    HDC screen = GetDC(0);
    COLORREF s = GetPixel(screen, p.x, p.y);
    ReleaseDC(0, screen);
    COLORREF w = GetPixel(shot, sx + x, sy + y);
    printf("  %s (%d,%d) screen=%06lx print=%06lx\n", name, x, y, (unsigned long)s, (unsigned long)w);
}

static void pixels_of(HWND d, const char *tag) {
    SetWindowPos(d, HWND_TOPMOST, 40, 40, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
    SetForegroundWindow(d);
    RedrawWindow(d, 0, 0, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_FRAME);
    pump();
    Sleep(300);
    pump();
    RECT wr;
    GetWindowRect(d, &wr);
    HDC screen = GetDC(0);
    HDC m = CreateCompatibleDC(screen);
    HBITMAP bmp = CreateCompatibleBitmap(screen, wr.right - wr.left, wr.bottom - wr.top);
    HGDIOBJ old = SelectObject(m, bmp);
    PrintWindow(d, m, 0);
    POINT o = {0, 0};
    ClientToScreen(d, &o);
    int sx = o.x - wr.left, sy = o.y - wr.top;
    printf("%s\n", tag);
    RECT r;
    HWND c;
    c = GetDlgItem(d, ID_STATIC);
    GetWindowRect(c, &r);
    MapWindowPoints(0, d, (POINT *)&r, 2);
    sample(d, m, sx, sy, "static right", r.right - 3, (r.top + r.bottom) / 2);
    sample(d, m, sx, sy, "static top-right", r.right - 1, r.top);
    c = GetDlgItem(d, ID_CHECK);
    GetWindowRect(c, &r);
    MapWindowPoints(0, d, (POINT *)&r, 2);
    sample(d, m, sx, sy, "check right", r.right - 3, (r.top + r.bottom) / 2);
    sample(d, m, sx, sy, "check box-left", r.left, r.top);
    c = GetDlgItem(d, ID_RADIO);
    GetWindowRect(c, &r);
    MapWindowPoints(0, d, (POINT *)&r, 2);
    sample(d, m, sx, sy, "radio right", r.right - 3, (r.top + r.bottom) / 2);
    c = GetDlgItem(d, ID_GROUP);
    GetWindowRect(c, &r);
    MapWindowPoints(0, d, (POINT *)&r, 2);
    sample(d, m, sx, sy, "group inside", r.right - 6, r.bottom - 6);
    sample(d, m, sx, sy, "group label-right", r.right - 20, r.top + 2);
    c = GetDlgItem(d, ID_PUSH);
    GetWindowRect(c, &r);
    MapWindowPoints(0, d, (POINT *)&r, 2);
    sample(d, m, sx, sy, "push corner", r.left, r.top);
    RECT cr;
    GetClientRect(d, &cr);
    sample(d, m, sx, sy, "free bottom-right", cr.right - 6, cr.bottom - 6);
    sample(d, m, sx, sy, "free top-left", 3, 3);
    sample(d, m, sx, sy, "free mid", cr.right / 2 + 40, cr.bottom - 15);
    SelectObject(m, old);
    DeleteObject(bmp);
    DeleteDC(m);
    ReleaseDC(0, screen);
}

static void pixels(void) {
    for (int tab = 0; tab < 2; tab++) {
        for (int on = 0; on < 2; on++) {
            HWND d = make_dialog();
            if (tab) {
                RECT cr;
                GetClientRect(d, &cr);
                HWND t = CreateWindowExW(0, WC_TABCONTROLW, L"Tab", WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VISIBLE | TCS_FOCUSNEVER | TCS_TABS | WS_TABSTOP, 0, 0, cr.right, cr.bottom, d, 0,
                                         GetModuleHandleW(0), 0);
                SendMessageW(t, WM_SETFONT, SendMessageW(d, WM_GETFONT, 0, 0), 0);
                TCITEMW ti;
                memset(&ti, 0, sizeof ti);
                ti.mask = TCIF_TEXT;
                ti.pszText = L"Find";
                SendMessageW(t, TCM_INSERTITEMW, 0, (LPARAM)&ti);
                ti.pszText = L"Replace";
                SendMessageW(t, TCM_INSERTITEMW, 1, (LPARAM)&ti);
                HWND below = GetWindow(t, GW_HWNDNEXT), above = GetWindow(t, GW_HWNDPREV);
                printf("tab z: next=%d prev=%d\n", below ? GetDlgCtrlID(below) : -1, above ? GetDlgCtrlID(above) : -1);
            }
            /* Before the dialog is shown, as Notepad++ calls it. */
            EnableThemeDialogTexture(d, on ? ETDT_ENABLETAB : ETDT_DISABLE);
            char tag[64];
            sprintf(tag, "pixels %s %s", tab ? "with-tab" : "no-tab", on ? "ENABLETAB" : "DISABLE");
            pixels_of(d, tag);
            DestroyWindow(d);
        }
    }
}

int main(int argc, char **argv) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_TAB_CLASSES | ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);
    SetProcessDPIAware();
    for (int i = 1; i < argc; i++) {
        printf("== %s\n", argv[i]);
        if (!strcmp(argv[i], "answers")) answers();
        else if (!strcmp(argv[i], "ctlcolor")) ctlcolor();
        else if (!strcmp(argv[i], "erase")) erase();
        else if (!strcmp(argv[i], "pixels")) pixels();
        else if (!strcmp(argv[i], "sends")) sends();
        else if (!strcmp(argv[i], "flags")) flags();
        else if (!strcmp(argv[i], "lazy")) lazy();
        fflush(stdout);
    }
    return 0;
}
