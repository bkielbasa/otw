/* TVSORT.EXE (64-bit) and TVSORT32.EXE (32-bit): tree views that sort
 * their items, as programs make them (#724).
 *
 * Its window (a popup "TVSORT" at (40, 40), 600 x 480) holds a tree view
 * at (0, 0), 300 x 270: "Fruit" with "pear", "Apple", "banana" (its
 * children "z" and "a"), "apple", "0" and "cherry" added last each, then
 * "Animals" with "cat". Fruit and banana are expanded, banana selected.
 * Each item's lParam is a key (above 4 GiB in the 64-bit build: its high
 * half must come back to the callback whole). It writes:
 * - "before TREE", the tree depth first ("Fruit(pear Apple ...)");
 * - "children R: TREE" after TVM_SORTCHILDREN(TRUE, Fruit): lstrcmpiW's
 *   order of Fruit's children only (banana's keep theirs, fRecurse or
 *   not); "caret NAME": the selection stayed on banana;
 *   "roots R: TREE" after TVM_SORTCHILDREN(FALSE, TVI_ROOT); "leaf R":
 *   an item without children;
 * - "tvisort TREE" after "kiwi" and "apple" inserted with TVI_SORT
 *   (lstrcmpW: "apple" goes before "Apple");
 * - "cb R BAD: TREE" after TVM_SORTCHILDRENCB of Fruit by the keys down
 *   (lParamSort -1, widened too) and "cb R BAD: TREE" up; BAD counts the
 *   calls whose lParams or lParamSort came back cut;
 * - with a hidden tree of 20 children (keys 0..19) sorted by callbacks
 *   that do not order: "always R N SUM" (answering 1), "random R N SUM"
 *   (a running counter), "nested R INNER N" (sorting again from inside:
 *   INNER is FALSE), "deleting R N" (a child deleted meanwhile: FALSE);
 *   SUM is the keys' sum, 190 while no child is lost;
 * - "at NAME X Y": where on the screen banana's and cherry's labels are
 *   (TVM_GETITEMRECT), for whoever drives it to look and click;
 * - "selected NAME" on TVN_SELCHANGED.
 * Beside it, at (300, 0), 300 x 270, a tree whose items' texts are all
 * LPSTR_TEXTCALLBACK, given in TVN_GETDISPINFOA by their lParams (#733):
 * "Birds" (cChildren I_CHILDRENCALLBACK, answered 1: a button, no
 * children), "Mammals" (expanded: "zebra", "lion", "Kangaroo"), "Fish"
 * (answered with TVIF_DI_SETITEM: asked once). It writes:
 * - "cbbefore TREE", "cbchildren R: TREE" after TVM_SORTCHILDREN of
 *   Mammals (by the parent's texts), "cbtvisort TREE" after "koala"
 *   inserted with TVI_SORT; "cbkids N": Birds' cChildren (TVM_GETITEM);
 * - "at NAME X Y" for Birds, where to click; "cbselected NAME"
 *   on its TVN_SELCHANGED (typing "ko" there selects koala);
 * - at the end "cbfinal TREE" and "fish N": how often Fish was asked.
 * Below them, at (0, 280), 300 x 200, a tree in its own colours (#746):
 * "Night" (expanded: "owl", "moon") and "Day" (collapsed: "sun"). It
 * writes "colors ..." from TVM_GETBKCOLOR, TVM_SETBKCOLOR(0x402010)'s
 * answer, TVM_GETBKCOLOR, TVM_SETBKCOLOR(-1)'s, TVM_GETBKCOLOR; the same
 * for TVM_SETTEXTCOLOR(0x00FFFF); TVM_GETINSERTMARKCOLOR,
 * TVM_SETINSERTMARKCOLOR(0xFF)'s and TVM_GETINSERTMARKCOLOR; then it
 * paints in background 0x402010 (dark blue) and text 0x00FFFF (yellow).
 * Owl is selected there, the tree unfocused and without
 * TVS_SHOWSELALWAYS (drawn unselected, #754); moon is the drop target
 * (TVGN_DROPHILITE: highlighted); the insertion mark is before Day
 * (#755): "marks R DROP". The hidden tree's client width, its 20
 * children collapsed, expanded, collapsed, then SM_CXVSCROLL:
 * "chaosclient W W W CX" (#759).
 * Escape closes it: "final TREE".
 *
 * What it writes on Windows is held by unit tests of OTW's tree view
 * (crates/otw-win32-comctl/src/win32/treeview.rs, the tvsorts_ tests). */
