/* lv2410.c: where a list view's keys go, what tells of a scroll, the
   tile view and large images (ctl2222.h).

   - keys (#2410): Home, End, Page Up, Page Down and the arrows from
     several items in every view (lv2377.c's 45 items in 320 x 200),
     with and without image lists; Page Down and Page Up of a list view
     of many widths ("list pages"); End and Home of the icon views with
     36 to 50 items and with items at their own places ("ends").
   - scroll (#2411): LVN_BEGINSCROLL's and LVN_ENDSCROLL's dx and dy
     for every scroll code of WM_VSCROLL and WM_HSCROLL, the wheel,
     LVM_SCROLL, LVM_ENSUREVISIBLE, the keys and a typed character, in
     the report view and the others.
   - tile (#2407): what LVM_SETVIEW and LVM_GETVIEW answer for each
     view, LVM_GETTILEVIEWINFO's defaults, LVM_SETTILEVIEWINFO's sizes,
     lines and label margin, LVM_SETTILEINFO and LVM_GETTILEINFO, the
     tiles' rectangles, places, spacing, hit tests and where the image
     and the lines of text are drawn.
   - images (#2407): the icon view's spacing, rectangles and places
     with image lists of 16 to 256 pixels.

   Only LVN_BEGINSCROLL and LVN_ENDSCROLL of the list's notifications
   are printed. Built twice (lv2410.yml): without a manifest (version
   5) and with ctl2222v6.rc (version 6). */
#include "ctl2222.h"
/* (rpcndr.h's "small" is char.) */
#undef small

#define CODE_BEGINSCROLL (LVN_FIRST - 80)
#define CODE_ENDSCROLL (LVN_FIRST - 81)
#ifndef WM_MOUSEHWHEEL
#define WM_MOUSEHWHEEL 0x020E
#endif

#define COUNT 45
#define BOTH (LVIS_SELECTED | LVIS_FOCUSED)

static HWND list;
static int next_id = 900;
static WNDPROC old_parent;

static const char *texts[14] = {"apple", "Apricot", "banana", "berry", "blue", "cherry", "avocado", "b", "Banana split", "bbq", "date", NULL, "new york", "new jersey"};
static const char *names[8] = {"Alpha", "Beta", "Charlie with a long name", "Delta", "Echo", "Fox", "Golf", "Hotel"};

static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NOTIFY) {
        NMHDR *hdr = (NMHDR *)l;
        UINT code = hdr->code;
        LRESULT r;
        if (code == (UINT)CODE_BEGINSCROLL || code == (UINT)CODE_ENDSCROLL) {
            /* NMLVSCROLL: hdr, dx, dy */
            struct { NMHDR hdr; int dx, dy; } *n = (void *)hdr;
            if (!cp_real_paint)
                printf("    notify %s %s dx %d dy %d\n", cp_hname(hdr->hwndFrom), code == (UINT)CODE_BEGINSCROLL ? "LVN_BEGINSCROLL" : "LVN_ENDSCROLL", n->dx, n->dy);
            return 0;
        }
        cp_real_paint++;
        r = CallWindowProcA(old_parent, h, m, w, l);
        cp_real_paint--;
        return r;
    }
    return CallWindowProcA(old_parent, h, m, w, l);
}

static void end_list(void) {
    cp_real_paint++;
    SetFocus(cp_parent);
    cp_flush();
    DestroyWindow(list);
    cp_flush();
    cp_real_paint--;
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

/* lv2377.c's list (45 items, a column of 200, LVS_SHOWSELALWAYS), with
   the keyboard focus, no item focused; nothing of it printed. */
static void fresh(const char *name, DWORD style, int count, int width, int height) {
    int i;
    LVCOLUMNA c;
    cp_real_paint++;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_SHOWSELALWAYS | style, 10, 10, width, height, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    cp_watch(list, name);
    memset(&c, 0, sizeof c);
    c.mask = LVCF_TEXT | LVCF_WIDTH;
    c.cx = 200;
    c.pszText = "Name";
    SendMessageA(list, LVM_INSERTCOLUMNA, 0, (LPARAM)&c);
    for (i = 0; i < count; i++) {
        LVITEMA it;
        char text[16];
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT;
        it.iItem = i;
        if (i < 14) it.pszText = texts[i] ? (LPSTR)texts[i] : LPSTR_TEXTCALLBACKA;
        else if (i == count - 1) it.pszText = "zebra";
        else {
            sprintf(text, "item%d", i);
            it.pszText = text;
        }
        SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&it);
    }
    SetFocus(list);
    cp_flush();
    cp_real_paint--;
}

