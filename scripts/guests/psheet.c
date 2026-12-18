/* PSHEET.EXE (64-bit) and PSHEET32.EXE (32-bit): a property sheet and a
 * wizard as programs make them with PropertySheetW (#732).
 *
 * The sheet, "PSHEET Właściwości", has three pages from in-memory
 * templates (PSP_DLGINDIRECT, MS Shell Dlg 8): page 1 titled by
 * PSP_USETITLE "Ogólne 😀", page 2 by its template's caption
 * "Zaawansowane ✓ 漢字", page 3 "Usunięta". When the sheet is up
 * (PSCB_INITIALIZED) it adds page 4, "Extra ąę" (CreatePropertySheetPageW,
 * PSM_ADDPAGE) and removes page 3 (PSM_REMOVEPAGE by its index). It
 * writes:
 * - "tabs N" and "tabtext I same|differs" for each tab (TCM_GETITEMW of
 *   PSM_GETTABCONTROL's control), "tabimage I N" its image (#766: page 1
 *   has a blue icon by PSP_USEHICON, page 2 a red one by PSP_USEICONID),
 *   "tabimages N" the images in the tab control's image list,
 *   "tabshown V": the tab control is WS_VISIBLE;
 * - "applyenabled E" then and once page 2 has sent PSM_CHANGED;
 * - "init N", "setactive N", "killactive N" (page 1 refuses its second:
 *   "refused 1"), "apply N OK" (PSN_APPLY with PSHNOTIFY.lParam);
 * - "at tabs X Y W H", "at tab0 X Y W H", "at page X Y W H" on screen,
 *   once page 1 is shown;
 * - "result R": PropertySheetW's.
 * Then a wizard (PSH_WIZARD) of two pages: "wizardtabs V N" (its tab
 * control not WS_VISIBLE, N tabs) and "wizard result R" (Escape cancels: 0).
 *
 * First, its string table (psheet.rc: Polish, Japanese, an emoji) read by
 * LoadStringW (#767): "loadstring ID N same|differs" (N returned, the
 * text against the expected), "loadstringcut N same|differs" (a 5-unit
 * buffer), "loadstringptr N same|differs" (a buffer length of 0: a
 * pointer to the text in the resource), "loadstringmissing N" (an id
 * without a string), and "formatmessage N same|differs" (FormatMessageW
 * of a Polish string with a Japanese insert).
 *
 * Then its menus (psheet.rc, #771): resource 200 (MENU) loaded by
 * LoadMenuW and LoadMenuA and 201 (MENUEX) by LoadMenuIndirectW, items
 * added and changed by AppendMenuW, InsertMenuW, ModifyMenuW,
 * InsertMenuItemW and SetMenuItemInfoW; each read back by GetMenuStringW
 * or GetMenuItemInfoW: "menu WHAT N same|differs" (N: the length given);
 * "menua WHAT N TEXT": GetMenuStringA's and GetMenuItemInfoA's code page
 * form. A window "MENUTEST Żółw" shows menu 200 (with what was added) as
 * its menu bar; it writes "command ID" for each WM_COMMAND and
 * "menuchar CHAR FLAGS" (hex) for each WM_MENUCHAR, answering one from
 * the menu bar (flags 0) MNC_EXECUTE of item 1 and one from a popup
 * MNC_EXECUTE of item 0. Command 2010 closes it.
 *
 * What it writes on Windows is held by unit tests of OTW's code: the
 * pages' notifications, tabs and wizard by the psheets_ tests of
 * crates/otw-win32-comctl/src/win32/comctl32.rs, the strings by
 * psheets_string_table_is_read_whole_by_load_string_w (core's user.rs)
 * and psheets_format_message_w_inserts_a_japanese_string (misc.rs), the
 * menus and their keys by
 * psheets_menus_keep_their_text_whole_and_take_unicode_keys (menu.rs). */
#include "win.h"

