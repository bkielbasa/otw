/* tv2222.c: a tree view, state by state, for the three-way comparison
   of #2222 (ctl2222.h; threeway.py).

   - lines: TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS |
     TVS_SHOWSELALWAYS with an image list; two roots, children, a
     grandchild, a callback text (LPSTR_TEXTCALLBACK), a callback image
     (I_IMAGECALLBACK), an item with cChildren 1 and no children; counts,
     height, indent, the items' rectangles (whole and text), the
     navigation (TVM_GETNEXTITEM), hit tests and pictures as it is
     expanded and collapsed (TVM_EXPAND), selected (TVM_SELECTITEM, a
     click, keys), refused (TVN_SELCHANGING answered TRUE), custom drawn
     in three modes, scrolled with 30 items, items deleted;
   - plain: no lines, no buttons, TVS_FULLROWSELECT, and
     TVS_CHECKBOXES: the same rectangles and a picture.

   Built twice (ctl2222.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND tree;
static HTREEITEM items[40];
static int item_count;

static HTREEITEM tv_insert(const char *name, HTREEITEM parent, HTREEITEM after, const char *text, int image, int selected, int children) {
    TVINSERTSTRUCTA is;
    HTREEITEM h;
    memset(&is, 0, sizeof is);
    is.hParent = parent;
    is.hInsertAfter = after;
    is.item.mask = TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_PARAM;
    if (children >= 0) {
        is.item.mask |= TVIF_CHILDREN;
        is.item.cChildren = children;
    }
    is.item.pszText = (LPSTR)text;
    is.item.iImage = image;
    is.item.iSelectedImage = selected;
    is.item.lParam = 300 + item_count;
    printf("  insert %s under %s\n", name, cp_hname(parent));
    h = (HTREEITEM)SendMessageA(tree, TVM_INSERTITEMA, 0, (LPARAM)&is);
    cp_handle(h, name);
    printf("    -> %s\n", cp_hname(h));
    if (h && item_count < 40) items[item_count++] = h;
    return h;
}

static void tv_rects(void) {
    int i;
    for (i = 0; i < item_count; i++) {
        RECT whole, text;
        LRESULT r1, r2;
        *(HTREEITEM *)&whole = items[i];
        r1 = SendMessageA(tree, TVM_GETITEMRECT, FALSE, (LPARAM)&whole);
        *(HTREEITEM *)&text = items[i];
        r2 = SendMessageA(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&text);
        if (!r1 && !r2) {
            printf("    %s not shown\n", cp_hname(items[i]));
            continue;
        }
        printf("    %s whole %d %ld %ld %ld %ld text %d %ld %ld %ld %ld\n", cp_hname(items[i]), (int)r1, whole.left, whole.top, whole.right,
               whole.bottom, (int)r2, text.left, text.top, text.right, text.bottom);
    }
}

static void tv_misc(void) {
    printf("    count %d visible %d height %d indent %d scroll %d bk %lx text %lx line %lx\n", (int)SendMessageA(tree, TVM_GETCOUNT, 0, 0),
           (int)SendMessageA(tree, TVM_GETVISIBLECOUNT, 0, 0), (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0),
           (int)SendMessageA(tree, TVM_GETINDENT, 0, 0), GetScrollPos(tree, SB_VERT), (unsigned long)SendMessageA(tree, TVM_GETBKCOLOR, 0, 0),
           (unsigned long)SendMessageA(tree, TVM_GETTEXTCOLOR, 0, 0), (unsigned long)SendMessageA(tree, TVM_GETLINECOLOR, 0, 0));
    printf("    root %s selection %s first visible %s caret %s drop %s last visible %s\n",
           cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_ROOT, 0)),
           cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CARET, 0)),
           cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE, 0)),
           cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CARET, 0)),
           cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_DROPHILITE, 0)),
           cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_LASTVISIBLE, 0)));
    cp_geometry(tree);
}

static void tv_navigation(void) {
    int i;
    for (i = 0; i < item_count; i++) {
        HTREEITEM h = items[i];
        printf("    %s parent %s child %s next %s previous %s next visible %s previous visible %s\n", cp_hname(h),
               cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_PARENT, (LPARAM)h)),
               cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CHILD, (LPARAM)h)),
               cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_NEXT, (LPARAM)h)),
               cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_PREVIOUS, (LPARAM)h)),
               cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_NEXTVISIBLE, (LPARAM)h)),
               cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_PREVIOUSVISIBLE, (LPARAM)h)));
    }
}

static void tv_states(void) {
    int i;
    printf("    states");
    for (i = 0; i < item_count; i++) {
        TVITEMA it;
        memset(&it, 0, sizeof it);
        it.mask = TVIF_STATE | TVIF_HANDLE | TVIF_CHILDREN;
        it.hItem = items[i];
        it.stateMask = 0xFFFF;
        SendMessageA(tree, TVM_GETITEMA, 0, (LPARAM)&it);
        printf(" %s %x/%d", cp_hname(items[i]), it.state, it.cChildren);
    }
    printf("\n");
}

static void tv_get(HTREEITEM h) {
    TVITEMA it;
    char text[64];
    LRESULT r;
    memset(&it, 0, sizeof it);
    strcpy(text, "unset");
    it.mask = TVIF_TEXT | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_PARAM | TVIF_STATE | TVIF_CHILDREN | TVIF_HANDLE;
    it.hItem = h;
    it.pszText = text;
    it.cchTextMax = sizeof text;
    it.stateMask = 0xFFFF;
    printf("  get %s\n", cp_hname(h));
    r = SendMessageA(tree, TVM_GETITEMA, 0, (LPARAM)&it);
    printf("    -> %d text \"%s\" image %d selected %d param %ld state %x children %d\n", (int)r, it.pszText == text ? text : "(its own)",
           it.iImage, it.iSelectedImage, (long)it.lParam, it.state, it.cChildren);
}

static void tv_hit(int x, int y) {
    TVHITTESTINFO h;
    HTREEITEM r;
    memset(&h, 0, sizeof h);
    h.pt.x = x;
    h.pt.y = y;
    r = (HTREEITEM)SendMessageA(tree, TVM_HITTEST, 0, (LPARAM)&h);
    printf("    hit %d %d -> %s flags %x item %s\n", x, y, cp_hname(r), h.flags, cp_hname(h.hItem));
}

static void tv_picture(const char *tag) {
    int i;
    char name[32];
    for (i = 0; i < item_count; i++) {
        RECT whole, text;
        *(HTREEITEM *)&whole = items[i];
        if (!SendMessageA(tree, TVM_GETITEMRECT, FALSE, (LPARAM)&whole)) continue;
        *(HTREEITEM *)&text = items[i];
        SendMessageA(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&text);
        sprintf(name, "text-%s", cp_hname(items[i]));
        cp_area(name, &text);
        /* the image: 16 wide just left of the text, with a gap of 3 */
        sprintf(name, "image-%s", cp_hname(items[i]));
        cp_point(name, text.left - 11, (text.top + text.bottom) / 2);
        sprintf(name, "button-%s", cp_hname(items[i]));
        cp_point(name, text.left - 19 - (int)SendMessageA(tree, TVM_GETINDENT, 0, 0) / 2 + 2, (text.top + text.bottom) / 2);
        sprintf(name, "row-%s", cp_hname(items[i]));
        whole.left = text.right;
        cp_area(name, &whole);
    }
    cp_paint(tree, tag);
}

