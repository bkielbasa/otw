/* ctl2222.h: the shared part of the common-control probes of #2222
   (lv2222.c, tv2222.c, tb2222.c, sb2222.c, tab2222.c, hd2222.c,
   rb2222.c).

   Each probe is a deterministic script of states of one control. It
   prints lines that are the same on any Windows machine (no handles, no
   pointers, no screen positions, no pixel hashes), so that the same
   program run on Windows, on OTW and on OTW with a native comctl32 can
   be compared line by line (threeway.py).

   - The parent window (cp_init) logs every WM_NOTIFY (the control, the
     code by name and the fields of its structure), WM_COMMAND,
     WM_MEASUREITEM, WM_NOTIFYFORMAT, and while a probe takes a picture
     (cp_paint) WM_DRAWITEM, WM_CTLCOLOR*, NM_CUSTOMDRAW and the
     display-info callbacks. Those that come from a real WM_PAINT (whose
     number depends on the machine) are not logged: cp_watch subclasses
     a control to know when it is in one.
   - SEND(h, MSG, w, l) sends a message and prints
     "  NAME MSG w l -> result le=N" (an lParam or wParam that is a
     pointer prints as "ptr"); SENDH prints a result that is a handle by
     the name the probe gave it (cp_handle), "0" or "h?".
   - cp_paint asks the control to paint itself into a 32-bit DIB that
     starts magenta (WM_ERASEBKGND, then WM_PRINTCLIENT PRF_CLIENT) and
     describes named areas and points by colour class: which of the
     classes below are present and which covers most, never a hash.

   Colour classes (cp_class), first match wins:
     U magenta (not painted)   r g b the image lists' red, green, blue
     c the probes' custom-draw colour RGB(0x12,0x34,0x56)
     W COLOR_WINDOW  T COLOR_WINDOWTEXT  H COLOR_HIGHLIGHT
     F COLOR_BTNFACE S COLOR_BTNSHADOW   D COLOR_3DDKSHADOW
     G COLOR_GRAYTEXT L COLOR_3DLIGHT    k COLOR_HOTLIGHT
     x any other colour (themes, antialiased text)

   Built without a manifest the controls are comctl32 version 5; with
   ctl2222v6.rc (a Common Controls 6 manifest) version 6. */
#ifndef CTL2222_H
#define CTL2222_H
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <commctrl.h>
#include <shlwapi.h>
#include <stdio.h>
#include <string.h>

#define CP_MAX_NAMES 64
static struct { const void *h; char name[24]; } cp_names[CP_MAX_NAMES];
static int cp_name_count;
static struct { HWND h; WNDPROC old; } cp_watched[16];
static int cp_watch_count;
static int cp_real_paint;      /* depth of real WM_PAINTs of watched controls */
static int cp_draw_log;        /* inside cp_paint */
static int cp_cd_mode;         /* custom draw answers, see cp_custom_draw */
static int cp_cd_item = -1;    /* the list item custom draw colours in mode 2 */
static void *cp_cd_handle;     /* the tree item custom draw colours in mode 2 */
static UINT cp_refuse_code;    /* a WM_NOTIFY code answered TRUE (refused) */
static int cp_di_more;         /* LVN_GETDISPINFO lines say the stateMask too (lv2325.c) */
static LRESULT (*cp_cd_hook)(NMCUSTOMDRAW *); /* a probe's own answer to NM_CUSTOMDRAW (lv2325.c) */
static HWND cp_parent;
static int cp_v6;              /* the side-by-side comctl32 (version 6) */
static const COLORREF CP_CUSTOM = RGB(0x12, 0x34, 0x56);

/* Give a handle (window, tree item, image list) a name for the lines. */
static void cp_handle(const void *h, const char *name) {
    int i;
    for (i = 0; i < cp_name_count; i++)
        if (cp_names[i].h == h) break;
    if (i == cp_name_count) {
        if (cp_name_count == CP_MAX_NAMES) return;
        cp_name_count++;
    }
    cp_names[i].h = h;
    lstrcpynA(cp_names[i].name, name, sizeof cp_names[i].name);
}

/* A handle's name; a window without one by its class. */
static const char *cp_hname(const void *h) {
    static char buf[4][48];
    static int turn;
    char *out = buf[turn++ & 3];
    int i;
    if (!h) return "0";
    for (i = 0; i < cp_name_count; i++)
        if (cp_names[i].h == h) return cp_names[i].name;
    if (IsWindow((HWND)h)) {
        char cls[40];
        GetClassNameA((HWND)h, cls, sizeof cls);
        sprintf(out, "<%s>", cls);
        return out;
    }
    return "h?";
}

/* A message argument: small numbers in decimal, others in hex (a
   pointer is sent with SENDP and prints as "ptr"). */
static const char *cp_arg(LONG_PTR v, int pointer) {
    static char buf[8][24];
    static int turn;
    char *out = buf[turn++ & 7];
    if (pointer) strcpy(out, v ? "ptr" : "0");
    else if (v > -0x10000 && v < 0x10000) sprintf(out, "%ld", (long)v);
    else sprintf(out, "0x%llx", (unsigned long long)(ULONG_PTR)v);
    return out;
}

/* kind: 0 numbers, 1 lParam a pointer, 2 the result a handle, 3 both. */
static LRESULT cp_send(HWND h, const char *name, UINT m, WPARAM w, LPARAM l, int kind) {
    LRESULT r;
    DWORD le;
    SetLastError(0);
    r = SendMessageA(h, m, w, l);
    le = GetLastError();
    printf("  %s %s %s %s -> ", cp_hname(h), name, cp_arg((LONG_PTR)w, 0), cp_arg(l, kind & 1));
    if (kind & 2) printf("%s", cp_hname((void *)r));
    else printf("%lld", (long long)r);
    printf(" le=%lu\n", le);
    return r;
}

