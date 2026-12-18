/* LVSORT.EXE (64-bit) and LVSORT32.EXE (32-bit): list views that sort
 * their items, as programs make them (#712).
 *
 * Its window (a popup "LVSORT" at (40, 40), 400 x 300) holds:
 * - at (0, 0), 400 x 150, a report-view list of files, "Name" (150 wide)
 *   and "Size" (100, right-aligned), each item's lParam its file's index;
 *   "alpha.exe" selected and focused. A click on a column title
 *   (LVN_COLUMNCLICK) sorts by it, ascending first and then the other way
 *   on each click: "Name" with LVM_SORTITEMS (the callback gets the
 *   lParams; lstrcmpiA of the names), "Size" with LVM_SORTITEMSEX (it gets
 *   the indexes and reads the sizes back with LVM_GETITEMTEXT from the
 *   list, whose handle is lParamSort, as Microsoft's example does). It
 *   marks the column with HDF_SORTUP or HDF_SORTDOWN (HDM_SETITEM) and
 *   clears the other's, and writes "sorted COL DIR RESULT: NAMES" and
 *   "selected NAME".
 * - at (0, 160), 195 x 130, an LVS_LIST | LVS_SORTASCENDING list and at
 *   (205, 160) an LVS_LIST | LVS_SORTDESCENDING one, given "pear",
 *   "Apple", "banana", "apple", "0", "cherry" in that order: "asc INDEXES:
 *   NAMES" (where each went, then the order) and "desc ...". A label the
 *   parent gives (LPSTR_TEXTCALLBACK) is refused: "callback R". The
 *   ascending one's "banana" renamed "zucchini" (LVM_SETITEMTEXT):
 *   "relabel NAMES".
 * - a hidden list of 20 items sorted by callbacks that do not order:
 *   one answering 1 always ("always R N SUM": the result, the count and
 *   the lParams' sum, which stays 190), one answering by a running
 *   counter ("random R N SUM"), one sorting the list again from inside
 *   ("nested R INNER N") and one deleting an item meanwhile ("deleting R
 *   N").
 * - a hidden unsorted list given "a" at 0, then "neg" at -1 (refused, -1,
 *   as on Windows), "far" at 100 (last), a subitem (iSubItem 1: -1) and
 *   "mid" at 1, and the ascending list "kiwi" at -1 (placed by its
 *   label): "insert R R R R R: NAMES" and "sortedinsert R: NAMES" (#725).
 * Escape (on the list or its header) closes it: "final NAMES".
 *
 * What it writes on Windows is held by unit tests of OTW's list view
 * (crates/otw-win32-comctl/src/win32/comctl32.rs):
 * lvsorts_lists_sort_and_survive_their_callbacks_as_on_windows and
 * lvsorts_files_sort_by_the_column_clicked_as_on_windows. */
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
typedef struct { NMHDR hdr; WORD wVKey; UINT flags; } NMLVKEYDOWN;
typedef struct { NMHDR hdr; int iItem, iButton; HDITEMA *pitem; } NMHEADERA;
typedef int(WINAPI *PFNLVCOMPARE)(LPARAM, LPARAM, LPARAM);

IMPORT BOOL WINAPI InitCommonControlsEx(const INITCOMMONCONTROLSEX *);
IMPORT LRESULT WINAPI SendMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI DestroyWindow(HWND);
IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT HWND WINAPI SetFocus(HWND);
IMPORT int WINAPI lstrcmpiA(LPCSTR, LPCSTR);

#define WS_POPUP 0x80000000
#define WS_CHILD 0x40000000
#define WM_CREATE 0x0001
#define WM_NOTIFY 0x004E
#define WM_KEYDOWN 0x0100
#define VK_ESCAPE 0x1B
#define COLOR_BTNFACE 15

#define HDI_FORMAT 0x4
#define HDF_SORTDOWN 0x200
#define HDF_SORTUP 0x400
#define HDM_GETITEMA 0x1203
#define HDM_SETITEMA 0x1204

