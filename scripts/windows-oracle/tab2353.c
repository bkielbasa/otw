/* tab2353.c: what tab2304.c left open about a tab control (#2353), on
   ctl2222.h and ctl2304.h.

   - scrolled buttons: a row of twelve buttons scrolled by TCM_SETCURSEL
     and then made wider, given a tab, a click on a button that is only
     partly in view, an arrow key; six TCS_FIXEDWIDTH buttons that do not
     fit (no up-down) selected, focused, clicked and resized in turn;
   - stretched: a multiline control with images in widths 300 to 306:
     the rectangles, TCM_HITTEST along each row and one pixel row of
     each row's picture (where the image and the label start);
   - fonts: what WM_GETFONT answers as a control is made, given a tab,
     asked for a rectangle, painted, resized, in nine styles;
   - owner draw at the bottom: WM_DRAWITEM's rectangles with TCS_BOTTOM;
   - labels: where a label starts in Tahoma 8 and Segoe UI 9 (not
     antialiased), from the ink of the same text drawn at 0, 0; the same
     in a button held down and in the selected one;
   - row fit: the rows of a multiline control for sixty sets of labels
     (their widths in one row first) in widths 200 to 470, as "width:
     tabs in each row", and ten tabs of tab2304's set a from 371 to 420.

   Built twice (tab2353.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"
#include "ctl2304.h"

static HWND tab;

static void insert(int i, const char *text, int image) {
    TCITEMA it;
    memset(&it, 0, sizeof it);
    it.mask = TCIF_TEXT | TCIF_PARAM | (image == -2 ? 0 : TCIF_IMAGE);
    it.pszText = (LPSTR)text;
    it.iImage = image;
    it.lParam = 500 + i;
    SendMessageA(tab, TCM_INSERTITEMA, i, (LPARAM)&it);
}

static int updown_pos(void) {
    HWND u = FindWindowExA(tab, NULL, "msctls_updown32", NULL);
    if (!u || !IsWindowVisible(u)) return -1;
    return (int)SendMessageA(u, UDM_GETPOS32, 0, 0);
}

/* Every tab's rectangle on one line, as tab2304.c's. */
static void rows_line(const char *what) {
    int i, n = (int)SendMessageA(tab, TCM_GETITEMCOUNT, 0, 0);
    RECT a;
    printf("    %s: count %d current %d focus %d rows %d:", what, n, (int)SendMessageA(tab, TCM_GETCURSEL, 0, 0),
           (int)SendMessageA(tab, TCM_GETCURFOCUS, 0, 0), (int)SendMessageA(tab, TCM_GETROWCOUNT, 0, 0));
    for (i = 0; i < n; i++) {
        RECT r;
        memset(&r, 0, sizeof r);
        SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
        printf(" %ld,%ld,%ld,%ld", r.left, r.top, r.right, r.bottom);
    }
    GetClientRect(tab, &a);
    SendMessageA(tab, TCM_ADJUSTRECT, FALSE, (LPARAM)&a);
    printf(" display %ld,%ld,%ld,%ld up-down %d\n", a.left, a.top, a.right, a.bottom, updown_pos());
}

/* TCM_HITTEST along a line: "x:tab,flags" where either changes. */
static void sweep(int y) {
    RECT c;
    int x, last_tab = -2;
    UINT last = 0xFFFFFFFF;
    GetClientRect(tab, &c);
    printf("    hits y %d:", y);
    for (x = 0; x < c.right; x++) {
        TCHITTESTINFO h;
        int at;
        h.pt.x = x;
        h.pt.y = y;
        h.flags = 0;
        at = (int)SendMessageA(tab, TCM_HITTEST, 0, (LPARAM)&h);
        if (h.flags != last || at != last_tab) {
            printf(" %d:%d,%x", x, at, h.flags);
            last = h.flags;
            last_tab = at;
        }
    }
    printf("\n");
}

static void strip(const char *tag) {
    int i, n = (int)SendMessageA(tab, TCM_GETITEMCOUNT, 0, 0), top = 10000, bottom = -10000;
    RECT c;
    GetClientRect(tab, &c);
    for (i = 0; i < n; i++) {
        RECT r;
        SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
        if (r.top < top) top = r.top;
        if (r.bottom > bottom) bottom = r.bottom;
    }
    cg_grid(tab, tag, 0, top - 4, c.right, bottom + 6);
}

