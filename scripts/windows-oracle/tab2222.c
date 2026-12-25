/* tab2222.c: a tab control, state by state, for the three-way
   comparison of #2222 (ctl2222.h; threeway.py).

   Tabs 300 x 150: plain, TCS_BUTTONS, TCS_MULTILINE with nine tabs,
   TCS_FIXEDWIDTH, TCS_BOTTOM; three tabs with images (one without),
   TCM_GETITEMRECT, TCM_ADJUSTRECT both ways, TCM_HITTEST, TCM_GETROWCOUNT,
   TCM_SETCURSEL, TCM_SETCURFOCUS, clicks (TCN_SELCHANGING and
   TCN_SELCHANGE, one refused), keys, TCM_SETITEMSIZE, TCM_SETPADDING,
   TCM_DELETEITEM, pictures.

   Built twice (ctl2222.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND tab;

static void tab_misc(void) {
    int i, n = (int)SendMessageA(tab, TCM_GETITEMCOUNT, 0, 0);
    RECT a;
    printf("    count %d current %d focus %d rows %d\n", n, (int)SendMessageA(tab, TCM_GETCURSEL, 0, 0),
           (int)SendMessageA(tab, TCM_GETCURFOCUS, 0, 0), (int)SendMessageA(tab, TCM_GETROWCOUNT, 0, 0));
    for (i = 0; i < n; i++) {
        RECT r;
        LRESULT got;
        memset(&r, 0, sizeof r);
        got = SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
        printf("    tab %d rect %d %ld %ld %ld %ld\n", i, (int)got, r.left, r.top, r.right, r.bottom);
    }
    GetClientRect(tab, &a);
    SendMessageA(tab, TCM_ADJUSTRECT, FALSE, (LPARAM)&a);
    cp_rect("display", &a);
    SendMessageA(tab, TCM_ADJUSTRECT, TRUE, (LPARAM)&a);
    cp_rect("window of the display", &a);
    cp_geometry(tab);
}

static void tab_hit(int x, int y) {
    TCHITTESTINFO h;
    LRESULT r;
    h.pt.x = x;
    h.pt.y = y;
    h.flags = 0x7777;
    r = SendMessageA(tab, TCM_HITTEST, 0, (LPARAM)&h);
    printf("    hit %d %d -> %d flags %x\n", x, y, (int)r, h.flags);
}

static void tab_picture(const char *tag) {
    int i, n = (int)SendMessageA(tab, TCM_GETITEMCOUNT, 0, 0);
    char name[24];
    RECT a;
    for (i = 0; i < n && i < 9; i++) {
        RECT r;
        if (!SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r)) continue;
        sprintf(name, "tab%d", i);
        cp_area(name, &r);
        sprintf(name, "image%d", i);
        cp_point(name, r.left + 6 + 8, (r.top + r.bottom) / 2);
    }
    GetClientRect(tab, &a);
    SendMessageA(tab, TCM_ADJUSTRECT, FALSE, (LPARAM)&a);
    cp_area("display", &a);
    cp_point("border", a.left - 3, a.top + 20);
    cp_paint(tab, tag);
}

static void insert(int i, const char *text, int image) {
    TCITEMA it;
    memset(&it, 0, sizeof it);
    it.mask = TCIF_TEXT | TCIF_IMAGE | TCIF_PARAM;
    it.pszText = (LPSTR)text;
    it.iImage = image;
    it.lParam = 500 + i;
    SENDP(tab, TCM_INSERTITEMA, i, &it);
}

static void click_tab(int i) {
    RECT r;
    SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
    cp_click(tab, (r.left + r.right) / 2, (r.top + r.bottom) / 2, 0);
}

static void one(const char *name, DWORD style, int count) {
    static const char *names[9] = {"General", "Advanced settings", "Images", "Four", "Five", "Six", "Seven", "Eight", "Nine"};
    int i;
    cp_section(name);
    tab = cp_create("tab", 0, WC_TABCONTROLA, "", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | style, 10, 10, 300, 150, 500);
    tab_misc();
    SENDPH(tab, TCM_SETIMAGELIST, 0, cp_imagelist(16, 16, "images"));
    for (i = 0; i < count; i++) insert(i, names[i], i == 1 ? -1 : i % 3);
    cp_flush();
    tab_misc();
    tab_hit(5, 5);
    tab_hit(30, 10);
    tab_hit(100, 10);
    tab_hit(150, 100);
    tab_hit(295, 5);
    tab_picture("plain");
    click_tab(2);
    tab_misc();
    tab_picture("tab 2 clicked");
    cp_refuse_code = TCN_SELCHANGING;
    click_tab(0);
    cp_refuse_code = 0;
    tab_misc();
    SEND(tab, TCM_SETCURSEL, 1, 0);
    tab_misc();
    cp_focus(tab);
    cp_key(tab, VK_RIGHT);
    cp_key(tab, VK_LEFT);
    tab_misc();
    SEND(tab, TCM_SETCURFOCUS, 0, 0);
    tab_misc();
    SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(70, 24));
    SEND(tab, TCM_SETPADDING, 0, MAKELPARAM(10, 5));
    cp_flush();
    tab_misc();
    SEND(tab, TCM_DELETEITEM, 0, 0);
    tab_misc();
    cp_destroy(tab);
}

/* ---- Round 2238: rows, the scrolling up-down, sizes ---- */

