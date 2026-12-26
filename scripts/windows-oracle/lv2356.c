/* lv2356.c: a list view's LVM_SETCALLBACKMASK (#2356) and what a list
   of LVS_OWNERDATA asks its parent outside a paint (#2357)
   (ctl2222.h).

   The parent answers LVN_GETDISPINFO's LVIF_STATE with a state of the
   probe's own for each item (all its bits, whatever the stateMask
   asks), so the lines show what the list asks and what it does with
   the answer.

   - mask: a report that keeps its items: LVM_SETCALLBACKMASK and
     LVM_GETCALLBACKMASK; LVM_GETITEMSTATE and LVM_GETITEM with masks in
     and outside the callback mask; LVM_SETITEMSTATE of bits in it, of
     bits outside it and of both (LVN_ITEMCHANGING, LVN_ITEMCHANGED);
     the rectangles and a hit test; a paint (custom draw's item states,
     the state image's, the image's and the label's colours); the mask
     taken away again; the selection and the focus in the mask
     (LVM_GETNEXTITEM, LVM_GETSELECTEDCOUNT, a key, a click); LVIS_CUT
     and LVIS_DROPHILITED; an item inserted with a state; check boxes;
   - views: what a paint and the rectangles ask in each view with a
     callback mask;
   - virtual: a list of LVS_OWNERDATA with callback masks;
   - outside: a list of LVS_OWNERDATA outside a paint: states set, a
     deselection of all, LVM_ENSUREVISIBLE, LVM_FINDITEM and a typed
     character (LVN_ODFINDITEM, answered by the probe), the focus, keys,
     LVM_SCROLL, WM_VSCROLL and the wheel (LVN_BEGINSCROLL,
     LVN_ENDSCROLL), a paint after a scroll;
   - label: a list that keeps its items with a text its parent keeps:
     when LVIR_SELECTBOUNDS asks the text again.

   Built twice (lv2356.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

#ifndef LVN_BEGINSCROLL
#define LVN_BEGINSCROLL (LVN_FIRST - 80)
#define LVN_ENDSCROLL (LVN_FIRST - 81)
#endif

static HWND list;
static int next_id = 500;
static WNDPROC old_parent;
static UINT state_for[8]; /* the parent's state of item i & 7 */
static int find_answer = -1;

/* The parent's own answers, around ctl2222.h's (which prints the
   notification and gives the text and image). */
static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NOTIFY) {
        NMHDR *hdr = (NMHDR *)l;
        UINT code = hdr->code;
        if (code == LVN_GETDISPINFOA || code == LVN_GETDISPINFOW) {
            LVITEMA *it = &((NMLVDISPINFOA *)hdr)->item;
            LRESULT r = CallWindowProcA(old_parent, h, m, w, l);
            if (it->mask & LVIF_STATE) it->state = state_for[it->iItem & 7];
            return r;
        }
        if (code == LVN_ODFINDITEMA || code == LVN_ODFINDITEMW) {
            NMLVFINDITEMA *n = (NMLVFINDITEMA *)hdr;
            CallWindowProcA(old_parent, h, m, w, l);
            if (code == LVN_ODFINDITEMA && (n->lvfi.flags & (LVFI_STRING | LVFI_PARTIAL)) && n->lvfi.psz)
                printf("      (find \"%s\" -> %d)\n", n->lvfi.psz, find_answer);
            else
                printf("      (find -> %d)\n", find_answer);
            return find_answer;
        }
        if (code == (UINT)LVN_BEGINSCROLL || code == (UINT)LVN_ENDSCROLL) {
            NMLVSCROLL *n = (NMLVSCROLL *)hdr;
            LRESULT r = CallWindowProcA(old_parent, h, m, w, l);
            if (!cp_real_paint) printf("      (%s dx %d dy %d)\n", code == (UINT)LVN_BEGINSCROLL ? "begin" : "end", n->dx, n->dy);
            return r;
        }
    }
    return CallWindowProcA(old_parent, h, m, w, l);
}