static const char *names_a[12] = {"One", "Second tab", "Three", "A much longer fourth", "5", "Sixth", "Seven of them", "Eight", "Ninth tab here", "Ten", "Eleven", "Twelve tabs"};

/* ---- scrolled buttons ---- */

static void select_line(int i) {
    char what[32];
    SendMessageA(tab, TCM_SETCURSEL, i, 0);
    sprintf(what, "selected %d", i);
    cp_flush();
    rows_line(what);
}

static void focus_line(int i) {
    char what[32];
    SendMessageA(tab, TCM_SETCURFOCUS, i, 0);
    sprintf(what, "focus %d", i);
    cp_flush();
    rows_line(what);
}

static void width_line(int width, int height, const char *what) {
    SetWindowPos(tab, NULL, 0, 0, width, height, SWP_NOMOVE | SWP_NOZORDER);
    cp_flush();
    rows_line(what);
}

/* A click on the first button that is in view only in part, left of
   `edge`: 3 past its left side. */
static void click_cut(int edge) {
    int i, n = (int)SendMessageA(tab, TCM_GETITEMCOUNT, 0, 0);
    for (i = 0; i < n; i++) {
        RECT r;
        SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
        if (r.left >= 0 && r.left + 3 < edge && r.right > edge) {
            char what[32];
            cp_click(tab, r.left + 3, (r.top + r.bottom) / 2, 0);
            sprintf(what, "clicked %d", i);
            rows_line(what);
            return;
        }
    }
    printf("    no button cut at %d\n", edge);
}

static void scrolled(const char *name, DWORD style) {
    int i;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | style, 10, 10, 300, 150, 540);
    for (i = 0; i < 12; i++) insert(i, names_a[i], -2);
    cp_flush();
    rows_line("made");
    select_line(3);
    width_line(301, 150, "1 wider");
    width_line(300, 150, "as before");
    select_line(4);
    insert(12, "New", -2);
    cp_flush();
    rows_line("one more");
    select_line(6);
    SendMessageA(tab, TCM_DELETEITEM, 12, 0);
    cp_flush();
    rows_line("one fewer");
    select_line(8);
    click_cut(260);
    click_cut(260);
    select_line(2);
    select_line(5);
    cp_focus(tab);
    rows_line("with the focus");
    cp_key(tab, VK_RIGHT);
    rows_line("right");
    cp_key(tab, VK_RIGHT);
    rows_line("right");
    cp_key(tab, VK_SPACE);
    rows_line("space");
    cp_key(tab, VK_END);
    rows_line("end");
    cp_key(tab, VK_SPACE);
    rows_line("space");
    SetFocus(cp_parent);
    select_line(1);
    select_line(7);
    SendMessageA(tab, WM_SETFONT, (WPARAM)GetStockObject(SYSTEM_FONT), TRUE);
    cp_flush();
    rows_line("the font set");
    select_line(9);
    SendMessageA(tab, TCM_SETPADDING, 0, MAKELPARAM(6, 3));
    cp_flush();
    rows_line("the padding set");
    cg_drop(tab);
}

static void fixed(const char *name, int width, int height, int item_w) {
    int i;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | TCS_BUTTONS | TCS_FIXEDWIDTH, 10, 10, width, height, 541);
    if (item_w) SendMessageA(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(item_w, 20));
    for (i = 0; i < 6; i++) {
        char text[16];
        sprintf(text, "Tab %d", i);
        insert(i, text, -2);
    }
    cp_flush();
    rows_line("six");
    select_line(5);
    select_line(2);
    select_line(4);
    focus_line(5);
    focus_line(0);
    select_line(3);
    width_line(width + 1, height, "1 wider");
    width_line(width, height, "as before");
    select_line(5);
    select_line(1);
    click_cut(width);
    click_cut(width);
    cp_focus(tab);
    rows_line("with the focus");
    cp_key(tab, VK_END);
    rows_line("end");
    cp_key(tab, VK_HOME);
    rows_line("home");
    cp_key(tab, VK_RIGHT);
    rows_line("right");
    cp_key(tab, VK_RIGHT);
    rows_line("right");
    cp_key(tab, VK_RIGHT);
    rows_line("right");
    SetFocus(cp_parent);
    select_line(4);
    insert(6, "Tab 6", -2);
    cp_flush();
    rows_line("one more");
    select_line(6);
    SendMessageA(tab, TCM_DELETEITEM, 0, 0);
    cp_flush();
    rows_line("the first deleted");
    cg_drop(tab);
}