/* A list of `count` items "itemN" (`named`: Alpha, Beta, ... with the
   subitems "Type N" and "N KB"), columns of `first`, 80 and 60, image
   lists of `large` and `small` pixels (0: none) set before the items,
   image N % 3 each. */
static void plain(const char *name, DWORD style, int width, int height, int count, int named, int first, int large, int small) {
    int i;
    LVCOLUMNA c;
    static const char *heads[3] = {"Name", "Type", "Size"};
    cp_real_paint++;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_SHOWSELALWAYS | style, 10, 10, width, height, cp_parent,
                           (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    cp_watch(list, name);
    for (i = 0; i < 3; i++) {
        memset(&c, 0, sizeof c);
        c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
        c.cx = i == 0 ? first : i == 1 ? 80 : 60;
        c.pszText = (LPSTR)heads[i];
        c.iSubItem = i;
        SendMessageA(list, LVM_INSERTCOLUMNA, i, (LPARAM)&c);
    }
    if (large) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images(large, large));
    if (small) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(small, small));
    for (i = 0; i < count; i++) {
        LVITEMA it;
        char text[32];
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT | LVIF_IMAGE;
        it.iItem = i;
        it.iImage = i % 3;
        if (named) it.pszText = (LPSTR)names[i % 8];
        else {
            sprintf(text, "item%d", i);
            it.pszText = text;
        }
        SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&it);
        if (named) {
            memset(&it, 0, sizeof it);
            sprintf(text, "Type %d", i);
            it.iSubItem = 1;
            it.pszText = text;
            SendMessageA(list, LVM_SETITEMTEXTA, i, (LPARAM)&it);
            sprintf(text, "%d KB", i * 37 + 1);
            it.iSubItem = 2;
            SendMessageA(list, LVM_SETITEMTEXTA, i, (LPARAM)&it);
        }
    }
    SetFocus(list);
    cp_flush();
    cp_real_paint--;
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

/* " F@x,y": the focused item and the origin (the icon views), or
   " F@topT" where the view has none. */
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

/* ---- keys ---- */

static void nav(const char *name, DWORD style, int tile, int with_images) {
    static const int starts[10] = {0, 3, 6, 12, 20, 30, 38, 41, 42, 44};
    static const UINT keys[8] = {VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN};
    int i, k;
    RECT cr;
    printf("  create %s\n", name);
    fresh(name, style, COUNT, 320, 200);
    cp_real_paint++;
    if (tile) printf("    LVM_SETVIEW 4 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0));
    if (with_images) {
        SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images(32, 32));
        SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(16, 16));
    }
    cp_flush();
    GetClientRect(list, &cr);
    printf("    client %ld %ld per page %d\n", cr.right, cr.bottom, (int)SendMessageA(list, LVM_GETCOUNTPERPAGE, 0, 0));
    places(COUNT);
    for (i = 0; i < 10; i++) {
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
        go(k == 2 ? COUNT - 1 : 0);
        for (i = 0; i < 6; i++) {
            key(keys[k]);
            spot();
        }
        printf("\n");
    }
    GetClientRect(list, &cr);
    printf("    client %ld %ld\n", cr.right, cr.bottom);
    cp_real_paint--;
    end_list();
}

/* A list view's page keys in client areas of many widths. */
static void list_pages(int column, int small, int count) {
    int w;
    printf("  list pages column %d images %d count %d\n", column, small, count);
    printf("  (next from 0, next from 13, prior from the last, prior from 40)\n");
    for (w = 120; w <= 520; w += 12) {
        RECT cr, r;
        POINT o;
        int per = 0, i;
        plain("pages", LVS_LIST, w, 200, count, 0, 100, 0, small);
        cp_real_paint++;
        if (column) SendMessageA(list, LVM_SETCOLUMNWIDTH, 0, column);
        cp_flush();
        GetClientRect(list, &cr);
        for (i = 0; i < count; i++) {
            POINT p;
            SendMessageA(list, LVM_GETITEMPOSITION, i, (LPARAM)&p);
            if (p.x == 0) per++;
        }
        r.left = LVIR_BOUNDS;
        SendMessageA(list, LVM_GETITEMRECT, 0, (LPARAM)&r);
        printf("    client %ld %ld item %ld %ld per column %d per page %d:", cr.right, cr.bottom, r.right - r.left, r.bottom - r.top, per,
               (int)SendMessageA(list, LVM_GETCOUNTPERPAGE, 0, 0));
        go(0);
        key(VK_NEXT);
        spot();
        go(13);
        key(VK_NEXT);
        spot();
        go(count - 1);
        key(VK_PRIOR);
        spot();
        go(40);
        key(VK_PRIOR);
        spot();
        o.x = o.y = 0;
        printf("\n");
        cp_real_paint--;
        end_list();
    }
}