/* (ctl2222.h watches 16 controls and names 64 handles: each list gives
   its places back.) */
static void end_list(void) {
    cp_destroy(list);
    cp_watch_count = 0;
    cp_name_count = 1;
}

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
    int ok;
    memset(&it, 0, sizeof it);
    it.state = state;
    it.stateMask = mask;
    printf("  LVM_SETITEMSTATE %d state %x mask %x\n", i, state, mask);
    ok = (int)SendMessageA(list, LVM_SETITEMSTATE, i, (LPARAM)&it);
    printf("    -> %d\n", ok);
}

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

static void states(int item) {
    get_state(item, 0xFFFF);
    get_state(item, LVIS_SELECTED | LVIS_FOCUSED);
    get_state(item, LVIS_CUT);
    get_state(item, LVIS_OVERLAYMASK);
    get_state(item, LVIS_STATEIMAGEMASK);
    get_item(item, LVIF_STATE, 0xFFFF);
    get_item(item, LVIF_STATE, 0);
    get_item(item, LVIF_STATE, LVIS_SELECTED);
    get_item(item, LVIF_STATE, LVIS_STATEIMAGEMASK);
    get_item(item, LVIF_TEXT | LVIF_STATE, 0xFFFF);
}

static void next_items(void) {
    printf("  LVM_GETNEXTITEM -1 LVNI_SELECTED\n");
    printf("    -> %d\n", (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_SELECTED));
    printf("  LVM_GETNEXTITEM -1 LVNI_FOCUSED\n");
    printf("    -> %d\n", (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED));
    printf("  LVM_GETNEXTITEM -1 LVNI_CUT\n");
    printf("    -> %d\n", (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_CUT));
    printf("  LVM_GETSELECTEDCOUNT\n");
    printf("    -> %d\n", (int)SendMessageA(list, LVM_GETSELECTEDCOUNT, 0, 0));
    printf("  LVM_GETSELECTIONMARK\n");
    printf("    -> %d\n", (int)SendMessageA(list, LVM_GETSELECTIONMARK, 0, 0));
}

static void hit(int x, int y) {
    LVHITTESTINFO h;
    printf("  LVM_HITTEST %d %d\n", x, y);
    memset(&h, 0, sizeof h);
    h.pt.x = x;
    h.pt.y = y;
    SendMessageA(list, LVM_HITTEST, 0, (LPARAM)&h);
    printf("    -> %d flags %x\n", h.iItem, h.flags);
}

/* A report row's state image, image and label as areas of the next
   paint (the state image the 16 left of the image). */
static void areas_of(int item) {
    RECT icon, label, state;
    char name[24];
    printf("  areas of %d\n", item);
    icon.left = LVIR_ICON;
    SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&icon);
    label.left = LVIR_LABEL;
    SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&label);
    SetRect(&state, icon.left - 16, icon.top, icon.left, icon.bottom);
    sprintf(name, "state%d", item);
    cp_area(name, &state);
    sprintf(name, "image%d", item);
    cp_area(name, &icon);
    sprintf(name, "label%d", item);
    cp_area(name, &label);
}

static void picture(const char *tag, int first, int last) {
    int i;
    cp_flush();
    for (i = first; i <= last; i++) areas_of(i);
    cp_cd_mode = 1;
    cp_paint(list, tag);
    cp_cd_mode = 0;
}

static void click_item(int item) {
    RECT label;
    printf("  click on %d\n", item);
    label.left = LVIR_LABEL;
    SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&label);
    cp_click(list, label.left + 6, (label.top + label.bottom) / 2, 0);
}

static void no_states(void) {
    memset(state_for, 0, sizeof state_for);
}

static HIMAGELIST small_images(void) {
    HIMAGELIST il = cp_imagelist(16, 16, "small");
    printf("  overlay 1 is image 2 -> %d, overlay 2 is image 1 -> %d\n", ImageList_SetOverlayImage(il, 2, 1), ImageList_SetOverlayImage(il, 1, 2));
    return il;
}