#define SEND(h, m, w, l) cp_send((h), #m, (m), (WPARAM)(w), (LPARAM)(l), 0)
#define SENDP(h, m, w, l) cp_send((h), #m, (m), (WPARAM)(w), (LPARAM)(l), 1)
#define SENDH(h, m, w, l) cp_send((h), #m, (m), (WPARAM)(w), (LPARAM)(l), 2)
#define SENDPH(h, m, w, l) cp_send((h), #m, (m), (WPARAM)(w), (LPARAM)(l), 3)

static void cp_rect(const char *what, const RECT *r) {
    printf("    %s %ld %ld %ld %ld\n", what, r->left, r->top, r->right, r->bottom);
}

/* The control's window and client sizes and its place in the parent. */
static void cp_geometry(HWND h) {
    RECT w, c;
    GetWindowRect(h, &w);
    MapWindowPoints(NULL, GetParent(h), (POINT *)&w, 2);
    GetClientRect(h, &c);
    printf("    %s window %ld %ld %ld %ld client %ld x %ld\n", cp_hname(h), w.left, w.top, w.right, w.bottom, c.right, c.bottom);
}

/* Sections of a probe's output: a line without indentation. */
static void cp_section(const char *name) {
    printf("%s:\n", name);
}

/* ---- WM_NOTIFY ---- */

/* Codes of Vista's headers that an older SDK may not have. */
#ifndef TVN_ITEMCHANGINGA
#define TVN_ITEMCHANGINGA (TVN_FIRST - 16)
#define TVN_ITEMCHANGINGW (TVN_FIRST - 17)
#define TVN_ITEMCHANGEDA (TVN_FIRST - 18)
#define TVN_ITEMCHANGEDW (TVN_FIRST - 19)
#endif
#define CP_TCN_FOCUSCHANGE (TCN_FIRST - 4)

struct cp_code { UINT code; const char *name; };
#define CPC(c) { (UINT)(c), #c }
static const struct cp_code cp_codes[] = {
    CPC(NM_CLICK), CPC(NM_DBLCLK), CPC(NM_RETURN), CPC(NM_RCLICK), CPC(NM_RDBLCLK),
    CPC(NM_SETFOCUS), CPC(NM_KILLFOCUS), CPC(NM_CUSTOMDRAW), CPC(NM_HOVER),
    CPC(NM_NCHITTEST), CPC(NM_KEYDOWN), CPC(NM_RELEASEDCAPTURE), CPC(NM_SETCURSOR),
    CPC(NM_CHAR), CPC(NM_TOOLTIPSCREATED), CPC(NM_LDOWN), CPC(NM_RDOWN),
    CPC(NM_OUTOFMEMORY),
    CPC(LVN_ITEMCHANGING), CPC(LVN_ITEMCHANGED), CPC(LVN_INSERTITEM), CPC(LVN_DELETEITEM),
    CPC(LVN_DELETEALLITEMS), CPC(LVN_BEGINLABELEDITA), CPC(LVN_BEGINLABELEDITW),
    CPC(LVN_ENDLABELEDITA), CPC(LVN_ENDLABELEDITW), CPC(LVN_COLUMNCLICK), CPC(LVN_BEGINDRAG),
    CPC(LVN_BEGINRDRAG), CPC(LVN_ODCACHEHINT), CPC(LVN_ODFINDITEMA), CPC(LVN_ODFINDITEMW),
    CPC(LVN_ITEMACTIVATE), CPC(LVN_ODSTATECHANGED), CPC(LVN_HOTTRACK),
    CPC(LVN_GETDISPINFOA), CPC(LVN_GETDISPINFOW), CPC(LVN_SETDISPINFOA), CPC(LVN_SETDISPINFOW),
    CPC(LVN_KEYDOWN), CPC(LVN_MARQUEEBEGIN), CPC(LVN_GETINFOTIPA), CPC(LVN_GETINFOTIPW),
    CPC(TVN_SELCHANGINGA), CPC(TVN_SELCHANGINGW), CPC(TVN_SELCHANGEDA), CPC(TVN_SELCHANGEDW),
    CPC(TVN_GETDISPINFOA), CPC(TVN_GETDISPINFOW), CPC(TVN_SETDISPINFOA), CPC(TVN_SETDISPINFOW),
    CPC(TVN_ITEMEXPANDINGA), CPC(TVN_ITEMEXPANDINGW), CPC(TVN_ITEMEXPANDEDA), CPC(TVN_ITEMEXPANDEDW),
    CPC(TVN_BEGINDRAGA), CPC(TVN_BEGINDRAGW), CPC(TVN_BEGINRDRAGA), CPC(TVN_BEGINRDRAGW),
    CPC(TVN_DELETEITEMA), CPC(TVN_DELETEITEMW), CPC(TVN_BEGINLABELEDITA), CPC(TVN_BEGINLABELEDITW),
    CPC(TVN_ENDLABELEDITA), CPC(TVN_ENDLABELEDITW), CPC(TVN_KEYDOWN), CPC(TVN_GETINFOTIPA),
    CPC(TVN_GETINFOTIPW), CPC(TVN_SINGLEEXPAND), CPC(TVN_ITEMCHANGINGA), CPC(TVN_ITEMCHANGINGW),
    CPC(TVN_ITEMCHANGEDA), CPC(TVN_ITEMCHANGEDW),
    CPC(TBN_GETBUTTONINFOA), CPC(TBN_GETBUTTONINFOW), CPC(TBN_BEGINDRAG), CPC(TBN_ENDDRAG),
    CPC(TBN_BEGINADJUST), CPC(TBN_ENDADJUST), CPC(TBN_RESET), CPC(TBN_QUERYINSERT),
    CPC(TBN_QUERYDELETE), CPC(TBN_TOOLBARCHANGE), CPC(TBN_CUSTHELP), CPC(TBN_DROPDOWN),
    CPC(TBN_HOTITEMCHANGE), CPC(TBN_DRAGOUT), CPC(TBN_DELETINGBUTTON), CPC(TBN_GETDISPINFOA),
    CPC(TBN_GETDISPINFOW), CPC(TBN_GETINFOTIPA), CPC(TBN_GETINFOTIPW),
    CPC(HDN_ITEMCHANGINGA), CPC(HDN_ITEMCHANGINGW), CPC(HDN_ITEMCHANGEDA), CPC(HDN_ITEMCHANGEDW),
    CPC(HDN_ITEMCLICKA), CPC(HDN_ITEMCLICKW), CPC(HDN_ITEMDBLCLICKA), CPC(HDN_ITEMDBLCLICKW),
    CPC(HDN_DIVIDERDBLCLICKA), CPC(HDN_DIVIDERDBLCLICKW), CPC(HDN_BEGINTRACKA), CPC(HDN_BEGINTRACKW),
    CPC(HDN_ENDTRACKA), CPC(HDN_ENDTRACKW), CPC(HDN_TRACKA), CPC(HDN_TRACKW),
    CPC(HDN_GETDISPINFOA), CPC(HDN_GETDISPINFOW), CPC(HDN_BEGINDRAG), CPC(HDN_ENDDRAG),
    CPC(TCN_KEYDOWN), CPC(TCN_SELCHANGE), CPC(TCN_SELCHANGING), {(UINT)CP_TCN_FOCUSCHANGE, "TCN_FOCUSCHANGE"},
    CPC(RBN_HEIGHTCHANGE), CPC(RBN_LAYOUTCHANGED), CPC(RBN_AUTOSIZE),
    CPC(RBN_BEGINDRAG), CPC(RBN_ENDDRAG), CPC(RBN_DELETINGBAND), CPC(RBN_DELETEDBAND),
    CPC(RBN_CHILDSIZE), CPC(RBN_CHEVRONPUSHED),
    CPC(SBN_SIMPLEMODECHANGE),
    CPC(TTN_GETDISPINFOA), CPC(TTN_GETDISPINFOW), CPC(TTN_SHOW), CPC(TTN_POP),
};

