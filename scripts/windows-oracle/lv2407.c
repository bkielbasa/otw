/* lv2407.c: a list view's tile view (#2407, #2433), and nothing else
   (ctl2222.h). The tile part of lv2410.c again, whose lines were not
   kept, with the keys, the bars and a few more arrangements.

   - views: what LVM_SETVIEW and LVM_GETVIEW answer for each view from
     each style, and the tile messages' answers.
   - grid: tiles several to a row at a few client widths, LVM_ARRANGE
     after a change of lines, a narrower window, an item added and
     deleted, the view changed and back.
   - tile: LVM_GETTILEVIEWINFO, LVM_SETTILEVIEWINFO, LVM_SETTILEINFO and
     LVM_GETTILEINFO, the tiles' rectangles, places, hit tests and what
     is drawn where, with images of 32, 48 and 96 pixels and with none.
   - late: the image lists given after the view.
   - keys: where Home, End, the page keys and the arrows go.
   - scroll: the bars and the origin after scroll messages.

   None of the list's notifications are printed. Built twice
   (lv2407.yml): without a manifest (version 5) and with ctl2222v6.rc
   (version 6). */
#include "ctl2222.h"
/* (rpcndr.h's "small" is char.) */
#undef small

#ifndef WM_MOUSEHWHEEL
#define WM_MOUSEHWHEEL 0x020E
#endif

#define BOTH (LVIS_SELECTED | LVIS_FOCUSED)

static HWND list;
static int next_id = 900;

static const char *names[8] = {"Alpha", "Beta", "Charlie with a long name", "Delta", "Echo", "Fox", "Golf", "Hotel"};

static void end_list(void) {
    SetFocus(cp_parent);
    cp_flush();
    DestroyWindow(list);
    cp_flush();
    cp_watch_count = 0;
    cp_name_count = 1;
}

static void set_state(int i, UINT state, UINT mask) {
    LVITEMA it;
    memset(&it, 0, sizeof it);
    it.state = state;
    it.stateMask = mask;
    SendMessageA(list, LVM_SETITEMSTATE, i, (LPARAM)&it);
}

static int focused(void) {
    return (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED);
}

/* An image list of three plain images (red, green, blue), not named. */
static HIMAGELIST images(int cx, int cy) {
    HIMAGELIST il = ImageList_Create(cx, cy, ILC_COLOR24, 3, 1);
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bm = CreateCompatibleBitmap(screen, cx * 3, cy);
    HGDIOBJ old = SelectObject(dc, bm);
    static const COLORREF colours[3] = {RGB(255, 0, 0), RGB(0, 255, 0), RGB(0, 0, 255)};
    int i;
    for (i = 0; i < 3; i++) {
        RECT r;
        HBRUSH b = CreateSolidBrush(colours[i]);
        SetRect(&r, i * cx, 0, (i + 1) * cx, cy);
        FillRect(dc, &r, b);
        DeleteObject(b);
    }
    SelectObject(dc, old);
    ImageList_Add(il, bm, NULL);
    DeleteObject(bm);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return il;
}

/* Item `i` of the lists: Alpha, Beta, ... with the subitems "Type N"
   and "N KB", image N % 3. */
static void add_item(int i) {
    LVITEMA it;
    char text[32];
    memset(&it, 0, sizeof it);
    it.mask = LVIF_TEXT | LVIF_IMAGE;
    it.iItem = i;
    it.iImage = i % 3;
    it.pszText = (LPSTR)names[i % 8];
    SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&it);
    memset(&it, 0, sizeof it);
    sprintf(text, "Type %d", i);
    it.iSubItem = 1;
    it.pszText = text;
    SendMessageA(list, LVM_SETITEMTEXTA, i, (LPARAM)&it);
    sprintf(text, "%d KB", i * 37 + 1);
    it.iSubItem = 2;
    SendMessageA(list, LVM_SETITEMTEXTA, i, (LPARAM)&it);
}

/* A list of `count` items, columns of 100, 80 and 60, image lists of
   `large` and `small` pixels (0: none) set before the items. */
static void plain(const char *name, DWORD style, int width, int height, int count, int large, int small) {
    int i;
    LVCOLUMNA c;
    static const char *heads[3] = {"Name", "Type", "Size"};
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_SHOWSELALWAYS | style, 10, 10, width, height, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    cp_watch(list, name);
    for (i = 0; i < 3; i++) {
        memset(&c, 0, sizeof c);
        c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
        c.cx = i == 0 ? 100 : i == 1 ? 80 : 60;
        c.pszText = (LPSTR)heads[i];
        c.iSubItem = i;
        SendMessageA(list, LVM_INSERTCOLUMNA, i, (LPARAM)&c);
    }
    if (large) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images(large, large));
    if (small) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(small, small));
    for (i = 0; i < count; i++) add_item(i);
    SetFocus(list);
    cp_flush();
}