/* ---- mask ---- */

static void kept_report(const char *name, DWORD ex, int state_images) {
    list = cp_create(name, WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS, 10, 10, 320, 200,
                     next_id++);
    column(0, "Name", 120);
    column(1, "More", 80);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)small_images());
    if (state_images) SendMessageA(list, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)cp_imagelist(16, 16, "state"));
    if (ex) SEND(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex);
    insert(0, "Alpha", 0);
    insert(1, "Beta", 0);
    insert(2, "Gamma", 0);
    insert(3, "Delta", 0);
    subtext(1, 1, "more");
    cp_flush();
}

static void mask_images(void) {
    kept_report("kept", 0, 1);
    SEND(list, LVM_GETCALLBACKMASK, 0, 0);
    /* Item 1's own state: selected, state image 1, overlay 1. */
    set_state(1, LVIS_SELECTED | 0x1100, 0xFFFF);
    SEND(list, LVM_SETCALLBACKMASK, LVIS_STATEIMAGEMASK | LVIS_OVERLAYMASK, 0);
    SEND(list, LVM_GETCALLBACKMASK, 0, 0);
    /* The parent's: focused and cut, state image 2, overlay 2. */
    state_for[1] = LVIS_FOCUSED | LVIS_CUT | 0x2200;
    state_for[2] = 0x3000;
    states(1);
    states(0);
    printf("  bits of the mask set\n");
    set_state(1, 0x3000, LVIS_STATEIMAGEMASK);
    set_state(1, 0x0100, LVIS_OVERLAYMASK);
    get_state(1, 0xFFFF);
    printf("  bits outside the mask set\n");
    set_state(1, 0, LVIS_SELECTED);
    set_state(1, LVIS_SELECTED, LVIS_SELECTED);
    printf("  both set\n");
    set_state(1, LVIS_FOCUSED | 0x1000, LVIS_FOCUSED | LVIS_STATEIMAGEMASK);
    set_state(0, 0x2000, 0xFFFF);
    get_state(1, 0xFFFF);
    rects_of(1);
    hit(8, 50);
    hit(24, 50);
    hit(48, 50);
    picture("with ff00", 0, 2);
    printf("  the mask taken away\n");
    SEND(list, LVM_SETCALLBACKMASK, 0, 0);
    get_state(0, 0xFFFF);
    get_state(1, 0xFFFF);
    get_state(2, 0xFFFF);
    picture("without", 0, 2);
    printf("  an item inserted with a state under the mask\n");
    SEND(list, LVM_SETCALLBACKMASK, 0xFF00, 0);
    {
        LVITEMA it;
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT | LVIF_STATE;
        it.iItem = 4;
        it.pszText = "Epsilon";
        it.state = 0x2200 | LVIS_CUT;
        it.stateMask = 0xFFFF;
        printf("    -> %d\n", (int)SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&it));
    }
    get_state(4, 0xFFFF);
    SEND(list, LVM_SETCALLBACKMASK, 0, 0);
    get_state(4, 0xFFFF);
    no_states();
    end_list();
}

