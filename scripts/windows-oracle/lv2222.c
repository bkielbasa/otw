/* lv2222.c: a list view, state by state, for the three-way comparison
   of #2222 (ctl2222.h; threeway.py).

   - report: three columns, a small image list, four items (one with
     I_IMAGECALLBACK, one with LPSTR_TEXTCALLBACK, a subitem callback);
     the header, every item's and subitem's rectangles, hit tests, a
     picture; a selection set, the focus, keys, clicks, custom draw in
     three modes, full-row select and grid lines, column autosize, 20
     items scrolled, deletions;
   - icon, smallicon, list: five items in each view (large and small
     image lists), rectangles, positions, spacing, hit tests, pictures,
     a key, LVM_SETITEMPOSITION and LVM_ARRANGE in icon view;
   - ownerdata: LVS_OWNERDATA with 100 items: rectangles, what it asks
     its parent while it paints, a selection, a key and a click.

   Built twice (ctl2222.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND list;

static void lv_item_rects(int count, int columns) {
    int i, s;
    for (i = 0; i < count; i++) {
        RECT b, ic, lb, sb;
        LRESULT r1, r2, r3, r4;
        b.left = LVIR_BOUNDS;
        r1 = SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&b);
        ic.left = LVIR_ICON;
        r2 = SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&ic);
        lb.left = LVIR_LABEL;
        r3 = SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&lb);
        sb.left = LVIR_SELECTBOUNDS;
        r4 = SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&sb);
        printf("    item %d bounds %d %ld %ld %ld %ld icon %d %ld %ld %ld %ld label %d %ld %ld %ld %ld select %d %ld %ld %ld %ld\n", i,
               (int)r1, b.left, b.top, b.right, b.bottom, (int)r2, ic.left, ic.top, ic.right, ic.bottom, (int)r3, lb.left, lb.top,
               lb.right, lb.bottom, (int)r4, sb.left, sb.top, sb.right, sb.bottom);
        for (s = 1; s < columns; s++) {
            RECT sbo, sic, sla;
            LRESULT q1, q2, q3;
            sbo.top = s;
            sbo.left = LVIR_BOUNDS;
            q1 = SendMessageA(list, LVM_GETSUBITEMRECT, i, (LPARAM)&sbo);
            sic.top = s;
            sic.left = LVIR_ICON;
            q2 = SendMessageA(list, LVM_GETSUBITEMRECT, i, (LPARAM)&sic);
            sla.top = s;
            sla.left = LVIR_LABEL;
            q3 = SendMessageA(list, LVM_GETSUBITEMRECT, i, (LPARAM)&sla);
            printf("    item %d sub %d bounds %d %ld %ld %ld %ld icon %d %ld %ld %ld %ld label %d %ld %ld %ld %ld\n", i, s, (int)q1,
                   sbo.left, sbo.top, sbo.right, sbo.bottom, (int)q2, sic.left, sic.top, sic.right, sic.bottom, (int)q3, sla.left,
                   sla.top, sla.right, sla.bottom);
        }
    }
}

static void lv_positions(int count) {
    int i;
    for (i = 0; i < count; i++) {
        POINT p = {-777, -777};
        LRESULT r = SendMessageA(list, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        printf("    item %d position %d %ld %ld\n", i, (int)r, p.x, p.y);
    }
}

static void lv_hit(int x, int y) {
    LVHITTESTINFO h;
    LRESULT r, rs;
    memset(&h, 0, sizeof h);
    h.pt.x = x;
    h.pt.y = y;
    r = SendMessageA(list, LVM_HITTEST, 0, (LPARAM)&h);
    printf("    hit %d %d -> %d flags %x item %d", x, y, (int)r, h.flags, h.iItem);
    memset(&h, 0, sizeof h);
    h.pt.x = x;
    h.pt.y = y;
    rs = SendMessageA(list, LVM_SUBITEMHITTEST, 0, (LPARAM)&h);
    printf(" subitem -> %d flags %x item %d sub %d\n", (int)rs, h.flags, h.iItem, h.iSubItem);
}

static void lv_states(int count) {
    int i;
    printf("    states");
    for (i = 0; i < count; i++) printf(" %x", (unsigned)SendMessageA(list, LVM_GETITEMSTATE, i, 0xFFFF));
    printf(" selected %d focused %d mark %d count %d\n", (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_SELECTED),
           (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED), (int)SendMessageA(list, LVM_GETSELECTIONMARK, 0, 0),
           (int)SendMessageA(list, LVM_GETSELECTEDCOUNT, 0, 0));
}

static void lv_misc(void) {
    RECT v;
    POINT o = {-777, -777};
    LRESULT r;
    LRESULT spacing = SendMessageA(list, LVM_GETITEMSPACING, FALSE, 0), spacing_small = SendMessageA(list, LVM_GETITEMSPACING, TRUE, 0);
    printf("    count %d per page %d top %d spacing %d %d small %d %d string width %d\n", (int)SendMessageA(list, LVM_GETITEMCOUNT, 0, 0),
           (int)SendMessageA(list, LVM_GETCOUNTPERPAGE, 0, 0), (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0), LOWORD(spacing),
           HIWORD(spacing), LOWORD(spacing_small), HIWORD(spacing_small),(int)SendMessageA(list, LVM_GETSTRINGWIDTHA, 0, (LPARAM) "Alpha"));
    memset(&v, 0, sizeof v);
    r = SendMessageA(list, LVM_GETVIEWRECT, 0, (LPARAM)&v);
    printf("    view rect %d %ld %ld %ld %ld", (int)r, v.left, v.top, v.right, v.bottom);
    r = SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o);
    printf(" origin %d %ld %ld\n", (int)r, o.x, o.y);
    cp_geometry(list);
}

/* Name the areas of a picture: each item's icon and label, and the
   middle of its icon. */
