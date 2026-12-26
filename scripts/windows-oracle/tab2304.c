/* tab2304.c: what tab2222.c left open about a tab control (#2304), on
   ctl2222.h and ctl2304.h.

   - pictures: three tabs with images (one without), 300 x 150, in seven
     styles: the strip of tabs pixel by pixel with tab 0 selected and
     with tab 1 selected and focused, the body's bottom corners,
     TCM_HITTEST along the tabs; the font a control starts with;
   - owner draw: TCS_OWNERDRAWFIXED in four styles: the rectangles, the
     hits, WM_DRAWITEM's fields, the picture;
   - rows: a multiline control's rows as tabs are selected out of order,
     after a resize, an insert and a delete;
   - button scroll: a row of twelve buttons scrolled by TCM_SETCURSEL,
     TCM_SETCURFOCUS and the up-down in turn; TCS_BUTTONS |
     TCS_FIXEDWIDTH buttons that do not fit;
   - more rows: twelve tabs of three sets of labels in widths from 360 to
     440, taken out from the front.

   Built twice (ctl2304.yml): without a manifest (version 5) and with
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

/* Every tab's rectangle on one line, with the rows, the display area
   and the up-down's position (-1: none shown). */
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

/* The rows of the tabs' strip: from 4 above the highest tab to 6 below
   the lowest. */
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

static int middle_y(int i) {
    RECT r;
    SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
    return (r.top + r.bottom) / 2;
}

/* ---- pictures ---- */

static void picture(const char *name, DWORD style, int images) {
    static const char *names[5] = {"General", "Advanced settings", "Images", "Four", "Five"};
    int i, count = (style & TCS_MULTILINE) ? 5 : 3;
    HFONT f;
    LOGFONTA lf;
    RECT c;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | style, 10, 10, 300, 150, 530);
    f = (HFONT)SendMessageA(tab, WM_GETFONT, 0, 0);
    memset(&lf, 0, sizeof lf);
    if (f && GetObjectA(f, sizeof lf, &lf))
        printf("    font '%s' height %ld weight %ld, the stock system font %d\n", lf.lfFaceName, lf.lfHeight, lf.lfWeight,
               f == (HFONT)GetStockObject(SYSTEM_FONT));
    else printf("    font %s\n", f ? "not a font" : "none");
    if (images) SendMessageA(tab, TCM_SETIMAGELIST, 0, (LPARAM)cp_imagelist(16, 16, "images"));
    for (i = 0; i < count; i++) insert(i, names[i], images ? (i == 1 ? -1 : i % 3) : -2);
    cp_flush();
    rows_line("made");
    sweep(middle_y(0));
    if (style & TCS_MULTILINE) sweep(middle_y(count - 1));
    strip("tab 0 selected");
    GetClientRect(tab, &c);
    if (style & TCS_BOTTOM) {
        cg_grid(tab, "the top left corner", 0, 0, 12, 12);
        cg_grid(tab, "the top right corner", c.right - 12, 0, c.right, 12);
    } else {
        cg_grid(tab, "the bottom left corner", 0, c.bottom - 12, 12, c.bottom);
        cg_grid(tab, "the bottom right corner", c.right - 12, c.bottom - 12, c.right, c.bottom);
    }
    SendMessageA(tab, TCM_SETCURSEL, 1, 0);
    cp_focus(tab);
    rows_line("tab 1 selected");
    strip("tab 1 selected with the focus");
    SetFocus(cp_parent);
    SendMessageA(tab, TCM_SETCURSEL, (WPARAM)-1, 0);
    strip("none selected");
    cg_drop(tab);
}

/* ---- owner draw ---- */

static void owner_draw(const char *name, DWORD style, int item_w, int item_h) {
    static const char *names[3] = {"General", "Advanced settings", "Images"};
    int i;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | TCS_OWNERDRAWFIXED | style, 10, 10, 300, 150, 531);
    if (item_w) SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(item_w, item_h));
    for (i = 0; i < 3; i++) insert(i, names[i], -2);
    cp_flush();
    rows_line("made");
    sweep(middle_y(0));
    cp_paint(tab, "tab 0 selected");
    strip("tab 0 selected");
    SendMessageA(tab, TCM_SETCURSEL, 1, 0);
    cp_focus(tab);
    rows_line("tab 1 selected");
    cp_paint(tab, "tab 1 selected with the focus");
    strip("tab 1 selected with the focus");
    SetFocus(cp_parent);
    SendMessageA(tab, TCM_SETIMAGELIST, 0, (LPARAM)cp_imagelist(16, 16, "images"));
    {
        TCITEMA it;
        memset(&it, 0, sizeof it);
        it.mask = TCIF_IMAGE;
        it.iImage = 1;
        SendMessageA(tab, TCM_SETITEMA, 0, (LPARAM)&it);
    }
    rows_line("tab 0 given an image");
    cp_paint(tab, "with an image");
    cg_drop(tab);
}

