/* lv2378.c: how a list view draws an item's overlay image
   (LVIS_OVERLAYMASK), a cut item (LVIS_CUT) and a drop target
   (LVIS_DROPHILITED) (#2378) (ctl2222.h).

   Each list has small and large image lists with a mask (ILC_COLOR24 |
   ILC_MASK; ImageList_SetOverlayImage fails without one, lv2356.c) of
   four images: 0 all 133557; 1 a square of e04020 in its lower left
   quarter (overlay 1); 2 a square of 20c060 in its upper right corner
   (overlay 2); 3 its right half 80a0c0, the left see-through. Thirteen
   items "Item N" of image 0 (10 and 11 of image 3), with the states

     0 none          1 overlay 1         2 overlay 2       3 cut
     4 drop target   5 cut, overlay 1    6 overlay 3 (no image set)
     7 selected, overlay 1               8 selected, cut
     9 selected, drop target             10 cut            11 overlay 1
     12 drop target, cut, overlay 2

   A section for each view (report, small, list, icon); in each a list
   that keeps the states ("kept"), one with LVS_SHOWSELALWAYS
   ("always"), one whose parent keeps the overlay, cut and drop bits
   under a callback mask of f0c ("callback"), lists of LVS_OWNERDATA
   with that mask and without ("virtual", "virtual-plain"), and in
   version 6 the Explorer theme ("explorer", "explorer-always"); the
   report also with LVS_EX_FULLROWSELECT ("fullrow",
   "explorer-fullrow"); one with LVM_SETBKCOLOR of 204080 ("bk"); lists
   whose image lists are ILC_COLOR32 | ILC_MASK ("deep", "deep-always",
   "deep-explorer"), and in the small icon view of the other depths
   with LVS_SHOWSELALWAYS ("depth0": ILC_MASK alone, "depth4",
   "depth8", "depth16", "ddb").

   A picture (WM_PRINTCLIENT into a DIB over ff00ff) without the focus
   and one with it prints, for each item: the uItemState of its custom
   draw stage; the pixels of its LVIR_ICON rectangle ("pix": a palette
   of letters in the order the colours come, then the rows, each a run
   of [count]letter, "*N" for N rows alike); the commonest colours of
   its LVIR_LABEL rectangle and, in the report, of its LVIR_BOUNDS
   ("fill": colour and count, four at most, "of N" colours). Colours
   are rrggbb.

   Built twice (lv2378.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"
#include <uxtheme.h>

#define ITEMS 13

static HWND list;
static int next_id = 700;
static WNDPROC old_parent;
static UINT state_for[16]; /* the parent's state of item i & 15 */
static UINT image_flags = ILC_COLOR24 | ILC_MASK; /* the next list's image lists */
static COLORREF bk_colour = CLR_DEFAULT;          /* LVM_SETBKCOLOR of the next list */
static const UINT item_states[ITEMS] = {
    0, 0x100, 0x200, LVIS_CUT, LVIS_DROPHILITED, LVIS_CUT | 0x100, 0x300, LVIS_SELECTED | 0x100, LVIS_SELECTED | LVIS_CUT,
    LVIS_SELECTED | LVIS_DROPHILITED, LVIS_CUT, 0x100, LVIS_DROPHILITED | LVIS_CUT | 0x200};

static int image_of(int item) {
    return item == 10 || item == 11 ? 3 : 0;
}

/* The parent's own answers, around ctl2222.h's (which gives the text
   "cbN.S"). */
static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NOTIFY) {
        NMHDR *hdr = (NMHDR *)l;
        if (hdr->code == LVN_GETDISPINFOA || hdr->code == LVN_GETDISPINFOW) {
            LVITEMA *it = &((NMLVDISPINFOA *)hdr)->item;
            LRESULT r = CallWindowProcA(old_parent, h, m, w, l);
            if (it->mask & LVIF_STATE) it->state = state_for[it->iItem & 15];
            if (it->mask & LVIF_IMAGE) it->iImage = image_of(it->iItem);
            return r;
        }
    }
    return CallWindowProcA(old_parent, h, m, w, l);
}

static void end_list(void) {
    cp_destroy(list);
    cp_watch_count = 0;
    cp_name_count = 1;
}

static void fill_rect(HDC dc, int l, int t, int r, int b, COLORREF c) {
    RECT rc;
    HBRUSH brush = CreateSolidBrush(c);
    SetRect(&rc, l, t, r, b);
    FillRect(dc, &rc, brush);
    DeleteObject(brush);
}