static void tv_select(HTREEITEM h, int code) {
    printf("  select %s code %d\n", cp_hname(h), code);
    SENDP(tree, TVM_SELECTITEM, code, h);
    cp_flush();
}

static void tv_expand(HTREEITEM h, int code) {
    printf("  expand %s code %x\n", cp_hname(h), code);
    SENDP(tree, TVM_EXPAND, code, h);
    cp_flush();
}

static void lines(void) {
    HTREEITEM root, child1, child2, other;
    RECT r;
    int i;
    cp_section("lines");
    tree = cp_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, "",
                     WS_CHILD | WS_VISIBLE | WS_TABSTOP | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_SHOWSELALWAYS, 10, 10, 220,
                     200, 200);
    tv_misc();
    SENDPH(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, cp_imagelist(16, 16, "images"));
    tv_misc();
    root = tv_insert("root", TVI_ROOT, TVI_LAST, "Root", 0, 1, -1);
    child1 = tv_insert("child1", root, TVI_LAST, LPSTR_TEXTCALLBACKA, 1, 1, -1);
    child2 = tv_insert("child2", root, TVI_LAST, "Child 2", I_IMAGECALLBACK, I_IMAGECALLBACK, -1);
    tv_insert("grandchild", child1, TVI_LAST, "Grandchild", 2, 2, -1);
    other = tv_insert("other", TVI_ROOT, TVI_LAST, "Other root", 0, 0, 1);
    tv_insert("first", TVI_ROOT, TVI_FIRST, "First", 1, 1, -1);
    cp_flush();
    tv_misc();
    tv_navigation();
    tv_rects();
    tv_states();
    tv_get(child1);
    tv_get(child2);
    tv_get(other);
    tv_hit(2, 2);
    tv_hit(8, 25);
    tv_hit(30, 25);
    tv_hit(60, 25);
    tv_hit(180, 25);
    tv_hit(60, 150);
    tv_picture("collapsed");

    tv_expand(root, TVE_EXPAND);
    tv_misc();
    tv_rects();
    tv_states();
    tv_hit(30, 42);
    tv_hit(60, 42);
    tv_picture("root expanded");
    tv_expand(child1, TVE_EXPAND);
    tv_expand(other, TVE_EXPAND);
    tv_states();
    tv_rects();
    tv_picture("all expanded");

    tv_select(child2, TVGN_CARET);
    tv_misc();
    tv_states();
    tv_picture("child2 selected");
    cp_focus(tree);
    tv_picture("child2 selected with focus");
    cp_key(tree, VK_UP);
    tv_misc();
    cp_key(tree, VK_LEFT);
    tv_misc();
    cp_key(tree, VK_LEFT);
    tv_misc();
    tv_states();
    cp_key(tree, VK_RIGHT);
    tv_states();
    cp_key(tree, VK_DOWN);
    tv_misc();
    *(HTREEITEM *)&r = other;
    SendMessageA(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r);
    cp_click(tree, (r.left + r.right) / 2, (r.top + r.bottom) / 2, 0);
    tv_misc();
    cp_click(tree, r.left - 27, (r.top + r.bottom) / 2, 0);
    tv_states();
    cp_refuse_code = TVN_SELCHANGINGA;
    tv_select(root, TVGN_CARET);
    cp_refuse_code = 0;
    tv_misc();
    tv_select(root, TVGN_DROPHILITE);
    tv_misc();
    tv_picture("root drop highlighted");
    tv_select(NULL, TVGN_DROPHILITE);

    cp_cd_mode = 1;
    tv_picture("custom draw every item");
    cp_cd_mode = 2;
    cp_cd_handle = child1;
    tv_picture("custom draw child1 coloured");
    cp_cd_mode = 0;
    cp_cd_handle = 0;

    tv_expand(root, TVE_COLLAPSE);
    tv_rects();
    tv_states();
    tv_expand(root, TVE_TOGGLE);
    tv_states();

    for (i = 0; i < 24; i++) {
        char name[16], text[16];
        sprintf(name, "more%d", i);
        sprintf(text, "More %d", i);
        tv_insert(name, other, TVI_LAST, text, i % 3, i % 3, -1);
    }
    tv_expand(other, TVE_EXPAND);
    tv_misc();
    SENDP(tree, TVM_ENSUREVISIBLE, 0, items[item_count - 1]);
    tv_misc();
    tv_rects();
    SEND(tree, WM_VSCROLL, SB_TOP, 0);
    tv_misc();
    tv_select(child1, TVGN_FIRSTVISIBLE);
    tv_misc();

    SENDP(tree, TVM_DELETEITEM, 0, child1);
    tv_misc();
    SENDP(tree, TVM_DELETEITEM, 0, TVI_ROOT);
    tv_misc();
    cp_destroy(tree);
    item_count = 0;
}