static void key(UINT vk) {
    SendMessageA(list, WM_KEYDOWN, vk, 1);
    SendMessageA(list, WM_KEYUP, vk, 0xC0000001);
    cp_flush();
}

/* The list back at its start, then item `s` alone focused and selected
   and brought into view. */
static void go(int s) {
    set_state(-1, 0, BOTH);
    SendMessageA(list, LVM_ENSUREVISIBLE, 0, FALSE);
    cp_flush();
    set_state(s, BOTH, BOTH);
    SendMessageA(list, LVM_ENSUREVISIBLE, s, FALSE);
    cp_flush();
}

/* " F@x,y": the focused item and the origin. */
static void spot(void) {
    POINT o;
    o.x = o.y = -777;
    if (SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o)) printf(" %d@%ld,%ld", focused(), o.x, o.y);
    else printf(" %d@top%d", focused(), (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
}

static void places(int count) {
    int i;
    printf("    places:");
    for (i = 0; i < count; i++) {
        POINT p;
        p.x = p.y = -777;
        SendMessageA(list, LVM_GETITEMPOSITION, i, (LPARAM)&p);
        printf(" %ld,%ld", p.x, p.y);
    }
    printf("\n");
}

static void bar(int which, const char *tag) {
    SCROLLINFO si;
    memset(&si, 0, sizeof si);
    si.cbSize = sizeof si;
    si.fMask = SIF_ALL;
    if (GetScrollInfo(list, which, &si) && (GetWindowLongA(list, GWL_STYLE) & (which == SB_VERT ? WS_VSCROLL : WS_HSCROLL)))
        printf(" %s %d..%d page %u pos %d", tag, si.nMin, si.nMax, si.nPage, si.nPos);
    else
        printf(" %s -", tag);
}

static void rect4(int item, int code, const char *tag) {
    RECT r;
    r.left = code;
    r.top = r.right = r.bottom = -9;
    if (SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&r)) printf(" %s %ld %ld %ld %ld", tag, r.left, r.top, r.right, r.bottom);
    else printf(" %s none", tag);
}

static void item_line(int i) {
    POINT p;
    p.x = p.y = -777;
    SendMessageA(list, LVM_GETITEMPOSITION, i, (LPARAM)&p);
    printf("    item %d at %ld,%ld", i, p.x, p.y);
    rect4(i, LVIR_BOUNDS, "bounds");
    rect4(i, LVIR_ICON, "icon");
    rect4(i, LVIR_LABEL, "label");
    rect4(i, LVIR_SELECTBOUNDS, "select");
    printf("\n");
}