/* End and Home of an icon view of 36 to 50 items. */
static void ends(const char *name, DWORD style, int width, int large, int small) {
    int count;
    printf("  ends %s (from: end home)\n", name);
    for (count = 36; count <= 50; count++) {
        int starts[7], i, per = 0;
        starts[0] = 0;
        starts[1] = 1;
        starts[2] = 3;
        starts[3] = 6;
        starts[4] = count / 2;
        starts[5] = count - 2;
        starts[6] = count - 1;
        plain("ends", style, width, 200, count, 0, 100, large, small);
        cp_real_paint++;
        for (i = 0; i < count; i++) {
            POINT p, first;
            SendMessageA(list, LVM_GETITEMPOSITION, i, (LPARAM)&p);
            if (i == 0) first = p;
            if (p.y == first.y) per++;
        }
        printf("    count %d per row %d:", count, per);
        for (i = 0; i < 7; i++) {
            printf(" %d:", starts[i]);
            go(starts[i]);
            key(VK_END);
            spot();
            go(starts[i]);
            key(VK_HOME);
            spot();
        }
        printf("\n");
        cp_real_paint--;
        end_list();
    }
}

/* End and Home with six items at their own places. */
static void ends_placed(const char *name, DWORD style, const POINT *at) {
    int i;
    plain("placed", style, 400, 200, 6, 0, 100, 32, 16);
    cp_real_paint++;
    for (i = 0; i < 6; i++) SendMessageA(list, LVM_SETITEMPOSITION, i, MAKELPARAM(at[i].x, at[i].y));
    cp_flush();
    printf("  ends %s (from: end home)\n", name);
    places(6);
    printf("   ");
    for (i = 0; i < 6; i++) {
        printf(" %d:", i);
        go(i);
        key(VK_END);
        spot();
        go(i);
        key(VK_HOME);
        spot();
    }
    printf("\n");
    cp_real_paint--;
    end_list();
}

/* LVM_FINDITEM's LVFI_NEARESTXY from a grid of points, for each key
   it takes as a direction: the item found (-1: none). */
static void nearest(const char *name, DWORD style, int tile, int count, int large, int small, const POINT *at, int scrolled) {
    static const UINT keys[8] = {VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_LEFT, VK_UP, VK_RIGHT, VK_DOWN};
    static const int xs[15] = {-100, 0, 10, 21, 30, 43, 64, 86, 107, 150, 193, 236, 280, 400, 1000};
    static const int ys[13] = {-100, 0, 2, 20, 45, 100, 174, 250, 303, 330, 400, 1000, 5000};
    RECT v, cr;
    POINT o;
    int i, k, x, y;
    plain("nearest", style, 320, 200, count, 0, 100, large, small);
    cp_real_paint++;
    if (tile) SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0);
    if (at)
        for (i = 0; i < count; i++) SendMessageA(list, LVM_SETITEMPOSITION, i, MAKELPARAM(at[i].x, at[i].y));
    cp_flush();
    if (scrolled) SendMessageA(list, LVM_SCROLL, 0, scrolled);
    cp_flush();
    GetClientRect(list, &cr);
    printf("  nearest %s: client %ld %ld", name, cr.right, cr.bottom);
    v.left = v.top = v.right = v.bottom = -9;
    if (SendMessageA(list, LVM_GETVIEWRECT, 0, (LPARAM)&v)) printf(" view %ld %ld %ld %ld", v.left, v.top, v.right, v.bottom);
    o.x = o.y = -777;
    if (SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o)) printf(" origin %ld %ld", o.x, o.y);
    printf("\n");
    places(count);
    printf("    x:");
    for (x = 0; x < 15; x++) printf(" %d", xs[x]);
    printf("\n");
    for (k = 0; k < 8; k++) {
        printf("    key %u\n", keys[k]);
        for (y = 0; y < 13; y++) {
            printf("      y %d:", ys[y]);
            for (x = 0; x < 15; x++) {
                LVFINDINFOA fi;
                memset(&fi, 0, sizeof fi);
                fi.flags = LVFI_NEARESTXY;
                fi.pt.x = xs[x];
                fi.pt.y = ys[y];
                fi.vkDirection = keys[k];
                printf(" %d", (int)SendMessageA(list, LVM_FINDITEMA, (WPARAM)-1, (LPARAM)&fi));
            }
            printf("\n");
        }
    }
    /* (And the keys themselves from three items, to set against it.) */
    for (i = 0; i < 3; i++) {
        int s = i == 0 ? 0 : i == 1 ? count / 2 : count - 1;
        POINT p;
        go(s);
        p.x = p.y = -777;
        SendMessageA(list, LVM_GETITEMPOSITION, s, (LPARAM)&p);
        printf("    keys from %d at %ld,%ld:", s, p.x, p.y);
        for (k = 0; k < 8; k++) {
            go(s);
            key(keys[k]);
            printf(" %d", focused());
        }
        printf("\n");
    }
    cp_real_paint--;
    end_list();
}

