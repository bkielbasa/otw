/* lv2306.c: the list view's leftovers of the three-way comparison
   (#2306), more cases of what lv2222.c showed (ctl2222.h; threeway.py).

   - autosize: LVM_SETCOLUMNWIDTH with LVSCW_AUTOSIZE and
     LVSCW_AUTOSIZE_USEHEADER, of the first, a middle and the last
     column, in lists without a border, with WS_BORDER, with
     WS_EX_CLIENTEDGE and with both, with and without small images (16,
     32), a state list, check boxes and a vertical bar;
   - hits: LVM_HITTEST and LVM_SUBITEMHITTEST down the header's band and
     the first rows of a report, as made and scrolled by a row;
   - listview: LVS_LIST's count per page, view rectangle and origin with
     few and many items, with and without small images;
   - reportview: when a report's LVM_GETVIEWRECT follows its items;
   - places: where large and small icons are after a change of view
     (with and without LVS_AUTOARRANGE), LVM_SETITEMPOSITION, LVM_ARRANGE
     (LVA_DEFAULT, LVA_ALIGNLEFT, LVA_ALIGNTOP, LVA_SNAPTOGRID) and
     LVM_SETICONSPACING, with the origin and the view rectangle.

   Built twice (lv2306.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND list;
static int next_id = 300;

static void insert(int i, const char *text, int image) {
    LVITEMA it;
    memset(&it, 0, sizeof it);
    it.mask = LVIF_TEXT | LVIF_IMAGE;
    it.iItem = i;
    it.pszText = (LPSTR)text;
    it.iImage = image;
    SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&it);
}

static void subtext(int i, int s, const char *text) {
    LVITEMA it;
    memset(&it, 0, sizeof it);
    it.iSubItem = s;
    it.pszText = (LPSTR)text;
    SendMessageA(list, LVM_SETITEMTEXTA, i, (LPARAM)&it);
}

static void column(int i, const char *text, int width) {
    LVCOLUMNA c;
    memset(&c, 0, sizeof c);
    c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
    c.cx = width;
    c.pszText = (LPSTR)text;
    c.iSubItem = i;
    SendMessageA(list, LVM_INSERTCOLUMNA, i, (LPARAM)&c);
}

static int fitted(int col, int mode) {
    SendMessageA(list, LVM_SETCOLUMNWIDTH, col, mode);
    return (int)SendMessageA(list, LVM_GETCOLUMNWIDTH, col, 0);
}

static int client_width(void) {
    RECT c;
    GetClientRect(list, &c);
    return (int)c.right;
}

/* One list: its client's width, its texts' widths, and each column
   fitted to its items and to its header. */
static void fit(const char *name, DWORD ex, DWORD style, int images, int state, int checks, int items) {
    static const char *names[3] = {"Alpha", "Delta", "Mm"};
    int i, a0, h0, a1, h1, a2, h2, last;
    list = CreateWindowExA(ex, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | LVS_REPORT | style, 10, 10, 320, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    column(0, "Name", 40);
    column(1, "Kind of thing", 30);
    column(2, "Type", 30);
    if (images) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(images, images, ILC_COLOR24, 3, 1));
    if (state) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)ImageList_Create(state, state, ILC_COLOR24, 3, 1));
    if (checks) SendMessageA(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
    for (i = 0; i < items; i++) {
        insert(i, names[i % 3], 0);
        subtext(i, 1, "x");
        subtext(i, 2, "A longer text here");
    }
    cp_flush();
    printf("  %s: client %d strings %d %d %d %d %d %d", name, client_width(), (int)SendMessageA(list, LVM_GETSTRINGWIDTHA, 0, (LPARAM) "Alpha"),
           (int)SendMessageA(list, LVM_GETSTRINGWIDTHA, 0, (LPARAM) "x"), (int)SendMessageA(list, LVM_GETSTRINGWIDTHA, 0, (LPARAM) "A longer text here"),
           (int)SendMessageA(list, LVM_GETSTRINGWIDTHA, 0, (LPARAM) "Name"), (int)SendMessageA(list, LVM_GETSTRINGWIDTHA, 0, (LPARAM) "Kind of thing"),
           (int)SendMessageA(list, LVM_GETSTRINGWIDTHA, 0, (LPARAM) "Type"));
    a0 = fitted(0, LVSCW_AUTOSIZE);
    h0 = fitted(0, LVSCW_AUTOSIZE_USEHEADER);
    a1 = fitted(1, LVSCW_AUTOSIZE);
    h1 = fitted(1, LVSCW_AUTOSIZE_USEHEADER);
    a2 = fitted(2, LVSCW_AUTOSIZE);
    h2 = fitted(2, LVSCW_AUTOSIZE_USEHEADER);
    printf(" fitted %d %d, %d %d, %d %d", a0, h0, a1, h1, a2, h2);
    SendMessageA(list, LVM_SETCOLUMNWIDTH, 0, 40);
    SendMessageA(list, LVM_SETCOLUMNWIDTH, 1, 30);
    last = fitted(2, LVSCW_AUTOSIZE_USEHEADER);
    printf(" last after 40 30: %d client %d", last, client_width());
    SendMessageA(list, LVM_SETCOLUMNWIDTH, 0, 200);
    SendMessageA(list, LVM_SETCOLUMNWIDTH, 1, 200);
    last = fitted(2, LVSCW_AUTOSIZE_USEHEADER);
    printf(" after 200 200: %d client %d\n", last, client_width());
    DestroyWindow(list);
    cp_flush();
}