static const char *cp_code_name(UINT code) {
    static char buf[24];
    size_t i;
    for (i = 0; i < sizeof cp_codes / sizeof cp_codes[0]; i++)
        if (cp_codes[i].code == code) return cp_codes[i].name;
    sprintf(buf, "code %d", (int)code);
    return buf;
}

static int cp_is_class(HWND h, const char *cls) {
    char got[40];
    GetClassNameA(h, got, sizeof got);
    return lstrcmpiA(got, cls) == 0;
}

/* The answers to NM_CUSTOMDRAW: mode 0 CDRF_DODEFAULT; mode 1 asks for
   every item (and subitem) and the post-paints; mode 2 as 1 and gives
   item cp_cd_item (a list view's or tree view's) text and background
   the custom colour. */
static LRESULT cp_custom_draw(NMHDR *hdr) {
    NMCUSTOMDRAW *cd = (NMCUSTOMDRAW *)hdr;
    DWORD stage = cd->dwDrawStage;
    LRESULT r = CDRF_DODEFAULT;
    int is_lv = cp_is_class(hdr->hwndFrom, WC_LISTVIEWA), is_tv = cp_is_class(hdr->hwndFrom, WC_TREEVIEWA);
    char item[32];
    if (is_tv) sprintf(item, "%s", cp_hname((void *)cd->dwItemSpec));
    else sprintf(item, "%ld", (long)cd->dwItemSpec);
    if (cp_cd_mode >= 1) {
        if (stage == CDDS_PREPAINT) r = CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT;
        else if (stage == CDDS_ITEMPREPAINT) r = CDRF_NOTIFYSUBITEMDRAW | CDRF_NOTIFYPOSTPAINT;
    }
    printf("    custom draw %s stage %lx item %s", cp_hname(hdr->hwndFrom), stage, (stage & CDDS_ITEM) ? item : "-");
    /* Version 5's list view leaves an item stage's rectangle as it was
       (a subitem's top and bottom too): garbage, different each run. */
    if (is_lv && !cp_v6 && (stage & CDDS_SUBITEM)) printf(" rc %ld - %ld -", cd->rc.left, cd->rc.right);
    else if (!(is_lv && !cp_v6 && (stage & CDDS_ITEM))) printf(" rc %ld %ld %ld %ld", cd->rc.left, cd->rc.top, cd->rc.right, cd->rc.bottom);
    if (stage & CDDS_ITEM) printf(" state %x lparam %ld", cd->uItemState, (long)cd->lItemlParam);
    if (is_lv) {
        NMLVCUSTOMDRAW *lv = (NMLVCUSTOMDRAW *)hdr;
        if (stage & CDDS_ITEM) printf(" sub %d text %06lx bk %06lx", (stage & CDDS_SUBITEM) ? lv->iSubItem : -1, lv->clrText, lv->clrTextBk);
        if (cp_cd_mode == 2 && (stage & CDDS_ITEMPREPAINT) == CDDS_ITEMPREPAINT && (int)cd->dwItemSpec == cp_cd_item) {
            lv->clrText = RGB(255, 255, 255);
            lv->clrTextBk = CP_CUSTOM;
            r |= CDRF_NEWFONT;
        }
    } else if (is_tv) {
        NMTVCUSTOMDRAW *tv = (NMTVCUSTOMDRAW *)hdr;
        if (stage & CDDS_ITEM) printf(" level %d text %06lx bk %06lx", tv->iLevel, tv->clrText, tv->clrTextBk);
        if (cp_cd_mode == 2 && stage == CDDS_ITEMPREPAINT && cp_cd_handle && cp_cd_handle == (void *)cd->dwItemSpec) {
            tv->clrText = RGB(255, 255, 255);
            tv->clrTextBk = CP_CUSTOM;
            r |= CDRF_NEWFONT;
        }
    } else if (cp_is_class(hdr->hwndFrom, TOOLBARCLASSNAMEA)) {
        NMTBCUSTOMDRAW *tb = (NMTBCUSTOMDRAW *)hdr;
        if (stage & CDDS_ITEM) printf(" text %06lx face %06lx mode %d", tb->clrText, tb->clrBtnFace, tb->nStringBkMode);
    }
    printf(" -> %lx\n", (unsigned long)r);
    return r;
}

