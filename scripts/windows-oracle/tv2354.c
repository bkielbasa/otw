/* tv2354.c: what tv2305.c left open about a tree view (#2354), on
   ctl2222.h and ctl2304.h.

   - check boxes: TVS_CHECKBOXES trees with image lists of several sizes
     (and rows made higher): the size of the state image list the tree
     made, the labels' rectangles, TVM_HITTEST along two rows, the first
     row's picture; the lists given in another order, after a paint, and
     the style given after the tree is made; every notification as it
     comes (version 6's TVN_ITEMCHANGING and TVN_ITEMCHANGED);
   - indents: image lists of 16, 24, 32 and 48 with TVM_SETINDENT from 5
     to 50, with and without lines and buttons, three levels;
   - sorted: TVI_SORT inserts among items whose text is the parent's
     (LPSTR_TEXTCALLBACK) and TVM_SORTCHILDREN: what the parent is asked
     and the order the items end in;
   - destroyed: what a tree with a selection, expanded items and checked
     items tells its parent as it is destroyed, and as TVI_ROOT is
     deleted;
   - glyphs: the colours of the expand button of a collapsed and of an
     expanded item, pixel by pixel as hexadecimal, with lines and
     without.

   Built twice (tv2354.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"
#include "ctl2304.h"

static HWND tree;

#define ABSENT (-2)

static HTREEITEM add_after(const char *name, HTREEITEM parent, HTREEITEM after, const char *text, int image, UINT state) {
    TVINSERTSTRUCTA is;
    HTREEITEM h;
    memset(&is, 0, sizeof is);
    is.hParent = parent;
    is.hInsertAfter = after;
    is.item.mask = TVIF_TEXT | TVIF_PARAM;
    if (image != ABSENT) {
        is.item.mask |= TVIF_IMAGE | TVIF_SELECTEDIMAGE;
        is.item.iImage = image;
        is.item.iSelectedImage = image;
    }
    if (state) {
        is.item.mask |= TVIF_STATE;
        is.item.state = state;
        is.item.stateMask = state;
    }
    is.item.pszText = (LPSTR)text;
    is.item.lParam = 7;
    h = (HTREEITEM)SendMessageA(tree, TVM_INSERTITEMA, 0, (LPARAM)&is);
    cp_handle(h, name);
    return h;
}

static HTREEITEM add(const char *name, HTREEITEM parent, const char *text, int image, UINT state) {
    return add_after(name, parent, TVI_LAST, text, image, state);
}

static void text_rect(HTREEITEM h) {
    RECT r;
    LRESULT got;
    *(HTREEITEM *)&r = h;
    got = SendMessageA(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r);
    if (got) printf("    %s text %ld %ld %ld %ld\n", cp_hname(h), r.left, r.top, r.right, r.bottom);
    else printf("    %s text none\n", cp_hname(h));
}

/* TVM_HITTEST along a row: "x:flags" where the flags change. */
static void sweep(int y) {
    RECT c;
    int x;
    UINT last = 0xFFFFFFFF;
    GetClientRect(tree, &c);
    printf("    hits y %d:", y);
    for (x = 0; x < c.right; x++) {
        TVHITTESTINFO h;
        memset(&h, 0, sizeof h);
        h.pt.x = x;
        h.pt.y = y;
        SendMessageA(tree, TVM_HITTEST, 0, (LPARAM)&h);
        if (h.flags != last) {
            printf(" %d:%x", x, h.flags);
            last = h.flags;
        }
    }
    printf("\n");
}

/* An image list of three plain red images. */
static HIMAGELIST plain_list(int cx, int cy) {
    HIMAGELIST il = ImageList_Create(cx, cy, ILC_COLOR24, 3, 1);
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bm = CreateCompatibleBitmap(screen, cx * 3, cy);
    HGDIOBJ old = SelectObject(dc, bm);
    RECT r;
    HBRUSH b = CreateSolidBrush(RGB(255, 0, 0));
    SetRect(&r, 0, 0, cx * 3, cy);
    FillRect(dc, &r, b);
    DeleteObject(b);
    SelectObject(dc, old);
    ImageList_Add(il, bm, NULL);
    DeleteObject(bm);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return il;
}

static void state_list(const char *when) {
    HIMAGELIST il = (HIMAGELIST)SendMessageA(tree, TVM_GETIMAGELIST, TVSIL_STATE, 0);
    int cx = 0, cy = 0;
    if (il && ImageList_GetIconSize(il, &cx, &cy)) printf("    %s: state images %d x %d, %d of them\n", when, cx, cy, ImageList_GetImageCount(il));
    else printf("    %s: state images none\n", when);
}