/* ---- stretched ---- */

static void stretched(int width, int count) {
    static const char *names[9] = {"General", "Advanced settings", "Images", "Four", "Five", "Six", "Seven", "Eight", "Nine"};
    char what[40];
    int i, last_top = -1;
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | TCS_MULTILINE, 10, 10, width, 150, 542);
    SendMessageA(tab, TCM_SETIMAGELIST, 0, (LPARAM)cp_imagelist(16, 16, "images"));
    for (i = 0; i < count; i++) insert(i, names[i], i == 1 ? -1 : i % 3);
    cp_flush();
    sprintf(what, "%d tabs %d wide", count, width);
    rows_line(what);
    for (i = 0; i < count; i++) {
        RECT r;
        SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
        if (r.top != last_top) {
            last_top = r.top;
            sweep((r.top + r.bottom) / 2);
            cg_grid(tab, "row", 0, r.top + 9, width, r.top + 10);
        }
    }
    cg_drop(tab);
}

/* ---- fonts ---- */

static void font_now(const char *when) {
    HFONT f = (HFONT)SendMessageA(tab, WM_GETFONT, 0, 0);
    LOGFONTA lf;
    memset(&lf, 0, sizeof lf);
    if (!f) printf("    %s: none\n", when);
    else if (f == (HFONT)GetStockObject(SYSTEM_FONT)) printf("    %s: the stock system font\n", when);
    else if (GetObjectA(f, sizeof lf, &lf)) printf("    %s: '%s' height %ld weight %ld\n", when, lf.lfFaceName, lf.lfHeight, lf.lfWeight);
    else printf("    %s: not a font\n", when);
}

static void fonts(const char *name, DWORD style) {
    RECT r;
    printf("  fonts %s:\n", name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style, 10, 10, 300, 150, 543);
    font_now("made");
    cp_flush();
    font_now("after the messages");
    SendMessageA(tab, TCM_GETITEMCOUNT, 0, 0);
    font_now("after TCM_GETITEMCOUNT");
    insert(0, "General", -2);
    font_now("after a tab");
    SendMessageA(tab, TCM_GETITEMRECT, 0, (LPARAM)&r);
    font_now("after TCM_GETITEMRECT");
    SendMessageA(tab, TCM_GETROWCOUNT, 0, 0);
    font_now("after TCM_GETROWCOUNT");
    GetClientRect(tab, &r);
    SendMessageA(tab, TCM_ADJUSTRECT, FALSE, (LPARAM)&r);
    font_now("after TCM_ADJUSTRECT");
    RedrawWindow(tab, NULL, NULL, RDW_INVALIDATE | RDW_UPDATENOW);
    font_now("after a paint");
    SetWindowPos(tab, NULL, 0, 0, 310, 150, SWP_NOMOVE | SWP_NOZORDER);
    font_now("after a resize");
    SendMessageA(tab, WM_SETFONT, 0, TRUE);
    font_now("after WM_SETFONT 0");
    SendMessageA(tab, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
    font_now("after WM_SETFONT DEFAULT_GUI_FONT");
    SendMessageA(tab, WM_SETFONT, 0, TRUE);
    font_now("after WM_SETFONT 0 again");
    cg_drop(tab);
}

/* ---- owner draw at the bottom ---- */

static void owner_draw(const char *name, DWORD style) {
    static const char *names[5] = {"General", "Advanced settings", "Images", "Four", "Five"};
    int i, count = (style & TCS_MULTILINE) ? 5 : 3;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | TCS_OWNERDRAWFIXED | style, 10, 10, 300, 150, 544);
    for (i = 0; i < count; i++) insert(i, names[i], -2);
    cp_flush();
    rows_line("made");
    cp_paint(tab, "tab 0 selected");
    SendMessageA(tab, TCM_SETCURSEL, 1, 0);
    cp_focus(tab);
    rows_line("tab 1 selected");
    cp_paint(tab, "tab 1 selected with the focus");
    SetFocus(cp_parent);
    SendMessageA(tab, TCM_SETCURSEL, (WPARAM)-1, 0);
    rows_line("none selected");
    cp_paint(tab, "none selected");
    cg_drop(tab);
}

