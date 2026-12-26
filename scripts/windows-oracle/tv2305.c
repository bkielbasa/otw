/* tv2305.c: what tv2222.c left open about a tree view (#2305), on
   ctl2222.h and ctl2304.h.

   - layout: where a row's parts lie (TVM_GETITEMRECT of the label,
     TVM_HITTEST along the row) and the item height, for five styles,
     images of 0, 16 and 32, a state image list of 0, 16 and 13, the
     indent as made and 30;
   - pictures: the rows pixel by pixel: lines and buttons, the selected
     label without and with the focus, a drop target, TVS_FULLROWSELECT,
     check boxes, rows 30 high;
   - display info: when TVN_GETDISPINFO comes for a callback text, image,
     selected image and cChildren (an insert, TVM_GETITEMRECT, TVM_HITTEST,
     a paint, TVM_EXPAND, TVM_GETITEM), and what TVIF_DI_SETITEM does;
   - expand: what TVM_EXPAND, a click on a button and the Right key
     scroll;
   - colours: what the parent's answer to WM_CTLCOLOREDIT does.

   Built twice (ctl2304.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"
#include "ctl2304.h"

static HWND tree;

#define ABSENT (-2)

static HTREEITEM add(const char *name, HTREEITEM parent, const char *text, int image, int selected, int children, UINT state) {
    TVINSERTSTRUCTA is;
    HTREEITEM h;
    memset(&is, 0, sizeof is);
    is.hParent = parent;
    is.hInsertAfter = TVI_LAST;
    is.item.mask = TVIF_TEXT | TVIF_PARAM;
    if (image != ABSENT) {
        is.item.mask |= TVIF_IMAGE;
        is.item.iImage = image;
    }
    if (selected != ABSENT) {
        is.item.mask |= TVIF_SELECTEDIMAGE;
        is.item.iSelectedImage = selected;
    }
    if (children != ABSENT) {
        is.item.mask |= TVIF_CHILDREN;
        is.item.cChildren = children;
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

static void where(const char *what) {
    printf("    %s: scroll %d first %s selection %s count %d visible %d\n", what, GetScrollPos(tree, SB_VERT),
           cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE, 0)),
           cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CARET, 0)), (int)SendMessageA(tree, TVM_GETCOUNT, 0, 0),
           (int)SendMessageA(tree, TVM_GETVISIBLECOUNT, 0, 0));
}

/* An image list of three plain images, without ctl2222.h's line. */
static HIMAGELIST plain_list(int size) {
    HIMAGELIST il = ImageList_Create(size, size, ILC_COLOR24, 3, 1);
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bm = CreateCompatibleBitmap(screen, size * 3, size);
    HGDIOBJ old = SelectObject(dc, bm);
    RECT r;
    HBRUSH b = CreateSolidBrush(RGB(255, 0, 0));
    SetRect(&r, 0, 0, size * 3, size);
    FillRect(dc, &r, b);
    DeleteObject(b);
    SelectObject(dc, old);
    ImageList_Add(il, bm, NULL);
    DeleteObject(bm);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return il;
}

/* ---- layout ---- */

static void layout(void) {
    static const DWORD styles[5] = {0, TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, TVS_LINESATROOT | TVS_HASBUTTONS, TVS_CHECKBOXES,
                                    TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS};
    static const int image_sizes[3] = {0, 16, 32};
    static const int state_sizes[3] = {0, 16, 13};
    static const int indents[2] = {0, 30};
    int s, i, st, n;
    cp_section("layout");
    for (s = 0; s < 5; s++)
        for (i = 0; i < 3; i++)
            for (st = 0; st < 3; st++)
                for (n = 0; n < 2; n++) {
                    HTREEITEM root, child;
                    HIMAGELIST images = 0, states = 0;
                    UINT state = (state_sizes[st] && !(styles[s] & TVS_CHECKBOXES)) ? INDEXTOSTATEIMAGEMASK(1) : 0;
                    cg_mark();
                    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | styles[s], 10, 10, 220, 200, 520);
                    if (image_sizes[i]) {
                        images = plain_list(image_sizes[i]);
                        SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)images);
                    }
                    if (state_sizes[st]) {
                        states = plain_list(state_sizes[st]);
                        SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_STATE, (LPARAM)states);
                    }
                    if (indents[n]) SendMessageA(tree, TVM_SETINDENT, indents[n], 0);
                    root = add("root", TVI_ROOT, "Root", 0, 0, ABSENT, state);
                    child = add("child", root, "Child", 1, 1, ABSENT, state);
                    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
                    cp_flush();
                    printf("  style %lx images %d states %d indent %d: height %d indent %d\n", styles[s], image_sizes[i], state_sizes[st], indents[n],
                           (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0), (int)SendMessageA(tree, TVM_GETINDENT, 0, 0));
                    text_rect(root);
                    text_rect(child);
                    sweep(5);
                    sweep((int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0) + 5);
                    cg_drop(tree);
                    if (images) ImageList_Destroy(images);
                    if (states) ImageList_Destroy(states);
                }
}