static void lv_areas(int count, int columns) {
    int i, s;
    char name[24];
    for (i = 0; i < count; i++) {
        RECT ic, lb;
        ic.left = LVIR_ICON;
        lb.left = LVIR_LABEL;
        if (!SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&ic)) continue;
        SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&lb);
        sprintf(name, "icon%d", i);
        cp_area(name, &ic);
        sprintf(name, "mid%d", i);
        cp_middle(name, &ic);
        sprintf(name, "label%d", i);
        cp_area(name, &lb);
        for (s = 1; s < columns; s++) {
            RECT sl;
            sl.top = s;
            sl.left = LVIR_LABEL;
            if (!SendMessageA(list, LVM_GETSUBITEMRECT, i, (LPARAM)&sl)) continue;
            sprintf(name, "sub%d.%d", i, s);
            cp_area(name, &sl);
        }
    }
}

static void lv_picture(const char *tag, int count, int columns) {
    lv_areas(count, columns);
    cp_paint(list, tag);
}

static void lv_insert(int i, const char *text, int image, LPARAM data) {
    LVITEMA it;
    memset(&it, 0, sizeof it);
    it.mask = LVIF_TEXT | LVIF_IMAGE | LVIF_PARAM;
    it.iItem = i;
    it.pszText = (LPSTR)text;
    it.iImage = image;
    it.lParam = data;
    SENDP(list, LVM_INSERTITEMA, 0, &it);
}

static void lv_subtext(int i, int s, const char *text) {
    LVITEMA it;
    memset(&it, 0, sizeof it);
    it.iSubItem = s;
    it.pszText = (LPSTR)text;
    SENDP(list, LVM_SETITEMTEXTA, i, &it);
}

static void lv_set_state(int i, UINT state, UINT mask) {
    LVITEMA it;
    memset(&it, 0, sizeof it);
    it.state = state;
    it.stateMask = mask;
    printf("  set state of %d to %x mask %x\n", i, state, mask);
    SENDP(list, LVM_SETITEMSTATE, i, &it);
}

static void lv_get_item(int i, int s) {
    LVITEMA it;
    char text[64];
    LRESULT r;
    memset(&it, 0, sizeof it);
    strcpy(text, "unset");
    it.mask = LVIF_TEXT | LVIF_IMAGE | LVIF_PARAM | LVIF_STATE;
    it.iItem = i;
    it.iSubItem = s;
    it.stateMask = 0xFFFF;
    it.pszText = text;
    it.cchTextMax = sizeof text;
    it.iImage = 77; /* left as it is, or written */
    printf("  get item %d sub %d\n", i, s);
    r = SendMessageA(list, LVM_GETITEMA, 0, (LPARAM)&it);
    printf("    -> %d text \"%s\" image %d param %ld state %x\n", (int)r, it.pszText == text ? text : "(its own)", it.iImage,
           (long)it.lParam, it.state);
}

static void column(int i, const char *text, int width, int fmt) {
    LVCOLUMNA c;
    memset(&c, 0, sizeof c);
    c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_FMT | LVCF_SUBITEM;
    c.fmt = fmt;
    c.cx = width;
    c.pszText = (LPSTR)text;
    c.iSubItem = i;
    SENDP(list, LVM_INSERTCOLUMNA, i, &c);
}

static void widths(int columns) {
    int i;
    printf("    widths");
    for (i = 0; i < columns; i++) printf(" %d", (int)SendMessageA(list, LVM_GETCOLUMNWIDTH, i, 0));
    printf("\n");
}