static void measures(void) {
    printf("    height %d indent %d\n", (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0), (int)SendMessageA(tree, TVM_GETINDENT, 0, 0));
}

/* ---- check boxes ---- */

static void two_rows(HTREEITEM root, HTREEITEM child) {
    measures();
    text_rect(root);
    text_rect(child);
    sweep(5);
    sweep((int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0) + 5);
}

static void boxes(DWORD style, int cx, int cy, int height, int picture) {
    HTREEITEM root, child;
    HIMAGELIST images = 0;
    printf("  boxes style %lx images %d x %d height %d:\n", style, cx, cy, height);
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_CHECKBOXES | style, 10, 10, 220, 200, 550);
    state_list("made");
    if (height) SendMessageA(tree, TVM_SETITEMHEIGHT, height, 0);
    if (cx) {
        images = plain_list(cx, cy);
        SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)images);
    }
    state_list("after the images");
    root = add("root", TVI_ROOT, "Root", 0, 0);
    child = add("child", root, "Child", 1, 0);
    state_list("after the items");
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    cp_flush();
    state_list("after a paint");
    two_rows(root, child);
    if (picture) cg_grid(tree, "the first row", 0, 0, 110, (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0));
    cg_drop(tree);
    if (images) ImageList_Destroy(images);
}

/* The lists given in another order: 0 the images after the items and a
   paint; 1 a state list of 16 first, then the images; 2 the images
   twice; 3 the style given after the tree is made, then the images; 4
   no images, the items, a paint, then the rows made 40 high; 5 the
   images of 32, then images of 16; 6 the images of 32, then none. */
static void boxes_order(int order) {
    HTREEITEM root, child;
    HIMAGELIST images = plain_list(32, 32), sixteen = plain_list(16, 16);
    printf("  boxes order %d:\n", order);
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | (order == 3 ? 0 : TVS_CHECKBOXES), 10, 10, 220, 200, 551);
    if (order == 1) {
        printf("    a state list of 16\n");
        SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_STATE, (LPARAM)sixteen);
    }
    if (order == 3) {
        printf("    the style\n");
        SetWindowLongA(tree, GWL_STYLE, GetWindowLongA(tree, GWL_STYLE) | TVS_CHECKBOXES);
        state_list("after the style");
    }
    if (order == 1 || order == 2 || order == 3 || order == 5 || order == 6) {
        printf("    the images\n");
        SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)images);
        state_list("after the images");
    }
    if (order == 2) {
        printf("    the images again\n");
        SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)images);
    }
    if (order == 5 || order == 6) {
        printf("    other images\n");
        SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)(order == 5 ? sixteen : 0));
        state_list("after the other images");
    }
    printf("    the items\n");
    root = add("root", TVI_ROOT, "Root", 0, 0);
    child = add("child", root, "Child", 1, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    printf("    a paint\n");
    cp_flush();
    state_list("after a paint");
    if (order == 0) {
        printf("    the images\n");
        SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)images);
        cp_flush();
        state_list("after the images");
    }
    if (order == 4) {
        printf("    rows of 40\n");
        SendMessageA(tree, TVM_SETITEMHEIGHT, 40, 0);
        cp_flush();
        state_list("after the height");
    }
    two_rows(root, child);
    printf("    checked\n");
    {
        TVITEMA it;
        memset(&it, 0, sizeof it);
        it.mask = TVIF_HANDLE | TVIF_STATE;
        it.hItem = child;
        it.stateMask = TVIS_STATEIMAGEMASK;
        it.state = INDEXTOSTATEIMAGEMASK(2);
        SendMessageA(tree, TVM_SETITEMA, 0, (LPARAM)&it);
    }
    printf("    destroyed\n");
    cg_drop(tree);
    ImageList_Destroy(images);
    ImageList_Destroy(sixteen);
}

/* Image lists given one after another to a TVS_CHECKBOXES tree: each
   step is a size (0: none) and whether it is the state list ('s') or
   the normal one ('n'); 'p' paints. */
