/* tv2305b.c: where a tree view's lines and buttons are when the tree
   has no image list, as a .NET WinForms TreeView with ShowLines and
   ShowRootLines makes it (#2305, after tests/dotnet_winforms.rs's #734
   line and tv2305.c's pictures disagreed), on ctl2222.h and ctl2304.h.

   Each case: a tree 220 x 80 with WS_EX_CLIENTEDGE and TVS_HASLINES |
   TVS_LINESATROOT | TVS_HASBUTTONS, the top items "Fruit" (expanded,
   with "Apple" and "Mmm wide pear") and "Vegetables"; its item height
   and indent, the labels' rectangles, TVM_HITTEST along the first two
   rows, and its picture pixel by pixel, painted into a DIB
   (WM_PRINTCLIENT) and read back from the screen after a real WM_PAINT.
   The colours that are none of ctl2222.h's letters are listed under the
   picture.

   - winforms: the font Segoe UI 9 (WM_SETFONT), as WinForms sets it;
   - system font: no WM_SETFONT;
   - no theme: SetWindowTheme(tree, L"", L"");
   - one top item: "Fruit" alone;
   - images: an image list of 16;
   - odd rows: TVS_NONEVENHEIGHT and rows of 17, "Fruit" with seven
     children, as made and scrolled one row down (is a dot's place the
     row's or the client area's?).

   Built twice (tv2305b.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"
#include "ctl2304.h"
#include <uxtheme.h>

static HWND tree;

static HTREEITEM add(const char *name, HTREEITEM parent, const char *text, int image) {
    TVINSERTSTRUCTA is;
    HTREEITEM h;
    memset(&is, 0, sizeof is);
    is.hParent = parent;
    is.hInsertAfter = TVI_LAST;
    is.item.mask = TVIF_TEXT;
    if (image >= 0) {
        is.item.mask |= TVIF_IMAGE | TVIF_SELECTEDIMAGE;
        is.item.iImage = image;
        is.item.iSelectedImage = image;
    }
    is.item.pszText = (LPSTR)text;
    h = (HTREEITEM)SendMessageA(tree, TVM_INSERTITEMA, 0, (LPARAM)&is);
    cp_handle(h, name);
    return h;
}

static void text_rect(HTREEITEM h) {
    RECT r;
    *(HTREEITEM *)&r = h;
    if (SendMessageA(tree, TVM_GETITEMRECT, TRUE, (LPARAM)&r)) printf("    %s text %ld %ld %ld %ld\n", cp_hname(h), r.left, r.top, r.right, r.bottom);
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

/* The tree's picture, columns 0..x1 of its client area: painted into a
   DIB (screen 0) or copied from the screen after a real paint. */
static void picture(const char *tag, int screen, int x1) {
    RECT cr;
    BITMAPINFO bi;
    DWORD *bits = 0;
    DWORD others[12];
    HDC dc;
    HBITMAP bm;
    HGDIOBJ old;
    int w, hh, i, x, y, other_count = 0;
    char line[200];
    cp_flush();
    GetClientRect(tree, &cr);
    w = cr.right;
    hh = cr.bottom;
    if (x1 > w) x1 = w;
    if (x1 > 190) x1 = 190;
    printf("  %s %s 0 0 %d %d:\n", screen ? "screen" : "grid", tag, x1, hh);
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
    if (screen) {
        HDC from;
        InvalidateRect(tree, NULL, TRUE);
        UpdateWindow(tree);
        GdiFlush();
        from = GetDC(tree);
        BitBlt(dc, 0, 0, w, hh, from, 0, 0, SRCCOPY);
        ReleaseDC(tree, from);
    } else {
        SendMessageA(tree, WM_ERASEBKGND, (WPARAM)dc, 0);
        SendMessageA(tree, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    }
    GdiFlush();
    for (y = 0; y < hh; y++) {
        for (x = 0; x < x1; x++) {
            DWORD p = bits[y * w + x] & 0xFFFFFF;
            int c = cp_class(RGB((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff));
            line[x] = cp_letters[c];
            if (c == 14) {
                for (i = 0; i < other_count && others[i] != p; i++) {}
                if (i == other_count && other_count < 12) others[other_count++] = p;
            }
        }
        line[x1] = 0;
        printf("    %3d |%s|\n", y, line);
    }
    printf("    others (rrggbb):");
    for (i = 0; i < other_count; i++) printf(" %06lx", others[i]);
    printf("\n");
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
}

#define SEGOE 1
#define NO_THEME 2
#define ONE_TOP 4
#define IMAGES 8
#define ODD_ROWS 16

static void one(const char *tag, int what) {
    HTREEITEM fruit;
    HFONT font = 0;
    int image = (what & IMAGES) ? 0 : -1, height;
    cg_mark();
    printf("case %s:\n", tag);
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA,
                     WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | ((what & ODD_ROWS) ? TVS_NONEVENHEIGHT : 0), 10, 10, 220, 80,
                     530);
    if (what & SEGOE) {
        font = CreateFontA(-12, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, "Segoe UI");
        SendMessageA(tree, WM_SETFONT, (WPARAM)font, 0);
    }
    if (what & NO_THEME) printf("  SetWindowTheme -> %lx\n", (long)SetWindowTheme(tree, L"", L""));
    if (what & IMAGES) SendMessageA(tree, TVM_SETIMAGELIST, TVSIL_NORMAL, (LPARAM)cp_imagelist(16, 16, "images"));
    if (what & ODD_ROWS) SendMessageA(tree, TVM_SETITEMHEIGHT, 17, 0);
    fruit = add("fruit", TVI_ROOT, "Fruit", image);
    add("apple", fruit, "Apple", image);
    add("pear", fruit, "Mmm wide pear", image);
    if (what & ODD_ROWS) {
        int k;
        for (k = 0; k < 5; k++) {
            char name[8], text[16];
            sprintf(name, "kid%d", k);
            sprintf(text, "Kid %d", k);
            add(name, fruit, text, image);
        }
    }
    if (!(what & ONE_TOP)) add("vegetables", TVI_ROOT, "Vegetables", image);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)fruit);
    cp_flush();
    height = (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0);
    printf("  style %lx height %d indent %d themed %d\n", (long)GetWindowLongA(tree, GWL_STYLE) & 0xFFFF, height, (int)SendMessageA(tree, TVM_GETINDENT, 0, 0),
           GetWindowTheme(tree) != 0);
    text_rect(fruit);
    text_rect((HTREEITEM)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_CHILD, (LPARAM)fruit));
    sweep(5);
    sweep(height + 5);
    picture(tag, 0, 48);
    picture(tag, 1, 48);
    if (what & ODD_ROWS) {
        SendMessageA(tree, WM_VSCROLL, SB_LINEDOWN, 0);
        printf("  scrolled: scroll %d first %s\n", GetScrollPos(tree, SB_VERT), cp_hname((void *)SendMessageA(tree, TVM_GETNEXTITEM, TVGN_FIRSTVISIBLE, 0)));
        picture("scrolled one row", 0, 48);
        picture("scrolled one row", 1, 48);
    }
    cg_drop(tree);
    if (font) DeleteObject(font);
}