/* ---- labels ---- */

/* The first row and column with ink of `text` drawn at 0, 0 in `font`
   (TextOut, black on white). */
static void ink_at_origin(HFONT font, const char *text) {
    BITMAPINFO bi;
    DWORD *bits = 0;
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bm;
    HGDIOBJ old, old_font;
    TEXTMETRICA tm;
    SIZE size;
    int x, y, top = -1, left = 200, bottom = -1;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = 200;
    bi.bmiHeader.biHeight = -40;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    bm = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    old = SelectObject(dc, bm);
    old_font = SelectObject(dc, font);
    for (x = 0; x < 200 * 40; x++) bits[x] = 0x00FFFFFF;
    TextOutA(dc, 0, 0, text, (int)strlen(text));
    GetTextMetricsA(dc, &tm);
    GetTextExtentPoint32A(dc, text, (int)strlen(text), &size);
    GdiFlush();
    for (y = 0; y < 40; y++)
        for (x = 0; x < 200; x++)
            if ((bits[y * 200 + x] & 0x00FFFFFF) != 0x00FFFFFF) {
                if (top < 0) top = y;
                bottom = y;
                if (x < left) left = x;
            }
    printf("    '%s' drawn at 0,0: ink from %d,%d to row %d; height %ld ascent %ld internal leading %ld, %ld wide\n", text, left, top, bottom,
           tm.tmHeight, tm.tmAscent, tm.tmInternalLeading, size.cx);
    SelectObject(dc, old_font);
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
}

static void labels(const char *name, DWORD style, const char *face, int height, int images) {
    static const char *names[3] = {"General", "Advanced", "Images"};
    HFONT font = 0;
    int i;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | style, 10, 10, 300, 150, 545);
    if (face) {
        font = CreateFontA(height, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, NONANTIALIASED_QUALITY, 0, face);
        SendMessageA(tab, WM_SETFONT, (WPARAM)font, TRUE);
    }
    for (i = 0; i < 3; i++) ink_at_origin(font ? font : (HFONT)GetStockObject(SYSTEM_FONT), names[i]);
    if (images) SendMessageA(tab, TCM_SETIMAGELIST, 0, (LPARAM)cp_imagelist(16, 16, "images"));
    for (i = 0; i < 3; i++) insert(i, names[i], images ? i : -2);
    cp_flush();
    rows_line("made");
    strip("tab 0 selected");
    if (style & TCS_BUTTONS) {
        RECT r;
        SendMessageA(tab, TCM_GETITEMRECT, 2, (LPARAM)&r);
        SendMessageA(tab, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(r.left + 5, (r.top + r.bottom) / 2));
        rows_line("button 2 held");
        strip("button 2 held");
        SendMessageA(tab, WM_LBUTTONUP, 0, MAKELPARAM(r.left + 5, (r.top + r.bottom) / 2));
        cp_flush();
        rows_line("button 2 let go");
        strip("button 2 let go");
    }
    cg_drop(tab);
    if (font) DeleteObject(font);
}

/* ---- row fit ---- */

static unsigned long seed = 2353;

static int pick(int n) {
    seed = seed * 1103515245UL + 12345UL;
    return (int)((seed >> 16) % (unsigned long)n);
}

static void make_label(char *out, int length) {
    static const char letters[] = "abcdefghijklmnopqrstuvwxyz";
    int i;
    for (i = 0; i < length; i++) out[i] = (i > 0 && i + 1 < length && pick(6) == 0) ? ' ' : letters[pick(26)];
    out[0] = (char)(out[0] - 32);
    out[length] = 0;
}