#define LVS_REPORT 0x1
#define LVS_LIST 0x3
#define LVS_SHOWSELALWAYS 0x8
#define LVS_SORTASCENDING 0x10
#define LVS_SORTDESCENDING 0x20
#define LVIF_TEXT 0x1
#define LVIF_PARAM 0x4
#define LVIF_STATE 0x8
#define LVIS_FOCUSED 0x1
#define LVIS_SELECTED 0x2
#define LVNI_SELECTED 0x2
#define LVCFMT_RIGHT 0x1
#define LVM_GETITEMCOUNT 0x1004
#define LVM_GETITEMA 0x1005
#define LVM_INSERTITEMA 0x1007
#define LVM_DELETEITEM 0x1008
#define LVM_GETNEXTITEM 0x100C
#define LVM_INSERTCOLUMNA 0x101B
#define LVM_GETHEADER 0x101F
#define LVM_SETITEMSTATE 0x102B
#define LVM_GETITEMTEXTA 0x102D
#define LVM_SETITEMTEXTA 0x102E
#define LVM_SORTITEMS 0x1030
#define LVM_SORTITEMSEX 0x1051
#define LVN_COLUMNCLICK (-108)
#define LVN_KEYDOWN (-155)
#define LPSTR_TEXTCALLBACKA ((char *)(LONG_PTR)-1)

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

static HWND window, files, ascending, descending, chaos;
static char line[512];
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

static void flush(void) {
    line[used++] = '\n';
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), line, (DWORD)used, &written, 0);
    used = 0;
}

static void item_text(HWND list, int index, int sub, char *buffer, int size) {
    LVITEMA item;
    memset(&item, 0, sizeof item);
    item.iSubItem = sub;
    item.pszText = buffer;
    item.cchTextMax = size;
    buffer[0] = 0;
    SendMessageA(list, LVM_GETITEMTEXTA, index, (LPARAM)&item);
}

/* " NAME NAME ...": the list's labels in its order. */
static void put_labels(HWND list) {
    int count = (int)SendMessageA(list, LVM_GETITEMCOUNT, 0, 0);
    for (int i = 0; i < count; i++) {
        char text[64];
        item_text(list, i, 0, text, sizeof text);
        put(" ");
        put(text);
    }
}

static int insert(HWND list, int index, char *text, LPARAM lparam) {
    LVITEMA item;
    memset(&item, 0, sizeof item);
    item.mask = LVIF_TEXT | LVIF_PARAM;
    item.iItem = index;
    item.pszText = text;
    item.lParam = lparam;
    return (int)SendMessageA(list, LVM_INSERTITEMA, 0, (LPARAM)&item);
}

static struct { char *name, *size; int bytes; } file[] = {
    {"readme.txt", "1200", 1200}, {"Zeta.dll", "40", 40}, {"alpha.exe", "99000", 99000}, {"Beta.ini", "5", 5}, {"gamma", "640", 640},
};
static int direction[2] = {-1, -1};

/* LVM_SORTITEMS: lParams are indexes into file[]; lParamSort the way. */
static int WINAPI by_name(LPARAM a, LPARAM b, LPARAM way) {
    return (int)way * lstrcmpiA(file[a].name, file[b].name);
}

static int number(const char *text) {
    int value = 0;
    while (*text >= '0' && *text <= '9') value = value * 10 + (*text++ - '0');
    return value;
}

/* LVM_SORTITEMSEX: indexes; the list is lParamSort. */
static int WINAPI by_size(LPARAM a, LPARAM b, LPARAM list) {
    char x[16], y[16];
    item_text((HWND)list, (int)a, 1, x, sizeof x);
    item_text((HWND)list, (int)b, 1, y, sizeof y);
    int d = number(x) - number(y);
    return direction[1] * (d < 0 ? -1 : d > 0);
}

static void mark_column(int column, int way) {
    HWND header = (HWND)SendMessageA(files, LVM_GETHEADER, 0, 0);
    for (int i = 0; i < 2; i++) {
        HDITEMA hdi;
        memset(&hdi, 0, sizeof hdi);
        hdi.mask = HDI_FORMAT;
        SendMessageA(header, HDM_GETITEMA, i, (LPARAM)&hdi);
        hdi.fmt &= ~(HDF_SORTUP | HDF_SORTDOWN);
        if (i == column) hdi.fmt |= way > 0 ? HDF_SORTUP : HDF_SORTDOWN;
        SendMessageA(header, HDM_SETITEMA, i, (LPARAM)&hdi);
    }
}