static void mask_selection(void) {
    kept_report("kept-sel", 0, 0);
    set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    SEND(list, LVM_SETCALLBACKMASK, LVIS_SELECTED | LVIS_FOCUSED, 0);
    SEND(list, LVM_GETCALLBACKMASK, 0, 0);
    state_for[2] = LVIS_SELECTED | LVIS_FOCUSED;
    state_for[3] = LVIS_SELECTED;
    states(1);
    states(2);
    next_items();
    printf("  bits of the mask set\n");
    set_state(0, LVIS_SELECTED, LVIS_SELECTED);
    set_state(0, LVIS_FOCUSED, LVIS_FOCUSED);
    set_state(-1, 0, LVIS_SELECTED);
    next_items();
    rects_of(2);
    picture("with 3", 0, 3);
    cp_focus(list);
    picture("with 3 and the focus", 0, 3);
    cp_key(list, VK_DOWN);
    next_items();
    cp_key(list, VK_SPACE);
    click_item(3);
    next_items();
    click_item(0);
    SetFocus(cp_parent);
    cp_flush();
    printf("  the mask taken away\n");
    SEND(list, LVM_SETCALLBACKMASK, 0, 0);
    get_state(0, 0xFFFF);
    get_state(1, 0xFFFF);
    get_state(2, 0xFFFF);
    get_state(3, 0xFFFF);
    next_items();
    printf("  only the selection\n");
    set_state(-1, 0, LVIS_SELECTED | LVIS_FOCUSED);
    SEND(list, LVM_SETCALLBACKMASK, LVIS_SELECTED, 0);
    set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    next_items();
    picture("with 1", 0, 3);
    printf("  cut and drop\n");
    SEND(list, LVM_SETCALLBACKMASK, LVIS_CUT | LVIS_DROPHILITED, 0);
    state_for[0] = LVIS_CUT;
    state_for[1] = LVIS_DROPHILITED;
    states(0);
    next_items();
    picture("with c", 0, 3);
    printf("  every bit\n");
    SEND(list, LVM_SETCALLBACKMASK, 0xFFFFFFFF, 0);
    SEND(list, LVM_GETCALLBACKMASK, 0, 0);
    get_state(0, 0xFFFFFFFF);
    get_item(0, LVIF_STATE, 0xFFFFFFFF);
    SEND(list, LVM_SETCALLBACKMASK, 0x10000, 0);
    SEND(list, LVM_GETCALLBACKMASK, 0, 0);
    get_state(0, 0xFFFFFFFF);
    no_states();
    end_list();
}

static void mask_checks(void) {
    kept_report("kept-checks", LVS_EX_CHECKBOXES, 0);
    get_state(1, 0xFFFF);
    SEND(list, LVM_SETCALLBACKMASK, LVIS_STATEIMAGEMASK, 0);
    state_for[1] = 0x2000;
    state_for[2] = 0x1000;
    get_state(0, 0xFFFF);
    get_state(1, 0xFFFF);
    rects_of(1);
    picture("checks with f000", 0, 2);
    hit(8, 50);
    cp_click(list, 8, 50, 0);
    get_state(1, 0xFFFF);
    cp_focus(list);
    set_state(2, LVIS_FOCUSED | LVIS_SELECTED, LVIS_FOCUSED | LVIS_SELECTED);
    cp_key(list, VK_SPACE);
    SetFocus(cp_parent);
    cp_flush();
    SEND(list, LVM_SETCALLBACKMASK, 0, 0);
    get_state(0, 0xFFFF);
    get_state(1, 0xFFFF);
    get_state(2, 0xFFFF);
    no_states();
    end_list();
}

static void mask(void) {
    cp_section("mask");
    cp_di_more = 1;
    mask_images();
    mask_selection();
    mask_checks();
    cp_di_more = 0;
}

/* ---- views ---- */

static void view_of(const char *name, DWORD style, UINT callback, int owner_data) {
    list = cp_create(name, WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_SHOWSELALWAYS | style | (owner_data ? LVS_OWNERDATA : 0),
                     10, 10, 320, 200, next_id++);
    column(0, "Name", 120);
    column(1, "More", 80);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)ImageList_Create(32, 32, ILC_COLOR24, 3, 1));
    if (owner_data) {
        SEND(list, LVM_SETITEMCOUNT, 3, 0);
    } else {
        insert(0, "Alpha", 0);
        insert(1, LPSTR_TEXTCALLBACKA, I_IMAGECALLBACK);
        insert(2, "Gamma", I_IMAGECALLBACK);
    }
    SEND(list, LVM_SETCALLBACKMASK, callback, 0);
    state_for[1] = LVIS_SELECTED | 0x1100;
    cp_flush();
    rects_of(0);
    rects_of(1);
    hit(20, 30);
    cp_cd_mode = 1;
    cp_paint(list, name);
    cp_cd_mode = 0;
    no_states();
    end_list();
}

