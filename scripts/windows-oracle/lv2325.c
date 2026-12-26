/* lv2325.c: where a report list view draws LVS_EX_GRIDLINES' lines
   (#2325), and the list view's leftovers of the three-way comparison
   (#2326) (ctl2222.h; threeway.py).

   - grid: the list painted into a DIB (WM_ERASEBKGND, WM_PRINTCLIENT),
     every row of pixels as runs of colour classes ("W18 F1 W81": 18 of
     COLOR_WINDOW, 1 of COLOR_BTNFACE, ...), equal rows together: with
     and without images, a header, items, columns; scrolled down and
     across; an item selected with and without LVS_EX_FULLROWSELECT and
     the focus; a background colour; a column of no width; images of 32;
     the other views;
   - keys: where the arrow keys, Page Up and Page Down take the focus
     from each item of small icons, large icons and the list view, as
     arranged and at places of the probe's own;
   - selected: custom draw's item states in each view with and without
     LVS_SHOWSELALWAYS, no item selected and one, with and without the
     focus;
   - asks: what a list of LVS_OWNERDATA asks its parent (with the
     stateMask) for each message outside a paint, and for a paint at
     heights that show the last row whole and in part; what a list that
     keeps its items asks for LVM_GETITEMRECT's four rectangles and
     LVSCW_AUTOSIZE, with and without LVS_EX_FULLROWSELECT;
   - small: where small icons go after large ones (version 6), by the
     number of items and the list's width.

   Built twice (lv2325.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND list;
static int next_id = 400;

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

static void set_state(int i, UINT state, UINT mask) {
    LVITEMA it;
    memset(&it, 0, sizeof it);
    it.state = state;
    it.stateMask = mask;
    SendMessageA(list, LVM_SETITEMSTATE, i, (LPARAM)&it);
}

/* ---- grid ---- */

/* The list painted into a DIB that starts magenta, row by row as runs
   of colour classes; rows that are equal are printed once. Colours of
   no class (x) are listed after. */