/* ---- pictures ---- */

static void pictures(void) {
    HTREEITEM root, kid1, kid2, a, b;
    cp_section("pictures");
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_SHOWSELALWAYS, 10,
                     10, 220, 200, 521);
    SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)cp_imagelist(16, 16, "images"));
    root = add("root", TVI_ROOT, "Root", 0, 0, ABSENT, 0);
    kid1 = add("kid1", root, "Kid 1", 1, 1, ABSENT, 0);
    add("leaf", kid1, "Leaf", 2, 2, ABSENT, 0);
    kid2 = add("kid2", root, "Kid 2", 2, 2, ABSENT, 0);
    add("last", TVI_ROOT, "Last", 0, 0, ABSENT, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)root);
    text_rect(root);
    text_rect(kid1);
    text_rect(kid2);
    cg_grid(tree, "lines and buttons", 0, 0, 80, 72);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)kid2);
    cg_grid(tree, "kid2 selected", 0, 36, 110, 54);
    cp_focus(tree);
    cg_grid(tree, "kid2 selected with the focus", 0, 36, 110, 54);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_DROPHILITE, (LPARAM)root);
    cg_grid(tree, "root the drop target", 0, 0, 110, 54);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_DROPHILITE, 0);
    SetFocus(cp_parent);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)kid1);
    cg_grid(tree, "kid1 expanded", 0, 0, 80, 90);
    SendMessageA(tree, TVM_SETITEMHEIGHT, 30, 0);
    cg_grid(tree, "rows 30 high", 0, 0, 80, 60);
    cg_drop(tree);

    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_LINESATROOT | TVS_HASBUTTONS, 10, 10, 220, 200, 522);
    a = add("a", TVI_ROOT, "Item A", ABSENT, ABSENT, ABSENT, 0);
    b = add("b", a, "Item B", ABSENT, ABSENT, ABSENT, 0);
    add("c", b, "Item C", ABSENT, ABSENT, ABSENT, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)a);
    text_rect(a);
    text_rect(b);
    cg_grid(tree, "buttons without lines", 0, 0, 60, 36);
    cg_drop(tree);

    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_FULLROWSELECT | TVS_SHOWSELALWAYS, 10, 10, 220, 200, 523);
    SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)cp_imagelist(16, 16, "images3"));
    a = add("a", TVI_ROOT, "Item A", 0, 0, ABSENT, 0);
    b = add("b", a, "Item B", 1, 1, ABSENT, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)a);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)b);
    text_rect(b);
    cg_grid(tree, "full row, b selected", 0, 18, 216, 36);
    cp_focus(tree);
    cg_grid(tree, "full row, b selected with the focus", 0, 18, 216, 36);
    SetFocus(cp_parent);
    cg_drop(tree);

    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_CHECKBOXES | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 10, 10,
                     220, 200, 524);
    a = add("a", TVI_ROOT, "Item A", ABSENT, ABSENT, ABSENT, 0);
    b = add("b", a, "Item B", ABSENT, ABSENT, ABSENT, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)a);
    cp_flush();
    text_rect(a);
    text_rect(b);
    cg_grid(tree, "check boxes", 0, 0, 70, 36);
    cg_drop(tree);
}

/* ---- display info ---- */

static WNDPROC parent_old;
static int di_children = -1; /* cChildren answered, -1: ctl2222.h's 0 */
static int di_keep;          /* TVIF_DI_SETITEM added to the answer */
static HBRUSH colour_brush;  /* WM_CTLCOLOREDIT's answer, 0: the default */

