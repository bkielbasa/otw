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
 *   PSM_GETTABCONTROL's control), "tabshown V": the tab control is
 *   WS_VISIBLE;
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
 * of a Polish string with a Japanese insert). */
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
        item.mask = TCIF_TEXT;
        item.pszText = text;
        item.cchTextMax = 64;
        SendMessageW(tabs, TCM_GETITEMW, i, (LPARAM)&item);
        put("tabtext ");
        put_int(i);
        put(same(text, titles[i]) ? " same" : " differs");
        flush();
    }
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

void start(void) {
    strings_whole(GetModuleHandleA(0));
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
