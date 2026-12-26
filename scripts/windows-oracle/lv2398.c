/* lv2398.c: four things a list view does that lv2377.c and lv2378.c
   left open (ctl2222.h).

   The list of lv2377.c: 45 items (apple, Apricot, banana, berry, blue,
   cherry, avocado, b, Banana split, bbq, date, a text the parent keeps
   "cb11.0", new york, new jersey, item14 to item43, zebra), with
   LVS_SHOWSELALWAYS and a column of 200, 320 x 200 unless said.

   - click (#2398): a left click on the label of the focused item, the
     only one selected, of a list with the keyboard focus: with the
     button-up posted and the button-down sent (ctl2222.h's cp_click),
     with both posted, and as real input (SendInput); the pointer over
     the item or away; the item selected by LVM_SETITEMSTATE, by a real
     click or by a typed character; with and without LVS_SHOWSELALWAYS.
     Each message of the mouse and each timer the list gets is printed
     ("msg"), and what comes in the double-click time after ("later").
   - hint (#2394): LVN_ODCACHEHINT of a report of LVS_OWNERDATA at
     several top indexes, reached by LVM_SCROLL, LVM_ENSUREVISIBLE,
     WM_VSCROLL and End: before a deselection of all, in a paint, in a
     second paint and for a key; with 45, 13 and 100 items, without a
     header and with a larger font.
   - icon (#2395): where the icon, small icon and list views bring an
     item into view for a typed character, LVM_ENSUREVISIBLE and End
     (LVIR_BOUNDS and LVM_GETORIGIN), in two heights and with images,
     and LVN_BEGINSCROLL's and LVN_ENDSCROLL's dx and dy.
   - drop (#2396): a report's drop target (LVIS_DROPHILITED) kept by the
     list and by the parent under a callback mask: what the list asks
     (LVN_GETDISPINFO's iSubItem, mask and stateMask) in a paint and
     which columns of pixels of the row have the highlight colour, with
     and without a subitem text, with the parent answering the state of
     every subitem or of subitem 0 alone.

   Built twice (lv2398.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

#ifndef LVN_INCREMENTALSEARCHA
#define LVN_INCREMENTALSEARCHA (LVN_FIRST - 62)
#define LVN_INCREMENTALSEARCHW (LVN_FIRST - 63)
#endif
#define CODE_BEGINSCROLL (LVN_FIRST - 80)
#define CODE_ENDSCROLL (LVN_FIRST - 81)

#define COUNT 45
#define CALLBACK_BITS 0xF0C

static HWND list;
static int next_id = 900;
static WNDPROC old_parent, old_list;
static int quiet_asks;     /* LVN_GETDISPINFO answered, not printed */
static int hints_only;     /* of the list's notifications, LVN_ODCACHEHINT alone printed */
static UINT state_for[16]; /* the parent's state of item i (drop) */
static int answer_subs;    /* the parent answers the state of every subitem */
static int log_messages;   /* the list's mouse messages and timers printed */

static const char *texts[14] = {"apple", "Apricot", "banana", "berry", "blue", "cherry", "avocado", "b", "Banana split", "bbq", "date", NULL, "new york", "new jersey"};

static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NOTIFY) {
        NMHDR *hdr = (NMHDR *)l;
        UINT code = hdr->code;
        if (code == (UINT)LVN_INCREMENTALSEARCHA || code == (UINT)LVN_INCREMENTALSEARCHW) {
            if (!cp_real_paint && !hints_only) printf("    notify %s LVN_INCREMENTALSEARCH\n", cp_hname(hdr->hwndFrom));
            return 0;
        }
        if (code == (UINT)CODE_BEGINSCROLL || code == (UINT)CODE_ENDSCROLL) {
            /* NMLVSCROLL: hdr, dx, dy */
            struct { NMHDR hdr; int dx, dy; } *n = (void *)hdr;
            if (!cp_real_paint && !hints_only)
                printf("    notify %s %s dx %d dy %d\n", cp_hname(hdr->hwndFrom), code == (UINT)CODE_BEGINSCROLL ? "LVN_BEGINSCROLL" : "LVN_ENDSCROLL", n->dx, n->dy);
            return 0;
        }
        if (code == LVN_GETDISPINFOA || code == LVN_GETDISPINFOW) {
            LVITEMA *it = &((NMLVDISPINFOA *)hdr)->item;
            LRESULT r;
            int hide = quiet_asks || hints_only;
            if (hide) cp_real_paint++;
            r = CallWindowProcA(old_parent, h, m, w, l);
            if (hide) cp_real_paint--;
            if ((it->mask & LVIF_STATE) && (answer_subs || it->iSubItem == 0)) it->state = state_for[it->iItem & 15];
            if (it->mask & LVIF_IMAGE) it->iImage = 0;
            return r;
        }
        if (hints_only && code != LVN_ODCACHEHINT) {
            LRESULT r;
            cp_real_paint++;
            r = CallWindowProcA(old_parent, h, m, w, l);
            cp_real_paint--;
            return r;
        }
    }
    return CallWindowProcA(old_parent, h, m, w, l);
}