static void report(void) {
    HIMAGELIST smalls = cp_imagelist(16, 16, "small");
    HWND header;
    int i;
    static const char *names[20] = {"Alpha", "Beta", 0, "Delta", "Echo", "Foxtrot", "Golf", "Hotel", "India", "Juliett",
                                    "Kilo", "Lima", "Mike", "November", "Oscar", "Papa", "Quebec", "Romeo", "Sierra", "Tango"};
    cp_section("report");
    list = cp_create("list", WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS,
                     10, 10, 320, 200, 100);
    column(0, "Name", 100, LVCFMT_LEFT);
    column(1, "Size", 60, LVCFMT_RIGHT);
    column(2, "Type", 80, LVCFMT_LEFT);
    widths(3);
    header = (HWND)SENDH(list, LVM_GETHEADER, 0, 0);
    cp_handle(header, "lvheader");
    cp_geometry(header);
    printf("    header items %d\n", (int)SendMessageA(header, HDM_GETITEMCOUNT, 0, 0));
    for (i = 0; i < 3; i++) {
        RECT r;
        SendMessageA(header, HDM_GETITEMRECT, i, (LPARAM)&r);
        cp_rect("header item", &r);
    }
    SENDPH(list, LVM_SETIMAGELIST, LVSIL_SMALL, smalls);
    SENDH(list, LVM_GETIMAGELIST, LVSIL_SMALL, 0);
    lv_insert(0, "Alpha", 0, 100);
    lv_insert(1, "Beta", I_IMAGECALLBACK, 101);
    lv_insert(2, LPSTR_TEXTCALLBACKA, 2, 102);
    lv_insert(3, "Delta", 1, 103);
    lv_subtext(0, 1, "1 KB");
    lv_subtext(0, 2, "Text");
    lv_subtext(1, 1, "22 KB");
    lv_subtext(1, 2, "Image");
    lv_subtext(2, 1, LPSTR_TEXTCALLBACKA);
    lv_subtext(2, 2, "Folder");
    lv_subtext(3, 1, "333 KB");
    cp_flush();
    lv_misc();
    lv_item_rects(4, 3);
    lv_positions(4);
    lv_hit(5, 5);
    lv_hit(30, 8);
    lv_hit(30, 25);
    lv_hit(130, 25);
    lv_hit(250, 42);
    lv_hit(30, 150);
    lv_hit(400, 10);
    lv_get_item(1, 0);
    lv_get_item(2, 0);
    lv_get_item(2, 1);
    lv_get_item(3, 2);
    lv_states(4);
    lv_picture("plain", 4, 3);

    lv_set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    lv_states(4);
    lv_picture("selected", 4, 3);
    cp_focus(list);
    lv_picture("selected with focus", 4, 3);
    cp_key(list, VK_DOWN);
    lv_states(4);
    cp_key(list, VK_END);
    lv_states(4);
    cp_key(list, VK_HOME);
    lv_states(4);
    {
        RECT lb;
        lb.left = LVIR_LABEL;
        SendMessageA(list, LVM_GETITEMRECT, 3, (LPARAM)&lb);
        cp_click(list, (lb.left + lb.right) / 2, (lb.top + lb.bottom) / 2, 0);
        lv_states(4);
        cp_click(list, 30, 150, 0);
        lv_states(4);
        lb.left = LVIR_LABEL;
        SendMessageA(list, LVM_GETITEMRECT, 0, (LPARAM)&lb);
        cp_click(list, (lb.left + lb.right) / 2, (lb.top + lb.bottom) / 2, 1);
        lv_states(4);
    }
    cp_cd_mode = 1;
    lv_picture("custom draw every item", 4, 3);
    cp_cd_mode = 2;
    cp_cd_item = 2;
    lv_picture("custom draw item 2 coloured", 4, 3);
    cp_cd_mode = 0;
    cp_cd_item = -1;

    SEND(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES, LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES);
    SEND(list, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0);
    lv_item_rects(4, 3);
    lv_hit(250, 25);
    lv_picture("full row and grid lines", 4, 3);
    SEND(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES, 0);

    SEND(list, LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE);
    SEND(list, LVM_SETCOLUMNWIDTH, 1, LVSCW_AUTOSIZE_USEHEADER);
    SEND(list, LVM_SETCOLUMNWIDTH, 2, LVSCW_AUTOSIZE_USEHEADER);
    widths(3);
    SEND(list, LVM_SETCOLUMNWIDTH, 0, 100);
    SEND(list, LVM_SETCOLUMNWIDTH, 1, 60);
    SEND(list, LVM_SETCOLUMNWIDTH, 2, 80);

    for (i = 4; i < 20; i++) lv_insert(i, names[i], i % 3, 100 + i);
    cp_flush();
    lv_misc();
    SEND(list, LVM_ENSUREVISIBLE, 15, FALSE);
    lv_misc();
    SEND(list, LVM_SCROLL, 0, -1000);
    SEND(list, LVM_SCROLL, 0, 40);
    lv_misc();
    lv_item_rects(1, 1);
    lv_hit(30, 8);
    SEND(list, LVM_SCROLL, 0, -1000);
    lv_misc();

    SEND(list, LVM_DELETEITEM, 0, 0);
    lv_states(4);
    SEND(list, LVM_DELETECOLUMN, 1, 0);
    widths(2);
    SEND(list, LVM_DELETEALLITEMS, 0, 0);
    lv_misc();
    lv_picture("empty", 0, 2);
    cp_destroy(list);
}