#include "win.h"

typedef struct { HWND hwndFrom; UINT_PTR idFrom; UINT code; } NMHDR;
typedef void *HTREEITEM;
typedef struct {
    UINT mask;
    HTREEITEM hItem;
    UINT state, stateMask;
    char *pszText;
    int cchTextMax, iImage, iSelectedImage, cChildren;
    LPARAM lParam;
} TVITEMA;
typedef struct {
    HTREEITEM hParent, hInsertAfter;
    TVITEMA item;
    int iIntegral; /* TVITEMEX's tail: the union's size */
    UINT uStateEx;
    HWND hwnd;
    int iExpandedImage, iReserved;
} TVINSERTSTRUCTA;
typedef struct { NMHDR hdr; UINT action; TVITEMA itemOld, itemNew; POINT ptDrag; } NMTREEVIEWA;
typedef struct { NMHDR hdr; WORD wVKey; UINT flags; } NMTVKEYDOWN;
typedef struct { NMHDR hdr; TVITEMA item; } NMTVDISPINFOA;
typedef int(WINAPI *PFNTVCOMPARE)(LPARAM, LPARAM, LPARAM);
typedef struct { HTREEITEM hParent; PFNTVCOMPARE lpfnCompare; LPARAM lParam; } TVSORTCB;
typedef struct { DWORD dwSize, dwICC; } INITCOMMONCONTROLSEX;

IMPORT BOOL WINAPI InitCommonControlsEx(const INITCOMMONCONTROLSEX *);
IMPORT LRESULT WINAPI SendMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI DestroyWindow(HWND);
IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT HWND WINAPI SetFocus(HWND);
IMPORT BOOL WINAPI ClientToScreen(HWND, POINT *);
IMPORT int WINAPI GetSystemMetrics(int);

#define WS_POPUP 0x80000000
#define WS_CHILD 0x40000000
#define WM_CREATE 0x0001
#define WM_NOTIFY 0x004E
#define WM_KEYDOWN 0x0100
#define VK_ESCAPE 0x1B
#define COLOR_BTNFACE 15

#define TVS_HASBUTTONS 0x1
#define TVS_HASLINES 0x2
#define TVS_LINESATROOT 0x4
#define TVS_SHOWSELALWAYS 0x20
#define TVIF_TEXT 0x1
#define TVIF_PARAM 0x4
#define TVIF_CHILDREN 0x40
#define TVIF_DI_SETITEM 0x1000
#define LPSTR_TEXTCALLBACKA ((char *)(LONG_PTR)-1)
#define I_CHILDRENCALLBACK (-1)
#define TVN_GETDISPINFOA (-403)
#define TVI_ROOT ((HTREEITEM)(UINT_PTR)-0x10000)
#define TVI_LAST ((HTREEITEM)(UINT_PTR)-0xFFFE)
#define TVI_SORT ((HTREEITEM)(UINT_PTR)-0xFFFD)
#define TVE_COLLAPSE 1
#define TVE_EXPAND 2
#define TVGN_ROOT 0
#define TVGN_NEXT 1
#define TVGN_CHILD 4
#define TVGN_DROPHILITE 8
#define TVGN_CARET 9
#define TVM_INSERTITEMA 0x1100
#define TVM_DELETEITEM 0x1101
#define TVM_EXPAND 0x1102
#define TVM_GETITEMRECT 0x1104
#define TVM_GETCOUNT 0x1105
#define TVM_GETNEXTITEM 0x110A
#define TVM_SELECTITEM 0x110B
#define TVM_GETITEMA 0x110C
#define TVM_SORTCHILDREN 0x1113
#define TVM_SORTCHILDRENCB 0x1115
#define TVM_SETBKCOLOR 0x111D
#define TVM_SETTEXTCOLOR 0x111E
#define TVM_GETBKCOLOR 0x111F
#define TVM_GETTEXTCOLOR 0x1120
#define TVM_SETINSERTMARK 0x111A
#define TVM_SETINSERTMARKCOLOR 0x1125
#define TVM_GETINSERTMARKCOLOR 0x1126
#define TVN_SELCHANGEDA (-402)
#define TVN_KEYDOWN (-412)

#ifdef _WIN64
#define HIGH ((LPARAM)1 << 40)
#else
#define HIGH 0
#endif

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

static HWND window, tree, chaos, cbtree, coltree;
static char line[1024];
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