static void sort_files(int column) {
    direction[column] = -direction[column];
    int result = column == 0 ? (int)SendMessageA(files, LVM_SORTITEMS, (WPARAM)direction[0], (LPARAM)by_name)
                             : (int)SendMessageA(files, LVM_SORTITEMSEX, (WPARAM)files, (LPARAM)by_size);
    mark_column(column, direction[column]);
    put("sorted ");
    put_int(column);
    put(" ");
    put_int(direction[column]);
    put(" ");
    put_int(result);
    put(":");
    put_labels(files);
    flush();
    int selected = (int)SendMessageA(files, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_SELECTED);
    char text[64] = "none";
    if (selected >= 0) item_text(files, selected, 0, text, sizeof text);
    put("selected ");
    put(text);
    flush();
}

static int calls;
static int WINAPI always_after(LPARAM a, LPARAM b, LPARAM unused) {
    calls++;
    return 1;
}
static int WINAPI counter(LPARAM a, LPARAM b, LPARAM unused) {
    calls++;
    return calls % 3 - 1;
}
static int inner = -2;
static int WINAPI nested(LPARAM a, LPARAM b, LPARAM unused) {
    if (inner == -2) inner = (int)SendMessageA(chaos, LVM_SORTITEMS, 0, (LPARAM)always_after);
    return (int)(a - b);
}
static int WINAPI deleting(LPARAM a, LPARAM b, LPARAM unused) {
    if (++calls == 3) SendMessageA(chaos, LVM_DELETEITEM, 0, 0);
    return (int)(a - b);
}

/* "WORD R N SUM": a sort's result, the items' count and lParams' sum. */
static void say_chaos(const char *word, int result) {
    int count = (int)SendMessageA(chaos, LVM_GETITEMCOUNT, 0, 0), sum = 0;
    for (int i = 0; i < count; i++) {
        LVITEMA item;
        memset(&item, 0, sizeof item);
        item.mask = LVIF_PARAM;
        item.iItem = i;
        SendMessageA(chaos, LVM_GETITEMA, 0, (LPARAM)&item);
        sum += (int)item.lParam;
    }
    put(word);
    put(" ");
    put_int(result);
    put(" ");
    put_int(count);
    put(" ");
    put_int(sum);
    flush();
}

static HWND make_list(DWORD style, int x, int y, int w, int h, int id) {
    return CreateWindowExA(0, "SysListView32", "", WS_CHILD | style, x, y, w, h, window, (HMENU)(UINT_PTR)id, GetModuleHandleA(0), 0);
}