typedef unsigned short WCHAR;
typedef const WCHAR *LPCWSTR;
typedef LONG_PTR INT_PTR;
typedef INT_PTR(WINAPI *DLGPROC)(HWND, UINT, WPARAM, LPARAM);
typedef int(WINAPI *PFNPROPSHEETCALLBACK)(HWND, UINT, LPARAM);
typedef void *HPROPSHEETPAGE;
typedef struct { HWND hwndFrom; UINT_PTR idFrom; UINT code; } NMHDR;
typedef struct { NMHDR hdr; LPARAM lParam; } PSHNOTIFY;
typedef struct {
    DWORD dwSize, dwFlags;
    HINSTANCE hInstance;
    const void *pResource;
    HICON hIcon;
    LPCWSTR pszTitle;
    DLGPROC pfnDlgProc;
    LPARAM lParam;
    void *pfnCallback;
    UINT *pcRefParent;
    LPCWSTR pszHeaderTitle, pszHeaderSubTitle;
} PROPSHEETPAGEW;
typedef struct {
    DWORD dwSize, dwFlags;
    HWND hwndParent;
    HINSTANCE hInstance;
    HICON hIcon;
    LPCWSTR pszCaption;
    UINT nPages;
    LPCWSTR pStartPage; /* the union with nStartPage: pointer-sized */
    const PROPSHEETPAGEW *ppsp;
    PFNPROPSHEETCALLBACK pfnCallback;
} PROPSHEETHEADERW;
typedef struct { UINT mask; DWORD dwState, dwStateMask; WCHAR *pszText; int cchTextMax, iImage; LPARAM lParam; } TCITEMW;
typedef struct { DWORD dwSize, dwICC; } INITCOMMONCONTROLSEX;