/* The four images, size x size, and the two overlays. */
static HIMAGELIST images(int size) {
    HIMAGELIST il = ImageList_Create(size, size, image_flags, 4, 1);
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bm = CreateCompatibleBitmap(screen, size * 4, size);
    HGDIOBJ old = SelectObject(dc, bm);
    int added, one, two;
    fill_rect(dc, 0, 0, size * 4, size, RGB(255, 0, 255));
    fill_rect(dc, 0, 0, size, size, RGB(0x13, 0x35, 0x57));
    fill_rect(dc, size, size / 2, size + size / 2, size, RGB(0xE0, 0x40, 0x20));
    fill_rect(dc, 2 * size + size * 5 / 8, 0, 3 * size, size * 3 / 8, RGB(0x20, 0xC0, 0x60));
    fill_rect(dc, 3 * size + size / 2, 0, 4 * size, size, RGB(0x80, 0xA0, 0xC0));
    SelectObject(dc, old);
    added = ImageList_AddMasked(il, bm, RGB(255, 0, 255));
    DeleteObject(bm);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    one = ImageList_SetOverlayImage(il, 1, 1);
    two = ImageList_SetOverlayImage(il, 2, 2);
    printf("  images of %d flags %x: add -> %d count %d, overlay 1 -> %d, overlay 2 -> %d\n", size, image_flags, added, ImageList_GetImageCount(il), one, two);
    return il;
}

/* ---- pictures ---- */

static DWORD *shot_bits;
static int shot_w, shot_h;

static int clip(RECT *r) {
    if (r->left < 0) r->left = 0;
    if (r->top < 0) r->top = 0;
    if (r->right > shot_w) r->right = shot_w;
    if (r->bottom > shot_h) r->bottom = shot_h;
    return r->left < r->right && r->top < r->bottom;
}

static char letter(int k) {
    return k < 26 ? (char)('a' + k) : k < 52 ? (char)('A' + k - 26) : '?';
}

/* The pixels of a rectangle: the palette, then the rows. */
static void pix(const char *name, int item, RECT r) {
    DWORD pal[52];
    static char row[4096], last[4096];
    int n = 0, x, y, k, same = 0;
    printf("    pix %s%d %ld %ld %ld %ld:", name, item, r.left, r.top, r.right, r.bottom);
    if (!clip(&r)) {
        printf(" outside\n");
        return;
    }
    for (y = r.top; y < r.bottom; y++)
        for (x = r.left; x < r.right; x++) {
            DWORD p = shot_bits[y * shot_w + x] & 0xFFFFFF;
            for (k = 0; k < n && pal[k] != p; k++) {}
            if (k == n && n < 52) {
                pal[n++] = p;
                printf(" %c=%06lx", letter(k), (unsigned long)p);
            }
        }
    printf("\n");
    last[0] = 0;
    for (y = r.top; y <= r.bottom; y++) {
        char *out = row;
        if (y < r.bottom) {
            x = r.left;
            while (x < r.right) {
                DWORD p = shot_bits[y * shot_w + x] & 0xFFFFFF;
                int run = 0;
                while (x < r.right && (shot_bits[y * shot_w + x] & 0xFFFFFF) == p) {
                    run++;
                    x++;
                }
                for (k = 0; k < n && pal[k] != p; k++) {}
                if (run > 1) out += sprintf(out, "%d", run);
                *out++ = letter(k);
            }
        }
        *out = 0;
        if (y < r.bottom && same && strcmp(row, last) == 0) {
            same++;
            continue;
        }
        if (same == 1) printf("      %s\n", last);
        else if (same > 1) printf("      %s *%d\n", last, same);
        strcpy(last, row);
        same = 1;
    }
}

/* The commonest colours of a rectangle. */
static void fill(const char *name, int item, RECT r) {
    static DWORD colours[512];
    static long counts[512];
    int n = 0, x, y, k, shown;
    printf("    fill %s%d %ld %ld %ld %ld:", name, item, r.left, r.top, r.right, r.bottom);
    if (!clip(&r)) {
        printf(" outside\n");
        return;
    }
    for (y = r.top; y < r.bottom; y++)
        for (x = r.left; x < r.right; x++) {
            DWORD p = shot_bits[y * shot_w + x] & 0xFFFFFF;
            for (k = 0; k < n && colours[k] != p; k++) {}
            if (k == n) {
                if (n == 512) continue;
                colours[n] = p;
                counts[n++] = 0;
            }
            counts[k]++;
        }
    for (shown = 0; shown < 4 && shown < n; shown++) {
        int best = -1;
        for (k = 0; k < n; k++)
            if (counts[k] > 0 && (best < 0 || counts[k] > counts[best])) best = k;
        if (best < 0) break;
        printf(" %06lx %ld", (unsigned long)colours[best], counts[best]);
        counts[best] = -counts[best];
    }
    printf(" of %d\n", n);
}

