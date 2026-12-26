/* lv2377.c: a list view's search by the characters typed (WM_CHAR)
   (#2377) (ctl2222.h).

   A list of 45 items, 320 x 200:

     0 apple    1 Apricot   2 banana        3 berry   4 blue   5 cherry
     6 avocado  7 b         8 Banana split  9 bbq     10 date
     11 a text the parent keeps ("cb11.0")  12 new york  13 new jersey
     14 to 43 "item14" to "item43"          44 zebra

   Every part makes the list anew (so nothing typed before is left),
   gives it the keyboard focus, focuses and selects one item (or none)
   and posts the characters one by one, each handled before the next;
   after each: what the parent was told and asked, then the focused
   item, the selected ones, the selection mark and the top index.

   - timing: after how long a character starts the search anew: "b"
     (banana), a wait, "a": banana still when "ba" was searched, avocado
     when "a" was; the wait halved in until 25 ms apart; with the
     characters posted and sent, and with another double-click time;
     whether the time runs from the last character;
   - kept: which item characters find in a report that keeps its items;
   - search: what the parent's answer to LVN_INCREMENTALSEARCH does;
   - virtual: a list of LVS_OWNERDATA (LVN_ODFINDITEM, answered by the
     probe);
   - views: the other views (where the item found is then);
   - between: what a key, a click, a state set, the focus or a scroll
     between two characters does to the search.

   Built twice (lv2377.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

#ifndef LVN_INCREMENTALSEARCHA
#define LVN_INCREMENTALSEARCHA (LVN_FIRST - 62)
#define LVN_INCREMENTALSEARCHW (LVN_FIRST - 63)
#endif

#define COUNT 45
#define NO_ANSWER 12345

static HWND list;
static int next_id = 900;
static WNDPROC old_parent;
static int search_answer = NO_ANSWER; /* LVN_INCREMENTALSEARCH's lvfi.lParam */
static int find_answers[16], find_count, find_next; /* LVN_ODFINDITEM's */
static int quiet;

static const char *texts[14] = {"apple", "Apricot", "banana", "berry", "blue", "cherry", "avocado", "b", "Banana split", "bbq", "date", NULL, "new york", "new jersey"};

static void text_of(const NMLVFINDITEMA *n, int wide, char *out, int size) {
    out[0] = 0;
    if (!(n->lvfi.flags & (LVFI_STRING | LVFI_PARTIAL)) || !n->lvfi.psz) return;
    if (wide) WideCharToMultiByte(CP_ACP, 0, (const WCHAR *)n->lvfi.psz, -1, out, size, NULL, NULL);
    else lstrcpynA(out, n->lvfi.psz, size);
}

static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NOTIFY) {
        NMHDR *hdr = (NMHDR *)l;
        UINT code = hdr->code;
        char text[64];
        if (code == (UINT)LVN_INCREMENTALSEARCHA || code == (UINT)LVN_INCREMENTALSEARCHW) {
            NMLVFINDITEMA *n = (NMLVFINDITEMA *)hdr;
            text_of(n, code == (UINT)LVN_INCREMENTALSEARCHW, text, sizeof text);
            if (!quiet)
                printf("    notify %s LVN_INCREMENTALSEARCH%c start %d flags %x text \"%s\" lparam %ld", cp_hname(hdr->hwndFrom),
                       code == (UINT)LVN_INCREMENTALSEARCHW ? 'W' : 'A', n->iStart, n->lvfi.flags, text, (long)n->lvfi.lParam);
            if (search_answer != NO_ANSWER) {
                n->lvfi.lParam = search_answer;
                if (!quiet) printf(" answered %d", search_answer);
            }
            if (!quiet) printf("\n");
            return 0;
        }
        if (code == LVN_ODFINDITEMA || code == LVN_ODFINDITEMW) {
            NMLVFINDITEMA *n = (NMLVFINDITEMA *)hdr;
            int answer = find_next < find_count ? find_answers[find_next++] : -1;
            text_of(n, code == LVN_ODFINDITEMW, text, sizeof text);
            if (!quiet)
                printf("    notify %s LVN_ODFINDITEM%c start %d flags %x text \"%s\" answered %d\n", cp_hname(hdr->hwndFrom),
                       code == LVN_ODFINDITEMW ? 'W' : 'A', n->iStart, n->lvfi.flags, text, answer);
            return answer;
        }
    }
    return CallWindowProcA(old_parent, h, m, w, l);
}