/* The tabs in each row, the rows in the tabs' order. */
static void fit_line(const char **names, int count, int width) {
    int i, in_row = 0, last_top = -100000;
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | TCS_MULTILINE, 10, 10, width, 250, 546);
    for (i = 0; i < count; i++) insert(i, names[i], -2);
    printf("    %d:", width);
    for (i = 0; i < count; i++) {
        RECT r;
        SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
        if (r.top != last_top && in_row) {
            printf(" %d", in_row);
            in_row = 0;
        }
        last_top = r.top;
        in_row++;
    }
    printf(" %d\n", in_row);
    cg_drop(tab);
}

static void natural_line(const char **names, int count) {
    int i;
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS, 10, 10, 4000, 100, 547);
    for (i = 0; i < count; i++) insert(i, names[i], -2);
    printf("    widths:");
    for (i = 0; i < count; i++) {
        RECT r;
        SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
        printf(" %ld", r.right - r.left);
    }
    printf("\n");
    cg_drop(tab);
}

static void row_fit(void) {
    static char text[16][32];
    const char *names[16];
    int set, i, width;
    cp_section("row fit");
    printf("  set a, ten:\n");
    natural_line(names_a + 2, 10);
    for (width = 371; width <= 420; width++) fit_line(names_a + 2, 10, width);
    for (set = 0; set < 60; set++) {
        int count = 5 + pick(10);
        printf("  set %d, %d tabs:\n", set, count);
        for (i = 0; i < count; i++) {
            make_label(text[i], pick(3) == 0 ? 8 + pick(16) : 1 + pick(10));
            names[i] = text[i];
        }
        natural_line(names, count);
        for (width = 200; width <= 470; width += 6) fit_line(names, count, width);
    }
}

int main(void) {
    int width;
    cp_init("tab2353");
    scrolled("scrolled buttons", TCS_BUTTONS);
    scrolled("scrolled flat buttons", TCS_BUTTONS | TCS_FLATBUTTONS);
    scrolled("scrolled tabs", 0);
    fixed("fixed buttons 200 x 100", 200, 100, 0);
    fixed("fixed buttons 120 x 28, 50 wide", 120, 28, 50);
    cp_section("stretched");
    for (width = 300; width <= 306; width++) stretched(width, 5);
    for (width = 300; width <= 303; width++) stretched(width, 9);
    cp_section("fonts");
    fonts("plain", 0);
    fonts("multiline", TCS_MULTILINE);
    fonts("buttons", TCS_BUTTONS);
    fonts("multiline buttons", TCS_MULTILINE | TCS_BUTTONS);
    fonts("vertical", TCS_MULTILINE | TCS_VERTICAL);
    fonts("fixed width", TCS_FIXEDWIDTH);
    fonts("owner draw", TCS_OWNERDRAWFIXED);
    fonts("ragged right", TCS_MULTILINE | TCS_RAGGEDRIGHT);
    fonts("bottom", TCS_BOTTOM);
    owner_draw("owner draw at the bottom", TCS_BOTTOM);
    owner_draw("owner draw multiline at the bottom", TCS_BOTTOM | TCS_MULTILINE);
    labels("labels system", 0, NULL, 0, 0);
    labels("labels tahoma 8", 0, "Tahoma", -11, 0);
    labels("labels tahoma 8 with images", 0, "Tahoma", -11, 1);
    labels("labels segoe ui 9", 0, "Segoe UI", -12, 0);
    labels("labels segoe ui 9 at the bottom", TCS_BOTTOM, "Segoe UI", -12, 0);
    labels("labels tahoma 8 at the bottom", TCS_BOTTOM, "Tahoma", -11, 0);
    labels("labels system buttons", TCS_BUTTONS, NULL, 0, 0);
    labels("labels tahoma 8 buttons", TCS_BUTTONS, "Tahoma", -11, 0);
    labels("labels segoe ui 9 buttons", TCS_BUTTONS, "Segoe UI", -12, 0);
    labels("labels tahoma 8 flat buttons", TCS_BUTTONS | TCS_FLATBUTTONS, "Tahoma", -11, 0);
    labels("labels tahoma 8 buttons with images", TCS_BUTTONS, "Tahoma", -11, 1);
    row_fit();
    cp_done();
    return 0;
}
