/* HEADERS.EXE (64-bit) and HEADERS32.EXE (32-bit): a header control with
 * a filter row and checkboxes, a drop-down button, an overflow button and
 * the keyboard focus, and a list view whose header has a checkbox that
 * ticks every item, as programs make them (#608, #619).
 *
 * Its window (a popup at (40, 40), 360 x 220) holds a SysHeader32 with
 * HDS_BUTTONS | HDS_FILTERBAR | HDS_CHECKBOXES | HDS_OVERFLOW, laid out
 * with HDM_LAYOUT: "Name" (120 wide, HDF_CHECKBOX | HDF_CHECKED, a string
 * filter "abc"), "Size" (100, a number filter 42), "Date" (90,
 * HDF_SPLITBUTTON, a date filter 2026-12-17) and "More" (80, past the
 * window's right: the overflow button shows); HDM_SETFILTERCHANGETIMEOUT
 * 0 (nothing changes: "keep OLD"), then 300.
 * Under it, at (0, 80), a report-view list view with LVS_EX_CHECKBOXES,
 * one column "File" (150) whose title has a checkbox (HDS_CHECKBOXES set
 * on the list's header, HDF_CHECKBOX on the item), and the items "one"
 * and "two".
 *
 * It writes to its standard output what it is told, a line each:
 * "header H" (the height HDM_LAYOUT gave), "timeout OLD", "stateicon
 * ITEM FMT" (and it ticks or unticks the checkbox with HDM_SETITEM, as a
 * program must), "begin ITEM", "end ITEM", "change ITEM TYPE VALUE" (the
 * filter read back with HDM_GETITEM), "button ITEM L T R B" (answered
 * TRUE: the filter changed), "click ITEM", "listitem ITEM" (an item the
 * list ticked itself, LVN_ITEMCHANGED, when its header's checkbox was
 * clicked: the list keeps HDN_ITEMSTATEICONCLICK, ticks every item and
 * the checkbox, #636; "liststate" if it ever hands the click on),
 * "editfilter R" (HDM_EDITFILTER on the list's
 * header, which has no filter row), "dropdownrect L T R B"
 * (HDM_GETITEMDROPDOWNRECT), "overflowrect R L T R B"
 * (HDM_GETOVERFLOWRECT), "dropdown ITEM" (HDN_DROPDOWN), "overflow ITEM"
 * (HDN_OVERFLOWCLICK: it gives the header the focus, on that item) and
 * "key ITEM VK" (HDN_ITEMKEYDOWN; Escape there closes it). A date filter
 * is written yyyy-mm-dd. At the end: "final FMT TEXT" (the first item's
 * format and filter), "listchecked N" (the list's items ticked) and
 * "listheader FMT" (its header's first item's format).
 *
 * What it writes on Windows is held by unit tests of OTW's header
 * (crates/otw-win32-comctl/src/win32/comctl32.rs):
 * headers_guests_header_tells_its_parent_what_windows_does and
 * headers_guests_list_ticks_every_item_from_its_headers_checkbox. */
#include "win.h"

typedef struct { HWND hwndFrom; UINT_PTR idFrom; UINT code; } NMHDR;
typedef struct {
    UINT mask;
    int cxy;
    char *pszText;
    HANDLE hbm;
    int cchTextMax, fmt;
    LPARAM lParam;
    int iImage, iOrder;
    UINT type;
    void *pvFilter;
    UINT state;
} HDITEMA;
typedef struct { char *pszText; int cchTextMax; } HDTEXTFILTERA;
typedef struct { NMHDR hdr; int iItem, iButton; HDITEMA *pitem; } NMHEADERA;
typedef struct { NMHDR hdr; int iItem; RECT rc; } NMHDFILTERBTNCLICK;
typedef struct { HWND hwnd, hwndInsertAfter; int x, y, cx, cy; UINT flags; } WINDOWPOS;
typedef struct { RECT *prc; WINDOWPOS *pwpos; } HDLAYOUT;
typedef struct { UINT mask; int fmt, cx; char *pszText; int cchTextMax, iSubItem, iImage, iOrder, cxMin, cxDefault, cxIdeal; } LVCOLUMNA;
typedef struct {
    UINT mask;
    int iItem, iSubItem;
    UINT state, stateMask;
    char *pszText;
    int cchTextMax, iImage;
    LPARAM lParam;
    int iIndent, iGroupId;
    UINT cColumns;
    UINT *puColumns;
    int *piColFmt;
    int iGroup;
} LVITEMA;
typedef struct { DWORD dwSize, dwICC; } INITCOMMONCONTROLSEX;
typedef struct { NMHDR hdr; int iItem, iSubItem; UINT uNewState, uOldState, uChanged; POINT ptAction; LPARAM lParam; } NMLISTVIEW;