IMPORT BOOL WINAPI InitCommonControlsEx(const INITCOMMONCONTROLSEX *);
IMPORT INT_PTR WINAPI PropertySheetW(const PROPSHEETHEADERW *);
IMPORT HPROPSHEETPAGE WINAPI CreatePropertySheetPageW(const PROPSHEETPAGEW *);
IMPORT LRESULT WINAPI SendMessageW(HWND, UINT, WPARAM, LPARAM);
IMPORT HWND WINAPI GetDlgItem(HWND, int);
IMPORT HWND WINAPI GetParent(HWND);
IMPORT BOOL WINAPI IsWindowEnabled(HWND);
IMPORT BOOL WINAPI GetWindowRect(HWND, RECT *);
IMPORT LONG WINAPI GetWindowLongW(HWND, int);
IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT int WINAPI LoadStringW(HINSTANCE, UINT, WCHAR *, int);
IMPORT DWORD WINAPI FormatMessageW(DWORD, const void *, DWORD, DWORD, WCHAR *, DWORD, void *);
IMPORT HANDLE WINAPI LoadImageW(HINSTANCE, LPCWSTR, UINT, int, int, UINT);
IMPORT int WINAPI ImageList_GetImageCount(void *);
typedef struct {
    UINT cbSize, fMask, fType, fState, wID;
    HMENU hSubMenu;
    HANDLE hbmpChecked, hbmpUnchecked;
    UINT_PTR dwItemData;
    void *dwTypeData;
    UINT cch;
    HANDLE hbmpItem;
} MENUITEMINFOW;
typedef struct {
    UINT style;
    WNDPROC lpfnWndProc;
    int cbClsExtra, cbWndExtra;
    HINSTANCE hInstance;
    HICON hIcon;
    HCURSOR hCursor;
    HBRUSH hbrBackground;
    LPCWSTR lpszMenuName, lpszClassName;
} WNDCLASSW;
IMPORT HMENU WINAPI LoadMenuW(HINSTANCE, LPCWSTR);
IMPORT HMENU WINAPI LoadMenuA(HINSTANCE, LPCSTR);
IMPORT HMENU WINAPI LoadMenuIndirectW(const void *);
IMPORT HMENU WINAPI GetSubMenu(HMENU, int);
IMPORT int WINAPI GetMenuStringW(HMENU, UINT, WCHAR *, int, UINT);
IMPORT int WINAPI GetMenuStringA(HMENU, UINT, char *, int, UINT);
IMPORT BOOL WINAPI AppendMenuW(HMENU, UINT, UINT_PTR, LPCWSTR);
IMPORT BOOL WINAPI InsertMenuW(HMENU, UINT, UINT, UINT_PTR, LPCWSTR);
IMPORT BOOL WINAPI ModifyMenuW(HMENU, UINT, UINT, UINT_PTR, LPCWSTR);
IMPORT BOOL WINAPI InsertMenuItemW(HMENU, UINT, BOOL, const MENUITEMINFOW *);
IMPORT BOOL WINAPI SetMenuItemInfoW(HMENU, UINT, BOOL, const MENUITEMINFOW *);
IMPORT BOOL WINAPI GetMenuItemInfoW(HMENU, UINT, BOOL, MENUITEMINFOW *);
IMPORT BOOL WINAPI GetMenuItemInfoA(HMENU, UINT, BOOL, MENUITEMINFOW *);
IMPORT HANDLE WINAPI FindResourceW(HMODULE, LPCWSTR, LPCWSTR);
IMPORT HANDLE WINAPI LoadResource(HMODULE, HANDLE);
IMPORT void *WINAPI LockResource(HANDLE);
IMPORT WORD WINAPI RegisterClassW(const WNDCLASSW *);
IMPORT HWND WINAPI CreateWindowExW(DWORD, LPCWSTR, LPCWSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, void *);
IMPORT BOOL WINAPI GetMessageW(MSG *, HWND, UINT, UINT);
IMPORT LRESULT WINAPI DispatchMessageW(const MSG *);
IMPORT LRESULT WINAPI DefWindowProcW(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI DestroyWindow(HWND);
#ifdef _WIN64
IMPORT LONG_PTR WINAPI SetWindowLongPtrW(HWND, int, LONG_PTR);
#else
IMPORT LONG WINAPI SetWindowLongW(HWND, int, LONG);
#define SetWindowLongPtrW SetWindowLongW
#endif

#define WS_CHILD 0x40000000
#define GWL_STYLE (-16)
/* Whether a window is made visible (WS_VISIBLE): the sheet itself is
 * shown only after PSCB_INITIALIZED. */
#define SHOWN(w) ((GetWindowLongW(w, GWL_STYLE) & WS_VISIBLE) != 0)
#define DS_SETFONT 0x40
#define DS_FIXEDSYS 0x8
#define WM_INITDIALOG 0x0110
#define WM_NOTIFY 0x004E
#define DWLP_MSGRESULT 0
#define PSP_DLGINDIRECT 0x1
#define PSP_USETITLE 0x8
#define PSP_USEHICON 0x2
#define PSP_USEICONID 0x4
#define IMAGE_ICON 1
#define TCIF_IMAGE 0x2
#define TCM_GETIMAGELIST 0x1302
#define PSH_PROPSHEETPAGE 0x8
#define PSH_WIZARD 0x20
#define PSH_USECALLBACK 0x100
#define PSCB_INITIALIZED 1
#define PSN_SETACTIVE (-200)
#define PSN_KILLACTIVE (-201)
#define PSN_APPLY (-202)
#define PSM_REMOVEPAGE 0x466
#define PSM_ADDPAGE 0x467
#define PSM_CHANGED 0x468
#define PSM_GETTABCONTROL 0x474
#define TCM_GETITEMCOUNT 0x1304
#define TCM_GETITEMRECT 0x130A
#define TCM_GETITEMW 0x133C
#define TCIF_TEXT 0x1
#define ID_APPLY 0x3021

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

static void say(const char *word, int value) {
    put(word);
    put(" ");
    put_int(value);
    flush();
}

static int same(const WCHAR *a, const WCHAR *b) {
    while (*a && *a == *b) a++, b++;
    return *a == *b;
}

static void say_rect(const char *name, RECT r) {
    put("at ");
    put(name);
    put(" ");
    put_int(r.left);
    put(" ");
    put_int(r.top);
    put(" ");
    put_int(r.right - r.left);
    put(" ");
    put_int(r.bottom - r.top);
    flush();
}

/* A page's template: WS_CHILD | DS_SHELLFONT, 180 x 100, a caption, MS
 * Shell Dlg 8, one static control. */
static WORD templates[5][128];

static const void *make_template(WORD *t, LPCWSTR caption, LPCWSTR label) {
    WORD *w = t;
    DWORD style = WS_CHILD | DS_SETFONT | DS_FIXEDSYS;
    *w++ = (WORD)style;
    *w++ = (WORD)(style >> 16);
    *w++ = 0;
    *w++ = 0;
    *w++ = 1; /* one control */
    *w++ = 0;
    *w++ = 0;
    *w++ = 180;
    *w++ = 100;
    *w++ = 0; /* menu */
    *w++ = 0; /* class */
    while (*caption) *w++ = *caption++;
    *w++ = 0;
    *w++ = 8;
    for (const char *face = "MS Shell Dlg"; *face; face++) *w++ = (WORD)*face;
    *w++ = 0;
    if ((w - t) & 1) *w++ = 0;
    DWORD item = 0x50000000; /* WS_CHILD | WS_VISIBLE, SS_LEFT */
    *w++ = (WORD)item;
    *w++ = (WORD)(item >> 16);
    *w++ = 0;
    *w++ = 0;
    *w++ = 10;
    *w++ = 10;
    *w++ = 160;
    *w++ = 12;
    *w++ = 100;
    *w++ = 0xFFFF;
    *w++ = 0x0082;
    while (*label) *w++ = *label++;
    *w++ = 0;
    *w++ = 0;
    return t;
}

static const WCHAR *titles[] = {L"Ogólne 😀", L"Zaawansowane ✓ 漢字", L"Extra ąę"};
static int killed_1, placed;

static INT_PTR WINAPI page_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    static HWND pages[5];
    if (msg == WM_INITDIALOG) {
        int n = (int)((PROPSHEETPAGEW *)lparam)->lParam;
        pages[n] = hwnd;
        say("init", n);
        if (n == 2) {
            SendMessageW(GetParent(hwnd), PSM_CHANGED, (WPARAM)hwnd, 0);
            say("applyenabled", IsWindowEnabled(GetDlgItem(GetParent(hwnd), ID_APPLY)));
        }
        return 1;
    }
    if (msg == WM_NOTIFY) {
        int n = 0;
        for (int i = 1; i < 5; i++)
            if (pages[i] == hwnd) n = i;
        PSHNOTIFY *note = (PSHNOTIFY *)lparam;
        int code = (int)note->hdr.code;
        LONG_PTR result = 0;
        if (code == PSN_SETACTIVE) {
            say("setactive", n);
            if (n == 1 && !placed++) {
                HWND sheet = GetParent(hwnd);
                HWND tabs = (HWND)SendMessageW(sheet, PSM_GETTABCONTROL, 0, 0);
                RECT r;
                GetWindowRect(tabs, &r);
                say_rect("tabs", r);
                RECT tab;
                SendMessageW(tabs, TCM_GETITEMRECT, 0, (LPARAM)&tab);
                tab.left += r.left;
                tab.right += r.left;
                tab.top += r.top;
                tab.bottom += r.top;
                say_rect("tab0", tab);
                GetWindowRect(hwnd, &r);
                say_rect("page", r);
            }
        } else if (code == PSN_KILLACTIVE) {
            say("killactive", n);
            if (n == 1 && ++killed_1 == 2) {
                say("refused", 1);
                result = 1;
            }
        } else if (code == PSN_APPLY) {
            put("apply ");
            put_int(n);
            put(" ");
            put_int((int)note->lParam);
            flush();
        } else {
            return 0;
        }
        SetWindowLongPtrW(hwnd, DWLP_MSGRESULT, result);
        return 1;
    }
    return 0;
}