static void boxes_steps(const char *steps) {
    HTREEITEM root, child;
    const char *s;
    printf("  boxes steps %s:\n", steps);
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_CHECKBOXES, 10, 10, 220, 200, 557);
    for (s = steps; *s; s++) {
        int size = 0;
        char kind = *s++;
        while (*s >= '0' && *s <= '9') size = size * 10 + (*s++ - '0');
        if (kind == 'p') {
            cp_flush();
            state_list("after a paint");
        } else {
            char when[40];
            SendMessageA(tree, TVM_SETIMAGELIST, kind == 's' ? TVSIL_STATE : TVSIL_NORMAL, (LPARAM)(size ? plain_list(size, size) : 0));
            sprintf(when, "after %s of %d", kind == 's' ? "a state list" : "images", size);
            state_list(when);
        }
        if (!*s) break;
    }
    root = add("root", TVI_ROOT, "Root", 0, 0);
    child = add("child", root, "Child", 1, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    cp_flush();
    state_list("after the items and a paint");
    two_rows(root, child);
    cg_drop(tree);
}

/* ---- indents ---- */

static void indents(void) {
    static const int sizes[4] = {16, 24, 32, 48};
    static const int widths[16] = {5, 10, 16, 19, 20, 24, 28, 30, 31, 32, 33, 34, 35, 36, 40, 50};
    static const DWORD styles[3] = {0, TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, TVS_HASLINES | TVS_HASBUTTONS};
    int s, i, n;
    cp_section("indents");
    for (s = 0; s < 3; s++)
        for (i = 0; i < 4; i++) {
            HIMAGELIST images = plain_list(sizes[i], sizes[i]);
            for (n = -1; n < 16; n++) {
                HTREEITEM root, child, leaf;
                int height;
                cg_mark();
                tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | styles[s], 10, 10, 320, 200, 552);
                SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)images);
                if (n >= 0) SendMessageA(tree, TVM_SETINDENT, widths[n], 0);
                root = add("root", TVI_ROOT, "Root", 0, 0);
                child = add("child", root, "Child", 1, 0);
                leaf = add("leaf", child, "Leaf", 1, 0);
                SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
                SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)child);
                cp_flush();
                height = (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0);
                printf("  style %lx images %d indent %d: height %d indent %d\n", styles[s], sizes[i], n < 0 ? 0 : widths[n], height,
                       (int)SendMessageA(tree, TVM_GETINDENT, 0, 0));
                text_rect(root);
                text_rect(child);
                text_rect(leaf);
                sweep(5);
                sweep(height + 5);
                sweep(2 * height + 5);
                cg_drop(tree);
            }
            ImageList_Destroy(images);
        }
}

/* ---- sorted ---- */

static void order_line(const char *what, HTREEITEM parent) {
    HTREEITEM h = (HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CHILD, (LPARAM)parent);
    printf("    %s:", what);
    while (h) {
        printf(" %s", cp_hname(h));
        h = (HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_NEXT, (LPARAM)h);
    }
    printf("\n");
}

static void sorted(void) {
    HTREEITEM top;
    cp_section("sorted");
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASLINES, 10, 10, 220, 200, 553);
    printf("  texts kept, at the top\n");
    add_after("m", TVI_ROOT, TVI_SORT, "m", ABSENT, 0);
    add_after("b", TVI_ROOT, TVI_SORT, "b", ABSENT, 0);
    add_after("x", TVI_ROOT, TVI_SORT, "x", ABSENT, 0);
    add_after("d", TVI_ROOT, TVI_SORT, "d", ABSENT, 0);
    order_line("the top items", TVI_ROOT);
    printf("  a callback text among them (the parent answers cb-h?)\n");
    add_after("cb1", TVI_ROOT, TVI_SORT, LPSTR_TEXTCALLBACKA, ABSENT, 0);
    order_line("the top items", TVI_ROOT);
    printf("  a kept text after it\n");
    add_after("c", TVI_ROOT, TVI_SORT, "c", ABSENT, 0);
    order_line("the top items", TVI_ROOT);
    printf("  a kept text after it, last\n");
    add_after("z", TVI_ROOT, TVI_SORT, "z", ABSENT, 0);
    order_line("the top items", TVI_ROOT);
    printf("  a second callback text\n");
    add_after("cb2", TVI_ROOT, TVI_SORT, LPSTR_TEXTCALLBACKA, ABSENT, 0);
    order_line("the top items", TVI_ROOT);
    printf("  a paint\n");
    cp_flush();
    printf("  one more kept text\n");
    add_after("a", TVI_ROOT, TVI_SORT, "a", ABSENT, 0);
    order_line("the top items", TVI_ROOT);
    printf("  children put in last, then sorted\n");
    top = (HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_ROOT, 0);
    add("k3", top, "k3", ABSENT, 0);
    add("kcb", top, LPSTR_TEXTCALLBACKA, ABSENT, 0);
    add("k1", top, "k1", ABSENT, 0);
    add("K2", top, "K2", ABSENT, 0);
    order_line("the children", top);
    SENDP(tree, TVM_SORTCHILDREN, 0, top);
    order_line("the children sorted", top);
    SENDP(tree, TVM_SORTCHILDREN, 0, top);
    order_line("the children sorted again", top);
    printf("  a child sorted in, the parent collapsed\n");
    add_after("k0", top, TVI_SORT, "k0", ABSENT, 0);
    order_line("the children", top);
    printf("  a child sorted in, the parent expanded\n");
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)top);
    cp_flush();
    add_after("k4", top, TVI_SORT, "k4", ABSENT, 0);
    order_line("the children", top);
    printf("  destroyed\n");
    cg_drop(tree);
}