static HTREEITEM next(HWND t, int how, HTREEITEM item) {
    return (HTREEITEM)SendMessageA(t, TVM_GETNEXTITEM, how, (LPARAM)item);
}

static void text_of(HWND t, HTREEITEM item, char *buffer, int size) {
    TVITEMA tv;
    memset(&tv, 0, sizeof tv);
    tv.mask = TVIF_TEXT;
    tv.hItem = item;
    tv.pszText = buffer;
    tv.cchTextMax = size;
    buffer[0] = 0;
    SendMessageA(t, TVM_GETITEMA, 0, (LPARAM)&tv);
}

static LPARAM param_of(HWND t, HTREEITEM item) {
    TVITEMA tv;
    memset(&tv, 0, sizeof tv);
    tv.mask = TVIF_PARAM;
    tv.hItem = item;
    SendMessageA(t, TVM_GETITEMA, 0, (LPARAM)&tv);
    return tv.lParam;
}

/* "NAME(CHILD CHILD(...)) NAME": the items from `first` on, depth first. */
static void put_items(HWND t, HTREEITEM first) {
    for (HTREEITEM item = first; item; item = next(t, TVGN_NEXT, item)) {
        char text[64];
        text_of(t, item, text, sizeof text);
        if (item != first) put(" ");
        put(text);
        HTREEITEM child = next(t, TVGN_CHILD, item);
        if (child) {
            put("(");
            put_items(t, child);
            put(")");
        }
    }
}

static void put_tree_of(HWND t, const char *word, int result) {
    put(word);
    if (result != -99) {
        put(" ");
        put_int(result);
        put(":");
    }
    put(" ");
    put_items(t, next(t, TVGN_ROOT, 0));
    flush();
}

static void put_tree(const char *word, int result) {
    put_tree_of(tree, word, result);
}

/* The callback tree's texts, by lParam. */
static char *animals[] = {"Birds", "Mammals", "zebra", "lion", "Kangaroo", "Fish", "koala"};
static int fish_asked;

static HTREEITEM insert_cb(HTREEITEM parent, HTREEITEM after, int key, int children) {
    TVINSERTSTRUCTA ins;
    memset(&ins, 0, sizeof ins);
    ins.hParent = parent;
    ins.hInsertAfter = after;
    ins.item.mask = TVIF_TEXT | TVIF_PARAM | (children ? TVIF_CHILDREN : 0);
    ins.item.pszText = LPSTR_TEXTCALLBACKA;
    ins.item.cChildren = children;
    ins.item.lParam = key;
    return (HTREEITEM)SendMessageA(cbtree, TVM_INSERTITEMA, 0, (LPARAM)&ins);
}

/* TVN_GETDISPINFOA: the text by the lParam; Birds has children; Fish's
 * answer is kept (TVIF_DI_SETITEM). */
static void dispinfo(NMTVDISPINFOA *info) {
    int key = (int)info->item.lParam;
    if (key < 0 || key > 6) return;
    if (info->item.mask & TVIF_TEXT) {
        int i = 0;
        for (; animals[key][i] && i < info->item.cchTextMax - 1; i++) info->item.pszText[i] = animals[key][i];
        info->item.pszText[i] = 0;
    }
    if (info->item.mask & TVIF_CHILDREN) info->item.cChildren = key == 0;
    if (key == 5) {
        fish_asked++;
        info->item.mask |= TVIF_DI_SETITEM;
    }
}

static HTREEITEM insert(HWND t, HTREEITEM parent, HTREEITEM after, char *text, int key) {
    TVINSERTSTRUCTA ins;
    memset(&ins, 0, sizeof ins);
    ins.hParent = parent;
    ins.hInsertAfter = after;
    ins.item.mask = TVIF_TEXT | TVIF_PARAM;
    ins.item.pszText = text;
    ins.item.lParam = HIGH | key;
    return (HTREEITEM)SendMessageA(t, TVM_INSERTITEMA, 0, (LPARAM)&ins);
}

static int bad, calls;

/* By the keys; lParamSort is the way (1 or -1) with HIGH. */
static int WINAPI by_key(LPARAM a, LPARAM b, LPARAM way) {
    if ((a & ~(LPARAM)0xFFFF) != HIGH || (b & ~(LPARAM)0xFFFF) != HIGH || (way & ~(LPARAM)0xFFFF) != HIGH) bad++;
    int x = (int)(a & 0xFFFF), y = (int)(b & 0xFFFF), w = (way & 0xFFFF) == 1 ? 1 : -1;
    return w * (x - y);
}