static PROPSHEETPAGEW extra;

static int WINAPI sheet_callback(HWND hwnd, UINT msg, LPARAM lparam) {
    if (msg != PSCB_INITIALIZED) return 0;
    HPROPSHEETPAGE added = CreatePropertySheetPageW(&extra);
    say("added", (int)SendMessageW(hwnd, PSM_ADDPAGE, 0, (LPARAM)added));
    say("removed", (int)SendMessageW(hwnd, PSM_REMOVEPAGE, 2, 0));
    HWND tabs = (HWND)SendMessageW(hwnd, PSM_GETTABCONTROL, 0, 0);
    int count = (int)SendMessageW(tabs, TCM_GETITEMCOUNT, 0, 0);
    say("tabs", count);
    for (int i = 0; i < count && i < 3; i++) {
        WCHAR text[64];
        TCITEMW item;
        memset(&item, 0, sizeof item);
        memset(text, 0, sizeof text);
        item.mask = TCIF_TEXT | TCIF_IMAGE;
        item.pszText = text;
        item.cchTextMax = 64;
        SendMessageW(tabs, TCM_GETITEMW, i, (LPARAM)&item);
        put("tabtext ");
        put_int(i);
        put(same(text, titles[i]) ? " same" : " differs");
        flush();
        put("tabimage ");
        put_int(i);
        put(" ");
        put_int(item.iImage);
        flush();
    }
    void *images = (void *)SendMessageW(tabs, TCM_GETIMAGELIST, 0, 0);
    say("tabimages", images ? ImageList_GetImageCount(images) : -1);
    say("tabshown", SHOWN(tabs));
    say("applyenabled", IsWindowEnabled(GetDlgItem(hwnd, ID_APPLY)));
    return 0;
}