IMPORT BOOL WINAPI InitCommonControlsEx(const INITCOMMONCONTROLSEX *);
IMPORT LRESULT WINAPI SendMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI SetWindowPos(HWND, HWND, int, int, int, int, UINT);
IMPORT LONG WINAPI GetWindowLongA(HWND, int);
IMPORT LONG WINAPI SetWindowLongA(HWND, int, LONG);
IMPORT BOOL WINAPI DestroyWindow(HWND);
IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT HWND WINAPI SetFocus(HWND);

#define WS_POPUP 0x80000000
#define WS_CHILD 0x40000000
#define WM_CREATE 0x0001
#define WM_NOTIFY 0x004E
#define WM_KEYDOWN 0x0100
#define VK_ESCAPE 0x1B
#define GWL_STYLE (-16)
#define SWP_SHOWWINDOW 0x40
#define COLOR_BTNFACE 15

#define HDS_BUTTONS 0x2
#define HDS_FILTERBAR 0x100
#define HDS_CHECKBOXES 0x400
#define HDS_OVERFLOW 0x1000
#define HDF_SPLITBUTTON 0x1000000
#define HDFT_ISDATE 2
#define HDM_EDITFILTER 0x1217
#define HDM_GETITEMDROPDOWNRECT 0x1219
#define HDM_GETOVERFLOWRECT 0x121A
#define HDM_SETFOCUSEDITEM 0x121C
#define HDN_ITEMKEYDOWN (-317)
#define HDN_DROPDOWN (-318)
#define HDN_OVERFLOWCLICK (-319)
#define HDI_WIDTH 0x1
#define HDI_TEXT 0x2
#define HDI_FORMAT 0x4
#define HDI_FILTER 0x100
#define HDF_RIGHT 0x1
#define HDF_STRING 0x4000
#define HDF_CHECKBOX 0x40
#define HDF_CHECKED 0x80
#define HDFT_ISSTRING 0
#define HDFT_ISNUMBER 1
#define HDFT_HASNOVALUE 0x8000
#define HDM_INSERTITEMA 0x1201
#define HDM_GETITEMA 0x1203
#define HDM_SETITEMA 0x1204
#define HDM_LAYOUT 0x1205
#define HDM_SETFILTERCHANGETIMEOUT 0x1216
#define HDN_ITEMCLICKA (-302)
#define HDN_FILTERCHANGE (-312)
#define HDN_FILTERBTNCLICK (-313)
#define HDN_BEGINFILTEREDIT (-314)
#define HDN_ENDFILTEREDIT (-315)
#define HDN_ITEMSTATEICONCLICK (-316)

#define LVS_REPORT 0x1
#define LVS_EX_CHECKBOXES 0x4
#define LVIF_TEXT 0x1
#define LVIS_STATEIMAGEMASK 0xF000
#define LVM_INSERTITEMA 0x1007
#define LVM_INSERTCOLUMNA 0x101B
#define LVM_GETHEADER 0x101F
#define LVM_SETITEMSTATE 0x102B
#define LVM_GETITEMSTATE 0x102C
#define LVM_SETEXTENDEDLISTVIEWSTYLE 0x1036
#define LVM_GETITEMCOUNT 0x1004
#define LVN_ITEMCHANGED (-101)
#define LVIF_STATE 0x8