static int sort_cb(HWND t, HTREEITEM parent, PFNTVCOMPARE compare, LPARAM sort) {
    TVSORTCB cb = {parent, compare, sort};
    return (int)SendMessageA(t, TVM_SORTCHILDRENCB, 0, (LPARAM)&cb);
}

static int WINAPI always_after(LPARAM a, LPARAM b, LPARAM unused) {
    calls++;
    return 1;
}
static int WINAPI counter(LPARAM a, LPARAM b, LPARAM unused) {
    calls++;
    return calls % 3 - 1;
}
static HTREEITEM chaos_parent;
static int inner = -2;
static int WINAPI nested(LPARAM a, LPARAM b, LPARAM unused) {
    if (inner == -2) inner = sort_cb(chaos, chaos_parent, always_after, 0);
    return (int)((a & 0xFFFF) - (b & 0xFFFF));
}
static int WINAPI deleting(LPARAM a, LPARAM b, LPARAM unused) {
    if (++calls == 3) SendMessageA(chaos, TVM_DELETEITEM, 0, (LPARAM)next(chaos, TVGN_CHILD, chaos_parent));
    return (int)((a & 0xFFFF) - (b & 0xFFFF));
}

/* "WORD R N SUM": a sort's result, the children's count and keys' sum. */
static void say_chaos(const char *word, int result) {
    int count = 0, sum = 0;
    for (HTREEITEM item = next(chaos, TVGN_CHILD, chaos_parent); item; item = next(chaos, TVGN_NEXT, item)) {
        count++;
        sum += (int)(param_of(chaos, item) & 0xFFFF);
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

static void say_at(HTREEITEM item) {
    RECT r;
    *(HTREEITEM *)&r = item;
    SendMessageA(tree, TVM_GETITEMRECT, 1, (LPARAM)&r);
    POINT p = {(r.left + r.right) / 2, (r.top + r.bottom) / 2};
    ClientToScreen(tree, &p);
    char text[64];
    text_of(tree, item, text, sizeof text);
    put("at ");
    put(text);
    put(" ");
    put_int(p.x);
    put(" ");
    put_int(p.y);
    flush();
}

static void create(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, 0x2}; /* ICC_TREEVIEW_CLASSES */
    InitCommonControlsEx(&icc);
    tree = CreateWindowExA(0, "SysTreeView32", "", WS_CHILD | WS_VISIBLE | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT | TVS_SHOWSELALWAYS, 0, 0, 300, 270, window, (HMENU)1, GetModuleHandleA(0), 0);
    HTREEITEM fruit = insert(tree, TVI_ROOT, TVI_LAST, "Fruit", 0), banana = 0, cherry = 0;
    static struct { char *name; int key; } fruits[] = {{"pear", 6}, {"Apple", 2}, {"banana", 3}, {"apple", 1}, {"0", 7}, {"cherry", 4}};
    for (int i = 0; i < 6; i++) {
        HTREEITEM item = insert(tree, fruit, TVI_LAST, fruits[i].name, fruits[i].key);
        if (i == 2) banana = item;
        if (i == 5) cherry = item;
    }
    insert(tree, banana, TVI_LAST, "z", 2);
    insert(tree, banana, TVI_LAST, "a", 1);
    HTREEITEM animals = insert(tree, TVI_ROOT, TVI_LAST, "Animals", 0);
    insert(tree, animals, TVI_LAST, "cat", 0);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)fruit);
    SendMessageA(tree, TVM_EXPAND, TVE_EXPAND, (LPARAM)banana);
    SendMessageA(tree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)banana);
    put_tree("before", -99);

    put_tree("children", (int)SendMessageA(tree, TVM_SORTCHILDREN, 1, (LPARAM)fruit));
    char text[64];
    text_of(tree, next(tree, TVGN_CARET, 0), text, sizeof text);
    put("caret ");
    put(text);
    flush();
    put_tree("roots", (int)SendMessageA(tree, TVM_SORTCHILDREN, 0, (LPARAM)TVI_ROOT));
    put("leaf ");
    put_int((int)SendMessageA(tree, TVM_SORTCHILDREN, 0, (LPARAM)cherry));
    flush();

    insert(tree, fruit, TVI_SORT, "kiwi", 5);
    insert(tree, fruit, TVI_SORT, "apple", 8);
    put_tree("tvisort", -99);

    bad = 0;
    int result = sort_cb(tree, fruit, by_key, HIGH | 0xFFFF);
    put("cb ");
    put_int(bad);
    put_tree("", result);
    bad = 0;
    result = sort_cb(tree, fruit, by_key, HIGH | 1);
    put("cb ");
    put_int(bad);
    put_tree("", result);
    text_of(tree, next(tree, TVGN_CARET, 0), text, sizeof text);
    put("caret ");
    put(text);
    flush();

    chaos = CreateWindowExA(0, "SysTreeView32", "", WS_CHILD, 0, 0, 100, 100, window, (HMENU)2, GetModuleHandleA(0), 0);
    chaos_parent = insert(chaos, TVI_ROOT, TVI_LAST, "p", 0);
    for (int i = 0; i < 20; i++) insert(chaos, chaos_parent, TVI_LAST, "x", i);
    calls = 0;
    say_chaos("always", sort_cb(chaos, chaos_parent, always_after, 0));
    calls = 0;
    say_chaos("random", sort_cb(chaos, chaos_parent, counter, 0));
    result = sort_cb(chaos, chaos_parent, nested, 0);
    put("nested ");
    put_int(result);
    put(" ");
    put_int(inner);
    put(" ");
    put_int((int)SendMessageA(chaos, TVM_GETCOUNT, 0, 0));
    flush();
    calls = 0;
    result = sort_cb(chaos, chaos_parent, deleting, 0);
    put("deleting ");
    put_int(result);
    put(" ");
    put_int((int)SendMessageA(chaos, TVM_GETCOUNT, 0, 0));
    flush();
    /* #759: the chaos tree's client width with its children collapsed,
     * expanded (more rows than fit: the scroll bar shows at once, before
     * any paint), collapsed again; and the scroll bar's width. */
    put("chaosclient");
    for (int how = 0; how < 3; how++) {
        if (how) SendMessageA(chaos, TVM_EXPAND, how == 1 ? TVE_EXPAND : TVE_COLLAPSE, (LPARAM)chaos_parent);
        RECT client;
        GetClientRect(chaos, &client);
        put(" ");
        put_int(client.right);
    }
    put(" ");
    put_int(GetSystemMetrics(2)); /* SM_CXVSCROLL */
    flush();

    say_at(banana);
    say_at(cherry);

    cbtree = CreateWindowExA(0, "SysTreeView32", "", WS_CHILD | WS_VISIBLE | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT | TVS_SHOWSELALWAYS, 300, 0, 300, 270, window, (HMENU)3, GetModuleHandleA(0), 0);
    HTREEITEM birds = insert_cb(TVI_ROOT, TVI_LAST, 0, I_CHILDRENCALLBACK);
    HTREEITEM mammals = insert_cb(TVI_ROOT, TVI_LAST, 1, 0);
    for (int key = 2; key <= 4; key++) insert_cb(mammals, TVI_LAST, key, 0);
    insert_cb(TVI_ROOT, TVI_LAST, 5, 0);
    SendMessageA(cbtree, TVM_EXPAND, TVE_EXPAND, (LPARAM)mammals);
    put_tree_of(cbtree, "cbbefore", -99);
    put_tree_of(cbtree, "cbchildren", (int)SendMessageA(cbtree, TVM_SORTCHILDREN, 0, (LPARAM)mammals));
    insert_cb(mammals, TVI_SORT, 6, 0);
    put_tree_of(cbtree, "cbtvisort", -99);
    TVITEMA tv;
    memset(&tv, 0, sizeof tv);
    tv.mask = TVIF_CHILDREN;
    tv.hItem = birds;
    SendMessageA(cbtree, TVM_GETITEMA, 0, (LPARAM)&tv);
    put("cbkids ");
    put_int(tv.cChildren);
    flush();
    HWND keep = tree;
    tree = cbtree;
    say_at(birds);
    tree = keep;

    coltree = CreateWindowExA(0, "SysTreeView32", "", WS_CHILD | WS_VISIBLE | TVS_HASBUTTONS | TVS_HASLINES | TVS_LINESATROOT, 0, 280, 300, 200, window, (HMENU)4, GetModuleHandleA(0), 0);
    HTREEITEM night = insert(coltree, TVI_ROOT, TVI_LAST, "Night", 0);
    insert(coltree, night, TVI_LAST, "owl", 0);
    insert(coltree, night, TVI_LAST, "moon", 0);
    HTREEITEM day = insert(coltree, TVI_ROOT, TVI_LAST, "Day", 0);
    insert(coltree, day, TVI_LAST, "sun", 0);
    SendMessageA(coltree, TVM_EXPAND, TVE_EXPAND, (LPARAM)night);
    static const UINT colors[][3] = {{TVM_GETBKCOLOR, TVM_SETBKCOLOR, 0x402010}, {TVM_GETTEXTCOLOR, TVM_SETTEXTCOLOR, 0x00FFFF}};
    put("colors");
    for (int i = 0; i < 2; i++) {
        UINT get = colors[i][0], set = colors[i][1];
        LRESULT seen[5] = {SendMessageA(coltree, get, 0, 0), SendMessageA(coltree, set, 0, colors[i][2]), SendMessageA(coltree, get, 0, 0), SendMessageA(coltree, set, 0, -1), SendMessageA(coltree, get, 0, 0)};
        for (int j = 0; j < 5; j++) {
            put(" ");
            put_int((int)seen[j]);
        }
    }
    LRESULT mark[3] = {SendMessageA(coltree, TVM_GETINSERTMARKCOLOR, 0, 0), SendMessageA(coltree, TVM_SETINSERTMARKCOLOR, 0, 0xFF), SendMessageA(coltree, TVM_GETINSERTMARKCOLOR, 0, 0)};
    for (int j = 0; j < 3; j++) {
        put(" ");
        put_int((int)mark[j]);
    }
    flush();
    SendMessageA(coltree, TVM_SETBKCOLOR, 0, 0x402010);
    SendMessageA(coltree, TVM_SETTEXTCOLOR, 0, 0x00FFFF);
    /* #754: owl selected, the tree never focused and without
     * TVS_SHOWSELALWAYS: drawn like the others; moon the drop target:
     * highlighted. #755: the insertion mark (red, as set above) before
     * Day. "marks R DROP": TVM_SETINSERTMARK's answer, whether
     * TVGN_DROPHILITE gives moon back. */
    HTREEITEM owl = next(coltree, TVGN_CHILD, night), moon = next(coltree, TVGN_NEXT, owl);
    SendMessageA(coltree, TVM_SELECTITEM, TVGN_CARET, (LPARAM)owl);
    SendMessageA(coltree, TVM_SELECTITEM, TVGN_DROPHILITE, (LPARAM)moon);
    put("marks ");
    put_int((int)SendMessageA(coltree, TVM_SETINSERTMARK, 0, (LPARAM)day));
    put(" ");
    put_int(next(coltree, TVGN_DROPHILITE, 0) == moon);
    flush();
    SetFocus(tree);
}