static void dump(const char *tag) {
    static char prev[4096], line[4096];
    RECT cr;
    BITMAPINFO bi;
    DWORD *bits = 0;
    HDC dc;
    HBITMAP bm;
    HGDIOBJ old;
    COLORREF others[8];
    int w, h, x, y, first = 0, nothers = 0, i;
    RECT b;
    cp_flush();
    GetClientRect(list, &cr);
    w = cr.right;
    h = cr.bottom;
    memset(&b, 0, sizeof b);
    b.left = LVIR_BOUNDS;
    SendMessageA(list, LVM_GETITEMRECT, 0, (LPARAM)&b);
    printf("  grid %s %d x %d, item 0 at %ld %ld %ld %ld, top %d, ex %lx:\n", tag, w, h, b.left, b.top, b.right, b.bottom,
           (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0), (unsigned long)SendMessageA(list, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0));
    if (w <= 0 || h <= 0) return;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    dc = CreateCompatibleDC(NULL);
    bm = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    old = SelectObject(dc, bm);
    for (i = 0; i < w * h; i++) bits[i] = 0x00FF00FF;
    GdiFlush();
    SendMessageA(list, WM_ERASEBKGND, (WPARAM)dc, 0);
    SendMessageA(list, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    GdiFlush();
    prev[0] = 0;
    for (y = 0; y <= h; y++) {
        int n = 0, run = 0, cls = -1;
        line[0] = 0;
        for (x = 0; y < h && x <= w; x++) {
            int c = -2;
            if (x < w) {
                DWORD p = bits[y * w + x];
                COLORREF colour = RGB((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff);
                c = cp_class(colour);
                if (c == 14) {
                    for (i = 0; i < nothers; i++)
                        if (others[i] == colour) break;
                    if (i == nothers && nothers < 8) others[nothers++] = colour;
                }
            }
            if (c != cls) {
                if (run && n < 4000) n += sprintf(line + n, "%s%c%d", n ? " " : "", cp_letters[cls], run);
                cls = c;
                run = 0;
            }
            run++;
        }
        if (y == h || strcmp(line, prev)) {
            if (y > 0) printf("    y %d-%d: %s\n", first, y - 1, prev);
            first = y;
            strcpy(prev, line);
        }
    }
    if (nothers) {
        printf("    other colours:");
        for (i = 0; i < nothers; i++) printf(" %06lx", (unsigned long)others[i]);
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
}

/* A report of blank labels (no text pixels): columns of the widths
   given (-1: no such column), images of `images` (0: none). */
static void grid_list(const char *name, DWORD style, DWORD ex, int images, int items, int w0, int w1, int w2) {
    int i;
    printf("  list %s\n", name);
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | LVS_REPORT | style, 10, 10, 320, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    if (w0 >= 0) column(0, "", w0);
    if (w1 >= 0) column(1, "", w1);
    if (w2 >= 0) column(2, "", w2);
    if (images) {
        HIMAGELIST il = cp_imagelist(images, images, "grid images");
        SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)il);
    }
    SendMessageA(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex);
    for (i = 0; i < items; i++) {
        insert(i, "  ", i % 3);
        /* (A subitem never given a text is the parent's to give.) */
        if (w1 >= 0) subtext(i, 1, " ");
        if (w2 >= 0) subtext(i, 2, " ");
    }
    cp_flush();
}

static void end_list(void) {
    DestroyWindow(list);
    cp_flush();
}

/* The parent's custom drawing while a grid is painted: 1 answers
   CDRF_SKIPDEFAULT to the first stage; 2 asks for the last stage and
   fills the client's left 60 pixels there in the custom colour; 3
   answers CDRF_SKIPDEFAULT to every item. */
static int grid_cd;

static LRESULT grid_custom_draw(NMCUSTOMDRAW *cd) {
    if (grid_cd == 1 && cd->dwDrawStage == CDDS_PREPAINT) return CDRF_SKIPDEFAULT;
    if (grid_cd == 2 && cd->dwDrawStage == CDDS_PREPAINT) return CDRF_NOTIFYPOSTPAINT;
    if (grid_cd == 2 && cd->dwDrawStage == CDDS_POSTPAINT) {
        RECT r;
        HBRUSH b = CreateSolidBrush(CP_CUSTOM);
        SetRect(&r, 0, 0, 60, 500);
        FillRect(cd->hdc, &r, b);
        DeleteObject(b);
        return 0;
    }
    if (grid_cd == 3 && cd->dwDrawStage == CDDS_PREPAINT) return CDRF_NOTIFYITEMDRAW;
    if (grid_cd == 3 && cd->dwDrawStage == CDDS_ITEMPREPAINT) return CDRF_SKIPDEFAULT;
    return CDRF_DODEFAULT;
}

static void grid_custom(const char *tag, int mode) {
    grid_cd = mode;
    cp_cd_hook = grid_custom_draw;
    dump(tag);
    cp_cd_hook = 0;
    grid_cd = 0;
}

static void grid(void) {
    cp_section("grid");
    grid_list("images of 16, 3 items", 0, LVS_EX_GRIDLINES, 16, 3, 100, 60, 80);
    dump("as made");
    grid_custom("the first stage answered CDRF_SKIPDEFAULT", 1);
    grid_custom("the last stage fills the left 60 pixels", 2);
    grid_custom("every item answered CDRF_SKIPDEFAULT", 3);
    SendMessageA(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_GRIDLINES, 0);
    dump("the style taken away");
    end_list();

    grid_list("no images, 3 items", 0, LVS_EX_GRIDLINES, 0, 3, 100, 60, 80);
    dump("as made");
    end_list();

    grid_list("no header", LVS_NOCOLUMNHEADER, LVS_EX_GRIDLINES, 16, 3, 100, 60, 80);
    dump("as made");
    end_list();

    grid_list("no items", 0, LVS_EX_GRIDLINES, 16, 0, 100, 60, 80);
    dump("as made");
    end_list();

    grid_list("no columns", 0, LVS_EX_GRIDLINES, 16, 3, -1, -1, -1);
    dump("as made");
    end_list();

    grid_list("30 items", 0, LVS_EX_GRIDLINES, 16, 30, 100, 60, 80);
    dump("as made");
    SendMessageA(list, LVM_SCROLL, 0, 40);
    dump("scrolled down by 40");
    SendMessageA(list, LVM_SCROLL, 0, 5000);
    dump("scrolled to the end");
    end_list();

    grid_list("wide columns", 0, LVS_EX_GRIDLINES, 16, 3, 200, 200, 80);
    dump("as made");
    SendMessageA(list, LVM_SCROLL, 30, 0);
    dump("scrolled across by 30");
    SendMessageA(list, LVM_SCROLL, 5000, 0);
    dump("scrolled across to the end");
    end_list();

    grid_list("30 items, wide columns", 0, LVS_EX_GRIDLINES, 16, 30, 200, 200, 80);
    SendMessageA(list, LVM_SCROLL, 30, 40);
    dump("scrolled by 30, 40");
    end_list();

    grid_list("full row select", LVS_SHOWSELALWAYS, LVS_EX_GRIDLINES | LVS_EX_FULLROWSELECT, 16, 3, 100, 60, 80);
    set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    dump("item 1 selected, no focus");
    SetFocus(list);
    dump("item 1 selected, focus");
    SetFocus(cp_parent);
    end_list();

    grid_list("label select", LVS_SHOWSELALWAYS, LVS_EX_GRIDLINES, 16, 3, 100, 60, 80);
    set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    dump("item 1 selected, no focus");
    SetFocus(list);
    dump("item 1 selected, focus");
    SetFocus(cp_parent);
    end_list();

    grid_list("background colours", 0, LVS_EX_GRIDLINES, 16, 3, 100, 60, 80);
    SendMessageA(list, LVM_SETBKCOLOR, 0, (LPARAM)CP_CUSTOM);
    dump("LVM_SETBKCOLOR");
    SendMessageA(list, LVM_SETTEXTBKCOLOR, 0, (LPARAM)RGB(255, 0, 0));
    dump("LVM_SETTEXTBKCOLOR red");
    end_list();

    grid_list("a column of no width", 0, LVS_EX_GRIDLINES, 16, 3, 100, 0, 80);
    dump("as made");
    end_list();

    grid_list("images of 32", 0, LVS_EX_GRIDLINES, 32, 3, 100, 60, 80);
    dump("as made");
    end_list();

    grid_list("one column wider than the list", 0, LVS_EX_GRIDLINES, 0, 3, 400, -1, -1);
    dump("as made");
    end_list();

    grid_list("check boxes", 0, LVS_EX_GRIDLINES | LVS_EX_CHECKBOXES, 0, 3, 100, 60, 80);
    dump("as made");
    end_list();

    grid_list("to the other views", 0, LVS_EX_GRIDLINES, 16, 3, 100, 60, 80);
    {
        LONG style = GetWindowLongA(list, GWL_STYLE);
        SetWindowLongA(list, GWL_STYLE, (style & ~LVS_TYPEMASK) | LVS_LIST);
        dump("list view");
        SetWindowLongA(list, GWL_STYLE, (style & ~LVS_TYPEMASK) | LVS_SMALLICON);
        dump("small icons");
        SetWindowLongA(list, GWL_STYLE, (style & ~LVS_TYPEMASK) | LVS_REPORT);
        dump("report again");
    }
    end_list();
}

/* ---- keys ---- */

static void keys_list(const char *name, DWORD style, int width, int items, const POINT *at) {
    static const char *names[8] = {"Alpha", "Beta", "Charlie with a long name", "Delta", "Echo", "Fox", "Golf", "Hotel"};
    static const UINT keys[6] = {VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN, VK_PRIOR, VK_NEXT};
    int i, k;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | style, 10, 10, width, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)ImageList_Create(32, 32, ILC_COLOR24, 3, 1));
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    for (i = 0; i < items; i++) insert(i, names[i % 8], 0);
    cp_flush();
    if (at)
        for (i = 0; i < items; i++) SendMessageA(list, LVM_SETITEMPOSITION, i, MAKELPARAM(at[i].x, at[i].y));
    cp_flush();
    SetFocus(list);
    cp_flush();
    printf("  %s:", name);
    for (i = 0; i < items; i++) {
        POINT p = {-777, -777};
        SendMessageA(list, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        printf(" %ld,%ld", p.x, p.y);
    }
    printf("\n");
    for (i = 0; i < items; i++) {
        printf("    from %d:", i);
        for (k = 0; k < 6; k++) {
            set_state(-1, 0, LVIS_SELECTED | LVIS_FOCUSED);
            set_state(i, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
            SendMessageA(list, WM_KEYDOWN, keys[k], 1);
            SendMessageA(list, WM_KEYUP, keys[k], 0xC0000001);
            printf(" %d", (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED));
        }
        printf("\n");
    }
    SetFocus(cp_parent);
    end_list();
}

static void keys(void) {
    static const POINT small_at[6] = {{0, 0}, {130, 5}, {260, 0}, {60, 30}, {200, 40}, {10, 70}};
    static const POINT large_at[6] = {{21, 2}, {150, 20}, {250, 2}, {80, 90}, {200, 100}, {30, 150}};
    cp_section("keys");
    printf("  (left up right down prior next)\n");
    cp_real_paint++;
    keys_list("small icons, 5 in 320", LVS_SMALLICON, 320, 5, 0);
    keys_list("small icons, 8 in 400", LVS_SMALLICON, 400, 8, 0);
    keys_list("small icons, 6 at their own places", LVS_SMALLICON, 400, 6, small_at);
    keys_list("LVS_AUTOARRANGE small icons, 5 in 320", LVS_SMALLICON | LVS_AUTOARRANGE, 320, 5, 0);
    keys_list("large icons, 5 in 320", LVS_ICON, 320, 5, 0);
    keys_list("large icons, 8 in 320", LVS_ICON, 320, 8, 0);
    keys_list("large icons, 6 at their own places", LVS_ICON, 400, 6, large_at);
    keys_list("list view, 8 in 320", LVS_LIST, 320, 8, 0);
    keys_list("list view, 30 in 320", LVS_LIST, 320, 30, 0);
    /* More than a page of each. */
    keys_list("large icons, 24 in 320", LVS_ICON, 320, 24, 0);
    keys_list("small icons, 40 in 320", LVS_SMALLICON, 320, 40, 0);
    keys_list("list view, 45 in 320", LVS_LIST, 320, 45, 0);
    keys_list("list view, 70 in 400", LVS_LIST, 400, 70, 0);
    cp_real_paint--;
}

/* ---- selected ---- */

static void picture(const char *tag) {
    cp_cd_mode = 1;
    cp_paint(list, tag);
    cp_cd_mode = 0;
}

static void selected_of(const char *name, DWORD style) {
    int i;
    list = cp_create(name, WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | style, 10, 10, 320, 200, next_id++);
    if ((style & LVS_TYPEMASK) == LVS_REPORT) column(0, "Name", 100);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)ImageList_Create(32, 32, ILC_COLOR24, 3, 1));
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    cp_real_paint++;
    for (i = 0; i < 3; i++) insert(i, "A", 0);
    cp_flush();
    cp_real_paint--;
    picture("none selected, no focus");
    cp_real_paint++;
    set_state(1, LVIS_SELECTED, LVIS_SELECTED);
    set_state(2, LVIS_FOCUSED, LVIS_FOCUSED);
    cp_real_paint--;
    picture("1 selected, 2 focused, no focus");
    cp_real_paint++;
    SetFocus(list);
    cp_flush();
    cp_real_paint--;
    picture("1 selected, 2 focused, focus");
    cp_real_paint++;
    SetFocus(cp_parent);
    cp_real_paint--;
    cp_destroy(list);
}