/* Every tab's rectangle on one line, with the rows and the display. */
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
    printf(" display %ld,%ld,%ld,%ld\n", a.left, a.top, a.right, a.bottom);
}

static BOOL CALLBACK child_line(HWND h, LPARAM l) {
    char cls[64];
    RECT r;
    (void)l;
    GetClassNameA(h, cls, sizeof cls);
    GetWindowRect(h, &r);
    MapWindowPoints(NULL, tab, (POINT *)&r, 2);
    printf("    child %s id %d at %ld,%ld,%ld,%ld visible %d\n", cls, GetDlgCtrlID(h), r.left, r.top, r.right, r.bottom, IsWindowVisible(h) != 0);
    return TRUE;
}

static void children(void) {
    printf("    children:\n");
    EnumChildWindows(tab, child_line, 0);
}

static void insert_text(int i, const char *text) {
    TCITEMA it;
    memset(&it, 0, sizeof it);
    it.mask = TCIF_TEXT;
    it.pszText = (LPSTR)text;
    SendMessageA(tab, TCM_INSERTITEMA, i, (LPARAM)&it);
}

/* Twelve tabs put in one by one, each selected in turn, then taken out
   from the front. */
static int name_set;

static void grown(const char *name, DWORD style, int width, int images) {
    static const char *names_a[12] = {"One", "Second tab", "Three", "A much longer fourth", "5", "Sixth", "Seven of them", "Eight", "Ninth tab here", "Ten", "Eleven", "Twelve tabs"};
    static const char *names_b[12] = {"Alpha", "Be", "A considerably longer label", "Delta four", "E", "Foxtrot", "Golf course", "Hotel California", "India", "Juliet and Romeo", "Kilo", "Lima beans"};
    static const char *names_c[12] = {"Wide label one", "Wide label number two", "Three", "Wide label four", "Five", "Six", "Wide label seven", "Eight", "Nine", "Wide label ten", "Eleven", "Twelve"};
    const char **names = name_set == 2 ? names_c : name_set == 1 ? names_b : names_a;
    char what[40];
    int i;
    cp_section(name);
    tab = cp_create("tab", 0, WC_TABCONTROLA, "", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style, 10, 10, width, 150, 500);
    if (images) SendMessageA(tab, TCM_SETIMAGELIST, 0, (LPARAM)cp_imagelist(16, 16, "images"));
    for (i = 0; i < 12; i++) {
        if (images) {
            TCITEMA it;
            memset(&it, 0, sizeof it);
            it.mask = TCIF_TEXT | TCIF_IMAGE;
            it.pszText = (LPSTR)names[i];
            it.iImage = i % 4 == 3 ? -1 : i % 3;
            SendMessageA(tab, TCM_INSERTITEMA, i, (LPARAM)&it);
        } else {
            insert_text(i, names[i]);
        }
        sprintf(what, "inserted %d", i);
        rows_line(what);
    }
    children();
    for (i = 0; i < 12; i++) {
        SendMessageA(tab, TCM_SETCURSEL, i, 0);
        sprintf(what, "selected %d", i);
        rows_line(what);
    }
    SendMessageA(tab, TCM_SETCURSEL, 0, 0);
    rows_line("selected 0 again");
    SetWindowPos(tab, NULL, 0, 0, width + 100, 150, SWP_NOMOVE | SWP_NOZORDER);
    rows_line("100 wider");
    SetWindowPos(tab, NULL, 0, 0, width, 150, SWP_NOMOVE | SWP_NOZORDER);
    rows_line("as before");
    for (i = 0; i < 12; i++) {
        SendMessageA(tab, TCM_DELETEITEM, 0, 0);
        sprintf(what, "deleted %d", i);
        rows_line(what);
    }
    cp_destroy(tab);
}