static int WINAPI wizard_callback(HWND hwnd, UINT msg, LPARAM lparam) {
    if (msg != PSCB_INITIALIZED) return 0;
    HWND tabs = (HWND)SendMessageW(hwnd, PSM_GETTABCONTROL, 0, 0);
    put("wizardtabs ");
    put_int(SHOWN(tabs));
    put(" ");
    put_int((int)SendMessageW(tabs, TCM_GETITEMCOUNT, 0, 0));
    flush();
    return 0;
}

/* The string table's texts (psheet.rc). */
static const WCHAR *strings[] = {L"Zażółć gęślą jaźń", L"日本語のテキスト", L"Emoji 😀 ✓"};

static int length(const WCHAR *text) {
    int n = 0;
    while (text[n]) n++;
    return n;
}

static void say_same(const char *word, int value, int same_text) {
    put(word);
    put(" ");
    put_int(value);
    put(same_text ? " same" : " differs");
    flush();
}

static void strings_whole(HINSTANCE instance) {
    WCHAR buffer[64];
    for (int i = 0; i < 3; i++) {
        memset(buffer, 0xEE, sizeof buffer);
        int n = LoadStringW(instance, 101 + i, buffer, 64);
        put("loadstring ");
        put_int(101 + i);
        say_same("", n, n == length(strings[i]) && same(buffer, strings[i]));
    }
    memset(buffer, 0xEE, sizeof buffer);
    int n = LoadStringW(instance, 101, buffer, 5);
    say_same("loadstringcut", n, same(buffer, L"Zażó"));
    const WCHAR *text = 0;
    n = LoadStringW(instance, 103, (WCHAR *)&text, 0);
    int whole = text != 0 && n == length(strings[2]);
    for (int i = 0; whole && i < n; i++) whole = text[i] == strings[2][i];
    say_same("loadstringptr", n, whole);
    say("loadstringmissing", LoadStringW(instance, 999, buffer, 64));
    const WCHAR *inserts[] = {strings[1]};
    n = (int)FormatMessageW(0x400 | 0x2000, L"Błąd: %1!s!", 0, 0, buffer, 64, (void *)inserts);
    say_same("formatmessage", n, same(buffer, L"Błąd: 日本語のテキスト"));
}

#define MF_BYPOSITION 0x400
#define MF_POPUP 0x10
#define MIIM_ID 0x2
#define MIIM_STRING 0x40
#define WM_COMMAND 0x0111
#define WM_MENUCHAR 0x0120
#define ID(n) ((LPCWSTR)(UINT_PTR)(n))

static void menu_same(const char *what, int n, const WCHAR *got, const WCHAR *expected) {
    put("menu ");
    put(what);
    say_same("", n, n == length(expected) && same(got, expected));
}

/* GetMenuStringW of an item, against `expected`. */
static void menu_text(const char *what, HMENU menu, UINT item, UINT flags, const WCHAR *expected) {
    WCHAR buffer[64];
    memset(buffer, 0xEE, sizeof buffer);
    int n = GetMenuStringW(menu, item, buffer, 64, flags);
    menu_same(what, n, buffer, expected);
}