static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    LRESULT r = CallWindowProcA(parent_old, h, m, w, l);
    if (m == WM_NOTIFY && (((NMHDR *)l)->code == TVN_GETDISPINFOA || ((NMHDR *)l)->code == TVN_GETDISPINFOW)) {
        TVITEMA *it = &((NMTVDISPINFOA *)l)->item;
        if (di_children >= 0 && (it->mask & TVIF_CHILDREN)) it->cChildren = di_children;
        if (di_keep) it->mask |= TVIF_DI_SETITEM;
    }
    if (m == WM_CTLCOLOREDIT && colour_brush) {
        SetBkColor((HDC)w, RGB(0, 0, 255));
        SetTextColor((HDC)w, RGB(255, 0, 0));
        return (LRESULT)colour_brush;
    }
    return r;
}

static void get(HTREEITEM h) {
    TVITEMA it;
    char text[64];
    LRESULT r;
    memset(&it, 0, sizeof it);
    strcpy(text, "unset");
    it.mask = TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_STATE | TVIF_CHILDREN | TVIF_HANDLE;
    it.hItem = h;
    it.pszText = text;
    it.cchTextMax = sizeof text;
    it.stateMask = 0xFFFF;
    printf("  get %s\n", cp_hname(h));
    r = SendMessageA(tree, TVM_GETITEMA, 0, (LPARAM)&it);
    printf("    -> %d text \"%s\" image %d selected %d state %x children %d\n", (int)r, it.pszText == text ? text : "(its own)", it.iImage,
           it.iSelectedImage, it.state, it.cChildren);
}

static void display_info(void) {
    HTREEITEM cb, img, sel, kids, all, under;
    cp_section("display info");
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_SHOWSELALWAYS, 10,
                     10, 220, 200, 525);
    SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)cp_imagelist(16, 16, "images"));
    printf("  insert cb\n");
    cb = add("cb", TVI_ROOT, LPSTR_TEXTCALLBACKA, 0, 0, ABSENT, 0);
    printf("  its rectangle\n");
    text_rect(cb);
    printf("  hits\n");
    sweep(5);
    printf("  its rectangle after a paint\n");
    cp_flush();
    text_rect(cb);
    sweep(5);
    cp_paint(tree, "a callback text");
    printf("  insert img, sel, kids, all\n");
    img = add("img", TVI_ROOT, "Image", I_IMAGECALLBACK, 1, ABSENT, 0);
    sel = add("sel", TVI_ROOT, "Selected", 1, I_IMAGECALLBACK, ABSENT, 0);
    kids = add("kids", TVI_ROOT, "Children", 0, 0, I_CHILDRENCALLBACK, 0);
    all = add("all", TVI_ROOT, LPSTR_TEXTCALLBACKA, I_IMAGECALLBACK, I_IMAGECALLBACK, I_CHILDRENCALLBACK, 0);
    cp_paint(tree, "callbacks");
    printf("  hits on kids and all\n");
    sweep(3 * 18 + 5);
    sweep(4 * 18 + 5);
    printf("  select all\n");
    SENDP(tree, TVM_SELECTITEM, TVGN_CARET, all);
    cp_paint(tree, "all selected");
    printf("  select sel\n");
    SENDP(tree, TVM_SELECTITEM, TVGN_CARET, sel);
    cp_paint(tree, "sel selected");
    printf("  select img\n");
    SENDP(tree, TVM_SELECTITEM, TVGN_CARET, img);
    cp_paint(tree, "img selected");
    get(cb);
    get(img);
    get(sel);
    get(kids);
    get(all);
    printf("  expand kids, the parent answering no children\n");
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, kids);
    printf("  a child under kids\n");
    under = add("under", kids, LPSTR_TEXTCALLBACKA, 0, 0, ABSENT, 0);
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, kids);
    text_rect(under);
    get(kids);
    di_children = 1;
    printf("  the parent answering one child\n");
    cp_paint(tree, "kids with a child");
    sweep(3 * 18 + 5);
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, kids);
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, all);
    text_rect(under);
    get(kids);
    get(all);
    cp_paint(tree, "kids expanded");
    di_keep = 1;
    printf("  the parent answering TVIF_DI_SETITEM\n");
    cp_paint(tree, "kept");
    cp_paint(tree, "kept, again");
    get(cb);
    get(all);
    di_keep = 0;
    di_children = -1;
    printf("  a new text for cb\n");
    {
        TVITEMA it;
        memset(&it, 0, sizeof it);
        it.mask = TVIF_TEXT | TVIF_HANDLE;
        it.hItem = cb;
        it.pszText = LPSTR_TEXTCALLBACKA;
        SENDP(tree, TVM_SETITEMA, 0, &it);
    }
    text_rect(cb);
    cp_paint(tree, "a callback again");
    text_rect(cb);
    cg_drop(tree);
}