static void keys(void) {
    static const POINT small_at[6] = {{0, 0}, {130, 5}, {260, 0}, {60, 30}, {200, 40}, {10, 70}};
    static const POINT large_at[6] = {{21, 2}, {150, 20}, {250, 2}, {80, 90}, {200, 100}, {30, 150}};
    static const POINT low_at[6] = {{250, 150}, {150, 20}, {21, 2}, {80, 90}, {200, 100}, {30, 140}};
    cp_section("keys");
    printf("  (home end prior next left up right down: the focused item and the origin or top index)\n");
    nav("icon", LVS_ICON, 0, 0);
    nav("icon-images", LVS_ICON, 0, 1);
    nav("small", LVS_SMALLICON, 0, 0);
    nav("small-images", LVS_SMALLICON, 0, 1);
    nav("list", LVS_LIST, 0, 0);
    nav("list-images", LVS_LIST, 0, 1);
    nav("report", LVS_REPORT, 0, 0);
    nav("report-images", LVS_REPORT, 0, 1);
    nav("tile", LVS_ICON, 1, 0);
    nav("tile-images", LVS_ICON, 1, 1);
    list_pages(0, 0, 60);
    list_pages(0, 16, 60);
    list_pages(150, 0, 60);
    list_pages(64, 0, 200);
    ends("icon", LVS_ICON, 320, 0, 0);
    ends("icon-images", LVS_ICON, 320, 32, 16);
    ends("icon-wide", LVS_ICON, 400, 0, 0);
    ends("small", LVS_SMALLICON, 320, 0, 0);
    ends("small-images", LVS_SMALLICON, 320, 32, 16);
    ends_placed("small placed", LVS_SMALLICON, small_at);
    ends_placed("large placed", LVS_ICON, large_at);
    ends_placed("large placed low", LVS_ICON, low_at);
    ends_placed("small placed low", LVS_SMALLICON, low_at);
    nearest("icon", LVS_ICON, 0, 45, 0, 0, NULL, 0);
    nearest("icon 38", LVS_ICON, 0, 38, 0, 0, NULL, 0);
    nearest("icon-images", LVS_ICON, 0, 45, 32, 16, NULL, 0);
    nearest("icon-images 38", LVS_ICON, 0, 38, 32, 16, NULL, 0);
    nearest("icon-images scrolled", LVS_ICON, 0, 45, 32, 16, NULL, 150);
    nearest("icon scrolled", LVS_ICON, 0, 45, 0, 0, NULL, 60);
    nearest("small", LVS_SMALLICON, 0, 45, 0, 0, NULL, 0);
    nearest("small-images", LVS_SMALLICON, 0, 45, 32, 16, NULL, 0);
    nearest("small-images 38", LVS_SMALLICON, 0, 38, 32, 16, NULL, 0);
    nearest("large placed", LVS_ICON, 0, 6, 32, 16, large_at, 0);
    nearest("small placed", LVS_SMALLICON, 0, 6, 32, 16, small_at, 0);
    nearest("large placed low", LVS_ICON, 0, 6, 32, 16, low_at, 0);
    nearest("list", LVS_LIST, 0, 45, 0, 0, NULL, 0);
    nearest("report", LVS_REPORT, 0, 45, 0, 0, NULL, 0);
    nearest("tile", LVS_ICON, 1, 45, 32, 16, NULL, 0);
}