/* ---- rows ---- */

static void select_in_turn(const int *order, int count) {
    int i;
    char what[32];
    for (i = 0; i < count; i++) {
        SendMessageA(tab, TCM_SETCURSEL, order[i], 0);
        sprintf(what, "selected %d", order[i]);
        rows_line(what);
    }
}

static const char *names_a[12] = {"One", "Second tab", "Three", "A much longer fourth", "5", "Sixth", "Seven of them", "Eight", "Ninth tab here", "Ten", "Eleven", "Twelve tabs"};
static const char *names_b[12] = {"Alpha", "Be", "A considerably longer label", "Delta four", "E", "Foxtrot", "Golf course", "Hotel California", "India", "Juliet and Romeo", "Kilo", "Lima beans"};
static const char *names_c[12] = {"Wide label one", "Wide label number two", "Three", "Wide label four", "Five", "Six", "Wide label seven", "Eight", "Nine", "Wide label ten", "Eleven", "Twelve"};

static void rows(const char *name, DWORD style, int width, int count) {
    static const int order9[8] = {0, 5, 2, 0, 8, 3, 1, 6};
    static const int order12[8] = {0, 9, 4, 11, 2, 7, 0, 5};
    static const char *names9[9] = {"General", "Advanced settings", "Images", "Four", "Five", "Six", "Seven", "Eight", "Nine"};
    int i;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | TCS_MULTILINE | style, 10, 10, width, 150, 532);
    for (i = 0; i < count; i++) insert(i, count == 9 ? names9[i] : names_a[i], -2);
    rows_line("made");
    select_in_turn(count == 9 ? order9 : order12, 8);
    SetWindowPos(tab, NULL, 0, 0, width + 1, 150, SWP_NOMOVE | SWP_NOZORDER);
    rows_line("1 wider");
    SetWindowPos(tab, NULL, 0, 0, width, 150, SWP_NOMOVE | SWP_NOZORDER);
    rows_line("as before");
    select_in_turn(count == 9 ? order9 + 1 : order12 + 1, 3);
    insert(count, "New", -2);
    rows_line("one more");
    select_in_turn(count == 9 ? order9 + 4 : order12 + 4, 3);
    SendMessageA(tab, TCM_DELETEITEM, count, 0);
    rows_line("one fewer");
    cg_drop(tab);
}

/* ---- button scroll ---- */

static void press_updown(int next) {
    HWND u = FindWindowExA(tab, NULL, "msctls_updown32", NULL);
    RECT r;
    if (!u) return;
    GetClientRect(u, &r);
    PostMessageA(u, WM_LBUTTONUP, 0, MAKELPARAM(next ? r.right - 5 : 5, r.bottom / 2));
    SendMessageA(u, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(next ? r.right - 5 : 5, r.bottom / 2));
    cp_flush();
}

static void button_scroll(const char *name, DWORD style) {
    static const struct { char what; int tab; } steps[] = {{'s', 3}, {'s', 4}, {'u', 1}, {'s', 6}, {'u', 0}, {'s', 11}, {'s', 5}, {'s', 6}, {'f', 9},
                                                            {'s', 10}, {'u', 1}, {'f', 2}, {'s', 8}, {'s', 0}, {'f', 7}, {'s', 9}};
    int i;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | style, 10, 10, 300, 150, 533);
    for (i = 0; i < 12; i++) insert(i, names_a[i], -2);
    cp_flush();
    rows_line("made");
    for (i = 0; i < (int)(sizeof steps / sizeof steps[0]); i++) {
        char what[40];
        if (steps[i].what == 's') {
            SendMessageA(tab, TCM_SETCURSEL, steps[i].tab, 0);
            sprintf(what, "selected %d", steps[i].tab);
        } else if (steps[i].what == 'f') {
            SendMessageA(tab, TCM_SETCURFOCUS, steps[i].tab, 0);
            sprintf(what, "focus %d", steps[i].tab);
        } else {
            press_updown(steps[i].tab);
            sprintf(what, "up-down %s", steps[i].tab ? "next" : "previous");
        }
        cp_flush();
        rows_line(what);
    }
    cg_drop(tab);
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