/* ---- destroyed ---- */

static void destroyed(DWORD style, int whole) {
    HTREEITEM root, kid1, kid2, last;
    printf("  destroyed style %lx, %s:\n", style, whole ? "the window" : "TVI_ROOT deleted");
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT | style, 10, 10, 220,
                     200, 554);
    root = add("root", TVI_ROOT, "Root", ABSENT, 0);
    kid1 = add("kid1", root, "Kid 1", ABSENT, 0);
    add("leaf", kid1, "Leaf", ABSENT, 0);
    kid2 = add("kid2", root, "Kid 2", ABSENT, 0);
    last = add("last", TVI_ROOT, "Last", ABSENT, 0);
    (void)last;
    printf("    expanded\n");
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)kid1);
    cp_flush();
    printf("    kid2 selected\n");
    SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)kid2);
    if (style & TVS_CHECKBOXES) {
        TVITEMA it;
        printf("    kid1 checked\n");
        memset(&it, 0, sizeof it);
        it.mask = TVIF_HANDLE | TVIF_STATE;
        it.hItem = kid1;
        it.stateMask = TVIS_STATEIMAGEMASK;
        it.state = INDEXTOSTATEIMAGEMASK(2);
        SendMessageA(tree, TVM_SETITEMA, 0, (LPARAM)&it);
    }
    cp_flush();
    if (whole) {
        printf("    destroyed\n");
        cg_drop(tree);
    } else {
        printf("    TVI_ROOT deleted\n");
        SENDP(tree, TVM_DELETEITEM, 0, TVI_ROOT);
        printf("    count %d selection %s\n", (int)SendMessageA(tree, TVM_GETCOUNT, 0, 0),
               cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CARET, 0)));
        printf("    destroyed\n");
        cg_drop(tree);
    }
}

/* One item deleted: the selected one, its parent, an item before it. */
static void deleted(int which) {
    HTREEITEM root, kid1, kid2, target;
    printf("  deleted %s:\n", which == 0 ? "the selected item" : which == 1 ? "the selected item's parent" : "the item before the selected one");
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT, 10, 10, 220, 200, 555);
    root = add("root", TVI_ROOT, "Root", ABSENT, 0);
    kid1 = add("kid1", root, "Kid 1", ABSENT, 0);
    kid2 = add("kid2", root, "Kid 2", ABSENT, 0);
    add("last", TVI_ROOT, "Last", ABSENT, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)kid2);
    cp_flush();
    target = which == 0 ? kid2 : which == 1 ? root : kid1;
    printf("    deleting\n");
    SendMessageA(tree, TVM_DELETEITEM, 0, (LPARAM)target);
    printf("    count %d selection %s\n", (int)SendMessageA(tree, TVM_GETCOUNT, 0, 0), cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CARET, 0)));
    cg_drop(tree);
}

/* Which item is selected after the selected one (or one above it) is
   deleted: top items A (a1, a2, a3), B (b1) and C, all expanded; or one
   item alone. */
static void successor(const char *sel, const char *del, int alone) {
    static const char *names[7] = {"A", "a1", "a2", "a3", "B", "b1", "C"};
    static const int parents[7] = {-1, 0, 0, 0, -1, 4, -1};
    HTREEITEM items[7];
    int i, s = 0, d = 0;
    printf("  %s selected, %s deleted%s:\n", sel, del, alone ? ", the only item" : "");
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_HASBUTTONS | TVS_LINESATROOT, 10, 10, 220, 200, 558);
    for (i = 0; i < (alone ? 1 : 7); i++) {
        items[i] = add(names[i], parents[i] < 0 ? TVI_ROOT : items[parents[i]], names[i], ABSENT, 0);
        if (!strcmp(names[i], sel)) s = i;
        if (!strcmp(names[i], del)) d = i;
    }
    if (!alone) {
        SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)items[0]);
        SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)items[4]);
    }
    SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)items[s]);
    cp_flush();
    printf("    deleting\n");
    SendMessageA(tree, TVM_DELETEITEM, 0, (LPARAM)items[d]);
    printf("    count %d selection %s\n", (int)SendMessageA(tree, TVM_GETCOUNT, 0, 0), cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CARET, 0)));
    printf("    destroyed\n");
    cg_drop(tree);
}