static LRESULT cp_notify(NMHDR *hdr) {
    UINT code = hdr->code;
    const char *from = cp_hname(hdr->hwndFrom);
    if (code == NM_CUSTOMDRAW && cp_cd_hook) return cp_cd_hook((NMCUSTOMDRAW *)hdr);
    if (code == NM_CUSTOMDRAW) return (cp_draw_log && !cp_real_paint) ? cp_custom_draw(hdr) : CDRF_DODEFAULT;
    if (code == LVN_GETDISPINFOA || code == LVN_GETDISPINFOW) {
        NMLVDISPINFOA *di = (NMLVDISPINFOA *)hdr;
        LVITEMA *it = &di->item;
        if (!cp_real_paint) {
            printf("    notify %s %s item %d sub %d mask %x max %d", from, cp_code_name(code), it->iItem, it->iSubItem, it->mask,
                   (it->mask & LVIF_TEXT) ? it->cchTextMax : -1);
            if (cp_di_more && (it->mask & LVIF_STATE)) printf(" statemask %x", it->stateMask);
            printf("\n");
        }
        if ((it->mask & LVIF_TEXT) && it->pszText && it->cchTextMax > 0) {
            char text[32];
            sprintf(text, "cb%d.%d", it->iItem, it->iSubItem);
            if (code == LVN_GETDISPINFOW) {
                MultiByteToWideChar(CP_ACP, 0, text, -1, (WCHAR *)it->pszText, it->cchTextMax);
            } else
                lstrcpynA(it->pszText, text, it->cchTextMax);
        }
        if (it->mask & LVIF_IMAGE) it->iImage = (it->iItem + 1) % 3;
        return 0;
    }
    if (code == LVN_ODCACHEHINT) {
        NMLVCACHEHINT *ch = (NMLVCACHEHINT *)hdr;
        if (!cp_real_paint) printf("    notify %s LVN_ODCACHEHINT from %d to %d\n", from, ch->iFrom, ch->iTo);
        return 0;
    }
    if (code == TVN_GETDISPINFOA || code == TVN_GETDISPINFOW) {
        NMTVDISPINFOA *di = (NMTVDISPINFOA *)hdr;
        TVITEMA *it = &di->item;
        if (!cp_real_paint)
            printf("    notify %s %s item %s mask %x\n", from, cp_code_name(code), cp_hname(it->hItem), it->mask);
        if ((it->mask & TVIF_TEXT) && it->pszText && it->cchTextMax > 0) {
            char text[40];
            sprintf(text, "cb-%s", cp_hname(it->hItem));
            if (code == TVN_GETDISPINFOW)
                MultiByteToWideChar(CP_ACP, 0, text, -1, (WCHAR *)it->pszText, it->cchTextMax);
            else
                lstrcpynA(it->pszText, text, it->cchTextMax);
        }
        if (it->mask & TVIF_IMAGE) it->iImage = 2;
        if (it->mask & TVIF_SELECTEDIMAGE) it->iSelectedImage = 0;
        if (it->mask & TVIF_CHILDREN) it->cChildren = 0;
        return 0;
    }
    if (cp_real_paint) return 0;
    printf("    notify %s %s", from, cp_code_name(code));
    if (hdr->idFrom != (UINT_PTR)GetDlgCtrlID(hdr->hwndFrom)) printf(" idFrom %ld", (long)hdr->idFrom);
    if (cp_is_class(hdr->hwndFrom, WC_LISTVIEWA)) {
        if (code == LVN_ITEMCHANGING || code == LVN_ITEMCHANGED || code == LVN_INSERTITEM || code == LVN_DELETEITEM ||
            code == LVN_COLUMNCLICK || code == LVN_BEGINDRAG || code == LVN_BEGINRDRAG || code == LVN_DELETEALLITEMS) {
            NMLISTVIEW *n = (NMLISTVIEW *)hdr;
            printf(" item %d sub %d new %x old %x changed %x pt %ld %ld lparam %ld", n->iItem, n->iSubItem, n->uNewState,
                   n->uOldState, n->uChanged, n->ptAction.x, n->ptAction.y, (long)n->lParam);
        } else if (code == NM_CLICK || code == NM_DBLCLK || code == NM_RCLICK || code == LVN_ITEMACTIVATE) {
            NMITEMACTIVATE *n = (NMITEMACTIVATE *)hdr;
            printf(" item %d sub %d pt %ld %ld keys %x", n->iItem, n->iSubItem, n->ptAction.x, n->ptAction.y, n->uKeyFlags);
        } else if (code == LVN_KEYDOWN) {
            printf(" key %u", ((NMLVKEYDOWN *)hdr)->wVKey);
        } else if (code == LVN_ODSTATECHANGED) {
            NMLVODSTATECHANGE *n = (NMLVODSTATECHANGE *)hdr;
            printf(" from %d to %d new %x old %x", n->iFrom, n->iTo, n->uNewState, n->uOldState);
        } else if (code == LVN_ODFINDITEMA) {
            NMLVFINDITEMA *n = (NMLVFINDITEMA *)hdr;
            printf(" start %d flags %x", n->iStart, n->lvfi.flags);
        }
    } else if (cp_is_class(hdr->hwndFrom, WC_TREEVIEWA)) {
        if (code == TVN_SELCHANGINGA || code == TVN_SELCHANGEDA || code == TVN_ITEMEXPANDINGA || code == TVN_ITEMEXPANDEDA ||
            code == TVN_DELETEITEMA || code == TVN_SELCHANGINGW || code == TVN_SELCHANGEDW || code == TVN_ITEMEXPANDINGW ||
            code == TVN_ITEMEXPANDEDW || code == TVN_DELETEITEMW || code == TVN_BEGINDRAGA || code == TVN_BEGINDRAGW) {
            NMTREEVIEWA *n = (NMTREEVIEWA *)hdr;
            /* TVN_DELETEITEM fills itemOld only (the rest is garbage). */
            if (code == TVN_DELETEITEMA || code == TVN_DELETEITEMW)
                printf(" old %s mask %x lparam %ld", cp_hname(n->itemOld.hItem), n->itemOld.mask, (long)n->itemOld.lParam);
            else {
                printf(" action %x old %s mask %x state %x new %s mask %x state %x lparam %ld", n->action, cp_hname(n->itemOld.hItem),
                       n->itemOld.mask, n->itemOld.state, cp_hname(n->itemNew.hItem), n->itemNew.mask, n->itemNew.state,
                       (long)n->itemNew.lParam);
                if (code == TVN_BEGINDRAGA || code == TVN_BEGINDRAGW) printf(" pt %ld %ld", n->ptDrag.x, n->ptDrag.y);
            }
        } else if (code == TVN_KEYDOWN) {
            printf(" key %u", ((NMTVKEYDOWN *)hdr)->wVKey);
        } else if (code == TVN_ITEMCHANGINGA || code == TVN_ITEMCHANGINGW || code == TVN_ITEMCHANGEDA || code == TVN_ITEMCHANGEDW) {
            /* NMTVITEMCHANGE: uChanged, hItem, uStateNew, uStateOld, lParam */
            struct { NMHDR hdr; UINT changed; HTREEITEM item; UINT state_new, state_old; LPARAM lparam; } *n = (void *)hdr;
            printf(" changed %x item %s new %x old %x lparam %ld", n->changed, cp_hname(n->item), n->state_new, n->state_old, (long)n->lparam);
        }
    } else if (cp_is_class(hdr->hwndFrom, TOOLBARCLASSNAMEA)) {
        if (code == TBN_HOTITEMCHANGE) {
            NMTBHOTITEM *n = (NMTBHOTITEM *)hdr;
            printf(" old %d new %d flags %lx", n->idOld, n->idNew, n->dwFlags);
        } else if (code == TBN_DROPDOWN || code == TBN_BEGINDRAG || code == TBN_ENDDRAG || code == TBN_DELETINGBUTTON) {
            NMTOOLBARA *n = (NMTOOLBARA *)hdr;
            printf(" item %d rc %ld %ld %ld %ld", n->iItem, n->rcButton.left, n->rcButton.top, n->rcButton.right, n->rcButton.bottom);
            if (code == TBN_DELETINGBUTTON)
                printf(" button id %d image %d state %x style %x data %ld text %d", n->tbButton.idCommand, n->tbButton.iBitmap,
                       n->tbButton.fsState, n->tbButton.fsStyle, (long)n->tbButton.dwData, n->cchText);
        } else if (code == NM_CLICK || code == NM_RCLICK || code == NM_DBLCLK || code == NM_LDOWN) {
            NMMOUSE *n = (NMMOUSE *)hdr;
            printf(" spec %ld pt %ld %ld", (long)n->dwItemSpec, n->pt.x, n->pt.y);
        }
    } else if (cp_is_class(hdr->hwndFrom, WC_HEADERA)) {
        NMHEADERA *n = (NMHEADERA *)hdr;
        if (code != NM_RCLICK && code != NM_CLICK && code != NM_RELEASEDCAPTURE) {
            printf(" item %d button %d", n->iItem, n->iButton);
            if (n->pitem) printf(" mask %x cxy %d", n->pitem->mask, (n->pitem->mask & HDI_WIDTH) ? n->pitem->cxy : -1);
        }
    } else if (cp_is_class(hdr->hwndFrom, REBARCLASSNAMEA)) {
        if (code == RBN_CHILDSIZE) {
            NMREBARCHILDSIZE *n = (NMREBARCHILDSIZE *)hdr;
            printf(" band %u id %u child %ld %ld %ld %ld band %ld %ld %ld %ld", n->uBand, n->wID, n->rcChild.left, n->rcChild.top,
                   n->rcChild.right, n->rcChild.bottom, n->rcBand.left, n->rcBand.top, n->rcBand.right, n->rcBand.bottom);
        } else if (code == RBN_AUTOSIZE) {
            NMRBAUTOSIZE *n = (NMRBAUTOSIZE *)hdr;
            printf(" changed %d target %ld %ld %ld %ld actual %ld %ld %ld %ld", n->fChanged, n->rcTarget.left, n->rcTarget.top,
                   n->rcTarget.right, n->rcTarget.bottom, n->rcActual.left, n->rcActual.top, n->rcActual.right, n->rcActual.bottom);
        } else if (code == RBN_DELETINGBAND || code == RBN_DELETEDBAND) {
            NMREBAR *n = (NMREBAR *)hdr;
            printf(" band %u id %u", n->uBand, n->wID);
        }
    } else if (cp_is_class(hdr->hwndFrom, STATUSCLASSNAMEA)) {
        if (code == NM_CLICK || code == NM_RCLICK || code == NM_DBLCLK) {
            NMMOUSE *n = (NMMOUSE *)hdr;
            printf(" part %ld pt %ld %ld data %ld hit %lx", (long)n->dwItemSpec, n->pt.x, n->pt.y, (long)n->dwItemData,
                   (unsigned long)n->dwHitInfo);
        }
    }
    printf("\n");
    if (cp_refuse_code && code == cp_refuse_code) {
        printf("    (refused)\n");
        return TRUE;
    }
    return 0;
}