/* The list's own messages of the mouse and its timers, as they reach
   it. */
static LRESULT CALLBACK list_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (log_messages) {
        const char *name = m == WM_LBUTTONDOWN ? "WM_LBUTTONDOWN" : m == WM_LBUTTONUP ? "WM_LBUTTONUP" : m == WM_LBUTTONDBLCLK ? "WM_LBUTTONDBLCLK"
                         : m == WM_MOUSEMOVE ? "WM_MOUSEMOVE" : m == WM_TIMER ? "WM_TIMER" : m == WM_CAPTURECHANGED ? "WM_CAPTURECHANGED"
                         : m == 0x02A1 ? "WM_MOUSEHOVER" : m == 0x02A3 ? "WM_MOUSELEAVE" : NULL;
        if (name) {
            DWORD pos = GetMessagePos();
            POINT cursor;
            GetCursorPos(&cursor);
            ScreenToClient(h, &cursor);
            if (m == WM_TIMER) printf("    msg %s %d\n", name, (int)w);
            else if (m == WM_CAPTURECHANGED || m == 0x02A3) printf("    msg %s\n", name);
            else {
                POINT at;
                at.x = (short)LOWORD(pos);
                at.y = (short)HIWORD(pos);
                ScreenToClient(h, &at);
                printf("    msg %s w %x at %d %d message pos %ld %ld cursor %ld %ld lbutton %d async %d\n", name, (unsigned)w, (int)(short)LOWORD(l), (int)(short)HIWORD(l),
                       at.x, at.y, cursor.x, cursor.y, GetKeyState(VK_LBUTTON) < 0, GetAsyncKeyState(VK_LBUTTON) < 0);
            }
        }
    }
    return CallWindowProcA(old_list, h, m, w, l);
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

/* The list made (lv2377.c's), with the keyboard focus, item `start`
   focused and selected (-1: none); nothing of it printed. `count`
   items; `owner`: of LVS_OWNERDATA. */
