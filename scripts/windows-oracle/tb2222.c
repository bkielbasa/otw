/* tb2222.c: a toolbar, state by state, for the three-way comparison of
   #2222 (ctl2222.h; threeway.py).

   Four toolbars (CCS_TOP, at the top of the parent): plain, TBSTYLE_FLAT,
   TBSTYLE_FLAT | TBSTYLE_LIST with labels, and TBSTYLE_FLAT with
   TBSTYLE_EX_DRAWDDARROWS. Each has an image list of three 16 x 16
   images and seven buttons: three plain (one disabled), a separator, a
   check button, a BTNS_DROPDOWN, a BTNS_WHOLEDROPDOWN (the last two
   with labels from the string pool). For each: the toolbar's size and
   its buttons' rectangles, sizes, padding, rows, states, hit tests, a
   picture; a check, an enable, a hot item (TB_SETHOTITEM), clicks on a
   button, the check button and the drop-down parts, custom draw with
   every item asked, and TB_AUTOSIZE after TB_SETBUTTONSIZE.

   Built twice (ctl2222.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND tb;

static void tb_rects(void) {
    int i, n = (int)SendMessageA(tb, TB_BUTTONCOUNT, 0, 0);
    for (i = 0; i < n; i++) {
        RECT r;
        TBBUTTON b;
        LRESULT got, rr;
        memset(&r, 0, sizeof r);
        memset(&b, 0, sizeof b);
        got = SendMessageA(tb, TB_GETBUTTON, i, (LPARAM)&b);
        rr = SendMessageA(tb, TB_GETITEMRECT, i, (LPARAM)&r);
        printf("    button %d (%d) id %d image %d state %x style %x rect %d %ld %ld %ld %ld\n", i, (int)got, b.idCommand, b.iBitmap,
               b.fsState, b.fsStyle, (int)rr, r.left, r.top, r.right, r.bottom);
    }
}

static void tb_misc(void) {
    LRESULT size = SendMessageA(tb, TB_GETBUTTONSIZE, 0, 0), pad = SendMessageA(tb, TB_GETPADDING, 0, 0);
    SIZE max;
    LRESULT gotmax;
    memset(&max, 0, sizeof max);
    gotmax = SendMessageA(tb, TB_GETMAXSIZE, 0, (LPARAM)&max);
    printf("    count %d size %d x %d padding %d %d rows %d hot %d max %d %ld x %ld style %lx ex %lx\n",
           (int)SendMessageA(tb, TB_BUTTONCOUNT, 0, 0), LOWORD(size), HIWORD(size), LOWORD(pad), HIWORD(pad),
           (int)SendMessageA(tb, TB_GETROWS, 0, 0), (int)SendMessageA(tb, TB_GETHOTITEM, 0, 0), (int)gotmax, max.cx, max.cy,
           (unsigned long)SendMessageA(tb, TB_GETSTYLE, 0, 0), (unsigned long)SendMessageA(tb, TB_GETEXTENDEDSTYLE, 0, 0));
    cp_geometry(tb);
}

static void tb_hit(int x, int y) {
    POINT p;
    p.x = x;
    p.y = y;
    printf("    hit %d %d -> %d\n", x, y, (int)SendMessageA(tb, TB_HITTEST, 0, (LPARAM)&p));
}

static void tb_states(void) {
    int id;
    printf("    states");
    for (id = 10; id <= 16; id++)
        printf(" %d:%x", id, (int)SendMessageA(tb, TB_GETSTATE, id, 0) & 0xffff);
    printf(" checked14 %d enabled11 %d\n", (int)SendMessageA(tb, TB_ISBUTTONCHECKED, 14, 0), (int)SendMessageA(tb, TB_ISBUTTONENABLED, 11, 0));
    /* TB_ISBUTTONENABLED, CHECKED, PRESSED, HIDDEN, INDETERMINATE and
       HIGHLIGHTED of each */
    printf("    is");
    for (id = 10; id <= 16; id++)
        printf(" %d:%d,%d,%d,%d,%d,%d", id, (int)SendMessageA(tb, TB_ISBUTTONENABLED, id, 0), (int)SendMessageA(tb, TB_ISBUTTONCHECKED, id, 0),
               (int)SendMessageA(tb, TB_ISBUTTONPRESSED, id, 0), (int)SendMessageA(tb, TB_ISBUTTONHIDDEN, id, 0),
               (int)SendMessageA(tb, TB_ISBUTTONINDETERMINATE, id, 0), (int)SendMessageA(tb, TB_ISBUTTONHIGHLIGHTED, id, 0));
    printf("\n");
}