void *memset(void *d, int c, UINT_PTR n) {
    BYTE *p = d;
    while (n--) *p++ = (BYTE)c;
    return d;
}
void *memcpy(void *d, const void *s, UINT_PTR n) {
    BYTE *p = d;
    const BYTE *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static HWND window, header, list, list_header;
static char line[256];
static int used;

static void put(const char *text) {
    while (*text && used < (int)sizeof line - 2) line[used++] = *text++;
}

static void put_int(int value) {
    char digits[12];
    int n = 0;
    unsigned magnitude = value < 0 ? 0u - (unsigned)value : (unsigned)value;
    if (value < 0) put("-");
    do {
        digits[n++] = (char)('0' + magnitude % 10);
        magnitude /= 10;
    } while (magnitude);
    while (n) {
        char c[2] = {digits[--n], 0};
        put(c);
    }
}

/* Write the line, a word and numbers: "WORD A B ...". */
static void say(const char *word, int count, int a, int b, int c, int d) {
    int values[4] = {a, b, c, d};
    used = 0;
    put(word);
    for (int i = 0; i < count; i++) {
        put(" ");
        put_int(values[i]);
    }
    line[used++] = '\n';
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), line, (DWORD)used, &written, 0);
}

/* "change ITEM TYPE VALUE": the item's filter as HDM_GETITEM gives it. */
static void say_filter(const char *word, int item, int with_format) {
    char text[64];
    int number = 0;
    WORD date[8] = {0};
    HDTEXTFILTERA filter = {text, sizeof text};
    HDITEMA hdi;
    memset(&hdi, 0, sizeof hdi);
    memset(text, 0, sizeof text);
    hdi.mask = HDI_FILTER | HDI_FORMAT;
    hdi.pvFilter = &filter;
    SendMessageA(header, HDM_GETITEMA, item, (LPARAM)&hdi);
    if ((hdi.type & 0xF) == HDFT_ISNUMBER) {
        hdi.pvFilter = &number;
        SendMessageA(header, HDM_GETITEMA, item, (LPARAM)&hdi);
    }
    if ((hdi.type & 0xF) == HDFT_ISDATE) {
        hdi.pvFilter = date;
        SendMessageA(header, HDM_GETITEMA, item, (LPARAM)&hdi);
    }
    used = 0;
    put(word);
    put(" ");
    put_int(item);
    put(" ");
    put_int(with_format ? hdi.fmt : (int)hdi.type);
    put(" ");
    if ((hdi.type & 0xF) == HDFT_ISNUMBER) put_int(number);
    else if ((hdi.type & 0xF) == HDFT_ISDATE) {
        put_int(date[0]);
        put(date[1] < 10 ? "-0" : "-");
        put_int(date[1]);
        put(date[3] < 10 ? "-0" : "-");
        put_int(date[3]);
        put(" ");
        put_int(date[2]); /* the day of the week */
    } else put(text);
    line[used++] = '\n';
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), line, (DWORD)used, &written, 0);
}

static void insert_item(int index, char *title, int width, int fmt, UINT type, void *filter) {
    HDITEMA hdi;
    memset(&hdi, 0, sizeof hdi);
    hdi.mask = HDI_TEXT | HDI_WIDTH | HDI_FORMAT | HDI_FILTER;
    hdi.pszText = title;
    hdi.cxy = width;
    hdi.fmt = fmt;
    hdi.type = type;
    hdi.pvFilter = filter;
    SendMessageA(header, HDM_INSERTITEMA, index, (LPARAM)&hdi);
}

/* Tick or untick a header item's checkbox. */
static void set_checked(HWND hdr, int item, int checked) {
    HDITEMA hdi;
    memset(&hdi, 0, sizeof hdi);
    hdi.mask = HDI_FORMAT;
    SendMessageA(hdr, HDM_GETITEMA, item, (LPARAM)&hdi);
    hdi.fmt = checked ? hdi.fmt | HDF_CHECKED : hdi.fmt & ~HDF_CHECKED;
    SendMessageA(hdr, HDM_SETITEMA, item, (LPARAM)&hdi);
}