static void selected(void) {
    cp_section("selected");
    selected_of("icons", LVS_ICON);
    selected_of("icons-always", LVS_ICON | LVS_SHOWSELALWAYS);
    selected_of("small", LVS_SMALLICON);
    selected_of("small-always", LVS_SMALLICON | LVS_SHOWSELALWAYS);
    selected_of("lists", LVS_LIST);
    selected_of("lists-always", LVS_LIST | LVS_SHOWSELALWAYS);
    selected_of("report", LVS_REPORT);
    selected_of("report-always", LVS_REPORT | LVS_SHOWSELALWAYS);
}

/* ---- asks ---- */

static void rect_of(int item, int code, const char *name) {
    RECT r;
    int ok;
    printf("  LVM_GETITEMRECT %d %s\n", item, name);
    r.left = code;
    ok = (int)SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&r);
    printf("    -> %d %ld %ld %ld %ld\n", ok, r.left, r.top, r.right, r.bottom);
}

static void rects_of(int item) {
    rect_of(item, LVIR_BOUNDS, "LVIR_BOUNDS");
    rect_of(item, LVIR_ICON, "LVIR_ICON");
    rect_of(item, LVIR_LABEL, "LVIR_LABEL");
    rect_of(item, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
}

static void get_state(int item, UINT mask) {
    printf("  LVM_GETITEMSTATE %d %x\n", item, mask);
    printf("    -> %x\n", (unsigned)SendMessageA(list, LVM_GETITEMSTATE, item, mask));
}

static void get_item(int item, UINT mask, UINT state_mask) {
    LVITEMA it;
    char text[64];
    int ok;
    memset(&it, 0, sizeof it);
    strcpy(text, "unset");
    it.mask = mask;
    it.iItem = item;
    it.stateMask = state_mask;
    it.pszText = text;
    it.cchTextMax = sizeof text;
    printf("  LVM_GETITEMA %d mask %x stateMask %x\n", item, mask, state_mask);
    ok = (int)SendMessageA(list, LVM_GETITEMA, 0, (LPARAM)&it);
    printf("    -> %d state %x\n", ok, it.state);
}

static void asks_owner_data(void) {
    static const int heights[4] = {200, 199, 190, 176};
    LVFINDINFOA find;
    LVHITTESTINFO hit;
    int i;
    list = cp_create("virtual", WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS,
                     10, 10, 320, 200, next_id++);
    column(0, "Name", 120);
    column(1, "More", 80);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    SEND(list, LVM_SETITEMCOUNT, 100, 0);
    cp_flush();
    get_state(2, 0xFFFF);
    get_state(2, LVIS_SELECTED | LVIS_FOCUSED);
    get_state(2, LVIS_STATEIMAGEMASK);
    get_state(2, LVIS_OVERLAYMASK | LVIS_CUT);
    get_item(2, LVIF_STATE, 0xFFFF);
    get_item(2, LVIF_STATE, 0);
    get_item(2, LVIF_STATE, LVIS_SELECTED);
    get_item(2, LVIF_TEXT, 0);
    get_item(2, LVIF_TEXT | LVIF_IMAGE | LVIF_PARAM | LVIF_STATE | LVIF_INDENT, 0xFFFF);
    rects_of(2);
    rects_of(50);
    printf("  LVM_HITTEST 30 30\n");
    memset(&hit, 0, sizeof hit);
    hit.pt.x = 30;
    hit.pt.y = 30;
    SendMessageA(list, LVM_HITTEST, 0, (LPARAM)&hit);
    printf("    -> %d flags %x\n", hit.iItem, hit.flags);
    printf("  LVM_GETNEXTITEM -1 LVNI_SELECTED\n");
    printf("    -> %d\n", (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_SELECTED));
    printf("  LVM_FINDITEMA cb7\n");
    memset(&find, 0, sizeof find);
    find.flags = LVFI_STRING;
    find.psz = "cb7";
    printf("    -> %d\n", (int)SendMessageA(list, LVM_FINDITEMA, (WPARAM)-1, (LPARAM)&find));
    printf("  set state of 2 to selected\n");
    set_state(2, LVIS_SELECTED, LVIS_SELECTED);
    printf("  set state of 3 to focused\n");
    set_state(3, LVIS_FOCUSED, LVIS_FOCUSED);
    printf("  set state of all to none\n");
    set_state(-1, 0, LVIS_SELECTED | LVIS_FOCUSED);
    SEND(list, LVM_REDRAWITEMS, 1, 3);
    SEND(list, LVM_UPDATE, 2, 0);
    SEND(list, LVM_ENSUREVISIBLE, 50, FALSE);
    SEND(list, LVM_ENSUREVISIBLE, 0, FALSE);
    SEND(list, LVM_SETCALLBACKMASK, LVIS_STATEIMAGEMASK | LVIS_OVERLAYMASK, 0);
    get_state(2, 0xFFFF);
    get_state(2, LVIS_SELECTED);
    get_item(2, LVIF_STATE, 0xFFFF);
    cp_paint(list, "with a callback mask");
    SEND(list, LVM_SETCALLBACKMASK, 0, 0);
    cp_focus(list);
    printf("  set state of 2 to selected and focused\n");
    set_state(2, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    cp_key(list, VK_DOWN);
    SetFocus(cp_parent);
    cp_flush();
    for (i = 0; i < 4; i++) {
        char tag[32];
        RECT c;
        SetWindowPos(list, NULL, 0, 0, 320, heights[i], SWP_NOMOVE | SWP_NOZORDER);
        cp_flush();
        GetClientRect(list, &c);
        sprintf(tag, "%d high", heights[i]);
        printf("  %s: client %ld x %ld per page %d\n", tag, c.right, c.bottom, (int)SendMessageA(list, LVM_GETCOUNTPERPAGE, 0, 0));
        cp_paint(list, tag);
    }
    SEND(list, LVM_SCROLL, 0, 40);
    cp_paint(list, "scrolled by 40");
    SEND(list, LVM_SETITEMCOUNT, 3, 0);
    cp_paint(list, "3 items");
    cp_destroy(list);
}

static void asks_kept(const char *name, DWORD ex) {
    list = cp_create(name, WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS, 10, 10, 320, 200,
                     next_id++);
    column(0, "Name", 120);
    column(1, "More", 80);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    if (ex) SEND(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex);
    insert(0, "Alpha", 0);
    insert(1, LPSTR_TEXTCALLBACKA, I_IMAGECALLBACK);
    insert(2, LPSTR_TEXTCALLBACKA, 1);
    insert(3, "Delta", I_IMAGECALLBACK);
    subtext(1, 1, LPSTR_TEXTCALLBACKA);
    cp_flush();
    rects_of(0);
    rects_of(1);
    rects_of(2);
    rects_of(3);
    get_state(1, 0xFFFF);
    get_item(1, LVIF_STATE, 0xFFFF);
    printf("  set state of 1 to selected and focused\n");
    set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    rects_of(1);
    SEND(list, LVM_SETCOLUMNWIDTH, 0, LVSCW_AUTOSIZE);
    SEND(list, LVM_SETCOLUMNWIDTH, 1, LVSCW_AUTOSIZE);
    SEND(list, LVM_SETCOLUMNWIDTH, 1, LVSCW_AUTOSIZE_USEHEADER);
    SEND(list, LVM_GETCOLUMNWIDTH, 0, 0);
    SEND(list, LVM_GETCOLUMNWIDTH, 1, 0);
    cp_paint(list, "plain");
    cp_destroy(list);
}

static void asks(void) {
    cp_section("asks");
    cp_di_more = 1;
    asks_owner_data();
    asks_kept("kept", 0);
    asks_kept("kept-fullrow", LVS_EX_FULLROWSELECT);
    cp_di_more = 0;
}

/* ---- small icons after large ones ---- */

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

static void to_view(DWORD view) {
    LONG style = GetWindowLongA(list, GWL_STYLE);
    SetWindowLongA(list, GWL_STYLE, (style & ~LVS_TYPEMASK) | view);
    cp_flush();
}

static void small_after(const char *name, DWORD style, int items, int width, int flush_first) {
    int i;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | style, 10, 10, width, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)ImageList_Create(32, 32, ILC_COLOR24, 3, 1));
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    for (i = 0; i < items; i++) insert(i, "Item", 0);
    if (flush_first) cp_flush();
    printf("  %s\n", name);
    places("as made");
    to_view(LVS_SMALLICON);
    places("small");
    to_view(LVS_ICON);
    places("large");
    to_view(LVS_SMALLICON);
    places("small again");
    SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0);
    places("LVA_DEFAULT");
    end_list();
}