static void geometry(void) {
    RECT v, cr;
    POINT o;
    DWORD large = (DWORD)SendMessageA(list, LVM_GETITEMSPACING, 0, 0), small = (DWORD)SendMessageA(list, LVM_GETITEMSPACING, 1, 0);
    GetClientRect(list, &cr);
    printf("    client %ld %ld spacing %d %d small %d %d", cr.right, cr.bottom, (int)LOWORD(large), (int)HIWORD(large), (int)LOWORD(small), (int)HIWORD(small));
    v.left = v.top = v.right = v.bottom = -9;
    if (SendMessageA(list, LVM_GETVIEWRECT, 0, (LPARAM)&v)) printf(" view %ld %ld %ld %ld", v.left, v.top, v.right, v.bottom);
    else printf(" view none");
    o.x = o.y = -777;
    if (SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o)) printf(" origin %ld %ld", o.x, o.y);
    else printf(" origin none");
    printf(" per page %d top %d", (int)SendMessageA(list, LVM_GETCOUNTPERPAGE, 0, 0), (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
    bar(SB_VERT, "v");
    bar(SB_HORZ, "h");
    printf("\n");
}

static void tile_info(void) {
    LVTILEVIEWINFO tv;
    LRESULT r;
    memset(&tv, 0, sizeof tv);
    tv.cbSize = sizeof tv;
    tv.dwMask = LVTVIM_TILESIZE | LVTVIM_COLUMNS | LVTVIM_LABELMARGIN;
    tv.dwFlags = 0x99;
    tv.sizeTile.cx = tv.sizeTile.cy = -9;
    tv.cLines = -9;
    tv.rcLabelMargin.left = tv.rcLabelMargin.top = tv.rcLabelMargin.right = tv.rcLabelMargin.bottom = -9;
    r = SendMessageA(list, LVM_GETTILEVIEWINFO, 0, (LPARAM)&tv);
    printf("    tile info -> %ld flags %lx size %ld %ld lines %d margin %ld %ld %ld %ld\n", (long)r, tv.dwFlags, tv.sizeTile.cx, tv.sizeTile.cy, tv.cLines,
           tv.rcLabelMargin.left, tv.rcLabelMargin.top, tv.rcLabelMargin.right, tv.rcLabelMargin.bottom);
}

static void tile_report(int count) {
    static const int which[5] = {0, 1, 2, 3, -1};
    int i;
    cp_flush();
    tile_info();
    geometry();
    for (i = 0; i < 5; i++) item_line(which[i] < 0 ? count - 1 : which[i]);
    places(count);
}

static void set_tiles(const char *what, DWORD mask, DWORD flags, int cx, int cy, int lines, int margin, int count) {
    LVTILEVIEWINFO tv;
    LRESULT r;
    memset(&tv, 0, sizeof tv);
    tv.cbSize = sizeof tv;
    tv.dwMask = mask;
    tv.dwFlags = flags;
    tv.sizeTile.cx = cx;
    tv.sizeTile.cy = cy;
    tv.cLines = lines;
    if (margin) SetRect(&tv.rcLabelMargin, 4, 3, 2, 1);
    r = SendMessageA(list, LVM_SETTILEVIEWINFO, 0, (LPARAM)&tv);
    printf("  tiles %s: mask %lx flags %lx size %d %d lines %d margin %d -> %ld\n", what, mask, flags, cx, cy, lines, margin, (long)r);
    tile_report(count);
}

/* LVM_SETTILEINFO of an item with `n` columns (subitems 1, 2, 1, ...),
   then what LVM_GETTILEINFO and LVM_GETITEM's LVIF_COLUMNS say. */
static void item_columns(int item, int n) {
    UINT cols[4] = {1, 2, 1, 2}, got[8];
    LVTILEINFO ti;
    LVITEMA it;
    LRESULT r;
    int i;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = sizeof ti;
    ti.iItem = item;
    ti.cColumns = n;
    ti.puColumns = cols;
    r = SendMessageA(list, LVM_SETTILEINFO, 0, (LPARAM)&ti);
    printf("  LVM_SETTILEINFO item %d columns %d -> %ld;", item, n, (long)r);
    for (i = 0; i < 8; i++) got[i] = 99;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = sizeof ti;
    ti.iItem = item;
    ti.cColumns = 8;
    ti.puColumns = got;
    r = SendMessageA(list, LVM_GETTILEINFO, 0, (LPARAM)&ti);
    printf(" LVM_GETTILEINFO -> %ld columns %u: %u %u %u;", (long)r, ti.cColumns, got[0], got[1], got[2]);
    for (i = 0; i < 8; i++) got[i] = 99;
    memset(&it, 0, sizeof it);
    it.mask = LVIF_COLUMNS;
    it.iItem = item;
    it.cColumns = 8;
    it.puColumns = got;
    r = SendMessageA(list, LVM_GETITEMA, 0, (LPARAM)&it);
    printf(" LVM_GETITEM LVIF_COLUMNS -> %ld columns %u: %u %u %u\n", (long)r, it.cColumns, got[0], got[1], got[2]);
}

/* LVM_HITTEST of every point of an item's bounds and three pixels
   around: for each run of equal rows, the runs of flags/item. */
static void hits(int item) {
    RECT b;
    static char prev[2048], line[2048];
    int y, x, y0 = 0;
    b.left = LVIR_BOUNDS;
    SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&b);
    printf("    hits item %d (flags/item) x %ld..%ld y %ld..%ld:\n", item, b.left - 3, b.right + 3, b.top - 3, b.bottom + 3);
    prev[0] = 0;
    for (y = b.top - 3; y <= b.bottom + 3; y++) {
        int at = 0, start = b.left - 3, pi = -2;
        UINT pf = 0;
        line[0] = 0;
        for (x = b.left - 3; x <= b.right + 3; x++) {
            LVHITTESTINFO ht;
            memset(&ht, 0, sizeof ht);
            ht.pt.x = x;
            ht.pt.y = y;
            ht.iItem = -5;
            SendMessageA(list, LVM_HITTEST, 0, (LPARAM)&ht);
            if (x == b.left - 3) {
                pf = ht.flags;
                pi = ht.iItem;
            } else if (ht.flags != pf || ht.iItem != pi) {
                if (at < 1900) at += sprintf(line + at, " %d-%d %x/%d", start, x - 1, pf, pi);
                start = x;
                pf = ht.flags;
                pi = ht.iItem;
            }
        }
        if (at < 1900) at += sprintf(line + at, " %d-%d %x/%d", start, x - 1, pf, pi);
        if (strcmp(line, prev)) {
            if (prev[0]) printf("      y %d-%d:%s\n", y0, y - 1, prev);
            strcpy(prev, line);
            y0 = y;
        }
    }
    printf("      y %d-%d:%s\n", y0, y - 1, prev);
}