/* ---- scroll ---- */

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

static void where(LRESULT answer) {
    POINT o;
    o.x = o.y = -777;
    cp_real_paint++;
    printf("    -> %ld focus %d top %d", (long)answer, focused(), (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
    if (SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&o)) printf(" origin %ld %ld", o.x, o.y);
    bar(SB_VERT, "v");
    bar(SB_HORZ, "h");
    cp_real_paint--;
    printf("\n");
}

static void step(const char *what, UINT m, WPARAM w, LPARAM l) {
    LRESULT r;
    printf("  %s\n", what);
    r = SendMessageA(list, m, w, l);
    cp_flush();
    where(r);
}

static void typed(int c) {
    if (c >= 32 && c < 127) printf("  char '%c'\n", c);
    else printf("  char %d\n", c);
    PostMessageA(list, WM_CHAR, c, 1);
    cp_flush();
    where(0);
}

static void scroll_of(const char *name, DWORD style, int tile, int large, int small) {
    static const char *codes[9] = {"SB_LINEUP", "SB_LINEDOWN", "SB_PAGEUP", "SB_PAGEDOWN", "SB_THUMBPOSITION", "SB_THUMBTRACK", "SB_TOP", "SB_BOTTOM", "SB_ENDSCROLL"};
    static const int vs[14][2] = {{SB_LINEDOWN, 0}, {SB_LINEDOWN, 0}, {SB_LINEUP, 0}, {SB_LINEUP, 0}, {SB_LINEUP, 0}, {SB_PAGEDOWN, 0}, {SB_PAGEUP, 0},
                                  {SB_BOTTOM, 0}, {SB_LINEDOWN, 0}, {SB_TOP, 0}, {SB_THUMBTRACK, 5}, {SB_THUMBPOSITION, 9}, {SB_ENDSCROLL, 0}, {SB_TOP, 0}};
    static const int hs[8][2] = {{SB_LINEDOWN, 0}, {SB_LINEUP, 0}, {SB_PAGEDOWN, 0}, {SB_PAGEUP, 0}, {SB_BOTTOM, 0}, {SB_TOP, 0}, {SB_THUMBTRACK, 20}, {SB_TOP, 0}};
    static const int wheels[10] = {-120, -120, 120, 120, 120, -360, -40, -40, -40, 1200};
    static const int moves[8][2] = {{0, 40}, {0, -40}, {30, 0}, {-30, 0}, {0, 0}, {0, 5000}, {0, -5000}, {5000, 0}};
    static const int shown[5] = {30, 30, 44, 0, 20};
    static const UINT keys[9] = {VK_END, VK_HOME, VK_NEXT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_RIGHT, VK_LEFT, VK_HOME};
    char what[64];
    int i;
    POINT p;
    printf("  create %s\n", name);
    plain(name, style, 320, 200, COUNT, 0, 260, large, small);
    cp_real_paint++;
    if (tile) printf("    LVM_SETVIEW 4 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0));
    cp_flush();
    cp_real_paint--;
    where(0);
    for (i = 0; i < 14; i++) {
        sprintf(what, "WM_VSCROLL %s %d", codes[vs[i][0]], vs[i][1]);
        step(what, WM_VSCROLL, MAKEWPARAM(vs[i][0], vs[i][1]), 0);
    }
    for (i = 0; i < 8; i++) {
        sprintf(what, "WM_HSCROLL %s %d", codes[hs[i][0]], hs[i][1]);
        step(what, WM_HSCROLL, MAKEWPARAM(hs[i][0], hs[i][1]), 0);
    }
    p.x = 100;
    p.y = 100;
    ClientToScreen(list, &p);
    for (i = 0; i < 10; i++) {
        sprintf(what, "WM_MOUSEWHEEL %d", wheels[i]);
        step(what, WM_MOUSEWHEEL, MAKEWPARAM(0, wheels[i]), MAKELPARAM(p.x, p.y));
    }
    step("WM_MOUSEHWHEEL 120", WM_MOUSEHWHEEL, MAKEWPARAM(0, 120), MAKELPARAM(p.x, p.y));
    step("WM_MOUSEHWHEEL -120", WM_MOUSEHWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(p.x, p.y));
    step("WM_HSCROLL SB_TOP 0", WM_HSCROLL, SB_TOP, 0);
    for (i = 0; i < 8; i++) {
        sprintf(what, "LVM_SCROLL %d %d", moves[i][0], moves[i][1]);
        step(what, LVM_SCROLL, moves[i][0], moves[i][1]);
    }
    step("LVM_SCROLL -5000 0", LVM_SCROLL, (WPARAM)-5000, 0);
    for (i = 0; i < 5; i++) {
        sprintf(what, "LVM_ENSUREVISIBLE %d", shown[i]);
        step(what, LVM_ENSUREVISIBLE, shown[i], FALSE);
    }
    step("LVM_ENSUREVISIBLE 0", LVM_ENSUREVISIBLE, 0, FALSE);
    cp_real_paint++;
    set_state(0, BOTH, BOTH);
    cp_real_paint--;
    for (i = 0; i < 13; i++) {
        printf("  key %u\n", VK_DOWN);
        key(VK_DOWN);
        where(0);
    }
    for (i = 0; i < 9; i++) {
        printf("  key %u\n", keys[i]);
        key(keys[i]);
        where(0);
    }
    typed('i');
    typed('t');
    typed('e');
    typed('m');
    typed('4');
    typed(27);
    typed('i');
    key(VK_END);
    where(0);
    step("LVM_DELETEITEM 44", LVM_DELETEITEM, 44, 0);
    step("LVM_DELETEITEM 43", LVM_DELETEITEM, 43, 0);
    step("LVM_DELETEITEM 0", LVM_DELETEITEM, 0, 0);
    end_list();
}

static void scrolls(void) {
    cp_section("scroll");
    printf("  (-> the answer, the focused item, the top index, the origin, the bars)\n");
    scroll_of("report", LVS_REPORT, 0, 0, 0);
    scroll_of("report-images", LVS_REPORT, 0, 32, 16);
    scroll_of("icon", LVS_ICON, 0, 0, 0);
    scroll_of("icon-images", LVS_ICON, 0, 32, 16);
    scroll_of("small", LVS_SMALLICON, 0, 0, 0);
    scroll_of("list", LVS_LIST, 0, 0, 0);
    scroll_of("tile", LVS_ICON, 1, 32, 16);
}

/* ---- tile ---- */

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
    memset(&tv, 0, sizeof tv);
    tv.cbSize = sizeof tv;
    tv.dwMask = LVTVIM_TILESIZE | LVTVIM_COLUMNS | LVTVIM_LABELMARGIN;
    tv.dwFlags = 0x99;
    tv.sizeTile.cx = tv.sizeTile.cy = -9;
    tv.cLines = -9;
    tv.rcLabelMargin.left = tv.rcLabelMargin.top = tv.rcLabelMargin.right = tv.rcLabelMargin.bottom = -9;
    SendMessageA(list, LVM_GETTILEVIEWINFO, 0, (LPARAM)&tv);
    printf("    tile info flags %lx size %ld %ld lines %d margin %ld %ld %ld %ld\n", tv.dwFlags, tv.sizeTile.cx, tv.sizeTile.cy, tv.cLines, tv.rcLabelMargin.left,
           tv.rcLabelMargin.top, tv.rcLabelMargin.right, tv.rcLabelMargin.bottom);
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
    printf("  tiles %s: mask %lx flags %lx size %d %d lines %d -> %ld\n", what, mask, flags, cx, cy, lines, (long)r);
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
    SendMessageA(list, LVM_GETTILEINFO, 0, (LPARAM)&ti);
    printf(" LVM_GETTILEINFO columns %u: %u %u %u;", ti.cColumns, got[0], got[1], got[2]);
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
    printf("    hits item %d (flags/item) x %ld..%ld:\n", item, b.left - 3, b.right + 3);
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

/* What is drawn in an item's bounds: the image's box, and for each run
   of pixel rows with anything else than the window's colour, the
   columns it spans and the colour classes there (cp_letters). */
static void drawn(int item) {
    RECT b, im;
    int x, y, any = 0, run = -1, lo = 0, hi = 0, seen = 0, i;
    b.left = LVIR_BOUNDS;
    SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&b);
    if (b.left < 0) b.left = 0;
    if (b.top < 0) b.top = 0;
    if (b.right > shot_w) b.right = shot_w;
    if (b.bottom > shot_h) b.bottom = shot_h;
    SetRect(&im, 99999, 99999, -1, -1);
    for (y = b.top; y < b.bottom; y++)
        for (x = b.left; x < b.right; x++) {
            int c = class_at(x, y);
            if (c >= 1 && c <= 3) {
                any = 1;
                if (x < im.left) im.left = x;
                if (y < im.top) im.top = y;
                if (x >= im.right) im.right = x + 1;
                if (y >= im.bottom) im.bottom = y + 1;
            }
        }
    printf("    drawn item %d in %ld %ld %ld %ld:", item, b.left, b.top, b.right, b.bottom);
    if (any) printf(" image %ld %ld %ld %ld;", im.left, im.top, im.right, im.bottom);
    else printf(" image none;");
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
    cp_real_paint++;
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
    set_state(-1, 0, BOTH);
    cp_real_paint--;
}

static void set_views(void) {
    static const DWORD styles[4] = {LVS_ICON, LVS_REPORT, LVS_SMALLICON, LVS_LIST};
    static const int views[9] = {4, 0, 1, 2, 3, 4, 5, 7, -1};
    int s, v;
    for (s = 0; s < 4; s++) {
        plain("views", styles[s], 320, 200, 8, 1, 100, 32, 16);
        cp_real_paint++;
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
        cp_real_paint--;
        end_list();
    }
}

static void tiles(const char *name, int width, int height, int large, int small, int count, int deep) {
    LVITEMA it;
    HFONT font;
    int i;
    printf("  create %s %d x %d images %d and %d, %d items\n", name, width, height, large, small, count);
    plain(name, LVS_ICON, width, height, count, 1, 100, large, small);
    cp_real_paint++;
    printf("  LVM_SETVIEW 4 -> %d, LVM_GETVIEW %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0), (int)SendMessageA(list, LVM_GETVIEW, 0, 0));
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
    set_tiles("two lines", LVTVIM_COLUMNS, 0, 0, 0, 2, 0, count);
    cp_real_paint--;
    if (deep) {
        pictures("two lines", count);
        cp_real_paint++;
        hits(0);
        hits(1);
        hits(count - 1);
        cp_real_paint--;
    }
    cp_real_paint++;
    set_tiles("three lines", LVTVIM_COLUMNS, 0, 0, 0, 3, 0, count);
    set_tiles("no lines", LVTVIM_COLUMNS, 0, 0, 0, 0, 0, count);
    set_tiles("two lines again", LVTVIM_COLUMNS, 0, 0, 0, 2, 0, count);
    set_tiles("fixed width 150", LVTVIM_TILESIZE, LVTVIF_FIXEDWIDTH, 150, 0, 0, 0, count);
    set_tiles("fixed height 70", LVTVIM_TILESIZE, LVTVIF_FIXEDHEIGHT, 0, 70, 0, 0, count);
    set_tiles("fixed size 180 x 40", LVTVIM_TILESIZE, LVTVIF_FIXEDSIZE, 180, 40, 0, 0, count);
    cp_real_paint--;
    if (deep) {
        pictures("fixed size 180 x 40", count);
        cp_real_paint++;
        hits(1);
        cp_real_paint--;
    }
    cp_real_paint++;
    set_tiles("fixed size 60 x 20", LVTVIM_TILESIZE, LVTVIF_FIXEDSIZE, 60, 20, 0, 0, count);
    set_tiles("flags without the mask", 0, LVTVIF_FIXEDSIZE, 90, 90, 0, 0, count);
    set_tiles("auto size", LVTVIM_TILESIZE, LVTVIF_AUTOSIZE, 0, 0, 0, 0, count);
    set_tiles("label margin 4 3 2 1", LVTVIM_LABELMARGIN, 0, 0, 0, 0, 1, count);
    cp_real_paint--;
    if (deep) {
        pictures("label margin", count);
        cp_real_paint++;
        hits(1);
        cp_real_paint--;
    }
    cp_real_paint++;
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
    cp_real_paint--;
    if (deep) pictures("long texts", count);
    cp_real_paint++;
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
    cp_real_paint--;
    end_list();
    DeleteObject(font);
}

/* Tiles in a client area wide enough for several to a row: of the
   width the list finds or `cx` fixed before the view is set; then two
   lines, LVM_ARRANGE, and the list 150 narrower. */
static void tile_grid(const char *name, DWORD style, int width, int cx, int count) {
    printf("  create %s %d x 300, tiles %d wide, %d items\n", name, width, cx, count);
    plain(name, LVS_ICON | style, width, 300, count, 1, 100, 32, 16);
    cp_real_paint++;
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
    printf("  150 narrower\n");
    tile_report(count);
    printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
    tile_report(count);
    printf("  LVM_SETVIEW 0 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_ICON, 0));
    cp_flush();
    places(count);
    printf("  LVM_SETVIEW 4 -> %d\n", (int)SendMessageA(list, LVM_SETVIEW, LV_VIEW_TILE, 0));
    tile_report(count);
    cp_real_paint--;
    end_list();
}

static void tile_section(void) {
    cp_section("tile");
    tile_grid("grid", 0, 580, 0, 14);
    tile_grid("grid-150", 0, 580, 150, 14);
    tile_grid("grid-150-auto", LVS_AUTOARRANGE, 580, 150, 14);
    tile_grid("grid-100", 0, 400, 100, 14);
    tile_grid("grid-left", LVS_ALIGNLEFT, 580, 150, 14);
    set_views();
    tiles("tile-bare", 320, 200, 0, 0, 12, 0);
    tiles("tile-32", 320, 200, 32, 16, 12, 1);
    tiles("tile-48", 500, 300, 48, 16, 12, 1);
    tiles("tile-small-only", 320, 200, 0, 16, 12, 0);
    tiles("tile-wide-32", 500, 200, 32, 16, 30, 0);
    tiles("tile-96", 560, 380, 96, 16, 12, 0);
}

/* ---- images ---- */

static void image_sizes(int before) {
    static const int sizes[10][2] = {{16, 16}, {24, 24}, {32, 32}, {48, 48}, {64, 64}, {96, 96}, {128, 128}, {256, 256}, {48, 32}, {32, 48}};
    int s;
    for (s = 0; s < 10; s++) {
        int cx = sizes[s][0], cy = sizes[s][1];
        printf("  icons %d x %d set %s the items\n", cx, cy, before ? "before" : "after");
        plain("icons", LVS_ICON, 580, 400, 12, 1, 100, 0, 16);
        cp_real_paint++;
        if (before) {
            /* (The same list made again with the images first.) */
            int i;
            SendMessageA(list, LVM_DELETEALLITEMS, 0, 0);
            SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images(cx, cy));
            for (i = 0; i < 12; i++) {
                LVITEMA it;
                memset(&it, 0, sizeof it);
                it.mask = LVIF_TEXT | LVIF_IMAGE;
                it.iItem = i;
                it.iImage = i % 3;
                it.pszText = (LPSTR)names[i % 8];
                SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&it);
            }
        } else
            SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images(cx, cy));
        cp_flush();
        geometry();
        item_line(0);
        item_line(1);
        item_line(2);
        item_line(11);
        places(12);
        if (!before) {
            printf("  LVM_ARRANGE LVA_DEFAULT -> %d\n", (int)SendMessageA(list, LVM_ARRANGE, LVA_DEFAULT, 0));
            cp_flush();
            geometry();
            places(12);
        }
        shoot();
        drawn(0);
        drawn(2);
        unshoot();
        cp_real_paint--;
        end_list();
    }
}

static void image_section(void) {
    cp_section("images");
    image_sizes(1);
    image_sizes(0);
}

int main(void) {
    BOOL smooth = FALSE;
    cp_init("lv2410");
    old_parent = (WNDPROC)SetWindowLongPtrA(cp_parent, GWLP_WNDPROC, (LONG_PTR)parent_proc);
    /* (Text in its own colour alone, for the pictures.) */
    SystemParametersInfoA(SPI_GETFONTSMOOTHING, 0, &smooth, 0);
    SystemParametersInfoA(SPI_SETFONTSMOOTHING, FALSE, NULL, 0);
    printf("font smoothing was %d\n", smooth);
    keys();
    scrolls();
    tile_section();
    image_section();
    SystemParametersInfoA(SPI_SETFONTSMOOTHING, smooth, NULL, 0);
    cp_done();
    return 0;
}