static void small_icons(void) {
    cp_section("small");
    cp_real_paint++;
    small_after("1 large icon in 320", LVS_ICON, 1, 320, 1);
    small_after("2 large icons in 320", LVS_ICON, 2, 320, 1);
    small_after("3 large icons in 320", LVS_ICON, 3, 320, 1);
    small_after("4 large icons in 320", LVS_ICON, 4, 320, 1);
    small_after("5 large icons in 320", LVS_ICON, 5, 320, 1);
    small_after("6 large icons in 320", LVS_ICON, 6, 320, 1);
    small_after("9 large icons in 320", LVS_ICON, 9, 320, 1);
    small_after("5 large icons in 500", LVS_ICON, 5, 500, 1);
    small_after("9 large icons in 500", LVS_ICON, 9, 500, 1);
    small_after("5 large icons in 320, no messages handled first", LVS_ICON, 5, 320, 0);
    small_after("LVS_AUTOARRANGE, 5 large icons in 320", LVS_ICON | LVS_AUTOARRANGE, 5, 320, 1);
    cp_real_paint--;
}

/* ---- LVM_ARRANGE and the origin ---- */

/* The first three items' places, the view rectangle and the origin. */
static void origin_line(const char *when) {
    int i, count = (int)SendMessageA(list, LVM_GETITEMCOUNT, 0, 0);
    RECT v;
    POINT o = {-777, -777};
    printf("    %s:", when);
    for (i = 0; i < count && i < 3; i++) {
        POINT p = {-777, -777};
        SendMessageA(list, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        printf(" %ld,%ld", p.x, p.y);
    }
    memset(&v, 0, sizeof v);
    SendMessageA(list, LVM_GETVIEWRECT, 0, (LPARAM)&v);
    SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o);
    printf(" view %ld %ld %ld %ld origin %ld %ld\n", v.left, v.top, v.right, v.bottom, o.x, o.y);
}