static void plain(void) {
    static const DWORD styles[3] = {0, TVS_FULLROWSELECT, TVS_CHECKBOXES | TVS_HASBUTTONS | TVS_HASLINES};
    static const char *names[3] = {"no lines", "full row", "check boxes"};
    int s;
    for (s = 0; s < 3; s++) {
        HTREEITEM a, b;
        cp_section(names[s]);
        tree = cp_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | TVS_SHOWSELALWAYS | styles[s],
                         10, 10, 220, 200, 201);
        SENDPH(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, cp_imagelist(16, 16, "images2"));
        a = tv_insert("a", TVI_ROOT, TVI_LAST, "Item A", 0, 0, -1);
        b = tv_insert("b", a, TVI_LAST, "Item B", 1, 1, -1);
        tv_insert("c", TVI_ROOT, TVI_LAST, "Item C", 2, 2, -1);
        tv_expand(a, TVE_EXPAND);
        tv_select(b, TVGN_CARET);
        tv_misc();
        tv_rects();
        tv_states();
        tv_hit(5, 5);
        tv_hit(150, 22);
        tv_picture("b selected");
        if (styles[s] & TVS_CHECKBOXES) {
            RECT r;
            *(HTREEITEM *)&r = b;
            SendMessageA(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r);
            cp_click(tree, r.left - 16 - 8, (r.top + r.bottom) / 2, 0);
            tv_states();
            cp_focus(tree);
            cp_key(tree, VK_SPACE);
            tv_states();
        }
        cp_destroy(tree);
        item_count = 0;
    }
}