static DWORD *shot_bits;
static int shot_w, shot_h;
static HDC shot_dc;
static HBITMAP shot_bm;
static HGDIOBJ shot_old;

static void shoot(void) {
    RECT cr;
    BITMAPINFO bi;
    int i;
    cp_flush();
    GetClientRect(list, &cr);
    shot_w = cr.right;
    shot_h = cr.bottom;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = shot_w;
    bi.bmiHeader.biHeight = -shot_h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    shot_dc = CreateCompatibleDC(NULL);
    shot_bm = CreateDIBSection(shot_dc, &bi, DIB_RGB_COLORS, (void **)&shot_bits, NULL, 0);
    shot_old = SelectObject(shot_dc, shot_bm);
    for (i = 0; i < shot_w * shot_h; i++) shot_bits[i] = 0x00FF00FF;
    GdiFlush();
    SendMessageA(list, WM_ERASEBKGND, (WPARAM)shot_dc, 0);
    SendMessageA(list, WM_PRINTCLIENT, (WPARAM)shot_dc, PRF_CLIENT);
    GdiFlush();
}

static void unshoot(void) {
    SelectObject(shot_dc, shot_old);
    DeleteObject(shot_bm);
    DeleteDC(shot_dc);
    shot_bits = 0;
}

static int class_at(int x, int y) {
    DWORD v = shot_bits[y * shot_w + x] & 0xFFFFFF;
    return cp_class(RGB((v >> 16) & 255, (v >> 8) & 255, v & 255));
}

/* What is drawn in an item's tile (its bounds and two pixels around):
   the box of each colour class there but the window's (cp_letters; r,
   g, b are the image), then each run of pixel rows with text or
   highlight in them: the columns it spans and the classes there. */
static void drawn(int item) {
    RECT b, box[15];
    int x, y, run = -1, lo = 0, hi = 0, seen = 0, i;
    b.left = LVIR_BOUNDS;
    SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&b);
    InflateRect(&b, 2, 2);
    if (b.left < 0) b.left = 0;
    if (b.top < 0) b.top = 0;
    if (b.right > shot_w) b.right = shot_w;
    if (b.bottom > shot_h) b.bottom = shot_h;
    for (i = 0; i < 15; i++) SetRect(&box[i], 99999, 99999, -1, -1);
    for (y = b.top; y < b.bottom; y++)
        for (x = b.left; x < b.right; x++) {
            RECT *r = &box[class_at(x, y)];
            if (x < r->left) r->left = x;
            if (y < r->top) r->top = y;
            if (x >= r->right) r->right = x + 1;
            if (y >= r->bottom) r->bottom = y + 1;
        }
    printf("    drawn item %d in %ld %ld %ld %ld:", item, b.left, b.top, b.right, b.bottom);
    for (i = 0; i < 15; i++)
        if (i != 5 && box[i].right >= 0) printf(" %c %ld %ld %ld %ld;", cp_letters[i], box[i].left, box[i].top, box[i].right, box[i].bottom);
    printf("\n     ");
    for (y = b.top; y <= b.bottom; y++) {
        int rl = 99999, rh = -1, row_seen = 0;
        for (x = b.left; y < b.bottom && x < b.right; x++) {
            int c = class_at(x, y);
            if (c == 5 || c == 0 || (c >= 1 && c <= 3)) continue;
            if (x < rl) rl = x;
            if (x >= rh) rh = x + 1;
            row_seen |= 1 << c;
        }
        if (rh >= 0) {
            if (run < 0) {
                run = y;
                lo = rl;
                hi = rh;
                seen = 0;
            }
            if (rl < lo) lo = rl;
            if (rh > hi) hi = rh;
            seen |= row_seen;
        } else if (run >= 0) {
            printf(" ink y %d-%d x %d-%d ", run, y, lo, hi);
            for (i = 0; i < 15; i++)
                if (seen & (1 << i)) printf("%c", cp_letters[i]);
            printf(";");
            run = -1;
        }
    }
    printf("\n");
}

static void pictures(const char *tag, int count) {
    set_state(-1, 0, BOTH);
    cp_flush();
    shoot();
    printf("  picture %s %d x %d\n", tag, shot_w, shot_h);
    drawn(0);
    drawn(1);
    drawn(2);
    drawn(count - 1);
    unshoot();
    set_state(1, BOTH, BOTH);
    cp_flush();
    shoot();
    printf("  picture %s item 1 selected and focused\n", tag);
    drawn(1);
    unshoot();
    set_state(1, LVIS_SELECTED, BOTH);
    cp_flush();
    shoot();
    printf("  picture %s item 1 selected\n", tag);
    drawn(1);
    unshoot();
    set_state(1, LVIS_FOCUSED, BOTH);
    cp_flush();
    shoot();
    printf("  picture %s item 1 focused\n", tag);
    drawn(1);
    unshoot();
    set_state(-1, 0, BOTH);
}