static void end_list(void) {
    DestroyWindow(list);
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

/* The list made, with the keyboard focus, item `start` focused and
   selected (-1: none); nothing of it printed. */
static void fresh(const char *name, DWORD style, int owner, int start) {
    int i;
    LVCOLUMNA c;
    cp_real_paint++;
    list = CreateWindowExA(WS_EX_CLIENTEDGE, WC_LISTVIEWA, "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | LVS_SHOWSELALWAYS | style | (owner ? LVS_OWNERDATA : 0), 10,
                           10, 320, 200, cp_parent, (HMENU)(INT_PTR)next_id++, GetModuleHandleA(NULL), NULL);
    cp_watch(list, name);
    memset(&c, 0, sizeof c);
    c.mask = LVCF_TEXT | LVCF_WIDTH;
    c.cx = 200;
    c.pszText = "Name";
    SendMessageA(list, LVM_INSERTCOLUMNA, 0, (LPARAM)&c);
    if (owner) SendMessageA(list, LVM_SETITEMCOUNT, COUNT, 0);
    for (i = 0; i < COUNT && !owner; i++) {
        LVITEMA it;
        char text[16];
        memset(&it, 0, sizeof it);
        it.mask = LVIF_TEXT;
        it.iItem = i;
        if (i < 14) it.pszText = texts[i] ? (LPSTR)texts[i] : LPSTR_TEXTCALLBACKA;
        else if (i == COUNT - 1) it.pszText = "zebra";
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

static void report(void) {
    char selected[128];
    int i = -1, n = 0, at = 0;
    selected[0] = 0;
    while ((i = (int)SendMessageA(list, LVM_GETNEXTITEM, (WPARAM)i, LVNI_SELECTED)) >= 0 && n++ < 12) at += sprintf(selected + at, " %d", i);
    printf("    -> focus %d selected%s mark %d top %d", focused(), n ? selected : " -", (int)SendMessageA(list, LVM_GETSELECTIONMARK, 0, 0),
           (int)SendMessageA(list, LVM_GETTOPINDEX, 0, 0));
    /* (Where the focused item is, in the other views.) */
    if ((GetWindowLongA(list, GWL_STYLE) & LVS_TYPEMASK) != LVS_REPORT && focused() >= 0) {
        RECT r;
        r.left = LVIR_BOUNDS;
        cp_real_paint++;
        SendMessageA(list, LVM_GETITEMRECT, focused(), (LPARAM)&r);
        cp_real_paint--;
        printf(" at %ld %ld %ld %ld", r.left, r.top, r.right, r.bottom);
    }
    printf("\n");
}

/* A character typed: posted and handled. */
static void typed(int c) {
    if (c >= 32 && c < 127) printf("  char '%c'\n", c);
    else printf("  char %d\n", c);
    PostMessageA(list, WM_CHAR, c, 1);
    cp_flush();
    report();
}

static void keys(const char *chars) {
    for (; *chars; chars++) typed((unsigned char)*chars);
}

/* A part: the list, the item focused, the characters. */
static void part(const char *name, DWORD style, int owner, int start, const char *chars) {
    printf("  create %s from %d\n", name, start);
    fresh(name, style, owner, start);
    keys(chars);
}

static void done(void) {
    cp_real_paint++;
    SetFocus(cp_parent);
    cp_flush();
    end_list();
    cp_real_paint--;
    search_answer = NO_ANSWER;
    find_count = find_next = 0;
}

static void whole(const char *name, DWORD style, int owner, int start, const char *chars) {
    part(name, style, owner, start, chars);
    done();
}

/* ---- timing ---- */

/* "b", a wait, "a": the item focused then (2 banana: "ba"; 6 avocado:
   "a" anew). */
static int after(int ms, int posted) {
    int at;
    quiet = 1;
    fresh("timing", LVS_REPORT, 0, 0);
    cp_real_paint++;
    if (posted) {
        PostMessageA(list, WM_CHAR, 'b', 1);
        cp_flush();
        Sleep(ms);
        PostMessageA(list, WM_CHAR, 'a', 1);
        cp_flush();
    } else {
        SendMessageA(list, WM_CHAR, 'b', 1);
        Sleep(ms);
        SendMessageA(list, WM_CHAR, 'a', 1);
    }
    at = focused();
    cp_real_paint--;
    done();
    quiet = 0;
    return at;
}

static int threshold(const char *what, int posted) {
    int lo = 0, hi = 6400, at;
    printf("  %s\n", what);
    at = after(hi, posted);
    printf("    a wait of %d: focus %d\n", hi, at);
    if (at != 6) return 0;
    at = after(0, posted);
    printf("    a wait of 0: focus %d\n", at);
    if (at != 2) return 0;
    while (hi - lo > 25) {
        int mid = (lo + hi) / 2;
        at = after(mid, posted);
        printf("    a wait of %d: focus %d\n", mid, at);
        if (at == 6) hi = mid;
        else lo = mid;
    }
    printf("    -> searched on after %d, anew after %d\n", lo, hi);
    return hi;
}

static void timing(void) {
    UINT click = GetDoubleClickTime();
    int kb_delay = -1, limit, at;
    DWORD kb_speed = 0;
    cp_section("timing");
    SystemParametersInfoA(SPI_GETKEYBOARDDELAY, 0, &kb_delay, 0);
    SystemParametersInfoA(SPI_GETKEYBOARDSPEED, 0, &kb_speed, 0);
    printf("  GetDoubleClickTime %u, keyboard delay %d speed %lu\n", click, kb_delay, kb_speed);
    limit = threshold("posted", 1);
    threshold("sent", 0);
    SetDoubleClickTime(200);
    printf("  GetDoubleClickTime %u\n", GetDoubleClickTime());
    threshold("posted, a double-click time of 200", 1);
    SetDoubleClickTime(click);
    /* "b", "a" and "n", each after seven tenths of the time: banana
       (2) when the time runs from the last character, new york (12)
       when from the first. */
    if (limit) {
        quiet = 1;
        fresh("timing", LVS_REPORT, 0, 0);
        cp_real_paint++;
        PostMessageA(list, WM_CHAR, 'b', 1);
        cp_flush();
        Sleep(limit * 7 / 10);
        PostMessageA(list, WM_CHAR, 'a', 1);
        cp_flush();
        Sleep(limit * 7 / 10);
        PostMessageA(list, WM_CHAR, 'n', 1);
        cp_flush();
        at = focused();
        cp_real_paint--;
        done();
        quiet = 0;
        printf("  b, a and n %d apart: focus %d\n", limit * 7 / 10, at);
    }
}

/* ---- a list that keeps its items ---- */

static void shift(int down) {
    BYTE state[256];
    GetKeyboardState(state);
    state[VK_SHIFT] = down ? 0x80 : 0;
    SetKeyboardState(state);
}

static void kept(void) {
    cp_section("kept");
    whole("none", LVS_REPORT, 0, -1, "b");
    whole("cycle", LVS_REPORT, 0, 0, "bbbbbbb");
    whole("prefix", LVS_REPORT, 0, 2, "berxr");
    whole("capitals", LVS_REPORT, 0, 0, "AAAA");
    whole("second", LVS_REPORT, 0, 3, "bl");
    whole("parents", LVS_REPORT, 0, 5, "cc");
    whole("same", LVS_REPORT, 0, 10, "dd");
    whole("blank", LVS_REPORT, 0, 0, "new j");
    whole("nothing", LVS_REPORT, 0, 0, "qb");
    whole("back", LVS_REPORT, 0, 0, "bl\be");
    whole("wrap", LVS_REPORT, 0, 44, "a");
    whole("far", LVS_REPORT, 0, 0, "z");
    whole("earlier", LVS_REPORT, 0, 4, "ba");
    whole("twice-then", LVS_REPORT, 0, 0, "bbe");
    whole("other-then", LVS_REPORT, 0, 0, "abb");
    whole("items", LVS_REPORT, 0, 13, "iii");
    whole("control", LVS_REPORT, 0, 0, "b\x1b" "e\tr\rb");
    /* Three selected. */
    part("many", LVS_REPORT, 0, 0, "");
    cp_real_paint++;
    set_state(1, LVIS_SELECTED, LVIS_SELECTED);
    set_state(2, LVIS_SELECTED, LVIS_SELECTED);
    cp_flush();
    cp_real_paint--;
    keys("cb");
    done();
    whole("single", LVS_REPORT | LVS_SINGLESEL, 0, 0, "bb");
    /* An arrow key between two characters. */
    part("arrow", LVS_REPORT, 0, 0, "b");
    cp_key(list, VK_DOWN);
    report();
    keys("l");
    done();
    /* Shift held. */
    part("shift", LVS_REPORT, 0, 0, "");
    shift(1);
    keys("BB");
    shift(0);
    done();
    /* Without the keyboard focus. */
    part("unfocused", LVS_REPORT, 0, 0, "");
    cp_real_paint++;
    SetFocus(cp_parent);
    cp_flush();
    cp_real_paint--;
    keys("b");
    done();
}

/* ---- LVN_INCREMENTALSEARCH's answer ---- */

static void search(void) {
    static const int answers[5] = {5, -1, -2, 99, 0};
    int i;
    cp_section("search");
    for (i = 0; i < 5; i++) {
        char name[24];
        sprintf(name, "answer%d", answers[i]);
        search_answer = answers[i];
        whole(name, LVS_REPORT, 0, 2, "bl");
    }
}

/* ---- a list of LVS_OWNERDATA ---- */

static void answers(int a, int b, int c, int d) {
    find_answers[0] = a;
    find_answers[1] = b;
    find_answers[2] = c;
    find_answers[3] = d;
    find_count = 4;
    find_next = 0;
}

static void virtual_lists(void) {
    cp_section("virtual");
    answers(5, 7, 9, 5);
    whole("same", LVS_REPORT, 1, 0, "cccd");
    answers(5, 5, -1, 8);
    whole("word", LVS_REPORT, 1, 2, "cbxa");
    answers(-1, 3, 0, 0);
    whole("none", LVS_REPORT, 1, -1, "qc");
    answers(44, 0, 100, -5);
    whole("ends", LVS_REPORT, 1, 44, "zabc");
    answers(20, 3, 0, 0);
    whole("icons", LVS_ICON, 1, 4, "cc");
    search_answer = 6;
    answers(20, 3, 0, 0);
    whole("answer6", LVS_REPORT, 1, 2, "cd");
}

/* ---- the other views ---- */

static void views(void) {
    cp_section("views");
    whole("icon", LVS_ICON, 0, 0, "bbbbbb");
    whole("icon-far", LVS_ICON, 0, 0, "za");
    whole("small", LVS_SMALLICON, 0, 0, "bb");
    whole("small-far", LVS_SMALLICON, 0, 0, "za");
    whole("list", LVS_LIST, 0, 0, "bb");
    whole("list-far", LVS_LIST, 0, 0, "za");
}

/* ---- what else happens between two characters ---- */

/* "b" from apple (banana), `what`, "l": blue (4) when "bl" is searched,
   nothing found when "l" is. */
static void between(const char *name, int what) {
    part(name, LVS_REPORT, 0, 0, "b");
    switch (what) {
    case 0: /* a key that types: its WM_KEYDOWN and WM_KEYUP */
        cp_key(list, 'L');
        break;
    case 1:
        cp_key(list, VK_SHIFT);
        break;
    case 2:
        cp_key(list, VK_HOME);
        break;
    case 3:
        cp_key(list, VK_UP);
        break;
    case 4:
        cp_key(list, VK_SPACE);
        break;
    case 5:
        cp_key(list, VK_F5);
        break;
    case 6: { /* a click on banana's label */
        RECT r;
        r.left = LVIR_LABEL;
        SendMessageA(list, LVM_GETITEMRECT, 2, (LPARAM)&r);
        cp_click(list, r.left + 6, (r.top + r.bottom) / 2, 0);
        break;
    }
    case 7:
        printf("  LVM_SETITEMSTATE 3 focused and selected\n");
        set_state(-1, 0, LVIS_SELECTED);
        set_state(3, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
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
        printf("  LVM_ENSUREVISIBLE 30\n");
        SendMessageA(list, LVM_ENSUREVISIBLE, 30, FALSE);
        cp_flush();
        break;
    }
    report();
    keys("l");
    done();
}

static void betweens(void) {
    static const char *names[10] = {"letter", "shift", "home", "up", "space", "f5", "click", "state", "focus", "scroll"};
    int i;
    cp_section("between");
    for (i = 0; i < 10; i++) between(names[i], i);
}

int main(void) {
    cp_init("lv2377");
    old_parent = (WNDPROC)SetWindowLongPtrA(cp_parent, GWLP_WNDPROC, (LONG_PTR)parent_proc);
    timing();
    kept();
    search();
    virtual_lists();
    views();
    betweens();
    cp_done();
    return 0;
}