static void views(void) {
    cp_section("views");
    cp_di_more = 1;
    view_of("report-ff00", LVS_REPORT, 0xFF00, 0);
    view_of("report-f", LVS_REPORT, 0xF, 0);
    view_of("report-ffff", LVS_REPORT, 0xFFFF, 0);
    view_of("icon-ff00", LVS_ICON, 0xFF00, 0);
    view_of("icon-f", LVS_ICON, 0xF, 0);
    view_of("small-ffff", LVS_SMALLICON, 0xFFFF, 0);
    view_of("list-ffff", LVS_LIST, 0xFFFF, 0);
    view_of("virtual-icon-ffff", LVS_ICON, 0xFFFF, 1);
    view_of("virtual-small-ffff", LVS_SMALLICON, 0xFFFF, 1);
    view_of("virtual-list-ffff", LVS_LIST, 0xFFFF, 1);
    cp_di_more = 0;
}

/* ---- virtual ---- */

static void virtual_list(const char *name, int items) {
    list = cp_create(name, WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS, 10, 10,
                     320, 200, next_id++);
    column(0, "Name", 120);
    column(1, "More", 80);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)small_images());
    SEND(list, LVM_SETITEMCOUNT, items, 0);
    cp_flush();
}

static void virtual_masks(void) {
    static const UINT masks[5] = {0, 0xFF00, 0x3, 0xC, 0xFFFF};
    int i;
    cp_section("virtual");
    cp_di_more = 1;
    virtual_list("virtual", 4);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_STATE, (LPARAM)cp_imagelist(16, 16, "state"));
    cp_flush();
    for (i = 0; i < 5; i++) {
        char tag[32];
        printf("  callback mask %x\n", masks[i]);
        SEND(list, LVM_SETCALLBACKMASK, masks[i], 0);
        SEND(list, LVM_GETCALLBACKMASK, 0, 0);
        state_for[1] = LVIS_FOCUSED | LVIS_CUT | 0x2200;
        state_for[2] = LVIS_SELECTED | 0x1100;
        states(1);
        get_state(2, 0xFFFF);
        next_items();
        set_state(1, LVIS_SELECTED, LVIS_SELECTED);
        set_state(1, 0x1000, LVIS_STATEIMAGEMASK);
        get_state(1, 0xFFFF);
        next_items();
        rects_of(1);
        sprintf(tag, "with %x", masks[i]);
        picture(tag, 0, 2);
        set_state(-1, 0, 0xFFFF);
        no_states();
    }
    cp_focus(list);
    SEND(list, LVM_SETCALLBACKMASK, LVIS_SELECTED | LVIS_FOCUSED, 0);
    cp_key(list, VK_DOWN);
    click_item(2);
    next_items();
    SetFocus(cp_parent);
    cp_flush();
    end_list();
    cp_di_more = 0;
}

/* ---- outside a paint ---- */

static void find(const char *what, int start, UINT flags, const char *text, int answer) {
    LVFINDINFOA f;
    memset(&f, 0, sizeof f);
    f.flags = flags;
    f.psz = text;
    f.lParam = 77;
    find_answer = answer;
    printf("  LVM_FINDITEMA %s from %d\n", what, start);
    printf("    -> %d\n", (int)SendMessageA(list, LVM_FINDITEMA, (WPARAM)start, (LPARAM)&f));
    find_answer = -1;
}