/* ---- Round 2235: the font a tree starts with, and its rows in others ---- */

static void font_of(HWND h, const char *what) {
    HFONT f = (HFONT)SendMessageA(h, WM_GETFONT, 0, 0);
    LOGFONTA lf;
    memset(&lf, 0, sizeof lf);
    if (f && GetObjectA(f, sizeof lf, &lf)) printf("    %s: font '%s' height %ld weight %ld\n", what, lf.lfFaceName, lf.lfHeight, lf.lfWeight);
    else printf("    %s: font %s\n", what, f ? "not a font" : "none");
}

/* A label's width in a font as GetTextExtentPoint32 measures it. */
static int extent_in(HFONT f, const char *text) {
    HDC dc = GetDC(tree);
    HGDIOBJ old = SelectObject(dc, f);
    SIZE s = {0, 0};
    GetTextExtentPoint32A(dc, text, (int)strlen(text), &s);
    SelectObject(dc, old);
    ReleaseDC(tree, dc);
    return s.cx;
}

static void font_rows(const char *what) {
    static const char *labels[4] = {"root", "first", "A longer label", "Wide WAVE"};
    int i;
    font_of(tree, what);
    printf("    %s: height %d visible %d\n", what, (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0), (int)SendMessageA(tree, TVM_GETVISIBLECOUNT, 0, 0));
    for (i = 0; i < 4; i++) {
        RECT r;
        HFONT f = (HFONT)SendMessageA(tree, WM_GETFONT, 0, 0);
        LOGFONTA lf;
        HFONT icon;
        *(HTREEITEM *)&r = items[i];
        SendMessageA(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r);
        SystemParametersInfoA(SPI_GETICONTITLELOGFONT, sizeof lf, &lf, 0);
        icon = CreateFontIndirectA(&lf);
        printf("    %s: \"%s\" text %ld %ld %ld %ld; extent in its font %d, in the system font %d, in the icon title font %d\n", what, labels[i], r.left,
               r.top, r.right, r.bottom, f ? extent_in(f, labels[i]) : -1, extent_in((HFONT)GetStockObject(SYSTEM_FONT), labels[i]),
               extent_in(icon, labels[i]));
        DeleteObject(icon);
    }
}

static void fonts(void) {
    static const char *labels[4] = {"root", "first", "A longer label", "Wide WAVE"};
    int i;
    HFONT big;
    cp_section("fonts");
    item_count = 0;
    tree = cp_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, "", WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS, 10, 10, 220, 200, 510);
    for (i = 0; i < 4; i++) {
        TVINSERTSTRUCTA is;
        memset(&is, 0, sizeof is);
        is.hParent = TVI_ROOT;
        is.hInsertAfter = TVI_LAST;
        is.item.mask = TVIF_TEXT;
        is.item.pszText = (LPSTR)labels[i];
        items[item_count++] = (HTREEITEM)SendMessageA(tree, TVM_INSERTITEMA, 0, (LPARAM)&is);
    }
    font_rows("as made");
    SendMessageA(tree, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), TRUE);
    font_rows("DEFAULT_GUI_FONT");
    SendMessageA(tree, WM_SETFONT, (WPARAM)GetStockObject(SYSTEM_FONT), TRUE);
    font_rows("SYSTEM_FONT");
    big = CreateFontA(-20, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, "Arial");
    SendMessageA(tree, WM_SETFONT, (WPARAM)big, TRUE);
    font_rows("Arial -20");
    SendMessageA(tree, WM_SETFONT, 0, TRUE);
    font_rows("WM_SETFONT 0");
    cp_destroy(tree);
    DeleteObject(big);
}

int main(void) {
    cp_init("tv2222");
    lines();
    plain();
    fonts();
    cp_done();
    return 0;
}