static void arranged_of(const char *name, DWORD style, int items, int x, int y, int dx, int dy, WPARAM how) {
    int i;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | style, 10, 10, 320, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)ImageList_Create(32, 32, ILC_COLOR24, 3, 1));
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    for (i = 0; i < items; i++) insert(i, "Item", 0);
    cp_flush();
    printf("  %s\n", name);
    origin_line("as made");
    if (x != -777) {
        SendMessageA(list, LVM_SETITEMPOSITION, 1, MAKELPARAM(x, y));
        cp_flush();
        origin_line("item 1 moved");
    }
    if (dx || dy) {
        SendMessageA(list, LVM_SCROLL, dx, dy);
        cp_flush();
        origin_line("scrolled");
    }
    SendMessageA(list, LVM_ARRANGE, how, 0);
    origin_line("LVM_ARRANGE");
    cp_flush();
    origin_line("after the messages");
    end_list();
}

static void arranged(void) {
    cp_section("arranged");
    cp_real_paint++;
    arranged_of("40 large icons scrolled down, LVA_DEFAULT", LVS_ICON, 40, -777, 0, 0, 100, LVA_DEFAULT);
    arranged_of("40 large icons, item 1 at 500,20, scrolled across and down, LVA_DEFAULT", LVS_ICON, 40, 500, 20, 150, 100, LVA_DEFAULT);
    arranged_of("5 large icons, item 1 at 10,130, LVA_DEFAULT", LVS_ICON, 5, 10, 130, 0, 0, LVA_DEFAULT);
    arranged_of("5 large icons, item 1 at 10,130, LVA_SNAPTOGRID", LVS_ICON, 5, 10, 130, 0, 0, LVA_SNAPTOGRID);
    arranged_of("5 large icons, item 1 at 10,130, LVA_ALIGNLEFT", LVS_ICON, 5, 10, 130, 0, 0, LVA_ALIGNLEFT);
    arranged_of("5 large icons, item 1 at 100,-60, LVA_DEFAULT", LVS_ICON, 5, 100, -60, 0, 0, LVA_DEFAULT);
    arranged_of("40 small icons scrolled down, LVA_DEFAULT", LVS_SMALLICON, 40, -777, 0, 0, 100, LVA_DEFAULT);
    arranged_of("5 small icons, item 1 at -30,50, LVA_DEFAULT", LVS_SMALLICON, 5, -30, 50, 0, 0, LVA_DEFAULT);
    arranged_of("5 small icons, item 1 at 100,-30, LVA_DEFAULT", LVS_SMALLICON, 5, 100, -30, 0, 0, LVA_DEFAULT);
    cp_real_paint--;
}