static void views(void) {
    HIMAGELIST large = cp_imagelist(32, 32, "large"), smalls = cp_imagelist(16, 16, "small2");
    static const char *names[5] = {"Alpha", "Beta", "Charlie with a long name", "Delta", "Echo"};
    static const DWORD styles[3] = {LVS_ICON, LVS_SMALLICON, LVS_LIST};
    static const char *view_names[3] = {"icon", "smallicon", "list"};
    int v, i;
    list = cp_create("list", WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_ICON | LVS_AUTOARRANGE,
                     10, 10, 320, 200, 101);
    SENDPH(list, LVM_SETIMAGELIST, LVSIL_NORMAL, large);
    SENDPH(list, LVM_SETIMAGELIST, LVSIL_SMALL, smalls);
    for (i = 0; i < 5; i++) lv_insert(i, names[i], i % 3, 200 + i);
    for (v = 0; v < 3; v++) {
        cp_section(view_names[v]);
        if (v) {
            LONG style = GetWindowLongA(list, GWL_STYLE);
            printf("  style to %s\n", view_names[v]);
            SetWindowLongA(list, GWL_STYLE, (style & ~LVS_TYPEMASK) | styles[v]);
            cp_flush();
        }
        lv_misc();
        lv_item_rects(5, 1);
        lv_positions(5);
        lv_hit(10, 10);
        lv_hit(40, 20);
        lv_hit(40, 50);
        lv_hit(110, 20);
        lv_hit(200, 10);
        lv_hit(300, 180);
        lv_picture("plain", 5, 1);
        lv_set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
        cp_focus(list);
        lv_picture("item 1 selected with focus", 5, 1);
        cp_key(list, VK_RIGHT);
        lv_states(5);
        cp_key(list, VK_DOWN);
        lv_states(5);
        lv_set_state(-1, 0, LVIS_SELECTED | LVIS_FOCUSED);
        lv_states(5);
    }
    cp_section("icon positions");
    {
        LONG style = GetWindowLongA(list, GWL_STYLE);
        SetWindowLongA(list, GWL_STYLE, (style & ~(LVS_TYPEMASK | LVS_AUTOARRANGE)) | LVS_ICON);
        cp_flush();
        SEND(list, LVM_SETITEMPOSITION, 0, MAKELPARAM(150, 100));
        lv_positions(5);
        lv_item_rects(1, 1);
        SEND(list, LVM_ARRANGE, LVA_DEFAULT, 0);
        lv_positions(5);
        SEND(list, LVM_SETICONSPACING, 0, MAKELPARAM(90, 80));
        SEND(list, LVM_ARRANGE, LVA_DEFAULT, 0);
        lv_positions(5);
        lv_misc();
    }
    cp_destroy(list);
}

static void owner_data(void) {
    cp_section("ownerdata");
    list = cp_create("list", WS_EX_CLIENTEDGE, WC_LISTVIEWA, "",
                     WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS, 10, 10, 320, 200, 102);
    column(0, "Name", 120, LVCFMT_LEFT);
    column(1, "More", 80, LVCFMT_LEFT);
    SENDPH(list, LVM_SETIMAGELIST, LVSIL_SMALL, cp_imagelist(16, 16, "small3"));
    SEND(list, LVM_SETITEMCOUNT, 100, 0);
    cp_flush();
    lv_misc();
    lv_item_rects(3, 2);
    lv_get_item(5, 0);
    lv_get_item(5, 1);
    lv_hit(30, 25);
    lv_picture("plain", 3, 2);
    lv_set_state(-1, LVIS_SELECTED, LVIS_SELECTED);
    lv_states(3);
    lv_set_state(-1, 0, LVIS_SELECTED);
    lv_set_state(2, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    lv_states(3);
    cp_focus(list);
    cp_key(list, VK_DOWN);
    lv_states(4);
    {
        RECT lb;
        lb.left = LVIR_LABEL;
        SendMessageA(list, LVM_GETITEMRECT, 1, (LPARAM)&lb);
        cp_click(list, (lb.left + lb.right) / 2, (lb.top + lb.bottom) / 2, 0);
    }
    lv_states(4);
    lv_picture("item 1 selected", 3, 2);
    SEND(list, LVM_SETITEMCOUNT, 5, 0);
    lv_misc();
    lv_states(5);
    cp_destroy(list);
}

int main(void) {
    cp_init("lv2222");
    report();
    views();
    owner_data();
    cp_done();
    return 0;
}