static void create(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, 0x1 | 0x4000}; /* ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES */
    InitCommonControlsEx(&icc);
    header = CreateWindowExA(0, "SysHeader32", "", WS_CHILD | HDS_BUTTONS | HDS_FILTERBAR | HDS_CHECKBOXES | HDS_OVERFLOW, 0, 0, 0, 0, window, (HMENU)1, GetModuleHandleA(0), 0);
    RECT rc = {0, 0, 360, 220};
    WINDOWPOS wp;
    HDLAYOUT layout = {&rc, &wp};
    memset(&wp, 0, sizeof wp);
    SendMessageA(header, HDM_LAYOUT, 0, (LPARAM)&layout);
    SetWindowPos(header, wp.hwndInsertAfter, wp.x, wp.y, wp.cx, wp.cy, wp.flags | SWP_SHOWWINDOW);
    say("header", 1, wp.cy, 0, 0, 0);
    static char abc[] = "abc";
    static HDTEXTFILTERA name_filter = {abc, 64};
    static int size_filter = 42;
    insert_item(0, "Name", 120, HDF_STRING | HDF_CHECKBOX | HDF_CHECKED, HDFT_ISSTRING, &name_filter);
    insert_item(1, "Size", 100, HDF_STRING | HDF_RIGHT, HDFT_ISNUMBER, &size_filter);
    static WORD date_filter[8] = {2026, 12, 4, 17, 0, 0, 0, 0};
    insert_item(2, "Date", 90, HDF_STRING | HDF_SPLITBUTTON, HDFT_ISDATE, date_filter);
    insert_item(3, "More", 80, HDF_STRING, HDFT_ISSTRING | HDFT_HASNOVALUE, 0);
    /* 0 changes nothing (Windows, Wine's tests): the old one both times. */
    say("keep", 1, (int)SendMessageA(header, HDM_SETFILTERCHANGETIMEOUT, 0, 0), 0, 0, 0);
    say("timeout", 1, (int)SendMessageA(header, HDM_SETFILTERCHANGETIMEOUT, 0, 300), 0, 0, 0);
    RECT r;
    memset(&r, 0, sizeof r);
    int got = (int)SendMessageA(header, HDM_GETITEMDROPDOWNRECT, 2, (LPARAM)&r);
    if (got) say("dropdownrect", 4, r.left, r.top, r.right, r.bottom);
    memset(&r, 0, sizeof r);
    got = (int)SendMessageA(header, HDM_GETOVERFLOWRECT, 0, (LPARAM)&r);
    say("overflowrect", 4, got, r.left, r.top, r.right);

    list = CreateWindowExA(0, "SysListView32", "", WS_CHILD | WS_VISIBLE | LVS_REPORT, 0, 80, 300, 100, window, (HMENU)2, GetModuleHandleA(0), 0);
    SendMessageA(list, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
    LVCOLUMNA column;
    memset(&column, 0, sizeof column);
    column.mask = 0x1 | 0x2 | 0x4; /* LVCF_FMT | LVCF_WIDTH | LVCF_TEXT */
    column.cx = 150;
    column.pszText = "File";
    SendMessageA(list, LVM_INSERTCOLUMNA, 0, (LPARAM)&column);
    static char *names[] = {"one", "two"};
    for (int i = 0; i < 2; i++) {
        LVITEMA item;
        memset(&item, 0, sizeof item);
        item.mask = LVIF_TEXT;
        item.iItem = i;
        item.pszText = names[i];
        SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&item);
    }
    /* The list's header: a checkbox on its first title. */
    list_header = (HWND)SendMessageA(list, LVM_GETHEADER, 0, 0);
    SetWindowLongA(list_header, GWL_STYLE, GetWindowLongA(list_header, GWL_STYLE) | HDS_CHECKBOXES);
    HDITEMA hdi;
    memset(&hdi, 0, sizeof hdi);
    hdi.mask = HDI_FORMAT;
    SendMessageA(list_header, HDM_GETITEMA, 0, (LPARAM)&hdi);
    hdi.fmt |= HDF_CHECKBOX;
    SendMessageA(list_header, HDM_SETITEMA, 0, (LPARAM)&hdi);
    /* HDM_EDITFILTER without a filter row: TRUE on Windows (Wine's
     * tests); the edit it opens goes when the focus does. */
    say("editfilter", 1, (int)SendMessageA(list_header, HDM_EDITFILTER, 0, 0), 0, 0, 0);
    SetFocus(window);
}