/* ---- the parent ---- */

static const char *cp_ctlcolor_name(UINT m) {
    switch (m) {
    case WM_CTLCOLOREDIT: return "WM_CTLCOLOREDIT";
    case WM_CTLCOLORSTATIC: return "WM_CTLCOLORSTATIC";
    case WM_CTLCOLORBTN: return "WM_CTLCOLORBTN";
    case WM_CTLCOLORLISTBOX: return "WM_CTLCOLORLISTBOX";
    case WM_CTLCOLORSCROLLBAR: return "WM_CTLCOLORSCROLLBAR";
    default: return 0;
    }
}

static LRESULT CALLBACK cp_parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    switch (m) {
    case WM_NOTIFY:
        return cp_notify((NMHDR *)l);
    case WM_COMMAND:
        if (!cp_real_paint) printf("    command from %s id %u code %u\n", cp_hname((HWND)l), LOWORD(w), HIWORD(w));
        return 0;
    case WM_NOTIFYFORMAT:
        printf("    WM_NOTIFYFORMAT from %s %s\n", cp_hname((HWND)w), l == NF_QUERY ? "NF_QUERY" : "NF_REQUERY");
        break;
    case WM_MEASUREITEM: {
        MEASUREITEMSTRUCT *mi = (MEASUREITEMSTRUCT *)l;
        printf("    WM_MEASUREITEM wParam %u type %u id %u item %d width %u height %u\n", (unsigned)w, mi->CtlType, mi->CtlID,
               (int)mi->itemID, mi->itemWidth, mi->itemHeight);
        mi->itemHeight = 20;
        return TRUE;
    }
    case WM_DRAWITEM: {
        DRAWITEMSTRUCT *d = (DRAWITEMSTRUCT *)l;
        /* A status bar leaves CtlType, itemAction and itemState as they were. */
        if (cp_draw_log && !cp_real_paint) {
            printf("    WM_DRAWITEM wParam %u", (unsigned)w);
            if (!cp_is_class(d->hwndItem, STATUSCLASSNAMEA)) printf(" type %u action %x state %x", d->CtlType, d->itemAction, d->itemState);
            printf(" id %u item %d from %s rc %ld %ld %ld %ld data %lld\n", d->CtlID, (int)d->itemID, cp_hname(d->hwndItem),
                   d->rcItem.left, d->rcItem.top, d->rcItem.right, d->rcItem.bottom, (long long)d->itemData);
        }
        FillRect(d->hDC, &d->rcItem, (HBRUSH)GetStockObject(BLACK_BRUSH));
        return TRUE;
    }
    default:
        if (cp_ctlcolor_name(m)) {
            if (cp_draw_log && !cp_real_paint) printf("    %s from %s\n", cp_ctlcolor_name(m), cp_hname((HWND)l));
        }
        break;
    }
    return DefWindowProcA(h, m, w, l);
}