static LRESULT WINAPI proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    switch (msg) {
    case WM_CREATE:
        window = hwnd;
        create();
        return 0;
    case WM_NOTIFY: {
        NMHDR *nm = (NMHDR *)lparam;
        if (nm->hwndFrom == tree && (int)nm->code == TVN_SELCHANGEDA) {
            char text[64];
            text_of(tree, ((NMTREEVIEWA *)nm)->itemNew.hItem, text, sizeof text);
            put("selected ");
            put(text);
            flush();
        }
        if (nm->hwndFrom == cbtree && (int)nm->code == TVN_GETDISPINFOA) dispinfo((NMTVDISPINFOA *)nm);
        if (nm->hwndFrom == cbtree && (int)nm->code == TVN_SELCHANGEDA) {
            char text[64];
            text_of(cbtree, ((NMTREEVIEWA *)nm)->itemNew.hItem, text, sizeof text);
            put("cbselected ");
            put(text);
            flush();
        }
        if ((int)nm->code == TVN_KEYDOWN && ((NMTVKEYDOWN *)nm)->wVKey == VK_ESCAPE) DestroyWindow(hwnd);
        return 0;
    }
    case WM_KEYDOWN:
        if (wparam == VK_ESCAPE) DestroyWindow(hwnd);
        return 0;
    case WM_DESTROY:
        put_tree("final", -99);
        put_tree_of(cbtree, "cbfinal", -99);
        put("fish ");
        put_int(fish_asked);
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
    wc.lpszClassName = "OtwTvSort";
    RegisterClassA(&wc);
    CreateWindowExA(0, "OtwTvSort", "TVSORT", WS_POPUP | WS_VISIBLE, 40, 40, 600, 480, 0, 0, wc.hInstance, 0);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    ExitProcess(0);
}