static void fixed_buttons(const char *name, DWORD style, int width, int height, int item_w) {
    int i;
    cp_section(name);
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | style, 10, 10, width, height, 534);
    if (item_w) SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(item_w, 20));
    for (i = 0; i < 6; i++) {
        char text[16];
        sprintf(text, "Tab %d", i);
        insert(i, text, -2);
    }
    cp_flush();
    rows_line("six");
    printf("    children:\n");
    EnumChildWindows(tab, child_line, 0);
    SendMessageA(tab, TCM_SETCURSEL, 5, 0);
    rows_line("selected 5");
    cg_drop(tab);
}

/* ---- more rows ---- */

static void more_rows(int set, int width) {
    const char **names = set == 2 ? names_c : set == 1 ? names_b : names_a;
    char what[40];
    int i;
    cg_mark();
    tab = cg_create("tab", 0, WC_TABCONTROLA, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | TCS_MULTILINE, 10, 10, width, 150, 535);
    for (i = 0; i < 12; i++) insert(i, names[i], -2);
    sprintf(what, "set %c %d wide", "abc"[set], width);
    rows_line(what);
    for (i = 0; i < 11; i++) {
        SendMessageA(tab, TCM_DELETEITEM, 0, 0);
        sprintf(what, "set %c %d wide, %d left", "abc"[set], width, 11 - i);
        rows_line(what);
    }
    cg_drop(tab);
}

int main(void) {
    int set, width;
    cp_init("tab2304");
    picture("picture plain", 0, 1);
    picture("picture without images", 0, 0);
    picture("picture buttons", TCS_BUTTONS, 1);
    picture("picture flat buttons", TCS_BUTTONS | TCS_FLATBUTTONS, 1);
    picture("picture bottom", TCS_BOTTOM, 1);
    picture("picture fixed width", TCS_FIXEDWIDTH, 1);
    picture("picture fixed width without images", TCS_FIXEDWIDTH, 0);
    picture("picture multiline", TCS_MULTILINE, 1);
    picture("picture icon left", TCS_FIXEDWIDTH | TCS_FORCEICONLEFT, 1);
    picture("picture label left", TCS_FIXEDWIDTH | TCS_FORCELABELLEFT, 1);
    owner_draw("owner draw", 0, 0, 0);
    owner_draw("owner draw buttons", TCS_BUTTONS, 0, 0);
    owner_draw("owner draw fixed width", TCS_FIXEDWIDTH, 80, 30);
    owner_draw("owner draw multiline", TCS_MULTILINE, 0, 0);
    rows("rows of nine", 0, 300, 9);
    rows("rows of twelve", 0, 200, 12);
    rows("rows of nine at the bottom", TCS_BOTTOM, 300, 9);
    rows("rows of nine buttons", TCS_BUTTONS, 300, 9);
    button_scroll("button scroll", TCS_BUTTONS);
    button_scroll("flat button scroll", TCS_BUTTONS | TCS_FLATBUTTONS);
    button_scroll("tab scroll", 0);
    fixed_buttons("fixed buttons 200 x 100", TCS_BUTTONS | TCS_FIXEDWIDTH, 200, 100, 0);
    fixed_buttons("fixed buttons 120 x 28", TCS_BUTTONS | TCS_FIXEDWIDTH, 120, 28, 0);
    fixed_buttons("fixed buttons 120 x 28, 50 wide", TCS_BUTTONS | TCS_FIXEDWIDTH, 120, 28, 50);
    fixed_buttons("buttons 120 x 28", TCS_BUTTONS, 120, 28, 0);
    fixed_buttons("fixed tabs 120 x 28", TCS_FIXEDWIDTH, 120, 28, 0);
    cp_section("more rows");
    for (set = 0; set < 3; set++)
        for (width = 360; width <= 440; width += 10) more_rows(set, width);
    cp_done();
    return 0;
}