static void fresh(const char *name, DWORD style, int owner, int start, int count, int height) {
    int i;
    LVCOLUMNA c;
    cp_real_paint++;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | style | (owner ? LVS_OWNERDATA : 0), 10, 10, 320, height,
                           cp_parent, (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    cp_watch(list, name);
    old_list = (WNDPROC)SetWindowLongPtrA(list, GWLP_WNDPROC, (LONG_PTR)list_proc);
    memset(&c, 0, sizeof c);
    c.mask = LVCF_TEXT | LVCF_WIDTH;
    c.cx = 200;
    c.pszText = "Name";
    SendMessageA(list, LVM_INSERTCOLUMNA, 0, (LPARAM)&c);
    if (owner) SendMessageA(list, LVM_SETITEMCOUNT, count, 0);
    for (i = 0; i < count && !owner; i++) {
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
    if (start >= 0) set_state(start, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    cp_flush();
    cp_real_paint--;
}

static int focused(void) {
    return (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED);
}

/* The focused item, the selected ones, the selection mark, the top
   index; `place`: the focused item's bounds and the origin too. */
static void report(int place) {
    char selected[128];
    int i = -1, n = 0, at = 0;
    selected[0] = 0;
    while ((i = (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)i, LVNI_SELECTED)) >= 0 && n++ < 12) at += sprintf(selected + at, " %d", i);
    printf("    -> focus %d selected%s mark %d top %d", focused(), n ? selected : " -", (int)SendMessageA(list, LVM_GETSELECTIONMARK, 0, 0),
           (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
    if (place && focused() >= 0) {
        RECT r;
        POINT origin;
        int got;
        r.left = LVIR_BOUNDS;
        cp_real_paint++;
        SendMessageA(list, LVM_GETITEMRECT, focused(), (LPARAM)&r);
        origin.x = origin.y = 0;
        got = (int)SendMessageA(list, LVM_GETORIGIN, 0, (LPARAM)&origin);
        cp_real_paint--;
        printf(" at %ld %ld %ld %ld", r.left, r.top, r.right, r.bottom);
        if (got) printf(" origin %ld %ld", origin.x, origin.y);
    }
    printf("\n");
}

/* The queue handled for `ms`. */
static void spin(int ms) {
    DWORD start = GetTickCount();
    while ((int)(GetTickCount() - start) < ms) {
        cp_flush();
        Sleep(5);
    }
    cp_flush();
}

/* A character typed: posted and handled. */
static void typed(int c, int place) {
    if (c >= 32 && c < 127) printf("  char '%c'\n", c);
    else printf("  char %d\n", c);
    PostMessageA(list, WM_CHAR, c, 1);
    cp_flush();
    report(place);
}

/* ---- click ---- */

#define SENT 0
#define POSTED 1
#define REAL 2
#define BY_STATE 0
#define BY_CLICK 1
#define BY_CHAR 2
#define BY_MANY 3

static void pointer(int x, int y, int over) {
    POINT p;
    p.x = x;
    p.y = y;
    ClientToScreen(list, &p);
    if (over) SetCursorPos(p.x, p.y);
    else SetCursorPos(5, 5);
    cp_real_paint++;
    spin(40);
    cp_real_paint--;
}

static void real_click(void) {
    INPUT in[2];
    memset(in, 0, sizeof in);
    in[0].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].type = INPUT_MOUSE;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(2, in, sizeof in[0]);
}

/* A click on banana's label of the list `name`: `how` it comes, the
   pointer `over` the place or away, the item selected `by`. */
static void click(const char *name, DWORD style, int how, int over, int by) {
    static const char *hows[3] = {"sent", "posted", "real"};
    RECT r;
    int x, y;
    printf("  create %s from %d\n", name, by == BY_STATE || by == BY_MANY ? 2 : by == BY_CHAR ? 0 : -1);
    fresh(name, LVS_REPORT | style, 0, by == BY_STATE || by == BY_MANY ? 2 : by == BY_CHAR ? 0 : -1, COUNT, 200);
    r.left = LVIR_LABEL;
    SendMessageA(list, LVM_GETITEMRECT, 2, (LPARAM)&r);
    x = r.left + 6;
    y = (r.top + r.bottom) / 2;
    if (by == BY_MANY) {
        cp_real_paint++;
        set_state(1, LVIS_SELECTED, LVIS_SELECTED);
        set_state(3, LVIS_SELECTED, LVIS_SELECTED);
        cp_flush();
        cp_real_paint--;
    }
    if (by == BY_CHAR) typed('b', 0);
    if (by == BY_CLICK) {
        printf("  click real pointer over at %d %d\n", x, y);
        pointer(x, y, 1);
        real_click();
        spin((int)GetDoubleClickTime() + 150);
        report(0);
    }
    printf("  click %s pointer %s at %d %d\n", hows[how], over ? "over" : "away", x, y);
    pointer(x, y, over);
    log_messages = 1;
    if (how == SENT) {
        PostMessageA(list, WM_LBUTTONUP, 0, MAKELPARAM(x, y));
        SendMessageA(list, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
    } else if (how == POSTED) {
        PostMessageA(list, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
        PostMessageA(list, WM_LBUTTONUP, 0, MAKELPARAM(x, y));
    } else
        real_click();
    cp_flush();
    spin(60);
    report(0);
    printf("  later\n");
    spin((int)GetDoubleClickTime() + 150);
    log_messages = 0;
    report(0);
    SetCursorPos(5, 5);
    typed('l', 0);
    end_list();
}

static void clicks(void) {
    cp_section("click");
    printf("  GetDoubleClickTime %u, foreground %d, drag %d %d\n", GetDoubleClickTime(), GetForegroundWindow() == cp_parent, GetSystemMetrics(SM_CXDRAG),
           GetSystemMetrics(SM_CYDRAG));
    click("sent-away", LVS_SHOWSELALWAYS, SENT, 0, BY_STATE);
    click("sent-over", LVS_SHOWSELALWAYS, SENT, 1, BY_STATE);
    click("posted-away", LVS_SHOWSELALWAYS, POSTED, 0, BY_STATE);
    click("posted-over", LVS_SHOWSELALWAYS, POSTED, 1, BY_STATE);
    click("real", LVS_SHOWSELALWAYS, REAL, 1, BY_STATE);
    click("real-plain", 0, REAL, 1, BY_STATE);
    click("sent-plain", 0, SENT, 0, BY_STATE);
    click("real-clicked", LVS_SHOWSELALWAYS, REAL, 1, BY_CLICK);
    click("sent-clicked", LVS_SHOWSELALWAYS, SENT, 0, BY_CLICK);
    click("real-typed", LVS_SHOWSELALWAYS, REAL, 1, BY_CHAR);
    click("sent-typed", LVS_SHOWSELALWAYS, SENT, 0, BY_CHAR);
    click("real-many", LVS_SHOWSELALWAYS, REAL, 1, BY_MANY);
    click("sent-many", LVS_SHOWSELALWAYS, SENT, 0, BY_MANY);
    click("posted-many", LVS_SHOWSELALWAYS, POSTED, 1, BY_MANY);
    click("real-edit", LVS_SHOWSELALWAYS | LVS_EDITLABELS, REAL, 1, BY_STATE);
    click("sent-edit", LVS_SHOWSELALWAYS | LVS_EDITLABELS, SENT, 0, BY_STATE);
}

/* ---- after: what comes between the click and its timer ---- */

static void sent_click(int item) {
    RECT r;
    int x, y;
    r.left = LVIR_LABEL;
    SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&r);
    x = r.left + 6;
    y = (r.top + r.bottom) / 2;
    printf("  click sent item %d at %d %d\n", item, x, y);
    PostMessageA(list, WM_LBUTTONUP, 0, MAKELPARAM(x, y));
    SendMessageA(list, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
    cp_flush();
}

/* A click on banana's label (focused, the only one selected), `what`
   at once, then the double-click time waited out. */
static void after(const char *name, int what) {
    DWORD start;
    printf("  create %s from 2\n", name);
    fresh(name, LVS_REPORT | LVS_SHOWSELALWAYS, 0, 2, COUNT, 200);
    SetCursorPos(5, 5);
    log_messages = 1;
    sent_click(2);
    start = GetTickCount();
    switch (what) {
    case 0:
        break;
    case 1:
        typed('x', 0);
        break;
    case 2:
        typed('c', 0);
        break;
    case 3:
        cp_key(list, VK_DOWN);
        break;
    case 4:
        cp_key(list, VK_SHIFT);
        break;
    case 5:
        sent_click(4);
        break;
    case 6: {
        RECT r;
        r.left = LVIR_LABEL;
        SendMessageA(list, LVM_GETITEMRECT, 2, (LPARAM)&r);
        printf("  double click sent item 2\n");
        PostMessageA(list, WM_LBUTTONUP, 0, MAKELPARAM(r.left + 6, (r.top + r.bottom) / 2));
        SendMessageA(list, WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(r.left + 6, (r.top + r.bottom) / 2));
        cp_flush();
        break;
    }
    case 7:
        printf("  the focus away\n");
        SetFocus(cp_parent);
        cp_flush();
        break;
    case 8:
        printf("  the focus away and back\n");
        SetFocus(cp_parent);
        cp_flush();
        SetFocus(list);
        cp_flush();
        break;
    case 9:
        printf("  LVM_SETITEMSTATE 5 focused and selected\n");
        set_state(-1, 0, LVIS_SELECTED);
        set_state(5, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
        cp_flush();
        break;
    case 10:
        printf("  LVM_SETITEMSTATE 2 not selected\n");
        set_state(2, 0, LVIS_SELECTED);
        cp_flush();
        break;
    case 11:
        printf("  LVM_SETITEMSTATE 5 selected too\n");
        set_state(5, LVIS_SELECTED, LVIS_SELECTED);
        cp_flush();
        break;
    case 12:
        printf("  LVM_ENSUREVISIBLE 30\n");
        SendMessageA(list, LVM_ENSUREVISIBLE, 30, FALSE);
        cp_flush();
        break;
    case 13:
        printf("  LVM_DELETEITEM 2\n");
        SendMessageA(list, LVM_DELETEITEM, 2, 0);
        cp_flush();
        break;
    case 14:
        printf("  LVM_DELETEITEM 0\n");
        SendMessageA(list, LVM_DELETEITEM, 0, 0);
        cp_flush();
        break;
    case 15:
        printf("  WM_VSCROLL SB_LINEDOWN\n");
        SendMessageA(list, WM_VSCROLL, SB_LINEDOWN, 0);
        cp_flush();
        break;
    case 16:
        printf("  WM_LBUTTONUP off the item\n");
        SendMessageA(list, WM_LBUTTONUP, 0, MAKELPARAM(250, 150));
        cp_flush();
        break;
    case 17:
        printf("  a right click sent on item 2\n");
        PostMessageA(list, WM_RBUTTONUP, 0, MAKELPARAM(30, 59));
        SendMessageA(list, WM_RBUTTONDOWN, MK_RBUTTON, MAKELPARAM(30, 59));
        cp_flush();
        break;
    }
    report(0);
    printf("  later\n");
    /* (When the first notification after the click's comes is in the
       timer's line: the time since the click, to 50 ms.) */
    {
        DWORD wait = GetDoubleClickTime() + 250;
        int told = 0;
        while (GetTickCount() - start < wait) {
            MSG msg;
            while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
                if (msg.message == WM_TIMER && msg.hwnd == list && !told) {
                    told = 1;
                    printf("    timer %d after about %lu ms\n", (int)msg.wParam, (unsigned long)((GetTickCount() - start + 25) / 50 * 50));
                }
                TranslateMessage(&msg);
                DispatchMessageA(&msg);
            }
            Sleep(5);
        }
    }
    log_messages = 0;
    report(0);
    end_list();
}

static void afters(void) {
    static const char *names[18] = {"nothing", "char-none",  "char-found", "key-down", "key-shift", "click-other", "double", "focus-away", "focus-back",
                                    "state-other", "state-off", "state-more", "scroll", "delete", "delete-other", "bar", "up-off", "right"};
    UINT click = GetDoubleClickTime();
    int i;
    cp_section("after");
    for (i = 0; i < 18; i++) after(names[i], i);
    SetDoubleClickTime(200);
    printf("  GetDoubleClickTime %u\n", GetDoubleClickTime());
    after("quick", 0);
    SetDoubleClickTime(click);
}

/* ---- hint ---- */

#define BY_SCROLL 0
#define BY_ENSURE 1
#define BY_LINES 2
#define BY_END 3
#define BY_BOTTOM 4
#define BY_BACK 5

static HFONT big_font;

/* The list painted into a memory DC (WM_PRINTCLIENT), what it tells
   printed. */
static void paint_now(void) {
    RECT cr;
    HDC screen = GetDC(NULL), dc = CreateCompatibleDC(screen);
    HBITMAP bm;
    HGDIOBJ old;
    GetClientRect(list, &cr);
    bm = CreateCompatibleBitmap(screen, cr.right, cr.bottom);
    old = SelectObject(dc, bm);
    SendMessageA(list, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
}

/* A report of LVS_OWNERDATA of `count` items scrolled `by` a way to
   about row `n`, then its hints. */
static void hint(const char *name, DWORD style, int count, int font, int by, int n) {
    static const char *ways[6] = {"LVM_SCROLL", "LVM_ENSUREVISIBLE", "SB_LINEDOWN", "End", "SB_BOTTOM", "SB_BOTTOM and SB_LINEUP"};
    RECT r;
    int i, row, top, page;
    printf("  create %s count %d\n", name, count);
    fresh(name, LVS_REPORT | LVS_SHOWSELALWAYS | style, 1, -1, count, 200);
    hints_only = 1;
    cp_real_paint++;
    if (font == 1) {
        SendMessageA(list, WM_SETFONT, (WPARAM)big_font, TRUE);
        cp_flush();
    }
    /* (Rows higher than the header: small images of 16 x 40, and of 16 x
       70.) */
    if (font >= 2) {
        SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)cp_imagelist(16, font == 2 ? 40 : 70, "small"));
        cp_flush();
    }
    r.left = LVIR_BOUNDS;
    SendMessageA(list, LVM_GETITEMRECT, 0, (LPARAM)&r);
    row = r.bottom - r.top;
    switch (by) {
    case BY_SCROLL:
        SendMessageA(list, LVM_SCROLL, 0, n * row);
        break;
    case BY_ENSURE:
        SendMessageA(list, LVM_ENSUREVISIBLE, n, FALSE);
        break;
    case BY_LINES:
        for (i = 0; i < n; i++) SendMessageA(list, WM_VSCROLL, SB_LINEDOWN, 0);
        break;
    case BY_END:
        SendMessageA(list, WM_KEYDOWN, VK_END, 1);
        SendMessageA(list, WM_KEYUP, VK_END, 0xC0000001);
        break;
    case BY_BOTTOM:
        SendMessageA(list, WM_VSCROLL, SB_BOTTOM, 0);
        break;
    case BY_BACK:
        SendMessageA(list, WM_VSCROLL, SB_BOTTOM, 0);
        cp_flush();
        for (i = 0; i < n; i++) SendMessageA(list, WM_VSCROLL, SB_LINEUP, 0);
        break;
    }
    cp_flush();
    top = (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0);
    page = (int)SendMessageA(list, LVM_GETCOUNTPERPAGE, 0, 0);
    r.left = LVIR_BOUNDS;
    SendMessageA(list, LVM_GETITEMRECT, top, (LPARAM)&r);
    /* (A selection to lose, and the focus two rows under the top.) */
    set_state(top, LVIS_SELECTED, LVIS_SELECTED);
    if (top + 2 < count) set_state(top + 2, LVIS_FOCUSED, LVIS_FOCUSED);
    cp_flush();
    cp_real_paint--;
    printf("  %s %d -> top %d page %d row %d top row at %ld\n", ways[by], n, top, page, row, r.top);
    printf("  paint\n");
    paint_now();
    printf("  paint again\n");
    paint_now();
    printf("  deselect\n");
    set_state(-1, 0, LVIS_SELECTED);
    cp_flush();
    printf("  key 40\n");
    SendMessageA(list, WM_KEYDOWN, VK_DOWN, 1);
    SendMessageA(list, WM_KEYUP, VK_DOWN, 0xC0000001);
    cp_flush();
    printf("    -> top %d focus %d\n", (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0), focused());
    printf("  paint after\n");
    paint_now();
    hints_only = 0;
    end_list();
}

static void hints(void) {
    static const int rows[8] = {0, 1, 2, 3, 5, 20, 33, 40};
    static const int items[6] = {11, 12, 13, 15, 30, 44};
    int i;
    char name[24];
    cp_section("hint");
    big_font = CreateFontA(-24, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, "Tahoma");
    for (i = 0; i < 8; i++) {
        sprintf(name, "scroll%d", rows[i]);
        hint(name, 0, COUNT, 0, BY_SCROLL, rows[i]);
    }
    for (i = 0; i < 6; i++) {
        sprintf(name, "ensure%d", items[i]);
        hint(name, 0, COUNT, 0, BY_ENSURE, items[i]);
    }
    for (i = 1; i <= 3; i++) {
        sprintf(name, "lines%d", i);
        hint(name, 0, COUNT, 0, BY_LINES, i);
    }
    hint("end", 0, COUNT, 0, BY_END, 0);
    hint("bottom", 0, COUNT, 0, BY_BOTTOM, 0);
    for (i = 1; i <= 3; i++) {
        sprintf(name, "back%d", i);
        hint(name, 0, COUNT, 0, BY_BACK, i);
    }
    /* Other counts. */
    hint("few0", 0, 13, 0, BY_SCROLL, 0);
    hint("few-bottom", 0, 13, 0, BY_BOTTOM, 0);
    hint("fits", 0, 5, 0, BY_SCROLL, 0);
    hint("hundred50", 0, 100, 0, BY_SCROLL, 50);
    hint("hundred-bottom", 0, 100, 0, BY_BOTTOM, 0);
    /* Without a header. */
    for (i = 0; i < 4; i++) {
        sprintf(name, "bare%d", rows[i]);
        hint(name, LVS_NOCOLUMNHEADER, COUNT, 0, BY_SCROLL, rows[i]);
    }
    hint("bare-bottom", LVS_NOCOLUMNHEADER, COUNT, 0, BY_BOTTOM, 0);
    /* A larger font. */
    for (i = 0; i < 5; i++) {
        sprintf(name, "big%d", rows[i]);
        hint(name, 0, COUNT, 1, BY_SCROLL, rows[i]);
    }
    hint("big-bottom", 0, COUNT, 1, BY_BOTTOM, 0);
    /* Rows higher than the header. */
    for (i = 0; i < 5; i++) {
        sprintf(name, "high%d", rows[i]);
        hint(name, 0, COUNT, 2, BY_SCROLL, rows[i]);
    }
    hint("high-bottom", 0, COUNT, 2, BY_BOTTOM, 0);
    for (i = 0; i < 4; i++) {
        sprintf(name, "higher%d", rows[i]);
        hint(name, 0, COUNT, 3, BY_SCROLL, rows[i]);
    }
    hint("higher-bottom", 0, COUNT, 3, BY_BOTTOM, 0);
    DeleteObject(big_font);
}

/* ---- icon ---- */

/* A view of the list, `height` high: where the items typed for, shown
   by LVM_ENSUREVISIBLE and gone to by End and Home are then. */
static void icon_view(const char *name, DWORD view, int height, int images) {
    char part[32];
    int how;
    for (how = 0; how < 5; how++) {
        static const char *hows[5] = {"typed", "ensure", "keys", "back", "part"};
        sprintf(part, "%s-%s", name, hows[how]);
        printf("  create %s from 0 height %d\n", part, height);
        fresh(part, view | LVS_SHOWSELALWAYS, 0, 0, COUNT, height);
        if (images) {
            cp_real_paint++;
            SendMessageA(list, LVM_SETIMAGELIST, LVSIL_NORMAL, (LPARAM)cp_imagelist(32, 32, "large"));
            SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)cp_imagelist(16, 16, "small"));
            cp_flush();
            cp_real_paint--;
        }
        report(1);
        switch (how) {
        case 0:
            typed('z', 1);
            typed(27, 1);
            typed('d', 1);
            typed(27, 1);
            typed('i', 1);
            typed(27, 1);
            typed('a', 1);
            typed(27, 1);
            typed('n', 1);
            break;
        case 1: {
            static const int items[5] = {44, 10, 30, 0, 12};
            int i;
            for (i = 0; i < 5; i++) {
                printf("  LVM_ENSUREVISIBLE %d\n", items[i]);
                SendMessageA(list, LVM_ENSUREVISIBLE, items[i], FALSE);
                cp_flush();
                cp_real_paint++;
                set_state(items[i], LVIS_FOCUSED, LVIS_FOCUSED);
                cp_real_paint--;
                report(1);
            }
            break;
        }
        case 2:
            cp_key(list, VK_END);
            report(1);
            cp_key(list, VK_HOME);
            report(1);
            cp_key(list, VK_NEXT);
            report(1);
            break;
        case 3:
            /* From the last item back to one a little above the view. */
            typed('z', 1);
            typed(27, 1);
            typed('i', 1);
            typed('t', 1);
            typed('e', 1);
            typed('m', 1);
            typed('2', 1);
            break;
        case 4:
            /* To items the view shows a part of, or the row under. */
            typed('d', 1);
            typed(27, 1);
            typed('c', 1);
            typed(27, 1);
            typed('i', 1);
            typed('t', 1);
            typed('e', 1);
            typed('m', 1);
            typed('3', 1);
            typed(27, 1);
            typed('b', 1);
            break;
        }
        end_list();
    }
}

static void icons(void) {
    cp_section("icon");
    icon_view("icon", LVS_ICON, 200, 0);
    icon_view("icon-tall", LVS_ICON, 215, 0);
    icon_view("icon-images", LVS_ICON, 200, 1);
    icon_view("small", LVS_SMALLICON, 200, 0);
    icon_view("small-tall", LVS_SMALLICON, 215, 0);
    icon_view("list", LVS_LIST, 200, 0);
}

/* ---- drop ---- */

#define ITEMS 13
static const UINT item_states[ITEMS] = {
    0, 0x100, 0x200, LVIS_CUT, LVIS_DROPHILITED, LVIS_CUT | 0x100, 0x300, LVIS_SELECTED | 0x100, LVIS_SELECTED | LVIS_CUT,
    LVIS_SELECTED | LVIS_DROPHILITED, LVIS_CUT, 0x100, LVIS_DROPHILITED | LVIS_CUT | 0x200};

static DWORD *shot_bits;
static int shot_w, shot_h;

/* The columns of pixels of a row that have the highlight colour. */
static void spans(int item) {
    COLORREF c = GetSysColor(COLOR_HIGHLIGHT);
    DWORD want = ((DWORD)GetRValue(c) << 16) | ((DWORD)GetGValue(c) << 8) | GetBValue(c);
    RECT r;
    int x, y, start = -1;
    long total = 0;
    r.left = LVIR_BOUNDS;
    SendMessageA(list, LVM_GETITEMRECT, item, (LPARAM)&r);
    printf("    highlight row%d %ld %ld %ld %ld:", item, r.left, r.top, r.right, r.bottom);
    if (r.right > shot_w) r.right = shot_w;
    if (r.bottom > shot_h) r.bottom = shot_h;
    for (x = r.left; x <= r.right; x++) {
        int any = 0;
        for (y = r.top; x < r.right && y < r.bottom; y++)
            if ((shot_bits[y * shot_w + x] & 0xFFFFFF) == want) {
                any = 1;
                total++;
            }
        if (any && start < 0) start = x;
        if (!any && start >= 0) {
            printf(" %d-%d", start, x);
            start = -1;
        }
    }
    printf(" pixels %ld\n", total);
}

static void picture(const char *tag) {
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
    /* (What the list asks in the paint is printed, with the stateMask.) */
    cp_di_more = 1;
    SendMessageA(list, WM_ERASEBKGND, (WPARAM)dc, 0);
    SendMessageA(list, WM_PRINTCLIENT, (WPARAM)dc, PRF_CLIENT);
    cp_di_more = 0;
    GdiFlush();
    cp_real_paint++;
    for (i = 0; i < ITEMS; i++)
        if (i == 0 || i == 3 || (item_states[i] & LVIS_DROPHILITED)) spans(i);
    cp_real_paint--;
    SelectObject(dc, old);
    DeleteObject(bm);
    DeleteDC(dc);
    shot_bits = 0;
}

#define OWNER 1
#define MASKED 2
#define SUBTEXT 4
#define SUB0 8

/* lv2378.c's report of thirteen items "Item N" (columns of 150 and 80,
   420 x 330). */
static void drop(const char *name, DWORD ex, int how) {
    int i, owner = how & OWNER;
    LVCOLUMNA c;
    printf("  create %s\n", name);
    cp_real_paint++;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_REPORT | (owner ? LVS_OWNERDATA : 0), 10, 10, 420, 330,
                           cp_parent, (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    cp_watch(list, name);
    old_list = (WNDPROC)SetWindowLongPtrA(list, GWLP_WNDPROC, (LONG_PTR)list_proc);
    memset(&c, 0, sizeof c);
    c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
    c.cx = 150;
    c.pszText = "Name";
    SendMessageA(list, LVM_INSERTCOLUMNA, 0, (LPARAM)&c);
    c.cx = 80;
    c.pszText = "More";
    c.iSubItem = 1;
    SendMessageA(list, LVM_INSERTCOLUMNA, 1, (LPARAM)&c);
    SendMessageA(list, LVM_SETIMAGELIST, LVSIL_SMALL, (LPARAM)cp_imagelist(16, 16, "small"));
    if (ex) SendMessageA(list, LVM_SETEXTENDEDLISTVIEWSTYLE, ex, ex);
    if (owner) SendMessageA(list, LVM_SETITEMCOUNT, ITEMS, 0);
    if (how & MASKED) SendMessageA(list, LVM_SETCALLBACKMASK, CALLBACK_BITS, 0);
    memset(state_for, 0, sizeof state_for);
    answer_subs = !(how & SUB0);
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
            SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&it);
            if (how & SUBTEXT) {
                memset(&it, 0, sizeof it);
                sprintf(text, "sub%d", i);
                it.iSubItem = 1;
                it.pszText = text;
                SendMessageA(list, LVM_SETITEMTEXTA, i, (LPARAM)&it);
            }
        }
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
    cp_flush();
    cp_real_paint--;
    picture("without the focus");
    cp_real_paint++;
    SetFocus(list);
    cp_flush();
    cp_real_paint--;
    picture("with the focus");
    memset(state_for, 0, sizeof state_for);
    answer_subs = 0;
    end_list();
}

static void drops(void) {
    cp_section("drop");
    drop("kept", 0, 0);
    drop("kept-text", 0, SUBTEXT);
    drop("callback", 0, MASKED);
    drop("callback-text", 0, MASKED | SUBTEXT);
    drop("callback-sub0", 0, MASKED | SUB0);
    drop("callback-sub0-text", 0, MASKED | SUBTEXT | SUB0);
    drop("virtual", 0, OWNER | MASKED);
    drop("virtual-sub0", 0, OWNER | MASKED | SUB0);
    drop("fullrow-callback-text", LVS_EX_FULLROWSELECT, MASKED | SUBTEXT);
    drop("fullrow-callback-sub0-text", LVS_EX_FULLROWSELECT, MASKED | SUBTEXT | SUB0);
}

int main(void) {
    cp_init("lv2398");
    old_parent = (WNDPROC)SetWindowLongPtrA(cp_parent, GWLP_WNDPROC, (LONG_PTR)parent_proc);
    clicks();
    afters();
    hints();
    icons();
    drops();
    cp_done();
    return 0;
}