/* ---- glyphs ---- */

/* The colours of a rectangle of the tree's picture, as hexadecimal
   RRGGBB ("......": the window colour). */
static void hex_grid(const char *tag, int x0, int y0, int x1, int y1) {
    RECT cr;
    BITMAPINFO bi;
    DWORD *bits = 0;
    HDC dc;
    HBITMAP bm;
    HGDIOBJ old;
    int w, hh, i, x, y;
    DWORD window = GetSysColor(COLOR_WINDOW);
    cp_flush();
    GetClientRect(tree, &cr);
    w = cr.right;
    hh = cr.bottom;
    printf("  colours %s %d %d %d %d:\n", tag, x0, y0, x1, y1);
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -hh;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    dc = CreateCompatibleDC(NULL);
    bm = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    old = SelectObject(dc, bm);
    for (i = 0; i < w * hh; i++) bits[i] = 0x00FF00FF;
    GdiFlush();
    SendMessageA(tree, WM_ERASEBKGND, (WPARAM)dc, 0);
    SendMessageA(tree, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    GdiFlush();
    for (y = y0; y < y1; y++) {
        printf("    %3d |", y);
        for (x = x0; x < x1; x++) {
            DWORD p = bits[y * w + x] & 0x00FFFFFF;
            if (RGB((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff) == window) printf(" ......");
            else printf(" %06lx", p);
        }
        printf("\n");
    }
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
}

static void glyphs(DWORD style, const char *name) {
    HTREEITEM root, other;
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASBUTTONS | TVS_LINESATROOT | style, 10, 10, 220, 200, 556);
    root = add("root", TVI_ROOT, "Root", ABSENT, 0);
    add("kid", root, "Kid", ABSENT, 0);
    other = add("other", TVI_ROOT, "Other", ABSENT, 0);
    add("kid of other", other, "Kid", ABSENT, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    cp_flush();
    printf("  glyphs %s:\n", name);
    measures();
    text_rect(root);
    text_rect(other);
    hex_grid(name, 0, 0, 22, 3 * (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0));
    cg_drop(tree);
}

int main(void) {
    static const int sizes[8][2] = {{0, 0}, {16, 16}, {20, 20}, {24, 24}, {32, 32}, {48, 48}, {32, 16}, {16, 32}};
    int i;
    cp_init("tv2354");
    cp_handle(TVI_ROOT, "TVI_ROOT");
    cp_section("check boxes");
    for (i = 0; i < 8; i++) boxes(0, sizes[i][0], sizes[i][1], 0, sizes[i][0] == 32 || sizes[i][0] == 24);
    boxes(0, 0, 0, 40, 1);
    boxes(0, 16, 16, 40, 1);
    boxes(TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 32, 32, 0, 1);
    boxes(TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 24, 24, 0, 0);
    for (i = 0; i < 7; i++) boxes_order(i);
    boxes_steps("n16,n32");
    boxes_steps("n32,n48");
    boxes_steps("n48,n32");
    boxes_steps("p,n16,n32");
    boxes_steps("p,s16,n32");
    boxes_steps("n32,s13,n32");
    boxes_steps("n32,s13,n48");
    boxes_steps("n32,n0,n16");
    boxes_steps("n32,s0,n16");
    boxes_steps("n32,s0,p,n16");
    boxes_steps("s16,n32,n48");
    boxes_steps("s24,n16");
    boxes_steps("s0,n32");
    indents();
    sorted();
    cp_section("destroyed");
    destroyed(0, 1);
    destroyed(0, 0);
    destroyed(TVS_CHECKBOXES, 1);
    destroyed(TVS_CHECKBOXES, 0);
    deleted(0);
    deleted(1);
    deleted(2);
    cp_section("successor");
    successor("a1", "a1", 0);
    successor("a2", "a2", 0);
    successor("a3", "a3", 0);
    successor("b1", "b1", 0);
    successor("A", "A", 0);
    successor("B", "B", 0);
    successor("C", "C", 0);
    successor("a2", "A", 0);
    successor("b1", "B", 0);
    successor("a1", "a2", 0);
    successor("C", "A", 0);
    successor("A", "A", 1);
    cp_section("glyphs");
    glyphs(TVS_HASLINES, "with lines");
    glyphs(0, "without lines");
    cp_done();
    return 0;
}