static void autosize(void) {
    cp_section("autosize");
    fit("no border", 0, 0, 0, 0, 0, 3);
    fit("WS_BORDER", 0, WS_BORDER, 0, 0, 0, 3);
    fit("client edge", WS_EX_CLIENTEDGE, 0, 0, 0, 0, 3);
    fit("both", WS_EX_CLIENTEDGE, WS_BORDER, 0, 0, 0, 3);
    fit("client edge, 30 items", WS_EX_CLIENTEDGE, 0, 0, 0, 0, 30);
    fit("WS_BORDER, 30 items", 0, WS_BORDER, 0, 0, 0, 30);
    fit("small 16", WS_EX_CLIENTEDGE, 0, 16, 0, 0, 3);
    fit("small 32", WS_EX_CLIENTEDGE, 0, 32, 0, 0, 3);
    fit("state 16", WS_EX_CLIENTEDGE, 0, 0, 16, 0, 3);
    fit("small 16, state 16", WS_EX_CLIENTEDGE, 0, 16, 16, 0, 3);
    fit("check boxes", WS_EX_CLIENTEDGE, 0, 0, 0, 1, 3);
    fit("small 16, check boxes", WS_EX_CLIENTEDGE, 0, 16, 0, 1, 3);
    fit("no items", WS_EX_CLIENTEDGE, 0, 16, 0, 0, 0);
    fit("no header", WS_EX_CLIENTEDGE, LVS_NOCOLUMNHEADER, 16, 0, 0, 3);
}

/* LVM_HITTEST and LVM_SUBITEMHITTEST at x down from y 0: "y:item/flags
   item.sub/flags". */
static void hits_down(int x, int to) {
    int y;
    printf("    x %d:", x);
    for (y = 0; y < to; y++) {
        LVHITTESTINFO h;
        int r, flags;
        memset(&h, 0, sizeof h);
        h.pt.x = x;
        h.pt.y = y;
        r = (int)SendMessageA(list, LVM_HITTEST, 0, (LPARAM)&h);
        flags = h.flags;
        memset(&h, 0, sizeof h);
        h.pt.x = x;
        h.pt.y = y;
        SendMessageA(list, LVM_SUBITEMHITTEST, 0, (LPARAM)&h);
        printf(" %d:%d/%x %d.%d/%x", y, r, flags, h.iItem, h.iSubItem, h.flags);
    }
    printf("\n");
}