/* Each item's stage of the paint: its uItemState and colours. */
static LRESULT stage(NMCUSTOMDRAW *cd) {
    if (cd->dwDrawStage == CDDS_PREPAINT) return CDRF_NOTIFYITEMDRAW;
    if (cd->dwDrawStage == CDDS_ITEMPREPAINT && cp_is_class(cd->hdr.hwndFrom, WC_LISTVIEWA)) {
        NMLVCUSTOMDRAW *lv = (NMLVCUSTOMDRAW *)cd;
        printf("    stage item %d state %x text %06lx bk %06lx\n", (int)cd->dwItemSpec, cd->uItemState, lv->clrText, lv->clrTextBk);
    }
    return CDRF_DODEFAULT;
}

static void picture(const char *tag, int report) {
    RECT cr;
    BITMAPINFO bi;
    HDC dc;
    HBITMAP bm;
    HGDIOBJ old;
    int i;
    cp_flush();
    GetClientRect(list, &cr);
    shot_w = cr.right;
    shot_h = cr.bottom;
    printf("  picture %s %s %d x %d:\n", cp_hname(list), tag, shot_w, shot_h);
    if (shot_w <= 0 || shot_h <= 0) return;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = shot_w;
    bi.bmiHeader.biHeight = -shot_h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    dc = CreateCompatibleDC(NULL);
    bm = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)&shot_bits, NULL, 0);
    old = SelectObject(dc, bm);
    for (i = 0; i < shot_w * shot_h; i++) shot_bits[i] = 0x00FF00FF;
    GdiFlush();
    /* (As inside a real paint: ctl2222.h prints none of the asks.) */
    cp_real_paint++;
    cp_cd_hook = stage;
    SendMessageA(list, WM_ERASEBKGND, (WPARAM)dc, 0);
    SendMessageA(list, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    cp_cd_hook = 0;
    GdiFlush();
    for (i = 0; i < ITEMS; i++) {
        RECT r;
        r.left = LVIR_ICON;
        SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&r);
        pix("icon", i, r);
        r.left = LVIR_LABEL;
        SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&r);
        fill("label", i, r);
        if (report) {
            r.left = LVIR_BOUNDS;
            SendMessageA(list, LVM_GETITEMRECT, i, (LPARAM)&r);
            fill("row", i, r);
        }
    }
    cp_real_paint--;
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
    shot_bits = 0;
}

/* ---- the lists ---- */

#define CALLBACK_BITS 0xF0C
#define OWNER 1
#define MASKED 2
#define EXPLORER 4

static void look(const char *name, DWORD view, DWORD style, DWORD ex, int how) {
    int i, owner = how & OWNER;
    list = cp_create(name, WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | view | style | (owner ? LVS_OWNERDATA : 0), 10, 10, 420,
                     330, next_id++);
    /* (Nothing of the making printed.) */
    cp_real_paint++;
    if (view == LVS_REPORT) {
        LVCOLUMNA c;
        memset(&c, 0, sizeof c);
        c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
        c.cx = 150;
        c.pszText = "Name";
        SendMessageA(list, LVM_INSERTCOLUMNA, 0, (LPARAM)&c);
        c.cx = 80;
        c.pszText = "More";
        c.iSubItem = 1;
        SendMessageA(list, LVM_INSERTCOLUMNA, 1, (LPARAM)&c);
    }
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)images(16));
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)images(32));
    if (ex) SendMessageA(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex);
    if (bk_colour != CLR_DEFAULT) printf("  LVM_SETBKCOLOR %06lx -> %d\n", bk_colour, (int)SendMessageA(list, LVM_SETBKCOLOR, 0, bk_colour));
    if (how & EXPLORER) printf("  SetWindowTheme Explorer -> %lx\n", (unsigned long)SetWindowTheme(list, L"Explorer", NULL));
    if (owner) SendMessageA(list, LVM_SETITEMCOUNT, ITEMS, 0);
    if (how & MASKED) printf("  LVM_SETCALLBACKMASK %x -> %d\n", CALLBACK_BITS, (int)SendMessageA(list, LVM_SETCALLBACKMASK, CALLBACK_BITS, 0));
    memset(state_for, 0, sizeof state_for);
    for (i = 0; i < ITEMS; i++) {
        LVITEMA it;
        UINT state = item_states[i], kept = state;
        char text[16];
        if (!owner) {
            memset(&it, 0, sizeof it);
            sprintf(text, "Item %d", i);
            it.mask = LVIF_TEXT | LVIF_IMAGE;
            it.iItem = i;
            it.pszText = text;
            it.iImage = image_of(i);
            SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&it);
        }
        /* What the parent keeps: the callback mask's bits, and all but
           the selection of a list of LVS_OWNERDATA. */
        if (how & MASKED) {
            state_for[i] = state & CALLBACK_BITS;
            kept &= ~CALLBACK_BITS;
        }
        if (owner) {
            state_for[i] = state & ~(UINT)LVIS_SELECTED;
            kept &= LVIS_SELECTED;
        }
        memset(&it, 0, sizeof it);
        it.state = kept;
        it.stateMask = 0xFFFF;
        if (kept) SendMessageA(list, LVM_SETITEMSTATE, i, (LPARAM)&it);
    }
    cp_real_paint--;
    cp_flush();
    picture("without the focus", view == LVS_REPORT);
    cp_real_paint++;
    SetFocus(list);
    cp_real_paint--;
    printf("  focus is %s\n", cp_hname(GetFocus()));
    picture("with the focus", view == LVS_REPORT);
    cp_real_paint++;
    SetFocus(cp_parent);
    cp_flush();
    cp_real_paint--;
    memset(state_for, 0, sizeof state_for);
    end_list();
}