/* GetMenuStringA of an item: the code page's form. */
static void menu_text_a(const char *what, HMENU menu, UINT item) {
    char buffer[64];
    memset(buffer, 0, sizeof buffer);
    int n = GetMenuStringA(menu, item, buffer, 64, 0);
    put("menua ");
    put(what);
    put(" ");
    put_int(n);
    put(" ");
    put(buffer);
    flush();
}

static LRESULT WINAPI menu_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_COMMAND) {
        say("command", (int)(wparam & 0xFFFF));
        if ((wparam & 0xFFFF) == 2010) DestroyWindow(hwnd);
        return 0;
    }
    if (msg == WM_MENUCHAR) {
        static const char hex[] = "0123456789abcdef";
        char text[12] = "menuchar ";
        put(text);
        for (int shift = 12; shift >= 0; shift -= 4) {
            char c[2] = {hex[(wparam >> shift) & 0xF], 0};
            put(c);
        }
        put(" ");
        put_int((int)((wparam >> 16) & 0xFFFF));
        flush();
        /* From the bar: item 1 ("&Plik ✓"); from a popup: item 0. */
        return (wparam >> 16) == 0 ? (2 << 16) | 1 : (2 << 16) | 0;
    }
    if (msg == WM_DESTROY) {
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void menus_whole(HINSTANCE instance) {
    HMENU bar = LoadMenuW(instance, ID(200));
    HMENU first = GetSubMenu(bar, 0);
    menu_text("bar0", bar, 0, MF_BYPOSITION, L"&Żółw");
    menu_text("bar1", bar, 1, MF_BYPOSITION, L"&Plik ✓");
    menu_text("2001", bar, 2001, 0, L"&Zażółć\tCtrl+Ż");
    menu_text("2002", bar, 2002, 0, L"日本語(&J)");
    menu_text("2003", first, 2003, 0, L"Emoji 😀 ✓");
    menu_text_a("2002", bar, 2002);
    say("menulength", GetMenuStringW(bar, 2003, 0, 0, 0));
    /* LoadMenuA: the resource is UTF-16, kept whole. */
    HMENU by_a = LoadMenuA(instance, (LPCSTR)(UINT_PTR)200);
    menu_text("loadmenua", by_a, 2001, 0, L"&Zażółć\tCtrl+Ż");
    /* MENUEX by LoadMenuIndirectW. */
    HANDLE found = FindResourceW(instance, ID(201), ID(4));
    HMENU ex = found ? LoadMenuIndirectW(LockResource(LoadResource(instance, found))) : 0;
    menu_text("menuex", ex, 0, MF_BYPOSITION, L"&Kanji 漢字");
    menu_text("menuex2101", ex, 2101, 0, L"漢字 😀");
    /* The W functions: whole. */
    AppendMenuW(first, 0, 2004, L"Dodany ąę 😀");
    menu_text("append", first, 2004, 0, L"Dodany ąę 😀");
    InsertMenuW(first, 0, MF_BYPOSITION, 2005, L"Wstawiony 漢字");
    menu_text("insert", first, 0, MF_BYPOSITION, L"Wstawiony 漢字");
    ModifyMenuW(bar, 2003, 0, 2003, L"Zmieniony ✓ ż");
    menu_text("modify", first, 2003, 0, L"Zmieniony ✓ ż");
    MENUITEMINFOW info;
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    info.fMask = MIIM_ID | MIIM_STRING;
    info.wID = 2006;
    info.dwTypeData = L"Nowy ółę 日本";
    InsertMenuItemW(first, 2004, 0, &info);
    menu_text("insertitem", first, 2006, 0, L"Nowy ółę 日本");
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    info.fMask = MIIM_STRING;
    info.dwTypeData = L"Ustawiony 😀";
    SetMenuItemInfoW(bar, 2006, 0, &info);
    menu_text("setitem", first, 2006, 0, L"Ustawiony 😀");
    /* GetMenuItemInfoW: the length (no buffer), then the text. */
    WCHAR buffer[64];
    memset(&info, 0, sizeof info);
    info.cbSize = sizeof info;
    info.fMask = MIIM_STRING;
    GetMenuItemInfoW(bar, 2006, 0, &info);
    say("menuinfolength", (int)info.cch);
    memset(buffer, 0xEE, sizeof buffer);
    info.dwTypeData = buffer;
    info.cch = 64;
    GetMenuItemInfoW(bar, 2006, 0, &info);
    menu_same("menuinfo", (int)info.cch, buffer, L"Ustawiony 😀");
    char narrow[64];
    memset(narrow, 0, sizeof narrow);
    info.dwTypeData = narrow;
    info.cch = 64;
    GetMenuItemInfoA(bar, 2006, 0, &info);
    put("menua menuinfo ");
    put_int((int)info.cch);
    put(" ");
    put(narrow);
    flush();

    /* The menu bar, driven by keys (Alt+Ż, J, Alt+Ł, X). */
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = menu_proc;
    wc.hInstance = instance;
    wc.hbrBackground = (HBRUSH)(UINT_PTR)6;
    wc.lpszClassName = L"MENUTEST";
    RegisterClassW(&wc);
    CreateWindowExW(0, L"MENUTEST", L"MENUTEST Żółw", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 500, 300, 0, bar, instance, 0);
    MSG msg;
    while (GetMessageW(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    say("menuwindow done", 1);
}

void start(void) {
    strings_whole(GetModuleHandleA(0));
    menus_whole(GetModuleHandleA(0));
    INITCOMMONCONTROLSEX icc = {sizeof icc, 0xFF};
    InitCommonControlsEx(&icc);
    HINSTANCE instance = GetModuleHandleA(0);
    PROPSHEETPAGEW pages[3];
    memset(pages, 0, sizeof pages);
    const WCHAR *captions[] = {L"Ignored caption", L"Zaawansowane ✓ 漢字", L"Third"};
    const WCHAR *labels[] = {L"Strona pierwsza", L"Strona druga", L"Strona trzecia"};
    for (int i = 0; i < 3; i++) {
        pages[i].dwSize = sizeof pages[i];
        pages[i].dwFlags = PSP_DLGINDIRECT | (i != 1 ? PSP_USETITLE : 0);
        pages[i].hInstance = instance;
        pages[i].pResource = make_template(templates[i], captions[i], labels[i]);
        pages[i].pfnDlgProc = page_proc;
        pages[i].lParam = i + 1;
    }
    pages[0].pszTitle = titles[0];
    pages[2].pszTitle = L"Usunięta";
    /* The tabs' icons (#766): page 1's a handle (PSP_USEHICON), page 2's
     * a resource (PSP_USEICONID), page 3 none; the added page 1's. */
    pages[0].dwFlags |= PSP_USEHICON;
    pages[0].hIcon = (HICON)LoadImageW(instance, (LPCWSTR)301, IMAGE_ICON, 16, 16, 0);
    pages[1].dwFlags |= PSP_USEICONID;
    pages[1].hIcon = (HICON)(UINT_PTR)300;
    extra = pages[0];
    extra.pResource = make_template(templates[3], L"x", L"Strona czwarta");
    extra.pszTitle = titles[2];
    extra.lParam = 4;
    PROPSHEETHEADERW header;
    memset(&header, 0, sizeof header);
    header.dwSize = sizeof header;
    header.dwFlags = PSH_PROPSHEETPAGE | PSH_USECALLBACK;
    header.hInstance = instance;
    header.pszCaption = L"PSHEET Właściwości";
    header.nPages = 3;
    header.ppsp = pages;
    header.pfnCallback = sheet_callback;
    say("result", (int)PropertySheetW(&header));

    PROPSHEETPAGEW steps[2];
    for (int i = 0; i < 2; i++) {
        steps[i] = pages[i];
        steps[i].lParam = 0;
    }
    header.dwFlags = PSH_PROPSHEETPAGE | PSH_USECALLBACK | PSH_WIZARD;
    header.pszCaption = L"PSHEET Kreator";
    header.nPages = 2;
    header.ppsp = steps;
    header.pfnCallback = wizard_callback;
    say("wizard result", (int)PropertySheetW(&header));
    ExitProcess(0);
}