/* ---- heights (round 2) ---- */

/* The rows y of the tree's picture where column x is the line colour. */
static void dots(const char *what, const DWORD *bits, int w, int hh, int x) {
    int y;
    printf("    %s x %d:", what, x);
    for (y = 0; y < hh; y++) {
        DWORD p = bits[y * w + x] & 0xFFFFFF;
        if (cp_class(RGB((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff)) == 11) printf(" %d", y);
    }
    printf("\n");
}

/* The same four items in rows of `height` (TVS_NONEVENHEIGHT), without
   a theme: where the line colour is in the top items' column, 8 right
   of it (the top items' own lines) and 21 right of it (the children's). */
static void rows_of(int height) {
    HTREEITEM fruit;
    RECT cr;
    BITMAPINFO bi;
    DWORD *bits = 0;
    HDC dc;
    HBITMAP bm;
    HGDIOBJ old;
    int w, hh, i, x;
    cg_mark();
    tree = cg_create("tree", WS_EX_CLIENTEDGE, WC_TREEVIEWA, WS_CHILD | WS_VISIBLE | TVS_HASLINES | TVS_LINESATROOT | TVS_HASBUTTONS | TVS_NONEVENHEIGHT, 10,
                     10, 220, 140, 531);
    SetWindowTheme(tree, L"", L"");
    SendMessageA(tree, TVM_SETITEMHEIGHT, height, 0);
    fruit = add("fruit", TVI_ROOT, "Fruit", -1);
    add("apple", fruit, "Apple", -1);
    add("pear", fruit, "Mmm wide pear", -1);
    add("vegetables", TVI_ROOT, "Vegetables", -1);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)fruit);
    cp_flush();
    GetClientRect(tree, &cr);
    w = cr.right;
    hh = cr.bottom;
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
    x = cp_v6 ? 12 : 9;
    printf("  rows of %d: height %d client %d\n", height, (int)SendMessageA(tree, TVM_GETITEMHEIGHT, 0, 0), hh);
    dots("column", bits, w, hh, x);
    dots("top items' lines", bits, w, hh, x + 8);
    dots("children's lines", bits, w, hh, x + 21);
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
    cg_drop(tree);
}

int main(void) {
    static const int heights[] = {15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 30, 31};
    int i;
    cp_init("tv2305b");
    printf("heights:\n");
    for (i = 0; i < (int)(sizeof heights / sizeof heights[0]); i++) rows_of(heights[i]);
    printf("IsAppThemed %d IsThemeActive %d\n", IsAppThemed(), IsThemeActive());
    one("winforms", SEGOE);
    one("system font", 0);
    one("no theme", SEGOE | NO_THEME);
    one("one top item", SEGOE | ONE_TOP);
    one("images", SEGOE | IMAGES);
    one("odd rows", SEGOE | ODD_ROWS);
    cp_done();
    return 0;
}