static void view_of(const char *section, DWORD view) {
    cp_section(section);
    look("kept", view, 0, 0, 0);
    look("always", view, LVS_SHOWSELALWAYS, 0, 0);
    look("callback", view, 0, 0, MASKED);
    look("virtual", view, 0, 0, OWNER | MASKED);
    look("virtual-plain", view, 0, 0, OWNER);
    if (view == LVS_REPORT) look("fullrow", view, 0, LVS_EX_FULLROWSELECT, 0);
#ifdef CP_V6
    look("explorer", view, 0, 0, EXPLORER);
    look("explorer-always", view, LVS_SHOWSELALWAYS, 0, EXPLORER);
    if (view == LVS_REPORT) look("explorer-fullrow", view, 0, LVS_EX_FULLROWSELECT, EXPLORER);
#endif
    /* LVM_SETBKCOLOR of 204080 (the COLORREF 804020). */
    bk_colour = RGB(0x20, 0x40, 0x80);
    look("bk", view, 0, 0, 0);
    bk_colour = CLR_DEFAULT;
    /* Image lists of 32 bits. */
    image_flags = ILC_COLOR32 | ILC_MASK;
    look("deep", view, 0, 0, 0);
    look("deep-always", view, LVS_SHOWSELALWAYS, 0, 0);
#ifdef CP_V6
    look("deep-explorer", view, 0, 0, EXPLORER);
#endif
    /* And of the other depths, in one view. */
    if (view == LVS_SMALLICON) {
        image_flags = ILC_MASK;
        look("depth0", view, LVS_SHOWSELALWAYS, 0, 0);
        image_flags = ILC_COLOR4 | ILC_MASK;
        look("depth4", view, LVS_SHOWSELALWAYS, 0, 0);
        image_flags = ILC_COLOR8 | ILC_MASK;
        look("depth8", view, LVS_SHOWSELALWAYS, 0, 0);
        image_flags = ILC_COLOR16 | ILC_MASK;
        look("depth16", view, LVS_SHOWSELALWAYS, 0, 0);
        image_flags = ILC_COLORDDB | ILC_MASK;
        look("ddb", view, LVS_SHOWSELALWAYS, 0, 0);
    }
    image_flags = ILC_COLOR24 | ILC_MASK;
}

int main(void) {
    static const int sys[] = {COLOR_WINDOW, COLOR_WINDOWTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_BTNFACE, COLOR_GRAYTEXT, COLOR_HOTLIGHT};
    int i;
    cp_init("lv2378");
    old_parent = (WNDPROC)SetWindowLongPtrA(cp_parent, GWLP_WNDPROC, (LONG_PTR)parent_proc);
    printf("rrggbb: window, window text, highlight, highlight text, button face, grey text, hot light:");
    for (i = 0; i < 7; i++) {
        COLORREF c = GetSysColor(sys[i]);
        printf(" %02x%02x%02x", GetRValue(c), GetGValue(c), GetBValue(c));
    }
    printf("\n");
    view_of("report", LVS_REPORT);
    view_of("small", LVS_SMALLICON);
    view_of("list", LVS_LIST);
    view_of("icon", LVS_ICON);
    cp_done();
    return 0;
}