/* ---- LVM_GETITEMSPACING(TRUE) across the views ---- */

static void small_spacing(const char *when) {
    LRESULT s = SendMessageA(list, LVM_GETITEMSPACING, TRUE, 0);
    printf(" %s %d %d", when, LOWORD(s), HIWORD(s));
}

static void spacing_of(const char *name, DWORD style, int small_images, int large_images, DWORD second, DWORD third) {
    static const char *view_names[4] = {"large", "report", "small", "list"};
    int i;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | style, 10, 10, 320, 200, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    if (large_images) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)ImageList_Create(large_images, large_images, ILC_COLOR24, 3, 1));
    if (small_images) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(small_images, small_images, ILC_COLOR24, 3, 1));
    for (i = 0; i < 5; i++) insert(i, "Item", 0);
    cp_flush();
    printf("  %s, string %d:", name, (int)SendMessageA(list, LVM_GETSTRINGWIDTHA, 0, (LPARAM) "Item"));
    small_spacing("as made");
    to_view(second);
    small_spacing(view_names[second]);
    to_view(third);
    small_spacing(view_names[third]);
    to_view(second);
    small_spacing(view_names[second]);
    printf("\n");
    end_list();
}

static void spacing(void) {
    static const DWORD made[2] = {LVS_SMALLICON, LVS_ICON};
    static const char *names[2][4] = {{"small icons, no images", "small icons, small 16", "small icons, large 32", "small icons, small 16 and large 32"},
                                      {"large icons, no images", "large icons, small 16", "large icons, large 32", "large icons, small 16 and large 32"}};
    int m, k;
    cp_section("spacing");
    cp_real_paint++;
    for (m = 0; m < 2; m++)
        for (k = 0; k < 4; k++) spacing_of(names[m][k], made[m], (k & 1) ? 16 : 0, (k & 2) ? 32 : 0, made[1 - m], made[m]);
    spacing_of("small icons, small 16 and large 32, to the list view and large icons", LVS_SMALLICON, 16, 32, LVS_LIST, LVS_ICON);
    spacing_of("small icons, small 16 and large 32, to the report view and large icons", LVS_SMALLICON, 16, 32, LVS_REPORT, LVS_ICON);
    spacing_of("a list view, small 16 and large 32, to small and large icons", LVS_LIST, 16, 32, LVS_SMALLICON, LVS_ICON);
    spacing_of("a report, small 16 and large 32, to large and small icons", LVS_REPORT, 16, 32, LVS_ICON, LVS_SMALLICON);
    spacing_of("a report, small 16 and large 32, to small and large icons", LVS_REPORT, 16, 32, LVS_SMALLICON, LVS_ICON);
    cp_real_paint--;
}

/* ---- the order a report's rows are drawn in ---- */

static void order(void) {
    int i;
    cp_section("order");
    list = cp_create("rows", WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS, 10, 10, 320, 200,
                     next_id++);
    column(0, "Name", 120);
    cp_real_paint++;
    for (i = 0; i < 4; i++) insert(i, "A", 0);
    set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    cp_flush();
    cp_real_paint--;
    picture("item 1 focused, no focus");
    cp_real_paint++;
    SetFocus(list);
    cp_flush();
    cp_real_paint--;
    picture("item 1 focused, focus");
    cp_real_paint++;
    SetFocus(cp_parent);
    cp_real_paint--;
    cp_destroy(list);
}

int main(void) {
    cp_init("lv2325");
    grid();
    keys();
    selected();
    asks();
    small_icons();
    arranged();
    spacing();
    order();
    cp_done();
    return 0;
}