static void hits_of(const char *name, DWORD style, int images) {
    int i;
    RECT r;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | LVS_REPORT | style, 10, 10, 320, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    column(0, "Name", 100);
    column(1, "Size", 60);
    if (images) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(images, images, ILC_COLOR24, 3, 1));
    for (i = 0; i < 30; i++) {
        insert(i, "Alpha", 0);
        subtext(i, 1, "x");
    }
    cp_flush();
    r.left = LVIR_BOUNDS;
    SendMessageA(list, LVM_GETITEMRECT, 0, (LPARAM)&r);
    printf("  %s: item 0 at %ld to %ld\n", name, r.top, r.bottom);
    hits_down(5, (int)r.bottom + 3);
    hits_down(30, (int)r.bottom + 3);
    hits_down(130, (int)r.bottom + 3);
    SendMessageA(list, LVM_SCROLL, 0, r.bottom - r.top);
    printf("    scrolled, top %d\n", (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
    hits_down(30, (int)r.bottom + 3);
    SendMessageA(list, LVM_SCROLL, 0, 2 * (r.bottom - r.top));
    printf("    scrolled, top %d\n", (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
    hits_down(5, (int)r.bottom + 3);
    hits_down(130, (int)r.bottom + 3);
    DestroyWindow(list);
    cp_flush();
}

static void hits(void) {
    cp_section("hits");
    hits_of("images of 16", 0, 16);
    hits_of("no images", 0, 0);
    hits_of("no header", LVS_NOCOLUMNHEADER, 16);
}

static void view_line(const char *when) {
    RECT v, b;
    POINT o = {-777, -777};
    int r, ro, count = (int)SendMessageA(list, LVM_GETITEMCOUNT, 0, 0);
    memset(&v, 0, sizeof v);
    r = (int)SendMessageA(list, LVM_GETVIEWRECT, 0, (LPARAM)&v);
    ro = (int)SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o);
    memset(&b, 0, sizeof b);
    b.left = LVIR_BOUNDS;
    if (count) SendMessageA(list, LVM_GETITEMRECT, count - 1, (LPARAM)&b);
    printf("    %s: count %d per page %d top %d view %d %ld %ld %ld %ld origin %d %ld %ld column %d last %ld %ld %ld %ld client %d\n", when, count,
           (int)SendMessageA(list, LVM_GETCOUNTPERPAGE, 0, 0), (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0), r, v.left, v.top, v.right, v.bottom,
           ro, o.x, o.y, (int)SendMessageA(list, LVM_GETCOLUMNWIDTH, 0, 0), b.left, b.top, b.right, b.bottom, client_width());
}

static void list_of(const char *name, int height, int images, int items, const char *longest) {
    int i;
    char text[24];
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | LVS_LIST, 10, 10, 320, height, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    if (images) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(images, images, ILC_COLOR24, 3, 1));
    for (i = 0; i < items; i++) {
        sprintf(text, "Item %d", i);
        insert(i, i == 2 && longest ? longest : text, 0);
    }
    cp_flush();
    printf("  %s\n", name);
    view_line("as made");
    if (items > 12) {
        SendMessageA(list, LVM_SCROLL, 1, 0);
        view_line("scrolled a column");
    }
    SendMessageA(list, LVM_SETCOLUMNWIDTH, 0, 70);
    view_line("column 70");
    DestroyWindow(list);
    cp_flush();
}

static void listview(void) {
    cp_section("listview");
    list_of("5 items, images of 16", 200, 16, 5, "Charlie with a long name");
    list_of("5 items, no images", 200, 0, 5, "Charlie with a long name");
    list_of("5 short items", 200, 16, 5, 0);
    list_of("12 items", 200, 16, 12, 0);
    list_of("30 items", 200, 16, 30, 0);
    list_of("30 items, 110 high", 110, 16, 30, 0);
    list_of("30 items, 100 high, no images", 100, 0, 30, 0);
    list_of("no items", 200, 16, 0, 0);
    list_of("3 items, 60 high", 60, 16, 3, 0);
}

static void reportview(void) {
    int i;
    LVITEMA it;
    cp_section("reportview");
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | LVS_REPORT, 10, 10, 320, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    column(0, "Name", 100);
    column(1, "Size", 60);
    view_line("no items");
    for (i = 0; i < 4; i++) insert(i, "Alpha", 0);
    view_line("4 items");
    for (i = 4; i < 7; i++) insert(i, "Alpha", 0);
    view_line("7 items");
    cp_flush();
    view_line("after the messages");
    insert(7, "Alpha", 0);
    cp_flush();
    view_line("8 items, after the messages");
    SendMessageA(list, LVM_DELETEITEM, 0, 0);
    view_line("one deleted");
    SendMessageA(list, LVM_UPDATE, 0, 0);
    view_line("LVM_UPDATE");
    memset(&it, 0, sizeof it);
    it.pszText = (LPSTR) "A longer label of item 1";
    SendMessageA(list, LVM_SETITEMTEXTA, 1, (LPARAM)&it);
    view_line("a label set");
    SendMessageA(list, LVM_SETCOLUMNWIDTH, 0, 150);
    view_line("column 150");
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    view_line("small images");
    SetWindowPos(list, NULL, 0, 0, 300, 100, SWP_NOMOVE | SWP_NOZORDER);
    view_line("300 x 100");
    SendMessageA(list, LVM_SCROLL, 0, 40);
    view_line("scrolled");
    SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0);
    view_line("LVM_ARRANGE");
    SendMessageA(list, LVM_SETITEMCOUNT, 7, 0);
    view_line("LVM_SETITEMCOUNT");
    SendMessageA(list, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
    view_line("WM_SETFONT");
    SendMessageA(list, LVM_SORTITEMS, 0, 0);
    view_line("LVM_SORTITEMS of no function");
    SendMessageA(list, LVM_DELETEALLITEMS, 0, 0);
    view_line("none");
    for (i = 0; i < 2; i++) insert(i, "Alpha", 0);
    view_line("2 items");
    {
        LONG style = GetWindowLongA(list, GWL_STYLE);
        SetWindowLongA(list, GWL_STYLE, (style & ~LVS_TYPEMASK) | LVS_LIST);
        SetWindowLongA(list, GWL_STYLE, (style & ~LVS_TYPEMASK) | LVS_REPORT);
    }
    view_line("to the list view and back");
    DestroyWindow(list);
    cp_flush();
}

static void places(const char *when) {
    int i, count = (int)SendMessageA(list, LVM_GETITEMCOUNT, 0, 0);
    RECT v;
    POINT o = {-777, -777};
    int r, ro;
    LRESULT spacing = SendMessageA(list, LVM_GETITEMSPACING, FALSE, 0), small_spacing = SendMessageA(list, LVM_GETITEMSPACING, TRUE, 0);
    printf("    %s:", when);
    for (i = 0; i < count; i++) {
        POINT p = {-777, -777};
        SendMessageA(list, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        printf(" %ld,%ld", p.x, p.y);
    }
    memset(&v, 0, sizeof v);
    r = (int)SendMessageA(list, LVM_GETVIEWRECT, 0, (LPARAM)&v);
    ro = (int)SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o);
    printf(" view %d %ld %ld %ld %ld origin %d %ld %ld spacing %d %d small %d %d\n", r, v.left, v.top, v.right, v.bottom, ro, o.x, o.y,
           LOWORD(spacing), HIWORD(spacing), LOWORD(small_spacing), HIWORD(small_spacing));
}

static void to_view(DWORD view, DWORD keep_auto) {
    LONG style = GetWindowLongA(list, GWL_STYLE);
    style &= ~LVS_TYPEMASK;
    if (!keep_auto) style &= ~LVS_AUTOARRANGE;
    SetWindowLongA(list, GWL_STYLE, style | view);
    cp_flush();
}

static void icons_of(const char *name, DWORD style, int items, int width) {
    static const char *names[5] = {"Alpha", "Beta", "Charlie", "Delta", "Echo"};
    int i;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | style, 10, 10, width, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)ImageList_Create(32, 32, ILC_COLOR24, 3, 1));
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    for (i = 0; i < items; i++) insert(i, names[i % 5], 0);
    cp_flush();
    printf("  %s\n", name);
    places("as made");
}