/* A row of buttons too long for the control: its up-down, focus and
   selection as keys, clicks and messages move them. */
static void scrolled(const char *name, DWORD style) {
    int i;
    cp_section(name);
    tab = cp_create("tab", 0, WC_TABCONTROLA, "", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | style, 10, 10, 200, 100, 500);
    for (i = 0; i < 6; i++) {
        char text[16];
        sprintf(text, "Tab %d", i);
        insert_text(i, text);
    }
    cp_flush();
    rows_line("six");
    children();
    SEND(tab, TCM_SETCURFOCUS, 4, 0);
    rows_line("focus 4");
    children();
    SEND(tab, TCM_SETCURSEL, 5, 0);
    rows_line("selected 5");
    SEND(tab, TCM_SETCURSEL, 0, 0);
    rows_line("selected 0");
    SEND(tab, TCM_SETCURSEL, -1, 0);
    rows_line("selected -1");
    SEND(tab, TCM_SETCURFOCUS, 2, 0);
    rows_line("focus 2");
    cp_focus(tab);
    cp_key(tab, VK_RIGHT);
    rows_line("right");
    cp_key(tab, VK_SPACE);
    rows_line("space");
    cp_key(tab, VK_END);
    rows_line("end");
    cp_key(tab, VK_HOME);
    rows_line("home");
    click_tab(1);
    rows_line("tab 1 clicked");
    cp_click(tab, 5, 80, 0);
    rows_line("the display clicked");
    cp_click(tab, 30, 10, 1);
    rows_line("right click");
    SEND(tab, TCM_DELETEITEM, 1, 0);
    rows_line("1 deleted");
    SEND(tab, TCM_DELETEITEM, 3, 0);
    rows_line("3 deleted");
    SEND(tab, TCM_DELETEALLITEMS, 0, 0);
    rows_line("all deleted");
    cp_destroy(tab);
}

/* TCM_SETITEMSIZE's answers and what the sizes do. */
static void sizes(const char *name, DWORD style) {
    int i;
    cp_section(name);
    tab = cp_create("tab", 0, WC_TABCONTROLA, "", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style, 10, 10, 300, 150, 500);
    {
        HFONT f = (HFONT)SendMessageA(tab, WM_GETFONT, 0, 0);
        LOGFONTA lf;
        memset(&lf, 0, sizeof lf);
        if (f && GetObjectA(f, sizeof lf, &lf)) printf("    font '%s' height %ld weight %ld\n", lf.lfFaceName, lf.lfHeight, lf.lfWeight);
        else printf("    font %s\n", f ? "not a font" : "none");
    }
    SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(50, 30));
    SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(60, 0));
    SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(0, 20));
    SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(0, 0));
    for (i = 0; i < 3; i++) insert_text(i, i == 1 ? "A longer one" : "Tab");
    rows_line("three");
    SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(80, 28));
    rows_line("80 x 28");
    SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(0, 0));
    rows_line("0 x 0");
    SEND(tab, TCM_SETMINTABWIDTH, 0, 90);
    rows_line("least 90");
    SEND(tab, TCM_SETCURSEL, 7, 0);
    SEND(tab, TCM_SETCURSEL, -1, 0);
    rows_line("none selected");
    SEND(tab, TCM_SETCURFOCUS, 7, 0);
    SEND(tab, TCM_SETCURFOCUS, -1, 0);
    rows_line("no focus");
    SEND(tab, TCM_SETCURFOCUS, 1, 0);
    rows_line("focus 1");
    SEND(tab, TCM_DELETEITEM, 2, 0);
    rows_line("2 deleted");
    SEND(tab, TCM_DELETEITEM, 0, 0);
    rows_line("0 deleted");
    SEND(tab, TCM_DELETEITEM, 0, 0);
    rows_line("the last deleted");
    cp_destroy(tab);
}