static LRESULT notified(NMHDR *nm) {
    NMHEADERA *nh = (NMHEADERA *)nm;
    /* The list keeps its header's checkbox click (Windows' does) and
     * ticks its items itself: each one's LVN_ITEMCHANGED. */
    if (nm->hwndFrom == list_header && (int)nm->code == HDN_ITEMSTATEICONCLICK) {
        int fmt = nh->pitem ? nh->pitem->fmt : 0;
        say("liststate", 2, nh->iItem, fmt, 0, 0);
        return 0;
    }
    if (nm->hwndFrom == list && (int)nm->code == LVN_ITEMCHANGED) {
        NMLISTVIEW *lv = (NMLISTVIEW *)nm;
        if ((lv->uChanged & LVIF_STATE) && (lv->uNewState & LVIS_STATEIMAGEMASK) == 0x2000 && (lv->uOldState & LVIS_STATEIMAGEMASK) != 0x2000)
            say("listitem", 1, lv->iItem, 0, 0, 0);
        return 0;
    }
    if (nm->hwndFrom != header) return 0;
    switch ((int)nm->code) {
    case HDN_ITEMSTATEICONCLICK: {
        int fmt = nh->pitem ? nh->pitem->fmt : 0;
        say("stateicon", 2, nh->iItem, fmt, 0, 0);
        set_checked(header, nh->iItem, !(fmt & HDF_CHECKED));
        return 0;
    }
    case HDN_BEGINFILTEREDIT:
        say("begin", 1, nh->iItem, 0, 0, 0);
        return 0;
    case HDN_ENDFILTEREDIT:
        say("end", 1, nh->iItem, 0, 0, 0);
        return 0;
    case HDN_FILTERCHANGE:
        if (nh->iItem < 0) say("change", 1, -1, 0, 0, 0);
        else say_filter("change", nh->iItem, 0);
        return 0;
    case HDN_FILTERBTNCLICK: {
        NMHDFILTERBTNCLICK *click = (NMHDFILTERBTNCLICK *)nm;
        used = 0;
        say("button", 4, click->iItem, click->rc.left, click->rc.top, click->rc.right);
        return 1;
    }
    case HDN_ITEMCLICKA:
        say("click", 1, nh->iItem, 0, 0, 0);
        return 0;
    case HDN_DROPDOWN:
        say("dropdown", 1, nh->iItem, 0, 0, 0);
        return 0;
    case HDN_OVERFLOWCLICK:
        /* The item that does not fit gets the keyboard focus. */
        say("overflow", 1, nh->iItem, 0, 0, 0);
        SendMessageA(header, HDM_SETFOCUSEDITEM, 0, nh->iItem);
        SetFocus(header);
        return 0;
    case HDN_ITEMKEYDOWN:
        say("key", 2, nh->iItem, nh->iButton, 0, 0);
        if (nh->iButton == VK_ESCAPE) DestroyWindow(window);
        return 0;
    }
    return 0;
}

static LRESULT WINAPI proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    switch (msg) {
    case WM_CREATE:
        window = hwnd;
        create();
        return 0;
    case WM_NOTIFY:
        return notified((NMHDR *)lparam);
    case WM_KEYDOWN:
        if (wparam == VK_ESCAPE) DestroyWindow(hwnd);
        return 0;
    case WM_DESTROY: {
        say_filter("final", 0, 1);
        int count = (int)SendMessageA(list, LVM_GETITEMCOUNT, 0, 0), checked = 0;
        for (int i = 0; i < count; i++)
            checked += (SendMessageA(list, LVM_GETITEMSTATE, i, LVIS_STATEIMAGEMASK) >> 12) == 2;
        say("listchecked", 1, checked, 0, 0, 0);
        HDITEMA hdi;
        memset(&hdi, 0, sizeof hdi);
        hdi.mask = HDI_FORMAT;
        SendMessageA(list_header, HDM_GETITEMA, 0, (LPARAM)&hdi);
        say("listheader", 1, hdi.fmt, 0, 0, 0);
        PostQuitMessage(0);
        return 0;
    }
    }
    return DefWindowProcA(hwnd, msg, wparam, lparam);
}

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.hbrBackground = (HBRUSH)(UINT_PTR)(COLOR_BTNFACE + 1);
    wc.lpszClassName = "OtwHeaders";
    RegisterClassA(&wc);
    CreateWindowExA(0, "OtwHeaders", "HDRTEST", WS_POPUP | WS_VISIBLE, 40, 40, 360, 220, 0, 0, wc.hInstance, 0);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess(0);
}