/* ---- expand ---- */

static void expanding(void) {
    HTREEITEM r[12];
    RECT rc;
    int i;
    cp_section("expand");
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | WS_TABSTOP | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 10, 10,
                     220, 200, 526);
    for (i = 0; i < 12; i++) {
        char name[8], text[16];
        int k, kids = i == 2 ? 4 : i == 8 ? 3 : i == 10 ? 20 : 0;
        sprintf(name, "r%d", i);
        sprintf(text, "Root %d", i);
        r[i] = add(name, TVI_ROOT, text, ABSENT, ABSENT, ABSENT, 0);
        for (k = 0; k < kids; k++) {
            sprintf(name, "r%d.%d", i, k);
            sprintf(text, "Kid %d", k);
            add(name, r[i], text, ABSENT, ABSENT, ABSENT, 0);
        }
    }
    cp_flush();
    where("twelve");
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, r[8]);
    where("r8 expanded");
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE, r[8]);
    where("r8 collapsed");
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, r[10]);
    where("r10 expanded");
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE, r[10]);
    where("r10 collapsed");
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, r[2]);
    where("r2 expanded");
    SENDP(tree, TVM_EXPAND, TVE_EXPAND, r[8]);
    where("r8 expanded again");
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE, r[8]);
    SENDP(tree, TVM_EXPAND, TVE_COLLAPSE, r[2]);
    SEND(tree, WM_VSCROLL, SB_TOP, 0);
    where("all collapsed, at the top");
    *(HTREEITEM *)&rc = r[8];
    SendMessageA(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&rc);
    cp_click(tree, rc.left - 10, (rc.top + rc.bottom) / 2, 0);
    where("r8's button clicked");
    cp_click(tree, rc.left - 10, (rc.top + rc.bottom) / 2, 0);
    where("r8's button clicked again");
    cp_focus(tree);
    SENDP(tree, TVM_SELECTITEM, TVGN_CARET, r[10]);
    where("r10 selected");
    cp_key(tree, VK_RIGHT);
    where("right");
    cp_key(tree, VK_LEFT);
    where("left");
    SENDP(tree, TVM_SELECTITEM, TVGN_CARET, r[0]);
    where("r0 selected");
    SENDP(tree, TVM_SELECTITEM, TVGN_CARET, r[11]);
    where("r11 selected");
    SetFocus(cp_parent);
    cg_drop(tree);
}

/* ---- colours ---- */

static void colours(void) {
    HTREEITEM a;
    cp_section("colours");
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_SHOWSELALWAYS, 10,
                     10, 220, 200, 527);
    a = add("a", TVI_ROOT, "Item A", ABSENT, ABSENT, ABSENT, 0);
    add("b", a, "Item B", ABSENT, ABSENT, ABSENT, 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)a);
    text_rect(a);
    cg_grid(tree, "as made", 0, 0, 70, 40);
    colour_brush = CreateSolidBrush(RGB(0, 255, 0));
    cg_grid(tree, "the parent answering a green brush, a blue background and red text", 0, 0, 70, 40);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)a);
    cg_grid(tree, "the same, a selected", 0, 0, 70, 40);
    SendMessageA(tree, TVM_SETBKCOLOR, 0, RGB(0x12, 0x34, 0x56));
    cg_grid(tree, "the same after TVM_SETBKCOLOR", 0, 0, 70, 40);
    DeleteObject(colour_brush);
    colour_brush = 0;
    cg_grid(tree, "TVM_SETBKCOLOR alone", 0, 0, 70, 40);
    cg_drop(tree);
}

int main(void) {
    cp_init("tv2305");
    parent_old = (WNDPROC)SetWindowLongPtrA(cp_parent, GWLP_WNDPROC, (LONG_PTR)parent_proc);
    layout();
    pictures();
    display_info();
    expanding();
    colours();
    cp_done();
    return 0;
}