static void tb_picture(const char *tag) {
    int i, n = (int)SendMessageA(tb, TB_BUTTONCOUNT, 0, 0);
    char name[24];
    for (i = 0; i < n; i++) {
        RECT r;
        if (!SendMessageA(tb, TB_GETITEMRECT, i, (LPARAM)&r)) continue;
        sprintf(name, "button%d", i);
        cp_area(name, &r);
        sprintf(name, "mid%d", i);
        cp_middle(name, &r);
        sprintf(name, "edge%d", i);
        cp_point(name, r.left + 1, r.top + 1);
    }
    cp_paint(tb, tag);
}

static int middle_of(int index, int *y) {
    RECT r;
    SendMessageA(tb, TB_GETITEMRECT, index, (LPARAM)&r);
    *y = (r.top + r.bottom) / 2;
    return (r.left + r.right) / 2;
}

static void one(const char *name, DWORD style, DWORD ex) {
    TBBUTTON b[7];
    int i, x, y, pool;
    RECT r;
    cp_section(name);
    tb = cp_create("tb", 0, TOOLBARCLASSNAMEA, "", WS_CHILD | WS_VISIBLE | CCS_TOP | style, 0, 0, 0, 0, 300);
    SEND(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    if (ex) SEND(tb, TB_SETEXTENDEDSTYLE, 0, ex);
    SENDPH(tb, TB_SETIMAGELIST, 0, cp_imagelist(16, 16, "images"));
    pool = (int)SENDP(tb, TB_ADDSTRINGA, 0, "Drop\0Whole\0Open\0");
    memset(b, 0, sizeof b);
    for (i = 0; i < 7; i++) {
        b[i].idCommand = 10 + i;
        b[i].fsState = TBSTATE_ENABLED;
        b[i].fsStyle = BTNS_BUTTON;
        b[i].iBitmap = i % 3;
        b[i].iString = -1;
        b[i].dwData = 400 + i;
    }
    b[1].fsState = 0;
    b[3].fsStyle = BTNS_SEP;
    b[3].iBitmap = 6;
    b[4].fsStyle = BTNS_CHECK;
    b[5].fsStyle = BTNS_DROPDOWN;
    b[5].iString = pool;
    b[6].fsStyle = BTNS_WHOLEDROPDOWN;
    b[6].iString = pool + 1;
    if (style & TBSTYLE_LIST) {
        b[0].iString = pool + 2;
        b[0].fsStyle |= BTNS_SHOWTEXT;
        SEND(tb, TB_SETEXTENDEDSTYLE, 0, ex | TBSTYLE_EX_MIXEDBUTTONS);
    }
    SENDP(tb, TB_ADDBUTTONSA, 7, b);
    SEND(tb, TB_AUTOSIZE, 0, 0);
    cp_flush();
    tb_misc();
    tb_rects();
    tb_states();
    x = middle_of(0, &y);
    tb_hit(x, y);
    x = middle_of(3, &y);
    tb_hit(x, y);
    tb_hit(2, 2);
    tb_hit(550, 5);
    tb_hit(-5, 5);
    tb_picture("plain");

    SEND(tb, TB_CHECKBUTTON, 14, TRUE);
    SEND(tb, TB_ENABLEBUTTON, 11, TRUE);
    SEND(tb, TB_PRESSBUTTON, 12, TRUE);
    SEND(tb, TB_INDETERMINATE, 15, TRUE);
    SEND(tb, TB_MARKBUTTON, 16, TRUE);
    tb_states();
    SEND(tb, TB_INDETERMINATE, 15, FALSE);
    SEND(tb, TB_MARKBUTTON, 16, FALSE);
    tb_picture("checked, enabled, pressed");
    SEND(tb, TB_PRESSBUTTON, 12, FALSE);
    SEND(tb, TB_SETHOTITEM, 2, 0);
    tb_misc();
    tb_picture("hot 2");
    SEND(tb, TB_SETHOTITEM, (WPARAM)-1, 0);
    tb_misc();

    x = middle_of(0, &y);
    cp_click(tb, x, y, 0);
    tb_states();
    x = middle_of(4, &y);
    cp_click(tb, x, y, 0);
    tb_states();
    SendMessageA(tb, TB_GETITEMRECT, 5, (LPARAM)&r);
    cp_click(tb, r.right - 4, (r.top + r.bottom) / 2, 0);
    cp_click(tb, r.left + 4, (r.top + r.bottom) / 2, 0);
    x = middle_of(6, &y);
    cp_click(tb, x, y, 0);
    x = middle_of(1, &y);
    cp_click(tb, x, y, 1);
    tb_states();
    /* Which of the button's messages tells. */
    x = middle_of(2, &y);
    printf("  tb left down %d %d\n", x, y);
    SendMessageA(tb, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
    printf("    capture is %s\n", cp_hname(GetCapture()));
    printf("  tb left up %d %d\n", x, y);
    SendMessageA(tb, WM_LBUTTONUP, 0, MAKELPARAM(x, y));
    printf("  tb right down %d %d\n", x, y);
    SendMessageA(tb, WM_RBUTTONDOWN, MK_RBUTTON, MAKELPARAM(x, y));
    printf("  tb right up %d %d\n", x, y);
    SendMessageA(tb, WM_RBUTTONUP, 0, MAKELPARAM(x, y));
    printf("  tb left down and up off the buttons 560 5\n");
    SendMessageA(tb, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(560, 5));
    SendMessageA(tb, WM_LBUTTONUP, 0, MAKELPARAM(560, 5));
    cp_flush();

    cp_cd_mode = 1;
    tb_picture("custom draw every item");
    cp_cd_mode = 0;

    SEND(tb, TB_SETBUTTONSIZE, 0, MAKELPARAM(40, 30));
    SEND(tb, TB_AUTOSIZE, 0, 0);
    cp_flush();
    tb_misc();
    tb_rects();
    SEND(tb, TB_DELETEBUTTON, 2, 0);
    SEND(tb, TB_HIDEBUTTON, 10, TRUE);
    cp_flush();
    tb_rects();
    tb_states();
    SEND(tb, TB_COMMANDTOINDEX, 15, 0);
    cp_destroy(tb);
}

/* ---- Round 2236: what a label's width makes of the buttons ---- */

/* The font a control answers WM_GETFONT with, and a text's width in it
   as GetTextExtentPoint32 and DrawText (DT_CALCRECT) measure it. */
static void font_line(HWND h) {
    HFONT f = (HFONT)SendMessageA(h, WM_GETFONT, 0, 0);
    LOGFONTA lf;
    memset(&lf, 0, sizeof lf);
    if (f && GetObjectA(f, sizeof lf, &lf)) printf("    font '%s' height %ld weight %ld\n", lf.lfFaceName, lf.lfHeight, lf.lfWeight);
    else printf("    font %s\n", f ? "not a font" : "none");
}

static void extent(HWND h, const char *text, int *extent, int *drawn) {
    HDC dc = GetDC(h);
    HFONT f = (HFONT)SendMessageA(h, WM_GETFONT, 0, 0);
    HGDIOBJ old = SelectObject(dc, f ? f : GetStockObject(SYSTEM_FONT));
    SIZE s = {0, 0};
    RECT r = {0, 0, 0, 0};
    GetTextExtentPoint32A(dc, text, (int)strlen(text), &s);
    DrawTextA(dc, text, -1, &r, DT_CALCRECT | DT_SINGLELINE);
    SelectObject(dc, old);
    ReleaseDC(h, dc);
    *extent = s.cx;
    *drawn = r.right;
}

static int images_size = 16;

/* A toolbar of two buttons of `button` style labelled `text` (the second
   without a label when `one_label` is 1, the first labelled "A longer
   label" when 2, neither labelled when 3): the buttons' size and
   rectangles. */
static void width_of(const char *text, DWORD style, DWORD ex, BYTE button, int one_label) {
    TBBUTTON b[2];
    RECT r0, r1;
    LRESULT size;
    SIZE max;
    int e, d;
    tb = CreateWindowExA(0, TOOLBARCLASSNAMEA, "", WS_CHILD | WS_VISIBLE | CCS_TOP | style, 0, 0, 0, 0, cp_parent, (HMENU)301, GetModuleHandleA(NULL), NULL);
    SendMessageA(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SendMessageA(tb, TB_SETIMAGELIST, 0, (LPARAM)ImageList_Create(images_size, images_size, ILC_COLOR24, 1, 1));
    if (ex) SendMessageA(tb, TB_SETEXTENDEDSTYLE, 0, ex);
    memset(b, 0, sizeof b);
    b[0].idCommand = 20;
    b[0].fsState = TBSTATE_ENABLED;
    b[0].fsStyle = button;
    b[0].iString = (INT_PTR)text;
    b[1] = b[0];
    b[1].idCommand = 21;
    if (one_label == 1 || one_label == 3) b[1].iString = -1;
    if (one_label == 2) b[0].iString = (INT_PTR) "A longer label";
    if (one_label == 3) b[0].iString = -1;
    SendMessageA(tb, TB_ADDBUTTONSA, 2, (LPARAM)b);
    SendMessageA(tb, TB_AUTOSIZE, 0, 0);
    size = SendMessageA(tb, TB_GETBUTTONSIZE, 0, 0);
    memset(&r0, 0, sizeof r0);
    memset(&r1, 0, sizeof r1);
    memset(&max, 0, sizeof max);
    SendMessageA(tb, TB_GETITEMRECT, 0, (LPARAM)&r0);
    SendMessageA(tb, TB_GETITEMRECT, 1, (LPARAM)&r1);
    SendMessageA(tb, TB_GETMAXSIZE, 0, (LPARAM)&max);
    extent(tb, text, &e, &d);
    printf("    \"%s\" extent %d drawn %d: size %d x %d rects %ld %ld %ld %ld, %ld %ld %ld %ld max %ld x %ld\n", text, e, d, LOWORD(size),
           HIWORD(size), r0.left, r0.top, r0.right, r0.bottom, r1.left, r1.top, r1.right, r1.bottom, max.cx, max.cy);
    DestroyWindow(tb);
}

static void widths(const char *name, DWORD style, DWORD ex, BYTE button, int one_label) {
    static const char *labels[] = {"i", "W", "Wh", "Who", "Whol", "Whole", "Drop", "Open", "First", "Second", "A longer label", "&Save", "AV"};
    int i;
    cp_section(name);
    tb = CreateWindowExA(0, TOOLBARCLASSNAMEA, "", WS_CHILD | CCS_TOP | style, 0, 0, 0, 0, cp_parent, (HMENU)301, GetModuleHandleA(NULL), NULL);
    font_line(tb);
    DestroyWindow(tb);
    for (i = 0; i < (int)(sizeof labels / sizeof labels[0]); i++) width_of(labels[i], style, ex, button, one_label);
    cp_flush();
}

/* The frame of a button as it is, pressed and checked: the three pixels
   in from each button's top left and bottom right corners. */
static void frames(const char *name, DWORD style) {
    TBBUTTON b[3];
    int i, k;
    char point[24];
    cp_section(name);
    tb = cp_create("tb", 0, TOOLBARCLASSNAMEA, "", WS_CHILD | WS_VISIBLE | CCS_TOP | style, 0, 0, 0, 0, 302);
    SEND(tb, TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SENDPH(tb, TB_SETIMAGELIST, 0, cp_imagelist(16, 16, "images"));
    memset(b, 0, sizeof b);
    for (i = 0; i < 3; i++) {
        b[i].idCommand = 30 + i;
        b[i].fsState = TBSTATE_ENABLED;
        b[i].fsStyle = BTNS_BUTTON;
        b[i].iBitmap = I_IMAGENONE;
        b[i].iString = -1;
    }
    b[1].fsState |= TBSTATE_PRESSED;
    b[2].fsStyle = BTNS_CHECK;
    b[2].fsState |= TBSTATE_CHECKED;
    SENDP(tb, TB_ADDBUTTONSA, 3, b);
    SEND(tb, TB_AUTOSIZE, 0, 0);
    cp_flush();
    for (i = 0; i < 3; i++) {
        RECT r;
        if (!SendMessageA(tb, TB_GETITEMRECT, i, (LPARAM)&r)) continue;
        printf("    button %d rect %ld %ld %ld %ld\n", i, r.left, r.top, r.right, r.bottom);
        for (k = 0; k < 3; k++) {
            sprintf(point, "b%d tl%d", i, k);
            cp_point(point, r.left + k, r.top + k);
            sprintf(point, "b%d br%d", i, k);
            cp_point(point, r.right - 1 - k, r.bottom - 1 - k);
        }
        sprintf(point, "b%d top", i);
        cp_point(point, (r.left + r.right) / 2, r.top);
        sprintf(point, "b%d left", i);
        cp_point(point, r.left, (r.top + r.bottom) / 2);
        sprintf(point, "b%d in", i);
        cp_point(point, r.left + 4, r.top + 4);
        sprintf(point, "b%d in2", i);
        cp_point(point, r.left + 5, r.top + 4);
    }
    cp_paint(tb, name);
    cp_destroy(tb);
    cp_flush();
}

int main(void) {
    cp_init("tb2222");
    one("plain", 0, 0);
    one("flat", TBSTYLE_FLAT, 0);
    one("flat list", TBSTYLE_FLAT | TBSTYLE_LIST, 0);
    one("flat with arrows", TBSTYLE_FLAT, TBSTYLE_EX_DRAWDDARROWS);
    widths("widths", 0, 0, BTNS_BUTTON, 0);
    widths("widths flat", TBSTYLE_FLAT, 0, BTNS_BUTTON, 0);
    widths("widths one label", 0, 0, BTNS_BUTTON, 1);
    widths("widths drop-down", 0, 0, BTNS_DROPDOWN, 0);
    widths("widths whole drop-down", 0, 0, BTNS_WHOLEDROPDOWN, 0);
    widths("widths whole drop-down one label", 0, 0, BTNS_WHOLEDROPDOWN, 1);
    widths("widths drop-down with arrows", 0, TBSTYLE_EX_DRAWDDARROWS, BTNS_DROPDOWN, 0);
    widths("widths whole drop-down with arrows", 0, TBSTYLE_EX_DRAWDDARROWS, BTNS_WHOLEDROPDOWN, 0);
    widths("widths autosize", 0, 0, BTNS_BUTTON | BTNS_AUTOSIZE, 0);
    widths("widths autosize whole drop-down", 0, 0, BTNS_WHOLEDROPDOWN | BTNS_AUTOSIZE, 0);
    widths("widths list", TBSTYLE_LIST, 0, BTNS_BUTTON, 0);
    widths("widths list whole drop-down", TBSTYLE_LIST, 0, BTNS_WHOLEDROPDOWN, 0);
    widths("widths list mixed show text", TBSTYLE_LIST, TBSTYLE_EX_MIXEDBUTTONS, BTNS_BUTTON | BTNS_SHOWTEXT, 1);
    widths("widths list mixed whole drop-down", TBSTYLE_LIST, TBSTYLE_EX_MIXEDBUTTONS, BTNS_WHOLEDROPDOWN, 0);
    widths("widths list mixed whole drop-down show text", TBSTYLE_LIST, TBSTYLE_EX_MIXEDBUTTONS, BTNS_WHOLEDROPDOWN | BTNS_SHOWTEXT, 1);
    widths("widths list drop-down with arrows", TBSTYLE_LIST, TBSTYLE_EX_DRAWDDARROWS, BTNS_DROPDOWN, 0);
    images_size = 24;
    widths("widths, images of 24", 0, 0, BTNS_BUTTON, 0);
    widths("widths whole drop-down, images of 24", 0, 0, BTNS_WHOLEDROPDOWN, 0);
    widths("widths whole drop-down one label, images of 24", 0, 0, BTNS_WHOLEDROPDOWN, 1);
    widths("widths autosize whole drop-down, images of 24", 0, 0, BTNS_WHOLEDROPDOWN | BTNS_AUTOSIZE, 0);
    widths("widths drop-down with arrows, images of 24", 0, TBSTYLE_EX_DRAWDDARROWS, BTNS_DROPDOWN, 0);
    images_size = 32;
    widths("widths whole drop-down, images of 32", 0, 0, BTNS_WHOLEDROPDOWN, 0);
    images_size = 16;
    widths("widths autosize whole drop-down after a long label", 0, 0, BTNS_WHOLEDROPDOWN | BTNS_AUTOSIZE, 2);
    widths("widths whole drop-down, no labels", 0, 0, BTNS_WHOLEDROPDOWN, 3);
    widths("widths autosize whole drop-down, no labels", 0, 0, BTNS_WHOLEDROPDOWN | BTNS_AUTOSIZE, 3);
    widths("widths list whole drop-down, no labels", TBSTYLE_LIST, 0, BTNS_WHOLEDROPDOWN, 3);
    images_size = 24;
    widths("widths autosize whole drop-down after a long label, images of 24", 0, 0, BTNS_WHOLEDROPDOWN | BTNS_AUTOSIZE, 2);
    images_size = 16;
    frames("frames", 0);
    frames("frames flat", TBSTYLE_FLAT);
    cp_done();
    return 0;
}