static void set_views(void) {
    static const DWORD styles[4] = {LVS_ICON, LVS_REPORT, LVS_SMALLICON, LVS_LIST};
    static const int views[9] = {4, 0, 1, 2, 3, 4, 5, 7, -1};
    int s, v;
    for (s = 0; s < 4; s++) {
        LVTILEVIEWINFO tv;
        plain("views", styles[s], 320, 200, 8, 32, 16);
        printf("  create views style %lu: LVM_GETVIEW %d\n", styles[s], (int)SendMessageA(list, LVM_GETVIEW, 0, 0));
        for (v = 0; v < 9; v++) {
            LRESULT r = SendMessageA(list, LVM_SETVIEW, (WPARAM)views[v], 0);
            cp_flush();
            printf("    LVM_SETVIEW %d -> %ld: LVM_GETVIEW %d style %lx;", views[v], (long)r, (int)SendMessageA(list, LVM_GETVIEW, 0, 0),
                   GetWindowLongA(list, GWL_STYLE) & LVS_TYPEMASK);
            rect4(1, LVIR_BOUNDS, "item 1");
            printf("\n");
        }
        SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0);
        SetWindowLongA(list, GWL_STYLE, (GetWindowLongA(list, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_LIST);
        cp_flush();
        printf("    LVM_SETVIEW 4, the style LVS_LIST: LVM_GETVIEW %d style %lx;", (int)SendMessageA(list, LVM_GETVIEW, 0, 0), GetWindowLongA(list, GWL_STYLE) & LVS_TYPEMASK);
        rect4(1, LVIR_BOUNDS, "item 1");
        printf("\n");
        SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0);
        cp_flush();
        printf("    LVM_SETVIEW 4 again: LVM_GETVIEW %d style %lx;", (int)SendMessageA(list, LVM_GETVIEW, 0, 0), GetWindowLongA(list, GWL_STYLE) & LVS_TYPEMASK);
        rect4(1, LVIR_BOUNDS, "item 1");
        printf("\n");
        SetWindowLongA(list, GWL_STYLE, (GetWindowLongA(list, GWL_STYLE) & ~LVS_TYPEMASK) | LVS_REPORT);
        cp_flush();
        printf("    in tiles, the style LVS_REPORT: LVM_GETVIEW %d style %lx;", (int)SendMessageA(list, LVM_GETVIEW, 0, 0), GetWindowLongA(list, GWL_STYLE) & LVS_TYPEMASK);
        rect4(1, LVIR_BOUNDS, "item 1");
        printf("\n");
        memset(&tv, 0, sizeof tv);
        tv.cbSize = sizeof tv;
        tv.dwMask = LVTVIM_COLUMNS;
        tv.cLines = 2;
        printf("    LVM_SETTILEVIEWINFO two lines -> %ld\n", (long)SendMessageA(list, LVM_SETTILEVIEWINFO, 0, (LPARAM)&tv));
        tile_info();
        item_columns(0, 2);
        end_list();
    }
}