static void outside_virtual(void) {
    virtual_list("virtual", 100);
    printf("  states\n");
    set_state(2, LVIS_SELECTED, LVIS_SELECTED);
    set_state(3, LVIS_FOCUSED, LVIS_FOCUSED);
    set_state(2, LVIS_SELECTED, LVIS_SELECTED);
    set_state(60, LVIS_SELECTED, LVIS_SELECTED);
    set_state(4, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    printf("  all to none\n");
    set_state(-1, 0, LVIS_SELECTED);
    set_state(-1, 0, LVIS_SELECTED);
    set_state(-1, 0, LVIS_FOCUSED);
    printf("  all selected\n");
    set_state(-1, LVIS_SELECTED, LVIS_SELECTED);
    set_state(-1, 0, LVIS_SELECTED | LVIS_FOCUSED);
    SEND(list, LVM_REDRAWITEMS, 1, 3);
    SEND(list, LVM_UPDATE, 2, 0);
    SEND(list, LVM_ENSUREVISIBLE, 2, FALSE);
    SEND(list, LVM_ENSUREVISIBLE, 50, FALSE);
    SEND(list, LVM_ENSUREVISIBLE, 0, FALSE);
    SEND(list, LVM_ENSUREVISIBLE, 200, FALSE);
    find("string cb7", -1, LVFI_STRING, "cb7", 7);
    find("string cb7", 5, LVFI_STRING, "cb7", 7);
    find("string cb7", 99, LVFI_STRING, "cb7", 7);
    find("string none", -1, LVFI_STRING, "none", -1);
    find("string past the end", -1, LVFI_STRING, "x", 500);
    find("partial cb", 3, LVFI_PARTIAL, "cb", 12);
    find("string wrap", 3, LVFI_STRING | LVFI_WRAP, "cb1", 1);
    find("param", -1, LVFI_PARAM, NULL, 9);
    find("nearest", -1, LVFI_NEARESTXY, NULL, 9);
    printf("  the focus\n");
    cp_focus(list);
    set_state(2, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    cp_key(list, VK_DOWN);
    cp_key(list, VK_UP);
    cp_key(list, VK_NEXT);
    cp_key(list, VK_END);
    cp_key(list, VK_HOME);
    printf("  a character typed\n");
    find_answer = 5;
    SendMessageA(list, WM_CHAR, 'c', 1);
    cp_flush();
    find_answer = -1;
    SendMessageA(list, WM_CHAR, 'z', 1);
    cp_flush();
    click_item(3);
    printf("  the focus leaves\n");
    SetFocus(cp_parent);
    cp_flush();
    printf("  scrolls\n");
    SEND(list, LVM_SCROLL, 0, 40);
    cp_paint(list, "scrolled by 40");
    cp_paint(list, "again");
    SEND(list, LVM_SCROLL, 0, -40);
    SEND(list, LVM_SCROLL, 0, 0);
    SEND(list, LVM_SCROLL, 0, -40);
    SEND(list, LVM_SCROLL, 10, 0);
    SEND(list, WM_VSCROLL, SB_LINEDOWN, 0);
    SEND(list, WM_VSCROLL, SB_PAGEDOWN, 0);
    SEND(list, WM_VSCROLL, MAKEWPARAM(SB_THUMBTRACK, 20), 0);
    SEND(list, WM_VSCROLL, SB_ENDSCROLL, 0);
    SEND(list, WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(100, 100));
    cp_paint(list, "after the scrolls");
    end_list();
}

static void outside_kept(void) {
    int i;
    list = cp_create("kept", WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | LVS_SHOWSELALWAYS, 10, 10, 320, 200,
                     next_id++);
    column(0, "Name", 200);
    column(1, "More", 200);
    for (i = 0; i < 40; i++) insert(i, "item", 0);
    cp_flush();
    printf("  scrolls of a list that keeps its items\n");
    SEND(list, LVM_SCROLL, 0, 40);
    SEND(list, LVM_SCROLL, 0, 0);
    SEND(list, LVM_SCROLL, 10, 0);
    SEND(list, LVM_SCROLL, 0, -400);
    SEND(list, LVM_SCROLL, 0, -40);
    SEND(list, WM_VSCROLL, SB_LINEDOWN, 0);
    SEND(list, WM_VSCROLL, SB_LINEUP, 0);
    SEND(list, WM_VSCROLL, SB_LINEUP, 0);
    SEND(list, WM_HSCROLL, SB_LINERIGHT, 0);
    SEND(list, WM_MOUSEWHEEL, MAKEWPARAM(0, -120), MAKELPARAM(100, 100));
    SEND(list, LVM_ENSUREVISIBLE, 39, FALSE);
    SEND(list, LVM_ENSUREVISIBLE, 0, FALSE);
    cp_focus(list);
    set_state(0, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    cp_key(list, VK_NEXT);
    cp_key(list, VK_NEXT);
    SetFocus(cp_parent);
    cp_flush();
    end_list();
}

static void outside_icons(void) {
    int i;
    list = cp_create("icons", WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_ICON | LVS_SHOWSELALWAYS, 10, 10, 320, 200,
                     next_id++);
    for (i = 0; i < 40; i++) insert(i, "item", 0);
    cp_flush();
    printf("  scrolls of large icons\n");
    SEND(list, LVM_SCROLL, 0, 40);
    SEND(list, LVM_SCROLL, 0, 0);
    SEND(list, WM_VSCROLL, SB_LINEDOWN, 0);
    end_list();
}

static void outside(void) {
    cp_section("outside");
    cp_di_more = 1;
    outside_virtual();
    outside_kept();
    outside_icons();
    cp_di_more = 0;
}

/* ---- a label the parent keeps ---- */

static void label_of(const char *name, DWORD style) {
    list = cp_create(name, WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_SHOWSELALWAYS | style, 10, 10, 320, 200, next_id++);
    column(0, "Name", 120);
    column(1, "More", 80);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)ImageList_Create(16, 16, ILC_COLOR24, 3, 1));
    insert(0, "Alpha", 0);
    insert(1, LPSTR_TEXTCALLBACKA, 0);
    insert(2, LPSTR_TEXTCALLBACKA, 0);
    printf("  before any paint\n");
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    rect_of(1, LVIR_LABEL, "LVIR_LABEL");
    hit(30, 30);
    hit(30, 30);
    printf("  after a state set\n");
    set_state(1, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    printf("  after a paint\n");
    cp_flush();
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    rect_of(2, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    rect_of(2, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    hit(30, 30);
    printf("  after LVM_UPDATE\n");
    SEND(list, LVM_UPDATE, 1, 0);
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    printf("  after LVM_REDRAWITEMS\n");
    SEND(list, LVM_REDRAWITEMS, 1, 1);
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    printf("  after the text set to the parent's again\n");
    subtext(1, 0, LPSTR_TEXTCALLBACKA);
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    rect_of(1, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    printf("  after an item inserted before it\n");
    insert(0, "First", 0);
    rect_of(2, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    rect_of(2, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    printf("  after a column's width\n");
    SEND(list, LVM_SETCOLUMNWIDTH, 0, 60);
    rect_of(2, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    printf("  after WM_SETFONT\n");
    SEND(list, WM_SETFONT, (WPARAM)GetStockObject(SYSTEM_FONT), TRUE);
    rect_of(2, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    rect_of(2, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    cp_paint(list, "at the end");
    rect_of(2, LVIR_SELECTBOUNDS, "LVIR_SELECTBOUNDS");
    end_list();
}

static void label(void) {
    cp_section("label");
    cp_di_more = 1;
    label_of("report", LVS_REPORT);
    label_of("small", LVS_SMALLICON);
    label_of("icon", LVS_ICON);
    cp_di_more = 0;
}

int main(void) {
    cp_init("lv2356");
    old_parent = (WNDPROC)SetWindowLongPtrA(cp_parent, GWLP_WNDPROC, (LONG_PTR)parent_proc);
    mask();
    views();
    virtual_masks();
    outside();
    label();
    cp_done();
    return 0;
}