static void end_list(void) {
    DestroyWindow(list);
    cp_flush();
}

static void positions(void) {
    cp_section("places");
    icons_of("small icons to large and back", LVS_SMALLICON, 5, 320);
    to_view(LVS_ICON, 0);
    places("large");
    to_view(LVS_SMALLICON, 0);
    places("small");
    end_list();

    icons_of("small icons, 8 in 400, to large and back", LVS_SMALLICON, 8, 400);
    to_view(LVS_ICON, 0);
    places("large");
    to_view(LVS_SMALLICON, 0);
    places("small");
    to_view(LVS_LIST, 0);
    to_view(LVS_ICON, 0);
    places("large through the list view");
    end_list();

    icons_of("large icons to small and back", LVS_ICON, 5, 320);
    to_view(LVS_SMALLICON, 0);
    places("small");
    to_view(LVS_ICON, 0);
    places("large");
    to_view(LVS_REPORT, 0);
    to_view(LVS_SMALLICON, 0);
    places("small through the report view");
    end_list();

    icons_of("large icons, an item moved, to small and back", LVS_ICON, 5, 320);
    SendMessageA(list, LVM_SETITEMPOSITION, 1, MAKELPARAM(150, 100));
    places("item 1 to 150,100");
    to_view(LVS_SMALLICON, 0);
    places("small");
    to_view(LVS_ICON, 0);
    places("large");
    end_list();

    icons_of("LVS_AUTOARRANGE small icons to the list view and large", LVS_SMALLICON | LVS_AUTOARRANGE, 5, 320);
    to_view(LVS_LIST, 1);
    to_view(LVS_ICON, 1);
    places("large, LVS_AUTOARRANGE kept");
    to_view(LVS_SMALLICON, 1);
    places("small");
    to_view(LVS_LIST, 1);
    to_view(LVS_ICON, 0);
    places("large, LVS_AUTOARRANGE taken away with the view");
    end_list();

    icons_of("LVS_AUTOARRANGE large icons, then small without it", LVS_ICON | LVS_AUTOARRANGE, 5, 320);
    to_view(LVS_SMALLICON, 0);
    places("small");
    to_view(LVS_ICON, 0);
    places("large");
    end_list();

    icons_of("large icons arranged", LVS_ICON, 5, 320);
    SendMessageA(list, LVM_SETITEMPOSITION, 0, MAKELPARAM(150, 100));
    places("item 0 to 150,100");
    SendMessageA(list, LVM_ARRANGE, LVA_SNAPTOGRID, 0);
    places("LVA_SNAPTOGRID");
    SendMessageA(list, LVM_SETITEMPOSITION, 3, MAKELPARAM(10, 130));
    places("item 3 to 10,130");
    SendMessageA(list, LVM_ARRANGE, LVA_ALIGNTOP, 0);
    places("LVA_ALIGNTOP");
    SendMessageA(list, LVM_SETITEMPOSITION, 2, MAKELPARAM(200, 90));
    SendMessageA(list, LVM_ARRANGE, LVA_ALIGNLEFT, 0);
    places("item 2 to 200,90, LVA_ALIGNLEFT");
    SendMessageA(list, LVM_SETITEMPOSITION, 4, MAKELPARAM(5, 5));
    SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0);
    places("item 4 to 5,5, LVA_DEFAULT");
    SendMessageA(list, LVM_SETICONSPACING, 0, MAKELPARAM(90, 80));
    places("spacing 90 x 80");
    SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0);
    places("LVA_DEFAULT");
    SendMessageA(list, LVM_SETITEMPOSITION, 0, MAKELPARAM(400, 300));
    places("item 0 to 400,300");
    SendMessageA(list, LVM_SETITEMPOSITION, 1, MAKELPARAM(-50, -40));
    places("item 1 to -50,-40");
    SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0);
    places("LVA_DEFAULT");
    end_list();

    icons_of("LVS_AUTOARRANGE large icons", LVS_ICON | LVS_AUTOARRANGE, 5, 320);
    SendMessageA(list, LVM_SETITEMPOSITION, 0, MAKELPARAM(150, 100));
    places("item 0 to 150,100");
    SendMessageA(list, LVM_SETICONSPACING, 0, MAKELPARAM(90, 80));
    places("spacing 90 x 80");
    SendMessageA(list, LVM_SETITEMPOSITION, 4, MAKELPARAM(5, 5));
    places("item 4 to 5,5");
    end_list();

    icons_of("small icons arranged", LVS_SMALLICON, 5, 320);
    SendMessageA(list, LVM_SETITEMPOSITION, 0, MAKELPARAM(150, 100));
    places("item 0 to 150,100");
    SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0);
    places("LVA_DEFAULT");
    end_list();
}

int main(void) {
    cp_init("lv2306");
    autosize();
    hits();
    listview();
    reportview();
    positions();
    cp_done();
    return 0;
}