static void tiles(const char *name, int width, int height, int large, int small, int count, int deep) {
    LVITEMA it;
    HFONT font;
    int i;
    printf("  create %s %d x %d images %d and %d, %d items\n", name, width, height, large, small, count);
    plain(name, LVS_ICON, width, height, count, large, small);
    printf("  LVM_SETVIEW 4 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0));
    tile_report(count);
    item_columns(0, 2);
    for (i = 1; i < count; i++) {
        UINT cols[2] = {1, 2};
        LVTILEINFO ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = sizeof ti;
        ti.iItem = i;
        ti.cColumns = i == 3 ? 1 : 2;
        ti.puColumns = cols;
        SendMessageA(list, LVM_SETTILEINFO, 0, (LPARAM)&ti);
    }
    printf("  every item two columns (item 3: one)\n");
    tile_report(count);
    set_tiles("one line", LVTVIM_COLUMNS, 0, 0, 0, 1, 0, count);
    if (deep) pictures("one line", count);
    set_tiles("two lines", LVTVIM_COLUMNS, 0, 0, 0, 2, 0, count);
    if (deep) {
        pictures("two lines", count);
        hits(0);
        hits(1);
        hits(3);
        hits(count - 1);
        printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
        tile_report(count);
        pictures("two lines arranged", count);
        hits(0);
        hits(1);
        hits(2);
        hits(3);
    }
    set_tiles("three lines", LVTVIM_COLUMNS, 0, 0, 0, 3, 0, count);
    set_tiles("no lines", LVTVIM_COLUMNS, 0, 0, 0, 0, 0, count);
    set_tiles("two lines again", LVTVIM_COLUMNS, 0, 0, 0, 2, 0, count);
    set_tiles("fixed width 150", LVTVIM_TILESIZE, LVTVIF_FIXEDWIDTH, 150, 0, 0, 0, count);
    set_tiles("fixed height 70", LVTVIM_TILESIZE, LVTVIF_FIXEDHEIGHT, 0, 70, 0, 0, count);
    set_tiles("fixed size 180 x 40", LVTVIM_TILESIZE, LVTVIF_FIXEDSIZE, 180, 40, 0, 0, count);
    if (deep) {
        printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
        tile_report(count);
        pictures("fixed size 180 x 40", count);
        hits(1);
    }
    set_tiles("fixed size 60 x 20", LVTVIM_TILESIZE, LVTVIF_FIXEDSIZE, 60, 20, 0, 0, count);
    set_tiles("flags without the mask", 0, LVTVIF_FIXEDSIZE, 90, 90, 0, 0, count);
    set_tiles("auto size", LVTVIM_TILESIZE, LVTVIF_AUTOSIZE, 0, 0, 0, 0, count);
    set_tiles("label margin 4 3 2 1", LVTVIM_LABELMARGIN, 0, 0, 0, 0, 1, count);
    if (deep) {
        printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
        tile_report(count);
        pictures("label margin", count);
        hits(1);
    }
    memset(&it, 0, sizeof it);
    it.pszText = "A very long name for a tile that goes on and on";
    SendMessageA(list, LVM_SETITEMTEXTA, 1, (LPARAM)&it);
    printf("  item 1 a long name\n");
    tile_report(count);
    it.iSubItem = 1;
    it.pszText = "A very long type of a tile that goes on too";
    SendMessageA(list, LVM_SETITEMTEXTA, 1, (LPARAM)&it);
    printf("  item 1 a long type\n");
    tile_report(count);
    if (deep) {
        pictures("long texts", count);
        hits(1);
    }
    font = CreateFontA(-24, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, "Tahoma");
    SendMessageA(list, WM_SETFONT, (WPARAM)font, TRUE);
    printf("  a font of 24 pixels\n");
    tile_report(count);
    {
        LVTILEVIEWINFO tv;
        memset(&tv, 0, sizeof tv);
        tv.cbSize = 0;
        tv.dwMask = LVTVIM_COLUMNS;
        tv.cLines = 1;
        printf("  LVM_SETTILEVIEWINFO cbSize 0 -> %ld\n", (long)SendMessageA(list, LVM_SETTILEVIEWINFO, 0, (LPARAM)&tv));
        tile_info();
    }
    item_columns(0, 0);
    item_columns(0, 3);
    item_columns(count, 2);
    end_list();
    DeleteObject(font);
}

/* Tiles in a client area wide enough for several to a row: of the
   width the list finds or `cx` fixed before the view is set; then two
   lines, LVM_ARRANGE, the list 150 narrower, an item more and one
   fewer, the view changed and back. */
static void tile_grid(const char *name, DWORD style, int width, int cx, int count) {
    printf("  create %s %d x 300 style %lu, tiles %d wide, %d items\n", name, width, style, cx, count);
    plain(name, LVS_ICON | style, width, 300, count, 32, 16);
    if (cx) {
        LVTILEVIEWINFO tv;
        memset(&tv, 0, sizeof tv);
        tv.cbSize = sizeof tv;
        tv.dwMask = LVTVIM_TILESIZE;
        tv.dwFlags = LVTVIF_FIXEDWIDTH;
        tv.sizeTile.cx = cx;
        printf("  LVM_SETTILEVIEWINFO before the view -> %d\n", (int)SendMessageA(list, LVM_SETTILEVIEWINFO, 0, (LPARAM)&tv));
    }
    printf("  LVM_SETVIEW 4 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0));
    tile_report(count);
    set_tiles("two lines", LVTVIM_COLUMNS, 0, 0, 0, 2, 0, count);
    printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
    tile_report(count);
    MoveWindow(list, 10, 10, width - 150, 300, TRUE);
    printf("  resize %d x 300\n", width - 150);
    tile_report(count);
    printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
    tile_report(count);
    add_item(count);
    printf("  item %d added\n", count);
    tile_report(count + 1);
    printf("  LVM_DELETEITEM 1 -> %d\n", (int)SendMessageA(list, LVM_DELETEITEM, 1, 0));
    tile_report(count);
    printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
    tile_report(count);
    printf("  LVM_SETVIEW 0 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_ICON, 0));
    cp_flush();
    places(count);
    printf("  LVM_SETVIEW 4 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0));
    tile_report(count);
    printf("  LVM_SETVIEW 1 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_DETAILS, 0));
    cp_flush();
    printf("  LVM_SETVIEW 4 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0));
    tile_report(count);
    end_list();
}

/* The image lists given after the view. */
static void late(int large) {
    printf("  create late 500 x 300 images 0 and 0, 12 items\n");
    plain("late", LVS_ICON, 500, 300, 12, 0, 0);
    printf("  LVM_SETVIEW 4 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0));
    tile_report(12);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images(large, large));
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(16, 16));
    printf("  image lists of %d and 16\n", large);
    tile_report(12);
    printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
    tile_report(12);
    end_list();
}

/* Where each key goes from several items: tiles of the list's own
   width or `cx` wide, of `lines` lines. */
static void tile_keys(const char *name, int width, int height, int count, int cx, int lines) {
    static const int starts[10] = {0, 1, 2, 5, 9, 14, 20, 26, 28, 29};
    static const UINT keys[8] = {VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN};
    LVTILEVIEWINFO tv;
    int i, k;
    printf("  create %s %d x %d images 32 and 16, %d items, tiles %d wide of %d lines\n", name, width, height, count, cx, lines);
    plain(name, LVS_ICON, width, height, count, 32, 16);
    memset(&tv, 0, sizeof tv);
    tv.cbSize = sizeof tv;
    tv.dwMask = LVTVIM_COLUMNS | (cx ? LVTVIM_TILESIZE : 0);
    tv.dwFlags = cx ? LVTVIF_FIXEDWIDTH : 0;
    tv.sizeTile.cx = cx;
    tv.cLines = lines;
    SendMessageA(list, LVM_SETTILEVIEWINFO, 0, (LPARAM)&tv);
    SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0);
    cp_flush();
    tile_info();
    geometry();
    places(count);
    for (i = 0; i < 10; i++) {
        if (starts[i] >= count) continue;
        printf("    from %d:", starts[i]);
        for (k = 0; k < 8; k++) {
            go(starts[i]);
            key(keys[k]);
            spot();
        }
        printf("\n");
    }
    for (k = 2; k < 4; k++) {
        printf("    chain %s:", k == 2 ? "prior" : "next");
        go(k == 2 ? count - 1 : 0);
        for (i = 0; i < 6; i++) {
            key(keys[k]);
            spot();
        }
        printf("\n");
    }
    end_list();
}

static void step(const char *what, UINT m, WPARAM w, LPARAM l) {
    LRESULT r;
    POINT o;
    printf("  %s\n", what);
    r = SendMessageA(list, m, w, l);
    cp_flush();
    o.x = o.y = -777;
    printf("    -> %ld focus %d top %d", (long)r, focused(), (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
    if (SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o)) printf(" origin %ld %ld", o.x, o.y);
    bar(SB_VERT, "v");
    bar(SB_HORZ, "h");
    printf("\n");
}

static void tile_scroll(const char *name, int width, int height, int count, int lines) {
    static const char *codes[9] = {"SB_LINEUP", "SB_LINEDOWN", "SB_PAGEUP", "SB_PAGEDOWN", "SB_THUMBPOSITION", "SB_THUMBTRACK", "SB_TOP", "SB_BOTTOM", "SB_ENDSCROLL"};
    static const int vs[10][2] = {{SB_LINEDOWN, 0}, {SB_LINEDOWN, 0}, {SB_LINEUP, 0}, {SB_LINEUP, 0}, {SB_LINEUP, 0}, {SB_PAGEDOWN, 0}, {SB_PAGEUP, 0},
                                  {SB_BOTTOM, 0}, {SB_LINEDOWN, 0}, {SB_TOP, 0}};
    static const int hs[4][2] = {{SB_LINEDOWN, 0}, {SB_PAGEDOWN, 0}, {SB_BOTTOM, 0}, {SB_TOP, 0}};
    static const int wheels[6] = {-120, -120, 120, 120, -360, 1200};
    static const int moves[6][2] = {{0, 40}, {0, -40}, {30, 0}, {0, 5000}, {0, -5000}, {5000, 0}};
    static const int shown[6] = {20, 20, 29, 0, 13, 0};
    static const UINT keys[6] = {VK_DOWN, VK_DOWN, VK_DOWN, VK_DOWN, VK_END, VK_HOME};
    char what[64];
    LVTILEVIEWINFO tv;
    int i;
    POINT p;
    printf("  create %s %d x %d images 32 and 16, %d items, tiles 0 wide of %d lines\n", name, width, height, count, lines);
    plain(name, LVS_ICON, width, height, count, 32, 16);
    memset(&tv, 0, sizeof tv);
    tv.cbSize = sizeof tv;
    tv.dwMask = LVTVIM_COLUMNS;
    tv.cLines = lines;
    SendMessageA(list, LVM_SETTILEVIEWINFO, 0, (LPARAM)&tv);
    SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0);
    cp_flush();
    tile_info();
    geometry();
    places(count);
    for (i = 0; i < 10; i++) {
        sprintf(what, "WM_VSCROLL %s %d", codes[vs[i][0]], vs[i][1]);
        step(what, WM_VSCROLL, MAKEWPARAM(vs[i][0], vs[i][1]), 0);
    }
    for (i = 0; i < 4; i++) {
        sprintf(what, "WM_HSCROLL %s %d", codes[hs[i][0]], hs[i][1]);
        step(what, WM_HSCROLL, MAKEWPARAM(hs[i][0], hs[i][1]), 0);
    }
    p.x = 100;
    p.y = 100;
    ClientToScreen(list, &p);
    for (i = 0; i < 6; i++) {
        sprintf(what, "WM_MOUSEWHEEL %d", wheels[i]);
        step(what, WM_MOUSEWHEEL, MAKEWPARAM(0, wheels[i]), MAKELPARAM(p.x, p.y));
    }
    step("WM_MOUSEHWHEEL 120", WM_MOUSEHWHEEL, MAKEWPARAM(0, 120), MAKELPARAM(p.x, p.y));
    step("WM_MOUSEHWHEEL -120", WM_MOUSEHWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(p.x, p.y));
    step("WM_VSCROLL SB_TOP 0", WM_VSCROLL, SB_TOP, 0);
    for (i = 0; i < 6; i++) {
        sprintf(what, "LVM_SCROLL %d %d", moves[i][0], moves[i][1]);
        step(what, LVM_SCROLL, moves[i][0], moves[i][1]);
    }
    step("LVM_SCROLL -5000 0", LVM_SCROLL, (WPARAM)-5000, 0);
    for (i = 0; i < 6; i++) {
        sprintf(what, "LVM_ENSUREVISIBLE %d", shown[i]);
        step(what, LVM_ENSUREVISIBLE, shown[i], FALSE);
    }
    set_state(0, BOTH, BOTH);
    for (i = 0; i < 6; i++) {
        sprintf(what, "key %u", keys[i]);
        printf("  %s\n", what);
        key(keys[i]);
        printf("    -> 0 focus %d top %d", focused(), (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
        {
            POINT o;
            o.x = o.y = -777;
            if (SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o)) printf(" origin %ld %ld", o.x, o.y);
        }
        bar(SB_VERT, "v");
        bar(SB_HORZ, "h");
        printf("\n");
    }
    step("LVM_DELETEITEM 29", LVM_DELETEITEM, 29, 0);
    step("LVM_DELETEITEM 0", LVM_DELETEITEM, 0, 0);
    geometry();
    places(count - 2);
    end_list();
}

int main(void) {
    BOOL smooth = FALSE;
    cp_init("lv2407");
    /* (None of the notifications are printed.) */
    cp_real_paint++;
    /* (Text in its own colour alone, for the pictures.) */
    SystemParametersInfoA(SPI_GETFONTSMOOTHING, 0, &smooth, 0);
    SystemParametersInfoA(SPI_SETFONTSMOOTHING, FALSE, NULL, 0);
    printf("font smoothing was %d\n", smooth);
    cp_section("views");
    set_views();
    cp_section("grid");
    tile_grid("grid", 0, 580, 0, 14);
    tile_grid("grid-150", 0, 580, 150, 14);
    tile_grid("grid-150-auto", LVS_AUTOARRANGE, 580, 150, 14);
    tile_grid("grid-100", 0, 400, 100, 14);
    tile_grid("grid-left", LVS_ALIGNLEFT, 580, 150, 14);
    cp_section("tile");
    tiles("tile-bare", 320, 200, 0, 0, 12, 0);
    tiles("tile-32", 320, 200, 32, 16, 12, 1);
    tiles("tile-48", 500, 300, 48, 16, 12, 1);
    tiles("tile-small-only", 320, 200, 0, 16, 12, 0);
    tiles("tile-wide-32", 500, 200, 32, 16, 30, 0);
    tiles("tile-96", 560, 380, 96, 16, 12, 0);
    cp_section("late");
    late(48);
    cp_section("keys");
    tile_keys("keys", 580, 200, 30, 0, 1);
    tile_keys("keys-150", 580, 200, 30, 150, 2);
    tile_keys("keys-narrow", 320, 200, 30, 0, 1);
    tile_keys("keys-few", 580, 300, 5, 150, 2);
    cp_section("scroll");
    tile_scroll("scroll", 580, 200, 30, 1);
    tile_scroll("scroll-narrow", 320, 200, 30, 2);
    SystemParametersInfoA(SPI_SETFONTSMOOTHING, smooth, NULL, 0);
    cp_done();
    return 0;
}