static LRESULT CALLBACK cp_watch_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    int i;
    LRESULT r;
    WNDPROC old = 0;
    for (i = 0; i < cp_watch_count; i++)
        if (cp_watched[i].h == h) old = cp_watched[i].old;
    if (m == WM_PAINT && w == 0) {
        cp_real_paint++;
        r = CallWindowProcW(old, h, m, w, l);
        cp_real_paint--;
        return r;
    }
    if (m == WM_NCPAINT || (m == WM_ERASEBKGND && !cp_draw_log)) {
        cp_real_paint++;
        r = CallWindowProcW(old, h, m, w, l);
        cp_real_paint--;
        return r;
    }
    return CallWindowProcW(old, h, m, w, l);
}

/* Name a control and know when it is in a real WM_PAINT. */
static void cp_watch(HWND h, const char *name) {
    cp_handle(h, name);
    if (cp_watch_count == 16) return;
    cp_watched[cp_watch_count].h = h;
    cp_watched[cp_watch_count].old = (WNDPROC)GetWindowLongPtrW(h, GWLP_WNDPROC);
    cp_watch_count++;
    SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)cp_watch_proc);
}

/* Handle the queue and every pending paint. */
static void cp_flush(void) {
    MSG msg;
    while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    RedrawWindow(cp_parent, NULL, NULL, RDW_UPDATENOW | RDW_ALLCHILDREN);
}