int main(void) {
    cp_init("tab2222");
    one("plain", 0, 3);
    one("buttons", TCS_BUTTONS, 3);
    one("multiline", TCS_MULTILINE, 9);
    one("fixed width", TCS_FIXEDWIDTH, 3);
    one("bottom", TCS_BOTTOM, 3);
    grown("grown multiline", TCS_MULTILINE, 300, 0);
    grown("grown multiline ragged", TCS_MULTILINE | TCS_RAGGEDRIGHT, 300, 0);
    grown("grown multiline 200 wide", TCS_MULTILINE, 200, 0);
    grown("grown multiline images", TCS_MULTILINE, 300, 1);
    grown("grown multiline buttons", TCS_MULTILINE | TCS_BUTTONS, 300, 0);
    grown("grown multiline fixed width", TCS_MULTILINE | TCS_FIXEDWIDTH, 300, 0);
    grown("grown multiline bottom", TCS_MULTILINE | TCS_BOTTOM, 300, 0);
    grown("grown one row", 0, 300, 0);
    grown("grown buttons", TCS_BUTTONS, 300, 0);
    scrolled("scrolled buttons", TCS_BUTTONS);
    scrolled("scrolled flat buttons", TCS_BUTTONS | TCS_FLATBUTTONS);
    scrolled("scrolled tabs", 0);
    sizes("sizes", 0);
    sizes("sizes fixed width", TCS_FIXEDWIDTH);
    sizes("sizes buttons", TCS_BUTTONS);
    grown("grown multiline 250 wide", TCS_MULTILINE, 250, 0);
    grown("grown multiline 350 wide", TCS_MULTILINE, 350, 0);
    grown("grown multiline 400 wide", TCS_MULTILINE, 400, 0);
    grown("grown multiline 450 wide", TCS_MULTILINE, 450, 0);
    grown("grown multiline 500 wide", TCS_MULTILINE, 500, 0);
    grown("grown multiline ragged 500 wide", TCS_MULTILINE | TCS_RAGGEDRIGHT, 500, 0);
    name_set = 1;
    grown("grown b ragged 300 wide", TCS_MULTILINE | TCS_RAGGEDRIGHT, 300, 0);
    grown("grown b 250 wide", TCS_MULTILINE, 250, 0);
    grown("grown b 300 wide", TCS_MULTILINE, 300, 0);
    grown("grown b 350 wide", TCS_MULTILINE, 350, 0);
    grown("grown b 400 wide", TCS_MULTILINE, 400, 0);
    grown("grown b 500 wide", TCS_MULTILINE, 500, 0);
    name_set = 2;
    grown("grown c ragged 300 wide", TCS_MULTILINE | TCS_RAGGEDRIGHT, 300, 0);
    grown("grown c 250 wide", TCS_MULTILINE, 250, 0);
    grown("grown c 300 wide", TCS_MULTILINE, 300, 0);
    grown("grown c 350 wide", TCS_MULTILINE, 350, 0);
    grown("grown c 400 wide", TCS_MULTILINE, 400, 0);
    grown("grown c 500 wide", TCS_MULTILINE, 500, 0);
    name_set = 0;
    cp_done();
    return 0;
}