static void create(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, 0x1}; /* ICC_LISTVIEW_CLASSES */
    InitCommonControlsEx(&icc);
    files = make_list(WS_VISIBLE | LVS_REPORT | LVS_SHOWSELALWAYS, 0, 0, 400, 150, 1);
    LVCOLUMNA column;
    memset(&column, 0, sizeof column);
    column.mask = 0x1 | 0x2 | 0x4; /* LVCF_FMT | LVCF_WIDTH | LVCF_TEXT */
    column.cx = 150;
    column.pszText = "Name";
    SendMessageA(files, LVM_INSERTCOLUMNA, 0, (LPARAM)&column);
    column.cx = 100;
    column.fmt = LVCFMT_RIGHT;
    column.pszText = "Size";
    SendMessageA(files, LVM_INSERTCOLUMNA, 1, (LPARAM)&column);
    for (int i = 0; i < 5; i++) {
        insert(files, i, file[i].name, i);
        LVITEMA item;
        memset(&item, 0, sizeof item);
        item.iSubItem = 1;
        item.pszText = file[i].size;
        SendMessageA(files, LVM_SETITEMTEXTA, i, (LPARAM)&item);
    }
    LVITEMA state;
    memset(&state, 0, sizeof state);
    state.state = state.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageA(files, LVM_SETITEMSTATE, 2, (LPARAM)&state);

    static char *fruit[] = {"pear", "Apple", "banana", "apple", "0", "cherry"};
    ascending = make_list(WS_VISIBLE | LVS_LIST | LVS_SORTASCENDING, 0, 160, 195, 130, 2);
    descending = make_list(WS_VISIBLE | LVS_LIST | LVS_SORTDESCENDING, 205, 160, 195, 130, 3);
    HWND sorted[2] = {ascending, descending};
    for (int l = 0; l < 2; l++) {
        put(l ? "desc" : "asc");
        for (int i = 0; i < 6; i++) {
            put(" ");
            put_int(insert(sorted[l], 0, fruit[i], i));
        }
        put(":");
        put_labels(sorted[l]);
        flush();
    }
    put("callback ");
    put_int(insert(ascending, 0, LPSTR_TEXTCALLBACKA, 9));
    put(" ");
    put_int((int)SendMessageA(ascending, LVM_GETITEMCOUNT, 0, 0));
    flush();
    LVITEMA rename;
    memset(&rename, 0, sizeof rename);
    rename.pszText = "zucchini";
    SendMessageA(ascending, LVM_SETITEMTEXTA, 3, (LPARAM)&rename);
    put("relabel");
    put_labels(ascending);
    flush();

    chaos = make_list(LVS_REPORT, 0, 0, 100, 100, 4);
    for (int i = 0; i < 20; i++) insert(chaos, i, "x", i);
    calls = 0;
    say_chaos("always", (int)SendMessageA(chaos, LVM_SORTITEMS, 0, (LPARAM)always_after));
    calls = 0;
    say_chaos("random", (int)SendMessageA(chaos, LVM_SORTITEMSEX, 0, (LPARAM)counter));
    int result = (int)SendMessageA(chaos, LVM_SORTITEMS, 0, (LPARAM)nested);
    put("nested ");
    put_int(result);
    put(" ");
    put_int(inner);
    put(" ");
    put_int((int)SendMessageA(chaos, LVM_GETITEMCOUNT, 0, 0));
    flush();
    calls = 0;
    result = (int)SendMessageA(chaos, LVM_SORTITEMS, 0, (LPARAM)deleting);
    put("deleting ");
    put_int(result);
    put(" ");
    put_int((int)SendMessageA(chaos, LVM_GETITEMCOUNT, 0, 0));
    flush();

    HWND plain = make_list(LVS_REPORT, 0, 0, 100, 100, 5);
    put("insert");
    int results[5];
    results[0] = insert(plain, 0, "a", 0);
    results[1] = insert(plain, -1, "neg", 0);
    results[2] = insert(plain, 100, "far", 0);
    LVITEMA sub;
    memset(&sub, 0, sizeof sub);
    sub.mask = LVIF_TEXT;
    sub.iSubItem = 1;
    sub.pszText = "sub";
    results[3] = (int)SendMessageA(plain, LVM_INSERTITEMA, 0, (LPARAM)&sub);
    results[4] = insert(plain, 1, "mid", 0);
    for (int i = 0; i < 5; i++) {
        put(" ");
        put_int(results[i]);
    }
    put(":");
    put_labels(plain);
    flush();
    put("sortedinsert ");
    put_int(insert(ascending, -1, "kiwi", 0));
    put(":");
    put_labels(ascending);
    flush();
    SetFocus(files);
}

static LRESULT WINAPI proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    switch (msg) {
    case WM_CREATE:
        window = hwnd;
        create();
        return 0;
    case WM_NOTIFY: {
        NMHDR *nm = (NMHDR *)lparam;
        if (nm->hwndFrom == files && (int)nm->code == LVN_COLUMNCLICK) sort_files(((NMLISTVIEW *)nm)->iSubItem);
        if ((int)nm->code == LVN_KEYDOWN && ((NMLVKEYDOWN *)nm)->wVKey == VK_ESCAPE) DestroyWindow(hwnd);
        /* HDN_ITEMKEYDOWN: Escape on the header once it has the focus. */
        if ((int)nm->code == -317 && ((NMHEADERA *)nm)->iButton == VK_ESCAPE) DestroyWindow(hwnd);
        return 0;
    }
    case WM_KEYDOWN:
        if (wparam == VK_ESCAPE) DestroyWindow(hwnd);
        return 0;
    case WM_DESTROY:
        put("final");
        put_labels(files);
        flush();
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wparam, lparam);
}

void start(void) {
    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.hbrBackground = (HBRUSH)(UINT_PTR)(COLOR_BTNFACE + 1);
    wc.lpszClassName = "OtwLvSort";
    RegisterClassA(&wc);
    CreateWindowExA(0, "OtwLvSort", "LVSORT", WS_POPUP | WS_VISIBLE, 40, 40, 400, 300, 0, 0, wc.hInstance, 0);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess(0);
}