/* The probe's start: the parent, 600 x 450 at 40, 40, shown. */
static void cp_init(const char *probe) {
    WNDCLASSA wc;
    INITCOMMONCONTROLSEX icc;
    icc.dwSize = sizeof icc;
    icc.dwICC = ICC_WIN95_CLASSES | ICC_COOL_CLASSES | ICC_USEREX_CLASSES | ICC_BAR_CLASSES | ICC_TAB_CLASSES;
    printf("%s sizeof(void*)=%d\n", probe, (int)sizeof(void *));
    printf("InitCommonControlsEx -> %d\n", InitCommonControlsEx(&icc));
    /* The build says which version it asked for (CP_V6: with
       ctl2222v6.rc's manifest); DllGetVersion and LVM_GETVIEW (which
       version 5 does not know, answering 0) what it got. Where the DLL
       is says nothing: Windows 11 keeps both versions in WinSxS. */
#ifdef CP_V6
    cp_v6 = 1;
#endif
    {
        typedef HRESULT(CALLBACK * get_version)(DLLVERSIONINFO *);
        get_version f = (get_version)(void *)GetProcAddress(GetModuleHandleA("comctl32.dll"), "DllGetVersion");
        DLLVERSIONINFO v;
        HWND probe = CreateWindowExA(0, WC_LISTVIEWA, "", WS_POPUP | LVS_REPORT, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
        memset(&v, 0, sizeof v);
        v.cbSize = sizeof v;
        printf("comctl32 asked for version %d", cp_v6 ? 6 : 5);
        if (f) printf(", DllGetVersion -> %ld %lu.%lu", (long)f(&v), v.dwMajorVersion, v.dwMinorVersion);
        else printf(", no DllGetVersion");
        printf(", a report list's LVM_GETVIEW -> %d\n", probe ? (int)SendMessageA(probe, LVM_GETVIEW, 0, 0) : -1);
        if (probe) DestroyWindow(probe);
    }
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = cp_parent_proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.hbrBackground = (HBRUSH)(COLOR_BTNFACE + 1);
    wc.lpszClassName = "ctl2222";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassA(&wc);
    SetCursorPos(0, 0);
    cp_parent = CreateWindowExA(0, "ctl2222", "ctl2222", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 40, 40, 600, 450, NULL, NULL,
                                wc.hInstance, NULL);
    cp_handle(cp_parent, "parent");
    ShowWindow(cp_parent, SW_SHOW);
    SetForegroundWindow(cp_parent);
    cp_flush();
    printf("colours W %06lx T %06lx H %06lx F %06lx S %06lx D %06lx G %06lx L %06lx k %06lx\n", GetSysColor(COLOR_WINDOW),
           GetSysColor(COLOR_WINDOWTEXT), GetSysColor(COLOR_HIGHLIGHT), GetSysColor(COLOR_BTNFACE), GetSysColor(COLOR_BTNSHADOW),
           GetSysColor(COLOR_3DDKSHADOW), GetSysColor(COLOR_GRAYTEXT), GetSysColor(COLOR_3DLIGHT), GetSysColor(COLOR_HOTLIGHT));
}

/* A control of the parent, named and watched. */
static HWND cp_create(const char *name, DWORD ex, const char *cls, const char *text, DWORD style, int x, int y, int w, int h, int id) {
    HWND c;
    printf("  create %s %s style %lx ex %lx\n", name, cls, style, ex);
    c = CreateWindowExA(ex, cls, text, style, x, y, w, h, cp_parent, (HMENU)(INT_PTR)id, GetModuleHandleA(NULL), NULL);
    if (!c) {
        printf("    failed le=%lu\n", GetLastError());
        return 0;
    }
    cp_watch(c, name);
    return c;
}

static void cp_destroy(HWND h) {
    printf("  destroy %s\n", cp_hname(h));
    DestroyWindow(h);
    cp_flush();
}

/* Three images of cx x cy: red, green, blue, without a mask. */
static HIMAGELIST cp_imagelist(int cx, int cy, const char *name) {
    HIMAGELIST il = ImageList_Create(cx, cy, ILC_COLOR24, 3, 1);
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bm = CreateCompatibleBitmap(screen, cx * 3, cy);
    HGDIOBJ old = SelectObject(dc, bm);
    static const COLORREF colours[3] = {RGB(255, 0, 0), RGB(0, 255, 0), RGB(0, 0, 255)};
    int i, added;
    for (i = 0; i < 3; i++) {
        RECT r;
        HBRUSH b = CreateSolidBrush(colours[i]);
        SetRect(&r, i * cx, 0, (i + 1) * cx, cy);
        FillRect(dc, &r, b);
        DeleteObject(b);
    }
    SelectObject(dc, old);
    added = ImageList_Add(il, bm, NULL);
    DeleteObject(bm);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    cp_handle(il, name);
    printf("  image list %s %d x %d: add -> %d count %d\n", name, cx, cy, added, ImageList_GetImageCount(il));
    return il;
}

/* ---- pictures ---- */

#define CP_MAX_AREAS 48
static struct { char name[24]; RECT r; int point; } cp_areas[CP_MAX_AREAS];
static int cp_area_count;

static void cp_area(const char *name, const RECT *r) {
    if (cp_area_count == CP_MAX_AREAS) return;
    lstrcpynA(cp_areas[cp_area_count].name, name, sizeof cp_areas[0].name);
    cp_areas[cp_area_count].r = *r;
    cp_areas[cp_area_count].point = 0;
    cp_area_count++;
}

static void cp_point(const char *name, int x, int y) {
    RECT r;
    SetRect(&r, x, y, x + 1, y + 1);
    cp_area(name, &r);
    cp_areas[cp_area_count - 1].point = 1;
}

/* A point in the middle of a rectangle. */
static void cp_middle(const char *name, const RECT *r) {
    cp_point(name, (r->left + r->right) / 2, (r->top + r->bottom) / 2);
}

static const char cp_letters[] = "UrgbcWTHFSDGLkx";

static int cp_class(COLORREF c) {
    COLORREF fixed[5];
    static const int sys[] = {COLOR_WINDOW, COLOR_WINDOWTEXT, COLOR_HIGHLIGHT, COLOR_BTNFACE, COLOR_BTNSHADOW,
                              COLOR_3DDKSHADOW, COLOR_GRAYTEXT, COLOR_3DLIGHT, COLOR_HOTLIGHT};
    int i;
    fixed[0] = RGB(255, 0, 255);
    fixed[1] = RGB(255, 0, 0);
    fixed[2] = RGB(0, 255, 0);
    fixed[3] = RGB(0, 0, 255);
    fixed[4] = CP_CUSTOM;
    for (i = 0; i < 5; i++)
        if (c == fixed[i]) return i;
    for (i = 0; i < 9; i++)
        if (c == GetSysColor(sys[i])) return 5 + i;
    return 14;
}

/* Paint the control into a DIB and describe it: the whole client area
   and each area and point the probe named since the last picture. */
static void cp_paint(HWND h, const char *tag) {
    RECT cr;
    BITMAPINFO bi;
    DWORD *bits = 0;
    HDC dc;
    HBITMAP bm;
    HGDIOBJ old;
    LRESULT erased, printed;
    int w, hh, i, x, y;
    cp_flush();
    GetClientRect(h, &cr);
    w = cr.right;
    hh = cr.bottom;
    printf("  paint %s %s %d x %d:\n", cp_hname(h), tag, w, hh);
    if (w <= 0 || hh <= 0) {
        cp_area_count = 0;
        return;
    }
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
    cp_draw_log = 1;
    erased = SendMessageA(h, WM_ERASEBKGND, (WPARAM)dc, 0);
    printed = SendMessageA(h, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    cp_draw_log = 0;
    GdiFlush();
    printf("    erase -> %lld print -> %lld\n", (long long)erased, (long long)printed);
    {
        RECT all;
        SetRect(&all, 0, 0, w, hh);
        memmove(&cp_areas[1], &cp_areas[0], sizeof cp_areas[0] * (cp_area_count < CP_MAX_AREAS ? cp_area_count : CP_MAX_AREAS - 1));
        if (cp_area_count < CP_MAX_AREAS) cp_area_count++;
        strcpy(cp_areas[0].name, "client");
        cp_areas[0].r = all;
        cp_areas[0].point = 0;
    }
    for (i = 0; i < cp_area_count; i++) {
        long counts[15];
        RECT r = cp_areas[i].r;
        int k, most = -1;
        char present[16];
        int n = 0;
        memset(counts, 0, sizeof counts);
        if (r.left < 0) r.left = 0;
        if (r.top < 0) r.top = 0;
        if (r.right > w) r.right = w;
        if (r.bottom > hh) r.bottom = hh;
        for (y = r.top; y < r.bottom; y++)
            for (x = r.left; x < r.right; x++) {
                DWORD p = bits[y * w + x];
                counts[cp_class(RGB((p >> 16) & 0xff, (p >> 8) & 0xff, p & 0xff))]++;
            }
        for (k = 0; k < 15; k++) {
            if (counts[k]) present[n++] = cp_letters[k];
            if (counts[k] && (most < 0 || counts[k] > counts[most])) most = k;
        }
        present[n] = 0;
        if (cp_areas[i].point)
            printf("    pt %s %ld %ld: %s\n", cp_areas[i].name, cp_areas[i].r.left, cp_areas[i].r.top, n ? present : "outside");
        else
            printf("    area %s %ld %ld %ld %ld: %s main %c\n", cp_areas[i].name, cp_areas[i].r.left, cp_areas[i].r.top,
                   cp_areas[i].r.right, cp_areas[i].r.bottom, n ? present : "-", most >= 0 ? cp_letters[most] : '-');
    }
    cp_area_count = 0;
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
}

/* A click: the button-up posted first, so that a control's own
   drag-detect loop finds it, then the button-down sent. */
static void cp_click(HWND h, int x, int y, int right) {
    printf("  %s %s click %d %d\n", cp_hname(h), right ? "right" : "left", x, y);
    PostMessageA(h, right ? WM_RBUTTONUP : WM_LBUTTONUP, 0, MAKELPARAM(x, y));
    SendMessageA(h, right ? WM_RBUTTONDOWN : WM_LBUTTONDOWN, right ? MK_RBUTTON : MK_LBUTTON, MAKELPARAM(x, y));
    cp_flush();
}

static void cp_key(HWND h, UINT vk) {
    printf("  %s key %u\n", cp_hname(h), vk);
    SendMessageA(h, WM_KEYDOWN, vk, 1);
    SendMessageA(h, WM_KEYUP, vk, 0xC0000001);
    cp_flush();
}

static void cp_focus(HWND h) {
    printf("  focus %s\n", cp_hname(h));
    SetFocus(h);
    printf("    focus is %s\n", cp_hname(GetFocus()));
    cp_flush();
}

static void cp_done(void) {
    DestroyWindow(cp_parent);
    cp_flush();
    printf("done\n");
}
#endif
